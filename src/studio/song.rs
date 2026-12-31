use super::{drum_pads::{DrumPad, PAD_KEYS}, instrument};
pub use super::instrument::{BuiltinPreset, InstrumentMacro};
pub use super::routing::{SendTap, Sidechain};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs,
    io::ErrorKind,
    path::Path,
    sync::Arc,
};

use crate::project::{Project as LegacyProject, Result, TICKS_PER_BEAT, ensure, write_file};
use serde::{Deserialize, Serialize};

pub const BAR: u32 = 4 * TICKS_PER_BEAT;
pub(super) use super::time_map::TimeMap;
pub use super::time_map::TIMELINE_END;
pub const PARAMETER_SCALE: u32 = 1_000_000;
// 乐谱内容版本参与既有协作、候选和素材证据。磁盘封装升级不应使同一首作品失效。
const SCHEMA: u32 = 11;
const FILE_SCHEMA:u32=14;

#[repr(C)]
#[derive(schemars::JsonSchema, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub id: u32,
    pub pitch: u32,
    pub start: u32,
    pub length: u32,
    pub velocity: u32,
}

#[derive(schemars::JsonSchema, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mix {
    pub db: i32,
    #[serde(default)]
    pub pan: i32,
    pub muted: bool,
    pub solo: bool,
}

impl Default for Mix {
    fn default() -> Self {
        Self {
            db: -14,
            pan: 0,
            muted: false,
            solo: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    pub id: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub midi_channel: Option<u8>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub articulations: std::collections::BTreeMap<String,[u8;3]>,
    #[serde(default, skip_serializing_if = "TrackKind::is_midi")]
    pub kind: TrackKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_bus: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sends: Vec<TrackSend>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub color: u32,
    #[serde(default)]
    pub role: Option<TrackRole>,
    pub clips: Vec<Clip>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audio_clips: Vec<AudioClip>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) frozen: Option<FrozenTrack>,
    pub mix: Mix,
    #[serde(default)]
    pub builtin_instrument: BuiltinInstrument,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) builtin_preset: Option<BuiltinPreset>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(super) instrument_macros: std::collections::BTreeMap<InstrumentMacro, u8>,
    pub instrument: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instrument_uid: Option<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(super) drum_pads: std::collections::BTreeMap<u8, DrumPad>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) user_sfz: Option<super::user_sfz::UserSfz>,
    pub effects: Vec<TrackEffect>,
    #[serde(default)]
    pub instrument_state: Option<String>,
    #[serde(default)]
    pub plugin_parameters: Vec<PluginParameterValue>,
    #[serde(default)]
    pub automation: Vec<AutomationLane>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mix_automation: Vec<MixAutomationLane>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub detached_automation: Vec<MixAutomationLane>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct FrozenTrack {
    pub audio: AudioClip,
    pub through: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackKind {
    #[default]
    Midi,
    Bus,
    Audio,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackSend {
    pub bus: u32,
    pub db: i32,
    #[serde(default)]
    pub tap: SendTap,
}

impl TrackKind {
    fn is_midi(&self) -> bool {
        *self == Self::Midi
    }
}

#[repr(u32)]
#[derive(schemars::JsonSchema, Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuiltinInstrument {
    #[default]
    Synth = 0,
    DrumKit = 1,
    Piano = 8,
    ElectricBass = 9,
    AcousticDrums = 10,
    ClassicalGuitar = 11,
    SoloViolin = 12,
    CustomDrums = 13,
    Grand = 26,
    FmKeys = 27,
    Ensemble = 28,
    Spiccato = 29,
    Celli = 30,
    Harp = 31,
    Flute = 32,
    Horn = 33,
    Marimba = 34,
    CircuitKit = 35,
    DriveKit = 36,
    PulseKit = 37,
    CleanGuitar = 38,
    DriveGuitar = 39,
    LatelyBass = 40,
    Wurlitzer = 41,
    FoundKit = 42,
    ShakerKit = 43,
}

impl BuiltinInstrument {
    pub(super) fn is_drum_kit(self) -> bool {
        matches!(self, Self::DrumKit | Self::AcousticDrums | Self::CustomDrums
            | Self::CircuitKit | Self::DriveKit | Self::PulseKit | Self::FoundKit | Self::ShakerKit)
    }
}

#[repr(u32)]
#[derive(schemars::JsonSchema, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuiltinEffect {
    LowPass = 1,
    Compressor = 2,
    Equaliser = 3,
    Reverb = 4,
    HighPass = 5,
    Delay = 6,
    Chorus = 7,
    Limiter = 8,
    Saturation = 9,
    DynamicEq = 10,
    MultibandCompressor = 11,
    DeEsser = 12,
    TransientShaper = 13,
    Convolution = 14,
    StereoImager = 15,
    PhaseAlign = 16,
    Mastering = 17,
}

impl BuiltinEffect {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::LowPass => "低通",
            Self::HighPass => "高通",
            Self::Compressor => "压缩",
            Self::Equaliser => "均衡器",
            Self::Reverb => "混响",
            Self::Delay => "延迟",
            Self::Chorus => "合唱",
            Self::Limiter => "限制器",
            Self::Saturation => "饱和",
            Self::DynamicEq => "动态均衡",
            Self::MultibandCompressor => "多段压缩",
            Self::DeEsser => "去齿音",
            Self::TransientShaper => "瞬态塑形",
            Self::Convolution => "卷积混响",
            Self::StereoImager => "立体声与 M/S",
            Self::PhaseAlign => "相位对齐",
            Self::Mastering => "母带处理",
        }
    }
}

#[derive(schemars::JsonSchema, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EffectSource {
    Builtin { effect: BuiltinEffect },
    Vst3 { path: String, #[serde(default, skip_serializing_if = "Option::is_none")] class_uid: Option<String> },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackEffect {
    pub id: u32,
    #[serde(flatten)]
    pub source: EffectSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidechain: Option<Sidechain>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
}

fn supports_effect_parameter(effects: &[TrackEffect], effect_id: Option<u32>, index: u32) -> bool {
    effects.iter().find(|effect| Some(effect.id) == effect_id).is_some_and(|effect| {
        match effect.source {
            EffectSource::Vst3 { .. } => true,
            EffectSource::Builtin { effect } => index < match effect {
                BuiltinEffect::LowPass | BuiltinEffect::HighPass => 1,
                BuiltinEffect::Compressor => 6,
                BuiltinEffect::Equaliser => 12,
                BuiltinEffect::Reverb => 5,
                BuiltinEffect::Delay => 3,
                BuiltinEffect::Chorus => 4,
                BuiltinEffect::Limiter | BuiltinEffect::Saturation => 2,
                BuiltinEffect::DynamicEq => 8,
                BuiltinEffect::MultibandCompressor => 12,
                BuiltinEffect::DeEsser => 6,
                BuiltinEffect::TransientShaper | BuiltinEffect::Convolution | BuiltinEffect::PhaseAlign => 4,
                BuiltinEffect::StereoImager => 5,
                BuiltinEffect::Mastering => 7,
            },
        }
    })
}

impl Track {
    pub(super) fn reset_plugin_settings(&mut self, slot: u32) {
        self.plugin_parameters
            .retain(|value| value.effect_id.unwrap_or(0) != slot);
        detach_slot(slot, &mut self.automation, &mut self.mix_automation, &mut self.detached_automation);
    }

    fn detach_send(&mut self, bus: u32) {
        self.detached_automation.extend(self.mix_automation.extract_if(..,
            |lane| lane.target == (ParamTarget::Send { bus })));
    }

    pub(super) fn plugin_slot(&self, instrument: bool, effect_id: Option<u32>) -> Result<u32> {
        if instrument {
            ensure(effect_id.is_none(), "乐器参数不能指定效果 ID")?;
            return Ok(0);
        }
        let id = effect_id
            .or_else(|| self.effects.first().map(|effect| effect.id))
            .ok_or("轨道未加载效果器")?;
        ensure(
            self.effects.iter().any(|effect| effect.id == id),
            "未找到轨道效果器",
        )?;
        Ok(id)
    }

    fn supports_parameter(&self, instrument: bool, effect_id: Option<u32>, index: u32) -> bool {
        if instrument {
            return effect_id.is_none() && self.instrument.is_some();
        }
        supports_effect_parameter(&self.effects, effect_id, index)
    }
}

#[derive(schemars::JsonSchema, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackRole {
    Lead,
    Chords,
    Bass,
    Drums,
    Pad,
    Fx,
    Other,
}

#[derive(schemars::JsonSchema, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Section {
    pub id: u32,
    pub name: String,
    #[serde(alias = "startBar")]
    pub start_bar: u32,
    pub bars: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chords: Option<String>,
}

impl Section {
    pub(super) fn bar_range(&self) -> (u32, u32) {
        (self.start_bar, self.start_bar + self.bars - 1)
    }

    pub(super) fn ticks(&self, song: &Song) -> std::ops::Range<u32> {
        let (first, last) = self.bar_range();
        song.timing().bars(first, last)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum SectionClip {
    Existing(u32),
    OnTrack(u32),
    OnNewTrack,
}

#[derive(schemars::JsonSchema, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginParameterValue {
    pub instrument: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect_id: Option<u32>,
    pub parameter: u32,
    pub value: u32,
}

#[derive(schemars::JsonSchema, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationLane {
    pub instrument: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect_id: Option<u32>,
    pub parameter: u32,
    pub points: Vec<AutomationPoint>,
}

#[repr(u32)]
#[derive(schemars::JsonSchema, Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutomationCurve {
    #[default]
    Linear,
    Step,
    Bezier,
}

fn default_bend() -> i32 { 50 }

#[repr(C)]
#[derive(schemars::JsonSchema, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationPoint {
    pub tick: u32,
    pub value: u32,
    #[serde(default)]
    pub curve: AutomationCurve,
    #[serde(default = "default_bend")]
    pub bend: i32,
}

#[derive(schemars::JsonSchema, Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ParamTarget {
    Volume,
    Pan,
    Mute,
    Send { bus: u32 },
    Bypass { effect_id: u32 },
    Macro { id: InstrumentMacro },
    Plugin { effect_id: Option<u32>, parameter: u32 },
}

#[derive(schemars::JsonSchema, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParamRef {
    pub track: u32,
    pub target: ParamTarget,
}

impl ParamRef {
    pub(super) fn change(self, points: Vec<AutomationPoint>) -> Change {
        let Self { track, target } = self;
        match target {
            ParamTarget::Plugin { effect_id, parameter } => Change::SetAutomation {
                track, lane: AutomationLane { instrument: effect_id.is_none(), effect_id, parameter, points },
            },
            _ => Change::SetMixAutomation { track, lane: MixAutomationLane { target, points } },
        }
    }
}

impl ParamTarget {
    fn available(self, track: Option<&Track>, effects: &[TrackEffect]) -> bool {
        match self {
            Self::Volume => true,
            Self::Pan | Self::Mute => track.is_some(),
            Self::Send { bus } => track.is_some_and(|t| t.sends.iter().any(|send| send.bus == bus)),
            Self::Bypass { effect_id } => effects.iter().any(|effect| effect.id == effect_id),
            Self::Macro { id } => track.is_some_and(|t| instrument::supported_macro(t, id)),
            Self::Plugin { .. } => false,
        }
    }

    pub(super) fn pre_fader(self) -> bool {
        matches!(self, Self::Bypass { .. } | Self::Macro { .. } | Self::Mute)
    }
}

impl AutomationLane {
    pub(super) fn target(&self) -> ParamTarget {
        ParamTarget::Plugin { effect_id: self.effect_id, parameter: self.parameter }
    }
}

fn detach_slot(slot: u32, plugins: &mut Vec<AutomationLane>, mix: &mut Vec<MixAutomationLane>, detached: &mut Vec<MixAutomationLane>) {
    detached.extend(plugins.extract_if(.., |lane| lane.effect_id.unwrap_or(0) == slot)
        .map(|lane| MixAutomationLane { target: lane.target(), points: lane.points }));
    detached.extend(mix.extract_if(.., |lane| match lane.target {
        ParamTarget::Bypass { effect_id } => effect_id == slot,
        ParamTarget::Macro { .. } => slot == 0,
        _ => false,
    }));
}

#[derive(schemars::JsonSchema, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MixAutomationLane {
    pub target: ParamTarget,
    pub points: Vec<AutomationPoint>,
}

pub(super) fn valid_automation_points(points: &[AutomationPoint]) -> bool {
    points.iter().all(|point| point.tick <= TIMELINE_END && point.value <= PARAMETER_SCALE
        && (-100..=100).contains(&point.bend))
        && points.windows(2).all(|pair| pair[0].tick < pair[1].tick)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clip {
    pub id: u32,
    pub start: u32,
    pub pattern: u32,
}

#[derive(schemars::JsonSchema, Clone, Debug, Default, Hash, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AudioTuning {
    pub cents: i32,
    pub preserve_formants: bool,
    pub formant_cents: i32,
    pub reverse: bool,
    // 横坐标为原文件绝对帧。剪裁和拆分后保留两侧的点，边界处仍按原曲线插值。
    pub curve: Arc<Vec<(u64, i32)>>,
}

impl AudioTuning {
    pub(super) fn bypassed(&self) -> bool { self == &Self::default() }

    pub(super) fn validate(&self, semitones: i32, source_frames: u64) -> Result<()> {
        ensure((-24..=24).contains(&semitones) && (-99..=99).contains(&self.cents)
            && (-2400..=2400).contains(&self.formant_cents), "移调和共振峰各限 ±24 半音，微调限 ±99 音分")?;
        let total = semitones * 100 + self.cents;
        ensure((-2400..=2400).contains(&total)
            && self.curve.len() <= 4096
            && self.curve.windows(2).all(|p| p[0].0 < p[1].0)
            && self.curve.iter().all(|&(frame, delta)| frame <= source_frames
                && (-2400-total..=2400-total).contains(&delta)),
            "调音曲线最多 4096 个递增的源帧点，叠加后须在 ±24 半音内")
    }

    pub(super) fn describe(&self, semitones: i32) -> String {
        let mut text = format!("{:+.2} 半音", semitones as f64 + self.cents as f64 / 100.);
        if self.preserve_formants { text.push_str(" · 保留共振峰"); }
        if self.formant_cents != 0 { text.push_str(&format!(" · 共振峰 {:+} 音分", self.formant_cents)); }
        if self.reverse { text.push_str(" · 倒放"); }
        if !self.curve.is_empty() { text.push_str(&format!(" · 调音 {} 点", self.curve.len())); }
        text
    }
}

#[derive(schemars::JsonSchema, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioClip {
    pub id: u32,
    pub start: u32,
    pub file: String,
    pub sample_rate: u32,
    pub source_frames: u64,
    pub offset: u64,
    pub frames: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub start_remainder: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_bpm_milli: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stretch_ticks: Option<u32>,
    // 原文件绝对采样帧、片段内相对 tick。两端由片段范围隐含。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warp: Vec<(u64, u32)>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub semitones: i32,
    #[serde(default, skip_serializing_if = "AudioTuning::bypassed")]
    pub tuning: AudioTuning,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub gain_centidb: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loop_ticks: Option<u32>,
    #[serde(default, skip_serializing_if = "is_zero_frames")]
    pub loop_phase_frames: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warp_phase: Option<u32>,
    #[serde(default)]
    pub fade_in_ms: FadeDuration,
    #[serde(default)]
    pub fade_out_ms: FadeDuration,
}

#[derive(schemars::JsonSchema, Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "f64", into = "f64")]
pub struct FadeDuration(#[schemars(with = "f64")] pub(super) u64);

impl TryFrom<f64> for FadeDuration {
    type Error = &'static str;

    fn try_from(ms: f64) -> std::result::Result<Self, Self::Error> {
        let nanos = (ms * 1_000_000.0).round();
        if ms >= 0.0 && nanos < u64::MAX as f64 {
            Ok(Self(nanos as u64))
        } else {
            Err("淡化时长必须为非负且有限的毫秒数")
        }
    }
}

impl From<FadeDuration> for f64 {
    fn from(duration: FadeDuration) -> Self {
        duration.0 as f64 / 1_000_000.0
    }
}

fn is_zero(value: &i32) -> bool {
    *value == 0
}

fn is_zero_frames(value: &u64) -> bool { *value == 0 }

pub(super) fn frames_for_ticks(ticks: u32, frames: u64, length: u32) -> u64 {
    let rounded = (u128::from(ticks) * u128::from(frames) + u128::from(length / 2)) / u128::from(length);
    rounded as u64
}

impl AudioClip {
    pub(super) fn unprocessed(&self) -> bool {
        self.semitones == 0 && self.tuning.bypassed()
    }

    fn retain_frames(&mut self, length: u64) {
        if self.tuning.reverse {
            let delta = self.frames - length;
            self.offset += delta;
            for (frame, _) in &mut self.warp { *frame += delta; }
        }
        self.frames = length;
    }

    pub(super) fn aligned_with(&self, other:&Self)->bool {
        let key=|c:&Self| (c.start,c.start_remainder,c.offset,c.frames,c.sample_rate,c.stretch_ticks,
            c.loop_phase_frames,c.warp_phase,c.semitones);
        key(self)==key(other) && self.warp==other.warp && self.tuning==other.tuning
    }

    pub(super) fn validate_warp(&self) -> Result<()> {
        if self.warp.is_empty() { return Ok(()); }
        let length = self.stretch_ticks.ok_or("锚点缺少节拍长度")?;
        ensure(length > 0 && self.warp.len() <= 128, "局部对拍最多 128 个锚点")?;
        let phase = self.warp_phase.unwrap_or_default();
        ensure(phase < length, "无效的对拍相位")?;
        let mut prior = (self.offset, 0);
        for &(frame, tick) in &self.warp {
            ensure(frame > prior.0 && frame - self.offset < self.frames && tick > prior.1 && tick < length,
                "锚点须在片段内部，源帧和目标 tick 均须递增")?;
            prior = (frame, tick);
        }
        ensure(self.loop_phase_frames == self.mapped_frame(phase, length), "对拍相位与循环源帧不匹配")
    }

    pub(super) fn mapped_frame(&self, elapsed: u32, length: u32) -> u64 {
        let i = self.warp.partition_point(|&(_, tick)| tick <= elapsed);
        let (frame, tick) = if i == 0 { (self.offset, 0) } else { self.warp[i - 1] };
        let (next, end) = self.warp.get(i).copied().unwrap_or((self.offset + self.frames, length));
        frame - self.offset + frames_for_ticks(elapsed - tick, next - frame, end - tick)
    }

    fn crop_warp(&mut self, start: u32, end: u32) {
        self.warp.retain_mut(|(_, tick)| {
            let keep = *tick > start && *tick < end;
            if keep { *tick -= start; }
            keep
        });
    }

    fn max_fade_ns(&self) -> u64 {
        self.frames.saturating_mul(1_000_000_000) / u64::from(self.sample_rate.max(1))
    }

    fn max_output_fade_ns(&self, timing: &TimeMap) -> u64 {
        self.output_frames(timing).saturating_mul(1_000_000_000) / u64::from(self.sample_rate.max(1))
    }

    pub(super) fn fit_output_fades(&mut self) { self.fit_fades(self.max_fade_ns()); }

    fn fit_fades(&mut self, limit: u64) {
        let total = u128::from(self.fade_in_ms.0) + u128::from(self.fade_out_ms.0);
        if total > u128::from(limit) {
            self.fade_in_ms.0 = (u128::from(self.fade_in_ms.0) * u128::from(limit) / total) as u64;
            self.fade_out_ms.0 = limit - self.fade_in_ms.0;
        }
    }

    fn units_per_tick(&self) -> i64 {
        i64::from(self.sample_rate.max(1)) * 600
    }

    // 时间轴以 tick 保存，余量以 1/(采样率 × 600) tick 为单位。
    pub(super) fn start_units(&self) -> i64 {
        (i64::from(self.start) * self.units_per_tick() + i64::from(self.start_remainder)).max(0)
    }

    pub(super) fn start_tick(&self) -> f64 {
        self.start_units() as f64 / self.units_per_tick() as f64
    }

    pub(super) fn clock_start(&self, timing: &TimeMap) -> i128 {
        timing.clock_units(i128::from(self.start_units()), self.sample_rate)
    }

    pub(super) fn clock_end(&self, timing: &TimeMap) -> i128 {
        self.clock_start(timing) + i128::from(self.output_frames(timing)) * timing.frame_units()
    }

    pub(super) fn output_frames(&self, timing: &TimeMap) -> u64 {
        if let Some(length) = self.loop_ticks {
            return ((self.units_until(self.start.saturating_add(length), timing) + timing.frame_units() / 2)
                / timing.frame_units()) as u64;
        }
        self.stretch_ticks.map_or(self.frames, |length| {
            timing.frame(self.start.saturating_add(length), self.sample_rate) - timing.frame(self.start, self.sample_rate)
        })
    }

    pub(super) fn length(&self, timing: &TimeMap) -> u64 {
        self.loop_ticks.map_or_else(|| self.cycle_length(timing), u64::from)
    }

    pub(super) fn cycle_length(&self, timing: &TimeMap) -> u64 {
        if let Some(ticks) = self.stretch_ticks { return u64::from(ticks); }
        let cycle_end = self.clock_start(timing) + i128::from(self.frames) * timing.frame_units();
        let (position, divisor) = timing.tick_units(cycle_end, self.sample_rate);
        let units_per_tick = divisor * i128::from(self.units_per_tick());
        let end = ((position + units_per_tick - 1) / units_per_tick) as u64;
        end.saturating_sub(u64::from(self.start)).max(1)
    }

    fn units_until(&self, tick: u32, timing: &TimeMap) -> i128 {
        let end = i128::from(tick) * i128::from(self.units_per_tick());
        (timing.clock_units(end, self.sample_rate) - self.clock_start(timing)).max(0)
    }

    pub(super) fn frames_at(&self, tick: u32, timing: &TimeMap) -> u64 {
        if let Some(length) = self.stretch_ticks {
            return self.mapped_frame(tick.saturating_sub(self.start).min(length), length);
        }
        let unit = timing.frame_units();
        ((self.units_until(tick, timing) + unit / 2) / unit) as u64
    }

    // 以播放方向展开循环，保留相位。调用方在源帧与工程小节之间共用这一映射。
    pub(super) fn playback_frame(&self, tick: u32, timing: &TimeMap) -> u64 {
        if self.loop_ticks.is_none() {
            return self.frames_at(tick, timing).min(self.frames);
        }
        let Some(cycle) = self.stretch_ticks else {
            return self.loop_phase_frames + self.frames_at(tick, timing);
        };
        let elapsed = u64::from(tick.saturating_sub(self.start));
        let period = u64::from(cycle);
        if self.warp.is_empty() {
            return self.loop_phase_frames + elapsed / period * self.frames
                + self.mapped_frame((elapsed % period) as u32, cycle);
        }
        let position = elapsed + u64::from(self.warp_phase.unwrap_or_default());
        position / period * self.frames + self.mapped_frame((position % period) as u32, cycle)
    }

    pub(super) fn tick_for_playback_frame(&self, frame: u64, timing: &TimeMap) -> u32 {
        let mut lo = self.start;
        let mut hi = lo.saturating_add(self.length(timing) as u32);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.playback_frame(mid, timing) < frame { lo = mid + 1; } else { hi = mid; }
        }
        lo
    }

    pub(super) fn trim(&mut self,start:u32,end:u32,timing:&TimeMap)->Result<()> {
        let finish = self.start + self.length(timing) as u32;
        ensure(
            self.start <= start && start < end && end <= finish,
            "剪裁范围超出音频片段",
        )?;
        if start == self.start && end == finish { return Ok(()); }
        if self.loop_ticks.is_some() && start != self.start {
            self.trim_loop(start, end, timing);
            return Ok(());
        }
        if self.loop_ticks.is_some() {
            self.loop_ticks = Some(end - start);
            self.fit_fades(self.max_output_fade_ns(timing));
            return Ok(());
        }
        self.loop_ticks = None;
        let first = if start == self.start {
            0
        } else {
            self.frames_at(start, timing)
        };
        let last = if end == finish {
            self.frames
        } else {
            self.frames_at(end, timing)
        };
        ensure(first < last && last <= self.frames, "剪裁范围内没有采样")?;
        self.crop_warp(start - self.start, end - self.start);
        if start != self.start {
            self.advance_start(start, first, timing);
        }
        self.retain_frames(last - first);
        if self.stretch_ticks.is_some() { self.stretch_ticks = Some(end - start); }
        self.fit_fades(self.max_output_fade_ns(timing));
        Ok(())
    }

    fn trim_loop(&mut self, start: u32, end: u32, timing: &TimeMap) {
        if start != self.start {
            let advanced = if let Some(cycle) = self.stretch_ticks && !self.warp.is_empty() {
                let phase = ((u64::from(self.warp_phase.unwrap_or_default()) + u64::from(start - self.start)) % u64::from(cycle)) as u32;
                self.warp_phase = (phase != 0).then_some(phase);
                self.loop_phase_frames = self.mapped_frame(phase, cycle);
                0
            } else if let Some(cycle) = self.stretch_ticks {
                self.start_remainder = 0;
                frames_for_ticks((start - self.start) % cycle, self.frames, cycle)
            } else {
                let frames = (self.units_until(start, timing) / timing.frame_units()) as u64;
                self.align_start_to_frame(start, frames, timing);
                frames
            };
            self.loop_phase_frames = (self.loop_phase_frames + advanced) % self.frames;
            self.start = start;
        }
        self.loop_ticks = Some(end - start);
        self.fit_fades(self.max_output_fade_ns(timing));
    }

    fn advance_start(&mut self, start: u32, frames: u64, timing: &TimeMap) {
        if self.tuning.reverse {
            for (frame, _) in &mut self.warp { *frame -= frames; }
        }
        if let Some(length) = self.stretch_ticks {
            self.stretch_ticks = Some(length - (start - self.start));
            self.start_remainder = 0;
            self.start = start;
            if !self.tuning.reverse { self.offset += frames; }
            self.frames -= frames;
            return;
        }
        self.align_start_to_frame(start, frames, timing);
        self.start = start;
        if !self.tuning.reverse { self.offset += frames; }
        self.frames -= frames;
    }

    fn align_start_to_frame(&mut self, start: u32, frames: u64, timing: &TimeMap) {
        let sample = self.clock_start(timing) + i128::from(frames) * timing.frame_units();
        let (units, divisor) = timing.tick_units(sample, self.sample_rate);
        let aligned = (units + divisor / 2) / divisor;
        self.start_remainder =
            (aligned - i128::from(start) * i128::from(self.units_per_tick())) as i32;
    }

    pub(super) fn fit_timeline(&mut self, timing: &TimeMap) {
        let capacity = (self.units_until(timing.end_tick(), timing) / timing.frame_units()) as u64;
        self.retain_frames(self.frames.min(capacity));
        self.fit_output_fades();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum MidiController {
    Cc(u8),
    Program,
    PitchBend,
}

impl schemars::JsonSchema for MidiController {
    fn schema_name() -> String {
        "MidiController".into()
    }

    fn json_schema(generator: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
        let mut schema = String::json_schema(generator).into_object();
        schema.enum_values = Some(
            (0..120)
                .map(Self::Cc)
                .chain([Self::Program, Self::PitchBend])
                .map(|c| serde_json::json!(c))
                .collect(),
        );
        schema.into()
    }
}

impl TryFrom<String> for MidiController {
    type Error = &'static str;
    fn try_from(name: String) -> std::result::Result<Self, Self::Error> {
        if name == "program" { return Ok(Self::Program); }
        if name == "pitch_bend" { return Ok(Self::PitchBend); }
        if let Some(id) = name.strip_prefix("cc").and_then(|n| n.parse::<u8>().ok())
            && id < 120 && name == format!("cc{id}") { return Ok(Self::Cc(id)); }
        Err("控制器仅支持 cc0–cc119、program 或 pitch_bend")
    }
}

impl From<MidiController> for String {
    fn from(value: MidiController) -> String {
        match value { MidiController::Cc(n) => format!("cc{n}"), MidiController::Program => "program".into(), MidiController::PitchBend => "pitch_bend".into() }
    }
}

impl MidiController {
    pub(super) fn number(self) -> u32 {
        match self { Self::Cc(n) => n.into(), Self::Program => 0x1001, Self::PitchBend => 0x1005 }
    }

    pub(super) fn label(self) -> String {
        match self {
            Self::Cc(1) => "CC1 调制".into(),
            Self::Cc(11) => "CC11 表情".into(),
            Self::Cc(64) => "CC64 延音踏板".into(),
            Self::Cc(67) => "CC67 弱音踏板".into(),
            Self::Cc(n) => format!("CC{n}"),
            Self::Program => "音色切换".into(),
            Self::PitchBend => "弯音".into(),
        }
    }

    fn max(self) -> u32 {
        match self {
            Self::PitchBend => 16_383,
            _ => 127,
        }
    }
}

#[derive(schemars::JsonSchema, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MidiControlPoint {
    pub tick: u32,
    pub value: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MidiControlEvent {
    pub tick: u32,
    pub controller: MidiController,
    pub value: u32,
}

impl MidiControlEvent {
    pub(super) fn bend_range(tick:u32,semitones:u8,cents:u8)->[Self;6]{
        [(101,0),(100,0),(6,semitones),(38,cents),(101,127),(100,127)]
            .map(|(cc,value)|Self{tick,controller:MidiController::Cc(cc),value:value.into()})
    }
}

impl MidiController {
    pub(super) fn ordered(self) -> bool {
        matches!(self, Self::Cc(0 | 32) | Self::Program) || self.parameter_message()
    }

    pub(super) fn parameter_message(self) -> bool {
        matches!(self, Self::Cc(6 | 38 | 96..=101))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pattern {
    pub id: u32,
    pub length: u32,
    pub notes: Vec<Note>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_grid: Option<super::agent_tools::sequencer::GridBinding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub midi_chain: Vec<super::midi_chain::Stage>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub midi_controls: Vec<MidiControlEvent>,
    #[serde(default,skip_serializing_if="BTreeMap::is_empty")]
    pub expression:BTreeMap<u32,super::mpe::Expression>,
}

#[derive(schemars::JsonSchema, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimingChange {
    #[serde(alias = "startBar")]
    pub start_bar: u32,
    #[serde(alias = "bpmTenths")]
    pub bpm_tenths: u32,
    #[serde(alias = "timeSigNum")]
    pub time_sig_num: u32,
    #[serde(alias = "timeSigDen")]
    pub time_sig_den: u32,
}

#[repr(C)]
#[derive(schemars::JsonSchema, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimingPoint {
    pub tick: u32,
    pub micros_per_quarter: u32,
    pub time_sig_num: u32,
    pub time_sig_den: u32,
}

#[derive(schemars::JsonSchema, Deserialize)]
pub struct TimingInput {
    tick: u32,
    #[serde(alias = "bpmTenths")]
    bpm_tenths: u32,
    #[serde(alias = "microsPerQuarter")]
    micros_per_quarter: Option<u32>,
    #[serde(alias = "timeSigNum")]
    time_sig_num: u32,
    #[serde(alias = "timeSigDen")]
    time_sig_den: u32,
}

impl TimingInput {
    pub(super) fn point(self) -> Result<TimingPoint> {
        ensure((200..=3000).contains(&self.bpm_tenths), "速度须在 20–300 BPM 内")?;
        Ok(TimingPoint {
            tick: self.tick,
            micros_per_quarter: self.micros_per_quarter.filter(|&value| bpm_at(value) == self.bpm_tenths)
                .unwrap_or_else(|| micros_at(self.bpm_tenths)),
            time_sig_num: self.time_sig_num, time_sig_den: self.time_sig_den,
        })
    }
}

pub(super) fn micros_at(bpm_tenths: u32) -> u32 {
    let bpm = bpm_tenths.max(1);
    (600_000_000 + bpm / 2) / bpm
}

pub(super) fn bpm_at(micros: u32) -> u32 {
    (600_000_000 + micros / 2) / micros.max(1)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Song {
    schema: u32,
    #[serde(default, skip_serializing_if="super::arrangement_edit::Layout::is_empty")]
    pub(super) layout: super::arrangement_edit::Layout,
    #[serde(default, skip_serializing_if="Vec::is_empty")]
    pub(super) fader_links: Vec<Vec<u32>>,
    #[serde(default)]
    pub(super) assets: Vec<super::project_assets::AssetRef>,
    pub revision: u32,
    pub next_id: u32,
    pub tracks: Vec<Track>,
    #[serde(default = "default_bpm")]
    pub bpm_tenths: u32,
    #[serde(default = "default_meter")]
    pub time_sig_num: u32,
    #[serde(default = "default_meter")]
    pub time_sig_den: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) micros_per_quarter: Option<u32>,
    #[serde(default, skip_serializing_if = "<[TimingPoint]>::is_empty")]
    pub(super) timing_points: std::sync::Arc<[TimingPoint]>,
    #[serde(default)]
    pub key_signature: Option<String>,
    #[serde(default)]
    pub sections: Vec<Section>,
    #[serde(default)]
    pub memory: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub creative_rules: Vec<super::direction::Rule>,
    #[serde(default)]
    pub master_db: i32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub master_effects: Vec<TrackEffect>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub master_parameters: Vec<PluginParameterValue>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub master_automation: Vec<AutomationLane>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub master_mix_automation: Vec<MixAutomationLane>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub master_detached_automation: Vec<MixAutomationLane>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) automation_clips: Vec<super::mix_recipe::AutomationClip>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    agent_locked_clips: BTreeSet<u32>,
    // 历史、候选和桌面读视图共享不可变乐句，写入统一经 editable_pattern 分离。
    pub(super) patterns: Vec<Arc<Pattern>>,
}

#[derive(Default)]
pub(super) struct ProjectHistory {
    pub portable:bool,
    pub undo: Vec<(Song, String)>,
    pub redo: Vec<(Song, String)>,
}

// 两栈各自从完整快照开始。仅引用上一项同位置、同 ID、内容完全一致的对象。
// 乐句直接写入输出流，避免先为历史里的每个音符分配 JSON 对象。
#[derive(Serialize)]
#[serde(untagged)]
enum StoredPattern<'a> { Prior(u32), Full(&'a Pattern) }

#[derive(Serialize)]
struct HistoryRow<'a> {
    #[serde(flatten)]
    header:serde_json::Value,
    patterns:Vec<StoredPattern<'a>>,
}

#[derive(Serialize)]
struct StoredHistory<'a>{
    undo:Vec<(HistoryRow<'a>, &'a str)>,
    redo:Vec<(HistoryRow<'a>, &'a str)>,
}

impl ProjectHistory {
    const REFERENCE_BYTES: usize = 512 * 1024 * 1024;

    // 轨道会深复制，按完整字节扣减。乐句只克隆 Arc，按实际引用占用扣减。
    fn pattern_cost(_: &Arc<Pattern>, _: &mut Option<usize>) -> Result<usize> {
        Ok(std::mem::size_of::<Arc<Pattern>>())
    }

    fn reference_len<T: Serialize>(item: &T, size: &mut Option<usize>) -> Result<usize> {
        if let Some(n) = *size { return Ok(n); }
        let n = serde_json::to_vec(item)?.len();
        *size = Some(n);
        Ok(n)
    }

    pub(super) fn write<'a>(out: impl std::io::Write, song:&Song, portable:bool, undo:Vec<(&'a Song,&'a str)>,redo:Vec<(&'a Song,&'a str)>)->Result<()> {
        #[derive(Serialize)]
        struct File<'a>{
            #[serde(flatten)]
            header:serde_json::Value,
            patterns:&'a [Arc<Pattern>],
            history:StoredHistory<'a>,
        }
        let mut head=song.clone();
        head.patterns.clear();
        let mut header=serde_json::to_value(head)?;
        header.as_object_mut().unwrap().remove("patterns");
        header["schema"]=FILE_SCHEMA.into();
        if portable {header["portable_plugins"]=true.into();}
        let mut history=Self::encode(undo,redo,&song.patterns)?;
        super::plugin_states::pack(&mut header, history.undo.iter_mut().chain(&mut history.redo).map(|(row,_)|&mut row.header))?;
        serde_json::to_writer(out,&File{header,patterns:&song.patterns,history})?;
        Ok(())
    }

    fn encode<'a>(undo: Vec<(&'a Song, &'a str)>, redo: Vec<(&'a Song, &'a str)>, head:&[Arc<Pattern>]) -> Result<StoredHistory<'a>> {
        use serde_json::{Value, to_value};
        fn items<'a,T: Eq + Serialize, O>(now: &'a [T], prev: &[T], emit: impl Fn(&'a T,bool)->Result<O>, remaining: &mut usize, sizes: &mut Vec<Option<usize>>, cost:fn(&T,&mut Option<usize>)->Result<usize>) -> Result<Vec<O>> {
            sizes.resize(now.len(), None);
            let mut values = Vec::with_capacity(now.len());
            for (i, item) in now.iter().enumerate() {
                if prev.get(i) == Some(item) && *remaining > 0
                    && let Some(left) = remaining.checked_sub(cost(item, &mut sizes[i])?) {
                    *remaining = left;
                    values.push(emit(item,true)?);
                } else {
                    sizes[i] = None;
                    values.push(emit(item,false)?);
                }
            }
            Ok(values)
        }
        fn stack<'a>(entries: Vec<(&'a Song, &'a str)>, remaining: &mut usize, root:&[Arc<Pattern>]) -> Result<Vec<(HistoryRow<'a>,&'a str)>> {
            let (mut tracks, mut patterns) = (Vec::new(), Vec::new());
            let mut prior: Option<&Song> = None;
            let mut out = Vec::with_capacity(entries.len());
            for (song, label) in entries {
                let mut head = song.clone();
                head.tracks.clear();
                head.patterns.clear();
                let mut row = to_value(head)?;
                row.as_object_mut().unwrap().remove("patterns");
                row["tracks"] = Value::Array(items(&song.tracks, prior.map_or(&[][..], |s| &s.tracks), |t,reuse|Ok(if reuse{t.id.into()}else{to_value(t)?}), remaining, &mut tracks,ProjectHistory::reference_len)?);
                // 栈首用当前工程作乐句基准，其后仍只复用相邻快照，轨道保持自包含。
                let refs=items(&song.patterns, prior.map_or(root, |s| &s.patterns), |p,reuse|Ok(if reuse{StoredPattern::Prior(p.id)}else{StoredPattern::Full(p)}), remaining, &mut patterns,ProjectHistory::pattern_cost)?;
                out.push((HistoryRow{header:row,patterns:refs},label));
                prior = Some(song);
            }
            Ok(out)
        }
        let mut remaining = Self::REFERENCE_BYTES;
        Ok(StoredHistory{undo:stack(undo,&mut remaining,head)?,redo:stack(redo,&mut remaining,head)?})
    }

    fn decode(history: serde_json::Value,head:&[Arc<Pattern>]) -> Result<Self> {
        use serde_json::{Value, from_value};
        #[derive(Deserialize)]
        struct Stacks {
            undo: Vec<(Value, String)>,
            redo: Vec<(Value, String)>,
        }
        fn items<T: Clone + Serialize + serde::de::DeserializeOwned>(
            field: &mut Value, prev: &[T], id: impl Fn(&T) -> u32, remaining: &mut usize, sizes: &mut Vec<Option<usize>>,cost:fn(&T,&mut Option<usize>)->Result<usize>,
        ) -> Result<Vec<T>> {
            let rows = std::mem::replace(field, Value::Array(vec![]));
            let Value::Array(rows) = rows else { return Err("历史对象需要数组".into()) };
            sizes.resize(rows.len(), None);
            let mut values = Vec::with_capacity(rows.len());
            for (i, row) in rows.into_iter().enumerate() {
                if let Some(key) = row.as_u64() {
                    let old = prev.get(i).filter(|v| u64::from(id(v)) == key).ok_or("工程历史引用无效")?;
                    *remaining = remaining.checked_sub(cost(old, &mut sizes[i])?).ok_or("工程历史展开过大")?;
                    values.push(old.clone());
                } else {
                    sizes[i] = None;
                    values.push(from_value(row)?);
                }
            }
            Ok(values)
        }
        fn stack(entries: Vec<(Value, String)>, remaining: &mut usize,head:&[Arc<Pattern>]) -> Result<Vec<(Song, String)>> {
            let (mut track_sizes, mut pattern_sizes) = (Vec::new(), Vec::new());
            let mut result: Vec<(Song, String)> = Vec::with_capacity(entries.len());
            for (mut row, label) in entries {
                ensure(row.is_object(), "无效的工程历史")?;
                migrate_song(&mut row)?;
                let prior = result.last().map(|(song, _)| song);
                let tracks = items(&mut row["tracks"], prior.map_or(&[][..], |s| &s.tracks), |t| t.id, remaining, &mut track_sizes,ProjectHistory::reference_len)?;
                let patterns = items(&mut row["patterns"], prior.map_or(head, |s| &s.patterns), |p| p.id, remaining, &mut pattern_sizes,ProjectHistory::pattern_cost)?;
                let mut song: Song = from_value(row)?;
                song.tracks = tracks;
                song.patterns = patterns;
                result.push((song, label));
            }
            Ok(result)
        }
        let data: Stacks = from_value(history)?;
        // 限制不可信文件用极少的 ID 重复展开巨型插件状态。
        let mut remaining = Self::REFERENCE_BYTES;
        Ok(Self { portable:false, undo: stack(data.undo, &mut remaining,head)?, redo: stack(data.redo, &mut remaining,head)? })
    }
}

#[cfg(test)]
#[test]
fn history_reuses_only_unchanged_items_in_each_stack() -> Result<()> {
    let mut a = Song::empty();
    let id = a.add_track(BuiltinInstrument::CleanGuitar)?;
    a.apply(Change::AddClip { track: id, start: 0, length: BAR })?;
    let mut b = a.clone();
    b.tracks[0].name = "副歌".into();
    let entries = vec![(&a, "建轨"), (&b, "重命名")];
    let mut bytes=Vec::new();
    ProjectHistory::write(&mut bytes,&b,false,vec![(&a,"建轨")],vec![])?;
    let mut header:serde_json::Value=serde_json::from_slice(&bytes)?;
    assert_eq!(header["schema"],FILE_SCHEMA);
    migrate_song(&mut header)?;
    assert_eq!(header["schema"],SCHEMA);
    let mut data = serde_json::to_value(ProjectHistory::encode(entries.clone(), entries,&a.patterns)?)?;
    assert!(data["undo"][1][0]["tracks"][0].is_object());
    assert_eq!(data["undo"][1][0]["patterns"][0], a.patterns[0].id);
    assert_eq!(data["undo"][0][0]["patterns"][0],a.patterns[0].id);
    let history = ProjectHistory::decode(data.clone(),&a.patterns)?;
    assert!(Arc::ptr_eq(&a.patterns[0],&history.undo[0].0.patterns[0]));
    assert_eq!(history.undo, history.redo);
    assert_eq!(history.undo[1].0, b);
    assert!(Arc::ptr_eq(&history.undo[0].0.patterns[0], &history.undo[1].0.patterns[0]));
    let clip = b.tracks[0].clips[0].id;
    b.apply(Change::InsertNote { clip, note: Note { id: 0, pitch: 64, start: 0, length: 240, velocity: 90 } })?;
    assert!(a.patterns[0].notes.is_empty());
    let changed = serde_json::to_value(ProjectHistory::encode(vec![(&a, "甲"), (&a, "乙"), (&b, "丙"), (&b, "丁")], vec![],&b.patterns)?)?;
    assert!(changed["undo"][2][0]["patterns"][0].is_object());
    assert_eq!(ProjectHistory::decode(changed,&b.patterns)?.undo[3].0, b);
    data["redo"][0][0]["tracks"][0] = id.into();
    assert!(ProjectHistory::decode(data,&a.patterns).is_err());
    Ok(())
}

const fn default_bpm() -> u32 {
    1200
}
const fn default_meter() -> u32 {
    4
}

#[derive(schemars::JsonSchema, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteEdit {
    pub clip: u32,
    pub before: Note,
    pub after: Note,
}

#[derive(schemars::JsonSchema, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Change {
    EditRange { edit: super::arrangement_edit::RangeEdit },
    SetStepGrid { clip: u32, grid: super::agent_tools::sequencer::StepGrid },
    Batch {
        changes: Vec<Change>,
    },
    AddTrack,
    AddBus,
    AddAudioTrack,
    AddAudioClip {
        track: u32,
        clip: AudioClip,
    },
    TrimAudioClip {
        clip: u32,
        start: u32,
        end: u32,
    },
    SplitAudioClip {
        clip: u32,
        at: u32,
    },
    SetAudioClipGain { clip: u32, gain_centidb: i32 },
    SetAudioStretch { clip: u32, ticks: Option<u32>, semitones: Option<i32>,
        #[serde(default, skip_serializing_if = "Option::is_none")] tuning: Option<AudioTuning> },
    SetAudioWarp { clip: u32, markers: Vec<(u64, u32)> },
    SetAudioClipLoop { clip: u32, end: u32 },
    SetAudioClipFades {
        clip: u32,
        fade_in_ms: FadeDuration,
        fade_out_ms: FadeDuration,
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
        tap: Option<SendTap>,
    },
    SetSidechain { track: u32, effect_id: u32, sidechain: Option<Sidechain> },
    DeleteTrack {
        track: u32,
    },
    SetTrack {
        track: u32,
        name: String,
        color: u32,
        #[serde(default)]
        role: Option<TrackRole>,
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
    ResizeClip {
        clip: u32,
        length: u32,
    },
    DeleteClip {
        clip: u32,
    },
    DuplicateClip {
        clip: u32,
        #[serde(default)]
        track: Option<u32>,
        #[serde(default)]
        start: Option<u32>,
        #[serde(default)]
        shared_pattern: bool,
    },
    MoveClipToTrack {
        clip: u32,
        track: u32,
        start: u32,
    },
    SetTiming {
        bpm_tenths: u32,
        time_sig_num: u32,
        time_sig_den: u32,
    },
    SetTimingChange(Option<TimingChange>),
    SetTimingPoints(Vec<TimingPoint>),
    UpsertSection {
        section: Section,
    },
    DeleteSection {
        id: u32,
    },
    SetSectionChords {
        id: u32,
        chords: Option<String>,
    },
    SetMemory {
        key_signature: Option<String>,
        memory: Vec<String>,
    },
    SetMaster {
        db: i32,
    },
    InsertNote {
        clip: u32,
        note: Note,
    },
    EditNote(NoteEdit),
    DeleteNote {
        clip: u32,
        note: Note,
    },
    Mix {
        track: u32,
        mix: Mix,
    },
    Plugin {
        track: u32,
        instrument: bool,
        path: Option<String>,
        class_uid: Option<String>,
        #[serde(default, skip_serializing_if="Option::is_none")]
        patch: Option<(String,String)>,
    },
    SetNoteExpression { clip:u32, note:u32, #[serde(deserialize_with="Option::deserialize")] #[schemars(required,schema_with="super::mpe::nullable_schema")] expression:Option<super::mpe::Expression> },
    SetMidiControls {
        clip: u32,
        controller: MidiController,
        points: Vec<MidiControlPoint>,
    },
    ReplaceMidiControlRange {
        clip: u32,
        controller: MidiController,
        range: std::ops::Range<u32>,
        points: Vec<MidiControlPoint>,
    },
    LoadPads { track:u32, pads:Vec<(u8,DrumPad)> },
    ConfigureSample { track:u32, key:u8, frames:u64, settings:super::drum_pads::SampleSettings },
    SetInstrumentMacro { track: u32, r#macro: InstrumentMacro, value: u8 },
    SetTrackInstrument {
        track: u32,
        builtin: BuiltinInstrument,
        preset: Option<BuiltinPreset>,
    },
    SetBuiltinEffect {
        track: u32,
        effect: Option<BuiltinEffect>,
    },
    AddEffect {
        track: u32,
        source: EffectSource,
    },
    MoveEffect {
        track: u32,
        effect_id: u32,
        index: usize,
    },
    RemoveEffect {
        track: u32,
        effect_id: u32,
    },
    PluginState {
        track: u32,
        slot: u32,
        state: Option<String>,
    },
    PluginParameter {
        track: u32,
        value: PluginParameterValue,
    },
    SetAutomation {
        track: u32,
        lane: AutomationLane,
    },
    SetMixAutomation {
        track: u32,
        lane: MixAutomationLane,
    },
}

impl Song {
    pub(super) fn controller_before(&self,track:&Track,controller:MidiController,tick:u32)->Option<u32>{
        track.clips.iter().flat_map(|c| self.pattern(c).midi_controls.iter().map(move |e|(c.start+e.tick,e)))
            .filter(|(at,e)|*at<tick && e.controller==controller)
            .max_by_key(|(at,_)|*at).map(|(_,e)|e.value)
            .or(match controller {
                MidiController::PitchBend=>Some(8192),
                MidiController::Cc(64|66|67|1)=>Some(0),
                MidiController::Cc(11)=>Some(127),
                _=>None,
            })
    }

    pub(super) fn empty() -> Self {
        Self {
            schema: SCHEMA,
            layout: Default::default(),
            fader_links: Vec::new(),
            assets: Vec::new(),
            revision: 0,
            next_id: 1,
            tracks: Vec::new(),
            patterns: Vec::new(),
            bpm_tenths: default_bpm(),
            time_sig_num: default_meter(),
            time_sig_den: default_meter(),
            micros_per_quarter: None,
            timing_points: Default::default(),
            key_signature: None,
            sections: Vec::new(),
            memory: Vec::new(),
            master_db: 0,
            master_effects: Vec::new(),
            master_parameters: Vec::new(),
            master_automation: Vec::new(),
            master_mix_automation: Vec::new(),
            master_detached_automation: Vec::new(),
            automation_clips: Vec::new(),
            creative_rules: Vec::new(),
            agent_locked_clips: BTreeSet::new(),
        }
    }

    pub fn bar_ticks(&self) -> u32 {
        self.timing().bar_ticks()
    }

    pub(super) fn timing(&self) -> TimeMap {
        TimeMap {
            bpm_tenths: self.bpm_tenths,
            numerator: self.time_sig_num,
            denominator: self.time_sig_den,
            micros_per_quarter: self.micros_per_quarter.unwrap_or_else(|| micros_at(self.bpm_tenths)),
            points: self.timing_points.clone(),
        }
    }

    pub(super) fn timing_points_view(&self) -> Vec<serde_json::Value> {
        let timing = self.timing();
        timing.boundaries().map(|(boundary, bar)| {
            let point = boundary.point;
            serde_json::json!({
                "tick": point.tick, "startBar": bar,
                "milliseconds": boundary.micros_ticks as f64 / (1000.0 * f64::from(TICKS_PER_BEAT)),
                "microsPerQuarter": point.micros_per_quarter, "bpmTenths": bpm_at(point.micros_per_quarter),
                "timeSigNum": point.time_sig_num, "timeSigDen": point.time_sig_den,
            })
        }).collect()
    }

    pub(super) fn import_timing(&mut self, base: TimingPoint, points: Vec<TimingPoint>) -> Result<()> {
        self.bpm_tenths = bpm_at(base.micros_per_quarter);
        self.micros_per_quarter = Some(base.micros_per_quarter);
        self.time_sig_num = base.time_sig_num;
        self.time_sig_den = base.time_sig_den;
        self.timing_points = points.into();
        self.timing().validate()
    }

    pub(super) fn section(&self, id: u32) -> Result<&Section> {
        self.sections
            .iter()
            .find(|section| section.id == id)
            .ok_or_else(|| "该曲式段落已不在工程中".into())
    }

    pub(super) fn section_clip(
        &self,
        role: TrackRole,
        range: &std::ops::Range<u32>,
    ) -> Result<SectionClip> {
        let mut tracks = self.tracks.iter().filter(|track| track.role == Some(role));
        let first_track = tracks.next();
        let Some(first_track) = first_track else {
            return Ok(SectionClip::OnNewTrack);
        };
        let clips = std::iter::once(first_track)
            .chain(tracks.clone())
            .flat_map(|track| &track.clips);
        let mut overlapping = clips.filter(|clip| {
            clip.start < range.end && clip.start + self.pattern(clip).length > range.start
        });
        if let Some(clip) = overlapping.next() {
            ensure(
                overlapping.next().is_none()
                    && clip.start <= range.start
                    && clip.start + self.pattern(clip).length >= range.end,
                "已有片段部分重叠或有多个目标，请整理为一个覆盖段落的片段",
            )?;
            return Ok(SectionClip::Existing(clip.id));
        }
        ensure(
            tracks.next().is_none(),
            "有多条相同用途的空闲轨道，请明确目标轨道",
        )?;
        Ok(SectionClip::OnTrack(first_track.id))
    }

    pub fn bar_span(&self, range: std::ops::Range<u32>) -> String {
        super::workbench::bar_span_numbers(
            self.timing().bar_at(range.start),
            self.timing()
                .bar_at(range.end.saturating_sub(1).max(range.start)),
        )
    }

    #[cfg(barstride_local_verify)]
    pub fn open(path: &Path) -> Result<Self> {
        Ok(Self::open_project(path, false)?.0)
    }

    pub(super) fn open_project(path: &Path, require_file: bool) -> Result<(Self, ProjectHistory)> {
        match fs::File::open(path) {
            Ok(file) => {
                let mut data: serde_json::Value =
                    serde_json::from_reader(std::io::BufReader::new(file))?;
                super::plugin_states::unpack(&mut data)?;
                let stored=data.as_object_mut().and_then(|p|p.remove("history"));
                let portable=data.as_object_mut().and_then(|p|p.remove("portable_plugins"));
                migrate_song(&mut data)?;
                let song: Self = serde_json::from_value(data)?;
                song.validate()?;
                let mut history=match stored {
                    Some(rows)=>ProjectHistory::decode(rows,&song.patterns)?,
                    None=>ProjectHistory::default(),
                };
                if let Some(flag)=portable {
                    history.portable=flag.as_bool().ok_or("工程的插件隔离标识无效")?;
                }
                let mut checked=None;
                for (prior, _) in history.undo.iter().chain(&history.redo) {
                    prior.validate_against(checked)?;
                    checked=Some(prior);
                    ensure(prior.revision < song.revision, "编辑历史包含无效修订号")?;
                }
                Ok((song, history))
            }
            Err(e) if e.kind() == ErrorKind::NotFound && !require_file => {
                let legacy = path.with_extension("xml");
                if !legacy.try_exists()? {
                    return Ok((Self::empty(), ProjectHistory::default()));
                }
                let flat = LegacyProject::load(&legacy)?;
                let mut song = Self {
                    revision: flat.revision,
                    next_id: flat
                        .notes
                        .iter()
                        .map(|n| n.id)
                        .max()
                        .unwrap_or(0)
                        .checked_add(1)
                        .ok_or("标识已用尽")?,
                    ..Self::empty()
                };
                let track = song.apply(Change::AddTrack)?.ok_or("迁移未创建轨道")?;
                song.apply(Change::AddClip {
                    track,
                    start: 0,
                    length: 2 * BAR,
                })?;
                Arc::make_mut(&mut song.patterns[0]).notes = flat
                    .notes
                    .into_iter()
                    .map(|n| Note {
                        id: n.id,
                        pitch: n.pitch,
                        start: n.start,
                        length: n.length,
                        velocity: n.velocity,
                    })
                    .collect();
                song.save(path)?;
                Ok((song, ProjectHistory::default()))
            }
            Err(e) => Err(e.into()),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        write_file(path, |file| {
            serde_json::to_writer_pretty(file, self)?;
            Ok(())
        })
    }

    pub fn clip(&self, id: u32) -> Option<(&Track, &Clip)> {
        self.tracks
            .iter()
            .find_map(|t| t.clips.iter().find(|c| c.id == id).map(|c| (t, c)))
    }

    pub fn clip_agent_locked(&self, id: u32) -> bool {
        self.agent_locked_clips.contains(&id)
    }

    pub(super) fn set_clip_agent_lock(&mut self, id: u32, locked: bool) -> Result<bool> {
        ensure(self.clip(id).is_some() || self.audio_clip(id).is_some(), "未找到目标片段")?;
        Ok(if locked {
            self.agent_locked_clips.insert(id)
        } else {
            self.agent_locked_clips.remove(&id)
        })
    }

    pub(super) fn check_pitch_budget(&self, draft:&Self) -> Result<()> {
        let mut points = 0usize;
        for c in draft.tracks.iter().flat_map(|t| &t.audio_clips).filter(|c|!c.tuning.curve.is_empty()) {
            if c.id < self.next_id && self.audio_clip(c.id).is_some_and(|(_,base)|
                Arc::ptr_eq(&base.tuning.curve,&c.tuning.curve) || base.tuning.curve==c.tuning.curve) { continue; }
            points = points.saturating_add(c.tuning.curve.len());
        }
        super::tool_contract::budget("audio_pitch_points",0,points,super::tool_contract::MAX_BATCH_ITEMS)
    }

    pub(super) fn check_candidate_protection(&self, draft: &Self) -> Result<()> {
        // 所有候选共用同一条边界。锁定片段也保护其所在轨道的整轨发声设置。
        for a in &self.tracks{
            if !a.clips.iter().any(|c|self.clip_agent_locked(c.id)) && !a.audio_clips.iter().any(|c|self.clip_agent_locked(c.id)){continue;}
            let b=draft.tracks.iter().find(|t|t.id==a.id).ok_or("不能移除含锁定片段的轨道")?;
            ensure(a.mix==b.mix && a.mix_automation==b.mix_automation && a.automation==b.automation
                && a.effects==b.effects && a.output_bus==b.output_bus && a.sends==b.sends
                && a.instrument==b.instrument && a.instrument_uid==b.instrument_uid && a.instrument_state==b.instrument_state
                && a.plugin_parameters==b.plugin_parameters && a.builtin_instrument==b.builtin_instrument
                && a.builtin_preset==b.builtin_preset && a.instrument_macros==b.instrument_macros
                && a.user_sfz==b.user_sfz && a.drum_pads==b.drum_pads && a.midi_channel==b.midi_channel
                && a.articulations==b.articulations && a.frozen==b.frozen,
                &format!("轨道 #{} 含锁定片段，请先解锁再更改整轨音色、路由或混音",a.id))?;
        }
        for id in &self.agent_locked_clips {
            if let Some((track, original)) = self.audio_clip(*id) {
                ensure(draft.audio_clip(*id).is_some_and(|(t, c)| t.id == track.id && c == original && t.mix_automation == track.mix_automation),
                    &format!("音频片段 #{id} 已锁定 Agent 编辑"))?;
                continue;
            }
            let (track, original) = self.clip(*id).expect("工程保护引用已验证");
            let preserved = draft.clip(*id).is_some_and(|(target, edited)| {
                target.id == track.id
                    && edited == original
                    && draft.pattern(edited) == self.pattern(original)
            });
            if !preserved {
                return Err(format!("片段 #{id} 已锁定 Agent 编辑").into());
            }
        }
        super::direction::check(self, draft)
    }

    pub fn pattern(&self, clip: &Clip) -> &Pattern {
        self.patterns
            .iter()
            .find(|p| p.id == clip.pattern)
            .expect("工程已验证")
    }

    pub fn end(&self) -> u32 {
        self.tracks
            .iter()
            .flat_map(|t| &t.clips)
            .map(|c| c.start + self.pattern(c).length)
            .chain(
                self.tracks
                    .iter()
                    .flat_map(|t| &t.audio_clips)
                    .map(|c| c.start + c.length(&self.timing()) as u32),
            )
            .max()
            .unwrap_or(0)
    }

    pub(super) fn set_freeze(&mut self, track: u32, frozen: Option<FrozenTrack>) -> Result<()> {
        let frozen = if let Some(mut frozen) = frozen {
            frozen.audio.id = self.allocate()?;
            Some(frozen)
        } else {
            None
        };
        self.track_mut(track)?.frozen = frozen;
        Ok(())
    }

    pub(super) fn invalidate_freezes(&mut self, before: &Self) {
        if !self.tracks.iter().any(|track| track.frozen.is_some()) {
            return;
        }
        let timing_changed = self.timing() != before.timing();
        let end = self.end();
        let invalid: Vec<_> = self
            .tracks
            .iter()
            .enumerate()
            .filter_map(|(index, track)| {
                let frozen = track.frozen.as_ref()?;
                let prior = before.tracks.iter().find(|prior| prior.id == track.id)?;
                if prior.frozen.as_ref() != Some(frozen) {
                    return None;
                }
                (timing_changed
                    || end > frozen.through
                    || track.midi_channel != prior.midi_channel
                    || track.clips != prior.clips
                    || track.audio_clips != prior.audio_clips
                    || track.instrument != prior.instrument || track.instrument_uid != prior.instrument_uid
                    || track.drum_pads != prior.drum_pads
                    || track.user_sfz != prior.user_sfz
                    || track.instrument_state != prior.instrument_state
                    || track.builtin_instrument != prior.builtin_instrument
                    || track.builtin_preset != prior.builtin_preset
                    || track.instrument_macros != prior.instrument_macros
                    || track.requires_live_effects()
                    || track.effects != prior.effects
                    || track.plugin_parameters != prior.plugin_parameters
                    || track.automation != prior.automation
                    || !track.mix_automation.iter().filter(|lane| lane.target.pre_fader())
                        .eq(prior.mix_automation.iter().filter(|lane| lane.target.pre_fader()))
                    || track
                        .clips
                        .iter()
                        .any(|clip| self.pattern(clip) != before.pattern(clip)))
                .then_some(index)
            })
            .collect();
        for index in invalid {
            self.tracks[index].frozen = None;
        }
    }

    pub fn audio_clip(&self, id: u32) -> Option<(&Track, &AudioClip)> {
        self.tracks.iter().find_map(|track| {
            track
                .audio_clips
                .iter()
                .find(|clip| clip.id == id)
                .map(|clip| (track, clip))
        })
    }

    pub(super) fn audio_clip_mut(&mut self, id: u32) -> Option<&mut AudioClip> {
        self.tracks
            .iter_mut()
            .flat_map(|track| &mut track.audio_clips)
            .find(|clip| clip.id == id)
    }

    pub fn has_note(&self, clip: u32, note: Note) -> bool {
        self.clip(clip)
            .is_some_and(|(_, c)| self.pattern(c).notes.contains(&note))
    }

    pub fn shared_pattern(&self, clip: &Clip) -> bool {
        self.tracks
            .iter()
            .flat_map(|t| &t.clips)
            .filter(|c| c.pattern == clip.pattern)
            .take(2)
            .count()
            > 1
    }

    pub(super) fn collect_patterns(&mut self) {
        let used: HashSet<_> = self
            .tracks
            .iter()
            .flat_map(|track| &track.clips)
            .map(|clip| clip.pattern)
            .collect();
        self.patterns.retain(|pattern| used.contains(&pattern.id));
    }

    pub(super) fn allocate(&mut self) -> Result<u32> {
        let id = self.next_id;
        self.next_id = id.checked_add(1).ok_or("标识已用尽")?;
        Ok(id)
    }

    pub(super) fn track_mut(&mut self, id: u32) -> Result<&mut Track> {
        self.tracks
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| "未找到目标轨道".into())
    }

    pub(super) fn add_track(&mut self, builtin_instrument: BuiltinInstrument) -> Result<u32> {
        let id = self.allocate()?;
        self.tracks.push(Track {
            id,
            kind: TrackKind::Midi,
            midi_channel: None,
            articulations: Default::default(),
            audio_clips: Vec::new(),
            frozen: None,
            output_bus: None,
            sends: Vec::new(),
            name: String::new(),
            color: 0,
            role: None,
            clips: Vec::new(),
            mix: Mix::default(),
            builtin_instrument,
            builtin_preset: None,
            instrument_macros: Default::default(),
            instrument: None,
            instrument_uid: None,
            drum_pads: Default::default(),
            user_sfz: None,
            effects: Vec::new(),
            instrument_state: None,
            plugin_parameters: Vec::new(),
            automation: Vec::new(),
            mix_automation: Vec::new(),
            detached_automation: Vec::new(),
        });
        Ok(id)
    }

    pub(super) fn editable_pattern(&mut self, clip: u32) -> Result<&mut Pattern> {
        let (_, c) = self.clip(clip).ok_or("未找到目标片段")?;
        let pattern = c.pattern;
        let index = self
            .patterns
            .iter()
            .position(|p| p.id == pattern)
            .ok_or("未找到目标乐句")?;
        let shared = self.shared_pattern(c);
        if shared {
            let id = self.allocate()?;
            let mut copy = (*self.patterns[index]).clone();
            copy.id = id;
            self.patterns.push(Arc::new(copy));
            for c in self
                .tracks
                .iter_mut()
                .flat_map(|t| &mut t.clips)
                .filter(|c| c.id == clip)
            {
                c.pattern = id;
            }
            return Ok(Arc::make_mut(self.patterns.last_mut().expect("乐句已分离")));
        }
        Ok(Arc::make_mut(&mut self.patterns[index]))
    }

    pub(super) fn set_audio_stretch(&mut self, id: u32, beats: Option<f64>, semitones: i32, tuning: Option<AudioTuning>) -> Result<()> {
        let end = self.timing().end_tick();
        let target = self.audio_clip_mut(id).ok_or("未找到音频片段")?;
        tuning.as_ref().unwrap_or(&target.tuning).validate(semitones, target.source_frames)?;
        target.stretch_ticks = beats.map(|beats| {
            let ticks = (beats * f64::from(TICKS_PER_BEAT)).round();
            ensure(ticks.is_finite() && (1.0..=f64::from(end.saturating_sub(target.start))).contains(&ticks), "原始拍数超出工程范围")?;
            Ok::<_, Box<dyn std::error::Error>>(ticks as u32)
        }).transpose()?;
        target.semitones = semitones;
        if let Some(tuning) = tuning { target.tuning = tuning; }
        if target.stretch_ticks.is_some() { target.start_remainder = 0; }
        Ok(())
    }

    pub(super) fn clone_track(&mut self, id: u32) -> Result<u32> {
        let index = self.tracks.iter().position(|track| track.id == id).ok_or("未找到轨道")?;
        let mut track = self.tracks[index].clone();
        track.id = self.allocate()?;
        track.name = format!("{} 副本", track.name.chars().take(60).collect::<String>()).trim().to_owned();
        track.frozen = None;
        track.mix.solo = false;
        let mut patterns = std::collections::HashMap::new();
        for clip in &mut track.clips {
            clip.id = self.allocate()?;
            let pattern_id = if let Some(&copy) = patterns.get(&clip.pattern) { copy } else {
                let mut pattern = self.pattern(clip).clone();
                pattern.id = self.allocate()?;
                let mut expression=std::mem::take(&mut pattern.expression);
                let mut remap = BTreeMap::new();
                for note in &mut pattern.notes {
                    let curve=expression.remove(&note.id);
                    let old = note.id;
                    note.id=self.allocate()?;
                    if pattern.step_grid.is_some() { remap.insert(old, note.id); }
                    if let Some(curve)=curve {pattern.expression.insert(note.id,curve);}
                }
                if let Some(binding) = &mut pattern.step_grid {
                    for id in &mut binding.ids { *id = remap.get(id).copied().unwrap_or(0); }
                }
                let copy = pattern.id;
                patterns.insert(clip.pattern, copy);
                self.patterns.push(Arc::new(pattern));
                copy
            };
            clip.pattern = pattern_id;
        }
        for clip in &mut track.audio_clips { clip.id = self.allocate()?; }
        for effect in &mut track.effects {
            let old = effect.id;
            effect.id = self.allocate()?;
            for parameter in &mut track.plugin_parameters {
                if parameter.effect_id == Some(old) { parameter.effect_id = Some(effect.id); }
            }
            for lane in &mut track.automation {
                if lane.effect_id == Some(old) { lane.effect_id = Some(effect.id); }
            }
            for lane in &mut track.mix_automation {
                if lane.target == (ParamTarget::Bypass { effect_id: old }) {
                    lane.target = ParamTarget::Bypass { effect_id: effect.id };
                }
            }
        }
        let result = track.id;
        self.tracks.insert(index + 1, track);
        Ok(result)
    }

    pub(super) fn apply_template(&mut self, template: &str) -> Result<u32> {
        ensure(self.tracks.is_empty() && self.sections.is_empty(), "请在空工程中套用曲风模板")?;
        use BuiltinInstrument::*;
        use BuiltinPreset::*;
        use TrackRole::*;
        let (bpm_tenths, tracks) = match template {
            "acoustic" => (1060, [("原声钢琴", Piano, None, Chords), ("古典吉他", ClassicalGuitar, None, Lead),
                ("指弹贝斯", ElectricBass, None, Bass), ("原声鼓", AcousticDrums, None, Drums)]),
            "synth_pop" => (1200, [("合成器主奏", Synth, Some(BrightLead), Lead), ("合成器铺底", Synth, Some(WarmPad), Pad),
                ("合成贝斯", Synth, Some(SubBass), Bass), ("电子鼓", DrumKit, None, Drums)]),
            "band" => (1140, [("过载吉他", DriveGuitar, None, Lead), ("清音吉他", CleanGuitar, None, Chords),
                ("电贝斯", ElectricBass, None, Bass), ("原声鼓", AcousticDrums, None, Drums)]),
            "cinematic" => (880, [("独奏小提琴", SoloViolin, None, Lead), ("弦乐组", Ensemble, None, Pad),
                ("大提琴组", Celli, None, Bass), ("竖琴", Harp, None, Chords)]),
            "lo_fi" => (820, [("电钢琴", Synth, Some(ElectricKeys), Chords), ("拨弦", Synth, Some(SoftPluck), Lead),
                ("柔和贝斯", Synth, Some(SubBass), Bass), ("节奏鼓", DrumKit, None, Drums)]),
            _ => return Err("未找到曲风模板".into()),
        };
        self.bpm_tenths = bpm_tenths;
        self.micros_per_quarter = None;
        let mut first = 0;
        for (color, (name, builtin, preset, role)) in tracks.into_iter().enumerate() {
            let id = self.add_track(builtin)?;
            if first == 0 { first = id; }
            let track = self.track_mut(id)?;
            track.builtin_preset = preset;
            track.name = name.into();
            track.color = color as u32;
            track.role = Some(role);
        }
        Ok(first)
    }

    pub(super) fn add_midi_take(
        &mut self, track: u32, start: u32, length: u32,
        mut notes: Vec<Note>, mut controls: Vec<MidiControlEvent>,
    ) -> Result<u32> {
        let target = self.track_mut(track)?;
        ensure(target.kind == TrackKind::Midi && target.frozen.is_none(), "请选择未冻结的 MIDI 轨")?;
        ensure(length > 0 && start.checked_add(length).is_some_and(|end| end <= self.timing().end_tick()), "MIDI 片段超出时间轴")?;
        let clip = self.allocate()?;
        let pattern = self.allocate()?;
        for note in &mut notes {
            note.id = self.allocate()?;
        }
        // Bank / Program 和 RPN / NRPN 依靠同刻的选择、数据和复位顺序，普通曲线只保留末值。
        controls.sort_by_key(|event| event.tick);
        controls.reverse();
        let mut seen = std::collections::HashSet::new();
        controls.retain(|e| e.controller.ordered() || seen.insert((e.tick, e.controller)));
        controls.reverse();
        self.patterns.push(Arc::new(Pattern { id: pattern, length, notes, step_grid: None, midi_chain:vec![], midi_controls: controls, expression:Default::default() }));
        self.track_mut(track)?.clips.push(Clip { id: clip, start, pattern });
        Ok(clip)
    }

    fn effects_mut(&mut self, track: u32) -> Result<&mut Vec<TrackEffect>> {
        if track == 0 {
            return Ok(&mut self.master_effects);
        }
        Ok(&mut self.track_mut(track)?.effects)
    }

    pub fn apply(&mut self, edit: Change) -> Result<Option<u32>> {
        match edit {
            Change::EditRange { edit } => { edit.apply(self)?; Ok(None) }
            Change::SetStepGrid { clip, grid } => { grid.write(self, clip)?; Ok(None) }
            Change::Batch { changes } => {
                ensure(!changes.is_empty(), "改动组为空")?;
                let mut draft = self.clone();
                let mut last = None;
                for change in changes {
                    last = draft.apply(change)?.or(last);
                }
                draft.validate()?;
                *self = draft;
                Ok(last)
            }
            Change::AddTrack => self.add_track(BuiltinInstrument::Synth).map(Some),
            Change::AddBus => {
                let id = self.add_track(BuiltinInstrument::Synth)?;
                let bus = self.track_mut(id)?;
                bus.kind = TrackKind::Bus;
                bus.mix.db = 0;
                Ok(Some(id))
            }
            Change::AddAudioTrack => {
                let id = self.add_track(BuiltinInstrument::Synth)?;
                let track = self.track_mut(id)?;
                track.kind = TrackKind::Audio;
                track.mix.db = 0;
                Ok(Some(id))
            }
            Change::AddAudioClip { track, mut clip } => {
                ensure(
                    self.track_mut(track)?.kind == TrackKind::Audio,
                    "请选择音频轨",
                )?;
                clip.id = self.allocate()?;
                let id = clip.id;
                self.track_mut(track)?.audio_clips.push(clip);
                Ok(Some(id))
            }
            Change::TrimAudioClip { clip, start, end } => {
                let timing = self.timing();
                self.audio_clip_mut(clip).ok_or("未找到音频片段")?.trim(start,end,&timing)?;
                Ok(None)
            }
            Change::SplitAudioClip { clip, at } => {
                let timing = self.timing();
                let (track, original) = self.audio_clip(clip).ok_or("未找到音频片段")?;
                ensure(
                    at > original.start
                        && u64::from(at) < u64::from(original.start) + original.length(&timing),
                    "拆分位置须在音频片段内部",
                )?;
                if original.loop_ticks.is_some() {
                    let track = track.id;
                    let mut right = original.clone();
                    let end = original.start + original.length(&timing) as u32;
                    right.fade_in_ms = FadeDuration::default();
                    right.trim_loop(at, end, &timing);
                    right.id = self.allocate()?;
                    let id = right.id;
                    let left = self.audio_clip_mut(clip).expect("音频片段已存在");
                    left.loop_ticks = Some(at - left.start);
                    left.fade_out_ms = FadeDuration::default();
                    left.fit_fades(left.max_output_fade_ns(&timing));
                    self.track_mut(track)?.audio_clips.push(right);
                    return Ok(Some(id));
                }
                let left_frames = if original.stretch_ticks.is_some() { original.frames_at(at, &timing) }
                    else { (original.units_until(at, &timing) / timing.frame_units()) as u64 };
                ensure(
                    left_frames > 0 && left_frames < original.frames,
                    "拆分后两段都须包含采样",
                )?;
                let track = track.id;
                let mut right = original.clone();
                right.id = self.allocate()?;
                right.crop_warp(at - right.start, u32::MAX);
                right.advance_start(at, left_frames, &timing);
                right.fade_in_ms = FadeDuration::default();
                right.fit_fades(right.max_output_fade_ns(&timing));
                let left = self.audio_clip_mut(clip).expect("音频片段已存在");
                left.crop_warp(0, at - left.start);
                left.retain_frames(left_frames);
                if left.stretch_ticks.is_some() { left.stretch_ticks = Some(at - left.start); }
                left.fade_out_ms = FadeDuration::default();
                left.fit_fades(left.max_output_fade_ns(&timing));
                let id = right.id;
                self.track_mut(track)?.audio_clips.push(right);
                Ok(Some(id))
            }
            Change::SetTrackOutput { track, bus } => {
                ensure(
                    bus.is_none_or(|id| {
                        self.tracks
                            .iter()
                            .any(|target| target.id == id && target.kind == TrackKind::Bus)
                    }),
                    "未找到目标 Bus",
                )?;
                if let Some(target) = bus {
                    self.check_connection(track, target)?;
                }
                self.track_mut(track)?.output_bus = bus;
                Ok(None)
            }
            Change::SetAudioClipLoop { clip, end } => {
                let timing = self.timing();
                let target = self.audio_clip_mut(clip).ok_or("未找到音频片段")?;
                let cycle = target.cycle_length(&timing) as u32;
                ensure(end > target.start && end <= timing.end_tick(), "循环范围超出时间轴")?;
                let length = end - target.start;
                if target.loop_ticks.is_none() && length < cycle {
                    let start = target.start;
                    return self.apply(Change::TrimAudioClip { clip, start, end });
                }
                target.loop_ticks = (length != cycle || target.loop_phase_frames != 0).then_some(length);
                target.fit_fades(target.max_output_fade_ns(&timing));
                Ok(None)
            }
            Change::SetAudioWarp { clip, markers } => {
                let timing = self.timing();
                let (track, _) = self.audio_clip(clip).ok_or("未找到音频片段")?;
                ensure(track.frozen.is_none(), "请先解冻轨道")?;
                let target = self.audio_clip_mut(clip).ok_or("未找到音频片段")?;
                ensure(target.loop_ticks.is_none(), "先在单周期上设置锚点，再扩展循环")?;
                if !markers.is_empty() && target.stretch_ticks.is_none() {
                    target.stretch_ticks = Some(target.length(&timing) as u32);
                    target.start_remainder = 0;
                }
                target.warp = markers;
                target.validate_warp()?;
                super::engine::Engine::validate_stretch(target, &timing)?;
                Ok(Some(clip))
            }
            Change::SetAudioStretch { clip, ticks, semitones, tuning } => {
                let current = self.audio_clip(clip).ok_or("未找到音频片段")?.1;
                let beats = ticks.or(current.stretch_ticks).map(|n| f64::from(n) / f64::from(TICKS_PER_BEAT));
                self.set_audio_stretch(clip, beats, semitones.unwrap_or(current.semitones), tuning)?;
                Ok(Some(clip))
            }
            Change::SetAudioClipGain { clip, gain_centidb } => {
                ensure((-10_000..=2_400).contains(&gain_centidb), "片段增益须在 -100 至 +24 dB 范围内")?;
                self.audio_clip_mut(clip).ok_or("未找到音频片段")?.gain_centidb = gain_centidb;
                Ok(None)
            }
            Change::SetAudioClipFades {
                clip,
                fade_in_ms,
                fade_out_ms,
            } => {
                let timing = self.timing();
                let target = self.audio_clip_mut(clip).ok_or("未找到音频片段")?;
                ensure(
                    u128::from(fade_in_ms.0) + u128::from(fade_out_ms.0)
                        <= u128::from(target.max_output_fade_ns(&timing)),
                    "淡入和淡出总时长不能超过片段时长",
                )?;
                target.fade_in_ms = fade_in_ms;
                target.fade_out_ms = fade_out_ms;
                Ok(None)
            }
            Change::CrossfadeAudioClips { left, right } => {
                let (left_track, earlier) = self.audio_clip(left).ok_or("未找到前段音频")?;
                let (right_track, later) = self.audio_clip(right).ok_or("未找到后段音频")?;
                ensure(
                    left_track.id == right_track.id,
                    "请选择同一音频轨上的两个片段",
                )?;
                let timing = self.timing();
                let left_rate = i128::from(earlier.sample_rate);
                let right_rate = i128::from(later.sample_rate);
                // 使用共同分母比较时间，避免相邻片段因浮点误差被判为重叠。
                let left_start = earlier.clock_start(&timing) * right_rate;
                let left_end = earlier.clock_end(&timing) * right_rate;
                let right_start = later.clock_start(&timing) * left_rate;
                let right_end = later.clock_end(&timing) * left_rate;
                ensure(
                    left_start < right_start && right_start < left_end && left_end < right_end,
                    "交叉淡化需要前段尾部与后段头部重叠",
                )?;
                let denominator = left_rate * right_rate * timing.frame_units();
                let nanos = ((left_end - right_start) * 1_000_000_000 / denominator) as u64;
                ensure(nanos > 0, "重叠时间过短")?;
                let earlier = self.audio_clip_mut(left).expect("前段音频已存在");
                earlier.fade_out_ms = FadeDuration(nanos);
                earlier.fade_in_ms.0 = earlier.fade_in_ms.0.min(earlier.max_output_fade_ns(&timing).saturating_sub(nanos));
                let later = self.audio_clip_mut(right).expect("后段音频已存在");
                later.fade_in_ms = FadeDuration(nanos);
                later.fade_out_ms.0 = later.fade_out_ms.0.min(later.max_output_fade_ns(&timing).saturating_sub(nanos));
                Ok(None)
            }
            Change::SetSidechain { track, effect_id, sidechain } => {
                if let Some(link) = sidechain {
                    self.check_connection(link.source, track)?;
                }
                let effect = self.effects_mut(track)?.iter_mut().find(|effect| effect.id == effect_id)
                    .ok_or("未找到侧链目标效果器")?;
                if let Some(link) = sidechain { effect.validate_sidechain(link)?; }
                effect.sidechain = sidechain;
                Ok(None)
            }
            Change::SetTrackSend { track, bus, db, tap } => {
                ensure(
                    self.tracks
                        .iter()
                        .any(|target| target.id == bus && target.kind == TrackKind::Bus),
                    "未找到目标 Bus",
                )?;
                ensure(
                    db.is_none_or(|db| (-60..=6).contains(&db)),
                    "发送音量须在 -60 至 +6 dB 范围内",
                )?;
                if db.is_some() { self.check_connection(track, bus)?; }
                let track = self.track_mut(track)?;
                match db {
                    Some(db) => match track.sends.iter_mut().find(|send| send.bus == bus) {
                        Some(send) => {
                            send.db = db;
                            if let Some(tap) = tap { send.tap = tap; }
                        }
                        None => track.sends.push(TrackSend { bus, db, tap: tap.unwrap_or_default() }),
                    },
                    None => {
                        track.sends.retain(|send| send.bus != bus);
                        track.detach_send(bus);
                    }
                }
                Ok(None)
            }
            Change::DeleteTrack { track } => {
                let index = self
                    .tracks
                    .iter()
                    .position(|item| item.id == track)
                    .ok_or("未找到目标轨道")?;
                let removed = self.tracks.remove(index);
                self.layout.remove_track(track);
                self.fader_links.retain_mut(|ids| {
                    ids.retain(|&id| id != track);
                    ids.len() >= 2
                });
                for clip in removed.audio_clips {
                    self.layout.remove_clip(clip.id);
                    self.agent_locked_clips.remove(&clip.id);
                }
                for clip in removed.clips {
                    self.agent_locked_clips.remove(&clip.id);
                }
                self.creative_rules.retain(|r| r.track != track);
                self.disconnect_source(track);
                for source in &mut self.tracks {
                    if source.output_bus == Some(track) {
                        source.output_bus = None;
                    }
                    source.sends.retain(|send| send.bus != track);
                    source.detach_send(track);
                }
                self.collect_patterns();
                Ok(None)
            }
            Change::SetTrack {
                track,
                name,
                color,
                role,
            } => {
                let track = self.track_mut(track)?;
                ensure(
                    track.kind == TrackKind::Midi || role.is_none(),
                    "请选择 MIDI 轨道设置用途",
                )?;
                track.name = name.trim().to_owned();
                track.color = color;
                track.role = role;
                Ok(None)
            }
            Change::AddClip {
                track,
                start,
                length,
            } => {
                ensure(length > 0 && start.checked_add(length).is_some_and(|end| end <= self.timing().end_tick()),
                    "MIDI 片段超出时间轴")?;
                ensure(
                    self.track_mut(track)?.kind == TrackKind::Midi,
                    "请选择 MIDI 轨道",
                )?;
                let id = self.allocate()?;
                let pattern = self.allocate()?;
                self.track_mut(track)?
                    .clips
                    .push(Clip { id, start, pattern });
                self.patterns.push(Arc::new(Pattern {
                    id: pattern,
                    length,
                    notes: Vec::new(),
                    step_grid: None,
                    midi_chain: Vec::new(),
                    midi_controls: Vec::new(),
                    expression: Default::default(),
                }));
                Ok(Some(id))
            }
            Change::MoveClip { clip, start } => {
                if let Some(target) = self.audio_clip_mut(clip) {
                    target.start = start;
                    return Ok(Some(clip));
                }
                let track = self.clip(clip).ok_or("未找到目标片段")?.0.id;
                let c = self
                    .track_mut(track)?
                    .clips
                    .iter_mut()
                    .find(|c| c.id == clip)
                    .expect("片段已存在");
                c.start = start;
                Ok(Some(clip))
            }
            Change::ResizeClip { clip, length } => {
                let (_, target) = self.clip(clip).ok_or("未找到目标片段")?;
                let pattern = self.pattern(target);
                ensure(
                    length > 0 && length <= self.timing().end_tick().saturating_sub(target.start),
                    "片段长度超出范围",
                )?;
                ensure(
                    pattern.notes.iter().all(|n| n.start + n.length <= length),
                    "裁切会截断已有音符",
                )?;
                ensure(
                    pattern.midi_controls.iter().all(|event| event.tick < length),
                    "裁切会移除已有的 MIDI 控制点",
                )?;
                if length != pattern.length {
                    self.editable_pattern(clip)?.length = length;
                }
                Ok(Some(clip))
            }
            Change::DeleteClip { clip } => {
                if let Some(track) = self.audio_clip(clip).map(|(track, _)| track.id) {
                    self.agent_locked_clips.remove(&clip);
                    self.layout.remove_clip(clip);
                    self.track_mut(track)?
                        .audio_clips
                        .retain(|item| item.id != clip);
                    return Ok(None);
                }
                let track = self.clip(clip).ok_or("未找到目标片段")?.0.id;
                self.track_mut(track)?.clips.retain(|item| item.id != clip);
                self.agent_locked_clips.remove(&clip);
                self.collect_patterns();
                Ok(None)
            }
            Change::DuplicateClip {
                clip,
                track,
                start,
                shared_pattern,
            } => {
                let (source, original) = self.clip(clip).ok_or("未找到目标片段")?;
                let track = track.unwrap_or(source.id);
                ensure(
                    self.tracks
                        .iter()
                        .any(|item| item.id == track && item.kind == TrackKind::Midi),
                    "请选择 MIDI 轨道",
                )?;
                let pattern = self.pattern(original);
                let start = start.unwrap_or(original.start + pattern.length);
                ensure(
                    start.checked_add(pattern.length).is_some_and(|end| end <= self.timing().end_tick()),
                    "复制片段超出工程范围",
                )?;
                let mut pattern_id = pattern.id;
                let copy = (!shared_pattern).then(|| pattern.clone());
                let id = self.allocate()?;
                if let Some(mut copy) = copy {
                    pattern_id = self.allocate()?;
                    copy.id = pattern_id;
                    self.patterns.push(Arc::new(copy));
                }
                self.track_mut(track)?.clips.push(Clip { id, start, pattern: pattern_id });
                Ok(Some(id))
            }
            Change::MoveClipToTrack { clip, track, start } => {
                if let Some((owner, audio)) = self.audio_clip(clip) {
                    let from = owner.id;
                    let moved = AudioClip { start, ..audio.clone() };
                    ensure(self.track_mut(track)?.kind == TrackKind::Audio, "请选择音频轨")?;
                    self.track_mut(from)?.audio_clips.retain(|c| c.id != clip);
                    self.track_mut(track)?.audio_clips.push(moved);
                    return Ok(Some(clip));
                }
                ensure(
                    self.track_mut(track)?.kind == TrackKind::Midi,
                    "请选择 MIDI 轨道",
                )?;
                let (source, original) = self.clip(clip).ok_or("未找到目标片段")?;
                let from = source.id;
                let moved = Clip { start, ..*original };
                self.track_mut(from)?.clips.retain(|item| item.id != clip);
                self.track_mut(track)?.clips.push(moved);
                Ok(Some(clip))
            }
            Change::SetTiming {
                bpm_tenths,
                time_sig_num,
                time_sig_den,
            } => {
                TimeMap {
                    bpm_tenths,
                    numerator: time_sig_num,
                    denominator: time_sig_den,
                    micros_per_quarter: if self.bpm_tenths == bpm_tenths { self.timing().micros_per_quarter } else { micros_at(bpm_tenths) },
                    ..self.timing()
                }
                .validate()?;
                if self.bpm_tenths != bpm_tenths { self.micros_per_quarter = None; }
                self.bpm_tenths = bpm_tenths;
                self.time_sig_num = time_sig_num;
                self.time_sig_den = time_sig_den;
                Ok(None)
            }
            Change::SetTimingChange(change) => {
                let points = if let Some(change) = change {
                    ensure(change.start_bar >= 2 && (200..=3000).contains(&change.bpm_tenths), "无效的变点速度或小节")?;
                    vec![change.to_point(self.bar_ticks())]
                } else { Vec::new() };
                self.apply(Change::SetTimingPoints(points))
            }
            Change::SetTimingPoints(mut points) => {
                points.sort_by_key(|point| point.tick);
                let timing = TimeMap { points: points.into(), ..self.timing() };
                timing.validate()?;
                self.timing_points = timing.points;
                Ok(None)
            }
            Change::UpsertSection { mut section } => {
                section.name = section.name.trim().to_owned();
                if section.id == 0 {
                    section.id = self.allocate()?;
                    section.chords = None;
                    let id = section.id;
                    self.sections.push(section);
                    Ok(Some(id))
                } else {
                    let id = section.id;
                    let target = self
                        .sections
                        .iter_mut()
                        .find(|x| x.id == id)
                        .ok_or("未找到目标段落")?;
                    section.chords = target.chords.take();
                    *target = section;
                    Ok(Some(id))
                }
            }
            Change::DeleteSection { id } => {
                ensure(
                    self.sections.iter().any(|section| section.id == id),
                    "未找到目标段落",
                )?;
                self.sections.retain(|section| section.id != id);
                Ok(None)
            }
            Change::SetSectionChords { id, chords } => {
                let section = self
                    .sections
                    .iter_mut()
                    .find(|item| item.id == id)
                    .ok_or("未找到目标段落")?;
                let chords = chords
                    .as_deref()
                    .map(str::trim)
                    .filter(|text| !text.is_empty());
                if let Some(text) = chords {
                    super::music::parse_progression(text)?;
                }
                section.chords = chords.map(str::to_owned);
                Ok(None)
            }
            Change::SetMemory {
                key_signature,
                memory,
            } => {
                self.key_signature = key_signature;
                self.memory = memory;
                Ok(None)
            }
            Change::SetMaster { db } => {
                self.master_db = db;
                Ok(None)
            }
            Change::InsertNote { clip, mut note } => {
                note.id = self.allocate()?;
                self.editable_pattern(clip)?.notes.push(note);
                Ok(Some(note.id))
            }
            Change::EditNote(edit) => {
                ensure(edit.before.id == edit.after.id, "编辑必须保留音符标识")?;
                ensure(self.has_note(edit.clip, edit.before), "目标音符已修改")?;
                if edit.before != edit.after {
                    let pattern = self.editable_pattern(edit.clip)?;
                    let note = pattern
                        .notes
                        .iter_mut()
                        .find(|n| n.id == edit.before.id)
                        .expect("音符已存在");
                    if let Some(e)=pattern.expression.get_mut(&edit.before.id){e.resize(edit.before.length,edit.after.length);}
                    *note = edit.after;
                }
                Ok(Some(edit.after.id))
            }
            Change::DeleteNote { clip, note } => {
                ensure(self.has_note(clip, note), "目标音符已修改")?;
                let p=self.editable_pattern(clip)?;
                p.expression.remove(&note.id);
                p.notes.retain(|n| n.id != note.id);
                Ok(None)
            }
            Change::Mix { track, mix } => {
                self.track_mut(track)?.mix = mix;
                Ok(None)
            }
            Change::Plugin {
                track,
                instrument,
                path, class_uid, patch,
            } => {
                if !instrument {
                    return self
                        .replace_first_effect(track, path.map(|path| EffectSource::Vst3 { path, class_uid }));
                }
                let track = self.track_mut(track)?;
                ensure(track.kind == TrackKind::Midi, "Bus 使用效果链处理输入信号")?;
                if patch.is_some() || track.instrument != path || track.instrument_uid != class_uid || track.user_sfz.is_some() {
                    track.instrument_uid = class_uid;
                    track.user_sfz = None;
                    track.instrument = path;
                    track.instrument_macros.clear();
                    track.instrument_state = patch.map(|(_, state)| state);
                    track.reset_plugin_settings(0);
                }
                Ok(None)
            }
            Change::ReplaceMidiControlRange { clip, controller, range, mut points } => {
                let (_, target) = self.clip(clip).ok_or("未找到目标 MIDI 片段")?;
                let pattern = self.pattern(target);
                ensure(range.start < range.end && range.end <= pattern.length && points.iter().all(|point| range.contains(&point.tick)),
                    "MIDI 控制点超出目标小节")?;
                points.extend(pattern.midi_controls.iter().filter(|event| event.controller == controller && !range.contains(&event.tick))
                    .map(|event| MidiControlPoint { tick: event.tick, value: event.value }));
                self.apply(Change::SetMidiControls { clip, controller, points })
            }
            Change::SetNoteExpression {clip,note,expression}=>{
                let (t,c)=self.clip(clip).ok_or("请选择 MIDI 片段")?;
                ensure(t.frozen.is_none(),"请先解冻轨道")?;
                let length=self.pattern(c).notes.iter().find(|n|n.id==note).ok_or("表情目标已不存在")?.length;
                if let Some(e)=expression {
                    e.validate(length)?;
                    self.editable_pattern(clip)?.expression.insert(note,e);
                }else{
                    ensure(self.pattern(c).expression.contains_key(&note),"该音符没有逐音表情")?;
                    self.editable_pattern(clip)?.expression.remove(&note);
                }
                Ok(None)
            }
            Change::SetMidiControls { clip, controller, mut points } => {
                let (_, target) = self.clip(clip).ok_or("未找到目标 MIDI 片段")?;
                let pattern = self.pattern(target);
                if controller.parameter_message() && pattern.midi_controls.iter().any(|e|e.controller == controller || e.controller.parameter_message()) {
                    let mut ticks = pattern.midi_controls.iter().filter(|e| e.controller == controller).map(|e|e.tick);
                    let mut seen = std::collections::HashSet::new();
                    ensure(!pattern.midi_controls.iter().any(|e| matches!(e.controller, MidiController::Cc(98..=101)))
                        && ticks.all(|t| seen.insert(t)), "片段含有序参数消息，不能用单条曲线替换")?;
                }
                points.sort_unstable_by_key(|point| point.tick);
                ensure(
                    points.iter().all(|point| point.tick < pattern.length && point.value <= controller.max())
                        && points.windows(2).all(|pair| pair[0].tick != pair[1].tick),
                    "MIDI 控制点超出片段或数值范围，或存在重复位置",
                )?;
                if pattern.midi_controls.iter().filter(|e|e.controller == controller)
                    .map(|e| (e.tick,e.value)).eq(points.iter().map(|p|(p.tick,p.value))) {
                    return Ok(None);
                }
                let mut updates: std::collections::BTreeMap<_,_> = points.into_iter().map(|p|(p.tick,p.value)).collect();
                let mut controls = pattern.midi_controls.clone();
                let mut last = None;
                for e in controls.iter().filter(|e|e.controller==controller) {
                    ensure(last != Some(e.tick), "同刻有多条有序消息，请通过演奏法组编辑")?;
                    last=Some(e.tick);
                }
                controls.retain_mut(|e| {
                    if e.controller!=controller {return true;}
                    if let Some(value)=updates.remove(&e.tick) {e.value=value;true} else {false}
                });
                // 新增 Bank 必须先于该时刻已有的 Program，旧事件保持原顺序。
                let mut pending = updates;
                let mut next = Vec::with_capacity(controls.len() + pending.len());
                for event in controls {
                    if matches!(controller, MidiController::Cc(0 | 32)) && event.controller==MidiController::Program
                        && let Some(value)=pending.remove(&event.tick) {
                        next.push(MidiControlEvent{tick:event.tick,controller,value});
                    }
                    next.push(event);
                }
                next.extend(pending.into_iter().map(|(tick,value)|MidiControlEvent{tick,controller,value}));
                next.sort_by_key(|event|event.tick);
                let controls=next;
                if controls != pattern.midi_controls {
                    self.editable_pattern(clip)?.midi_controls = controls;
                }
                Ok(None)
            }
            Change::LoadPads { track, pads } => {
                ensure(!pads.is_empty() && pads.windows(2).all(|pair|pair[0].0<pair[1].0) && pads.iter().all(|(k,p)|PAD_KEYS.contains(k) && p.is_valid()), "采样映射无效")?;
                ensure(self.track_mut(track)?.frozen.is_none(),"请先解冻目标轨")?;
                self.apply(Change::SetTrackInstrument { track, builtin:BuiltinInstrument::CustomDrums, preset:None })?;
                self.track_mut(track)?.drum_pads=pads.into_iter().collect();
                Ok(None)
            }
            Change::ConfigureSample {track,key,frames,settings} => {
                let target=self.track_mut(track)?;
                ensure(target.kind == TrackKind::Midi && target.builtin_instrument == BuiltinInstrument::CustomDrums
                    && target.instrument.is_none() && target.user_sfz.is_none() && target.frozen.is_none(), "请选择未冻结的自定义采样轨")?;
                let pad=target.drum_pads.get_mut(&key).ok_or("请先载入 WAV 采样")?;
                ensure(pad.frames==0 || pad.frames==frames,"采样长度已变化，请重新载入")?;
                settings.validate(frames)?;
                pad.frames=frames;
                pad.settings=settings;
                Ok(None)
            }
            Change::SetInstrumentMacro { track, r#macro, value } => {
                let track = self.track_mut(track)?;
                ensure(instrument::supported_macro(track, r#macro) && value <= 100, "音色未提供该宏，或数值超出 0–100")?;
                if value == r#macro.default_value() {
                    track.instrument_macros.remove(&r#macro);
                } else {
                    track.instrument_macros.insert(r#macro, value);
                }
                Ok(None)
            }
            Change::SetTrackInstrument { track, builtin, preset } => {
                ensure(instrument::profile(builtin, preset).is_some(), "预设不适用于该内置乐器")?;
                let track = self.track_mut(track)?;
                ensure(track.kind == TrackKind::Midi, "只有 MIDI 轨可以更换乐器")?;
                if track.builtin_instrument != builtin || track.builtin_preset != preset || track.instrument.is_some() || track.user_sfz.is_some() {
                    track.user_sfz = None;
                    track.builtin_instrument = builtin;
                    track.builtin_preset = preset;
                    track.instrument_macros.clear();
                    track.instrument = None;
                    track.instrument_uid = None;
                    track.instrument_state = None;
                    track.reset_plugin_settings(0);
                }
                Ok(None)
            }
            Change::SetBuiltinEffect { track, effect } => self
                .replace_first_effect(track, effect.map(|effect| EffectSource::Builtin { effect })),
            Change::AddEffect { track, source } => {
                let id = self.allocate()?;
                self.effects_mut(track)?.push(TrackEffect {
                    id,
                    source,
                    sidechain: None,
                    state: None,
                });
                Ok(Some(id))
            }
            Change::MoveEffect {
                track,
                effect_id,
                index,
            } => {
                let effects = self.effects_mut(track)?;
                ensure(index < effects.len(), "效果器位置超出范围")?;
                let old = effects
                    .iter()
                    .position(|effect| effect.id == effect_id)
                    .ok_or("未找到轨道效果器")?;
                let effect = effects.remove(old);
                effects.insert(index, effect);
                Ok(None)
            }
            Change::RemoveEffect { track, effect_id } => {
                let effects = self.effects_mut(track)?;
                let index = effects.iter().position(|effect| effect.id == effect_id)
                    .ok_or("未找到效果器")?;
                effects.remove(index);
                if track == 0 {
                    self.master_parameters.retain(|value| value.effect_id != Some(effect_id));
                    detach_slot(effect_id, &mut self.master_automation, &mut self.master_mix_automation, &mut self.master_detached_automation);
                } else {
                    self.track_mut(track)?.reset_plugin_settings(effect_id);
                }
                Ok(None)
            }
            Change::PluginState { track, slot, state } => {
                if slot == 0 {
                    self.track_mut(track)?.instrument_state = state;
                } else {
                    let effect = self.effects_mut(track)?
                        .iter_mut()
                        .find(|effect| effect.id == slot)
                        .ok_or("未找到轨道效果器")?;
                    effect.state = state;
                }
                Ok(None)
            }
            Change::PluginParameter { track: 0, value } => {
                ensure(!value.instrument && supports_effect_parameter(&self.master_effects, value.effect_id, value.parameter),
                    "未找到主输出效果参数")?;
                self.master_parameters.retain(|item| {
                    !(item.effect_id == value.effect_id && item.parameter == value.parameter)
                });
                self.master_parameters.push(value);
                Ok(None)
            }
            Change::PluginParameter { track, value } => {
                let track = self.track_mut(track)?;
                ensure(
                    track.supports_parameter(value.instrument, value.effect_id, value.parameter),
                    "未找到轨道插件参数",
                )?;
                track.plugin_parameters.retain(|item| {
                    !(item.effect_id == value.effect_id && item.parameter == value.parameter)
                });
                track.plugin_parameters.push(value);
                Ok(None)
            }
            Change::SetMixAutomation { track, mut lane } => {
                let lanes = if track == 0 {
                    ensure(lane.target.available(None, &self.master_effects), "无效的主输出自动化目标")?;
                    &mut self.master_mix_automation
                } else {
                    let track = self.track_mut(track)?;
                    ensure(lane.target.available(Some(track), &track.effects), "自动化目标不可用")?;
                    &mut track.mix_automation
                };
                lane.points.sort_unstable_by_key(|point| point.tick);
                ensure(valid_automation_points(&lane.points), "自动化点的位置或数值无效")?;
                lanes.retain(|item| item.target != lane.target);
                if !lane.points.is_empty() {
                    lanes.push(lane);
                }
                Ok(None)
            }
            Change::SetAutomation { track, mut lane } => {
                let lanes = if track == 0 {
                    ensure(!lane.instrument && supports_effect_parameter(&self.master_effects, lane.effect_id, lane.parameter),
                        "未找到主输出效果参数")?;
                    &mut self.master_automation
                } else {
                    let track = self.track_mut(track)?;
                    ensure(track.supports_parameter(lane.instrument, lane.effect_id, lane.parameter), "未找到轨道插件参数")?;
                    &mut track.automation
                };
                lane.points.sort_unstable_by_key(|point| point.tick);
                ensure(valid_automation_points(&lane.points), "自动化点的位置或数值无效")?;
                lanes.retain(|item| item.target() != lane.target());
                if !lane.points.is_empty() {
                    lanes.push(lane);
                }
                Ok(None)
            }
        }
    }

    fn replace_first_effect(
        &mut self,
        track_id: u32,
        source: Option<EffectSource>,
    ) -> Result<Option<u32>> {
        let first = self.effects_mut(track_id)?.first();
        if first.map(|effect| &effect.source) == source.as_ref() {
            return Ok(None);
        }
        if let Some(effect_id) = first.map(|effect| effect.id) {
            self.apply(Change::RemoveEffect { track: track_id, effect_id })?;
        }
        if let Some(source) = source {
            let id = self.allocate()?;
            self.effects_mut(track_id)?.insert(
                0,
                TrackEffect {
                    id,
                    source,
                    sidechain: None,
                    state: None,
                },
            );
        }
        Ok(None)
    }

    pub(super) fn plugin_slot(
        &self,
        track: u32,
        instrument: bool,
        effect_id: Option<u32>,
    ) -> Result<u32> {
        if track == 0 {
            ensure(!instrument, "主输出只加载效果器")?;
            let id = effect_id.or_else(|| self.master_effects.first().map(|effect| effect.id))
                .ok_or("主输出未加载效果器")?;
            ensure(self.master_effects.iter().any(|effect| effect.id == id), "未找到主输出效果器")?;
            return Ok(id);
        }
        self.tracks
            .iter()
            .find(|item| item.id == track)
            .ok_or("未找到音轨")?
            .plugin_slot(instrument, effect_id)
    }

    pub fn validate(&self) -> Result<()> { self.validate_against(None) }

    pub(super) fn validate_against(&self, prior:Option<&Song>) -> Result<()> {
        super::direction::validate(self)?;
        ensure(self.schema == SCHEMA && self.next_id > 0, "无效的工程格式")?;
        let timing = self.timing();
        timing.validate()?;
        let timeline_end = timing.end_tick();
        self.validate_routing()?;
        ensure((-60..=6).contains(&self.master_db), "无效的主音量")?;
        ensure(
            self.memory.len() <= 128
                && self.memory.iter().all(|text| text.chars().count() <= 512)
                && self
                    .key_signature
                    .as_ref()
                    .is_none_or(|key| key.chars().count() <= 64),
            "工程记忆超出长度限制",
        )?;
        let mut ids = HashSet::new();
        let mut id = |value| value > 0 && value < self.next_id && ids.insert(value);
        self.layout.validate(self,&mut id)?;
        for clip in &self.automation_clips {
            ensure(id(clip.id), "自动化片段标识无效")?;
            clip.validate()?;
        }
        ensure(self.master_effects.iter().all(|effect| {
            id(effect.id) && (effect.state.is_none() || matches!(effect.source, EffectSource::Vst3 { .. }))
        }), "无效的主输出效果器")?;
        for (_, _, path, uid) in self.vst3_slots() {
            ensure(uid.is_none_or(|uid| uid.len() == 32 && uid.bytes().all(|c| c.is_ascii_hexdigit())), "VST3 类标识无效")?;
            ensure(
                !path.contains('\0')
                    && Path::new(path).is_absolute()
                    && Path::new(path)
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("vst3")),
                "请选择绝对路径下的 VST3 插件",
            )?;
        }
        ensure(self.master_parameters.iter().all(|value| {
            !value.instrument && value.value <= PARAMETER_SCALE
                && supports_effect_parameter(&self.master_effects, value.effect_id, value.parameter)
        }), "无效的主输出效果参数")?;
        let mut targets = HashSet::new();
        ensure(self.master_automation.iter().all(|lane| {
            targets.insert(lane.target()) && !lane.instrument
                && supports_effect_parameter(&self.master_effects, lane.effect_id, lane.parameter) && valid_automation_points(&lane.points)
        }) && self.master_mix_automation.iter().all(|lane| {
            targets.insert(lane.target) && lane.target.available(None, &self.master_effects) && valid_automation_points(&lane.points)
        }) && self.master_detached_automation.iter().all(|lane| valid_automation_points(&lane.points)), "无效的主输出自动化")?;
        for (i,pattern) in self.patterns.iter().enumerate() {
            ensure(
                id(pattern.id) && (1..=timeline_end).contains(&pattern.length),
                "无效的乐句",
            )?;
            if prior.is_some_and(|old|old.next_id<=self.next_id && old.patterns.get(i).is_some_and(|p|Arc::ptr_eq(p,pattern))) {
                continue;
            }
            let mut control_keys = HashSet::new();
            ensure(
                pattern.midi_controls.iter().all(|event| {
                    event.tick < pattern.length && event.value <= event.controller.max()
                        && (event.controller.ordered() || control_keys.insert((event.tick,event.controller)))
                }) && pattern.midi_controls.windows(2).all(|pair| pair[0].tick <= pair[1].tick),
                "无效的 MIDI 控制点",
            )?;
            super::mpe::check(pattern)?;
            if let Some(binding) = &pattern.step_grid { binding.validate(self.next_id)?; }
            let ordered=pattern.notes.windows(2).all(|w|w[0].id<w[1].id);
            let mut note_ids = HashSet::new();
            for n in &pattern.notes {
                ensure(
                    n.id > 0
                        && n.id < self.next_id
                        && (ordered || note_ids.insert(n.id))
                        && n.pitch < 128
                        && (1..=127).contains(&n.velocity)
                        && n.length > 0
                        && n.start
                            .checked_add(n.length)
                            .is_some_and(|end| end <= pattern.length),
                    "无效的音符",
                )?;
            }
        }
        for track in &self.tracks {
            ensure(track.user_sfz.as_ref().is_none_or(|source| track.kind == TrackKind::Midi && track.instrument.is_none() && source.valid()), "无效的工程 SFZ 音色")?;
            ensure(track.drum_pads.is_empty() || (track.kind == TrackKind::Midi
                && track.drum_pads.iter().all(|(key, pad)| PAD_KEYS.contains(key) && pad.is_valid())),
                "无效的鼓垫素材")?;
            ensure(
                instrument::profile(track.builtin_instrument, track.builtin_preset).is_some()
                    && (track.kind == TrackKind::Midi || track.builtin_preset.is_none()),
                "无效的内置乐器预设",
            )?;
            ensure(track.instrument_macros.is_empty() || (instrument::track_profile(track).is_some()
                && track.instrument_macros.iter().all(|(id, value)| instrument::supported_macro(track, *id) && *value <= 100 && *value != id.default_value())),
                "无效的乐器宏控制",)?;
            ensure(
                (track.kind == TrackKind::Midi
                    || (track.clips.is_empty()
                        && track.role.is_none()
                        && track.instrument.is_none()
                        && track.instrument_state.is_none()))
                    && (track.kind == TrackKind::Audio || track.audio_clips.is_empty()),
                "片段或乐器不适用于轨道类型",
            )?;
            if let Some(frozen) = &track.frozen {
                ensure(
                    track.kind != TrackKind::Bus
                        && (1..=timeline_end).contains(&frozen.through)
                        && frozen.audio.start == 0
                        && frozen.audio.offset == 0
                        && frozen.audio.sample_rate == 48_000,
                    "无效的轨道冻结状态",
                )?;
            }
            for clip in track
                .audio_clips
                .iter()
                .chain(track.frozen.iter().map(|f| &f.audio))
            {
                ensure(
                    id(clip.id)
                        && clip.file.strip_suffix(".wav").is_some_and(|name| {
                            !name.is_empty()
                                && name
                                    .bytes()
                                    .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
                        })
                        && (8000..=384000).contains(&clip.sample_rate)
                        && i64::from(clip.start_remainder).abs() < 3000 * i64::from(TICKS_PER_BEAT)
                        && clip.frames > 0
                        && clip.loop_ticks.is_none_or(|ticks| ticks > 0 && clip.output_frames(&self.timing()) > 0)
                        && (clip.warp_phase.is_none() || (clip.loop_ticks.is_some() && !clip.warp.is_empty()))
                        && clip.loop_phase_frames < clip.frames
                        && (clip.loop_ticks.is_some() || clip.loop_phase_frames == 0)
                        && (-10_000..=2_400).contains(&clip.gain_centidb)
                        && (clip.label.is_empty() || super::audio_index::valid_label(&clip.label))
                        && clip.tuning.validate(clip.semitones, clip.source_frames).is_ok()
                        && clip.stretch_ticks.is_none_or(|ticks| ticks > 0)
                        && (clip.loop_ticks.is_some() || clip.stretch_ticks.is_some()
                            || u128::from(clip.fade_in_ms.0) + u128::from(clip.fade_out_ms.0)
                                <= u128::from(clip.max_fade_ns()))
                        && clip
                            .offset
                            .checked_add(clip.frames)
                            .is_some_and(|end| end <= clip.source_frames)
                        && u64::from(clip.start) + clip.length(&self.timing())
                            <= u64::from(timeline_end),
                    "无效的音频素材引用或片段范围",
                )?;
                if !clip.warp.is_empty() {
                    ensure(!clip.tuning.reverse, "请清空时间锚点或先渲染回轨再倒放")?;
                    clip.validate_warp()?;
                    super::engine::Engine::validate_stretch(clip, &self.timing())?;
                }
            }
            ensure(
                id(track.id)
                    && (-60..=6).contains(&track.mix.db)
                    && (-100..=100).contains(&track.mix.pan)
                    && track.midi_channel.is_none_or(|c| (1..=16).contains(&c) && track.kind == TrackKind::Midi)
                    && track.articulations.len() <= 128
                    && track.articulations.iter().all(|(name,bank)| track.kind == TrackKind::Midi && !name.trim().is_empty()
                        && name.chars().count()<=64 && bank.iter().all(|v|*v<128))
                    && track.name.chars().count() <= 64
                    && track.color <= 0xff_ffff,
                "无效的轨道或增益",
            )?;
            for clip in &track.clips {
                let pattern = self
                    .patterns
                    .iter()
                    .find(|p| p.id == clip.pattern)
                    .ok_or("片段引用了不存在的乐句")?;
                ensure(
                    id(clip.id) && clip.start <= timeline_end - pattern.length,
                    "片段超出工程范围",
                )?;
            }
            if super::mpe::enabled(self,track){super::mpe::messages(self,track,false)?;}
            for effect in &track.effects {
                ensure(id(effect.id), "无效的效果器 ID")?;
                if matches!(effect.source, EffectSource::Builtin { .. }) {
                    ensure(effect.state.is_none(), "内置效果器使用工程参数保存")?;
                }
            }
            ensure(track.instrument.is_some() || track.instrument_uid.is_none(), "乐器标识缺少插件路径")?;
            targets.clear();
            ensure(
                track.plugin_parameters.iter().all(|item| {
                    item.value <= PARAMETER_SCALE
                        && track.supports_parameter(item.instrument, item.effect_id, item.parameter)
                }) && track.automation.iter().all(|lane| {
                    targets.insert(lane.target()) && track.supports_parameter(lane.instrument, lane.effect_id, lane.parameter)
                        && valid_automation_points(&lane.points)
                }),
                "无效的插件参数或自动化",
            )?;
            ensure(track.detached_automation.iter().all(|lane| valid_automation_points(&lane.points))
                && track.mix_automation.iter().all(|lane| {
                targets.insert(lane.target) && lane.target.available(Some(track), &track.effects) && valid_automation_points(&lane.points)
            }), "无效的混音自动化")?;
        }
        let automation = self.tracks.iter().flat_map(|track| {
            track.automation.iter().map(|lane| &lane.points)
                .chain(track.mix_automation.iter().map(|lane| &lane.points))
        }).chain(self.master_automation.iter().map(|lane| &lane.points))
            .chain(self.master_mix_automation.iter().map(|lane| &lane.points));
        ensure(automation.filter_map(|points| points.last()).all(|point| point.tick <= timeline_end),
            "自动化点超过可用时间轴")?;
        let max_bars = timing.bar_at(timeline_end) - 1;
        ensure(
            self.agent_locked_clips
                .iter()
                .all(|id| self.clip(*id).is_some() || self.audio_clip(*id).is_some()),
            "Agent 保护引用了不存在的片段",
        )?;
        for section in &self.sections {
            ensure(
                id(section.id)
                    && !section.name.is_empty()
                    && section.name.chars().count() <= 64
                    && section.start_bar > 0
                    && section.bars > 0
                    && (section.start_bar - 1).saturating_add(section.bars) <= max_bars,
                "无效的曲式段落",
            )?;
            if let Some(chords) = &section.chords {
                super::music::parse_progression(chords)?;
            }
        }
        if let std::borrow::Cow::Owned(rendered) = super::midi_chain::project(self)? {
            for track in &rendered.tracks {
                if super::mpe::enabled(&rendered, track) { super::mpe::messages(&rendered, track, false)?; }
            }
        }
        Ok(())
    }
}

impl TimingChange {
    fn to_point(self, bar_ticks: u32) -> TimingPoint {
        TimingPoint { tick: self.start_bar.saturating_sub(1).saturating_mul(bar_ticks),
            micros_per_quarter: micros_at(self.bpm_tenths), time_sig_num: self.time_sig_num,
            time_sig_den: self.time_sig_den }
    }
}

pub(super) fn migrate_song(data: &mut serde_json::Value) -> Result<()> {
    migrate_snapshot_fields(data)?;
    if matches!(data["schema"].as_u64(), Some(8..=10 | 12 | 13)) || data["schema"]==FILE_SCHEMA {
        // 新字段默认空，不根据旧轨名推断录音归属。
        data["schema"] = serde_json::json!(SCHEMA);
    }
    Ok(())
}

// 会话中的只读证据参与候选版本计算。只补缺失字段，不改写其原始格式标识。
pub(super) fn migrate_snapshot_fields(data: &mut serde_json::Value) -> Result<()> {
    if data["schema"] == 1 { migrate_effects(data)?; }
    if matches!(data["schema"].as_u64(), Some(1..=6)) {
        migrate_timing_fields(data)?;
        data["schema"] = serde_json::json!(7);
    }
    if data["schema"] == 7 {
        // 先迁移结构，实际文件在工作台打开时统一校验，随下一次原子保存落盘。
        data["assets"] = serde_json::json!([]);
        data["schema"] = serde_json::json!(8);
    }
    Ok(())
}

pub(super) fn migrate_timing_fields(data: &mut serde_json::Value) -> Result<()> {
    let Some(object) = data.as_object_mut() else { return Ok(()); };
    let Some(change) = object.remove("timing_change").filter(|value| !value.is_null()) else { return Ok(()); };
    if object.contains_key("timing_points") { return Ok(()); }
    let change: TimingChange = serde_json::from_value(change)?;
    let pair = object.get("timing").or_else(|| object.get("meter")).and_then(|value| value.as_array());
    let element = |key, index: usize| object.get(key).or_else(|| pair.and_then(|v| v.get(index)))
        .and_then(|value| value.as_u64()).and_then(|value| u32::try_from(value).ok()).filter(|&value| value > 0).unwrap_or(4);
    let bar_ticks = (TICKS_PER_BEAT * 4).saturating_mul(element("time_sig_num", 0)) / element("time_sig_den", 1);
    object.insert("timing_points".into(), serde_json::json!([change.to_point(bar_ticks)]));
    Ok(())
}

// 从单效果槽生成稳定 ID。源文件在下次原子保存之前保持原样。
fn migrate_effects(data: &mut serde_json::Value) -> Result<()> {
    use serde_json::{Value, json};
    let mut next = serde_json::from_value::<u32>(data["next_id"].clone())?;
    for track in data["tracks"].as_array_mut().ok_or("无效的工程轨道")? {
        let track = track.as_object_mut().ok_or("无效的工程轨道")?;
        let path = track.remove("effect").filter(|value| !value.is_null());
        let builtin = track
            .remove("builtin_effect")
            .filter(|value| !value.is_null());
        let state = track.remove("effect_state").unwrap_or(Value::Null);
        let effect_id = next;
        let effects = if let Some(path) = path {
            vec![json!({"id": effect_id, "type": "vst3", "path": path, "state": state})]
        } else if let Some(effect) = builtin {
            vec![json!({"id": effect_id, "type": "builtin", "effect": effect})]
        } else {
            Vec::new()
        };
        if !effects.is_empty() {
            next = next.checked_add(1).ok_or("标识已用尽")?;
            for key in ["plugin_parameters", "automation"] {
                if let Some(items) = track.get_mut(key).and_then(Value::as_array_mut) {
                    for item in items.iter_mut().filter(|item| item["instrument"] == false) {
                        item["effect_id"] = json!(effect_id);
                    }
                }
            }
        }
        track.insert("effects".into(), json!(effects));
    }
    data["next_id"] = json!(next);
    data["schema"] = json!(2);
    Ok(())
}

#[cfg(test)]
mod automation_tests {
    use super::*;

    fn points() -> Vec<AutomationPoint> {
        serde_json::from_str(r#"[
            {"tick":0,"value":1234},
            {"tick":240,"value":999999,"curve":"step"},
            {"tick":480,"value":567890,"curve":"bezier","bend":-75}
        ]"#).unwrap()
    }

    #[test]
    fn master_and_removed_targets_survive_reopen() -> Result<()> {
        let mut song = Song::empty();
        let track = song.apply(Change::AddTrack)?.unwrap();
        let fx = song.apply(Change::AddEffect {
            track: 0, source: EffectSource::Builtin { effect: BuiltinEffect::LowPass },
        })?.unwrap();
        let bus = song.apply(Change::AddBus)?.unwrap();
        song.apply(Change::SetTrackSend { track, bus, tap: None, db: Some(-6) })?;
        let send = ParamRef { track, target: ParamTarget::Send { bus } };
        song.apply(send.change(points()))?;
        let plugin = ParamRef { track: 0, target: ParamTarget::Plugin { effect_id: Some(fx), parameter: 0 } };
        let gain = ParamRef { track: 0, target: ParamTarget::Volume };
        for address in [plugin, gain] {
            song.apply(address.change(points()))?;
        }
        assert_eq!(song.master_automation[0].points[0].curve, AutomationCurve::Linear);
        song.apply(Change::RemoveEffect { track: 0, effect_id: fx })?;
        song.apply(Change::SetTrackSend { track, bus, tap: None, db: None })?;
        song.apply(Change::SetTrackSend { track, bus, tap: None, db: Some(0) })?;
        let dir = tempfile::tempdir_in(".barstride")?;
        let path = dir.path().join("project.json");
        song.save(&path)?;
        let (song, _) = Song::open_project(&path, true)?;
        assert_eq!(song.master_mix_automation[0].points, points());
        assert_eq!(song.master_detached_automation[0].target, plugin.target);
        assert_eq!(song.master_detached_automation[0].points, points());
        assert_eq!(song.tracks[0].detached_automation[0].target, send.target);
        assert!(song.tracks[0].mix_automation.is_empty() && song.master_automation.is_empty());
        Ok(())
    }

    #[test]
    fn automation_points_are_atomic_and_targets_are_checked() -> Result<()> {
        let mut song = Song::empty();
        let track = song.apply(Change::AddTrack)?.unwrap();
        let gain = ParamRef { track, target: ParamTarget::Volume };
        song.apply(gain.change(points()))?;
        for invalid in [AutomationPoint { bend: 101, ..points()[0] },
                        AutomationPoint { value: PARAMETER_SCALE + 1, ..points()[0] }] {
            assert!(song.apply(gain.change(vec![invalid])).is_err());
        }
        assert!(song.apply(gain.change(vec![points()[1]; 2])).is_err());
        assert!(song.apply(ParamRef { track: 0, target: ParamTarget::Pan }.change(points())).is_err());
        assert_eq!(song.tracks[0].mix_automation[0].points, points());
        song.apply(gain.change(Vec::new()))?;
        assert!(song.tracks[0].mix_automation.is_empty());
        Ok(())
    }
}
