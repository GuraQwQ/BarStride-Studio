use super::{DetectedNote, pitch};
use serde_json::json;

const STEP_S: usize = 30;

pub(super) fn analyze(samples: &[f32], side: &[f32], rate: u32) -> Vec<DetectedNote> {
    let context = rate as usize;
    let step = STEP_S * context;
    if rate < 1000 || samples.len() <= step {
        return pitch::analyze(samples, side, rate);
    }
    let mut notes = Vec::new();
    for start in (0..samples.len()).step_by(step) {
        let left = start.saturating_sub(context);
        let right = (start + step + context).min(samples.len());
        let block = pitch::analyze(
            &samples[left..right],
            side.get(left..right).unwrap_or_default(),
            rate,
        );
        stitch(
            &mut notes,
            block,
            left as f64 / rate as f64,
            start as f64 / rate as f64,
        );
    }
    notes.sort_by(|a, b| a.start_s.total_cmp(&b.start_s).then(a.pitch.cmp(&b.pitch)));
    pitch::connect_voices(&mut notes);
    notes
}

pub(super) fn stitch(notes: &mut Vec<DetectedNote>, block: Vec<DetectedNote>, offset: f64, seam: f64) {
    // 由起音所在主窗负责发音。只在相邻窗之间一对一匹配，保留同音叠奏和重新起音。
    let mut crossing: Vec<_> = notes
        .iter()
        .enumerate()
        .filter_map(|(i, n)| (n.end_s > seam).then_some(i))
        .collect();
    for mut n in block {
        n.start_s += offset;
        n.end_s += offset;
        if n.end_s <= seam || n.start_s >= seam + STEP_S as f64 {
            continue;
        }
        for field in ["release_s", "pedal_start_s", "pedal_end_s"] {
            if let Some(time) = n.evidence[field].as_f64() {
                n.evidence[field] = json!(time + offset);
            }
        }
        if n.start_s < seam + 0.04 {
            let best = crossing
                .iter()
                .enumerate()
                .filter_map(|(slot, &i)| {
                    let prev = &notes[i];
                    if prev.pitch != n.pitch
                        || (prev.role == "drums") != (n.role == "drums")
                        || prev.end_s <= n.start_s
                    {
                        return None;
                    }
                    // 长音在左上下文起点附近可能缺少半个频谱窗。
                    let diff = (prev.start_s.max(offset) - n.start_s).abs();
                    let limit = if prev.start_s < offset { 0.16 } else { 0.04 };
                    (diff <= limit).then_some((slot, prev.role != n.role, diff))
                })
                .min_by(|a, b| a.1.cmp(&b.1).then_with(|| a.2.total_cmp(&b.2)));
            if let Some((slot, _, _)) = best {
                let prev = &mut notes[crossing.swap_remove(slot)];
                let fraction = ((n.end_s - seam) / (n.end_s - prev.start_s)) as f32;
                prev.confidence += (n.confidence - prev.confidence) * fraction;
                prev.end_s = n.end_s;
                for field in ["release_s", "pedal_start_s", "pedal_end_s"] {
                    if let Some(time) = n.evidence[field].as_f64() {
                        let time = if field == "pedal_start_s" {
                            time.min(prev.evidence[field].as_f64().unwrap_or(time))
                        } else { time };
                        prev.evidence[field] = json!(time);
                    }
                }
                continue;
            }
        }
        notes.push(n);
    }
}

pub(super) fn crop(mut notes: Vec<DetectedNote>, start_s: f64, end_s: f64) -> Vec<DetectedNote> {
    // 保留上下文推断出的声部与原始事件顺序，只重映射窗内索引。
    let mut indices = Vec::with_capacity(notes.len());
    let mut kept = 0;
    notes.retain_mut(|n| {
        if n.end_s.min(end_s) <= n.start_s.max(start_s) {
            indices.push(None);
            return false;
        }
        if let Some(previous) = n.evidence["previous_index"].as_u64() {
            if let Some(&Some(i)) = indices.get(previous as usize) {
                n.evidence["previous_index"] = json!(i);
            } else {
                n.evidence.as_object_mut().unwrap().remove("previous_index");
            }
        }
        indices.push(Some(kept));
        kept += 1;
        if n.start_s < start_s {
            n.evidence["carry_in"] = json!(true);
        }
        if n.end_s > end_s {
            n.evidence["carry_out"] = json!(true);
        }
        n.start_s = n.start_s.max(start_s) - start_s;
        n.end_s = n.end_s.min(end_s) - start_s;
        if let Some(raw) = n
            .evidence
            .get_mut("raw_seconds")
            .and_then(|v| v.as_array_mut())
        {
            for t in raw {
                if let Some(s) = t.as_f64() {
                    *t = json!(s - start_s);
                }
            }
        }
        if let Some(release) = n.evidence["release_s"].as_f64() {
            n.evidence["release_s"] = json!(
                (start_s..end_s)
                    .contains(&release)
                    .then_some(release - start_s)
            );
        }
        true
    });
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(start_s: f64, end_s: f64) -> DetectedNote {
        DetectedNote {
            start_s,
            end_s,
            pitch: 69,
            velocity: 90,
            confidence: 0.8,
            role: "lead".into(),
            instrument: "pitched".into(),
            alternatives: vec![],
            evidence: json!({"release_s":end_s - 0.05}),
        }
    }

    #[test]
    fn overlapping_unisons_and_new_attack() {
        let mut notes = vec![note(12., 31.), note(29.5, 30.25)];
        stitch(
            &mut notes,
            vec![note(0., 3.), note(0.5, 1.25), note(1.25, 2.)],
            29.,
            30.,
        );
        assert_eq!(notes.len(), 3);
        assert_eq!(notes[0].end_s, 32.);
        assert_eq!(notes[0].evidence["release_s"], 31.95);
        assert_eq!(notes[1].end_s, 30.25);
        assert_eq!(notes[2].start_s, 30.25);
    }

    #[test]
    fn crossing_pitch_survives_a_role_change_but_not_a_drum_hit() {
        let mut notes = vec![note(29.5, 31.)];
        let mut held = note(0.5, 3.);
        held.role = "accompaniment".into();
        let mut drum = note(1., 1.08);
        drum.role = "drums".into();
        stitch(&mut notes, vec![held, drum], 29., 30.);
        assert_eq!(notes.len(), 2);
        assert_eq!((notes[0].start_s, notes[0].end_s), (29.5, 32.));
        assert_eq!(notes[1].role, "drums");
    }

    #[test]
    fn crop_preserves_half_open_bounds_and_voice_links() {
        let mut notes = vec![note(0., 1.), note(1., 2.), note(2., 4.), note(3., 4.)];
        pitch::connect_voices(&mut notes);
        notes[1].evidence["raw_seconds"] = json!([1.25, 2.]);
        let notes = crop(notes, 1.5, 3.);
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].start_s, 0.);
        assert_eq!(notes[0].evidence["carry_in"], true);
        assert_eq!(notes[0].evidence["raw_seconds"], json!([-0.25, 0.5]));
        assert!(notes[0].evidence["previous_index"].is_null());
        assert!((notes[0].evidence["release_s"].as_f64().unwrap() - 0.45).abs() < 1e-8);
        assert_eq!(notes[1].end_s, 1.5);
        assert_eq!(notes[1].evidence["carry_out"], true);
        assert!(notes[1].evidence["release_s"].is_null());
        assert_eq!(notes[1].evidence["previous_index"], 0);
    }
}
