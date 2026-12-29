use std::{
    fs::File,
    io::{Read, Seek, Write},
    ops::Range,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::Arc,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{Engine, Song, Workbench, analysis};
use crate::project::{Result, ensure};
use crate::studio::{
    analysis::DifferenceMode,
    project_assets::{digest_bundle_with, digest_checked},
};

#[derive(Serialize, Deserialize)]
struct Request {
    original: Song,
    candidate: Song,
    assets: PathBuf,
    range: Range<u32>,
}

impl Request {
    fn start(&self) -> Result<u32> {
        let clock = self.original.timing();
        ensure(
            clock == self.candidate.timing(),
            "原版与候选的时间轴不同，无法对齐差分，请分别试听",
        )?;
        ensure(
            !self.range.is_empty() && self.range.end <= clock.end_tick(),
            "差分试听区间无效",
        )?;
        let start = clock.before_bar(clock.bar_at(self.range.start).saturating_sub(1));
        ensure(
            clock.seconds(self.range.end) - clock.seconds(start) <= 30.,
            "渲染文件含预卷最多 30 秒，请缩短范围",
        )?;
        Ok(start)
    }
}

fn dependencies<'a>(songs: impl IntoIterator<Item = &'a Song>, assets: &std::path::Path, factory: &std::path::Path) -> Vec<PathBuf> {
    let mut files = std::collections::BTreeSet::new();
    for song in songs {
        for track in &song.tracks {
            files.extend(
                track
                    .audio_clips
                    .iter()
                    .map(|clip| assets.join(&clip.file)),
            );
            files.extend(
                track
                    .drum_pads
                    .values()
                    .map(|pad| assets.join(&pad.file)),
            );
            if let Some(frozen) = &track.frozen {
                files.insert(assets.join(&frozen.audio.file));
            }
            if let Some(sfz) = &track.user_sfz {
                files.insert(assets.join(&sfz.sfz_bundle));
            }
            if let Some(entry) =
                crate::studio::instrument::track_profile(track).and_then(|p| p.sfz)
            {
                if let Some(folder) = crate::studio::instrument::factory_path(factory, entry).parent() {
                    files.insert(folder.to_owned());
                }
            }
        }
        files.extend(song.vst3_slots().map(|(_, _, path, _)| PathBuf::from(path)));
    }
    files.into_iter().collect()
}

fn fingerprint(files: &[PathBuf], stop: &Receiver<()>) -> Result<[u8; 32]> {
    let mut hash = Sha256::new();
    for path in files {
        ensure(
            matches!(stop.try_recv(), Err(TryRecvError::Empty)),
            "离线渲染已取消",
        )?;
        let check=||ensure(matches!(stop.try_recv(),Err(TryRecvError::Empty)),"离线渲染已取消");
        let read = |file:&std::path::Path| {
            ensure(std::fs::symlink_metadata(file)?.is_file(),"请选择普通素材文件")?;
            digest_checked(&mut std::fs::File::open(file)?,check)
        };
        let (digest, _) = if path.is_dir() {
            digest_bundle_with(path, read,check)
        } else {
            read(path)
        }
        .map_err(|e| format!("无法核验渲染依赖 {}：{e}", path.display()))?;
        hash.update(digest);
    }
    Ok(hash.finalize().into())
}

#[derive(Serialize, Deserialize)]
struct Side {
    #[serde(default)]
    team_review: Option<(bool, Option<Box<Song>>)>,
    mix: Option<(Vec<analysis::MixAnalysisRequest>, Option<String>, analysis::Calibration)>,
    song: Song,
    assets: PathBuf,
    range: Range<u32>,
}

fn mix_range(song: &Song, windows: &[analysis::MixAnalysisRequest], calibrating: bool) -> Result<Range<u32>> {
    ensure((1..=3).contains(&windows.len()), "除主窗口外最多再复核两个窗口")?;
    let timing = song.timing();
    for (i, w) in windows.iter().enumerate() {
        let range = w.range(song)?;
        if calibrating {
            ensure(timing.frame(range.end, 48000) - timing.frame(range.start, 48000) >= 19200,
                "校准窗口去掉预卷后至少需要 400 毫秒，请扩大选区")?;
        }
        ensure(!windows[..i].iter().any(|p| (p.first_bar, p.last_bar) == (w.first_bar, w.last_bar)),
            "混音测量窗口重复")?;
        let start = timing.before_bar(w.first_bar.saturating_sub(1));
        ensure(timing.seconds(range.end) - timing.seconds(start) <= 30.0,
            "每个测量窗口含预卷最多 30 秒，请缩短范围")?;
    }
    windows[0].range(song)
}

impl Side {
    fn render(self, timing: &mut Timing) -> Result<Vec<u8>> {
        self.song.validate()?;
        let clock = self.song.timing();
        if let Some((windows, _, plan)) = &self.mix {
            ensure(mix_range(&self.song, windows, !plan.tracks.is_empty())? == self.range, "测量选区与请求不一致")?;
        }
        ensure(
            !self.range.is_empty() && self.range.end <= clock.end_tick(),
            "离线渲染选区无效",
        )?;
        let start = clock.before_bar(clock.bar_at(self.range.start).saturating_sub(1));
        ensure(
            clock.seconds(self.range.end) - clock.seconds(start) <= 30.,
            "渲染文件含预卷最多 30 秒",
        )?;
        let folder = std::env::current_dir()?;
        let opened = Instant::now();
        // 仅为独立混音测量分配并行预算。差分已有双进程，插件和采样库保持串行。
        let threads = if self.mix.is_some() && can_parallelize(&self.song) {
            let available = std::thread::available_parallelism().map_or(1, |n| n.get());
            (available / 2).min(8).min(self.song.tracks.len()).max(1) as u32
        } else {
            1
        };
        let engine = Engine::open_render(&folder, self.assets, threads)?;
        timing.engine_open = micros(opened);
        if let Some((windows, projection, plan)) = self.mix {
            let mut measure = |song: &Song, req: analysis::MixAnalysisRequest| analysis::measure_with(
                &self.song, song, req, req.range(song)?, projection.as_deref(),
                |excerpt, song| {
                    let started = Instant::now();
                    let pcm = engine.render_measurement(song, &folder, excerpt.audio_start..excerpt.end);
                    let elapsed = micros(started);
                    timing.render += elapsed;
                    *timing.mix_renders.get_or_insert(0) += 1;
                    Ok((pcm?, elapsed / 1000))
                },
            );
            if plan.tracks.is_empty() {
                if let Some((listen, baseline)) = self.team_review {
                    let mut comparison = None;
                    if let Some(old) = &baseline {
                        old.validate()?;
                        ensure(windows.len() == 1 && mix_range(old, &windows, false)? == self.range, "同窗复测需要一对有效的测量选区")?;
                    }
                    let mut readings=vec![];
                    let mut audio=vec![];
                    let mut spare=3usize.saturating_sub(windows.len());
                    for w in windows{
                        let (data,pcm)=measure(&self.song,w)?;
                        let excerpts = if let Some(old) = &baseline {
                            let (prior, before) = measure(old, w)?;
                            let (info, clips) = data.team_pair(&pcm, (&prior, &before), &clock, listen, &mut audio)?;
                            comparison = Some(info);
                            clips
                        } else if listen {
                            let clips=data.team_excerpts(&pcm,&self.song.timing(),1+spare,&mut audio);
                            spare-=clips.len()-1;
                            clips
                        } else {vec![]};
                        let levels=&data.audio;
                        readings.push(serde_json::json!({"first_bar":w.first_bar,"last_bar":w.last_bar,
                            "measured_ticks":[data.start,data.end],"excerpts":excerpts,
                            "uncovered_ticks":[[data.start,data.end]],"true_peak_dbtp":levels.true_peak_dbtp,"integrated_lufs":levels.integrated_lufs,
                            "rms_dbfs":levels.rms_dbfs,"clipped_samples":levels.clipped_samples,"band_rms_dbfs":levels.band_rms_dbfs}));
                    }
                    return Ok(serde_json::to_vec(&serde_json::json!({"windows":readings,"comparison":comparison,"review_audio":(listen && !audio.is_empty()).then_some(audio)}))?);
                }
                if windows.len()==1 {return Ok(serde_json::to_vec(&measure(&self.song,windows[0])?.0)?);}
                let mut readings=Vec::new();
                for window in windows {
                    let (data,_) = measure(&self.song, window)?;
                    readings.push(serde_json::json!({"first_bar":window.first_bar,"last_bar":window.last_bar,
                        "true_peak_dbtp":data.audio.true_peak_dbtp,"integrated_lufs":data.audio.integrated_lufs}));
                }
                return Ok(serde_json::to_vec(&serde_json::json!({"windows":readings}))?);
            }
            return Ok(serde_json::to_vec(&analysis::calibrate(&self.song, &plan, &windows, measure)?)?);
        }
        let (pcm, stages) =
            analysis::verified_pcm(&engine, &folder, &self.song, start, self.range)?;
        [timing.render, timing.verify] = stages;
        let closing = Instant::now();
        drop(engine);
        timing.engine_close = micros(closing);
        Ok(pcm)
    }
}

fn micros(start: Instant) -> u64 {
    start.elapsed().as_micros() as u64
}

#[derive(Default, Serialize, Deserialize)]
struct Timing {
    parallel: bool,
    prepare: u64,
    spawn: u64,
    engine_open: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    mix_renders: Option<u64>,
    render: u64,
    verify: u64,
    subtract: u64,
    engine_close: u64,
    worker: u64,
    wait_overhead: u64,
    load: u64,
    projection: u64,
    total: u64,
}

// 子进程使用独立的 JUCE 消息线程及虚拟设备。只从匿名文件读取快照，不打开正式工程。
pub fn run_difference_worker() -> Result<()> {
    let start = Instant::now();
    let mut timing = Timing::default();
    let input = std::io::stdin();
    let result = serde_json::from_reader::<_, Side>(input.lock())
        .map_err(Into::into)
        .and_then(|r| r.render(&mut timing));
    timing.worker = micros(start);
    let mut output = std::io::stdout().lock();
    serde_json::to_writer(&mut output, &(result.is_ok(), timing))?;
    output.write_all(b"\n")?;
    match result {
        Ok(wav) => output.write_all(&wav)?,
        Err(error) => output.write_all(error.to_string().as_bytes())?,
    }
    Ok(())
}

// 包内任意文件发生变化后，旧通知永久失效。目录不支持通知时仍在后台校验完整内容。
pub(in crate::studio) struct BundleWatch(isize);

#[link(name = "kernel32")]
unsafe extern "system" {
    fn FindFirstChangeNotificationW(path: *const u16, subtree: i32, filter: u32) -> isize;
    fn FindCloseChangeNotification(handle: isize) -> i32;
    fn WaitForSingleObject(handle: isize, milliseconds: u32) -> u32;
}

impl BundleWatch {
    pub(in crate::studio) fn start(path: &std::path::Path) -> Option<Self> {
        use std::os::windows::ffi::OsStrExt;
        if !path.is_dir() {
            return None;
        }
        let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        // 文件名、目录名、属性、大小、写入时间与创建时间。
        let handle = unsafe { FindFirstChangeNotificationW(wide.as_ptr(), 1, 0x5f) };
        if handle == -1 {
            None
        } else {
            Some(Self(handle))
        }
    }
    pub(in crate::studio) fn unchanged(&self) -> bool {
        unsafe { WaitForSingleObject(self.0, 0) == 258 }
    }
}
impl Drop for BundleWatch {
    fn drop(&mut self) {
        unsafe {
            FindCloseChangeNotification(self.0);
        }
    }
}

struct Audio {
    watches: Option<Vec<BundleWatch>>,
    key: [u8; 32],
    fingerprint: [u8; 32],
    raw: Vec<u8>,
    enhanced: Vec<u8>,
    levels: serde_json::Value,
}

impl Audio {
    fn wav(&self, mode: DifferenceMode) -> &[u8] {
        match mode {
            DifferenceMode::Raw => &self.raw,
            DifferenceMode::Enhanced => &self.enhanced,
        }
    }
}

struct Job {
    key: [u8; 32],
    checking: bool,
    result: Receiver<std::result::Result<(Option<Timing>, Arc<Audio>), String>>,
    // 丢弃任务即断开通道，后台线程负责中止和回收工作进程。
    _cancel: mpsc::Sender<()>,
    started: Instant,
    autoplay: bool,
    paused: bool,
}

// 只有快照交给子进程。任务被取消、切换工程或关闭会话时，断开的通道会终止子进程。
pub(in crate::studio) struct MixJob {
    pub(in crate::studio) plan: analysis::Calibration,
    pub(in crate::studio) windows: Vec<analysis::MixAnalysisRequest>,
    pub(in crate::studio) reads: Vec<crate::studio::resource::EvidenceRef>,
    pub(in crate::studio) render_stats: (u64, u64),
    revision: u32,
    review: Option<String>,
    pub(in crate::studio) measured_stamp: Option<String>,
    result: Receiver<(std::result::Result<serde_json::Value, String>, (u64, u64), Option<String>)>,
    _cancel: mpsc::Sender<()>,
}

impl MixJob {
    pub(in crate::studio) fn team_stamp(wb:&Workbench,song:&Song)->Result<String>{
        let files=dependencies([song],&wb.path.with_extension("barstride-audio"),&wb.engine.factory_folder);
        Self::inputs_stamp(&files)
    }

    pub(in crate::studio) fn inputs_stamp(files:&[PathBuf])->Result<String>{
        let (_guard,stop)=mpsc::channel();
        Ok(format!("{:x?}",fingerprint(files,&stop)?))
    }

    pub(in crate::studio) fn start(
        wb: &Workbench,
        song: Song,
        windows: Vec<analysis::MixAnalysisRequest>,
        projection: Option<String>,
        version: Option<String>,
        plan: analysis::Calibration,
    ) -> Result<Self> {
        Self::launch(wb,song,windows,projection,version,plan,None)
    }

    pub(in crate::studio) fn start_team(wb:&Workbench,song:Song,windows:Vec<analysis::MixAnalysisRequest>,
        baseline:Option<Song>,listen:bool)->Result<Self>{
        Self::launch(wb,song,windows,None,None,Default::default(),Some((listen,baseline.map(Box::new))))
    }

    fn launch(wb:&Workbench,song:Song,windows:Vec<analysis::MixAnalysisRequest>,projection:Option<String>,
        version:Option<String>,plan:analysis::Calibration,team_review:Option<(bool, Option<Box<Song>>)>)->Result<Self>{
        wb.engine.require_plugins(&song)?;
        let range = mix_range(&song, &windows, !plan.tracks.is_empty())?;
        let review = wb.review_id()?;
        let assets = wb.path.with_extension("barstride-audio");
        let baseline = team_review.as_ref().and_then(|(_, song)| song.as_deref());
        if let Some(old) = baseline { wb.engine.require_plugins(old)?; }
        let files = dependencies(std::iter::once(&song).chain(baseline), &assets, &wb.engine.factory_folder);
        let side = serde_json::to_vec(&Side {
            team_review,
            song,
            assets: assets.clone(),
            range,
            mix: Some((windows.clone(), projection, plan.clone())),
        })?;
        let (send, result) = mpsc::channel();
        let (cancel, stop) = mpsc::channel();
        std::thread::Builder::new().name("mix-measurement".into()).spawn(move || {
            let mut stats = (0, 0);
            let mut stamp=None;
            let mut run = || -> Result<serde_json::Value> {
                let started = Instant::now();
                let before = fingerprint(&files, &stop)?;
                let (_, bytes) = Worker::start_bytes(&assets, &side)?.finish_counted(started, &stop, &mut stats)?;
                ensure(fingerprint(&files, &stop)? == before, "测量期间外部依赖已变化，请重试")?;
                stamp=Some(format!("{before:x?}"));
                let mut data: serde_json::Value = serde_json::from_slice(&bytes)?;
                if let Some(evidence) = data.get_mut("evidence") {
                    evidence["candidate_version"] = serde_json::json!(version);
                } else {
                    data["renders"] = stats.0.into();
                    data["render_ms"] = stats.1.into();
                }
                Ok(data)
            };
            let _ = send.send((run().map_err(|e| e.to_string()), stats, stamp));
        })?;
        Ok(Self { revision: wb.project.revision, review, plan, windows, reads: vec![], render_stats: (0, 0), measured_stamp:None, result, _cancel: cancel })
    }

    pub(in crate::studio) fn poll(&mut self, wb: &Workbench) -> Option<Result<serde_json::Value>> {
        let (result, stats, stamp) = match self.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => return Some(Err("混音测量任务中断".into())),
        };
        self.render_stats = stats;
        self.measured_stamp=stamp;
        Some((|| {
            if wb.project.revision != self.revision || wb.review_id()? != self.review {
                return Err(crate::studio::tool_contract::fault("STALE_CONTEXT", "snapshot", "测量期间工程或候选已变化，请刷新"));
            }
            result.map_err(Into::into)
        })())
    }
}

struct Worker {
    child: Child,
    output: File,
    _scratch: tempfile::TempDir,
}

impl Worker {
    fn start(side: Side) -> Result<Self> {
        Self::start_bytes(&side.assets, &serde_json::to_vec(&side)?)
    }

    fn start_bytes(assets: &std::path::Path, bytes: &[u8]) -> Result<Self> {
        let scratch = tempfile::tempdir_in(assets.parent().ok_or("工程缺少目录")?)?;
        let mut input = tempfile::tempfile_in(scratch.path())?;
        input.write_all(bytes)?;
        input.rewind()?;
        let output = tempfile::tempfile_in(scratch.path())?;
        let child = Command::new(std::env::current_exe()?)
            .arg("--barstride-difference")
            .current_dir(scratch.path())
            .stdin(input)
            .stdout(output.try_clone()?)
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000)
            .spawn()?;
        Ok(Self {
            child,
            output,
            _scratch: scratch,
        })
    }

    fn finish(self, started: Instant, stop: &Receiver<()>) -> Result<(Timing, Vec<u8>)> {
        self.finish_counted(started, stop, &mut (0, 0))
    }

    fn finish_counted(mut self, started: Instant, stop: &Receiver<()>, stats: &mut (u64, u64)) -> Result<(Timing, Vec<u8>)> {
        while self.child.try_wait()?.is_none() {
            ensure(
                started.elapsed() < Duration::from_secs(90),
                "离线渲染超时，请缩短选区",
            )?;
            ensure(
                matches!(
                    stop.recv_timeout(Duration::from_millis(10)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ),
                "已取消离线渲染",
            )?;
        }
        ensure(
            self.child.wait()?.success(),
            "离线渲染进程异常退出，请检查插件",
        )?;
        self.output.rewind()?;
        let mut reader = std::io::BufReader::new(&self.output);
        let mut line = String::new();
        std::io::BufRead::read_line(&mut reader, &mut line)?;
        let (ok, timing): (bool, Timing) = serde_json::from_str(&line)?;
        // 失败也可能已经渲染了若干次。先保留子进程计数，再处理错误与过期回执。
        *stats = (timing.mix_renders.unwrap_or_default(), timing.render / 1000);
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes)?;
        if !ok {
            return Err(String::from_utf8_lossy(&bytes).into_owned().into());
        }
        Ok((timing, bytes))
    }
}

fn can_parallelize(song: &Song) -> bool {
    use crate::studio::song::BuiltinInstrument::{DrumKit, Synth};
    song.vst3_slots().next().is_none() && song.tracks.iter().all(|t| {
        t.user_sfz.is_none() && t.drum_pads.is_empty() && matches!(t.builtin_instrument, Synth | DrumKit)
    })
}

fn run_pair(
    bytes: Vec<u8>,
    started: Instant,
    stop: Receiver<()>,
    key: [u8; 32],
    files: Vec<PathBuf>,
    cached: Option<Arc<Audio>>,
) -> Result<(Option<Timing>, Arc<Audio>)> {
    let watches = files
        .iter()
        .map(|path|BundleWatch::start(path))
        .collect::<Option<Vec<_>>>();
    let before = fingerprint(&files, &stop)?;
    if let Some(audio) = cached
        && audio.fingerprint == before
    {
        return Ok((None, audio));
    }
    let request: Request = serde_json::from_slice(&bytes)?;
    let prepare = micros(started);
    let start = request.start()?;
    let clock = request.original.timing();
    let origin = clock.frame(start, 48000);
    let frame = |tick| (clock.frame(tick, 48000) - origin) as usize;
    let window = frame(request.range.start)..frame(request.range.end);
    // 不并发加载外部插件或大型采样库，避免双重占用和共享外部状态。
    let parallel = std::thread::available_parallelism().is_ok_and(|n| n.get() >= 4)
        && [&request.original, &request.candidate].iter()
            .all(|song| song.tracks.len() <= 8 && can_parallelize(song));
    let first = Worker::start(Side {
        team_review:None,
        mix: None,
        song: request.original,
        assets: request.assets.clone(),
        range: request.range.clone(),
    })?;
    let second = Side {
        team_review:None,
        mix: None,
        song: request.candidate,
        assets: request.assets,
        range: request.range,
    };
    let (a, b, spawn) = if parallel {
        let second = Worker::start(second)?;
        let spawn = micros(started) - prepare;
        (
            first.finish(started, &stop)?,
            second.finish(started, &stop)?,
            spawn,
        )
    } else {
        let spawn = micros(started) - prepare;
        let a = first.finish(started, &stop)?;
        let next = Instant::now();
        let second = Worker::start(second)?;
        let spawn = spawn + micros(next);
        (a, second.finish(started, &stop)?, spawn)
    };
    let ((a_time, a), (b_time, b)) = (a, b);
    let subtract = Instant::now();
    let span = window.start..window.end.min(a.len() / 8);
    let (enhanced, levels) = analysis::subtract(&a, &b, span.clone(), DifferenceMode::Enhanced)?;
    ensure(!enhanced.is_empty(), "试听区间内原版与候选声音相同")?;
    let (raw, _) = analysis::subtract(&a, &b, span, DifferenceMode::Raw)?;
    let subtract = micros(subtract);
    ensure(
        fingerprint(&files, &stop)? == before,
        "差分渲染期间外部依赖已变化，请重试",
    )?;
    // 并行耗时按较慢的工作进程统计，串行耗时累加。
    let mut timing = if parallel {
        if a_time.worker > b_time.worker {
            a_time
        } else {
            b_time
        }
    } else {
        Timing {
            engine_open: a_time.engine_open + b_time.engine_open,
            engine_close: a_time.engine_close + b_time.engine_close,
            render: a_time.render + b_time.render,
            verify: a_time.verify + b_time.verify,
            worker: a_time.worker + b_time.worker,
            ..Default::default()
        }
    };
    timing.parallel = parallel;
    timing.prepare = prepare;
    timing.spawn = spawn;
    timing.subtract = subtract;
    timing.total = micros(started);
    Ok((
        Some(timing),
        Arc::new(Audio {
            key,
            fingerprint: before,
            watches,
            raw,
            enhanced,
            levels,
        }),
    ))
}

impl Drop for Worker {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[derive(Default)]
pub(in crate::studio) struct Difference {
    timing: Option<Timing>,
    last_hit_us: Option<u64>,
    job: Option<Job>,
    // 单窗口，30 秒双声道 Float32 原始差分和 PCM16 增强副本合计不超过 16.5 MiB。
    cache: Option<Arc<Audio>>,
    mode: DifferenceMode,
    error: Option<String>,
    renders: u64,
    hits: u64,
}

impl Difference {
    pub(in crate::studio) fn running(&self) -> bool {
        self.job.is_some()
    }

    pub(in crate::studio) fn status(&self) -> serde_json::Value {
        serde_json::json!({
            "mode":self.mode,
            "levels":self.cache.as_ref().map(|a|serde_json::json!({
                "peak_dbfs":a.levels["peak_dbfs"],"rms_dbfs":a.levels["rms_dbfs"],
                "audition_gain_db":if self.mode==DifferenceMode::Raw {serde_json::json!(0)}else{a.levels["audition_gain_db"].clone()}
            })),
            "timing_us": self.timing, "last_hit_us": self.last_hit_us,
            "running": self.running(), "autoplay": self.job.as_ref().is_some_and(|job| job.autoplay),
            "cached": self.cache.is_some(), "renders": self.renders, "hits": self.hits, "error": self.error,
        })
    }

    pub(in crate::studio) fn cancel(&mut self) {
        self.job = None;
        self.error = None;
    }

    pub(super) fn invalidate(&mut self) {
        self.cancel();
        self.cache = None;
        self.timing = None;
        self.last_hit_us = None;
    }

    pub(in crate::studio) fn background(&mut self) {
        if let Some(job) = &mut self.job {
            job.autoplay = false;
        }
        self.error = None;
    }
}

impl Workbench {
    fn difference_request(&self) -> Result<(Request, Vec<u8>, [u8; 32])> {
        let (mut candidate, solo, range) = self.audition_selection()?;
        let original = self.original_audition(&solo)?;
        if !solo.is_empty() {
            Self::isolate_tracks(&mut candidate, &solo);
        }
        // 子进程仅接收已按主进程恢复清单验证的投影，不重新探测或扩大范围。
        self.engine.require_plugins(&original)?;
        self.engine.require_plugins(&candidate)?;
        let request = Request {
            original,
            candidate,
            range,
            assets: self.path.with_extension("barstride-audio"),
        };
        let bytes = serde_json::to_vec(&request)?;
        let key = Sha256::digest(&bytes).into();
        Ok((request, bytes, key))
    }

    pub(in crate::studio) fn audition_difference(&mut self, mode: DifferenceMode) -> Result<()> {
        let previous = self.difference.mode;
        self.difference.mode = mode;
        let result = self.request_difference(false);
        if result.is_err() {
            self.difference.mode = previous;
        }
        result
    }

    pub(super) fn wants_difference(&self) -> bool {
        self.difference.job.as_ref().is_some_and(|job| job.autoplay)
            || self.audition.as_ref().is_some_and(|a| a.difference)
    }

    pub(super) fn retarget_difference(&mut self) -> Result<()> {
        let paused = self
            .difference
            .job
            .as_ref()
            .map_or_else(|| self.engine.status().playing == 0, |job| job.paused);
        self.request_difference(paused)
    }

    fn request_difference(&mut self, paused: bool) -> Result<()> {
        let started = Instant::now();
        let (request, bytes, key) = self.difference_request()?;
        let start = request.start()?;
        self.difference.error = None;
        if let Some(job) = &mut self.difference.job
            && job.key == key
        {
            job.autoplay = true;
            job.paused = paused;
            return Ok(());
        }
        let files = dependencies([&request.original, &request.candidate], &request.assets, &self.engine.factory_folder);
        let cached = self.difference.cache.clone().filter(|a| a.key == key);
        if let Some(audio) = &cached
            && audio.watches.as_ref().is_some_and(|list| {
                list.len() == files.len() && list.iter().all(BundleWatch::unchanged)
            })
        {
            self.play_difference(
                audio.wav(self.difference.mode),
                start,
                request.range,
                paused,
            )?;
            self.difference.hits += 1;
            self.difference.last_hit_us = Some(micros(started));
            return Ok(());
        }
        self.difference.invalidate();
        if self.audition.as_ref().is_some_and(|a| a.difference) {
            self.stop(None)?;
        }
        let checking = cached.is_some();
        let (tx, result) = mpsc::channel();
        let (cancel, stop) = mpsc::channel();
        std::thread::Builder::new()
            .name("difference".into())
            .spawn(move || {
                let _ = tx.send(
                    run_pair(bytes, started, stop, key, files, cached).map_err(|e| e.to_string()),
                );
            })?;
        self.difference.job = Some(Job {
            key,
            checking,
            result,
            _cancel: cancel,
            started,
            autoplay: true,
            paused,
        });
        if !checking {
            self.difference.renders += 1;
        }
        Ok(())
    }

    pub(in crate::studio) fn poll_difference(&mut self) {
        if let Err(error) = self.finish_difference() {
            self.difference.cancel();
            self.difference.error = Some(error.to_string());
        }
    }

    fn finish_difference(&mut self) -> Result<()> {
        let Some(job) = &mut self.difference.job else {
            return Ok(());
        };
        let (timing, audio) = match job.result.try_recv() {
            Ok(result) => result?,
            Err(TryRecvError::Empty) => return Ok(()),
            Err(TryRecvError::Disconnected) => return Err("差分任务意外终止".into()),
        };
        let job = self.difference.job.take().expect("差分任务存在");
        let hit = timing.is_none();
        if job.checking && !hit {
            self.difference.renders += 1;
        }
        let mut timing = timing.unwrap_or_default();
        timing.wait_overhead = micros(job.started).saturating_sub(timing.total);
        let load = Instant::now();
        let (request, _, key) = self.difference_request()?;
        ensure(key == job.key, "差分渲染期间素材或工程已变化，请重新试听")?;

        timing.load += micros(load);
        let projecting = Instant::now();
        if job.autoplay && self.recording.is_none() && !self.stretch_processing() {
            let start = request.start()?;
            self.play_difference(
                audio.wav(self.difference.mode),
                start,
                request.range,
                job.paused,
            )?;
        }
        self.difference.cache = Some(audio);
        if hit {
            self.difference.hits += 1;

            self.difference.last_hit_us = Some(micros(job.started));
            return Ok(());
        }
        timing.projection = micros(projecting);
        timing.total = micros(job.started);
        self.difference.timing = Some(timing);
        Ok(())
    }
}
