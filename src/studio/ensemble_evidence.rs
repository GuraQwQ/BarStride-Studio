use super::{Answer, Job, Song, TeamPlan, Value, json};
use crate::{project::TICKS_PER_BEAT, studio::instrument};
use std::{cmp::Reverse, collections::BTreeMap, ops::Range};

struct Voice {
    track: u32,
    role: Job,
    scope: Vec<Range<u32>>,
    held: Vec<Range<u32>>,
    attacks: BTreeMap<u32, i32>,
    kicks: Vec<u32>,
}

// 相邻分工之间可有连续休止，未分配的小节不能计作休止。
fn union(spans: &mut Vec<Range<u32>>) {
    spans.sort_unstable_by_key(|s| s.start);
    spans.dedup_by(|next, prev| {
        if next.start > prev.end {
            return false;
        }
        prev.end = prev.end.max(next.end);
        true
    });
}

fn covering(spans: &[Range<u32>], tick: u32) -> Option<&Range<u32>> {
    spans
        .get(spans.partition_point(|s| s.end <= tick))
        .filter(|s| s.contains(&tick))
}

impl Voice {
    fn rests(&self) -> Vec<Range<u32>> {
        let mut gaps = Vec::new();
        let mut notes = self.held.iter().peekable();
        for span in &self.scope {
            let mut cursor = span.start;
            while let Some(note) = notes.next_if(|n| n.start < span.end) {
                if cursor < note.start {
                    gaps.push(cursor..note.start);
                }
                cursor = note.end;
            }
            if cursor < span.end {
                gaps.push(cursor..span.end);
            }
        }
        gaps
    }

    // 三起音只提示可能的回归，和弦取最高音，不从力度和时值推断动机意图。
    fn motif(&self, position: impl Fn(u32) -> [u32; 2]) -> Option<Value> {
        if self.role == Job::Drums {
            return None;
        }
        let mut first = BTreeMap::new();
        let mut counts = [0; 3];
        let mut examples = [None; 3];
        let line: Vec<_> = self.attacks.iter().map(|(&t, &p)| (t, p)).collect();
        for w in line.windows(3) {
            let [(a, x), (b, y), (c, z)] = [w[0], w[1], w[2]];
            if (x == y && y == z) || !covering(&self.scope, a).is_some_and(|s| s.contains(&c)) {
                continue;
            }
            let intervals = [y - x, z - y];
            let key = (b - a, c - b, intervals.map(i32::signum));
            let (start, end, pitch, shape) = *first.entry(key).or_insert((a, c, x, intervals));
            if a <= end || position(a)[0] == position(start)[0] {
                continue;
            }
            let kind = if intervals != shape {
                2
            } else {
                usize::from(pitch != x)
            };
            counts[kind] += 1;
            examples[kind].get_or_insert([position(start), position(a)]);
        }
        (counts != [0; 3]).then(|| json!([self.track, self.role, counts, examples]))
    }
}

pub(super) fn summarize(song: &Song, plan: &TeamPlan, results: &[Option<Answer>]) -> Value {
    let time = song.timing();
    let ticks: Vec<_> = (plan.first_bar..=plan.last_bar + 1)
        .map(|b| time.before_bar(b))
        .collect();
    let position = |tick| {
        let i = ticks.partition_point(|&t| t <= tick) - 1;
        [plan.first_bar + i as u32, tick - ticks[i]]
    };
    let parts = plan
        .parts
        .iter()
        .zip(results)
        .filter_map(|(p, a)| Some((song.clip(p.clip)?.0, p, a.as_ref()?)));
    let changed: BTreeMap<_, _> = parts
        .clone()
        .filter_map(|(t, _, a)| Some((t.id, a.instrument.as_deref()?)))
        .collect();
    let mut voices = BTreeMap::new();
    for (track, part, answer) in parts {
        let Some(notes) = &answer.notes else { continue };
        let voice = voices
            .entry((part.role as u8, track.id))
            .or_insert_with(|| Voice {
                track: track.id,
                role: part.role,
                scope: vec![],
                held: vec![],
                attacks: BTreeMap::new(),
                kicks: vec![],
            });
        let (first, last) = plan.span(part);
        let origin = ticks[(first - plan.first_bar) as usize];
        voice
            .scope
            .push(origin..ticks[(last + 1 - plan.first_bar) as usize]);
        let profile = match changed.get(&track.id) {
            Some(id) => instrument::PROFILES.iter().find(|p| p.id == *id),
            None => instrument::track_profile(track),
        };
        let map = profile.and_then(|p| p.drum_map);
        for &[offset, length, pitch, _] in notes {
            let start = origin + offset;
            voice.held.push(start..start + length);
            voice
                .attacks
                .entry(start)
                .and_modify(|p| *p = (*p).max(pitch as i32))
                .or_insert(pitch as i32);
            if part.role == Job::Drums && map.is_some_and(|m| m.contains(&(pitch as u8, "底鼓")))
            {
                voice.kicks.push(start);
            }
        }
    }
    if voices.is_empty() {
        return Value::Null;
    }
    let mut lines = vec![];
    let mut motifs = vec![];
    for v in voices.values_mut() {
        union(&mut v.scope);
        union(&mut v.held);
        v.kicks.sort_unstable();
        v.kicks.dedup();
        let mut counts = BTreeMap::new();
        let mut off = 0;
        for &t in v.attacks.keys() {
            let [bar, offset] = position(t);
            *counts.entry(bar).or_insert(0) += 1;
            off += usize::from(offset % TICKS_PER_BEAT != 0);
        }
        let dense = counts.into_iter().max_by_key(|&(bar, n)| (n, Reverse(bar)));
        let mut gaps = v.rests();
        let crossed = gaps
            .iter()
            .filter(|g| position(g.start)[0] != position(g.end - 1)[0])
            .count();
        let rest: u32 = gaps.iter().map(|g| g.end - g.start).sum();
        let total: u32 = v.scope.iter().map(|s| s.end - s.start).sum();
        gaps.sort_by_key(|g| Reverse(g.end - g.start));
        let long: Vec<_> = gaps
            .iter()
            .take(2)
            .map(|g| {
                let [bar, offset] = position(g.start);
                [bar, offset, g.end - g.start]
            })
            .collect();
        lines.push(json!([
            v.track,
            v.role,
            v.attacks.len(),
            off,
            rest,
            total,
            crossed,
            long,
            dense
        ]));
        if let Some(motif) = v.motif(position) {
            motifs.push(motif);
        }
    }

    let mut held: Vec<_> = voices
        .values()
        .flat_map(|v| v.held.iter().cloned())
        .collect();
    let mut scope: Vec<_> = voices
        .values()
        .flat_map(|v| v.scope.iter().cloned())
        .collect();
    union(&mut held);
    union(&mut scope);
    let pickup = held
        .windows(2)
        .filter(|w| covering(&scope, w[0].end).is_some_and(|s| s.contains(&w[1].start)))
        .max_by_key(|w| w[1].start - w[0].end)
        .map(|w| {
            let start = w[1].start;
            let tracks: Vec<_> = voices
                .values()
                .filter(|v| v.attacks.contains_key(&start))
                .map(|v| v.track)
                .collect();
            json!([
                position(w[0].end),
                start - w[0].end,
                position(start),
                tracks
            ])
        });
    let mut pairs = vec![];
    let mut rhythm = vec![];
    for (i, a) in voices.values().enumerate() {
        for b in voices.values().skip(i + 1).filter(|b| b.track != a.track) {
            if a.role == Job::Bass && b.role == Job::Drums {
                let mut kicks = 0;
                let mut aligned = 0;
                let mut missed = vec![];
                for &t in &b.kicks {
                    if covering(&a.scope, t).is_none() {
                        continue;
                    }
                    kicks += 1;
                    if a.attacks.contains_key(&t) {
                        aligned += 1;
                    } else if missed.len() < 2 {
                        missed.push(position(t));
                    }
                }
                if kicks > 0 {
                    rhythm.push((kicks, json!([b.track, a.track, aligned, kicks, missed])));
                }
            }
            if b.role == Job::Drums {
                continue;
            }
            let (mut total, mut together, mut in_rest) = (0, 0, 0);
            let (mut joint, mut reply) = (None, None);
            for &t in b.attacks.keys() {
                if covering(&a.scope, t).is_none() {
                    continue;
                }
                total += 1;
                if a.attacks.contains_key(&t) {
                    together += 1;
                    joint.get_or_insert(position(t));
                } else if covering(&a.held, t).is_none() {
                    in_rest += 1;
                    reply.get_or_insert(position(t));
                }
            }
            if total > 0 {
                pairs.push((
                    total,
                    json!([
                        a.track, b.track, total, together, in_rest, joint, reply, a.role, b.role
                    ]),
                ));
            }
        }
    }
    let top = |mut rows: Vec<(usize, Value)>| {
        rows.sort_by_key(|r| Reverse(r.0));
        rows.into_iter().take(8).map(|r| r.1).collect::<Vec<_>>()
    };
    json!({
        "口径":"仅已答写谱，同轨同tick算一次起音。位置[小节,节内tick]。声部[轨,角色,起音,偏离节内四分格数,休止tick,范围tick,跨小节休止数,最长两处[小节,节内tick,长度],最密[小节,起音]]。三音窗[轨,角色,次数,首例起点对]按原音列、移调、音程改变分列，连续三起音取最高音，间隔和走向同首次，跨小节比较。合奏休止取连续分工内最长的全体谱面间隙[起点,长度,再入位置,再入轨]，鼓按记谱长度，不能推断实际静音。后两项各取共同范围内最多8对。交织[甲轨,乙轨,乙起音,同起,乙在甲休止时起,同起首例,休止中起音首例,甲角色,乙角色]。底鼓[鼓轨,低音轨,同起,映射底鼓数,未同起例]。",
        "声部":lines,"三音窗":motifs,"合奏休止":pickup,"交织":top(pairs),"底鼓":top(rhythm)
    })
}

#[test]
fn score_joins_adjacent_parts_and_respects_coverage_and_drum_map() -> crate::project::Result<()> {
    use crate::studio::song::BuiltinInstrument;
    let mut song = Song::empty();
    let mut lane = |instrument| -> crate::project::Result<_> {
        let id = song.add_track(instrument)?;
        let clip = song.add_midi_take(id, 0, 5 * song.bar_ticks(), vec![], vec![])?;
        Ok((id, clip))
    };
    let (lead, m) = lane(BuiltinInstrument::Piano)?;
    let (bass, b) = lane(BuiltinInstrument::ElectricBass)?;
    let (kit, d) = lane(BuiltinInstrument::DrumKit)?;
    let plan: TeamPlan = serde_json::from_value(json!({
        "revision":0,"prompt":"错位再现","first_bar":2,"last_bar":5,"token_budget":12000,
        "parts":[
            {"role":"melody","clip":m,"first_bar":2,"last_bar":2},
            {"role":"melody","clip":m,"first_bar":3,"last_bar":3},
            {"role":"melody","clip":m,"first_bar":5,"last_bar":5},
            {"role":"bass","clip":b},{"role":"drums","clip":d},
            {"role":"instrument","clip":d,"choices":["builtin:drums/found"]}
        ]
    }))?;
    let mut results: Vec<Option<Answer>> = serde_json::from_value(json!([
        {"summary":"起","notes":[[960,240,64,80],[0,240,60,80],[0,600,54,80],[480,240,62,80]]},
        {"summary":"移","notes":[[240,240,65,80],[720,240,67,80],[1200,240,69,80]]},
        {"summary":"变","notes":[[0,240,60,80],[480,240,63,80],[960,240,64,80]]},
        {"summary":"低音","notes":[[0,120,36,80],[240,120,37,80],[840,120,38,80],[7680,120,38,80]]},
        {"summary":"鼓","notes":[[0,120,36,80],[0,120,42,80],[120,120,36,80]]},
        null
    ]))?;
    let report = summarize(&song, &plan, &results);
    assert_eq!(
        report["声部"][0],
        json!([
            lead,
            "melody",
            9,
            5,
            9120,
            11520,
            1,
            [[2, 1200, 2880], [5, 1200, 2640]],
            [2, 3]
        ])
    );
    assert_eq!(
        report["三音窗"][0],
        json!([
            lead,
            "melody",
            [0, 1, 1],
            [null, [[2, 0], [3, 240]], [[2, 0], [5, 0]]]
        ])
    );
    assert_eq!(
        report["交织"][0],
        json!([lead, bass, 3, 1, 1, [2, 0], [2, 840], "melody", "bass"])
    );
    assert_eq!(report["底鼓"][0], json!([kit, bass, 1, 2, [[2, 120]]]));
    results[5] =
        serde_json::from_value(json!({"summary":"碗击","instrument":"builtin:drums/found"}))?;
    assert_eq!(summarize(&song, &plan, &results)["底鼓"], json!([]));
    Ok(())
}
