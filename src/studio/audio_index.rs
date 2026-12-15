//! 按素材内容和原始帧区间复用分析。工程移调和拉伸不改变源音高。
use super::{
    audio_plan::hash, project_assets::file_digest, reference_audio, song::Song,
    workbench::Workbench,
};
use crate::project::{Result, ensure, write_file};
use pitch_estimate::{PitchDetector, YinDetector};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, fs, path::Path};

const VERSION: &str = "yin-onset-1";

#[derive(Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub(super) clips: Option<Vec<u32>>,
    from_frame: Option<u64>,
    to_frame: Option<u64>,
    target_pitch: Option<f64>,
    target_seconds: Option<f64>,
    max_semitones: Option<f64>,
    nominal_pitch: Option<u8>,
    voiced: Option<bool>,
    feature: Option<String>,
    offset: Option<usize>,
    limit: Option<usize>,
}

#[derive(Serialize, Deserialize)]
struct Segment {
    from_frame: u64,
    to_frame: u64,
    f0_hz: Option<f32>,
    confidence: f32,
    feature: String,
    onset_strength: f64,
}

fn analyze(path: &Path, rate: u32, start: u64, end: u64) -> Result<Vec<Segment>> {
    let hop = (rate / 100) as usize;
    let mut mono = Vec::new();
    reference_audio::read_mono_frames(path, start, end - start, |block, sr| {
        ensure(
            sr == rate && block.iter().all(|s| s.is_finite()),
            "采样率已变化或采样值无效",
        )?;
        mono.extend_from_slice(block);
        Ok(())
    })?;
    ensure(mono.len() as u64 == end - start, "音频帧数已变化")?;
    let env: Vec<_> = mono
        .chunks(hop)
        .map(|frame| {
            (frame.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / frame.len() as f64).sqrt()
        })
        .collect();
    let mut hits = super::analysis::source_onsets(&env);
    if hits.first().is_none_or(|h| h.0 > 0) {
        hits.insert(0, (0, 0.));
    }
    hits.push((env.len(), 0.));
    let step = (rate / 12000).max(1) as usize;
    let sr = rate as f32 / step as f32;
    let window = (sr * 0.048).round() as usize;
    let mut detector = YinDetector::<f32>::new(window, window / 2)?.with_absolute_threshold(0.16);
    let mut segments = Vec::new();
    for pair in hits.windows(2) {
        let a = pair[0].0 * hop;
        let b = (pair[1].0 * hop).min(mono.len());
        let peak = env[pair[0].0..pair[1].0].iter().copied().fold(0., f64::max);
        let mut pitches = vec![];
        let mut count = 0;
        if peak >= 0.001 && b - a >= window * step {
            let samples: Vec<_> = mono[a..b]
                .chunks_exact(step)
                .map(|s| s.iter().sum::<f32>() / step as f32)
                .collect();
            let stride = (window / 2).max(samples.len() / 80);
            for frame in samples.windows(window).step_by(stride) {
                if frame.iter().map(|s| s * s).sum::<f32>() < window as f32 * 0.000001 {
                    continue;
                }
                count += 1;
                if let Some(p) = detector
                    .detect(frame, sr.round() as u32)
                    .filter(|p| (55.0..=1600.0).contains(&p.frequency) && p.clarity >= 0.75)
                {
                    pitches.push((p.frequency, p.clarity));
                }
            }
        }
        pitches.sort_unstable_by(|x, y| x.0.total_cmp(&y.0));
        let median = pitches.get(pitches.len() / 2).map(|p| p.0);
        let confidence = median.map_or(0., |hz| {
            pitches
                .iter()
                .filter(|p| (p.0 / hz).log2().abs() < 1. / 12.)
                .map(|p| p.1)
                .sum::<f32>()
                / count as f32
        });
        let f0_hz = median.filter(|_| confidence >= 0.45);
        let feature = if peak < 0.001 {
            "silence"
        } else if f0_hz.is_none() {
            "unpitched"
        } else if (b - a) as f64 >= rate as f64 * 0.35 && confidence >= 0.8 {
            "sustained"
        } else {
            "pitched"
        };
        segments.push(Segment {
            from_frame: start + a as u64,
            to_frame: start + b as u64,
            f0_hz,
            confidence,
            feature: feature.into(),
            onset_strength: pair[0].1,
        });
    }
    Ok(segments)
}

impl Query {
    pub(super) fn search(&self, wb: &Workbench, song: &Song, cached_only: bool) -> Result<Value> {
        let limit = self.limit.unwrap_or(20);
        ensure(
            (1..=100).contains(&limit)
                && self.target_pitch.is_none_or(|p| (0.0..=127.0).contains(&p))
                && self.target_seconds.is_none_or(|s| s > 0. && s <= 720.)
                && self
                    .max_semitones
                    .is_none_or(|n| (0.0..=24.0).contains(&n) && self.target_pitch.is_some())
                && self.nominal_pitch.is_none_or(|n| n <= 127)
                && self
                    .feature
                    .as_deref()
                    .is_none_or(|f| matches!(f, "pitched" | "sustained" | "unpitched" | "silence")),
            "检索参数无效",
        )?;
        let ids = self.clips.clone().unwrap_or_else(|| {
            song.tracks
                .iter()
                .flat_map(|t| t.audio_clips.iter().map(|c| c.id))
                .collect()
        });
        ensure(
            (1..=512).contains(&ids.len())
                && ids.iter().collect::<BTreeSet<_>>().len() == ids.len(),
            "请选择 1–512 个不同音频片段",
        )?;
        ensure(
            ids.len() == 1
                || self.from_frame.is_none()
                    && self.to_frame.is_none()
                    && self.nominal_pitch.is_none(),
            "帧区间与标称音高限单片段查询",
        )?;
        let dir = wb.path.with_extension("barstride-audio");
        let mut verified = BTreeSet::new();
        let mut matches = Vec::new();
        let mut cache_hits = 0;
        let mut cuts = Vec::new();
        let single = ids.len() == 1;
        let mut seconds = 0.;
        let mut frames = 0;
        for id in ids {
            let (track, c) = song.audio_clip(id).ok_or("未找到音频片段")?;
            let sha = hash(song, &c.file)?;
            let lo = self.from_frame.unwrap_or(c.offset);
            let hi = self.to_frame.unwrap_or(c.offset + c.frames);
            ensure(
                c.offset <= lo && lo < hi && hi <= c.offset + c.frames,
                "查询超出片段源帧区间",
            )?;
            seconds += (hi - lo) as f64 / c.sample_rate as f64;
            frames += hi - lo;
            ensure(
                seconds <= 180.001 && frames <= 180 * 96000,
                "请按片段或源帧区间分批检索，每次最多 180 秒、1728 万帧",
            )?;
            let path = dir.join(&c.file);
            if verified.insert(&c.file) {
                ensure(file_digest(&path)?.0 == sha, "音频素材已变化，请重新校验")?;
            }
            let digest = Sha256::digest(format!("{VERSION}-{sha}-{lo}-{hi}-{}", c.sample_rate));
            let key = format!("index-{}.json", super::project_assets::hex(&digest));
            let file = dir.join(key);
            let parts = if let Some(saved) = fs::symlink_metadata(&file)
                .ok()
                .filter(|meta| meta.is_file() && meta.len() <= 1024 * 1024)
                .and_then(|_| fs::read(&file).ok())
                .and_then(|v| serde_json::from_slice::<Vec<Segment>>(&v).ok())
                .filter(|v| {
                    v.first().is_some_and(|s| s.from_frame == lo)
                        && v.last().is_some_and(|s| s.to_frame == hi)
                        && v.windows(2).all(|w| w[0].to_frame == w[1].from_frame)
                        && v.iter().all(|s| {
                            s.from_frame < s.to_frame
                                && s.f0_hz.is_none_or(|hz| (55.0..=1600.0).contains(&hz))
                        })
                }) {
                cache_hits += 1;
                saved
            } else {
                ensure(
                    !cached_only,
                    "请先用 search_audio 对相同片段和源帧区间建立索引",
                )?;
                let parts = analyze(&path, c.sample_rate, lo, hi)?;
                write_file(&file, |f| Ok(serde_json::to_writer(f, &parts)?))?;
                parts
            };
            if single {
                cuts.extend(parts.iter().skip(1).map(|p| p.from_frame));
            }
            for part in parts {
                let pitch = part.f0_hz.map(|f| 69. + 12. * (f64::from(f) / 440.).log2());
                let shift = self.target_pitch.zip(pitch).map(|(target, p)| target - p);
                if self.voiced.is_some_and(|v| v != pitch.is_some())
                    || self.feature.as_ref().is_some_and(|f| f != &part.feature)
                    || self.target_pitch.is_some()
                        && shift.is_none_or(|d| d.abs() > self.max_semitones.unwrap_or(24.))
                {
                    continue;
                }
                let duration = (part.to_frame - part.from_frame) as f64 / c.sample_rate as f64;
                let ratio = self.target_seconds.map(|s| s / duration);
                if ratio.is_some_and(|r| !(0.25..=4.).contains(&r)) {
                    continue;
                }
                let score = shift.unwrap_or_default().abs() + ratio.unwrap_or(1.).log2().abs() * 4.;
                let note = pitch.map(|p| {
                    let m = p.round() as usize;
                    format!(
                        "{}{}",
                        [
                            "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"
                        ][m % 12],
                        m as i32 / 12 - 1
                    )
                });
                let mut row = serde_json::to_value(&part)?;
                row.as_object_mut().unwrap().extend(json!({"clip":id,"track":track.id,"sha256":sha,"sample_rate":c.sample_rate,"duration_s":duration,
                    "start_s":(part.from_frame-c.offset) as f64/c.sample_rate as f64,"end_s":(part.to_frame-c.offset) as f64/c.sample_rate as f64,
                    "voiced":pitch.is_some(),"note":note,"pitch":pitch,"semitones":shift.map(|s|s.round() as i32),"stretch_ratio":ratio,
                    "nominal_delta":pitch.zip(self.nominal_pitch).map(|(p,key)|p-f64::from(key)),"locked":song.clip_agent_locked(id) || track.frozen.is_some()}).as_object().unwrap().clone());
                matches.push((score, row));
            }
        }
        matches.sort_by(|a, b| a.0.total_cmp(&b.0));
        let total = matches.len();
        let offset = self.offset.unwrap_or(0);
        let rows: Vec<_> = matches
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|m| m.1)
            .collect();
        let next = offset.saturating_add(rows.len());
        Ok(
            json!({"algorithm":VERSION,"cuts":cuts,"cache_hits":cache_hits,"total":total,"next_offset":(next<total).then_some(next),"matches":rows}),
        )
    }
}
impl super::session::StudioSession {
    pub fn search_audio(&self, query: Query) -> Result<Value> {
        query.search(&self.workbench, &self.workbench.project, false)
    }
}
