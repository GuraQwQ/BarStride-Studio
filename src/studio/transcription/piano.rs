//! 钢琴起音由主窗口拥有，前后各留三秒供模型判断延音与再次触键。
use super::DetectedNote;
use serde_json::json;
use std::collections::BTreeMap;

pub(super) const STEP: u64 = 26;

pub(super) fn stitch(
    notes: &mut Vec<DetectedNote>,
    mut block: Vec<DetectedNote>,
    offset: f64,
    seam: f64,
) {
    let pedal_tail = block
        .iter_mut()
        .find_map(|n| n.evidence.as_object_mut()?.remove("pedal_tail_s")?.as_f64())
        .map(|t| t + offset);
    let mut crossing = [None; 128];
    // 长音和长踏板可能横跨多个主窗，不能按起音距接缝的时长截断。
    for (i, n) in notes.iter_mut().enumerate().rev() {
        if let Some(up) = pedal_tail
            && n.evidence["pedal_start_s"]
                .as_f64()
                .is_some_and(|t| t <= offset + 0.03)
            && n.evidence["pedal_end_s"]
                .as_f64()
                .is_some_and(|t| t >= seam + 2.9 && t < up)
        {
            n.evidence["pedal_end_s"] = json!(up);
        }
        if n.end_s >= seam - 0.04 {
            crossing[n.pitch as usize].get_or_insert(i);
        }
    }
    for mut n in block {
        let carried = n.evidence["carry_in"] == true;
        n.start_s += offset;
        n.end_s += offset;
        if n.start_s >= seam + STEP as f64 || n.end_s <= seam - 0.04 {
            continue;
        }
        for field in ["pedal_start_s", "pedal_end_s"] {
            if let Some(t) = n.evidence[field].as_f64() {
                n.evidence[field] = json!(t + offset);
            }
        }
        if n.start_s < seam + 0.04
            && let Some(i) = crossing[n.pitch as usize]
        {
            let prev = &mut notes[i];
            let same = (prev.start_s.max(offset) - n.start_s).abs() < 0.03;
            if same && (!carried || prev.end_s >= seam + 2.9 && n.end_s > prev.end_s) {
                crossing[n.pitch as usize] = None;
                if prev.end_s >= seam + 2.9 || n.end_s > prev.end_s {
                    prev.end_s = n.end_s.max(prev.start_s + 0.001);
                }
                if let Some(up) = n.evidence["pedal_end_s"].as_f64() {
                    let down = n.evidence["pedal_start_s"].as_f64().unwrap_or(n.start_s);
                    // 持键可跨越换踏。只合并同一次踩踏，保留中间真实的开踏间隙。
                    if prev.evidence["pedal_end_s"]
                        .as_f64()
                        .is_some_and(|end| down > end)
                    {
                        continue;
                    }
                    let up = up.max(prev.evidence["pedal_end_s"].as_f64().unwrap_or(up));
                    prev.evidence["pedal_start_s"] = json!(
                        prev.evidence["pedal_start_s"]
                            .as_f64()
                            .unwrap_or(down)
                            .min(down)
                    );
                    prev.evidence["pedal_end_s"] = json!(up);
                }
                continue;
            }
        }
        // 两窗可能各把起音落到对方负责的一侧，右窗对尚未匹配到的边界起音兜底。
        // 补和弦必须见到阻尼。若左窗先结束，允许右窗在重叠段补齐首次有证据的音。
        let recovered = n.evidence["chord_match"].is_number()
            && n.end_s >= seam + 2.9
            && !notes
                .iter()
                .rev()
                .take_while(|prev| prev.start_s >= offset - 0.08)
                .any(|prev| prev.pitch == n.pitch && (prev.start_s - n.start_s).abs() <= 0.05);
        if !carried && (n.start_s >= seam - 0.03 || recovered) {
            notes.push(n);
        }
    }
}

// 松键会被踏板遮挡。只有相邻音型与节奏一致，且存在成组延长或独立踏板证据时才借用干奏键长。
fn dry_length(notes: &[DetectedNote], i: usize, same: &[usize]) -> Option<f64> {
    let n = &notes[i];
    let pattern = |t: f64| {
        let from = notes.partition_point(|e| e.start_s < t - 1.5);
        let to = notes.partition_point(|e| e.start_s <= t + 1.5);
        &notes[from..to]
    };
    let now = pattern(n.start_s);
    let at = same.partition_point(|&j| j < i);
    let mut best = None;
    for &j in &same[at.saturating_sub(24)..(at + 25).min(same.len())] {
        let other = &notes[j];
        let length = other.end_s - other.start_s;
        if other.evidence["pedal_end_s"].is_number() || length >= n.end_s - n.start_s - 0.045 {
            continue;
        }
        let delta = other.start_s - n.start_s;
        if delta.abs() < 0.8 {
            continue;
        }
        let prior = pattern(other.start_s);
        let (mut support, mut total, mut extended) = (0, 0, 0i32);
        let mut span = 0.0_f64;
        for x in now
            .iter()
            .filter(|x| (x.start_s - n.start_s).abs() > 0.04)
            .take(48)
        {
            let start = x.start_s + delta;
            // 参考乐句可能从录音首帧起奏。落在录音前的音没有可比证据。
            if start < -0.022 {
                continue;
            }
            total += 1;
            let k = prior.partition_point(|e| e.start_s < start - 0.022);
            if let Some(y) = prior[k..]
                .iter()
                .take_while(|e| e.start_s <= start + 0.022)
                .find(|y| y.pitch == x.pitch)
            {
                support += 1;
                let diff = (x.end_s - x.start_s) - (y.end_s - y.start_s);
                if diff >= 0.08 {
                    extended += 1;
                }
                if diff <= -0.08 {
                    extended -= 1;
                }
                span = span.max((x.start_s - n.start_s).abs());
            }
        }
        if support >= 3
            && span >= 0.24
            && ((n.evidence["pedal_end_s"]
                .as_f64()
                .is_some_and(|up| (n.end_s - up).abs() <= 0.12)
                && support * 5 >= total * 3
                && extended > 0)
                || (support * 5 >= total * 4
                    && extended >= 2
                    && (n.end_s - n.start_s > 0.45 || extended >= 4)))
            && best.is_none_or(|(s, _)| support > s)
        {
            best = Some((support, length));
        }
    }
    best.map(|(_, length)| length)
}

// 在密集和弦中，单个邻音的起音常常只是另一声部经过。至少观察两次换音，
// 再用同击键的实测阻尼交叉核对松键位置。稀疏旋律继续使用重复乐句证据。
fn chord_attacks(notes: &[DetectedNote]) -> Vec<f64> {
    let mut attacks = Vec::new();
    let mut i = 0;
    while i < notes.len() {
        let first = i;
        let start = notes[first].start_s;
        while i < notes.len() && notes[i].start_s < start + 0.03 {
            i += 1;
        }
        if i - first >= 3 {
            attacks.push(start);
        }
    }
    attacks
}

// 踏板下的模型止音峰对应声尾。用未踩踏的触键估计断奏时值，避免长尾抬高统计量。
fn detached_length(notes: &[DetectedNote]) -> Option<f64> {
    let mut dry: Vec<_> = notes
        .iter()
        .filter(|n| {
            n.evidence["pedal_end_s"].is_null()
                && n.evidence["early_decay"] != true
                && n.evidence["damped_in_pedal"] != true
                && n.confidence >= 0.7
        })
        .map(|n| n.end_s - n.start_s)
        .collect();
    if dry.len() < 12 {
        return None;
    }
    let index = dry.len() / 2;
    let length = *dry.select_nth_unstable_by(index, f64::total_cmp).1;
    // 持续帧按 10 ms 采样，给起音后立即踩踏的按键多留一至两帧。
    (length < 0.09).then_some((length + 0.015).clamp(0.06, 0.08))
}

fn pedalled_release(notes: &[DetectedNote], i: usize, detached: Option<f64>) -> Option<f64> {
    let n = &notes[i];
    // 弦也会在踏板内自然衰减。已否决的踏板不恢复，仍可单独估计触键时值。
    if n.evidence["damped_in_pedal"] == true {
        return detached.map(|length| n.start_s + length);
    }
    let down = n.evidence["pedal_start_s"].as_f64()?;
    let up = n.evidence["pedal_end_s"].as_f64()?;
    if down >= n.end_s || up <= n.start_s + 0.04 || n.end_s > up + 0.12 {
        return None;
    }
    if let Some(length) = detached
        && down <= n.start_s + 0.08
    {
        return Some((n.start_s + length).min(n.end_s - 0.04).max(down));
    }
    // 延迟踩踏需要手指先保持发音。短奏段借下一拍，连奏段区分旋律和伴奏换指。
    let at = (n.start_s + 0.06).max(down);
    let k = notes.partition_point(|e| e.start_s < at);
    let next = notes.get(k)?;
    if next.start_s > n.end_s + 0.05 {
        return None;
    }
    if detached.is_some() {
        return Some(next.start_s);
    }
    if n.role == "lead" {
        return notes[k..]
            .iter()
            .take_while(|e| e.start_s < n.end_s)
            .find(|e| e.pitch.abs_diff(n.pitch) <= 7)
            .map(|e| e.start_s);
    }
    Some(if down > n.start_s {
        down + ((next.start_s - down) * 0.25).min(0.1)
    } else {
        (n.start_s + next.start_s) / 2.
    })
}

// 踏板独立于起音拼接。两侧只保留各自主窗，接缝仍踩住时续接同一段。
pub(super) fn stitch_pedals(
    pedals: &mut Vec<[f64; 2]>,
    block: Vec<[f64; 2]>,
    offset: f64,
    seam: f64,
) {
    for [down, up] in block {
        let start = (down + offset).max(seam);
        let end = (up + offset).min(seam + STEP as f64);
        if start >= end {
            continue;
        }
        if down + offset < seam
            && let Some(prev) = pedals.last_mut()
            && prev[1] == seam
        {
            prev[1] = end;
        } else {
            pedals.push([start, end]);
        }
    }
}

// 独立松键模型先拼接实际键长，最后才展开踏板声尾，同键重击截断余响。
pub(super) fn key_off(notes: &mut Vec<DetectedNote>, pedals: &[[f64; 2]]) {
    let mut next = [f64::INFINITY; 128];
    for n in notes.iter_mut().rev() {
        let stop = std::mem::replace(&mut next[n.pitch as usize], n.start_s);
        n.end_s = n.end_s.min(stop);
        let i = pedals.partition_point(|&[_, up]| up <= n.end_s);
        if let Some(&[down, up]) = pedals.get(i)
            && down <= n.end_s && n.end_s < up.min(stop)
        {
            n.evidence["pedal_start_s"] = json!(down);
            n.evidence["pedal_end_s"] = json!(up);
            n.evidence["release_s"] = json!(n.end_s);
            n.evidence["release_basis"] = json!("key_off");
            n.end_s = up.min(stop);
        }
    }
    notes.retain(|n| n.end_s > n.start_s);
}

pub(super) fn release(notes: &mut Vec<DetectedNote>) {
    // 相邻窗口或同一采样的两次匹配可能落到同一个采样点，只保留一次触键。
    let mut seen = [f64::NEG_INFINITY; 128];
    notes.retain(|n| {
        let last = &mut seen[n.pitch as usize];
        if n.start_s - *last < 0.001 {
            return false;
        }
        *last = n.start_s;
        true
    });
    let mut by_key = BTreeMap::<u32, Vec<usize>>::new();
    for i in 0..notes.len() {
        let key = by_key.entry(notes[i].pitch).or_default();
        if let Some(&j) = key.last() {
            // 重击关闭上一个键，但不能提前抬起整条通道的踏板。
            notes[j].end_s = notes[j].end_s.min(notes[i].start_s);
        }
        key.push(i);
    }
    // 只有一个短和弦和一次换指时，模型易把共同阻尼判作踏板。
    // 采样校准已独立锁定键尾时，短促的踏板预测需要跨越至少两次换音。
    let mut short = std::collections::BTreeSet::new();
    let weak: Vec<_> = notes
        .iter()
        .map(|n| {
            let (Some(down), Some(up)) = (
                n.evidence["pedal_start_s"].as_f64(),
                n.evidence["pedal_end_s"].as_f64(),
            ) else {
                return false;
            };
            if n.evidence["calibrated"] != true {
                return false;
            }
            if down >= n.end_s || up <= n.start_s {
                return true;
            }
            if up - down >= 0.45 {
                return false;
            }
            let first = notes.partition_point(|e| e.start_s < down - 0.025);
            let mut last = f64::NEG_INFINITY;
            let mut changes = 0;
            for e in notes[first..].iter().take_while(|e| e.start_s < up - 0.035) {
                if e.start_s > last + 0.05 {
                    changes += 1;
                    last = e.start_s;
                }
            }
            if changes < 3 {
                short.insert((down.to_bits(), up.to_bits()));
            }
            false
        })
        .collect();
    for (n, discard) in notes.iter_mut().zip(weak) {
        let shared = n.evidence["pedal_start_s"]
            .as_f64()
            .zip(n.evidence["pedal_end_s"].as_f64())
            .is_some_and(|(d, u)| short.contains(&(d.to_bits(), u.to_bits())));
        if discard || shared {
            n.evidence.as_object_mut().unwrap().remove("pedal_start_s");
            n.evidence.as_object_mut().unwrap().remove("pedal_end_s");
        }
    }
    let chords = chord_attacks(notes);
    let acoustic = !notes.iter().any(|n| n.evidence["calibrated"] == true);
    let repeats: Vec<_> = notes
        .iter()
        .enumerate()
        .map(|(i, n)| {
            if n.end_s - n.start_s < 0.1 {
                return None;
            }
            dry_length(notes, i, &by_key[&n.pitch]).map(|length| n.start_s + length)
        })
        .collect();
    let mut detached = None;
    for (i, repeated) in repeats.into_iter().enumerate() {
        // 分段估计，避免一段断奏缩短整曲的慢板。重叠取样，保留换段两侧的干奏证据。
        if acoustic && i % 64 == 0 {
            detached = detached_length(&notes[i.saturating_sub(256)..(i + 320).min(notes.len())]);
        }
        let n = &notes[i];
        if let Some(length) = detached
            && n.evidence["early_decay"] == true
            && n.evidence["pedal_end_s"].is_null()
            && repeated.is_none()
        {
            notes[i].end_s = n.end_s.min(n.start_s + length);
            continue;
        }
        let mut peer = None;
        let at = chords.partition_point(|&s| s < n.start_s - 1.5);
        if repeated.is_none()
            && n.evidence["calibrated"] == true
            && chords.get(at + 2).is_some_and(|&s| s <= n.start_s + 1.5)
        {
            let first = notes.partition_point(|e| e.start_s <= n.start_s + 0.06);
            let Some(change) = notes.get(first) else {
                continue;
            };
            let second = notes.partition_point(|e| e.start_s <= change.start_s + 0.05);
            let Some(t) = notes
                .get(second)
                .map(|e| e.start_s)
                .filter(|&t| t < n.end_s - 0.04)
            else {
                continue;
            };
            let left = notes.partition_point(|e| e.start_s < n.start_s - 0.03);
            // 同击的短音也可能是独立声部。没有覆盖此键的踏板证据时，保留实测时值。
            if n.evidence["pedal_start_s"]
                .as_f64()
                .is_some_and(|down| down <= t)
                && n.evidence["pedal_end_s"]
                    .as_f64()
                    .is_some_and(|up| up > t && (up - n.end_s).abs() < 0.08)
                && notes[left..]
                    .iter()
                    .take_while(|e| e.start_s < n.start_s + 0.03)
                    .any(|e| {
                        e.pitch != n.pitch
                            && e.evidence["calibrated"] == true
                            && e.end_s < n.end_s - 0.04
                            && (e.end_s - t).abs() < 0.05
                    })
            {
                peer = Some(t);
            }
        }
        let (release, basis) = if let Some(t) = peer {
            (t, "chord")
        } else if let Some(t) = repeated {
            (t, "repeat")
        } else if acoustic && let Some(t) = pedalled_release(notes, i, detached) {
            (t, "articulation")
        } else {
            let Some(up) = n.evidence["pedal_end_s"].as_f64() else {
                continue;
            };
            if (n.end_s - up).abs() > 0.12 {
                continue;
            }
            let Some(next) = notes[i + 1..]
                .iter()
                .take_while(|e| e.start_s < n.end_s - 0.04)
                .find(|e| e.start_s > n.start_s + 0.06 && e.pitch.abs_diff(n.pitch) <= 7)
            else {
                continue;
            };
            if next.start_s < n.evidence["pedal_start_s"].as_f64().unwrap_or(up) {
                continue;
            }
            (next.start_s, "phrase")
        };
        let n = &mut notes[i];
        if release >= n.start_s + 0.04 && release <= n.end_s - 0.04 {
            n.evidence["release_s"] = json!(release);
            n.evidence["release_basis"] = json!(basis);
            if basis == "repeat" {
                // 仅在推测的松键前开始延音；已有的较早踩踏或较晚抬踏证据优先。
                let down = n.evidence["pedal_start_s"]
                    .as_f64()
                    .unwrap_or(release)
                    .min(release - 0.01);
                let up = n.evidence["pedal_end_s"]
                    .as_f64()
                    .unwrap_or(n.end_s)
                    .max(n.end_s);
                n.evidence["pedal_start_s"] = json!(down);
                n.evidence["pedal_end_s"] = json!(up);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn key(pitch: u32, start_s: f64, end_s: f64) -> DetectedNote {
        DetectedNote {
            pitch,
            start_s,
            end_s,
            velocity: 90,
            confidence: 0.9,
            role: "lead".into(),
            instrument: "piano".into(),
            alternatives: vec![],
            evidence: json!({}),
        }
    }
    #[test]
    fn key_off_uses_the_pedal_at_release_even_without_an_attack_in_the_next_block() {
        let mut pedals = vec![];
        stitch_pedals(&mut pedals, vec![[24., 29.]], 0., 0.);
        stitch_pedals(&mut pedals, vec![[1., 9.], [9.1, 12.]], 23., 26.);
        assert_eq!(pedals, [[24., 32.], [32.1, 35.]]);
        let mut notes = vec![key(48, 24.2, 24.5), key(60, 24.3, 29.), key(66, 25., 29.)];
        stitch(&mut notes, vec![key(60, 1.3, 9.05), key(66, 2., 10.)], 23., 26.);
        key_off(&mut notes, &pedals);
        assert_eq!(notes[0].end_s, 32.);
        assert_eq!(notes[1].release(), None);
        assert_eq!(notes[2].release(), Some(33.));
        assert_eq!(notes[2].end_s, 35.);
    }

    #[test]
    fn independent_key_off_preserves_short_keys_and_clips_only_the_tail() {
        let mut notes = vec![key(57, 1., 1.025), key(59, 1.01, 1.12), key(57, 1.4, 1.5), key(57, 1.4, 2.)];
        key_off(&mut notes, &[[0.9, 1.6]]);
        assert_eq!(notes.len(), 3);
        assert_eq!(notes[0].release(), Some(1.025));
        assert_eq!(notes[0].end_s, 1.4);
        assert_eq!(notes[1].end_s, 1.6);
        assert_eq!(notes[1].release(), Some(1.12));
        assert_eq!(notes[2].end_s, 2.);
    }

    #[test]
    fn held_frames_extend_clipped_keys_without_creating_attacks() {
        let mut tail = key(42, 0., 7.);
        tail.evidence = json!({"carry_in":true,"pedal_tail_s":7.});
        let mut notes = vec![];
        stitch(&mut notes, vec![tail.clone()], 0., 0.);
        stitch(&mut notes, vec![tail.clone()], 23., 26.);
        assert!(notes.is_empty());

        let mut first = key(42, 22., 29.);
        first.evidence = json!({"pedal_start_s":22.,"pedal_end_s":29.});
        notes.push(first);
        stitch(&mut notes, vec![tail.clone()], 23., 26.);
        assert_eq!(notes.len(), 1);
        assert_eq!((notes[0].start_s, notes[0].end_s), (22., 30.));
        assert_eq!(notes[0].evidence["pedal_end_s"], 30.);

        notes[0].end_s = 55.;
        notes[0].evidence["pedal_end_s"] = json!(55.);
        stitch(&mut notes, vec![key(42, 7., 7.5), tail], 49., 52.);
        release(&mut notes);
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].end_s, notes[1].start_s);
        assert_eq!(notes[0].evidence["pedal_end_s"], 56.);
    }
    #[test]
    fn release_beyond_left_window_recovers_an_octave_once() {
        let mut right = key(72, 2.80, 6.20);
        right.evidence = json!({"chord_match":0.4,"calibrated":true});
        let mut notes = vec![key(60, 25.8, 26.4)];
        stitch(&mut notes, vec![right.clone(), right], 23., 26.);
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[1].start_s, 25.8);
    }

    #[test]
    fn held_key_does_not_join_separate_pedal_intervals() {
        let mut left = key(42, 22., 29.);
        left.evidence = json!({"pedal_start_s":22., "pedal_end_s":29.});
        let mut right = key(42, 0., 8.);
        right.evidence =
            json!({"carry_in":true,"pedal_tail_s":6.02,"pedal_start_s":7., "pedal_end_s":8.});
        let mut notes = vec![left];
        stitch(&mut notes, vec![right], 23., 26.);
        assert_eq!(notes[0].end_s, 31.);
        assert!((notes[0].evidence["pedal_end_s"].as_f64().unwrap() - 29.02).abs() < 1e-5);
    }
    #[test]
    fn pedal_tail_does_not_require_a_second_down_or_create_one() {
        for held in [true, false] {
            let mut first = key(48, 25.5, 29.);
            if held {
                first.evidence = json!({"pedal_start_s":22.,"pedal_end_s":29.});
            }
            let mut notes = vec![first];
            let mut right = key(48, 2.5, 7.);
            right.evidence = json!({"pedal_tail_s":7.});
            stitch(&mut notes, vec![right], 23., 26.);
            assert_eq!(notes[0].end_s, 30.);
            assert_eq!(
                notes[0].evidence["pedal_end_s"].as_f64(),
                held.then_some(30.)
            );
        }
    }
    #[test]
    fn pedal_survives_a_seam_and_a_restrike() {
        let mut first = key(60, 25.75, 29.);
        first.evidence = json!({"pedal_start_s":25.7,"pedal_end_s":29.});
        let mut continuation = key(60, 2.75, 6.2);
        continuation.evidence = json!({"pedal_start_s":2.7,"pedal_end_s":6.2});
        let mut notes = vec![first];
        stitch(
            &mut notes,
            vec![continuation, key(60, 3.08, 3.24)],
            23.,
            26.,
        );
        release(&mut notes);
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].end_s, notes[1].start_s);
        assert!((notes[0].evidence["pedal_end_s"].as_f64().unwrap() - 29.2).abs() < 1e-5);
    }
    #[test]
    fn onset_rounding_across_a_seam_neither_drops_nor_duplicates() {
        for (a, b) in [
            (26.005, 2.995),
            (25.995, 3.005),
            (25.995, 2.995),
            (26.005, 3.005),
        ] {
            let mut notes = vec![];
            stitch(&mut notes, vec![key(62, a, 26.2)], 0., 0.);
            stitch(
                &mut notes,
                vec![key(62, b, 3.2), key(62, 3.08, 3.32)],
                23.,
                26.,
            );
            release(&mut notes);
            assert_eq!(notes.len(), 2);
            assert!((notes[0].start_s - 26.).abs() < 0.01);
            assert_eq!(notes[0].end_s, notes[1].start_s);
        }
    }
    #[test]
    fn detached_keys_keep_tails_and_respect_delayed_pedal() {
        let mut notes: Vec<_> = (0..16)
            .map(|i| {
                let at = i as f64 * 0.15;
                key(48 + i, at, at + 0.05)
            })
            .collect();
        let mut chord = key(72, 2.5, 3.);
        chord.evidence = json!({"pedal_start_s":2.5, "pedal_end_s":3.});
        let mut delayed = key(67, 3.5, 4.);
        delayed.evidence = json!({"pedal_start_s":3.65, "pedal_end_s":4.});
        let mut dry = key(71, 4.5, 4.68);
        dry.evidence = json!({"early_decay":true});
        notes.extend([chord, delayed, key(48, 3.8, 3.86), dry]);
        let mut calibrated = notes.clone();
        for n in &mut calibrated {
            n.evidence["calibrated"] = json!(true);
        }
        release(&mut calibrated);
        assert!(calibrated[16].release().is_none());
        assert_eq!(calibrated[19].end_s, 4.68);
        release(&mut notes);
        assert!((notes[16].release().unwrap() - 2.565).abs() < 1e-6);
        assert_eq!(notes[16].sounding_end(), 3.);
        assert_eq!(notes[17].release(), Some(3.8));
        assert_eq!(notes[17].sounding_end(), 4.);
        assert!((notes[19].end_s - 4.565).abs() < 1e-6);
        assert!(notes[19].release().is_none());
    }

    #[test]
    fn sustained_melody_ignores_a_distant_bass_change() {
        let mut top = key(76, 0., 1.);
        top.evidence = json!({"pedal_start_s":0., "pedal_end_s":1.});
        let mut bass = key(48, 0., 1.);
        bass.role = "bass".into();
        bass.evidence = top.evidence.clone();
        let mut notes = vec![bass, top, key(50, 0.4, 0.65), key(74, 0.8, 1.)];
        release(&mut notes);
        assert_eq!(notes[0].release(), Some(0.2));
        assert_eq!(notes[1].release(), Some(0.8));
        assert_eq!(notes[1].sounding_end(), 1.);
    }

    #[test]
    fn shared_short_chord_release_is_not_a_pedal_change() {
        let mut notes = vec![key(48, 0., 0.4), key(55, 0., 0.4), key(57, 0.2, 0.4)];
        for n in &mut notes {
            n.evidence = json!({"calibrated":true, "pedal_start_s":0.1, "pedal_end_s":0.4});
        }
        notes.last_mut().unwrap().evidence["calibrated"] = json!(false);
        release(&mut notes);
        assert!(
            notes
                .iter()
                .all(|n| n.release().is_none() && n.evidence["pedal_end_s"].is_null())
        );
    }
    #[test]
    fn passing_note_does_not_end_a_held_chord_early() {
        let mut notes = Vec::new();
        for i in 0..3 {
            let t = i as f64 * 0.3;
            for p in [48, 55, 64] {
                let mut n = key(p + i, t, t + if p == 48 { 0.6 } else { 0.3 });
                n.evidence = json!({"calibrated":true});
                notes.push(n);
            }
            notes.push(key(72, t + 0.15, t + 0.3));
        }
        let mut dry = notes.clone();
        release(&mut dry);
        assert!(
            dry.iter()
                .all(|n| n.release().is_none() && n.evidence["pedal_end_s"].is_null())
        );
        notes[0].evidence["pedal_start_s"] = json!(0.);
        notes[0].evidence["pedal_end_s"] = json!(0.6);
        release(&mut notes);
        assert_eq!(notes[0].release(), Some(0.3));
        assert!(notes[1].release().is_none());
    }

    #[test]
    fn repeated_phrase_can_separate_key_and_sound() {
        let mut notes = vec![
            key(60, 0., 0.15),
            key(62, 0.25, 0.4),
            key(64, 0.5, 0.7),
            key(65, 0.75, 0.9),
        ];
        notes.extend(notes.clone().into_iter().map(|mut n| {
            n.start_s += 4.;
            n.end_s = 5.;
            n.evidence = json!({"pedal_start_s":4.,"pedal_end_s":5.});
            n
        }));
        release(&mut notes);
        assert_eq!(notes[4].release(), Some(4.15));
        assert_eq!(notes[4].sounding_end(), 5.);
        assert!(notes[..4].iter().all(|n| n.release().is_none()));
    }

    #[test]
    fn lead_in_before_a_repeat_does_not_disqualify_the_opening_phrase() {
        let mut notes = vec![
            key(60, 0., 0.15),
            key(62, 0.25, 0.4),
            key(64, 0.5, 0.7),
            key(65, 0.75, 0.9),
            key(53, 3.25, 3.4),
            key(57, 3.5, 3.7),
            key(59, 3.75, 3.9),
            key(60, 4., 5.),
            key(62, 4.25, 5.),
            key(64, 4.5, 5.),
            key(65, 4.75, 5.),
        ];
        release(&mut notes);
        assert_eq!(notes[7].release(), Some(4.15));
        assert_eq!(notes[7].sounding_end(), 5.);
        assert!(notes[..7].iter().all(|n| n.release().is_none()));
    }
}
