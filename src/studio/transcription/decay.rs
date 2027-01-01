//! 用原录音复核陌生音源的阻尼与推断的踏板延音。
use super::DetectedNote;
const PROFILE: &str = "_decay_v1";

const WINDOW: f64 = 0.065;
const STEP: f64 = 0.035;
const FIRST: f64 = 0.090;
const PROBES: usize = 32;

pub(super) struct Decay {
    rate: f64,
    hann: Vec<f64>,
}

impl Decay {
    pub(super) fn new(rate: u32) -> Self {
        let width = (rate as f64 * WINDOW).round() as usize;
        let hann = (0..width)
            .map(|i| {
                let phase = std::f64::consts::TAU * i as f64 / (width - 1) as f64;
                0.5 - 0.5 * phase.cos()
            })
            .collect();
        Self {
            rate: rate as f64,
            hann,
        }
    }

    // Goertzel 逐声道估算基频和前三个泛音，左右反相时仍保留各声道能量。
    fn energy(
        &self,
        pcm: &[f32],
        channels: usize,
        start: usize,
        coefficients: &[f64],
    ) -> Option<f64> {
        let data = pcm.get(start * channels..(start + self.hann.len()) * channels)?;
        let mut total = 0.;
        for channel in 0..channels {
            let mut a = [0.; 4];
            let mut b = [0.; 4];
            for (frame, w) in data.chunks_exact(channels).zip(&self.hann) {
                let x = frame[channel] as f64 * w;
                for (i, &c) in coefficients.iter().enumerate() {
                    let next = x + c * a[i] - b[i];
                    b[i] = a[i];
                    a[i] = next;
                }
            }
            for (i, &c) in coefficients.iter().enumerate() {
                total += (a[i] * a[i] + b[i] * b[i] - c * a[i] * b[i]).max(0.);
            }
        }
        Some(total)
    }

    // 缓存有效窗数、弱信号掩码和连续响窗相对起音的终点，续算和翻页时沿用。
    pub(super) fn observe(&self, n: &mut DetectedNote, pcm: &[f32], channels: usize) -> bool {
        if n.evidence["calibrated"] == true
            || n.end_s - n.start_s < 0.095
            || n.end_s - n.start_s < 0.22 && n.evidence["pedal_end_s"].is_number()
            || n.evidence["carry_in"] == true
            || n.evidence[PROFILE][2].is_f64()
        {
            return false;
        }
        n.evidence[PROFILE] = serde_json::json!(self.profile(n, pcm, channels));
        true
    }

    fn profile(&self, n: &mut DetectedNote, pcm: &[f32], channels: usize) -> (usize, u32, f64) {
        let f = 440. * 2f64.powf((n.pitch as f64 - 69.) / 12.);
        let count = ((self.rate * 0.48 / f) as usize).min(4);
        if count == 0 {
            return (0, 0, 0.);
        }
        let coeff: [f64; 4] = std::array::from_fn(|i| {
            2. * (std::f64::consts::TAU * f * (i + 1) as f64 / self.rate).cos()
        });
        let at = |t: f64| {
            self.energy(
                pcm,
                channels,
                ((n.start_s + t) * self.rate).round() as usize,
                &coeff[..count],
            )
        };
        // 断奏在常规阻尼探针开始前就可能衰减。连续两个弱窗才作辅助依据。
        if n.evidence["pedal_end_s"].is_null()
            && let (Some(attack), Some(mid), Some(tail)) = (at(0.), at(0.07), at(0.105))
            && attack > 1e-8
            && mid.max(tail) < attack * 0.4
        {
            n.evidence["early_decay"] = true.into();
        }
        if n.end_s - n.start_s < 0.22 {
            return (0, 0, 0.);
        }
        let (Some(x), Some(y), Some(z)) = (at(0.020), at(0.055), at(FIRST)) else {
            return (0, 0, 0.);
        };
        let reference = x.min(y).max(x.max(y).min(z));
        if reference <= 1e-8 {
            return (0, 0, 0.);
        }
        let mut mask = 0;
        let mut len = 0;
        let mut levels = [0.; PROBES + 2];
        levels[..2].copy_from_slice(&[x, y]);
        for i in 0..PROBES {
            let t = FIRST + STEP * i as f64;
            if t + WINDOW > n.end_s - n.start_s {
                break;
            }
            let Some(energy) = at(t) else {
                break;
            };
            if energy < 0.005 * reference {
                mask |= 1 << i;
            }
            levels[i + 2] = energy;
            len += 1;
        }
        // 快速下降并持续三个弱窗才视作止音。先校正干奏尾点，避免重复乐句
        // 把另一声部的余响再借作键长。已有独立松键证据时仍只复核踏板。
        if n.release().is_none()
            && let Some((i, _)) =
                levels[..len + 2]
                    .windows(5)
                    .enumerate()
                    .skip(2)
                    .find(|&(i, w)| {
                        // 双弦拍频或短暂遮挡会形成深谷。若随后连续回升，继续寻找真正的阻尼。
                        let rebound = &levels[i + 5..(i + 11).min(len + 2)];
                        w[1] >= reference * 0.04
                            && w[2] * 4. < w[1]
                            && w[3] * 4. < w[0]
                            && w[2..].iter().all(|e| *e < reference * 0.08)
                            && w[4] < reference * 0.05
                            && !rebound
                                .windows(2)
                                .any(|pair| pair[0].min(pair[1]) > w[1] * 0.2)
                    })
        {
            n.end_s = n.start_s + 0.020 + WINDOW / 2. + (i + 1) as f64 * STEP;
            if let Some(fields) = n.evidence.as_object_mut() {
                if fields
                    .remove("pedal_start_s")
                    .and_then(|d| d.as_f64())
                    .is_some_and(|down| down <= n.start_s + 0.08)
                {
                    fields.insert("damped_in_pedal".into(), true.into());
                }
                fields.remove("pedal_end_s");
                fields.insert("damped_after_release".into(), true.into());
            }
            return (len, mask, 0.);
        }
        // 只在估计声尾后连续保持在起音能量的 1/16 以上时，才考虑接到同键重击。
        let ringing = (0..6)
            .take_while(|&i| {
                at(n.end_s - n.start_s + STEP * i as f64)
                    .is_some_and(|energy| energy * 16. >= reference)
            })
            .count();
        // 拼接可把同一个音的尾点向后移，响窗只证明原始录音里实际测量的位置。
        let until = if ringing >= 2 {
            n.end_s - n.start_s + WINDOW + STEP * (ringing - 1) as f64
        } else {
            0.
        };
        (len, mask, until)
    }

    pub(super) fn verify(self, notes: &mut [DetectedNote]) {
        let mut next = [None::<f64>; 128];
        for n in notes.iter_mut().rev() {
            let successor = next[n.pitch as usize].take();
            let Some(profile) = n
                .evidence
                .as_object_mut()
                .and_then(|fields| fields.remove(PROFILE))
            else {
                continue;
            };
            let (Some(off), Some(len), Some(mask)) =
                (n.release(), profile[0].as_u64(), profile[1].as_u64())
            else {
                continue;
            };
            let mut count = 0;
            let mut weak = 0;
            for i in 0..(len as usize).min(PROBES) {
                let time = n.start_s + FIRST + STEP * i as f64;
                if time + WINDOW <= n.end_s && (0.05..0.225).contains(&(time - off)) {
                    count += 1;
                    // 多数窗口比起音稳定段低约 23 dB 才否决延音，单一低谷不作结论。
                    if mask & (1 << i) != 0 {
                        weak += 1;
                    }
                }
            }
            if count >= 2 && weak * 2 > count {
                if let Some(fields) = n.evidence.as_object_mut() {
                    fields.remove("pedal_start_s");
                    fields.remove("pedal_end_s");
                    fields.insert("damped_after_release".into(), true.into());
                }
                continue;
            }
            if !n.evidence["pedal_end_s"].is_number() {
                continue;
            }
            next[n.pitch as usize] = Some(n.start_s);
            if n.evidence["release_basis"] == "repeat"
                && let Some(at) = successor
                && at - n.end_s >= WINDOW + STEP
                && profile[2]
                    .as_f64()
                    .is_some_and(|until| at - n.start_s <= until + STEP)
            {
                n.evidence["ring_until_s"] = serde_json::json!(at);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damping_shortens_a_dry_key_but_a_dip_or_natural_decay_does_not() {
        for (gap, damped) in [(0., false), (0.04, false), (0.08, false), (0.5, true)] {
            let mut note = DetectedNote {
                pitch: 69,
                start_s: 0.1,
                end_s: 0.8,
                velocity: 75,
                confidence: 0.8,
                role: "lead".into(),
                instrument: "piano".into(),
                alternatives: vec![],
                evidence: serde_json::json!({"pedal_start_s":0.2,"pedal_end_s":0.8}),
            };
            let pcm: Vec<_> = (0..16000)
                .map(|i| {
                    let t = i as f32 / 16000.;
                    if (0.36..0.36 + gap).contains(&t) {
                        0.
                    } else {
                        (-4. * t).exp() * (std::f32::consts::TAU * 440. * t).sin()
                    }
                })
                .collect();
            let decay = Decay::new(16000);
            assert!(decay.observe(&mut note, &pcm, 1));
            assert!(!decay.observe(&mut note, &pcm, 1));
            assert_eq!(note.start_s, 0.1);
            assert_eq!(note.evidence["pedal_end_s"].is_null(), damped);
            let expected = if damped { 0.36 } else { 0.8 };
            assert!((note.end_s - expected).abs() < STEP);
        }
    }

    #[test]
    fn beating_strings_keep_the_whole_note() {
        let mut note = DetectedNote {
            pitch: 69,
            start_s: 0.,
            end_s: 1.2,
            velocity: 80,
            confidence: 0.9,
            role: "lead".into(),
            instrument: "piano".into(),
            alternatives: vec![],
            evidence: serde_json::json!({"pedal_start_s":0.2,"pedal_end_s":1.2}),
        };
        let pcm: Vec<_> = (0..19200)
            .map(|i| {
                let t = i as f32 / 16000.;
                let phase = std::f32::consts::TAU * t;
                0.5 * (-t).exp() * ((440. * phase).sin() + (441.5 * phase).sin())
            })
            .collect();
        assert!(Decay::new(16000).observe(&mut note, &pcm, 1));
        assert_eq!(note.end_s, 1.2);
        assert_eq!(note.evidence["pedal_end_s"], 1.2);
    }

    #[test]
    fn restrike_needs_continuous_energy_and_a_pedalled_successor() {
        for (until, wet, end, expected) in [
            (0., true, 0.3, None),
            (0.4, true, 0.3, None),
            (0.575, false, 0.3, None),
            (0.575, true, 0.3, Some(0.5)),
            (0.575, true, 0.8, None),
        ] {
            let note = |start: f64| DetectedNote {
                pitch: 60,
                start_s: start,
                end_s: start + 0.3,
                velocity: 90,
                confidence: 0.9,
                role: "lead".into(),
                instrument: "piano".into(),
                alternatives: vec![],
                evidence: serde_json::json!({"release_basis":"repeat","release_s":start+0.15,
                    "pedal_end_s":start+0.3, (PROFILE):[5,0,until]}),
            };
            let mut notes = [note(0.), note(end + 0.2)];
            notes[0].end_s = end;
            if !wet {
                notes[1].evidence["pedal_end_s"] = serde_json::Value::Null;
            }
            Decay::new(16000).verify(&mut notes);
            assert_eq!(notes[0].evidence["ring_until_s"].as_f64(), expected);
            assert_eq!(notes[0].release(), Some(0.15));
            assert_eq!(notes[0].end_s, end);
        }
    }

    #[test]
    fn stereo_decay_can_veto_a_tail_without_changing_the_key() {
        for sustained in [false, true] {
            let mut note = DetectedNote {
                pitch: 69,
                start_s: 0.,
                end_s: 0.7,
                velocity: 92,
                confidence: 0.8,
                role: "lead".into(),
                instrument: "piano".into(),
                alternatives: vec![],
                evidence: serde_json::json!({"pedal_start_s":0.1,"pedal_end_s":0.7,"release_s":0.2}),
            };
            let pcm: Vec<_> = (0..16000)
                .flat_map(|i| {
                    let x = if !sustained && i >= 3500 {
                        0.
                    } else {
                        (std::f32::consts::TAU * 440. * i as f32 / 16000.).sin()
                    };
                    [x, -x]
                })
                .collect();
            let decay = Decay::new(16000);
            note.evidence[PROFILE] = serde_json::json!([5, 0, 6]);
            assert!(decay.observe(&mut note, &pcm, 2));
            assert!(!decay.observe(&mut note, &pcm, 2));
            decay.verify(std::slice::from_mut(&mut note));
            assert_eq!(note.release(), Some(0.2));
            assert_eq!(note.evidence["pedal_end_s"].is_number(), sustained);
        }
    }
}
