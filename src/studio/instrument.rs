use std::path::Path;

use crate::project::{Result, TICKS_PER_BEAT, ensure};
use super::{engine::Engine, song::{BAR, BuiltinInstrument, Change, MidiController, Note, Song, Track, TrackKind}};
use serde::{Deserialize, Serialize};

include!(concat!(env!("OUT_DIR"), "/factory_sfz.rs"));

#[repr(u32)]
#[derive(schemars::JsonSchema, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuiltinPreset {
    BrightLead = 2,
    ElectricKeys = 3,
    SubBass = 4,
    WarmPad = 5,
    SoftPluck = 6,
    Organ = 7,
    StackedSaw = 14,
    PulseArp = 15,
    ReeseBass = 16,
    DeepSub = 17,
    GaragePluck = 18,
    GlassBell = 19,
    GrainVeil = 20,
    AirPad = 21,
    FilterRise = 22,
    ChordStab = 23,
    LiquidKeys = 24,
    DownSweep = 25,
}

#[derive(schemars::JsonSchema, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
#[repr(u32)]
pub enum InstrumentMacro { Brightness, Body, Dynamics, Space, Attack, Release }

#[derive(Clone, Copy, Serialize)]
struct MacroProfile {
    id: InstrumentMacro,
    label: &'static str,
    min: u8,
    max: u8,
    default: u8,
}

static MACROS: [MacroProfile; 6] = [
    MacroProfile { id: InstrumentMacro::Brightness, label: "明亮度", min: 0, max: 100, default: 50 },
    MacroProfile { id: InstrumentMacro::Body, label: "饱满度", min: 0, max: 100, default: 50 },
    MacroProfile { id: InstrumentMacro::Dynamics, label: "动态压缩", min: 0, max: 100, default: 0 },
    MacroProfile { id: InstrumentMacro::Space, label: "空间混响", min: 0, max: 100, default: 0 },
    MacroProfile { id: InstrumentMacro::Attack, label: "起音", min: 0, max: 100, default: 50 },
    MacroProfile { id: InstrumentMacro::Release, label: "释音", min: 0, max: 100, default: 50 },
];

static MIX_MACROS: [MacroProfile; 4] = [MACROS[0], MACROS[1], MACROS[2], MACROS[3]];

impl InstrumentMacro {
    pub(super) fn default_value(self) -> u8 { MACROS[self as usize].default }
    pub(super) fn label(self) -> &'static str { MACROS[self as usize].label }
}

pub(super) fn macro_values(track: &Track) -> std::collections::BTreeMap<InstrumentMacro, u8> {
    track_profile(track).into_iter().flat_map(|profile| profile.macros).map(|m|
        (m.id, track.instrument_macros.get(&m.id).copied().unwrap_or(m.default))).collect()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct InstrumentProfile {
    pub(super) id: &'static str,
    name: &'static str,
    #[serde(rename = "builtinInstrument")]
    builtin: BuiltinInstrument,
    preset: Option<BuiltinPreset>,
    pub(super) category: &'static str,
    source: &'static str,
    source_bank: &'static str,
    #[serde(skip)]
    pub(super) sfz: Option<&'static str>,
    pub(super) supports_cc: &'static [MidiController],
    timbre_tags: &'static [&'static str],
    macros: &'static [MacroProfile],
    polyphony: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) playable_range: Option<[u8; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) comfort_range: Option<[u8; 2]>,
    attack_profile: &'static str,
    sustain_behavior: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) drum_map: Option<&'static [(u8, &'static str)]>,
}

const fn synth(
    id: &'static str,
    name: &'static str,
    preset: Option<BuiltinPreset>,
    category: &'static str,
    timbre_tags: &'static [&'static str],
    comfort_range: [u8; 2],
    attack_profile: &'static str,
    sustain_behavior: &'static str,
) -> InstrumentProfile {
    InstrumentProfile {
        id,
        name,
        builtin: BuiltinInstrument::Synth,
        preset,
        category,
        source: "builtin", source_bank: "Tracktion FourOSC",
        sfz: None,
        supports_cc: &[MidiController::Cc(1), MidiController::Cc(11), MidiController::Cc(64), MidiController::PitchBend],
        timbre_tags,
        macros: &MACROS,
        polyphony: if matches!(preset, Some(BuiltinPreset::SubBass | BuiltinPreset::DeepSub | BuiltinPreset::ReeseBass)) {
            "mono"
        } else {
            "poly"
        },
        playable_range: Some([0, 127]),
        comfort_range: Some(comfort_range),
        attack_profile,
        sustain_behavior,
        drum_map: None,
    }
}

const fn sampled(
    id: &'static str,
    name: &'static str,
    builtin: BuiltinInstrument,
    category: &'static str,
    playable_range: [u8; 2],
    comfort_range: [u8; 2],
    attack_profile: &'static str,
    sustain_behavior: &'static str,
) -> InstrumentProfile {
    InstrumentProfile {
        id, name, builtin, preset: None, category, polyphony: "poly",
        source: "sfz",
        source_bank: match builtin {
            BuiltinInstrument::Piano | BuiltinInstrument::ElectricBass | BuiltinInstrument::ClassicalGuitar
            | BuiltinInstrument::CleanGuitar | BuiltinInstrument::DriveGuitar | BuiltinInstrument::LatelyBass => "FreePats",
            BuiltinInstrument::Wurlitzer => "Greg Sullivan / kinwie",
            BuiltinInstrument::ShakerKit => "VCSL",
            BuiltinInstrument::FoundKit => "Fugue State Audio",
            BuiltinInstrument::Grand | BuiltinInstrument::FmKeys => "VCSL",
            BuiltinInstrument::CircuitKit | BuiltinInstrument::DriveKit | BuiltinInstrument::PulseKit => "Fugue State Audio",
            _ => "VSCO 2 CE",
        },
        sfz: factory_sfz(builtin), macros: &MIX_MACROS,
        supports_cc: match builtin {
            BuiltinInstrument::Piano => &[MidiController::Cc(64), MidiController::Cc(67), MidiController::Cc(11), MidiController::PitchBend],
            BuiltinInstrument::Grand => &[MidiController::Cc(64), MidiController::Cc(11), MidiController::PitchBend],
            BuiltinInstrument::SoloViolin => &[MidiController::Cc(1), MidiController::Cc(11), MidiController::PitchBend],
            _ => &[MidiController::Cc(11), MidiController::PitchBend],
        },
        timbre_tags: if matches!(builtin, BuiltinInstrument::Piano) {
            &["acoustic", "warm", "intimate"]
        } else { &["acoustic"] },
        playable_range: Some(playable_range), comfort_range: Some(comfort_range),
        attack_profile, sustain_behavior, drum_map: None,
    }
}

pub(super) const PROFILES: &[InstrumentProfile] = &[
    synth(
        "builtin:synth/default",
        "基础合成器",
        None,
        "synth",
        &["basic"],
        [36, 84],
        "soft",
        "sustained",
    ),
    synth(
        "builtin:synth/bright_lead",
        "亮音主奏",
        Some(BuiltinPreset::BrightLead),
        "lead",
        &["bright", "saw", "square"],
        [55, 88],
        "fast",
        "sustained",
    ),
    synth(
        "builtin:synth/electric_keys",
        "合成电键盘",
        Some(BuiltinPreset::ElectricKeys),
        "keyboard",
        &["soft", "electric", "octave"],
        [45, 84],
        "percussive",
        "decay",
    ),
    synth(
        "builtin:synth/sub_bass",
        "低频贝斯",
        Some(BuiltinPreset::SubBass),
        "bass",
        &["sine", "sub"],
        [28, 55],
        "fast",
        "sustained",
    ),
    synth(
        "builtin:synth/warm_pad",
        "暖色铺底",
        Some(BuiltinPreset::WarmPad),
        "pad",
        &["warm", "soft"],
        [45, 79],
        "slow",
        "sustained",
    ),
    synth(
        "builtin:synth/soft_pluck",
        "柔和拨奏",
        Some(BuiltinPreset::SoftPluck),
        "pluck",
        &["soft", "short"],
        [45, 88],
        "percussive",
        "decay",
    ),
    synth(
        "builtin:synth/organ",
        "合成风琴",
        Some(BuiltinPreset::Organ),
        "keyboard",
        &["organ", "sine"],
        [45, 84],
        "fast",
        "sustained",
    ),
    synth("builtin:synth/stacked_saw", "叠层锯齿主奏", Some(BuiltinPreset::StackedSaw), "lead",
        &["wide", "saw", "synth_pop"], [52, 84], "fast", "sustained"),
    synth("builtin:synth/pulse_arp", "脉冲短琶音", Some(BuiltinPreset::PulseArp), "pluck",
        &["pulse", "short", "arp"], [55, 91], "percussive", "decay"),
    synth("builtin:synth/reese_bass", "Reese 拍频贝斯", Some(BuiltinPreset::ReeseBass), "bass",
        &["detuned", "saw", "dnb"], [30, 53], "fast", "sustained"),
    synth("builtin:synth/deep_sub", "深潜次低音", Some(BuiltinPreset::DeepSub), "bass",
        &["sine", "round", "sub"], [26, 48], "soft", "sustained"),
    synth("builtin:synth/garage_pluck", "车库弹拨", Some(BuiltinPreset::GaragePluck), "pluck",
        &["uk_garage", "resonant", "pluck"], [39, 75], "percussive", "decay"),
    synth("builtin:synth/glass_bell", "玻璃风铃", Some(BuiltinPreset::GlassBell), "keyboard",
        &["glassy", "bell", "metallic"], [60, 94], "percussive", "decay"),
    synth("builtin:synth/grain_veil", "粗纹声幕", Some(BuiltinPreset::GrainVeil), "texture",
        &["inharmonic", "texture", "cinematic"], [38, 73], "slow", "sustained"),
    synth("builtin:synth/air_pad", "浮空气垫", Some(BuiltinPreset::AirPad), "pad",
        &["airy", "wide", "ambient"], [48, 83], "slow", "sustained"),
    synth("builtin:synth/filter_rise", "共振上扫", Some(BuiltinPreset::FilterRise), "fx",
        &["riser", "transition", "cinematic"], [43, 74], "slow", "sustained"),
    synth("builtin:synth/chord_stab", "切分和弦击奏", Some(BuiltinPreset::ChordStab), "keyboard",
        &["stab", "uk_garage", "syncopated"], [46, 79], "percussive", "decay"),
    synth("builtin:synth/liquid_keys", "流光电键", Some(BuiltinPreset::LiquidKeys), "keyboard",
        &["smooth", "liquid", "dnb"], [43, 85], "soft", "decay"),
    synth("builtin:synth/down_sweep", "共振下扫", Some(BuiltinPreset::DownSweep), "fx",
        &["downlifter", "transition", "cinematic"], [41, 81], "fast", "decay"),
    InstrumentProfile {
        id: "builtin:drums/basic",
        source: "builtin", source_bank: "BarStride", sfz: None, macros: &MIX_MACROS, supports_cc: &[], timbre_tags: &[],
        name: "内置鼓组",
        builtin: BuiltinInstrument::DrumKit,
        preset: None,
        category: "drums",
        polyphony: "poly",
        playable_range: None,
        comfort_range: None,
        attack_profile: "percussive",
        sustain_behavior: "one_shot",
        drum_map: Some(&[
            (36, "底鼓"),
            (38, "军鼓"),
            (39, "拍手"),
            (42, "闭镲"),
            (45, "低通鼓"),
            (46, "开镲"),
            (49, "吊镲"),
            (50, "高通鼓"),
            (51, "叮叮镲"),
        ]),
    },
    InstrumentProfile {
        id: "builtin:drums/custom", name: "自定义鼓垫", builtin: BuiltinInstrument::CustomDrums,
        preset: None, category: "drums", source_bank: "自定义", source: "builtin", sfz: None, macros: &MIX_MACROS,
        supports_cc: &[MidiController::Cc(11)], timbre_tags: &[], polyphony: "poly",
        playable_range: None, comfort_range: None, attack_profile: "percussive", sustain_behavior: "one_shot",
        drum_map: Some(&[
            (36, "鼓垫 1"), (37, "鼓垫 2"), (38, "鼓垫 3"), (39, "鼓垫 4"),
            (40, "鼓垫 5"), (41, "鼓垫 6"), (42, "鼓垫 7"), (43, "鼓垫 8"),
            (44, "鼓垫 9"), (45, "鼓垫 10"), (46, "鼓垫 11"), (47, "鼓垫 12"),
            (48, "鼓垫 13"), (49, "鼓垫 14"), (50, "鼓垫 15"), (51, "鼓垫 16"),
        ]),
    },
    sampled("builtin:piano/upright_kw", "原声立式钢琴", BuiltinInstrument::Piano,
        "keyboard", [21, 108], [45, 84], "percussive", "natural_decay"),
    sampled("builtin:bass/finger_yr", "指弹电贝斯", BuiltinInstrument::ElectricBass,
        "bass", [26, 60], [28, 52], "percussive", "decay"),
    sampled("builtin:guitar/spanish_classical", "尼龙弦古典吉他", BuiltinInstrument::ClassicalGuitar,
        "guitar", [29, 88], [45, 76], "percussive", "decay"),
    sampled("builtin:strings/solo_violin", "独奏小提琴", BuiltinInstrument::SoloViolin,
        "strings", [55, 96], [60, 88], "bowed", "sustained"),
    InstrumentProfile {
        id: "builtin:drums/virtuosity",
        source: "sfz", source_bank: "Virtuosity Drums", sfz: factory_sfz(BuiltinInstrument::AcousticDrums), macros: &MIX_MACROS,
        supports_cc: &[MidiController::Cc(11)], timbre_tags: &["acoustic"],
        name: "原声鼓组",
        builtin: BuiltinInstrument::AcousticDrums,
        preset: None,
        category: "drums",
        polyphony: "poly",
        playable_range: None,
        comfort_range: None,
        attack_profile: "percussive",
        sustain_behavior: "one_shot",
        drum_map: Some(&[
            (36, "底鼓"), (37, "边击"), (38, "军鼓"), (42, "闭镲"), (44, "踩镲"), (45, "低通鼓"),
            (46, "开镲"), (49, "吊镲"), (50, "高通鼓"), (51, "叮叮镲"),
        ]),
    },
    InstrumentProfile {
        timbre_tags: &["acoustic", "concert"],
        ..sampled("builtin:keyboard/grand", "三角钢琴", BuiltinInstrument::Grand,
            "keyboard", [21, 108], [40, 88], "percussive", "natural_decay")
    },
    InstrumentProfile {
        timbre_tags: &["electronic", "fm", "bell"],
        ..sampled("builtin:keyboard/fm_keys", "FM 电钢琴", BuiltinInstrument::FmKeys,
            "keyboard", [12, 96], [40, 84], "percussive", "natural_decay")
    },
    InstrumentProfile {
        timbre_tags: &["acoustic", "section", "legato"],
        ..sampled("builtin:strings/ensemble", "小提琴组长弓", BuiltinInstrument::Ensemble,
            "strings", [55, 88], [57, 83], "bowed", "sustained")
    },
    InstrumentProfile {
        timbre_tags: &["acoustic", "short", "section", "round_robin"],
        ..sampled("builtin:strings/spiccato", "小提琴组跳弓", BuiltinInstrument::Spiccato,
            "strings", [55, 88], [57, 83], "percussive", "natural_decay")
    },
    InstrumentProfile {
        timbre_tags: &["acoustic", "low", "section"],
        ..sampled("builtin:strings/celli", "大提琴组", BuiltinInstrument::Celli,
            "strings", [36, 77], [40, 67], "bowed", "sustained")
    },
    InstrumentProfile {
        timbre_tags: &["acoustic", "strings"],
        ..sampled("builtin:strings/harp", "竖琴", BuiltinInstrument::Harp,
            "strings", [28, 103], [40, 88], "percussive", "natural_decay")
    },
    InstrumentProfile {
        timbre_tags: &["acoustic", "winds"],
        ..sampled("builtin:winds/flute", "长笛", BuiltinInstrument::Flute,
            "winds", [60, 96], [64, 88], "breath", "sustained")
    },
    InstrumentProfile {
        timbre_tags: &["acoustic", "brass"],
        ..sampled("builtin:brass/horn", "圆号", BuiltinInstrument::Horn,
            "brass", [33, 77], [43, 69], "breath", "sustained")
    },
    InstrumentProfile {
        timbre_tags: &["acoustic", "percussion"],
        ..sampled("builtin:percussion/marimba", "马林巴", BuiltinInstrument::Marimba,
            "percussion", [41, 96], [48, 86], "percussive", "natural_decay")
    },
    InstrumentProfile {
        timbre_tags: &["electronic", "digital"],
        supports_cc: &[MidiController::Cc(11)], playable_range: None, comfort_range: None,
        drum_map: Some(&[
            (36, "底鼓"), (38, "军鼓"), (42, "闭镲"), (39, "拍手"), (37, "八位音"),
            (45, "低通鼓"), (46, "开镲"), (47, "中通鼓"), (49, "吊镲"), (50, "高通鼓"), (51, "叮叮镲"),
        ]),
        ..sampled("builtin:drums/circuit_kit", "电路鼓组", BuiltinInstrument::CircuitKit,
            "drums", [36, 51], [36, 51], "percussive", "one_shot")
    },
    InstrumentProfile {
        timbre_tags: &["electronic", "driven"],
        supports_cc: &[MidiController::Cc(11)], playable_range: None, comfort_range: None,
        drum_map: Some(&[
            (36, "底鼓"), (38, "军鼓"), (42, "闭镲"), (39, "拍手"), (37, "边击"),
            (45, "低通鼓"), (46, "开镲"), (47, "中通鼓"), (49, "吊镲"), (50, "高通鼓"), (51, "叮叮镲"),
        ]),
        ..sampled("builtin:drums/drive_kit", "过载电子鼓", BuiltinInstrument::DriveKit,
            "drums", [36, 51], [36, 51], "percussive", "one_shot")
    },
    InstrumentProfile {
        timbre_tags: &["electronic", "latin"],
        supports_cc: &[MidiController::Cc(11)], playable_range: None, comfort_range: None,
        drum_map: Some(&[
            (36, "底鼓"), (38, "军鼓"), (42, "闭镲"), (39, "拍手"), (37, "边击"),
            (45, "低通鼓"), (46, "开镲"), (47, "中通鼓"), (49, "吊镲"), (50, "高通鼓"), (56, "牛铃"), (70, "沙锤"), (75, "响棒"),
        ]),
        ..sampled("builtin:drums/pulse_kit", "脉冲电子鼓", BuiltinInstrument::PulseKit,
            "drums", [36, 75], [36, 51], "percussive", "one_shot")
    },
    InstrumentProfile {
        timbre_tags: &["clean", "electric", "bridge", "round_robin"],
        ..sampled("builtin:guitar/fsbs_clean", "清音电吉他", BuiltinInstrument::CleanGuitar,
            "guitar", [35, 86], [42, 77], "percussive", "decay")
    },
    InstrumentProfile {
        timbre_tags: &["distorted", "electric", "bridge", "round_robin"],
        ..sampled("builtin:guitar/fsbs_drive", "失真电吉他", BuiltinInstrument::DriveGuitar,
            "guitar", [35, 86], [42, 77], "percussive", "decay")
    },
    InstrumentProfile {
        timbre_tags: &["fm", "synth", "punch"],
        ..sampled("builtin:bass/lately", "Lately 合成贝斯", BuiltinInstrument::LatelyBass,
            "bass", [21, 103], [28, 55], "percussive", "decay")
    },
    InstrumentProfile {
        timbre_tags: &["electric", "reed", "vintage"],
        ..sampled("builtin:keyboard/wurlitzer", "Wurlitzer EP200 电钢琴", BuiltinInstrument::Wurlitzer,
            "keyboard", [33, 96], [45, 84], "percussive", "natural_decay")
    },
    InstrumentProfile {
        timbre_tags: &["foley", "ambient", "guitar_fx"],
        supports_cc: &[MidiController::Cc(11)], playable_range: None, comfort_range: None,
        drum_map: Some(&[(36,"碗击"),(37,"硬币弱摇"),(38,"硬币强摇"),(39,"玻璃"),(40,"盖子旋转"),(41,"雷声"),
            (42,"滑降一"),(43,"滑降二"),(44,"A 泛音"),(45,"D 泛音"),(46,"E 泛音"),(47,"刮弦")]),
        ..sampled("builtin:drums/found", "环境与吉他音效", BuiltinInstrument::FoundKit,
            "drums", [36,47],[36,47],"percussive","one_shot")
    },
    InstrumentProfile {
        timbre_tags: &["shaker", "acoustic", "round_robin"],
        supports_cc: &[MidiController::Cc(11)], playable_range: None, comfort_range: None,
        drum_map: Some(&[(36,"双摇下"),(37,"双摇上"),(38,"高摇下"),(39,"高摇上"),(40,"低摇下"),(41,"低摇上"),(42,"滚奏"),(43,"拍击")]),
        ..sampled("builtin:drums/shaker", "沙锤组", BuiltinInstrument::ShakerKit,
            "drums", [36,43],[36,43],"percussive","one_shot")
    },
];

pub(super) fn profile(
    builtin: BuiltinInstrument,
    preset: Option<BuiltinPreset>,
) -> Option<&'static InstrumentProfile> {
    PROFILES
        .iter()
        .find(|item| item.builtin == builtin && item.preset == preset)
}

pub(super) fn track_profile(track: &Track) -> Option<&'static InstrumentProfile> {
    if track.kind != TrackKind::Midi || track.instrument.is_some() || track.user_sfz.is_some() {
        return None;
    }
    profile(track.builtin_instrument, track.builtin_preset)
}


pub(super) fn resource_pack(track: &Track) -> Option<&'static str> {
    if track.instrument_uid.as_deref().is_some_and(super::surge::is_surge) {
        let path = track.instrument.as_deref()?;
        return (super::surge::managed_path(path) || !Path::new(path).exists()).then_some("surge");
    }
    profile_pack(track_profile(track)?)
}

pub(super) fn substitutes(engine:&Engine,id:&str,installed:&[&InstrumentProfile])->Vec<&'static str>{
    let Some(from)=PROFILES.iter().find(|p|p.id==id) else{return vec![]};
    let mut options:Vec<_>=installed.iter().copied().filter(|p|p.id!=id && p.builtin!=BuiltinInstrument::CustomDrums
        && p.drum_map.is_some()==from.drum_map.is_some() && p.category==from.category && samples_ready(engine,p)).collect();
    options.sort_by_key(|p|(p.drum_map!=from.drum_map,p.attack_profile!=from.attack_profile,
        p.sustain_behavior!=from.sustain_behavior,p.polyphony!=from.polyphony,
        std::cmp::Reverse(p.timbre_tags.iter().filter(|v|from.timbre_tags.contains(v)).count())));
    options.into_iter().take(3).map(|p|p.id).collect()
}

pub(super) fn choice_profile(id:&str)->Option<serde_json::Value>{
    let p=PROFILES.iter().find(|p|p.id==id)?;
    Some(serde_json::json!([id,p.playable_range,p.comfort_range,p.attack_profile,p.sustain_behavior,p.timbre_tags]))
}

pub(super) fn profile_pack(profile:&InstrumentProfile)->Option<&'static str>{
    let bank = profile.sfz?.split_once('/')?.0;
    #[derive(Deserialize)]
    struct Pack { id: String, banks: Vec<String> }
    static PACKS: std::sync::OnceLock<Vec<Pack>> = std::sync::OnceLock::new();
    PACKS.get_or_init(|| serde_json::from_str(include_str!("../../assets/instruments/packs.json"))
        .expect("出厂资源清单格式错误"))
        .iter().find(|p| p.banks.iter().any(|b| b == bank)).map(|p| p.id.as_str())
}

pub(super) fn name(builtin: BuiltinInstrument, preset: Option<BuiltinPreset>) -> &'static str {
    profile(builtin, preset).map_or("内置乐器", |item| item.name)
}

pub(super) fn supported_macro(track: &Track, id: InstrumentMacro) -> bool {
    track_profile(track).is_some_and(|profile| profile.macros.iter().any(|item| item.id == id))
}

pub(super) fn factory_path(folder: &Path, entry: &str) -> std::path::PathBuf {
    let file = folder.join(entry);
    if !file.is_file() && super::agent_worker::installed_data_directory().is_some()
        && let Ok(exe) = std::env::current_exe() {
        return exe.with_file_name("instruments").join(entry);
    }
    file
}

pub(super) fn samples_ready(engine:&Engine,p:&InstrumentProfile)->bool{
    p.sfz.is_none_or(|file|{
        let id=p.preset.map_or(p.builtin as u32,|preset|preset as u32);
        engine.check_sample_id(id,&factory_path(&engine.factory_folder,file))
    })
}

pub(super) fn installed_profiles(engine: &Engine) -> Vec<&'static InstrumentProfile> {
    PROFILES.iter().filter(|item| item.sfz.is_none_or(|file| factory_path(&engine.factory_folder, file).is_file())).collect()
}

pub(super) fn profile_from_engine_id(id: u32) -> Option<&'static InstrumentProfile> {
    PROFILES.iter().find(|item| item.preset.map_or(item.builtin as u32, |preset| preset as u32) == id)
}

pub(super) fn catalog(engine: &Engine) -> Result<serde_json::Value> {
    let surge = engine.discover_managed();
    let builtins = installed_profiles(engine);
    let vst3 = engine.vst3_catalog();
    let mut catalog = serde_json::json!({"builtins": builtins, "vst3": vst3,"personal":super::personal::suggestions(None)?});
    if let Some(kit) = catalog["builtins"].as_array_mut().unwrap().iter_mut().find(|p|p["id"]=="builtin:drums/virtuosity") {
        kit["velocityLayers"] = serde_json::json!([[1,53],[38,96],[81,127]]);
        kit["velocityAdvice"] = serde_json::json!("采样层间已校准电平，力度 38–53 和 81–96 交叉淡化。渐强可连续跨层，重音请结合编曲试听。");
    }
    if surge.is_some() {
        catalog["surge"] = serde_json::json!({"query":"list_surge_patches","selection":"propose_track_instrument","preview":"preview_instrument"});
    }
    Ok(catalog)
}

pub(super) fn parameters(wb: &super::workbench::Workbench, song: &Song, track: u32) -> Result<Vec<super::engine::PluginParameter>> {
    let t = song.tracks.iter().find(|t| t.id == track).ok_or("未找到候选轨道")?;
    let path = t.instrument.as_deref().ok_or("内置音色请用音色宏")?;
    let uid = t.instrument_uid.as_deref().ok_or("候选乐器缺少类标识")?;
    let changed = wb.project.tracks.iter().find(|p| p.id == track)
        .is_none_or(|p| p.instrument != t.instrument || p.instrument_uid != t.instrument_uid || p.instrument_state != t.instrument_state);
    let mut params = if changed {
        wb.engine.staged_instrument_parameters(path, uid, t.instrument_state.as_deref())?
    } else {
        wb.engine.plugin_parameters(track, 0)?
    };
    for saved in t.plugin_parameters.iter().filter(|v| v.instrument) {
        if let Some(p) = params.iter_mut().find(|p| p.index == saved.parameter) {
            let value = saved.value as f32 / 1_000_000.;
            if (p.value-value).abs() > 0.000001 { p.value = value; p.display = None; }
        }
    }
    Ok(params)
}

pub(super) fn selection(engine: &Engine, track: u32, profile_id: Option<&str>, vst3_path: Option<&str>) -> Result<Change> {
    match (profile_id, vst3_path) {
        (Some(id), None) if id.starts_with("surge:") => super::surge::choose(engine, track, id),
        (Some(id), None) => {
            let item = PROFILES.iter().find(|item| item.id == id).ok_or("未找到内置音色")?;
            ensure(item.sfz.is_none_or(|file| factory_path(&engine.factory_folder, file).is_file()), "内置采样未安装")?;
            Ok(Change::SetTrackInstrument { track, builtin: item.builtin, preset: item.preset })
        }
        (None, Some(path)) => {
            let mut matches = engine.vst3_catalog().into_iter()
                .filter(|item| item.class_uid.eq_ignore_ascii_case(path) || item.path.eq_ignore_ascii_case(path));
            let plugin = matches.next().ok_or("请从已扫描的 VST3 乐器中选择")?;
            ensure(matches.all(|item| item.class_uid == plugin.class_uid), "同一文件含多个乐器，请指定 class_uid")?;
            Ok(Change::Plugin { track, instrument: true, patch: None, path: Some(plugin.path), class_uid: Some(plugin.class_uid) })
        }
        _ => Err("请选择一个内置音色或 VST3 乐器".into()),
    }
}

pub(super) fn check_preview(engine:&Engine,song: &Song) -> Result<()> {
    // 独立试奏工程从 ID 1 重新编号，不能复用正式工程同号槽的恢复许可。
    ensure(!engine.safe_mode() || song.vst3_slots().next().is_none(), "安全模式下关闭 VST3 音色库试听")
}

fn preview_song(engine: &Engine, profile_id: Option<&str>, vst3_path: Option<&str>) -> Result<(Song, String)> {
    let mut song = Song::empty();
    let track = song.add_track(BuiltinInstrument::Synth)?;
    song.apply(selection(engine, track, profile_id, vst3_path)?)?;
    check_preview(engine,&song)?;
    let clip = song.apply(Change::AddClip { track, start: 0, length: BAR })?.ok_or("无法创建试听片段")?;
    let profile = track_profile(&song.tracks[0]);
    let [low, high] = profile.and_then(|item| item.comfort_range).unwrap_or([48, 84]);
    let root = 60_u32.clamp(u32::from(low), u32::from(high).saturating_sub(12).max(u32::from(low)));
    let held = profile.is_some_and(|item| item.attack_profile == "slow" || item.category == "fx" || matches!(item.attack_profile, "bowed" | "breath"));
    let intervals: &[u32] = if held { &[0] } else { &[0, 7, 12, 4] };
    for (index, &interval) in intervals.iter().enumerate() {
        let pitch = profile.and_then(|item| item.drum_map)
            .map_or((root + interval).min(u32::from(high)), |map| u32::from(map[[0, 2, 3, map.len()-1][index]].0));
        song.apply(Change::InsertNote { clip, note: Note {
            id: 0, pitch, velocity: if held { 100 } else { [80, 92, 103, 84][index] },
            start: TICKS_PER_BEAT / 2 * index as u32,
            length: if held { TICKS_PER_BEAT * 3 } else { TICKS_PER_BEAT / 3 },
        } })?;
    }
    let key = song.tracks[0].instrument_uid.clone().or_else(|| profile_id.map(str::to_owned)).ok_or("未找到试听音色")?;
    Ok((song, key))
}

pub(super) fn play_preview(engine: &Engine, profile_id: Option<&str>, vst3_path: Option<&str>) -> Result<()> {
    let (song, key) = preview_song(engine, profile_id, vst3_path)?;
    engine.start_instrument_preview(&song, &key)
}

pub(super) fn preview(engine: &Engine, directory: &Path, profile_id: Option<&str>, vst3_path: Option<&str>) -> Result<Vec<u8>> {
    let (song, _) = preview_song(engine, profile_id, vst3_path)?;
    let scratch = tempfile::tempdir_in(directory)?;
    let wav = scratch.path().join("instrument.wav");
    engine.render_excerpt(&song, &wav, 0..BAR)?;
    Ok(std::fs::read(wav)?)
}
