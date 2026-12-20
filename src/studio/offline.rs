//! 仅让子进程接触带外部插件的离线播放图。成品由父进程复核后发布。
use super::*;
use std::{
    io::Write,
    os::windows::process::CommandExt,
    process::{Child, Command},
    time::{Duration, Instant},
};

#[derive(Serialize, Deserialize)]
struct Request {
    source: Song,
    assets: PathBuf,
    options: RenderOptions,
    flac: bool,
    files: u64,
    #[serde(default)]
    probe: bool,
}

pub fn run_export_worker() -> Result<()> {
    let Request {
        source,
        assets,
        mut options,
        flac,
        files,
        probe,
    } = serde_json::from_reader(std::io::stdin().lock())?;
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
    let engine = Engine::open_render(&folder, assets, 1)?;
    let _inputs = engine.render_inputs(&source)?;
    if probe {
        return probe_graph(&engine, &source, &folder, options.start);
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

fn probe_graph(engine: &Engine, song: &Song, folder: &Path, start: u32) -> Result<()> {
    engine.set_project(song)?;
    let latencies = || -> Result<Vec<_>> {
        song.vst3_slots()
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
                Ok((
                    track,
                    slot,
                    info["latencySamples"].as_i64().ok_or("插件未回报延迟")?,
                ))
            })
            .collect()
    };
    engine.pump_messages();
    engine.set_loop(None)?;
    engine.play(true, Some(f64::from(start)))?;
    let mut previous = latencies()?;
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
    let clock = Instant::now();
    // 复用 JUCE HostedAudioDeviceInterface 的 48 kHz、256 帧回调。子进程不占用物理设备。
    for index in 0..375u64 {
        let (rms, right, nanos) = engine.hosted_block();
        let elapsed = Duration::from_nanos(nanos);
        ensure(rms.is_finite() && right.is_finite(), "播放图返回非有限电平")?;
        right_peak = right_peak.max(right);
        peak = peak.max(rms);
        overruns += u32::from(elapsed.as_nanos() * 48000 > 256_000_000_000);
        max_us = max_us.max(elapsed.as_micros());
        engine.pump_messages();
        if index % 16 == 0 || index == 374 {
            let now = latencies()?;
            if now != previous {
                changes.push(json!({"block":index,"before":previous,"after":now}));
                previous = now;
            }
        }
        std::thread::sleep(
            Duration::from_secs_f64((index + 1) as f64 * 256. / 48000.)
                .saturating_sub(clock.elapsed()),
        );
    }
    let final_tick = engine.status().tick;
    ensure(
        final_tick > f64::from(start),
        "播放图未推进，请检查设备和工程范围",
    )?;
    engine.play(false, None)?;
    let reply = json!({"state":"ready","final_tick":final_tick,"revision":song.revision,"blocks":375,"frames_per_block":256,"sample_rate":48000,
        "max_left_rms":peak,"max_right_rms":right_peak,"fallback":fallback,"silent":peak==0. && right_peak==0.,"max_callback_us":max_us,"overruns":overruns,"latencies":previous,"changes":changes});
    serde_json::to_writer(fs::File::create_new(folder.join("probe.json"))?, &reply)?;
    Ok(())
}

#[derive(Default)]
pub(crate) struct Probe {
    worker: Option<(Worker, RenderOptions)>,
    pub status: serde_json::Value,
}
impl Probe {
    pub fn start(&mut self, wb: &Workbench, at: u32) -> Result<()> {
        ensure(
            self.worker.is_none() && at < wb.project.end(),
            "请先结束探测并选择工程内的起点",
        )?;
        let mut options = RenderSpec::window(at, wb.project.end(), false);
        let worker = Worker::start_mode(
            &wb.engine,
            &wb.project,
            wb.path.clone(),
            &mut options,
            1,
            true,
        )?
        .ok_or("隔离进程未启动")?;
        self.worker = Some((worker, options));
        self.status = json!({"state":"running","revision":wb.project.revision});
        Ok(())
    }
    pub fn cancel(&mut self) {
        if self.worker.take().is_some() {
            self.status = json!({"state":"cancelled"});
        }
    }
    pub fn poll(&mut self) {
        let Some((worker, options)) = &mut self.worker else {
            return;
        };
        self.status = match worker.step(options).and_then(|p| {
            if p.is_some() {
                return Ok(None);
            }
            let file = fs::File::open(worker.folder.path().join("probe.json"))?;
            Ok(Some(serde_json::from_reader(file.take(1024 * 1024))?))
        }) {
            Ok(None) => return,
            Ok(Some(v)) => v,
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
}
impl Drop for Worker {
    fn drop(&mut self) {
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
        Self::start_mode(engine, source, path, options, files, false)
    }

    fn start_mode(
        engine: &Engine,
        source: &Song,
        path: PathBuf,
        options: &mut RenderOptions,
        files: u64,
        probe: bool,
    ) -> Result<Option<Self>> {
        check_plugins(engine, source, options)?;
        if !probe && source.vst3_slots().next().is_none() {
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
            &Request {
                source: snapshot,
                assets: std::path::absolute(&engine.asset_folder)?,
                options: *options,
                flac,
                files,
                probe,
            },
        )?;
        input.rewind()?;
        let error = tempfile::tempfile_in(folder.path())?;
        let exe = std::env::current_exe()?;
        #[cfg(test)]
        let exe = exe
            .parent()
            .and_then(Path::parent)
            .ok_or("未找到测试版 CLI")?
            .join("barstride.exe");
        let child = Command::new(exe)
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
            output: if probe { PathBuf::new() } else { path },
            activity: Instant::now(),
            reported: 0,
        }))
    }

    pub fn step(&mut self, options: &mut RenderOptions) -> Result<Option<f32>> {
        let status = self.child.try_wait()?;
        let report = fs::read_to_string(self.folder.path().join("progress")).unwrap_or_default();
        let latest = report.lines().last().and_then(|s| s.split_once(' '));
        let Some(status) = status else {
            if report.len() as u64 > self.reported {
                self.reported = report.len() as u64;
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
            std::thread::sleep(Duration::from_millis(2));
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
            return Err(format!(
                "离线插件进程异常退出（{status}），未发布成品。{}",
                String::from_utf8_lossy(&bytes)
            )
            .into());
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
