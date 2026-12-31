use std::{
    collections::BTreeMap,
    fmt::Write as _,
    fs,
    io::Write as _,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::project::{Result, write_file};

use super::analysis::content_id;

pub(super) const MAX_WAV_BYTES: usize = 16 * 1024 * 1024;
pub(super) const PAD_KEYS: std::ops::RangeInclusive<u8> = 36..=51;

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SampleSlice {
    #[schemars(range(min=36,max=51))]
    pub key: u8,
    #[schemars(range(min=2,max=16))]
    pub count: u8,
    #[serde(default)]
    pub transient: bool,
    #[schemars(length(max=17))]
    pub boundaries: Option<Vec<u64>>,
    #[schemars(length(max=16))]
    pub keys: Option<Vec<u8>>,
}

#[derive(Serialize)]
pub(super) struct SliceMapping {
    pub key: u8,
    pub keys: Vec<u8>,
    pub cuts: Vec<u64>,
    #[serde(skip)]
    pub rate: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct DrumPad {
    pub file: String,
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub source_digest: Option<String>,
    pub name: String,
    #[serde(default)]
    pub frames: u64,
    #[serde(default)]
    pub settings: SampleSettings,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SampleMode {
    #[default]
    OneShot,
    Gate,
    Loop,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SampleSettings {
    pub start_frame: u64,
    pub end_frame: Option<u64>,
    pub root: Option<u8>,
    pub chromatic: bool,
    pub low_key: u8,
    pub high_key: u8,
    pub low_velocity: u8,
    pub high_velocity: u8,
    pub reverse: bool,
    pub gain_centidb: i32,
    pub pan: i32,
    pub tune_cents: i32,
    pub attack_ms: u32,
    pub decay_ms: u32,
    pub sustain: u8,
    pub release_ms: u32,
    pub mode: SampleMode,
    pub polyphony: u8,
    pub choke: u8,
    #[serde(skip_serializing_if = "zero")]
    pub round_robin: u8,
    #[serde(skip_serializing_if = "zero")]
    pub random_cents: u8,
    #[serde(skip_serializing_if = "zero")]
    pub random_centidb: u16,
    #[serde(skip_serializing_if = "zero")]
    pub loop_crossfade_frames: u32,
}

fn zero<T: Default + PartialEq>(n: &T) -> bool { *n == T::default() }

impl Default for SampleSettings {
    fn default() -> Self {
        Self {
            start_frame: 0, end_frame: None, root: None, chromatic: false, reverse: false,
            low_key: 0, high_key: 127, low_velocity: 1, high_velocity: 127,
            gain_centidb: 0, pan: 0, tune_cents: 0, attack_ms: 0, decay_ms: 0,
            sustain: 100, release_ms: 10, mode: SampleMode::OneShot, polyphony: 16, choke: 0,
            round_robin: 0, random_cents: 0, random_centidb: 0, loop_crossfade_frames: 0,
        }
    }
}

impl SampleSettings {
    pub(super) fn validate(&self, frames: u64) -> Result<()> {
        use crate::project::ensure;
        ensure(self.low_key <= self.high_key && self.high_key <= 127
            && self.low_velocity >= 1 && self.low_velocity <= self.high_velocity
            && self.high_velocity <= 127, "键区须在 0–127，力度区间须在 1–127，起点不能大于终点")?;
        let end = self.end_frame.unwrap_or(frames);
        ensure(end <= frames && end.saturating_sub(self.start_frame) >= 2, "采样区间至少包含两帧，结束位置不能超过源文件")?;
        ensure(self.root.is_none_or(|n| n <= 127) && (-3600..=3600).contains(&self.tune_cents),
            "根音须为 MIDI 0–127，移调范围为 ±3600 音分")?;
        ensure((-6000..=1200).contains(&self.gain_centidb) && (-100..=100).contains(&self.pan),
            "增益范围为 −60 至 +12 dB，声像范围为 ±100")?;
        ensure(self.attack_ms.max(self.decay_ms).max(self.release_ms) <= 10000 && self.sustain <= 100,
            "包络各段最长 10 秒，保持电平须为 0–100%")?;
        ensure(self.round_robin <= 16 && (self.round_robin == 0 || self.chromatic),
            "轮替组为 1–16，组内采样请启用跨键演奏并指定相同键区与力度区间，0 关闭")?;
        ensure(self.random_cents <= 100 && self.random_centidb <= 600, "随机范围限 100 音分、600 百分贝")?;
        ensure(self.loop_crossfade_frames == 0 || self.mode == SampleMode::Loop
            && u64::from(self.loop_crossfade_frames)*2 < end-self.start_frame,
            "循环交叉淡化须小于采样区间的一半，非循环时请设为零")?;
        ensure((1..=64).contains(&self.polyphony) && self.choke <= 16, "复音数须为 1–64，互斥组须为 0–16")
    }
}

impl DrumPad {
    pub(super) fn replace_source(&mut self, file: &str, name: &str, frames: u64) -> Result<()> {
        if self.frames > 0 {
            let scale = |n: u64| ((u128::from(n) * u128::from(frames) + u128::from(self.frames / 2))
                / u128::from(self.frames)) as u64;
            let s = &mut self.settings;
            s.start_frame = scale(s.start_frame);
            s.end_frame = s.end_frame.map(scale);
            s.loop_crossfade_frames = scale(s.loop_crossfade_frames.into()).try_into()?;
            s.validate(frames)?;
        }
        self.file = file.into();
        self.name = name.into();
        self.frames = frames;
        self.source_digest = None;
        Ok(())
    }

    pub(super) fn is_valid(&self) -> bool {
        super::project_assets::managed_audio_entry(&self.file)
            && self.source_digest.as_ref().is_none_or(|hash|hash.len()==64 && hash.bytes().all(|v|v.is_ascii_hexdigit()))
            && self.file.starts_with("pad-")
            && self.file.ends_with(".wav")
            && !self.name.is_empty()
            && self.name.chars().count() <= 96
            && (if self.frames == 0 { self.settings == SampleSettings::default() }
                else { self.settings.validate(self.frames).is_ok() })
    }
}

pub(super) fn mapping(engine: &super::engine::Engine, folder: &Path, pads: &BTreeMap<u8, DrumPad>) -> Result<PathBuf> {
    let mut content = String::from("<global> loop_mode=one_shot\n");
    if pads.is_empty() {
        content.push_str("<region> sample=*silence\n");
    }
    for (&key, pad) in pads {
        if !folder.join(&pad.file).is_file() {
            return Err(format!("找不到鼓垫素材 {}", pad.name).into());
        }
        let s = &pad.settings;
        let root = s.root.unwrap_or(key);
        let (lo, hi) = if s.chromatic { (s.low_key, s.high_key) } else { (key, key) };
        let end = s.end_frame.unwrap_or(pad.frames);
        // sfizz 反向读取整份采样，工程区间始终以正向原文件计帧。
        let (from, to) = if s.reverse { (pad.frames - end, pad.frames - s.start_frame) }
            else { (s.start_frame, end) };
        write!(content, "<group> polyphony={}\n<region> barstride_pad=1 lokey={lo} hikey={hi} pitch_keycenter={root}", s.polyphony)?;
        write!(content, " lovel={} hivel={}", s.low_velocity, s.high_velocity)?;
        if s.round_robin != 0 {
            let members: Vec<_> = pads.iter().filter_map(|(&k,p)| {
                let t = &p.settings;
                (t.round_robin == s.round_robin && (t.low_key,t.high_key,t.low_velocity,t.high_velocity)
                    == (lo,hi,s.low_velocity,s.high_velocity)).then_some(k)
            }).collect();
            write!(content," seq_length={} seq_position={}",members.len(),members.partition_point(|&k| k <= key))?;
        }
        if s.random_cents != 0 { write!(content," pitch_random={}",s.random_cents)?; }
        if s.random_centidb != 0 { write!(content," amp_random={}",f64::from(s.random_centidb)/100.)?; }
        if pad.frames > 0 { write!(content, " offset={from} end={to}")?; }
        if s.reverse { content.push_str(" direction=reverse"); }
        match s.mode {
            SampleMode::OneShot => content.push_str(" loop_mode=one_shot"),
            SampleMode::Gate => content.push_str(" loop_mode=no_loop"),
            SampleMode::Loop => {
                // sfizz 从循环起点之前取交叉淡化信号，在用户剪裁范围内预留这段起音。
                let start = from + u64::from(s.loop_crossfade_frames);
                write!(content, " loop_mode=loop_continuous loop_start={start} loop_end={}", to - 1)?;
                if s.loop_crossfade_frames != 0 {
                    let (rate,_) = engine.read_wav(&folder.join(&pad.file))?;
                    write!(content," loop_crossfade={}",f64::from(s.loop_crossfade_frames)/f64::from(rate))?;
                }
            }
        }
        if s.choke > 0 { write!(content, " group={} off_by={} off_mode=fast", s.choke, s.choke)?; }
        writeln!(content, " volume={} pan={} transpose={} tune={} ampeg_attack={} ampeg_decay={} ampeg_sustain={} ampeg_release={} sample=../{}",
            s.gain_centidb as f64 / 100., s.pan, s.tune_cents / 100, s.tune_cents % 100,
            s.attack_ms as f64 / 1000., s.decay_ms as f64 / 1000., s.sustain, s.release_ms as f64 / 1000., pad.file)?;
    }
    let cache = folder.join("drum-pad-cache");
    fs::create_dir_all(&cache)?;
    let path = cache.join(format!(
        "{}.sfz",
        content_id("drum-pads", content.as_bytes())
    ));
    if !path.is_file() {
        write_file(&path, |file| {
            file.write_all(content.as_bytes())?;
            Ok(())
        })?;
    }
    Ok(path)
}

pub(super) fn clean_mapping_cache(folder: &Path) -> Result<()> {
    let cache = folder.join("drum-pad-cache");
    if let Some(entries) = super::project_assets::read_asset_folder(&cache)? {
        for entry in entries {
            let entry = entry?;
            if entry.file_type()?.is_file()
                && entry.file_name().to_str().is_some_and(|name| {
                    name.strip_prefix("drum-pads-1-")
                        .and_then(|name| name.strip_suffix(".sfz"))
                        .is_some_and(|id| {
                            id.len() == 16 && id.bytes().all(|ch| ch.is_ascii_hexdigit())
                        })
                })
            {
                fs::remove_file(entry.path())?;
            }
        }
    }
    Ok(())
}

// 切点采用原文件的半开帧区间；同一素材只保存一份。
pub(super) fn cuts(path: &Path, rate: u32, pad: &DrumPad, count: u8, transient: bool) -> Result<Vec<u64>> {
    use crate::project::ensure;
    let start = pad.settings.start_frame;
    let end = pad.settings.end_frame.unwrap_or(pad.frames);
    let length = end.saturating_sub(start);
    let n = u64::from(count);
    ensure((2..=16).contains(&count) && length >= 2 * n, "切片数过多，每片至少两帧")?;
    if !transient {
        return Ok((0..=n).map(|i| start + i * length / n).collect());
    }
    let hop = u64::from((rate / 100).max(1));
    let mut envelope = vec![0.0_f64; length.div_ceil(hop) as usize];
    let mut pos = 0;
    super::reference_audio::read_audio_frames(path, start, length, |samples, sr, channels| {
        ensure(sr == rate, "采样率已变化")?;
        for frame in samples.chunks_exact(channels) {
            let energy = frame.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>() / channels as f64;
            ensure(energy.is_finite(), "采样包含无效数值")?;
            envelope[(pos / hop) as usize] += energy;
            pos += 1;
        }
        Ok(())
    })?;
    for v in &mut envelope { *v = (*v / hop as f64).sqrt(); }
    let mut hits = super::analysis::source_onsets(&envelope);
    // 能量上升最快的窗可能晚于弱起。回退到相邻的起音窗，避免把鼓头留给上一键。
    for (i, _) in &mut hits {
        if *i >= 2 && envelope[*i-2] < envelope[*i-1] * 0.1 && envelope[*i-1] > envelope[*i] * 0.01 {
            *i -= 1;
        }
    }
    hits.retain(|&(i, _)| i > 0 && i as u64 * hop + 2 <= length);
    hits.sort_by(|a,b| b.1.total_cmp(&a.1));
    ensure(!hits.is_empty(), "未找到可分割的瞬态，请尝试等分")?;
    let mut cuts = vec![start, end];
    cuts.extend(hits.iter().take(count as usize - 1).map(|&(i,_)| start + i as u64 * hop));
    cuts.sort_unstable();
    Ok(cuts)
}
