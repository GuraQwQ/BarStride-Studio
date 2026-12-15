//! A13 的固定语法树。程序只能枚举工程对象，不能调用宿主函数或指定路径。
use super::{
    AutomationPoint, Candidate, Change, MidiControlPoint, MidiController, Note, NoteEdit, ParamRef,
    ParamTarget, Sandbox, Song, Workbench, batch::BatchScope,
};
use crate::{
    project::{Result, ensure},
    studio::{
        agent_evidence::ReadEvidence,
        candidate::WriteScope,
        resource::{EvidenceRef, ReadScope},
        session::StudioSession,
        tool_contract::{self, budget, fault, version_id},
    },
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    hash::{BuildHasher, RandomState},
    time::{Duration, Instant},
};

pub const SOURCE: usize = 32768;
const STEPS: usize = 32;
const OBJECTS: usize = 16384;
pub(in crate::studio) const EDITS: usize = 2048;
const OUTPUT: usize = 512 * 1024;
const CPU: Duration = Duration::from_millis(1500);
const TTL: Duration = Duration::from_secs(120);

pub fn limits() -> Value {
    json!({"version":1,"script_bytes":SOURCE,"steps":STEPS,"objects":OBJECTS,"edits":EDITS,
 "result_bytes":OUTPUT,"execution_ms":CPU.as_millis(),"expires_in_seconds":TTL.as_secs(),
 "group_size":128,"renders":0,"analysis_calls":0})
}

#[derive(Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Scope {
    Project,
    Selection { target: BatchScope },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    Audio,
    Read,
    Transform,
    Delete,
    Generate,
    Cc,
    Mix,
    Ramp,
    Asset,
}

#[derive(Clone, Copy, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Query,
    Validate,
    DryRun,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Program {
    version: u8,
    seed: u32,
    #[schemars(length(min = 1, max = 32))]
    steps: Vec<Step>,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Step {
    AudioSelect { query: crate::studio::audio_index::Query },
    AudioPlan { plan: super::AudioPlan },
    Select {
        source: Selection,
    },
    Transform {
        source: Selection,
        transpose: Option<i16>,
        shift: Option<i32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        length_percent: Option<u16>,
        #[serde(skip_serializing_if = "Option::is_none")]
        legato_ticks: Option<i32>,
        quantize: Option<u32>,
        velocity_delta: Option<i16>,
        velocity_curve: Option<[u8; 2]>,
        jitter_ticks: Option<u16>,
        jitter_velocity: Option<u8>,
    },
    Delete {
        source: Selection,
    },
    Generate {
        clip: u32,
        start: u32,
        interval: u32,
        count: u16,
        length: u32,
        pitches: Vec<u8>,
        velocity: u8,
    },
    Phrase {
        clip: u32,
        start: u32,
        #[schemars(range(min = 1, max = 128))]
        repeat: u8,
        velocity: u8,
        events: Vec<Event>,
        fill: Option<Vec<Event>>,
        swing: Option<u16>,
        jitter_velocity: Option<u8>,
        pitch_range: Option<[u8; 2]>,
    },
    Cc {
        clip: u32,
        controller: MidiController,
        start: u32,
        end: u32,
        from: u16,
        to: u16,
        points: u8,
    },
    Mix {
        track: u32,
        db: Option<i32>,
        pan: Option<i32>,
    },
    Ramp {
        track: u32,
        target: Lane,
        start: u32,
        end: u32,
        from: u32,
        to: u32,
        points: u16,
    },
    Asset {
        id: String,
    },
}
#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Lane {
    Volume,
    Pan,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Selection {
    clip: u32,
    start: Option<u32>,
    end: Option<u32>,
    pitch: Option<u8>,
    velocity: Option<[u8; 2]>,
    ids: Option<Vec<u32>>,
    limit: Option<u16>,
    order: Option<Order>,
}
#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Order {
    Time,
    Pitch,
    Velocity,
}

fn allowed(ok: bool) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(fault(
            "OUT_OF_SCOPE",
            "request_scope",
            "脚本动作或对象超出授权范围",
        ))
    }
}
fn stale() -> Box<dyn std::error::Error> {
    fault(
        "STALE_CONTEXT",
        "authorize_music_script",
        "脚本授权或预演已失效，请重新授权并预演",
    )
}
fn digest(value: &(impl Serialize + ?Sized)) -> Result<String> {
    Ok(version_id(
        "script",
        &Sha256::digest(serde_json::to_vec(value)?),
    ))
}
fn nonce() -> String {
    let state = RandomState::new();
    format!("{:016x}{:016x}", state.hash_one(0u32), state.hash_one(1u32))
}

struct Policy {
    scope: Option<WriteScope>,
    allow: Vec<Access>,
    assets: Vec<String>,
    expires: Instant,
}
impl Policy {
    fn check(&self, step: &Step, song: &Song, mode: Mode) -> Result<()> {
        let (access, clip, track) = match step {
            Step::AudioSelect { query } => {
                let ids=query.clips.as_ref().ok_or("音频检索需指定 clips")?;
                for id in ids {
                    let (owner,c)=song.audio_clip(*id).ok_or("找不到音频片段")?;
                    if let Some(scope)=&self.scope {
                        allowed(scope.track.is_none_or(|t|t==owner.id) && scope.clip.is_none_or(|x|x==*id)
                            && scope.notes.is_empty() && scope.range.as_ref().is_none_or(|r|
                            c.start>=r.start && c.start+c.length(&song.timing()) as u32<=r.end))?;
                    }
                }
                (Access::Read,None,None)
            }
            Step::AudioPlan { .. } => (Access::Audio,None,None),
            Step::Asset { id } => {
                allowed(self.assets.contains(id))?;
                (Access::Asset, None, None)
            }
            Step::Select { source } => (Access::Read, Some(source.clip), None),
            Step::Transform {
                source,
                quantize,
                velocity_curve,
                jitter_velocity,
                ..
            } => {
                ensure(
                    quantize.is_none_or(|q| q > 0)
                        && velocity_curve.is_none_or(|v| v.iter().all(|n| (1..=127).contains(n)))
                        && jitter_velocity.is_none_or(|v| v <= 127),
                    "量化步长或力度参数无效",
                )?;
                (Access::Transform, Some(source.clip), None)
            }
            Step::Delete { source } => (Access::Delete, Some(source.clip), None),
            Step::Generate { clip, .. } | Step::Phrase { clip, .. } => {
                (Access::Generate, Some(*clip), None)
            }
            Step::Cc { clip, .. } => (Access::Cc, Some(*clip), None),
            Step::Mix { track, db, pan } => {
                ensure(db.is_some() || pan.is_some(), "请指定音量或声像")?;
                (Access::Mix, None, Some(*track))
            }
            Step::Ramp { track, .. } => (Access::Ramp, None, Some(*track)),
        };
        allowed(
            self.allow.contains(&access)
                && (mode != Mode::Query || matches!(access, Access::Read | Access::Asset)),
        )?;
        if let Some(clip) = clip {
            let (owner, c) = song.clip(clip).ok_or("找不到脚本目标片段")?;
            if let Some(scope) = &self.scope {
                allowed(
                    scope.track.is_none_or(|id| id == owner.id)
                        && scope.clip.is_none_or(|id| id == clip)
                        && (!matches!(access, Access::Generate | Access::Cc)
                            || scope.notes.is_empty()),
                )?;
                if let Some(w) = &scope.range {
                    allowed(
                        c.start < w.end && c.start.saturating_add(song.pattern(c).length) > w.start,
                    )?;
                }
            }
            if access != Access::Read && song.clip_agent_locked(clip) {
                return Err(fault("LOCKED_OBJECT", "inspect_song", "目标片段已锁定"));
            }
        }
        if let Some(track) = track {
            ensure(
                song.tracks.iter().any(|t| t.id == track),
                "找不到脚本目标轨道",
            )?;
            if let Some(scope) = &self.scope {
                allowed(
                    scope.track.is_none_or(|id| id == track)
                        && scope.clip.is_none()
                        && scope.notes.is_empty()
                        && scope.range.is_none(),
                )?;
            }
        }
        Ok(())
    }
}

// 固定算法，避免平台或依赖更新改变同种子回放结果。
fn random(state: &mut u32, radius: u32) -> i64 {
    *state = state.wrapping_mul(1664525).wrapping_add(1013904223);
    i64::from((u64::from(*state) * (2 * u64::from(radius) + 1) >> 32) as u32) - i64::from(radius)
}
fn interpolate(a: u32, b: u32, index: usize, count: usize) -> u32 {
    let n = count.saturating_sub(1).max(1) as u64;
    ((u64::from(a) * (n - index as u64) + u64::from(b) * index as u64 + n / 2) / n) as u32
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Event {
    ticks: u32,
    pitches: Vec<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    length: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    velocity: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    inversion: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    approach_to: Option<u8>,
}

// 每个循环模板只编译一遍。摇摆只移动等长格之间的分界，不累积时间偏移。
fn phrase_cycle(
    events: &[Event],
    swing: u32,
    velocity: u8,
    [low, high]: [u8; 2],
) -> Result<(u32, Vec<Note>)> {
    let mut notes = Vec::new();
    let mut start = 0u32;
    let range = u32::from(low)..=u32::from(high);
    for (i, event) in events.iter().enumerate() {
        let mut ticks = event.ticks;
        ensure(ticks > 0, "乐句格长必须为正数")?;
        if events.get(i ^ 1).is_some_and(|other| other.ticks == ticks) {
            ensure(swing < ticks, "摇摆延迟必须小于格长")?;
            ticks = if i % 2 == 0 {
                ticks.checked_add(swing).ok_or("格长溢出")?
            } else {
                ticks - swing
            };
        }
        let end = start.checked_add(ticks).ok_or("乐句长度溢出")?;
        let pitches = &event.pitches;
        if pitches.is_empty() {
            ensure(
                event.length.is_none()
                    && event.velocity.is_none()
                    && event.inversion.is_none()
                    && event.approach_to.is_none(),
                "休止格只需 ticks 与空 pitches",
            )?;
            start = end;
            continue;
        }
        let length = event.length.unwrap_or(ticks);
        let velocity = event.velocity.unwrap_or(velocity);
        let inversion = usize::from(event.inversion.unwrap_or(0));
        ensure(
            (1..=ticks).contains(&length) && (1..=127).contains(&velocity),
            "音符时值或力度无效",
        )?;
        ensure(
            inversion < pitches.len() && pitches.windows(2).all(|w| w[0] < w[1]),
            "音高须严格升序，转位数须小于音数",
        )?;
        let note = |pitch, start, length| Note {
            id: 0,
            start,
            length,
            pitch,
            velocity: velocity.into(),
        };
        if let Some(target) = event.approach_to {
            let source = u32::from(pitches[0]);
            let target = u32::from(target);
            ensure(
                pitches.len() == 1
                    && event.length.is_none()
                    && ticks >= 2
                    && range.contains(&source)
                    && range.contains(&target),
                "低音衔接需音域内单音、目标音和至少两 tick，不指定 length",
            )?;
            let approach = [target.checked_sub(1), Some(target + 1)]
                .into_iter()
                .flatten()
                .filter(|p| range.contains(p))
                .min_by_key(|p| p.abs_diff(source))
                .ok_or("音域内没有可用的趋近音")?;
            if approach == source {
                notes.push(note(source, start, ticks));
            } else {
                notes.push(note(source, start, ticks / 2));
                notes.push(note(approach, start + ticks / 2, ticks - ticks / 2));
            }
        } else {
            let mut last = None;
            for i in inversion..inversion + pitches.len() {
                let pitch =
                    u32::from(pitches[i % pitches.len()]) + if i >= pitches.len() { 12 } else { 0 };
                ensure(
                    range.contains(&pitch) && last.is_none_or(|p| p < pitch),
                    "转位后音高超出音域或声部交叉",
                )?;
                notes.push(note(pitch, start, length));
                last = Some(pitch);
            }
        }
        start = end;
    }
    ensure(start > 0, "乐句事件不能为空")?;
    Ok((start, notes))
}

struct Plan {
    titles: std::collections::BTreeMap<usize,String>,
    commands: Vec<(usize, Vec<Change>)>,
    reads: Vec<EvidenceRef>,
    rows: Vec<Value>,
    seen: usize,
    edits: usize,
    random: u32,
}
impl Plan {
    // 读取依赖绑定正式基线，父候选由版本和组依赖约束。
    fn read(&mut self, song: &Song, scope: ReadScope) -> Result<()> {
        let r = scope.capture(song)?;
        if !self.reads.contains(&r) {
            self.reads.push(r);
        }
        Ok(())
    }
    fn charge(&mut self, n: usize) -> Result<()> {
        budget("script_edits", self.edits, n, EDITS)?;
        self.edits += n;
        Ok(())
    }
    fn clip_window(
        &mut self,
        song: &Song,
        base: &Song,
        scope: Option<&WriteScope>,
        clip: u32,
        start: u32,
        end: u32,
    ) -> Result<()> {
        let (_, c) = song.clip(clip).ok_or("找不到 MIDI 片段")?;
        let pattern = song.pattern(c);
        ensure(start < end && end <= pattern.length, "写入范围超出片段")?;
        if let Some(r) = scope.and_then(|s| s.range.as_ref()) {
            allowed(c.start + start >= r.start && c.start + end <= r.end)?;
        }
        let n = pattern.notes.len() + pattern.midi_controls.len();
        budget("script_objects", self.seen, n, OBJECTS)?;
        self.seen += n;
        self.read(base, ReadScope::Clip { clip, start, end })
    }
    fn compile(
        &mut self,
        song: &Song,
        wb: &Workbench,
        scope: Option<&WriteScope>,
        step: &Step,
        index: usize,
    ) -> Result<()> {
        let base=&wb.project;
        let mut changes = Vec::new();
        match step {
            Step::AudioSelect { query } => {
                // 脚本只能读预先建立的索引，不能启动分析或渲染。
                let result=query.search(wb,song,true)?;
                let n=result["total"].as_u64().unwrap_or_default() as usize;
                budget("script_objects",self.seen,n,OBJECTS)?;
                self.seen+=n;
                self.rows.push(json!({"step":index,"audio":result}));
                self.read(base,ReadScope::Assets)?;
            }
            Step::AudioPlan { plan } => {
                ensure(self.commands.is_empty(),"每份脚本请将音频编排合为一个计划，放在其他写操作之前")?;
                for part in plan.compile(song,tool_contract::MAX_BATCH)? {
                    self.charge(part.changes.len())?;
                    self.titles.insert(self.commands.len(),part.title);
                    self.commands.push((index,part.changes));
                }
                self.read(base,ReadScope::Assets)?;
                return Ok(());
            }
            Step::Select { source } | Step::Transform { source, .. } | Step::Delete { source } => {
                let clip = source.clip;
                let (_, c) = song.clip(clip).ok_or("找不到 MIDI 片段")?;
                let pattern = song.pattern(c);
                budget("script_objects", self.seen, pattern.notes.len(), OBJECTS)?;
                self.seen += pattern.notes.len();
                let window = scope.and_then(|s| s.range.as_ref());
                let lo = window.map_or(0, |r| r.start.saturating_sub(c.start));
                let hi = window.map_or(pattern.length, |r| {
                    r.end.saturating_sub(c.start).min(pattern.length)
                });
                let start = source.start.unwrap_or(lo);
                let end = source.end.unwrap_or(hi);
                allowed(start >= lo && end <= hi && start < end)?;
                let [v1, v2] = source.velocity.unwrap_or([1, 127]);
                let limit = usize::from(source.limit.unwrap_or(EDITS as u16));
                ensure(
                    v1 > 0
                        && v1 <= v2
                        && v2 <= 127
                        && source.pitch.is_none_or(|p| p <= 127)
                        && (1..=EDITS).contains(&limit),
                    "音高、力度、数量或区间无效",
                )?;
                let ids = source
                    .ids
                    .as_ref()
                    .map(|v| v.iter().copied().collect::<BTreeSet<_>>());
                let selected = scope
                    .map(|s| s.notes.iter().copied().collect::<BTreeSet<_>>())
                    .unwrap_or_default();
                let mut notes: Vec<_> = pattern
                    .notes
                    .iter()
                    .copied()
                    .filter(|n| {
                        n.start >= start
                            && n.start + n.length <= end
                            && source.pitch.is_none_or(|p| u32::from(p) == n.pitch)
                            && (u32::from(v1)..=u32::from(v2)).contains(&n.velocity)
                            && ids.as_ref().is_none_or(|set| set.contains(&n.id))
                            && (selected.is_empty() || selected.contains(&n.id))
                    })
                    .collect();
                if let Some(ids) = &source.ids {
                    allowed(!ids.is_empty() && ids.len() == notes.len())?;
                }
                notes.sort_unstable_by_key(|n| match source.order {
                    Some(Order::Velocity) => (n.velocity, n.start, n.id),
                    Some(Order::Pitch) => (n.pitch, n.start, n.id),
                    _ => (n.start, n.pitch, n.id),
                });
                if source.limit.is_none() {
                    budget("script_selection", 0, notes.len(), limit)?;
                }
                notes.truncate(limit);
                self.read(base, ReadScope::Clip { clip, start, end })?;
                let count = notes.len();
                if matches!(step, Step::Select { .. }) {
                    self.rows.push(json!({"step":index,"clip":clip,"count":count,"notes":notes.iter().take(128).collect::<Vec<_>>(),"truncated":count>128}));
                    return Ok(());
                }
                self.charge(count)?;
                if let Step::Transform {
                    length_percent,
                    legato_ticks,
                    ..
                } = step
                {
                    ensure(
                        length_percent.is_none_or(|n| (10..=200).contains(&n)),
                        "时值比例须为 10–200",
                    )?;
                    if legato_ticks.is_some() {
                        ensure(
                            length_percent.is_none()
                                && notes.windows(2).all(|p| p[0].start < p[1].start),
                            "连奏请按时间选择单声部，且不同时缩放时值",
                        )?;
                    }
                }
                for (i, before) in notes.iter().copied().enumerate() {
                    if let Step::Transform {
                        transpose,
                        shift,
                        length_percent,
                        legato_ticks,
                        quantize,
                        velocity_delta,
                        velocity_curve,
                        jitter_ticks,
                        jitter_velocity,
                        ..
                    } = step
                    {
                        let mut tick = i64::from(before.start);
                        if let Some(q) = quantize {
                            let q = i64::from(*q);
                            tick = (tick + q / 2) / q * q;
                        }
                        tick += i64::from(shift.unwrap_or(0))
                            + random(&mut self.random, u32::from(jitter_ticks.unwrap_or(0)));
                        let pitch = i64::from(before.pitch) + i64::from(transpose.unwrap_or(0));
                        let velocity = velocity_curve.map_or(before.velocity, |[a, b]| {
                            interpolate(a.into(), b.into(), i, count)
                        });
                        let velocity = i64::from(velocity)
                            + i64::from(velocity_delta.unwrap_or(0))
                            + random(&mut self.random, u32::from(jitter_velocity.unwrap_or(0)));
                        ensure((0..=127).contains(&pitch), "移调超出 MIDI 音高范围")?;
                        let mut length = ((i64::from(before.length)
                            * i64::from(length_percent.unwrap_or(100))
                            + 50)
                            / 100)
                            .max(1);
                        if let (Some(overlap), Some(next)) = (legato_ticks, notes.get(i + 1)) {
                            ensure(
                                quantize.is_none() && jitter_ticks.is_none(),
                                "连奏请与起音量化或抖动分开执行",
                            )?;
                            length = i64::from(next.start - before.start) + i64::from(*overlap);
                            ensure(length > 0, "留白超过音符间隔")?;
                        }
                        allowed(tick >= i64::from(lo) && tick + length <= i64::from(hi))?;
                        let after = Note {
                            length: length as u32,
                            pitch: pitch as u32,
                            start: tick as u32,
                            velocity: velocity.clamp(1, 127) as u32,
                            ..before
                        };
                        if before != after {
                            changes.push(Change::EditNote(NoteEdit {
                                clip,
                                before,
                                after,
                            }));
                        }
                    } else {
                        changes.push(Change::DeleteNote { clip, note: before });
                    }
                }
            }
            Step::Generate {
                clip,
                start,
                interval,
                count,
                length,
                pitches,
                velocity,
            } => {
                ensure(
                    *count > 0
                        && *interval > 0
                        && *length > 0
                        && !pitches.is_empty()
                        && pitches.iter().all(|p| *p <= 127)
                        && (1..=127).contains(velocity),
                    "生成音符参数无效",
                )?;
                self.charge(usize::from(*count) * pitches.len())?;
                let (_, c) = song.clip(*clip).ok_or("找不到 MIDI 片段")?;
                let end = u64::from(*start)
                    + u64::from(*interval) * u64::from(*count - 1)
                    + u64::from(*length);
                ensure(end <= u64::from(song.pattern(c).length), "生成音符超出片段")?;
                if let Some(r) = scope.and_then(|s| s.range.as_ref()) {
                    allowed(
                        c.start + *start >= r.start && u64::from(c.start) + end <= u64::from(r.end),
                    )?;
                }
                self.read(
                    base,
                    ReadScope::Clip {
                        clip: *clip,
                        start: *start,
                        end: end as u32,
                    },
                )?;
                for i in 0..u32::from(*count) {
                    for pitch in pitches {
                        changes.push(Change::InsertNote {
                            clip: *clip,
                            note: Note {
                                id: 0,
                                start: *start + i * interval,
                                pitch: (*pitch).into(),
                                velocity: (*velocity).into(),
                                length: *length,
                            },
                        });
                    }
                }
            }
            Step::Phrase {
                clip,
                start,
                repeat,
                velocity,
                events,
                fill,
                swing,
                jitter_velocity,
                pitch_range,
            } => {
                let repeat = usize::from(*repeat);
                let jitter = jitter_velocity.unwrap_or(0);
                let range = pitch_range.unwrap_or([0, 127]);
                ensure(
                    (1..=128).contains(&repeat)
                        && (1..=127).contains(velocity)
                        && jitter <= 127
                        && range[0] <= range[1]
                        && range[1] <= 127,
                    "乐句重复次数、力度或音域无效",
                )?;
                let cycle = |events: &[Event]| {
                    phrase_cycle(events, swing.unwrap_or(0).into(), *velocity, range)
                };
                let (ticks, notes) = cycle(events)?;
                let fill = fill.as_deref().map(cycle).transpose()?;
                ensure(
                    fill.as_ref().is_none_or(|f| f.0 == ticks),
                    "尾奏必须与乐句等长",
                )?;
                let last = fill.as_ref().map_or(&notes, |f| &f.1);
                let count = notes.len() * (repeat - 1) + last.len();
                ensure(count > 0, "乐句没有可写入的音符")?;
                self.charge(count)?;
                let end = ticks
                    .checked_mul(repeat as u32)
                    .and_then(|len| start.checked_add(len))
                    .ok_or("重复乐句长度溢出")?;
                self.clip_window(song, base, scope, *clip, *start, end)?;
                let (_, c) = song.clip(*clip).ok_or("找不到 MIDI 片段")?;
                let existing = &song.pattern(c).notes;
                for i in 0..repeat {
                    let bar = if i + 1 == repeat { last } else { &notes };
                    for mut note in bar.iter().copied() {
                        note.start += start + i as u32 * ticks;
                        ensure(
                            !existing.iter().any(|n| overlap(n, &note)),
                            "乐句与片段中已有同音重叠",
                        )?;
                        if jitter > 0 {
                            note.velocity = (i64::from(note.velocity)
                                + random(&mut self.random, jitter.into()))
                            .clamp(1, 127) as u32;
                        }
                        changes.push(Change::InsertNote { clip: *clip, note });
                    }
                }
                self.rows
                    .push(json!({"step":index,"clip":clip,"start":start,"end":end,"count":count}));
            }
            Step::Cc {
                clip,
                controller,
                start,
                end,
                from,
                to,
                points,
            } => {
                let count = usize::from(*points);
                ensure(
                    (2..=128).contains(&count) && end.saturating_sub(*start) >= u32::from(*points),
                    "控制器区间过短或点数无效",
                )?;
                self.charge(count)?;
                self.clip_window(song, base, scope, *clip, *start, *end)?;
                let points: Vec<_> = (0..count)
                    .map(|i| MidiControlPoint {
                        tick: interpolate(*start, end - 1, i, count),
                        value: interpolate((*from).into(), (*to).into(), i, count),
                    })
                    .collect();
                let range = *start..*end;
                let (_, c) = song.clip(*clip).ok_or("找不到 MIDI 片段")?;
                let old = song
                    .pattern(c)
                    .midi_controls
                    .iter()
                    .filter(|e| e.controller == *controller && range.contains(&e.tick))
                    .map(|e| MidiControlPoint {
                        tick: e.tick,
                        value: e.value,
                    });
                if !old.eq(points.iter().copied()) {
                    changes.push(Change::ReplaceMidiControlRange {
                        clip: *clip,
                        controller: *controller,
                        range,
                        points,
                    });
                }
                self.rows.push(json!({"step":index,"clip":clip,"controller":controller,"start":start,"end":end,"points":count}));
            }
            Step::Mix { track, db, pan } => {
                let before = song
                    .tracks
                    .iter()
                    .find(|t| t.id == *track)
                    .ok_or("找不到轨道")?
                    .mix;
                let mix = super::Mix {
                    db: db.unwrap_or(before.db),
                    pan: pan.unwrap_or(before.pan),
                    ..before
                };
                self.charge(1)?;
                self.read(base, ReadScope::Track { track: *track })?;
                self.rows
                    .push(json!({"step":index,"track":track,"before":before,"after":mix}));
                if mix != before {
                    changes.push(Change::Mix { track: *track, mix });
                }
            }
            Step::Ramp {
                track,
                target,
                start,
                end,
                from,
                to,
                points,
            } => {
                let count = usize::from(*points);
                ensure(
                    (2..=128).contains(&count)
                        && end > start
                        && end - start >= u32::from(*points) - 1
                        && *from <= 1_000_000
                        && *to <= 1_000_000,
                    "自动化范围或点数不合法",
                )?;
                self.charge(count)?;
                self.read(base, ReadScope::Track { track: *track })?;
                let target = match target {
                    Lane::Volume => ParamTarget::Volume,
                    Lane::Pan => ParamTarget::Pan,
                };
                let points = (0..count)
                    .map(|i| AutomationPoint {
                        tick: interpolate(*start, *end, i, count),
                        value: interpolate(*from, *to, i, count),
                        curve: Default::default(),
                        bend: 50,
                    })
                    .collect();
                changes.push(
                    ParamRef {
                        track: *track,
                        target,
                    }
                    .change(points),
                );
            }
            Step::Asset { id } => {
                let asset = song
                    .assets
                    .iter()
                    .find(|a| a.id() == id)
                    .ok_or("未找到素材")?;
                self.rows
                    .push(json!({"step":index,"id":id,"ready":asset.ready()}));
                self.read(base, ReadScope::Assets)?;
            }
        }
        for chunk in changes.chunks(128) {
            self.commands.push((index, chunk.to_vec()));
        }
        Ok(())
    }
}

// 预演只保存经过验证的候选，不在暂存时二次执行随机操作。
pub(super) struct Preview {
    candidate: Candidate,
    report: Value,
    audit: Value,
    expires: Instant,
    parent: String,
}

pub(in crate::studio) struct Job {
    program: Program,
    mode: Mode,
    plan: Plan,
    scope: Option<WriteScope>,
    expires: Instant,
    staged: Song,
    candidate: Candidate,
    initial: usize,
    spent: Duration,
    parent: String,
    summary: Vec<Value>,
}

fn measured_size(value: &impl Serialize) -> Result<usize> {
    struct Size(usize);
    impl std::io::Write for Size {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0 = self.0.saturating_add(buf.len());
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut size = Size(0);
    serde_json::to_writer(&mut size, value)?;
    Ok(size.0)
}

fn overlap(a: &Note, b: &Note) -> bool {
    a.pitch == b.pitch && a.start < b.start + b.length && b.start < a.start + a.length
}

impl Job {
    fn new(
        wb: &Workbench,
        program: Program,
        mode: Mode,
        policy: &Policy,
        prior: &[super::CandidateGroup],
    ) -> Result<Self> {
        let now = Instant::now();
        ensure(program.version == 1, "仅支持音乐脚本版本 1")?;
        ensure(!program.steps.is_empty(), "请提供脚本步骤")?;
        budget("script_steps", 0, program.steps.len(), STEPS)?;
        budget("script_bytes", 0, measured_size(&program)?, SOURCE)?;
        if now >= policy.expires {
            return Err(stale());
        }
        for (i, step) in program.steps.iter().enumerate() {
            policy
                .check(step, &wb.project, mode)
                .map_err(|e| tool_contract::at_step(i + 1, e))?;
        }
        // 限制工作副本和整轨依赖的数量，避免在大型工程上随组数放大。
        let size = measured_size(&wb.project)?;
        let wide = program
            .steps
            .iter()
            .filter(|s| matches!(s, Step::Ramp { .. } | Step::Cc { .. }))
            .count();
        budget(
            "script_projection_bytes",
            0,
            size.saturating_mul(3 + wide),
            32 * 1024 * 1024,
        )?;
        budget(
            "script_prior_bytes",
            0,
            measured_size(&prior)?,
            16 * 1024 * 1024,
        )?;
        let candidate = Candidate {
            groups: prior.to_vec(),
        };
        let staged = if prior.is_empty() {
            wb.project.clone()
        } else {
            wb.candidate_preview(&candidate)?
        };
        let mut plan = Plan {
            titles: Default::default(),
            random: program.seed,
            commands: vec![],
            reads: vec![],
            rows: vec![],
            seen: 0,
            edits: 0,
        };
        let mut touched = BTreeSet::new();
        let mut writes = Vec::new();
        let mut controls = Vec::new();
        for (i, step) in program.steps.iter().enumerate() {
            let offset = plan.commands.len();
            plan.compile(&staged, wb, policy.scope.as_ref(), step, i + 1)
                .map_err(|e| tool_contract::at_step(i + 1, e))?;
            if let Step::Cc {
                clip,
                controller,
                start,
                end,
                ..
            } = *step
            {
                ensure(
                    !controls.iter().any(|&(id, lane, a, b)| {
                        id == clip && lane == controller && a < end && start < b
                    }),
                    "同一控制器不能重复写入重叠区间",
                )
                .map_err(|e| tool_contract::at_step(i + 1, e))?;
                controls.push((clip, controller, start, end));
            }
            let phrase = matches!(step, Step::Phrase { .. });
            for (_, changes) in &plan.commands[offset..] {
                for change in changes {
                    let note = match change {
                        Change::InsertNote { clip, note } => Some((*clip, *note)),
                        Change::EditNote(edit) => Some((edit.clip, edit.after)),
                        _ => None,
                    };
                    if let Some((clip, note)) = note {
                        ensure(
                            !writes.iter().any(|&(id, ref n, other)| {
                                id == clip && (phrase || other) && overlap(n, &note)
                            }),
                            "脚本步骤与乐句生成了重叠的同音",
                        )
                        .map_err(|e| tool_contract::at_step(i + 1, e))?;
                        writes.push((clip, note, phrase));
                    }
                    let key = match change {
                        Change::EditNote(edit) => Some((edit.clip, edit.before.id, 0)),
                        Change::DeleteNote { clip, note } => Some((*clip, note.id, 0)),
                        Change::Mix { track, .. } => Some((0, *track, 0)),
                        Change::SetMixAutomation { track, lane } => Some((
                            0,
                            *track,
                            if lane.target == ParamTarget::Volume {
                                1
                            } else {
                                2
                            },
                        )),
                        _ => None,
                    };
                    if let Some(key) = key {
                        ensure(
                            touched.insert(key),
                            "同一音符或混音目标被重复改写，请合并变换",
                        )?;
                    }
                }
            }
            budget(
                "batch_groups",
                0,
                plan.commands.len(),
                wb.group_limits.batch,
            )?;
            budget(
                "script_execution_ms",
                0,
                now.elapsed().as_millis() as usize,
                CPU.as_millis() as usize,
            )?;
        }
        wb.group_limits.check(
            prior,
            plan.commands.len(),
            [plan.edits, measured_size(&plan.commands)?],
        )?;
        budget(
            "script_result_bytes",
            0,
            measured_size(&(&plan.commands, &plan.rows))?,
            OUTPUT,
        )?;
        budget("script_projection_bytes",0,size.saturating_mul(3+wide+plan.titles.len()),32*1024*1024)?;
        Ok(Self {
            program,
            mode,
            scope: policy.scope.clone(),
            expires: policy.expires,
            initial: prior.len(),
            parent: digest(&prior)?,
            candidate,
            plan,
            staged,
            spent: now.elapsed(),
            summary: vec![],
        })
    }

    pub(in crate::studio) fn tick(&mut self, wb: &Workbench) -> Result<bool> {
        if Instant::now() >= self.expires || self.staged.revision != wb.project.revision {
            return Err(stale());
        }
        let i = self.summary.len();
        if let Some((step, changes)) = self.plan.commands.get(i) {
            let now = Instant::now();
            let previous = self.candidate.groups.last().map(|g| g.id);
            let depends_on = if i > 0 {
                previous.into_iter().collect()
            } else {
                self.candidate
                    .groups
                    .iter()
                    .filter(|g| g.enabled)
                    .map(|g| g.id)
                    .collect()
            };
            let mut group = Workbench::build_group(
                &self.staged,
                super::PlannedGroup {
                    title: self.plan.titles.get(&i).cloned().unwrap_or_else(|| format!("音乐脚本 · 步骤 {} · 第 {} 组", step, i + 1)),
                    rationale: String::new(),
                    changes: changes.clone(),
                    depends_on,
                },
                self.candidate.groups.len() as u32 + 1,
            )
            .map_err(|e| tool_contract::at_step(*step, e))?;
            group.write_scope = self.scope.clone();
            Workbench::append_built_group(&mut self.staged, &mut self.candidate.groups, group)
                .map_err(|e| tool_contract::at_step(*step, e))?;
            let g = self.candidate.groups.last_mut().unwrap();
            if i == 0 {
                g.read_evidence
                    .extend(self.plan.reads.iter().cloned().map(ReadEvidence::Resource));
            }
            g.charge([0, 0]);
            self.summary
                .push(json!({"id":g.id,"step":step,"depends_on":g.depends_on,
            "operations":changes.len(),"impact":g.impact(&self.staged,None)}));
            self.spent += now.elapsed();
        }
        budget(
            "script_execution_ms",
            0,
            self.spent.as_millis() as usize,
            CPU.as_millis() as usize,
        )?;
        Ok(self.summary.len() == self.plan.commands.len())
    }

    fn finish(self, wb: &Workbench) -> Result<Preview> {
        let now = Instant::now();
        let revision = wb.project.revision;
        let new = &self.candidate.groups[self.initial..];
        wb.group_limits.check(&self.candidate.groups, 0, [0, 0])?;
        if !new.is_empty() {
            let verified = wb.candidate_preview(&self.candidate)?;
            wb.project.check_candidate_protection(&verified)?;
        }
        let script_hash = digest(&self.program)?;
        let change_set = digest(&(
            &script_hash,
            &self.parent,
            revision,
            &self.scope,
            &self.plan.reads,
            &self.plan.commands,
        ))?;
        let mut report = json!({"version":1,"mode":self.mode,"seed":self.program.seed,"script_hash":script_hash,
        "revision":revision,"change_set_id":change_set,"rows":self.plan.rows,"groups":self.summary,
        "read_set":self.plan.reads,"write_scope":self.scope,"preview_only":true,
        "cost":{"objects":self.plan.seen,"edits":self.plan.edits,"groups":new.len(),"renders":0}});
        let mut audit = Value::Null;
        if self.mode == Mode::DryRun && !new.is_empty() {
            report["preview_id"] = json!(nonce());
            report["changes"] = json!(self.plan.commands);
            audit = json!({"version":1,"program":self.program,"revision":revision,"script_hash":script_hash,
            "seed":self.program.seed,"change_set_id":change_set,"read_set":self.plan.reads,"write_scope":self.scope,
            "groups":self.summary,"cost":report["cost"]});
        }
        budget("script_result_bytes", 0, measured_size(&report)?, OUTPUT)?;
        budget(
            "script_execution_ms",
            0,
            (self.spent + now.elapsed()).as_millis() as usize,
            CPU.as_millis() as usize,
        )?;
        if Instant::now() >= self.expires {
            return Err(stale());
        }
        Ok(Preview {
            report,
            audit,
            candidate: self.candidate,
            parent: self.parent,
            expires: self.expires,
        })
    }
}

impl Preview {
    fn compact(&self) -> Value {
        let mut brief = serde_json::Map::new();
        for (key, value) in self.report.as_object().unwrap() {
            if key == "changes" {
                brief.insert(
                    "sample".into(),
                    json!(
                        value[0][1]
                            .as_array()
                            .unwrap()
                            .iter()
                            .take(6)
                            .collect::<Vec<_>>()
                    ),
                );
            } else {
                brief.insert(key.clone(), value.clone());
            }
        }
        Value::Object(brief)
    }

    fn verify(&self, id: &str, wb: &Workbench, prior: &[super::CandidateGroup]) -> Result<()> {
        if self.report["preview_id"] != id
            || self.audit.is_null()
            || Instant::now() >= self.expires
            || self.report["revision"] != wb.project.revision
            || self.parent != digest(&prior)?
        {
            return Err(stale());
        }
        budget(
            "batch_groups",
            0,
            self.candidate.groups.len() - prior.len(),
            wb.group_limits.batch,
        )?;
        wb.group_limits.check(&self.candidate.groups, 0, [0, 0])?;
        Ok(())
    }
}

pub(in crate::studio) struct Grant {
    token: String,
    replay: Option<String>,
    context: String,
    policy: Policy,
    job: Option<Job>,
    result: Option<Result<Preview>>,
}

impl StudioSession {
    pub fn authorize_music_script(
        &mut self,
        scope: Scope,
        actions: Vec<Access>,
        assets: Vec<String>,
        if_context: &str,
    ) -> Result<Value> {
        ensure(
            self.script.as_ref().is_none_or(|g| g.job.is_none()),
            "请先完成或取消当前脚本",
        )?;
        let context = self.context_id()?;
        if context != if_context {
            return Err(stale());
        }
        ensure(
            !actions.is_empty() && actions.len() <= 9 && assets.len() <= 32,
            "脚本授权列表无效",
        )?;
        let wb = &self.workbench;
        let scope = match scope {
            Scope::Project => None,
            Scope::Selection { target } => Some(target.resolve(&wb.project)?),
        };
        if let Some(existing) = wb
            .candidate
            .as_ref()
            .and_then(|c| c.groups.iter().find_map(|g| g.write_scope.as_ref()))
        {
            allowed(scope.as_ref() == Some(existing))?;
        }
        for id in &assets {
            allowed(wb.project.assets.iter().any(|a| a.id() == id))?;
        }
        let token = nonce();
        let reply = json!({"token":token,"revision":wb.project.revision,"scope":scope,"actions":actions,
        "expires_in_seconds":TTL.as_secs(),"limits":limits()});
        self.script = Some(Grant {
            token,
            replay: None,
            context,
            policy: Policy {
                scope,
                allow: actions,
                assets,
                expires: Instant::now() + TTL,
            },
            job: None,
            result: None,
        });
        Ok(reply)
    }

    fn script_access(&self, token: &str) -> Result<()> {
        let grant = self.script.as_ref().ok_or_else(stale)?;
        if grant.token != token
            || Instant::now() >= grant.policy.expires
            || grant.context != self.context_id()?
        {
            return Err(stale());
        }
        self.check_proposal_ready()
    }

    pub fn run_music_script(&mut self, token: &str, mode: Mode, script: Program) -> Result<Value> {
        self.script_access(token)?;
        let grant = self.script.as_mut().unwrap();
        ensure(grant.job.is_none(), "请先完成或取消当前脚本")?;
        grant.result = None;
        let wb = &self.workbench;
        let prior = wb
            .candidate
            .as_ref()
            .map_or(&[][..], |c| c.groups.as_slice());
        grant.job = Some(Job::new(wb, script, mode, &grant.policy, prior)?);
        Ok(json!({"running":true,"preview_only":true}))
    }

    pub(in crate::studio) fn advance_script(&mut self) {
        if self
            .script
            .as_ref()
            .is_some_and(|g| Instant::now() >= g.policy.expires)
        {
            self.script = None;
            return;
        }
        // 切换工程上下文后立即撤销重放，恢复相同分组也不能复用原凭证。
        if let Some(grant) = &self.script
            && grant.replay.is_some()
            && !grant.result.as_ref().is_some_and(Result::is_err)
            && self.script_access(&grant.token).is_err()
        {
            self.script = None;
            return;
        }
        let Some(grant) = self.script.as_mut() else {
            return;
        };
        let Some(mut job) = grant.job.take() else {
            return;
        };
        let wb = &self.workbench;
        match job.tick(wb) {
            Ok(false) => grant.job = Some(job),
            Ok(true) => {
                let offset = job.initial;
                grant.result = Some(job.finish(wb).and_then(|mut preview| {
                    if let Some(id) = &grant.replay {
                        if preview.report["change_set_id"] != *id || preview.audit.is_null() {
                            return Err(stale());
                        }
                        let current = wb
                            .candidate
                            .as_ref()
                            .map_or(&[][..], |c| c.groups.as_slice());
                        if current.len() != offset {
                            // 原候选还在时逐组比对，不覆盖用户的分组开关或后续改动。
                            let end = preview.candidate.groups.len();
                            if current.len() < end
                                || digest(&current[offset..end])?
                                    != digest(&preview.candidate.groups[offset..])?
                            {
                                return Err(fault(
                                    "STALE_CONTEXT",
                                    "inspect_candidate",
                                    "当前候选分组与原脚本不一致",
                                ));
                            }
                            preview.report.as_object_mut().unwrap().remove("preview_id");
                        }
                    }
                    Ok(preview)
                }));
            }
            Err(e) => grant.result = Some(Err(e)),
        }
    }

    pub fn poll_music_script(&mut self, token: &str, compact: bool) -> Result<Value> {
        self.script_access(token)?;
        let grant = self.script.as_mut().unwrap();
        if let Some(job) = &grant.job {
            return Ok(
                json!({"running":true,"completed_groups":job.summary.len(),"total_groups":job.plan.commands.len()}),
            );
        }
        if grant.result.as_ref().is_some_and(|r| r.is_err()) {
            return Err(grant.result.take().unwrap().err().unwrap());
        }
        let result = grant
            .result
            .as_ref()
            .ok_or("请先发起脚本预演")?
            .as_ref()
            .unwrap();
        let mut report = if compact {
            result.compact()
        } else {
            result.report.clone()
        };
        report["running"] = json!(false);
        Ok(report)
    }
    pub fn cancel_music_script(&mut self, token: &str) -> Result<Value> {
        if !self.script.as_ref().is_some_and(|g| g.token == token) {
            return Err(stale());
        }
        self.script = None;
        Ok(json!({"cancelled":true}))
    }

    pub fn propose_music_script(&mut self, token: &str, id: &str) -> Result<Value> {
        self.script_access(token)?;
        let grant = self.script.as_ref().unwrap();
        let preview = grant
            .result
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .ok_or_else(stale)?;
        let wb = &mut self.workbench;
        preview.verify(
            id,
            wb,
            wb.candidate
                .as_ref()
                .map_or(&[][..], |c| c.groups.as_slice()),
        )?;
        let version = wb.version_for_candidate(&preview.candidate)?;
        let replay = grant.replay.is_some();
        let preview = self.script.take().unwrap().result.unwrap()?;
        wb.stage_batch(preview.candidate)?;
        self.conversations.claim_candidate(wb, None)?;
        // 核对通过的重放引用已有记录，避免重复写盘和挤出其他脚本。
        let saved = if replay {
            Ok(())
        } else {
            let thread = self.conversations.active_mut();
            thread.record_script(preview.audit);
            thread.save()
        };
        Ok(
            json!({"revision":wb.project.revision,"candidate_version":version,"groups":preview.report["groups"],
        "change_set_id":preview.report["change_set_id"],"preview_only":true,
        "audit_saved":saved.is_ok(),"audit_error":saved.err().map(|e|e.to_string())}),
        )
    }
    pub(in crate::studio) fn replay_music_script(&mut self, id: &str) -> Result<()> {
        self.check_proposal_ready()?;
        ensure(
            self.script
                .as_ref()
                .is_none_or(|g| g.job.is_none() && g.replay.is_some()),
            "请先取消当前脚本授权或等待重放结束",
        )?;
        let record = self
            .conversations
            .active()
            .scripts()
            .iter()
            .rev()
            .find(|s| s["change_set_id"] == id)
            .ok_or_else(stale)?;
        let wb = &self.workbench;
        if record["revision"] != wb.project.revision {
            return Err(fault(
                "STALE_CONTEXT",
                "inspect_song",
                "工程修订已变化，请按当前工程重新预演",
            ));
        }
        let program: Program = serde_json::from_value(record["program"].clone())?;
        if record["script_hash"] != digest(&program)? || record["seed"] != program.seed {
            return Err(stale());
        }
        let offset = record["groups"][0]["id"]
            .as_u64()
            .and_then(|n| n.checked_sub(1))
            .ok_or_else(stale)?;
        let groups = wb
            .candidate
            .as_ref()
            .map_or(&[][..], |c| c.groups.as_slice());
        let prior = groups.get(..offset as usize).ok_or_else(|| {
            fault(
                "STALE_CONTEXT",
                "music_script_history",
                "缺少前置候选，请先按原顺序重放并暂存前面的脚本",
            )
        })?;
        let policy = Policy {
            scope: serde_json::from_value(record["write_scope"].clone())?,
            allow: vec![
                Access::Audio,
                Access::Read,
                Access::Transform,
                Access::Delete,
                Access::Generate,
                Access::Cc,
                Access::Mix,
                Access::Ramp,
                Access::Asset,
            ],
            assets: program
                .steps
                .iter()
                .filter_map(|s| match s {
                    Step::Asset { id } => Some(id.clone()),
                    _ => None,
                })
                .collect(),
            expires: Instant::now() + TTL,
        };
        let job = Job::new(wb, program, Mode::DryRun, &policy, prior)?;
        if record["read_set"] != serde_json::to_value(&job.plan.reads)? {
            return Err(fault(
                "STALE_CONTEXT",
                "inspect_resources",
                "脚本读取的素材或工程对象已变化",
            ));
        }
        self.script = Some(Grant {
            context: self.context_id()?,
            token: nonce(),
            replay: Some(id.to_owned()),
            policy,
            job: Some(job),
            result: None,
        });
        Ok(())
    }

    pub(in crate::studio) fn script_replay_view(&self) -> Value {
        let Some(grant) = &self.script else {
            return Value::Null;
        };
        let Some(id) = &grant.replay else {
            return Value::Null;
        };
        if self
            .conversations
            .active()
            .scripts()
            .iter()
            .all(|s| s["change_set_id"] != *id)
        {
            return Value::Null;
        }
        if let Some(job) = &grant.job {
            return json!({"change_set_id":id, "running":true,"completed_groups":job.summary.len(),
                "total_groups":job.plan.commands.len()});
        }
        match &grant.result {
            Some(Ok(p)) if self.script_access(&grant.token).is_ok() => {
                let mut view = p.compact();
                view.as_object_mut().unwrap().retain(|key, _| {
                    matches!(
                        key.as_str(),
                        "change_set_id" | "preview_id" | "sample" | "seed" | "cost" | "groups"
                    )
                });
                view["running"] = json!(false);
                view
            }
            Some(Err(e)) => json!({"change_set_id":id,"running":false,"error":e.to_string(),
                "error_info":tool_contract::error_info(e.as_ref())}),
            _ => Value::Null,
        }
    }

    pub(in crate::studio) fn cancel_script_replay(&mut self, id: &str) -> Result<()> {
        if self.script.as_ref().and_then(|g| g.replay.as_deref()) != Some(id) {
            return Err(stale());
        }
        self.script = None;
        Ok(())
    }

    pub(in crate::studio) fn stage_script_replay(&mut self, id: &str) -> Result<()> {
        let grant = self
            .script
            .as_ref()
            .filter(|g| g.replay.is_some())
            .ok_or_else(stale)?;
        let token = grant.token.clone();
        self.propose_music_script(&token, id)?;
        Ok(())
    }

    pub fn music_script_history(&self) -> Value {
        json!({"scripts": self.conversations.active().scripts()})
    }
}

// 制作工具只继承当前轮的选区、锁定与有效期，模型参数不能提升权限。
impl Sandbox {
    pub(in crate::studio) fn start_script(
        &mut self,
        wb: &Workbench,
        args: Value,
        editable: bool,
        expires: Instant,
    ) -> Result<Job> {
        self.count_call()?;
        self.preview = None;
        ensure(self.alternatives.is_empty(), "请先完成多方案审查")?;
        if self.base.revision != wb.project.revision {
            return Err(stale());
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Input {
            program: String,
        }
        let input: Input = serde_json::from_value(args)?;
        budget("script_bytes", 0, input.program.len(), SOURCE)?;
        let program: Program = serde_json::from_str(&input.program)?;
        let mut scope = self.write_scope.clone();
        if let Some(id) = self.section {
            let ticks = self.base.section(id)?.ticks(&self.base);
            let s = scope.get_or_insert(WriteScope {
                track: None,
                clip: None,
                range: None,
                notes: vec![],
            });
            let r = s.range.take().map_or(ticks.clone(), |r| {
                r.start.max(ticks.start)..r.end.min(ticks.end)
            });
            allowed(!r.is_empty())?;
            s.range = Some(r);
        }
        let mut allow = vec![Access::Read];
        if editable {
            allow.extend([
                Access::Audio,
                Access::Generate,
                Access::Cc,
                Access::Delete,
                Access::Transform,
                Access::Mix,
                Access::Ramp,
            ]);
        }
        let policy = Policy {
            scope,
            allow,
            expires,
            assets: vec![],
        };
        Job::new(
            wb,
            program,
            if editable { Mode::DryRun } else { Mode::Query },
            &policy,
            &self.groups,
        )
    }
    pub(in crate::studio) fn finish_script(&mut self, wb: &Workbench, job: Job) -> Result<Value> {
        let preview = job.finish(wb)?;
        let report = preview.compact();
        self.preview = Some(preview);
        Ok(report)
    }
    pub(super) fn propose_script(&mut self, wb: &Workbench, args: Value) -> Result<Value> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Confirm {
            preview_id: String,
        }
        let confirm: Confirm = serde_json::from_value(args)?;
        let p = self.preview.take().ok_or_else(stale)?;
        ensure(self.alternatives.is_empty(), "请先完成多方案审查")?;
        p.verify(&confirm.preview_id, wb, &self.groups)?;
        self.song = wb.candidate_preview(&p.candidate)?;
        self.groups = p.candidate.groups;
        self.script_records.push(p.audit);
        Ok(
            json!({"preview_only":true,"groups":p.report["groups"],"change_set_id":p.report["change_set_id"]}),
        )
    }
}
