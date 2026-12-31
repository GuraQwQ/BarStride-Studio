use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};

use crate::project::{Result, ensure};

pub use super::snapshot::TransportView;
pub use super::agent_tools::script;
pub use super::agent_tools::{OverviewQuery, PluginQuery, BATCH_TOOLS, BatchError, BatchGroup, BatchRequest, batch_schema};
pub use super::agent_workflow::{Control as AgentControl, Mode as AgentMode};
pub use super::agent_worker::installed_data_directory;
use super::{
    agent::{Conversations, RunOptions},
    agent_workflow::{ModelSelection, ToolCatalog},
    analysis::{Analysis, MixAnalysis, MixAnalysisRequest},
    arrangement::{SectionArrangement, SectionTransition, SectionsArrangement, TransitionKind},
    candidate::Variation,
    instrument::{self, BuiltinPreset, InstrumentMacro},
    music::{self, MotifQuery},
    song::{BuiltinEffect, BuiltinInstrument, Change, EffectSource, MidiControlPoint, MidiController, Mix, Note, NoteEdit, TimingChange, TimingInput},
    workbench::{
        ArrangementInsert, ClipContext, Command, Excerpt, ExcerptRequest, ExcerptSource, NoteOperation,
        VariationSelection, Workbench, History,
    },
};
use serde::Deserialize;
use super::render::{ExportJob, RenderSpec};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq, schemars::JsonSchema, serde::Serialize, Deserialize)]
pub struct TakeSegment {
    pub clip: u32,
    pub start: u32,
    pub end: u32,
}

#[derive(schemars::JsonSchema, Deserialize, Clone, Copy)]
#[serde(tag="kind", rename_all="snake_case")]
pub enum Phrasing {
    Legato,
    Staccato,
    Swing { ticks: u32 },
    Keyswitch { pitch: u32 },
}

#[derive(schemars::JsonSchema, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Action {
    WriteAutomations { updates: Vec<super::automation_write::Input> },
    WriteAutomation {track:u32,target:super::song::ParamTarget,mode:super::automation_write::Mode,value:i32,#[serde(default)] release:bool},
    FinishAutomation { #[serde(default)] cancel:bool, track:Option<u32>, target:Option<super::song::ParamTarget> },
    Arrange { edit: super::arrangement_edit::Edit },
    SwitchTake { group:u32, output:u32, stamp:String, index:usize, clip:u32, start:Option<u32>, end:Option<u32>, #[serde(default)] fork:bool },
    CompTakes { segments: Vec<TakeSegment>, track: Option<u32>, stamp:Option<String>, #[serde(default)] linked: bool },
    PreviewTake { clip: u32, start: u32, end: u32, source_id: Option<String> },
    RemapCc { clip: u32, from: MidiController, to: MidiController },
    PerformNotes { clip: u32, ids: Vec<u32>, style: Phrasing },
    AddTrack,
    AddInstrumentTrack { profile:String },
    AddBus,
    LinkFaders { tracks: Vec<u32>, enabled: bool },
    MixerEdit { edit: super::routing::MixerEdit },
    AddAudioTrack,
    ImportMidi { path: PathBuf, start: u32 },
    ImportAudio { track: Option<u32>, path: PathBuf, start: u32, library: Option<super::media_library::Selection> },
    AnalyzeLong { clip:u32, redo:Option<[u64;2]>, #[serde(default)] piano:bool },
    PageLongRisks { clip: u32, source_id: String, offset: usize },
    CancelLong,
    SeparateAudio { clip: u32 },
    SetMidiChain { clip: u32, revision: u32, chain: Vec<super::midi_chain::Stage> },
    RepairAudio {
        clip: u32, revision: u32, expected_source: String, spec: super::repair::Repair,
        #[serde(skip)]
        prepared: Option<Box<super::repair_clip::PreparedRepair>>,
    },
    RetryPluginStartup,
    SkipIsolatedPlugin {track:u32,slot:u32},
    RestorePlugin { track: u32, slot: u32, #[serde(default)] isolate:bool },
    BounceTrack { track: u32, #[serde(default)] spec: RenderSpec },
    CancelSeparation,
    SetDrumPad { track: u32, key: u8, path: Option<PathBuf>, #[serde(default)] replace_source: bool },
    SliceSample { track: u32, key: u8, count: u8, #[serde(default)] transient: bool, boundaries: Option<Vec<u64>>, midi_start: Option<u32> },
    SliceSamples { track: u32, #[schemars(length(min=1,max=8))] slices: Vec<super::drum_pads::SampleSlice>, midi_start: Option<u32> },
    PreviewSlice { track: u32, key: u8, from: u64, to: u64 },
    ConfigureSample { track: u32, key: u8, settings: super::drum_pads::SampleSettings },
    CloneTrack { track: u32 },
    SetAudioWarp { clip: u32, markers: Vec<(u64, u32)> },
    SetAudioStretch { clip: u32, beats: Option<f64>, semitones: i32, tuning: Option<super::song::AudioTuning> },
    ApplyTemplate { template: String },
    ImportWav {
        track: u32,
        start: u32,
        path: PathBuf,
    },
    SetMetronome {
        enabled: bool,
        #[serde(alias = "countIn")]
        count_in: Option<bool>,
    },
    CalibrateInput { config: super::devices::DeviceConfig, residual_frames: i32 },
    SetTrackInputs { inputs: Vec<super::devices::TrackInput> },
    RecordArmed { start: u32, end: Option<u32>, #[serde(default)] looping: bool },
    StartRecording {
        track: u32,
        start: u32,
        #[serde(alias = "midiDevice")]
        midi_device: Option<String>,
        #[serde(default)] mpe:bool,
    },
    StopRecording,
    StartHumming { start: u32, track: Option<u32> },
    TranscribeHumming { clip: u32, track: Option<u32> },
    AuditionHumming { group: Option<u32> },
    InspectTranscriptionNote { group: u32, note: u32, #[serde(default)] listen: bool },
    SetGroupLimits { limits: super::tool_contract::GroupLimits },
    SetMemoryEnabled { enabled: bool },
    SetProjectMemory { revision: u32, memory: Vec<String> },
    AuditionDifference { #[serde(default)] mode: super::analysis::DifferenceMode },
    CancelDifference,
    RevertCandidateRegion { clip: u32, start: u32, end: u32 },
    RevertTranscriptionRegion { group: u32, start: u32, end: u32 },
    EditHummingCandidate { group: u32, operations: Vec<NoteOperation> },
    CleanStretchCache,
    CleanProjectAssets,
    ProbePlayback {
        #[serde(default)] start:u32,
        #[serde(default)] audible:bool,
        #[serde(default)] bridge:bool,
        #[serde(default)] isolate:bool,
        #[serde(default)] additional:Vec<super::render::offline::Slot>,
        bypass:Option<super::render::offline::Slot>,
        authorize:Option<super::render::offline::Slot>,
    },
    AdjustProbeSlot {probe_id:String,authorize:super::render::offline::Slot,generation:u32,parameter:u32,value:u32},
    RestartProbeSlot {probe_id:String,generation:u32,authorize:super::render::offline::Slot},
    SeekProbe {tick:u32},
    CancelProbe,
    RetryCapture,
    MeasureLoopback { clips: Vec<u32>, tick:u32, #[serde(default)] threshold:Option<f32> },
    PreflightExport { spec: super::render::RenderSpec, #[serde(default)] stems: bool },
    VerifyPackage { directory:PathBuf },
    RestoreFolder { directory:PathBuf, #[serde(default)] preview:bool },
    StartCandidatePreview { path:PathBuf, #[serde(default)] stems:bool, #[serde(default)] spec:RenderSpec, revision:u32, review_id:String },
    DeliverGoal { directory:PathBuf, #[serde(default)] spec:RenderSpec, revision:u32, review_id:String },
    CollectProject { directory: PathBuf, #[serde(default)] include_session:bool },
    ImportUserSfz { track: u32, path: PathBuf },
    TrimAudioClip {
        clip: u32,
        start: u32,
        end: u32,
    },
    SplitAudioClip {
        clip: u32,
        at: u32,
    },
    SetAudioClipGain { clip: u32, gain_db: f64 },
    SetAudioClipLoop { clip: u32, end: u32 },
    SetAudioClipFades {
        clip: u32,
        fade_in_ms: super::song::FadeDuration,
        fade_out_ms: super::song::FadeDuration,
    },
    CrossfadeAudioClips {
        left: u32,
        right: u32,
    },
    SetTrackOutput {
        track: u32,
        bus: Option<u32>,
    },
    SetTrackSend {
        track: u32,
        bus: u32,
        db: Option<i32>,
        tap: Option<super::song::SendTap>,
    },
    SetSidechain {
        track: u32,
        #[serde(alias = "effectId")]
        effect_id: u32,
        sidechain: Option<super::song::Sidechain>,
    },
    SetTrackFrozen {
        track: u32,
        frozen: bool,
    },
    RestoreRevision {
        revision: u32,
    },
    DeleteTrack {
        track: u32,
    },
    SetTrack {
        track: u32,
        name: String,
        color: u32,
        role: Option<super::song::TrackRole>,
    },
    CreateFirstClip {
        track: Option<u32>,
    },
    AddClip {
        track: u32,
        start: u32,
        length: u32,
    },
    MoveClip {
        clip: u32,
        start: u32,
    },
    MoveClipToTrack {
        clip: u32,
        track: u32,
        start: u32,
    },
    ResizeClip {
        clip: u32,
        length: u32,
    },
    DuplicateClip {
        clip: u32,
        track: Option<u32>,
        start: Option<u32>,
        #[serde(default)]
        shared: bool,
    },
    DeleteClip {
        clip: u32,
    },
    SetCreativeRules { rules: Vec<super::direction::Rule> },
    SetClipAgentLock {
        clip: u32,
        locked: bool,
    },
    #[serde(rename_all = "camelCase")]
    SetTiming {
        #[serde(alias = "bpm_tenths")]
        bpm_tenths: u32,
        #[serde(alias = "time_sig_num")]
        time_sig_num: u32,
        #[serde(alias = "time_sig_den")]
        time_sig_den: u32,
    },
    SetTimingPoints { points: Vec<TimingInput> },
    SetTimingChange {
        change: Option<TimingChange>,
    },
    #[serde(rename_all = "camelCase")]
    SetContext {
        #[serde(alias = "key_signature")]
        key_signature: String,
        sections: Vec<super::song::Section>,
        memory: Vec<String>,
    },
    SetMaster {
        db: i32,
    },
    SetSectionChords {
        section: u32,
        chords: Option<String>,
    },
    SetAutosave {
        enabled: bool,
    },
    SetLoop {
        enabled: bool,
        start: u32,
        end: u32,
    },
    Seek {
        tick: f64,
    },
    PreviewNote {
        track: u32,
        pitch: u32,
        velocity: u32,
    },
    ComputerMidiNote {
        track: u32,
        pitch: u32,
        velocity: u32,
    },
    AllNotesOff {
        track: Option<u32>,
    },
    ReopenDevice,
    AudioDevices { probe: Option<super::devices::DeviceConfig> },
    ConfigureAudio { config: super::devices::DeviceConfig },
    RefreshAssets,
    RelinkAsset { asset_id: String, path: PathBuf },
    CancelRecording,
    CancelStretch,
    CancelHumming,
    RetryProjection,
    InsertNote {
        clip: u32,
        note: Note,
    },
    EditNote {
        clip: u32,
        before: Note,
        after: Note,
    },
    DeleteNote {
        clip: u32,
        note: Note,
    },
    EditCandidateNotes { clip: u32, group: u32, preview: Option<String>, operations: Vec<NoteOperation> },
    EditNotes {
        clip: u32,
        operations: Vec<NoteOperation>,
    },
    SetNoteExpressions {clip:u32,edits:Vec<super::mpe::ExpressionEdit>},
    SetNoteExpression {clip:u32,note:u32,#[serde(deserialize_with="Option::deserialize")] #[schemars(required,schema_with="super::mpe::nullable_schema")] expression:Option<super::mpe::Expression>},
    SetMidiControls {
        clip: u32,
        controller: MidiController,
        points: Vec<MidiControlPoint>,
    },
    Mix {
        track: u32,
        mix: Mix,
    },
    PreviewMix {
        track: u32,
        mix: Mix,
    },
    Plugin {
        track: u32,
        instrument: bool,
        path: Option<String>,
        class_uid: Option<String>,
    },
    SetInstrumentMacro { track: u32, r#macro: InstrumentMacro, value: u8 },
    SetSurgePatch { track: u32, patch: String },
    SetTrackInstrument { track: u32, builtin: BuiltinInstrument, preset: Option<BuiltinPreset> },
    SetBuiltinEffect {
        track: u32,
        effect: Option<BuiltinEffect>,
    },
    AddEffect {
        track: u32,
        #[serde(flatten)]
        source: EffectSource,
    },
    MoveEffect {
        track: u32,
        #[serde(alias = "effectId")]
        effect_id: u32,
        index: usize,
    },
    RemoveEffect {
        track: u32,
        #[serde(alias = "effectId")]
        effect_id: u32,
    },
    ExportMidi {
        path: String,
        #[serde(default)]
        overwrite: bool,
    },
    ExportFlac {
        path: String,
        #[serde(default)]
        overwrite: bool,
        #[serde(default)]
        spec: RenderSpec,
    },
    ExportWav {
        path: String,
        #[serde(default)]
        overwrite: bool,
        #[serde(default)]
        spec: RenderSpec,
    },
    StartExport {
        path: String,
        #[serde(default)]
        overwrite: bool,
        #[serde(default)]
        spec: RenderSpec,
    },
    StartStems {
        directory: PathBuf,
        #[serde(default)]
        spec: RenderSpec,
    },
    StartRenderQueue {revision:u32,review_id:Option<String>,entries:Vec<super::render::QueueEntry>},
    PauseRenderQueue,
    ResumeRenderQueue {id:String,review_id:Option<String>},
    DiscardRenderQueue {id:String},
    CancelExport,
    ScanPlugins { #[serde(default)] retry: bool, path: Option<String> },
    RelinkPlugin { track: u32, slot: u32, path: String, class_uid: Option<String> },
    PluginUi {
        track: u32,
        instrument: bool,
        #[serde(alias = "effectId")]
        effect_id: Option<u32>,
    },
    ClosePluginUi {
        track: u32,
        instrument: bool,
        #[serde(alias = "effectId")]
        effect_id: Option<u32>,
    },
    SavePluginState {
        track: u32,
        instrument: bool,
        #[serde(alias = "effectId")]
        effect_id: Option<u32>,
    },
    GetPluginParameters {
        track: u32,
        instrument: bool,
        #[serde(alias = "effectId")]
        effect_id: Option<u32>,
    },
    SetPluginParameter {
        track: u32,
        instrument: bool,
        #[serde(alias = "effectId")]
        effect_id: Option<u32>,
        parameter: u32,
        value: f64,
        unit: Option<String>,
    },
    SetAutomation {
        track: u32,
        instrument: bool,
        #[serde(alias = "effectId")]
        effect_id: Option<u32>,
        parameter: u32,
        points: Vec<super::song::AutomationPoint>,
    },
    SetParamAutomation {
        reference: super::song::ParamRef,
        points: Vec<super::song::AutomationPoint>,
    },
    AutomationClip { edit: super::mix_recipe::AutomationClipEdit },
    SetMixAutomation {
        track: u32,
        target: super::song::ParamTarget,
        points: Vec<super::song::AutomationPoint>,
    },
    ProposeMelodyVariation {
        #[serde(flatten)]
        plan: VariationSelection,
        steps: i32,
        #[serde(default)]
        replace: bool,
    },
    ProposeRhythmVariation {
        #[serde(flatten)]
        plan: VariationSelection,
        #[serde(default)]
        replace: bool,
    },
    ProposeTranspose {
        clip: u32,
        first_bar: u32,
        last_bar: u32,
        semitones: i32,
        #[serde(default)]
        replace: bool,
    },
    ProposeInsert {
        clip: u32,
        notes: Vec<Note>,
        #[serde(default)]
        replace: bool,
    },
    ProposeArrangement {
        parts: [ArrangementInsert; 2],
        #[serde(default)]
        replace: bool,
    },
    ProposeBatch {
        #[serde(flatten)]
        request: BatchRequest,
    },
    ProposeOrchestration { #[serde(flatten)] plan:super::agent_tools::Orchestration },
    ProposeVariants {
        variants: Vec<super::workbench::PlannedVariant>,
        #[serde(default)]
        replace: bool,
    },
    ProposeSectionArrangement {
        #[serde(flatten)]
        plan: SectionArrangement,
        #[serde(default)]
        replace: bool,
    },
    ProposeSectionsArrangement {
        #[serde(flatten)]
        plan: SectionsArrangement,
        #[serde(default)]
        replace: bool,
    },
    ProposeDrumFill {
        #[serde(flatten)]
        plan: SectionTransition,
        #[serde(default)]
        replace: bool,
    },
    ProposeBassTransition {
        #[serde(flatten)]
        plan: SectionTransition,
        #[serde(default)]
        replace: bool,
    },
    ProposeVoiceLeading {
        #[serde(flatten)]
        plan: SectionTransition,
        #[serde(default)]
        replace: bool,
    },
    RedoCandidateArrangement {
        group: u32,
        style: super::music::ArrangementStyle,
        #[serde(alias = "firstBar")]
        first_bar: Option<u32>,
        #[serde(alias = "lastBar")]
        last_bar: Option<u32>,
    },
    ToggleCandidateGroup {
        group: u32,
        enabled: bool,
    },
    ToggleCandidateSection {
        section: u32,
        enabled: bool,
    },
    SelectVariant {
        variant: usize,
    },
    ReplayMusicScript { change_set_id: String },
    StageScriptReplay { preview_id: String },
    CancelScriptReplay { change_set_id: String },
    RestoreCandidate,
    RegenerateCandidate,
    Undo,
    Redo,
    Save,
    StartSave,
    CancelSave,
    Play {
        #[serde(default)]
        resume: bool,
    },
    Stop,
    Rewind,
    Audition {
        candidate: bool,
    },
    SetAuditionSolo {
        enabled: bool,
    },
    SetAuditionRange {
        start: u32,
        end: u32,
    },
    ToggleAuditionPlayback,
    Accept,
    Discard,
    #[serde(rename_all = "camelCase")]
    Send {
        clip: Option<u32>,
        section: Option<u32>,
        prompt: String,
        #[serde(alias = "first_bar")]
        first_bar: Option<u32>,
        #[serde(alias = "last_bar")]
        last_bar: Option<u32>,
        #[serde(default, alias = "note_ids")]
        note_ids: Vec<u32>,
        #[serde(default)]
        replace: bool,
        #[serde(default)]
        mode: AgentMode,
        connection: Option<String>,
        model: Option<String>,
        thinking: Option<String>,
        #[serde(alias = "tool_catalog")]
        tool_catalog: Option<ToolCatalog>,
        #[serde(alias = "music_skills")]
        music_skills: Option<bool>,
        #[serde(default)]
        async_questions: bool,
        #[serde(default)]
        predict_input: bool,
        language: Option<String>,
    },
    AgentControl { operation: AgentControl },
    ReviewCandidate {
        #[serde(default)]
        level_mode: super::analysis::ReviewLevel,
        listen: Option<bool>,
        focus: Option<String>,
        #[serde(flatten)]
        model: ModelSelection,
    },
    CancelAgent,
    ResumeAgent {
        clip: Option<u32>,
        section: Option<u32>,
    },
}

pub struct StudioSession {
    pub(super) script:Option<script::Grant>,
    pub collection:Option<Value>,
    pub(crate) preflight: Option<Value>,
    pub(crate) package_check: Option<Value>,
    pub(crate) probe:super::render::offline::Probe,
    pub(crate) loopback:Option<Value>,
    pub(super) blind_review: Option<super::candidate_review::BlindReview>,
    pub(crate) workbench: Workbench,
    pub(super) context_patterns: std::cell::RefCell<super::snapshot::PatternDigests>,
    pub(super) desktop_patterns: super::snapshot::DesktopPatterns,
    pub(super) conversations: Conversations,
    pub(crate) export_job: Option<ExportJob>,
    pub(crate) queue_recovery: Option<super::render::Recovery>,
    pub(crate) long_analysis:super::transcription::AnalysisJob,
    pub(crate) separation: super::transcription::stems::Separation,
    pub(crate) plugins: Vec<super::engine::Vst3Plugin>,
    pub(crate) plugin_parameters: Option<Value>,
    plugin_windows: Vec<(u32, u32)>,
    _project_lock: File,
}

// 正式工程文件会原子替换，独立锁在各次保存之间保持有效。
fn lock_project(path: &Path) -> Result<File> {
    let mut name = path.as_os_str().to_owned();
    name.push(".barstride-lock");
    let file = File::options().read(true).write(true).create(true).truncate(false).open(name)?;
    file.try_lock().map_err(|error| match error {
        fs::TryLockError::WouldBlock => format!("工程已在另一工作台打开：{}", path.display()),
        fs::TryLockError::Error(error) => format!("工程锁定失败：{error}"),
    })?;
    Ok(file)
}

/// 同目录改名只发布一个文件，旧路径重试也能找到已发布的工程。
fn migrate_project_path(path: &Path) -> Result<PathBuf> {
    use std::os::windows::ffi::OsStrExt;
    let target = Workbench::project_path(path.to_owned());
    ensure(target.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("bar")), "请选择 .bar 工程文件")?;
    let explicit = path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("json"));
    let old = if explicit { path.to_owned() } else { target.with_extension("json") };
    if (!explicit && target.try_exists()?) || !old.try_exists()? {
        return Ok(target);
    }
    let _new_lock = lock_project(&target)?;
    let _old_lock = lock_project(&old)?;
    if !old.try_exists()? { return Ok(target); }
    ensure(!target.try_exists()?, "同名 .bar 工程已存在，请直接打开该工程或先将旧工程另行归档")?;
    ensure(fs::symlink_metadata(&old)?.is_file(), "请选择原始工程文件")?;
    super::song::Song::open_project(&old, true)?;
    // MoveFileW 在目标已存在时失败，避免检查后被其他程序创建的文件遭到覆盖。
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileW(old: *const u16, new: *const u16) -> i32;
    }
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let canonical = fs::canonicalize(&old)?;
    let source = wide(&canonical);
    let destination = wide(&canonical.with_extension("bar"));
    if unsafe { MoveFileW(source.as_ptr(), destination.as_ptr()) } == 0 {
        return Err(format!("无法将旧工程迁移到 {}：{}", target.display(), std::io::Error::last_os_error()).into());
    }
    Ok(target)
}

pub struct OpeningSession {
    workbench: Workbench,
    marker: Option<PathBuf>,
    portable: bool,
    lock: File,
}

impl OpeningSession {
    pub fn begin(path: PathBuf) -> Result<Self> {
        let (path,lock) = StudioSession::lock_path(path,None)?;
        let (workbench, marker, portable) = Workbench::prepare_open(path,false,false)?;
        // 涉及外部插件时保持原有同步加载标记和故障恢复边界。
        if marker.is_none() {
            workbench.engine.prepare_factory(Some(&workbench.project));
        }
        Ok(Self {workbench,marker,portable,lock})
    }

    pub fn ready(&self) -> bool { self.workbench.engine.prepare_factory(None) }

    pub fn finish(self) -> Result<StudioSession> {
        ensure(self.ready(), "请等待内置音色准备完成")?;
        let workbench = self.workbench.finish_open(self.marker, self.portable)?;
        StudioSession::from_workbench(workbench,self.lock)
    }
}

impl StudioSession {
    pub fn open(path: PathBuf) -> Result<Self> {
        Self::open_path(path, None)
    }

    pub fn open_project(path: PathBuf, create: bool) -> Result<Self> {
        Self::open_path(path, Some(create))
    }

    fn lock_path(path: PathBuf, create: Option<bool>) -> Result<(PathBuf,File)> {
        let path = std::path::absolute(path)?;
        let path = if create == Some(true) {
            path.with_extension("bar")
        } else {
            migrate_project_path(&path)?
        };
        if create == Some(false) {
            ensure(path.is_file(), "找不到工程文件，请重新选择")?;
        }
        let file_name = path.file_name().ok_or("请指定工程文件")?;
        let folder = path.parent().ok_or("工程缺少目录")?;
        fs::create_dir_all(folder)?;
        let path = match fs::canonicalize(&path) {
            Ok(existing) => existing,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::canonicalize(folder)?.join(file_name)
            }
            Err(error) => return Err(error.into()),
        };
        let lock = lock_project(&path)?;
        Workbench::clean_unpublished(&path)?;
        Ok((path,lock))
    }

    fn open_path(path: PathBuf, create: Option<bool>) -> Result<Self> {
        let (path,lock) = Self::lock_path(path,create)?;
        let workbench = if create == Some(true) {
            ensure(!path.try_exists()? && !path.with_extension("json").try_exists()? && !path.with_extension("xml").try_exists()?, "该工程名称已存在，请换一个文件名")?;
            let workbench = Workbench::open(path.clone(), false)?;
            let mut staged = tempfile::NamedTempFile::new_in(path.parent().ok_or("工程缺少目录")?)?;
            serde_json::to_writer_pretty(staged.as_file_mut(), &workbench.project)?;
            staged.as_file().sync_all()?;
            staged.persist_noclobber(path)?;
            workbench
        } else {
            Workbench::open_with_policy(path, false, create == Some(false))?
        };
        Self::from_workbench(workbench,lock)
    }

    fn from_workbench(mut workbench: Workbench, lock: File) -> Result<Self> {
        workbench.enable_edit_polling();
        let mut conversations = Conversations::open(&workbench.path);
        conversations.reconcile_goals(&workbench);
        Ok(Self {
            queue_recovery:super::render::Recovery::load(&workbench),
            workbench,
            context_patterns: Default::default(),
            desktop_patterns: Default::default(),
            script:None,
            long_analysis:Default::default(),
            collection:None, preflight:None, package_check:None,probe:Default::default(),loopback:None,
            blind_review: None,
            conversations,
            export_job: None,
            separation: Default::default(),
            plugins: super::surge::managed().into_iter().collect(),
            plugin_parameters: None,
            plugin_windows: Vec::new(),
            _project_lock: lock,
        })
    }

    pub fn inspect_clip(&self, clip: u32, start: u32, end: Option<u32>, source:super::workbench::ExcerptSource) -> Result<ClipContext> {
        let wb=&self.workbench;
        let mut context=match source {
            super::workbench::ExcerptSource::Original=>ClipContext::capture(&wb.project,clip)?,
            super::workbench::ExcerptSource::Candidate=>ClipContext::capture(&wb.candidate_preview(wb.candidate.as_ref().ok_or("没有待审候选")?)?,clip)?,
        };
        let end = end.unwrap_or(context.length);
        ensure(
            start < end && end <= context.length,
            "查询范围超出当前 MIDI 片段",
        )?;
        context
            .notes
            .retain(|note| note.start < end && start < note.start + note.length);
        let ids:std::collections::HashSet<_>=context.notes.iter().map(|n|n.id).collect();
        context.expression.retain(|id,_|ids.contains(id));
        Ok(context)
    }

    pub fn time_map(&self, input: super::time_map::TimeQuery) -> Result<Value> {
        self.workbench.project.timing().query(input)
    }

    pub fn inspect_routing(&self, source: ExcerptSource) -> Result<Value> {
        Ok(match source {
            ExcerptSource::Original => self.workbench.project.routing_view(),
            ExcerptSource::Candidate => {
                let candidate = self.workbench.candidate.as_ref().ok_or("没有候选")?;
                self.workbench.candidate_preview(candidate)?.routing_view()
            }
        })
    }

    pub fn inspect_song_page(&self, page: OverviewQuery) -> Result<Value> {
        page.page(&self.workbench.project)
    }

    pub fn inspect_arrangement(&self, query:super::arrangement_review::Query) -> Result<Value> {
        self.workbench.arrangement_review(query)
    }
    pub fn inspect_music_blocks(&self, query:super::resource::MusicBlocks) -> Result<Value> {
        query.read(&self.workbench.project)
    }
    pub fn inspect_resources(&self, scopes: Vec<super::resource::ReadScope>) -> Result<Value> {
        super::resource::capture(&self.workbench, scopes)
    }

    pub fn check_resources(&self, reads: &[super::resource::EvidenceRef]) -> Result<()> {
        ensure((1..=32).contains(&reads.len()), "读取引用数量应为 1–32")?;
        for reference in reads { reference.check(&self.workbench.project)?; }
        Ok(())
    }

    pub fn inspect_plugin_parameters(&self, query: PluginQuery, source: ExcerptSource) -> Result<Value> {
        if source == ExcerptSource::Candidate {
            let wb = &self.workbench;
            let song = wb.candidate_preview(wb.candidate.as_ref().ok_or("没有候选")?)?;
            return query.page(&song, |track, slot| {
                ensure(slot == 0, "候选参数查询仅支持乐器")?;
                instrument::parameters(wb, &song, track)
            });
        }
        query.page(&self.workbench.project, |track, id| self.workbench.engine.plugin_parameters(track, id))
    }

    pub fn effect_parameters(&self, track: u32) -> Result<Value> {
        let effects = if track == 0 {
            self.workbench.project.master_effects.as_slice()
        } else {
            self.workbench
                .project
                .tracks
                .iter()
                .find(|item| item.id == track)
                .map(|item| item.effects.as_slice())
                .unwrap_or(&[])
        };
        let mut map = serde_json::Map::new();
        for effect in effects {
            if let Ok(view) = parameter_view(&self.workbench, track, effect.id) {
                map.insert(effect.id.to_string(), view);
            }
        }
        Ok(Value::Object(map))
    }

    pub fn inspect_assets(&self, offset: Option<usize>, limit: Option<usize>) -> Value {
        let assets = &self.workbench.project.assets;
        let total = assets.len();
        let first = offset.unwrap_or(0).min(total);
        let next = if offset.is_none() && limit.is_none() { total } else {
            first.saturating_add(limit.unwrap_or(128).clamp(1,128)).min(total)
        };
        serde_json::json!({"assets":&assets[first..next],"total":total,"next_offset":(next<total).then_some(next)})
    }

    pub fn inspect_song(&self) -> Value {
        super::agent_tools::overview(&self.workbench.project)
    }

    pub fn sample_slices(&self, track: u32, key: u8, count: u8, transient: bool) -> Result<Value> {
        let wb = &self.workbench;
        let audio = wb.pad_audio(track, key)?;
        let wave = wb.engine.audio_waveform(&audio, None)?;
        if wave.is_null() { return Ok(wave); }
        let mut pad = wb.project.tracks.iter().find(|t| t.id == track).and_then(|t| t.drum_pads.get(&key)).ok_or("鼓垫不存在")?.clone();
        pad.frames = audio.source_frames;
        let path = wb.path.with_extension("barstride-audio").join(&pad.file);
        let cuts = super::drum_pads::cuts(&path, audio.sample_rate, &pad, count, transient)?;
        Ok(serde_json::json!({"wave": wave, "cuts": cuts}))
    }

    pub fn audio_waveform(&self, clip: u32) -> Result<Value> {
        let (_, clip) = self
            .workbench
            .project
            .audio_clip(clip)
            .ok_or("未找到音频片段")?;
        self.workbench.engine.audio_waveform(clip, Some(&self.workbench.project))
    }

    pub fn analyze_harmony(&self, clip: u32, start: u32, end: Option<u32>) -> Result<Value> {
        let context = ClipContext::performed(&self.workbench.project, clip)?;
        ensure(start < end.unwrap_or(context.length) && end.unwrap_or(context.length) <= context.length,
            "查询范围超出当前 MIDI 片段")?;
        Ok(serde_json::to_value(super::music::analyze(
            &context.notes,
            start..end.unwrap_or(context.length),
            (context.bar_of_offset(start)
                ..=context.bar_of_offset(end.unwrap_or(context.length) - 1))
                .filter_map(|bar| context.bars(bar, bar)),
        ))?)
    }

    pub fn analyze_section_harmony(&self, section: u32) -> Result<Value> {
        super::arrangement::analyze_section_harmony(&self.workbench.project, section)
    }

    pub fn poll(&mut self) {
        self.workbench.advance_edits();
        self.poll_tasks();
    }

    fn poll_tasks(&mut self) {
        if self.workbench.gesture.as_ref().is_some_and(|g|!g.failed) && self.workbench.transport().playing==0
            && let Err(error)=self.workbench.finish_automation(false) {
            self.workbench.sync_error=Some(error.to_string());
        }
        self.advance_script();
        self.probe.poll(self.workbench.project.revision);
        self.long_analysis.poll(&self.workbench);
        if self.blind_review.as_ref().is_some_and(|r| r.expired(&self.workbench, self.conversations.active_id())) {
            self.cancel_blind_review();
        }
        if self.workbench.recording.is_some() {
            let state = self.workbench.transport();
            let warning=self.workbench.capture_warning();
            if warning.is_some() || state.playing==0 || state.recording==0 || state.device_ready==0
                || state.tick>=f64::from(self.workbench.punch_end.unwrap_or_else(||self.workbench.project.timing().end_tick())) {
                if let Err(error)=self.workbench.stop_recording(){self.workbench.sync_error=Some(error.to_string());}
                else if let Some(reason)=warning {self.workbench.sync_error=Some(format!("已提前停止录音。{reason}"));}
            }
        }
        if let Err(error) = self.workbench.poll_humming() {
            self.workbench.humming_error = Some(error.to_string());
        }
        if let Err(error) = self.workbench.poll_stretch() {
            self.workbench.stretch_error = Some(error.to_string());
        }
        self.separation.poll(&mut self.workbench, self.conversations.busy() || self.conversations.goal_busy()
            || self.export_job.as_ref().is_some_and(|job|job.running));
        self.conversations.poll(&mut self.workbench);
        if self
            .workbench
            .audition
            .as_ref()
            .is_none_or(|audition| !audition.candidate)
            && self.workbench.recording.is_none() && !self.workbench.stretch_processing()
        {
            let mut index = 0;
            while let Some(&(track, slot)) = self.plugin_windows.get(index) {
                if self.workbench.engine.plugin_ui_is_open(track, slot) {
                    index += 1;
                } else {
                    // 先保留内存修订，避免写盘失败后重建播放图丢失已关闭窗口的参数。
                    let wb = &mut self.workbench;
                    let autosave = std::mem::take(&mut wb.autosave);
                    let captured = persist_plugin(wb, track, slot);
                    wb.autosave = autosave;
                    if let Err(error) = captured {
                        wb.sync_error = Some(format!("插件状态读取失败：{error}"));
                        index += 1;
                        continue;
                    }
                    self.plugin_windows.remove(index);
                    if autosave && wb.project.revision != wb.saved_revision && let Err(error) = wb.save() {
                        wb.save_error = Some(format!("插件状态尚未落盘，请重试保存：{error}"));
                    }
                }
            }
        }
        self.poll_render();
        self.workbench.poll_difference();
    }

    pub fn render_excerpt(
        &self,
        clip: u32,
        request: ExcerptRequest,
        path: &Path,
    ) -> Result<Excerpt> {
        self.workbench
            .render_excerpt(clip, request, &std::path::absolute(path)?)
    }

    pub fn analyze_excerpt(
        &self,
        clip: u32,
        request: ExcerptRequest,
        measure_audio: bool,
    ) -> Result<Analysis> {
        self.workbench.analyze_excerpt(clip, request, measure_audio)
    }

    pub fn analyze_mix(
        &self,
        request: MixAnalysisRequest,
        path: Option<&Path>,
        expected_projection: Option<&str>,
        expected_candidate: Option<&str>,
    ) -> Result<MixAnalysis> {
        let path = path.map(std::path::absolute).transpose()?;
        self.workbench.analyze_mix_evidence(request, path.as_deref(), expected_projection, expected_candidate)
    }

    pub(super) fn check_proposal_ready(&self) -> Result<()> {
        ensure(!self.workbench.reviewing_first(), "请切回修订稿后再编辑")?;
        let workbench=&self.workbench;
        ensure(!self.conversations.busy() && !self.conversations.goal_busy(), "请先结束正在运行的制作任务")?;
        ensure(workbench.recording.is_none() && !workbench.recording_pending(), "请先结束并保存录音")?;
        ensure(!workbench.humming_processing() && !workbench.stretch_processing(), "请等待当前音频处理完成")?;
        ensure(workbench.candidate_thread.as_deref().is_none_or(|id| id == self.conversations.active_id()),
            "请切换到候选所属会话后再追加改动")?;
        Ok(())
    }

    pub fn propose_batch(&mut self, request: BatchRequest) -> Result<Value> {
        self.check_proposal_ready()?;
        let workbench=&mut self.workbench;
        if self.conversations.active().draft_view(workbench).is_some() {
            return Err(super::tool_contract::fault("STALE_CONTEXT", "snapshot",
                "重开后有待审候选，请先 restore_candidate 恢复或 discard 放弃，避免重复提交"));
        }
        let report = request.stage(workbench)?;
        self.conversations.claim_candidate(workbench, None)?;
        Ok(report)
    }

    pub fn inspect_candidate(&self, group: Option<u32>, offset: usize, limit: Option<usize>) -> Result<Value> {
        let page = if let Some(id) = group {
            let group = self.workbench.candidate.as_ref()
                .and_then(|c| c.groups.iter().find(|g| g.id == id)).ok_or("找不到候选组")?;
            let limit = limit.unwrap_or(128);
            ensure((1..=256).contains(&limit) && offset <= group.edits.len(), "分页范围无效，limit 须为 1–256")?;
            let end = (offset + limit).min(group.edits.len());
            Some((id,offset,end))
        } else {
            ensure(offset == 0 && limit.is_none(), "分页读取请指定 group")?;
            None
        };
        let (_, mut report) = super::candidate_review::inspect_page(&self.workbench,page,false)?;
        if page.is_some() {
            report["edit_page"]=report["groups"][0].take();
            report.as_object_mut().unwrap().remove("groups");
        }
        Ok(report)
    }

    pub fn find_motif(&self, clip: u32, start: u32, end: u32, section: u32) -> Result<Value> {
        Ok(serde_json::to_value(music::find_motif(
            &self.workbench.project,
            MotifQuery {
                clip,
                start,
                end,
                section,
            },
        )?)?)
    }

    pub fn history(&self) -> Value {
        self.workbench.history()
    }

    pub fn advance_headless(&mut self) {
        self.workbench.engine.pump_messages();
        self.poll();
        self.workbench.transport();
    }

    pub fn project_file(&self) -> &Path { &self.workbench.path }

    fn prepare_leave(&mut self, switching: bool, discard: bool, decide: impl FnOnce() -> Option<bool>) -> Result<bool> {
        // 显式放弃时，收尾录音、自动化和插件窗口都不能顺带发布未保存修订。
        let autosave = self.workbench.autosave;
        if discard { self.workbench.autosave = false; }
        let result = self.settle_edits(switching, discard);
        self.workbench.autosave = autosave;
        result?;
        if self.workbench.project.revision != self.workbench.saved_revision {
            match decide() {
                Some(true) => self.workbench.save()?,
                Some(false) => (),
                None => return Ok(false),
            }
        }
        Ok(true)
    }

    fn settle_edits(&mut self, switching: bool, discard: bool) -> Result<()> {
        self.workbench.finish_automation(false)?;
        if self.workbench.recording.is_some() {
            self.workbench.stop_recording()?;
        }
        self.poll_tasks();
        ensure(!self.conversations.busy(), "请先结束正在运行的制作任务")?;
        ensure(!self.conversations.goal_busy(),"请先关闭制作目标的审查。CLI 可用带当前 if_review 的 discard 关闭试听并保留存档")?;
        ensure(!self.workbench.recording_pending(), "有未保存的录音，请重试保存或明确放弃录音")?;
        ensure(!self.separation.running() && !self.workbench.humming_processing() && !self.workbench.stretch_processing(), "请等待当前音频处理完成")?;
        ensure(!self.export_job.as_ref().is_some_and(|job| job.running), "请等待导出完成或取消导出")?;
        if switching {
            ensure(self.workbench.candidate.is_none(), "请先处理当前待审候选")?;
        } else if self.workbench.candidate.is_some() {
            self.conversations.candidate_owner_mut(&self.workbench).save_draft(&self.workbench)?;
        }
        if !discard { self.workbench.poll_save(true); }
        self.persist_windows()
    }

    pub fn prepare_project_switch(&mut self, save_changes: Option<bool>) -> Result<()> {
        ensure(self.prepare_leave(true, save_changes==Some(false), || save_changes)?, "工程有未保存的修改，请选择保存或放弃")
    }

    pub fn request_close(&mut self, decide: impl FnOnce() -> Option<bool>) -> Result<bool> {
        self.close_with_choice(false,decide)
    }

    pub(super) fn close_with_choice(&mut self, discard:bool, decide:impl FnOnce()->Option<bool>)->Result<bool>{
        if !self.prepare_leave(false, discard, decide)? { return Ok(false); }
        self.finish_leave()?;
        Ok(true)
    }

    // 切换工程时等新工程成功打开才执行放弃，避免打开失败时丢掉录音恢复文件。
    pub fn finish_leave(&mut self) -> Result<()> {
        self.workbench.clear_saved_takes()?;
        self.workbench.cancel_save();
        self.plugin_windows.clear();
        self.close();
        Ok(())
    }

    pub fn end_input(&mut self) -> Result<()> {
        self.workbench.poll_save(true);
        self.workbench.cancel_stretch();
        // 录音有独立恢复日志，收尾失败时仍要抢救其他未保存修订。
        let recording = if self.workbench.recording.is_some() {
            self.workbench.stop_recording().map(|_| ())
        } else {
            Ok(())
        };
        let mut automation=self.workbench.finish_automation(false);
        if automation.is_err() && self.workbench.autosave {
            self.workbench.autosave=false;
            automation=self.workbench.finish_automation(false);
        }
        let mut plugins = self.persist_windows();
        if plugins.is_err() && self.workbench.audition.is_none() {
            // 管道已断开，保留可读取的插件状态到恢复副本。
            self.workbench.autosave = false;
            plugins = persist_slots(&mut self.workbench, &self.plugin_windows, true);
        }
        if self.workbench.project.revision != self.workbench.saved_revision {
            let parent=self.workbench.path.parent().ok_or("缺少工程目录")?;
            let recovery=tempfile::Builder::new().prefix("BarStride-未保存-").tempdir_in(parent)?;
            self.workbench.collect_project(&recovery.path().join("工程"),false)?;
            eprintln!("输入中断，未保存修改已另存到 {}", recovery.keep().display());
        }
        self.plugin_windows.clear();
        self.close();
        recording.and(automation).and(plugins)
    }

    pub fn restore_project_device(&mut self) {
        if self.workbench.transport().device_ready == 0 {
            let _ = self.workbench.reconnect();
        }
    }

    pub(super) fn persist_windows(&mut self) -> Result<()> {
        if !self.plugin_windows.is_empty() && self.workbench.audition.is_some() {
            self.workbench.stop(None)?;
        }
        persist_slots(&mut self.workbench, &self.plugin_windows, false)
    }

    pub fn close(&mut self) {
        self.workbench.poll_save(true);
        self.probe.cancel();
        self.separation.cancel();
        self.workbench.difference.cancel();
        self.cancel_render();
        self.conversations.cancel_goals();
        self.workbench.cancel_stretch();
        if self.workbench.recording.is_some() {
            let _ = self.workbench.stop_recording();
        }
        self.workbench.cancel_humming();
        self.workbench.clear_humming_audio();
        if self.workbench.autosave {
            if !self.plugin_windows.is_empty() && self.workbench.audition.is_some() {
                let _ = self.workbench.stop(None);
            }
            let _ = persist_slots(&mut self.workbench, &self.plugin_windows, true);
        }
    }

    pub fn choose_vst3(&self) -> Result<Option<String>> {
        self.workbench.engine.choose_vst3()
    }

    pub fn choose_media(&self, kind: &str) -> Result<Option<String>> {
        self.workbench.engine.choose_media(kind)
    }

    pub fn choose_wav(&self) -> Result<Option<String>> {
        self.workbench.engine.choose_wav()
    }

    pub fn import_midi(&mut self, path: &Path, start: u32) -> Result<Value> {
        Ok(serde_json::to_value(self.import_midi_report(path, start)?)?)
    }

    fn import_midi_report(&mut self, path: &Path, start: u32) -> Result<super::midi_import::Report> {
        ensure(self.workbench.recording.is_none(), "请先停止录音")?;
        let file = self.workbench.engine.read_midi(path)?;
        let mut pending = self.workbench.project.clone();
        let report = super::midi_import::apply(&mut pending, &file, start)?;
        self.workbench.commit(pending, History::New("导入标准 MIDI".into()), false)?;
        Ok(report)
    }

    pub fn export_midi(&self, path: &Path, overwrite: bool) -> Result<()> {
        super::midi_export::export(&self.workbench.project, path, overwrite)
    }

    pub fn uses_resource(&self, id: &str) -> bool {
        let uses = |song: &super::song::Song| song.tracks.iter()
            .any(|t| instrument::resource_pack(t) == Some(id));
        uses(&self.workbench.project) || self.workbench.candidate.as_ref()
            .and_then(|c| self.workbench.project_candidate(c).1.ok()).as_ref().is_some_and(uses)
    }

    pub fn refresh_instruments(&mut self) {
        self.plugins.retain(super::surge::available);
        if !self.plugins.iter().any(|p|super::surge::is_surge(&p.class_uid))
            && let Some(plugin) = self.workbench.engine.discover_managed() {
            self.plugins.push(plugin);
        }
    }

    pub fn list_instruments(&self) -> Result<Value> {
        instrument::catalog(&self.workbench.engine)
    }

    pub fn preview_instrument(&self, profile_id: Option<&str>, vst3_path: Option<&str>) -> Result<Vec<u8>> {
        instrument::preview(&self.workbench.engine, self.workbench.path.parent().ok_or("工程缺少目录")?, profile_id, vst3_path)
    }

    pub fn play_instrument_preview(&self, profile_id: Option<&str>, vst3_path: Option<&str>) -> Result<()> {
        ensure(!self.probe.listening(), "请先停止隔离试听")?;
        instrument::play_preview(&self.workbench.engine, profile_id, vst3_path)
    }

    pub fn stop_instrument_preview(&self) {
        self.workbench.engine.stop_instrument_preview();
    }

    pub fn preview_instrument_macro(&self, track: u32, r#macro: InstrumentMacro, value: Option<u8>) -> Result<()> {
        self.workbench.preview_instrument_macro(track, r#macro, value)
    }

    pub fn preview_mix(&self, track: u32, mix: Mix) -> Result<()> {
        self.workbench.preview_mix(track, mix)
    }

    pub fn preview_master(&self, db: Option<i32>) -> Result<()> {
        self.workbench.preview_master(db)
    }

    pub fn preview_plugin_parameter(
        &mut self,
        track: u32,
        instrument: bool,
        effect_id: Option<u32>,
        parameter: u32,
        value: Option<f32>,
    ) -> Result<()> {
        self.workbench
            .preview_plugin_parameter(track, instrument, effect_id, parameter, value)
    }

    pub fn computer_midi_note(&self, track: u32, pitch: u32, velocity: u32) -> Result<()> {
        if velocity != 0 {
            ensure(self.workbench.project.tracks.iter().any(|item| {
                item.id == track && item.kind == super::song::TrackKind::Midi && item.frozen.is_none()
            }), "请选择未冻结的 MIDI 轨道")?;
        }
        self.workbench.engine.computer_midi_note(track, pitch, velocity)
    }

    pub fn set_drum_pad_bytes(&mut self, track: u32, key: u8, name: &str, wav: &[u8]) -> Result<()> {
        ensure(self.workbench.recording.is_none() && !self.workbench.stretch_processing(), "请先结束录音或音频拉伸")?;
        self.workbench.set_drum_pad(track, key, Some((name, wav)), false)
    }

    pub(super) fn check_review(&self, expected: Option<&str>) -> Result<()> {
        self.workbench.check_review(expected)
    }

    pub fn checked_dispatch(&mut self, action: Action, expected: Option<&str>) -> Result<Option<u32>> {
        if matches!(&action,
            Action::EditCandidateNotes { .. } | Action::RevertCandidateRegion {..} | Action::Accept | Action::DeliverGoal{..} | Action::Discard | Action::RegenerateCandidate | Action::ToggleCandidateGroup {..}
            | Action::ToggleCandidateSection {..} | Action::SelectVariant {..}
            | Action::RedoCandidateArrangement {..} | Action::EditHummingCandidate {..} | Action::RevertTranscriptionRegion {..}
            | Action::Audition {..} | Action::AuditionDifference {..} | Action::AuditionHumming {..} | Action::InspectTranscriptionNote {..}
            | Action::SetAuditionRange {..} | Action::SetAuditionSolo {..} | Action::ToggleAuditionPlayback
            | Action::ReviewCandidate {..} | Action::Send {replace:true,..}
            | Action::ProposeMelodyVariation {replace:true,..} | Action::ProposeRhythmVariation {replace:true,..}
            | Action::ProposeTranspose {replace:true,..} | Action::ProposeInsert {replace:true,..}
            | Action::ProposeArrangement {replace:true,..} | Action::ProposeVariants {replace:true,..}
            | Action::ProposeSectionArrangement {replace:true,..} | Action::ProposeSectionsArrangement {replace:true,..}
            | Action::ProposeDrumFill {replace:true,..} | Action::ProposeBassTransition {replace:true,..}
            | Action::ProposeVoiceLeading {replace:true,..}
        ) {
            self.check_review(expected)?;
        }
        self.dispatch(action)
    }

    pub fn dispatch(&mut self, action: Action) -> Result<Option<u32>> {
        if matches!(action,Action::CancelSave){self.workbench.cancel_save();return Ok(None);}
        if let Action::AdjustProbeSlot{probe_id,authorize,generation,parameter,value}=action {return self.probe.adjust(&self.workbench,authorize,&probe_id,generation,parameter,value).map(|_|None);}
        if let Action::RestartProbeSlot{probe_id,generation,authorize}=action {return self.probe.restart(&self.workbench,authorize,&probe_id,generation).map(|_|None);}
        if let Action::SeekProbe{tick}=action { return self.probe.seek(&self.workbench,tick).map(|_|None); }
        if self.probe.bridged() {
            match action {
                Action::Seek{tick}=>{
                    ensure(tick.is_finite() && tick>=0. && tick<self.workbench.project.end() as f64,"定位超出工程")?;
                    return self.probe.seek(&self.workbench,tick.floor() as u32).map(|_|None)
                }
                Action::Play{..}=>return Ok(None),
                Action::Stop=>{
                    let tick=self.probe.status["tick"].as_f64().unwrap_or_default();
                    self.probe.cancel();
                    return self.workbench.seek(tick).map(|_|None)
                }
                Action::Rewind=>return self.probe.seek(&self.workbench,0).map(|_|None),
                _=>{}
            }
        }
        if (self.probe.listening() || self.probe.bridged()) && !matches!(action,Action::ProbePlayback {..}|Action::RestoreFolder{preview:true,..}) { self.probe.cancel(); }
        if self.workbench.gesture.is_some() {
            if matches!(action,Action::Stop | Action::Rewind) {
                if let Err(error)=self.workbench.finish_automation(false) {
                    self.workbench.stop(None)?;
                    return Err(error);
                }
            }
            else {ensure(matches!(action, Action::WriteAutomation{..}|Action::WriteAutomations{..}|Action::FinishAutomation{..}), "请先结束自动化录制")?;}
        }
        match &action {
            Action::CancelRecording => return self.workbench.cancel_recording().map(|()| None),
            Action::CancelLong=>{self.long_analysis.cancel();return Ok(None);}
            Action::CancelProbe=>{ self.probe.cancel();return Ok(None); }
            Action::CancelSeparation => { self.separation.cancel(); return Ok(None); }
            Action::CancelStretch => { self.workbench.cancel_stretch(); return Ok(None); }
            Action::CancelHumming => { self.workbench.cancel_humming(); return Ok(None); }
            Action::PauseRenderQueue => return self.stop_queue(true).map(|_|None),
            Action::CancelExport => return self.stop_queue(false).map(|_|None),
            Action::CancelDifference => { self.workbench.difference.cancel(); return Ok(None); }
            _ => {}
        }
        if let Action::ComputerMidiNote { track, pitch, velocity } = action {
            self.computer_midi_note(track, pitch, velocity)?;
            return Ok(None);
        }
        if matches!(action, Action::StopRecording)
            || matches!(action, Action::Stop) && self.workbench.recording.is_some()
        {
            return self.workbench.stop_recording();
        }
        ensure(self.workbench.recording.is_none() || matches!(action,Action::SetTrackInputs{..}), "请先停止录音")?;
        ensure(!self.workbench.stretch_processing() || matches!(action, Action::Play { .. } | Action::Stop | Action::Seek { .. }), "请等待音频拉伸完成")?;
        if self.conversations.goal_busy() {
            ensure(!matches!(action,
                Action::ProposeMelodyVariation { .. } | Action::ProposeRhythmVariation { .. }
                | Action::ProposeTranspose { .. } | Action::ProposeInsert { .. }
                | Action::ProposeArrangement { .. } | Action::ProposeVariants { .. } | Action::ProposeOrchestration {..}
                | Action::ProposeSectionArrangement { .. } | Action::ProposeSectionsArrangement { .. }
                | Action::ProposeDrumFill { .. } | Action::ProposeBassTransition { .. }
                | Action::ProposeVoiceLeading { .. } | Action::RestoreCandidate
            ), "请先暂停制作或结束当前 Goal 审查")?;
        }
        if matches!(&action, Action::RestorePlugin{..} | Action::SkipIsolatedPlugin{..} | Action::RelinkPlugin{..} | Action::RefreshAssets |
            Action::RelinkAsset{..} | Action::RestoreFolder{preview:false,..} | Action::DeliverGoal{..}) {
            self.preflight = None;
        }
        if matches!(action, Action::Audition {..} | Action::AuditionDifference {..} | Action::SetAuditionSolo {..})
            && self.workbench.audition.as_ref().is_none_or(|a| !a.candidate && self.workbench.playback_revision.is_some())
        {
            persist_slots(&mut self.workbench, &self.plugin_windows, false)?;
        }
        if matches!(action,Action::ProbePlayback{audible:true,..}|Action::ProbePlayback{bridge:true,..}) {
            self.workbench.difference.background();
            self.stop_instrument_preview();
            ensure(self.workbench.recording.is_none() && self.workbench.transport().playing==0, "请先停止录音和播放")?;
            self.persist_windows()?;
        }
        if let Action::StartCandidatePreview { path,spec,revision,review_id,stems }=action {
            return self.preview_candidate_file(path,spec,revision,review_id,stems).map(|_|None);
        }
        if let Action::DeliverGoal{directory,spec,revision,review_id}=action {
            return self.deliver_goal(directory,spec,revision,review_id).map(|_|None);
        }
        if let Action::RetryPluginStartup=action {
            ensure(self.workbench.engine.interrupted_load,"没有待核对的启动标记")?;
            std::fs::remove_file(self.workbench.path.with_extension("barstride-loading.json"))?;
            self.workbench.engine.interrupted_load=false;
            return Ok(None);
        }
        if let Action::SkipIsolatedPlugin{track,slot}=action {
            let wb=&mut self.workbench;
            ensure(wb.engine.safe_mode() && wb.engine.is_isolated_effect(track,slot),"未找到隔离效果")?;
            ensure(wb.candidate.is_none() && !self.conversations.busy() && !self.conversations.goal_busy()
                && !self.export_job.as_ref().is_some_and(|j|j.running) && wb.transport().playing==0
                && wb.recording.is_none() && !wb.recording_pending(),"请先停播、结束录音与候选审查")?;
            wb.engine.release_isolated_effect(track,slot)?;
            wb.engine.restored_plugins.remove(&(track,slot));
            self.plugin_parameters=None;
            wb.sync_committed()?;
            return Ok(None);
        }
        if let Action::RestorePlugin { track, slot,isolate } = action {
            let workbench = &self.workbench;
            ensure(workbench.engine.safe_mode() && workbench.candidate.is_none()
                && !self.export_job.as_ref().is_some_and(|j| j.running)
                && !self.conversations.busy() && !self.conversations.goal_busy(), "请在安全模式停止制作和审查后恢复插件")?;
            let (_,_,path,uid) = workbench.project.vst3_slots().find(|(t,s,_,_)| (*t,*s)==(track,slot)).ok_or("未找到插件槽")?;
            let uid = uid.ok_or("旧版插件缺少类标识，请在普通模式完成迁移")?;
            let isolated=workbench.engine.is_isolated_effect(track,slot);
            ensure(workbench.transport().playing==0 && workbench.recording.is_none() && !workbench.recording_pending(),"请先停播、停录并完成录音保存")?;
            ensure(isolated || workbench.engine.skipped_plugins(&workbench.project).any(|(t,s,_)| (t,s)==(track,slot)), "插件已恢复")?;
            let identity = (path.to_owned(),uid.to_owned());
            self.persist_windows()?;
            let workbench = &mut self.workbench;
            if isolated{
                workbench.engine.release_isolated_effect(track,slot)?;
                workbench.engine.restored_plugins.remove(&(track,slot));
            }
            if isolate && let Err(e)=workbench.engine.isolate_effect(&workbench.project,track,slot){
                if isolated {workbench.sync_committed()?;}
                return Err(e);
            }
            workbench.engine.restored_plugins.insert((track,slot),identity);
            let result = workbench.sync_committed().and_then(|()| {
                ensure(workbench.engine.plugin_info(track,slot)?["missing"] == false, "插件恢复失败，请检查文件、版本和冻结状态")
            });
            if let Err(error) = result {
                workbench.engine.restored_plugins.remove(&(track,slot));
                if isolate {workbench.engine.release_isolated_effect(track,slot)?;}
                workbench.sync_committed()?;
                return Err(error);
            }
            if workbench.engine.interrupted_load && !workbench.engine.has_isolated_effects() && workbench.engine.skipped_plugins(&workbench.project).next().is_none() {
                std::fs::remove_file(workbench.path.with_extension("barstride-loading.json"))?;
                workbench.engine.interrupted_load=false;
            }
            self.plugin_parameters = None;
            return Ok(None);
        }
        if let Action::PreviewTake {clip,source_id:Some(source),..} = &action {
            self.long_analysis.check(&self.workbench,*clip,source)?;
        }
        if matches!(&action, Action::PreviewTake {..} | Action::AuditionHumming {..} | Action::InspectTranscriptionNote {listen:true,..}) {
            self.persist_windows()?;
        }
        if let Action::PreviewSlice { track, key, from, to } = action {
            let mut audio = self.workbench.pad_audio(track, key)?;
            ensure(from >= audio.offset && to <= audio.offset + audio.frames && to.saturating_sub(from) >= 2, "试听范围超出鼓垫")?;
            audio.offset = from;
            audio.frames = to - from;
            self.persist_windows()?;
            return self.workbench.preview_slice(audio).map(|()| None);
        }
        let action = match action {
            Action::SetParamAutomation { reference, points } => match reference.target {
                super::song::ParamTarget::Plugin { effect_id, parameter } => Action::SetAutomation {
                    track: reference.track, instrument: effect_id.is_none(), effect_id, parameter, points,
                },
                target => Action::SetMixAutomation { track: reference.track, target, points },
            },
            Action::ImportMidi { path, start } => {
                return Ok(self.import_midi_report(&path, start)?.first_clip);
            }
            action => action,
        };
        let workbench = &mut self.workbench;
        let command = match action {
            Action::SetMemoryEnabled { enabled } => {
                self.conversations.set_memory_enabled(enabled)?;
                return Ok(None);
            }
            Action::SetProjectMemory { revision, memory } => {
                ensure(!self.conversations.busy(), "请先结束当前制作任务")?;
                ensure(workbench.project.revision == revision, "工程已更新，请重新编辑记忆")?;
                ensure(memory.iter().all(|item| !item.trim().is_empty()), "记忆内容不能为空")?;
                let manual = memory.iter().filter(|item| !workbench.project.memory.contains(item))
                    .map(|item| (item.clone(), "手动录入".to_owned())).collect::<Vec<_>>();
                let result = workbench.dispatch(Command::Edit(Change::SetMemory {
                    key_signature: workbench.project.key_signature.clone(), memory,
                }))?;
                let owner = self.conversations.active_mut();
                owner.update_memory_sources(&workbench.project.memory, manual.into_iter());
                if owner.save().is_err() {
                    owner.error = Some("记忆已更新，来源信息未能写入会话文件。".into());
                }
                return Ok(result);
            }
            Action::SetGroupLimits { limits } => {
                ensure(!self.conversations.busy() && !self.conversations.goal_busy(), "请先结束当前制作任务")?;
                limits.save()?;
                workbench.group_limits=limits;
                return Ok(None);
            }
            Action::RevertCandidateRegion {clip,start,end} => {
                self.check_proposal_ready()?;
                ensure(!self.conversations.active().goal_review_open(), "请先退出目标存档审查")?;
                self.workbench.revert_notes(clip,start..end)?;
                self.conversations.candidate_owner_mut(&self.workbench).save_draft(&self.workbench)?;
                return Ok(None);
            }
            Action::EditCandidateNotes { clip, group, preview, operations } => {
                if let Some(token) = preview {
                    self.conversations.active_mut().edit_preview(workbench, &token, clip, group, operations)?;
                } else {
                    self.check_proposal_ready()?;
                    let mut sandbox = super::agent_tools::Sandbox::from_candidate(&self.workbench, None)?;
                    sandbox.edit_preview(&self.workbench, clip, group, operations)?;
                    sandbox.publish(self, true)?;
                }
                return Ok(None);
            }
            Action::ProposeBatch { request } => return self.propose_batch(request).map(|_| None),
            Action::AddTrack => Command::Edit(Change::AddTrack),
            Action::AddInstrumentTrack{profile}=>{
                let id=workbench.project.next_id;
                let mut changes=vec![Change::AddTrack];
                if profile.starts_with("personal:"){
                    changes.extend(super::personal::load(workbench,id,&profile)?.1);
                }else{
                    ensure(profile.starts_with("builtin:"),"默认轨道请选择已安装的内置或个人音色")?;
                    changes.push(super::instrument::selection(&workbench.engine,id,Some(&profile),None)?);
                }
                Command::Edit(Change::Batch{changes})
            }
            Action::LinkFaders { tracks, enabled } => {
                let mut pending = workbench.project.clone();
                pending.set_fader_link(tracks, enabled)?;
                workbench.commit(pending, History::New("调整推子联动组".into()), false)?;
                return Ok(None);
            }
            Action::MixerEdit { edit } => Command::Edit(Change::Batch { changes: workbench.project.mixer_changes(edit)? }),
            Action::AddBus => Command::Edit(Change::AddBus),
            Action::AddAudioTrack => Command::Edit(Change::AddAudioTrack),
            Action::ImportMidi { .. } | Action::SetParamAutomation { .. } => unreachable!(),
            Action::PageLongRisks { clip, source_id, offset } => {
                self.long_analysis.page(workbench, clip, &source_id, offset)?;
                return Ok(None);
            }
            Action::AnalyzeLong {clip,redo,piano}=>{
                ensure(!self.separation.running() && !self.export_job.as_ref().is_some_and(|j|j.running),"请先结束分离或导出")?;
                self.long_analysis.start(workbench,clip,redo,piano)?;
                return Ok(None)
            }
            Action::SetMidiChain { clip, revision, chain } => {
                ensure(workbench.project.revision == revision, "工程已修改，请重新打开 MIDI 处理链")?;
                let (owner, source) = workbench.project.clip(clip).ok_or("请选择 MIDI 片段")?;
                ensure(owner.frozen.is_none(), "请先解冻轨道")?;
                if workbench.project.pattern(source).midi_chain != chain {
                    let mut pending = workbench.project.clone();
                    pending.editable_pattern(clip)?.midi_chain = chain;
                    workbench.commit(pending, History::New("调整 MIDI 处理链".into()), false)?;
                }
                return Ok(Some(clip));
            }
            Action::RepairAudio { clip, revision, expected_source, spec, prepared } => {
                workbench.repair_audio(clip, revision, expected_source, spec, prepared)?;
                return Ok(Some(clip));
            }
            Action::SeparateAudio { clip } => {
                ensure(!self.long_analysis.running(),"请先结束长曲分析")?;
                ensure(!self.conversations.busy() && !self.conversations.goal_busy() && workbench.candidate.is_none()
                    && !workbench.recording_pending() && !workbench.humming_processing()
                    && !self.export_job.as_ref().is_some_and(|job| job.running), "请先结束制作、录音、导出和候选审查")?;
                return self.separation.start(workbench,clip).map(|()|None);
            }
            Action::ImportAudio { track, start, path, library } => {
                let _guard = library.map(|item| item.hold(&path)).transpose()?;
                return workbench.import_audio(track, start, &path).map(Some);
            }
            Action::SliceSample { track, key, count, transient, boundaries, midi_start } =>
                return workbench.slice_samples(track, vec![super::drum_pads::SampleSlice { key, count, transient, boundaries, keys:None }], midi_start),
            Action::SliceSamples { track, slices, midi_start } =>
                return workbench.slice_samples(track, slices, midi_start),
            Action::PreviewSlice { .. } | Action::RestorePlugin { .. } | Action::SkipIsolatedPlugin {..} => unreachable!(),
            Action::ConfigureSample { track, key, settings } => return workbench.configure_sample(track, key, settings).map(|()| None),
            Action::SetDrumPad { track, key, path, replace_source } => {
                if let Some(path) = path {
                    let bound = super::drum_pads::MAX_WAV_BYTES as u64;
                    let metadata = fs::metadata(&path)?;
                    ensure(metadata.is_file() && metadata.len() <= bound, "请选择不超过 16 MiB 的 WAV 采样")?;
                    use std::io::Read;
                    let mut wav = Vec::with_capacity(metadata.len() as usize);
                    fs::File::open(&path)?.take(bound + 1).read_to_end(&mut wav)?;
                    let name = path.file_name().map(|name| name.to_string_lossy()).ok_or("请提供 WAV 采样文件名")?;
                    workbench.set_drum_pad(track, key, Some((&name, &wav)), replace_source)?;
                } else {
                    workbench.set_drum_pad(track, key, None, replace_source)?;
                }
                return Ok(None);
            }
            Action::SetAudioWarp { clip, markers } => Command::Edit(Change::SetAudioWarp { clip, markers }),
            Action::SetAudioStretch { clip, beats, semitones, tuning } => {
                let mut pending = workbench.project.clone();
                pending.set_audio_stretch(clip, beats, semitones, tuning)?;
                if pending != workbench.project {
                    workbench.commit_stretch_edit(pending, History::New("设置音频拉伸与移调".into()))?;
                }
                return Ok(Some(clip));
            }
            Action::CloneTrack { track } => {
                let mut pending = workbench.project.clone();
                let created = pending.clone_track(track)?;
                workbench.commit(pending, History::New("复制轨道".into()), false)?;
                return Ok(Some(created));
            }
            Action::ApplyTemplate { template } => {
                let mut pending = workbench.project.clone();
                let created = pending.apply_template(&template)?;
                workbench.commit(pending, History::New("套用曲风模板".into()), false)?;
                return Ok(Some(created));
            }
            Action::ImportWav { track, start, path } => {
                return workbench.import_wav(track, start, &path);
            }
            Action::SetMetronome { enabled, count_in } => {
                return workbench.set_metronome(enabled, count_in).map(|()| None);
            }
            Action::StartHumming { start, track } => {
                ensure(!self.conversations.busy() && !self.export_job.as_ref().is_some_and(|job| job.running), "请先结束当前制作或导出")?;
                return workbench.start_humming(start, track).map(|()| None);
            }
            Action::TranscribeHumming { clip, track } => {
                ensure(!self.conversations.busy(), "请先结束当前制作任务")?;
                return workbench.transcribe_audio(clip, track).map(|()| None);
            }
            edit @ (Action::EditHummingCandidate { .. } | Action::RevertTranscriptionRegion { .. }) => {
                match edit {
                    Action::EditHummingCandidate { group, operations } => workbench.edit_humming_candidate(group, operations)?,
                    Action::RevertTranscriptionRegion { group, start, end } => workbench.revert_transcription_region(group, start..end)?,
                    _ => unreachable!(),
                }
                self.conversations.candidate_owner_mut(workbench).save_draft(workbench)?;
                return Ok(None);
            }
            Action::AuditionHumming { group } => return workbench.audition_humming(group).map(|()| None),
            Action::InspectTranscriptionNote { group, note, listen } => return workbench.inspect_transcription_note(group,note,listen).map(|()| None),
            Action::ImportUserSfz { track, path } => return workbench.import_user_sfz(track, &path).map(|()| Some(track)),
            Action::RetryCapture=>{
                workbench.retry_capture()?;
                return Ok(None)
            }
            Action::ProbePlayback{start,audible,bridge,authorize,bypass,isolate,additional}=>{
                ensure(!self.export_job.as_ref().is_some_and(|j|j.running) && !workbench.recording_pending(),"请先结束导出和录音")?;
                self.probe.start(workbench,start,audible,bridge,authorize,bypass,isolate,additional)?;
                return Ok(None);
            }
            Action::MeasureLoopback{clips,tick,threshold}=>{
                self.loopback=None;
                self.loopback=Some(workbench.measure_loopback(&clips,tick,threshold.unwrap_or(0.25))?);
                return Ok(None)
            }
            Action::PreflightExport { spec, stems } => {
                self.preflight = None;
                self.preflight = Some(super::render::preflight(workbench, &workbench.project, &spec, stems)?.0);
                return Ok(None);
            }
            Action::VerifyPackage{directory}=>{
                self.package_check=None;
                self.package_check=Some(super::delivery::verify_local(workbench,&directory)?);
                return Ok(None)
            }
            Action::CleanProjectAssets | Action::RestoreFolder{..} | Action::CollectProject { .. } => {
                ensure(!self.long_analysis.running() && !self.separation.running(), "请先完成或取消音频分析")?;
                ensure(!self.export_job.as_ref().is_some_and(|job| job.running) && !workbench.recording_pending()
                    && !workbench.humming_processing() && !self.conversations.busy(), "请先结束录音、导出或制作任务")?;
                return match action {
                    Action::RestoreFolder{directory,preview}=>{
                        self.package_check=None;
                        self.package_check=Some(workbench.restore_folder(&directory,preview)?);
                        Ok(None)
                    }
                    Action::CollectProject { directory,include_session } => {
                        self.collection=None;
                        let (count,report)=workbench.collect_project(&directory,include_session)?;
                        self.collection=Some(report);
                        Ok(Some(count))
                    },
                    _ => workbench.clean_project_assets().map(Some),
                };
            }
            Action::CleanStretchCache => {
                ensure(!self.long_analysis.running(),"请先结束长曲分析")?;
                ensure(!self.export_job.as_ref().is_some_and(|job| job.running), "请等待导出完成后清理拉伸缓存")?;
                return workbench.clean_stretch_cache().map(|()| None);
            }
            Action::WriteAutomations{updates}=>{
                ensure(!self.conversations.busy() && !self.conversations.goal_busy() && !self.export_job.as_ref().is_some_and(|j|j.running),"请先结束制作或导出")?;
                return workbench.write_automations(updates).map(|()|None);
            }
            Action::WriteAutomation {track,target,mode,value,release} => {
                ensure(!self.conversations.busy() && !self.conversations.goal_busy() && !self.export_job.as_ref().is_some_and(|j|j.running),"请先结束制作或导出")?;
                return workbench.write_automation(track,target,mode,value,release).map(|()|None);
            }
            Action::FinishAutomation {cancel,track,target} => {
                return workbench.finish_target(cancel,track,target).map(|()|None);
            }
            Action::Arrange { edit } => return workbench.arrange(edit),
            Action::SwitchTake{group,output,stamp,index,clip,start,end,fork}=>{
                let (segments,linked)=super::arrangement_edit::switch_take(&workbench.project,group,output,&stamp,index,clip,(start,end))?;
                return workbench.comp_takes(segments,Some(group),linked,fork).map(Some)
            }
            Action::CompTakes { segments, track, linked, stamp } => {
                if let Some(id)=track {
                    ensure(workbench.project.layout.comps.iter().any(|c|c.track==id && c.group==id && Some(&c.stamp)==stamp.as_ref()),
                        "合成版本已变化，请重新加载当前选段")?;
                }
                return workbench.comp_takes(segments,track,linked,false).map(Some)
            }
            Action::PreviewTake {clip,start,end,..} => return workbench.preview_take(clip,start,end).map(|()|None),
            Action::RemapCc { clip, from, to } => return workbench.remap_cc(clip, from, to).map(|()|None),
            Action::PerformNotes { clip, ids, style } => return workbench.perform_notes(clip, ids, style),
            Action::CalibrateInput {config,residual_frames} => return workbench.engine.devices.calibrate(&config,residual_frames).map(|()|None),
            Action::SetTrackInputs { inputs } => return workbench.set_inputs(inputs).map(|()| None),
            Action::RecordArmed { start, end, looping } => {
                ensure(!self.conversations.busy() && !self.conversations.goal_busy()
                    && !self.export_job.as_ref().is_some_and(|job|job.running), "请先结束制作和导出")?;
                return workbench.record_armed(start,end,looping).map(|()|None);
            }
            Action::StartRecording { track, start, midi_device, mpe } => {
                ensure(!self.conversations.busy(), "请先结束当前制作任务")?;
                ensure(
                    !self.export_job.as_ref().is_some_and(|job| job.running),
                    "请等待导出完成",
                )?;
                return workbench.start_take(track, start, midi_device.as_deref(), workbench.count_in,mpe).map(|()| None);
            }
            Action::TrimAudioClip { clip, start, end } => {
                Command::Edit(Change::TrimAudioClip { clip, start, end })
            }
            Action::SplitAudioClip { clip, at } => {
                Command::Edit(Change::SplitAudioClip { clip, at })
            }
            Action::SetAudioClipLoop { clip, end } => Command::Edit(Change::SetAudioClipLoop { clip, end }),
            Action::SetAudioClipGain { clip, gain_db } => {
                ensure((-100.0..=24.0).contains(&gain_db), "片段增益须在 -100 至 +24 dB 范围内")?;
                Command::Edit(Change::SetAudioClipGain { clip, gain_centidb: (gain_db * 100.0).round() as i32 })
            }
            Action::SetAudioClipFades {
                clip,
                fade_in_ms,
                fade_out_ms,
            } => Command::Edit(Change::SetAudioClipFades {
                clip,
                fade_in_ms,
                fade_out_ms,
            }),
            Action::CrossfadeAudioClips { left, right } => {
                Command::Edit(Change::CrossfadeAudioClips { left, right })
            }
            Action::SetTrackOutput { track, bus } => {
                Command::Edit(Change::SetTrackOutput { track, bus })
            }
            Action::SetTrackSend { track, bus, db, tap } => {
                Command::Edit(Change::SetTrackSend { track, bus, db, tap })
            }
            Action::SetSidechain { track, effect_id, sidechain } => {
                workbench.check_sidechain_port(&workbench.project, track, effect_id, sidechain)?;
                Command::Edit(Change::SetSidechain { track, effect_id, sidechain })
            }
            Action::SetTrackFrozen { track, frozen } => {
                if frozen {
                    ensure(!self.export_job.as_ref().is_some_and(|job| job.running), "请等待导出完成或取消导出")?;
                    persist_slots(workbench, &self.plugin_windows, false)?;
                    while let Some(index) =
                        self.plugin_windows.iter().position(|(id, _)| *id == track)
                    {
                        let (_, slot) = self.plugin_windows[index];
                        workbench.engine.close_plugin_ui(track, slot)?;
                        self.plugin_windows.remove(index);
                    }
                }
                return workbench.set_track_frozen(track, frozen).map(|()| None);
            }
            Action::RestoreRevision { revision } => Command::RestoreRevision(revision),
            Action::DeleteTrack { track } => Command::Edit(Change::DeleteTrack { track }),
            Action::SetTrack {
                track,
                name,
                color,
                role,
            } => Command::Edit(Change::SetTrack {
                track,
                name,
                color,
                role,
            }),
            Action::CreateFirstClip { track } => Command::CreateFirstClip(track),
            Action::AddClip {
                track,
                start,
                length,
            } => Command::Edit(Change::AddClip {
                track,
                start,
                length,
            }),
            Action::MoveClip { clip, start } => Command::Edit(Change::MoveClip { clip, start }),
            Action::MoveClipToTrack { clip, track, start } => {
                Command::Edit(Change::MoveClipToTrack { clip, track, start })
            }
            Action::DeleteClip { clip } => Command::Edit(Change::DeleteClip { clip }),
            Action::SetCreativeRules { rules } => {
                let mut pending = workbench.project.clone();
                pending.creative_rules = rules;
                pending.validate()?;
                workbench.commit(pending, History::New("修改 Agent 创作约束".into()), false)?;
                return Ok(None);
            }
            Action::SetClipAgentLock { clip, locked } => Command::SetClipAgentLock { clip, locked },
            Action::ResizeClip { clip, length } => {
                Command::Edit(Change::ResizeClip { clip, length })
            }
            Action::DuplicateClip {
                clip,
                track,
                start,
                shared,
            } => Command::Edit(Change::DuplicateClip {
                clip,
                track,
                start,
                shared_pattern: shared,
            }),
            Action::SetTiming {
                bpm_tenths,
                time_sig_num,
                time_sig_den,
            } => Command::Edit(Change::SetTiming {
                bpm_tenths,
                time_sig_num,
                time_sig_den,
            }),
            Action::SetMaster { db } => Command::Edit(Change::SetMaster { db }),
            Action::SetSectionChords { section, chords } => {
                Command::Edit(Change::SetSectionChords {
                    id: section,
                    chords,
                })
            }
            Action::AutomationClip { edit } => {
                let mut pending = workbench.project.clone();
                let id = pending.edit_automation_clip(edit, |track, slot, index| {
                    let items = workbench.engine.plugin_parameters(track, slot)?;
                    let item = super::engine::PluginParameter::resolve(&items, Some(index), None)?;
                    ensure(item.automatable, "该插件参数未公开自动化能力")
                })?;
                workbench.commit(pending, History::New("编辑自动化片段".into()), false)?;
                return Ok(Some(id));
            }
            Action::SetMixAutomation { track, target, points } => Command::Edit(Change::SetMixAutomation {
                track, lane: super::song::MixAutomationLane { target, points },
            }),
            Action::SetAutomation {
                track,
                instrument,
                effect_id,
                parameter,
                points,
            } => {
                let slot = workbench
                    .project
                    .plugin_slot(track, instrument, effect_id)?;
                if !points.is_empty() {
                    let parameters = workbench.engine.plugin_parameters(track, slot)?;
                    let parameter = super::engine::PluginParameter::resolve(
                        &parameters,
                        Some(parameter),
                        None,
                    )?;
                    ensure(parameter.automatable, "该插件参数未公开自动化能力")?;
                }
                let reference = super::song::ParamRef {
                    track, target: super::song::ParamTarget::Plugin { effect_id: (slot != 0).then_some(slot), parameter },
                };
                Command::Edit(reference.change(points))
            }
            Action::SetTimingPoints { points } => Command::Edit(Change::SetTimingPoints(
                points.into_iter().map(TimingInput::point).collect::<Result<Vec<_>>>()?,
            )),
            Action::SetTimingChange { change } => Command::Edit(Change::SetTimingChange(change)),
            Action::SetContext {
                key_signature,
                sections,
                memory,
            } => {
                let mut changes = vec![Change::SetMemory {
                    key_signature: (!key_signature.trim().is_empty()).then_some(key_signature),
                    memory,
                }];
                changes.extend(
                    workbench
                        .project
                        .sections
                        .iter()
                        .filter(|old| {
                            !sections
                                .iter()
                                .any(|section| section.id != 0 && section.id == old.id)
                        })
                        .map(|old| Change::DeleteSection { id: old.id }),
                );
                changes.extend(
                    sections
                        .into_iter()
                        .map(|section| Change::UpsertSection { section }),
                );
                Command::Edit(Change::Batch { changes })
            }
            Action::InsertNote { clip, note } => Command::Edit(Change::InsertNote { clip, note }),
            Action::EditNote {
                clip,
                before,
                after,
            } => Command::Edit(Change::EditNote(NoteEdit {
                clip,
                before,
                after,
            })),
            Action::DeleteNote { clip, note } => Command::Edit(Change::DeleteNote { clip, note }),
            Action::EditNotes { clip, operations } => Command::EditNotes { clip, operations },
            Action::SetNoteExpressions{clip,edits}=>{
                let mut ids=std::collections::BTreeSet::new();
                ensure((1..=512).contains(&edits.len()) && edits.iter().all(|edit|ids.insert(edit.note)),
                    "请指定同一片段内 1–512 个不同的音符")?;
                Command::Edit(Change::Batch{changes:edits.into_iter().map(|e|
                    Change::SetNoteExpression{clip,note:e.note,expression:e.expression}).collect()})
            }
            Action::SetNoteExpression{clip,note,expression}=>Command::Edit(Change::SetNoteExpression{clip,note,expression}),
            Action::SetMidiControls { clip, controller, points } =>
                Command::Edit(Change::SetMidiControls { clip, controller, points }),
            Action::Mix { track, mix } => Command::Edit(workbench.project.fader_change(track, mix)?),
            Action::Plugin {
                track,
                instrument,
                path, class_uid,
            } => {
                self.plugin_parameters = None;
                Command::Edit(Change::Plugin {
                    track,
                    instrument,
                    path, class_uid, patch: None,
                })
            }
            Action::SetInstrumentMacro { track, r#macro, value } =>
                Command::Edit(Change::SetInstrumentMacro { track, r#macro, value }),
            Action::SetSurgePatch { track, patch } => {
                self.plugin_parameters = None;
                Command::Edit(super::surge::choose(&workbench.engine, track, &patch)?)
            }
            Action::SetTrackInstrument { track, builtin, preset } => {
                self.plugin_parameters = None;
                Command::Edit(Change::SetTrackInstrument { track, builtin, preset })
            }
            Action::SetBuiltinEffect { track, effect } => {
                self.plugin_parameters = None;
                Command::Edit(Change::SetBuiltinEffect { track, effect })
            }
            Action::AddEffect { track, source } => {
                Command::Edit(Change::AddEffect { track, source })
            }
            Action::MoveEffect {
                track,
                effect_id,
                index,
            } => Command::Edit(Change::MoveEffect {
                track,
                effect_id,
                index,
            }),
            Action::RemoveEffect { track, effect_id } => {
                if self
                    .plugin_parameters
                    .as_ref()
                    .is_some_and(|params| params["effectId"] == effect_id)
                {
                    self.plugin_parameters = None;
                }
                Command::Edit(Change::RemoveEffect { track, effect_id })
            }
            Action::Undo | Action::Redo => {
                let command = if matches!(action, Action::Undo) {
                    Command::Undo
                } else {
                    Command::Redo
                };
                let result = workbench.dispatch(command)?;
                self.refresh_plugin_parameters();
                return Ok(result);
            }
            other => {
                let changes_review = matches!(other, Action::ToggleCandidateGroup { .. }
                    | Action::ToggleCandidateSection { .. } | Action::SelectVariant { .. }
                    | Action::RedoCandidateArrangement { .. } | Action::RestoreCandidate);
                self.perform(other)?;
                if changes_review {
                    self.conversations.candidate_owner_mut(&self.workbench).save_draft(&self.workbench)?;
                }
                return Ok(None);
            }
        };
        workbench.dispatch(command)
    }

    fn refresh_plugin_parameters(&mut self) {
        self.plugin_parameters = self.plugin_parameters.take().and_then(|view| {
            let track = view["track"].as_u64()? as u32;
            let slot = view["effectId"].as_u64().unwrap_or(0) as u32;
            parameter_view(&self.workbench, track, slot)
                .ok()
                .filter(|next| {
                    next["items"]
                        .as_array()
                        .is_some_and(|items| !items.is_empty())
                })
        });
    }

    fn perform(&mut self, action: Action) -> Result<()> {
        let workbench = &mut self.workbench;
        let previous_owner = workbench.candidate_thread.clone();
        match action {
            Action::StartSave => {
                ensure(!workbench.saving() || workbench.autosaving(),"已有后台保存任务")?;
                let autosave=std::mem::take(&mut workbench.autosave);
                let captured=persist_slots(workbench,&self.plugin_windows,false);
                workbench.autosave=autosave;
                captured?;
                if workbench.autosaving() {
                    workbench.cancel_save();
                    workbench.poll_save(true);
                }
                workbench.start_save().inspect_err(|e|workbench.save_error=Some(e.to_string()))
            }
            Action::Save => {
                persist_slots(workbench, &self.plugin_windows, false)?;
                workbench.save()
            }
            Action::Play { resume } => {
                let transport = workbench.transport();
                let tick = if resume {
                    transport.tick
                } else {
                    workbench.playback_anchor
                };
                if transport.playing != 0 {
                    return Ok(());
                }
                workbench.start(if tick >= f64::from(workbench.project.end()) {
                    0.0
                } else {
                    tick
                })
            }
            Action::Stop => workbench.stop(None),
            Action::Rewind => {
                workbench.stop(Some(0.0))?;
                workbench.seek(0.0)
            }
            Action::Seek { tick } => {
                ensure(
                    tick.is_finite()
                        && (0.0..=f64::from(workbench.project.timing().end_tick())).contains(&tick),
                    "定位超出时间轴",
                )?;
                workbench.seek(tick)
            }
            Action::PreviewMix { track, mix } => workbench.preview_mix(track, mix),
            Action::SetLoop {
                enabled,
                start,
                end,
            } => workbench.set_loop(enabled.then_some(start..end)),
            Action::SetAutosave { enabled } => workbench.set_autosave(enabled),
            Action::ReopenDevice => {
                ensure(workbench.inputs.is_empty() && !workbench.engine.has_isolated_effects(),"请先断开录音路由并结束效果器隔离")?;
                workbench.reconnect()
            }
            Action::RetryProjection => workbench.sync_committed(),
            Action::AudioDevices { probe } => workbench.engine.devices.inspect(probe.as_ref()).map(|_| ()),
            Action::ConfigureAudio { config } => {
                ensure(!self.export_job.as_ref().is_some_and(|job| job.running), "请先结束导出")?;
                ensure(workbench.inputs.is_empty() && !workbench.engine.has_isolated_effects(),"请先断开录音路由并结束效果器隔离")?;
                workbench.stop(None)?;
                workbench.engine.devices.apply(&config)?;
                workbench.sync_committed()
            }
            Action::RefreshAssets | Action::RelinkAsset { .. } => {
                ensure(!self.export_job.as_ref().is_some_and(|job| job.running)
                    && !workbench.humming_processing(), "请先结束导出或哼唱分析")?;
                if let Action::RelinkAsset { asset_id, path } = action {
                    workbench.relink_asset(&asset_id, &path)
                } else {
                    workbench.refresh_assets()
                }
            }
            Action::PreviewNote {
                track,
                pitch,
                velocity,
            } => {
                ensure(
                    pitch < 128 && velocity < 128,
                    "试听音高或力度超出 MIDI 范围",
                )?;
                workbench
                    .engine
                    .preview_note(track, pitch, velocity, velocity != 0)
            }
            Action::ComputerMidiNote { .. } => unreachable!(),
            Action::AllNotesOff { track } => workbench.engine.all_notes_off(track),
            Action::ExportMidi { path, overwrite } => {
                super::midi_export::export(&workbench.project, Path::new(&path), overwrite)
            }
            Action::ExportWav { path, mut spec, overwrite } => {
                ensure(spec.format != Some(super::render::AudioFormat::Flac), "请使用 export_flac 导出 FLAC")?;
                spec.format = Some(super::render::AudioFormat::Wav);
                self.begin_render(path.into(), spec, false, overwrite, true)
            }
            Action::ExportFlac { path, mut spec, overwrite } => {
                ensure(spec.format != Some(super::render::AudioFormat::Wav), "请使用 export_wav 导出 WAV")?;
                spec.format = Some(super::render::AudioFormat::Flac);
                self.begin_render(path.into(), spec, false, overwrite, true)
            }
            Action::BounceTrack { track, spec } => self.begin_bounce(track, spec),
            Action::StartExport { path, spec, overwrite } => self.begin_render(path.into(), spec, false, overwrite, false),
            Action::ResumeRenderQueue{id,review_id}=>self.recover_queue(&id,review_id,false),
            Action::DiscardRenderQueue{id}=>self.recover_queue(&id,None,true),
            Action::StartRenderQueue { revision,review_id,entries } => self.begin_queue(revision,review_id,entries),
            Action::StartStems { directory, spec } => self.begin_render(directory, spec, true, false, false),
            Action::RelinkPlugin { track, slot, path, class_uid } => {
                let mut pending = workbench.project.clone();
                let isolated=workbench.engine.safe_mode();
                if isolated {
                    ensure(workbench.portable && !super::engine::Engine::safe_plugins() && !workbench.engine.interrupted_load
                        && !self.conversations.busy() && !self.conversations.goal_busy() && workbench.candidate.is_none()
                        && workbench.engine.skipped_plugins(&pending).any(|(t,s,_)|(t,s)==(track,slot)),
                        "仅允许为已隔离的归集槽显式选择本机插件")?;
                }
                super::vst3::relink(&workbench.engine, &mut pending, track, slot, path, class_uid)?;
                if isolated && pending == workbench.project {
                    return self.dispatch(Action::RestorePlugin { track, slot,isolate:false }).map(|_| ());
                }
                if isolated {
                    let (_,_,file,uid)=pending.vst3_slots().find(|(t,s,_,_)|(*t,*s)==(track,slot)).ok_or("未找到重定位的插件")?;
                    workbench.engine.restored_plugins.insert((track,slot),(file.into(),uid.ok_or("插件无类标识")?.into()));
                }
                if let Err(e)=workbench.commit(pending, super::workbench::History::New("重定位插件".into()), true){
                    if isolated{workbench.engine.restored_plugins.remove(&(track,slot));let _=workbench.sync_committed();}
                    return Err(e)
                }
                self.plugin_parameters = None;
                Ok(())
            }
            Action::ScanPlugins { retry, path } => {
                self.plugins = workbench.engine.scan_vst3(retry, path)?;
                Ok(())
            }
            Action::PluginUi {
                track,
                instrument,
                effect_id,
            } => {
                ensure(
                    workbench
                        .audition
                        .as_ref()
                        .is_none_or(|audition| !audition.candidate && workbench.playback_revision.is_some()),
                    "请先停止候选试听，再打开插件窗口",
                )?;
                let slot = workbench
                    .project
                    .plugin_slot(track, instrument, effect_id)?;
                workbench.engine.open_plugin_ui(track, slot)?;
                if !self.plugin_windows.contains(&(track, slot)) {
                    self.plugin_windows.push((track, slot));
                }
                Ok(())
            }
            Action::ClosePluginUi {
                track,
                instrument,
                effect_id,
            } => {
                let slot = workbench
                    .project
                    .plugin_slot(track, instrument, effect_id)?;
                persist_plugin(workbench, track, slot)?;
                workbench.engine.close_plugin_ui(track, slot)?;
                self.plugin_windows.retain(|value| *value != (track, slot));
                Ok(())
            }
            Action::SavePluginState {
                track,
                instrument,
                effect_id,
            } => {
                let slot = workbench
                    .project
                    .plugin_slot(track, instrument, effect_id)?;
                persist_plugin(workbench, track, slot)
            }
            Action::GetPluginParameters {
                track,
                instrument,
                effect_id,
            } => {
                let slot = workbench
                    .project
                    .plugin_slot(track, instrument, effect_id)?;
                self.plugin_parameters = Some(parameter_view(workbench, track, slot)?);
                Ok(())
            }
            Action::SetPluginParameter {
                track,
                instrument,
                effect_id,
                parameter,
                value,
                unit,
            } => {
                let slot = workbench
                    .project
                    .plugin_slot(track, instrument, effect_id)?;
                let mut parameters = workbench.engine.plugin_parameters(track, slot)?;
                if unit.is_some() {
                    super::plugin_profile::describe(&workbench.project, track, slot, &mut parameters)?;
                }
                let item = super::engine::PluginParameter::resolve(&parameters, Some(parameter), None)?;
                ensure(item.writable, "未找到可写的插件参数")?;
                let value = if let Some(unit) = unit {
                    item.physical(value, &unit)?
                } else {
                    ensure((0.0..=1.0).contains(&value), "插件参数须在 0–1 范围")?;
                    (value * f64::from(super::song::PARAMETER_SCALE)).round() as u32
                };
                let value = super::song::PluginParameterValue {
                    instrument,
                    effect_id: (slot != 0).then_some(slot),
                    parameter,
                    value,
                };
                workbench.dispatch(Command::Edit(Change::PluginParameter { track, value }))?;
                self.plugin_parameters = Some(parameter_view(workbench, track, slot)?);
                Ok(())
            }
            Action::ProposeMelodyVariation {
                plan,
                steps,
                replace,
            } => {
                workbench.propose_variation(&plan, Variation::Melody(steps), replace)?;
                self.conversations.claim_candidate(workbench, previous_owner)?;
                Ok(())
            }
            Action::ProposeRhythmVariation { plan, replace } => {
                workbench.propose_variation(&plan, Variation::Offbeat, replace)?;
                self.conversations.claim_candidate(workbench, previous_owner)?;
                Ok(())
            }
            Action::ProposeTranspose {
                clip,
                first_bar,
                last_bar,
                semitones,
                replace,
            } => {
                let context = ClipContext::capture(&workbench.project, clip)?;
                workbench.propose_transpose(&context, first_bar, last_bar, semitones, replace)?;
                self.conversations.claim_candidate(workbench, previous_owner)?;
                Ok(())
            }
            Action::ProposeInsert {
                clip,
                notes,
                replace,
            } => {
                let context = ClipContext::capture(&workbench.project, clip)?;
                workbench.propose_insert(&context, notes, replace)?;
                self.conversations.claim_candidate(workbench, previous_owner)?;
                Ok(())
            }
            Action::ProposeArrangement {
                parts: [first, second],
                replace,
            } => {
                let a = ClipContext::capture(&workbench.project, first.clip)?;
                let b = ClipContext::capture(&workbench.project, second.clip)?;
                workbench.propose_arrangement([(&a, first.notes), (&b, second.notes)], replace)?;
                self.conversations.claim_candidate(workbench, previous_owner)?;
                Ok(())
            }
            Action::Audition { candidate } => workbench.audition(candidate),
            Action::AuditionDifference { mode } => workbench.audition_difference(mode),
            Action::SetAuditionSolo { enabled } => workbench.set_audition_solo(enabled),
            Action::SetAuditionRange { start, end } => workbench.set_audition_range(start..end),
            Action::ToggleAuditionPlayback => workbench.toggle_audition_playback(),
            Action::RedoCandidateArrangement { group, style, first_bar, last_bar } => {
                ensure(!self.conversations.busy() && !self.conversations.goal_busy(), "请在当前制作结束后重做，Goal 使用自己的里程碑重做入口")?;
                let bars = first_bar.or(last_bar).zip(last_bar.or(first_bar));
                workbench.redo_arrangement_group(group, style, bars)
            }
            Action::ToggleCandidateGroup { group, enabled } => {
                workbench.toggle_group(group, enabled)
            }
            Action::ToggleCandidateSection { section, enabled } => {
                workbench.toggle_section(section, enabled)
            }
            Action::SelectVariant { variant } => workbench.select_variant(variant),
            Action::ReplayMusicScript { change_set_id } => self.replay_music_script(&change_set_id),
            Action::StageScriptReplay { preview_id } => self.stage_script_replay(&preview_id),
            Action::CancelScriptReplay { change_set_id } => self.cancel_script_replay(&change_set_id),
            Action::RestoreCandidate => {
                ensure(!self.conversations.busy(), "请等待当前任务结束")?;
                self.conversations.active_mut().restore_draft(workbench)
            },
            Action::ProposeOrchestration{plan}=>{
                let mut sandbox=super::agent_tools::Sandbox::new(&workbench.project,None,None,vec![],None);
                sandbox.call(workbench,"propose_orchestration",serde_json::to_value(plan)?)?;
                workbench.install_variants(sandbox.finish(),false)?;
                self.conversations.claim_candidate(workbench,previous_owner)?;
                Ok(())
            }
            Action::ProposeVariants { variants, replace } => {
                let variants = workbench.build_variants(&workbench.project, variants)?;
                workbench.install_variants(variants, replace)?;
                self.conversations.claim_candidate(workbench, previous_owner)?;
                Ok(())
            }
            Action::ProposeSectionArrangement { plan, replace } => {
                let variants = plan.variants(&workbench.project, None)?;
                workbench.install_variants(variants, replace)?;
                self.conversations.claim_candidate(workbench, previous_owner)?;
                Ok(())
            }
            Action::ProposeSectionsArrangement { plan, replace } => {
                let variants = plan.variants(&workbench.project, None)?;
                workbench.install_variants(variants, replace)?;
                self.conversations.claim_candidate(workbench, previous_owner)?;
                Ok(())
            }
            Action::ProposeDrumFill { plan, replace } => {
                let variants = plan.variants(&workbench.project, None, TransitionKind::DrumFill)?;
                workbench.install_variants(variants, replace)?;
                self.conversations.claim_candidate(workbench, previous_owner)?;
                Ok(())
            }
            Action::ProposeBassTransition { plan, replace } => {
                let variants = plan.variants(&workbench.project, None, TransitionKind::Bass)?;
                workbench.install_variants(variants, replace)?;
                self.conversations.claim_candidate(workbench, previous_owner)?;
                Ok(())
            }
            Action::ProposeVoiceLeading { plan, replace } => {
                let variants =
                    plan.variants(&workbench.project, None, TransitionKind::VoiceLeading)?;
                workbench.install_variants(variants, replace)?;
                self.conversations.claim_candidate(workbench, previous_owner)?;
                Ok(())
            }
            Action::Accept => {
                let owner = self.conversations.candidate_owner_mut(workbench);
                if owner.goal_review_open() {
                    return owner.accept_goal(workbench, None);
                }
                let old_len = workbench.project.memory.len();
                let sources: Vec<_> = workbench.candidate.iter().flat_map(|c| &c.groups)
                    .filter(|g| g.enabled && g.is_memory_suggestion())
                    .map(|g| g.rationale.clone()).collect();
                if let Some(label) = owner.draft_label() {
                    workbench.accept_named(label)?;
                } else {
                    workbench.accept()?;
                }
                owner.update_memory_sources(&workbench.project.memory,
                    workbench.project.memory.iter().skip(old_len).cloned().zip(sources));
                owner.mark_plan_accepted();
                owner.finish_candidate(format!(
                    "已提交候选 · 工程修订 {}",
                    workbench.project.revision
                ));
                Ok(())
            }
            Action::Discard => {
                let owner = self.conversations.candidate_owner_mut(workbench);
                if owner.goal_review_open() {
                    return owner.close_goal_review(workbench);
                }
                workbench.discard()?;
                owner.finish_candidate("已放弃候选".to_owned());
                Ok(())
            }
            Action::Send {
                clip,
                section,
                prompt,
                replace,
                first_bar,
                last_bar,
                note_ids,
                mode,
                connection,
                model,
                thinking,
                tool_catalog,
                music_skills,
                async_questions,
                predict_input,
                language,
            } => {
                ensure(language.as_deref().is_none_or(|lang| matches!(lang, "en" | "zh-CN")), "不支持该界面语言")?;
                ensure(
                    matches!(mode, AgentMode::Ask | AgentMode::Plan | AgentMode::Edit),
                    "请使用制作目标或候选复核的专用入口",
                )?;
                self.conversations.require_task_slot()?;
                ensure(!self.conversations.active().goal_running(), "请先暂停当前 Goal")?;
                if mode == AgentMode::Edit {
                    ensure(!self.conversations.goal_busy(), "请先处理当前 Goal 候选")?;
                    ensure(replace || workbench.candidate_thread.as_deref().is_none_or(|id| id == self.conversations.active_id()),
                        "另一个制作对话有待审候选，请先处理或明确替换候选")?;
                }
                ensure(prompt.chars().count() <= 4000, "制作指令最多 4000 字")?;
                ensure(
                    section.is_none()
                        || clip.is_none()
                            && first_bar.is_none()
                            && last_bar.is_none()
                            && note_ids.is_empty(),
                    "段落、片段和手动范围须分别发送",
                )?;
                let context = clip
                    .map(|id| ClipContext::capture(&workbench.project, id))
                    .transpose()?;
                let companions = context
                    .as_ref()
                    .map_or_else(Vec::new, |clip| clip.companions(&workbench.project));
                ensure(
                    note_ids.len() <= 128
                        && (note_ids.is_empty()
                            || context.as_ref().is_some_and(|clip| {
                                note_ids
                                    .iter()
                                    .all(|id| clip.notes.iter().any(|note| note.id == *id))
                            })),
                    "音符选区已变化或超过 128 个音符",
                )?;
                let range = if let (None, None) = (first_bar, last_bar) {
                    None
                } else {
                    let first = first_bar.or(last_bar).ok_or("缺少起始小节")?;
                    let last = last_bar.or(first_bar).ok_or("缺少结束小节")?;
                    ensure(
                        first > 0
                            && first <= last
                            && last
                                <= workbench
                                    .project
                                    .timing()
                                    .last_bar(),
                        "所选小节超出时间轴",
                    )?;
                    Some((first, last))
                };
                self.conversations.active_mut().start_project(
                    &workbench.project,
                    context,
                    companions,
                    range,
                    section,
                    note_ids,
                    &prompt,
                    replace,
                    RunOptions {
                        replace_review: if replace { workbench.review_id()? } else { None },
                        mode,
                        model: ModelSelection {
                            connection,
                            model,
                            thinking,
                        },
                        tool_catalog,
                        music_skills,
                        async_questions,
                        predict_input,
                        language,
                        ..RunOptions::default()
                    },
                )
            }
            Action::AgentControl { operation } => self.conversations.control(workbench, operation),
            Action::ReviewCandidate { focus, model, listen, level_mode } => {
                ensure(!self.conversations.busy(), "请等待当前制作任务结束")?;
                self.conversations.candidate_owner_mut(workbench).review_candidate(workbench, focus.as_deref(), model, listen.unwrap_or(true), level_mode)
            }
            Action::CancelAgent => {
                self.conversations.active_mut().cancel();
                Ok(())
            }
            Action::RegenerateCandidate => {
                self.conversations.require_task_slot()?;
                ensure(!self.conversations.goal_busy() && workbench.candidate.is_some()
                    && workbench.candidate_thread.as_deref()==Some(self.conversations.active_id()),
                    "请在原制作对话中重新生成候选")?;
                self.conversations.active_mut().regenerate(workbench)
            }
            Action::ResumeAgent { clip, section } => {
                self.conversations.require_task_slot()?;
                ensure(!self.conversations.goal_busy(), "请先处理当前 Goal 候选")?;
                ensure(workbench.candidate_thread.as_deref().is_none_or(|id| id == self.conversations.active_id()),
                    "另一个制作对话有待审候选，请先处理该候选")?;
                self.conversations.active_mut().resume(&workbench.project, clip, section)
            }
            _ => unreachable!("工程编辑已由统一命令处理"),
        }
    }
}

fn parameter_view(workbench: &Workbench, track: u32, slot: u32) -> Result<Value> {
    let mut items = workbench.engine.plugin_parameters(track, slot)?;
    let profile = super::plugin_profile::describe(&workbench.project, track, slot, &mut items)?;
    Ok(serde_json::json!({ "track": track, "instrument": slot == 0,
        "effectId": (slot != 0).then_some(slot), "items": items, "profile": profile }))
}

fn persist_plugin(workbench: &mut Workbench, track: u32, slot: u32) -> Result<()> {
    persist_slots(workbench, &[(track, slot)], false)
}

fn persist_slots(workbench: &mut Workbench, slots: &[(u32, u32)], rescue: bool) -> Result<()> {
    if slots.is_empty() { return Ok(()); }
    ensure(workbench.audition.as_ref().is_none_or(|a| !a.candidate), "请先停止候选试听，再保存插件状态")?;
    ensure(workbench.recording.is_none(), "请先停止录音")?;
    ensure(!workbench.stretch_processing(), "请等待音频拉伸完成")?;
    ensure(workbench.playback_revision == Some(workbench.project.revision),
        "播放修订与工程不一致，请先重新同步，再保存插件状态")?;
    workbench.restore_preview_plugin_parameters();
    // 先读完各槽再同步播放图。仅在连接中断时抢救可读取的部分，保留失败原因。
    let mut pending = workbench.project.clone();
    let mut result = Ok(());
    for &(track, slot) in slots {
        if pending.plugin_slot(track, slot == 0, (slot != 0).then_some(slot)).is_err() {
            continue;
        }
        if let Err(error) = capture_slot(workbench, &mut pending, track, slot) {
            if !rescue { return Err(error); }
            result = Err(error);
        }
    }
    if pending != workbench.project {
        workbench.commit(pending, History::New("调整插件参数".into()), false)?;
    }
    result
}

fn capture_slot(workbench: &Workbench, pending: &mut super::song::Song, track: u32, slot: u32) -> Result<()> {
    let state = workbench.engine.plugin_state(track, slot)?;
    // 离线实例加载状态后还会应用显式参数。同步那些没有交给自动化控制的旧值。
    let (values, lanes) = if track == 0 {
        (&mut pending.master_parameters, &pending.master_automation)
    } else {
        let t = pending.track_mut(track)?;
        (&mut t.plugin_parameters, &t.automation)
    };
    let mut explicit = values.iter_mut().filter(|p|p.effect_id.unwrap_or(0)==slot
        && !lanes.iter().any(|l| l.effect_id==p.effect_id && l.parameter==p.parameter)).peekable();
    if explicit.peek().is_some() {
        let live = workbench.engine.plugin_parameters(track,slot)?;
        let mut updates = Vec::new();
        for value in explicit {
            if let Some(p) = live.iter().find(|p| p.index == value.parameter && p.writable) {
                ensure(p.value.is_finite() && (0.0..=1.).contains(&p.value), "插件返回了无效的参数值")?;
                updates.push((value, (p.value * super::song::PARAMETER_SCALE as f32).round() as u32));
            }
        }
        for (value, current) in updates { value.value = current; }
    }
    pending.apply(Change::PluginState { track, slot, state })?;
    Ok(())
}

#[cfg(all(test, windows))]
mod reliability {
    use super::*;

    #[test]
    #[ignore = "需要同版本引擎"]
    fn bs_01_closed_plugin_must_persist_before_exit() -> Result<()> {
        let dir = tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
        let mut session = StudioSession::open(dir.path().join("窗口.bar"))?;
        let track = session.dispatch(Action::AddTrack)?.unwrap();
        // 工程仍有该槽，但宿主已经无法读出原生窗口的状态。
        let slot = session.workbench.project.apply(Change::AddEffect {
            track,
            source: EffectSource::Vst3 {
                path: dir.path().join("离线.vst3").to_string_lossy().into_owned(),
                class_uid: None,
            },
        })?.unwrap();
        session.plugin_windows.push((track, slot));
        session.poll();
        assert!(session.workbench.sync_error.is_some());
        assert!(session.request_close(|| Some(true)).is_err());
        assert!(session.prepare_project_switch(Some(true)).is_err());
        session.dispatch(Action::RemoveEffect { track, effect_id: slot })?;
        assert!(session.request_close(|| Some(true))?);
        Ok(())
    }
}
