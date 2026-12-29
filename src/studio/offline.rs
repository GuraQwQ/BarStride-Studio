//! 独立进程承载文件渲染、虚拟回调诊断和实时试听。只传递经授权的插件身份。
use super::*;
use std::{
    io::Write,
    os::windows::process::CommandExt,
    process::{Child, Command},
    time::{Duration, Instant},
};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq)]
enum Mode {
    File,
    Probe,
    Listen,
    Virtual,
}

#[derive(schemars::JsonSchema, Deserialize, Clone, PartialEq)]
pub struct Slot {
    track: u32,
    slot: u32,
    path: String,
    revision: u32,
}

#[derive(Serialize, Deserialize)]
struct Request {
    source: Song,
    assets: PathBuf,
    options: RenderOptions,
    flac: bool,
    files: u64,
    mode: Mode,
    device: Option<crate::studio::devices::DeviceConfig>,
    isolated: Vec<(u32, u32)>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct SlotRequest {
    key: String,
    path: String,
    uid: String,
    state: Option<String>,
    parameters: Vec<[u32; 2]>,
    lanes: Vec<u32>,
}

#[derive(Serialize, Deserialize)]
enum Work {
    Graph(Box<Request>),
    Slot(SlotRequest),
}

struct SlotWorker {
    input: fs::File,
    sequence: u64,
    parameter_sent: u32,
    reloading: Option<Instant>,
    child: Child,
    track: u32,
    slot: u32,
    last_progress: Instant,
    routed: bool,
    load_error: Option<&'static str>,
}
impl SlotWorker {
    fn spawn(folder: &Path, input: &mut fs::File) -> Result<Child> {
        input.rewind()?;
        Ok(Command::new(worker_executable()?)
            .arg("--barstride-offline")
            .current_dir(folder)
            .stdin(input.try_clone()?)
            .stdout(std::process::Stdio::null())
            .creation_flags(0x0800_0000)
            .spawn()?)
    }

    fn adjust(&mut self, engine:&Engine, folder:&Path)->Result<()> {
        let path=folder.join(format!("parameter-{}-{}.json",self.track,self.slot));
        let file=match fs::File::open(path) {
            Ok(f)=>f, Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(()), Err(e)=>return Err(e.into())
        };
        let (generation,seq,id,value):(u32,u32,u32,u32)=serde_json::from_reader(file.take(128))?;
        if u64::from(generation)==self.sequence && seq>self.parameter_sent {
            engine.slot_adjust(self.track,self.slot,generation,seq,id,value)?;
            self.parameter_sent=seq;
        }
        Ok(())
    }

    fn poll_restart(&mut self, engine: &Engine, folder: &Path) -> Result<()> {
        let Ok(file) = fs::File::open(folder.join(format!("restart-{}-{}.json", self.track, self.slot))) else {
            return Ok(());
        };
        let seq: u64 = serde_json::from_reader(file.take(64))?;
        if seq != self.sequence + 1 {
            return Ok(());
        }
        if self.child.try_wait()?.is_none() {
            if let Err(e) = self.child.kill()
                && self.child.try_wait()?.is_none()
            {
                return Err(e.into());
            }
            return Ok(());
        }
        engine.reset_slot_worker(self.track,self.slot)?;
        self.sequence = seq;
        self.parameter_sent=0;
        self.child = Self::spawn(folder, &mut self.input)?;
        self.load_error=None;
        self.reloading = Some(Instant::now());
        Ok(())
    }
}

impl Drop for SlotWorker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn monitor(path: &Path) -> Result<()> {
    let lease = fs::File::open(path)?;
    ensure(listener_present(&lease), "工作台连接已断开")?;
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(250));
            if !listener_present(&lease) {
                std::process::exit(1);
            }
        }
    });
    Ok(())
}

fn worker_executable() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    #[cfg(test)]
    let exe = exe.parent().and_then(Path::parent).ok_or("未找到测试版 CLI")?.join("barstride.exe");
    Ok(exe)
}

fn slot_automation(song: &Song, track: u32, slot: u32) -> Result<Vec<u32>> {
    let automation = if track == 0 {
        &song.master_automation
    } else {
        &song.tracks.iter().find(|t| t.id == track).ok_or("未找到目标轨道")?.automation
    };
    let mut ids: Vec<_> = automation.iter().filter(|a| a.effect_id.unwrap_or(0) == slot).map(|a| a.parameter).collect();
    ids.sort_unstable();
    Ok(ids)
}

#[test]
fn isolation_automation_is_scoped_to_the_requested_slot() -> Result<()> {
    use crate::studio::song::{AutomationLane, Change};
    let mut song = Song::empty();
    let track = song.apply(Change::AddTrack)?.unwrap();
    let lane = |effect_id: Option<u32>, parameter| AutomationLane {
        instrument: effect_id.is_none(), effect_id, parameter, points: vec![],
    };
    song.track_mut(track)?.automation = vec![lane(None, 7), lane(Some(2), 7), lane(None, 3)];
    song.master_automation = vec![lane(Some(3), 11)];
    assert_eq!(slot_automation(&song, track, 0)?, [3, 7]);
    assert_eq!(slot_automation(&song, track, 2)?, [7]);
    assert_eq!(slot_automation(&song, 0, 3)?, [11]);
    assert!(slot_automation(&song, track, 3)?.is_empty());
    Ok(())
}

fn extract_slot(song: &mut Song, track: u32, slot: u32) -> Result<SlotRequest> {
    let ids = slot_automation(song, track, slot)?;
    if slot==0 {
        let t=song.track_mut(track)?;
        ensure(t.frozen.is_none(), "请先解除乐器冻结")?;
        let path=t.instrument.clone().ok_or("缺少外部乐器")?;
        let uid=t.instrument_uid.clone().filter(|s|!s.is_empty()).ok_or("隔离乐器缺少类标识")?;
        let mut parameters=Vec::new();
        t.plugin_parameters.retain(|p|{
            if !p.instrument {return true;}
            parameters.push([p.parameter,p.value]); false
        });
        return Ok(SlotRequest{ key:String::new(),path,uid,state:t.instrument_state.take(),parameters,lanes:ids });
    }
    let (effects, params, lanes) = if track == 0 {
        (
            &mut song.master_effects,
            &mut song.master_parameters,
            &song.master_mix_automation,
        )
    } else {
        let t = song.track_mut(track)?;
        ensure(t.frozen.is_none(), "隔离槽不适用于冻结轨")?;
        (
            &mut t.effects,
            &mut t.plugin_parameters,
            &t.mix_automation,
        )
    };
    let fx = effects
        .iter_mut()
        .find(|fx| fx.id == slot)
        .ok_or("找不到隔离效果")?;
    ensure(
        fx.sidechain.is_none()
            && !lanes
                .iter()
                .any(|a| a.target == (ParamTarget::Bypass { effect_id: slot })),
        "隔离槽暂不支持侧链或旁通自动化",
    )?;
    let crate::studio::song::EffectSource::Vst3 {
        path,
        class_uid: Some(uid),
    } = &fx.source
    else {
        return Err("需要授权且类标识有效的 VST3 效果".into());
    };
    ensure(!uid.is_empty(), "隔离效果缺少类标识")?;
    let mut parameters = Vec::new();
    params.retain(|p| {
        if p.effect_id != Some(slot) {
            return true;
        }
        parameters.push([p.parameter, p.value]);
        false
    });
    Ok(SlotRequest {
        key: String::new(),
        path: path.clone(),
        uid: uid.clone(),
        state: fx.state.take(),
        parameters,
        lanes: ids,
    })
}

fn start_slot(
    engine: &Engine,
    mut req: SlotRequest,
    folder: &Path,
    track: u32,
    slot: u32,
    allow_dry: bool,
) -> Result<SlotWorker> {
    req.key = engine.slot_create(track, slot, &req.lanes)?;
    let mut input = tempfile::tempfile_in(folder)?;
    serde_json::to_writer(&mut input, &Work::Slot(req))?;
    let child = SlotWorker::spawn(folder, &mut input)?;
    let mut worker = SlotWorker {
        input,
        sequence: 0,
        parameter_sent:0,
        reloading: None,
        child,
        track,slot,last_progress:Instant::now(),routed:false,load_error:None,
    };
    let start = Instant::now();
    while !engine.slot_ready(track,slot)? {
        ensure(!folder.join("stop-slot").is_file(),"已取消隔离槽加载")?;
        let failed=if worker.child.try_wait()?.is_some(){
            Some("隔离槽加载失败，请核对单声道或双声道布局、可自动化参数和插件状态")
        } else if start.elapsed()>=Duration::from_secs(15){
            worker.child.kill()?;
            worker.child.wait()?;
            Some("隔离槽加载超时")
        } else {None};
        if let Some(reason)=failed {
            ensure(allow_dry,reason)?;
            worker.load_error=Some(reason);
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(worker)
}

// 工作台持有子进程和租约。只有播放副本移走参数，保存和离线导出保留原始插件状态。
pub(in crate::studio) struct LiveSlot {
    worker: std::cell::RefCell<SlotWorker>,
    request: SlotRequest,
    _lease: fs::File,
    _folder: tempfile::TempDir,
}

impl LiveSlot {
    pub(in crate::studio) fn start(engine: &Engine, song: &Song, track: u32, slot: u32) -> Result<Self> {
        let request = extract_slot(&mut song.clone(), track, slot)?;
        let folder = tempfile::Builder::new().prefix(".barstride-worker-")
            .tempdir_in(engine.asset_folder.parent().ok_or("工程缺少目录")?)?;
        let lease = fs::File::create_new(folder.path().join("slot-owner"))?;
        lease.try_lock()?;
        let worker = start_slot(engine, request.clone(), folder.path(), track, slot, false)?;
        Ok(Self { worker: worker.into(), request, _lease: lease, _folder: folder })
    }

    pub(in crate::studio) fn project(&self, song: &mut Song, track: u32, slot: u32) -> Result<()> {
        ensure(extract_slot(song, track, slot)? == self.request,
            "隔离插件的身份、状态或参数已变更，请停止播放并重新授权该槽")
    }

    pub(in crate::studio) fn report(&self, stats: &mut serde_json::Value) -> Result<()> {
        let mut worker = self.worker.borrow_mut();
        let processed = stats["processed"].as_u64().unwrap_or_default();
        if processed != worker.sequence || stats["sent"] == stats["processed"] {
            worker.sequence = processed;
            worker.last_progress = Instant::now();
        }
        stats["status"] = json!(if worker.child.try_wait()?.is_some() {
            stats["worker_ready"] = json!(0);
            "exited"
        } else if stats["device_mismatch"] == 1 {
            "device_mismatch"
        } else if stats["latency_exceeded"] == true {
            "latency_exceeded"
        } else if worker.last_progress.elapsed() > Duration::from_millis(500) {
            "stalled"
        } else {
            "active"
        });
        Ok(())
    }
}

pub fn run_export_worker() -> Result<()> {
    let job: Work = serde_json::from_reader(std::io::stdin().lock())?;
    let Request {
        mut source,
        assets,
        mut options,
        flac,
        files,
        mode,
        device,
        isolated,
    } = match job {
        Work::Graph(req) => *req,
        Work::Slot(req) => {
            let folder = std::env::current_dir()?;
            ensure(
                folder
                    .file_name()
                    .is_some_and(|s| s.to_string_lossy().starts_with(".barstride-worker-")),
                "隔离槽目录无效",
            )?;
            monitor(&folder.join("slot-owner"))?;
            let engine = Engine::open_engine(&folder, folder.clone(), 1, Some(folder.clone()))?;
            return engine.slot_run(
                &req.key,
                &req.path,
                &req.uid,
                req.state.as_deref(),
                &req.parameters,
            );
        }
    };
    let folder = std::env::current_dir()?;
    ensure(
        folder
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with(".barstride-worker-")),
        "离线任务目录无效",
    )?;
    let file = folder.join(if flac { "audio.flac" } else { "audio.wav" });
    ensure(
        !file.try_exists()?
            && options.sample_rate > 0
            && options.start < options.end
            && options.end <= source.timing().end_tick(),
        "离线任务范围无效",
    )?;
    if matches!(mode, Mode::Listen | Mode::Virtual) {
        monitor(&folder.join("listener"))?;
    }
    let engine = Engine::open_engine(
        &folder,
        assets,
        u32::from(mode != Mode::Listen),
        Some(folder.clone()),
    )?;
    let _lease = if isolated.is_empty() {None} else {
        let lease=fs::File::create_new(folder.join("slot-owner"))?;
        lease.try_lock()?;
        Some(lease)
    };
    let mut slots=Vec::new();
    let allow_dry=mode==Mode::Virtual && isolated.len()>1;
    for (track,slot) in isolated {
        slots.push(start_slot(&engine,extract_slot(&mut source,track,slot)?,&folder,track,slot,allow_dry)?);
        // 逐槽加载的时限独立计算，主图建好前也要向宿主回报进度。
        writeln!(fs::OpenOptions::new().create(true).append(true).open(folder.join("progress"))?,"loaded {track} {slot}")?;
    }
    ensure(!allow_dry || slots.iter().any(|s|s.load_error.is_none()),"全部隔离槽加载失败，请核对插件")?;
    let _inputs = engine.render_inputs(&source)?;
    if mode != Mode::File {
        ensure(
            (mode == Mode::Listen) == device.is_some(),
            "试听设备信息不完整",
        )?;
        return probe_graph(
            &engine,
            &source,
            &folder,
            options.start,
            device,
            mode == Mode::Virtual,
            slots,
        );
    }
    engine.start_render(&source, &file, &mut options)?;
    if !flac {
        let t = source.timing();
        let frames = export_frames(
            t.frame(options.start, options.sample_rate),
            t.frame(options.end, options.sample_rate),
            options.sample_rate,
            options.tail_ms,
        )?;
        let bytes = wav_bytes(frames, options.bits, files)?;
        ensure(bytes <= free_bytes(&folder)?, "输出目录空间不足")?;
    }
    let mut report = fs::File::create_new(folder.join("progress"))?;
    let mut last = -1.0;
    let mut heartbeat = Instant::now();
    loop {
        engine.pump_messages();
        let step = engine.step_wav_export()?;
        let progress = step.unwrap_or(1.);
        if step.is_none()
            || progress - last >= 0.02
            || heartbeat.elapsed() >= Duration::from_secs(5)
        {
            heartbeat = Instant::now();
            writeln!(report, "{} {}", options.tail_ms, progress)?;
            report.flush()?;
            last = progress;
        }
        if step.is_none() {
            break;
        }
    }
    Ok(())
}

pub(in crate::studio) fn check_plugins(
    engine: &Engine,
    source: &Song,
    options: &RenderOptions,
) -> Result<()> {
    let active = |track: u32| {
        if track == 0 {
            options.include_master != 0
        } else {
            source
                .tracks
                .iter()
                .any(|t| t.id == track && t.frozen.is_none())
        }
    };
    if let Some((t, s, _)) = engine.skipped_plugins(source).find(|(t, _, _)| active(*t)) {
        return Err(format!("安全模式已跳过轨道 #{t} 插件槽 #{s}，请恢复后再导出").into());
    }
    for (track, slot, path, _) in source.vst3_slots().filter(|(t, _, _, _)| active(*t)) {
        ensure(
            Path::new(path).exists(),
            &format!("轨道 #{track} 插件槽 #{slot} 缺少 VST3 文件"),
        )?;
    }
    Ok(())
}

fn listener_present(file: &fs::File) -> bool {
    matches!(file.try_lock(), Err(std::fs::TryLockError::WouldBlock))
}

fn probe_graph(
    engine: &Engine,
    song: &Song,
    folder: &Path,
    start: u32,
    device: Option<crate::studio::devices::DeviceConfig>,
    virtual_transport: bool,
    mut isolated: Vec<SlotWorker>,
) -> Result<()> {
    engine.set_project(song)?;
    let latencies = || -> Result<Vec<_>> {
        song.vst3_slots()
            .filter(|(_, _, _, uid)| uid.is_some())
            .filter(|(id, _, _, _)| {
                *id == 0
                    || song
                        .tracks
                        .iter()
                        .any(|t| t.id == *id && t.frozen.is_none())
            })
            .map(|(track, slot, _, _)| {
                let info = engine.plugin_info(track, slot)?;
                ensure(info["missing"] == false, "探测工程缺少插件")?;
                ensure(
                    info["unavailableParameters"]
                        .as_array()
                        .is_some_and(Vec::is_empty),
                    &format!("轨道 #{track} 槽 #{slot} 的 VST3 参数已不可用"),
                )?;
                Ok((
                    track,
                    slot,
                    if info["isolation"].is_object() {
                        if info["isolation"]["worker_ready"]==1 {info["isolation"]["slot_latency"].as_i64().ok_or("插件未回报延迟")?}
                        else {-1}
                    } else {info["latencySamples"].as_i64().ok_or("插件未回报延迟")?},
                ))
            })
            .collect()
    };
    engine.pump_messages();
    engine.set_loop(None)?;
    let mut previous = latencies()?;
    if let Some(wanted) = &device {
        ensure(
            engine.devices.status().is_none_or(|d| d.error.is_empty()),
            "隔离试听无法恢复音频设备，请检查独占占用",
        )?;
        let actual = engine.devices.inspect(None)?;
        ensure(
            actual.error.is_empty()
                && actual.active.as_ref().is_some_and(|d| {
                    d.driver == wanted.driver
                        && d.output == wanted.output
                        && d.output_channels == wanted.output_channels
                        && d.sample_rate == wanted.sample_rate
                }),
            "隔离试听的输出设备与工作台不一致",
        )?;
        ensure(
            listener_present(&fs::File::open(folder.join("listener"))?),
            "工作台连接已断开",
        )?;
    }
    engine.play(true, Some(f64::from(start)))?;
    let mut changes = Vec::new();
    let fallback: Vec<_> = song
        .tracks
        .iter()
        .filter_map(|t| {
            engine
                .instrument_fallback(t.id)
                .map(|p| json!({"track":t.id,"instrument":p.id}))
        })
        .collect();
    let mut peak = 0.0f32;
    let mut right_peak = 0.0f32;
    let mut max_us = 0u128;
    let mut overruns = 0u32;

    // 定位回执随走带进度一同返回，避免 Windows 上替换正被读取的回执文件。
    let acknowledged = std::cell::Cell::new(0u64);
    let mut origin = start;
    let timing = song.timing();
    let mut pending: Option<(u64, u32, Instant)> = None;
    let tolerance = device.as_ref().map_or(0.03, |d| {
        f64::from(d.buffer_size.max(1)) / f64::from(d.sample_rate.max(1)) + 0.025
    });
    let seek = |pending: &mut Option<(u64, u32, Instant)>| -> Result<Option<u32>> {
        // Tracktion 把定位排到下一音频块，不能把旧位置视为回跳后的进度。
        if let Some((sequence, tick, sent)) = *pending {
            let elapsed = sent.elapsed().as_secs_f64();
            ensure(elapsed < 5., "隔离播放头未完成定位")?;
            let delta = timing.seconds(engine.status().tick as u32) - timing.seconds(tick);
            if delta >= 0. && delta <= elapsed + tolerance && elapsed >= tolerance {
                acknowledged.set(sequence);
                *pending = None;
                return Ok(Some(tick));
            }
            return Ok(None);
        }
        let mut file = match fs::File::open(folder.join("seek")) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        // 每个请求由一个写端追加。只采纳最后一个以换行结束的完整记录。
        let len=file.metadata()?.len();
        file.seek(std::io::SeekFrom::Start(len.saturating_sub(128)))?;
        let mut buf=String::new();
        file.take(256).read_to_string(&mut buf)?;
        let Some(line)=buf.rsplit_once('\n').and_then(|(rows,_)|rows.lines().last()) else {return Ok(None)};
        let (sequence,tick):(u64,u32)=serde_json::from_str(line)?;
        if sequence<=acknowledged.get(){return Ok(None);}
        ensure(tick < song.end(), "隔离播放头超出工程")?;
        engine.seek(f64::from(tick))?;
        *pending = Some((sequence, tick, Instant::now()));
        Ok(None)
    };
    if let Some(device) = device {
        // 试听只使用当前修订，独立设备由子进程持有。父进程异常消失后不继续播放。
        let mut progress = fs::File::create_new(folder.join("progress"))?;
        let mut last = start as f64;
        let mut moved = Instant::now();
        let mut heartbeat = Instant::now();
        let mut devices_checked = Instant::now();
        loop {
            engine.pump_messages();
            if let Some(tick) = seek(&mut pending)? {
                origin = tick;
                last = f64::from(tick);
                moved = Instant::now();
            }
            if pending.is_some() {
                std::thread::sleep(Duration::from_millis(12));
                continue;
            }
            let state = engine.status();
            ensure(
                state.device_ready != 0,
                "隔离试听无法打开音频设备，请检查独占占用",
            )?;
            if state.tick > last {
                last = state.tick;
                moved = Instant::now();
            }
            if state.playing == 0 || state.tick >= song.end() as f64 {
                break;
            }
            ensure(moved.elapsed() < Duration::from_secs(5), "隔离播放头未推进")?;
            if heartbeat.elapsed() >= Duration::from_millis(100) {
                if devices_checked.elapsed() >= Duration::from_secs(5) {
                    let actual = engine.devices.inspect(None)?;
                    ensure(
                        actual.error.is_empty()
                            && actual.active.is_some_and(|d| {
                                d.driver == device.driver
                                    && d.output == device.output
                                    && d.output_channels == device.output_channels
                                    && d.sample_rate == device.sample_rate
                            }),
                        "隔离试听输出设备已变化，请确认设备后重启试听",
                    )?;
                    devices_checked = Instant::now();
                }
                let now = latencies()?;
                writeln!(
                    progress,
                    "{} {} {} {}",
                    state.tick,
                    now.iter().map(|v| v.2).max().unwrap_or(0),
                    changes.len(),acknowledged.get()
                )?;
                if now != previous {
                    if changes.len() < 64 {
                        changes.push(json!({"tick":state.tick,"before":previous,"after":now}));
                    }
                    previous = now;
                }
                heartbeat = Instant::now();
            }
            std::thread::sleep(Duration::from_millis(12));
        }
        engine.play(false, None)?;
        ensure(
            last > origin as f64
                && timing.seconds(song.end()) - timing.seconds(last as u32) <= tolerance,
            "隔离试听在工程结束前中断，请检查设备和插件",
        )?;
        serde_json::to_writer(
            fs::File::create_new(folder.join("probe.json"))?,
            &json!({"state":"ready","audible":true,"seek_ack":acknowledged,"revision":song.revision,"final_tick":last,"latencies":previous,"changes":changes,"fallback":fallback}),
        )?;
        return Ok(());
    }
    // 复用 JUCE HostedAudioDeviceInterface 的 48 kHz、256 帧回调。子进程不占用物理设备。
    let mut progress = fs::OpenOptions::new().create(true).append(true).open(folder.join("progress"))?;
    let mut last = origin as f64;
    let mut moved = Instant::now();
    let mut blocks = 0;
    let mut readings=vec![serde_json::Value::Null;isolated.len()];
    let mut deadline=Instant::now();
    let period = Duration::from_secs_f64(256. / 48000.);
    let mut pacing_misses = 0u64;
    let mut max_lag = 0u128;
    for index in 0..if virtual_transport { u64::MAX } else { 375u64 } {
        // 主图退出前先回收它持有的效果进程，避免关闭后仍占用工作目录。
        if !isolated.is_empty() && index % 4 == 0 && folder.join("stop-slot").is_file() {
            return Ok(());
        }
        blocks = index + 1;
        let (rms, right, nanos) = engine.hosted_block();
        let elapsed = Duration::from_nanos(nanos);
        ensure(rms.is_finite() && right.is_finite(), "播放图返回非有限电平")?;
        right_peak = right_peak.max(right);
        peak = peak.max(rms);
        overruns += u32::from(elapsed.as_nanos() * 48000 > 256_000_000_000);
        max_us = max_us.max(elapsed.as_micros());
        engine.pump_messages();
        if index % 16 == 0 || (!virtual_transport && index == 374) {
            if (virtual_transport || index < 374)
                && let Some(tick) = seek(&mut pending)?
            {
                origin = tick;
                last = tick as f64;
                moved = Instant::now();
            }
            let now = latencies()?;
            if now != previous {
                if changes.len() < 64 {
                    changes.push(json!({"block":index,"before":previous,"after":now}));
                }
                previous = now;
            }
            for (worker, isolation) in isolated.iter_mut().zip(&mut readings) {
                let restart_error = if virtual_transport {
                    worker.poll_restart(engine, folder).err()
                } else {
                    None
                };
                let mut stats = engine.plugin_info(worker.track,worker.slot)?["isolation"].clone();
                if virtual_transport && stats["worker_ready"]==1 && let Err(e)=worker.adjust(engine,folder) {
                    stats["parameter_error"]=json!(e.to_string());
                }
                let wet=stats["wet_frames"].as_u64().unwrap_or_default();
                let dry=stats["dry_frames"].as_u64().unwrap_or_default();
                stats["dry_ratio"]=json!((wet+dry>0).then(||dry as f64/(wet+dry) as f64));
                stats["load_error"]=json!(worker.load_error);
                stats["track"]=json!(worker.track);
                stats["slot"]=json!(worker.slot);
                if stats["worker_ready"] == 1 {
                    worker.reloading = None;
                }
                if stats["processed"] != isolation["processed"]
                    || stats["sent"] == stats["processed"]
                {
                    worker.last_progress = Instant::now();
                }
                stats["max_callback_us"] = json!(max_us);
                stats["pacing_misses"] = json!(pacing_misses);
                stats["max_lag_us"] = json!(max_lag);
                stats["status"] = json!(if restart_error.is_some() {
                    "restart_failed"
                } else if worker.child.try_wait()?.is_some() {
                    "exited"
                } else if let Some(started) = worker.reloading {
                    if started.elapsed() > Duration::from_secs(15) {
                        "stalled"
                    } else {
                        "loading"
                    }
                } else if stats["latency_exceeded"] == true {
                    "latency_exceeded"
                } else if worker.last_progress.elapsed() > Duration::from_millis(500) {
                    "stalled"
                } else {
                    "active"
                });
                worker.routed |= stats["sent"].as_u64().is_some_and(|n|n>0) || stats["dry_frames"].as_u64().is_some_and(|n|n>0);
                *isolation = stats;
            }
            {
                let state = engine.status();
                if pending.is_none() {
                    if state.tick > last {
                        last = state.tick;
                        moved = Instant::now();
                    }
                    ensure(moved.elapsed() < Duration::from_secs(5), "隔离播放头未推进")?;
                }
                writeln!(
                    progress,
                    "{} {} {} {} {}",
                    state.tick,
                    previous.iter().map(|v| v.2).max().unwrap_or(0),
                    changes.len(),acknowledged.get(),
                    json!(readings)
                )?;
                if virtual_transport && pending.is_none()
                    && (state.tick >= song.end() as f64 || (index > 0 && state.playing == 0))
                {
                    break;
                }
            }
        }
        // 虚拟设备被系统抢占后不突发补跑一串回调。保留实际落后量，音频帧仍逐块处理。
        deadline += period;
        let now = Instant::now();
        if now > deadline {
            pacing_misses += 1;
            max_lag = max_lag.max(now.duration_since(deadline).as_micros());
            deadline = now;
        } else {
            std::thread::sleep(deadline - now);
        }
    }
    let final_tick = if virtual_transport {
        last
    } else {
        engine.status().tick
    };
    ensure(
        !virtual_transport
            || timing.seconds(song.end()) - timing.seconds(final_tick as u32) <= tolerance,
        "虚拟走带提前停止",
    )?;
    ensure(
        final_tick > f64::from(origin),
        "播放图未推进，请检查设备和工程范围",
    )?;
    engine.play(false, None)?;
    ensure(isolated.iter().all(|w|w.routed),"音频未流经所有隔离槽")?;
    let degraded=readings.iter().any(|s|s["status"]!="active" || s["processed"]==0 || s["dry_frames"]!=0 || s["midi_lost"].as_u64().unwrap_or(0)>0);
    let reply = json!({"state":if degraded {"degraded"} else {"ready"},"isolation":readings.first(),"isolations":readings,"seek_ack":acknowledged,"final_tick":final_tick,"revision":song.revision,"blocks":blocks,"frames_per_block":256,"sample_rate":48000,
        "max_left_rms":peak,"max_right_rms":right_peak,"fallback":fallback,"silent":peak==0. && right_peak==0.,"max_callback_us":max_us,"overruns":overruns,"latencies":previous,"changes":changes});
    serde_json::to_writer(fs::File::create_new(folder.join("probe.json"))?, &reply)?;
    Ok(())
}

#[derive(Default)]
pub(crate) struct Probe {
    permits: Vec<Slot>,
    worker: Option<(Worker, RenderOptions)>,
    pub status: serde_json::Value,
}
impl Probe {
    pub fn start(
        &mut self,
        wb: &Workbench,
        at: u32,
        audible: bool,
        bridge: bool,
        authorize: Option<Slot>,
        bypass: Option<Slot>,
        isolate: bool,
        additional: Vec<Slot>,
    ) -> Result<()> {
        ensure(additional.is_empty() || (isolate && bridge && additional.len()<=3),"同时隔离 2–4 个插件需要连续虚拟诊断")?;
        let mut permits=Vec::new();
        let mut isolated=Vec::new();
        if isolate {
            ensure(!audible && authorize.is_some() && bypass.is_none(),"虚拟隔离需要逐槽授权")?;
            for slot in authorize.iter().cloned().chain(additional) {
                ensure(slot.revision==wb.project.revision && !isolated.contains(&(slot.track,slot.slot))
                    && wb.project.vst3_slots().any(|(t,s,p,id)|t==slot.track && s==slot.slot && p==slot.path && id.is_some_and(|id|!id.is_empty())),
                    "请为虚拟走带逐一指定当前工程中未重复的 VST3 插件槽")?;
                isolated.push((slot.track,slot.slot));
                permits.push(slot);
            }
        }
        ensure(
            self.worker.is_none() && at < wb.project.end(),
            "请先结束探测并选择工程内的起点",
        )?;
        let mut view;
        let mut bypassed = None;
        let song = if let Some(slot) = bypass {
            ensure(
                authorize.is_none()
                    && (slot.track == 0
                        || wb
                            .project
                            .tracks
                            .iter()
                            .any(|t| t.id == slot.track && t.frozen.is_none()))
                    && slot.slot != 0
                    && slot.revision == wb.project.revision
                    && wb
                        .project
                        .vst3_slots()
                        .any(|(t, s, p, _)| t == slot.track && s == slot.slot && p == slot.path),
                "请核对本次临时旁通的效果槽、路径和版本",
            )?;
            view = wb.project.clone();
            view.apply(crate::studio::song::Change::RemoveEffect {
                track: slot.track,
                effect_id: slot.slot,
            })?;
            view.validate()?;
            bypassed = Some([slot.track, slot.slot]);
            &view
        } else {
            &wb.project
        };
        let mut options = RenderSpec::window(at, wb.project.end(), false);
        let worker = Worker::start_mode(
            &wb.engine,
            song,
            wb.path.clone(),
            &mut options,
            1,
            if audible {
                Mode::Listen
            } else if bridge {
                Mode::Virtual
            } else {
                Mode::Probe
            },
            authorize,
            bypassed.is_some(),
            isolated.clone(),
        )?
        .ok_or("隔离进程未启动")?;
        let probe_id=worker.folder.path().file_name().and_then(|s|s.to_str()).ok_or("缺少诊断标识")?.to_owned();
        self.permits=permits;
        self.worker = Some((worker, options));
        self.status = json!({"state":"running","probe_id":probe_id,"isolated_slot":isolated.first(),"isolations":[],"audible":audible,"bridge":bridge,"tick":at,"bypassed":bypassed,"revision":wb.project.revision});
        Ok(())
    }
    pub fn adjust(&mut self,wb:&Workbench,slot:Slot,probe_id:&str,generation:u32,parameter:u32,value:u32)->Result<()> {
        let index=self.permits.iter().position(|s|s==&slot).ok_or("槽未授权")?;
        let row=&self.status["isolations"][index];
        ensure(self.bridged() && self.status["probe_id"]==probe_id && slot.revision==wb.project.revision && value<=1_000_000
            && row["restart_ack"]==generation && row["restarts"].as_u64().unwrap_or_default()==u64::from(generation)
            && matches!(row["status"].as_str(),Some("active"|"latency_exceeded")),"请核对诊断槽的状态、代次与参数范围")?;
        ensure(!slot_automation(&wb.project, slot.track, slot.slot)?.contains(&parameter),
            "该参数正由自动化曲线控制，请选择其他参数进行诊断")?;
        let seq=u32::try_from(row["parameter_ack"].as_u64().ok_or("缺少参数回执")?)?;
        ensure(row["parameter_sequence"].as_u64().unwrap_or_default()==u64::from(seq),"请等待上一次参数回执")?;
        let next=seq.checked_add(1).ok_or("请重新启动诊断")?;
        let (worker,_)=self.worker.as_ref().ok_or("隔离播放已结束")?;
        let path=worker.folder.path().join(format!("parameter-{}-{}.json",slot.track,slot.slot));
        crate::project::write_file(&path,|f|{serde_json::to_writer(f,&(generation,next,parameter,value))?; Ok(())})?;
        self.status["isolations"][index]["parameter_sequence"]=json!(next);
        Self::primary(&mut self.status);
        Ok(())
    }

    pub fn restart(&mut self, wb: &Workbench, slot: Slot,probe_id:&str,generation:u32) -> Result<()> {
        let index=self.permits.iter().position(|s|s==&slot).ok_or("槽未授权")?;
        let row=&self.status["isolations"][index];
        ensure(self.bridged() && self.status["probe_id"]==probe_id && row["restart_ack"]==generation && slot.revision==wb.project.revision
            && matches!(row["status"].as_str(),Some("stalled"|"exited"|"latency_exceeded"|"restart_failed")),
            "请检查故障槽、授权和工程修订")?;
        let count=row["restarts"].as_u64().unwrap_or_default();
        ensure(row["restart_ack"].as_u64()==Some(count),"上次重启仍在执行")?;
        let (worker,_) = self.worker.as_ref().ok_or("隔离播放已结束")?;
        let path=worker.folder.path().join(format!("restart-{}-{}.json",slot.track,slot.slot));
        crate::project::write_file(&path,|f| {serde_json::to_writer(f,&(count+1))?; Ok(())})?;
        let mut failure=row.clone();
        failure.as_object_mut().unwrap().remove("last_failure");
        let row=&mut self.status["isolations"][index];
        row["prior_dry_frames"]=failure["dry_frames"].clone();
        row["last_failure"]=failure;
        row["restarts"]=json!(count+1);
        Self::primary(&mut self.status);
        Ok(())
    }

    fn primary(status:&mut serde_json::Value) {
        if let Some(first)=status["isolations"].get(0).cloned() {
            for key in ["restarts","prior_dry_frames","last_failure"] {
                if let Some(value)=first.get(key) {status[key]=value.clone();}
            }
            status["isolation"]=first;
        }
    }

    fn readings(status:&mut serde_json::Value,mut rows:serde_json::Value){
        if let Some(values)=rows.as_array_mut(){
            for (i,row) in values.iter_mut().enumerate(){
                let prior=&status["isolations"][i];
                if prior["restart_ack"]==row["restart_ack"] && let Some(seq)=prior.get("parameter_sequence") {
                    row["parameter_sequence"]=seq.clone();
                }
                for key in ["restarts","prior_dry_frames","last_failure"] {
                    if let Some(value)=status["isolations"][i].get(key){row[key]=value.clone();}
                }
            }
            status["isolations"]=rows;
            Self::primary(status);
        }
    }

    pub fn seek(&mut self, wb: &Workbench, tick: u32) -> Result<()> {
        let (worker, _) = self.worker.as_ref().ok_or("隔离播放已结束")?;
        ensure(
            self.status["revision"] == wb.project.revision && tick < wb.project.end(),
            "请核对工程版本和定位范围",
        )?;
        let sequence = self.status["seek_sequence"].as_u64().unwrap_or(0) + 1;
        let mut f=fs::OpenOptions::new().create(true).append(true).open(worker.folder.path().join("seek"))?;
        f.write_all(format!("[{sequence},{tick}]\n").as_bytes())?;
        self.status["seek_sequence"] = json!(sequence);
        self.status["seek_tick"] = json!(tick);
        Ok(())
    }

    pub fn cancel(&mut self) {
        if self.worker.take().is_some() {
            self.status = json!({"state":"cancelled"});
        }
    }
    pub fn bridged(&self) -> bool {
        self.worker.is_some() && self.status["bridge"] == true
    }
    pub fn listening(&self) -> bool {
        self.worker.is_some() && self.status["audible"] == true
    }

    pub fn poll(&mut self, revision: u32) {
        if self.worker.is_some() && self.status["revision"] != revision {
            self.cancel();
            return;
        }
        let Some((worker, options)) = &mut self.worker else {
            return;
        };
        {
            let path = worker.folder.path().join("progress");
            if let Ok(mut f) = fs::File::open(path)
                && let Ok(meta) = f.metadata()
            {
                let mut buf=Vec::new();
                if f.seek(std::io::SeekFrom::Start(meta.len().saturating_sub(32768))).is_ok()
                    && f.take(65536).read_to_end(&mut buf).is_ok()
                    && let Some(line)=buf.rsplit(|&b|b==b'\n').nth(1)
                    && let Ok(row)=std::str::from_utf8(line)
                {
                    let mut fields = row.splitn(5,' ');
                    if let (Some(tick), Some(peak), Some(count)) = (
                        fields.next().and_then(|v| v.parse::<f64>().ok()),
                        fields.next().and_then(|v| v.parse::<i64>().ok()),
                        fields.next().and_then(|v| v.parse::<u32>().ok()),
                    ) {
                        self.status["tick"] = json!(tick);
                        self.status["max_slot_latency"] = json!(peak);
                        self.status["latency_changes"] = json!(count);
                        if let Some(ack)=fields.next().and_then(|n|n.parse::<u64>().ok()) { self.status["seek_ack"]=json!(ack); }
                        if let Some(data) = fields
                            .next()
                            .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
                        {
                            Self::readings(&mut self.status,data);
                        }
                    }
                }
            }
        }
        self.status = match worker.step(options).and_then(|p| {
            if p.is_some() {
                return Ok(None);
            }
            let file = fs::File::open(worker.folder.path().join("probe.json"))?;
            Ok(Some(serde_json::from_reader::<_, serde_json::Value>(
                file.take(1024 * 1024),
            )?))
        }) {
            Ok(None) => return,
            Ok(Some(v))
                if self.status["seek_sequence"].as_u64().unwrap_or(0)
                    > v["seek_ack"].as_u64().unwrap_or(0) =>
            {
                json!({"state":"error","error":"隔离播放在定位生效前结束"})
            }
            Ok(Some(mut v)) => {
                let mut stats=self.status.clone();
                Self::readings(&mut stats,v["isolations"].take());
                let rows=stats["isolations"].as_array().map(Vec::as_slice).unwrap_or_default();
                if rows.iter().any(|s|s["restarts"].as_u64().unwrap_or_default()>s["restart_ack"].as_u64().unwrap_or_default()){
                    v["state"]=json!("error");
                    v["error"]=json!("隔离播放在效果重启生效前结束");
                }else if rows.iter().any(|s|s["parameter_sequence"].as_u64().unwrap_or_default()>s["parameter_ack"].as_u64().unwrap_or_default()){
                    v["state"]=json!("error");
                    v["error"]=json!("隔离播放结束时仍有未回执的参数调整");
                }else if rows.iter().any(|s|s["restarts"].as_u64().unwrap_or_default()>0 || s["parameter_rejected"].as_u64().unwrap_or_default()>0){
                    v["state"]=json!("degraded");
                }
                v["isolated_slot"]=self.status["isolated_slot"].clone();
                v["isolations"]=stats["isolations"].take();
                Self::primary(&mut v);
                v
            }
            Err(e) => json!({"state":"error","error":e.to_string()}),
        };
        self.worker = None;
    }
}

pub(in crate::studio) struct Worker {
    child: Child,
    error: fs::File,
    folder: tempfile::TempDir,
    output: PathBuf,
    activity: Instant,
    reported: u64,
    listener: Option<fs::File>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        let owner = self.folder.path().join("slot-owner");
        if let Ok(lease) = fs::File::open(owner)
            && listener_present(&lease)
        {
            let _ = fs::File::create_new(self.folder.path().join("stop-slot"));
            let until = Instant::now() + Duration::from_secs(1);
            while Instant::now() < until
                && !matches!(self.child.try_wait(), Ok(Some(_)))
            {
                std::thread::sleep(Duration::from_millis(4));
            }
        }
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
impl Worker {
    pub fn start(
        engine: &Engine,
        source: &Song,
        path: PathBuf,
        options: &mut RenderOptions,
        files: u64,
    ) -> Result<Option<Self>> {
        Self::start_mode(
            engine,
            source,
            path,
            options,
            files,
            Mode::File,
            None,
            false,
            vec![],
        )
    }

    fn start_mode(
        engine: &Engine,
        source: &Song,
        path: PathBuf,
        options: &mut RenderOptions,
        files: u64,
        mode: Mode,
        authorize: Option<Slot>,
        bypassed: bool,
        isolated: Vec<(u32, u32)>,
    ) -> Result<Option<Self>> {
        if authorize.is_none() && !bypassed {
            check_plugins(engine, source, options)?;
        }
        if mode != Mode::File {
            for (track, slot, _, uid) in source.vst3_slots() {
                let masked = (authorize.is_some() || bypassed)
                    && engine
                        .skipped_plugins(source)
                        .any(|(t, s, _)| (t, s) == (track, slot));
                ensure(
                    masked
                        || uid.is_some_and(|id| !id.is_empty())
                        || source
                            .tracks
                            .iter()
                            .any(|t| t.id == track && t.frozen.is_some()),
                    &format!("轨道 #{track} 槽 #{slot} 缺少 VST3 类标识，请重新关联"),
                )?;
            }
        }
        if mode == Mode::File && source.vst3_slots().next().is_none() {
            engine.start_render(source, &path, options)?;
            return Ok(None);
        }
        let folder = tempfile::Builder::new()
            .prefix(".barstride-worker-")
            .tempdir_in(path.parent().ok_or("导出目录无效")?)?;
        let flac = path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("flac"));
        let mut input = tempfile::tempfile_in(folder.path())?;
        let mut snapshot = source.clone();
        if let Some(permit) = authorize {
            ensure(
                mode != Mode::File && permit.revision == source.revision,
                "试听授权的工程版本已变化",
            )?;
            let mut found = false;
            for (track, slot, path) in engine.skipped_plugins(source) {
                if isolated.contains(&(track,slot)) || (track, slot, path) == (permit.track, permit.slot, permit.path.as_str()) {
                    ensure(
                        source.vst3_slots().any(|(t, s, _, uid)| {
                            (t, s) == (track, slot) && uid.is_some_and(|id| !id.is_empty())
                        }) && (track == 0
                            || source
                                .tracks
                                .iter()
                                .any(|t| t.id == track && t.frozen.is_none())),
                        "请检查插件类标识和冻结状态",
                    )?;
                    found = true;
                } else {
                    Engine::mask_slot(&mut snapshot, track, slot)?;
                }
            }
            ensure(
                found || isolated.contains(&(permit.track,permit.slot)),
                "请核对本次试听的插件槽和路径",
            )?;
        } else if bypassed {
            for (track, slot, _) in engine.skipped_plugins(source) {
                Engine::mask_slot(&mut snapshot, track, slot)?;
            }
        }
        let (listener, device) = if matches!(mode, Mode::Listen | Mode::Virtual) {
            let lease = fs::File::create_new(folder.path().join("listener"))?;
            lease.try_lock()?;
            let device = if mode == Mode::Listen {
                let d = engine.devices.inspect(None)?;
                ensure(d.error.is_empty(), "工作台输出设备不可用")?;
                Some(d.active.ok_or("请先打开音频输出设备")?)
            } else {
                None
            };
            (Some(lease), device)
        } else {
            (None, None)
        };
        // 冻结副本只用 WAV。即使离线资源检测发生变化，也不能落回未授权插件。
        for t in &mut snapshot.tracks {
            if t.frozen.is_some() && t.vst3_slots().next().is_some() {
                t.instrument = None;
                t.instrument_uid = None;
                t.instrument_state = None;
                t.effects.clear();
                t.plugin_parameters.clear();
                t.automation.clear();
                t.mix_automation.retain(|l| !l.target.pre_fader());
            }
        }
        if options.include_master == 0 {
            snapshot.master_effects.clear();
            snapshot.master_parameters.clear();
            snapshot.master_automation.clear();
            snapshot.master_mix_automation.clear();
        }
        serde_json::to_writer(
            &mut input,
            &Work::Graph(Box::new(Request {
                source: snapshot,
                assets: std::path::absolute(&engine.asset_folder)?,
                options: *options,
                flac,
                files,
                mode,
                device,
                isolated,
            })),
        )?;
        input.rewind()?;
        let error = tempfile::tempfile_in(folder.path())?;
        let child = Command::new(worker_executable()?)
            .arg("--barstride-offline")
            .current_dir(folder.path())
            .stdin(input)
            .stdout(std::process::Stdio::null())
            .stderr(error.try_clone()?)
            .creation_flags(0x0800_0000)
            .spawn()?;
        Ok(Some(Self {
            child,
            error,
            folder,
            output: if mode != Mode::File {
                PathBuf::new()
            } else {
                path
            },
            listener,
            activity: Instant::now(),
            reported: 0,
        }))
    }

    pub fn step(&mut self, options: &mut RenderOptions) -> Result<Option<f32>> {
        let status = self.child.try_wait()?;
        let path = self.folder.path().join("progress");
        let report = if self.listener.is_some() {
            String::new()
        } else {
            fs::read_to_string(&path).unwrap_or_default()
        };
        let size = if self.listener.is_some() {
            fs::metadata(path).map_or(0, |m| m.len())
        } else {
            report.len() as u64
        };
        let latest = report.lines().last().and_then(|s| s.split_once(' '));
        let Some(status) = status else {
            if size > self.reported {
                self.reported = size;
                self.activity = Instant::now();
            }
            ensure(
                self.activity.elapsed()
                    < Duration::from_secs(if self.output.as_os_str().is_empty() {
                        20
                    } else {
                        120
                    }),
                "插件进程无响应，任务已中止",
            )?;
            if !self.output.as_os_str().is_empty() {
                std::thread::sleep(Duration::from_millis(2));
            }
            return Ok(Some(
                latest
                    .and_then(|(_, p)| p.parse::<f32>().ok())
                    .unwrap_or_default()
                    .clamp(0., 0.99),
            ));
        };
        if !status.success() {
            self.error.rewind()?;
            let mut bytes = vec![];
            Read::by_ref(&mut self.error)
                .take(2048)
                .read_to_end(&mut bytes)?;
            let action = if self.output.as_os_str().is_empty() {
                "隔离播放进程异常退出"
            } else {
                "离线插件进程异常退出，未发布成品"
            };
            return Err(
                format!("{action}（{status}）。{}", String::from_utf8_lossy(&bytes)).into(),
            );
        }
        if self.output.as_os_str().is_empty() {
            return Ok(None);
        }
        let tail = latest
            .filter(|(_, p)| *p == "1")
            .ok_or("离线渲染未返回完成回执")?
            .0
            .parse::<u32>()?;
        ensure(
            tail <= 60000 && (options.tail_ms == u32::MAX || options.tail_ms == tail),
            "离线尾音回执不符",
        )?;
        options.tail_ms = tail;
        let file = if self
            .output
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("flac"))
        {
            "audio.flac"
        } else {
            "audio.wav"
        };
        fs::rename(self.folder.path().join(file), &self.output)?;
        Ok(None)
    }
}
