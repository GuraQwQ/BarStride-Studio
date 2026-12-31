//! 源音符仅供编辑，播放、离线渲染和 MIDI 导出共用同一份临时演奏投影。
use std::{borrow::Cow, collections::BTreeMap, sync::Arc};
use crate::project::{ensure, Result};
use super::song::{Note, Pattern, Song};
use serde::{Deserialize, Serialize};
use schemars::JsonSchema;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Stage {
    #[serde(default)]
    bypass: bool,
    #[serde(flatten)]
    effect: Effect,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag="kind", rename_all="snake_case", deny_unknown_fields)]
enum Effect {
    Chord { intervals: Vec<i32> },
    Arpeggio { step: u32, gate: u32, order: Order },
    Groove { step: u32, offsets: Vec<i32>, strength: u32 },
    Transpose { semitones: i32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all="snake_case")]
enum Order { Up, Down, UpDown }

const LIMIT: usize = 65_536;

fn process(p: &mut Pattern) -> Result<()> {
    ensure(p.midi_chain.len() <= 8 && p.notes.len() <= LIMIT, "MIDI 处理链最多 8 步、65536 个音符")?;
    for stage in std::mem::take(&mut p.midi_chain) {
        match &stage.effect {
            Effect::Chord { intervals } => ensure(!intervals.is_empty() && intervals.len() <= 12
                && intervals.iter().enumerate().all(|(i,n)| *n != 0 && n.unsigned_abs() <= 48 && !intervals[..i].contains(n)),
                "和弦印章需要 1 至 12 个不同的非零音程，范围为正负 48 半音")?,
            Effect::Arpeggio { step, gate, .. } => ensure((1..=15360).contains(step) && (1..=100).contains(gate), "琶音步长或门长无效")?,
            Effect::Groove { step, offsets, strength } => ensure((1..=15360).contains(step) && *strength <= 100
                && (1..=64).contains(&offsets.len()) && offsets.iter().all(|v| v.unsigned_abs() <= *step / 2),
                "律动模板需要 1 至 64 个不超过半步的偏移量，强度为 0 至 100")?,
            Effect::Transpose { semitones } => ensure(semitones.unsigned_abs() <= 127, "移调超出范围")?,
        }
        if stage.bypass { continue; }
        let mut notes = Vec::new();
        let mut expression = BTreeMap::new();
        let mut points = 0;
        let mut emit = |base: &Note, pitch: i32, start: u32, length: u32, skip: u32| -> Result<()> {
            ensure(notes.len() < LIMIT && (0..=127).contains(&pitch), "处理后音符数量或音高越界")?;
            let id = notes.len() as u32 + 1;
            if let Some(e) = p.expression.get(&base.id) {
                let value = e.slice(skip, length);
                points += value.points.len();
                ensure(points <= 262_144, "处理后逐音表情超出上限")?;
                expression.insert(id, value);
            }
            notes.push(Note { id, start, length, pitch: pitch as u32, velocity:base.velocity });
            Ok(())
        };
        match stage.effect {
            Effect::Arpeggio { step, gate, order } => {
                // 沿时间轴维护正在按下的和弦，休止后从头开始。
                p.notes.sort_unstable_by_key(|n| (n.start, n.id));
                let mut active = BTreeMap::new();
                let (mut next, mut tick, mut phase) = (0, 0, 0);
                while next < p.notes.len() || !active.is_empty() {
                    active.retain(|_,n: &mut &Note| n.start + n.length > tick);
                    if active.is_empty() {
                        if next == p.notes.len() { break; }
                        tick = p.notes[next].start;
                        phase = 0;
                    }
                    while let Some(n) = p.notes.get(next).filter(|n| n.start <= tick) {
                        if n.start + n.length > tick { active.insert((n.pitch,n.id), n); }
                        next += 1;
                    }
                    let count = active.len();
                    ensure(count <= 128, "同时参与琶音的音符超过 128 个")?;
                    let index = match order {
                        Order::Up => phase % count,
                        Order::Down => count - 1 - phase % count,
                        Order::UpDown if count > 1 => {
                            let top = count - 1;
                            top - top.abs_diff(phase % (2 * top))
                        }
                        _ => 0,
                    };
                    let n = active.values().nth(index).ok_or("琶音缺少按音")?;
                    let length = (step * gate / 100).max(1).min(n.start + n.length - tick);
                    emit(n, n.pitch as i32, tick, length, tick - n.start)?;
                    tick += step;
                    phase += 1;
                }
            }
            Effect::Chord { intervals } => {
                for n in &p.notes {
                    emit(n, n.pitch as i32, n.start, n.length, 0)?;
                    for offset in &intervals { emit(n, n.pitch as i32 + offset, n.start, n.length, 0)?; }
                }
            }
            Effect::Groove { step, offsets, strength } => {
                for n in &p.notes {
                    let offset = offsets[((n.start + step / 2) / step) as usize % offsets.len()];
                    let start = n.start.saturating_add_signed(offset * strength as i32 / 100).min(p.length - 1);
                    emit(n, n.pitch as i32, start, n.length.min(p.length - start), 0)?;
                }
            }
            Effect::Transpose { semitones } => {
                for n in &p.notes { emit(n, n.pitch as i32 + semitones, n.start, n.length, 0)?; }
            }
        }
        notes.sort_unstable_by_key(|n|(n.start,n.pitch,n.id));
        p.notes = notes;
        p.expression = expression;
    }
    Ok(())
}

// 整步切点旋转律动模板，其他切点按实际演奏结果核对，避免切开长和弦时琶音重新起拍。
pub(super) fn preserve_slice(pattern: &Pattern, part: &mut Pattern, range: std::ops::Range<u32>) -> Result<()> {
    if !part.midi_chain.iter().any(|s| !s.bypass && matches!(s.effect, Effect::Groove { .. } | Effect::Arpeggio { .. })) {
        return Ok(());
    }
    for stage in &mut part.midi_chain {
        if let Effect::Groove { step, offsets, .. } = &mut stage.effect {
            let shift = (range.start / *step) as usize % offsets.len();
            offsets.rotate_left(shift);
        }
    }
    let window = |mut p: Pattern, start: u32, end: u32| -> Result<Vec<_>> {
        process(&mut p)?;
        let mut events: Vec<_> = p.notes.into_iter().filter_map(|n| {
            let first = n.start.max(start);
            let last = (n.start + n.length).min(end);
            if last <= first { return None; }
            let curve = p.expression.get(&n.id).map(|e| e.slice(first - n.start, last - first));
            Some((first - start, last - first, n.pitch, n.velocity, curve))
        }).collect();
        events.sort_by_key(|(at, len, pitch, velocity, _)| (*at, *len, *pitch, *velocity));
        Ok(events)
    };
    ensure(window(pattern.clone(), range.start, range.end)? == window(part.clone(), 0, part.length)?,
        "该切点会改变 MIDI 处理链的演奏，请改在休止处切分或先旁路律动和琶音")
}

pub(super) fn project(song: &Song) -> Result<Cow<'_, Song>> {
    let mut view = Cow::Borrowed(song);
    for (i, pattern) in song.patterns.iter().enumerate() {
        if pattern.midi_chain.is_empty() { continue; }
        process(Arc::make_mut(&mut view.to_mut().patterns[i]))?;
    }
    Ok(view)
}
