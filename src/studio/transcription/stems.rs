//! 只在后台读源素材并生成临时 WAV。所有分轨一起进入一次可撤销编辑。
use super::{AudioClip, Input, Workbench, neural, reference_audio};
use crate::{
    project::{Result, ensure},
    studio::{
        analysis::wave_header, engine::AudioWorker, project_assets::file_digest, song::Change,
        workbench::History,
    },
};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
};
use tempfile::NamedTempFile;

const LABELS: [&str; 7] = [
    "鼓组",
    "低音",
    "其他乐器",
    "人声",
    "吉他",
    "钢琴",
    "重建差值",
];

struct Running {
    _worker: AudioWorker,
    received: mpsc::Receiver<std::result::Result<Vec<NamedTempFile>, String>>,
    clip: AudioClip,
    revision: u32,
    done: Arc<AtomicU64>,
}
#[derive(Default)]
pub(crate) struct Separation {
    task: Option<Running>,
    last: Value,
}
impl Separation {
    pub(crate) fn running(&self) -> bool {
        self.task.is_some()
    }
    pub(crate) fn status(&self) -> Value {
        if let Some(job) = &self.task {
            json!({"state":"running","clip":job.clip.id,"frames":job.clip.frames,"completed":job.done.load(Ordering::Relaxed)})
        } else {
            self.last.clone()
        }
    }
    pub(crate) fn start(&mut self, wb: &Workbench, id: u32) -> Result<()> {
        ensure(!self.running(), "已有音频分离任务")?;
        ensure(
            neural::available()["demucs"] == true,
            "请先在资源下载中安装 HTDemucs 6s",
        )?;
        let (_, clip) = wb.project.audio_clip(id).ok_or("请选择音频片段")?;
        ensure(
            clip.stretch_ticks.is_none() && clip.loop_ticks.is_none() && clip.semitones == 0,
            "请选择未拉伸、未移调、未循环的音频片段",
        )?;
        let folder = wb.path.with_extension("barstride-audio");
        let source = clip.clone();
        let (tx, received) = mpsc::channel();
        let done = Arc::new(AtomicU64::new(0));
        let progress = done.clone();
        let worker = AudioWorker::start("音源分离", move |cancel| {
            let _ =
                tx.send(separate(&source, &folder, cancel, &progress).map_err(|e| e.to_string()));
        })?;
        self.task = Some(Running {
            _worker: worker,
            received,
            clip: clip.clone(),
            revision: wb.project.revision,
            done,
        });
        Ok(())
    }
    pub(crate) fn cancel(&mut self) {
        if let Some(job) = self.task.take() {
            self.last = json!({"state":"cancelled","clip":job.clip.id});
        }
    }
    pub(crate) fn poll(&mut self, wb: &mut Workbench, busy: bool) {
        let Some(job) = &self.task else { return };
        if busy
            || wb.project.revision != job.revision
            || wb.candidate.is_some()
            || wb.recording.is_some()
            || wb.recording_pending()
            || wb.stretch_processing()
            || wb.humming_processing()
        {
            self.last = json!({"state":"failed","clip":job.clip.id,"error":"工程状态已变化，分离结果未写入，请重新分离"});
            self.task.take();
            return;
        }
        let result = match job.received.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("音频分离意外终止".to_owned()),
            Ok(r) => r,
        };
        let job = self.task.take().unwrap();
        self.last = match result
            .and_then(|files| publish(wb, &job.clip, files).map_err(|e| e.to_string()))
        {
            Ok(info) => info,
            Err(message) => json!({"state":"failed","clip":job.clip.id,"error":message}),
        };
    }
}

fn separate(
    clip: &AudioClip,
    folder: &Path,
    cancel: &AtomicBool,
    done: &AtomicU64,
) -> Result<Vec<NamedTempFile>> {
    let source = folder.join(&clip.file);
    let hash = file_digest(&source)?;
    let rate = clip.sample_rate;
    // 每批四个模型步长，前后批共享最后一秒。高采样率缩短批次以限制内存。
    let fade = rate as usize;
    let hop = (rate as usize * 34 / 5) * (4.min((48000 * 4 / rate).max(1)) as usize);
    let mut input = Input {
        clip,
        start: 0,
        core: 0..0,
        samples: vec![],
        side: vec![],
        id: String::new(),
    };
    let mut files = vec![];
    let mut tail: Vec<neural::Layer> = vec![];
    let mut count = 0u64;
    reference_audio::read_audio_frames(&source, clip.offset, clip.frames, |data, sr, channels| {
        ensure(
            sr == rate && data.iter().all(|n| n.is_finite()),
            "源音频采样率变化或含有无效采样",
        )?;
        if files.is_empty() {
            ensure(
                clip.frames <= (u32::MAX as u64 - 36) / (channels as u64 * 4),
                "分轨超过 WAV 容量，请先切分片段",
            )?;
            let header = wave_header(clip.frames as usize, rate, channels as u16, false);
            for _ in LABELS {
                let mut file = tempfile::Builder::new()
                    .prefix("import-")
                    .rand_bytes(12)
                    .suffix(".part")
                    .tempfile_in(folder)?;
                file.write_all(&header)?;
                files.push(file);
            }
        }
        for chunk in data.chunks_exact(channels) {
            if channels == 2 {
                input.samples.push((chunk[0] + chunk[1]) * 0.5);
                input.side.push((chunk[1] - chunk[0]) * 0.5);
            } else {
                input.samples.push(chunk[0]);
            }
            count += 1;
            let last = count == clip.frames;
            if !last && input.samples.len() < hop + fade {
                continue;
            }
            ensure(!cancel.load(Ordering::Relaxed), "已取消分离")?;
            input.core = 0..input.samples.len();
            let layers = neural::layers(&input, cancel)?;
            let n = if last { input.samples.len() } else { hop };
            write_layers(&input, &layers, &tail, &mut files, n)?;
            if !last {
                tail = layers
                    .into_iter()
                    .map(|(mut m, mut s)| {
                        let side = if s.is_empty() { vec![] } else { s.split_off(n) };
                        (m.split_off(n), side)
                    })
                    .collect();
                input.samples.drain(..n);
                if channels == 2 {
                    input.side.drain(..n);
                }
            }
            input.start += n as u64;
            done.store(input.start, Ordering::Relaxed);
        }
        ensure(!cancel.load(Ordering::Relaxed), "已取消分离")
    })?;
    ensure(
        input.start == clip.frames && file_digest(&source)? == hash,
        "音频源文件发生变化，请重试",
    )?;
    for file in &files {
        file.as_file().sync_all()?;
    }
    Ok(files)
}

fn write_layers(
    input: &Input,
    layers: &[neural::Layer],
    tail: &[neural::Layer],
    files: &mut [NamedTempFile],
    frames: usize,
) -> Result<()> {
    let channels = if input.side.is_empty() { 1 } else { 2 };
    let mut buffers = vec![Vec::with_capacity(65536); files.len()];
    let sample = |m: &[f32], s: &[f32], i: usize, ch: usize| {
        m[i] + s.get(i).copied().unwrap_or_default() * if ch == 0 { -1. } else { 1. }
    };
    for i in 0..frames {
        for ch in 0..channels {
            let mut residual = sample(&input.samples, &input.side, i, ch) as f64;
            for (j, (m, s)) in layers.iter().enumerate() {
                let mut v = sample(m, s, i, ch);
                if let Some((a, b)) = tail.get(j)
                    && i < a.len()
                {
                    let f = i as f32 / a.len() as f32;
                    v = v * f + sample(a, b, i, ch) * (1. - f);
                }
                ensure(v.is_finite(), "分离模型返回无效采样")?;
                residual -= v as f64;
                buffers[j].extend(v.to_le_bytes());
            }
            buffers[layers.len()].extend((residual as f32).to_le_bytes());
        }
        if buffers[0].len() >= 65536 || i + 1 == frames {
            for (file, buf) in files.iter_mut().zip(&mut buffers) {
                file.write_all(buf)?;
                buf.clear();
            }
        }
    }
    Ok(())
}

fn publish(wb: &mut Workbench, clip: &AudioClip, files: Vec<NamedTempFile>) -> Result<Value> {
    ensure(files.len() == LABELS.len(), "分轨文件不完整")?;
    let mut song = wb.project.clone();
    let bus = song.apply(Change::AddBus)?.ok_or("无法创建分离总线")?;
    let t = song.track_mut(bus)?;
    t.name = "分离总线".into();
    t.mix.muted = true;
    let mut ids = vec![];
    let mut published: Vec<PathBuf> = vec![];
    let result = (|| -> Result<()> {
        for (i, file) in files.into_iter().enumerate() {
            let path = file.path().with_extension("wav");
            let id = song.apply(Change::AddAudioTrack)?.ok_or("无法创建音频轨")?;
            let track = song.track_mut(id)?;
            track.name = LABELS[i].into();
            track.mix.db = 0;
            track.mix.muted = i == neural::STEMS.len();
            track.output_bus = Some(bus);
            let item = AudioClip {
                id: 0,
                file: path.file_name().unwrap().to_string_lossy().into_owned(),
                source_frames: clip.frames,
                offset: 0,
                ..clip.clone()
            };
            let created = song
                .apply(Change::AddAudioClip {
                    track: id,
                    clip: item,
                })?
                .ok_or("无法创建分离片段")?;
            ids.push(json!({"stem":neural::STEMS.get(i).unwrap_or(&"residual"),"track":id,"clip":created}));
            file.persist_noclobber(&path)?;
            published.push(path);
        }
        wb.commit(song, History::New("音源分离".into()), false)
    })();
    if let Err(error) = result {
        for path in published {
            let _ = fs::remove_file(path);
        }
        return Err(error);
    }
    Ok(
        json!({"state":"ready","clip":clip.id,"revision":wb.project.revision,"bus":bus,"tracks":ids}),
    )
}
#[cfg(test)]
#[test]
fn overlap_and_residual_commit_as_one_edit() -> Result<()> {
    use crate::studio::workbench::HOSTED_ENGINE_TEST;
    let _engine = HOSTED_ENGINE_TEST.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir()?;
    let mut wb = Workbench::open(dir.path().join("test.bar"), true)?;
    let folder = wb.path.with_extension("barstride-audio");
    fs::create_dir_all(&folder)?;
    let n = 4800;
    let clip = AudioClip {
        frames: n as u64,
        sample_rate: 48000,
        ..Default::default()
    };
    let x = Input {
        clip: &clip,
        core: 0..n,
        samples: vec![0.3; n],
        side: vec![-0.2; n],
        start: 0,
        id: String::new(),
    };
    let mut files = vec![];
    for _ in LABELS {
        let mut f = tempfile::Builder::new()
            .prefix("import-")
            .rand_bytes(12)
            .suffix(".part")
            .tempfile_in(&folder)?;
        f.write_all(&wave_header(n, 48000, 2, false))?;
        files.push(f);
    }
    let mut layers = vec![(vec![0.; n], vec![0.; n]); 6];
    let tail = layers.clone();
    layers[0].0.fill(0.25);
    write_layers(&x, &layers, &tail, &mut files, n)?;
    let info = publish(&mut wb, &clip, files)?;
    assert_eq!(info["tracks"].as_array().unwrap().len(), 7);
    assert_eq!(wb.project.revision, 1);
    assert!(wb.project.tracks[0].mix.muted && wb.project.tracks[7].mix.muted);
    let mut sum = vec![0f32; n * 2];
    for t in &wb.project.tracks[1..] {
        assert_eq!(t.output_bus, Some(wb.project.tracks[0].id));
        let bytes = fs::read(folder.join(&t.audio_clips[0].file))?;
        assert_eq!(bytes.len(), n * 8 + 44);
        for (y, s) in sum.iter_mut().zip(bytes[44..].chunks_exact(4)) {
            *y += f32::from_le_bytes(s.try_into().unwrap());
        }
    }
    assert!(
        sum.chunks_exact(2)
            .all(|v| (v[0] - 0.5).abs() < 1e-6 && (v[1] - 0.1).abs() < 1e-6)
    );
    Ok(())
}
