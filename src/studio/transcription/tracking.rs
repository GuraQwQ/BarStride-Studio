//! 主奏身份复核。只在已有的同时发声候选中交换角色，保留原始音符与时间。
use super::{DetectedNote, Result, ensure, pitch};
use serde_json::json;

#[derive(Clone, Copy, Default)]
struct Profile {
    pan: f64,
    amplitude: f64,
    brightness: f64,
    decay: f64,
    level: f64,
}

// 在基频附近取左右幅值，避免整段伴奏的声像掩盖主奏。使用二阶递推避免按音符分配频谱。
fn position(mid: &[f32], side: &[f32], rate: u32, hz: f64, time: f64) -> (f64, f64) {
    let center = (time * rate as f64).round() as usize;
    let half = (rate as f64 * 0.09) as usize;
    let lo = center.saturating_sub(half);
    let hi = (center + half).min(mid.len());
    let mut best = (0., 0.);
    if hi <= lo + 1 || side.is_empty() {
        return best;
    }
    for ratio in [1.0, 0.985, 1.015] {
        let coeff = 2. * (std::f64::consts::TAU * hz * ratio / rate as f64).cos();
        let (mut l, mut ll, mut r, mut rr) = (0., 0., 0., 0.);
        // Hann 窗同样使用递推。
        let angle = std::f64::consts::TAU / (hi - lo) as f64;
        let (mut w, mut prev) = (1., angle.cos());
        let scale = 2. * prev;
        for i in lo..hi {
            let m = mid[i] as f64;
            let s = side[i] as f64;
            (ll, l) = (l, (m - s) * (1. - w) + coeff * l - ll);
            (rr, r) = (r, (m + s) * (1. - w) + coeff * r - rr);
            (prev, w) = (w, scale * w - prev);
        }
        let energy = |a: f64, b: f64| (a * a + b * b - coeff * a * b).max(0.).sqrt();
        let (left, right) = (energy(l, ll), energy(r, rr));
        let amp = (left + right) / (hi - lo) as f64;
        if amp > best.1 && amp > 1e-7 {
            best = ((right - left) / (right + left), amp);
        }
    }
    best
}

fn sample_time(n: &DetectedNote) -> f64 {
    n.start_s + ((n.end_s - n.start_s) * 0.4).min(0.18)
}

fn profile(n: &DetectedNote, mid: &[f32], side: &[f32], rate: u32) -> Profile {
    let time = sample_time(n);
    let hz = 440. * 2f64.powf((n.pitch as f64 - 69.) / 12.);
    let (pan, amplitude) = position(mid, side, rate, hz, time);
    Profile {
        pan,
        amplitude,
        brightness: n.evidence["brightness"].as_f64().unwrap_or_default(),
        decay: n.evidence["decay_db"].as_f64().unwrap_or_default(),
        level: n.evidence["peak_dbfs"].as_f64().unwrap_or(-90.),
    }
}

// 分离的钢琴、吉他仍可同时弹奏和弦和旋律。按基频响度和音程回溯一条上声部，允许跳过弱起音。
pub(super) fn upper_line(notes: &mut [DetectedNote], mid: &[f32], side: &[f32], rate: u32) {
    let mut paths = Vec::<(f64, Option<usize>, Option<usize>)>::new();
    let mut best = None::<usize>;
    for (i, n) in notes.iter().enumerate() {
        let f = profile(n, mid, side, rate);
        let level = if f.amplitude > 0. {
            20. * f.amplitude.log10()
        } else {
            f.level.max(-50.)
        };
        let weight = 2.2
            + (n.pitch as f64 - 67.).clamp(-16., 14.) * 0.11
            + ((level + 32.) * 0.16).clamp(-4., 2.)
            + n.confidence as f64
            - if n.evidence["carry_in"] == true {
                4.
            } else {
                0.
            };
        let mut path = (0., None);
        for j in (0..i).rev() {
            let prev = &notes[j];
            let dt = n.start_s - prev.start_s;
            if dt > 0.55 {
                if let Some(b) = paths[j].2
                    && paths[b].0 - 3. > path.0
                {
                    path = (paths[b].0 - 3., Some(b));
                }
                break;
            }
            if dt < 0.055 {
                continue;
            }
            let cost = 0.19 * n.pitch.abs_diff(prev.pitch) as f64
                + (prev.end_s - n.start_s).clamp(0., 0.18) * 5.;
            if paths[j].0 - cost > path.0 {
                path = (paths[j].0 - cost, Some(j));
            }
        }
        let score = weight + path.0;

        if score > best.map_or(0., |b| paths[b].0) {
            best = Some(i);
        }
        paths.push((score, path.1, best));
    }
    for n in notes.iter_mut() {
        n.role = "accompaniment".into();
    }
    while let Some(i) = best {
        notes[i].role = "lead".into();
        notes[i].evidence["upper_line"] = json!(true);
        best = paths[i].1;
    }
}

fn median(mut data: Vec<f64>) -> f64 {
    data.sort_by(f64::total_cmp);
    (data[data.len() / 2] + data[(data.len() - 1) / 2]) * 0.5
}

pub(super) fn resolve(
    notes: &mut [DetectedNote],
    mid: &[f32],
    side: &[f32],
    rate: u32,
    at: Option<f64>,
) -> Result<()> {
    let active = |n: &DetectedNote, t: f64| n.start_s <= t && t < n.end_s;
    let stereo = side.iter().any(|s| s.abs() > 1e-7);
    let mut leads = notes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.role == "lead")
        .map(|(i, _)| i)
        .collect::<Vec<_>>();
    if let Some(t) = at {
        ensure(
            leads.iter().any(|&i| active(&notes[i], t)),
            "请在窗口内选择一处清晰的主旋律起音后位置",
        )?;
        leads.sort_by(|&a, &b| {
            let distance = |i: usize| {
                if active(&notes[i], t) {
                    0.
                } else {
                    (notes[i].start_s - t).abs()
                }
            };
            distance(a).total_cmp(&distance(b))
        });
    }
    let reference: Vec<_> = leads
        .iter()
        .copied()
        .filter(|&i| {
            notes[i].end_s - notes[i].start_s >= 0.12 || at.is_some_and(|t| active(&notes[i], t))
        })
        .take(4)
        .collect();
    if reference.is_empty() || (at.is_none() && reference.len() < 3) {
        return Ok(());
    }
    let features: Vec<_> = notes
        .iter()
        .map(|n| {
            if matches!(n.role.as_str(), "lead" | "accompaniment") {
                profile(n, mid, side, rate)
            } else {
                Profile::default()
            }
        })
        .collect();
    if stereo {
        for (n, f) in notes.iter_mut().zip(&features) {
            if f.amplitude > 1e-5 {
                n.evidence["fundamental_pan"] = json!((f.pan * 1000.).round() / 1000.);
            }
        }
    }
    let center = median(reference.iter().map(|&i| features[i].pan).collect());
    // 单独稳定还不够，主奏和伴奏必须有足够的横向间距。共用声像时优先用音色参照。
    let separation: Vec<_> = notes
        .iter()
        .zip(&features)
        .filter(|(n, f)| {
            n.role == "accompaniment" && n.end_s - n.start_s >= 0.12 && f.amplitude > 0.
        })
        .map(|(_, f)| (f.pan - center).abs())
        .collect();
    let stable = stereo
        && !separation.is_empty()
        && median(separation) > 0.15
        && reference
            .iter()
            .filter(|&&i| features[i].amplitude > 0. && (features[i].pan - center).abs() < 0.08)
            .count()
            >= 3;
    let seed = features[reference[0]];
    let coherent = reference
        .iter()
        .filter(|&&i| {
            let f = features[i];
            (f.brightness - seed.brightness).abs() < 0.06 && (f.decay - seed.decay).abs() < 3.
        })
        .count()
        >= 3;
    if !stable && !coherent && at.is_none() {
        if stereo {
            pitch::connect_voices(notes);
        }
        return Ok(());
    }
    let distance = |f: Profile| {
        let diff = |s: Profile| {
            (s.brightness - f.brightness).abs() * 20.
                + (s.level - f.level).abs() / 10.
                + (s.decay - f.decay).abs().min(20.) / 20.
        };
        let aggregate = median(reference.iter().map(|&i| diff(features[i])).collect());
        if at.is_some() || coherent {
            0.75 * diff(seed) + 0.25 * aggregate
        } else {
            aggregate
        }
    };
    let mut swaps = Vec::new();
    for i in leads {
        let n = &notes[i];
        if at.is_some_and(|t| active(n, t)) {
            continue;
        }
        let f = features[i];
        let spatial = stable && f.amplitude > 0. && (f.pan - center).abs() > 0.15;
        if stable && !spatial {
            continue;
        }
        let t = (n.start_s + n.end_s) * 0.5;
        let base = distance(f);
        let start = notes.partition_point(|v| v.start_s < n.start_s - 0.32);
        let best = notes
            .iter()
            .enumerate()
            .skip(start)
            .take_while(|(_, v)| v.start_s <= t)
            .filter(|(_, v)| {
                v.role == "accompaniment" && active(v, t) && v.pitch.abs_diff(n.pitch) <= 19
            })
            .filter_map(|(j, v)| {
                let other = features[j];
                let cost = distance(other);
                // 短促泛音不能代替持续中的主奏。分别测量各自起音后的稳定段。
                let overlap = v.end_s.min(n.end_s) - v.start_s.max(n.start_s);
                // 音色参照允许略有先后，但候选仍须覆盖主奏的一半以上。
                let span = n.end_s - n.start_s;
                if overlap <= 0.5 * span
                    || v.end_s - v.start_s < 0.6 * span
                    || spatial && v.pitch == n.pitch + 12 && other.amplitude <= f.amplitude
                {
                    return None;
                }
                if spatial
                    && (v.end_s - n.end_s).abs() <= 0.32
                    && (other.pan - center).abs() < 0.08
                    && other.amplitude > 0.18 * f.amplitude
                {
                    let weight = (other.amplitude / f.amplitude).ln() - 0.1 * cost;
                    return Some((j, weight, true));
                }
                if !stable
                    && (v.start_s - n.start_s).abs() <= 0.14
                    && (v.end_s - n.end_s).abs() <= 0.2
                    && cost + 0.55 < base
                {
                    return Some((j, base - cost, false));
                }
                None
            })
            .max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((j, weight, spatial)) = best {
            swaps.push((i, j, weight, spatial));
        } else if spatial {
            notes[i].evidence["voice_review"] = json!({"changed":false,"pan":f.pan,"reference_pan":center,"reason":"position_shift"});
        }
    }
    swaps.sort_by(|a, b| b.2.total_cmp(&a.2));
    for (i, j, _, spatial) in swaps {
        if notes[j].role != "accompaniment" {
            continue;
        }
        notes[i].role = "accompaniment".into();
        notes[j].role = "lead".into();
        notes[j].evidence["voice_review"] = json!({"changed":true,"previous_pitch":notes[i].pitch,
          "reason":if spatial{"stereo"}else{"timbre"},"pan":features[j].pan,"reference_pan":center});
    }
    pitch::connect_voices(notes);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timbre_follows_offset_notes_but_skips_short_overtones() {
        let note = |start_s: f64, end_s: f64, pitch: u32, role: &str, b: f64| DetectedNote {
            start_s,
            end_s,
            pitch,
            role: role.into(),
            velocity: 90,
            confidence: 0.8,
            instrument: "pitched".into(),
            alternatives: vec![],
            evidence: json!({"brightness":b,"decay_db":2.0,"peak_dbfs":-15.}),
        };
        let mut ns = vec![
            note(0., 0.4, 72, "lead", 0.22),
            note(0.5, 0.9, 74, "lead", 0.2),
            note(1., 1.4, 76, "lead", 0.21),
            note(1.42, 1.75, 73, "accompaniment", 0.21),
            note(1.50, 1.92, 67, "lead", 0.65),
            note(2., 2.4, 65, "lead", 0.62),
            note(2.1, 2.3, 77, "accompaniment", 0.2),
        ];
        resolve(&mut ns, &[], &[], 12000, None).unwrap();
        assert_eq!(ns[3].role, "lead");
        assert_eq!(ns[4].role, "accompaniment");
        assert_eq!(ns[5].role, "lead");
        let mut chord = vec![
            note(0., 0.8, 60, "accompaniment", 0.2),
            note(0., 0.35, 77, "accompaniment", 0.3),
            note(0.16, 0.55, 79, "accompaniment", 0.3),
            note(0.16, 0.24, 91, "accompaniment", 0.4),
        ];
        upper_line(&mut chord, &[], &[], 12000);
        pitch::connect_voices(&mut chord);
        assert_eq!(
            chord
                .iter()
                .filter(|n| n.role == "lead")
                .map(|n| n.pitch)
                .collect::<Vec<_>>(),
            [77, 79]
        );
        assert_eq!(chord[2].evidence["previous_index"], 1);
    }

    #[test]
    fn fundamental_pan_ignores_other_tones_and_mirrors() {
        let tone = |i: usize, f: f64| (i as f64 * std::f64::consts::TAU * f / 12000.).sin() as f32;
        let mid: Vec<_> = (0..4800).map(|i| tone(i, 440.) + tone(i, 330.)).collect();
        let side: Vec<_> = (0..4800)
            .map(|i| 0.22 * tone(i, 440.) - 0.4 * tone(i, 330.))
            .collect();
        for sign in [1., -1.] {
            let mirrored: Vec<_> = side.iter().map(|v| v * sign).collect();
            let (pan, _) = position(&mid, &mirrored, 12000, 440., 0.2);
            assert!((pan - 0.22 * sign as f64).abs() < 0.01);
        }
        assert_eq!(position(&mid, &[], 12000, 440., 0.2), (0., 0.));
    }
}
