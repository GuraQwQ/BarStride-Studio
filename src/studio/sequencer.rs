//! 步进参数只在写谱时展开。引擎、离线渲染和导出共用已确定的 MIDI。
use super::{Note, Result, Song, Track, Workbench, ensure};
use crate::studio::{
    candidate::CandidateEdit,
    song::{BuiltinInstrument, TrackKind},
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StepGrid {
    pub step: u32,
    #[serde(default)]
    pub swing: u32,
    #[serde(default)]
    pub seed: u32,
    #[schemars(length(max = 32))]
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Row {
    pitch: u32,
    cycle: u32,
    #[schemars(length(max = 64))]
    cells: Vec<Cell>,
}

fn hundred() -> u32 {
    100
}
fn one() -> u32 {
    1
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Cell {
    at: u32,
    velocity: u32,
    #[serde(default = "hundred")]
    probability: u32,
    #[serde(default = "one")]
    repeat: u32,
    #[serde(default)]
    shift: i32,
    #[serde(default = "hundred")]
    gate: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridBinding {
    pub grid: StepGrid,
    length: u32,
    // 保留原始步号、概率种子和跨切点的门长，区间使用初始网格的时间坐标。
    #[serde(default,skip_serializing_if="Option::is_none")]
    window: Option<Range<u32>>,
    // 与上一次确定性展开顺序对应。零表示该击已手动修改，后续不再接管。
    pub ids: Vec<u32>,
    // 概率未命中的手改击点没有对应的 ids 槽位。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    skipped: Vec<Hit>,
}

impl GridBinding {
    pub(in crate::studio) fn slice(&mut self, range:Range<u32>, remap:&BTreeMap<u32,u32>, original:&crate::studio::song::Pattern)->Result<()> {
        let prior=self.grid.render_window(self.length,self.window.as_ref())?;
        ensure(prior.len()==self.ids.len(),"步进绑定数量异常，已保留原片段")?;
        let offset=self.window.as_ref().map_or(0,|w|w.start);
        let end=offset.checked_add(range.end).ok_or("步进窗口超出范围")?;
        // 先比较完整音符，裁切可能恰好抹去手动修改的时值。
        let notes:BTreeMap<_,_>=original.notes.iter().map(|n|(n.id,*n)).collect();
        self.ids=prior.into_iter().zip(&self.ids).filter_map(|((_,mut n),id)|{
            if n.start>=range.end || n.start+n.length<=range.start {return None;}
            n.id=*id;
            Some(if notes.get(id)==Some(&n) && !original.expression.contains_key(id) {
                remap.get(id).copied().unwrap_or(0)
            } else {0})
        }).collect();
        self.window=Some(offset+range.start..end);
        Ok(())
    }

    pub(in crate::studio) fn validate(&self, next_id: u32) -> Result<()> {
        self.grid.validate()?;
        let mut used = BTreeSet::new();
        ensure(
            self.length > 0 && self.window.as_ref().is_none_or(|w|!w.is_empty())
                && self.ids.len() <= 32768
                && self.skipped.len() <= 32768
                && self
                    .skipped
                    .iter()
                    .all(|&hit| self.grid.contains_hit(self.length, hit))
                && self
                    .ids
                    .iter()
                    .all(|&id| id == 0 || id < next_id && used.insert(id)),
            "步进音符绑定无效",
        )
    }
}

// 按键、全局步号独立取样，编辑别行不会改变已选中的节奏。
fn chance(seed: u32, pitch: u32, step: u32) -> u32 {
    let mut x = seed ^ pitch.wrapping_mul(0x9e3779b9) ^ step.wrapping_mul(0x85ebca6b);
    x = (x ^ (x >> 16)).wrapping_mul(0x7feb352d);
    x = (x ^ (x >> 15)).wrapping_mul(0x846ca68b);
    (x ^ (x >> 16)) % 100
}

type Hit = (u32, u32, u32);
impl StepGrid {
    fn contains_hit(&self, length: u32, (pitch, step, repeat): Hit) -> bool {
        step < length.div_ceil(self.step)
            && self.rows.iter().any(|row| {
                row.pitch == pitch
                    && row
                        .cells
                        .iter()
                        .any(|c| c.at == step % row.cycle && repeat < c.repeat)
            })
    }

    fn validate(&self) -> Result<()> {
        ensure(
            (60..=3840).contains(&self.step)
                && self.swing <= self.step / 2
                && self.rows.len() <= 32,
            "步长为 60–3840 tick，Swing 不超过半步，最多 32 行",
        )?;
        let mut pitches = BTreeSet::new();
        for row in &self.rows {
            ensure(
                row.pitch < 128
                    && pitches.insert(row.pitch)
                    && (1..=64).contains(&row.cycle)
                    && row.cells.len() <= row.cycle as usize,
                "每行使用不同 MIDI 键，循环长度为 1–64 步",
            )?;
            let mut offsets = BTreeSet::new();
            for c in &row.cells {
                ensure(
                    c.at < row.cycle
                        && offsets.insert(c.at)
                        && (1..=127).contains(&c.velocity)
                        && c.probability <= 100
                        && (1..=8).contains(&c.repeat)
                        && c.shift.unsigned_abs() <= self.step / 2
                        && (1..=100).contains(&c.gate),
                    "请检查步号、力度、概率、重复（1–8）、微移（±半步）和门长（1–100%）",
                )?;
            }
        }
        Ok(())
    }

    fn render_window(&self, length:u32, window:Option<&Range<u32>>) -> Result<Vec<(Hit, Note)>> {
        let start_tick=window.map_or(0,|w|w.start);
        let end_tick=window.map_or(length,|w|w.end.min(length));
        self.validate()?;
        let mut notes = Vec::new();
        let mut budget = 0u64;
        for row in &self.rows {
            for c in &row.cells {
                // 切点前的连击和切点后的负微移都可能伸入片段。
                let lo=(start_tick/self.step).saturating_sub(2);
                let steps=length.div_ceil(self.step).min(end_tick.div_ceil(self.step)+1);
                let first=lo+(c.at+row.cycle-lo%row.cycle)%row.cycle;
                budget += u64::from(steps.saturating_sub(first).div_ceil(row.cycle));
                ensure(budget <= 262144, "步进跨度过大，请缩短片段或加大步长")?;
                for step in (first..steps).step_by(row.cycle as usize) {
                    if chance(self.seed, row.pitch, step) >= c.probability {
                        continue;
                    }
                    let swing = if step % 2 == 1 { self.swing } else { 0 };
                    let start =
                        (i64::from(step * self.step) + i64::from(swing) + i64::from(c.shift))
                            .max(0);
                    let width = self.step + self.swing - 2 * swing;
                    for i in 0..c.repeat {
                        let offset = i * width / c.repeat;
                        let tick = start + i64::from(offset);
                        if tick >= i64::from(end_tick) {
                            break;
                        }
                        let duration =
                            (((i + 1) * width / c.repeat - offset) * c.gate / 100).max(1);
                        let lo=(tick as u32).max(start_tick);
                        let hi=(tick as u32).saturating_add(duration).min(end_tick);
                        if lo>=hi {continue;}
                        ensure(notes.len() < 32768, "步进展开超过 32768 音，请缩短片段")?;
                        notes.push((
                            (row.pitch, step, i),
                            Note {
                                id: 0,
                                pitch: row.pitch,
                                start: lo-start_tick,
                                length: hi-lo,
                                velocity: c.velocity,
                            },
                        ));
                    }
                }
            }
        }
        Ok(notes)
    }

    pub(in crate::studio) fn write(self, song: &mut Song, clip: u32) -> Result<()> {
        let (track, target) = song.clip(clip).ok_or("请选择 MIDI 片段")?;
        ensure(track.frozen.is_none(), "请先解冻步进轨")?;
        let pattern = song.pattern(target);
        let mut length=pattern.length;
        let mut window=None;
        if let Some(binding)=&pattern.step_grid && let Some(w)=&binding.window {
            let end=w.start.checked_add(length).ok_or("步进窗口超出范围")?;
            length=binding.length.max(end);
            window=Some(w.start..end);
        }
        let mut rendered = self.render_window(length,window.as_ref())?;
        let mut old = BTreeMap::new();
        let mut replace = BTreeSet::new();
        if let Some(binding) = &pattern.step_grid {
            old.extend(binding.skipped.iter().map(|&hit| (hit, 0)));
            let prior = binding.grid.render_window(binding.length,binding.window.as_ref())?;
            ensure(
                prior.len() == binding.ids.len(),
                "步进绑定数量异常，已保留现有音符",
            )?;
            let notes: BTreeMap<_, _> = pattern.notes.iter().map(|n| (n.id, *n)).collect();
            for ((hit, mut expected), &id) in prior.into_iter().zip(&binding.ids) {
                expected.id = id;
                if notes.get(&id) == Some(&expected) && !pattern.expression.contains_key(&id) {
                    replace.insert(id);
                    old.insert(hit, id);
                } else {
                    old.insert(hit, 0);
                }
            }
        }
        let mut ids = Vec::with_capacity(rendered.len());
        for (hit, note) in &mut rendered {
            note.id = match old.remove(hit) {
                Some(id) => id,
                None => song.allocate()?,
            };
            ids.push(note.id);
        }
        let skipped = old
            .into_iter()
            .filter_map(|(hit, id)| (id == 0 && self.contains_hit(length, hit)).then_some(hit))
            .collect();
        let pattern = song.editable_pattern(clip)?;
        pattern.notes.retain(|n| !replace.contains(&n.id));
        pattern
            .notes
            .extend(rendered.into_iter().map(|(_, n)| n).filter(|n| n.id != 0));
        pattern.notes.sort_by_key(|n| n.id);
        pattern.step_grid = Some(GridBinding {
            grid: self,
            length, window,
            ids,
            skipped,
        });
        Ok(())
    }
}

pub(in crate::studio) fn slice_pads(
    wb: &Workbench,
    target: &mut Track,
    slices: Vec<crate::studio::drum_pads::SampleSlice>,
) -> Result<Vec<crate::studio::drum_pads::SliceMapping>> {
    ensure(
        target.kind == TrackKind::Midi
            && target.builtin_instrument == BuiltinInstrument::CustomDrums
            && target.instrument.is_none()
            && target.user_sfz.is_none()
            && target.frozen.is_none(),
        "请选择未冻结的自定义鼓垫轨",
    )?;
    let mut sources = BTreeSet::new();
    ensure((1..=8).contains(&slices.len()) && slices.iter().all(|s|
        target.drum_pads.contains_key(&s.key) && sources.insert(s.key)),
        "请选择 1–8 个不重复的已载入鼓垫")?;
    slices.into_iter().map(|s| slice_pad(wb, target, s)).collect()
}

fn slice_pad(
    wb: &Workbench,
    target: &mut Track,
    slice: crate::studio::drum_pads::SampleSlice,
) -> Result<crate::studio::drum_pads::SliceMapping> {
    use crate::studio::drum_pads::{PAD_KEYS, SampleSlice, SliceMapping, cuts};
    let SampleSlice {key, count, transient, boundaries, keys} = slice;
    ensure(PAD_KEYS.contains(&key) && (2..=16).contains(&count), "源键应为 MIDI 36–51，每份采样切 2–16 片")?;
    let mut keys = keys.unwrap_or_else(|| (key..key+count).collect());
    let mut seen = BTreeSet::new();
    ensure(keys.len() == usize::from(count) && keys.iter().all(|k| PAD_KEYS.contains(k) && seen.insert(*k)),
        "请按片数指定不重复的 MIDI 36–51 鼓垫键号")?;
    let mut pad = target.drum_pads.get(&key).ok_or("请先载入采样")?.clone();
    let path = wb.path.with_extension("barstride-audio").join(&pad.file);
    let (rate, frames) = wb.sample_info(&pad)?;
    // 普通鼓垫的摘要在工程清单中，切片候选重放时按每个鼓垫的摘要复查。
    if let Some(asset) = wb.project.assets.iter().find(|a| a.is_pad(&pad.file)) {
        let (digest, _) = asset.audio_key().ok_or("鼓垫素材缺少摘要，请重新载入")?;
        pad.source_digest = Some(digest.to_owned());
    }
    pad.frames = frames;
    pad.settings.validate(frames)?;
    let boundaries = if let Some(points) = boundaries {
        ensure(
            !transient
                && points.len() == usize::from(count) + 1
                && points[0] == pad.settings.start_frame
                && points.last() == Some(&pad.settings.end_frame.unwrap_or(frames))
                && points.windows(2).all(|p| p[1].saturating_sub(p[0]) >= 2),
            "请按源帧递增填写完整切片边界，每片至少两帧",
        )?;
        points
    } else {
        cuts(&path, rate, &pad, count, transient)?
    };
    keys.truncate(boundaries.len()-1);
    ensure(keys.iter().all(|k| *k == key || !target.drum_pads.contains_key(k)),
        "目标鼓垫已使用，请保留原键或分配空位")?;
    for (&dest, pair) in keys.iter().zip(boundaries.windows(2)) {
        let mut slice = pad.clone();
        let s = &mut slice.settings;
        s.start_frame = pair[0];
        s.end_frame = Some(pair[1]);
        s.chromatic = false;
        s.round_robin = 0;
        s.loop_crossfade_frames = s
            .loop_crossfade_frames
            .min(((pair[1] - pair[0] - 1) / 2) as u32);
        s.root = None;
        target.drum_pads.insert(dest, slice);
    }
    Ok(SliceMapping {key, cuts:boundaries, keys, rate})
}

pub(in crate::studio) fn transform(
    mut notes: Vec<Note>,
    kind: &str,
    amount: i32,
    groove: &[i32],
    range: Range<u32>,
) -> Result<Vec<CandidateEdit>> {
    ensure(
        (1..=2048).contains(&notes.len()),
        "每次变换可选择 1–2048 个音符",
    )?;
    notes.sort_by_key(|n| (n.start, n.pitch, n.id));
    let left = notes[0].start;
    let right = notes.iter().map(|n| n.start + n.length).max().unwrap();
    let step = amount.unsigned_abs();
    let mut edits = Vec::new();
    let mut emit = |before: Option<Note>, after: Note| -> Result<()> {
        ensure(
            after.start >= range.start
                && after.start < range.end
                && after.length > 0
                && after
                    .start
                    .checked_add(after.length)
                    .is_some_and(|end| end <= range.end),
            "变换超出选定小节或片段，请缩小参数或扩大选区",
        )?;
        if before != Some(after) {
            ensure(edits.len() < 2048, "一次变换最多产生 2048 项改动")?;
            edits.push(CandidateEdit {
                before,
                after,
                deleted: false,
            });
        }
        Ok(())
    };
    match kind {
        "arpeggio" | "strum" => {
            ensure((1..=3840).contains(&step), "琶音或扫弦步距为 ±1–3840 tick")?;
            for chord in notes.chunk_by(|a, b| a.start == b.start) {
                if chord.len() < 2 {
                    continue;
                }
                let end = chord.iter().map(|n| n.start + n.length).max().unwrap();
                let count = chord.len() as u32;
                let rounds = if kind == "arpeggio" {
                    (end - chord[0].start).div_ceil(step)
                } else {
                    count
                };
                ensure(
                    rounds >= count,
                    "琶音步距无法容纳和弦或产生过多音符",
                )?;
                for i in 0..rounds {
                    let slot = if amount > 0 {
                        i % count
                    } else {
                        count - 1 - i % count
                    };
                    let n = chord[slot as usize];
                    let start = n.start + i * step;
                    let stop = if kind == "arpeggio" {
                        end.min(start + step)
                    } else {
                        n.start + n.length
                    };
                    ensure(stop > start, "扫弦步距超过音符长度")?;
                    let id = if i < count { n.id } else { 0 };
                    emit(
                        (i < count).then_some(n),
                        Note {
                            id,
                            start,
                            length: stop - start,
                            ..n
                        },
                    )?;
                }
            }
        }
        "chop" | "retrigger" => {
            ensure((2..=32).contains(&amount), "每音切分为 2–32 份")?;
            for n in notes {
                ensure(n.length >= step, "音符过短，无法细分")?;
                let boundary = |i: u32| {
                    n.start + (u64::from(n.length) * u64::from(i) / u64::from(step)) as u32
                };
                for i in 0..step {
                    let start = boundary(i);
                    emit(
                        (i == 0).then_some(n),
                        Note {
                            id: if i == 0 { n.id } else { 0 },
                            start,
                            length: boundary(i + 1) - start,
                            ..n
                        },
                    )?;
                }
            }
        }
        "grace" | "flam" => {
            let grace = kind == "grace";
            ensure(
                if grace {
                    (1..=12).contains(&step)
                } else {
                    (1..=240).contains(&amount)
                },
                "装饰音为 ±1–12 半音，倚击为 1–240 tick",
            )?;
            for n in notes {
                let pitch = n.pitch as i32 + if grace { amount } else { 0 };
                let width = if grace {
                    (n.length / 4).clamp(1, 90)
                } else {
                    step
                };
                ensure(
                    (0..128).contains(&pitch) && width < n.length,
                    "装饰音超出音域或音符过短",
                )?;
                emit(
                    Some(n),
                    Note {
                        start: n.start + width,
                        length: n.length - width,
                        ..n
                    },
                )?;
                emit(
                    None,
                    Note {
                        id: 0,
                        pitch: pitch as u32,
                        length: width,
                        velocity: (n.velocity * 2 / 3).max(1),
                        ..n
                    },
                )?;
            }
        }
        "groove" => {
            ensure(
                (1..=3840).contains(&amount)
                    && (1..=64).contains(&groove.len())
                    && groove.iter().all(|v| v.unsigned_abs() <= step / 2),
                "请给出 1–64 个不超过半格的律动偏移",
            )?;
            for n in notes {
                let grid = (n.start + step / 2) / step;
                let start = (i64::from(grid * step)
                    + i64::from(groove[grid as usize % groove.len()]))
                .max(0) as u32;
                emit(Some(n), Note { start, ..n })?;
            }
        }
        "reverse" => {
            for n in notes {
                emit(
                    Some(n),
                    Note {
                        start: left + (right - n.start - n.length),
                        ..n
                    },
                )?;
            }
        }
        "crescendo" => {
            let span = notes.last().unwrap().start - left;
            ensure(
                (1..=126).contains(&step) && span != 0,
                "请选取不同起点的音符，力度变化为 ±1–126",
            )?;
            for n in notes {
                let velocity = i64::from(n.velocity)
                    + i64::from(amount) * i64::from(n.start - left) / i64::from(span);
                emit(
                    Some(n),
                    Note {
                        velocity: velocity.clamp(1, 127) as u32,
                        ..n
                    },
                )?;
            }
        }
        _ => return Err("未知的 MIDI 变换".into()),
    }
    ensure(!edits.is_empty(), "变换没有产生可听差异，请检查选音和参数")?;
    Ok(edits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::song::Change;

    #[cfg(barstride_local_verify)]
    #[test]
    fn batch_slice_maps_keys_and_replaces_only_the_source() -> Result<()> {
        use crate::studio::{analysis::wave, session::BatchRequest, song::TimingPoint, workbench::{Command, HOSTED_ENGINE_TEST}};
        let _engine = HOSTED_ENGINE_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let folder = tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
        let mut wb = Workbench::open(folder.path().join("批量切片.bar"), true)?;
        let track = wb.project.add_track(BuiltinInstrument::CustomDrums)?;
        let wav = |n:usize,value| wave(std::iter::repeat_n(value, n*2), n, None);
        for key in [36,37] {
            wb.set_drum_pad(track, key, Some(("同名.wav", &wav(24000,0.1))), false)?;
        }
        wb.dispatch(Command::Edit(Change::SetTimingPoints(vec![TimingPoint {
            tick:960,micros_per_quarter:1_000_000,time_sig_num:4,time_sig_den:4,
        }])))?;
        let before = wb.project.clone();
        let slices = serde_json::json!([
            {"key":36,"count":2,"keys":[51,36]},
            {"key":37,"count":2,"keys":[37,40],"boundaries":[0,6000,24000]}
        ]);
        let mut conflict = slices.clone();
        conflict[1]["keys"][1] = 51.into();
        assert!(wb.slice_samples(track,serde_json::from_value(conflict)?,Some(0)).is_err());
        assert_eq!(wb.project,before);
        wb.slice_samples(track,serde_json::from_value(slices.clone())?,Some(0))?;
        let notes = &wb.project.patterns.last().unwrap().notes;
        assert_eq!(notes.iter().map(|n|(n.pitch,n.start,n.length)).collect::<Vec<_>>(),
            [(51,0,480),(36,480,480),(37,960,120),(40,1080,360)]);
        let mapped = wb.project.clone();
        assert_eq!(mapped.revision,before.revision+1);
        assert!(wb.set_drum_pad(track,36,Some(("太短.wav",&wav(2,0.1))),true).is_err());
        assert_eq!(wb.project,mapped);
        wb.set_drum_pad(track,36,Some(("换样.wav",&wav(48000,0.2))),true)?;
        let pads = &wb.project.tracks[0].drum_pads;
        assert_eq!(pads[&51].file,pads[&36].file);
        assert_ne!(pads[&36].file,mapped.tracks[0].drum_pads[&36].file);
        assert_eq!(pads[&51].settings.end_frame,Some(24000));
        assert_eq!(pads[&36].settings.start_frame,24000);
        assert_eq!(pads[&37],mapped.tracks[0].drum_pads[&37]);
        assert_eq!(wb.project.patterns,mapped.patterns);
        wb.dispatch(Command::Undo)?;
        assert_eq!(wb.project.tracks,mapped.tracks);
        wb.dispatch(Command::Undo)?;
        assert_eq!(wb.project.tracks,before.tracks);
        let request:BatchRequest = serde_json::from_value(serde_json::json!({
            "expected_revision":wb.project.revision,"expected_candidate":null,
            "groups":[{"tool":"propose_track_instrument","args":{"track":track,
                "instrument":"builtin:drums/custom","slices":slices}}]
        }))?;
        request.stage(&mut wb)?;
        let preview = wb.candidate_preview(wb.candidate.as_ref().unwrap())?;
        assert_eq!(preview.tracks[0].drum_pads,mapped.tracks[0].drum_pads);
        assert_eq!(wb.project.tracks,before.tracks);
        Ok(())
    }

    #[cfg(barstride_local_verify)]
    #[test]
    fn slices_bind_local_wav_in_direct_and_candidate_edits() -> Result<()> {
        use crate::studio::{analysis::wave, session::BatchRequest, workbench::HOSTED_ENGINE_TEST};
        let _engine = HOSTED_ENGINE_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let folder = tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
        let mut wb = Workbench::open(folder.path().join("切片.bar"), true)?;
        let track = wb.project.add_track(BuiltinInstrument::CustomDrums)?;
        let wav = |value| wave(std::iter::repeat_n(value, 9600), 4800, None);
        for key in [36, 38] {
            wb.set_drum_pad(track, key, Some(("鼓.wav", &wav(0.1))), false)?;
        }
        wb.slice_samples(track, serde_json::from_str(r#"[{"key":36,"count":2}]"#)?, None)?;
        assert!(wb.project.tracks[0].drum_pads[&37].source_digest.is_some());
        let request: BatchRequest = serde_json::from_value(serde_json::json!({
            "expected_revision":wb.project.revision,"expected_candidate":null,
            "groups":[{"tool":"propose_track_instrument","args":{"track":track,
                "instrument":"builtin:drums/custom","slice":{"key":38,"count":2}}}]
        }))?;
        request.stage(&mut wb)?;
        let candidate = wb.candidate.as_ref().unwrap();
        let preview = wb.candidate_preview(candidate)?;
        let pad = &preview.tracks[0].drum_pads[&39];
        assert!(pad.source_digest.is_some());
        assert!(!wb.project.tracks[0].drum_pads.contains_key(&39));
        std::fs::write(
            wb.path.with_extension("barstride-audio").join(&pad.file),
            wav(0.2),
        )?;
        assert!(wb.candidate_preview(candidate).is_err());
        Ok(())
    }

    #[test]
    fn step_grid_preserves_hand_edits_and_shared_pattern() -> Result<()> {
        let mut song = Song::empty();
        let track = song.add_track(BuiltinInstrument::Synth)?;
        let length = 128 * 3840;
        let clip = song
            .apply(Change::AddClip {
                track,
                start: 0,
                length,
            })?
            .unwrap();
        let mut grid: StepGrid = serde_json::from_value(serde_json::json!({
            "step":240,"swing":40,"seed":13,"rows":[
                {"pitch":36,"cycle":4,"cells":[{"at":0,"velocity":100}]},
                {"pitch":38,"cycle":5,"cells":[{"at":1,"velocity":95,"repeat":2,"shift":-10}]},
                {"pitch":42,"cycle":3,"cells":[{"at":0,"velocity":75,"probability":52}]}
            ]
        }))?;
        let notes = grid.render_window(length,None)?;
        assert_eq!(notes, grid.render_window(length,None)?);
        assert_eq!(notes.iter().filter(|(_, n)| n.pitch == 36).count(), 512);
        assert_eq!(notes[512].1.start, 270);
        assert_eq!(notes[513].1.start, 370);
        grid.clone().write(&mut song, clip)?;
        let copy = song
            .apply(Change::DuplicateClip {
                clip,
                track: None,
                start: Some(length),
                shared_pattern: true,
            })?
            .unwrap();
        let original = song.pattern(song.clip(copy).unwrap().1).clone();
        song.editable_pattern(clip)?.notes[0].velocity = 1;
        grid.rows[0].cells[0].velocity = 80;
        grid.write(&mut song, clip)?;
        let edited = song.pattern(song.clip(clip).unwrap().1);
        assert_eq!(edited.notes.len(), original.notes.len());
        assert_eq!(edited.notes[0].velocity, 1);
        assert_eq!(edited.notes[1].velocity, 80);
        assert_eq!(song.pattern(song.clip(copy).unwrap().1), &original);
        let restored: Song = serde_json::from_slice(&serde_json::to_vec(&song)?)?;
        assert!(restored == song);
        restored.validate()
    }

    #[test]
    fn step_grid_keeps_manual_hits_across_probability_misses() -> Result<()> {
        let mut song = Song::empty();
        let track = song.add_track(BuiltinInstrument::Synth)?;
        let clip = song
            .apply(Change::AddClip {
                track,
                start: 0,
                length: 240,
            })?
            .unwrap();
        let mut grid: StepGrid = serde_json::from_value(serde_json::json!({
            "step":240,"rows":[{"pitch":36,"cycle":1,
                "cells":[{"at":0,"velocity":100,"repeat":3}]}]
        }))?;
        grid.clone().write(&mut song, clip)?;
        let notes = &mut song.editable_pattern(clip)?.notes;
        notes[0].velocity = 90;
        let manual = notes[0];
        notes.remove(1);
        grid.rows[0].cells[0].probability = 0;
        grid.clone().write(&mut song, clip)?;
        let mut song: Song = serde_json::from_slice(&serde_json::to_vec(&song)?)?;
        song.validate()?;
        grid.rows[0].cells[0].probability = 100;
        grid.write(&mut song, clip)?;
        let notes = &song.pattern(song.clip(clip).unwrap().1).notes;
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0], manual);
        assert_eq!((notes[1].start, notes[1].velocity), (160, 100));
        song.validate()
    }

    #[test]
    fn split_grid_roundtrip_preserves_phase_and_manual_hits() -> Result<()> {
        use crate::studio::arrangement_edit::{RangeEdit,RangeMode};
        let mut song=Song::empty();
        let track=song.add_track(BuiltinInstrument::Synth)?;
        let clip=song.apply(Change::AddClip{track,start:0,length:3840})?.unwrap();
        let grid:StepGrid=serde_json::from_value(serde_json::json!({
            "step":240,"swing":50,"seed":7,"rows":[
                {"pitch":40,"cycle":3,"cells":[{"at":0,"velocity":99,"repeat":2,"shift":-40}]},
                {"pitch":44,"cycle":5,"cells":[{"at":1,"velocity":84,"probability":60}]}]
        }))?;
        grid.clone().write(&mut song,clip)?;
        song.editable_pattern(clip)?.notes.remove(1);
        song.editable_pattern(clip)?.notes[0].length=300;
        RangeEdit{tracks:vec![track],start:103,end:1460,mode:RangeMode::Split}.apply(&mut song)?;
        let mut restored:Song=serde_json::from_slice(&serde_json::to_vec(&song)?)?;
        let clips=restored.tracks[0].clips.clone();
        assert_eq!(clips.len(),3);
        for c in clips {
            assert_eq!(restored.pattern(&c).step_grid.as_ref().unwrap().grid,grid);
            grid.clone().write(&mut restored,c.id)?;
            assert_eq!(restored.pattern(&c).notes,song.pattern(&c).notes);
            let after=restored.clone();
            grid.clone().write(&mut restored,c.id)?;
            assert!(restored==after);
        }
        let mut changed=grid;
        changed.rows[0].cells[0].velocity=8;
        changed.write(&mut restored,clip)?;
        assert_eq!(restored.pattern(restored.clip(clip).unwrap().1).notes[0].velocity,99);
        restored.validate()
    }

    #[cfg(barstride_local_verify)]
    #[test]
    fn chop_roundtrip_keeps_expression_and_undo() -> Result<()> {
        use crate::studio::{mpe::{Expression,Point},session::BatchRequest,workbench::{Command,HOSTED_ENGINE_TEST}};
        let _engine=HOSTED_ENGINE_TEST.lock().unwrap_or_else(|e|e.into_inner());
        let folder=tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
        let path=folder.path().join("切音.bar");
        let mut wb=Workbench::open(path.clone(),true)?;
        let track=wb.project.add_track(BuiltinInstrument::Synth)?;
        let clip=wb.project.apply(Change::AddClip{track,start:0,length:3840})?.unwrap();
        let id=wb.project.apply(Change::InsertNote{clip,note:Note{id:0,pitch:60,start:80,length:960,velocity:90}})?.unwrap();
        let expression=Expression{lift:55,points:[0,125,360,720].into_iter().enumerate().map(|(i,tick)|
            Point{tick,bend_cents:i as i32*100,pressure:i as u8*30,slide:60}).collect()};
        wb.project.apply(Change::SetNoteExpression{clip,note:id,expression:Some(expression.clone())})?;
        let export=|wb:&Workbench,name:&str|->Result<Vec<u8>>{
            let dest=folder.path().join(name);
            crate::studio::midi_export::export(&wb.project,&dest,false)?;
            Ok(std::fs::read(dest)?)
        };
        let original=export(&wb,"原.mid")?;
        for kind in ["retrigger","chop"] {
            let request:BatchRequest=serde_json::from_value(serde_json::json!({
                "expected_revision":wb.project.revision,"expected_candidate":null,
                "groups":[{"tool":"propose_midi_transform","args":{"title":"切音","clip":clip,"kind":kind,"amount":4}}]
            }))?;
            request.stage(&mut wb)?;
            wb.accept()?;
            let p=wb.project.pattern(wb.project.clip(clip).unwrap().1);
            assert_eq!(p.expression.len(),4);
            for n in &p.notes {
                let e=&p.expression[&n.id];
                if kind=="chop" {assert_eq!(*e,expression.slice(n.start-80,240));}
                else {assert_eq!(e.points.last().unwrap().tick,180);}
            }
            wb.dispatch(Command::Undo)?;
            assert_eq!(original,export(&wb,&format!("{kind}.mid"))?);
        }
        wb.dispatch(Command::Redo)?;
        let result=export(&wb,"重做.mid")?;
        assert_ne!(result,original);
        wb.save()?;
        drop(wb);
        let reopened=Workbench::open(path,true)?;
        assert_eq!(result,export(&reopened,"重开.mid")?);
        Ok(())
    }

    #[test]
    fn note_transform_preserves_duration_and_rejects_invalid_input() -> Result<()> {
        let n = Note {
            id: 1,
            pitch: 60,
            start: 240,
            length: 961,
            velocity: 95,
        };
        let cut = transform(vec![n], "chop", 4, &[], 0..3840)?;
        assert_eq!(cut.iter().map(|e| e.after.length).sum::<u32>(), 961);
        assert_eq!(cut[0].before, Some(n));
        let chord = vec![
            n,
            Note {
                id: 2,
                pitch: 64,
                ..n
            },
            Note {
                id: 3,
                pitch: 67,
                ..n
            },
        ];
        let arp = transform(chord.clone(), "arpeggio", -240, &[], 0..3840)?;
        assert_eq!(
            arp.iter().map(|e| e.after.pitch).collect::<Vec<_>>(),
            [67, 64, 60, 67, 64]
        );
        assert!(transform(chord, "strum", 700, &[], 0..3840).is_err());
        assert!(transform(vec![n], "groove", 240, &[], 0..3840).is_err());
        assert_eq!(
            transform(vec![n], "groove", 240, &[0, -18], 0..3840)?[0]
                .after
                .start,
            222
        );
        Ok(())
    }
}
