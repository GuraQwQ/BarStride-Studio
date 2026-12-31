//! 工作台设备偏好独立于工程。只保存驱动实际接受的配置。
use std::{
    cell::{Cell, RefCell},
    ffi::{CStr, CString, c_char, c_void},
    fs,
    io::Write,
    path::PathBuf,
    ptr::NonNull,
};

use crate::project::{Result, ensure};
use libloading::Library;
use serde::{Deserialize, Serialize};

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Cue {
    pub output: u32,
    pub db: i32,
    pub pan: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaybackCue {
    pub track: u32,
    pub output: u32,
    pub db: i32,
    pub pan: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TrackInput {
    pub track: u32,
    pub channel: u32,
    #[serde(default)]
    pub stereo: bool,
    #[serde(default)]
    pub armed: bool,
    #[serde(default)]
    pub monitor: Monitor,
    #[serde(default)]
    pub cue_output: Option<u32>,
    #[serde(default)]
    pub cue_db: i32,
    #[serde(default)]
    pub cue_pan: i32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cues: Vec<Cue>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub playback: Vec<PlaybackCue>,
}

impl TrackInput {
    pub(super) fn same_routing(&self, other: &Self) -> bool {
        (self.track,self.channel,self.stereo,self.armed,self.monitor,self.cue_output)
            == (other.track,other.channel,other.stereo,other.armed,other.monitor,other.cue_output)
            && self.cues.iter().map(|c| c.output).eq(other.cues.iter().map(|c| c.output))
            && self.playback.iter().map(|c| (c.track,c.output)).eq(other.playback.iter().map(|c| (c.track,c.output)))
    }
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all="snake_case")]
pub enum Monitor {
    #[default]
    Off,
    Auto,
    In,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct DeviceConfig {
    pub driver: String,
    #[serde(default)]
    pub input: String,
    pub output: String,
    #[serde(default)]
    pub input_channels: Vec<u32>,
    #[serde(default)]
    pub output_channels: Vec<u32>,
    #[serde(default)]
    pub sample_rate: u32,
    #[serde(default)]
    pub buffer_size: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Driver {
    pub name: String,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub separate: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DeviceCapabilities {
    pub input_names: Vec<String>,
    pub output_names: Vec<String>,
    pub sample_rates: Vec<u32>,
    pub buffer_sizes: Vec<u32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DeviceReport {
    pub active: Option<DeviceConfig>,
    pub drivers: Vec<Driver>,
    pub capabilities: DeviceCapabilities,
    pub input_latency: u32,
    pub xruns: i32,
    pub last_xruns:i32,
    pub last_overloads:i32,
    #[serde(default)]
    pub calibration_error:Option<String>,
    #[serde(default)]
    pub residual_frames: i32,
    pub output_latency: u32,
    pub hosted: bool,
    pub error: String,
    pub saved: Option<DeviceConfig>,
}

type DeviceCall = unsafe extern "C" fn(*mut c_void, *const c_char, u32) -> *const c_char;
pub(super) struct DeviceApi(DeviceCall);

pub struct DeviceControl {
    handle: NonNull<c_void>,
    call: DeviceCall,
    path: PathBuf,
    hosted: bool,
    configured: Cell<bool>,
    cache: RefCell<Option<DeviceReport>>,
}

pub(super) fn preferences() -> PathBuf {
    if let Some(path) = std::env::var_os("BARSTRIDE_AUDIO_CONFIG") {
        return path.into();
    }
    super::agent_worker::installed_data_directory()
        .or_else(|| {
            std::env::current_exe()
                .ok()?
                .ancestors()
                .find(|path| path.file_name().is_some_and(|name| name == ".barstride"))
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| PathBuf::from(".barstride"))
        .join("audio-device.json")
}

impl DeviceApi {
    pub(super) fn open(self, handle: NonNull<c_void>, hosted: bool) -> DeviceControl {
        let devices = DeviceControl {
            handle,
            call: self.0,
            path: preferences(),
            hosted,
            configured: Cell::new(false),
            cache: RefCell::default(),
        };
        if !hosted && let Err(error) = devices.restore() {
            devices
                .cache
                .borrow_mut()
                .get_or_insert_with(DeviceReport::default)
                .error = error.to_string();
        }
        devices
    }
}

impl DeviceControl {
    pub(super) fn load(library: &Library) -> Result<DeviceApi> {
        Ok(DeviceApi(unsafe { *library.get(b"ma_audio_devices")? }))
    }

    pub fn status(&self) -> Option<DeviceReport> {
        self.cache.borrow().clone()
    }

    fn read_saved(&self) -> Result<Option<DeviceConfig>> {
        if self.hosted {
            return Ok(None);
        }
        match fs::read(&self.path) {
            Ok(bytes) => Ok(Some(
                serde_json::from_slice(&bytes).map_err(|error| format!("音频设备偏好无效：{error}"))?,
            )),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("无法读取音频设备偏好：{error}").into()),
        }
    }

    fn request(&self, config: Option<&DeviceConfig>, operation: u32) -> Result<DeviceReport> {
        let body = CString::new(serde_json::to_vec(&config)?)?;
        // 适配层复用会话内的响应缓冲，在下一次调用前解析完整副本。
        let raw = unsafe { (self.call)(self.handle.as_ptr(), body.as_ptr(), operation) };
        ensure(!raw.is_null(), "无法查询音频设备")?;
        let mut report: DeviceReport = serde_json::from_slice(unsafe { CStr::from_ptr(raw) }.to_bytes())?;
        if let Some(active) = &report.active && !self.hosted {
            let path = self.calibration_path(active)?;
            match fs::read(&path) {
                Ok(bytes) => match serde_json::from_slice::<i32>(&bytes) {
                    Ok(frames) if frames.unsigned_abs() <= active.sample_rate/2 => report.residual_frames=frames,
                    _=>report.calibration_error=Some("录音校正配置损坏，已暂用零偏差。可重新应用校正".into()),
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => report.calibration_error=Some(format!("校正读取失败，暂用零偏差。{e}")),
            }
        }
        match self.read_saved() {
            Ok(saved) => report.saved = saved,
            Err(error) if operation == 0 && report.error.is_empty() => report.error = error.to_string(),
            Err(_) => {}
        }
        self.cache.replace(Some(report.clone()));
        Ok(report)
    }

    fn calibration_path(&self, config: &DeviceConfig) -> Result<PathBuf> {
        let id = super::analysis::content_id("loopback", &serde_json::to_vec(config)?);
        Ok(self.path.with_extension(format!("{id}.json")))
    }

    pub(super) fn calibrate(&self, config: &DeviceConfig, residual: i32) -> Result<()> {
        ensure(!self.hosted && self.inspect(None)?.active.as_ref() == Some(config)
            && !config.input_channels.is_empty(), "设备已改变或没有可校准的输入")?;
        ensure(residual.unsigned_abs() <= config.sample_rate / 2, "回环实测偏差须在半秒以内")?;
        let path = self.calibration_path(config)?;
        fs::create_dir_all(path.parent().ok_or("设备偏好目录无效")?)?;
        crate::project::write_file(&path, |file| { serde_json::to_writer(file,&residual)?; Ok(()) })?;
        self.inspect(None)?;
        Ok(())
    }

    pub fn inspect(&self, probe: Option<&DeviceConfig>) -> Result<DeviceReport> {
        self.request(probe, 0)
    }

    pub fn restore(&self) -> Result<()> {
        if let Some(saved) = self.read_saved()? {
            let report = self.request(Some(&saved), 1)?;
            ensure(report.error.is_empty(), &report.error)?;
            self.configured.set(true);
        } else if self.cache.borrow().is_some() {
            self.inspect(None)?;
        }
        Ok(())
    }

    pub fn apply(&self, config: &DeviceConfig) -> Result<DeviceReport> {
        ensure(!self.hosted, "测试音频设备不支持硬件切换")?;
        let before = self.inspect(None)?;
        let parent = self.path.parent().ok_or("音频设备偏好路径无效")?;
        fs::create_dir_all(parent)?;
        let mut pending = tempfile::NamedTempFile::new_in(parent)?;
        let mut report = self.request(Some(config), 1)?;
        ensure(report.error.is_empty(), &report.error)?;
        let active = report.active.as_ref().ok_or("音频设备未打开")?;
        let save = || -> Result<()> {
            serde_json::to_writer_pretty(&mut pending, &active)?;
            pending.flush()?;
            pending.as_file().sync_all()?;
            pending.persist(&self.path)?;
            Ok(())
        };
        if let Err(error) = save() {
            // 偏好文件不可读时仍需恢复本会话之前的录音输入策略。
            let explicit = self.configured.get() && before.active.is_some();
            let rollback = self.request(before.active.as_ref(), if explicit { 1 } else { 2 })?;
            let mut message = format!("无法保存音频设备偏好：{error}");
            if !rollback.error.is_empty() {
                message.push_str(&format!("；恢复原设备失败：{}", rollback.error));
            }
            if let Some(report) = self.cache.borrow_mut().as_mut() {
                report.error = message.clone();
            }
            return Err(message.into());
        }
        self.configured.set(true);
        report.saved = report.active.clone();
        self.cache.replace(Some(report.clone()));
        Ok(report)
    }
}

#[cfg(all(test, barstride_local_verify))]
#[test]
fn virtual_playback_cues_mix_pre_fader_and_keep_capture_dry() -> Result<()> {
    use super::{song::{Change, Mix}, workbench::{Command, Workbench, HOSTED_ENGINE_TEST}};
    let _engine = HOSTED_ENGINE_TEST.lock().unwrap_or_else(|e| e.into_inner());
    let temp = tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
    let path = temp.path().join("伴奏耳返.bar");
    let mut wb = Workbench::open(path.clone(), true)?;
    wb.count_in = false;
    let source = wb.dispatch(Command::Edit(Change::AddAudioTrack))?.unwrap();
    let track = wb.dispatch(Command::Edit(Change::AddAudioTrack))?.unwrap();
    wb.set_inputs(vec![TrackInput { track:source, channel:1, armed:true, ..Default::default() }])?;
    wb.record_armed(0, None, false)?;
    for _ in 0..192 { wb.engine.test_cue_block(); }
    wb.stop_recording()?;
    let a = PlaybackCue { track:source, output:2, db:-60, pan:-100 };
    let b = PlaybackCue { output:4, db:-120, pan:100, ..a };
    let mic = TrackInput { track, armed:true, monitor:Monitor::In, cue_output:Some(2), cue_pan:100,
        playback:vec![a,b], ..Default::default() };
    wb.set_inputs(vec![mic.clone()])?;
    for invalid in [a, PlaybackCue{track:u32::MAX,..b}, PlaybackCue{output:0,..b},
        PlaybackCue{output:6,..b}, PlaybackCue{db:61,..b}, PlaybackCue{pan:101,..b}] {
        assert!(wb.set_inputs(vec![TrackInput{playback:vec![a,invalid],..mic.clone()}]).is_err());
        assert_eq!(wb.inputs,[mic.clone()]);
    }
    wb.dispatch(Command::Edit(Change::Mix { track:source, mix:Mix {db:-60,..Default::default()} }))?;
    wb.record_armed(0,None,false)?;
    let mut levels = [0.0f32;6];
    let mut adjusted = [0.0f32;6];
    for i in 0..128 {
        if i == 64 {
            assert!(wb.set_inputs(vec![]).is_err());
            assert!(wb.set_inputs(vec![TrackInput{channel:1,..mic.clone()}]).is_err());
            assert!(wb.set_inputs(vec![TrackInput{playback:vec![a],..mic.clone()}]).is_err());
            assert_eq!(wb.inputs,[mic.clone()]);
            wb.set_inputs(vec![TrackInput{cue_db:-60, playback:vec![a,PlaybackCue{pan:-100,..b}],..mic.clone()}])?;
            assert_eq!(wb.engine.status().recording,1);
        }
        let block = wb.engine.test_cue_block();
        if i % 64 > 32 {
            let target = if i < 64 { &mut levels } else { &mut adjusted };
            for (level,rms) in target.iter_mut().zip(block) { *level=level.max(rms); }
        }
    }
    wb.stop_recording()?;
    eprintln!("伴奏和直监听 RMS {levels:?}，录音中调整后 {adjusted:?}");
    assert!(levels[0]<0.001 && levels[1]<0.001 && levels[2]>0.01 && levels[3]>0.01
        && levels[4]<0.001 && levels[5]>0.005 && (1.8..2.2).contains(&(levels[2]/levels[5])));
    assert!((1.8..2.2).contains(&(levels[3]/adjusted[3])) && adjusted[4]>0.005 && adjusted[5]<0.001);
    let clip=&wb.project.tracks[1].audio_clips[0];
    assert_eq!(clip.frames,128*256);
    let mut samples=vec![];
    super::reference_audio::read_audio_frames(&path.with_extension("barstride-audio").join(&clip.file),clip.offset,clip.frames,
        |x,_,channels| {assert_eq!(channels,1); samples.extend_from_slice(x); Ok(())})?;
    for (n,x) in samples.iter().enumerate() {
        let expected=0.35*(std::f32::consts::TAU*750.*(n%256) as f32/48000.).sin();
        assert!((x-expected).abs()<0.0001, "原声录制混入返听，帧 {n}");
    }
    wb.dispatch(Command::Edit(Change::DeleteTrack{track:source}))?;
    assert!(wb.inputs[0].playback.is_empty());
    wb.set_inputs(vec![])
}

#[cfg(all(test, barstride_local_verify))]
#[test]
fn virtual_dual_cue_records_one_take_and_recovers_invalid_routes() -> Result<()> {
    use super::{song::Change, workbench::{Command, Workbench, HOSTED_ENGINE_TEST}};
    let _engine = HOSTED_ENGINE_TEST.lock().unwrap_or_else(|e| e.into_inner());
    let temp = tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
    let mut wb = Workbench::open(temp.path().join("双耳返.bar"), true)?;
    wb.count_in = false;
    let track = wb.dispatch(Command::Edit(Change::AddAudioTrack))?.unwrap();
    let mic = TrackInput {
        track, armed:true, monitor:Monitor::In, cue_output:Some(2), cue_pan:-70,
        cues:vec![Cue { output:4, db:-60, pan:70 }], ..Default::default()
    };
    wb.set_inputs(vec![mic.clone()])?;
    let cue = mic.cues[0];
    for cues in [
        vec![Cue { output: 0, ..cue }], vec![Cue { output: 2, ..cue }],
        vec![Cue { output: 3, ..cue }], vec![Cue { output: 6, ..cue }],
        vec![cue, cue], vec![Cue { db: 61, ..cue }], vec![Cue { pan: -101, ..cue }],
    ] {
        let mut invalid = mic.clone();
        invalid.cues = cues;
        assert!(wb.set_inputs(vec![invalid]).is_err());
        assert_eq!(wb.inputs, [mic.clone()]);
    }
    assert_eq!(wb.engine.test_cue_offset(),0,"虚拟输入脉冲应在同帧送达第一对耳返");
    wb.record_armed(0, None, false)?;
    let mut levels = [0.0f32; 6];
    let blocks = if std::env::var_os("BARSTRIDE_LONG_VIRTUAL").is_some() { 337500 } else { 1024 };
    for n in 0..blocks {
        if n % 64 == 0 { wb.engine.pump_messages(); }
        for (peak, rms) in levels.iter_mut().zip(wb.engine.test_cue_block()) {
            *peak = peak.max(rms);
        }
    }
    wb.stop_recording()?;
    assert!(levels[0] < 0.001 && levels[1] < 0.001 && levels[2] > levels[3] && levels[5] > levels[4]
        && levels[2] > 1.7 * levels[5] && levels[5] > 0.001, "主输出和双耳返 RMS {levels:?}");
    let clips = &wb.project.tracks[0].audio_clips;
    assert_eq!(clips.len(), 1);
    assert_eq!(clips[0].frames, blocks as u64 * 256);
    assert_eq!(clips[0].source_frames, clips[0].frames);
    eprintln!("主输出和双耳返 RMS {levels:?}，单份录音 {} 帧", clips[0].frames);
    wb.set_inputs(vec![])
}
