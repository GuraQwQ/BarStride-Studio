//! 离线导出使用开始时的工程快照。所有分轨共用总混解析出的尾音和时间窗口。
#[path="offline.rs"]
pub(super) mod offline;
pub use offline::run_export_worker;
use super::{
    analysis::content_id,
    engine::{Engine, RenderOptions},
    session::StudioSession,
    song::{ParamTarget, Song, TrackKind},
    workbench::Workbench,
};
use crate::project::{Result, ensure};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::HashSet,
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Deserialize, Serialize, JsonSchema, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
enum Stem {
    Dry,
    Isolated,
    PreFader,
    PostFader,
    Bus,
}

#[derive(Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Automatic {
    Auto,
}

#[derive(Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(untagged)]
enum Tail {
    Milliseconds(u32),
    Automatic(Automatic),
}

#[derive(Clone, Deserialize, Serialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct RenderSpec {
    pub(super) format: Option<AudioFormat>,
    sample_rate: u32,
    bits: u32,
    dither: bool,
    start_tick: u32,
    end_tick: Option<u32>,
    tail_ms: Tail,
    include_master: bool,
    stems: Vec<Stem>,
    #[serde(default,skip_serializing_if="Vec::is_empty")]
    stem_tracks:Vec<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub(super) enum AudioFormat {
    Wav,
    Flac,
}

impl AudioFormat {
    fn extension(self) -> &'static str {
        match self {
            Self::Wav => "wav",
            Self::Flac => "flac",
        }
    }
}

impl Default for RenderSpec {
    fn default() -> Self {
        Self {
            format: None,
            sample_rate: 48000,
            bits: 24,
            dither: false,
            start_tick: 0,
            end_tick: None,
            tail_ms: Tail::Milliseconds(0),
            include_master: true,
            stems: vec![Stem::Isolated],
            stem_tracks:Vec::new(),
        }
    }
}

impl RenderSpec {
    pub(super) fn measurement(start: u32, end: u32) -> Self {
        Self {
            bits: 32,
            start_tick: start,
            end_tick: Some(end),
            stems: vec![],
            ..Self::default()
        }
    }

    pub(super) fn audition(start: u32, end: u32) -> Self {
        Self {
            bits: 16,
            ..Self::measurement(start, end)
        }
    }

    pub(super) fn window(start: u32, end: u32, freeze: bool) -> RenderOptions {
        let mut spec = Self::measurement(start, end);
        spec.include_master = !freeze;
        spec.native(end, 0)
    }

    fn native(&self, end: u32, tail_ms: u32) -> RenderOptions {
        RenderOptions {
            start: self.start_tick,
            end,
            bits: self.bits,
            sample_rate: self.sample_rate,
            dither: self.dither.into(),
            include_master: self.include_master.into(),
            tail_ms,
        }
    }

    fn includes(&self,t:&super::song::Track,tap:Stem)->bool {
        stem_track(t,tap) && (self.stem_tracks.is_empty() || self.stem_tracks.contains(&t.id))
    }

    fn check_tracks(&self,song:&Song,stems:bool)->Result<()> {
        if self.stem_tracks.is_empty(){return Ok(());}
        ensure(stems && self.stem_tracks.len()<=128 && self.stem_tracks.iter().enumerate().all(|(i,id)|
            !self.stem_tracks[..i].contains(id) && song.tracks.iter().any(|t|t.id==*id &&
                self.stems.iter().any(|tap|stem_track(t,*tap)))),"请指定不重复且有对应分轨类型的轨道")
    }

    fn check_range(&self, song:&Song) -> Result<()> {
        let opts=self.options(song)?;
        if self.format!=Some(AudioFormat::Flac) {
            let timing=song.timing();
            let tail=if opts.tail_ms==u32::MAX {0} else {opts.tail_ms};
            let frames=export_frames(timing.frame(opts.start,self.sample_rate),
                timing.frame(opts.end,self.sample_rate),self.sample_rate,tail)?;
            wav_bytes(frames,self.bits,1)?;
        }
        Ok(())
    }

    fn options(&self, song: &Song) -> Result<RenderOptions> {
        ensure(
            matches!(
                self.sample_rate,
                44100 | 48000 | 88200 | 96000 | 176400 | 192000
            ),
            "请选择 44.1、48、88.2、96、176.4 或 192 kHz",
        )?;
        ensure(
            matches!(self.bits, 16 | 24 | 32),
            "请选择 16、24 位 PCM 或 32 位浮点",
        )?;
        ensure(
            self.format != Some(AudioFormat::Flac) || self.bits != 32,
            "FLAC 仅支持 16 或 24 位，请用 WAV 保存浮点信号",
        )?;
        ensure(self.bits != 32 || !self.dither, "浮点 WAV 请关闭抖动")?;
        let end = self.end_tick.unwrap_or_else(|| song.end());
        ensure(
            self.start_tick < end && end <= song.end(),
            "导出范围应位于工程内，结束点须晚于起点",
        )?;
        let tail_ms = match self.tail_ms {
            Tail::Automatic(_) => u32::MAX,
            Tail::Milliseconds(n) => {
                ensure(n <= 60000, "尾音请指定 0 到 60000 毫秒")?;
                n
            }
        };
        Ok(self.native(end, tail_ms))
    }
}

fn stem_track(t: &super::song::Track, tap: Stem) -> bool {
    (t.kind == TrackKind::Bus) == (tap == Stem::Bus)
        && (tap == Stem::Bus || !t.clips.is_empty() || !t.audio_clips.is_empty())
}

fn stem_song(source: &Song, id: u32, tap: Stem) -> Song {
    let mut song = source.clone();
    if tap == Stem::Isolated {
        Workbench::isolate_tracks(&mut song, &HashSet::from([id]));
        song.tracks
            .iter_mut()
            .find(|t| t.id == id)
            .unwrap()
            .mix
            .muted = false;
        song.master_effects.clear();
        song.master_parameters.clear();
        song.master_automation.clear();
        song.master_mix_automation.clear();
        song.master_db = 0;
        return song;
    }
    // 直出保留上游和检测信号，截断目标轨道的输出 Bus 与发送。
    song.prepare_stem(id);
    if tap == Stem::Dry {
        song.tracks.retain(|track| track.id == id);
    }
    let track = song.tracks.iter_mut().find(|t| t.id == id).unwrap();
    if matches!(tap, Stem::PreFader | Stem::Dry) {
        // 冻结的 WAV 可能已写入静音包络。需要跳过包络时从原图直出。
        if track.mix_automation.iter().any(|lane| matches!(lane.target, ParamTarget::Mute)) {
            track.frozen = None;
        }
        track.mix.db = 0;
        track.mix.pan = 0;
        track.mix_automation.retain(|lane| {
            !matches!(
                lane.target,
                ParamTarget::Volume | ParamTarget::Pan | ParamTarget::Mute
            )
        });
    }
    if tap == Stem::Dry {
        track.frozen = None;
        track.effects.clear();
        track.plugin_parameters.retain(|p| p.instrument);
        track.automation.retain(|p| p.instrument);
        track
            .mix_automation
            .retain(|p| matches!(p.target, ParamTarget::Macro { .. }));
    }
    song
}

// 只查本机文件、已知的槽授权和工程引用，预检不枚举或实例化外部插件。
pub(super) fn preflight(wb: &Workbench, song: &Song, spec: &RenderSpec, stems: bool) -> Result<(serde_json::Value, Vec<fs::File>)> {
    use super::{instrument, project_assets::AssetScan};
    spec.check_tracks(song,stems)?;
    let options = spec.options(song)?;
    let mut source = song.clone();
    let mut scan = AssetScan::new(&wb.engine, &wb.path);
    scan.update(&mut source, true);
    let frozen: Vec<_> = source.tracks.iter().filter(|t| t.frozen.is_some()).map(|t| t.id).collect();
    if options.tail_ms != 0 {
        for t in &mut source.tracks { t.frozen = None; }
    }
    let mut required: HashSet<_> = source.render_asset_paths().into_keys().cloned().collect();
    let mut active_tracks = HashSet::new();
    let mut include_tracks = |projection: &Song| {
        let r = projection.routing();
        active_tracks.extend(r.outputs);
        active_tracks.extend(r.triggers);
        active_tracks.extend(r.sends.into_iter().map(|(id,_)|id));
    };
    include_tracks(&source);
    let mut raw = HashSet::new();
    let mut pre_fader_live = HashSet::new();
    let mut count = 0;
    if stems {
        for tap in spec.stems.iter().copied().collect::<HashSet<_>>() {
            for t in source.tracks.iter().filter(|t|spec.includes(t,tap)) {
                let stem = stem_song(&source, t.id, tap);
                include_tracks(&stem);
                required.extend(stem.render_asset_paths().into_keys().cloned());
                if tap == Stem::Dry { raw.insert(t.id); }
                if tap == Stem::PreFader && t.frozen.is_some()
                    && stem.tracks.iter().any(|x|x.id==t.id && x.frozen.is_none()) {
                    pre_fader_live.insert(t.id);
                }
                count += 1;
            }
        }
        ensure(count != 0, "所选分轨类型没有可导出的轨道")?;
    }
    let mut issues = Vec::new();
    let current: HashSet<_> = source.assets.iter().map(|a| a.path()).collect();
    for old in wb.history_songs() { scan.include_history(old); }
    for a in scan.missing() {
        let active = current.contains(a.path());
        issues.push(json!({"kind":"asset","id":a.id(),"name":a.path(),"history":!active,
            "blocking":required.contains(a.path()),"action":"restore_folder"}));
    }
    for a in &song.assets {
        if !a.ready() && required.contains(a.path()) && source.assets.iter().any(|v| v.id()==a.id() && v.ready()) {
            issues.push(json!({"kind":"asset","id":a.id(),"name":a.path(),"history":false,
                "blocking":true,"action":"refresh_assets"}));
        }
    }
    // 检查与实际导出相同的共享方式。在确认交付时持有句柄直到导出任务接管。
    let mut locks = Vec::new();
    for a in &source.assets {
        if required.remove(a.path()) && a.ready()
            && let Err(e) = a.hold_for_render(&wb.engine.asset_folder, &mut locks) {
            issues.push(json!({"kind":"asset","id":a.id(),"name":a.path(),"history":false,
                "blocking":true,"action":"retry_read","detail":e.to_string()}));
        }
    }
    for path in required {
        issues.push(json!({"kind":"asset","name":path,"history":false,"blocking":true,"action":"refresh_assets"}));
    }
    let mut checked_packs = std::collections::HashMap::new();
    let mut seen_slots = HashSet::new();
    let mut seen_packs = HashSet::new();
    let mut runtime = Vec::new();
    for (i, s) in std::iter::once(&source).chain(wb.history_songs()).enumerate() {
        let history = i != 0;
        let skipped: HashSet<_> = wb.engine.skipped_plugins(s).map(|(t,k,_)|(t,k)).collect();
        for (track,slot,path,uid) in s.vst3_slots() {
            if !seen_slots.insert((track,slot,path,uid)) {continue;}
            let active = !history && if track==0 {spec.include_master} else {
                s.tracks.iter().any(|t| t.id==track && (t.frozen.is_none() || pre_fader_live.contains(&track) || slot==0 && raw.contains(&track)))
            };
            let action = if !Path::new(path).exists() || uid.is_none() { "relink_plugin" }
                else if skipped.contains(&(track,slot)) { "restore_plugin" }
                else {
                    if active {runtime.push(json!({"track":track,"slot":slot}));}
                    continue;
                };
            issues.push(json!({"kind":"plugin","name":path,"track":track,"slot":slot,
                "history":history,"blocking":active,"unfreeze":!history && frozen.contains(&track),"action":action}));
        }
        for t in &s.tracks {
            if let Some(p) = instrument::track_profile(t)
                && let Some(entry) = p.sfz
                && seen_packs.insert((t.id,p.id))
                && !*checked_packs.entry(p.id).or_insert_with(|| {
                    let path = instrument::factory_path(&wb.engine.factory_folder,entry);
                    path.is_file() && wb.engine.check_samples(t, &path)
                }) {
                issues.push(json!({"kind":"instrument","name":p.id,"track":t.id,"pack":instrument::resource_pack(t),
                    "history":history,"blocking":!history && active_tracks.contains(&t.id) && (t.frozen.is_none() || pre_fader_live.contains(&t.id) || raw.contains(&t.id)),"action":"install"}));
            }
        }
    }
    let ready = !issues.iter().any(|v|v["blocking"]==true);
    Ok((json!({"revision":song.revision,"ready":ready,"issues":issues,"runtime_slots":runtime,
        "frozen_tracks":frozen,"rebuild_frozen":options.tail_ms!=0 || !pre_fader_live.is_empty(),"stem_count":count,"spec":spec}),locks))
}

#[derive(Serialize)]
struct FileEntry {
    file: String,
    track: Option<u32>,
    tap: Option<Stem>,
    include_master: bool,
    frames: u64,
    bytes:u64,
    sha256:String,
}

struct Reuse {
    prior: usize,
    input: fs::File,
    output: fs::File,
    remaining: u64,
}

struct Pending {
    worker: Option<offline::Worker>,
    inputs: Vec<fs::File>,
    reuse: Option<Reuse>,
    source: Song,
    staged: tempfile::TempDir,
    stems: bool,
    overwrite: bool,
    index: usize,
    options: RenderOptions,
}

#[derive(Deserialize,JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenderPlan {
    windows:Vec<[u32;2]>,
    #[serde(default)]
    tracks:Vec<u32>,
    #[serde(default)]
    spec:RenderSpec,
}

impl RenderPlan {
    pub(super) fn inspect(self,song:&Song)->Result<serde_json::Value> {
        ensure((1..=32).contains(&self.windows.len()),"渲染计划需要 1–32 个小节范围")?;
        let timing=song.timing();
        let mut spec=self.spec;
        let stems=!self.tracks.is_empty();
        spec.stem_tracks=self.tracks;
        spec.check_tracks(song,stems)?;
        let mut entries=Vec::new();
        for (index,[first,last]) in self.windows.into_iter().enumerate(){
            ensure(first>0 && first<=last && last<=timing.bar_at(song.end().saturating_sub(1)), "渲染计划的小节超出工程")?;
            let range=timing.bars(first,last);
            spec.start_tick=range.start;
            spec.end_tick=Some(range.end.min(song.end()));
            spec.check_range(song)?;
            let suffix=if stems {""}else if spec.format==Some(AudioFormat::Flac){".flac"}else{".wav"};
            entries.push(json!({"path":format!("{:02}-{first}-{last}{suffix}",index+1),"spec":spec,"stems":stems}));
        }
        Ok(json!({"revision":song.revision,"entries":entries,"written":false}))
    }
}

#[derive(Deserialize,JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueueEntry {
    path:PathBuf,
    #[serde(default)]
    stems:bool,
    #[serde(default)]
    spec:RenderSpec,
}

#[derive(Serialize)]
struct Queue {
    transcription_solo:bool,
    total:usize,
    completed:Vec<PathBuf>,
    failed:Option<PathBuf>,
    #[serde(skip)]
    remaining:std::collections::VecDeque<QueueEntry>,
    revision:u32,
    review_id:Option<String>,
}

#[derive(Serialize)]
pub(crate) struct ExportJob {
    #[serde(skip_serializing_if="Option::is_none")]
    queue:Option<Queue>,
    pub(super) running: bool,
    progress: f32,
    rendered_files: usize,
    reused_files: usize,
    input_files: usize,
    error: Option<String>,
    path: PathBuf,
    manifest: Option<PathBuf>,
    warnings: Vec<String>,
    revision: u32,
    spec: RenderSpec,
    files: Vec<FileEntry>,
    #[serde(skip_serializing_if="Option::is_none")]
    delivery:Option<serde_json::Value>,
    #[serde(skip_serializing_if="Option::is_none")]
    preview_review_id: Option<String>,
    #[serde(skip)]
    source_project_id:Option<String>,
    transcription_solo:bool,
    #[serde(skip)]
    pending: Option<Pending>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bounce_track: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bounce_clip: Option<u32>,
}

// 从已关闭的 WAV 校验实际规格，跳过 JUCE 添加的元数据块，不将长工程读入内存。
fn inspect(path: &Path, spec: &RenderSpec) -> Result<u64> {
    let mut file = fs::File::options().read(true).write(true).open(path)?;
    file.sync_all()?;
    if spec.format == Some(AudioFormat::Flac) {
        // STREAMINFO 的连续 64 位分别记录采样率、声道数减一、位深减一及总帧数。
        let mut info = [0u8; 42];
        file.read_exact(&mut info)?;
        let fields = u64::from_be_bytes(info[18..26].try_into()?);
        let frames = fields & ((1u64 << 36) - 1);
        ensure(
            &info[..4] == b"fLaC"
                && info[4] & 127 == 0
                && info[5..8] == [0, 0, 34]
                && fields >> 44 == u64::from(spec.sample_rate)
                && (fields >> 41) & 7 == 1
                && ((fields >> 36) & 31) + 1 == u64::from(spec.bits)
                && frames > 0
                && file.metadata()?.len() > 42,
            "FLAC 规格或长度与请求不符",
        )?;
        drop(file);
        super::reference_audio::read_audio_frames(path,0,frames,|_,rate,channels|{
            ensure(rate==spec.sample_rate && channels==2,"FLAC 解码规格不符")
        })?;
        return Ok(frames);
    }
    let mut header = [0; 12];
    file.read_exact(&mut header)?;
    ensure(
        &header[..4] == b"RIFF" && &header[8..] == b"WAVE"
            && u64::from(u32::from_le_bytes(header[4..8].try_into()?)) + 8 == file.metadata()?.len(),
        "导出文件不是有效 WAV",
    )?;
    let mut checked = false;
    loop {
        let mut chunk = [0; 8];
        file.read_exact(&mut chunk)?;
        let size = u64::from(u32::from_le_bytes(chunk[4..].try_into()?));
        let at = file.stream_position()?;
        if &chunk[..4] == b"fmt " && size >= 16 {
            let mut fmt = [0; 40];
            file.read_exact(&mut fmt[..size.min(40) as usize])?;
            let code = if fmt[..2] == [254, 255] {
                &fmt[24..26]
            } else {
                &fmt[..2]
            };
            checked = code == [if spec.bits == 32 { 3 } else { 1 }, 0]
                && fmt[2..4] == [2, 0]
                && fmt[4..8] == spec.sample_rate.to_le_bytes()
                && fmt[14..16] == (spec.bits as u16).to_le_bytes();
        } else if &chunk[..4] == b"data" {
            let stride = u64::from(spec.bits / 4);
            ensure(
                checked
                    && size > 0
                    && size.is_multiple_of(stride)
                    && at + size <= file.metadata()?.len(),
                "导出 WAV 的格式或长度与请求不符",
            )?;
            return Ok(size / stride);
        }
        file.seek(SeekFrom::Start(at + size + size % 2))?;
    }
}

fn export_frames(start: u64, end: u64, rate: u32, tail_ms: u32) -> Result<u64> {
    let tail = (u64::from(tail_ms) * u64::from(rate) + 500) / 1000;
    Ok(end
        .checked_sub(start)
        .and_then(|n| n.checked_add(tail))
        .ok_or("导出帧数溢出")?)
}

pub(super) fn wav_bytes(frames: u64, bits: u32, files: u64) -> Result<u64> {
    // 双声道每帧均为偶数字节。为 JUCE 头、填充和附加块保守预留 4 KiB。
    let bytes = frames
        .checked_mul(2 * u64::from(bits / 8))
        .and_then(|n| n.checked_add(4096))
        .ok_or("WAV 字节数溢出")?;
    ensure(
        bytes <= u64::from(u32::MAX),
        "单个 WAV 将超出 RIFF 容量（含尾音，预留 4 KiB 文件头），请分段导出或降低采样率",
    )?;
    Ok(bytes.checked_mul(files).ok_or("分轨总字节数溢出")?)
}

#[cfg(windows)]
pub(super) fn free_bytes(parent: &Path) -> Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(
            path: *const u16,
            free: *mut u64,
            total: *mut u64,
            disk: *mut u64,
        ) -> i32;
    }
    let path = fs::canonicalize(parent)?
        .join("")
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect::<Vec<_>>();
    let mut free = 0;
    if unsafe {
        GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(free)
}

pub(super) fn verify_layout(doc:&serde_json::Value)->Result<()> {
    let files=doc["files"].as_array().ok_or("缺少分轨列表")?;
    if !doc["delivery"].is_null(){
        let receipt=&doc["delivery"];
        ensure(doc["preview_review_id"].is_null() && doc["spec"]["include_master"]==true
            && receipt["revision"]==doc["revision"] && receipt["review_id"].as_str().is_some_and(|s|!s.is_empty())
            && receipt["spec_id"].is_string() && receipt["spec_id"]==doc["spec_id"]
            && receipt["project_id"].is_string() && receipt["projection_id"].is_string() && receipt["projection_id"]==doc["projection_id"],
            "交付确认记录与分轨版本、规格或工程不一致")?;
    }
    let spec:RenderSpec=serde_json::from_value(doc["spec"].clone())?;
    let start=doc["start_frame"].as_u64().ok_or("缺少导出起点")?;
    let end=doc["end_frame_exclusive"].as_u64().ok_or("缺少导出终点")?;
    let tail=u32::try_from(doc["resolved_tail_ms"].as_u64().ok_or("缺少实际尾音")?)?;
    ensure(start<end && tail<=60000 && matches!(spec.sample_rate,44100|48000|88200|96000|176400|192000)
        && doc["spec_id"]==content_id("render",&serde_json::to_vec(&spec)?) && doc["channels"]==2
        && files.len()>1 && doc["file_count"]==files.len() && files[0]["track"].is_null()
        && files[0]["include_master"]==spec.include_master,"分轨清单不完整或导出规格已变更")?;
    let expected=export_frames(start,end,spec.sample_rate,tail)?;
    let mut taps=HashSet::new();
    for (i,file) in files.iter().enumerate(){
        let frames=file["frames"].as_u64().ok_or("缺少音频帧数")?;
        ensure(frames.abs_diff(expected)<=1 && file["frames"]==files[0]["frames"],"总混与分轨范围不一致")?;
        if i>0 {
            let tap:Stem=serde_json::from_value(file["tap"].clone())?;
            let track=file["track"].as_u64().ok_or("缺少分轨轨道")?;
            ensure(spec.stems.contains(&tap) && taps.insert((track,tap)) && file["include_master"]==false,"分轨重复或路由不符")?;
        }
    }
    Ok(())
}

fn manifest_path(path: &Path, stems: bool) -> PathBuf {
    if stems {
        path.join("manifest.json")
    } else {
        path.with_added_extension("manifest.json")
    }
}

// 两个目标分次替换，以不可变摘要判断进程中断时走到了哪一步。
#[derive(Serialize,Deserialize)]
struct Publication {
    manifest: (String,u64),
    audio: (String,u64),
    previous: Option<Vec<u8>>,
}

impl Publication {
    fn journal(path:&Path)->PathBuf {path.with_added_extension("barstride-publish.json")}

    fn rollback(&self,manifest:&Path)->Result<()> {
        use std::io::Write;
        if let Some(bytes)=&self.previous {
            crate::project::write_file(manifest,|out|{out.write_all(bytes)?;Ok(())})
        } else {
            Ok(fs::remove_file(manifest)?)
        }
    }

    fn recover(path:&Path)->Result<()> {
        use super::project_assets::file_digest;
        let journal=Self::journal(path);
        if !journal.try_exists()? {return Ok(());}
        let data:Self=serde_json::from_reader(fs::File::open(&journal)?)?;
        let manifest=manifest_path(path,false);
        if manifest.try_exists()? && file_digest(&manifest)?==data.manifest {
            if !path.try_exists()? || file_digest(path)?!=data.audio {
                data.rollback(&manifest)?;
            }
        } else {
            ensure(data.previous==if manifest.try_exists()? {Some(fs::read(&manifest)?)} else {None},
                "导出清单在中断后已被修改，请先核对文件")?;
        }
        fs::remove_file(journal)?;
        Ok(())
    }

    fn publish(path:&Path,audio:&Path,staged:&Path,overwrite:bool)->Result<()> {
        use super::project_assets::file_digest;
        let manifest=manifest_path(path,false);
        let journal=Self::journal(path);
        let data=Self{manifest:file_digest(staged)?,audio:file_digest(audio)?,
            previous:if overwrite && manifest.try_exists()? {Some(fs::read(&manifest)?)} else {None}};
        let mut pending=tempfile::NamedTempFile::new_in(path.parent().ok_or("缺少输出目录")?)?;
        serde_json::to_writer(&mut pending,&data)?;
        pending.as_file().sync_all()?;
        drop(pending.persist_noclobber(&journal)?);
        let publish = |source:&Path,target:&Path| -> Result<()> {
            if overwrite {
                fs::rename(source,target)?;
            } else {
                tempfile::TempPath::try_from_path(source.to_owned())?.persist_noclobber(target)?;
            }
            Ok(())
        };
        if let Err(error) = publish(staged,&manifest) {
            fs::remove_file(journal)?;
            return Err(error);
        }
        if let Err(error)=publish(audio,path) {
            ensure(file_digest(&manifest)?==data.manifest,"输出清单已被修改，请保留现场并检查文件")?;
            data.rollback(&manifest)?;
            fs::remove_file(journal)?;
            return Err(error);
        }
        fs::remove_file(journal)?;
        Ok(())
    }
}

impl ExportJob {
    pub(super) fn activity(&self)->serde_json::Value{
        serde_json::json!({"running":self.running,"progress":self.progress,"revision":self.revision,"error":self.error,
            "rendered_files":self.rendered_files,"reused_files":self.reused_files,"input_files":self.input_files,"queue":self.queue})
    }

    pub(super) fn export_wav(wb: &Workbench, output: &Path) -> Result<()> {
        Workbench::validate_wav_output(output)?;
        let mut job = Self::start(wb, output.to_owned(), RenderSpec::default(), false, true, None, None, None)?;
        while job.running {
            wb.engine.pump_messages();
            if let Err(error) = job.step(wb) {
                job.abort(&wb.engine, error.to_string());
                return Err(error);
            }
        }
        Ok(())
    }

    fn start(
        wb: &Workbench,
        path: PathBuf,
        mut spec: RenderSpec,
        stems: bool,
        overwrite: bool,
        bounce_track: Option<u32>,
        preview: Option<(&Song, String)>,
        mut delivery: Option<serde_json::Value>,
    ) -> Result<Self> {
        let path = std::path::absolute(path)?;
        let parent = path.parent().ok_or("请选择有效的输出目录")?;
        ensure(parent.is_dir(), "输出位置的上级目录不可用")?;
        let source = preview.as_ref().map_or(&wb.project, |(song,_)| *song);
        let format = spec.format.unwrap_or_else(|| {
            if !stems
                && path
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("flac"))
            {
                AudioFormat::Flac
            } else {
                AudioFormat::Wav
            }
        });
        spec.format = Some(format);
        let extension = format.extension();
        spec.check_tracks(source,stems)?;
        let options = spec.options(source)?;
        spec.end_tick = Some(options.end);
        let mut warnings = Vec::new();
        if stems {
            ensure(!path.try_exists()?, "请为分轨选择新目录")?;
            ensure(!spec.stems.is_empty(), "请选择分轨类型")?;
            warnings
                .push("分轨绕过主链，共享发送、侧链和非线性处理会使分轨之和与总混不同。".into());
        } else {
            ensure(
                path.extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
                    && !path.as_os_str().as_encoded_bytes().contains(&0),
                "文件扩展名与导出格式不符",
            )?;
            if bounce_track.is_none() {Publication::recover(&path)?;}
            ensure(
                overwrite || (!path.try_exists()? && !manifest_path(&path, false).try_exists()?),
                "音频或清单已存在，请确认覆盖",
            )?;
            spec.stems.clear();
        }
        let mut files = vec![FileEntry {
            file: if stems {
                format!("总混.{extension}")
            } else {
                path.file_name()
                    .ok_or("请填写音频文件名")?
                    .to_string_lossy()
                    .into_owned()
            },
            track: None,
            tap: None,
            include_master: spec.include_master,
            frames: 0, bytes:0, sha256:String::new(),
        }];
        let mut seen = HashSet::new();
        spec.stems.retain(|tap| seen.insert(*tap));
        for &tap in &spec.stems {
            let label = match tap {
                Stem::Isolated => "独奏",
                Stem::Dry => "干声",
                Stem::PreFader => "推子前",
                Stem::PostFader => "推子后",
                Stem::Bus => "总线",
            };
            let count = files.len();
            for track in &source.tracks {
                if !spec.includes(track,tap) {
                    continue;
                }
                let name = track
                    .name
                    .chars()
                    .filter(|ch| !ch.is_control() && !"<>:\"/\\|?*".contains(*ch))
                    .take(48)
                    .collect::<String>();
                files.push(FileEntry {
                    file: format!(
                        "{:03}-{label}-{}.{extension}",
                        track.id,
                        name.trim().trim_end_matches('.')
                    ),
                    track: Some(track.id),
                    tap: Some(tap),
                    include_master: false,
                    frames: 0, bytes:0, sha256:String::new(),
                });
            }
            if count == files.len() {
                warnings.push(format!("工程中没有可导出的{label}轨道"));
            }
        }
        ensure(!stems || files.len() > 1, "所选分轨类型没有可导出的轨道")?;
        let timing = source.timing();
        let start = timing.frame(options.start, spec.sample_rate);
        let end = timing.frame(options.end, spec.sample_rate);
        let check_size = |tail_ms| -> Result<()> {
            let frames = export_frames(start, end, spec.sample_rate, tail_ms)?;
            let bytes = wav_bytes(frames, spec.bits, files.len() as u64)?;
            #[cfg(windows)]
            ensure(bytes <= free_bytes(parent)?, &format!("输出目录剩余空间不足，WAV 共需约 {bytes} 字节"))?;
            Ok(())
        };
        // 自动尾音上界超限时，先核对无尾音的下界，再在首个渲染块前核对实际值。
        let resolve_size = format == AudioFormat::Wav && options.tail_ms == u32::MAX
            && check_size(60000).is_err();
        if resolve_size {
            check_size(0)?;
        } else if format == AudioFormat::Wav && options.tail_ms != u32::MAX {
            check_size(options.tail_ms)?;
        }
        let staged = tempfile::Builder::new()
            .prefix(".barstride-export-")
            .tempdir_in(parent)?;
        let mut source = source.clone();
        let mut source_project_id=None;
        // 冻结音频混合了尾音和后续新音。仅在离线副本里还原原轨，让引擎截断输入后计算衰减。
        if options.tail_ms != 0 && source.tracks.iter().any(|track| track.frozen.is_some()) {
            source_project_id=Some(content_id("project",&serde_json::to_vec(&source)?));
            for track in &mut source.tracks {
                track.frozen = None;
            }
            warnings.push("带尾音导出已从冻结轨的原始素材和效果链重新渲染。".into());
        }
        if let Some(track) = bounce_track {
            ensure(source.tracks.iter().any(|t| t.id == track), "未找到回轨来源")?;
            source = stem_song(&source, track, Stem::PostFader);
        }
        let mut pending = Pending {
            worker: None,
            reuse: None,
            inputs: wb.engine.render_inputs(&source)?,
            source,
            staged,
            stems,
            overwrite,
            index: 0,
            options,
        };
        // 先绑定实际渲染副本，再复核确认过的完整依赖。失败时还没有启动引擎任务。
        if let Some(receipt)=&mut delivery {
            receipt["projection_id"]=json!(content_id("project",&serde_json::to_vec(&pending.source)?));
            receipt["render_media_stamp"]=json!(super::workbench::MixJob::team_stamp(wb,&pending.source)?);
            if receipt["spec_id"]!=content_id("render",&serde_json::to_vec(&spec)?)
                || receipt["project_id"]!=content_id("project",&serde_json::to_vec(&wb.project)?)
                || receipt["media_stamp"]!=super::workbench::MixJob::team_stamp(wb,&wb.project)? {
                delivery=None;
                warnings.push("工程、依赖或导出规格与上次确认不同，本次不附原交付回执。".into());
            }
        }
        pending.worker=offline::Worker::start(&wb.engine,&pending.source,pending.staged.path().join(&files[0].file),&mut pending.options,files.len() as u64)?;
        if pending.worker.is_some() {warnings.push("含 VST3 的离线任务在独立进程中渲染。".into());}
        if pending.worker.is_none() && resolve_size && let Err(error) = check_size(pending.options.tail_ms) {
            wb.engine.cancel_wav_export();
            return Err(error);
        }
        if pending.worker.is_none() && matches!(spec.tail_ms, Tail::Automatic(_)) {
            warnings.push(format!(
                "自动保留 {} 毫秒尾音，最长 60 秒。按插件报告估算，内置混响按 5 秒、延迟按反馈衰减至 -80 dB 计算。",
                pending.options.tail_ms
            ));
        }
        Ok(Self {
            queue:None, transcription_solo:false, source_project_id,
            running: true,
            progress: 0.0,
            error: None,
            path,
            manifest: None,
            warnings,
            rendered_files: 1, reused_files: 0, input_files: pending.inputs.len(),
            revision: pending.source.revision,
            spec,
            files,
            delivery, preview_review_id:preview.map(|(_,id)|id), pending: Some(pending), bounce_track, bounce_clip: None,
        })
    }

    fn step(&mut self, wb: &Workbench) -> Result<()> {
        let engine=&wb.engine;
        let Some(pending) = &mut self.pending else {
            return Ok(());
        };
        let remaining = self.files.len()-pending.index-1;
        // 每次只复制有限字节，给桌面轮询和取消请求留出执行机会。
        if let Some(copy) = &mut pending.reuse {
            let chunk = copy.remaining.min(1024 * 1024);
            ensure(std::io::copy(&mut (&mut copy.input).take(chunk), &mut copy.output)? == chunk,
                "分轨复制未完成")?;
            copy.remaining -= chunk;
            if copy.remaining > 0 { return Ok(()); }
            copy.output.sync_all()?;
        }
        let reused = pending.reuse.take().map(|copy| copy.prior);
        let progress=if reused.is_some() {None} else if let Some(worker)=&mut pending.worker {
            worker.step(&mut pending.options)?
        } else {engine.step_wav_export()?};
        if let Some(progress) = progress {
            self.progress = (pending.index as f32 + progress) / self.files.len() as f32;
            return Ok(());
        }
        if pending.worker.take().is_some() && pending.index==0 && matches!(self.spec.tail_ms,Tail::Automatic(_)) {
            self.warnings.push(format!("自动保留 {} 毫秒尾音。",pending.options.tail_ms));
        }
        let folder = pending.staged.path();
        let current = &mut self.files[pending.index];
        // 设备断开或目录被整体换掉时，文件句柄仍可能有效。发布前再次核对路径与摘要。
        pending.inputs.clear();
        if let (Some(id),Some(tap)) = (current.track,current.tap) {
            engine.render_inputs(&stem_song(&pending.source,id,tap))?;
        } else {
            engine.render_inputs(&pending.source)?;
        }
        current.frames = inspect(&folder.join(&current.file), &self.spec)?;
        if self.bounce_track.is_none() {
            (current.sha256,current.bytes)=super::project_assets::file_digest(&folder.join(&current.file))?;
        }
        if let Some(i) = reused {
            ensure(self.files[pending.index].sha256 == self.files[i].sha256, "复用的分轨已变化，取消发布")?;
        }
        pending.index += 1;
        if let Some(next) = self.files.get(pending.index) {
            self.progress = pending.index as f32 / self.files.len() as f32;
            let song = stem_song(&pending.source, next.track.unwrap(), next.tap.unwrap());
            pending.options.include_master = 0;
            pending.inputs = engine.render_inputs(&song)?;
            // 同批、同轨、同一完整信号图才可复用。保留独立文件和前后两次输入检查。
            if !self.spec.dither && song.vst3_slots().next().is_none()
                && song.tracks.iter().all(|t| t.kind != TrackKind::Midi)
                && let Some((index, prior)) = self.files[..pending.index].iter().enumerate()
                    .find(|(_, old)| old.track == next.track && old.tap.is_some_and(|tap|
                        stem_song(&pending.source, next.track.unwrap(), tap) == song))
            {
                pending.reuse = Some(Reuse {
                    prior: index, remaining: prior.bytes,
                    input: fs::File::open(folder.join(&prior.file))?,
                    output: fs::File::create_new(folder.join(&next.file))?,
                });
                self.reused_files += 1;
            } else {
                pending.worker=offline::Worker::start(engine,&song,folder.join(&next.file),&mut pending.options,remaining as u64)?;
                self.rendered_files += 1;
                self.input_files += pending.inputs.len();
            }
            return Ok(());
        }
        let timing = pending.source.timing();
        let start = timing.frame(pending.options.start, self.spec.sample_rate);
        let end = timing.frame(pending.options.end, self.spec.sample_rate);
        let expected = export_frames(start, end, self.spec.sample_rate, pending.options.tail_ms)?;
        ensure(
            self.files.iter().all(|file| {
                file.frames == self.files[0].frames && file.frames.abs_diff(expected) <= 1
            }),
            "实际导出帧数与选区和尾音不符",
        )?;
        if self.bounce_track.is_some() {
            self.running = false;
            self.progress = 1.0;
            return Ok(());
        }
        if let Some(receipt)=&self.delivery {
            ensure(receipt["render_media_stamp"]==super::workbench::MixJob::team_stamp(wb,&pending.source)?,
                "交付期间素材、音色或插件已改变，本次未发布，请重新复核")?;
        }
        let projection_id=content_id("project",&serde_json::to_vec(&pending.source)?);
        let mut report = json!({
            "version":1,"revision":self.revision,"delivery":self.delivery,"preview_review_id":self.preview_review_id,
            "rendered_files":self.rendered_files,"reused_files":self.reused_files,"input_files":self.input_files,"file_count":self.files.len(),"spec":self.spec,"channels":2,"normalization":"none",
            "encoding":if self.spec.format == Some(AudioFormat::Flac) {"flac"} else if self.spec.bits == 32 {"float"} else {"pcm"},
            "source_project_id":self.source_project_id.as_ref().unwrap_or(&projection_id),
            "projection_id":projection_id,
            "spec_id":content_id("render",&serde_json::to_vec(&self.spec)?),
            "start_frame":start,"end_frame_exclusive":end,"resolved_tail_ms":pending.options.tail_ms,
            "transcription_solo":self.transcription_solo,
            "mix_tracks":pending.source.tracks.iter().map(|t|json!({"id":t.id,"name":t.name,
                "muted":t.mix.muted,"solo":t.mix.solo})).collect::<Vec<_>>(),
            "routing":pending.source.routing_view()["edges"], "files":self.files,"warnings":self.warnings
        });
        super::delivery::seal(&mut report)?;
        let staged = folder.join("manifest.json");
        let mut output = fs::File::create_new(&staged)?;
        serde_json::to_writer_pretty(&mut output, &report)?;
        output.sync_all()?;
        drop(output);
        let manifest = manifest_path(&self.path, pending.stems);
        if pending.stems {
            ensure(!self.path.try_exists()?, "分轨目录已存在，请选择新目录")?;
            let check=super::delivery::verify(folder)?;
            ensure(check["complete"]==true,"分轨文件在发布前发生变化，已取消交付")?;
            super::project_assets::publish_collection(folder,&self.path)?;
        } else {
            ensure(
                pending.overwrite || (!self.path.try_exists()? && !manifest.try_exists()?),
                "导出位置已有同名文件",
            )?;
            Publication::publish(&self.path,&folder.join(&self.files[0].file),&staged,pending.overwrite)?;
        }
        self.pending = None;
        self.running = false;
        self.progress = 1.0;
        self.manifest = Some(manifest);
        Ok(())
    }

    fn finish_bounce(&mut self, wb: &mut Workbench) -> Result<()> {
        let Some(track) = self.bounce_track.filter(|_| !self.running) else { return Ok(()); };
        ensure(self.revision == wb.project.revision && !wb.recording_pending() && !wb.stretch_processing(),
            "渲染期间工程已变更，请重新渲染回轨")?;
        let pending = self.pending.take().ok_or("回轨文件不可用")?;
        let file = pending.staged.path().join(&self.files[0].file);
        let (rate, frames) = wb.engine.read_wav(&file)?;
        ensure(rate == self.spec.sample_rate && frames == self.files[0].frames, "回轨文件格式或长度已变更")?;
        let mut song = wb.project.clone();
        let id = song.apply(super::song::Change::AddAudioTrack)?.ok_or("无法添加回轨")?;
        let target = song.track_mut(id)?;
        target.name = format!("回轨 · #{track}");
        target.mix.muted = true;
        target.mix.db = 0;
        let audio = super::song::AudioClip {
            file: self.files[0].file.clone(), start: self.spec.start_tick, source_frames: frames,
            frames, sample_rate: rate, ..Default::default()
        };
        let clip = song.apply(super::song::Change::AddAudioClip { track: id, clip: audio })?;
        let end = song.end();
        if let Some(track) = song.tracks.iter().find(|t| t.frozen.as_ref().is_some_and(|f| f.through < end)) {
            return Err(format!("回轨超出轨道 #{} 的冻结范围，请缩短范围或先解冻",track.id).into());
        }
        tempfile::TempPath::try_from_path(file)?.persist_noclobber(&self.path)?;
        let result = (|| -> Result<()> {
            super::project_assets::AssetScan::new(&wb.engine, &wb.path).update(&mut song, false);
            super::audio_plan::hash(&song, &self.files[0].file)?;
            wb.commit(song, super::workbench::History::New("将选区并轨".into()), false)
        })();
        if let Err(error) = result {
            let _ = fs::remove_file(&self.path);
            return Err(error);
        }
        self.bounce_clip = clip;
        Ok(())
    }

    fn abort(&mut self, engine: &Engine, message: String) {
        if self.pending.as_ref().is_none_or(|p|p.worker.is_none()) {engine.cancel_wav_export();}
        self.pending = None;
        self.running = false;
        self.error = Some(message);
    }
}

impl Workbench {
    pub(super) fn transcription_solo(&self)->bool {
        self.audition_solo && self.candidate.as_ref().is_some_and(|c|self.transcription_reference(c).is_some())
    }
}

impl StudioSession {
    pub(super) fn begin_bounce(&mut self, track: u32, mut spec: RenderSpec) -> Result<()> {
        ensure(!self.export_job.as_ref().is_some_and(|j| j.running) && !self.workbench.recording_pending()
            && !self.workbench.stretch_processing() && !self.separation.running(), "请先结束当前音频任务")?;
        ensure(spec.format != Some(AudioFormat::Flac), "渲染回轨仅支持 WAV")?;
        spec.include_master = false;
        spec.options(&self.workbench.project)?;
        ensure(self.workbench.project.tracks.iter().any(|t|t.id == track), "未找到回轨来源")?;
        self.persist_windows()?;
        let folder = self.workbench.path.with_extension("barstride-audio");
        fs::create_dir_all(&folder)?;
        let name = tempfile::Builder::new().prefix("import-").suffix(".part").rand_bytes(12).tempfile_in(folder)?;
        self.export_job = Some(ExportJob::start(&self.workbench, name.path().with_extension("wav"), spec, false, false, Some(track), None, None)?);
        Ok(())
    }

    pub(super) fn preview_candidate_file(&mut self, path:PathBuf, spec:RenderSpec, revision:u32, review_id:String, stems:bool) -> Result<()> {
        ensure(!self.export_job.as_ref().is_some_and(|j| j.running)
            && !self.workbench.recording_pending() && !self.separation.running(), "请先结束当前音频任务")?;
        self.workbench.check_review(Some(&review_id))?;
        ensure(revision==self.workbench.project.revision, "工程修订已变化，请重新审查")?;
        self.persist_windows()?;
        let wb = &self.workbench;
        wb.check_review(Some(&review_id))?;
        ensure(revision==wb.project.revision, "工程修订已变化，请重新审查")?;
        let draft = wb.candidate.as_ref().ok_or("请先恢复候选")?;
        ensure(draft.groups.iter().any(|g|g.enabled), "请启用要试听的改动")?;
        wb.check_candidate_sources(draft)?;
        let mut preview = wb.candidate_preview(draft)?;
        let isolated = wb.transcription_solo();
        ensure(!isolated || !stems, "请先退出复刻独听，再生成整套待审分轨")?;
        if isolated {
            let tracks = preview.tracks.iter().filter(|t| t.id >= wb.project.next_id).map(|t| t.id).collect();
            Workbench::isolate_tracks(&mut preview, &tracks);
        }
        let mut job = ExportJob::start(wb,path,spec,stems,false,None,Some((&preview,review_id)),None)?;
        job.transcription_solo=isolated;
        if isolated { job.warnings.push("仅导出复刻声部，未叠加原录音。".into()); }
        job.warnings.push("此文件为待审候选试听，尚未采纳到正式工程。".into());
        self.export_job=Some(job);
        Ok(())
    }

    pub(super) fn deliver_goal(&mut self,directory:PathBuf,spec:RenderSpec,revision:u32,review_id:String)->Result<()> {
        self.workbench.check_review(Some(&review_id))?;
        ensure(self.workbench.project.revision==revision,"工程修订已变化，请重新审查")?;
        self.persist_windows()?;
        let wb=&self.workbench;
        wb.check_review(Some(&review_id))?;
        ensure(wb.project.revision==revision && wb.autosave && !wb.recording_pending()
            && !self.export_job.as_ref().is_some_and(|j|j.running) && !self.conversations.busy(),
            "请在自动保存开启、工程修订一致且无录音或导出任务时确认")?;
        let owner=self.conversations.candidate_owner_mut(wb);
        ensure(owner.goal_review_open(),"请先打开 Goal 存档审查")?;
        let mut receipt=owner.delivery_receipt(wb.variant,&review_id)?;
        ensure(directory.is_absolute() && directory.parent().is_some_and(Path::is_dir) && !directory.try_exists()?,"交付需要新的绝对目录")?;
        let preview=wb.candidate_preview(wb.candidate.as_ref().ok_or("请先恢复候选")?)?;
        ensure(spec.include_master, "交付须包含主输出链")?;
        let (mut report, _locks) = preflight(wb, &preview, &spec, true)?;
        report["review_id"] = json!(review_id);
        let ready = report["ready"] == true;
        self.preflight = (!ready).then_some(report);
        ensure(ready, "交付预检发现缺件或未授权插件，未采纳候选")?;
        // 与 ExportJob 的分轨默认值保持一致。只有同一规格的重试沿用交付确认。
        let mut approved=spec.clone();
        approved.format.get_or_insert(AudioFormat::Wav);
        approved.end_tick=Some(approved.options(&preview)?.end);
        let mut seen=HashSet::new();
        approved.stems.retain(|tap|seen.insert(*tap));
        receipt["spec_id"]=json!(content_id("render",&serde_json::to_vec(&approved)?));
        let mut committed=preview;
        wb.prepare_commit(&mut committed,true)?;
        receipt["project_id"]=json!(content_id("project",&serde_json::to_vec(&committed)?));
        receipt["media_stamp"]=json!(super::workbench::MixJob::team_stamp(wb,&committed)?);
        owner.accept_goal(&mut self.workbench, Some(receipt))?;
        if let Err(e)=self.begin_render(directory,spec,true,false,false){
            self.export_job=None;
            return Err(format!("已采纳到修订 {}，交付未启动，请用 start_stems 重试。{e}",self.workbench.project.revision).into());
        }
        Ok(())
    }

    pub(super) fn begin_render(
        &mut self,
        path: PathBuf,
        spec: RenderSpec,
        stems: bool,
        overwrite: bool,
        wait: bool,
    ) -> Result<()> {
        ensure(
            !self.export_job.as_ref().is_some_and(|j| j.running),
            "已有导出任务",
        )?;
        self.persist_windows()?;
        let receipt = if stems && spec.include_master { self.conversations.approved_delivery(&self.workbench) } else { None };
        let job = ExportJob::start(&self.workbench, path, spec, stems, overwrite, None, None, receipt)?;
        self.export_job = Some(job);
        if wait {
            while self.export_job.as_ref().is_some_and(|j| j.running) {
                self.workbench.engine.pump_messages();
                self.poll_render();
            }
            if let Some(error) = self.export_job.as_ref().and_then(|j| j.error.clone()) {
                return Err(error.into());
            }
        }
        Ok(())
    }
    pub(super) fn begin_queue(&mut self,revision:u32,review_id:Option<String>,mut entries:Vec<QueueEntry>)->Result<()> {
        ensure((1..=32).contains(&entries.len()),"单队列支持 1–32 项")?;
        ensure(!self.export_job.as_ref().is_some_and(|job|job.running) && !self.workbench.recording_pending()
            && !self.separation.running() && !self.workbench.stretch_processing(),"请等待当前音频任务完成")?;
        self.persist_windows()?;
        let wb=&self.workbench;
        ensure(revision==wb.project.revision,"工程修订已变化，请重新建立队列")?;
        let preview=if let Some(id)=&review_id {
            wb.check_review(Some(id))?;
            let candidate=wb.candidate.as_ref().ok_or("没有待审候选")?;
            wb.check_candidate_sources(candidate)?;
            Some(wb.candidate_preview(candidate)?)
        } else {None};
        let source=preview.as_ref().unwrap_or(&wb.project);
        let transcription_solo=review_id.is_some() && wb.transcription_solo();
        ensure(!transcription_solo || !entries.iter().any(|entry|entry.stems),
            "请先退出复刻独听，再生成整套待审分轨")?;
        let mut paths=HashSet::new();
        for entry in &mut entries {
            let path=&entry.path;
            let parent=path.parent().ok_or("需要输出目录")?;
            ensure(path.is_absolute() && parent.is_dir(),"请填写已有本地目录内的绝对路径")?;
            let name=path.file_name().and_then(|n|n.to_str()).ok_or("无效输出名称")?;
            ensure(!name.ends_with([' ','.']) && !name.contains([':', '*','?','"','<','>','|']),"文件名含无效字符")?;
            let canonical=parent.canonicalize()?.join(name);
            ensure(paths.insert(canonical.to_string_lossy().to_lowercase()) && !path.try_exists()?,"输出已存在或队列路径重复")?;
            if entry.stems {
                ensure(entry.spec.stems.iter().any(|tap|source.tracks.iter().any(|t|stem_track(t,*tap))),"缺少可导出的分轨")?;
            } else {
                let extension=path.extension().and_then(|v|v.to_str()).unwrap_or_default();
                let format=entry.spec.format.unwrap_or_else(||if extension.eq_ignore_ascii_case("flac"){AudioFormat::Flac}else{AudioFormat::Wav});
                ensure(extension.eq_ignore_ascii_case(format.extension()),"输出扩展名和格式不一致")?;
                entry.spec.format=Some(format);
                ensure(paths.insert(manifest_path(&canonical,false).to_string_lossy().to_lowercase()) &&
                    !manifest_path(path,false).try_exists()?,"输出清单已存在或路径重复")?;
            }
            entry.spec.check_tracks(source,entry.stems)?;
            entry.spec.check_range(source).map_err(|e|format!("{} · {e}",path.display()))?;
        }
        let mut queue=Queue{transcription_solo,total:entries.len(),completed:vec![],failed:None,remaining:entries.into(),revision,review_id};
        let first=queue.remaining.pop_front().expect("非空队列");
        self.run_entry(&queue,first)?;
        self.export_job.as_mut().expect("已开始导出").queue=Some(queue);
        Ok(())
    }

    fn run_entry(&mut self,queue:&Queue,entry:QueueEntry)->Result<()> {
        self.persist_windows()?;
        ensure(queue.revision==self.workbench.project.revision,"工程变化，后续导出已停止")?;
        if let Some(id)=&queue.review_id {
            ensure(queue.transcription_solo==self.workbench.transcription_solo(),
                "复刻独听状态已改变，后续导出已停止")?;
            self.preview_candidate_file(entry.path,entry.spec,queue.revision,id.clone(),entry.stems)
        }else{
            self.begin_render(entry.path,entry.spec,entry.stems,false,false)
        }
    }

    pub(super) fn poll_render(&mut self) {
        if let Some(job) = self.export_job.as_mut().filter(|j| j.running)
            && let Err(error) = job.step(&self.workbench).and_then(|_| job.finish_bounce(&mut self.workbench))
        {
            job.abort(&self.workbench.engine, error.to_string());
        }
        let Some(job)=self.export_job.as_mut().filter(|job|!job.running) else{return};
        let Some(mut queue)=job.queue.take() else{return};
        if queue.failed.is_some() || queue.completed.len()==queue.total {
            job.queue=Some(queue);
            return;
        }
        if job.error.is_some() {
            queue.failed=Some(job.path.clone());
        }else{
            queue.completed.push(job.path.clone());
            if let Some(next)=queue.remaining.pop_front() {
                let path=next.path.clone();
                if let Err(error)=self.run_entry(&queue,next) {
                    queue.failed=Some(path);
                    if let Some(job)=&mut self.export_job {job.error=Some(error.to_string());}
                }
            }
        }
        if let Some(job)=&mut self.export_job {job.queue=Some(queue);}
    }
    pub(super) fn cancel_render(&mut self) {
        if let Some(job) = self.export_job.as_mut().filter(|j| j.running) {
            job.abort(&self.workbench.engine, "已取消导出".into());
        }
    }
}

#[cfg(all(test,barstride_local_verify))]
#[test]
fn queue_checks_late_wav_before_first_export() -> Result<()> {
    use super::{song::{Change,BuiltinInstrument},workbench::HOSTED_ENGINE_TEST};
    let _engine=HOSTED_ENGINE_TEST.lock().unwrap_or_else(|e|e.into_inner());
    let dir=tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
    let mut session=StudioSession::open_project(dir.path().join("队列.bar"),true)?;
    let song=&mut session.workbench.project;
    let track=song.add_track(BuiltinInstrument::Synth)?;
    let length=song.timing().tick_at_seconds(3000.);
    song.apply(Change::AddClip{track,start:0,length})?;
    let revision=song.revision;
    let first=dir.path().join("短.wav");
    let entries=serde_json::from_value(json!([
        {"path":first,"spec":{"end_tick":960}},
        {"path":dir.path().join("长.wav"),"spec":{"sample_rate":192000,"bits":32,"tail_ms":0}}
    ]))?;
    let error=session.begin_queue(revision,None,entries).unwrap_err().to_string();
    assert!(error.contains("RIFF") && error.contains("长.wav"),"{error}");
    assert!(!first.exists() && session.export_job.is_none());
    Ok(())
}

#[cfg(test)]
#[test]
fn bs_13_riff_boundaries() -> Result<()> {
    for bits in [16, 24, 32] {
        let limit = (u64::from(u32::MAX) - 4096) / (bits / 4) as u64;
        assert!(wav_bytes(limit - 1, bits, 1).is_ok());
        assert_eq!(wav_bytes(limit, bits, 3)?, 3 * wav_bytes(limit, bits, 1)?);
        assert!(wav_bytes(limit + 1, bits, 1).is_err());
        assert!(wav_bytes(export_frames(0, limit, 48000, 1)?, bits, 1).is_err());
    }
    assert!(wav_bytes(192000 * 3000, 32, 1).is_err());
    assert!(wav_bytes(u64::MAX, 32, 1).is_err());
    assert!(wav_bytes(1, 16, u64::MAX).is_err());
    assert!(export_frames(0, u64::MAX, 48000, 1).is_err());
    assert_eq!(export_frames(1, 4, 44100, 5)?, 224);
    Ok(())
}
