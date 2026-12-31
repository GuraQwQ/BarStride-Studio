//! CC64 作用于整个通道。先按实测松键与抬踏区间分配独立琴轨，再生成各轨控制曲线。
use super::*;
use std::sync::Arc;

#[derive(Clone, Copy)]
pub(super) struct Hold {
    pub key: usize,
    pub event: usize,
    pub down: u32,
    pub up: u32,
}

impl Evidence {
    // 在原始帧、工程 tick 和实际候选键长之间只做一次匹配。后续手改不恢复旧踏板。
    pub(super) fn holds(&self, song: &Song, group: &CandidateGroup, notes: &[Note]) -> Vec<Hold> {
        let Some(style) = self.performance.as_ref().filter(|p| p.pedal) else {
            return vec![];
        };
        let Some(clip) = group.humming.as_ref().and_then(|h| h.audio_source.as_ref()) else {
            return vec![];
        };
        let timing = song.timing();
        let origin = (clip.clock_start(&timing) as f64 / timing.frame_units() as f64
            + self.start_frame.saturating_sub(clip.offset) as f64)
            / self.sample_rate as f64;
        let tick = |s: f64| {
            timing
                .tick_at_seconds(origin + s)
                .saturating_sub(group.clip_start)
        };
        let limit = group.range().len() as u32;
        let mut holds = Vec::new();
        for (event, e) in self.notes.iter().enumerate() {
            let (Some(down), Some(up)) = (
                e.evidence["pedal_start_s"].as_f64(),
                e.evidence["pedal_end_s"].as_f64(),
            ) else {
                continue;
            };
            let at = tick(e.start_s);
            let length = tick(e.release().unwrap_or(e.end_s))
                .min(limit)
                .saturating_sub(at);
            if length == 0 {
                continue;
            }
            let first = notes.partition_point(|n| n.start < at);
            let next = if style.gate_percent.unwrap_or(100) > 100 {
                notes[first..]
                    .iter()
                    .find(|n| n.start > at && n.pitch == e.pitch)
                    .map_or(limit, |n| n.start)
            } else {
                limit
            };
            let expected = e.evidence["projected_key_ticks"]
                .as_u64()
                .and_then(|t| u32::try_from(t).ok())
                .unwrap_or_else(|| style.key_length(length, next.saturating_sub(at)));
            let Some(relative) = notes[first..]
                .iter()
                .take_while(|n| n.start == at)
                .position(|n| n.pitch == e.pitch && n.length == expected)
            else {
                continue;
            };
            // 该键已在全局抬踏前独立阻尼。没有松键证据时不能用别的声部延长它。
            if e.release().is_none() && e.end_s + 0.04 < up {
                continue;
            }
            let down = tick(down);
            // MIDI 同刻先发送 NoteOff，踩踏须早于应延长的键尾。
            let down = if down == at + expected {
                down.saturating_sub(1)
            } else {
                down
            };
            let up = tick(if e.release().is_some() {
                e.evidence["ring_until_s"]
                    .as_f64()
                    .unwrap_or_else(|| e.sounding_end())
            } else {
                up
            })
            .min(limit - 1);
            if down < up {
                holds.push(Hold {
                    key: first + relative,
                    event,
                    down,
                    up,
                });
            }
        }
        // 若源踏板一直踩着，键尾只因同键重击被截断，就沿用后一次的抬踏点。
        // 仅在新触键也受同一踏板控制时连接。缺少后音、换踏或手动移走后保持分离。
        let mut per_key = vec![None; notes.len()];
        for (i, h) in holds.iter().enumerate() {
            per_key[h.key] = Some(i);
        }
        let mut next = [None::<usize>; 128];
        for (i, n) in notes.iter().enumerate().rev() {
            let successor = next[n.pitch as usize].replace(i);
            if let (Some(j), Some(k)) = (per_key[i], successor.and_then(|s| per_key[s])) {
                let h = holds[j];
                let other = holds[k];
                let event = &self.notes[h.event];
                if event.release().is_some()
                    && h.up == notes[other.key].start
                    && other.down < h.up
                    && other.up > h.up
                    && event.evidence["pedal_end_s"]
                        .as_f64()
                        .is_some_and(|up| tick(up) > h.up)
                {
                    holds[j].up = other.up;
                }
            }
        }
        holds
    }
}

// 手改时值后继续沿用当前琴轨，自动踏板只可覆盖仍有延音证据的键尾。
pub(super) fn windows(notes: &[Note], holds: &[Hold]) -> Vec<(u32, u32)> {
    let mut held = vec![false; notes.len()];
    for h in holds {
        let off = notes[h.key].start + notes[h.key].length;
        held[h.key] = (h.down..h.up).contains(&off);
    }
    let mut dry: Vec<_> = notes
        .iter()
        .zip(held)
        .filter_map(|(n, wet)| (!wet).then_some(n.start + n.length))
        .collect();
    dry.sort_unstable();
    holds
        .iter()
        .filter_map(|h| {
            let off = notes[h.key].start + notes[h.key].length;
            let pivot = off.clamp(h.down, h.up - 1);
            let index = dry.partition_point(|&t| t <= pivot);
            let down = if index > 0 {
                h.down.max(dry[index - 1] + 1)
            } else {
                h.down
            };
            let up = dry.get(index).copied().unwrap_or(h.up).min(h.up);
            (down < up && (off != pivot || down < off)).then_some((down, up))
        })
        .collect()
}

struct Lane {
    down: u32,
    earliest: u32,
    latest: u32,
    busy_until: u32,
}

// 对一整簇抬踏限制误差，防止相邻键逐个合并后首尾相差多拍。
// 两次踏板之间必须留下抬踏时间，gate 拉长的键也不能落入下一个踏板。
fn assign(notes: &[Note], holds: &mut [Hold], seconds: impl Fn(u32) -> f64) -> Vec<usize> {
    holds.sort_by_key(|h| (h.down, h.up, h.key));
    let mut lanes = Vec::<Lane>::new();
    let mut owner = vec![0; notes.len()];
    for h in holds.iter() {
        let off = notes[h.key].start + notes[h.key].length;
        let index = if let Some(i) = lanes.iter().position(|lane| {
            // 同一踩踏的阻尼检测可相差两个分析帧。踩踏也错开时，只允许一个帧的时间误差。
            let tolerance = if seconds(h.down) - seconds(lane.down) <= 0.020 {
                0.040
            } else {
                0.020
            };
            h.down < lane.earliest
                && seconds(lane.latest.max(h.up)) - seconds(lane.earliest.min(h.up)) <= tolerance
        }) {
            let lane = &mut lanes[i];
            lane.earliest = lane.earliest.min(h.up);
            lane.latest = lane.latest.max(h.up);
            lane.busy_until = lane.busy_until.max(h.up).max(off);
            i
        } else {
            let next = Lane {
                down: h.down,
                earliest: h.up,
                latest: h.up,
                busy_until: h.up.max(off),
            };
            if let Some(i) = lanes
                .iter()
                .position(|lane| lane.busy_until < h.down.min(off))
            {
                lanes[i] = next;
                i
            } else {
                lanes.push(next);
                lanes.len() - 1
            }
        };
        owner[h.key] = index + 1;
    }
    if lanes.len() == 1 {
        // 没有串音影响时保留一条可编辑钢琴轨。
        let mut releases: Vec<_> = notes
            .iter()
            .zip(&owner)
            .filter_map(|(n, lane)| (*lane == 0).then_some(n.start + n.length))
            .collect();
        releases.sort_unstable();
        if !holds.iter().any(|h| {
            releases
                .get(releases.partition_point(|&t| t < h.down))
                .is_some_and(|&t| t < h.up)
        }) {
            owner.fill(1);
        }
    }
    owner
}

pub(super) fn split(song: &Song, mut group: CandidateGroup) -> Result<Vec<CandidateGroup>> {
    let Some(e) = group
        .humming
        .as_ref()
        .filter(|h| h.track.is_none())
        .and_then(|h| h.transcription.as_ref())
        .filter(|e| e.algorithm == PIANO_LONG && e.performance.as_ref().is_some_and(|s| s.pedal))
    else {
        return Ok(vec![group]);
    };
    let notes: Vec<_> = group.edits.iter().map(|edit| edit.after).collect();
    let mut holds = e.holds(song, &group, &notes);
    if holds.is_empty() {
        return Ok(vec![group]);
    }
    let timing = song.timing();
    let owner = assign(&notes, &mut holds, |tick| {
        timing.seconds(group.clip_start + tick)
    });
    let mut edits = BTreeMap::<usize, Vec<_>>::new();
    for (edit, &lane) in std::mem::take(&mut group.edits).into_iter().zip(&owner) {
        edits.entry(lane).or_default().push(edit);
    }
    if edits.len() == 1 {
        group.edits = edits.into_values().next().unwrap();
        return Ok(vec![group]);
    }
    ensure(
        edits.len() <= super::super::tool_contract::MAX_GROUPS,
        "独立踏板声部过多，请缩小转录选区",
    )?;
    let default = *edits.keys().next().unwrap();
    // 先在完整键序列上确定 gate 与同键重击截断，分轨后下一键可能已在另一轨。
    let mut by_event = vec![None; e.notes.len()];
    for h in holds {
        by_event[h.event] = Some(h.key);
    }
    let mut evidence = BTreeMap::<usize, Vec<_>>::new();
    for (note, key) in e.notes.iter().zip(by_event) {
        let mut note = note.clone();
        let lane = if let Some(i) = key {
            note.evidence["projected_key_ticks"] = json!(notes[i].length);
            owner[i]
        } else {
            default
        };
        evidence.entry(lane).or_default().push(note);
    }
    let mut groups = Vec::new();
    let mut base = group
        .humming
        .as_mut()
        .unwrap()
        .transcription
        .take()
        .unwrap();
    Arc::make_mut(&mut base).notes.clear();
    for (lane, part) in edits {
        let mut item = group.clone();
        item.edits = part;
        item.title = if lane == 0 {
            format!("{} · 独立止音", group.title)
        } else {
            format!("{} · 踏板 {}", group.title, lane)
        };
        let mut data = (*base).clone();
        data.notes = evidence.remove(&lane).unwrap_or_default();
        item.humming.as_mut().unwrap().transcription = Some(Arc::new(data));
        groups.push(item);
    }
    Ok(groups)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn key(pitch: u32, off: u32) -> Note {
        Note {
            id: pitch,
            pitch,
            velocity: 80,
            start: 0,
            length: off,
        }
    }
    fn hold(key: usize, down: u32, up: u32) -> Hold {
        Hold {
            key,
            event: key,
            down,
            up,
        }
    }
    #[test]
    fn independent_releases_and_repedaling() {
        let keys = [key(60, 120), key(72, 155), key(44, 210), key(50, 411)];
        let mut holds = [hold(1, 60, 300), hold(2, 100, 360), hold(3, 300, 500)];
        let lanes = assign(&keys, &mut holds, |t| t as f64 / 1920.);
        assert_eq!(lanes[0], 0);
        assert_ne!(lanes[1], lanes[2]);
        assert_ne!(lanes[1], lanes[3]);
        assert_ne!(lanes[2], lanes[3]);
    }
    #[test]
    fn gate_and_manual_edits_protect_independent_key_ends() {
        let keys = [key(48, 1175), key(67, 1600)];
        let mut holds = [hold(0, 100, 1000), hold(1, 1100, 2000)];
        let owner = assign(&keys, &mut holds, |t| t as f64 / 1000.);
        assert_ne!(owner[0], owner[1]);
        assert_eq!(windows(&keys, &holds), [(100, 1000), (1176, 2000)]);
        assert_eq!(
            windows(&[key(48, 1350), key(67, 1200)], &holds[1..]),
            [(1100, 1350)]
        );
    }
    #[test]
    fn merging_nearby_pedal_ends_cannot_accumulate_drift() {
        let keys = [key(55, 100), key(71, 110), key(67, 125)];
        let mut holds = [hold(0, 70, 300), hold(1, 70, 330), hold(2, 70, 360)];
        let owner = assign(&keys, &mut holds, |t| t as f64 / 1000.);
        assert_eq!(owner[0], owner[1]);
        assert_ne!(owner[0], owner[2]);
    }
    #[test]
    fn restrike_keeps_the_original_gate_after_splitting_and_reopening() -> Result<()> {
        let song = Song::empty();
        let mut successor = key(60, 960);
        successor.start = 1920;
        let mut group =
            CandidateGroup::humming(&song, None, 0, 3840, vec![key(60, 1824), successor]);
        let target = group.humming.as_mut().unwrap();
        target.audio_source = Some(AudioClip {
            sample_rate: 48000,
            frames: 96000,
            source_frames: 96000,
            ..Default::default()
        });
        let performance = reconstruct::Performance {
            pedal: true,
            gate_percent: Some(125),
            ..Default::default()
        };
        let hit = |start, release, end| DetectedNote {
            start_s: start,
            end_s: end,
            pitch: 60,
            velocity: 80,
            confidence: 0.95,
            role: "accompaniment".into(),
            instrument: "piano".into(),
            alternatives: vec![],
            evidence: json!({"release_s":release, "pedal_start_s":start, "pedal_end_s":end}),
        };
        target.transcription = Some(Arc::new(Evidence {
            bpm_tenths: 1200,
            source_id: "test".into(),
            algorithm: PIANO_LONG.into(),
            start_frame: 0,
            end_frame: 96000,
            sample_rate: 48000,
            role: None,
            region_frames: Some([0, 96000]),
            voice_id: None,
            new_track_sound: None,
            performance: Some(performance.clone()),
            notes: vec![hit(0., 0.95, 1.), hit(1., 1.5, 1.75)],
        }));
        performance.apply(&mut group)?;
        let groups = split(&song, group)?;
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].edits[0].after.length, 1920);
        let reopened: Vec<CandidateGroup> = serde_json::from_slice(&serde_json::to_vec(&groups)?)?;
        for mut g in reopened {
            let e = g
                .humming
                .as_ref()
                .unwrap()
                .transcription
                .as_ref()
                .unwrap()
                .clone();
            assert_eq!(e.controls(&song, &g).len(), 2);
            g.edits[0].after.length -= 1;
            assert!(e.controls(&song, &g).is_empty());
        }
        Ok(())
    }

    #[test]
    fn pedal_precedes_a_same_tick_key_release() {
        let song = Song::empty();
        let mut group = CandidateGroup::humming(&song, None, 0, 3840, vec![key(60, 960)]);
        group.humming.as_mut().unwrap().audio_source = Some(AudioClip {
            sample_rate: 48000,
            frames: 96000,
            source_frames: 96000,
            ..Default::default()
        });
        let e = Evidence {
            bpm_tenths: 1200,
            source_id: "test".into(),
            algorithm: PIANO_LONG.into(),
            start_frame: 0,
            end_frame: 96000,
            sample_rate: 48000,
            role: None,
            region_frames: None,
            voice_id: None,
            new_track_sound: None,
            performance: Some(reconstruct::Performance {
                pedal: true,
                ..Default::default()
            }),
            notes: vec![DetectedNote {
                pitch: 60,
                velocity: 80,
                start_s: 0.,
                end_s: 1.,
                confidence: 0.9,
                role: "lead".into(),
                instrument: "piano".into(),
                alternatives: vec![],
                evidence: json!({"pedal_start_s":0.5,"pedal_end_s":1.0,"release_s":0.5}),
            }],
        };
        let cc = e.controls(&song, &group);
        assert_eq!(
            cc.iter().map(|v| (v.tick, v.value)).collect::<Vec<_>>(),
            [(959, 127), (1920, 0)]
        );
    }

    #[test]
    fn compatible_voices_share_a_track() {
        let keys = [key(60, 30), key(72, 155), key(44, 210), key(50, 411)];
        assert_eq!(
            assign(
                &keys,
                &mut [hold(1, 60, 300), hold(2, 100, 301), hold(3, 350, 500)],
                |t| t as f64 / 1920.
            ),
            [1; 4]
        );
    }
}
