//! 以片段原始采样帧定位，候选和分析共用同一份带来源的检测结果。
pub(super) mod compare;
mod neural;
mod calibration;
mod decay;
mod piano;
mod pedals;
pub(crate) use neural::available as model_availability;
mod pitch;
pub(crate) mod stems;
pub use compare::Compare;
pub(crate) use compare::{run as compare_project, staged as compare_staged};
mod verify;
pub use verify::Verify;
mod feedback;
mod rhythm;
mod separate;
mod tracking;
mod windows;
mod structure;
mod reconstruct;
pub use reconstruct::Reconstruction;
mod background;
pub(crate) use background::{AnalysisJob, QueryJob};
use super::{
    reference_audio,
    session::StudioSession,
    song::{AudioClip, BuiltinInstrument, BuiltinPreset, Change, Note, Song, TrackRole},
    workbench::{CandidateGroup, Workbench},
};
use crate::project::{Result, ensure, write_file};
pub use feedback::Check;
use pitch::DetectedNote;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, io::Write, path::Path};

#[derive(Deserialize, JsonSchema, Clone, Copy, Default)]
pub struct Window {
    pub clip: u32,
    pub start_s: Option<f64>,
    pub end_s: Option<f64>,
}
#[derive(Deserialize, JsonSchema, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Focus {
    #[default]
    Full,
    Notes,
    Rhythm,
    Spectrum,
    Summary,
    Guide,
    Structure,
}
#[derive(Default, Deserialize, JsonSchema)]
pub struct Query {
    pub crosscheck: Option<Vec<String>>,
    pub voice_id: Option<u64>,
    pub backend: Option<String>,
    pub stem: Option<String>,
    pub follow_at_s: Option<f64>,
    #[serde(flatten)]
    pub window: Window,
    pub focus: Option<Focus>,
    pub role: Option<String>,
    pub below_confidence: Option<f32>,
    pub step_s: Option<f64>,
    pub offset: Option<usize>,
    pub limit: Option<usize>,
    pub prompt: Option<String>,
}
#[derive(Default, Deserialize, JsonSchema)]
pub struct Proposal {
    pub voice_id: Option<u64>,
    pub backend: Option<String>,
    pub stem: Option<String>,
    pub follow_at_s: Option<f64>,
    #[serde(flatten)]
    pub window: Window,
    pub track: Option<u32>,
    pub instrument: Option<String>,
    pub role: Option<String>,
    pub rationale: Option<String>,
    pub min_confidence: Option<f32>,
    pub expected_source: Option<String>,
    pub mode: Option<String>,
    pub align_to_beats: Option<bool>,
    pub corrections: Option<Vec<Correction>>,
    pub performance: Option<reconstruct::Performance>,
    pub region_frames: Option<[u64; 2]>,
    pub depends_on: Option<Vec<u32>>,
}
#[derive(Deserialize, JsonSchema)]
pub struct Listen {
    pub stem: Option<String>,
    pub follow_at_s: Option<f64>,
    pub gain_db: Option<f32>,
    pub boost_weak: Option<bool>,
    #[serde(flatten)]
    pub window: Window,
    pub role: Option<String>,
}
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Evidence {
    pub bpm_tenths: u32,
    pub source_id: String,
    pub algorithm: String,
    pub start_frame: u64,
    pub end_frame: u64,
    pub sample_rate: u32,
    pub role: Option<String>,
    pub notes: Vec<DetectedNote>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_frames: Option<[u64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_track_sound: Option<(BuiltinInstrument, Option<BuiltinPreset>)>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub performance: Option<reconstruct::Performance>,
}
#[derive(Clone)]
struct Input<'a> {
    clip: &'a AudioClip,
    start: u64,
    samples: Vec<f32>,
    side: Vec<f32>,
    core: std::ops::Range<usize>,
    id: String,
}
const ALGORITHM: &str = "polyphonic-v13";
pub(crate) fn tone_source(
    wb: &Workbench,
    clip: u32,
    start: f64,
    end: f64,
    stem: bool,
) -> Result<String> {
    let input = Window {
        clip,
        start_s: Some(start),
        end_s: Some(end),
    }
    .load(wb, &wb.project, stem)?;
    Ok(crate::studio::analysis::content_id(
        "reference",
        &serde_json::to_vec(&(input.clip, input.id))?,
    ))
}

pub(crate) fn stem_audio(
    wb: &Workbench,
    clip: u32,
    start_s: f64,
    end_s: f64,
    stem: &str,
) -> Result<(Vec<[f32; 2]>, u32)> {
    let mut x = Window {
        clip,
        start_s: Some(start_s),
        end_s: Some(end_s),
    }
    .load(wb, &wb.project, true)?;
    neural::isolate(&mut x, stem)?;
    ensure(x.clip_rms() > 0.00032, "分离轨接近静音，请换时段或声部")?;
    Ok((x.frames().collect(), x.clip.sample_rate))
}

fn prepare(x: &mut Input, stem: Option<&str>, algorithm: &str) -> Result<()> {
    if let Some(name) = stem {
        neural::isolate(x, name)?;
    }
    x.id = neural::fingerprint(&x.id, algorithm);
    Ok(())
}
fn detect(
    x: &Input,
    backend: Option<&str>,
    stem: Option<&str>,
    align: bool,
    follow: Option<f64>,
) -> Result<Vec<DetectedNote>> {
    if stem.is_some() && x.clip_rms() < 0.00032 {
        return Ok(vec![]);
    }
    let mut notes = if backend == Some("basic_pitch") {
        ensure(follow.is_none(), "主线锚点仅适用于 DSP")?;
        neural::notes(x, stem)?
    } else {
        x.notes(align, follow)?
    };
    if let Some(name) = stem {
        notes.retain(|n| (name == "drums") == (n.role == "drums"));
        if name == "drums" {
            neural::drum_attacks(x, &mut notes);
        }
        for n in &mut notes {
            n.evidence["stem"] = json!(name);
            if name == "bass" || name == "vocals" {
                n.role = if name == "bass" { "bass" } else { "lead" }.into();
            }
        }
        if matches!(name, "piano" | "guitar") && follow.is_none() {
            tracking::upper_line(
                &mut notes,
                x.clip_samples(),
                x.side.get(x.core.clone()).unwrap_or_default(),
                x.clip.sample_rate,
            );
        }
        pitch::connect_voices(&mut notes);
    }
    Ok(notes)
}
fn check_role(role: Option<&str>) -> Result<()> {
    ensure(
        matches!(
            role,
            None | Some("lead" | "bass" | "accompaniment" | "drums")
        ),
        "请选择 lead、bass、accompaniment 或 drums",
    )
}
impl Window {
    fn load<'a>(&self, wb: &Workbench, song: &'a Song, context: bool) -> Result<Input<'a>> {
        let (_, clip) = song.audio_clip(self.clip).ok_or("未找到音频片段")?;
        self.load_clip(wb, clip, context)
    }

    fn load_clip<'a>(
        &self,
        wb: &Workbench,
        clip: &'a AudioClip,
        context: bool,
    ) -> Result<Input<'a>> {
        let rate = clip.sample_rate as f64;
        let start_s = self.start_s.unwrap_or(0.);
        let end_s = self
            .end_s
            .unwrap_or((start_s + 30.).min(clip.frames as f64 / rate));
        ensure(
            start_s.is_finite() && start_s >= 0. && end_s.is_finite() && end_s > start_s,
            "请提供有效的片段内秒数范围",
        )?;
        let start = (start_s * rate).round() as u64;
        let end = (end_s * rate).round() as u64;
        let limit = if context { 180 } else { 30 };
        ensure(
            start < end && end <= clip.frames && end - start <= limit * clip.sample_rate as u64,
            if context {
                "分析范围须在片段内，最长 180 秒"
            } else {
                "试听、核对或单音转录窗口须在片段内，最长 30 秒"
            },
        )?;
        // 拍点与声部连接需要相邻乐句，输出、试听、编辑仍严格裁回请求范围。
        let pad = if context {
            8 * clip.sample_rate as u64
        } else {
            0
        };
        Self::read(wb, clip, start, end, pad)
    }

    fn read<'a>(
        wb: &Workbench,
        clip: &'a AudioClip,
        start: u64,
        end: u64,
        pad: u64,
    ) -> Result<Input<'a>> {
        let left = start.saturating_sub(pad);
        let right = (end + pad).min(clip.frames);
        let core = (start - left) as usize..(end - left) as usize;
        let mut samples = Vec::with_capacity((right - left) as usize);
        let mut side = Vec::new();
        let file = wb.path.with_extension("barstride-audio").join(&clip.file);
        let mut hash = Sha256::new();
        hash.update(clip.sample_rate.to_le_bytes());
        hash.update((clip.offset + start).to_le_bytes());
        if left != start || right != end {
            hash.update((start - left).to_le_bytes());
            hash.update((end - start).to_le_bytes());
        }
        reference_audio::read_audio_frames(
            &file,
            clip.offset + left,
            right - left,
            |block, sr, channels| {
                ensure(
                    sr == clip.sample_rate && block.iter().all(|x| x.is_finite()),
                    "素材采样率变化或含无效采样",
                )?;
                if channels == 2 {
                    samples.extend(block.chunks_exact(2).map(|f| f[0] * 0.5 + f[1] * 0.5));
                    side.extend(block.chunks_exact(2).map(|f| f[1] * 0.5 - f[0] * 0.5));
                } else {
                    samples.extend_from_slice(block);
                }
                // 同样的单声道混音也可能有不同的声部定位，来源校验覆盖原始通道。
                for x in block {
                    hash.update(x.to_le_bytes());
                }
                Ok(())
            },
        )?;
        Ok(Input {
            clip,
            start,
            samples,
            side,
            core,
            id: hash.finalize().iter().map(|b| format!("{b:02x}")).collect(),
        })
    }
}
impl Input<'_> {
    fn frames(&self) -> impl Iterator<Item = [f32; 2]> + '_ {
        self.core.clone().map(|i| {
            let m = self.samples[i];
            let s = self.side.get(i).copied().unwrap_or_default();
            [m - s, m + s]
        })
    }
    fn clip_rms(&self) -> f64 {
        feedback::stereo_rms(self.clip_samples(), self.side.get(self.core.clone()))
    }
    fn clip_samples(&self) -> &[f32] {
        &self.samples[self.core.clone()]
    }
    fn notes(&self, align: bool, follow: Option<f64>) -> Result<Vec<DetectedNote>> {
        let rate = self.clip.sample_rate;
        let mut notes = windows::analyze(&self.samples, &self.side, rate);
        ensure(
            follow.is_none_or(|at| (0.0..self.duration()).contains(&at)),
            "主线参照须在窗口内",
        )?;
        let start = self.core.start as f64 / rate as f64;
        tracking::resolve(
            &mut notes,
            &self.samples,
            &self.side,
            rate,
            follow.map(|at| start + at),
        )?;
        if align {
            align_lead(&mut notes, self);
            // 保留原检测序号用于局部修订；校时后已在窗口外的余响不再触发音符。
            let left = self.core.start as f64 / rate as f64;
            let right = self.core.end as f64 / rate as f64;
            for n in &mut notes {
                if let Some(raw) = n.evidence["raw_seconds"].as_array() {
                    let (a, b) = (raw[0].as_f64().unwrap(), raw[1].as_f64().unwrap());
                    if (a < right && b > left) != (n.start_s < right && n.end_s > left) {
                        n.evidence["outside_window"] = json!(true);
                        n.start_s = a;
                        n.end_s = b;
                    }
                }
            }
        }
        Ok(windows::crop(
            notes,
            self.core.start as f64 / rate as f64,
            self.core.end as f64 / rate as f64,
        ))
    }
    fn rhythm(&self) -> Value {
        let rate = self.clip.sample_rate as f64;
        let left = self.core.start as f64 / rate;
        let right = self.core.end as f64 / rate;
        let mut result = rhythm::analyze(&self.samples, self.clip.sample_rate);
        let inside = |v: &Value| v.as_f64().is_some_and(|s| (left..right).contains(&s));
        let keep: Vec<_> = result["beats"]
            .as_array()
            .into_iter()
            .flatten()
            .map(inside)
            .collect();
        for key in ["beat_strengths", "timing_deviations_ms"] {
            if let Some(xs) = result[key].as_array_mut() {
                let mut indices = keep.iter();
                xs.retain(|_| indices.next() == Some(&true));
            }
        }
        for key in ["beats", "downbeats", "onsets", "tempo_map"] {
            if let Some(xs) = result[key].as_array_mut() {
                xs.retain_mut(|v| {
                    let t = if v.is_object() { &mut v["seconds"] } else { v };
                    if !inside(t) {
                        return false;
                    }
                    *t = json!(t.as_f64().unwrap() - left);
                    true
                });
            }
        }
        result
    }
    fn duration(&self) -> f64 {
        self.core.len() as f64 / self.clip.sample_rate as f64
    }
    fn span(&self, song: &Song) -> std::ops::Range<u32> {
        let timing = song.timing();
        let begin =
            timing.seconds(self.clip.start) + self.start as f64 / self.clip.sample_rate as f64;
        timing.tick_at_seconds(begin)..timing.tick_at_seconds(begin + self.duration())
    }
    fn info(&self) -> Value {
        let from = self.clip.offset + self.start;
        json!({"clip":self.clip.id,"source_id":self.id,"sample_rate":self.clip.sample_rate,
          "start_frame":from,"end_frame":from+self.core.len() as u64,
          "context_frames":[self.core.start,self.samples.len()-self.core.end],"clip_offset_s":self.start as f64/self.clip.sample_rate as f64,"duration_s":self.duration(),
          "next_start_s":(self.start+(self.core.len() as u64)<self.clip.frames).then(||(self.start+self.core.len() as u64) as f64/self.clip.sample_rate as f64)})
    }
}
fn spectrum(samples: &[f32], side: &[f32], rate: u32) -> Value {
    use rustfft::{FftPlanner, num_complex::Complex32};
    let len = (rate as usize / 6).next_power_of_two();
    let fft = FftPlanner::new().plan_fft_forward(len);
    let mut bins = vec![0_f32; len / 2];
    let mut buf = vec![Complex32::default(); len];
    for part in samples.chunks(len).chain(side.chunks(len)) {
        buf.fill(Complex32::default());
        for (i, &x) in part.iter().enumerate() {
            buf[i].re = x
                * (std::f32::consts::PI * (i as f32 + 0.5) / part.len() as f32)
                    .sin()
                    .powi(2);
        }
        fft.process(&mut buf);
        for (v, y) in bins.iter_mut().zip(&buf) {
            *v += y.norm_sqr();
        }
    }
    let mut peaks: Vec<_> = (1..bins.len() - 1)
        .filter(|&i| bins[i] > bins[i - 1] && bins[i] >= bins[i + 1])
        .collect();
    peaks.sort_by(|&a, &b| bins[b].total_cmp(&bins[a]));
    let max = peaks.first().map_or(1., |&i| bins[i]);
    json!(peaks.iter().take(16).map(|&i|json!({"hz":i as f64*rate as f64/len as f64,"relative_db":10.*(bins[i]/max).log10()})).collect::<Vec<_>>())
}
#[test]
fn spectrum_keeps_out_of_phase_notes() {
    let high: Vec<_> = (0..8192)
        .map(|i| (std::f32::consts::TAU * 1000. * i as f32 / 32768.).sin())
        .collect();
    let silence = vec![0.; high.len()];
    assert_eq!(spectrum(&silence, &high, 32768)[0]["hz"], 1000.);
    assert_eq!(
        spectrum(&high, &[], 32768),
        spectrum(&silence, &high, 32768)
    );
    assert_eq!(spectrum(&silence, &[], 32768), json!([]));
}
impl Query {
    // 各检测器共用一次读取的 PCM，各自保留原始序号、来源摘要与分页。
    fn guide(&self, x: Input<'_>, song: &Song, checks: &[String]) -> Result<Value> {
        let limit = self.limit.unwrap_or(64);
        let offset = self.offset.unwrap_or(0);
        ensure(x.duration() <= 16. && (1..=128).contains(&limit), "逐音指南最长 16 秒，每页 1–128 个事件")?;
        ensure(self.backend.as_deref().is_none_or(|v| v == "dsp") && self.stem.is_none()
            && self.follow_at_s.is_none() && self.role.is_none() && self.voice_id.is_none()
            && self.below_confidence.is_none() && self.step_s.is_none(),
            "guide 使用完整原声和原始时间，按需用 crosscheck 指定交叉核对来源")?;
        ensure(checks.len() <= 3 && checks.iter().enumerate().all(|(i, s)| {
            !checks[..i].contains(s) && (s == "mix" || neural::STEMS.contains(&s.as_str()))
        }), "crosscheck 最多选三个不同来源，使用 mix 或分轨名")?;
        let timing = song.timing();
        let base = (x.clip.clock_start(&timing) as f64 / timing.frame_units() as f64 + x.start as f64)
            / x.clip.sample_rate as f64;
        let models = neural::available();
        let page = |input: &Input<'_>, notes: &[DetectedNote], algorithm: &str, stem: Option<&str>| {
            let events = notes.iter().enumerate().skip(offset).take(limit).map(|(i,n)| {
                let tick = timing.tick_at_seconds(base + n.start_s);
                let end = timing.tick_at_seconds(base + n.end_s);
                json!([i,n.start_s,n.end_s,n.pitch,n.velocity,n.role,n.evidence["voice"],tick,end,
                    n.alternatives,n.evidence["alternative_voice"],n.evidence["instrument_risk"],n.confidence])
            }).collect::<Vec<_>>();
            json!({"algorithm":algorithm,"stem":stem,"source":input.info(),"total":notes.len(),
                "next_offset":offset.checked_add(limit).filter(|i| *i<notes.len()),"events":events})
        };
        let mut dsp = x.clone();
        prepare(&mut dsp, None, ALGORITHM)?;
        let notes = detect(&dsp, None, None, false, None)?;
        let mut result = page(&dsp, &notes, ALGORITHM, None);
        let beat = x.rhythm();
        result["rhythm"] = json!({"bpm":beat["bpm"],"confidence":beat["confidence"],
            "tempo_candidates":beat["tempo_candidates"],"beats":beat["beats"]});
        result["ticks_per_quarter"] = json!(crate::project::TICKS_PER_BEAT);
        result["columns"] = json!(["index","start_s","end_s","pitch","velocity","role","voice_id",
            "project_tick","project_end_tick","alternative_pitches","alternative_voice","risk","confidence"]);
        let mut other = Vec::new();
        for name in checks {
            let stem = (name != "mix").then_some(name.as_str());
            let backend = if name == "drums" { "dsp" } else { "basic_pitch" };
            let algorithm = neural::algorithm(Some(backend), stem, None)?;
            let compare = || -> Result<Value> {
                let mut input = x.clone();
                prepare(&mut input, stem, &algorithm)?;
                let hits = detect(&input, Some(backend), stem, false, None)?;
                let mut out = page(&input, &hits, &algorithm, stem);
                out["against_mix"] = verify::against_mix(&notes, &hits, offset, limit);
                Ok(out)
            };
            other.push(match compare() {
                Ok(data) => data,
                Err(e) => json!({"algorithm":algorithm,"stem":stem,"issue":e.to_string()}),
            });
        }
        result["crosscheck"] = Value::Array(other);
        result["models"] = models;
        Ok(result)
    }

    pub(crate) fn analyze(
        self,
        wb: &Workbench,
        song: &Song,
        requested: &str,
        auto: bool,
    ) -> Result<Value> {
        if is_long(self.backend.as_deref()) || self.focus == Some(Focus::Structure) {
            return self.analyze_long(wb, song);
        }
        if self.focus == Some(Focus::Guide) {
            return self.guide(self.window.load(wb, song, true)?, song, self.crosscheck.as_deref().unwrap_or_default());
        }
        ensure(self.crosscheck.is_none(), "crosscheck 仅用于 focus=guide 或 structure")?;
        let mut x = self.window.load(wb, song, true)?;
        let stem = self.stem.as_deref();
        let algorithm = neural::algorithm(self.backend.as_deref(), stem, self.follow_at_s)?;
        prepare(&mut x, stem, &algorithm)?;
        let rate = x.clip.sample_rate;
        check_role(self.role.as_deref())?;
        let cutoff = self.below_confidence.unwrap_or(1.);
        let limit = self.limit.unwrap_or(64);
        let offset = self.offset.unwrap_or(0);
        let step = self.step_s.unwrap_or(2.);
        ensure(
            (0.0..=1.).contains(&cutoff)
                && (1..=256).contains(&limit)
                && (0.25..=8.).contains(&step),
            "置信度为 0–1，分页 1–256，和弦窗口 0.25–8 秒",
        )?;
        let task = precision(
            self.prompt
                .as_deref()
                .filter(|p| !p.trim().is_empty())
                .unwrap_or(match self.focus {
                    Some(Focus::Rhythm) => "节奏",
                    Some(Focus::Spectrum) => "频谱",
                    Some(Focus::Summary) => "听感",
                    _ => "逐音扒谱",
                }),
        );
        let minimum = task["minimum"].as_str().unwrap_or("standard");
        let level = if !auto {
            requested
        } else if minimum == "enhanced" || requested == "enhanced" {
            "enhanced"
        } else if minimum == "standard" || requested == "standard" {
            "standard"
        } else {
            "light"
        };
        let focus = self.focus.unwrap_or_else(|| match task["kind"].as_str() {
            Some("rhythm") => Focus::Rhythm,
            Some("spectrum") => Focus::Spectrum,
            Some("listening") if level == "light" => Focus::Summary,
            Some("measurement") => Focus::Summary,
            Some("harmony" | "transcription") if level != "enhanced" => Focus::Notes,
            _ => Focus::Full,
        });
        ensure(
            self.voice_id
                .is_none_or(|id| id > 0 && matches!(focus, Focus::Notes | Focus::Full)),
            "voice_id 从 1 开始，请选择 notes 或 full",
        )?;
        let mut result = json!({"source":x.info(),"algorithm":algorithm,"stem":stem,"models":neural::available(),"task":task,"assist":level,
               "guidance":"乐器名是待核对假设。先用 render_source 听原混音，分离可选。疑似钢琴用 match_timbre 的 family=piano，已有 MIDI 时指定 track 和工程小节同窗试奏。再用 compare_transcription 检查 unison_layers 和 repair_windows，核对鼓、泛音与八度。"});
        if stem.is_some() {
            result["stem_rms_dbfs"] = json!(20. * x.clip_rms().max(1e-10).log10());
            result["weak_stem"] = json!(x.clip_rms() < 0.00032);
        }
        if task["measure"] == true {
            result["measurement_tool"] = json!("analyze_mix");
        }
        if focus == Focus::Summary {
            result["audition_tool"] = json!("render_source");
        }
        if matches!(focus, Focus::Full | Focus::Rhythm) {
            result["rhythm"] = x.rhythm();
        }
        if matches!(focus, Focus::Spectrum | Focus::Full) {
            let side = x.side.get(x.core.clone()).unwrap_or_default();
            result["peaks"] = spectrum(x.clip_samples(), side, rate);
        }
        if matches!(focus, Focus::Notes | Focus::Full) {
            let notes = detect(&x, self.backend.as_deref(), stem, false, self.follow_at_s)?;
            let mut risks = vec![[0u32; 3]; (x.duration() / step).ceil() as usize];
            for n in &notes {
                if n.role != "drums" {
                    for item in risks
                        .iter_mut()
                        .take((n.end_s / step).ceil() as usize)
                        .skip((n.start_s / step) as usize)
                    {
                        item[0] += 1;
                        item[1] += u32::from(n.evidence["instrument_risk"].is_string());
                        item[2] += u32::from(n.evidence["drum_overlap"] == true);
                    }
                }
            }
            result["instrument_windows"] = json!(risks);
            result["chords"] = pitch::chords(&notes, x.duration(), step);
            result["voice_checks"] = json!(notes.iter().filter(|n|n.role=="lead" && n.evidence["voice_review"].is_object())
                .map(|n|json!({"start_s":n.start_s,"end_s":n.end_s,"pitch":n.pitch,"match":n.evidence["voice_review"]})).collect::<Vec<_>>());
            let mut roles = BTreeMap::new();
            for n in &notes {
                *roles.entry(&n.role).or_insert(0usize) += 1;
            }
            result["roles"] = json!(roles);
            let mut lines = BTreeMap::new();
            for n in &notes {
                if let Some(id) = n.evidence["voice"].as_u64() {
                    let row = lines
                        .entry(id)
                        .or_insert((0usize, n.start_s, n.end_s, n.pitch, n.pitch, 0usize, 0usize));
                    row.0 += 1;
                    row.2 = row.2.max(n.end_s);
                    row.3 = row.3.min(n.pitch);
                    row.4 = row.4.max(n.pitch);
                    row.5 += usize::from(n.role == "lead");
                    row.6 += usize::from(n.evidence["alternative_voice"].is_number());
                }
            }
            let mut lines: Vec<_> = lines.into_iter().collect();
            lines.sort_by_key(|(id, row)| (self.voice_id != Some(*id), std::cmp::Reverse(row.0)));
            result["voice_count"] = json!(lines.len());
            result["voices"]=json!(lines.iter().take(16).map(|(id,v)|json!({"voice_id":id,"count":v.0,"start_s":v.1,"end_s":v.2,"pitch_range":[v.3,v.4],"lead_notes":v.5,"ambiguous":v.6})).collect::<Vec<_>>());
            let filtered: Vec<_> = notes
                .iter()
                .enumerate()
                .filter(|(_, n)| {
                    n.confidence <= cutoff
                        && self.role.as_ref().is_none_or(|r| n.role == *r)
                        && self.voice_id.is_none_or(|id| n.evidence["voice"] == id)
                })
                .collect();
            result["total"] = json!(filtered.len());
            result["notes"]=json!(filtered.iter().skip(offset).take(limit).map(|(id,n)|{
                let mut v=if level=="enhanced" || self.focus.is_some(){json!(n)}else{json!({"pitch":n.pitch,"role":n.role,"start_s":n.start_s,"end_s":n.end_s,"confidence":n.confidence})};
                v["index"]=json!(id);
                v["voice_id"]=n.evidence["voice"].clone();
                let frame=|t:f64| x.clip.offset+x.start+(t*rate as f64).round() as u64;
                v["source_frames"]=json!([frame(n.start_s),frame(n.end_s)]);
                v
            }).collect::<Vec<_>>());
            result["next_offset"] =
                json!(offset.checked_add(limit).filter(|&n| n < filtered.len()));
        }
        if let Some(chords) = result["chords"].as_array() {
            let rows: Vec<_> = chords
                .iter()
                .map(|c| {
                    let a = c["start_s"].as_f64().unwrap();
                    let b = c["end_s"].as_f64().unwrap();
                    let voice = (task["melody"] == true
                        || self.role.as_deref() == Some("lead")
                        || task["kind"] == "transcription" && task["chords"] != true)
                        && result["voice_checks"].as_array().is_some_and(|checks| {
                            checks.iter().any(|v| {
                                v["match"]["changed"] != true
                                    && v["start_s"].as_f64().unwrap() < b
                                    && v["end_s"].as_f64().unwrap() > a
                            })
                        });
                    let harmonic = task["chords"] == true
                        || task["bass"] == true
                        || self.role.is_none() && task["melody"] != true;
                    let risk=&result["instrument_windows"][(a/step).round() as usize];
                    let suspect=risk[1].as_u64().unwrap_or(0);
                    let uncertain=risk[2].as_u64().unwrap_or(0)>0 || (suspect>=3 && 5*suspect>=2*risk[0].as_u64().unwrap_or(0));
                    let issue = if voice {
                        "voice"
                    } else if harmonic
                        && c["ambiguous"] == true
                        && c["bass"].is_string()
                        && c["root"].is_string()
                        && c["bass"] != c["root"]
                    {
                        "inversion"
                    } else if harmonic
                        && (c["ambiguous"] == true
                            || c["confidence"].as_f64().unwrap_or_default() < 0.56)
                    {
                        "harmony"
                    } else if uncertain {
                        "instrument"
                    } else {
                        "none"
                    };
                    let weak = issue != "none";
                    let level = if !auto {
                        requested
                    } else if weak || task["kind"] == "transcription" {
                        "enhanced"
                    } else {
                        "standard"
                    };
                    json!({"start_s":a,"end_s":b,"assist":level,"weak":weak,"issue_kind":issue,"check_instrument":uncertain,"uncertain_timbres":suspect,"drum_overlap":risk[2]})
                })
                .collect();
            result.as_object_mut().unwrap().remove("instrument_windows");
            result["windows"] = json!(rows);
        }
        Ok(result)
    }
}

pub(crate) fn precision(prompt: &str) -> Value {
    let p = prompt.to_lowercase();
    let any = |keys: &[&str]| keys.iter().any(|key| p.contains(key));
    let notes = any(&[
        "扒谱",
        "转谱",
        "转录",
        "转写",
        "逐音",
        "多音高",
        "转midi",
        "转 midi",
        "复音",
        "transcri",
        "音符位置",
        "逐个音",
        "每个音",
        "音符时值",
        "音符起止",
        "转成midi",
        "转成 midi",
        "扒带",
        "精确音高",
        "绝对音高",
        "基频",
    ]);
    let chords = any(&["和弦", "和声", "转位", "chord", "harmony"]);
    let melody = any(&[
        "主旋", "旋律", "主线", "主奏", "音高", "声部", "melody", "pitch", "lead",
    ]);
    let bass = any(&["低音", "贝斯", "贝司", "bass"]);
    let harmony = chords || melody || bass || any(&["乐器", "instrument"]);
    let rhythm = any(&[
        "节奏", "鼓点", "节拍", "拍号", "速度", "bpm", "tempo", "swing", "律动", "起音", "首拍",
    ]);
    let meter = any(&[
        "响度",
        "削波",
        "相位",
        "延迟",
        "峰值",
        "dbfs",
        "lufs",
        "true peak",
        "dbtp",
    ]);
    let spectral = any(&["频谱", "频率", "频段", "fft", "spectrum"]);
    let precise = any(&["精确", "逐个", "逐拍", "每一拍", "exact", "accurate"]);
    let listening = any(&[
        "听感",
        "音色",
        "风格",
        "情绪",
        "氛围",
        "试听",
        "好听",
        "听一下",
        "听听",
        "timbre",
        "style",
    ]);
    let mut parts = Vec::new();
    for (needed, task, level) in [
        (listening, "listening", "light"),
        (harmony, "harmony", "standard"),
        (
            rhythm,
            "rhythm",
            if precise { "enhanced" } else { "standard" },
        ),
        (spectral, "spectrum", "standard"),
        (meter, "measurement", "standard"),
        (notes || precise && harmony, "transcription", "enhanced"),
    ] {
        if needed {
            parts.push(json!({"kind":task,"minimum":level}));
        }
    }
    let (kind, minimum) = if notes || (harmony && rhythm) || (harmony && precise) {
        ("transcription", "enhanced")
    } else if harmony {
        ("harmony", "standard")
    } else if rhythm {
        ("rhythm", if precise { "enhanced" } else { "standard" })
    } else if spectral {
        ("spectrum", "standard")
    } else if meter {
        ("measurement", "standard")
    } else if listening {
        ("listening", "light")
    } else {
        ("general", "light")
    };
    json!({"kind":kind,"parts":parts,"minimum":minimum,"measure":meter,"chords":chords,"melody":melody,"bass":bass,"rhythm":rhythm,"spectrum":spectral})
}
impl Listen {
    pub(crate) fn render(self, wb: &Workbench, path: &Path) -> Result<Value> {
        self.render_scoped(wb, path, None)
    }

    pub(super) fn render_scoped(self, wb: &Workbench, path: &Path, range: Option<&std::ops::Range<u32>>) -> Result<Value> {
        Workbench::validate_wav_output(path)?;
        ensure(!path.exists(), "请选择新的试听文件路径")?;
        check_role(self.role.as_deref())?;
        let mut x = self.window.load(wb, &wb.project, self.stem.is_some())?;
        ensure(x.duration() <= 30., "试听最长 30 秒")?;
        let rate = x.clip.sample_rate;
        let mut data = x.info();
        let clip = x.clip;
        let timing = wb.project.timing();
        let finish = clip.start.saturating_add(clip.length(&timing) as u32);
        let left = range.map_or(clip.start, |r| r.start.max(clip.start));
        let right = range.map_or(finish, |r| r.end.min(finish));
        ensure(left < right, "试听窗口超出选择范围")?;
        let frames = x.core.len() as u64;
        let from = if clip.tuning.reverse { clip.frames - x.start - frames } else { x.start };
        let begin = clip.playback_frame(left, &timing);
        let start = begin + (from + clip.frames - begin % clip.frames) % clip.frames;
        let stop = start + frames;
        // 仅允许在选区内完整出现的一次原声。倒放和对拍不改变附件本身的源帧顺序。
        let span = if stop <= clip.playback_frame(right, &timing) {
            let a = clip.tick_for_playback_frame(start + 1, &timing).saturating_sub(1).max(left);
            let b = clip.tick_for_playback_frame(stop, &timing).min(right);
            a..b
        } else {
            ensure(range.is_none(), "试听源帧超出选择范围")?;
            x.span(&wb.project)
        };
        let original_rms = x.clip_rms();
        if let Some(stem) = self.stem.as_deref() {
            ensure(self.role.is_none(), "试听时 stem 与 role 请选择一项")?;
            neural::split(&mut x, stem)?;
            data["stem"] = json!(stem);
        } else if let Some(role) = &self.role {
            let notes = x.notes(false, self.follow_at_s)?;
            x.samples = separate::isolate(&x.samples, rate, &notes, role);
            if !x.side.is_empty() {
                x.side = separate::isolate(&x.side, rate, &notes, role);
            }
        }
        let channels = if x.side.is_empty() { 1u16 } else { 2 };
        let samples: Vec<f32> = if channels == 1 {
            x.clip_samples().to_vec()
        } else {
            x.frames().flatten().collect()
        };
        data["channels"] = json!(channels);
        let gain = feedback::audition_gain(
            &samples,
            original_rms,
            self.gain_db,
            self.boost_weak.unwrap_or(false),
            &mut data,
        )?;
        let size = (2 * samples.len()) as u32;
        let mut wav = Vec::with_capacity(size as usize + 44);
        wav.extend(b"RIFF");
        wav.extend((size + 36).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0");
        wav.extend(channels.to_le_bytes());
        wav.extend(rate.to_le_bytes());
        wav.extend((rate * 2 * u32::from(channels)).to_le_bytes());
        wav.extend((channels * 2).to_le_bytes());
        wav.extend(b"\x10\0data");
        wav.extend(size.to_le_bytes());
        for v in samples {
            wav.extend(((v * gain * 32768.).round() as i16).to_le_bytes());
        }
        write_file(path, |f| Ok(f.write_all(&wav)?))?;
        data["role"] = json!(self.role);
        data["start"] = json!(span.start);
        data["end"] = json!(span.end);
        data["source"] = json!("reference");
        data["path"] = json!(path);
        Ok(data)
    }
}
impl StudioSession {
    pub fn analyze_transcription(&self, query: Query) -> Result<Value> {
        let context = self.cli_context(None)?;
        let requested = context["perception"]["requested"]
            .as_str()
            .unwrap_or("auto");
        query.analyze(
            &self.workbench,
            &self.workbench.project,
            requested,
            requested == "auto",
        )
    }
    pub fn compare_transcription(&self, q: Compare) -> Result<Value> {
        compare::run(&self.workbench, q)
    }
    pub fn match_timbre(&self, q: super::tone::Query) -> Result<Value> {
        super::tone::run(&self.workbench, q, None)
    }
    pub fn render_source(&self, listen: Listen, path: &Path) -> Result<Value> {
        listen.render(&self.workbench, path)
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct Correction {
    index: Option<usize>,
    delete: Option<bool>,
    pitch: Option<u32>,
    start_s: Option<f64>,
    end_s: Option<f64>,
    velocity: Option<u32>,
}
impl Evidence {
    pub(crate) fn instrument(&self) -> (BuiltinInstrument, Option<BuiltinPreset>, TrackRole) {
        // 已归档的候选没有显式音源时保留其原始试听结果。
        let (builtin, role) = match self.role.as_deref() {
            Some("bass") => (BuiltinInstrument::ElectricBass, TrackRole::Bass),
            Some("drums") => (BuiltinInstrument::AcousticDrums, TrackRole::Drums),
            Some("lead") => (BuiltinInstrument::Synth, TrackRole::Lead),
            _ => (BuiltinInstrument::Piano, TrackRole::Chords),
        };
        let (builtin, preset) = self.new_track_sound.unwrap_or((builtin, None));
        (builtin, preset, role)
    }
}
pub(crate) fn check_source(wb: &Workbench, group: &CandidateGroup) -> Result<()> {
    if let Some(h) = &group.humming
        && let (Some(clip), Some(e)) = (&h.audio_source, &h.transcription)
    {
        let seconds =
            |frame: u64| frame.saturating_sub(clip.offset) as f64 / clip.sample_rate as f64;
        let window = Window {
            clip: clip.id,
            start_s: Some(seconds(e.start_frame)),
            end_s: Some(seconds(e.end_frame)),
        };
        if e.algorithm == LONG || is_piano(&e.algorithm) {
            let current = wb.project.audio_clip(clip.id).ok_or("转录来源已移除")?.1;
            // 已保存候选沿用自己的音符与踏板。复核源音频时只比较素材身份。
            let source = if is_piano(&e.algorithm) {
                e.source_id.split_once(':').map_or(e.source_id.as_str(), |(media, _)| media)
            } else { &e.source_id };
            return ensure(
                window.run_blocks(&wb.path, current, None, None,
                    is_piano(&e.algorithm).then_some((&wb.engine.factory_folder, e.algorithm.as_str())))?.id == source,
                "长曲源音频已变化，请重新分析",
            );
        }
        ensure(
            neural::fingerprint(
                &window.load(wb, &wb.project, e.algorithm != "yin-v1")?.id,
                &e.algorithm,
            ) == e.source_id,
            "转录来源已变化，请重新分析该窗口",
        )?;
    }
    Ok(())
}
pub(super) fn inspect_note(
    wb: &Workbench,
    clip: &AudioClip,
    range: std::ops::Range<u32>,
) -> Result<Value> {
    let timing = wb.project.timing();
    let rate = clip.sample_rate;
    let first = clip.frames_at(range.start, &timing);
    let last = clip
        .frames_at(range.end, &timing)
        .min(clip.frames)
        .min(first + 2 * rate as u64);
    ensure(first < last, "所选音符没有对应的源音频")?;
    let input = Window {
        clip: clip.id,
        start_s: Some(first as f64 / rate as f64),
        end_s: Some(last as f64 / rate as f64),
    }
    .load_clip(wb, clip, false)?;
    let peaks = spectrum(&input.samples, &input.side, rate);
    let pitch = super::humming::dominant_pitch(&input.samples, rate)?;
    Ok(
        json!({"startFrame":clip.offset+first,"endFrame":clip.offset+last,"peaks":peaks,"pitch":pitch}),
    )
}

pub(super) fn doubtful_notes(song: &Song, group: &CandidateGroup) -> Value {
    let Some(h) = &group.humming else {
        return Value::Null;
    };
    let (Some(audio), Some(e)) = (&h.audio_source, &h.transcription) else {
        return Value::Null;
    };
    let timing = song.timing();
    let origin = (audio.clock_start(&timing) as f64 / timing.frame_units() as f64
        + e.start_frame.saturating_sub(audio.offset) as f64) / audio.sample_rate as f64;
    json!(
        e.notes
            .iter()
            .filter(|n| e.algorithm != "yin-v1" && n.confidence < 0.6)
            .map(|n| (
                timing
                    .tick_at_seconds(origin + n.start_s)
                    .saturating_sub(group.clip_start),
                n.pitch
            ))
            .collect::<Vec<_>>()
    )
}

pub(crate) fn summary(group: &CandidateGroup) -> Value {
    let Some(e) = group
        .humming
        .as_ref()
        .and_then(|h| h.transcription.as_ref())
    else {
        return Value::Null;
    };
    let (builtin, preset, _) = e.instrument();
    let profile = group
        .humming
        .as_ref()
        .filter(|h| h.track.is_none())
        .and_then(|_| super::instrument::profile(builtin, preset));
    json!({"instrument":profile.map(|p|p.id),"source_id":e.source_id,"algorithm":e.algorithm,"start_frame":e.start_frame,"end_frame":e.end_frame,
        "sample_rate":e.sample_rate,"role":e.role,"voice_id":e.voice_id,"transcribed_notes":group.edits.len(),
        "region_frames":e.region_frames,"performance":e.performance,"low_confidence":e.notes.iter().filter(|n|e.algorithm != "yin-v1" && n.confidence<0.6).count()})
}
// 只有多数主奏起音与独立检测出的拍点相符，才校正慢起音造成的整体滞后。
fn align_lead(notes: &mut [DetectedNote], x: &Input) {
    let rhythm = rhythm::analyze(&x.samples, x.clip.sample_rate);
    if rhythm["confidence"].as_f64().unwrap_or(0.) < 0.72 {
        return;
    }
    let Some(bpm) = rhythm["bpm"].as_f64() else {
        return;
    };
    let beats: Vec<_> = rhythm["beats"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_f64)
        .collect();
    let closest = |start: f64| {
        beats
            .iter()
            .copied()
            .filter(|b| {
                let lag = start - b;
                (-0.025..=(0.22 * 60. / bpm).min(0.11)).contains(&lag)
            })
            .min_by(|a, b| (start - a).abs().total_cmp(&(start - b).abs()))
    };
    let lead: Vec<_> = notes.iter_mut().filter(|n| n.role == "lead").collect();
    if lead.len() < 4
        || lead.iter().filter(|n| closest(n.start_s).is_some()).count() * 4 < lead.len() * 3
    {
        return;
    }
    let mut next = x.samples.len() as f64 / x.clip.sample_rate as f64;
    for n in lead.into_iter().rev() {
        let onset = closest(n.start_s).unwrap_or(n.start_s);
        let end = n.evidence["release_s"]
            .as_f64()
            .unwrap_or(n.end_s)
            .min(next);
        if end > onset + 0.04 {
            n.evidence["raw_seconds"] = json!([n.start_s, n.end_s]);
            n.start_s = onset;
            n.end_s = end;
        }
        next = n.start_s;
    }
}
impl Proposal {
    pub(crate) fn groups(self, wb: &Workbench, song: &Song) -> Result<Vec<CandidateGroup>> {
        pedals::split(song, self.build(wb, song)?)
    }

    pub(crate) fn build(self, wb: &Workbench, song: &Song) -> Result<CandidateGroup> {
        self.build_cached(wb,song,None)?
            .ok_or_else(|| "当前声部没有符合条件的音符，请调整窗口或置信度".into())
    }
    fn build_cached(mut self, wb: &Workbench, song: &Song, cached:Option<LongRun>) -> Result<Option<CandidateGroup>> {
        if self.role.is_none() {
            self.role = match self.stem.as_deref() {
                Some("drums") => Some("drums".into()),
                Some("bass") => Some("bass".into()),
                Some("vocals") => Some("lead".into()),
                _ => None,
            };
        }
        check_role(self.role.as_deref())?;
        ensure(
            self.track.is_none() || self.instrument.is_none(),
            "写入已有轨道会保留音源，换音请单独用 propose_track_instrument",
        )?;
        ensure(self.performance.is_none() || self.track.is_none(),
            "自动演奏控制只用于新轨，已有轨请单独编辑 MIDI 控制器")?;
        let new_track_sound = if self.track.is_none() {
            let role = self.role.as_deref();
            let id = match self.instrument.as_deref() {
                Some(id) => id,
                None => match role {
                    Some("drums") => "builtin:drums/virtuosity",
                    Some("bass") if self.backend.as_deref() != Some("piano_long") => "builtin:bass/finger_yr",
                    _ if super::instrument::installed_profiles(&wb.engine)
                        .iter()
                        .any(|p| p.id == "builtin:keyboard/grand") =>
                    {
                        "builtin:keyboard/grand"
                    }
                    _ => "builtin:piano/upright_kw",
                },
            };
            ensure(
                id.starts_with("builtin:") && id != "builtin:drums/custom",
                "新轨请指定已安装的内置音色，其他音源请使用已有轨道",
            )?;
            let Change::SetTrackInstrument {
                builtin, preset, ..
            } = super::instrument::selection(&wb.engine, 0, Some(id), None)?
            else {
                return Err("请选择内置音色".into());
            };
            ensure(
                builtin.is_drum_kit() == (role == Some("drums")),
                "鼓组音色仅适用于 drums 声部",
            )?;
            Some((builtin, preset))
        } else {
            None
        };
        let mode = self.mode.as_deref().unwrap_or("polyphonic");
        ensure(
            self.voice_id.is_none_or(|id| {
                id > 0
                    && mode == "polyphonic"
                    && self.expected_source.is_some()
                    && self.align_to_beats != Some(true)
            }),
            "按声部转录需有效 voice_id 和 expected_source，使用检测原始时间",
        )?;
        ensure(self.region_frames.is_none() || is_long(self.backend.as_deref()),
            "按原始帧选段需要长曲检测结果")?;
        let corrections = self.corrections.unwrap_or_default();
        ensure(
            corrections.is_empty() || self.expected_source.is_some(),
            "修订时请传入分析返回的 expected_source",
        )?;
        let timing = song.timing();
        let (clip, first, count, source_id, algorithm, found) =
            if is_long(self.backend.as_deref()) {
                let piano = self.backend.as_deref() == Some("piano_long");
                let clip = song.audio_clip(self.window.clip).ok_or("音频片段已删除")?.1;
                ensure(
                    mode == "polyphonic"
                        && self.stem.is_none()
                        && self.follow_at_s.is_none()
                        && self.align_to_beats != Some(true)
                        && self.expected_source.is_some()
                        && clip.stretch_ticks.is_none()
                        && clip.loop_ticks.is_none()
                        && clip.unprocessed(),
                    "长曲需要原始片段、原始时间和已完成分析的 expected_source",
                )?;
                let run = match cached {
                    Some(run) => run,
                    None => self.window.run_blocks(&wb.path, clip, Some(0), None,
                        piano.then(|| (wb.engine.factory_folder.as_path(), piano_algorithm())))?,
                };
                ensure(
                    !run.id.is_empty(),
                    "长曲缓存不完整，请先用 analyze_transcription 续算",
                )?;
                (clip, 0, clip.frames, run.id, if piano { piano_algorithm() } else { LONG }.to_owned(), run.notes)
            } else {
                let mut x = self.window.load(wb, song, mode == "polyphonic")?;
                let stem = self.stem.as_deref();
                let algorithm = if mode == "mono" {
                    ensure(
                        stem.is_none() && self.backend.is_none(),
                        "单音模式仅使用原始声音",
                    )?;
                    "yin-v1".to_string()
                } else {
                    neural::algorithm(self.backend.as_deref(), stem, self.follow_at_s)?
                };
                prepare(&mut x, stem, &algorithm)?;
                ensure(
                    x.clip.stretch_ticks.is_none()
                        && x.clip.loop_ticks.is_none()
                        && x.clip.unprocessed(),
                    "转录落位需要未跟速、移调或循环的原始片段",
                )?;
                ensure(
                    self.window.end_s.is_some() || x.start + x.core.len() as u64 == x.clip.frames,
                    "长片段请明确指定 start_s 和 end_s",
                )?;
                let found = match mode {
                    "polyphonic" => detect(
                        &x,
                        self.backend.as_deref(),
                        stem,
                        self.align_to_beats.unwrap_or(
                            self.voice_id.is_none() && !matches!(stem, Some("piano" | "guitar")),
                        ) && matches!(self.role.as_deref(), None | Some("lead")),
                        self.follow_at_s,
                    )?,
                    "mono" => {
                        ensure(
                            self.role.is_none() || self.role.as_deref() == Some("lead"),
                            "单声部模式只提取主旋律",
                        )?;
                        super::humming::transcribe(
                            &wb.path.with_extension("barstride-audio").join(&x.clip.file),
                            x.clip.offset + x.start,
                            x.core.len() as u64,
                        )?
                        .into_iter()
                        .map(|n| DetectedNote {
                            start_s: n.start_seconds,
                            end_s: n.end_seconds,
                            pitch: n.pitch,
                            velocity: n.velocity,
                            role: "lead".into(),
                            instrument: "unknown".into(),
                            alternatives: vec![],
                            confidence: 0.,
                            evidence: json!({"confidence_known":false}),
                        })
                        .collect()
                    }
                    _ => return Err("mode 请选择 mono 或 polyphonic".into()),
                };
                (x.clip, x.start, x.core.len() as u64, x.id, algorithm, found)
            };
        ensure(
            self.expected_source
                .as_ref()
                .is_none_or(|h| *h == source_id),
            "源窗口已变化，请重新分析",
        )?;
        let rate = clip.sample_rate;
        let start = (clip.clock_start(&timing) as f64 / timing.frame_units() as f64 + first as f64) / rate as f64;
        let [from, to] = self.region_frames.unwrap_or([0, count]);
        ensure(from < to && to <= count, "转录选区超出原始片段")?;
        let begin = from as f64 / rate as f64;
        let finish = to as f64 / rate as f64;
        let span = timing.tick_at_seconds(start + begin)..timing.tick_at_seconds(start + finish);
        ensure(!span.is_empty(), "片段短于一个 tick")?;
        let threshold = self.min_confidence.unwrap_or(0.);
        ensure(
            (0.0..=1.).contains(&threshold) && corrections.len() <= 128,
            "置信度范围为 0–1，每次最多修订 128 项",
        )?;
        let frame = |s:f64| (s * rate as f64).round() as u64;
        let selected = |n: &DetectedNote| {
            n.evidence["outside_window"] != true
                && (from..to).contains(&frame(n.start_s))
                && self.voice_id.is_none_or(|id| n.evidence["voice"] == id)
                && self
                    .role
                    .as_ref()
                    .map_or(n.role != "drums", |role| *role == n.role)
        };
        let mut keep: BTreeMap<usize, DetectedNote> = found
            .iter()
            .enumerate()
            .filter(|(_, n)| {
                selected(n)
                    && n.confidence >= threshold
                    && (self.min_confidence.is_some() || n.evidence["drum_overlap"] != true)
            })
            .map(|(i, n)| (i, n.clone()))
            .collect();
        let mut seen = std::collections::HashSet::new();
        let use_release = self.performance.as_ref().is_some_and(|p|p.pedal &&
            (is_piano(&algorithm) || p.gate_percent.unwrap_or(100)==100));
        for (position, c) in corrections.into_iter().enumerate() {
            ensure(c.start_s.is_none_or(|s| s >= 0. && (from..to).contains(&frame(s)))
                && c.end_s.is_none_or(|s| (from+1..=to).contains(&frame(s))),
                "修订时间必须落在选区内")?;
            if let Some(id) = c.index {
                ensure(
                    seen.insert(id) && found.get(id).is_some_and(&selected),
                    "请使用当前声部内唯一的检测序号",
                )?;
                if c.delete.unwrap_or(false) {
                    keep.remove(&id);
                    continue;
                }
                let n = keep.entry(id).or_insert_with(|| found[id].clone());
                // 改键或改起点后沿用界面显示的松键时刻。显式改回声尾也是一次时值修订。
                let key_end = if use_release { n.release().unwrap_or(n.end_s) } else { n.end_s };
                if c.pitch.is_some_and(|p| p != n.pitch)
                    || c.start_s.is_some_and(|s| frame(s) != frame(n.start_s))
                    || c.end_s.is_some_and(|s| frame(s) != frame(key_end)) {
                    n.end_s = key_end;
                    n.evidence["release_s"] = Value::Null;
                }
                n.pitch = c.pitch.unwrap_or(n.pitch);
                n.start_s = c.start_s.unwrap_or(n.start_s);
                n.end_s = c.end_s.unwrap_or(n.end_s);
                n.velocity = c.velocity.unwrap_or(n.velocity);
            } else {
                ensure(!c.delete.unwrap_or(false), "删除需要检测序号")?;
                keep.insert(
                    found.len() + position,
                    DetectedNote {
                        start_s: c.start_s.ok_or("补音需要 start_s")?,
                        end_s: c.end_s.ok_or("补音需要 end_s")?,
                        pitch: c.pitch.ok_or("补音需要 pitch")?,
                        velocity: c.velocity.unwrap_or(90),
                        role: self.role.clone().unwrap_or_default(),
                        instrument: String::new(),
                        alternatives: vec![],
                        confidence: 0.,
                        evidence: Value::Null,
                    },
                );
            }
        }
        let mut notes = Vec::new();
        for (&index, n) in &keep {
            ensure(
                n.start_s >= 0. && (from..to).contains(&frame(n.start_s))
                    && n.end_s > n.start_s
                    && n.end_s <= count as f64 / rate as f64 + 1e-6
                    && n.pitch <= 127
                    && (1..=127).contains(&n.velocity),
                "音符时间、音高或力度超出窗口",
            )?;
            let onset = timing.tick_at_seconds(start + n.start_s.max(begin));
            let key_end = if use_release { n.release().unwrap_or(n.end_s) } else { n.end_s };
            let end = timing.tick_at_seconds(start + key_end.min(finish)).min(span.end);
            // 模型在片尾被截断的自动音可能不足一格，人工补音和纠错仍严格校验。
            if end <= onset && algorithm == TRANSKUN && index < found.len() && !seen.contains(&index) {
                continue;
            }
            ensure(end > onset, "请保留至少一个 tick 的时长")?;
            notes.push(Note {
                id: 0,
                pitch: n.pitch,
                velocity: n.velocity,
                start: onset - span.start,
                length: end - onset,
            });
        }
        if notes.is_empty() { return Ok(None); }
        notes.sort_by_key(|n| (n.start, n.pitch));
        let mut g =
            CandidateGroup::humming(song, self.track, span.start, span.end - span.start, notes);
        g.title = match self.role.as_deref() {
            Some("lead") => "转录主旋律",
            Some("bass") => "转录低音",
            Some("drums") => "转录鼓组",
            Some("accompaniment") => "转录伴奏",
            _ if mode == "mono" => "单声部音频转录",
            _ => "复音转录",
        }
        .into();
        g.rationale = self.rationale.unwrap_or_default();
        g.depends_on = self.depends_on.unwrap_or_default();
        let h = g.humming.as_mut().unwrap();
        h.audio_source = Some(clip.clone());
        h.transcription = Some(std::sync::Arc::new(Evidence {
            bpm_tenths: song.bpm_tenths,
            source_id,
            algorithm,
            start_frame: clip.offset + first,
            end_frame: clip.offset + first + count,
            sample_rate: rate,
            notes: found.into_iter().filter(selected).collect(),
            region_frames: self.region_frames,
            role: self.role,
            voice_id: self.voice_id,
            new_track_sound,
            performance: self.performance.clone(),
        }));
        if let Some(style) = self.performance { style.apply(&mut g)?; }
        Ok(Some(g))
    }
}

// 长曲复用短窗检测。签名只看算法、原始帧和 PCM，翻页、筛选、人工修正均不污染检测缓存。
const LONG: &str = "long-v1";
const PIANO_LONG: &str = "piano-crnn-v6";
const PIANO_ANALYSIS: &str = ":key-release-v3";
const TRANSKUN_ANALYSIS: &str = ":transkun-2.0.1-v2";
const TRANSKUN: &str = "transkun-2.0.1";
const TRANSKUN_PYTHON: &str = "BARSTRIDE_TRANSKUN_PYTHON";

fn piano_algorithm() -> &'static str {
    if std::env::var_os(TRANSKUN_PYTHON).is_some() { TRANSKUN } else { PIANO_LONG }
}

fn is_piano(algorithm: &str) -> bool {
    matches!(algorithm, PIANO_LONG | TRANSKUN)
}


fn is_long(backend: Option<&str>) -> bool {
    matches!(backend, Some("dsp_long" | "piano_long"))
}

struct LongRun {
    id: String,
    notes: Vec<DetectedNote>,
    total: usize,
    reused: usize,
    computed: usize,
}

impl Window {
    fn run_blocks(&self, project:&Path,clip:&AudioClip,budget:Option<usize>,job:Option<&background::Progress>,model:Option<(&Path, &str)>)->Result<LongRun>{
        let piano = model.is_some();
        let algorithm = model.map_or(ALGORITHM, |(_, name)| name);
        let direct = algorithm == TRANSKUN;
        let analysis = if direct { TRANSKUN_ANALYSIS } else { PIANO_ANALYSIS };
        let bank = model.filter(|_| !direct).and_then(|(root, _)| {
            let sfz = super::instrument::factory_path(root, "piano/BarstrideUprightPianoKW.sfz");
            calibration::Bank::open(sfz.parent()?.parent()?)
        });
        let rate = u64::from(clip.sample_rate);
        ensure(
            self.start_s.unwrap_or_default() == 0.0
                && self
                    .end_s
                    .is_none_or(|s| (s * rate as f64).round() as u64 == clip.frames)
                && clip.frames <= rate * 1800,
            "长曲分析处理完整原片段，最长 30 分钟",
        )?;
        let step = if piano { piano::STEP } else { 30 } * rate;
        let margin = if piano { 3 } else { 1 } * rate;
        let cache = project.with_extension("barstride-stretch-cache");
        let mut hash = Sha256::new();
        let mut run = LongRun {
            id: String::new(),
            notes: Vec::new(),
            total: clip.frames.div_ceil(step) as usize,
            reused: 0,
            computed: 0,
        };
        let file = project.with_extension("barstride-audio").join(&clip.file);
        let mut start = 0u64;
        let mut left = 0u64;
        let decay = (piano && !direct && budget.is_some()).then(|| decay::Decay::new(clip.sample_rate));
        let mut pending = Vec::new();
        let mut paused = false;
        let mut pedals = Vec::new();
        // 每次续做顺序读一遍，保留相邻块重叠区，避免逐块从文件头解码。
        reference_audio::read_audio_frames(
            &file,
            clip.offset,
            clip.frames,
            |chunk, sr, channels| {
                if let Some(job)=job { job.check()?; }
                ensure(
                    sr == clip.sample_rate && chunk.iter().all(|v| v.is_finite()),
                    "素材采样率变化或含无效采样",
                )?;
                if paused {
                    return Ok(());
                }
                pending.extend_from_slice(chunk);
                while start < clip.frames {
                    let right = (start + step + margin).min(clip.frames);
                    let len = (right - left) as usize * channels;
                    let Some(pcm) = pending.get(..len) else { break };
                    let mut identity = Sha256::new();
                    identity.update(format!(
                        "{algorithm}/{LONG}/{sr}/{channels}/{}/{}/{}",
                        clip.offset + left,
                        right - left,
                        start - left
                    ));
                    if let Some(b) = &bank { identity.update(b.id.as_bytes()); }
                    for value in pcm {
                        identity.update(value.to_le_bytes());
                    }
                    let key = super::project_assets::hex(&identity.finalize());
                    hash.update(key.as_bytes());
                    if let Some(limit) = budget {
                        let key = if piano {
                            super::project_assets::hex(&Sha256::digest(format!("{key}{analysis}")))
                        } else { key };
                        let path = cache.join(format!("{key}.notes"));
                        let checksum = |body: &[u8]| {
                            Sha256::new()
                                .chain_update(key.as_bytes())
                                .chain_update(body)
                                .finalize()
                        };
                        let refresh=job.is_some_and(|j|j.redo.as_ref().is_some_and(|r|r.start<right && left<r.end));
                        let decode = |body: &[u8]| -> serde_json::Result<(Vec<DetectedNote>, Vec<[f64; 2]>)> {
                            if direct { serde_json::from_slice(body) }
                            else { serde_json::from_slice(body).map(|notes| (notes, Vec::new())) }
                        };
                        let cached = if refresh {None} else {std::fs::read(&path).ok()}.and_then(|data| {
                            let (sum, body) = data.split_at_checked(32)?;
                            if checksum(body)[..] != *sum {
                                return None;
                            }
                            decode(body).ok()
                        });
                        let mut save = cached.is_none();
                        let (mut block, mut holds) = if let Some(hit) = cached {
                            run.reused += 1;
                            hit
                        } else {
                            if run.computed >= limit {
                                paused = true;
                                break;
                            }
                            let mut intervals = Vec::new();
                            let notes = if pcm.iter().all(|&s| s == 0.) {
                                vec![]
                            } else if piano {
                                let samples: Vec<f32> = pcm.chunks_exact(channels)
                                    .map(|f| (f[0] + f[channels - 1]) * 0.5).collect();
                                let x = Input { clip, start:left, core:0..samples.len(), samples,
                                    side:Vec::new(), id:key.clone() };
                                let local = std::sync::atomic::AtomicBool::new(false);
                                let cancel = job.map_or(&local, |p| p.cancel);
                                neural::piano(&x, cancel, bank.as_ref(), pcm, channels, &mut intervals)?
                            } else if channels == 1 {
                                pitch::analyze(pcm, &[], sr)
                            } else {
                                let (mid, side): (Vec<_>, Vec<_>) = pcm
                                    .chunks_exact(2)
                                    .map(|f| (f[0] * 0.5 + f[1] * 0.5, f[1] * 0.5 - f[0] * 0.5))
                                    .unzip();
                                pitch::analyze(&mid, &side, sr)
                            };
                            run.computed += 1;
                            (notes, intervals)
                        };
                        if let Some(decay)=&decay {
                            for note in &mut block {
                                if let Some(job)=job {job.check()?;}
                                save |= decay.observe(note,pcm,channels);
                            }
                        }
                        if save {
                            if let Some(job)=job {job.check()?;}
                            std::fs::create_dir_all(&cache)?;
                            let bytes = if direct { serde_json::to_vec(&(&block, &holds))? }
                                else { serde_json::to_vec(&block)? };
                            write_file(&path, |out| {
                                out.write_all(&checksum(&bytes))?;
                                out.write_all(&bytes)?;
                                Ok(())
                            })?;
                            (block, holds) = decode(&bytes)?;
                        }
                        if piano {
                            let (offset, seam) = (left as f64/rate as f64, start as f64/rate as f64);
                            piano::stitch_pedals(&mut pedals, holds, offset, seam);
                            piano::stitch(&mut run.notes, block, offset, seam);
                        } else {
                            windows::stitch(&mut run.notes, block, left as f64 / rate as f64, start as f64 / rate as f64);
                        }
                    }
                    if let Some(job)=job {job.done.store(run.computed+run.reused,std::sync::atomic::Ordering::Relaxed);}
                    start += step;
                    if start >= clip.frames {
                        break;
                    }
                    let next = start - margin;
                    pending.drain(..(next - left) as usize * channels);
                    left = next;
                }
                Ok(())
            },
        )?;
        if paused {
            return Ok(run);
        }
        ensure(start >= clip.frames, "转录未读到完整素材")?;
        run.id = super::project_assets::hex(&hash.finalize());
        if piano {
            run.id.insert_str(0, "piano-");
            // 检测序号依赖分析版本。旧回执不能用于当前的按序号纠错。
            if budget.is_some() { run.id.push_str(analysis); }
        }
        run.notes
            .sort_by(|a, b| a.start_s.total_cmp(&b.start_s).then(a.pitch.cmp(&b.pitch)));
        if direct { piano::key_off(&mut run.notes, &pedals); } else if piano { piano::release(&mut run.notes); }
        if let Some(decay)=decay { decay.verify(&mut run.notes); }
        pitch::connect_voices(&mut run.notes);
        Ok(run)
    }
}
impl Query {
    fn validate_long(&self) -> Result<()> {
        if self.focus == Some(Focus::Structure) {
            ensure((self.backend.is_none() || is_long(self.backend.as_deref())) && self.role.is_none() && self.voice_id.is_none()
                && self.below_confidence.is_none() && self.step_s.is_none(), "structure 仅分析整段原声，不筛选角色或声部")?;
        } else {
            ensure(self.crosscheck.is_none(), "crosscheck 仅用于 focus=guide 或 structure")?;
        }
        let limit = self.limit.unwrap_or(64);
        let cutoff = self.below_confidence.unwrap_or(1.);
        check_role(self.role.as_deref())?;
        ensure(
            self.stem.is_none()
                && self.follow_at_s.is_none()
                && self.voice_id != Some(0)
                && (1..=256).contains(&limit)
                && (0.0..=1.).contains(&cutoff)
                && matches!(self.focus, None | Some(Focus::Notes | Focus::Structure)),
            "长曲使用原始音频和 notes 或 structure，每页 1–256 项",
        )
    }

    fn analyze_long(&self, wb: &Workbench, song: &Song) -> Result<Value> {
        self.validate_long()?;
        let (_, clip) = song.audio_clip(self.window.clip).ok_or("未找到音频片段")?;
        let piano = self.backend.as_deref() == Some("piano_long");
        let run = self.window.run_blocks(&wb.path, clip, Some(if piano { 2 } else { 6 }), None,
            piano.then(|| (wb.engine.factory_folder.as_path(), piano_algorithm())))?;
        self.long_result(wb, song, clip, run)
    }

    fn long_result(&self, wb:&Workbench, song:&Song, clip:&AudioClip, run:LongRun) -> Result<Value> {
        let limit = self.limit.unwrap_or(64);
        let offset = self.offset.unwrap_or(0);
        let cutoff = self.below_confidence.unwrap_or(1.);
        let complete = !run.id.is_empty();
        let algorithm = if self.backend.as_deref() == Some("piano_long") { piano_algorithm() } else { LONG };
        let mut result = json!({"algorithm":algorithm,"complete":complete,"blocks":run.total,
            "reused":run.reused,"computed":run.computed,"source":{"clip":clip.id,"start_frame":clip.offset,
            "end_frame":clip.offset+clip.frames,"sample_rate":clip.sample_rate,"clip_offset_s":0.0,
            "duration_s":clip.frames as f64 / f64::from(clip.sample_rate)}});
        if !complete {
            result["next_action"] = json!("用相同参数再次调用 analyze_transcription 续算");
            return Ok(result);
        }
        result["source"]["source_id"] = json!(run.id);
        if self.focus == Some(Focus::Structure) {
            self.structure(wb,song,clip,&run,&mut result)?;
            return Ok(result);
        }
        let filtered: Vec<_> = run
            .notes
            .iter()
            .enumerate()
            .filter(|(_, n)| {
                n.confidence <= cutoff
                    && self.role.as_ref().is_none_or(|r| n.role == *r)
                    && self.voice_id.is_none_or(|v| n.evidence["voice"] == v)
            })
            .collect();
        result["total"] = json!(filtered.len());
        result["notes"] = json!(
            filtered
                .iter()
                .skip(offset)
                .take(limit)
                .map(|(id, n)| {
                    let mut row = json!(n);
                    row["index"] = json!(id);
                    row["voice_id"] = n.evidence["voice"].clone();
                    let frame = |t: f64| clip.offset + (t * clip.sample_rate as f64).round() as u64;
                    row["source_frames"] = json!([frame(n.start_s), frame(n.end_s)]);
                    row
                })
                .collect::<Vec<_>>()
        );
        result["next_offset"] = json!(offset.checked_add(limit).filter(|&i| i < filtered.len()));
        Ok(result)
    }
}
