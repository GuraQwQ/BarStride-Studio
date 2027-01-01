import type { DeviceConfig, DeviceReport } from './AudioDevices.svelte';
import { invoke } from '@tauri-apps/api/core';
import type { AgentControl, AgentGoal, AgentMode, AgentPlan, AgentSettingsState, AgentTrace, AgentUsage, PerceptionState } from './agent/controls';

export const TICKS_PER_BEAT = 960;
export const TICKS_PER_BAR = 4 * TICKS_PER_BEAT;

export interface Note {
  id: number;
  pitch: number;
  start: number;
  length: number;
  velocity: number;
}

export type MidiController = `cc${number}` | 'pitch_bend' | 'program';
export type MidiControlPoint = { tick: number; value: number };
export type MidiControlEvent = MidiControlPoint & { controller: MidiController };
export type LibraryImport = { path:string; library:{bank:string;media_id:string} };

export type AudioTuning = {
  cents: number; formant_cents: number; preserve_formants: boolean; reverse: boolean;
  curve: [number, number][];
};

type PhraseNote = {label:string;phoneme?:string;vowel_frame?:number;consonant_ms?:number;slide_cents?:number;slide_ms?:number;vibrato_cents?:number;vibrato_hz?:number;protect_breath?:boolean;melisma?:[number,number][];note_count?:number;pitch?:number;start:number;length:number;from_frame?:number};
type SlicePlacement = {
  kind:'place';clip:number;start:number;from_frame:number;to_frame:number;
  slices?:number;cuts?:number[];warp?:[number,number][];fade_in_ms:number;fade_out_ms:number;
  steps?:{slice:number;at:number;length:number;reverse:boolean}[];
  label?:string;length?:number;semitones?:number;tuning?:Partial<AudioTuning>;sha256?:string;
};
export type VoiceGuide = {
  phrase?: {
    syllables: {label:string;vowel_frame:number;consonant_ms:number;protected_ms:number;voiced_start:number|null;voiced_end:number|null;from_frame:number;to_frame:number;root:number|null;review_boundary:boolean;issue:string|null}[];
    operations:SlicePlacement[]|null;
  };
  from: number; to: number; sample_rate: number; points: [number, number | null, number][];
  root: number | null; confidence: number; normalization_db: number | null;
  zero_range: [number, number]; peaks: [number,number][];
};

export type RangeEdit = {tracks:number[]; start:number; end:number; mode:'split'|'erase'|'insert'|'ripple_delete'|'duplicate'};
export interface StepCell { at:number; velocity:number; probability:number; repeat:number; shift:number; gate:number }
export type SampleSlice = {key:number;count:number;transient?:boolean;boundaries?:number[];keys?:number[]};
export type MidiStage = { bypass: boolean } & (
  | {kind:'chord';intervals:number[]}
  | {kind:'arpeggio';step:number;gate:number;order:'up'|'down'|'up_down'}
  | {kind:'groove';step:number;offsets:number[];strength:number}
  | {kind:'transpose';semitones:number}
);
export interface StepGrid { step:number; swing:number; seed:number; rows:{ pitch:number; cycle:number; cells:StepCell[] }[] }
export interface Clip {
  stepGrid?:StepGrid|null;
  midiChain?:MidiStage[];
  patternKey?: string;
  id: number;
  start: number;
  length: number;
  notes: Note[];
  midiControls?: MidiControlEvent[];
  expression?: Record<number,{lift:number;points:{tick:number;bend_cents:number;pressure:number;slide:number}[]}>;
  sharedPattern: boolean;
  agentLocked: boolean;
  audio?: { label?: string; tuning: AudioTuning; processed: boolean; sourceOffset: number; sourceLength: number; warpPhase:number; warp: [number,number][]; file: string; sampleRate: number; offset: number; frames: number; startShiftTicks: number; clockStart: string; clockEnd: string; clockHz: string; fadeInMs: number; fadeOutMs: number; gainDb: number; loopEnd: number | null; loopTicks: number; stretchBeats?: number | null; semitones?: number; sourceBpm?: number | null };
}

export type RepairSpec = { mode: 'declick'|'dehum50'|'dehum60'|'denoise'|'declip'|'spectral'; start_frame: number; end_frame: number; low_hz: number; high_hz: number; strength: number };
export type RepairQuery = { clip: number; revision: number; start_frame: number; end_frame: number; spec?: RepairSpec; expected_source?: string };
export type RepairView = { source: string; columns: number; rows: number; levels: number[]; maxHz: number; frames: number; wav: string; changed: number };
export interface AudioWaveform {
  spanOffset?: number;
  framesPerPeak: number;
  peaks: number[];
}

export interface Mix {
  db: number;
  muted: boolean;
  solo: boolean;
  pan: number;
}

export const builtinEffects = {
  low_pass: '内置低通', high_pass: '内置高通', compressor: '内置压缩器', equaliser: '内置四段均衡器',
  reverb: '内置混响', delay: '内置延迟', chorus: '内置合唱', limiter: '内置限制器', saturation: '内置饱和', dynamic_eq: '动态均衡',
  multiband_compressor: '多段压缩', de_esser: '去齿音', transient_shaper: '瞬态塑形', convolution: '卷积混响',
  stereo_imager: '立体声与 M/S', phase_align: '相位对齐', mastering: '母带处理',
} as const;
export type BuiltinEffect = keyof typeof builtinEffects;
export type ReturnChain = {name:string;effects:BuiltinEffect[];db:number;tap:SendTap};
export type EffectSource = { type: 'builtin'; effect: BuiltinEffect } | { type: 'vst3'; path: string; class_uid?: string };
type Sidechain = { source: number; port: number };
export type SendTap = 'pre_fx' | 'pre_fader' | 'post_fader';
export type TrackEffect = EffectSource & { id: number; sidechain?: Sidechain | null };

type BuiltinInstrument = 'synth' | 'drum_kit' | 'piano' | 'electric_bass' | 'acoustic_drums' | 'classical_guitar' | 'solo_violin' | 'custom_drums'
    | 'grand' | 'fm_keys' | 'ensemble' | 'spiccato' | 'celli' | 'harp' | 'flute' | 'horn' | 'marimba' | 'circuit_kit' | 'drive_kit' | 'pulse_kit'
    | 'clean_guitar' | 'drive_guitar' | 'lately_bass' | 'wurlitzer' | 'found_kit' | 'shaker_kit';
type BuiltinPreset = 'bright_lead' | 'electric_keys' | 'sub_bass' | 'warm_pad' | 'soft_pluck' | 'organ'
  | 'stacked_saw' | 'pulse_arp' | 'reese_bass' | 'deep_sub' | 'garage_pluck' | 'glass_bell'
  | 'grain_veil' | 'air_pad' | 'filter_rise' | 'chord_stab' | 'liquid_keys' | 'down_sweep';
export interface InstrumentMacro {
  id: string;
  label: string;
  min: number;
  max: number;
  default: number;
}

export interface InstrumentProfile {
  id: string;
  name: string;
  builtinInstrument: BuiltinInstrument;
  preset: BuiltinPreset | null;
  sourceBank: string;
  timbreTags: string[];
  category: string;
  source: 'builtin' | 'sfz';
  macros: InstrumentMacro[];
  supportsCc: MidiController[];
  playableRange?: [number, number];
  comfortRange?: [number, number];
  drumMap?: [number, string][];
}

// 接近底色的自定义颜色只在当前主题借用轨道色，取色器仍保留原值。
export function trackAccent(color: number) {
  if (!color) return undefined;
  const hex = '#' + color.toString(16).padStart(6, '0');
  const rgb = [color >> 16, (color >> 8) & 255, color & 255];
  if (Math.max(...rgb) < 64) return `light-dark(${hex}, var(--track-palette))`;
  if (Math.min(...rgb) > 200) return `light-dark(var(--track-palette), ${hex})`;
  return hex;
}

export interface Track {
  midiChannel: number|null;
  articulations: Record<string,[number,number,number]>;
  userSfz?: string | null;
  kind: 'midi' | 'audio' | 'bus';
  frozen: boolean;
  outputBus: number | null;
  sends: { bus: number; db: number; tap: SendTap }[];
  routed: boolean;
  id: number;
  name: string;
  color: number;
  role: string | null;
  mix: Mix;
  peak: number;
  detachedAutomation: { target: ParamTarget; points: AutomationPoint[] }[];
  mixAutomation: { target: MixAutomationTarget; points: AutomationPoint[] }[];
  automation: { instrument: boolean; parameter: number; effect_id?: number; points: AutomationPoint[] }[];
  builtinInstrument: BuiltinInstrument;
  builtinPreset?: BuiltinPreset | null;
  resourcePack?: string | null;
  instrumentProfile?: InstrumentProfile | null;
  instrumentFallback: InstrumentProfile | null;
  instrumentMacros: Record<string, number>;
  drumPads: Record<string, { file: string; name: string; frames: number; settings: SampleSettings }>;
  instrument: string | null;
  instrumentUid: string | null;
  effects: TrackEffect[];
  clips: Clip[];
}

export interface Transport {
  tick: number;
  playing: boolean;
  deviceReady: boolean;
  countingIn: boolean;
  instrumentPreviewPlaying: boolean;
  instrumentPreviewPeak: number;
  peakLeft: number;
  peakRight: number;
  masterLufs: number | null;
  peakHoldLeft: number;
  peakHoldRight: number;
  trackPeaks?: { id: number; peak: number }[];
}

export interface CandidateEdit {
  before: Note | null;
  after: Note;
  deleted?: boolean;
}

type ReviewMeter = { audio: { integrated_lufs: number | null; true_peak_dbtp: number | null; clipped_samples: number } };
type ReviewEvidence = {
  windows?: ReviewEvidence[];
  detailed_groups?: number[]; enabled_groups?: number;
  window?: { first_bar: number; last_bar: number } | null;
  judgment_status?: 'not_received' | 'insufficient_evidence' | 'indistinguishable' | 'distinguishable' | null;
  event?: { at_s: number; project_tick: number } | null;
  measurements?: { level_mode?: 'raw' | 'loudness_matched'; playback?: { evaluation_start_s: number; evaluation_end_s: number };
    loudness_match?: { status: string; target_lufs?: number; delta_lu?: number }; difference?: {status: string; reason?: string; rms_dbfs?: number; peak_dbfs?: number; audition_gain_db?: number}; original: ReviewMeter; candidate: ReviewMeter } | null;
  audio_delivered: boolean;
  listening_status?: 'judged' | 'unconfirmed' | 'local_only';
  mapping?: { A: 'original' | 'candidate' } | null;
  judgment?: string | null;
  issue?: string | null;
};

export interface CandidateGroup {
  impact: {
    level: 'note' | 'clip' | 'time_range' | 'track' | 'bus' | 'master' | 'project';
    tracks: number[]; clips: number[]; downstream: number[]; range: { start: number; end: number } | null;
  };
  canRedoArrangement?: boolean;
  memorySuggestion?: boolean;
  transcription?: boolean;
  doubtfulNotes?: [number, number][] | null;
  transcriptionEvidence?: { role?:string|null;instrument?:string|null;performance?:{pedal:boolean;bend:boolean;dynamics:boolean}|null;region_frames?: [number,number] | null; low_confidence: number; start_frame: number; end_frame: number; sample_rate: number; algorithm: string } | null;
  id: number;
  section?: number;
  sectionName?: string;
  title: string;
  rationale: string;
  enabled: boolean;
  fresh: boolean;
  issue?: string;
  dependsOn: number[];
  details?: string[];
  mixBefore?: Mix;
  mixAfter?: Mix;
  clip: number;
  track: number;
  clipStart: number;
  start: number;
  end: number;
  edits: CandidateEdit[];
}

export interface Candidate {
  reviewId: string | null;
  noteReview?: { group: number; note: number; startFrame: number; endFrame: number; pitch: number | null; peaks: { hz: number; relative_db: number }[] };
  humming?: boolean;
  threadId?: string | null;
  fresh: boolean;
  start: number;
  end: number;
  groups: CandidateGroup[];
  variant: number;
  variants: { id: number; title: string }[];
  previewTracks: Track[];
  previewMaster: { masterDb: number; masterEffects: TrackEffect[]; masterMixAutomation: Track['mixAutomation'] } | null;
}

export interface Entry {
  role: 'user' | 'assistant' | 'activity' | 'result' | 'error';
  text: string;
  target?: { clip: number; track: number; start: number; length: number; section?: number; firstBar?: number; lastBar?: number; noteIds?: number[] };
  anchors?: NonNullable<Entry['target']>[];
  proposal_summary?: { title: string; rationale: string; start: number; end: number }[];
  task?: number;
}

export interface SampleSettings {
  start_frame: number; end_frame: number | null; root: number | null;
  low_key: number; high_key: number; low_velocity: number; high_velocity: number;
  round_robin?: number; random_cents?: number; random_centidb?: number; loop_crossfade_frames?: number;
  chromatic: boolean; reverse: boolean; gain_centidb: number; pan: number; tune_cents: number;
  attack_ms: number; decay_ms: number; sustain: number; release_ms: number;
  mode: 'one_shot' | 'gate' | 'loop'; polyphony: number; choke: number;
}

export interface CreativeRule {
  track: number; preserve_melody: boolean; hold_mix: boolean;
  pitch: [number, number] | null; max_velocity: number | null; style: string;
}

export interface ScriptRecord {
  change_set_id: string;
  revision: number;
  seed: number;
  program: { version: number; steps: {
    op: 'select' | 'transform' | 'delete' | 'generate' | 'phrase' | 'cc' | 'mix' | 'ramp' | 'asset';
    controller?: string; start?: number; end?: number; points?: number;
    source?: { clip: number }; track?: number; clip?: number;
  }[] };
  groups: { step: number; id: number; operations: number; impact: CandidateGroup['impact'] }[];
  cost: { edits: number; objects: number; groups: number };
  read_set: { id: string }[];
}

type TeamReview = {summary:string; revise:boolean; targets:number[]; bars?:[number,number]; improved?:boolean};
type PassPreview = {id:string;revision:number;ready:boolean;conflicts:{index:number|null;task:number|null;reason:string}[];windows:number[][];refresh:number[];requests:number;remaining_tokens:number;remaining_renders:number|null;remaining_usd:number|null;cost_unknown:number};
export interface Conversation {
  scripts?: ScriptRecord[];
  script_limits: { edits: number; batch: number; candidate:number; revision: number };
  script_replay?: {
    change_set_id: string; running: boolean; error?: string; preview_id?: string;
    completed_groups?: number; total_groups?: number;
    sample?: { kind: string; before?: Note; after?: Note; note?: Note; mix?: Mix }[];
  } | null;
  listening?: { source: 'original' | 'candidate' | 'reference' | 'a' | 'b'; rms: number; peak: number }[];
  perception: PerceptionState;
  entries: Entry[];
  running: boolean;
  pendingTask: number | null;
  activeTask: number | null;
  interrupted: boolean;
  lastClip: number | null;
  error: string | null;
  usage?: AgentUsage[];
  trace?: AgentTrace[];
  candidate_review?: { target: { revision: number; candidate_version: string }; task_id: number | null; text: string; fresh: boolean; evidence?: ReviewEvidence | null } | null;
  context?: { compactions: number; has_history: boolean; summary?: string | null; sources?: unknown };
  plan?: AgentPlan | null;
  team?: {
    billing:{reviewer:boolean;connection:string|null;model:string|null;input:number|null;output:number|null;cache_read:number|null;cache_write:number|null;attempts:number;requests:number;failed:number;missing_usage:number;tokens:number;elapsed_ms:number;interrupted:number;unknown:number;known_cost_usd:number;cost_usd:number|null}[];
    title:string|null;
    pass_usage:{id:string;kind:string;title:string|null;sources:string[];attempts:number;requests:number;tokens:number;failed:number;renders:number;cost_usd:number|null;known_cost_usd:number}[];
    merge_preview:PassPreview|null;
    rebase_preview:(PassPreview & {changed:number[];note_conflicts:{task:number;clip:number;manual_note_ids:number[];candidate_notes_removed:number;can_keep:boolean}[]})|null;
    versions:{id:string;pinned:boolean;title:string|null;changed:number[];tasks:number;summary:string;measured:boolean;audio?:{windows:[number,number][];delivered:number;reason:string|null}|null}[];
    locked_tracks:number[];
    patch?:[number,[number,number]] | null;
    attempts:{task:number;slot:number;reviewer:boolean;usage?:(number|null)[]|null;tokens:number;cost_usd:number|null;status:string}[];
    batch_size:number|null;render_budget:number|null;group_count:number;review_selection:{connection:string|null;model:string|null}|null;
    id: string; revision:number; status: 'running' | 'paused' | 'ready' | 'staged' | 'goal' | 'cancelled'; error: string | null;
    selection:{connection:string|null;model:string|null}; can_restore:boolean; cost_budget_usd:number|null;
    prompt: string; review_audio:boolean; palette?:string; distinct_instruments?:boolean; first_bar:number; last_bar:number; tokens_used:number; token_budget:number;
    cost_unknown:number; cost_usd:number|null; known_cost_usd:number; renders:number;
    parts: (import('./agent/controls').TeamPart & {group:number;motif?:{task:number;direction:string}|null;notes_per_bar?:number|null;instrument?:string|null;points:number|null;summary:string|null; notes:number|null; db:number|null; pan:number|null})[];
    review: TeamReview | null;
    auto_rework:boolean;
    rework:{status:'running'|'revised'|'kept'|'skipped'; task?:number; first_bar?:number; last_bar?:number; reason?:string; first_review?:TeamReview} | null;
    meter: {comparison?:{start_tick:number;end_tick:number;seconds:number;gain_db:number[];matched:boolean;delivered?:boolean;reason?:string};balance?:{before_lufs:number|null;after_lufs:number|null;max_true_peak_dbtp:number|null;dynamic_range_lu?:number;windows?:{first_bar:number;last_bar:number;after_lufs:number;lead_margin_db:number|null;masked_percent:number|null;onset_collisions:number}[]};audio_delivered?:boolean; delivered_windows?:string[]; audio_reason?:string; controllers?:{task:number;track:number;controller:string;instrument:string|null;declared:boolean|null}[];overlaps?:{interval?:number;together?:boolean;in_review_window?:boolean;bar:number;overlap_ticks:number;first:{track:number;pitch:number};second:{track:number;pitch:number}}[];windows:{measured_ticks?:number[];uncovered_ticks?:number[][];excerpts?:{start_tick:number;end_tick:number;seconds:number;delivered?:boolean}[];first_bar:number;last_bar:number;true_peak_dbtp:number|null;integrated_lufs:number|null}[]; first_bar:number; last_bar:number; track_gains:{track:number;before_db:number;after_db:number;delta_db:number;before_pan?:number;after_pan?:number;delta_pan?:number}[]; true_peak_dbtp:number|null; integrated_lufs:number|null} | null;
  } | null;
  goal?: AgentGoal | null;
  past_goals?: AgentGoal[];
  project_quota?: {tasks:number|null; tokens:number|null; tasks_used:number; tokens_used:number};
  question?: { id: string; question: string; options: string[]; async: boolean } | null;
  prediction?: string | null;
  settings?: AgentSettingsState;
  recovery?: { kind: 'interrupted' | 'expired'; text: string; clip: number | null; section?: number | null; anchorValid: boolean; rangeChanged: boolean } | null;
}

export type StudioTemplate = 'acoustic' | 'synth_pop' | 'lo_fi' | 'band' | 'cinematic';
export type TimingPoint = { tick: number; bpmTenths: number; timeSigNum: number; timeSigDen: number; microsPerQuarter?: number };
export type Timeline = {
  barTicks: number; timeSigNum: number; timeSigDen: number; bpmTenths: number; microsPerQuarter?: number;
  timingPoints: (TimingPoint & { startBar: number; milliseconds: number })[];
};
export const defaultTimeline: Timeline = { barTicks: TICKS_PER_BAR, timeSigNum: 4, timeSigDen: 4, bpmTenths: 1200, timingPoints: [] };

export interface ConversationSummary {
  id: string;
  title: string;
  autoTitle?: boolean;
  pinned: boolean;
  updatedAt: number;
  turnCount: number;
  running: boolean;
  questionId?: string | null;
  hasPendingCandidate: boolean;
  pendingCandidateGroups?: number;
  scopeHint?: string | null;
}

export interface Conversations {
  activeId: string;
  items: ConversationSummary[];
}

type PluginBus = { port: number; name: string; channels: number; enabled: boolean };
export type PluginInfo = {
  isolation?:{status:string;wet_frames:number;dry_frames:number;worker_ready:number};
  track: number; slot: number; class_uid: string | null; pendingMigration: boolean; missing: boolean; name?: string; unavailableParameters: number[];
  inputs: PluginBus[]; outputs: PluginBus[]; latencySamples: number; tailSeconds: number;
};

export type AssetRef = {
  id: string; path: string; kind: 'audio' | 'recording' | 'freeze' | 'drum_pad' | 'sfz';
  status: 'ready' | 'missing' | 'mismatch' | 'unreadable';
  sha256: string | null; bytes: number | null; sample_rate: number | null; source_frames: number | null;
  channels: number | null; entry: string | null; track_ids: number[]; clip_ids: number[];
};

export type NoteCorrection = { index?: number; delete?: boolean; pitch?: number; start_s?: number; end_s?: number; velocity?: number };
export type RenderSpec = {
  stem_tracks?:number[];
  format?: 'wav' | 'flac';
  sample_rate?: number; bits?: number; dither?: boolean; start_tick?: number; end_tick?: number;
  tail_ms?: number | 'auto'; include_master?: boolean;
  stems?: ('dry' | 'isolated' | 'pre_fader' | 'post_fader' | 'bus')[];
};

type PatternData = Pick<Clip, 'notes' | 'midiControls' | 'expression' | 'stepGrid'> & {packed?:number[]};
export type TrackInput = {track:number; channel:number; stereo:boolean; armed:boolean; monitor:'off'|'auto'|'in'; cue_output?:number|null; cue_db?:number; cue_pan?:number;cues?:{output:number;db:number;pan:number}[];playback?:{track:number;output:number;db:number;pan:number}[]};
export type TakeSegment = {clip:number; start:number; end:number};
export type Layout = {
  tags?:Record<string,string[]>;
  templates?:Record<string,{kind:Track['kind']}>;
  folders:{id:number; name:string; tracks:number[]; collapsed:boolean}[];
  markers:{id:number; name:string; start:number; end:number|null}[];
  takes:{batch:string; source:number; pass:number; clip:number}[];
  comps:{track:number; group:number; segments:TakeSegment[]; stamp:string}[];
};
export interface Snapshot {
  automationWrite: {track:number; target:ParamTarget; mode:'touch'|'latch'; failed:boolean; targets:{track:number;target:ParamTarget;mode:'touch'|'latch'}[]} | null;
  interruptedLoad:boolean;
  trackInputs:TrackInput[];
  bankActive:boolean;
  punchEnd:number|null;
  safePlugins: boolean;
  isolatedSlots: {track:number;slot:number}[];
  skippedPlugins: {track:number; slot:number; path:string}[];
  agentPreview?: { token: string; track: number; group: number; title: string; clip: Clip | null; edits: CandidateEdit[] };
  patternTable?: { token: number; base: number; items: Record<string, PatternData | null> };
  recoverableCandidate?: {version: string; revision: number; groups: number; variants: number} | null;
  groupLimits: { batch: number; candidate: number };
  assets: AssetRef[];
  audioDevices: DeviceReport | null;
  instrumentProfiles?: InstrumentProfile[];
  history: { revision: number; saved_revision: number;
    undo: { revision: number; label: string }[]; redo: { revision: number; label: string }[] };
  recording: number | null;
  recordingPending: boolean;
  recordingKind: 'audio' | 'midi' | 'humming' | null;
  hummingProcessing: boolean;
  stretchProcessing?: boolean;
  stemSeparationAvailable?: boolean;
  separation?: { state: 'running'; clip: number; frames: number; completed: number }
    | { state: 'ready'; clip: number; revision: number; bus: number; tracks: {stem: string; track: number; clip: number}[] }
    | { state: 'cancelled'; clip: number } | { state: 'failed'; clip: number; error: string } | null;
  longAnalysis: {piano:boolean;segments?: {segment:number;region_frames:[number,number];start_s:number;end_s:number;index_range:[number,number];roles:Record<string,number>;risks:number;key:string|null;tempo:{bpm:number|null};repeat_of:number|null}[];state:string;clip:number;done?:number;blocks?:number;total?:number;computed?:number;reused?:number;error?:string;source_id?:string;risk_count?:number;risk_offset?:number;previous_offset?:number|null;next_offset?:number|null;risks?:{index:number;pitch:number;drums:boolean;start_s:number;end_s:number;voice:number|null;confidence:number;confidence_kind:"decoded_event"|null;velocity:number;release_s:number|null;alternatives:number[];reason:"voice"|"drum_overlap"|"confidence"|"octave"|"release"}[]}|null;
  portablePlugins:boolean;
  preflight: {review_id?:string;revision:number; ready:boolean; frozen_tracks:number[];rebuild_frozen:boolean;stem_count:number;
    issues:{name:string; track?:number;slot?:number;history:boolean;blocking:boolean;unfreeze?:boolean;action:string;pack?:string}[];
    runtime_slots:{track:number;slot:number}[]} | null;
  packageCheck:{instruments?:{id:string;version:string|null;status:string;substitutes?:string[]}[]|null;rights_check_required?:boolean;requires_plugin_authorization?:boolean;factory_profiles_match?:boolean|null;preview?:boolean;planned?:string[];preview_review_id?:string|null;warnings?:string[];reopen?:{tracks:number;threads:number;undo:number;redo:number}|null;matched_by_content?:{id:string;file:string}[];directory?:string;kind?:string;complete:boolean;checked?:number;issues?:{path:string;status:string}[];restored?:string[];unresolved?:{id:string;asset:string;alternatives?:{folder:string;entries:string[]}[]|null;reason:string}[];plugins?:{name:string;track:number;slot:number;catalog_match?:boolean;catalog_version?:string|null}[];resource_packs?:string[]}|null;
  loopback:{tick:number;spread_frames:number|null;inputs:{track:number;clip:number;channel:number;delta_frames:number|null}[]}|null;
  probe:{state:string;probe_id?:string;isolations?:{instrument:boolean;sample_rate:number;slot_latency:number;note_to_wet_frames?:number;automation_lanes?:number;automation_writes?:number;input_channels?:number;output_channels?:number;track:number;slot:number;status:string;parameter_sequence?:number;parameter_ack?:number;parameter_rejected?:number;parameter_error?:string;load_error?:string|null;invalid_frames?:number;dry_ratio?:number|null;fade_frames?:number;raw_return_step_ppm?:number;return_step_ppm?:number;wet_frames?:number;wet_returns?:number;longest_dry?:number;first_input?:number;first_output?:number;first_wet?:number;restarts?:number;restart_ack?:number;processed:number;dry_frames:number;midi_lost?:number;total_latency:number}[];bridge?:boolean;restarts?:number;isolated_slot?:[number,number]|null;prior_dry_frames?:number;last_failure?:{status:string};isolation?:{instrument:boolean;status:string;sample_rate:number;slot_latency:number;note_to_wet_frames?:number;restart_ack?:number;max_process_us:number;pacing_misses:number;max_lag_us:number;processed:number;dry_frames:number;total_latency:number;queue_full:number;latency_changes:number}|null;audible?:boolean;seek_sequence?:number;seek_ack?:number;revision?:number;max_callback_us?:number;overruns?:number;changes?:unknown[];silent?:boolean;fallback?:unknown[];error?:string}|null;
  collection: { plugins?:{name:string;track:number;slot:number}[];resource_packs?:string[];complete: boolean; skipped: { path: string; status: 'missing' | 'mismatch' | 'unreadable' }[]; copied: number; session_included: boolean } | null;
  differenceJob: { mode: 'raw' | 'enhanced'; levels: { peak_dbfs: number; rms_dbfs: number; audition_gain_db: number } | null; running: boolean; autoplay: boolean; cached: boolean; renders: number; hits: number; error: string | null };
  stretchError?: string | null;
  hummingError: string | null;
  metronome: { enabled: boolean; countIn: boolean };
  midiInputs: { id: string; name: string }[];
  project: { layout:Layout; faderLinks:number[][]; name: string; path: string; revision: number; tracks: Track[]; end: number; timelineEnd: number; autosave: boolean; keySignature: string; sections: Section[]; memory: string[]; memoryEnabled: boolean; memorySources: (string | null)[]; creativeRules: CreativeRule[]; masterDb: number; masterEffects: TrackEffect[]; masterAutomation: Track['automation']; masterMixAutomation: Track['mixAutomation']; masterDetachedAutomation: Track['detachedAutomation']; automationClips: AutomationClip[]; dirty?: boolean } & Timeline;
  transport: Transport;
  saving:boolean;
  autosaving:boolean;
  saveError:string|null;
  syncError: string | null;
  playbackRevision: number | null;
  canUndo: boolean;
  canRedo: boolean;
  undoLabel?: string | null;
  redoLabel?: string | null;
  candidate: Candidate | null;
  audition: { candidate: boolean; difference?: boolean; differenceMode?: 'raw' | 'enhanced'; reference?: boolean; start: number; end: number } | null;
  auditionConfig?: { start: number; end: number; solo: boolean; exportSolo:boolean } | null;
  conversation: Conversation;
  conversations?: Conversations;
  loop: { enabled: boolean; start: number; end: number } | null;
  renderQueueRecovery?: {id:string;revision:number;candidate_version:string|null;transcription_solo:boolean;receipts:string[];entries:{path:string;stems:boolean;spec:RenderSpec}[];error?:string}|null;
  exportJob: { queue?:{total:number;completed:string[];paused:boolean;failed?:string|null};preview_review_id?:string; rendered_files:number; reused_files:number; input_files:number; bounce_track?: number; bounce_clip?: number; manifest?: string | null; warnings?: string[]; running: boolean; progress: number; error: string | null; path: string } | null;
  plugins: { path: string; name: string; instrument: boolean; class_uid: string; vendor: string; version: string }[];
  pluginInfo: PluginInfo[];
  scanFailures: string[];
  pluginParameters: { track: number; instrument: boolean; effectId: number | null;
    profile: { profile_id: string; builtin?: BuiltinEffect | null; source: 'builtin' | 'user' | 'host' | 'unavailable'; warning: string | null; version: string | null };
    items: {
    role?: string; curve?: 'linear' | 'log' | 'gain_db' | 'reciprocal'; choices?: string[];
    index: number; name: string; value: number; writable: boolean; display?: string; parameter_id?: string; unit?: string;
    start_display: string; end_display: string; automatable: boolean; default_value?: number; steps?: number; physical_min?: number; physical_max?: number;
  }[] } | null;
}

export type PluginParameter = NonNullable<Snapshot['pluginParameters']>['items'][number];

export function pluginPhysical(item: PluginParameter, ratio: number) {
  const { curve, physical_min: lo, physical_max: hi } = item;
  if (lo == null || hi == null || !curve) return null;
  return curve === 'log' ? lo * (hi / lo) ** ratio
    : curve === 'gain_db' ? 20 * Math.log10(0.01 + 0.99 * ratio)
    : curve === 'reciprocal' ? Math.min(hi, 1 / (0.95 * ratio))
    : lo + ratio * (hi - lo);
}

export function pluginValue(item: PluginParameter, ratio: number) {
  const { choices, unit } = item;
  if (choices && choices.length > 1) return choices[Math.round(ratio * (choices.length - 1))];
  const value = pluginPhysical(item, ratio);
  if (value == null) return `${Math.round(ratio * 1000) / 10}%`;
  return `${Math.round(value * 100) / 100} ${unit ?? ''}`.trim();
}

export function auditionSource(audition: Snapshot['audition']) {
  if (!audition) return null;
  if (audition.difference) return 'difference';
  if (audition.reference) return 'reference';
  return audition.candidate ? 'candidate' : 'original';
}

export const auditionNames = { original: '原版', candidate: '候选', difference: '差分', reference: '原录音' };

export interface Section { id: number; name: string; startBar: number; bars: number; chords?: string | null }
export type AccompanimentPart = 'chords' | 'bass' | 'drums';
export interface SectionHarmony {
  section: number;
  revision: number;
  chords: string | null;
  bars: { bar: number; pitchClasses: string[]; matches: string[]; suggestion: string | null }[];
}
export function effectBypass(lanes:Track['mixAutomation'], id:number, tick:number) {
  const points = lanes.find(l=>l.target.kind==='bypass' && l.target.effect_id===id)?.points ?? [];
  const automated = points.length>1 || !!points[0]?.tick;
  const current = lastAt(points,tick,p=>p.tick) ?? points[0];
  return {automated, bypassed:(current?.value ?? 0)>=500_000};
}

export function switchEffect(track:number, id:number, bypassed:boolean):StudioAction {
  return {kind:'set_mix_automation',track,target:{kind:'bypass',effect_id:id},
    points:bypassed ? [] : [{tick:0,value:1_000_000,curve:'step'}]};
}

export interface AutomationPoint { tick: number; value: number; curve?: 'linear' | 'step' | 'bezier'; bend?: number }
export type MixAutomationTarget = { kind: 'volume' } | { kind: 'pan' } | { kind: 'mute' } | { kind: 'send'; bus: number }
  | { kind: 'bypass'; effect_id: number } | { kind: 'macro'; id: string };
export type ParamTarget = MixAutomationTarget | { kind: 'plugin'; effect_id?: number; parameter: number };
export interface ParamRef { track: number; target: ParamTarget }
interface AutomationMapping { reference: ParamRef; start: number; low: number; high: number }
export interface AutomationClip { id: number; name: string; points: AutomationPoint[]; links: AutomationMapping[] }
export type AutomationClipEdit =
  | { op: 'save'; name: string; points: AutomationPoint[] }
  | ({ op: 'place'; id: number; linked: boolean } & AutomationMapping)
  | { op: 'update'; id: number; points: AutomationPoint[] }
  | { op: 'unlink'; id: number; reference: ParamRef; start: number }
  | { op: 'remove'; id: number };

export type CopiedNote = Note & {expression?:NonNullable<Clip['expression']>[number]};
export type NoteOperation =
  | { kind: 'insert'; note: Note; expression?:CopiedNote['expression'] }
  | { kind: 'delete'; note: Note }
  | { kind: 'edit'; before: Note; after: Note };

export type StudioAction =
  | { kind: 'propose_batch'; keep_first?:boolean; expected_revision: number; expected_candidate: string | null; groups: ({tool:'propose_range_edit';args:{title:string;edit:RangeEdit}} | {tool:'propose_track_and_clip';args:{operation:'duplicate_clip';title:string;clip:number}} | {tool:'propose_step_grid';args:{title:string;clip:number|{$ref:string};grid:StepGrid}} | {tool:'propose_midi_transform';args:{title:string;clip:number;kind:string;amount:number;ids:number[];groove?:number[]}} | { tool: 'propose_track_instrument'; args: { track: number; instrument: string } } |
    {tool:'propose_reconstruction';args:{clip:number;expected_source:string;region_frames:[number,number];parts:{role:string;performance?:{dynamics:boolean;pedal?:boolean}}[]}} |
    {tool:'propose_audio_transcription';args:{clip:number;region_frames:[number,number];expected_source:string;min_confidence:number;corrections:NoteCorrection[]} &
      ({backend:'dsp_long';role?:'drums'} | {backend:'piano_long';performance:{pedal:true};align_to_beats:false})})[] }
  | {kind:'preflight_export';spec:RenderSpec;stems:boolean}
  | {kind:'start_candidate_preview';path:string;stems?:boolean;revision:number;review_id:string;spec:RenderSpec}
  | {kind:'verify_package';directory:string}
  | {kind:'restore_folder';directory:string;preview?:boolean}
  | {kind:'deliver_goal';revision:number;review_id:string;directory:string;spec:RenderSpec}
  | {kind:'seek_probe';tick:number}
  | {kind:'restart_probe_slot';probe_id:string;generation:number;authorize:{track:number;slot:number;path:string;revision:number}}
  | {kind:'adjust_probe_slot';probe_id:string;authorize:{track:number;slot:number;path:string;revision:number};generation:number;parameter:number;value:number}
  | {kind:'probe_playback';start:number;additional?:{track:number;slot:number;path:string;revision:number}[];isolate?:boolean;audible?:boolean;bridge?:boolean;bypass?:{track:number;slot:number;path:string;revision:number};authorize?:{track:number;slot:number;path:string;revision:number}}
  | {kind:'measure_loopback';clips:number[];tick:number;threshold?:number}
  | {kind:'cancel_probe'|'retry_capture'|'cancel_long'}
  | {kind:'analyze_long';clip:number;redo?:[number,number];piano?:boolean}
  | {kind:'page_long_risks';clip:number;source_id:string;offset:number}
  | {kind:'switch_take';group:number;output:number;stamp:string;index:number;clip:number;fork?:boolean;start?:number;end?:number}
  | { kind: 'add_bus' }
  | { kind:'link_faders'; tracks:number[]; enabled:boolean }
  | { kind:'mixer_edit'; edit:{kind:'rack';tracks:number[];serial:BuiltinEffect[];parallel:ReturnChain[]} | {kind:'parallel'; tracks:number[]; effects:BuiltinEffect[]; name:string; db:number; tap:SendTap} | {kind:'trim'; tracks:number[]; db:number} | {kind:'map_cc'; clip:number; cc:number; track:number; target:MixAutomationTarget; min:number; max:number} }
  | { kind: 'add_audio_track' | 'stop_recording' }
  | { kind:'set_track_inputs'; inputs:TrackInput[] }
  | { kind:'record_armed'; start:number; end?:number; looping?:boolean }
  | { kind:'comp_takes'; segments:TakeSegment[]; track?:number; linked?:boolean;stamp?:string }
  | { kind:'preview_take'; clip:number; start:number; end:number; source_id?:string }
  | { kind:'retry_plugin_startup' }
  | { kind:'calibrate_input'; config:DeviceConfig; residual_frames:number }
  | { kind:'write_automation'; track:number; target:ParamTarget; mode:'touch'|'latch'; value:number; release:boolean }
  | { kind:'finish_automation'; cancel:boolean; track?:number; target?:ParamTarget }
  | { kind:'arrange'; edit:
      | ({op:'range'} & RangeEdit)
      | {op:'folder'; tracks:number[]; name:string} | {op:'fold'; id:number; collapsed:boolean}
      | {op:'reorder'; tracks:number[]; before:number|null} | {op:'rename'; tracks:number[]; prefix:string}
      | {op:'tag_media'; clip:number; tags:string[]} | {op:'place_media';clip:number;track:number;start:number}
      | {op:'save_template';track:number;name:string} | {op:'load_template'|'delete_template';name:string;template?:unknown} | {op:'import_articulations';track:number;entries:Record<string,number[]>}
      | {op:'bend_range';clip:number;tick:number;semitones:number;cents:number}
      | {op:'midi_channel'; track:number; channel:number|null} | {op:'articulation';clip:number;tick:number;name:string;bank:[number,number,number]}
      | {op:'finish_expression'; clip:number; tick:number}
      | {op:'loop_selection';clips:number[];end:number}
      | {op:'warp_selection';clips:number[];crossfade_with?:number[];markers:[number,number][]}
      | {op:'crossfade_selection'; clips:number[]}
      | {op:'map_articulation'; clips:number[]; at:number; name:string}
      | {op:'map_samples';track:number}
      | {op:'remix';plan:{lanes:{title:string;new_track:string;operations:SlicePlacement[]}[]}}
      | {op:'region_gain'; clip:number; linked_clips?:number[]; start:number; end:number; gain_db:number}
      | {op:'bars'; action:'insert'|'delete'|'move'|'copy'|'replace'; first_bar:number;last_bar:number;before_bar?:number}
      | {op:'shift'; clips:number[]; ticks:number} | {op:'marker'; name:string; start:number; end:number|null}
      | {op:'remove_marker'; id:number} }
  | { kind:'remap_cc'; clip:number; from:MidiController; to:MidiController }
  | { kind:'perform_notes'; clip:number; ids:number[]; style:{kind:'legato'|'staccato'}|{kind:'swing';ticks:number}|{kind:'keyswitch';pitch:number} }
  | { kind: 'start_recording'; track: number; start: number; midiDevice?: string; mpe?:boolean }
  | { kind: 'set_metronome'; enabled: boolean; countIn?: boolean }
  | { kind: 'import_midi'; path: string; start: number }
  | { kind: 'slice_samples'; track: number; slices: SampleSlice[]; midi_start?: number }
  | { kind: 'set_midi_chain'; clip: number; revision: number; chain: MidiStage[] }
  | { kind: 'repair_audio'; clip: number; revision: number; expected_source: string; spec: RepairSpec }
  | { kind: 'separate_audio'; clip: number }
  | { kind: 'cancel_separation' }
  | { kind: 'import_audio'; path: string; track?: number; start: number; library?: LibraryImport['library'] }
  | { kind: 'set_drum_pad'; track: number; key: number; path: string | null; replace_source?: boolean }
  | { kind: 'slice_sample'; track: number; key: number; count: number; transient: boolean; boundaries?: number[]; midi_start?: number }
  | { kind: 'preview_slice'; track: number; key: number; from: number; to: number }
  | { kind: 'configure_sample'; track: number; key: number; settings: SampleSettings }
  | { kind: 'drop_drum_pad'; track: number; key: number; file: File }
  | {kind:'pause_render_queue'}
  | {kind:'resume_render_queue';id:string;review_id?:string}
  | {kind:'discard_render_queue';id:string}
  | {kind:'start_render_queue';revision:number;review_id?:string;entries:{path:string;spec:RenderSpec;stems:boolean}[]}
  | { kind: 'start_stems'; directory: string; spec?: RenderSpec }
  | { kind: 'relink_asset'; asset_id: string; path: string }
  | { kind: 'refresh_assets' | 'retry_projection' | 'cancel_humming' | 'cancel_stretch' | 'cancel_recording' }
  | { kind: 'audio_devices'; probe?: DeviceConfig }
  | { kind: 'configure_audio'; config: DeviceConfig }
  | { kind: 'clone_track'; track: number }
  | { kind:'add_instrument_track'; profile:string }
  | { kind:'propose_orchestration'; style:string; directions:{title:string;parts:{track:number;role:string;instrument:string}[]}[] }
  | { kind:'set_note_expressions'; clip:number; edits:{note:number;expression:NonNullable<Clip['expression']>[number]|null}[] }
  | { kind:'set_note_expression'; clip:number; note:number; expression:NonNullable<Clip['expression']>[number] | null }
  | { kind: 'apply_template'; template: StudioTemplate }
  | { kind: 'set_audio_warp'; clip: number; markers: [number,number][] }
  | { kind:'skip_isolated_plugin';track:number;slot:number }
  | { kind: 'restore_plugin'; track:number; slot:number; isolate?:boolean }
  | { kind: 'bounce_track'; track: number; spec: RenderSpec }
  | { kind: 'set_audio_stretch'; clip: number; beats?: number; semitones: number; tuning?: AudioTuning }
  | { kind: 'clean_stretch_cache' | 'clean_project_assets' }
  | { kind: 'set_group_limits'; limits: Snapshot['groupLimits'] }
  | { kind: 'set_memory_enabled'; enabled: boolean }
  | { kind: 'set_project_memory'; revision: number; memory: string[] }
  | { kind: 'collect_project'; directory: string; include_session?: boolean }
  | { kind: 'import_user_sfz'; track: number; path: string }
  | { kind: 'start_humming'; start: number; track?: number }
  | { kind: 'transcribe_humming'; clip: number }
  | { kind: 'audition_humming'; group?: number }
  | { kind: 'inspect_transcription_note'; group: number; note: number; listen: boolean }
  | { kind: 'revert_candidate_region'; clip:number;start:number;end:number }
  | { kind: 'revert_transcription_region'; group:number;start:number;end:number }
  | { kind: 'edit_humming_candidate'; group: number; operations: NoteOperation[] }
  | { kind: 'import_wav'; track: number; start: number; path: string }
  | { kind: 'trim_audio_clip'; clip: number; start: number; end: number }
  | { kind: 'set_audio_clip_gain'; clip: number; gain_db: number }
  | { kind: 'set_audio_clip_loop'; clip: number; end: number }
  | { kind: 'split_audio_clip'; clip: number; at: number }
  | { kind: 'set_audio_clip_fades'; clip: number; fade_in_ms: number; fade_out_ms: number }
  | { kind: 'crossfade_audio_clips'; left: number; right: number }
  | { kind: 'set_track_frozen'; track: number; frozen: boolean }
  | { kind: 'restore_revision'; revision: number }
  | { kind: 'set_track_output'; track: number; bus: number | null }
  | { kind: 'set_track_send'; track: number; bus: number; db: number | null; tap?: SendTap }
  | { kind: 'set_sidechain'; track: number; effectId: number; sidechain: Sidechain | null }
  | { kind: 'add_track' | 'undo' | 'redo' | 'save' | 'start_save' | 'cancel_save' | 'stop' | 'rewind' | 'accept' | 'discard' | 'cancel_agent' | 'reopen_device' | 'cancel_export' | 'restore_candidate' | 'regenerate_candidate' }
  | { kind: 'play'; resume?: boolean }
  | { kind: 'create_first_clip'; track?: number }
  | { kind: 'add_clip'; track: number; start: number; length: number }
  | { kind: 'move_clip'; clip: number; start: number }
  | { kind: 'move_clip_to_track'; clip: number; track: number; start: number }
  | { kind: 'resize_clip'; clip: number; length: number }
  | { kind: 'delete_clip'; clip: number }
  | { kind: 'set_clip_agent_lock'; clip: number; locked: boolean }
  | { kind: 'duplicate_clip'; clip: number; track?: number; start?: number; shared?: boolean }
  | { kind: 'set_track'; track: number; name: string; color: number; role?: string | null }
  | { kind: 'delete_track'; track: number }
  | { kind: 'set_timing'; bpmTenths: number; timeSigNum: number; timeSigDen: number }
  | { kind: 'set_timing_points'; points: TimingPoint[] }
  | { kind: 'set_creative_rules'; rules: CreativeRule[] }
  | { kind: 'set_context'; keySignature: string; sections: Section[]; memory: string[] }
  | { kind: 'set_section_chords'; section: number; chords: string | null }
  | { kind: 'set_master'; db: number }
  | { kind: 'set_autosave'; enabled: boolean }
  | { kind: 'set_loop'; enabled: boolean; start: number; end: number }
  | { kind: 'seek'; tick: number }
  | { kind: 'resume_agent'; clip?: number; section?: number }
  | { kind: 'preview_note'; track: number; pitch: number; velocity: number }
  | { kind: 'all_notes_off'; track?: number }
  | { kind: 'insert_note' | 'delete_note'; clip: number; note: Note }
  | { kind: 'edit_note'; clip: number; before: Note; after: Note }
  | { kind: 'edit_candidate_notes'; clip: number; group: number; preview?: string; operations: NoteOperation[] }
  | { kind: 'edit_notes'; clip: number; operations: NoteOperation[] }
  | { kind: 'set_midi_controls'; clip: number; controller: MidiController; points: MidiControlPoint[] }
  | { kind: 'mix'; track: number; mix: Mix }
  | { kind: 'plugin'; track: number; instrument: boolean; path: string | null; class_uid?: string }
  | { kind: 'scan_plugins'; retry?: boolean; path?: string }
  | { kind: 'relink_plugin'; track: number; slot: number; path: string; class_uid?: string }
  | { kind: 'set_surge_patch'; track: number; patch: string }
  | { kind: 'set_track_instrument'; track: number; builtin: BuiltinInstrument; preset: BuiltinPreset | null }
  | { kind: 'set_instrument_macro'; track: number; macro: string; value: number }
  | { kind: 'export_wav'; path: string; spec?: RenderSpec; overwrite?: boolean }
  | { kind: 'export_midi'; path: string; overwrite: boolean }
  | { kind: 'start_export'; path: string; overwrite?: boolean; spec?: RenderSpec }
  | { kind: 'plugin_ui' | 'close_plugin_ui' | 'get_plugin_parameters'; track: number; instrument: boolean; effectId?: number }
  | { kind: 'set_plugin_parameter'; track: number; instrument: boolean; effectId?: number; parameter: number; value: number; unit?: string }
  | ({ kind: 'add_effect'; track: number } & EffectSource)
  | { kind: 'move_effect'; track: number; effectId: number; index: number }
  | { kind: 'remove_effect'; track: number; effectId: number }
  | { kind: 'set_param_automation'; reference: ParamRef; points: AutomationPoint[] }
  | { kind: 'automation_clip'; edit: AutomationClipEdit }
  | { kind: 'set_mix_automation'; track: number; target: MixAutomationTarget; points: AutomationPoint[] }
  | { kind: 'set_automation'; track: number; instrument: boolean; effectId?: number; parameter: number; points: AutomationPoint[] }
  | { kind: 'audition'; candidate: boolean }
  | { kind: 'audition_difference'; mode?: 'raw' | 'enhanced' }
  | { kind: 'cancel_difference' }
  | { kind: 'set_audition_solo'; enabled: boolean }
  | { kind: 'set_audition_range'; start: number; end: number }
  | { kind: 'toggle_audition_playback' }
  | { kind: 'redo_candidate_arrangement'; group: number; style: import('./agent/controls').ArrangementStyle; firstBar?: number; lastBar?: number }
  | { kind: 'replay_music_script' | 'cancel_script_replay'; change_set_id: string }
  | { kind: 'stage_script_replay'; preview_id: string }
  | { kind: 'toggle_candidate_group'; group: number; enabled: boolean }
  | { kind: 'toggle_candidate_section'; section: number; enabled: boolean }
  | { kind: 'select_variant'; variant: number }
  | { kind: 'propose_section_arrangement'; section: number; chords?: string; parts?: AccompanimentPart[]; replace?: boolean }
  | { kind: 'propose_melody_variation'; clip: number; noteIds: number[]; steps: number }
  | { kind: 'propose_rhythm_variation'; clip: number; noteIds: number[] }
  | { kind: 'propose_sections_arrangement'; sections: [number, number]; parts?: AccompanimentPart[]; replace?: boolean }
  | { kind: 'propose_drum_fill' | 'propose_bass_transition' | 'propose_voice_leading'; sections: [number, number]; replace?: boolean }
  | { kind: 'agent_control'; operation: AgentControl }
  | { kind: 'review_candidate'; listen?: boolean; level_mode?: 'raw' | 'loudness_matched'; focus?: string; connection?: string; model?: string; thinking?: string }
  | { kind: 'send'; clip?: number; section?: number; prompt: string; replace: boolean; firstBar?: number; lastBar?: number; noteIds?: number[];
      mode?: AgentMode; connection?: string; model?: string; thinking?: string; toolCatalog?: 'fixed' | 'on_demand'; musicSkills?: boolean; asyncQuestions?: boolean; predictInput?: boolean; language?: 'zh-CN' | 'en' };

interface MidiImportReport {
  tracks: number[];
  first_clip: number | null;
  ignored_events: number;
}

export interface AppInfo {
  version: string;
  dataDirectory: string;
}

// 使用发出请求时的快照还原本次结果。丢失基准只重读工程，绝不重放编辑命令。
function hydrate(view: Snapshot, previous?: Snapshot | null): Snapshot {
  const table = view.patternTable;
  if (!table) return view;
  const prior = previous?.patternTable;
  if (table.base && table.base !== prior?.token) throw new Error('乐句基准已变化');
  for (const [key, data] of Object.entries(table.items)) {
    if (data) {
      const v=data.packed;
      if (!v || v.length%5) throw new Error('乐句音符数据不完整');
      data.notes = new Array(v.length/5);
      for (let i=0;i<v.length;i+=5) data.notes[i/5]={id:v[i],start:v[i+1],length:v[i+2],pitch:v[i+3],velocity:v[i+4]};
      delete data.packed;
      continue;
    }
    const cached = table.base && prior?.items[key];
    if (!cached) throw new Error('乐句缓存已失效');
    table.items[key] = cached;
  }
  for (const [i,track] of view.project.tracks.entries()) {
    if (track) continue;
    const cached = table.base && previous?.project.tracks[i];
    if (!cached) throw new Error('轨道缓存已失效');
    view.project.tracks[i] = cached;
  }
  const live = view.agentPreview?.clip;
  for (const track of [...view.project.tracks, ...(view.candidate?.previewTracks ?? []), ...(live ? [{ clips: [live] }] : [])]) {
    for (const clip of track.clips) {
      if (clip.audio) continue;
      const data = clip.patternKey && table.items[clip.patternKey];
      if (!data) throw new Error('乐句数据缺失');
      if (clip.notes === data.notes && clip.midiControls === data.midiControls && clip.expression === data.expression && clip.stepGrid === data.stepGrid) continue;
      clip.notes = data.notes;
      clip.midiControls = data.midiControls;
      clip.expression = data.expression;
      clip.stepGrid = data.stepGrid;
    }
  }
  return view;
}

async function resolveSnapshot(view: Snapshot, previous?: Snapshot | null): Promise<Snapshot> {
  try { return hydrate(view, previous); }
  catch (cause) {
    if (!previous?.patternTable) throw cause;
    return hydrate(await invoke<Snapshot>('studio_snapshot', { patternBase: 0 }));
  }
}

export const studio = {
  startup: (inspect: boolean) => invoke<{name: string; ready: boolean}>('studio_startup', {inspect}),
  appInfo: () => invoke<AppInfo>('studio_app_info'),
  openDataDirectory: () => invoke<string>('studio_open_data_directory'),
  presets: <T>(op: string, input: object) => invoke<T>('studio_presets', { op, input }),
  presetAudio: (id: string) => invoke<ArrayBuffer>('studio_preset_audio', { id }),
  snapshot: async (previous?: Snapshot | null) => resolveSnapshot(
    await invoke<Snapshot>('studio_snapshot', { patternBase: previous?.patternTable?.token ?? 0 }), previous),
  listRecentProjects: () => invoke<string[]>('studio_list_recent_projects'),
  chooseProject: (create: boolean) => invoke<string | null>('studio_choose_project', { create }),
  switchProject: (path: string, create: boolean, saveChanges?: boolean) =>
    invoke<Snapshot>('studio_switch_project', { path, create, saveChanges: saveChanges ?? null }),
  sampleSlices: (track: number, key: number, count: number, transient: boolean) =>
    invoke<{wave: AudioWaveform; cuts: number[]} | null>('studio_sample_slices', {track, key, count, transient}),
  chooseVideo: () => invoke<string|null>('studio_choose_video'),
  mediaLibrary:(request:Record<string,unknown>)=>invoke<import('./editor/mediaLibrary').Library>('studio_media_library',{request}),
  chooseLibrary:(remove?:string)=>invoke<string|null>('studio_choose_library',{remove}),
  videoTimeline: (project:string,timeline?:object) => invoke<{cuts:{from_frame:number;to_frame:number;fingerprint:string;file:string}[];anchor?:number}>('studio_video_timeline',{project,timeline}),
  videoIndex: (video:string) => invoke<{file:string;bytes:number;timestamps_us:number[];duration_us:number;fingerprint:string;first_pts_us:number;container_start_us:number}>('studio_video_index',{video}),
  videoAudio: (audio:string,start:number,durationUs:number)=>invoke<{audio:string;seconds:number;audio_offset_seconds:number;padding_seconds:number;project_revision:number;mix_revision:number|null;source_status:'current'|'different'|'unknown'|'partial'|'changed'|'candidate'}>('studio_video_audio',{audio,start,durationUs}),
  muxVideo: (video:string,audio:string,start:number,fingerprint:string,audioCheck:object,cuts?:{from_frame:number;to_frame:number;video?:string;fingerprint?:string}[]) => invoke<{path:string}>('studio_mux_video',{video,audio,start,fingerprint,cuts,audioCheck}),
  videoTime: (video_frame:number,fps:number,video_start_tick:number,video_time_us?:number) =>
    invoke<{tick:number}>('studio_time_map',{input:video_time_us==null?{video_frame,fps,video_start_tick}:{video_start_tick,video_time_us}}),
  voiceGuides:(clip?:number,offset?:number)=>invoke<{clip:number;name:string;notes:{start:number;length:number;pitch:number}[]}[]>('studio_voice_guides',{clip,offset}),
  voiceGuide: (request: {clip?: number; pad?: [number, number]; from: number; to: number; rendered: boolean; phrase?:PhraseNote[]}) =>
    invoke<VoiceGuide>('studio_voice_guide', request),
  repairAudio: (query: RepairQuery) => invoke<RepairView>('studio_repair_audio', { query }),
  audioWaveform: (clip: number) => invoke<AudioWaveform | null>('studio_audio_waveform', { clip }),
  effectParameters: (track: number) => invoke<Record<string, NonNullable<Snapshot['pluginParameters']>>>('studio_effect_parameters', { track }),
  analyzeSectionHarmony: (section: number) => invoke<SectionHarmony>('studio_analyze_section_harmony', { section }),
  activity: () => invoke<{revision:number; playback_revision:number|null;sync_error:string|null; saved_revision:number; save_error:string|null; autosaving:boolean; saving:boolean; active_thread:string; team:Conversation['team']}>('studio_activity'),
  transport: () => invoke<Transport>('studio_transport'),
  dispatch: async (action: StudioAction, reviewId?: string | null, previous?: Snapshot | null) => {
    const command = action.kind === 'repair_audio' ? 'studio_commit_repair' : 'studio_dispatch';
    const reply = await invoke<{ snapshot: Snapshot; created: number | null }>(command, {
      action, sentMs: Date.now(), reviewId: reviewId ?? null, patternBase: previous?.patternTable?.token ?? 0,
    });
    return { ...reply, snapshot: await resolveSnapshot(reply.snapshot, previous) };
  },
  previewNote: (track: number, pitch: number, velocity: number) => invoke<void>('studio_preview_note', { track, pitch, velocity }),
  computerMidiNote: (track: number, pitch: number, velocity: number) => invoke<void>('studio_computer_midi_note', { track, pitch, velocity }),
  chooseVst3: () => invoke<string | null>('studio_choose_vst3'),
  vst3Presence: (paths: string[]) => invoke<('present' | 'missing' | 'unreadable')[]>('studio_vst3_presence', { paths }),
  chooseWav: () => invoke<string | null>('studio_choose_wav'),
  dropDrumPad: async (track: number, key: number, file: File) => {
    if (file.size > 16 * 1024 * 1024) throw new Error('请选择不超过 16 MiB 的 WAV 采样');
    return invoke<Snapshot>('studio_drop_drum_pad', await file.arrayBuffer(), {
      headers: { 'x-barstride-track': String(track), 'x-barstride-key': String(key), 'x-barstride-name': JSON.stringify(file.name).replace(/[^\x00-\x7f]/g, character => `\\u${character.charCodeAt(0).toString(16).padStart(4, '0')}`) },
    });
  },
  chooseMidi: () => invoke<string | null>('studio_choose_midi'),
  importMidi: (path: string, start: number) => invoke<MidiImportReport>('studio_import_midi', { path, start }),
  chooseAudio: () => invoke<string | null>('studio_choose_audio'),
  chooseSfz: () => invoke<string | null>('studio_choose_sfz'),
  chooseStemsDirectory: () => invoke<string | null>('studio_choose_stems_directory'),
  automationSample: (action: StudioAction) => invoke<void>('studio_automation_sample', {action}),
  previewMix: (track: number, mix: Mix) => invoke<void>('studio_preview_mix', { track, mix }),
  previewMaster: (db: number | null) => invoke<void>('studio_preview_master', { db }),
  previewPluginParameter: (track: number, instrument: boolean, effectId: number | null, parameter: number, value: number | null) =>
    invoke<void>('studio_preview_plugin_parameter', { track, instrument, effectId, parameter, value }),
  previewInstrumentMacro: (track: number, macroId: string, value: number | null) => invoke<void>('studio_preview_instrument_macro', { track, macroId, value }),
  instrumentPreview: (profileId: string | null, vst3Path: string | null) => invoke<void>('studio_instrument_preview', { profileId, vst3Path }),
  stopInstrumentPreview: () => invoke<void>('studio_stop_instrument_preview'),
};

// 节流实时音频预览：拖动期间按 ~32ms 合并并串行下发，取消或松手时可立即恢复或清空队列。
export function createThrottledPreview<T>(send: (value: T) => Promise<void>, delayMs = 32) {
  let pending: { value: T } | null = null;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let inFlight: Promise<void> | undefined;

  function flush() {
    if (timer !== undefined || inFlight || !pending) return;
    const next = pending;
    pending = null;
    inFlight = send(next.value)
      .catch(() => {})
      .finally(() => {
        inFlight = undefined;
        if (pending) schedule();
      });
  }

  function schedule() {
    if (timer !== undefined || inFlight || !pending) return;
    timer = setTimeout(() => {
      timer = undefined;
      flush();
    }, delayMs);
  }

  return {
    preview(value: T) {
      pending = { value };
      schedule();
    },
    immediate(value: T) {
      if (timer !== undefined) {
        clearTimeout(timer);
        timer = undefined;
      }
      pending = { value };
      flush();
    },
    clear() {
      pending = null;
      if (timer !== undefined) {
        clearTimeout(timer);
        timer = undefined;
      }
    },
  };
}

export function pitchName(pitch: number): string {
  const names = ['C', 'C♯', 'D', 'D♯', 'E', 'F', 'F♯', 'G', 'G♯', 'A', 'A♯', 'B'];
  return `${names[pitch % 12]}${Math.floor(pitch / 12) - 1}`;
}

export function lastAt<T>(items: T[], boundary: number, position: (item: T) => number): T | undefined {
  let low = 0;
  let high = items.length;
  while (low < high) {
    const middle = Math.floor((low + high) / 2);
    if (position(items[middle]) <= boundary) low = middle + 1;
    else high = middle;
  }
  return items[low - 1];
}

export function timingAt(tick: number, timeline: Timeline) {
  return lastAt(timeline.timingPoints, tick, point => point.tick) ?? timeline;
}

type MeterSegment = { start: number; end: number; firstBar: number; firstBeat: number; bar: number; beat: number };
const cachedMeters = new WeakMap<Timeline, MeterSegment[]>();

export function meterSegments(timeline: Timeline): MeterSegment[] {
  const cached = cachedMeters.get(timeline);
  if (cached) return cached;
  const segments: MeterSegment[] = [{ start: 0, end: Infinity, firstBar: 1, firstBeat: 0, bar: timeline.barTicks, beat: TICKS_PER_BAR / timeline.timeSigDen }];
  let numerator = timeline.timeSigNum;
  let denominator = timeline.timeSigDen;
  for (const point of timeline.timingPoints) {
    if (point.timeSigNum === numerator && point.timeSigDen === denominator) continue;
    const previous = segments.at(-1)!;
    const beat = TICKS_PER_BAR / point.timeSigDen;
    previous.end = point.tick;
    segments.push({ start: point.tick, end: Infinity, firstBar: point.startBar, firstBeat: previous.firstBeat + Math.ceil((point.tick - previous.start) / previous.beat),
      bar: point.timeSigNum * beat, beat });
    numerator = point.timeSigNum;
    denominator = point.timeSigDen;
  }
  cachedMeters.set(timeline, segments);
  return segments;
}

export function meterAt(tick: number, timeline: Timeline) {
  const segments = meterSegments(timeline);
  return lastAt(segments, tick, segment => segment.start) ?? segments[0];
}

export function barStart(bar: number, timeline: Timeline): number {
  const segments = meterSegments(timeline);
  const meter = lastAt(segments, bar, segment => segment.firstBar) ?? segments[0];
  return meter.start + (bar - meter.firstBar) * meter.bar;
}

export function barNumber(tick: number, timeline: Timeline): number {
  const meter = meterAt(tick, timeline);
  return meter.firstBar + Math.floor((tick - meter.start) / meter.bar);
}

export function clipBarCount(start: number, length: number, timeline: Timeline): number {
  const end = start + length;
  const segments = meterSegments(timeline);
  return segments.reduce((total, segment, index) => {
    const from = Math.max(start, segment.start);
    const to = Math.min(end, segments[index + 1]?.start ?? end);
    return total + Math.ceil(Math.max(0, to - from) / segment.bar);
  }, 0);
}

export function beatPosition(tick: number, timeline = defaultTimeline): string {
  const position = Math.max(0, tick);
  const { start, bar, beat } = meterAt(position, timeline);
  return `${barNumber(position, timeline)}.${Math.floor((position - start) % bar / beat) + 1}`;
}

export function barSpan(start: number, end: number, timeline = defaultTimeline): string {
  const first = barNumber(start, timeline);
  const last = barNumber(Math.max(start, end - 1), timeline);
  return `第 ${first === last ? first : `${first}–${last}`} 小节`;
}

const millisecondsPerTick = (timing: Pick<TimingPoint, 'bpmTenths' | 'microsPerQuarter'>) =>
  (timing.microsPerQuarter ?? 600_000_000 / timing.bpmTenths) / (1000 * TICKS_PER_BEAT);

export function millisecondsAt(tick: number, timeline: Timeline): number {
  const point = lastAt(timeline.timingPoints, tick, point => point.tick);
  return (point?.milliseconds ?? 0) + (tick - (point?.tick ?? 0)) * millisecondsPerTick(point ?? timeline);
}

export function tickAtMilliseconds(ms: number, timeline: Timeline): number {
  const point = lastAt(timeline.timingPoints, ms, point => point.milliseconds);
  return (point?.tick ?? 0) + (ms - (point?.milliseconds ?? 0)) / millisecondsPerTick(point ?? timeline);
}
