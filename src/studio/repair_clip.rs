use std::{fs::File, io::{BufWriter, Write}, path::PathBuf};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::Value;
use sha2::{Digest, Sha256};
use crate::project::{ensure, Result};
use super::{analysis::wave_header, project_assets::{AssetRef, hex}, reference_audio::read_audio_frames,
    repair::{self, Repair}, session::{Action, StudioSession}, song::AudioClip, workbench::{History, Workbench}};

#[derive(schemars::JsonSchema, serde::Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RepairQuery {
    pub clip: u32,
    pub revision: u32,
    pub start_frame: u64,
    pub end_frame: u64,
    pub expected_source: Option<String>,
    pub spec: Option<Repair>,
}

#[derive(PartialEq)]
pub struct RepairSource {
    project: PathBuf,
    folder: PathBuf,
    clip: AudioClip,
    asset: AssetRef,
    identity: String,
    query: RepairQuery,
}

pub struct PreparedRepair {
    source: RepairSource,
    file: Option<RepairFile>,
}

pub(super) struct RepairFile {
    // 字段按声明顺序析构，撤销发布前先释放原声和副本的共享读锁。
    locks: Vec<File>,
    path: tempfile::TempPath,
    asset: AssetRef,
}

impl RepairFile {
    pub(super) fn keep(&mut self) { self.path.disable_cleanup(true); }
}

impl StudioSession {
    pub fn repair_source(&self, query: RepairQuery) -> Result<RepairSource> {
        RepairSource::new(&self.workbench, query)
    }

    pub fn repair_edit_source(&self, action: Action) -> Result<RepairSource> {
        let Action::RepairAudio { clip, revision, expected_source, spec, prepared: None } = action else {
            return Err("请选择音频修复操作".into());
        };
        RepairSource::edit(&self.workbench, clip, revision, expected_source, spec)
    }
}

impl RepairSource {
    fn edit(wb: &Workbench, clip: u32, revision: u32, expected_source: String, spec: Repair) -> Result<Self> {
        Self::new(wb, RepairQuery { clip, revision, start_frame: spec.start_frame, end_frame: spec.end_frame,
            expected_source: Some(expected_source), spec: Some(spec) })
    }

    fn new(wb: &Workbench, query: RepairQuery) -> Result<Self> {
        ensure(wb.project.revision == query.revision, "工程已修改，请重新读取原声")?;
        let (track, clip) = wb.project.audio_clip(query.clip).ok_or("未找到音频片段")?;
        ensure(track.frozen.is_none(), "请先解冻音轨")?;
        let (start,end) = (query.start_frame, query.end_frame);
        ensure(start < end && end <= clip.frames
            && end - start <= (u64::from(clip.sample_rate) * 10).min(960_000), "修复窗口超出片段或超过 10 秒、96 万帧")?;
        let (asset, hash) = wb.project.assets.iter()
            .find_map(|a| a.audio_hash(&clip.file).map(|h| (a, h))).ok_or("原声不可用，请刷新素材")?;
        let identity = format!("{}:{}:{}:{}", clip.id, clip.offset, clip.frames, hash);
        ensure(query.expected_source.as_ref().map_or(query.spec.is_none(), |s| s == &identity), "原声已变化，请重新读取")?;
        if let Some(spec) = &query.spec {
            ensure(start <= spec.start_frame && spec.start_frame < spec.end_frame && spec.end_frame <= end,
                "修复选区超出当前窗口")?;
        }
        Ok(Self { project: wb.path.clone(), folder: wb.path.with_extension("barstride-audio"), clip: clip.clone(), asset: asset.clone(), identity, query })
    }

    // 计算只依赖选区和固定的邻域，不随用户改变显示窗口而改变。
    fn samples(&self, start: u64, end: u64, spec: Option<&Repair>) -> Result<(Vec<f32>,usize,usize)> {
        let clip = &self.clip;
        let context = u64::from(clip.sample_rate) / 2;
        let left = spec.map_or(start, |s| start.min(s.start_frame.saturating_sub(context)));
        let right = spec.map_or(end, |s| end.max((s.end_frame + context).min(clip.frames)));
        let mut pcm = Vec::new();
        let mut channels = 0;
        read_audio_frames(&self.folder.join(&clip.file), clip.offset + left, right - left, |data, rate, count| {
            ensure(rate == clip.sample_rate && (channels == 0 || channels == count)
                && data.iter().all(|v| v.is_finite()), "素材采样率、声道或采样异常")?;
            channels = count;
            pcm.extend_from_slice(data);
            Ok(())
        })?;
        let mut changed = 0;
        if let Some(spec) = spec {
            let from = spec.start_frame.saturating_sub(context);
            let to = (spec.end_frame + context).min(clip.frames);
            let mut local = spec.clone();
            local.start_frame -= from;
            local.end_frame -= from;
            changed = repair::apply(&mut pcm[(from-left) as usize*channels..(to-left) as usize*channels],
                clip.sample_rate, channels, &local)?;
        }
        pcm.truncate((end - left) as usize * channels);
        pcm.drain(..(start - left) as usize * channels);
        Ok((pcm, channels, changed))
    }

    pub fn preview(self) -> Result<Value> {
        let query = &self.query;
        let mut files = Vec::new();
        self.asset.hold_for_render(&self.folder, &mut files)?;
        let (pcm, channels, changed) = self.samples(query.start_frame, query.end_frame, query.spec.as_ref())?;
        let rate = self.clip.sample_rate;
        let mut view = repair::spectrogram(&pcm, rate, channels)?;
        let mut wav = wave_header(pcm.len()/channels, rate, channels as u16, false);
        wav.extend(pcm.iter().flat_map(|v| v.to_le_bytes()));
        view["wav"] = STANDARD.encode(wav).into();
        view["source"] = self.identity.into();
        view["changed"] = changed.into();
        Ok(view)
    }

    pub fn prepare_edit(self) -> Result<Action> {
        let spec = self.query.spec.clone().ok_or("缺少修复参数")?;
        let file = self.write_copy()?;
        Ok(Action::RepairAudio { clip: self.clip.id, revision: self.query.revision,
            expected_source: self.identity.clone(), spec,
            prepared: Some(Box::new(PreparedRepair { source: self, file })) })
    }

    fn write_copy(&self) -> Result<Option<RepairFile>> {
        let query = &self.query;
        let mut files = Vec::new();
        self.asset.hold_for_render(&self.folder, &mut files)?;
        let (pcm, channels, changed) = self.samples(query.start_frame, query.end_frame, query.spec.as_ref())?;
        if changed == 0 { return Ok(None); }
        let original = &self.clip;
        let frames = original.source_frames;
        ensure(frames <= u64::from(u32::MAX - 36) / (channels as u64 * 4), "修复副本超出浮点 WAV 容量")?;
        let mut staged = tempfile::Builder::new().prefix("import-").suffix(".part").rand_bytes(12).tempfile_in(&self.folder)?;
        let first = (original.offset + query.start_frame) as usize * channels;
        let mut at = 0usize;
        let mut hash = Sha256::new();
        {
            // 保留完整源帧坐标，避免裁切、倒放、音高曲线或循环的引用点漂移。
            let mut out = BufWriter::new(staged.as_file_mut());
            let header = wave_header(frames as usize, original.sample_rate, channels as u16, false);
            hash.update(&header);
            out.write_all(&header)?;
            let mut block = Vec::new();
            read_audio_frames(&self.folder.join(&original.file), 0, frames, |data, rate, n| {
                ensure(n == channels && rate == original.sample_rate, "原声格式不一致")?;
                block.clear();
                for &sample in data {
                    let v = if (first..first + pcm.len()).contains(&at) { pcm[at-first] } else { sample };
                    ensure(v.is_finite(), "修复副本出现无效采样")?;
                    block.extend_from_slice(&v.to_le_bytes());
                    at += 1;
                }
                hash.update(&block);
                out.write_all(&block)?;
                Ok(())
            })?;
            out.flush()?;
        }
        ensure(at == frames as usize * channels, "修复副本长度不一致")?;
        let dest = staged.path().with_extension("wav");
        let mut copy = original.clone();
        copy.file = dest.file_name().and_then(|x|x.to_str()).ok_or("无法建立音频副本")?.into();
        staged.as_file().sync_all()?;
        let asset = AssetRef::repaired_audio(&copy, channels as u16, hex(&hash.finalize()), staged.as_file().metadata()?.len());
        drop(staged.persist_noclobber(&dest)?);
        let mut file = RepairFile { locks: files, path: tempfile::TempPath::try_from_path(dest)?, asset };
        file.asset.hold_for_render(&self.folder, &mut file.locks)?;
        Ok(Some(file))
    }
}

impl Workbench {
    pub(super) fn repair_audio(&mut self, clip: u32, revision: u32, expected_source: String, spec: Repair,
        prepared: Option<Box<PreparedRepair>>) -> Result<()> {
        let current = RepairSource::edit(self, clip, revision, expected_source, spec)?;
        let file = if let Some(prepared) = prepared {
            ensure(prepared.source == current, "工程或原声已变化，请重新读取")?;
            prepared.file
        } else {
            current.write_copy()?
        };
        let Some(file) = file else { return Ok(()); };
        let mut pending = self.project.clone();
        pending.audio_clip_mut(clip).ok_or("未找到音频片段")?.file = file.asset.path().into();
        pending.assets.push(file.asset.clone());
        self.commit_stretch_edit(pending, History::New("音频修复".into()))?;
        self.retain_repair(file);
        Ok(())
    }
}

#[cfg(all(test, barstride_local_verify))]
#[test]
fn prepared_repair_rechecks_source_and_keeps_only_committed_audio() -> Result<()> {
    use super::{analysis::wave, project_assets::file_digest, workbench::HOSTED_ENGINE_TEST};
    let _engine = HOSTED_ENGINE_TEST.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
    let mut session = StudioSession::open(dir.path().join("修复.bar"))?;
    let input = dir.path().join("脉冲.wav");
    std::fs::write(&input, wave((0..9600).map(|i| if i == 4800 { 0.9 } else { 0.1 }), 4800, None))?;
    let clip = session.workbench.import_audio(None, 0, &input)?;
    let revision = session.workbench.project.revision;
    let original = session.repair_source(RepairQuery {
        clip, revision, start_frame: 0, end_frame: 4800, expected_source: None, spec: None,
    })?;
    let request = serde_json::json!({"kind":"repair_audio","clip":clip,"revision":revision,
        "expected_source":original.identity, "spec":{"mode":"declick","start_frame":2000,"end_frame":2800,
        "low_hz":0,"high_hz":24000,"strength":1}});
    let prepare = |s: &StudioSession| -> Result<Action> {
        s.repair_edit_source(serde_json::from_value(request.clone())?)?.prepare_edit()
    };
    let mut stale = prepare(&session)?;
    let Action::RepairAudio { prepared: Some(p), .. } = &mut stale else { unreachable!() };
    let path = p.file.as_ref().unwrap().path.to_path_buf();
    #[cfg(windows)]
    for file in [&path, &original.folder.join(&original.clip.file)] {
        assert!(File::options().write(true).open(file).is_err());
    }
    p.source.project = dir.path().join("另一工程.bar");
    assert!(session.checked_dispatch(stale, None).is_err());
    assert!(!path.exists());
    assert_eq!(session.workbench.project.revision, revision);
    let ready = prepare(&session)?;
    assert_eq!(session.checked_dispatch(ready, None)?, Some(clip));
    let current = &session.workbench.project;
    let file = &current.audio_clip(clip).unwrap().1.file;
    let (hash, bytes) = file_digest(&original.folder.join(file))?;
    assert_eq!(current.assets.iter().find(|a|a.path()==file).unwrap().audio_key(), Some((hash.as_str(),bytes)));
    assert_ne!(file, &original.clip.file);
    session.dispatch(Action::Undo)?;
    assert_eq!(session.workbench.project.audio_clip(clip).unwrap().1, &original.clip);
    Ok(())
}
