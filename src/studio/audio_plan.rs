//! 音频编排只引用当前工程中的片段。先在副本展开，再走统一的候选投影。
use super::{
    song::{Change, FadeDuration, Song, TrackKind},
    tool_contract::budget,
    workbench::PlannedGroup,
};
use crate::project::{Result, ensure};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AudioPlan {
    pub lanes: Vec<Lane>,
}

#[derive(Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Lane {
    title: String,
    track: Option<u32>,
    new_track: Option<String>,
    operations: Vec<Operation>,
}

#[derive(Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SliceStep {
    slice: u16,
    at: u32,
    length: Option<u32>,
    semitones: Option<i32>,
    gain_db: Option<f64>,
    #[serde(default)]
    reverse: bool,
}

#[derive(Clone, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Operation {
    Comp {
        segments: Vec<super::session::TakeSegment>,
    },
    Curve {
        target: super::song::ParamTarget,
        points: Vec<super::song::AutomationPoint>,
    },
    Place {
        label: Option<String>,
        clip: u32,
        start: u32,
        from_frame: Option<u64>,
        to_frame: Option<u64>,
        cuts: Option<Vec<u64>>,
        slices: Option<u16>,
        steps: Option<Vec<SliceStep>>,
        repeat: Option<u16>,
        interval: Option<u32>,
        length: Option<u32>,
        warp: Option<Vec<(u64, u32)>>,
        semitones: Option<i32>,
        tuning: Option<super::song::AudioTuning>,
        gain_db: Option<f64>,
        fade_in_ms: Option<FadeDuration>,
        fade_out_ms: Option<FadeDuration>,
        #[serde(default)]
        crossfade_previous: bool,
        sha256: Option<String>,
    },
    Split {
        clip: u32,
        at: Vec<u32>,
    },
    Edit {
        clip: u32,
        warp: Option<Vec<(u64, u32)>>,
        start: Option<u32>,
        length: Option<u32>,
        semitones: Option<i32>,
        tuning: Option<super::song::AudioTuning>,
        gain_db: Option<f64>,
        fade_in_ms: Option<FadeDuration>,
        fade_out_ms: Option<FadeDuration>,
    },
    Crossfade {
        left: u32,
        right: u32,
    },
}

fn gain(db: f64) -> Result<i32> {
    ensure(
        (-100.0..=24.0).contains(&db),
        "片段增益须在 -100 至 +24 dB 范围内",
    )?;
    Ok((db * 100.).round() as i32)
}

pub(super) fn hash<'a>(song: &'a Song, file: &str) -> Result<&'a str> {
    song.assets
        .iter()
        .find_map(|a| a.audio_hash(file))
        .ok_or_else(|| "音频素材缺失或已变化，请重新校验素材".into())
}

impl Song {
    pub(super) fn comp_clips(
        &self,
        segments: &[super::session::TakeSegment],
        push: impl FnMut(Change) -> Result<u32>,
        track: u32,
    ) -> Result<()> {
        self.replay_comp(segments,push,track,false)
    }

    pub(super) fn replay_comp(
        &self, segments:&[super::session::TakeSegment],mut push:impl FnMut(Change)->Result<u32>,
        track:u32,allow_gap:bool,
    )->Result<()> {
        ensure((2..=128).contains(&segments.len()), "合成录音需要 2–128 段")?;
        let mut prior = None;
        let timing = self.timing();
        for (i, section) in segments.iter().enumerate() {
            let (owner, source) = self.audio_clip(section.clip).ok_or("未找到录音来源")?;
            ensure(
                owner.frozen.is_none()
                    && source.loop_ticks.is_none()
                    && source.stretch_ticks.is_none()
                    && source.unprocessed(),
                "请选择未冻结、未变速移调或循环的原始录音",
            )?;
            ensure(
                section.start >= source.start
                    && section.start < section.end
                    && section.end <= source.start + source.length(&timing) as u32,
                "选段超出录音范围",
            )?;
            if i > 0 {
                let prev = &segments[i - 1];
                ensure(
                    section.start > prev.start
                        && section.end > prev.end
                        && (allow_gap || section.start <= prev.end)
                        && (i < 2 || section.start >= segments[i - 2].end),
                    "选段须依序相连，最多两段交叠",
                )?;
            }
            let mut clip = source.clone();
            clip.trim(section.start, section.end, &timing)?;
            let right = push(Change::AddAudioClip { track, clip })?;
            if let Some(left) = prior
                && segments[i - 1].end > section.start
            {
                push(Change::CrossfadeAudioClips { left, right })?;
            }
            prior = Some(right);
        }
        Ok(())
    }
}

impl AudioPlan {
    pub(super) fn writes_curve(&self) -> bool {
        self.lanes
            .iter()
            .flat_map(|l| &l.operations)
            .any(|op| matches!(op, Operation::Curve { .. }))
    }
    // 只绑定计划实际读取的源片段和时间图，保留其他轨道上的手动编辑。
    pub(super) fn sources(&self, song: &Song) -> Result<String> {
        self.source_key(song, false)
    }

    pub(super) fn source_key(&self, song:&Song, full:bool) -> Result<String> {
        for id in self.lanes.iter().filter_map(|lane| lane.track) {
            ensure(
                song.tracks
                    .iter()
                    .any(|t| t.id == id && t.kind == TrackKind::Audio),
                "请使用正式工程已有的音频轨 ID，不可预猜新轨编号",
            )?;
        }
        // 逐片段合并读取范围。纯时间和淡化编辑沿用当前增益，放置和合成仍绑定整个来源。
        let mut inputs = std::collections::BTreeMap::<u32,bool>::new();
        for op in self.lanes.iter().flat_map(|l| &l.operations) {
            let mut add = |id, gain| *inputs.entry(id).or_default() |= gain;
            match op {
                Operation::Edit {clip,gain_db,..} => add(*clip,gain_db.is_some()),
                Operation::Place {clip,..} | Operation::Split {clip,..} => add(*clip,true),
                Operation::Comp {segments} => { for s in segments { add(s.clip,true); } }
                Operation::Crossfade {left,right} => { add(*left,true); add(*right,true); }
                Operation::Curve {..} => {}
            }
        }
        let inputs = inputs.into_iter()
            .map(|(id, gain)| {
                let (track, clip) = song.audio_clip(id).ok_or("计划引用的音频片段已删除")?;
                let mut source = clip.clone();
                if !full && !gain { source.gain_centidb = 0; }
                Ok((track.id, source, hash(song, &clip.file)?))
            })
            .collect::<Result<Vec<_>>>()?;
        if self.writes_curve() {
            let lanes = self
                .lanes
                .iter()
                .filter(|l| {
                    l.operations
                        .iter()
                        .any(|o| matches!(o, Operation::Curve { .. }))
                })
                .filter_map(|l| song.tracks.iter().find(|t| Some(t.id) == l.track))
                .collect::<Vec<_>>();
            return Ok(super::analysis::content_id(
                "audio",
                &serde_json::to_vec(&(song.timing().micros_per_quarter, inputs, lanes))?,
            ));
        }
        Ok(super::analysis::content_id(
            "audio",
            &serde_json::to_vec(&(song.timing().micros_per_quarter, inputs))?,
        ))
    }

    pub(super) fn compile(&self, song: &Song, max_groups: usize) -> Result<Vec<PlannedGroup>> {
        self.expand(song, max_groups, true)
    }

    pub(super) fn insert_slices(&self, draft: &mut Song, folder:&std::path::Path) -> Result<Option<u32>> {
        ensure(self.lanes.len() == 1 && self.lanes[0].operations.iter().all(|op| matches!(op, Operation::Place{..})),
            "请使用一个切片分组")?;
        let mut verified = std::collections::BTreeSet::new();
        for op in &self.lanes[0].operations {
            let Operation::Place{clip,..}=op else {unreachable!()};
            let file = &draft.audio_clip(*clip).ok_or("未找到原音频片段")?.1.file;
            if verified.insert(file) {
                ensure(super::project_assets::file_digest(&folder.join(file))?.0 == hash(draft,file)?,
                    "音频素材已变化，请重新校验")?;
            }
        }
        let mut first = None;
        for group in self.expand(draft, 8, false)? {
            for change in group.changes {
                let is_audio = matches!(change, Change::AddAudioClip{..});
                let id = draft.apply(change)?;
                if is_audio && first.is_none() { first = id; }
            }
        }
        Ok(first)
    }

    fn expand(&self, song: &Song, max_groups: usize, agent: bool) -> Result<Vec<PlannedGroup>> {
        ensure(!self.lanes.is_empty(), "请提供音频编排分组")?;
        budget("batch_groups", 0, self.lanes.len(), max_groups)?;
        let mut draft = song.clone();
        let pitch_points = std::cell::Cell::new(0usize);
        let timing = song.timing();
        let mut groups = Vec::new();
        let mut written = Vec::new();
        for lane in &self.lanes {
            ensure(!lane.operations.is_empty(), "音频分组 operations 不能为空")?;
            ensure(lane.track.is_none() || lane.new_track.is_none(),
                "新建轨道请只传 new_track 并完全省略 track，放到已有轨道请只传 track")?;
            ensure(
                lane.new_track.is_none()
                    || lane.operations.iter().any(|op| {
                        matches!(
                            op,
                            Operation::Comp { .. }
                                | Operation::Place { .. }
                                | Operation::Edit { .. }
                        )
                    }),
                "新轨须有放置或移动操作",
            )?;
            let mut commands = Vec::new();
            let mut fades = Vec::new();
            let mut previous = None;
            let mut push = |change: Change| -> Result<Option<u32>> {
                budget(
                    "audio_commands",
                    commands.len(),
                    1,
                    128 * (max_groups - groups.len()),
                )?;
                let extra = match &change {
                    Change::SplitAudioClip {clip,..} => draft.audio_clip(*clip).ok_or("未找到音频片段")?.1.tuning.curve.len(),
                    Change::SetAudioStretch { tuning: Some(t),.. } => t.curve.len(),
                    _ => 0,
                };
                budget("audio_pitch_points",pitch_points.get(),extra,super::tool_contract::MAX_BATCH_ITEMS)?;
                pitch_points.set(pitch_points.get() + extra);
                let id = draft.apply(change.clone())?;
                commands.push(change);
                Ok(id)
            };
            let target = if let Some(name) = &lane.new_track {
                ensure(!name.trim().is_empty(), "请填写新音频轨名称")?;
                let track = push(Change::AddAudioTrack)?.ok_or("新建音频轨失败")?;
                push(Change::SetTrack {
                    track,
                    name: name.clone(),
                    color: 0,
                    role: None,
                })?;
                Some(track)
            } else {
                if let Some(id) = lane.track {
                    ensure(
                        song.tracks.iter().any(|t| {
                            t.id == id && t.kind == TrackKind::Audio && t.frozen.is_none()
                        }),
                        "目标须为未冻结的音频轨",
                    )?;
                }
                lane.track
            };
            for op in &lane.operations {
                let source = |id| -> Result<_> {
                    let (owner, c) = song.audio_clip(id).ok_or("未找到源音频片段")?;
                    ensure(
                        (!agent || !song.clip_agent_locked(id)) && owner.frozen.is_none(),
                        "音频片段已锁定或轨道已冻结",
                    )?;
                    hash(song, &c.file)?;
                    Ok((owner.id, c))
                };
                match op {
                    Operation::Comp { segments } => {
                        ensure(
                            lane.operations.len() == 1 && segments.len() <= 63,
                            "选段请独占一个分组，每组最多 63 段",
                        )?;
                        for s in segments {
                            source(s.clip)?;
                        }
                        song.comp_clips(
                            segments,
                            |change| {
                                if matches!(change, Change::CrossfadeAudioClips { .. }) {
                                    fades.push(change);
                                    Ok(0)
                                } else {
                                    push(change)?.ok_or_else(|| "未能放置选段".into())
                                }
                            },
                            target.ok_or("选段请指定目标音频轨或新轨")?,
                        )?;
                    }
                    Operation::Curve {
                        target: parameter,
                        points,
                    } => {
                        use super::song::{ParamRef, ParamTarget};
                        let track = target.ok_or("曲线须指定已有音频轨")?;
                        let t = song
                            .tracks
                            .iter()
                            .find(|t| t.id == track)
                            .ok_or("曲线须指定已有音频轨")?;
                        let reference = ParamRef {
                            track,
                            target: *parameter,
                        };
                        ensure(
                            matches!(
                                parameter,
                                ParamTarget::Volume | ParamTarget::Pan | ParamTarget::Send { .. }
                            ) && !written.contains(&reference)
                                && !song.automation_clips.iter().any(|l| l.linked_to(reference))
                                && !t.audio_clips.iter().any(|c| song.clip_agent_locked(c.id)),
                            "参数重复、受保护或已联动",
                        )?;
                        ensure(
                            (2..=128).contains(&points.len())
                                && super::song::valid_automation_points(points),
                            "请给出 2–128 个递增的自动化点",
                        )?;
                        let old = t
                            .mix_automation
                            .iter()
                            .find(|l| l.target == *parameter)
                            .map_or(&[][..], |l| l.points.as_slice());
                        let base = super::automation_write::mix_base(t, *parameter)?;
                        let next = super::automation_write::splice(&timing, old, base, points)?;
                        push(reference.change(next))?;
                        written.push(reference);
                    }
                    Operation::Place {
                        label,
                        clip,
                        start,
                        from_frame,
                        to_frame,
                        cuts,
                        slices,
                        steps,
                        repeat,
                        interval,
                        length,
                        warp,
                        semitones,
                        tuning,
                        gain_db,
                        fade_in_ms,
                        fade_out_ms,
                        crossfade_previous,
                        sha256,
                    } => {
                        let (owner, src) = source(*clip)?;
                        if let Some(markers) = warp {
                            ensure((1..=128).contains(&markers.len()) && length.is_some()
                                && cuts.is_none() && slices.is_none() && steps.is_none()
                                && repeat.is_none() && interval.is_none() && src.loop_ticks.is_none(),
                                "带锚点的放置须指定时长及 1–128 个锚点，不可同时切片、重复或循环")?;
                        }
                        ensure(label.as_deref().is_none_or(super::audio_index::valid_label), "字词标注限 1–48 个字符")?;
                        if let Some(expected) = sha256 {
                            ensure(
                                expected == hash(song, &src.file)?,
                                "素材哈希已变化，请重新检索",
                            )?;
                        }
                        let lo = from_frame.unwrap_or(src.offset);
                        let hi = to_frame.unwrap_or(src.offset + src.frames);
                        ensure(
                            src.offset <= lo && lo < hi && hi <= src.offset + src.frames,
                            "放置范围超出源片段",
                        )?;
                        ensure(
                            cuts.is_none() || slices.is_none(),
                            "等分和手工切点只能选择一个",
                        )?;
                        let n = usize::from(slices.unwrap_or(1));
                        let times = usize::from(repeat.unwrap_or(1));
                        let pieces = cuts.as_ref().map_or(n, |v| v.len() + 1);
                        let total = steps.as_ref().map_or(pieces.saturating_mul(times), Vec::len);
                        if let Some(seq) = steps {
                            ensure(!seq.is_empty() && repeat.is_none() && interval.is_none() && pieces <= max_groups * 128
                                && seq.iter().all(|item| usize::from(item.slice) < pieces)
                                && seq.windows(2).all(|pair| pair[0].at < pair[1].at),
                                "切片序列按相对 tick 递增，切片编号从零开始，不同时使用 repeat 或 interval")?;
                        }
                        budget(
                            "audio_placements",
                            0,
                            total,
                            max_groups * 128,
                        )?;
                        ensure(
                            n > 0
                                && times > 0
                                && (steps.is_some() || pieces * times == 1 || interval.is_some_and(|t| t > 0)),
                            "多次放置需提供正数 interval，切片数与重复次数须为正",
                        )?;
                        let points = tuning.as_ref().unwrap_or(&src.tuning).curve.len().saturating_mul(total);
                        budget("audio_pitch_points",pitch_points.get(),points,super::tool_contract::MAX_BATCH_ITEMS)?;
                        pitch_points.set(pitch_points.get() + points);
                        let mut edges = vec![lo];
                        if let Some(points) = cuts {
                            edges.extend(points);
                        } else {
                            for i in 1..n {
                                edges.push(lo + ((hi - lo) as u128 * i as u128 / n as u128) as u64);
                            }
                        }
                        edges.push(hi);
                        ensure(
                            edges.windows(2).all(|e| e[0] < e[1]),
                            "切点须在区间内严格递增",
                        )?;
                        for i in 0..total {
                            let step = steps.as_ref().map(|seq| &seq[i]);
                            let index = step.map_or(i % pieces, |step| usize::from(step.slice));
                            let pair = &edges[index..index+2];
                            let length = step.and_then(|v| v.length).or(*length);
                            let semitones = step.and_then(|v| v.semitones).or(*semitones);
                            let gain_db = step.and_then(|v| v.gain_db).or(*gain_db);
                            let mut c = src.clone();
                            if let Some(token)=label { c.label.clone_from(token); }
                            let delta = match step {
                                Some(step) => step.at,
                                None => interval.unwrap_or(0).checked_mul(i as u32).ok_or("放置位置溢出")?,
                            };
                            c.start = start.checked_add(delta).ok_or("放置位置溢出")?;
                            ensure(c.start < timing.end_tick(), "放置超出时间轴")?;
                            c.start_remainder = 0;
                            if pair != [src.offset, src.offset + src.frames] {
                                c.offset = pair[0];
                                c.frames = pair[1] - pair[0];
                                ensure(c.warp.is_empty(), "有锚点的片段请先渲染回轨再按源帧裁剪")?;
                                c.stretch_ticks = None;
                                c.loop_ticks = None;
                                c.loop_phase_frames = 0;
                                c.fade_in_ms = FadeDuration::default();
                                c.fade_out_ms = FadeDuration::default();
                            }
                            if let Some(ticks) = length {
                                ensure(
                                    ticks > 0
                                        && ticks <= timing.end_tick() - c.start
                                        && c.loop_ticks.is_none(),
                                    "目标音长越界或源片段已循环",
                                )?;
                                c.stretch_ticks = Some(ticks);
                            }
                            if let Some(p) = semitones {
                                c.semitones = p;
                            }
                            if let Some(value) = tuning { c.tuning = value.clone(); }
                            if let Some(markers) = warp { c.warp.clone_from(markers); }
                            if step.is_some_and(|v|v.reverse) { c.tuning.reverse = !c.tuning.reverse; }
                            c.tuning.validate(c.semitones, c.source_frames)?;
                            if let Some(db) = gain_db {
                                c.gain_centidb = gain(db)?;
                            }
                            if let Some(v) = fade_in_ms {
                                c.fade_in_ms = *v;
                            }
                            if let Some(v) = fade_out_ms {
                                c.fade_out_ms = *v;
                            }
                            // 投影时 AddAudioClip 会分配新 ID。命令保留原 ID，供重基时复查来源。
                            let right = push(Change::AddAudioClip {
                                track: target.unwrap_or(owner),
                                clip: c,
                            })?
                            .ok_or("片段放置失败")?;
                            if *crossfade_previous && let Some(left) = previous {
                                fades.push(Change::CrossfadeAudioClips { left, right });
                            }
                            previous = Some(right);
                        }
                    }
                    Operation::Split { clip, at } => {
                        let (track, _) = source(*clip)?;
                        ensure(
                            target.is_none_or(|t| t == track)
                                && !at.is_empty()
                                && at.windows(2).all(|w| w[0] < w[1]),
                            "请提供同轨严格递增的拆分 tick",
                        )?;
                        // 从右往左拆，左段始终保留原 ID。
                        for tick in at.iter().rev() {
                            push(Change::SplitAudioClip {
                                clip: *clip,
                                at: *tick,
                            })?;
                        }
                    }
                    Operation::Edit {
                        clip,
                        warp,
                        start,
                        length,
                        semitones,
                        tuning,
                        gain_db,
                        fade_in_ms,
                        fade_out_ms,
                    } => {
                        let (owner, src) = source(*clip)?;
                        let id = *clip;
                        let to = target.unwrap_or(owner);
                        ensure(
                            start.is_some()
                                || warp.is_some()
                                || to != owner
                                || length.is_some()
                                || semitones.is_some() || tuning.is_some()
                                || gain_db.is_some()
                                || fade_in_ms.is_some()
                                || fade_out_ms.is_some(),
                            "缺少音频编辑参数",
                        )?;
                        if start.is_some() || to != owner {
                            let start = start.unwrap_or(src.start);
                            ensure(start < timing.end_tick(), "移动超出时间轴")?;
                            push(if to == owner {
                                Change::MoveClip { clip: id, start }
                            } else {
                                Change::MoveClipToTrack {
                                    clip: id,
                                    track: to,
                                    start,
                                }
                            })?;
                        }
                        if length.is_some() || semitones.is_some() || tuning.is_some() {
                            ensure(src.loop_ticks.is_none(), "请先解除音频循环")?;
                            push(Change::SetAudioStretch {
                                clip: id,
                                ticks: *length,
                                semitones: *semitones,
                                tuning: tuning.clone(),
                            })?;
                        }
                        if let Some(markers) = warp {
                            push(Change::SetAudioWarp {
                                clip: id,
                                markers: markers.clone(),
                            })?;
                        }
                        if let Some(db) = gain_db {
                            push(Change::SetAudioClipGain {
                                clip: id,
                                gain_centidb: gain(*db)?,
                            })?;
                        }
                        if fade_in_ms.is_some() || fade_out_ms.is_some() {
                            push(Change::SetAudioClipFades {
                                clip: id,
                                fade_in_ms: fade_in_ms.unwrap_or(src.fade_in_ms),
                                fade_out_ms: fade_out_ms.unwrap_or(src.fade_out_ms),
                            })?;
                        }
                    }
                    Operation::Crossfade { left, right } => {
                        source(*left)?;
                        source(*right)?;
                        budget("crossfades", fades.len(), 1, max_groups * 128)?;
                        fades.push(Change::CrossfadeAudioClips {
                            left: *left,
                            right: *right,
                        });
                    }
                }
            }
            ensure(
                !commands.is_empty() || !fades.is_empty(),
                "请提供有效音频改动",
            )?;
            budget(
                "batch_groups",
                groups.len(),
                commands.len().div_ceil(128) + fades.len().div_ceil(128),
                max_groups,
            )?;
            for change in &fades {
                draft.apply(change.clone())?;
            }
            draft.validate()?;
            for c in draft
                .tracks
                .iter()
                .flat_map(|t| &t.audio_clips)
                .filter(|c| c.stretch_ticks.is_some())
            {
                if song.audio_clip(c.id).is_none_or(|(_, src)| src != c) {
                    super::engine::Engine::validate_stretch(c, &timing)?;
                }
            }
            for changes in commands.chunks(128).chain(fades.chunks(128)) {
                budget("batch_groups", groups.len(), 1, max_groups)?;
                groups.push(PlannedGroup {
                    title: lane.title.clone(),
                    rationale: String::new(),
                    depends_on: vec![],
                    changes: changes.to_vec(),
                });
            }
        }
        Ok(groups)
    }
}
