use std::{
    cell::RefCell,
    collections::HashMap,
    ffi::{CStr, c_char, c_void},
    ops::Range,
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    ptr::NonNull,
    sync::{Arc, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant},
};

use crate::project::{Result, ensure};
use libloading::Library;

use super::song::{AudioClip, AutomationLane, AutomationPoint, MixAutomationLane, ParamTarget, MidiControlEvent, Note, Song, TrackKind, SendTap};

type Handle = *mut c_void;
type StretchWav = unsafe extern "C" fn(*const u16, u64, u64, u64, u64, *const StretchPoint, usize, *const VoiceMap, *const u16, extern "C" fn(*const AtomicBool) -> bool, *const AtomicBool) -> u32;

#[repr(C)]
#[derive(Hash)]
struct StretchPoint { source_end: u64, output_end: u64 }

#[repr(C)]
struct PitchPoint { frame: u64, cents: i32 }

#[repr(C)]
struct VoiceMap {
    semitones: f64,
    formant: f64,
    pitch: *const PitchPoint,
    count: usize,
    preserve: u32,
    reverse: u32,
}

type Destroy = unsafe extern "C" fn(Handle);
type ReleaseAudioFiles = unsafe extern "C" fn(Handle, *const *const u16, usize) -> u32;
type Project = unsafe extern "C" fn(Handle, *const TrackView, usize, ProjectClock) -> u32;
type StartInstrumentPreview = unsafe extern "C" fn(Handle, *const u16, *const TrackView, usize, ProjectClock) -> u32;
type InstrumentPreviewStatus = unsafe extern "C" fn(Handle) -> InstrumentPreviewState;
type InstrumentFallback = unsafe extern "C" fn(Handle, u32) -> u32;
type Play = unsafe extern "C" fn(Handle, u32, f64) -> u32;
#[repr(C)]
struct InputRoute {
    source: [u32; 5],
    primary: super::devices::Cue,
    cues: *const super::devices::Cue,
    count: usize,
    playback: *const super::devices::PlaybackCue,
    playback_count: usize,
}
type InputRoutes = unsafe extern "C" fn(Handle, *const InputRoute, usize, *const u16, u32, u32, u32) -> u32;
type RecordStart = unsafe extern "C" fn(Handle, u32, f64, u32, *const u16) -> u32;
type MidiRecordStart = unsafe extern "C" fn(Handle, u32, u32, u32, *const u16, u32) -> u32;
type SetMetronome = unsafe extern "C" fn(Handle, u32) -> u32;
type ReadWav = unsafe extern "C" fn(*const u16, *mut u32) -> u64;
type ReadMidi = unsafe extern "C" fn(*const u16) -> *const c_char;
type AudioWaveform = unsafe extern "C" fn(Handle, *const u16, u32, u64) -> *const c_char;
type Status = unsafe extern "C" fn(Handle) -> Transport;
type Seek = unsafe extern "C" fn(Handle, f64) -> u32;
type SetLoop = unsafe extern "C" fn(Handle, u32, u32, u32) -> u32;
type ComputerMidiNote = unsafe extern "C" fn(Handle, u32, u32, u32) -> u32;
type PreviewNote = unsafe extern "C" fn(Handle, u32, u32, u32, u32) -> u32;
type TrackCommand = unsafe extern "C" fn(Handle, u32) -> u32;
type Level = unsafe extern "C" fn(Handle, u32) -> StereoLevel;
type ReadMasterMeter = unsafe extern "C" fn(Handle) -> MasterMeter;
type Reopen = unsafe extern "C" fn(Handle) -> u32;
type HostText = unsafe extern "C" fn(Handle) -> *const c_char;
type Vst3Paths = unsafe extern "C" fn() -> *const c_char;
type ProbeVst3 = unsafe extern "C" fn(*const u16) -> *const c_char;
type PluginCommand = unsafe extern "C" fn(Handle, u32, u32) -> u32;
type PluginText = unsafe extern "C" fn(Handle, u32, u32) -> *const c_char;
type BuiltinEffectText = unsafe extern "C" fn(Handle, u32) -> *const c_char;
type Vst3EffectText = unsafe extern "C" fn(Handle, *const u16, *const u16) -> *const c_char;
type SetParameter = unsafe extern "C" fn(Handle, u32, u32, u32, f32) -> u32;
#[repr(C)]
#[derive(Clone,Copy,serde::Serialize,serde::Deserialize)]
pub(super) struct RenderOptions {
    pub start: u32,
    pub end: u32,
    pub sample_rate: u32,
    pub bits: u32,
    pub include_master: u32,
    pub dither: u32,
    pub tail_ms: u32,
}

type StartExport =
    unsafe extern "C" fn(Handle, *const TrackView, usize, ProjectClock, *const u16, *mut RenderOptions, *mut u32) -> u32;
type StepExport = unsafe extern "C" fn(Handle, *mut f32) -> u32;
type PumpMessages = unsafe extern "C" fn();
type HostedBlock = unsafe extern "C" fn(Handle,*mut u64,*mut f32) -> f32;
#[cfg(barstride_local_verify)]
type TestMidiBlock = unsafe extern "C" fn(Handle, u32, u32, u32) -> f32;

#[repr(C)]
struct ClipView {
    id: u32,
    start: u32,
    length: u32,
    notes: *const Note,
    note_count: usize,
    controls: *const MidiControlView,
    control_count: usize,
}

// 原生节点只能回查片段内事件。仅回填持续控制状态，不重放换音色、开关音键或任意参数消息。
fn expression_lanes(song:&Song,track:&super::song::Track)
    ->std::collections::BTreeMap<super::song::MidiController,Vec<(u32,u32)>> {
    use super::song::MidiController::{Cc,PitchBend};
    let mut lanes=std::collections::BTreeMap::new();
    if track.clips.len()>1 {
        for clip in &track.clips {
            for event in &song.pattern(clip).midi_controls {
                if matches!(event.controller,Cc(1|7|10|11|64|67|74)|PitchBend){
                    lanes.entry(event.controller).or_insert_with(Vec::new).push((clip.start+event.tick,event.value));
                }
            }
        }
        for lane in lanes.values_mut(){
            // 与 Song::controller_before 一样，同刻采用工程顺序中最后一条。
            lane.sort_by_key(|v|v.0);
            lane.dedup_by(|next,prior|{
                if next.0!=prior.0{return false;}
                *prior=*next;
                true
            });
        }
    }
    lanes
}

// 只在 RPN 已取消选择时恢复弯音范围。
fn bend_ranges(song:&Song,track:&super::song::Track)->Vec<(u32,Option<[u8;2]>)>{
    use super::song::MidiController::Cc;
    let mut changes=Vec::new();
    for clip in &track.clips {
        for e in &song.pattern(clip).midi_controls {
            if e.controller.parameter_message() || e.controller==Cc(121) {
                changes.push((clip.start+e.tick,e));
            }
        }
    }
    changes.sort_by_key(|(tick,_)|*tick);
    let mut ranges=Vec::new();
    let mut selector=[127,127];
    let mut value=None;
    for (tick,event) in changes {
        let v=event.value as u8;
        match event.controller {
            Cc(101)=>selector[0]=v,
            Cc(100)=>selector[1]=v,
            Cc(98|99)=>selector=[128,128],
            Cc(6) if selector==[0,0]=>value=Some([v,0]),
            Cc(38) if selector==[0,0]=>if let Some(ref mut pair)=value { pair[1]=v.min(99); },
            Cc(96|97) if selector==[0,0]=>value=None,
            Cc(121)=>{value=None;selector=[127,127];}
            _=>()
        }
        ranges.push((tick,if selector==[127,127]{value}else{None}));
    }
    ranges
}

#[repr(C)]
struct MidiControlView {
    tick: u32,
    controller: u32,
    value: u32,
}

#[repr(C)]
struct AudioClipView {
    id: u32,
    end: u32,
    sample_rate: u32,
    gain_centidb: i32,
    start_tick: f64,
    offset: u64,
    frames: u64,
    fade_in_ns: u64,
    fade_out_ns: u64,
    path: *const u16,
    frozen: u32,
}

#[repr(C)]
struct ProjectClock {
    micros_per_quarter: u32,
    numerator: u32,
    denominator: u32,
    master_db: i32,
    points: *const super::time_map::ClockPoint,
    count: usize,
    effects: *const EffectView,
    effect_count: usize,
    parameters: *const ParameterView,
    parameter_count: usize,
    automation: *const AutomationView,
    automation_count: usize,
}

#[repr(C)]
struct ParameterView {
    slot: u32,
    index: u32,
    value: u32,
}

#[repr(C)]
struct AutomationView {
    kind: u32,
    slot: u32,
    parameter: u32,
    points: *const AutomationPoint,
    count: usize,
}

fn automation_views(plugins: &[AutomationLane], mix: &[MixAutomationLane]) -> Vec<AutomationView> {
    plugins.iter().map(|lane| (lane.target(), &lane.points))
        .chain(mix.iter().map(|lane| (lane.target, &lane.points)))
        .map(|(target, points)| {
            let (kind, slot, parameter) = match target {
                ParamTarget::Plugin { effect_id, parameter } => (0, effect_id.unwrap_or(0), parameter),
                ParamTarget::Volume => (1, 0, 0),
                ParamTarget::Pan => (2, 0, 0),
                ParamTarget::Send { bus } => (3, bus, 0),
                ParamTarget::Mute => (4, 0, 0),
                ParamTarget::Bypass { effect_id } => (5, effect_id, 0),
                ParamTarget::Macro { id } => (6, 0, id as u32),
            };
            AutomationView { kind, slot, parameter, points: points.as_ptr(), count: points.len() }
        }).collect()
}

#[repr(C)]
struct EffectView {
    id: u32,
    builtin: u32,
    path: *const u16,
    state: *const u16,
    class_uid: *const u16,
    source: u32,
    port: u32,
}

#[repr(C)]
struct SendView {
    bus: u32,
    db: i32,
    tap: SendTap,
    enabled: u32,
}

#[repr(C)]
struct TrackView {
    id: u32,
    midi_channel: u32,
    gain: i32,
    pan: i32,
    output_enabled: u32,
    trigger_enabled: u32,
    builtin_instrument: u32,
    bus: u32,
    output_bus: u32,
    sends: *const SendView,
    send_count: usize,
    clips: *const ClipView,
    clip_count: usize,
    instrument: *const u16,
    instrument_state: *const u16,
    instrument_uid: *const u16,
    effects: *const EffectView,
    effect_count: usize,
    parameters: *const ParameterView,
    parameter_count: usize,
    automation: *const AutomationView,
    automation_count: usize,
    audio_clips: *const AudioClipView,
    audio_clip_count: usize,
    audio: u32,
}

// 轨道与主输出共用投影。视图指向各自缓冲区，底层分配保持到 FFI 调用返回。
struct EffectChain {
    _strings: Vec<(Vec<u16>, Vec<u16>, Vec<u16>)>,
    views: Vec<EffectView>,
}

impl EffectChain {
    fn new(effects: &[super::song::TrackEffect]) -> Self {
        use super::song::EffectSource;
        let mut strings = Vec::with_capacity(effects.len());
        let views = effects.iter().map(|effect| {
            let (builtin, path, uid) = match &effect.source {
                EffectSource::Vst3 { path, class_uid } => (0, Some(path.as_str()), class_uid.as_deref()),
                EffectSource::Builtin { effect } => (*effect as u32, None, None),
            };
            let storage = (wide_text(path), wide_text(effect.state.as_deref()), wide_text(uid));
            let view = EffectView {
                id: effect.id, builtin,
                path: storage.0.as_ptr(), state: storage.1.as_ptr(), class_uid: storage.2.as_ptr(),
                source: effect.sidechain.map_or(0, |s| s.source),
                port: effect.sidechain.map_or(0, |s| s.port),
            };
            strings.push(storage);
            view
        }).collect();
        Self { _strings: strings, views }
    }
}

struct TrackBacking {
    sends: Vec<SendView>,
    clips: Vec<ClipView>,
    _controls: Vec<Vec<MidiControlView>>,
    audio_clips: Vec<AudioClip>,
    audio_paths: Vec<Vec<u16>>,
    instrument: Vec<u16>,
    instrument_state: Vec<u16>,
    instrument_uid: Vec<u16>,
    effects: EffectChain,
    parameters: Vec<ParameterView>,
    automation: Vec<AutomationView>,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Transport {
    pub tick: f64,
    pub playing: u32,
    pub device_ready: u32,
    pub recording: u32,
    pub counting_in: u32,
}

#[derive(serde::Deserialize, serde::Serialize)]
pub struct MidiInput {
    pub id: String,
    pub name: String,
}

#[derive(serde::Deserialize, serde::Serialize)]
pub struct MidiTake {
    pub length: u32,
    pub notes: Vec<Note>,
    pub controls: Vec<MidiControlEvent>,
    #[serde(default,skip_serializing_if="Vec::is_empty")]
    pub raw_mpe:Vec<[u32;4]>,
    #[serde(default,skip_serializing_if="Vec::is_empty")]
    pub curves:Vec<super::mpe::Expression>,
}

#[derive(serde::Deserialize)]
pub(super) struct MidiFile {
    pub division: u32,
    pub tracks: Vec<MidiFileTrack>,
}

#[derive(serde::Deserialize)]
pub(super) struct MidiFileTrack {
    pub name: String,
    pub events: Vec<MidiFileEvent>,
}

#[derive(serde::Deserialize)]
pub(super) struct MidiFileEvent {
    pub tick: u32,
    pub channel: Option<u32>,
    pub kind: String,
    pub value: u32,
    pub extra: u32,
}

#[repr(C)]
pub(super) struct InstrumentPreviewState {
    pub playing: u32,
    pub peak: f32,
}

#[repr(C)]
struct StereoLevel {
    left: f32,
    right: f32,
}

#[repr(C)]
pub(super) struct MasterMeter {
    pub lufs: f32,
    pub left: f32,
    pub right: f32,
}

#[derive(Clone, serde::Deserialize, serde::Serialize)]
pub struct Vst3Plugin {
    pub class_uid: String,
    pub vendor: String,
    pub version: String,
    pub name: String,
    pub path: String,
    pub instrument: bool,
}

#[derive(serde::Deserialize, serde::Serialize)]
pub struct PluginParameter {
    #[serde(skip_serializing)]
    pub(super) class_uid: Option<String>,
    #[serde(skip_serializing)]
    pub(super) plugin_version: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub curve: Option<String>,
    pub writable: bool,
    pub index: u32,
    pub name: String,
    pub value: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parameter_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    pub start_display: String,
    pub end_display: String,
    pub automatable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_value: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steps: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub physical_min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub physical_max: Option<f64>,
}

impl PluginParameter {
    pub(super) fn resolve<'a>(
        items: &'a [Self],
        index: Option<u32>,
        parameter_id: Option<&str>,
    ) -> Result<&'a Self> {
        ensure(
            index.is_some() || parameter_id.is_some(),
            "请指定插件参数 ID",
        )?;
        items
            .iter()
            .find(|item| {
                index.is_none_or(|index| item.index == index)
                    && parameter_id.is_none_or(|id| item.parameter_id.as_deref() == Some(id))
            })
            .ok_or("未找到一致的插件参数，请重新查询参数 ID".into())
    }

    pub(super) fn hz(&self, frequency: f64) -> Result<u32> {
        let (Some(min), Some(max)) = (self.physical_min, self.physical_max) else {
            return Err("该参数使用宿主公开的归一化值及显示范围".into());
        };
        let (min, max) = (f64::from(min), f64::from(max));
        if self.unit.as_deref() != Some("Hz") || max <= min || !(min..=max).contains(&frequency) {
            return Err(format!("频率须在 {min}–{max} Hz 范围").into());
        }
        Ok(
            ((frequency - min) / (max - min) * f64::from(super::song::PARAMETER_SCALE)).round()
                as u32,
        )
    }
}

pub struct Engine {
    pub devices: super::devices::DeviceControl,
    handle: NonNull<c_void>,
    destroy: Destroy,
    project: Project,
    difference: Project,
    play: Play,
    prepare_capture: unsafe extern "C" fn(Handle, i32) -> *const c_char,
    record_start: RecordStart,
    input_routes: InputRoutes,
    record_stop: unsafe extern "C" fn(Handle, u32) -> *const c_char,
    midi_inputs: HostText,
    midi_record_start: MidiRecordStart,
    midi_record_stop: HostText,
    set_metronome: SetMetronome,
    read_wav: ReadWav,
    read_midi: ReadMidi,
    audio_waveform: AudioWaveform,
    release_audio_files: ReleaseAudioFiles,
    pub(super) asset_folder: PathBuf,
    verified_audio: RefCell<HashMap<PathBuf,(std::time::SystemTime,u64)>>,
    wave_spans: RefCell<(u32,HashMap<u32,Arc<AudioClip>>)>,
    pub(super) interrupted_load: bool,
    pub(super) guarded_session: bool,
    scratch: Option<PathBuf>,
    pub(super) factory_folder: PathBuf,
    vst3_catalog: RefCell<Vec<Vst3Plugin>>,
    pub(super) restored_plugins: HashMap<(u32,u32), (String,String)>,
    isolated_effects: HashMap<(u32, u32), super::render::offline::LiveSlot>,
    slot_release: unsafe extern "C" fn(Handle, u32, u32) -> u32,
    state: Status,
    seek: Seek,
    set_loop: SetLoop,
    preview_note: PreviewNote,
    computer_midi_note: ComputerMidiNote,
    start_instrument_preview: StartInstrumentPreview,
    stop_instrument_preview: Destroy,
    instrument_preview_state: InstrumentPreviewStatus,
    instrument_fallback: InstrumentFallback,
    all_notes_off: TrackCommand,
    level: Level,
    master_meter: ReadMasterMeter,
    reopen: Reopen,
    vst3_paths: Vst3Paths,
    choose_vst3: HostText,
    choose_wav: HostText,
    choose_midi: HostText,
    choose_audio: HostText,
    choose_stems_directory: HostText,
    choose_sfz: HostText,
    choose_video: HostText,
    stretch_wav: StretchWav,
    open_plugin_ui: PluginCommand,
    close_plugin_ui: PluginCommand,
    plugin_ui_is_open: PluginCommand,
    surge_state: unsafe extern "C" fn(Handle, *const u8, u32) -> *const c_char,
    instrument_parameters: unsafe extern "C" fn(Handle, *const u16, *const u16, *const u16) -> *const c_char,
    plugin_state: PluginText,
    plugin_parameters: PluginText,
    plugin_info: PluginText,
    vst3_parameter_ids: unsafe extern "C" fn(*const u16, *const u16) -> *const c_char,
    scan_failures: RefCell<Vec<String>>,
    builtin_effect_parameters: BuiltinEffectText,
    vst3_effect_parameters: Vst3EffectText,
    set_plugin_parameter: SetParameter,
    export_start: StartExport,
    export_step: StepExport,
    export_cancel: Destroy,
    render_window: unsafe extern "C" fn(Handle, *const TrackView, usize, ProjectClock, *const u16, *mut RenderOptions) -> u32,
    pump_messages: PumpMessages,
    hosted_block: HostedBlock,
    prepare_factory: unsafe extern "C" fn(Handle, *const u32, usize) -> u32,
    check_factory_samples: unsafe extern "C" fn(u32, *const u16) -> u32,
    #[cfg(barstride_local_verify)]
    test_midi_block: TestMidiBlock,
    _dll: std::sync::Arc<Library>,
}

struct StretchPlan {
    path: PathBuf,
    source: PathBuf,
    offset: u64,
    frames: u64,
    semitones: i32,
    tuning: super::song::AudioTuning,
    cycle: u64,
    phase: u64,
    points: Vec<StretchPoint>,
}

impl StretchPlan {
    fn render(&self, stretch: StretchWav, cancelled: Option<&std::sync::atomic::AtomicBool>) -> Result<()> {
        extern "C" fn stopped(token: *const AtomicBool) -> bool {
            // C++ 只在本次同步渲染调用内检查标志，所有权在工作线程。
            unsafe { token.as_ref() }.is_some_and(|flag| flag.load(Ordering::Relaxed))
        }
        let token = cancelled.map_or(std::ptr::null(), std::ptr::from_ref);
        let cancelled = || stopped(token);
        if cancelled() { return Ok(()); }
        let cache = self.path.parent().ok_or("缓存路径无效")?;
        std::fs::create_dir_all(cache)?;
        let staged = tempfile::Builder::new().prefix(".render-").suffix(".part").tempfile_in(cache)?.into_temp_path();
        let src = wide(&self.source);
        let dst = wide(&staged);
        let pitch: Vec<_> = self.tuning.curve.iter().map(|&(frame,cents)| PitchPoint { frame, cents }).collect();
        let voice = VoiceMap {
            semitones: f64::from(self.semitones * 100 + self.tuning.cents) / 100.,
            formant: f64::from(self.tuning.formant_cents) / 100.,
            pitch: pitch.as_ptr(),
            count: pitch.len(),
            preserve: self.tuning.preserve_formants.into(),
            reverse: self.tuning.reverse.into(),
        };
        ensure(unsafe { stretch(src.as_ptr(), self.offset, self.frames, self.cycle, self.phase, self.points.as_ptr(), self.points.len(), &voice, dst.as_ptr(), stopped, token) } == 1,
            "无法生成音频拉伸素材")?;
        if cancelled() { return Ok(()); }
        let digest = super::project_assets::file_digest(&staged)?.0;
        staged.persist(&self.path)?;
        crate::project::write_file(&self.path.with_extension("sha256"), |f| {
            std::io::Write::write_all(f,digest.as_bytes())?;
            Ok(())
        })?;
        Ok(())
    }
}

pub(super) struct StretchPreparation {
    receiver: std::sync::mpsc::Receiver<std::result::Result<(), String>>,
    _worker: AudioWorker,
}

impl StretchPreparation {
    pub(super) fn poll(&self) -> Option<Result<()>> {
        match self.receiver.try_recv() {
            Ok(result) => Some(result.map_err(Into::into)),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err("音频拉伸任务已中断".into())),
        }
    }
}

// 会话线程持有任务，音频回调不参与取消或等待。离开作用域前释放文件句柄和 DLL 引用。
pub(super) struct AudioWorker {
    cancelled: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl AudioWorker {
    pub(super) fn cancel(&self) {self.cancelled.store(true,Ordering::Relaxed);}
    pub(super) fn start(name: &str, work: impl FnOnce(&AtomicBool) + Send + 'static) -> Result<Self> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let flag = cancelled.clone();
        let thread = std::thread::Builder::new().name(name.into()).spawn(move || work(&flag))?;
        Ok(Self { cancelled, thread: Some(thread) })
    }
}

impl Drop for AudioWorker {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Engine {
    pub fn open(folder: &Path, asset_folder: PathBuf, hosted: bool) -> Result<Self> {
        // 工作台打开时尚无拉伸任务，只清理由本工程创建的未发布临时文件。
        let cache = asset_folder.with_extension("barstride-stretch-cache");
        if let Ok(entries) = std::fs::read_dir(cache) {
            for file in entries.flatten() {
                let name = file.file_name();
                if name.to_str().and_then(|n| n.strip_prefix(".render-"))
                    .and_then(|n| n.strip_suffix(".part"))
                    .is_some_and(|id| id.len() == 6 && id.bytes().all(|b| b.is_ascii_alphanumeric()))
                    && file.file_type().is_ok_and(|kind| kind.is_file())
                {
                    let _ = std::fs::remove_file(file.path());
                }
            }
        }
        Self::open_engine(folder, asset_folder, u32::from(hosted), None)
    }

    pub(super) fn open_render(folder: &Path, asset_folder: PathBuf, threads: u32) -> Result<Self> {
        Self::open_engine(folder, asset_folder, threads.max(1), Some(folder.to_owned()))
    }

    // 0 连接真实设备，非零值为虚拟设备的渲染线程预算。
    pub(super) fn open_engine(folder: &Path, asset_folder: PathBuf, hosted_threads: u32, scratch: Option<PathBuf>) -> Result<Self> {
        let dll = std::env::current_exe()?.with_file_name("music_agent_engine.dll");
        // 适配库只从当前可执行文件所在目录加载，句柄在库卸载前销毁。
        unsafe {
            let library =
                Library::new(&dll).map_err(|e| format!("无法载入 {}：{e}", dll.display()))?;
            let create = *library.get::<unsafe extern "C" fn(*const u16, u32, *const u16) -> Handle>(
                b"ma_create",
            )?;
            let destroy = *library.get(b"ma_destroy")?;
            let project = *library.get(b"ma_set_project")?;
            let difference = *library.get(b"ma_set_difference")?;
            let play = *library.get(b"ma_play")?;
            let record_start = *library.get(b"ma_record_start")?;
            let input_routes = *library.get(b"ma_input_routes_v5")?;
            let slot_release = *library.get(b"ma_slot_release")?;
            let record_stop = *library.get(b"ma_finish_recording")?;
            let midi_inputs = *library.get(b"ma_midi_inputs")?;
            let midi_record_start = *library.get(b"ma_midi_record_start_v2")?;
            let midi_record_stop = *library.get(b"ma_midi_record_stop")?;
            let set_metronome = *library.get(b"ma_set_metronome")?;
            let read_wav = *library.get(b"ma_read_wav")?;
            let read_midi = *library.get(b"ma_read_midi")?;
            let audio_waveform = *library.get(b"ma_audio_waveform")?;
            let release_audio_files = *library.get(b"ma_release_audio_files")?;
            let state = *library.get(b"ma_state")?;
            let seek = *library.get(b"ma_seek")?;
            let set_loop = *library.get(b"ma_set_loop")?;
            let preview_note = *library.get(b"ma_preview_note")?;
            let computer_midi_note = *library.get(b"ma_computer_midi_note")?;
            let start_instrument_preview = *library.get(b"ma_start_instrument_preview")?;
            let stop_instrument_preview = *library.get(b"ma_stop_instrument_preview")?;
            let instrument_preview_state = *library.get(b"ma_instrument_preview_state")?;
            let instrument_fallback = *library.get(b"ma_instrument_fallback")?;
            let all_notes_off = *library.get(b"ma_all_notes_off")?;
            let level = *library.get(b"ma_stereo_level")?;
            let master_meter = *library.get(b"ma_master_meter")?;
            let reopen = *library.get(b"ma_reopen_device")?;
            let vst3_paths = *library.get(b"ma_vst3_paths")?;
            let choose_vst3 = *library.get(b"ma_choose_vst3")?;
            let choose_wav = *library.get(b"ma_choose_wav")?;
            let choose_midi = *library.get(b"ma_choose_midi")?;
            let choose_audio = *library.get(b"ma_choose_audio")?;
            let choose_stems_directory = *library.get(b"ma_choose_stems_directory")?;
            let choose_video = *library.get(b"ma_choose_video")?;
            let choose_sfz = *library.get(b"ma_choose_sfz")?;
            let stretch_wav = *library.get(b"ma_render_warped_audio")?;
            let open_plugin_ui = *library.get(b"ma_open_plugin_ui")?;
            let close_plugin_ui = *library.get(b"ma_close_plugin_ui")?;
            let plugin_ui_is_open = *library.get(b"ma_plugin_ui_is_open")?;
            let plugin_state = *library.get(b"ma_plugin_state")?;
            let plugin_parameters = *library.get(b"ma_plugin_parameters")?;
            let plugin_info = *library.get(b"ma_plugin_info")?;
            let vst3_parameter_ids = *library.get(b"ma_vst3_parameter_ids")?;
            let builtin_effect_parameters = *library.get(b"ma_builtin_effect_parameters")?;
            let vst3_effect_parameters = *library.get(b"ma_vst3_effect_parameters")?;
            let set_plugin_parameter = *library.get(b"ma_set_plugin_parameter")?;
            let export_start = *library.get(b"ma_export_start_checked")?;
            let export_step = *library.get(b"ma_export_step")?;
            let export_cancel = *library.get(b"ma_export_cancel")?;
            let render_window = *library.get(b"ma_render_window_spec")?;
            let pump_messages = *library.get(b"ma_pump_messages")?;
            let hosted_block = *library.get(b"ma_hosted_block")?;
            let check_factory_samples = *library.get(b"ma_check_factory_samples")?;
            #[cfg(barstride_local_verify)]
            let test_midi_block = *library.get(b"ma_test_midi_block")?;
            let path = wide(folder);
            let runtime = dll.parent().ok_or("未找到运行时目录")?;
            let factory = std::env::var_os("BARSTRIDE_INSTRUMENTS")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    let adjacent = runtime.join("instruments");
                    if let Some(data) = super::agent_worker::installed_data_directory() {
                        return data.join("instruments");
                    }
                    if adjacent.is_dir() {
                        return adjacent;
                    }
                    runtime.ancestors()
                        .find(|directory| directory.file_name().is_some_and(|name| name == ".barstride"))
                        .unwrap_or(runtime)
                        .join("instruments")
                });
            let factory_folder = std::path::absolute(factory)?;
            let factory = wide(&factory_folder);
            let devices = super::devices::DeviceControl::load(&library)?;
            let handle = NonNull::new(create(path.as_ptr(), hosted_threads, factory.as_ptr()))
                .ok_or("无法初始化 Tracktion")?;
            Ok(Self {
                devices: devices.open(handle, hosted_threads != 0),
                handle,
                destroy,
                project,
                difference,
                play,
                prepare_capture: *library.get(b"ma_prepare_capture")?,
                record_start,
                input_routes,
                record_stop,
                midi_inputs,
                midi_record_start,
                midi_record_stop,
                set_metronome,
                read_wav,
                read_midi,
                audio_waveform,
                release_audio_files,
                asset_folder,
                verified_audio: RefCell::default(),
                wave_spans: RefCell::default(),
                scratch,
                factory_folder,
                interrupted_load: false, guarded_session:false,
                restored_plugins: HashMap::new(),
                isolated_effects: HashMap::new(),
                slot_release,
                vst3_catalog: RefCell::new(super::surge::managed().into_iter().collect()),
                state,
                seek,
                set_loop,
                preview_note,
                computer_midi_note,
                start_instrument_preview,
                stop_instrument_preview,
                instrument_preview_state,
                instrument_fallback,
                all_notes_off,
                level,
                master_meter,
                reopen,
                vst3_paths,
                choose_vst3,
                choose_wav, choose_midi, choose_audio, choose_stems_directory, choose_sfz, choose_video, stretch_wav,
                open_plugin_ui,
                close_plugin_ui,
                plugin_ui_is_open,
                surge_state: *library.get(b"ma_surge_state")?,
                instrument_parameters: *library.get(b"ma_vst3_instrument_parameters")?,
                plugin_state,
                plugin_parameters,
                plugin_info, vst3_parameter_ids, scan_failures: RefCell::default(),
                builtin_effect_parameters, vst3_effect_parameters,
                set_plugin_parameter,
                export_start,
                export_step,
                export_cancel,
                render_window,
                pump_messages,
                hosted_block,
                prepare_factory: *library.get(b"ma_prepare_factory")?,
                check_factory_samples,
                #[cfg(barstride_local_verify)]
                test_midi_block,
                _dll: std::sync::Arc::new(library),
            })
        }
    }

    pub(super) fn pump_messages(&self) {
        unsafe { (self.pump_messages)() }
    }

    pub(super) fn safe_plugins() -> bool {
        static SAFE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *SAFE.get_or_init(|| std::env::args_os().skip(1).any(|arg| arg == "--safe-plugins"))
    }

    pub(super) fn safe_mode(&self) -> bool {self.guarded_session || Self::safe_plugins()}

    pub(super) fn skipped_plugins<'a>(&'a self, song: &'a Song) -> impl Iterator<Item=(u32,u32,&'a str)> {
        song.vst3_slots().filter_map(|(track,slot,path,uid)| {
            (self.safe_mode() && !self.restored_plugins.get(&(track,slot))
                .is_some_and(|(file,class)| file == path && Some(class.as_str()) == uid))
                .then_some((track,slot,path))
        })
    }

    pub(super) fn require_plugins(&self, song: &Song) -> Result<()> {
        if let Some((track,slot,_)) = self.skipped_plugins(song).next() {
            return Err(format!("安全模式已跳过轨道 #{track} 插件槽 #{slot}，请先恢复插件再渲染").into());
        }
        Ok(())
    }

    pub fn set_project(&self, song: &Song) -> Result<()> {
        self.set_playback_project(song, false)
    }

    pub(super) fn refresh_midi(&self, song:&Song)->Result<()> {
        let update=unsafe{self._dll.get::<Project>(b"ma_refresh_midi")?};
        let applied=self.with_tracks(song,|tracks,clock|unsafe{
            update(self.handle.as_ptr(),tracks.as_ptr(),tracks.len(),clock)
        })?;
        ensure(applied==1,"播放图需要完整同步")
    }

    fn isolated_projection<'a>(&self, song: &'a Song, difference: bool) -> Result<std::borrow::Cow<'a, Song>> {
        let mut view = std::borrow::Cow::Borrowed(song);
        if !self.has_isolated_effects() { return Ok(view); }
        for (track, slot, _, _) in song.vst3_slots() {
            if let Some(worker) = self.isolated_effects.get(&(track, slot))
                && !song.tracks.iter().any(|t| t.id == track && t.frozen.is_some()) {
                ensure(!difference, "差分播放不能与正式走带共用隔离效果，请先渲染试听")?;
                worker.project(view.to_mut(), track, slot)?;
            }
        }
        Ok(view)
    }

    pub(super) fn check_isolated_effects(&self, song: &Song) -> Result<()> {
        self.isolated_projection(song, false).map(|_| ())
    }

    pub(super) fn set_playback_project(&self, song: &Song, difference: bool) -> Result<()> {
        let update = if difference { self.difference } else { self.project };
        let view = self.isolated_projection(song, difference)?;
        let result = self.with_tracks(view.as_ref(), |tracks, clock| unsafe {
            update(self.handle.as_ptr(), tracks.as_ptr(), tracks.len(), clock)
        })?;
        match result {
            1 => Ok(()),
            2 => Err("无法加载音频素材、轨道乐器、效果或插件参数".into()),
            _ => Err("Tracktion 未能同步工程".into()),
        }
    }

    pub fn render_excerpt(&self, song: &Song, path: &Path, range: Range<u32>) -> Result<()> {
        let pcm = self.render_measurement(song, path.parent().ok_or("试听文件缺少目录")?, range)?;
        pcm.write_audition(path)
    }

    pub(super) fn render_measurement(
        &self,
        song: &Song,
        folder: &Path,
        range: Range<u32>,
    ) -> Result<super::analysis::Measurement> {
        let scratch = tempfile::tempdir_in(folder)?;
        let path = scratch.path().join("measurement.wav");
        self.render_range(song, &path, range)?;
        super::analysis::Measurement::open(&path)
    }

    pub(super) fn render_stem(&self, song: &Song, path: &Path, range: Range<u32>) -> Result<()> {
        // 冻结文件会代替原轨参与正式导出，必须检查实际离线实例并保护源文件。
        let inputs = self.render_inputs(song)?;
        let mut options = super::render::RenderSpec::window(range.start, range.end, true);
        if let Some(mut worker)=super::render::offline::Worker::start(self,song,path.to_owned(),&mut options,1)? {
            while worker.step(&mut options)?.is_some(){self.pump_messages();}
        } else {
            while self.step_wav_export()?.is_some() {}
        }
        drop(inputs);
        self.render_inputs(song)?;
        Ok(())
    }

    fn render_range(
        &self,
        song: &Song,
        path: &Path,
        range: Range<u32>,
    ) -> Result<()> {
        self.require_plugins(song)?;
        let mut options = super::render::RenderSpec::window(range.start, range.end, false);
        if self.contains_isolated_effect(song) {
            let mut worker = super::render::offline::Worker::start(self, song, path.to_owned(), &mut options, 1)?
                .ok_or("隔离效果须使用独立渲染进程")?;
            while worker.step(&mut options)?.is_some() { self.pump_messages(); }
            return Ok(());
        }
        let path = wide(path);
        let result = self.with_tracks(song, |tracks, clock| unsafe {
            (self.render_window)(
                self.handle.as_ptr(),
                tracks.as_ptr(),
                tracks.len(),
                clock,
                path.as_ptr(),
                &mut options,
            )
        })?;
        match result {
            1 => Ok(()),
            3 => Err("片段渲染缺少 VST3 插件".into()),
            4 => Err("片段渲染缺少出厂音色".into()),
            5 => Err("片段渲染引用的 VST3 参数已不可用，请检查参数和自动化".into()),
            2 => Err("片段渲染无法加载音频素材、轨道乐器、效果或插件参数".into()),
            _ => Err("片段渲染失败，请检查音频图和输出目录".into()),
        }
    }

    fn cached_audio(&self, path:&Path) -> bool {
        let Ok(meta) = path.metadata() else {return false};
        let Ok(time) = meta.modified() else {return false};
        let stamp = (time,meta.len());
        if self.verified_audio.borrow().get(path)==Some(&stamp) { return true; }
        let Ok(expected) = std::fs::read_to_string(path.with_extension("sha256")) else {return false};
        if !super::project_assets::file_digest(path).is_ok_and(|p|p.0==expected) { return false; }
        self.verified_audio.borrow_mut().insert(path.to_owned(),stamp);
        true
    }

    pub(super) fn begin_prepare_stretch(&self, song: &Song) -> Result<Option<StretchPreparation>> {
        let timing = song.timing();
        let available = song.available_assets(&self.asset_folder);
        let song = available.as_ref();
        let mut plans = Vec::new();
        let mut scheduled = std::collections::HashSet::new();
        for clip in song.tracks.iter().flat_map(|track| continuous_audio(&track.audio_clips, &timing, None)) {
            if let Some(plan) = self.stretch_plan(&clip, &timing)?
                && scheduled.insert(plan.path.clone()) && !self.cached_audio(&plan.path)
            { plans.push(plan); }
        }
        if plans.is_empty() { return Ok(None); }
        let dll = self._dll.clone();
        let stretch = self.stretch_wav;
        let (sender, receiver) = std::sync::mpsc::channel();
        let worker = AudioWorker::start("音频拉伸", move |cancelled| {
            let _dll = dll;
            let result = plans.iter().try_for_each(|plan| {
                plan.render(stretch, Some(cancelled)).map_err(|error| error.to_string())
            });
            let _ = sender.send(result);
        })?;
        Ok(Some(StretchPreparation { receiver, _worker: worker }))
    }

    fn stretch_plan(&self, clip: &AudioClip, timing: &super::song::TimeMap) -> Result<Option<StretchPlan>> {
        use std::hash::{Hash, Hasher};
        if clip.stretch_ticks.is_none() && clip.unprocessed() && clip.loop_ticks.is_none() { return Ok(None); }
        let (frames,cycle,points)=Self::stretch_map(clip,timing)?;
        let source_path = self.asset_folder.join(&clip.file);
        let source_metadata = std::fs::metadata(&source_path)?;
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        let version = if clip.tuning.curve.len() > 1 && (clip.tuning.preserve_formants || cycle != 0) {
            "signalsmith-1.4.0-v6"
        } else { "signalsmith-1.4.0-v5" };
        (version, &clip.file, source_metadata.len(), source_metadata.modified()?, clip.offset,
            frames, cycle, clip.loop_phase_frames, clip.semitones, &clip.tuning, &points).hash(&mut hasher);
        let cache = self.scratch.clone().unwrap_or_else(||self.asset_folder.with_extension("barstride-stretch-cache"));
        let path = cache.join(format!("{:016x}.wav", hasher.finish()));
        Ok(Some(StretchPlan { path, source: source_path, offset: clip.offset,
            frames, semitones: clip.semitones, tuning: clip.tuning.clone(), cycle, phase: clip.loop_phase_frames, points }))
    }

    pub(super) fn validate_stretch(clip:&AudioClip,timing:&super::song::TimeMap)->Result<()> {
        Self::stretch_map(clip,timing).map(|_|())
    }

    fn stretch_map(clip:&AudioClip,timing:&super::song::TimeMap)->Result<(u64,u64,Vec<StretchPoint>)> {
        let mut points = Vec::new();
        let output_frames = clip.output_frames(timing);
        let cycle = clip.loop_ticks.map_or(0, |_| clip.frames);
        clip.tuning.validate(clip.semitones, clip.source_frames)?;
        clip.validate_warp()?;
        let phase = clip.warp_phase.unwrap_or_default();
        let map_source = |elapsed: u32, length: u32| -> u64 {
            let pos = u64::from(phase) + u64::from(elapsed);
            let length64 = u64::from(length);
            (pos / length64) * clip.frames + clip.mapped_frame((pos % length64) as u32, length)
                - clip.mapped_frame(phase, length)
        };
        let frames = if let Some(length) = clip.stretch_ticks {
            let end = clip.start.checked_add(clip.loop_ticks.unwrap_or(length)).ok_or("拉伸超出时间轴")?;
            let start_frame = timing.frame(clip.start, clip.sample_rate);
            let mut micros = timing.points.iter().rev().find(|point| point.tick <= clip.start)
                .map_or(timing.micros_per_quarter, |point| point.micros_per_quarter);
            for point in timing.points.iter().filter(|point| point.tick > clip.start && point.tick < end) {
                if std::mem::replace(&mut micros, point.micros_per_quarter) == point.micros_per_quarter { continue; }
                let source_end = map_source(point.tick - clip.start, length);
                let output_end = timing.frame(point.tick, clip.sample_rate) - start_frame;
                points.push(StretchPoint { source_end, output_end });
            }
            if !clip.warp.is_empty() {
                let first = i64::from(clip.start) - i64::from(phase);
                for base in (first..i64::from(end)).step_by(length as usize) {
                    ensure(points.len() < 65536, "循环对拍分段过多，请缩短循环范围")?;
                    for tick in clip.warp.iter().map(|&(_, tick)| tick).chain([length]) {
                        let at = base + i64::from(tick);
                        if at <= i64::from(clip.start) || at >= i64::from(end) { continue; }
                        let at = at as u32;
                        points.push(StretchPoint {
                            source_end: map_source(at - clip.start, length),
                            output_end: timing.frame(at, clip.sample_rate) - start_frame,
                        });
                    }
                }
                points.sort_unstable_by_key(|p| p.output_end);
                points.dedup_by_key(|p| (p.source_end, p.output_end));
            }
            map_source(end - clip.start, length)
        } else if cycle != 0 {
            output_frames
        } else {
            clip.frames
        };
        points.push(StretchPoint { source_end: frames, output_end: output_frames });
        let (mut input, mut output) = (0, 0);
        for point in &points {
            let source = point.source_end.saturating_sub(input);
            let target = point.output_end - output;
            ensure(source > 0 && target > 0 && source <= target.saturating_mul(4) && target <= source.saturating_mul(4),
                "音频拉伸每段支持 0.25–4 倍，请调整原始拍数或工程速度")?;
            (input, output) = (point.source_end, point.output_end);
        }
        Ok((frames,cycle,points))
    }

    pub(super) fn prepared_audio(&self, song: &Song, clip: &AudioClip) -> Result<Option<(u64,u64,PathBuf,u64)>> {
        let timing = song.timing();
        // 同一工程修订按轨首次请求时构建，缩放和轮询复用播放段。
        let mut cache = self.wave_spans.borrow_mut();
        if cache.0 != song.revision {
            cache.0 = song.revision;
            cache.1.clear();
        }
        if !cache.1.contains_key(&clip.id) {
            let track = song.audio_clip(clip.id).ok_or("未找到音频片段")?.0;
            let mut positions = HashMap::new();
            let spans: Vec<_> = continuous_audio(&track.audio_clips,&timing,Some(&mut positions))
                .into_iter().map(Arc::new).collect();
            cache.1.extend(positions.into_iter().map(|(id,i)| (id,spans[i].clone())));
        }
        let span = cache.1.get(&clip.id).ok_or("未找到连续播放段")?;
        let Some(plan) = self.stretch_plan(span, &timing)? else { return Ok(None); };
        ensure(self.cached_audio(&plan.path), "调音缓存尚未就绪，请等待播放同步")?;
        let offset = if span.stretch_ticks.is_some() && span.loop_ticks.is_none() {
            timing.frame(clip.start,clip.sample_rate)-timing.frame(span.start,span.sample_rate)
        } else {
            ((clip.clock_start(&timing) - span.clock_start(&timing) + timing.frame_units()/2) / timing.frame_units()) as u64
        };
        Ok(Some((clip.output_frames(&timing).min(span.output_frames(&timing).saturating_sub(offset)),offset,plan.path,span.output_frames(&timing))))
    }

    fn stretched_audio(&self, clip: &AudioClip, timing: &super::song::TimeMap) -> Result<Option<(AudioClip, PathBuf)>> {
        let Some(plan) = self.stretch_plan(clip, timing)? else { return Ok(None); };
        if !self.cached_audio(&plan.path) { plan.render(self.stretch_wav, None)?; }
        let output_frames = clip.output_frames(timing);
        let mut rendered = clip.clone();
        rendered.source_frames = output_frames;
        rendered.frames = output_frames;
        rendered.offset = 0;
        rendered.fit_output_fades();
        Ok(Some((rendered, plan.path)))
    }

    pub(super) fn clean_stretch_cache(&self) -> Result<()> {
        let cache = self.scratch.clone().unwrap_or_else(||self.asset_folder.with_extension("barstride-stretch-cache"));
        let files = match std::fs::read_dir(cache) {
            Ok(files) => files,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let mut paths = Vec::new();
        for file in files {
            let file = file?;
            let name = file.file_name();
            let Some(name) = name.to_str() else { continue; };
            if file.file_type()?.is_file() && (name.strip_suffix(".wav").or_else(||name.strip_suffix(".sha256")).is_some_and(|stem| stem.len() == 16 && stem.bytes().all(|byte| byte.is_ascii_hexdigit()))
                || name.strip_suffix(".notes").or_else(||name.strip_suffix(".sections")).is_some_and(|stem| stem.len()==64 && stem.bytes().all(|byte|byte.is_ascii_hexdigit()))) {
                paths.push(file.path());
            }
        }
        if paths.is_empty() {
            return Ok(());
        }
        self.release_audio_file_paths(&paths)?;
        self.verified_audio.borrow_mut().clear();
        for path in paths {
            if let Err(error) = std::fs::remove_file(&path)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                return Err(format!("无法删除拉伸缓存 {}：{error}", path.display()).into());
            }
        }
        Ok(())
    }

    pub(super) fn release_audio_file_paths(&self, paths: &[PathBuf]) -> Result<()> {
        let wide_paths = paths.iter().map(|path| wide(path)).collect::<Vec<_>>();
        let pointers = wide_paths.iter().map(|path| path.as_ptr()).collect::<Vec<_>>();
        ensure(
            unsafe { (self.release_audio_files)(self.handle.as_ptr(), pointers.as_ptr(), pointers.len()) } == 1,
            "无法释放项目音频素材",
        )
    }

    pub(super) fn mask_slot(view: &mut Song, track:u32, slot:u32) -> Result<()> {
        let effects = if track == 0 { &mut view.master_effects } else {
            let t = view.track_mut(track)?;
            if slot == 0 { t.instrument_uid = None; return Ok(()); }
            &mut t.effects
        };
        if let Some(fx) = effects.iter_mut().find(|fx| fx.id == slot)
            && let super::song::EffectSource::Vst3 { class_uid, .. } = &mut fx.source {
            *class_uid = None;
        }
        Ok(())
    }

    fn with_tracks<T>(&self, song: &Song, call: impl FnOnce(&[TrackView], ProjectClock) -> T) -> Result<T> {
        self.with_tracks_until(song, song.end(), call)
    }

    fn with_tracks_until<T>(&self, song:&Song, project_end:u32, call:impl FnOnce(&[TrackView], ProjectClock)->T)->Result<T> {
        let midi = super::midi_chain::project(song)?;
        let song = midi.as_ref();
        let mut available = song.available_assets(&self.asset_folder);
        // 仅移除播放副本中的类标识。原生层在枚举插件前检查空 UID，保留缺件占位。
        if self.safe_mode() {
            for (track,slot,_) in self.skipped_plugins(song) {
                let view = available.to_mut();
                Self::mask_slot(view, track, slot)?;
            }
        }
        let song = available.as_ref();
        let projection;
        let song = if song.tracks.iter().any(|track| track.frozen.is_some()) {
            let mut playback = song.clone();
            for track in &mut playback.tracks {
                let Some(frozen) = &track.frozen else {
                    continue;
                };
                if !self.asset_folder.join(&frozen.audio.file).is_file() {
                    continue;
                }
                let mut audio = frozen.audio.clone();
                let max_frames = song.timing().frame(project_end, audio.sample_rate);
                audio.frames = audio.frames.min(max_frames);
                track.kind = TrackKind::Audio;
                track.audio_clips = vec![audio];
                track.clips.clear();
                track.instrument = None;
                track.instrument_uid = None;
                track.user_sfz = None;
                track.instrument_state = None;
                track.effects.clear();
                track.plugin_parameters.clear();
                track.automation.clear();
                track.mix_automation.retain(|lane| !lane.target.pre_fader());
            }
            projection = playback;
            &projection
        } else {
            song
        };
        let routing = song.routing();
        let data: Vec<_> = song
            .tracks
            .iter()
            .map(|track| {
                let timing = song.timing();
                let mut audio_paths = Vec::new();
                let mut audio_clips = Vec::new();
                for clip in continuous_audio(&track.audio_clips, &timing, None) {
                    let (clip, path) = match self.stretched_audio(&clip, &timing)? {
                        Some(rendered) => rendered,
                        None => { let path = self.asset_folder.join(&clip.file); (clip, path) },
                    };
                    audio_paths.push(wide(&path));
                    audio_clips.push(clip);
                }
                let mpe=super::mpe::enabled(song,track);
                let lanes=expression_lanes(song,track);
                let ranges=if track.clips.len()>1 {bend_ranges(song,track)}else{vec![]};
                // shortcut: 极密集重叠时只补片首，原事件仍完整播放。改用轨级控制节点后可移除此限制。
                let mut extra=0usize;
                let full_chase=lanes.values().all(|lane|track.clips.iter().all(|c|{
                    let end=c.start+song.pattern(c).length;
                    extra=extra.saturating_add(lane.partition_point(|e|e.0<end)-lane.partition_point(|e|e.0<c.start));
                    extra<=1_000_000
                }));
                if !full_chase {eprintln!("轨道 #{} 的重叠表情过密，仅在片段起点追溯，跳转请核听",track.id);}
                // MPE 轨共用一组成员通道。将重叠片段的事件合成一个只读播放节点，保留工程片段身份。
                let controls:Vec<Vec<_>>=if mpe {
                    // FourOsc 已直接设置低区，重复发送 RPN 会让正在演奏的成员失声。
                    vec![super::mpe::messages(song,track,track.instrument.is_some())?.into_iter().map(|(tick,[status,a,b])|
                        MidiControlView{tick,controller:0x10000|status as u32,value:a as u32|((b as u32)<<8)}).collect()]
                }else{track.clips.iter().map(|clip| {
                    let events=&song.pattern(clip).midi_controls;
                    let n=ranges.partition_point(|(at,_)|*at<clip.start);
                    let inherited=ranges[..n].last().and_then(|(_,v)|*v)
                        .filter(|_|!events.iter().take_while(|e|e.tick==0).any(|e|e.controller.parameter_message()))
                        .map(|[semi,cents]|MidiControlEvent::bend_range(0,semi,cents));
                    let mut controls=Vec::new();
                    for (key,lane) in &lanes {
                        let n=lane.partition_point(|e|e.0<clip.start);
                        let end=clip.start+song.pattern(clip).length;
                        if n>0 && lane.get(n).is_none_or(|e|e.0!=clip.start) {
                            controls.push(MidiControlView{tick:0,controller:key.number(),value:lane[n-1].1});
                        }
                        // 同轨重叠时，前段结束后仍须能从后段节点追到交叠处的最后一次变化。
                        if !full_chase {continue;}
                        for &(tick,value) in lane[n..].iter().take_while(|e|e.0<end){
                            controls.push(MidiControlView{tick:tick-clip.start,controller:key.number(),value});
                        }
                    }
                    let real=|event:&MidiControlEvent|MidiControlView{
                        tick:event.tick,controller:event.controller.number(),value:event.value,
                    };
                    let mut all:Vec<_>=inherited.iter().flatten().map(real).chain(controls).chain(events.iter().filter(|e|!full_chase || !lanes.contains_key(&e.controller)).map(real)).collect();
                    if !lanes.is_empty(){all.sort_by_key(|e|e.tick);}
                    all
                }).collect()};
                Ok(TrackBacking {
                    sends: track.sends.iter().map(|s| SendView {
                        bus: s.bus, db: s.db, tap: s.tap,
                        enabled: u32::from(routing.sends.contains(&(track.id, s.bus))),
                    }).collect(),
                    audio_paths,
                    audio_clips,
                    clips: track
                        .clips
                        .iter()
                        .zip(&controls)
                        .map(|(c, controls)| {
                            let pattern = song.pattern(c);
                            ClipView {
                                id: c.id,
                                start: if mpe {0}else{c.start},
                                length: if mpe {track.clips.iter().map(|c|c.start+song.pattern(c).length).max().unwrap_or(0)} else {pattern.length},
                                notes: pattern.notes.as_ptr(),
                                note_count: if mpe {0}else{pattern.notes.len()},
                                controls: controls.as_ptr(),
                                control_count: controls.len(),
                            }
                        })
                        .collect(),
                    _controls: controls,
                    instrument: if let Some(source) = &track.user_sfz {
                        wide(&source.path(&self.asset_folder))
                    } else if track.kind == TrackKind::Midi && track.instrument.is_none()
                        && track.builtin_instrument == super::song::BuiltinInstrument::CustomDrums {
                        let folder=self.scratch.as_ref().unwrap_or(&self.asset_folder);
                        if self.scratch.is_some() {
                            for pad in track.drum_pads.values() {
                                let dest=folder.join(&pad.file);
                                if !dest.exists(){std::fs::copy(self.asset_folder.join(&pad.file),dest)?;}
                            }
                        }
                        wide(&super::drum_pads::mapping(self, folder, &track.drum_pads)?)
                    } else {
                        let path = Path::new(track.instrument.as_deref().unwrap_or_default());
                        if track.instrument_uid.as_deref().is_some_and(super::surge::is_surge)
                            && !path.exists() && let Some(plugin) = super::surge::managed() {
                            wide(Path::new(&plugin.path))
                        } else {
                            wide(path)
                        }
                    },
                    instrument_state: wide_text(track.instrument_state.as_deref()),
                    instrument_uid: wide_text(track.instrument_uid.as_deref()),
                    effects: EffectChain::new(&track.effects),
                    parameters: track
                        .plugin_parameters
                        .iter()
                        .map(|parameter| ParameterView {
                            slot: parameter.effect_id.unwrap_or(0),
                            index: parameter.parameter,
                            value: parameter.value,
                        })
                        .chain(track.instrument_macros.iter().filter(|_| track.kind == TrackKind::Midi && track.instrument.is_none())
                            .map(|(id, value)| ParameterView { slot: u32::MAX, index: *id as u32, value: u32::from(*value) }))
                        .collect(),
                    automation: automation_views(&track.automation, &track.mix_automation),
                })
            })
            .collect::<Result<_>>()?;
        let audio: Vec<Vec<_>> = song
            .tracks
            .iter()
            .zip(&data)
            .map(|(track, data)| {
                data.audio_clips
                    .iter()
                    .zip(&data.audio_paths)
                    .map(|(clip, path)| {
                        let frozen = track.frozen.as_ref().is_some_and(|f| f.audio.id == clip.id);
                        AudioClipView {
                            id: clip.id,
                            end: if frozen {
                                project_end
                            } else {
                                clip.start + clip.length(&song.timing()) as u32
                            },
                            sample_rate: clip.sample_rate,
                            gain_centidb: clip.gain_centidb,
                            fade_in_ns: clip.fade_in_ms.0,
                            fade_out_ns: clip.fade_out_ms.0,
                            start_tick: clip.start_tick(),
                            offset: clip.offset,
                            frames: clip.frames,
                            path: path.as_ptr(),
                            frozen: u32::from(frozen),
                        }
                    })
                    .collect()
            })
            .collect();
        let tracks: Vec<_> = song
            .tracks
            .iter()
            .zip(&data)
            .zip(&audio)
            .map(
                |((track, data), audio)| TrackView {
                    id: track.id,
                    midi_channel: track.midi_channel.unwrap_or_default().into(),
                    gain: track.mix.db,
                    pan: track.mix.pan,
                    output_enabled: u32::from(routing.outputs.contains(&track.id)),
                    trigger_enabled: u32::from(routing.triggers.contains(&track.id)),
                    builtin_instrument: track.builtin_preset.map_or(track.builtin_instrument as u32, |preset| preset as u32),
                    bus: u32::from(track.kind == TrackKind::Bus),
                    output_bus: track.output_bus.unwrap_or(0),
                    sends: data.sends.as_ptr(),
                    send_count: data.sends.len(),
                    clips: data.clips.as_ptr(),
                    clip_count: data.clips.len(),
                    instrument: data.instrument.as_ptr(),
                    instrument_state: data.instrument_state.as_ptr(),
                    instrument_uid: data.instrument_uid.as_ptr(),
                    effects: data.effects.views.as_ptr(),
                    effect_count: data.effects.views.len(),
                    parameters: data.parameters.as_ptr(),
                    parameter_count: data.parameters.len(),
                    automation: data.automation.as_ptr(),
                    automation_count: data.automation.len(),
                    audio_clips: audio.as_ptr(),
                    audio_clip_count: audio.len(),
                    audio: u32::from(track.kind == TrackKind::Audio),
                },
            )
            .collect();
        let master_effects = EffectChain::new(&song.master_effects);
        let master_automation = automation_views(&song.master_automation, &song.master_mix_automation);
        let master_parameters: Vec<_> = song.master_parameters.iter().map(|value| ParameterView {
            slot: value.effect_id.unwrap_or(0), index: value.parameter, value: value.value,
        }).collect();
        let boundaries: Vec<_> = song.timing().boundaries().map(|(point, _)| point).collect();
        // C++ 在调用返回前读取所有借用的数据，播放对象只保留自己的副本。
        Ok(call(
            &tracks,
            ProjectClock {
                micros_per_quarter: song.timing().micros_per_quarter,
                numerator: song.time_sig_num,
                denominator: song.time_sig_den,
                master_db: song.master_db,
                points: boundaries.as_ptr(),
                count: boundaries.len(),
                effects: master_effects.views.as_ptr(),
                effect_count: master_effects.views.len(),
                parameters: master_parameters.as_ptr(),
                parameter_count: master_parameters.len(),
                automation: master_automation.as_ptr(),
                automation_count: master_automation.len(),
            },
        ))
    }

    pub fn play(&self, playing: bool, tick: Option<f64>) -> Result<()> {
        let started = unsafe {
            (self.play)(
                self.handle.as_ptr(),
                u32::from(playing),
                tick.unwrap_or(-1.0),
            )
        };
        ensure(started == 1, "播放暂不可用，请检查音频输出设备")
    }

    pub(super) fn prepare_capture(&self) -> Result<String> {
        let frames = self.devices.inspect(None)?.residual_frames;
        native_response(unsafe { (self.prepare_capture)(self.handle.as_ptr(), frames) }, "无法登记本次录音")
    }

    fn input_rows(routes: &[super::devices::TrackInput]) -> Vec<InputRoute> {
        routes.iter().map(|r| InputRoute {
            source: [r.track, r.channel, r.stereo.into(), r.armed.into(), r.monitor as u32],
            primary: super::devices::Cue { output: r.cue_output.unwrap_or(u32::MAX), db: r.cue_db, pan: r.cue_pan },
            cues: r.cues.as_ptr(), count: r.cues.len(),
            playback: r.playback.as_ptr(), playback_count: r.playback.len(),
        }).collect()
    }

    pub(super) fn set_cue_levels(&self, routes: &[super::devices::TrackInput]) -> Result<()> {
        let rows = Self::input_rows(routes);
        unsafe {
            let update = self._dll.get::<unsafe extern "C" fn(Handle, *const InputRoute, usize)->u32>(b"ma_set_cue_levels")?;
            ensure(update(self.handle.as_ptr(), rows.as_ptr(), rows.len()) == 1, "耳返路由已变化，请停止录音后重新接通")
        }
    }

    pub(super) fn route_inputs(&self, routes: &[super::devices::TrackInput], start: Option<u32>, count_in: bool, loop_end: u32) -> Result<()> {
        let rows = Self::input_rows(routes);
        if start.is_some() { std::fs::create_dir_all(&self.asset_folder)?; }
        let folder = wide(&self.asset_folder);
        match unsafe { (self.input_routes)(self.handle.as_ptr(), rows.as_ptr(), rows.len(),
            if start.is_some() {folder.as_ptr()} else {std::ptr::null()}, start.unwrap_or(0), count_in.into(), loop_end) } {
            1 => Ok(()),
            2 => Err("输入通道不可用，请在音频设备设置中核对启用的输入和通道顺序".into()),
            3 => Err("录音输入尚未接入播放图".into()),
            4 => Err("录音目标正在使用，无法重新绑定".into()),
            5 => Err("录音走带未启动，请检查待命和录音目录".into()),
            6 => Err("独立返听不可用，请检查伴奏轨、启用的输出对与监听增益".into()),
            _ => Err("无法建立录音输入，请核对录音目录与设备状态".into())
        }
    }

    pub(super) fn finish_bank(&self) -> Result<(Vec<(u32, u32, AudioClip)>, bool)> {
        let raw = unsafe { (self.record_stop)(self.handle.as_ptr(), 0) };
        let text = native_response(raw, "录音未生成可用片段，请核对工程素材目录")?;
        Ok(serde_json::from_str::<Option<_>>(&text)?.unwrap_or((Vec::new(),true)))
    }

    pub fn start_recording(&self, track: u32, tick: u32) -> Result<()> {
        self.start_audio_recording(track, tick, 0)
    }

    pub fn start_audio_recording(&self, track: u32, tick: u32, count_in: u32) -> Result<()> {
        std::fs::create_dir_all(&self.asset_folder)?;
        let folder = wide(&self.asset_folder);
        match unsafe {
            (self.record_start)(
                self.handle.as_ptr(),
                track,
                f64::from(tick),
                count_in,
                folder.as_ptr(),
            )
        } {
            1 => Ok(()),
            2 => Err("请在设置 → 音频设备中选择录音输入和通道".into()),
            _ => Err("Tracktion 无法开始录音，请检查输入设备和素材目录".into()),
        }
    }

    pub fn midi_inputs(&self) -> Result<Vec<MidiInput>> {
        let raw = unsafe { (self.midi_inputs)(self.handle.as_ptr()) };
        Ok(serde_json::from_str(&native_response(raw, "无法读取 MIDI 输入设备")?)?)
    }

    pub fn start_midi_recording(
        &self,
        track: u32,
        start: u32,
        count_in: u32,
        device: &str,
        mpe:bool,
    ) -> Result<()> {
        let device = wide_text(Some(device));
        let result = unsafe {
            (self.midi_record_start)(self.handle.as_ptr(), track, start, count_in, device.as_ptr(),u32::from(mpe))
        };
        match result {
            1 => Ok(()),
            2 => Err("MIDI 输入设备不可用，请刷新输入设备".into()),
            _ => Err("无法开始 MIDI 录弹".into()),
        }
    }

    pub fn finish_midi_recording(&self) -> Result<Option<MidiTake>> {
        let raw = unsafe { (self.midi_record_stop)(self.handle.as_ptr()) };
        Ok(serde_json::from_str(&native_response(raw, "无法收集 MIDI 录弹结果")?)?)
    }

    pub fn set_metronome(&self, enabled: bool) -> Result<()> {
        ensure(
            unsafe { (self.set_metronome)(self.handle.as_ptr(), u32::from(enabled)) } == 1,
            "无法切换节拍器",
        )
    }

    pub fn finish_recording(&self) -> Result<Option<(AudioClip,bool)>> {
        self.finish_audio(false)
    }

    pub(super) fn finish_audio(&self, discard: bool) -> Result<Option<(AudioClip,bool)>> {
        let raw = unsafe { (self.record_stop)(self.handle.as_ptr(), u32::from(discard)) };
        let response = native_response(raw, "录音没有生成可用片段")?;
        Ok(serde_json::from_str(&response)?)
    }

    pub(super) fn read_midi(&self, path: &Path) -> Result<MidiFile> {
        let path = wide(path);
        let raw = unsafe { (self.read_midi)(path.as_ptr()) };
        let response = native_response(raw, "无法读取 MIDI，请选择使用 PPQ 的完整 Format 0 或 1 文件")?;
        Ok(serde_json::from_str(&response)?)
    }

    pub(super) fn read_wav(&self, path: &Path) -> Result<(u32, u64)> {
        let path = wide(path);
        let mut sample_rate = 0;
        let frames = unsafe { (self.read_wav)(path.as_ptr(), &mut sample_rate) };
        ensure(
            frames != 0,
            "无法导入此 WAV，请选择完整的单声道或双声道 PCM WAV",
        )?;
        Ok((sample_rate, frames))
    }

    pub(super) fn audio_waveform(&self, clip: &AudioClip, song: Option<&Song>) -> Result<serde_json::Value> {
        let prepared = if let Some(song)=song && (clip.stretch_ticks.is_some() || !clip.unprocessed() || clip.loop_ticks.is_some()) {
            self.prepared_audio(song,clip)?
        } else { None };
        let (_,offset,path,frames)=prepared.unwrap_or_else(||(clip.frames,0,self.asset_folder.join(&clip.file),clip.source_frames));
        let path = wide(&path);
        let response = unsafe { (self.audio_waveform)(self.handle.as_ptr(),path.as_ptr(),clip.sample_rate,frames) };
        let mut result: serde_json::Value = serde_json::from_str(&native_response(response, "无法读取音频素材波形")?)?;
        if offset!=0 && result.is_object() { result["spanOffset"]=serde_json::json!(offset); }
        Ok(result)
    }

    pub fn status(&self) -> Transport {
        unsafe { (self.state)(self.handle.as_ptr()) }
    }

    pub fn seek(&self, tick: f64) -> Result<()> {
        ensure(
            unsafe { (self.seek)(self.handle.as_ptr(), tick) } == 1,
            "无法定位播放头",
        )
    }

    pub fn set_loop(&self, range: Option<Range<u32>>) -> Result<()> {
        let (enabled, start, end) = match range {
            Some(range) => (1, range.start, range.end),
            None => (0, 0, 0),
        };
        ensure(
            unsafe { (self.set_loop)(self.handle.as_ptr(), enabled, start, end) } == 1,
            "无法设置循环范围",
        )
    }

    pub(super) fn start_instrument_preview(&self, song: &Song, key: &str) -> Result<()> {
        ensure(!self.contains_isolated_effect(song), "音色预览不能与正式走带共用隔离效果")?;
        let key = wide_text(Some(key));
        let status = self.with_tracks(song, |tracks, clock| unsafe {
            (self.start_instrument_preview)(self.handle.as_ptr(), key.as_ptr(), tracks.as_ptr(), tracks.len(), clock)
        })?;
        ensure(status == 1, "无法试听音色，请检查音频设备与音色文件")
    }

    pub(super) fn stop_instrument_preview(&self) {
        unsafe { (self.stop_instrument_preview)(self.handle.as_ptr()) }
    }

    pub(super) fn instrument_preview_state(&self) -> InstrumentPreviewState {
        unsafe { (self.instrument_preview_state)(self.handle.as_ptr()) }
    }

    pub(super) fn instrument_fallback(&self, track: u32) -> Option<&'static super::instrument::InstrumentProfile> {
        super::instrument::profile_from_engine_id(unsafe { (self.instrument_fallback)(self.handle.as_ptr(), track) })
    }

    pub fn preview_note(&self, track: u32, pitch: u32, velocity: u32, on: bool) -> Result<()> {
        ensure(
            unsafe {
                (self.preview_note)(self.handle.as_ptr(), track, pitch, velocity, u32::from(on))
            } == 1,
            "无法试奏音符，请检查轨道和音频设备",
        )
    }

    pub fn computer_midi_note(&self, track: u32, pitch: u32, velocity: u32) -> Result<()> {
        let accepted = unsafe { (self.computer_midi_note)(self.handle.as_ptr(), track, pitch, velocity) };
        ensure(accepted == 1, "无法演奏电脑键盘音符")
    }

    pub fn all_notes_off(&self, track: Option<u32>) -> Result<()> {
        ensure(
            unsafe { (self.all_notes_off)(self.handle.as_ptr(), track.unwrap_or(0)) } == 1,
            "无法结束音符试奏",
        )
    }

    pub fn level(&self, track: u32) -> f32 {
        let [left, right] = self.stereo_level(track);
        left.max(right)
    }

    pub fn stereo_level(&self, track: u32) -> [f32; 2] {
        let level = unsafe { (self.level)(self.handle.as_ptr(), track) };
        [level.left, level.right]
    }

    pub(super) fn master_meter(&self) -> MasterMeter {
        unsafe { (self.master_meter)(self.handle.as_ptr()) }
    }

    pub fn reopen_device(&self) -> Result<()> {
        ensure(
            unsafe { (self.reopen)(self.handle.as_ptr()) } == 1,
            "未能重新打开音频设备",
        )?;
        self.devices.restore()
    }

    pub(super) fn discover_managed(&self) -> Option<Vst3Plugin> {
        self.vst3_catalog.borrow_mut().retain(super::surge::available);
        let p = super::surge::managed()?;
        if self.scan_failures.borrow().contains(&p.path) { return None; }
        let mut entries=self.vst3_catalog.borrow_mut();
        if !entries.iter().any(|v|v.class_uid==p.class_uid) { entries.push(p.clone()); }
        Some(p)
    }

    pub(super) fn vst3_catalog(&self) -> Vec<Vst3Plugin> {
        self.vst3_catalog.borrow().iter().filter(|plugin| plugin.instrument).cloned().collect()
    }

    pub(super) fn vst3_effects(&self) -> Vec<Vst3Plugin> {
        self.vst3_catalog.borrow().iter().filter(|plugin| !plugin.instrument).cloned().collect()
    }

    pub fn probe_vst3(path: &Path) -> Result<Vec<Vst3Plugin>> {
        ensure(!Self::safe_plugins(), "安全模式下关闭 VST3 探测")?;
        ensure(path.is_absolute() && path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("vst3")), "请指定 VST3 文件")?;
        let dll = std::env::current_exe()?.with_file_name("music_agent_engine.dll");
        unsafe {
            let library = Library::new(dll)?;
            let probe = library.get::<ProbeVst3>(b"ma_probe_vst3")?;
            Ok(serde_json::from_str(&native_response(probe(wide(path).as_ptr()), "VST3 识别失败")?)?)
        }
    }

    pub(super) fn plugin_info(&self, track: u32, slot: u32) -> Result<serde_json::Value> {
        let data = unsafe { (self.plugin_info)(self.handle.as_ptr(), track, slot) };
        let mut info: serde_json::Value = serde_json::from_str(&native_response(data, "无法读取插件端口")?)?;
        if let Some(worker) = self.isolated_effects.get(&(track, slot)) && info["isolation"].is_object() {
            worker.report(&mut info["isolation"])?;
        }
        Ok(info)
    }

    pub(super) fn vst3_parameter_ids(&self, path: &str, uid: &str) -> Result<Vec<u32>> {
        let data = unsafe { (self.vst3_parameter_ids)(wide_text(Some(path)).as_ptr(), wide_text(Some(uid)).as_ptr()) };
        Ok(serde_json::from_str(&native_response(data, "暂时无法迁移插件参数")?)?)
    }

    pub(super) fn scan_failures(&self) -> Vec<String> {
        self.scan_failures.borrow().clone()
    }

    pub fn scan_vst3(&self, retry: bool, file: Option<String>) -> Result<Vec<Vst3Plugin>> {
        ensure(!self.safe_mode(), "安全模式下关闭 VST3 扫描")?;
        let paths: Vec<String> = if let Some(path) = file {
            ensure(Path::new(&path).is_absolute() && Path::new(&path).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("vst3")), "请指定 VST3 文件")?;
            self.scan_failures.borrow_mut().retain(|item| item != &path);
            vec![path]
        } else {
            let response = unsafe { (self.vst3_paths)() };
            let mut paths: Vec<String> = serde_json::from_str(&native_response(response, "VST3 扫描失败")?)?;
            if let Some(surge) = super::surge::managed() {paths.insert(0,surge.path);}
            if retry {
                paths.append(&mut self.scan_failures.borrow_mut());
                paths.sort();
                paths.dedup();
            }
            paths
        };
        let executable = std::env::current_exe()?;
        let directory = self.asset_folder.parent().ok_or("工程缺少目录")?;
        let mut plugins = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for path in paths {
            if self.scan_failures.borrow().contains(&path) { continue; }
            let report = tempfile::NamedTempFile::new_in(directory)?;
            // 插件可以令宿主直接崩溃，因此逐个隔离，保留其余识别结果。
            let mut child = Command::new(&executable).arg("--barstride-vst3-probe").arg(&path)
                .stdin(Stdio::null()).stdout(report.reopen()?).stderr(Stdio::null()).creation_flags(0x0800_0000).spawn()?;
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                if let Some(status) = child.try_wait()? {
                    if status.success() && let Ok(entries) = serde_json::from_reader::<_, Vec<Vst3Plugin>>(report.reopen()?)
                        && !entries.is_empty() {
                        plugins.extend(entries.into_iter().filter(|item| seen.insert(item.class_uid.clone())));
                    } else {
                        self.scan_failures.borrow_mut().push(path.clone());
                    }
                    break;
                }
                if Instant::now() >= deadline {
                    self.scan_failures.borrow_mut().push(path.clone());
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
                self.pump_messages();
                std::thread::sleep(Duration::from_millis(15));
            }
        }
        if let Some(managed) = super::surge::managed()
            && !plugins.iter().any(|p| p.class_uid == managed.class_uid)
            && !self.scan_failures.borrow().contains(&managed.path) {
            plugins.push(managed);
        }
        self.vst3_catalog.borrow_mut().clone_from(&plugins);
        Ok(plugins)
    }

    pub fn choose_vst3(&self) -> Result<Option<String>> {
        // 只选择文件路径，载入权限由恢复或重定位命令逐槽检查。
        ensure(!Self::safe_plugins() && !self.interrupted_load, "安全模式下关闭 VST3 选择")?;
        let response = unsafe { (self.choose_vst3)(self.handle.as_ptr()) };
        let path = native_response(response, "无法打开 VST3 文件选择器")?;
        Ok((!path.is_empty()).then_some(path))
    }

    pub(super) fn choose_media(&self, kind: &str) -> Result<Option<String>> {
        let choose = match kind {
            "midi" => self.choose_midi,
            "audio" => self.choose_audio,
            "stems" => self.choose_stems_directory,
            "sfz" => self.choose_sfz,
            "video" => self.choose_video,
            _ => return Err("未知文件选择类型".into()),
        };
        let response = unsafe { choose(self.handle.as_ptr()) };
        let path = native_response(response, "无法打开文件选择器")?;
        Ok((!path.is_empty()).then_some(path))
    }

    pub fn choose_wav(&self) -> Result<Option<String>> {
        let response = unsafe { (self.choose_wav)(self.handle.as_ptr()) };
        let path = native_response(response, "无法打开 WAV 文件选择器")?;
        Ok((!path.is_empty()).then_some(path))
    }

    pub fn open_plugin_ui(&self, track: u32, slot: u32) -> Result<()> {
        ensure(!self.is_isolated_effect(track, slot), "隔离效果暂不支持原生编辑器")?;
        ensure(
            unsafe { (self.open_plugin_ui)(self.handle.as_ptr(), track, slot) } == 1,
            "无法打开 VST3 原生编辑器",
        )
    }

    pub fn close_plugin_ui(&self, track: u32, slot: u32) -> Result<()> {
        ensure(
            unsafe { (self.close_plugin_ui)(self.handle.as_ptr(), track, slot) } == 1,
            "未找到轨道的 VST3 编辑器",
        )
    }

    pub fn plugin_ui_is_open(&self, track: u32, slot: u32) -> bool {
        unsafe { (self.plugin_ui_is_open)(self.handle.as_ptr(), track, slot) == 1 }
    }

    pub(super) fn surge_state(&self, data:&[u8])->Result<String>{
        let response=unsafe{(self.surge_state)(self.handle.as_ptr(),data.as_ptr(),data.len().try_into()?)};
        native_response(response, "无法构建 Surge XT 插件状态")
    }

    pub(super) fn staged_instrument_parameters(&self,path:&str,uid:&str,state:Option<&str>)->Result<Vec<PluginParameter>>{
        ensure(!self.safe_mode(), "安全模式下关闭暂存插件探测")?;
        let response=unsafe{(self.instrument_parameters)(self.handle.as_ptr(),wide_text(Some(path)).as_ptr(),wide_text(Some(uid)).as_ptr(),wide_text(state).as_ptr())};
        Ok(serde_json::from_str(&native_response(response,"无法读取候选乐器参数")?)?)
    }

    pub fn plugin_state(&self, track: u32, slot: u32) -> Result<Option<String>> {
        ensure(!self.is_isolated_effect(track, slot), "隔离效果不支持抓取实时状态")?;
        let response = unsafe { (self.plugin_state)(self.handle.as_ptr(), track, slot) };
        let state = native_response(response, "无法读取 VST3 状态")?;
        Ok((!state.is_empty()).then_some(state))
    }

    pub(super) fn vst3_parameters(&self, path: &str, uid: &str) -> Result<Vec<PluginParameter>> {
        let response = unsafe {
            ensure(!self.safe_mode(), "安全模式下关闭暂存插件探测")?;
            (self.vst3_effect_parameters)(self.handle.as_ptr(), wide_text(Some(path)).as_ptr(), wide_text(Some(uid)).as_ptr())
        };
        Ok(serde_json::from_str(&native_response(response, "无法读取候选 VST3 效果器参数")?)?)
    }

    pub(super) fn builtin_effect_parameters(&self, effect: super::song::BuiltinEffect) -> Result<Vec<PluginParameter>> {
        let response = unsafe { (self.builtin_effect_parameters)(self.handle.as_ptr(), effect as u32) };
        Ok(serde_json::from_str(&native_response(response, "无法读取暂存效果器参数")?)?)
    }

    pub fn plugin_parameters(&self, track: u32, slot: u32) -> Result<Vec<PluginParameter>> {
        ensure(!self.is_isolated_effect(track, slot), "隔离效果暂不支持参数编辑")?;
        let response = unsafe { (self.plugin_parameters)(self.handle.as_ptr(), track, slot) };
        Ok(serde_json::from_str(&native_response(
            response,
            "无法读取 插件参数",
        )?)?)
    }

    pub fn set_plugin_parameter(
        &self,
        track: u32,
        slot: u32,
        index: u32,
        value: f32,
    ) -> Result<()> {
        ensure(!self.is_isolated_effect(track, slot), "隔离效果暂不支持参数编辑")?;
        ensure(
            unsafe { (self.set_plugin_parameter)(self.handle.as_ptr(), track, slot, index, value) }
                == 1,
            "无法设置 插件参数",
        )
    }

    pub(super) fn prepare_factory(&self, project: Option<&Song>) -> bool {
        let ids = project.map(|song| song.tracks.iter()
            .filter(|t| t.kind == super::song::TrackKind::Midi && t.instrument.is_none() && t.frozen.is_none())
            .map(|t| t.builtin_preset.map_or(t.builtin_instrument as u32, |v| v as u32))
            .collect::<Vec<_>>());
        let (ptr,len) = ids.as_ref().map_or((std::ptr::null(),0), |v|(v.as_ptr(),v.len()));
        // 适配库只在本次调用中复制音色编号，空指针查询先前的预读。
        unsafe { (self.prepare_factory)(self.handle.as_ptr(), ptr, len) != 0 }
    }

    pub(super) fn check_samples(&self, track: &super::song::Track, path:&Path) -> bool {
        let builtin = track.builtin_preset.map_or(track.builtin_instrument as u32, |preset| preset as u32);
        self.check_sample_id(builtin,path)
    }

    pub(super) fn check_sample_id(&self,builtin:u32,path:&Path)->bool {
        unsafe { (self.check_factory_samples)(builtin, wide(path).as_ptr()) == 1 }
    }

    pub(super) fn render_inputs(&self, song: &Song) -> Result<Vec<std::fs::File>> {
        song.render_inputs(&self.asset_folder)
    }

    pub(super) fn start_render(&self, song: &Song, path: &Path, options: &mut RenderOptions) -> Result<()> {
        ensure(!self.contains_isolated_effect(song), "隔离效果须使用独立渲染进程")?;
        let path = wide(path);
        // 实际冻结投影和旁通主链不加载被跳过的槽。原生导出器继续核对实际参与发声的实例。
        let mut missing = [0u32; 2];
        // 分轨会裁剪路由。冻结音频的尾音仍由原始导出区间决定。
        let result = self.with_tracks_until(song, options.end, |tracks, clock| unsafe {
            (self.export_start)(
                self.handle.as_ptr(),
                tracks.as_ptr(),
                tracks.len(),
                clock,
                path.as_ptr(), options, missing.as_mut_ptr(),
            )
        })?;
        match result {
            1 => Ok(()),
            3 => {
                let [track, slot] = missing;
                let (_, _, path, uid) = song.vst3_slots().find(|s| s.0 == track && s.1 == slot)
                    .ok_or("离线 VST3 插件槽无效")?;
                let name = Path::new(path).file_name().unwrap_or_default().to_string_lossy();
                Err(super::tool_contract::fault("ENGINE_FAILURE", "inspect_engine",
                    &format!("导出已中止：轨道 #{track} 槽 #{slot} 的 VST3 {name}（类 {}）未能实例化，请重新定位插件",uid.unwrap_or("未知"))))
            }
            4 => Err(super::tool_contract::fault("MISSING_OBJECT", "list_instruments",
                &format!("轨道 #{} 的出厂音色缺失或加载失败，请补齐音色资源后重试", missing[0]))),
            5 => Err(super::tool_contract::fault("MISSING_OBJECT", "inspect_plugin_parameters",
                &format!("轨道 #{} 槽 #{} 的 VST3 已加载，但工程引用的参数已不可用，请检查参数和自动化", missing[0], missing[1]))),
            2 => Err("无法在渲染副本中加载轨道乐器、效果或插件参数".into()),
            _ => Err("无法开始 WAV 导出，请检查输出目录及当前任务".into()),
        }
    }

    pub fn step_wav_export(&self) -> Result<Option<f32>> {
        let mut progress = 0.0;
        match unsafe { (self.export_step)(self.handle.as_ptr(), &mut progress) } {
            1 => Ok(None),
            2 => Ok(Some(progress)),
            _ => Err("WAV 导出未完成，请检查输出文件和插件状态".into()),
        }
    }

    pub fn cancel_wav_export(&self) {
        unsafe { (self.export_cancel)(self.handle.as_ptr()) }
    }

    pub(super) fn has_isolated_effects(&self) -> bool {
        !self.isolated_effects.is_empty()
    }

    pub(super) fn is_isolated_effect(&self, track: u32, slot: u32) -> bool {
        self.isolated_effects.contains_key(&(track, slot))
    }

    fn contains_isolated_effect(&self, song: &Song) -> bool {
        self.has_isolated_effects() && song.vst3_slots().any(|(t, s, _, _)| self.is_isolated_effect(t, s))
    }

    pub(super) fn isolate_effect(&mut self, song: &Song, track: u32, slot: u32) -> Result<()> {
        ensure((track != 0 || slot != 0) && !self.is_isolated_effect(track, slot)
            && self.skipped_plugins(song).any(|(t, s, _)| (t, s) == (track, slot)),
            "只能隔离安全模式下未加载的 VST3 插件槽")?;
        match super::render::offline::LiveSlot::start(self, song, track, slot) {
            Ok(worker) => {
                self.isolated_effects.insert((track, slot), worker);
                Ok(())
            }
            Err(error) => {
                self.release_isolated_effect(track, slot)?;
                Err(error)
            }
        }
    }

    pub(super) fn release_isolated_effect(&mut self, track: u32, slot: u32) -> Result<()> {
        ensure(unsafe { (self.slot_release)(self.handle.as_ptr(), track, slot) } == 1, "无法断开隔离效果")?;
        self.isolated_effects.remove(&(track, slot));
        Ok(())
    }

    pub(super) fn retire_removed_effects(&mut self, song: &Song) {
        self.isolated_effects.retain(|&(track, slot), _| {
            let keep = song.vst3_slots().any(|(t, s, _, _)| (t, s) == (track, slot))
                && !song.tracks.iter().any(|t| t.id == track && t.frozen.is_some());
            if !keep {
                // 撤销删除或解冻时重新请求授权，不能把旧隔离许可当作宿主内加载许可。
                self.restored_plugins.remove(&(track, slot));
                unsafe { (self.slot_release)(self.handle.as_ptr(), track, slot); }
            }
            keep
        });
    }

    pub(super) fn slot_create(&self,track:u32,slot:u32,lanes:&[u32])->Result<String>{
        ensure(lanes.len()<=64, "每个隔离槽最多支持 64 条参数自动化")?;
        let create=unsafe{self._dll.get::<unsafe extern "C" fn(Handle,u32,u32,*const u32,usize)->*const c_char>(b"ma_slot_create_v2")?};
        native_response(unsafe{create(self.handle.as_ptr(),track,slot,lanes.as_ptr(),lanes.len())},"无法建立隔离槽，请停止走带并使用不超过 2048 帧的设备缓冲")
    }
    pub(super) fn reset_slot_worker(&self,track:u32,slot:u32)->Result<()>{
        let reset=unsafe{self._dll.get::<unsafe extern "C" fn(Handle,u32,u32)->u32>(b"ma_slot_reset_worker_at")?};
        ensure(unsafe{reset(self.handle.as_ptr(),track,slot)}==1,"隔离效果队列重置失败")
    }
    pub(super) fn slot_adjust(&self,track:u32,slot:u32,generation:u32,sequence:u32,parameter:u32,value:u32)->Result<()>{
        let adjust=unsafe{self._dll.get::<unsafe extern "C" fn(Handle,u32,u32,u32,u32,u32,u32)->u32>(b"ma_slot_adjust")?};
        ensure(unsafe{adjust(self.handle.as_ptr(),track,slot,generation,sequence,parameter,value)}==1,"隔离效果未就绪或参数回执尚未返回")
    }
    pub(super) fn slot_ready(&self,track:u32,slot:u32)->Result<bool>{
        let ready=unsafe{self._dll.get::<unsafe extern "C" fn(Handle,u32,u32)->u32>(b"ma_slot_ready_at")?};
        Ok(unsafe{ready(self.handle.as_ptr(),track,slot)}!=0)
    }
    pub(super) fn slot_run(&self,key:&str,path:&str,uid:&str,state:Option<&str>,params:&[[u32;2]])->Result<()> {
        let run=unsafe{self._dll.get::<unsafe extern "C" fn(Handle,*const u16,*const u16,*const u16,*const u16,*const u32,usize)->u32>(b"ma_slot_run")?};
        let [key,path,uid,state]=[Some(key),Some(path),Some(uid),state].map(wide_text);
        ensure(unsafe{run(self.handle.as_ptr(),key.as_ptr(),path.as_ptr(),uid.as_ptr(),state.as_ptr(),params.as_ptr().cast(),params.len())}==1,"隔离效果器初始化或处理失败")
    }

    pub(super) fn hosted_block(&self)->(f32,f32,u64){
        let (mut ns,mut right)=(0,0.);
        let left=unsafe{(self.hosted_block)(self.handle.as_ptr(),&mut ns,&mut right)};
        (left,right,ns)
    }

    #[cfg(barstride_local_verify)]
    pub fn test_block(&self)->f32 {self.hosted_block().0}

    #[cfg(barstride_local_verify)]
    pub fn test_cue_offset(&self) -> i32 {
        unsafe {
            let offset=self._dll.get::<unsafe extern "C" fn(Handle)->i32>(b"ma_test_cue_offset").unwrap();
            offset(self.handle.as_ptr())
        }
    }

    #[cfg(barstride_local_verify)]
    pub fn test_cue_block(&self) -> [f32; 6] {
        let mut levels = [0.; 6];
        unsafe {
            let block = self._dll.get::<unsafe extern "C" fn(Handle, *mut f32)>(b"ma_test_cue_block_v2").unwrap();
            block(self.handle.as_ptr(), levels.as_mut_ptr());
        }
        levels
    }

    #[cfg(barstride_local_verify)]
    pub fn test_midi_block(&self, pitch: u32, velocity: u32, on: bool) -> f32 {
        let status = if on { 0x90 } else { 0x80 };
        self.test_midi_message(status, pitch, velocity)
    }

    #[cfg(barstride_local_verify)]
    pub fn test_midi_message(&self, status: u32, data1: u32, data2: u32) -> f32 {
        unsafe { (self.test_midi_block)(self.handle.as_ptr(), status, data1, data2) }
    }
}

fn continuous_audio(clips: &[AudioClip], timing: &super::song::TimeMap, mut positions: Option<&mut HashMap<u32,usize>>) -> Vec<AudioClip> {
    let mut clips: Vec<_> = clips.iter().collect();
    clips.sort_by_key(|clip| (clip.start, clip.start_remainder, clip.id));
    let mut spans: Vec<AudioClip> = Vec::with_capacity(clips.len());
    let mut ends: HashMap<_, usize> = HashMap::new();
    for clip in clips {
        if let Some(map)=&mut positions { map.insert(clip.id,spans.len()); }
        // 连续片段共用播放节点，拆分点不会重置重采样器。
        if clip.loop_ticks.is_some() {
            let prior = spans.last_mut().filter(|prior| {
                prior.loop_ticks.is_some()
                    && prior.start + prior.length(timing) as u32 == clip.start
                    && prior.file == clip.file && prior.offset == clip.offset
                    && prior.frames == clip.frames && prior.sample_rate == clip.sample_rate
                    && prior.warp.is_empty() && clip.warp.is_empty()
                    && prior.stretch_ticks == clip.stretch_ticks && prior.semitones == clip.semitones && prior.tuning == clip.tuning
                    && prior.gain_centidb == clip.gain_centidb
                    && prior.fade_out_ms.0 == 0 && clip.fade_in_ms.0 == 0
            });
            if let Some(prior) = prior {
                let advance = prior.stretch_ticks.map_or_else(|| prior.output_frames(timing), |length| {
                    super::song::frames_for_ticks(prior.loop_ticks.unwrap_or_default() % length, prior.frames, length)
                });
                let phase = (prior.loop_phase_frames + advance) % prior.frames;
                if phase == clip.loop_phase_frames {
                    prior.loop_ticks = Some(clip.start - prior.start + clip.length(timing) as u32);
                    prior.fade_out_ms = clip.fade_out_ms;
                    if let Some(map)=&mut positions { map.insert(clip.id,spans.len()-1); }
                    continue;
                }
            }
            spans.push(clip.clone());
            continue;
        }
        // 原地倒放的相邻两段按高帧到低帧拼回，不能在接缝重新启动重采样器。
        let (from, to) = if clip.tuning.reverse { (clip.offset + clip.frames, clip.offset) }
            else { (clip.offset, clip.offset + clip.frames) };
        let start = (
            clip.file.as_str(),
            clip.sample_rate,
            from,
            clip.semitones, &clip.tuning,
            clip.gain_centidb,
            clip.stretch_ticks.is_some(),
            clip.stretch_ticks.map_or_else(||clip.clock_start(timing), |_|i128::from(clip.start)),
        );
        let end = (
            clip.file.as_str(),
            clip.sample_rate,
            to,
            clip.semitones, &clip.tuning,
            clip.gain_centidb,
            clip.stretch_ticks.is_some(),
            clip.stretch_ticks.map_or_else(||clip.clock_end(timing), |ticks|i128::from(clip.start+ticks)),
        );
        if !clip.warp.is_empty() { spans.push(clip.clone()); continue; }
        let index = if clip.fade_in_ms.0 == 0
            && let Some(index) = ends.remove(&start)
            && clip.stretch_ticks.is_none_or(|ticks| {
                let prior = &spans[index];
                let elapsed = prior.stretch_ticks.unwrap();
                super::song::frames_for_ticks(elapsed,prior.frames+clip.frames,elapsed+ticks)==prior.frames
            })
        {
            if let Some(ticks) = clip.stretch_ticks {
                *spans[index].stretch_ticks.as_mut().unwrap() += ticks;
            }
            if let Some(map)=&mut positions { map.insert(clip.id,index); }
            if clip.tuning.reverse { spans[index].offset = clip.offset; }
            spans[index].frames += clip.frames;
            spans[index].fade_out_ms = clip.fade_out_ms;
            index
        } else {
            let index = spans.len();
            spans.push(clip.clone());
            index
        };
        if clip.fade_out_ms.0 == 0 {
            ends.insert(end, index);
        }
    }
    spans
}

impl Drop for Engine {
    fn drop(&mut self) {
        unsafe { (self.destroy)(self.handle.as_ptr()) }
    }
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

fn wide_text(text: Option<&str>) -> Vec<u16> {
    text.unwrap_or_default().encode_utf16().chain([0]).collect()
}

fn native_response(response: *const c_char, error: &'static str) -> Result<String> {
    ensure(!response.is_null(), error)?;
    // 原生缓冲区在下一次调用前有效，此处同步复制。
    Ok(unsafe { CStr::from_ptr(response) }.to_str()?.to_owned())
}
