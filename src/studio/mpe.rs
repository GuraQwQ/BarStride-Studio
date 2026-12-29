//! 每音表情由乐句持有，播放和 MIDI 文件共用一份低区通道分配。
use super::song::{MidiController, Pattern, Song, Track};
use crate::project::{Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Point {
    pub tick: u32,
    pub bend_cents: i32,
    pub pressure: u8,
    pub slide: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Expression {
    pub lift: u8,
    pub points: Vec<Point>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExpressionEdit {
    pub note: u32,
    #[serde(deserialize_with = "Option::deserialize")]
    #[schemars(required, schema_with = "nullable_schema")]
    pub expression: Option<Expression>,
}

pub(super) fn nullable_schema(
    generator: &mut schemars::r#gen::SchemaGenerator,
) -> schemars::schema::Schema {
    <Option<Expression> as schemars::JsonSchema>::json_schema(generator)
}

impl Expression {
    pub(super) fn validate(&self, length: u32) -> Result<()> {
        ensure(
            self.lift <= 127
                && (1..=4096).contains(&self.points.len())
                && self.points[0].tick == 0
                && self.points.windows(2).all(|w| w[0].tick < w[1].tick)
                && self.points.iter().all(|p| {
                    p.tick < length
                        && p.pressure <= 127
                        && p.slide <= 127
                        && (-4800..=4800).contains(&p.bend_cents)
                }),
            "逐音表情需要从 0 开始的递增时间点，位于音内，弯音 ±4800 音分，压力、滑动和释放速度 0–127",
        )
    }
    pub(super) fn slice(&self, start:u32, length:u32) -> Self {
        let first=self.points.partition_point(|p|p.tick<=start).saturating_sub(1);
        let end=self.points.partition_point(|p|p.tick<start.saturating_add(length));
        let mut points=self.points[first..end].to_vec();
        for p in &mut points {p.tick=p.tick.saturating_sub(start);}
        Self{lift:self.lift,points}
    }

    pub(super) fn resize(&mut self, old: u32, new: u32) {
        if new == 0 || old == 0 || old == new {
            return;
        }
        for point in &mut self.points {
            point.tick = (u64::from(point.tick) * u64::from(new) / u64::from(old)) as u32;
        }
        self.points.dedup_by_key(|p| p.tick);
    }
}

pub(super) fn check(pattern: &Pattern) -> Result<()> {
    if pattern.expression.is_empty() {
        return Ok(());
    }
    let mut found = 0;
    for n in &pattern.notes {
        if let Some(e) = pattern.expression.get(&n.id) {
            e.validate(n.length)?;
            found += 1;
        }
    }
    ensure(
        found == pattern.expression.len(),
        "逐音表情引用的音符不存在",
    )
}

pub(super) fn enabled(song: &Song, t: &Track) -> bool {
    t.clips
        .iter()
        .any(|c| !song.pattern(c).expression.is_empty())
}

pub(super) type Message = (u32, [u8; 3]);

fn setup(out: &mut Vec<Message>, ch: u8, rpn: u8, value: u8) {
    for [cc, v] in [
        [101, 0],
        [100, rpn],
        [6, value],
        [38, 0],
        [101, 127],
        [100, 127],
    ] {
        out.push((0, [0xb0 | ch, cc, v]));
    }
}

fn dimensions(out: &mut Vec<Message>, tick: u32, ch: u8, bend: i32, pressure: u8, slide: u8) {
    let value = (8192 + (bend as f64 * if bend > 0 { 8191. } else { 8192. } / 4800.).round() as i32)
        .clamp(0, 16383) as u16;
    out.push((tick, [0xe0 | ch, (value & 127) as u8, (value >> 7) as u8]));
    out.push((tick, [0xb0 | ch, 74, slide]));
    out.push((tick, [0xd0 | ch, pressure, 0]));
}

pub(super) fn messages(song: &Song, t: &Track, configure: bool) -> Result<Vec<Message>> {
    ensure(
        t.midi_channel.is_none_or(|c| c == 1),
        "MPE 低区需要自动通道或主通道 1",
    )?;
    let mut notes = Vec::new();
    let mut events = Vec::new();
    let mut pedals = Vec::new();
    for c in &t.clips {
        let p = song.pattern(c);
        for n in &p.notes {
            notes.push((c.start + n.start, c.id, n, p.expression.get(&n.id)));
        }
        for e in &p.midi_controls {
            let at = c.start + e.tick;
            let v = e.value as u8;
            let data = match e.controller {
                MidiController::Program => [0xc0, v, 0],
                MidiController::PitchBend => [0xe0, v & 127, (e.value >> 7) as u8],
                MidiController::Cc(cc) => {
                    ensure(
                        !e.controller.parameter_message(),
                        "MPE 已管理弯音范围，请先移除冲突的 RPN 或 NRPN",
                    )?;
                    // 内置 FourOsc 的动态与颤音按音符通道取值，低区主通道同步到所有成员。
                    if !configure
                        && matches!(cc, 1 | 11)
                        && t.builtin_instrument == super::song::BuiltinInstrument::Synth
                        && t.instrument.is_none()
                        && t.user_sfz.is_none()
                    {
                        events.extend((1..=15).map(|ch| (at, 1, [0xb0 | ch, cc, v])));
                    }
                    if cc == 64 {
                        pedals.push((at, v >= 64));
                    }
                    [0xb0, cc, v]
                }
            };
            events.push((at, 1, data));
        }
    }
    notes.sort_by_key(|&(start, clip, n, _)| (start, clip, n.id));
    pedals.sort_by_key(|p| p.0);
    let releases: Vec<_> = pedals.iter().filter(|p| !p.1).map(|p| p.0).collect();
    let mut free = [0u32; 15];
    let mut used = 0;
    let mut cursor = 0;
    for (start, _, note, expression) in notes {
        let end = start + note.length;
        let i = (0..15)
            .map(|n| (cursor + n) % 15)
            .find(|&i| free[i] <= start)
            .ok_or("MPE 同时发声超过 15 个成员通道，请缩短延音踏板或拆轨")?;
        cursor = (i + 1) % 15;
        let ch = (i + 1) as u8;
        used = used.max(ch);
        let held = pedals[..pedals.partition_point(|p| p.0 < end)]
            .last()
            .is_some_and(|p| p.1);
        free[i] = if held {
            releases
                .get(releases.partition_point(|&v| v < end))
                .copied()
                .unwrap_or(u32::MAX)
        } else {
            end
        };
        let mut controls = Vec::new();
        if let Some(e) = expression {
            for p in &e.points {
                dimensions(
                    &mut controls,
                    start + p.tick,
                    ch,
                    p.bend_cents,
                    p.pressure,
                    p.slide,
                );
            }
        } else {
            dimensions(&mut controls, start, ch, 0, 0, 64);
        }
        events.extend(controls.into_iter().map(|(at, data)| (at, 2, data)));
        events.push((start, 3, [0x90 | ch, note.pitch as u8, note.velocity as u8]));
        events.push((
            end,
            0,
            [
                0x80 | ch,
                note.pitch as u8,
                expression.map_or(0, |e| e.lift),
            ],
        ));
    }
    let mut out = Vec::new();
    if configure {
        setup(&mut out, 0, 6, 15);
        setup(&mut out, 0, 0, 2);
        for ch in 1..=used {
            setup(&mut out, ch, 0, 48);
        }
    }
    events.sort_by_key(|e| (e.0, e.1));
    out.extend(events.into_iter().map(|(tick, _, msg)| (tick, msg)));
    Ok(out)
}

use super::{
    engine::MidiFileEvent,
    song::{MidiControlEvent, Note},
};

pub(super) struct Imported {
    pub program: Option<u32>,
    pub length: u32,
    pub notes: Vec<Note>,
    pub curves: Vec<Expression>,
    pub controls: Vec<MidiControlEvent>,
}

// 仅由明确的区域配置 RPN 6 识别 MPE，普通多通道文件仍走常规导入。
pub(super) fn zones(events: &[MidiFileEvent]) -> Result<Vec<(u32, u32)>> {
    let mut found = Vec::new();
    let mut rpn = [[127, 127]; 17];
    for e in events.iter().take_while(|e| e.tick == 0) {
        if let Some(ch @ (1 | 16)) = e.channel
            && e.kind == "control"
        {
            let row = &mut rpn[ch as usize];
            match e.value {
                101 => row[0] = e.extra,
                100 => row[1] = e.extra,
                6 if *row == [0, 6] && e.extra != 0 => {
                    ensure(e.extra <= 15, "MPE 区域成员数超限")?;
                    if !found.contains(&(ch, e.extra)) {
                        ensure(
                            !found.iter().any(|&(m, n)| m == ch || n + e.extra > 14),
                            "MPE 高低区域重叠或重复设置",
                        )?;
                        found.push((ch, e.extra));
                    }
                }
                _ => (),
            }
        }
    }
    Ok(found)
}

// 实时录弹按设备时间排序，松键前停止时在录音终点补齐释放。配置消息可先于首次起音到达。
pub(super) fn finish_take(take: &mut super::engine::MidiTake) -> Result<()> {
    if take.raw_mpe.is_empty() {
        return Ok(());
    }
    let mut events = Vec::new();
    let mut held = [None; 16];
    take.raw_mpe.sort_by_key(|e| e[0]);
    let mut started = false;
    for &[mut tick, status, a, b] in &take.raw_mpe {
        ensure(
            (tick < take.length
                || tick == take.length && (status >> 4 == 8 || status >> 4 == 9 && b == 0))
                && (128..240).contains(&status)
                && a <= 127
                && b <= 127,
            "MPE 录音事件无效",
        )?;
        let ch = (status & 15) as usize;
        let (kind, value, extra) = match status >> 4 {
            9 if b > 0 => {
                started = true;
                held[ch] = Some((a, tick));
                ("note_on", a, b)
            }
            8 | 9 => {
                let Some((_, start)) = held[ch].take() else {
                    continue;
                };
                tick = tick.max(start + 1);
                ("note_off", a, b)
            }
            11 => {
                if !started && matches!(a, 6 | 38 | 100 | 101) {
                    tick = 0;
                }
                ("control", a, b)
            }
            12 => ("program", a, 0),
            13 => ("pressure", a, 0),
            14 => ("pitch_bend", a | (b << 7), 0),
            _ => return Err("不支持的 MPE 录音消息".into()),
        };
        events.push(MidiFileEvent {
            tick,
            channel: Some(ch as u32 + 1),
            kind: kind.into(),
            value,
            extra,
        });
    }
    for (i, key) in held.iter().enumerate() {
        if let Some(&(pitch, _)) = key.as_ref() {
            events.push(MidiFileEvent {
                tick: take.length,
                channel: Some(i as u32 + 1),
                kind: "note_off".into(),
                value: pitch,
                extra: 0,
            });
        }
    }
    events.sort_by_key(|e| e.tick);
    let layouts = zones(&events)?;
    ensure(
        layouts.len() <= 1,
        "实时录弹一次支持一个 MPE 区域，双区请通过 MIDI 文件分轨导入",
    )?;
    let layout = layouts.first().copied().unwrap_or((1, 15));
    ensure(
        started
            || events.iter().all(|e| {
                e.channel == Some(layout.0)
                    || e.kind == "control" && matches!(e.value, 6 | 38 | 100 | 101)
            }),
        "录音只有成员通道表情，没有可绑定的音符，请保留录音恢复数据",
    )?;
    let decoded = decode(&events, layout, |tick| tick)?;
    take.controls = decoded.controls;
    take.notes = decoded.notes;
    take.curves = decoded.curves;
    take.raw_mpe.clear();
    Ok(())
}

#[test]
fn capture_pressure_and_held_member() {
    let mut take = super::engine::MidiTake {
        length: 120,
        notes: vec![],
        controls: vec![],
        curves: vec![],
        raw_mpe: vec![
            [0, 145, 60, 88],
            [0, 146, 64, 90],
            [15, 209, 51, 0],
            [30, 178, 74, 89],
            [90, 129, 60, 44],
        ],
    };
    finish_take(&mut take).unwrap();
    let mut cc = super::engine::MidiTake {
        length: 120,
        notes: vec![],
        controls: vec![],
        curves: vec![],
        raw_mpe: vec![[2, 176, 11, 86], [45, 176, 64, 127]],
    };
    finish_take(&mut cc).unwrap();
    let mut tail = super::engine::MidiTake {
        length: 120,
        notes: vec![],
        controls: vec![],
        curves: vec![],
        raw_mpe: vec![
            [10, 145, 60, 90],
            [10, 129, 60, 53],
            [90, 146, 64, 55],
            [120, 130, 64, 75],
        ],
    };
    finish_take(&mut tail).unwrap();
    assert_eq!((tail.notes[0].length, tail.curves[1].lift), (1, 75));
    assert_eq!(cc.controls.len(), 2);
    assert_eq!(cc.controls[0].value, 86);
    assert_eq!((take.notes[1].length, take.curves[0].lift), (120, 44));
    assert_eq!(
        (
            take.curves[0].points[1].pressure,
            take.curves[1].points[1].slide
        ),
        (51, 89)
    );
}

pub(super) fn decode<'a>(
    events: impl IntoIterator<Item = &'a MidiFileEvent>,
    zone: (u32, u32),
    at: impl Fn(u32) -> u32,
) -> Result<Imported> {
    let (master, size) = zone;
    let mut part = Imported {
        program: None,
        length: 0,
        notes: vec![],
        curves: vec![],
        controls: vec![],
    };
    let mut active = [None::<usize>; 17];
    let mut state: [Point; 17] = std::array::from_fn(|_| Point {
        tick: 0,
        bend_cents: 0,
        pressure: 0,
        slide: 64,
    });
    let mut selector = [[127, 127]; 17];
    let mut ranges = [48; 17];
    for e in events {
        let Some(ch) = e.channel else { continue };
        ensure(
            (1..=16).contains(&ch) && ch.abs_diff(master) <= size,
            "MPE 单轨包含其他区域的事件，请分轨导入",
        )?;
        let tick = at(e.tick);
        let i = ch as usize;
        if e.kind == "control" && matches!(e.value, 6 | 38 | 96..=101) {
            let r = &mut selector[i];
            match e.value {
                101 => r[0] = e.extra,
                100 => r[1] = e.extra,
                6 if *r == [0, 6] => ensure(
                    ch == master && tick == 0 && e.extra == size,
                    "不支持在演奏中切换 MPE 区域",
                )?,
                6 if *r == [0, 0] && tick == 0 && ch != master && e.extra <= 48 => {
                    ranges[i] = e.extra
                }
                6 if *r == [0, 0] && tick == 0 && ch == master && e.extra == 2 => (),
                38 if e.extra == 0 => (),
                _ => return Err("MPE 区域包含暂不支持的参数配置".into()),
            }
            continue;
        }
        if ch == master {
            let (controller, value) = match e.kind.as_str() {
                "control" if e.value < 120 => (MidiController::Cc(e.value as u8), e.extra),
                "control" => continue,
                "pitch_bend" => (MidiController::PitchBend, e.value),
                "program" => {
                    part.program.get_or_insert(e.value);
                    (MidiController::Program, e.value)
                }
                _ => return Err("MPE 主通道含无法无损转换的消息".into()),
            };
            part.controls.push(MidiControlEvent {
                tick,
                controller,
                value,
            });
            part.length = part.length.max(tick.saturating_add(1));
            continue;
        }
        let p = &mut state[i];
        match e.kind.as_str() {
            "note_on" if e.extra > 0 => {
                ensure(active[i].is_none(), "MPE 同一成员通道同时按下多音")?;
                active[i] = Some(part.notes.len());
                part.notes.push(Note {
                    id: 0,
                    start: tick,
                    length: 0,
                    velocity: e.extra,
                    pitch: e.value,
                });
                part.curves.push(Expression {
                    lift: 0,
                    points: vec![p.clone()],
                });
                continue;
            }
            "note_off" | "note_on" => {
                let n = active[i].take().ok_or("MPE 释放事件缺少对应起音")?;
                let note = &mut part.notes[n];
                ensure(
                    e.value == note.pitch && tick > note.start,
                    "MPE 释放与起音不匹配",
                )?;
                note.length = tick - note.start;
                let curve = &mut part.curves[n];
                curve.lift = e.extra as u8;
                curve.points.retain(|p| p.tick < note.length);
                part.length = part.length.max(tick);
                continue;
            }
            "control" if e.value == 74 => p.slide = e.extra as u8,
            "pressure" => p.pressure = e.value as u8,
            "pitch_bend" => {
                p.bend_cents = ((e.value as f64 - 8192.) * ranges[i] as f64 * 100.
                    / if e.value > 8192 { 8191. } else { 8192. })
                .round() as i32
            }
            _ => return Err("MPE 成员通道含未支持的控制消息".into()),
        }
        if let Some(n) = active[i] {
            let points = &mut part.curves[n].points;
            let value = Point {
                tick: tick - part.notes[n].start,
                ..p.clone()
            };
            if points.last().is_some_and(|v| v.tick == value.tick) {
                points.pop();
            }
            points.push(value);
        }
    }
    ensure(
        active.iter().all(Option::is_none) && (!part.notes.is_empty() || !part.controls.is_empty()),
        "MPE 文件没有完整的起止事件",
    )?;
    Ok(part)
}
