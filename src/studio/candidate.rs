use std::{borrow::Cow, collections::BTreeMap, ops::Range, sync::Arc};

use crate::project::{Result, ensure};

#[path = "impact.rs"]
mod impact;
pub(super) use impact::WriteScope;
use serde::{Deserialize, Serialize};

use super::{
    agent_evidence::ReadEvidence,
    music::Part,
    song::{
        BuiltinInstrument, Change, MidiControlPoint, MidiController, Mix, Note, NoteEdit, Section, SectionClip, Song, TimeMap,
        MixAutomationLane, ParamTarget, TimingPoint, Track, TrackRole, TrackSend,
    },
    workbench::Workbench,
};

#[derive(schemars::JsonSchema, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NoteOperation {
    Insert { note: Note, expression:Option<super::mpe::Expression> },
    Edit { before: Note, after: Note },
    Delete { note: Note },
}

#[derive(Debug)]
pub(super) struct OperationError {
    pub index: usize,
    pub cause: Box<dyn std::error::Error>,
}

impl std::fmt::Display for OperationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "操作 {}：{}", self.index, self.cause)
    }
}

impl std::error::Error for OperationError {}

pub(super) fn indexed<T>(index: usize, result: Result<T>) -> Result<T> {
    result.map_err(|cause| OperationError { index: index + 1, cause }.into())
}

impl NoteOperation {
    pub(super) fn change(self, clip: u32) -> Change {
        match self {
            Self::Insert { note,.. } => Change::InsertNote { clip, note },
            Self::Edit { before, after } => Change::EditNote(NoteEdit { clip, before, after }),
            Self::Delete { note } => Change::DeleteNote { clip, note },
        }
    }
}

pub(super) fn apply_notes(
    song: &mut Song,
    clip: u32,
    operations: impl IntoIterator<Item = NoteOperation>,
) -> Result<()> {
    for (index, operation) in operations.into_iter().enumerate() {
        if let NoteOperation::Insert{note,expression:Some(curve)}=operation{
            let id=indexed(index,song.apply(Change::InsertNote{clip,note}))?.ok_or("没有分配新音符 ID")?;
            indexed(index,song.apply(Change::SetNoteExpression{clip,note:id,expression:Some(curve)}))?;
        }else{
            indexed(index, song.apply(operation.change(clip)))?;
        }
    }
    Ok(())
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Candidate {
    pub groups: Vec<CandidateGroup>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct CandidateGroup {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) batch_cost: Option<[usize;2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) write_scope: Option<WriteScope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) vocal_target: Option<(u32, Range<u32>)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) calibration_windows: Vec<Range<u32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    calibration_stamp: Option<String>,
    pub id: u32,
    pub title: String,
    pub rationale: String,
    pub enabled: bool,
    pub depends_on: Vec<u32>,
    pub clip: u32,
    pub track: u32,
    pub edits: Vec<CandidateEdit>,
    scope: Range<u32>,
    before: Vec<Note>,
    #[serde(default,skip_serializing_if="std::collections::BTreeMap::is_empty")]
    before_expression:std::collections::BTreeMap<u32,super::mpe::Expression>,
    pub clip_start: u32,
    clip_length: u32,
    timing: (u32, u32),
    #[serde(default, skip_serializing_if = "<[TimingPoint]>::is_empty")]
    timing_points: std::sync::Arc<[TimingPoint]>,
    changes: Vec<Change>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) humming: Option<HummingTarget>,
    dependency: Option<GroupDependency>,
    section: Option<(Section, TrackRole, SectionClip)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    section_pedal: Option<SectionPedal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) arrangement_progression: Option<String>,
    transition_target: Option<TransitionTarget>,
    variation: Option<VariationTarget>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    staged_section_target: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    staged_notes: Vec<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    allocated: Option<Range<u32>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    bound_ids: Vec<BoundId>,
    #[serde(skip)]
    projected_allocation: Option<Range<u32>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) read_evidence: Vec<ReadEvidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) tone: Option<Box<super::tone::Evidence>>,
}

#[derive(Clone, Serialize, Deserialize)]
struct BoundId(u32, u32, #[serde(default, skip_serializing_if = "Option::is_none")] Option<Range<u32>>);

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct HummingTarget {
    // 暂存 ID 仅属于当前投影。恢复候选时从各组实际创建结果重建。
    #[serde(skip)]
    pub(super) projected_clip: Option<u32>,
    pub track: Option<u32>,
    #[serde(default)]
    micros_per_quarter: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) audio_source: Option<super::song::AudioClip>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) transcription: Option<Arc<super::transcription::Evidence>>,
}

#[derive(Clone, Serialize, Deserialize)]
struct SectionPedal {
    before: Vec<MidiControlPoint>,
    after: Vec<MidiControlPoint>,
}

#[derive(Clone, Serialize, Deserialize)]
struct VariationTarget {
    window: Range<u32>,
    by_id: bool,
    evidence: VariationEvidence,
}

#[derive(Clone, Serialize, Deserialize)]
enum VariationEvidence {
    Melody(Vec<i32>),
    Offbeat,
    Transform { kind:String, amount:i32, groove:Vec<i32> },
}

#[derive(Clone, Serialize, Deserialize)]
struct TransitionTarget {
    section: u32,
    start_bar: u32,
    evidence: TransitionEvidence,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) enum TransitionEvidence {
    Position,
    Basses((u32, u32)),
    Voices {
        source: Vec<u32>,
        slash_bass: Option<u32>,
    },
}

#[derive(Clone, Serialize, Deserialize)]
enum GroupDependency {
    Mix {
        before: Mix,
        measured: Option<Arc<Song>>,
    },
    Calibrated(Arc<Song>),
    Project(Arc<Song>),
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CandidateEdit {
    pub before: Option<Note>,
    pub after: Note,
    pub deleted: bool,
}

type GroupProjection = std::result::Result<Option<(u32, u32)>, String>;

fn section_instrument(role:TrackRole)->BuiltinInstrument {
    match role {
        TrackRole::Drums => BuiltinInstrument::AcousticDrums,
        TrackRole::Chords => BuiltinInstrument::Piano,
        TrackRole::Bass => BuiltinInstrument::ElectricBass,
        _ => BuiltinInstrument::Synth,
    }
}

impl Candidate {
    pub(super) fn collect_instruments(&self,ids:&mut std::collections::BTreeSet<String>){
        for group in &self.groups {
            for change in &group.changes {
                let (builtin,preset)=match change {
                    Change::SetTrackInstrument{builtin,preset,..}=>(*builtin,*preset),
                    Change::LoadPads{..}=>(BuiltinInstrument::CustomDrums,None),
                    Change::AddTrack=>(BuiltinInstrument::Synth,None),
                    _=>continue,
                };
                if let Some(p)=super::instrument::profile(builtin,preset){ids.insert(p.id.into());}
            }
            if let Some((_,role,SectionClip::OnNewTrack))=&group.section
                && let Some(p)=super::instrument::profile(section_instrument(*role),None) {ids.insert(p.id.into());}
            if let Some(h)=group.humming.as_ref().filter(|h|h.track.is_none()) {
                let (builtin,preset,_)=h.transcription.as_ref().map_or((BuiltinInstrument::Synth,None,TrackRole::Lead),|e|e.instrument());
                if let Some(p)=super::instrument::profile(builtin,preset){ids.insert(p.id.into());}
            }
        }
    }
    pub(super) fn has_transition(&self) -> bool {
        self.groups
            .iter()
            .any(|group| group.enabled && group.transition_target.is_some())
    }

    pub(super) fn check_measurements(&self, wb:&Workbench)->Result<()> {
        for group in self.groups.iter().filter(|g|g.enabled) {
            group.check_calibration(wb)?;
        }
        Ok(())
    }

    pub(super) fn measured_mix(&self) -> bool {
        self.groups.iter().any(|group| {
            group.enabled
                && matches!(
                    &group.dependency,
                    Some(GroupDependency::Mix { measured: Some(_), .. } | GroupDependency::Calibrated(_))
                )
        })
    }

    pub(super) fn needs_plugin_check(&self) -> bool {
        self.groups
            .iter()
            .filter(|group| group.enabled)
            .any(|group| {
                matches!(group.section, Some((_, _, SectionClip::OnNewTrack)))
                    || group.changes.iter().any(needs_plugin_check)
            })
    }
    pub fn range(&self) -> Range<u32> {
        self.groups
            .iter()
            .filter(|g| g.enabled)
            .map(CandidateGroup::range)
            .reduce(|a, b| a.start.min(b.start)..a.end.max(b.end))
            .unwrap_or_else(|| self.groups[0].range())
    }
}

impl CandidateGroup {
    // 只读预览不能改变候选版本。重新分配的范围只记录在引用它的新编辑里。
    pub(super) fn bind_projection(&mut self, range: Range<u32>, clip: u32) {
        if self.allocated.is_some() || self.humming.is_some() {
            self.projected_allocation = (self.allocated.as_ref() != Some(&range)).then_some(range);
        }
        if let Some(target) = &mut self.humming {
            target.projected_clip = self.enabled.then_some(clip);
        }
    }

    fn allocation(&self) -> Option<&Range<u32>> {
        self.projected_allocation.as_ref().or(self.allocated.as_ref())
    }

    pub(super) fn created_ids(&self) -> Vec<u32> {
        self.allocation().cloned().unwrap_or_default().collect()
    }

    pub(super) fn charge(&mut self, input:[usize;2]) {
        let actual=self.cost();
        self.batch_cost=Some([input[0].max(actual[0]),input[1].max(actual[1])]);
    }
    pub(super) fn join_team(&mut self,song:&Song,other:Self)->Result<()> {
        let a=self.write_scope.as_mut().ok_or("缺少声部授权")?;
        let b=other.write_scope.as_ref().ok_or("缺少声部授权")?;
        ensure(self.track==other.track && self.clip==other.clip && a.track==b.track && a.clip==b.clip
            && a.clip==Some(self.clip) && a.notes.is_empty() && b.notes.is_empty()
            && self.changes.is_empty() && other.changes.is_empty(),"不可合并不同授权的候选")?;
        let left=a.range.as_mut().ok_or("缺少声部范围")?;
        let right=b.range.as_ref().ok_or("缺少声部范围")?;
        ensure(left.end==right.start,"不能跨越未授权范围合并")?;
        left.end=right.end;
        let (_,clip)=song.clip(self.clip).ok_or("目标片段已变化")?;
        self.scope.start=self.scope.start.min(other.scope.start);
        self.scope.end=self.scope.end.max(other.scope.end);
        self.before=notes_in(&song.pattern(clip).notes,&self.scope);
        self.before_expression.extend(other.before_expression);
        self.edits.extend(other.edits);
        self.read_evidence.extend(other.read_evidence);
        self.title=format!("协作 · 轨道 #{} · {}",self.track,song.bar_span(left.clone()));
        self.rationale.push('\n');
        self.rationale.push_str(&other.rationale);
        self.batch_cost=None;
        Ok(())
    }

    pub(super) fn cost(&self) -> [usize;2] {
        // 只计编辑载荷，避免重复计算重基用的工程快照。
        self.batch_cost.unwrap_or_else(||super::tool_contract::cost(&self.title,
            &serde_json::json!({"edits":self.edits,"changes":self.changes,"rationale":self.rationale}),self.depends_on.len()))
    }

    pub(super) fn mark_staged_references(&mut self, base: &Song) {
        if let Some((_, _, target)) = &self.section {
            self.staged_section_target = match target {
                SectionClip::OnTrack(id) => !base.tracks.iter().any(|track| track.id == *id),
                SectionClip::Existing(id) => base.clip(*id).is_none(),
                SectionClip::OnNewTrack => false,
            };
            self.staged_notes = self.before.iter().filter(|note| note.id >= base.next_id)
                .map(|note| note.id).collect();
        }
    }

    pub(super) fn relies_on_created_track(&self, earlier: &Self) -> bool {
        self.staged_section_target && self.section.as_ref().is_some_and(|(_, role, _)| {
            earlier.section.as_ref().is_some_and(|(_, earlier_role, _)| earlier_role == role)
        })
    }

    fn resolve_staged_references(&self, song: &Song) -> Result<Cow<'_, Self>> {
        if !self.staged_section_target && self.staged_notes.is_empty() {
            return Ok(Cow::Borrowed(self));
        }
        let mut group = self.clone();
        let Some((section, role, target)) = &self.section else {
            return Err("存档缺少对应段落".into());
        };
        if self.staged_section_target {
            let resolved = song.section_clip(*role, &self.range())?;
            match (*target, resolved) {
                (SectionClip::OnTrack(_), SectionClip::OnTrack(track)) => group.track = track,
                (SectionClip::Existing(_), SectionClip::Existing(clip)) => {
                    group.clip = clip;
                    group.track = song.clip(clip).ok_or("存档依赖的候选片段不存在")?.0.id;
                }
                _ => return Err("存档依赖的候选轨道或片段已变化".into()),
            }
            group.section = Some((section.clone(), *role, resolved));
        }
        if !self.staged_notes.is_empty() {
            let (_, clip) = song.clip(group.clip).ok_or("存档依赖的候选片段不存在")?;
            let current = notes_overlapping(&song.pattern(clip).notes, &group.scope);
            ensure(current.len() == group.before.len(), "存档依赖的音符范围已变化")?;
            let mut remapped = BTreeMap::new();
            for (expected, actual) in group.before.iter_mut().zip(current) {
                if self.staged_notes.contains(&expected.id) {
                    ensure(Note { id: actual.id, ..*expected } == actual, "存档依赖的候选音符已变化")?;
                    remapped.insert(expected.id, actual.id);
                    expected.id = actual.id;
                }
            }
            for edit in &mut group.edits {
                if let Some(before) = &mut edit.before
                    && let Some(&id) = remapped.get(&before.id)
                {
                    before.id = id;
                    edit.after.id = id;
                }
            }
        }
        Ok(Cow::Owned(group))
    }

    pub(super) fn limit_to_section(
        &mut self,
        section: &Section,
        role: TrackRole,
        context: &ClipContext,
    ) {
        self.section = Some((section.clone(), role, SectionClip::Existing(context.clip)));
        self.before = notes_overlapping(&context.notes, &self.scope);
    }

    pub(super) fn humming(song: &Song, target: Option<u32>, start: u32, length: u32, notes: Vec<Note>) -> Self {
        Self {
            batch_cost: None, write_scope: None, vocal_target: None, calibration_windows: vec![], calibration_stamp:None,
            id: 1, title: "哼唱旋律".into(), rationale: "根据麦克风音高和原始节奏生成".into(), enabled: true,
            depends_on: Vec::new(), clip: 0, track: target.unwrap_or(0),
            edits: notes.into_iter().map(|after| CandidateEdit { before: None, after, deleted: false }).collect(),
            scope: 0..length, before: Vec::new(), before_expression:Default::default(), clip_start: start, clip_length: length,
            timing: (song.time_sig_num, song.time_sig_den), timing_points: song.timing_points.clone(), changes: Vec::new(),
            humming: Some(HummingTarget { projected_clip: None, track: target, micros_per_quarter: song.timing().micros_per_quarter, audio_source: None, transcription: None }), dependency: None, section: None, section_pedal: None, arrangement_progression: None,
            transition_target: None, variation: None, staged_section_target: false, staged_notes: Vec::new(), allocated: None, projected_allocation: None, bound_ids: Vec::new(), read_evidence: Vec::new(), tone: None,
        }
    }

    pub(super) fn new_section_clip(
        song: &Song,
        section: &Section,
        role: TrackRole,
        target: SectionClip,
        range: Range<u32>,
        edits: Vec<CandidateEdit>,
    ) -> Self {
        let length = range.end - range.start;
        let track = match target {
            SectionClip::OnTrack(id) => id,
            _ => 0,
        };
        Self {
            batch_cost: None, write_scope: None, vocal_target: None, calibration_windows: vec![], calibration_stamp:None,
            id: 0,
            title: String::new(),
            rationale: String::new(),
            enabled: true,
            depends_on: Vec::new(),
            clip: 0,
            track,
            edits,
            scope: 0..length,
            before: Vec::new(),before_expression:Default::default(),
            clip_start: range.start,
            clip_length: length,
            timing: (song.time_sig_num, song.time_sig_den),
            timing_points: song.timing_points.clone(),
            changes: Vec::new(),
            humming: None,
            dependency: None,
            section: Some((section.clone(), role, target)),
            section_pedal: None,
            arrangement_progression: None,
            transition_target: None,
            variation: None,
            staged_section_target: false,
            staged_notes: Vec::new(), allocated: None, projected_allocation: None, bound_ids: Vec::new(),
            read_evidence: Vec::new(), tone: None,
        }
    }

    pub(super) fn set_section_pedal(&mut self, song: &Song, mut points: Vec<MidiControlPoint>) {
        for point in &mut points {
            point.tick += self.scope.start;
        }
        self.section_pedal = Some(SectionPedal {
            before: self.pedal_points(song, self.clip).filter(|point| self.scope.contains(&point.tick)).collect(),
            after: points,
        });
    }

    fn pedal_points<'a>(&self, song: &'a Song, clip: u32) -> impl Iterator<Item = MidiControlPoint> + 'a {
        song.clip(clip).into_iter().flat_map(|(_, clip)| &song.pattern(clip).midi_controls)
            .filter(|event| event.controller == MidiController::Cc(64))
            .map(|event| MidiControlPoint { tick: event.tick, value: event.value })
    }

    pub(super) fn section_id(&self) -> Option<u32> {
        self.section.as_ref().map(|(section, _, _)| section.id)
    }

    pub(super) fn arrangement_target(&self) -> Option<(u32, &str, Part)> {
        let (section, role, _) = self.section.as_ref()?;
        let part = [Part::Chords, Part::Bass, Part::Drums]
            .into_iter()
            .find(|part| part.role() == *role)?;
        (self.transition_target.is_none() && self.enabled)
            .then_some((section.id, section.name.as_str(), part))
    }

    pub(super) fn replace_arrangement(&mut self, replacement: Self) -> Result<()> {
        let inserted = |edit: &&CandidateEdit| edit.before.is_none();
        ensure(
            !self.edits.iter().filter(inserted).eq(replacement.edits.iter().filter(inserted)),
            "这个声部已采用所选律动，请选择另一种律动",
        )?;
        self.edits.retain(|edit| edit.before.is_some());
        self.edits.extend(
            replacement.edits.into_iter().filter(|edit| edit.before.is_none()),
        );
        self.rationale = replacement.rationale;
        self.section_pedal = replacement.section_pedal;
        Ok(())
    }

    pub(super) fn limit_arrangement_redo(&mut self, range: Range<u32>) -> Result<()> {
        let whole = self.range();
        ensure(whole.start <= range.start && range.start < range.end && range.end <= whole.end,
            "请输入该伴奏声部内的全曲小节")?;
        let scope = range.start - self.clip_start..range.end - self.clip_start;
        let fits = |note: Note| scope.contains(&note.start) && note.start + note.length <= scope.end;
        self.edits.retain(|edit| fits(edit.after) && edit.before.is_none_or(fits));
        if let Some(pedal) = &mut self.section_pedal {
            let prior = pedal.before.iter().rfind(|point| point.tick < scope.end).map_or(0, |point| point.value);
            pedal.after.retain(|point| scope.contains(&point.tick));
            let next = pedal.after.last().map_or_else(|| {
                pedal.before.iter().rfind(|point| point.tick < scope.start).map_or(0, |point| point.value)
            }, |point| point.value);
            pedal.after.extend(pedal.before.iter().copied().filter(|point| !scope.contains(&point.tick)));
            if prior != next && scope.end < self.scope.end && !pedal.after.iter().any(|point| point.tick == scope.end) {
                pedal.after.push(MidiControlPoint { tick: scope.end, value: prior });
            }
            pedal.after.sort_unstable_by_key(|point| point.tick);
        }
        ensure(!self.edits.is_empty(), "所选小节没有可重做的完整音符")
    }

    pub(super) fn section_name(&self) -> Option<&str> {
        self.section
            .as_ref()
            .map(|(section, _, _)| section.name.as_str())
    }

    pub(super) fn set_transition_target(
        &mut self,
        section: &Section,
        evidence: TransitionEvidence,
    ) {
        self.transition_target = Some(TransitionTarget {
            section: section.id,
            start_bar: section.start_bar,
            evidence,
        });
    }

    pub(super) fn is_memory_suggestion(&self) -> bool {
        matches!(self.changes.as_slice(), [Change::SetMemory { .. }])
    }

    pub fn details(&self) -> Vec<String> {
        if let Some((_, _, target)) = &self.section {
            match target {
                SectionClip::OnNewTrack => {
                    return vec!["新增伴奏 MIDI 片段".into()];
                }
                SectionClip::OnTrack(_) => return vec!["在现有轨道新增 MIDI 片段".into()],
                SectionClip::Existing(_) => (),
            }
        }
        review_changes(&self.changes)
            .iter()
            .filter_map(|change| match change {
                Change::AddTrack => Some("新增 MIDI 轨道".into()),
                Change::AddAudioTrack => Some("新增音频轨道".into()),
                Change::AddAudioClip {track,clip} => Some(format!("{}源 #{} · 帧 {}–{} → 轨道 #{} · {} tick · {} · {:+.2} dB",if clip.label.is_empty(){String::new()}else{format!("{} · ",clip.label)},clip.id,clip.offset,clip.offset+clip.frames,track,clip.start,clip.tuning.describe(clip.semitones),clip.gain_centidb as f64/100.)),
                Change::SplitAudioClip {clip,at} => Some(format!("音频 #{clip} · 在 {at} tick 拆分")),
                Change::SetAudioClipGain {clip,gain_centidb} => Some(format!("音频 #{clip} · 增益 {:+.2} dB",*gain_centidb as f64/100.)),
                Change::SetAudioClipFades {clip,fade_in_ms,fade_out_ms} => Some(format!("音频 #{clip} · 淡入 {:.2} ms · 淡出 {:.2} ms", f64::from(*fade_in_ms),f64::from(*fade_out_ms))),
                Change::CrossfadeAudioClips {left,right} => Some(format!("音频 #{left} 和 #{right} 交叉淡化")),
                Change::AddBus => Some("新增 Bus".into()),
                Change::AddEffect { track, source } => Some(match source {
                    super::song::EffectSource::Builtin { effect } => format!("轨道 #{track} 添加 {}", effect.label()),
                    super::song::EffectSource::Vst3 { path, .. } => format!("轨道 #{track} 添加 {}", std::path::Path::new(path).file_stem().unwrap_or_default().to_string_lossy()),
                }),
                Change::MoveEffect { track, effect_id, index } => Some(format!("轨道 #{track} 将效果器 #{effect_id} 移至第 {} 位", index + 1)),
                Change::RemoveEffect { track, effect_id } => Some(format!("轨道 #{track} 移除效果器 #{effect_id}")),
                Change::SetTrack { name, .. } => Some(format!("设置轨道名称 {name}")),
                Change::SetAudioWarp { clip, markers } => Some(format!("音频 #{clip} · 局部对拍 · {} 个锚点", markers.len())),
                Change::SetAudioStretch { clip, ticks, semitones, tuning } => {
                    let mut desc = format!("音频片段 #{clip}");
                    if let Some(n) = ticks { desc.push_str(&format!(" · 跟速至 {n} tick")); }
                    match (semitones, tuning) {
                        (Some(s), Some(t)) => desc.push_str(&format!(" · 移调 {}", t.describe(*s))),
                        (Some(s), None) => desc.push_str(&format!(" · 粗调 {s:+} 半音 · 保留原调音")),
                        (None, Some(t)) => desc.push_str(&format!(" · 保留粗调 · 微调 {}", t.describe(0))),
                        _ => desc.push_str(" · 保留原调音"),
                    }
                    Some(desc)
                },
                Change::SetMemory { memory, .. } => memory.last().map(|text| format!("工程偏好 · {text}")),
                Change::DeleteTrack { track } => {
                    let mut detail = format!("移除轨道 #{track}");
                    if let Some(GroupDependency::Project(song)) = &self.dependency {
                        for (source, _, _, lane) in bus_inputs(song, *track) {
                            if lane.is_some() {
                                detail.push_str(&format!("，停用轨道 #{source} 至该 Bus 的发送自动化"));
                            }
                        }
                    }
                    Some(detail)
                }
                Change::SetTrackOutput { track, bus } => Some(match bus {
                    Some(bus) => format!("轨道 #{track} → Bus #{bus}"),
                    None => format!("轨道 #{track} → 主输出"),
                }),
                Change::SetMaster { db } => Some(format!("主输出 · {db} dB")),
                Change::SetSidechain { track, effect_id, sidechain } => Some(match sidechain {
                    Some(link) => format!("轨道 #{} → 通道 #{track} 效果器 #{effect_id} 侧链输入 {}", link.source, link.port),
                    None => format!("断开通道 #{track} 效果器 #{effect_id} 的侧链"),
                }),
                Change::SetTrackSend { track, bus, db, tap } => Some(match db {
                    Some(db) => {
                        use super::song::SendTap::*;
                        let stage = match tap {
                            Some(PreFx) => "效果前", Some(PreFader) => "推子前", Some(PostFader) => "推子后", None => "",
                        };
                        format!("轨道 #{track} {stage}发送至 Bus #{bus} · {db} dB")
                    }
                    None => {
                        let detached = matches!(&self.dependency, Some(GroupDependency::Project(song))
                            if song.tracks.iter().any(|t|t.id==*track && t.mix_automation.iter()
                                .any(|lane|lane.target == super::song::ParamTarget::Send {bus:*bus})));
                        format!("移除轨道 #{track} 至 Bus #{bus} 的发送{}", if detached {"，并停用这条发送的自动化"} else {""})
                    },
                }),
                Change::AddClip { start, length, .. } => {
                    Some(format!("在 {start} tick 新增 {length} ticks 的 MIDI 片段"))
                }
                Change::MoveClip { clip, start } | Change::MoveClipToTrack { clip, start, .. } => {
                    Some(format!("移动片段 #{clip} 到 {start} tick"))
                }
                Change::ResizeClip { clip, length } => {
                    Some(format!("将片段 #{clip} 时长设为 {length} ticks"))
                }
                Change::DuplicateClip { clip, .. } => Some(format!("复制片段 #{clip}")),
                Change::DeleteClip { clip } => Some(format!("删除片段 #{clip}")),
                Change::PluginParameter { track, value } => Some(format!(
                    "轨道 #{track} 参数 {} 调至 {:.3}",
                    value.parameter,
                    f64::from(value.value) / f64::from(super::song::PARAMETER_SCALE)
                )),
                Change::LoadPads {pads,..} => Some(format!("替换 {} 个采样键区",pads.len())),
                Change::SetStepGrid {clip,grid} => Some(format!("片段 #{clip} · {} 行步进 · 每步 {} tick · Swing {} tick · 种子 {}",grid.rows.len(),grid.step,grid.swing,grid.seed)),
                Change::EditRange {edit} => Some(format!("{} 轨 · {}–{} tick",edit.tracks.len(),edit.start,edit.end)),
                Change::ConfigureSample {key,settings:s,..} => {
                    use super::drum_pads::SampleMode;
                    let mode = match s.mode { SampleMode::OneShot=>"单次", SampleMode::Gate=>"门控", SampleMode::Loop=>"循环" };
                    let keys = if s.chromatic { format!("{}–{}",s.low_key,s.high_key) } else { key.to_string() };
                    Some(format!("采样键 {key} · {mode}{} · 键区 {keys} · 根音 {} · 力度 {}–{} · 轮替 {} · 淡化 {} 帧 · {:+.2} dB · 声像 {} · {} 音分 · 随机 {} 音分 / {:.2} dB · 复音 {} · 互斥 {} · 起音 {} ms · 衰减 {} ms · 保持 {}% · 释放 {} ms",
                        if s.reverse {"倒放"} else {""},s.root.unwrap_or(*key),s.low_velocity,s.high_velocity,s.round_robin,s.loop_crossfade_frames,
                        f64::from(s.gain_centidb)/100.,s.pan,s.tune_cents,s.random_cents,f64::from(s.random_centidb)/100.,s.polyphony,s.choke,
                        s.attack_ms,s.decay_ms,s.sustain,s.release_ms))
                }
                Change::SetTrackInstrument { builtin, preset, .. } => Some(format!("音色 → {}", super::instrument::name(*builtin, *preset))),
                Change::Plugin { patch: Some((name,_)), .. } => Some(format!("音色 → {name}")),
                Change::Plugin { instrument: true, path: Some(path), .. } => Some(format!("音色 → {}", std::path::Path::new(path).file_stem().unwrap_or_default().to_string_lossy())),
                Change::SetInstrumentMacro { r#macro, value, .. } => Some(format!("{} → {value}", r#macro.label())),
                Change::SetMidiControls { clip, controller, points }
                | Change::ReplaceMidiControlRange { clip, controller, points, .. } => Some(format!(
                    "片段 #{clip} · {} · {} 个控制点", controller.label(), points.len()
                )),
                Change::SetAutomation { track, lane } => Some(automation_summary(*track, lane.target(), lane.points.len())),
                Change::Mix { track, mix } => match &self.dependency {
                    Some(GroupDependency::Calibrated(before)) => before.tracks.iter()
                        .find(|t| t.id == *track)
                        .map(|t| format!("轨道 #{track} 推子 {} → {} dB", t.mix.db, mix.db)),
                    _ => None,
                },
                Change::SetMixAutomation { track, lane } => Some(automation_summary(*track, lane.target, lane.points.len())),
                _ => None,
            })
            .collect()
    }
    pub(super) fn supplies_performance(&self,track:u32)->bool{
        self.enabled && (self.track==track && !self.edits.is_empty() || self.changes.iter().any(|change|matches!(change,
            Change::SetTrackInstrument{track:id,..} | Change::LoadPads{track:id,..}
            | Change::SetInstrumentMacro{track:id,..} | Change::Plugin{track:id,instrument:true,..}
                if *id==track)))
    }

    pub fn mixes(&self) -> Option<(Mix, Mix)> {
        match (&self.dependency, self.changes.as_slice()) {
            (Some(GroupDependency::Mix { before, .. }), [Change::Mix { mix, .. }]) => {
                Some((*before, *mix))
            }
            _ => None,
        }
    }

    pub fn range(&self) -> Range<u32> {
        self.clip_start + self.scope.start..self.clip_start + self.scope.end
    }

    pub(super) fn check_calibration(&self, wb:&Workbench)->Result<()> {
        if let Some(stamp) = &self.calibration_stamp
            && let Some(GroupDependency::Project(before)) = &self.dependency {
            let basis = if self.is_memory_suggestion() { &wb.project } else { before.as_ref() };
            ensure(&super::workbench::MixJob::team_stamp(wb,basis)?==stamp,
                "听辨素材已变化，请重新试听")?;
        }
        if let Some(GroupDependency::Calibrated(song) | GroupDependency::Mix{measured:Some(song),..})=&self.dependency {
            let expected=self.calibration_stamp.as_ref().ok_or("缺少校准素材指纹，请重新测量")?;
            let actual=super::workbench::MixJob::team_stamp(wb,song)
                .map_err(|e|format!("无法复核校准素材，请恢复后重新测量。{e}"))?;
            ensure(&actual==expected,"校准素材已改变，原测量失效，请重新测量")?;
        }
        Ok(())
    }

    pub(super) fn bind_listening(&mut self, stamp:String, range:Range<u32>) {
        self.scope=range;
        self.calibration_stamp=Some(stamp);
    }

    pub(super) fn set_calibration(&mut self, range: Range<u32>, song: &Song, stamp:String) {
        self.calibration_stamp=Some(stamp);
        self.scope = range;
        self.dependency = Some(GroupDependency::Calibrated(Arc::new(song.clone())));
    }

    pub(super) fn set_mix_window(&mut self, range: Range<u32>, measured_song: &Song, stamp:String) {
        self.calibration_stamp=Some(stamp);
        self.scope = range;
        if let Some(GroupDependency::Mix { measured, .. }) = &mut self.dependency {
            *measured = Some(Arc::new(measured_song.clone()));
        }
    }

    pub(super) fn reads_protected_audio(&self, song:&Song) -> bool {
        self.changes.iter().flat_map(audio_sources).flatten().any(|id|song.clip_agent_locked(id))
    }

    fn project<'a>(&self, song: &Song, performances: impl Iterator<Item = (&'a CandidateGroup, u32)>) -> Result<(Song, Option<(u32, u32)>)> {
        self.check_scope(song)?;
        let mut pending = song.clone();
        let created = self.apply(&mut pending)?;
        for (source, clip) in performances {
            if let Some(e) = source.humming.as_ref().and_then(|h| h.transcription.as_ref()) {
                e.refresh_controls(song, &mut pending, source, clip)?;
            }
        }
        // 同组移动再拉伸时，须检查最终位置和最终音长组成的完整区间。
        if let Some(window)=self.write_scope.as_ref().and_then(|s|s.range.as_ref()) {
            for change in &self.changes {
                for id in audio_sources(change).into_iter().flatten() {
                    if matches!(change, Change::AddAudioClip{..}) { continue; }
                    if let Some((_,c))=pending.audio_clip(id)
                        && (c.start<window.start || u64::from(c.start)+c.length(&pending.timing())>u64::from(window.end)) {
                        return Err(super::tool_contract::fault("OUT_OF_SCOPE","request_scope","音频编辑结果超出授权时间范围"));
                    }
                }
            }
        }
        song.check_candidate_protection(&pending)?;
        Ok((pending, created))
    }

    fn apply(&self, song: &mut Song) -> Result<Option<(u32, u32)>> {
        if let Some(humming) = &self.humming {
            let track = if let Some(id) = humming.track { id } else {
                let (instrument, preset, role) = humming.transcription.as_ref().map_or((BuiltinInstrument::Synth,None,TrackRole::Lead), |e| e.instrument());
                let id = song.add_track(instrument)?;
                if preset.is_some() {
                    song.apply(Change::SetTrackInstrument { track: id, builtin: instrument, preset })?;
                }
                song.apply(Change::SetTrack { track: id, name: self.title.clone(), color: 0, role: Some(role) })?;
                id
            };
            let controls = humming.transcription.as_ref().map(|e| e.controls(song,self)).unwrap_or_default();
            let clip = song.add_midi_take(track, self.clip_start, self.clip_length,
                self.edits.iter().map(|edit| edit.after).collect(), controls)?;
            return Ok(Some((track, clip)));
        }
        if !self.changes.is_empty() {
            return song
                .apply(Change::Batch {
                    changes: self.changes.clone(),
                })
                .map(|_| None);
        }
        let mut created = None;
        let mut clip = self.clip;
        if let Some((_, role, target)) = self.section.as_ref()
            && !matches!(target, SectionClip::Existing(_))
        {
            // 在本次投影中新建的同角色轨道也可供下一段复用。
            let resolved = if *target == SectionClip::OnNewTrack {
                song.section_clip(*role, &self.range())?
            } else {
                *target
            };
            let track = match resolved {
                SectionClip::OnTrack(id) => id,
                SectionClip::Existing(_) => return Err("已有片段占用该段落".into()),
                SectionClip::OnNewTrack => {
                    let instrument = section_instrument(*role);
                    let id = song.add_track(instrument)?;
                    song.apply(Change::SetTrack {
                        track: id,
                        name: match role {
                            TrackRole::Drums => "鼓组".into(),
                            TrackRole::Bass => "贝斯".into(),
                            _ => self.title.clone(),
                        },
                        color: 0,
                        role: Some(*role),
                    })?;
                    id
                }
            };
            clip = song
                .apply(Change::AddClip {
                    track,
                    start: self.clip_start,
                    length: self.clip_length,
                })?
                .ok_or("未创建伴奏片段")?;
            created = Some((track, clip));
        }
        if let Some(VariationEvidence::Transform{kind,..})=self.variation.as_ref().map(|v|&v.evidence)
            && matches!(kind.as_str(),"chop"|"retrigger") && !self.before_expression.is_empty() {
            // 同一原音的切片连续排列，首段沿用原 ID，其余由工程分配。
            let mut source=None;
            for (i,edit) in self.edits.iter().enumerate() {
                let note=edit.after;
                let id=if let Some(before)=edit.before {
                    source=Some(before);
                    indexed(i,song.apply(Change::EditNote(NoteEdit{clip,before,after:note})))?;
                    before.id
                } else {
                    indexed(i,song.apply(Change::InsertNote{clip,note}))?.ok_or("缺少切音 ID")?
                };
                let original=source.ok_or("缺少原音符")?;
                if let Some(curve)=self.before_expression.get(&original.id) {
                    let expression=if kind=="chop" {
                        curve.slice(note.start.checked_sub(original.start).ok_or("切音起点无效")?,note.length)
                    } else {
                        let mut curve=curve.clone();
                        curve.resize(original.length,note.length);
                        curve
                    };
                    indexed(i,song.apply(Change::SetNoteExpression{clip,note:id,expression:Some(expression)}))?;
                }
            }
            return Ok(None);
        }
        let operations = self.edits.iter().map(
            |&CandidateEdit {
                 before,
                 after,
                 deleted,
             }| match before {
                Some(note) if deleted => NoteOperation::Delete { note },
                Some(before) => NoteOperation::Edit { before, after },
                None => NoteOperation::Insert { note: after,expression:None },
            },
        );
        apply_notes(song, clip, operations)?;
        if let Some(pedal) = &self.section_pedal {
            let points = self.pedal_points(song, clip)
                .filter(|point| !self.scope.contains(&point.tick))
                .chain(pedal.after.iter().copied())
                .collect();
            song.apply(Change::SetMidiControls { clip, controller: MidiController::Cc(64), points })?;
        }
        Ok(created)
    }
}

pub(super) fn needs_plugin_check(change: &Change) -> bool {
    match change {
        Change::Plugin { path: Some(_), .. } | Change::AddEffect { .. } | Change::LoadPads { .. } | Change::ConfigureSample { .. } | Change::SetTrackInstrument { .. } => true,
        Change::Batch { changes } => changes.iter().any(needs_plugin_check),
        _ => false,
    }
}

#[derive(schemars::JsonSchema, Deserialize)]
pub struct ArrangementInsert {
    pub clip: u32,
    pub notes: Vec<Note>,
}

#[derive(schemars::JsonSchema, Deserialize)]
pub struct PlannedGroup {
    pub title: String,
    #[serde(default)]
    pub rationale: String,
    #[serde(default)]
    pub depends_on: Vec<u32>,
    pub changes: Vec<Change>,
}

#[derive(schemars::JsonSchema, Deserialize)]
pub struct PlannedVariant {
    pub title: String,
    pub groups: Vec<PlannedGroup>,
}

#[derive(Clone, Serialize)]
pub struct ClipContext {
    pub clip: u32,
    pub track: u32,
    pub track_number: usize,
    pub start: u32,
    pub length: u32,
    pub revision: u32,
    pub notes: Vec<Note>,
    #[serde(skip_serializing_if="std::collections::BTreeMap::is_empty")]
    pub expression:std::collections::BTreeMap<u32,super::mpe::Expression>,
    pub agent_locked: bool,
    pub bar_ticks: u32,
    #[serde(skip)]
    timing: TimeMap,
}

impl ClipContext {
    pub(super) fn performed(project: &Song, id: u32) -> Result<Self> {
        Self::capture(super::midi_chain::project(project)?.as_ref(), id)
    }

    pub fn capture(project: &Song, id: u32) -> Result<Self> {
        let (track, clip) = project.clip(id).ok_or("选中的 MIDI 片段已移除")?;
        let pattern = project.pattern(clip);
        Ok(Self {
            clip: id,
            track: track.id,
            track_number: project
                .tracks
                .iter()
                .position(|t| t.id == track.id)
                .unwrap_or_default()
                + 1,
            start: clip.start,
            length: pattern.length,
            revision: project.revision,
            notes: pattern.notes.clone(),
            expression:pattern.expression.clone(),
            agent_locked: project.clip_agent_locked(id),
            bar_ticks: project.timing().bar_len_at(clip.start),
            timing: project.timing(),
        })
    }

    pub(super) fn bar_count(&self) -> u32 {
        self.timing.clip_bars(self.start, self.length)
    }

    pub(super) fn bar_of_offset(&self, tick: u32) -> u32 {
        self.timing.clip_bars(self.start, tick + 1)
    }

    pub(super) fn bars(&self, first: u32, last: u32) -> Option<Range<u32>> {
        (first > 0 && first <= last && last <= self.bar_count()).then(|| {
            self.timing.clip_bar(self.start, first - 1)
                ..self.timing.clip_bar(self.start, last).min(self.length)
        })
    }

    pub fn companions(&self, song: &Song) -> Vec<Self> {
        song.tracks
            .iter()
            .filter(|track| track.id != self.track)
            .flat_map(|track| &track.clips)
            .filter(|clip| {
                clip.start < self.start + self.length
                    && self.start < clip.start + song.pattern(clip).length
            })
            .map(|clip| Self::capture(song, clip.id).expect("工程内的片段可读取"))
            .collect()
    }

    pub(super) fn group(&self, scope: Range<u32>, edits: Vec<CandidateEdit>) -> CandidateGroup {
        CandidateGroup {
            batch_cost: None, write_scope: None, vocal_target: None, calibration_windows: vec![], calibration_stamp:None,
            id: 0,
            title: "编辑 MIDI 音符".into(),
            rationale: String::new(),
            enabled: true,
            depends_on: Vec::new(),
            clip: self.clip,
            track: self.track,
            before_expression:edits.iter().filter_map(|e|{
                let id=e.before?.id;
                Some((id,self.expression.get(&id)?.clone()))
            }).collect(),
            edits,
            before: notes_in(&self.notes, &scope),
            scope,
            clip_start: self.start,
            clip_length: self.length,
            timing: (self.timing.numerator, self.timing.denominator),
            timing_points: self.timing.points.clone(),
            changes: Vec::new(),
            humming: None,
            dependency: None,
            section: None,
            section_pedal: None,
            arrangement_progression: None,
            transition_target: None,
            variation: None,
            staged_section_target: false,
            staged_notes: Vec::new(), allocated: None, projected_allocation: None, bound_ids: Vec::new(),
            read_evidence: Vec::new(), tone: None,
        }
    }

    pub(super) fn transform_group(&self, window:Range<u32>, edits:Vec<CandidateEdit>,
        mut selected:Vec<Note>, kind:String, amount:i32, groove:Vec<i32>) -> CandidateGroup {
        selected.sort_unstable_by_key(|n|n.id);
        let range=edits.iter().flat_map(|e|e.before.into_iter().chain([e.after]))
            .fold(self.length..0, |r,n| r.start.min(n.start)..r.end.max(n.start+n.length));
        let mut group=self.group(range,edits);
        group.before=selected;
        group.variation=Some(VariationTarget{window,by_id:true,evidence:VariationEvidence::Transform{kind,amount,groove}});
        group
    }

    pub(super) fn insertion(&self, mut notes: Vec<Note>) -> Result<CandidateGroup> {
        ensure(
            (1..=128).contains(&notes.len()),
            "每个片段可新增 1–128 个音符",
        )?;
        notes.sort_by_key(|note| (note.start, note.pitch));
        let start = notes[0].start;
        let end = notes
            .iter()
            .map(|note| note.start.saturating_add(note.length))
            .max()
            .unwrap_or(start);
        ensure(end <= self.length, "新增音符超出当前 MIDI 片段")?;
        let edits = notes
            .into_iter()
            .map(|after| CandidateEdit {
                before: None,
                after: Note { id: 0, ..after },
                deleted: false,
            })
            .collect();
        Ok(self.group(start..end, edits))
    }
}

fn review_changes(changes: &[Change]) -> &[Change] {
    if let [Change::Batch { changes }] = changes { changes } else { changes }
}

// 轨道、路由和自动化只读取轨道状态及乐句边界。保留片段引用、时间图、锁和路由，
// 让影响范围与重基检查继续使用同一份依据。其他命令默认保留完整内容。
fn project_base(song: &Song, changes: &[Change]) -> Arc<Song> {
    use Change::*;
    fn track_only(change: &Change) -> bool {
        match change {
            Batch { changes } => changes.iter().all(track_only),
            Mix { .. } | SetTrack { .. } | SetTrackInstrument { .. } | LoadPads { .. }
            | ConfigureSample { .. } | SetInstrumentMacro { .. } | SetBuiltinEffect { .. }
            | AddEffect { .. } | MoveEffect { .. } | RemoveEffect { .. } | Plugin { .. }
            | PluginState { .. } | PluginParameter { .. } | SetTrackOutput { .. }
            | SetTrackSend { .. } | SetSidechain { .. } | SetMaster { .. }
            | SetAutomation { .. } | SetMixAutomation { .. } => true,
            _ => false,
        }
    }
    let mut base = song.clone();
    if changes.iter().all(track_only) {
        for pattern in &mut base.patterns {
            *pattern = std::sync::Arc::new(super::song::Pattern {
                id: pattern.id, length: pattern.length, notes: Vec::new(), step_grid: None, midi_chain: vec![], midi_controls: Vec::new(), expression:Default::default(),
            });
        }
    }
    Arc::new(base)
}

impl Workbench {
    pub fn build_group(song: &Song, plan: PlannedGroup, id: u32) -> Result<CandidateGroup> {
        ensure(
            !plan.title.trim().is_empty()
                && plan.title.chars().count() <= 80
                && plan.rationale.chars().count() <= 400,
            "请填写组名，理由最多 400 字",
        )?;
        ensure(
            (1..=128).contains(&plan.changes.len()),
            "每组支持 1–128 条命令",
        )?;
        ensure(
            plan.depends_on
                .iter()
                .all(|dependency| (1..id).contains(dependency)),
            "候选组只能依赖前面的组",
        )?;
        let mut note_clip = None;
        let mut edits = Vec::new();
        for change in &plan.changes {
            let (clip, edit) = match change {
                Change::InsertNote { clip, note } => (
                    *clip,
                    CandidateEdit {
                        before: None,
                        after: *note,
                        deleted: false,
                    },
                ),
                Change::EditNote(note) => (
                    note.clip,
                    CandidateEdit {
                        before: Some(note.before),
                        after: note.after,
                        deleted: false,
                    },
                ),
                Change::DeleteNote { clip, note } => (
                    *clip,
                    CandidateEdit {
                        before: Some(*note),
                        after: *note,
                        deleted: true,
                    },
                ),
                _ => break,
            };
            if note_clip.is_some_and(|prior| prior != clip) {
                break;
            }
            note_clip = Some(clip);
            edits.push(edit);
        }
        let mut group = if edits.len() == plan.changes.len() {
            let context = ClipContext::capture(song, note_clip.ok_or("候选缺少目标片段")?)?;
            let range = edits
                .iter()
                .flat_map(|edit| edit.before.into_iter().chain([edit.after]))
                .try_fold(context.length..0, |range, note| {
                    let end = note.start.checked_add(note.length).ok_or("音符超出片段")?;
                    ensure(end <= context.length, "音符超出片段")?;
                    Ok::<_, Box<dyn std::error::Error>>(
                        range.start.min(note.start)..range.end.max(end),
                    )
                })?;
            context.group(range, edits)
        } else {
            let (mut track, mut clip, mut clip_start, mut clip_length) = (0, 0, 0, 0);
            let mut scope = None;
            match review_changes(&plan.changes).first() {
                Some(Change::SetStepGrid { clip: id, .. }) => {
                    let target = ClipContext::capture(song, *id)?;
                    (track, clip, clip_start, clip_length) = (target.track, *id, target.start, target.length);
                    scope = Some(0..target.length);
                }
                Some(Change::ReplaceMidiControlRange { clip: id, range, .. }) => {
                    let target = ClipContext::capture(song, *id)?;
                    (track, clip, clip_start, clip_length) = (target.track, *id, target.start, target.length);
                    scope = Some(range.clone());
                }
                Some(Change::SetTrackInstrument { track: id, .. } | Change::LoadPads {track:id,..} | Change::ConfigureSample {track:id,..} | Change::Plugin { track: id, instrument: true, .. }
                | Change::SetTrackOutput { track: id, .. } | Change::SetTrackSend { track: id, .. }
                | Change::SetSidechain { track: id, .. }
                | Change::AddEffect { track: id, .. } | Change::MoveEffect { track: id, .. } | Change::RemoveEffect { track: id, .. }) => {
                    track = *id;
                }
                _ => {}
            }
            let dependency = if let [Change::Mix { track: target, .. }] = plan.changes.as_slice() {
                track = *target;
                GroupDependency::Mix {
                    before: song
                        .tracks
                        .iter()
                        .find(|t| t.id == track)
                        .ok_or("未找到轨道")?
                        .mix,
                    measured: None,
                }
            } else {
                GroupDependency::Project(project_base(song, &plan.changes))
            };
            let mut pending = song.clone();
            for (index, change) in plan.changes.iter().enumerate() {
                indexed(index, pending.apply(change.clone()))?;
            }
            pending.validate()?;
            CandidateGroup {
                batch_cost: None, write_scope: None, vocal_target: None, calibration_windows: vec![], calibration_stamp:None,
                id,
                title: String::new(),
                rationale: String::new(),
                enabled: true,
                depends_on: Vec::new(),
                clip,
                track,
                edits: Vec::new(),
                scope: scope.unwrap_or(0..song.end().max(pending.end())),
                before: Vec::new(),before_expression:Default::default(),
                clip_start,
                clip_length,
                timing: (song.time_sig_num, song.time_sig_den),
                timing_points: song.timing_points.clone(),
                changes: plan.changes,
                humming: None,
                dependency: Some(dependency),
                section: None,
                section_pedal: None,
                arrangement_progression: None,
                transition_target: None,
                variation: None,
                staged_section_target: false,
                staged_notes: Vec::new(), allocated: None, projected_allocation: None, bound_ids: Vec::new(),
                read_evidence: Vec::new(), tone: None,
            }
        };
        group.id = id;
        if group.changes.iter().any(|c| matches!(c,Change::AddAudioClip{..}) || audio_sources(c).into_iter().flatten().any(|id|song.audio_clip(id).is_some()))
            && let Some(range)=group.audio_range(song) {
            group.scope=range;
        }
        group.title = plan.title;
        group.rationale = plan.rationale;
        group.depends_on = plan.depends_on;
        Ok(group)
    }

    pub fn append_group(
        song: &mut Song,
        groups: &mut Vec<CandidateGroup>,
        plan: PlannedGroup,
    ) -> Result<()> {
        super::tool_contract::budget("candidate_groups",groups.len(),1,super::tool_contract::MAX_GROUPS)?;
        let group = Self::build_group(song, plan, groups.len() as u32 + 1)?;
        Self::append_built_group(song, groups, group)
    }

    pub fn append_built_group(
        song: &mut Song,
        groups: &mut Vec<CandidateGroup>,
        mut group: CandidateGroup,
    ) -> Result<()> {
        super::tool_contract::budget("candidate_groups",groups.len(),1,super::tool_contract::MAX_GROUPS)?;
        group.id = groups.len() as u32 + 1;
        ensure(
            !group.title.trim().is_empty()
                && group.title.chars().count() <= 80
                && group.rationale.chars().count() <= 400,
            "请填写组名，理由最多 400 字",
        )?;
        ensure(
            group
                .depends_on
                .iter()
                .all(|dependency| (1..group.id).contains(dependency)),
            "候选组只能依赖前面的组",
        )?;
        // 数字 ID 可能被重排后的另一声部复用。记录真实分配组，不能仅检查同名轨道或推子。
        if !group.staged_section_target && groups.iter().any(|g|g.allocation().is_some()) {
            for id in group.referenced_objects(song) {
                if let Some(owner) = groups.iter().rev().find(|g|g.enabled && g.allocation().is_some_and(|r|r.contains(&id))) {
                    group.bound_ids.push(BoundId(owner.id, id, owner.projected_allocation.clone()));
                    if !group.depends_on.contains(&owner.id) {group.depends_on.push(owner.id);}
                }
            }
        }
        let performances = groups.iter().filter_map(|g| Some((g, g.humming.as_ref()?.projected_clip?)));
        let (pending, created) = group.project(song, performances)?;
        if pending.next_id > song.next_id && (pending.tracks.len()!=song.tracks.len()
            || pending.tracks.iter().zip(&song.tracks).any(|(a,b)|a.clips.len()!=b.clips.len() || a.audio_clips.len()!=b.audio_clips.len())) {
            group.allocated=Some(song.next_id..pending.next_id);
        }
        if let Some(h) = &mut group.humming {
            h.projected_clip = created.map(|(_, id)| id);
        }
        pending.validate()?;
        *song = pending;
        groups.push(group);
        Ok(())
    }

    pub fn build_variants(
        &self, base: &Song,
        plans: Vec<PlannedVariant>,
    ) -> Result<Vec<(String, Candidate)>> {
        ensure((1..=3).contains(&plans.len()), "请提供 1–3 个方案")?;
        plans
            .into_iter()
            .map(|plan| {
                ensure(
                    !plan.title.trim().is_empty()
                        && plan.title.chars().count() <= 80
                        && !plan.groups.is_empty(),
                    "方案须包含名称和改动",
                )?;
                super::tool_contract::budget("batch_groups",0,plan.groups.len(),self.group_limits.batch)?;
                let mut song = base.clone();
                let mut groups = Vec::new();
                for group in plan.groups {
                    Self::append_group(&mut song, &mut groups, group)?;
                }
                Ok((plan.title, Candidate { groups }))
            })
            .collect()
    }

    pub fn candidate_preview(&self, candidate: &Candidate) -> Result<Song> {
        self.project_candidate(candidate).1
    }

    pub(super) fn project_candidate(
        &self,
        candidate: &Candidate,
    ) -> (Vec<GroupProjection>, Result<Song>) {
        self.trace_projection(candidate, |_,_,_,_|{})
    }

    pub(super) fn trace_projection(&self, candidate: &Candidate, mut allocated:impl FnMut(u32,u32,&Song,Range<u32>))
        -> (Vec<GroupProjection>, Result<Song>) {
        let mut song = self.project.clone();
        let mut available = Vec::new();
        let mut audio_hashes = BTreeMap::new();
        let mut performances = Vec::new();
        let mut allocations = BTreeMap::<u32,Range<u32>>::new();
        let mut statuses: Vec<GroupProjection> = candidate
            .groups
            .iter()
            .map(|group| {
                let source = group;
                if group.enabled && group.bound_ids.iter().any(|BoundId(owner,id,projected)| {
                    let expected = projected.as_ref().or_else(|| candidate.groups.iter()
                        .find(|g|g.id==*owner).and_then(|g|g.allocated.as_ref()));
                    !allocations.get(owner).is_some_and(|r|r.contains(id) && expected==Some(r))
                }) {
                    return Err("候选轨道或片段的创建步骤已变化，请重新核对关联改动".into());
                }
                if !group.depends_on.iter().all(|id| available.contains(id)) {
                    return Err("候选依赖的段落、片段、音符或改动组已变化".into());
                }
                for evidence in &group.read_evidence {
                    let basis=if matches!(evidence,ReadEvidence::Performance{..}|ReadEvidence::MappedCc{..}){&song}else{&self.project};
                    evidence.check(basis).map_err(|error| error.to_string())?;
                }
                let group = group.resolve_staged_references(&song).map_err(|error| error.to_string())?;
                if !self.group_matches(&song, &group) {
                    return Err("候选依赖的段落、片段、音符或改动组已变化".into());
                }
                if !group.enabled {
                    return Ok(None);
                }
                if let Some(GroupDependency::Project(before)) = &group.dependency {
                    for change in &group.changes {
                        if let Change::LoadPads {pads,..}=change {
                            for (_,pad) in pads {
                                let Some(expected)=&pad.source_digest else { continue };
                                if !pad.is_valid() { return Err("个人采样映射无效".into()); }
                                let actual=audio_hashes.entry(pad.file.clone()).or_insert_with(||
                                    super::project_assets::file_digest(&self.path.with_extension("barstride-audio").join(&pad.file))
                                        .map(|p|p.0).map_err(|e|e.to_string())
                                );
                                if actual.as_deref()!=Ok(expected.as_str()) { return Err("个人采样内容已变化".into()); }
                            }
                        }
                        let range_sources=before.tracks.iter().filter(|t|
                            matches!(change,Change::EditRange{edit} if edit.tracks.contains(&t.id)))
                            .flat_map(|t| t.audio_clips.iter());
                        let single=audio_sources(change).into_iter().flatten().filter_map(|id|before.audio_clip(id).map(|(_,c)|c));
                        for clip in single.chain(range_sources) {
                            let expected=super::audio_plan::hash(before,&clip.file).map_err(|e|e.to_string())?;
                            let actual=audio_hashes.entry(clip.file.clone()).or_insert_with(||
                                super::project_assets::file_digest(&self.path.with_extension("barstride-audio").join(&clip.file))
                                    .map(|p|p.0).map_err(|e|e.to_string())
                            );
                            if actual.as_deref()!=Ok(expected) {
                                return Err(format!("音频片段 #{} 的源素材缺失或哈希已变化",clip.id));
                            }
                        }
                    }
                }
                let (pending, created) = group.project(&song, performances.iter().copied()).map_err(|error| error.to_string())?;
                if source.humming.is_some() && let Some((_, clip)) = created {
                    performances.push((source, clip));
                }
                allocated(group.id, created.map_or(group.clip, |(_,id)| id), &pending, song.next_id..pending.next_id);
                allocations.insert(group.id, song.next_id..pending.next_id);
                available.push(group.id);
                song = pending;
                Ok(created.or_else(|| (group.staged_section_target && group.clip != 0).then_some((group.track, group.clip))))
            })
            .collect();
        // 整组试调对应最终投影，部分启用、追加编辑和切换方案都需重新核对。
        let mut last_trial = None;
        for (group, status) in candidate.groups.iter().zip(&mut statuses) {
            if group.enabled && status.is_ok() && let Some(e) = &group.tone {
                if !matches!(&last_trial, Some((previous, _)) if *previous == e) {
                    last_trial = Some((e, e.check(self, &song).map_err(|err| err.to_string())));
                }
                if let Some((_, Err(error))) = &last_trial { *status = Err(error.clone()); }
            }
        }
        let error = candidate
            .groups
            .iter()
            .zip(&statuses)
            .filter(|(group, _)| group.enabled)
            .find_map(|(_, status)| status.as_ref().err());
        song.invalidate_freezes(&self.project);
        let preview = match error {
            Some(error) => Err(error.clone().into()),
            None => song.validate().and_then(|_|self.project.check_pitch_budget(&song)).and_then(|_|self.project.check_candidate_protection(&song)).map(|_| song),
        };
        (statuses, preview)
    }

    fn group_matches(&self, song: &Song, group: &CandidateGroup) -> bool {
        // 只检查正式工程的占位，候选中较早放置的同轨字音不属于人工插改。
        if let Some((id, range))=&group.vocal_target {
            let Some(track)=self.project.tracks.iter().find(|t| t.id==*id) else {return false};
            if track.kind!=super::song::TrackKind::Audio || track.frozen.is_some()
                || track.audio_clips.iter().any(|c|self.project.clip_agent_locked(c.id)
                    || (c.start<range.end && u64::from(c.start)+c.length(&self.project.timing())>u64::from(range.start))) {
                return false;
            }
        }
        if group.tone.is_none() && song.timing_points != group.timing_points {
            return false;
        }
        if let Some(humming) = &group.humming {
            return (song.time_sig_num, song.time_sig_den) == group.timing
                && humming.micros_per_quarter == song.timing().micros_per_quarter
                && humming.audio_source.as_ref().is_none_or(|source| song.audio_clip(source.id).is_some_and(|(_, current)| source == current))
                && humming.track.is_none_or(|id| song.tracks.iter().any(|track| track.id == id && track.kind == super::song::TrackKind::Midi && track.frozen.is_none()));
        }
        if let Some((section, role, target)) = &group.section {
            if (song.time_sig_num, song.time_sig_den) != group.timing
                || !song.section(section.id).is_ok_and(|current| {
                    current.bar_range() == section.bar_range()
                        && section
                            .chords
                            .as_ref()
                            .is_none_or(|chords| current.chords.as_ref() == Some(chords))
                        && group.transition_target.as_ref().is_none_or(|transition| {
                            song.section(transition.section).is_ok_and(|other| {
                                match &transition.evidence {
                                    TransitionEvidence::Position => {
                                        other.start_bar == transition.start_bar
                                    }
                                    TransitionEvidence::Basses(expected) => {
                                        other.start_bar == transition.start_bar
                                            && super::music::boundary_basses(current, other)
                                                .is_ok_and(|actual| actual == *expected)
                                    }
                                    TransitionEvidence::Voices { source, slash_bass } => {
                                        other.start_bar + other.bars == current.start_bar
                                            && super::music::opening_slash_bass(current)
                                                == *slash_bass
                                            && super::arrangement::departing_voicing(
                                                song,
                                                group.track,
                                                current.ticks(song).start,
                                            ) == *source
                                    }
                                }
                            })
                        })
                })
                || !(self.project.section_clip(*role, &group.range()).is_ok_and(|current| current == *target)
                    || !group.depends_on.is_empty()
                        && song.section_clip(*role, &group.range()).is_ok_and(|current| current == *target))
            {
                return false;
            }
            if let Some(pedal) = &group.section_pedal {
                if !super::arrangement::section_uses_piano(song, *target)
                    || !group.pedal_points(song, group.clip).filter(|point| group.scope.contains(&point.tick))
                        .eq(pedal.before.iter().copied())
                {
                    return false;
                }
            }
            if !matches!(target, SectionClip::Existing(_)) {
                return true;
            }
        }
        match &group.dependency {
            Some(GroupDependency::Mix { before, measured }) => {
                song.tracks
                    .iter()
                    .any(|track| track.id == group.track && track.mix == *before)
                    && measured
                        .as_ref()
                        .is_none_or(|reference| mix_source_matches(reference, song))
            }
            Some(GroupDependency::Calibrated(before)) => mix_source_matches(before, song)
                && before.tracks.iter().zip(&song.tracks).all(|(a, b)| a.role == b.role)
                && group.changes.iter().all(|change| match change {
                    Change::Mix { track, .. }
                    | Change::SetMixAutomation { track, lane: MixAutomationLane { target: ParamTarget::Volume, .. } }
                    => song.tracks.iter().find(|t| t.id == *track).is_some_and(|t|
                        !t.clips.iter().any(|c| song.clip_agent_locked(c.id))
                        && !t.audio_clips.iter().any(|c| song.clip_agent_locked(c.id))),
                    _ => false,
                }),
            Some(GroupDependency::Project(before)) => (group.calibration_stamp.is_none()
                || mix_matches_until(before, song, if group.is_memory_suggestion() { u32::MAX } else { group.range().end })) && group
                .changes
                .iter()
                .all(|change| project_dependency(before, song, change,group.vocal_target.as_ref().map(|(id,_)|*id))),
            None => {
                (song.time_sig_num, song.time_sig_den) == group.timing
                    && song.clip(group.clip).is_some_and(|(track, clip)| {
                        let pattern = song.pattern(clip);
                        track.id == group.track
                            && clip.start == group.clip_start
                            && pattern.length == group.clip_length
                            && group.edits.iter().filter_map(|e|e.before).all(|note|
                                group.before_expression.get(&note.id)==pattern.expression.get(&note.id))
                            && if group.section.is_some() {
                                notes_overlapping(&pattern.notes, &group.scope) == group.before
                            } else if let Some(target) = &group.variation {
                                let complete_only =
                                    matches!(target.evidence, VariationEvidence::Melody(_));
                                let mut current =
                                    variation_notes(&pattern.notes, &target.window, complete_only);
                                if target.by_id {
                                    current.retain(|note| {
                                        group
                                            .before
                                            .binary_search_by_key(&note.id, |n| n.id)
                                            .is_ok()
                                    });
                                }
                                current == group.before
                                    && match &target.evidence {
                                        VariationEvidence::Melody(scale) => {
                                            super::music::has_melodic_pitch(song, track.id)
                                                && super::music::variation_scale(
                                                    song, clip.start, &current,
                                                ) == *scale
                                        }
                                        VariationEvidence::Offbeat => {
                                            offbeat_edits(
                                                song,
                                                track,
                                                clip.start,
                                                &target.window,
                                                &current,
                                            ) == group.edits
                                        }
                                        VariationEvidence::Transform{kind,amount,groove} => track.frozen.is_none()
                                            && super::agent_tools::sequencer::transform(current,kind,*amount,groove,target.window.clone())
                                                .is_ok_and(|edits|edits==group.edits),
                                    }
                            } else {
                                notes_in(&pattern.notes, &group.scope) == group.before
                            }
                    })
            }
        }
    }
}

#[derive(schemars::JsonSchema, Deserialize)]
pub struct VariationSelection {
    pub(super) clip: Option<u32>,
    #[serde(alias = "firstBar")]
    first_bar: Option<u32>,
    #[serde(alias = "lastBar")]
    last_bar: Option<u32>,
    #[serde(alias = "noteIds")]
    pub(super) note_ids: Option<Vec<u32>>,
}

#[derive(Clone, Copy)]
pub(super) enum Variation {
    Melody(i32),
    Offbeat,
}

impl VariationSelection {
    pub(super) fn group(
        &self,
        song: &Song,
        clip: &ClipContext,
        variation: Variation,
        anchor: Option<&Range<u32>>,
    ) -> Result<CandidateGroup> {
        ensure(!clip.agent_locked, "该 MIDI 片段已锁定 Agent 编辑")?;
        let count = clip.bar_count();
        let first = self.first_bar.unwrap_or(1);
        let last = self.last_bar.unwrap_or(count);
        let mut window = clip.bars(first, last).ok_or("指定小节超出片段")?;
        if let (Variation::Offbeat, Some(anchor)) = (variation, anchor) {
            window.start = window.start.max(anchor.start.saturating_sub(clip.start));
            window.end = window.end.min(anchor.end.saturating_sub(clip.start));
        }
        ensure(window.start < window.end, "变奏超出用户的时间选区")?;
        let mut notes = variation_notes(
            &clip.notes,
            &window,
            matches!(variation, Variation::Melody(_)),
        );
        if let Some(ids) = &self.note_ids {
            let ids: std::collections::HashSet<_> = ids.iter().copied().collect();
            notes.retain(|note| ids.contains(&note.id));
            ensure(notes.len() == ids.len(), "所选音符已变化或超出指定小节")?;
        }
        ensure(!notes.is_empty(), "所选范围没有可变奏的完整音符")?;
        let (edits, evidence, title, rationale) = match variation {
            Variation::Melody(steps) => {
                ensure(
                    (-7..=7).contains(&steps) && steps != 0,
                    "变奏须移动 1–7 个音级",
                )?;
                ensure(
                    super::music::has_melodic_pitch(song, clip.track),
                    "鼓组片段请使用节奏编辑",
                )?;
                let scale = super::music::variation_scale(song, clip.start, &notes);
                let edits = notes
                    .iter()
                    .map(|&note| {
                        let pitch = super::music::scale_step(note.pitch, steps, &scale)?;
                        Ok(CandidateEdit {
                            before: Some(note),
                            after: Note { pitch, ..note },
                            deleted: false,
                        })
                    })
                    .collect::<Result<Vec<_>>>()?;
                let direction = if steps > 0 { "上行" } else { "下行" };
                (
                    edits,
                    VariationEvidence::Melody(scale),
                    "旋律变奏",
                    format!("音阶内{direction} {} 级", steps.abs()),
                )
            }
            Variation::Offbeat => {
                let (track, _) = song.clip(clip.clip).ok_or("选中的 MIDI 片段已移除")?;
                let edits = offbeat_edits(song, track, clip.start, &window, &notes);
                ensure(!edits.is_empty(), "所选范围没有可移到反拍的短音")?;
                let rationale = format!("{} 个拍头音符推迟半拍", edits.len());
                (edits, VariationEvidence::Offbeat, "反拍变奏", rationale)
            }
        };
        let scope = if self.note_ids.is_some() {
            let start = edits
                .iter()
                .filter_map(|edit| edit.before.map(|note| note.start))
                .min()
                .unwrap();
            let end = edits
                .iter()
                .map(|edit| edit.after.start + edit.after.length)
                .max()
                .unwrap();
            start..end
        } else {
            window.clone()
        };
        let mut group = clip.group(scope, edits);
        group.before = notes;
        group.variation = Some(VariationTarget {
            window,
            by_id: self.note_ids.is_some(),
            evidence,
        });
        group.title = title.into();
        group.rationale = rationale;
        Ok(group)
    }
}

fn variation_notes(notes: &[Note], scope: &Range<u32>, complete_only: bool) -> Vec<Note> {
    let mut selected = notes_in(notes, scope);
    if complete_only {
        selected.retain(|note| note.start + note.length <= scope.end);
    }
    selected
}

fn offbeat_edits(
    song: &Song,
    track: &Track,
    origin: u32,
    window: &Range<u32>,
    notes: &[Note],
) -> Vec<CandidateEdit> {
    let timing = song.timing();
    let mut onsets = BTreeMap::<_, Vec<_>>::new();
    for &note in notes {
        let absolute = origin + note.start;
        let bar_start = timing.before_bar(timing.bar_at(absolute));
        if (absolute - bar_start).is_multiple_of(timing.beat_ticks_at(absolute)) {
            onsets.entry(note.start).or_default().push(note);
        }
    }

    let mut occupied: [Vec<(u32, u32)>; 128] = std::array::from_fn(|_| Vec::new());
    for clip in &track.clips {
        let pattern = song.pattern(clip);
        if clip.start >= origin + window.end || clip.start + pattern.length <= origin + window.start
        {
            continue;
        }
        for note in &pattern.notes {
            let start = clip.start + note.start;
            let end = start + note.length;
            if start < origin + window.end && end > origin + window.start {
                occupied[note.pitch as usize].push((start, end));
            }
        }
    }
    for spans in &mut occupied {
        spans.sort_unstable();
        let mut latest_end = 0;
        for (_, end) in spans {
            latest_end = latest_end.max(*end);
            *end = latest_end;
        }
    }

    let mut edits = Vec::new();
    for (start, group) in onsets {
        let delay = timing.beat_ticks_at(origin + start) / 2;
        let shifted = start + delay;
        if !group.iter().all(|note| {
            if note.length > delay || shifted + note.length > window.end {
                return false;
            }
            // 可移动的音符都在同一拍内结束，所以只需检查工程原有的占用。
            let spans = &occupied[note.pitch as usize];
            let index = spans.partition_point(|&(tick, _)| tick < origin + shifted + note.length);
            index == 0 || spans[index - 1].1 <= origin + shifted
        }) {
            continue;
        }
        edits.extend(group.into_iter().map(|note| CandidateEdit {
            before: Some(note),
            after: Note {
                start: shifted,
                ..note
            },
            deleted: false,
        }));
    }
    edits
}

fn notes_overlapping(notes: &[Note], scope: &Range<u32>) -> Vec<Note> {
    let mut notes: Vec<_> = notes
        .iter()
        .copied()
        .filter(|note| note.start < scope.end && note.start + note.length > scope.start)
        .collect();
    notes.sort_unstable_by_key(|note| note.id);
    notes
}

fn automation_summary(track: u32, target: super::song::ParamTarget, count: usize) -> String {
    use super::song::ParamTarget::*;
    let owner = if track == 0 { "主输出".to_owned() } else { format!("轨道 #{track}") };
    let name = match target {
        Volume => "音量".into(), Pan => "声像".into(), Mute => "静音".into(),
        Send { bus } => format!("发送至 Bus #{bus}"),
        Bypass { effect_id } => format!("效果 #{effect_id} 旁路"),
        Macro { id } => id.label().into(),
        Plugin { effect_id, parameter } => match effect_id {
            Some(id) => format!("效果 #{id} 参数 {parameter}"),
            None => format!("乐器参数 {parameter}"),
        },
    };
    format!("{owner} · {name} 自动化 · {count} 个点")
}

fn mix_source_matches(before: &Song, current: &Song) -> bool {
    mix_matches_until(before, current, u32::MAX)
}

// 保留预卷、路由和效果尾音的依赖，允许用户在听窗之后继续编辑。
fn mix_matches_until(before: &Song, current: &Song, end: u32) -> bool {
    before.timing() == current.timing()
        && before.master_db == current.master_db
        && before.master_effects == current.master_effects
        && before.master_parameters == current.master_parameters
        && before.master_automation == current.master_automation
        && before.master_mix_automation == current.master_mix_automation
        && before.tracks.len() == current.tracks.len()
        && before
            .tracks
            .iter()
            .zip(&current.tracks)
            .all(|(prior, track)| {
                if prior != track {
                    let mut audible = prior.clone();
                    audible.name.clone_from(&track.name);
                    audible.color = track.color;
                    audible.role = track.role;
                    if audible != *track {
                        if end == u32::MAX { return false; }
                        let trim = |t: &mut Track| {
                            t.clips.retain(|c| c.start < end);
                            // 写时分离会更换乐句 ID，下面按各自的片段比较实际内容。
                            for c in &mut t.clips { c.pattern = 0; }
                            t.audio_clips.retain(|c| c.start < end || c.start == end && c.start_remainder < 0);
                        };
                        let mut now = track.clone();
                        trim(&mut audible);
                        trim(&mut now);
                        if audible != now { return false; }
                    }
                }
                prior.clips.iter().filter(|clip| clip.start < end)
                    .zip(track.clips.iter().filter(|clip| clip.start < end)).all(|(old,clip)| {
                    let a = before.pattern(old);
                    let b = current.pattern(clip);
                    if a == b { return true; }
                    // 变换链可能把后面的音移入窗口，不能只按原始起音筛选。
                    if end == u32::MAX || !a.midi_chain.is_empty() || !b.midi_chain.is_empty() { return false; }
                    let trim = |pattern: &super::song::Pattern| {
                        let mut p = pattern.clone();
                        p.id = 0;
                        p.notes.retain(|n| {
                            if n.start < end - clip.start { return true; }
                            p.expression.remove(&n.id);
                            false
                        });
                        p
                    };
                    trim(a) == trim(b)
                })
            })
}

#[test]
fn tuning_window_preserves_later_midi_edits() -> Result<()> {
    let mut song = Song::empty();
    let track = song.add_track(BuiltinInstrument::Synth)?;
    let clip = song.apply(Change::AddClip { track, start: 0, length: 7680 })?.unwrap();
    song.apply(Change::DuplicateClip { clip, track: None, start: None, shared_pattern: true })?;
    let old = song.clone();
    song.editable_pattern(clip)?.notes.push(Note {id:42, pitch:60, start:4800, length:480, velocity:90});
    assert_ne!(song.clip(clip).unwrap().1.pattern, old.clip(clip).unwrap().1.pattern);
    assert!(mix_matches_until(&old, &song, 3840));
    assert!(!mix_source_matches(&old, &song));
    song.editable_pattern(clip)?.notes[0].start = 480;
    assert!(!mix_matches_until(&old, &song, 3840));
    Ok(())
}

fn audio_sources(change:&Change)->[Option<u32>;2] {
    match change {
        Change::AddAudioClip{clip,..} => [Some(clip.id),None],
        Change::MoveClip{clip,..} | Change::MoveClipToTrack{clip,..} |
        Change::SplitAudioClip{clip,..} | Change::SetAudioClipGain{clip,..} |
        Change::SetAudioClipFades{clip,..} | Change::SetAudioStretch{clip,..} | Change::SetAudioWarp{clip,..} => [Some(*clip),None],
        Change::CrossfadeAudioClips{left,right}=>[Some(*left),Some(*right)],
        _=>[None,None],
    }
}

// 删除轨道还会断开其他通道上的连接，只比较会随之移除的路由和曲线。
fn bus_inputs(song: &Song, bus: u32) -> impl Iterator<Item = (u32, bool, Option<&TrackSend>, Option<&MixAutomationLane>)> {
    song.tracks.iter().filter_map(move |track| {
        let output = track.output_bus == Some(bus);
        let send = track.sends.iter().find(|s| s.bus == bus);
        let lane = track.mix_automation.iter().find(|l| l.target == ParamTarget::Send { bus });
        (output || send.is_some() || lane.is_some()).then_some((track.id, output, send, lane))
    })
}

fn project_dependency(before: &Song, current: &Song, change: &Change, vocal:Option<u32>) -> bool {
    let audio = |id| before.audio_clip(id).is_some_and(|(t,c)| {
        current.audio_clip(id).is_some_and(|(now,clip)| {
            if now.id!=t.id || now.frozen.is_some() {return false;}
            if matches!(change, Change::SetAudioWarp {..} | Change::SetAudioStretch {..} |
                Change::SetAudioClipFades {..} | Change::MoveClip {..} | Change::MoveClipToTrack {..}) {
                let mut expected = c.clone();
                expected.gain_centidb = clip.gain_centidb;
                *clip == expected
            } else { clip==c }
        })
            && !current.clip_agent_locked(id) && before.timing()==current.timing()
            && super::audio_plan::hash(before,&c.file).is_ok_and(|s|super::audio_plan::hash(current,&c.file).ok()==Some(s))
    });
    let track = |id| {
        before.tracks.iter().find(|t| t.id == id) == current.tracks.iter().find(|t| t.id == id)
    };
    let clip = |id| match (before.clip(id), current.clip(id)) {
        (Some((a, x)), Some((b, y))) => {
            a.id == b.id && x == y && before.pattern(x) == current.pattern(y)
        }
        (None, None) => true,
        _ => false,
    };
    let same_instrument = |id| {
        let find = |song: &Song| song.tracks.iter().position(|track| track.id == id);
        match (find(before), find(current)) {
            (Some(a), Some(b)) => {
                let (a, b) = (&before.tracks[a], &current.tracks[b]);
                a.kind == b.kind && a.instrument == b.instrument && a.instrument_uid == b.instrument_uid && a.instrument_state == b.instrument_state && a.user_sfz == b.user_sfz
                    && a.builtin_instrument == b.builtin_instrument && a.builtin_preset == b.builtin_preset
                    && a.instrument_macros == b.instrument_macros && a.drum_pads == b.drum_pads
                    && a.mix_automation.iter().filter(|lane| matches!(lane.target, super::song::ParamTarget::Macro { .. }))
                        .eq(b.mix_automation.iter().filter(|lane| matches!(lane.target, super::song::ParamTarget::Macro { .. })))
                    && a.automation.iter().filter(|param| param.instrument).eq(b.automation.iter().filter(|param| param.instrument))
                    && a.plugin_parameters.iter().filter(|param| param.instrument).eq(b.plugin_parameters.iter().filter(|param| param.instrument))
            }
            _ => false,
        }
    };
    match change {
        Change::EditRange { edit } => before.timing()==current.timing()
            && before.layout.takes==current.layout.takes && before.layout.comps==current.layout.comps
            && before.automation_clips==current.automation_clips
            && edit.tracks.iter().all(|id|before.tracks.iter().find(|t|t.id==*id).is_some_and(|track|
                current.tracks.iter().find(|t|t.id==*id)==Some(track)
                && track.clips.iter().all(|c|current.pattern(c)==before.pattern(c) && !current.clip_agent_locked(c.id))
                && track.audio_clips.iter().all(|c|!current.clip_agent_locked(c.id)))) ,
        Change::SetStepGrid { clip:id, .. } => clip(*id) && before.timing() == current.timing()
            && current.clip(*id).is_some_and(|(t,_)| t.frozen.is_none() && same_instrument(t.id))
            && !current.clip_agent_locked(*id),
        Change::LoadPads {track,..} | Change::ConfigureSample {track,..} | Change::SetTrackInstrument { track, .. } | Change::SetInstrumentMacro { track, .. }
        | Change::Plugin { track, instrument: true, .. } => same_instrument(*track),
        Change::ReplaceMidiControlRange { clip, controller, range, .. } => {
            match (before.clip(*clip), current.clip(*clip)) {
                (Some((a, x)), Some((b, y))) => {
                    let (old, now) = (before.pattern(x), current.pattern(y));
                    let in_scope = |event: &&super::song::MidiControlEvent| event.controller == *controller && range.contains(&event.tick);
                    a.id == b.id && x.start == y.start && old.length == now.length
                        && before.timing() == current.timing()
                        && old.midi_controls.iter().filter(in_scope).eq(now.midi_controls.iter().filter(in_scope))
                }
                _ => false,
            }
        }
        Change::Batch { changes } => changes
            .iter()
            .all(|change| project_dependency(before, current, change,vocal)),
        Change::AddTrack | Change::AddBus | Change::AddAudioTrack => {
            before.next_id == current.next_id
        }
        // 协作人声只从既有源复制到已验证的目标轨，不按预先分配的片段号引用新字音。
        Change::AddAudioClip { track:id, clip:c } => (before.next_id==current.next_id || vocal==Some(*id)) && audio(c.id)
            && before.audio_clip(c.id).is_some_and(|(_,s)|s.file==c.file && c.offset>=s.offset && c.offset.checked_add(c.frames).is_some_and(|end|end<=s.offset+s.frames))
            && current.tracks.iter().find(|t| t.id==*id).is_none_or(|t|t.kind==super::song::TrackKind::Audio && t.frozen.is_none()),
        Change::SplitAudioClip {clip,..} => before.next_id==current.next_id && audio(*clip),
        Change::SetAudioWarp {clip,..} | Change::SetAudioStretch {clip,..} | Change::SetAudioClipGain {clip,..} |
        Change::SetAudioClipFades {clip,..} => audio(*clip),
        Change::CrossfadeAudioClips {left,right}=>audio(*left) && audio(*right),
        Change::MoveClip{clip,..} if before.audio_clip(*clip).is_some()=>audio(*clip),
        Change::MoveClipToTrack{clip,track,..} if before.audio_clip(*clip).is_some()=>
            audio(*clip) && current.tracks.iter().find(|t|t.id==*track).is_none_or(|t|t.frozen.is_none()),
        Change::TrimAudioClip { .. } | Change::SetAudioClipLoop { .. } => false,
        Change::SetTrackOutput { track: id, bus } => {
            let routing = |song: &Song, id| {
                song.tracks
                    .iter()
                    .find(|track| track.id == id)
                    .map(|track| (track.kind, track.output_bus))
            };
            routing(before, *id) == routing(current, *id)
                && bus.is_none_or(|id| routing(before, id) == routing(current, id))
        }
        Change::SetSidechain { track: id, sidechain, .. } => {
            (if *id == 0 { before.master_effects == current.master_effects } else { track(*id) })
                && sidechain.is_none_or(|link| track(link.source))
        }
        Change::SetTrackSend { track: id, bus, db, .. } => {
            // 只有删除会分离曲线。调整电平可保留用户刚画的同目标自动化。
            if db.is_none() {
                let lane = |song: &Song| song.tracks.iter().find(|t| t.id == *id)
                    .and_then(|t| t.mix_automation.iter().find(|l| l.target == super::song::ParamTarget::Send {bus:*bus})).cloned();
                if lane(before) != lane(current) {return false;}
            }
            let send = |song: &Song| {
                song.tracks
                    .iter()
                    .find(|track| track.id == *id)
                    .map(|track| {
                        (
                            track.kind,
                            track.sends.iter().find(|send| send.bus == *bus).copied(),
                        )
                    })
            };
            send(before) == send(current)
        }
        Change::AddClip { track: id, .. } => track(*id) && before.next_id == current.next_id,
        Change::DeleteTrack { track: id } => {
            track(*id)
                && bus_inputs(before, *id).eq(bus_inputs(current, *id))
                && before.trigger_routes().filter(|(source, ..)| source == id)
                    .eq(current.trigger_routes().filter(|(source, ..)| source == id))
                && before
                    .tracks
                    .iter()
                    .find(|t| t.id == *id)
                    .is_some_and(|t| t.clips.iter().all(|c| clip(c.id)))
        }
        Change::AddEffect { track: 0, .. } => before.next_id == current.next_id
            && before.master_effects == current.master_effects,
        Change::MoveEffect { track: 0, .. } | Change::RemoveEffect { track: 0, .. }
        | Change::SetAutomation { track: 0, .. } | Change::SetMixAutomation { track: 0, .. }
        | Change::PluginParameter { track: 0, .. } => before.master_effects == current.master_effects
            && before.master_parameters == current.master_parameters && before.master_automation == current.master_automation
            && before.master_mix_automation == current.master_mix_automation && before.master_db == current.master_db,
        Change::AddEffect { track: id, .. } => before.next_id == current.next_id && track(*id),
        Change::SetTrack { track: id, .. }
        | Change::Mix { track: id, .. }
        | Change::Plugin { track: id, .. }
        | Change::SetBuiltinEffect { track: id, .. }
        | Change::MoveEffect { track: id, .. }
        | Change::RemoveEffect { track: id, .. }
        | Change::PluginState { track: id, .. }
        | Change::PluginParameter { track: id, .. }
        | Change::SetAutomation { track: id, .. } => track(*id),
        Change::SetMixAutomation {track:id,lane} => track(*id) && before.timing()==current.timing()
            && !current.automation_clips.iter().any(|c|c.linked_to(super::song::ParamRef{track:*id,target:lane.target}))
            && current.tracks.iter().find(|t|t.id==*id).is_none_or(|t|t.audio_clips.iter().all(|c|!current.clip_agent_locked(c.id))),
        Change::MoveClip { clip: id, .. }
        | Change::ResizeClip { clip: id, .. }
        | Change::DeleteClip { clip: id }
        | Change::InsertNote { clip: id, .. }
        | Change::DeleteNote { clip: id, .. }
        | Change::SetNoteExpression { clip:id,.. }
        | Change::SetMidiControls { clip: id, .. } => clip(*id),
        Change::DuplicateClip { clip:id, track:destination, start, .. } => {
            let target = |song:&Song| {
                let (owner,c) = song.clip(*id)?;
                let length = song.pattern(c).length;
                let at = start.unwrap_or(c.start+length);
                let track = song.tracks.iter().find(|t|t.id==destination.unwrap_or(owner.id))?;
                Some(track.clips.iter().filter(|item| item.start<at.saturating_add(length)
                    && item.start+song.pattern(item).length>at).map(|item|item.id).collect::<Vec<_>>())
            };
            clip(*id) && destination.is_none_or(track) && before.next_id==current.next_id
                && target(before)==target(current)
        }
        Change::MoveClipToTrack {
            clip: id,
            track: destination,
            ..
        } => clip(*id) && track(*destination),
        Change::EditNote(edit) => clip(edit.clip),
        Change::SetTiming { .. } | Change::SetTimingChange(_) | Change::SetTimingPoints(_) => {
            before.timing() == current.timing()
        }
        Change::SetMaster { .. } => before.master_db == current.master_db,
        Change::UpsertSection { .. } | Change::DeleteSection { .. } => {
            before.sections == current.sections
        }
        Change::SetSectionChords { id, .. } => {
            before.section(*id).ok() == current.section(*id).ok()
        }
        Change::SetMemory { .. } => {
            before.key_signature == current.key_signature && before.memory == current.memory
        }
    }
}

pub(super) fn notes_in(notes: &[Note], scope: &Range<u32>) -> Vec<Note> {
    let mut scoped: Vec<_> = notes
        .iter()
        .copied()
        .filter(|n| scope.contains(&n.start))
        .collect();
    scoped.sort_unstable_by_key(|n| n.id);
    scoped
}

#[cfg(test)]
#[test]
fn bs_18_track_dependencies_keep_boundaries_and_clip_edits_keep_notes() -> Result<()> {
    let mut song = Song::empty();
    let track = song.add_track(BuiltinInstrument::Synth)?;
    let clip = song.add_midi_take(track, 0, 3840,
        vec![Note { id: 0, pitch: 60, velocity: 87, start: 0, length: 120 }], vec![])?;
    let mix = Change::SetInstrumentMacro {
        track, r#macro: super::instrument::InstrumentMacro::Brightness, value: 65,
    };
    let base = project_base(&song, std::slice::from_ref(&mix));
    assert!(base.patterns[0].notes.is_empty());
    assert_eq!(base.patterns[0].length, 3840);
    assert!(project_dependency(&base, &song, &mix,None));
    let resize = Change::ResizeClip { clip, length: 1920 };
    let original = project_base(&song, std::slice::from_ref(&resize));
    song.apply(Change::InsertNote { clip, note: Note { id: 0, pitch: 67, velocity: 90, start: 300, length: 120 } })?;
    assert!(!project_dependency(&original, &song, &resize,None));
    assert!(project_dependency(&base, &song, &mix,None));
    song.apply(mix.clone())?;
    assert!(!project_dependency(&base, &song, &mix,None));
    Ok(())
}
