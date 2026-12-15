//! 先核验听者给出的局部假设。强峰可能来自伴奏，冲突只能触发复听。
use super::*;
use rustfft::{FftPlanner, num_complex::Complex32};

#[derive(Deserialize, JsonSchema)]
pub struct Claim {
    at_s: f64,
    pitch: Option<u32>,
    confidence: Option<f32>,
    onset_s: Option<f64>,
    octave_base: Option<u32>,
    repeat_of: Option<usize>,
}
#[derive(Deserialize, JsonSchema)]
pub struct ChordClaim {
    start_s: f64,
    end_s: f64,
    chord: String,
}
#[derive(Deserialize, JsonSchema)]
pub struct Check {
    pub stem: Option<String>,
    #[serde(flatten)]
    pub window: Window,
    #[serde(default)]
    #[schemars(length(max = 64))]
    pub claims: Vec<Claim>,
    #[serde(default)]
    #[schemars(length(max = 64))]
    pub chords: Vec<ChordClaim>,
}
pub(super) fn rms(samples: &[f32]) -> f64 {
    (samples.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / samples.len().max(1) as f64)
        .sqrt()
}
pub(super) fn stereo_rms(mid: &[f32], side: Option<&[f32]>) -> f64 {
    let level = rms(mid);
    side.map_or(level, |s| level.hypot(rms(s)))
}
fn db(value: f64) -> Option<f64> {
    (value > 0.).then(|| 20. * value.log10())
}
pub(super) fn audition_gain(
    samples: &[f32],
    original: f64,
    gain: Option<f32>,
    boost: bool,
    data: &mut Value,
) -> Result<f32> {
    ensure(!boost || gain.is_none(), "请选择自动补偿或指定增益")?;
    let level = rms(samples);
    let peak = samples.iter().map(|x| x.abs() as f64).fold(0., f64::max);
    let relative = db(level / original.max(1e-12));
    let weak = level > 0. && (level < 0.0032 || relative.is_some_and(|v| v < -15.));
    let target = if boost && weak && level > 1e-7 {
        (-24. - db(level).unwrap()).clamp(0., 30.)
    } else {
        gain.unwrap_or(0.) as f64
    };
    ensure(
        (-30.0..=30.).contains(&target),
        "试听增益范围为 -30 至 30 dB",
    )?;
    let applied = if peak > 0. && (gain.is_some() || boost) {
        target.min(-1. - db(peak).unwrap())
    } else {
        target
    };
    data["audition"] = json!({"weak":weak,"original_rms_dbfs":db(original),"isolated_rms_dbfs":db(level),"relative_db":relative,"peak_dbfs":db(peak),"gain_db":applied});
    Ok(10f32.powf(applied as f32 / 20.))
}

impl Check {
    pub(crate) fn analyze(self, wb: &Workbench, song: &Song, requested: &str) -> Result<Value> {
        ensure(
            (!self.claims.is_empty() || !self.chords.is_empty())
                && self.claims.len() <= 64
                && self.chords.len() <= 64,
            "请提供音符或和弦假设，每项至多 64 个",
        )?;
        let mut x = self.window.load(wb, song, false)?;
        let algorithm = neural::algorithm(None, self.stem.as_deref(), None)?;
        prepare(&mut x, self.stem.as_deref(), &algorithm)?;
        for c in &self.chords {
            ensure(
                c.start_s >= 0.
                    && c.end_s <= x.duration()
                    && (0.25..=8.).contains(&(c.end_s - c.start_s)),
                "和弦须在窗口内，每段 0.25–8 秒",
            )?;
            if c.chord != "N" {
                super::super::music::chord(&c.chord)?;
            }
        }
        let rate = x.clip.sample_rate as f64;
        let len = ((rate * 0.32) as usize).next_power_of_two();
        let mut planner = FftPlanner::new();
        let mut buf = Vec::new();
        let audio = x.clip_samples();
        let side = x.side.get(x.core.clone()).unwrap_or_default();
        let level_at =
            |range: std::ops::Range<usize>| stereo_rms(&audio[range.clone()], side.get(range));
        let mut results: Vec<Value> = Vec::new();
        let mut replays = Vec::<[f64; 2]>::new();
        let mut voices = None;
        for c in self.claims {
            ensure(
                (0.0..x.duration()).contains(&c.at_s)
                    && c.onset_s.is_none_or(|s| s >= 0. && s <= c.at_s)
                    && c.pitch.is_none_or(|v| v <= 127)
                    && c.confidence.is_none_or(|v| (0.0..=1.).contains(&v)),
                "检查音高、置信度及窗口内秒数",
            )?;
            let center = (c.at_s * rate).round() as usize;
            ensure(
                c.octave_base
                    .is_none_or(|p| p <= 115 && (c.pitch == Some(p) || c.pitch == Some(p + 12))),
                "octave_base 必须是当前音高或低八度音高",
            )?;
            if let Some(index) = c.repeat_of {
                ensure(
                    c.octave_base.is_some()
                        && results.get(index).is_some_and(|r| {
                            r["octave_base"] == c.octave_base.unwrap()
                                && r["at_s"].as_f64().is_some_and(|t| t < c.at_s)
                        }),
                    "repeat_of 应引用本次较早的同一八度对，序号从 0 开始",
                )?;
            }
            let span = if c.octave_base.is_some() {
                c.onset_s.map_or(0.08, |s| (c.at_s - s).clamp(0.03, 0.08))
            } else {
                0.08
            };
            let half = (rate * span).round() as usize;
            let range = center.saturating_sub(half)..(center + half).min(audio.len());
            let segment = &audio[range.clone()];
            buf.resize(len, Complex32::default());
            buf.fill(Complex32::default());
            for (i, &v) in segment.iter().enumerate() {
                buf[i] = Complex32::new(v, side.get(range.start + i).copied().unwrap_or_default())
                    * (std::f32::consts::PI * (i as f32 + 0.5) / segment.len() as f32)
                        .sin()
                        .powi(2);
            }
            planner.plan_fft_forward(len).process(&mut buf);
            let partial = |p: u32, multiple: f64| {
                let b = 440. * 2f64.powf((p as f64 - 69.) / 12.) * multiple * len as f64 / rate;
                let w = (b * 0.026).max(0.5);
                ((b - w).ceil() as usize..((b + w) as usize + 1).min(len / 2))
                    .map(|i| pitch::stereo_power(&buf, i))
                    .fold(0., f32::max)
                    .sqrt()
            };
            let energy = |p| partial(p, 1.);
            let pitch = c.pitch.unwrap_or(60);
            let mut candidates: Vec<_> = (pitch.saturating_sub(5)..=(pitch + 5).min(127))
                .chain(pitch.checked_sub(12))
                .chain((pitch <= 115).then_some(pitch + 12))
                .map(|p| (p, energy(p)))
                .collect();
            candidates.sort_by(|a, b| b.1.total_cmp(&a.1));
            let (alt, peak) = candidates[0];
            let heard = energy(pitch);
            let margin = 20. * (peak.max(1e-10) / heard.max(1e-10)).log10();
            let level = level_at(range);
            let weak = level < 1e-5
                || segment.len() < (rate * 0.05) as usize
                || peak < segment.len() as f32 * 1e-6;
            let conflict = !weak && c.pitch.is_some() && margin > 6.;
            let uncertain = c.confidence.is_none_or(|v| v < 0.65) || c.pitch.is_none();
            let mut onset = None;
            if let Some(t) = c.onset_s {
                let lo = ((t - 0.12).max(0.) * rate) as usize;
                let hi = (((t + 0.12) * rate) as usize).min(audio.len());
                let hop = (rate * 0.01).round() as usize;
                let levels: Vec<_> = (lo..hi)
                    .step_by(hop)
                    .take_while(|i| i + hop <= hi)
                    .map(|i| level_at(i..i + hop))
                    .collect();
                if let Some((i, _)) = levels
                    .windows(2)
                    .enumerate()
                    .map(|(i, w)| (i, w[1] - w[0]))
                    .filter(|(_, d)| *d > level * 0.15 && *d > 1e-6)
                    .max_by(|a, b| a.1.total_cmp(&b.1))
                {
                    onset = Some((lo + (i + 1) * hop) as f64 / rate);
                }
            }
            let timing = c
                .onset_s
                .zip(onset)
                .is_some_and(|(a, b)| (a - b).abs() > 0.05);
            let state = if weak {
                "insufficient"
            } else if conflict {
                "conflict"
            } else if timing {
                "timing"
            } else if uncertain {
                "uncertain"
            } else {
                "consistent"
            };
            let review = state != "consistent";
            let range = [(c.at_s - 0.45).max(0.), (c.at_s + 0.55).min(x.duration())];
            let assist = if requested != "auto" {
                requested
            } else if conflict && (uncertain || pitch.abs_diff(alt) == 12) {
                "enhanced"
            } else if review {
                "standard"
            } else {
                "light"
            };
            let mut evidence = json!({"at_s":c.at_s,"pitch":c.pitch,"model_confidence":c.confidence,"status":state,"assist":assist,
              "rms_dbfs":db(level),"strongest_pitch":(!weak && c.pitch.is_some()).then_some(alt),
              "margin_db":(!weak && c.pitch.is_some()).then_some(margin),"octave_conflict":conflict && pitch.abs_diff(alt)==12,
              "onset_estimate_s":onset,"timing_conflict":timing,"review_s":review.then_some(range)});
            // 奇数泛音支持低八度，但混音中也可能来自另一件乐器。
            let mut changes_octave = false;
            if let Some(p) = c.octave_base {
                evidence["octave_base"] = json!(p);
                let low = energy(p);
                let upper = energy(p + 12);
                let level = low.max(upper);
                if !weak
                    && level > peak * 0.03
                    && 440. * 2f64.powf((p as f64 - 69.) / 12.) * 2. < rate / 2.
                {
                    let relative =
                        |a: f32, b: f32| 20. * (a.max(level * 1e-5) / b.max(level * 1e-5)).log10();
                    let balance = relative(upper, low);
                    evidence["upper_minus_lower_db"] = json!(balance);
                    if 440. * 2f64.powf((p as f64 - 69.) / 12.) * 3. < rate / 2. {
                        evidence["third_partial_db"] = json!(relative(partial(p, 3.), level));
                    }
                    if let Some(k) = c.repeat_of {
                        evidence["repeat_of"] = json!(k);
                        if let Some(other) = results[k]["upper_minus_lower_db"].as_f64() {
                            changes_octave =
                                (other > 6. && balance < -6.) || (other < -6. && balance > 6.);
                            evidence["repeat_peak_flip"] = json!(changes_octave);
                        }
                    }
                }
            }
            // 仅凭最强峰换音会把伴奏当主奏。轻度也对强冲突做一次局部谐波核对。
            if review && !weak && (conflict || assist != "light") {
                let lo = (range[0] * rate) as usize;
                let hi = ((range[1] * rate) as usize).min(audio.len());
                let notes = pitch::analyze(
                    &audio[lo..hi],
                    side.get(lo..hi).unwrap_or_default(),
                    x.clip.sample_rate,
                );
                let at = c.at_s - lo as f64 / rate;
                if let Some(n) = notes
                    .iter()
                    .find(|n| n.role == "lead" && n.start_s <= at && at < n.end_s)
                {
                    evidence["detector"] = json!({"pitch":n.pitch,"confidence":n.confidence,"alternatives":n.alternatives,
                        "disagrees":c.pitch.map(|p|p!=n.pitch)});
                }
            }
            let disputed = conflict
                && evidence["detector"]["pitch"]
                    .as_u64()
                    .is_some_and(|p| p != alt as u64);
            // 仅对疑似声部冲突或八度误判调用多拍核对。复用本次调用的同一份检测。
            if conflict && (disputed || pitch.abs_diff(alt) == 12) && x.duration() >= 1.5 {
                if voices.is_none() {
                    voices = Some(x.notes(false, None)?);
                }
                if let Some(n) = voices.as_ref().and_then(|ns| {
                    ns.iter()
                        .find(|n| n.role == "lead" && n.start_s <= c.at_s && c.at_s < n.end_s)
                }) {
                    evidence["voice"] = json!({"pitch":n.pitch,"confidence":n.confidence,"match":n.evidence["voice_review"]});
                }
            }
            let decision = match evidence["detector"]["pitch"].as_u64() {
                _ if changes_octave => "disputed",
                Some(p) if c.pitch == Some(p as u32) && !timing => "retain",
                Some(p) if conflict && p != alt as u64 => "disputed",
                _ if review => "relisten",
                _ => "retain",
            };
            let (issue, action) = if decision == "retain" {
                ("none", "retain")
            } else if weak {
                ("weak", "boost_weak")
            } else if changes_octave || conflict && pitch.abs_diff(alt) == 12 {
                ("octave", "inspect_harmonics")
            } else if disputed {
                ("voice", "compare_voice")
            } else if timing {
                ("timing", "inspect_onset")
            } else if conflict {
                ("pitch", "compare_pitch")
            } else {
                ("uncertain", "relisten")
            };
            evidence["issue_kind"] = json!(issue);
            evidence["action"] = json!(action);
            evidence["decision"] = json!(decision);
            if changes_octave {
                evidence["review_s"] = json!(range);
                evidence["status"] = json!("conflict");
                if requested == "auto" {
                    evidence["assist"] = json!("enhanced");
                }
            }
            if decision != "retain" {
                replays.push(range);
            }
            results.push(evidence);
        }
        let mut chord_checks = Vec::new();
        let mut deferred = 0;
        if !self.chords.is_empty() {
            let notes = match voices {
                Some(v) => v,
                None => x.notes(false, None)?,
            };
            for (index, c) in self.chords.iter().enumerate() {
                let detected = pitch::chord_at(&notes, c.start_s, c.end_s, c.end_s - c.start_s);
                let result = compare_chord(c, detected, requested, index)?;
                if requested != "light" || result["decision"] != "retain" {
                    chord_checks.push(result);
                }
            }
            if requested == "light" && chord_checks.len() > 2 {
                chord_checks.sort_by(|a, b| {
                    let rank = |v: &Value| {
                        (
                            v["status"] == "conflict",
                            v["detector"]["confidence"].as_f64().unwrap_or(0.),
                        )
                    };
                    rank(b).partial_cmp(&rank(a)).unwrap()
                });
                deferred = chord_checks.len() - 2;
                chord_checks.truncate(2);
                chord_checks.sort_by_key(|v| v["index"].as_u64());
            }
        }
        replays.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let mut merged = Vec::<[f64; 2]>::new();
        for range in replays {
            if let Some(last) = merged.last_mut()
                && range[0] <= last[1]
                && range[1] - last[0] <= 3.
            {
                last[1] = last[1].max(range[1]);
            } else {
                merged.push(range);
            }
        }
        Ok(
            json!({"source":x.info(),"stem":self.stem,"checks":results,"chord_checks":chord_checks,"chords_checked":self.chords.len(),"chords_deferred":deferred,"review_windows":merged,"requested":requested}),
        )
    }
}
fn compare_chord(c: &ChordClaim, detected: Value, requested: &str, index: usize) -> Result<Value> {
    use super::super::music::chord;
    let predicted = detected["chord"].as_str().unwrap_or("N");
    let unknown = predicted == "N" || c.chord == "N";
    let mut bass_conflict = false;
    let mut mismatch = false;
    if !unknown {
        let (given, bass) = chord(&c.chord)?;
        let (actual, _) = chord(predicted)?;
        mismatch = given.get(..3) != actual.get(..3);
        if c.chord.contains('/')
            && let Some(low) = detected["bass"].as_str()
        {
            bass_conflict = chord(low)?.1 != bass;
        }
    }
    let inversion = bass_conflict
        || (mismatch && detected["bass"] != detected["root"] && detected["bass"].is_string());
    let (status, issue, decision) = if unknown {
        ("uncertain", "uncertain", "relisten")
    } else if inversion {
        ("conflict", "inversion", "disputed")
    } else if mismatch {
        ("conflict", "harmony", "disputed")
    } else if detected["ambiguous"] == true {
        ("uncertain", "uncertain", "relisten")
    } else {
        ("consistent", "none", "retain")
    };
    let assist = if requested != "auto" {
        requested
    } else if issue == "none" {
        "light"
    } else if inversion {
        "enhanced"
    } else {
        "standard"
    };
    Ok(
        json!({"index":index,"start_s":c.start_s,"end_s":c.end_s,"chord":c.chord,"status":status,"issue_kind":issue,
        "decision":decision,"action":if decision=="retain"{"retain"}else{"compare_harmony"},"assist":assist,"detector":detected}),
    )
}
impl StudioSession {
    pub fn check_audio_hypotheses(&self, query: Check) -> Result<Value> {
        let ctx = self.cli_context(None)?;
        query.analyze(
            &self.workbench,
            &self.workbench.project,
            ctx["perception"]["requested"].as_str().unwrap_or("auto"),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compare_inversion_without_conflating_root_and_bass() {
        let d = json!({"chord":"A","bass":"C#","root":"A","inversion":"first","ambiguous":false});
        for (s, issue) in [
            ("A", "none"),
            ("A/Db", "none"),
            ("A/E", "inversion"),
            ("C#m", "inversion"),
            ("N", "uncertain"),
        ] {
            let c = ChordClaim {
                start_s: 0.,
                end_s: 2.,
                chord: s.to_owned(),
            };
            let v = compare_chord(&c, d.clone(), "auto", 0).unwrap();
            assert_eq!(v["issue_kind"], issue);
            assert_eq!(v["action"] == "retain", issue == "none");
            if issue == "inversion" {
                assert_eq!(v["assist"], "enhanced");
            }
        }
    }
}
