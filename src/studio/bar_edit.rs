//! 全轨时间编辑按原工程的半开区间投影，所有对象共用同一份切分表。
use super::super::song::{
    AutomationCurve, AutomationPoint, MidiControlEvent, MidiController, ParamTarget, Song, TimeMap,
    TimingPoint,
};
use crate::project::{Result, ensure};
use std::{collections::HashSet, ops::Range, sync::Arc};

#[derive(schemars::JsonSchema, serde::Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Insert,
    Delete,
    Copy,
    Move,
    Replace,
}

struct Span {
    source: Range<u32>,
    at: u32,
    copy: bool,
}

impl Span {
    fn map(&self, tick: u32) -> u32 {
        self.at + (tick - self.source.start)
    }
    fn overlap(&self, start: u32, end: u32) -> Option<Range<u32>> {
        let r = start.max(self.source.start)..end.min(self.source.end);
        (!r.is_empty()).then_some(r)
    }
}

fn meter(map: &TimeMap, tick: u32) -> TimingPoint {
    map.points
        .iter()
        .rev()
        .find(|p| p.tick <= tick)
        .copied()
        .unwrap_or(TimingPoint {
            tick: 0,
            micros_per_quarter: map.micros_per_quarter,
            time_sig_num: map.numerator,
            time_sig_den: map.denominator,
        })
}

fn curve(
    map: &TimeMap,
    spans: &[Span],
    lane: &mut Vec<AutomationPoint>,
    switched: bool,
) -> Result<()> {
    if lane.is_empty() {
        return Ok(());
    }
    let old = std::mem::take(lane);
    for s in spans {
        let start = s.source.start;
        let end = s.source.end;
        let edge = |tick| {
            if switched {
                let i = old.partition_point(|p| p.tick <= tick).saturating_sub(1);
                return Ok(AutomationPoint {
                    tick,
                    curve: AutomationCurve::Step,
                    ..old[i]
                });
            }
            super::super::automation_write::boundary(map, &old, old[0].value, tick)
        };
        if (s.at > 0 || start > 0) && !old.iter().any(|p| p.tick == start) {
            lane.push(AutomationPoint {
                tick: s.at,
                ..edge(start)?
            });
        }
        lane.extend(
            old.iter()
                .filter(|p| s.source.contains(&p.tick) || (end == map.end_tick() && p.tick == end))
                .map(|p| AutomationPoint {
                    tick: s.map(p.tick),
                    ..*p
                }),
        );
        if end < map.end_tick() {
            let tick = s.map(end - 1);
            if lane.last().is_none_or(|p| p.tick != tick) {
                lane.push(AutomationPoint {
                    tick,
                    ..edge(end - 1)?
                });
            }
            lane.last_mut().unwrap().curve = AutomationCurve::Step;
        }
    }
    Ok(())
}

pub(super) fn edit(
    song: &mut Song,
    action: Action,
    first: u32,
    last: u32,
    before: Option<u32>,
) -> Result<()> {
    use Action::*;
    let map = song.timing();
    ensure(
        first > 0 && first <= last && last <= map.last_bar(),
        "无效的小节范围",
    )?;
    let range = map.bars(first, last);
    let (a, b, end) = (range.start, range.end, map.end_tick());
    ensure(a < b && b < end, "请选择完整小节")?;
    let mut spans = Vec::new();
    let mut at = 0;
    let mut push = |start: u32, stop: u32, copy, gap| {
        at += gap;
        if start < stop {
            spans.push(Span {
                source: start..stop,
                at,
                copy,
            });
            at += stop - start;
        }
    };
    if matches!(action, Insert | Delete) {
        ensure(before.is_none(), "插入或删除不需要目标小节")?;
        push(0, a, false, 0);
        if matches!(action, Insert) {
            let m = meter(&map, a);
            let gap = (last - first + 1)
                .checked_mul(crate::project::TICKS_PER_BEAT * 4 * m.time_sig_num / m.time_sig_den)
                .filter(|n| *n < end)
                .ok_or("插入长度超出时间轴")?;
            push(a, end, false, gap);
        } else {
            push(b, end, false, 0);
        }
    } else {
        let bar = before
            .filter(|t| *t > 0 && *t <= map.last_bar())
            .ok_or("请选择目标小节")?;
        let dest = map.before_bar(bar);
        match action {
            Copy | Replace => {
                let after = if matches!(action, Replace) {
                    ensure(
                        bar.saturating_add(last - first) < map.last_bar(),
                        "替换范围超出时间轴",
                    )?;
                    map.before_bar(bar + last - first + 1)
                } else {
                    dest
                };
                push(0, dest, false, 0);
                push(a, b, true, 0);
                push(after, end, false, 0);
            }
            Move if dest < a => {
                push(0, dest, false, 0);
                push(a, b, false, 0);
                push(dest, a, false, 0);
                push(b, end, false, 0);
            }
            Move => {
                ensure(dest > b, "移入位置不能在原范围内或紧邻原段尾")?;
                push(0, a, false, 0);
                push(b, dest, false, 0);
                push(a, b, false, 0);
                push(dest, end, false, 0);
            }
            _ => unreachable!(),
        }
    }
    // 段首恢复源小节的速度与拍号，避免移动一个变速段改变其后所有内容。
    let mut clock = Vec::new();
    if matches!(action, Insert) {
        clock.push(TimingPoint {
            tick: a,
            ..meter(&map, a)
        });
    }
    let mut explicit = HashSet::new();
    for span in &spans {
        if map.points.iter().any(|p| p.tick == span.source.start) {
            explicit.insert(span.at);
        }
        clock.push(TimingPoint {
            tick: span.at,
            ..meter(&map, span.source.start)
        });
        for p in map
            .points
            .iter()
            .filter(|p| p.tick > span.source.start && p.tick < span.source.end)
        {
            explicit.insert(span.map(p.tick));
            clock.push(TimingPoint {
                tick: span.map(p.tick),
                ..*p
            });
        }
    }
    clock.sort_by_key(|p| p.tick);
    clock.dedup_by(|b, a| {
        !explicit.contains(&b.tick)
            && b.time_sig_num == a.time_sig_num
            && b.time_sig_den == a.time_sig_den
            && b.micros_per_quarter == a.micros_per_quarter
    });
    let base = clock.remove(0);
    song.import_timing(base, clock)?;
    let timing = song.timing();
    for s in &spans {
        ensure(
            timing.before_bar(timing.bar_at(s.at)) == s.at,
            "切分会造成不完整小节，请先调整变拍位置",
        )?;
    }
    for item in &mut song.automation_clips {
        item.remap(|start, end| {
            let mut positions = Vec::new();
            for span in &spans {
                if span.overlap(start, end + 1).is_none() {
                    continue;
                }
                ensure(
                    span.source.start <= start
                        && (span.source.end == map.end_tick() || span.source.end > end + 1),
                    "切点穿过联动自动化片段，请先解除关联",
                )?;
                positions.push(span.map(start));
            }
            Ok(positions)
        })?;
    }
    let mut seen = HashSet::new();
    let id = |song: &mut Song, seen: &mut HashSet<u32>, span: &Span, old: u32| {
        if span.copy || !seen.insert(old) {
            song.allocate()
        } else {
            Ok(old)
        }
    };
    for section in std::mem::take(&mut song.sections) {
        let (from, to) = section.bar_range();
        let r = map.bars(from, to);
        for s in &spans {
            if let Some(part) = s.overlap(r.start, r.end) {
                let mut out = section.clone();
                out.id = id(song, &mut seen, s, section.id)?;
                out.start_bar = timing.bar_at(s.map(part.start));
                out.bars = map.bar_at(part.end - 1) - map.bar_at(part.start) + 1;
                if part.start > r.start
                    && let Some(text) = &section.chords
                {
                    let text = text.trim().trim_matches('|').trim();
                    let mut bars: Vec<_> = if text.contains('|') {
                        text.split('|').map(str::trim).collect()
                    } else {
                        text.split_whitespace().collect()
                    };
                    let offset = (map.bar_at(part.start) - section.start_bar) as usize % bars.len();
                    bars.rotate_left(offset);
                    out.chords = Some(bars.join("|"));
                }
                song.sections.push(out);
            }
        }
    }
    song.sections.sort_by_key(|s| s.start_bar);
    for m in std::mem::take(&mut song.layout.markers) {
        for s in &spans {
            if let Some(part) = s.overlap(m.start, m.end.unwrap_or(m.start + 1)) {
                let mut out = m.clone();
                out.id = id(song, &mut seen, s, m.id)?;
                out.start = s.map(part.start);
                out.end = m.end.map(|_| s.map(part.end));
                song.layout.markers.push(out);
            }
        }
    }
    let mut locks = Vec::new();
    for index in 0..song.tracks.len() {
        let mut track = song.tracks[index].clone();
        let mut controls: Vec<_> = track
            .clips
            .iter()
            .flat_map(|c| {
                song.pattern(c)
                    .midi_controls
                    .iter()
                    .map(move |e| MidiControlEvent {
                        tick: c.start + e.tick,
                        ..*e
                    })
            })
            .collect();
        controls.sort_by_key(|e| e.tick);
        for clip in std::mem::take(&mut track.clips) {
            let pattern = song.pattern(&clip).clone();
            let locked = song.clip_agent_locked(clip.id);
            if locked {
                song.set_clip_agent_lock(clip.id, false)?;
            }
            for s in &spans {
                let Some(part) = s.overlap(clip.start, clip.start + pattern.length) else {
                    continue;
                };
                let mut out = clip;
                out.id = id(song, &mut seen, s, clip.id)?;
                out.start = s.map(part.start);
                if locked {
                    locks.push(out.id);
                }
                let r = part.start - clip.start..part.end - clip.start;
                if r.len() != pattern.length as usize {
                    let mut p = pattern.clone();
                    p.id = song.allocate()?;
                    p.length = r.len() as u32;
                    p.notes
                        .retain(|n| n.start < r.end && n.start + n.length > r.start);
                    let mut original=std::mem::take(&mut p.expression);
                    for n in &mut p.notes {
                        let old=n.id;
                        n.id = song.allocate()?;
                        let start = n.start.max(r.start);
                        n.length = (n.start + n.length).min(r.end) - start;
                        if let Some(mut curve)=original.remove(&old){
                            let cut=start-n.start;
                            let prior=curve.points.partition_point(|p|p.tick<=cut).saturating_sub(1);
                            curve.points.drain(..prior);
                            curve.points.retain(|p|p.tick<cut+n.length);
                            for p in &mut curve.points {p.tick=p.tick.saturating_sub(cut);}
                            p.expression.insert(n.id,curve);
                        }
                        n.start = start - r.start;
                    }
                    p.midi_controls.retain(|e| r.contains(&e.tick));
                    for e in &mut p.midi_controls {
                        e.tick -= r.start;
                    }
                    out.pattern = p.id;
                    song.patterns.push(Arc::new(p));
                }
                track.clips.push(out);
            }
        }
        for clip in std::mem::take(&mut track.audio_clips) {
            let finish = clip.start + clip.length(&map) as u32;
            let locked = song.clip_agent_locked(clip.id);
            if locked {
                song.set_clip_agent_lock(clip.id, false)?;
            }
            let linked =
                song.layout.takes.iter().any(|l| l.clip == clip.id)
                    || song.layout.comps.iter().any(|c| {
                        c.track == track.id || c.segments.iter().any(|p| p.clip == clip.id)
                    });
            if linked {
                ensure(
                    spans
                        .iter()
                        .filter(|s| s.overlap(clip.start, finish).is_some())
                        .count()
                        == 1
                        && spans.iter().any(|s| {
                            s.at == s.source.start
                                && !s.copy
                                && s.source.start <= clip.start
                                && s.source.end >= finish
                        }),
                    "范围涉及联动录音或选遍，请先回轨为独立素材",
                )?;
            }
            for s in &spans {
                let Some(part) = s.overlap(clip.start, finish) else {
                    continue;
                };
                let mut out = clip.clone();
                if part.start > clip.start {
                    out.fade_in_ms = Default::default();
                }
                if part.end < finish {
                    out.fade_out_ms = Default::default();
                }
                out.trim(part.start, part.end, &map)?;
                out.id = id(song, &mut seen, s, clip.id)?;
                out.start = s.map(out.start);
                if locked {
                    locks.push(out.id);
                }
                track.audio_clips.push(out);
            }
        }
        for l in &mut track.automation {
            curve(&map, &spans, &mut l.points, false)?;
        }
        for l in track
            .mix_automation
            .iter_mut()
            .chain(&mut track.detached_automation)
        {
            curve(
                &map,
                &spans,
                &mut l.points,
                matches!(l.target, ParamTarget::Mute | ParamTarget::Bypass { .. }),
            )?;
        }
        song.tracks[index] = track;
        // 控制器按通道延续。即使整片段移动，也要追查上一个片段的末值。
        if !controls.is_empty() {
            let track_id = song.tracks[index].id;
            let mut active = std::collections::HashMap::new();
            let mut prior_end = 0;
            for span in &spans {
                if prior_end < span.at {
                    let mut release = Vec::new();
                    for cc in [64, 66] {
                        let controller = MidiController::Cc(cc);
                        if active.get(&controller).is_some_and(|v| *v >= 64) {
                            release.push(MidiControlEvent {
                                tick: 0,
                                controller,
                                value: 0,
                            });
                            active.insert(controller, 0);
                        }
                    }
                    if !release.is_empty() {
                        song.add_midi_take(track_id, prior_end, 1, Vec::new(), release)?;
                    }
                }
                prior_end = span.map(span.source.end);
                let mut original = std::collections::HashMap::new();
                for e in controls.iter().take_while(|e| e.tick < span.source.start) {
                    original.insert(e.controller, e.value);
                }
                let first = song.tracks[index]
                    .clips
                    .iter()
                    .find(|c| c.start == span.at)
                    .copied();
                let mut add = Vec::new();
                for key in active.keys().chain(original.keys()).copied() {
                    if original.get(&key) == active.get(&key)
                        || add.iter().any(|e: &MidiControlEvent| e.controller == key)
                    {
                        continue;
                    }
                    ensure(!key.ordered(), "拼接涉及有序乐器消息，请先按换音位置分段")?;
                    if controls
                        .iter()
                        .any(|e| e.tick == span.source.start && e.controller == key)
                    {
                        continue;
                    }
                    let value = match original.get(&key) {
                        Some(v) => *v,
                        None => match key {
                            MidiController::PitchBend => 8192,
                            MidiController::Cc(7) => 100,
                            MidiController::Cc(10) => 64,
                            MidiController::Cc(11) => 127,
                            MidiController::Cc(1 | 64 | 66 | 67) => 0,
                            _ => {
                                return Err(
                                    "无法推断接缝处的控制器初值，请在原段开头写入控制点".into()
                                );
                            }
                        },
                    };
                    add.push(MidiControlEvent {
                        tick: 0,
                        controller: key,
                        value,
                    });
                }
                if !add.is_empty() {
                    add.sort_by_key(|e| String::from(e.controller));
                    if let Some(c) = first {
                        let p = song.editable_pattern(c.id)?;
                        p.midi_controls.extend(add);
                        p.midi_controls.sort_by_key(|e| e.tick);
                    } else {
                        // 后一段可能以休止开头。踏板松开必须发生在接缝，而非下一次起音。
                        song.add_midi_take(track_id, span.at, 1, Vec::new(), add)?;
                    }
                }
                active = original;
                for e in controls.iter().filter(|e| span.source.contains(&e.tick)) {
                    active.insert(e.controller, e.value);
                }
            }
            song.tracks[index].clips.sort_by_key(|c| c.start);
        }
    }
    for l in &mut song.master_automation {
        curve(&map, &spans, &mut l.points, false)?;
    }
    for l in song
        .master_mix_automation
        .iter_mut()
        .chain(&mut song.master_detached_automation)
    {
        curve(
            &map,
            &spans,
            &mut l.points,
            matches!(l.target, ParamTarget::Bypass { .. }),
        )?;
    }
    song.collect_patterns();
    for clip in locks {
        song.set_clip_agent_lock(clip, true)?;
    }
    Ok(())
}
