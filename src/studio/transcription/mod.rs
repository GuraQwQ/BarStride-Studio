//! 以片段原始采样帧定位，候选和分析共用同一份带来源的检测结果。
mod pitch;
mod verify;
pub use verify::Verify;
mod feedback;
mod rhythm;
mod separate;
mod tracking;
mod windows;
use super::{
    reference_audio,
    session::StudioSession,
    song::{AudioClip, BuiltinInstrument, Note, Song, TrackRole},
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

#[derive(Deserialize, JsonSchema, Clone, Copy)]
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
}
#[derive(Deserialize, JsonSchema)]
pub struct Query {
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
#[derive(Deserialize, JsonSchema)]
pub struct Proposal {
    pub follow_at_s: Option<f64>,
    #[serde(flatten)]
    pub window: Window,
    pub track: Option<u32>,
    pub role: Option<String>,
    pub rationale: Option<String>,
    pub min_confidence: Option<f32>,
    pub expected_source: Option<String>,
    pub mode: Option<String>,
    pub align_to_beats: Option<bool>,
    pub corrections: Option<Vec<Correction>>,
    pub depends_on: Option<Vec<u32>>,
}
#[derive(Deserialize, JsonSchema)]
pub struct Listen {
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
}
struct Input<'a> {
    clip: &'a AudioClip,
    start: u64,
    samples: Vec<f32>,
    side: Vec<f32>,
    core: std::ops::Range<usize>,
    id: String,
}
const ALGORITHM: &str = "polyphonic-v3";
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
    fn clip_samples(&self) -> &[f32] {
        &self.samples[self.core.clone()]
    }
    fn notes(&self, align: bool, follow: Option<f64>) -> Result<Vec<DetectedNote>> {
        let rate = self.clip.sample_rate;
        let mut notes = windows::analyze(&self.samples, rate);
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
fn spectrum(samples: &[f32], rate: u32) -> Value {
    use rustfft::{FftPlanner, num_complex::Complex32};
    let len = (rate as usize / 6).next_power_of_two();
    let fft = FftPlanner::new().plan_fft_forward(len);
    let mut bins = vec![0_f32; len / 2];
    let mut buf = vec![Complex32::default(); len];
    for part in samples.chunks(len) {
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
impl Query {
    pub(crate) fn analyze(
        self,
        wb: &Workbench,
        song: &Song,
        requested: &str,
        auto: bool,
    ) -> Result<Value> {
        let x = self.window.load(wb, song, true)?;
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
        let task = precision(self.prompt.as_deref().unwrap_or(""));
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
        let mut result =
            json!({"source":x.info(),"algorithm":ALGORITHM,"task":task,"assist":level});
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
            result["peaks"] = spectrum(x.clip_samples(), rate);
        }
        if matches!(focus, Focus::Notes | Focus::Full) {
            let notes = x.notes(false, self.follow_at_s)?;
            result["chords"] = pitch::chords(&notes, x.duration(), step);
            result["voice_checks"] = json!(notes.iter().filter(|n|n.role=="lead" && n.evidence["voice_review"].is_object())
                .map(|n|json!({"start_s":n.start_s,"end_s":n.end_s,"pitch":n.pitch,"match":n.evidence["voice_review"]})).collect::<Vec<_>>());
            let mut roles = BTreeMap::new();
            for n in &notes {
                *roles.entry(&n.role).or_insert(0usize) += 1;
            }
            result["roles"] = json!(roles);
            let filtered: Vec<_> = notes
                .iter()
                .enumerate()
                .filter(|(_, n)| {
                    n.confidence <= cutoff && self.role.as_ref().is_none_or(|r| n.role == *r)
                })
                .collect();
            result["total"] = json!(filtered.len());
            result["notes"]=json!(filtered.iter().skip(offset).take(limit).map(|(id,n)|{
                let mut v=if level=="enhanced" || self.focus.is_some(){json!(n)}else{json!({"pitch":n.pitch,"role":n.role,"start_s":n.start_s,"end_s":n.end_s,"confidence":n.confidence})};
                v["index"]=json!(id);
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
                    json!({"start_s":a,"end_s":b,"assist":level,"weak":weak,"issue_kind":issue})
                })
                .collect();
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
        Workbench::validate_wav_output(path)?;
        ensure(!path.exists(), "请选择新的试听文件路径")?;
        check_role(self.role.as_deref())?;
        let x = self.window.load(wb, &wb.project, false)?;
        let rate = x.clip.sample_rate;
        let mut data = x.info();
        let span = x.span(&wb.project);
        let original_rms = feedback::rms(&x.samples);
        let samples = if let Some(role) = &self.role {
            let notes = x.notes(false, self.follow_at_s)?;
            separate::isolate(&x.samples, rate, &notes, role)
        } else {
            x.samples
        };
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
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        wav.extend(rate.to_le_bytes());
        wav.extend((rate * 2).to_le_bytes());
        wav.extend(b"\x02\0\x10\0data");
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
    pub(crate) fn instrument(&self) -> (BuiltinInstrument, TrackRole) {
        match self.role.as_deref() {
            Some("bass") => (BuiltinInstrument::ElectricBass, TrackRole::Bass),
            Some("drums") => (BuiltinInstrument::AcousticDrums, TrackRole::Drums),
            Some("lead") => (BuiltinInstrument::Synth, TrackRole::Lead),
            _ => (BuiltinInstrument::Piano, TrackRole::Chords),
        }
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
        ensure(
            window.load(wb, &wb.project, e.algorithm == ALGORITHM)?.id == e.source_id,
            "转录来源已变化，请重新分析该窗口",
        )?;
    }
    Ok(())
}
pub(crate) fn summary(group: &CandidateGroup) -> Value {
    let Some(e) = group
        .humming
        .as_ref()
        .and_then(|h| h.transcription.as_ref())
    else {
        return Value::Null;
    };
    json!({"source_id":e.source_id,"algorithm":e.algorithm,"start_frame":e.start_frame,"end_frame":e.end_frame,
        "sample_rate":e.sample_rate,"role":e.role,"transcribed_notes":group.edits.len(),
        "low_confidence":e.notes.iter().filter(|n|n.confidence<0.6).count()})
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
    pub(crate) fn build(self, wb: &Workbench, song: &Song) -> Result<CandidateGroup> {
        check_role(self.role.as_deref())?;
        let mode = self.mode.as_deref().unwrap_or("polyphonic");
        let x = self.window.load(wb, song, mode == "polyphonic")?;
        ensure(
            x.clip.stretch_ticks.is_none() && x.clip.loop_ticks.is_none() && x.clip.semitones == 0,
            "转录落位需要未跟速、移调或循环的原始片段",
        )?;
        ensure(
            self.window.end_s.is_some() || x.start + x.core.len() as u64 == x.clip.frames,
            "长片段请明确指定 start_s 和 end_s",
        )?;
        let corrections = self.corrections.unwrap_or_default();
        ensure(
            corrections.is_empty() || self.expected_source.is_some(),
            "修订时请传入分析返回的 expected_source",
        )?;
        ensure(
            self.expected_source.as_ref().is_none_or(|h| *h == x.id),
            "源窗口已变化，请重新分析",
        )?;
        let rate = x.clip.sample_rate;
        let timing = song.timing();
        let span = x.span(song);
        ensure(!span.is_empty(), "片段短于一个 tick")?;
        let found = match mode {
            "polyphonic" => x.notes(
                self.align_to_beats.unwrap_or(true)
                    && matches!(self.role.as_deref(), None | Some("lead")),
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
        let threshold = self.min_confidence.unwrap_or(0.);
        ensure(
            (0.0..=1.).contains(&threshold) && corrections.len() <= 128,
            "置信度范围为 0–1，每次最多修订 128 项",
        )?;
        let selected = |n: &DetectedNote| {
            n.evidence["outside_window"] != true
                && self
                    .role
                    .as_ref()
                    .map_or(n.role != "drums", |role| *role == n.role)
        };
        let mut keep: BTreeMap<usize, DetectedNote> = found
            .iter()
            .enumerate()
            .filter(|(_, n)| selected(n) && n.confidence >= threshold)
            .map(|(i, n)| (i, n.clone()))
            .collect();
        let mut seen = std::collections::HashSet::new();
        for (position, c) in corrections.into_iter().enumerate() {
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
        ensure(
            !keep.is_empty(),
            "当前声部没有符合条件的音符，请调整窗口或置信度",
        )?;
        let start = timing.seconds(x.clip.start) + x.start as f64 / rate as f64;
        let mut notes = Vec::new();
        for n in keep.values() {
            ensure(
                n.start_s >= 0.
                    && n.end_s > n.start_s
                    && n.end_s <= x.duration() + 1e-6
                    && n.pitch <= 127
                    && (1..=127).contains(&n.velocity),
                "音符时间、音高或力度超出窗口",
            )?;
            let onset = timing.tick_at_seconds(start + n.start_s);
            let end = timing.tick_at_seconds(start + n.end_s).min(span.end);
            ensure(end > onset, "请保留至少一个 tick 的时长")?;
            notes.push(Note {
                id: 0,
                pitch: n.pitch,
                velocity: n.velocity,
                start: onset - span.start,
                length: end - onset,
            });
        }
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
        h.audio_source = Some(x.clip.clone());
        h.transcription = Some(std::sync::Arc::new(Evidence {
            bpm_tenths: song.bpm_tenths,
            source_id: x.id,
            algorithm: if mode == "mono" { "yin-v1" } else { ALGORITHM }.into(),
            start_frame: x.clip.offset + x.start,
            end_frame: x.clip.offset + x.start + x.core.len() as u64,
            sample_rate: rate,
            notes: found.into_iter().filter(selected).collect(),
            role: self.role,
        }));
        Ok(g)
    }
}
