use crate::project::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    arrangement::{SectionArrangement, SectionTransition, TransitionKind},
    candidate::{Candidate, CandidateEdit, ClipContext, PlannedGroup},
    instrument,
    music::Part,
    song::{Change, Mix, Section, Song, TimingPoint, Track, TrackKind},
    workbench::Workbench,
};

pub use super::music::ArrangementStyle;

#[derive(schemars::JsonSchema, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Ask,
    Plan,
    #[default]
    Edit,
    Goal,
    Review,
}

#[derive(schemars::JsonSchema, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolCatalog {
    Fixed,
    OnDemand,
}

#[derive(schemars::JsonSchema, Clone, Default, Serialize, Deserialize)]
pub struct ModelSelection {
    pub connection: Option<String>,
    pub model: Option<String>,
    pub thinking: Option<String>,
}

impl ModelSelection {
    pub(super) fn validate_choice(&self)->Result<()>{
        ensure(self.connection.as_ref().is_some_and(|id|valid_text(id,256))
            && self.model.as_ref().is_some_and(|id|valid_text(id,256))
            && self.thinking.as_ref().is_none_or(|id|valid_text(id,32)), "续作需明确选择连接和模型")
    }
}

#[derive(schemars::JsonSchema, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PerceptionAssist {
    Off,
    #[default]
    Auto,
    Light,
    Standard,
    Enhanced,
}

#[derive(schemars::JsonSchema, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Control {
    TeamStart { plan: super::agent::team::TeamPlan },
    TeamLock {id:String,track:u32,locked:bool},
    TeamPin {id:String,version:String,pinned:bool},
    TeamRestore { id:String, version:Option<String> },
    TeamMerge { id:String, version:String, task:usize, window:Option<[u32;2]>, title:Option<String>,
        #[serde(default)] additional:Vec<super::agent::team::MergePick>, #[serde(default)] preview:bool,
        review_selection:Option<ModelSelection>,render_budget:Option<u32>,batch_size:Option<usize>,
        selection:Option<ModelSelection>,token_budget:Option<u64>,cost_budget_usd:Option<f64>,#[serde(default)] clear_cost_budget:bool },
    TeamRebase { id:String, revision:u32, #[serde(default)] preview:bool, #[serde(default)] preserve:Vec<usize>, #[serde(default)] manual_priority:Vec<usize>, review_selection:Option<ModelSelection>, render_budget:Option<u32>, batch_size:Option<usize>, #[serde(default)] refresh:Vec<usize>, #[serde(default)] clear_cost_budget:bool, selection: Option<ModelSelection>, token_budget: Option<u64>, cost_budget_usd: Option<f64> },
    TeamResume { id: String, title:Option<String>, window:Option<[u32;2]>, #[serde(default)] append:Vec<super::agent::team::Part>, review_selection:Option<ModelSelection>,render_budget:Option<u32>,batch_size:Option<usize>, #[serde(default)] clear_cost_budget:bool, redo: Option<usize>, motif:Option<super::agent::team::Motif>, #[serde(default)] detach_motif:bool, guidance:Option<String>, selection: Option<ModelSelection>, token_budget: Option<u64>, cost_budget_usd: Option<f64> },
    TeamStage { id: String, balance:Option<super::agent::team::StageMix> },
    TeamGoal {id:String},
    TeamCancel { id: String, #[serde(default)] pause:bool },
    ProjectQuota { tasks: Option<u64>, tokens: Option<u64>, #[serde(default)] reset: bool },
    SetPerceptionAssist { thread_id: String, value: PerceptionAssist },
    ThreadCreate { title: Option<String> },
    ThreadSelect { id: String },
    ThreadRename { id: String, title: String },
    ThreadPin { id: String, pinned: bool },
    ThreadDelete { id: String },
    Answer {
        id: String,
        answer: String,
    },
    Compact,
    Connection {
        request: Value,
    },
    ConnectionCancel,
    AuthReply {
        id: String,
        answer: Value,
    },
    AuthOpen {
        id: String,
    },
    PlanRevise {
        version: u32,
        feedback: String,
    },
    PlanApprove {
        version: u32,
    },
    PlanExecute {
        version: u32,
    },
    GoalStart {
        #[serde(default)]
        one_step: bool,
        version: u32,
        token_budget: Option<u64>,
        render_budget: Option<u64>,
        time_budget_ms: Option<u64>,
        cost_budget_usd: Option<f64>,
    },
    GoalPause,
    GoalResume {
        #[serde(default)]
        one_step: bool,
        selection: Option<ModelSelection>,
        checkpoint: Option<u32>,
        token_budget: Option<u64>,
        render_budget: Option<u64>,
        time_budget_ms: Option<u64>,
        cost_budget_usd: Option<f64>,
        arrangement_style: Option<ArrangementStyle>,
    },
    GoalRedoPart {
        checkpoint: u32,
        section: u32,
        part: Part,
        arrangement_style: ArrangementStyle,
    },
    GoalSteer {
        guidance: Option<String>,
        protect_clip: Option<u32>,
    },
    GoalCancel,
    GoalReview {
        checkpoint: Option<u32>,
    },
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct PlanSpec {
    pub title: String,
    pub milestones: Vec<Milestone>,
    #[serde(default)]
    pub constraints: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Milestone {
    pub title: String,
    pub action: MilestoneAction,
    pub section: Option<u32>,
    pub sections: Option<[u32; 2]>,
    pub parts: Option<Vec<Part>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrangement_style: Option<ArrangementStyle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    track_instrument: Option<InstrumentStep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    track_mix: Option<MixStep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    midi_expression: Option<ExpressionStep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    audio_plan: Option<super::audio_plan::AudioPlan>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reconstruction: Option<super::transcription::Reconstruction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    audio_sources: Option<String>,
    pub criterion: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct InstrumentStep {
    track: u32,
    instrument: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct MixStep {
    track: u32,
    db: Option<i32>,
    pan: Option<i32>,
}

#[derive(Clone, Serialize, Deserialize)]
struct ExpressionStep {
    clip: u32,
    velocity_delta: i32,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum MilestoneAction {
    Team,
    Arrangement,
    DrumFill,
    BassTransition,
    VoiceLeading,
    TrackInstrument,
    TrackMix,
    MidiExpression,
    AudioPlan,
    Reconstruction,
}

impl Milestone {
    fn normalize(&mut self) {
        self.audio_sources = None;
        if !matches!(self.action, MilestoneAction::Reconstruction) { self.reconstruction = None; }
        if !matches!(self.action, MilestoneAction::AudioPlan) { self.audio_plan = None; }
        // 兼容接口可能填充未使用的可选字段，计划只记录所选动作的参数。
        if !matches!(self.action, MilestoneAction::DrumFill | MilestoneAction::BassTransition | MilestoneAction::VoiceLeading) {
            self.sections = None;
        }
        if !matches!(self.action, MilestoneAction::Arrangement | MilestoneAction::MidiExpression) {
            self.section = None;
        }
        if matches!(self.action, MilestoneAction::Arrangement) {
            self.parts = self.parts.take().filter(|parts| !parts.is_empty());
        } else {
            self.parts = None;
            self.arrangement_style = None;
        }
        if !matches!(self.action, MilestoneAction::TrackInstrument) {
            self.track_instrument = None;
        }
        if !matches!(self.action, MilestoneAction::TrackMix) {
            self.track_mix = None;
        }
        if !matches!(self.action, MilestoneAction::MidiExpression) {
            self.midi_expression = None;
        }
    }

    fn targets(&self) -> Result<Vec<u32>> {
        match (self.action, self.section, self.sections) {
            (MilestoneAction::Team,_,_)=>Err("团队里程碑只能由完成复核的协作生成".into()),
            (MilestoneAction::Arrangement, Some(section), None) => {
                if let Some(parts) = &self.parts {
                    ensure(!parts.is_empty() && parts.len() <= 3, "请选择 1–3 个声部")?;
                    ensure(
                        parts
                            .iter()
                            .enumerate()
                            .all(|(index, part)| !parts[..index].contains(part)),
                        "声部不能重复",
                    )?;
                }
                Ok(vec![section])
            }
            (MilestoneAction::Arrangement, _, _) => Err("编曲步骤须指定一个段落".into()),
            (MilestoneAction::MidiExpression, Some(section), None) => Ok(vec![section]),
            (MilestoneAction::MidiExpression, _, _) => Err("MIDI 表情步骤须指定一个段落".into()),
            (MilestoneAction::TrackInstrument | MilestoneAction::TrackMix | MilestoneAction::AudioPlan | MilestoneAction::Reconstruction, None, None) => Ok(Vec::new()),
            (_, None, Some([first, second])) if first != second && self.parts.is_none() => {
                Ok(vec![first, second])
            }
            _ => Err("衔接步骤须指定两个相邻段落".into()),
        }
    }

    fn track_change(&self, workbench: &Workbench, song: &Song) -> Result<(&'static str, Change)> {
        let find_track = |id| -> Result<&Track> {
            song.tracks.iter().find(|track| track.id == id).ok_or("未找到计划目标轨道".into())
        };
        if matches!(self.action, MilestoneAction::TrackInstrument) {
            let step = self.track_instrument.as_ref().ok_or("请填写音色目标轨道和音色")?;
            let track = find_track(step.track)?;
            ensure(track.kind == TrackKind::Midi && track.frozen.is_none(), "请选择未冻结的 MIDI 轨道更换音色")?;
            let instrument = step.instrument.trim();
            let builtin = instrument.starts_with("builtin:") || instrument.starts_with("surge:");
            let change = instrument::selection(&workbench.engine, track.id, builtin.then_some(instrument), (!builtin).then_some(instrument))?;
            return Ok(("更换轨道音色", change));
        }
        let step = self.track_mix.as_ref().ok_or("请填写混音目标轨道和参数")?;
        let track = find_track(step.track)?;
        ensure(matches!(track.kind, TrackKind::Midi | TrackKind::Audio), "请选择 MIDI 或音频来源轨")?;
        ensure(
            (step.db.is_some() || step.pan.is_some())
                && step.db.is_none_or(|db| (-60..=6).contains(&db))
                && step.pan.is_none_or(|pan| (-100..=100).contains(&pan)),
            "请填写 -60 至 6 dB 的音量或 -100 至 100 的声像",
        )?;
        let mix = Mix { db: step.db.unwrap_or(track.mix.db), pan: step.pan.unwrap_or(track.mix.pan), ..track.mix };
        Ok(("调整轨道混音", Change::Mix { track: track.id, mix }))
    }

    fn expression_target(&self, song: &Song) -> Result<(ClipContext, std::ops::Range<u32>, i32)> {
        let step = self.midi_expression.as_ref().ok_or("请填写 MIDI 表情片段和力度变化")?;
        ensure((-24..=24).contains(&step.velocity_delta) && step.velocity_delta != 0, "力度变化须为 ±1–24")?;
        let section = song.section(self.section.ok_or("请选择 MIDI 表情段落")?)?;
        let range = section.ticks(song);
        let context = ClipContext::capture(song, step.clip)?;
        ensure(!context.agent_locked, "该 MIDI 片段已锁定 Agent 编辑")?;
        ensure(context.start <= range.start && range.end <= context.start + context.length, "表情目标片段须覆盖所选段落")?;
        let range = range.start - context.start..range.end - context.start;
        Ok((context, range, step.velocity_delta))
    }

    fn groups(&self, workbench: &Workbench, song: &Song, style: ArrangementStyle) -> Result<Candidate> {
        let targets = self.targets()?;
        let kind = match self.action {
            MilestoneAction::Team=>return Err("协作里程碑请返回团队按成员重做".into()),
            MilestoneAction::Reconstruction => {
                let request = self.reconstruction.as_ref().ok_or("复刻步骤需要 reconstruction")?;
                ensure(self.audio_sources.as_deref() == Some(request.sources(song)?.as_str()),
                    "复刻素材或时间图已变化，请重新拟定步骤")?;
                return request.build(workbench, song);
            }
            MilestoneAction::AudioPlan => {
                let plan = self.audio_plan.as_ref().ok_or("音频步骤需要 audio_plan")?;
                ensure(self.audio_sources.as_deref() == Some(plan.sources(&workbench.project)?.as_str()),
                    "音频源片段或速度已修改，请重新拟定此步骤，保留手工修改")?;
                let mut draft = song.clone();
                let mut groups = Vec::new();
                for mut group in plan.compile(song, workbench.group_limits.batch)? {
                    if !groups.is_empty() { group.depends_on.push(groups.len() as u32); }
                    Workbench::append_group(&mut draft, &mut groups, group)?;
                }
                return Ok(Candidate { groups });
            }
            MilestoneAction::Arrangement => return SectionArrangement {
                section: targets[0],
                chords: None,
                parts: self.parts.clone(),
            }.candidate(song, None, style),
            MilestoneAction::TrackInstrument | MilestoneAction::TrackMix => {
                let (title, change) = self.track_change(workbench, song)?;
                let group = Workbench::build_group(song, PlannedGroup {
                    title: title.into(), rationale: self.criterion.clone(), changes: vec![change], depends_on: Vec::new(),
                }, 1)?;
                return Ok(Candidate { groups: vec![group] });
            }
            MilestoneAction::MidiExpression => {
                let (context, range, delta) = self.expression_target(song)?;
                let edits = context.notes.iter()
                    .filter(|note| range.contains(&note.start) && note.start + note.length <= range.end)
                    .filter_map(|&before| {
                        let velocity = (before.velocity as i32 + delta).clamp(1, 127) as u32;
                        (velocity != before.velocity).then_some(CandidateEdit {
                            before: Some(before), after: super::song::Note { velocity, ..before }, deleted: false,
                        })
                    }).collect::<Vec<_>>();
                ensure(!edits.is_empty(), "段落内没有可调整力度的完整音符")?;
                let mut group = context.group(range, edits);
                group.id = 1;
                group.title = "调整 MIDI 力度".into();
                group.rationale = format!("力度 {delta:+} · {}", self.criterion);
                return Ok(Candidate { groups: vec![group] });
            }
            MilestoneAction::DrumFill => TransitionKind::DrumFill,
            MilestoneAction::BassTransition => TransitionKind::Bass,
            MilestoneAction::VoiceLeading => TransitionKind::VoiceLeading,
        };
        SectionTransition { sections: [targets[0], targets[1]] }
            .variants(song, None, kind)?
            .into_iter().next().map(|(_, candidate)| candidate)
            .ok_or("该步骤没有可试听的改动".into())
    }
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum PlanStatus {
    Draft,
    Approved,
    Running,
    Done,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Plan {
    pub version: u32,
    #[serde(flatten)]
    pub spec: PlanSpec,
    pub base_revision: u32,
    pub status: PlanStatus,
    pub source_task: usize,
    pub model: ModelSelection,
    #[serde(default,skip_serializing_if="Option::is_none")]
    audio_range: Option<std::ops::Range<u32>>,
    sections: Vec<Section>,
    meter: (u32, u32),
    #[serde(default, skip_serializing_if = "<[TimingPoint]>::is_empty")]
    timing_points: std::sync::Arc<[TimingPoint]>,
}

impl Plan {
    // 只迁移仍与完整来源一致的存档，不能把用户的新编辑当成已批准的原始输入。
    pub fn migrate_audio_sources(&mut self, song:&Song) -> bool {
        let mut changed=false;
        for step in &mut self.spec.milestones {
            if let (Some(plan), Some(saved)) = (&step.audio_plan, &mut step.audio_sources)
                && let Ok(current) = plan.sources(song)
                && *saved!=current && plan.source_key(song,true).is_ok_and(|full| *saved==full) {
                *saved=current;
                changed=true;
            }
        }
        changed
    }

    pub fn draft(
        mut spec: PlanSpec,
        workbench: &Workbench,
        version: u32,
        source_task: usize,
        model: ModelSelection,
        range: Option<(u32, u32)>,
        selected_clip: Option<u32>,
        selected_section: Option<u32>,
    ) -> Result<Self> {
        let song = &workbench.project;
        ensure(valid_text(&spec.title, 120), "计划标题最多 120 字")?;
        ensure(
            (1..=4).contains(&spec.milestones.len()),
            "计划需包含 1–4 个制作里程碑",
        )?;
        ensure(
            spec.constraints.len() <= 12
                && spec.constraints.iter().all(|text| valid_text(text, 400)),
            "请精简制作约束",
        )?;
        let mut sections = Vec::new();
        if let Some(id)=selected_section {sections.push(song.section(id)?.clone());}
        for milestone in &mut spec.milestones {
            milestone.normalize();
            ensure(
                valid_text(&milestone.title, 120) && valid_text(&milestone.criterion, 400),
                "每个里程碑须填写标题与验收标准",
            )?;
            let targets = milestone.targets()?;
            match milestone.action {
                MilestoneAction::Reconstruction => {
                    ensure(selected_clip.is_none(), "请从整个工程或小节范围拟定复刻计划")?;
                    milestone.audio_sources = Some(milestone.reconstruction.as_ref().ok_or("复刻步骤需要 reconstruction")?.sources(song)?);
                }
                MilestoneAction::AudioPlan => {
                    ensure(selected_clip.is_none(), "请从整个工程或小节范围拟定音频编排")?;
                    let plan = milestone.audio_plan.as_ref().ok_or("音频步骤需要 audio_plan")?;
                    milestone.audio_sources = Some(plan.sources(song)?);
                }
                MilestoneAction::TrackInstrument | MilestoneAction::TrackMix => {
                    ensure(range.is_none() && selected_clip.is_none(), "整轨音色与混音须从整个工程拟定计划")?;
                    milestone.track_change(workbench, song)?;
                }
                MilestoneAction::MidiExpression => {
                    let (context, _, _) = milestone.expression_target(song)?;
                    ensure(selected_clip.is_none_or(|clip| clip == context.clip), "请选择当前片段调整 MIDI 力度")?;
                }
                _ => {}
            }
            for &id in &targets {
                let section = song.section(id)?;
                let bars = section.bar_range();
                ensure(
                    range.is_none_or(|(first, last)| first <= bars.0 && bars.1 <= last),
                    "计划段落超出任务选区",
                )?;
                if !sections.iter().any(|stored: &Section| stored.id == id) {
                    sections.push(section.clone());
                }
            }
            if let [first, second] = targets.as_slice() {
                let first = song.section(*first)?.bar_range();
                let second = song.section(*second)?.bar_range();
                ensure(
                    first.1.checked_add(1) == Some(second.0)
                        || second.1.checked_add(1) == Some(first.0),
                    "衔接的两个段落必须相邻",
                )?;
            }
        }
        let plan = Self {
            version,
            spec,
            base_revision: song.revision,
            status: PlanStatus::Draft,
            source_task,
            model,
            audio_range:range.map(|(a,b)|song.timing().bars(a,b)),
            sections,
            meter: (song.time_sig_num, song.time_sig_den),
            timing_points: song.timing_points.clone(),
        };
        if plan.spec.milestones.iter().any(|m| m.audio_plan.is_some() || m.reconstruction.is_some()) {
            let mut preview = Candidate { groups: Vec::new() };
            for index in 0..plan.spec.milestones.len() {
                preview = plan.advance(workbench, &preview, index, None)?;
            }
        }
        Ok(plan)
    }

    pub fn check(&self, song: &Song) -> Result<()> {
        ensure(
            self.meter == (song.time_sig_num, song.time_sig_den)
                && self.timing_points == song.timing_points
                && self.sections.iter().all(|expected| {
                    song.section(expected.id)
                        .is_ok_and(|section| section == expected)
                }),
            "计划引用的段落、拍号或和弦已变更，请先修订计划",
        )
    }

    pub fn advance(
        &self,
        workbench: &Workbench,
        previous: &Candidate,
        index: usize,
        style: Option<ArrangementStyle>,
    ) -> Result<Candidate> {
        self.check(&workbench.project)?;
        let milestone = &self.spec.milestones[index];
        let projected = workbench.candidate_preview(previous)?;
        let mut next = previous.clone();
        let offset = previous
            .groups
            .iter()
            .map(|group| group.id)
            .max()
            .unwrap_or(0);
        let style = style.or(milestone.arrangement_style).unwrap_or_default();
        for mut group in milestone.groups(workbench, &projected, style)?.groups {
            if matches!(milestone.action,MilestoneAction::AudioPlan | MilestoneAction::Reconstruction) && let Some(range)=&self.audio_range {
                group.write_scope=Some(super::candidate::WriteScope{controller:None,track:None,clip:None,range:Some(range.clone()),notes:vec![]});
                group.check_initial_scope(&projected)?;
            }
            group.mark_staged_references(&workbench.project);
            group.id += offset;
            for id in &mut group.depends_on {
                *id += offset;
            }
            let dependencies = previous
                .groups
                .iter()
                .filter(|earlier| {
                    group.range().start < earlier.range().end
                        && earlier.range().start < group.range().end
                        || group.relies_on_created_track(earlier)
                })
                .map(|earlier| earlier.id)
                .collect::<Vec<_>>();
            group.depends_on.extend(dependencies);
            group.depends_on.sort_unstable();
            group.depends_on.dedup();
            next.groups.push(group);
        }
        ensure(
            next.groups.len() > previous.groups.len(),
            "制作候选须包含新增的有效改动",
        )?;
        super::tool_contract::budget("batch_groups",0,next.groups.len()-previous.groups.len(),workbench.group_limits.batch)?;
        workbench.group_limits.check(&next.groups,0,[0,0])?;
        workbench.candidate_preview(&next)?;
        Ok(next)
    }
}

pub(super) fn valid_text(text: &str, limit: usize) -> bool {
    !text.trim().is_empty() && text.chars().count() <= limit
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum GoalStatus {
    Running,
    Paused,
    BudgetLimited,
    AwaitReview,
    Accepted,
    Cancelled,
    Conflict,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Checkpoint {
    #[serde(default,skip_serializing_if="Option::is_none")] pub team_stamp:Option<String>,
    pub id: u32,
    pub parent: Option<u32>,
    pub milestone: usize,
    pub title: String,
    pub base_revision: u32,
    pub candidate: Candidate,
    pub evidence: String,
    #[serde(default)]
    pub task_id: Option<usize>,
    #[serde(default)]
    pub redo: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrangement_style: Option<ArrangementStyle>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct GoalSteering {
    pub guidance: Option<String>,
    pub protect_clip: Option<u32>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct GoalAttempt {
    #[serde(default, skip_serializing_if="Option::is_none")]
    pub peak_window: Option<(u32, u32, f64)>,
    #[serde(default)]
    pub selection: Option<ModelSelection>,
    pub task_id: usize,
    pub parent: Option<u32>,
    pub milestone: usize,
    pub elapsed_ms: u64,
    pub tokens: u64,
    pub renders: u64,
    pub cost_usd: f64,
    pub cost_unknown: bool,
    #[serde(default)]
    pub billing_pending: bool,
    pub requests: u64,
    pub stop_reason: Option<super::agent::StopReason>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Goal {
    #[serde(default)]
    pub one_step: bool,
    pub id: u32,
    pub plan: Plan,
    pub status: GoalStatus,
    pub checkpoints: Vec<Checkpoint>,
    pub active: Option<u32>,
    pub token_budget: Option<u64>,
    pub tokens_used: u64,
    #[serde(default)]
    pub time_budget_ms: Option<u64>,
    #[serde(default)]
    pub cost_budget_usd: Option<f64>,
    #[serde(default)]
    pub attempts: Vec<GoalAttempt>,
    #[serde(default)]
    pub prior_cost_unknown: bool,
    #[serde(default)]
    pub render_budget: Option<u64>,
    #[serde(default)]
    pub renders_used: u64,
    #[serde(default)]
    pub steering: Option<GoalSteering>,
    #[serde(default)]
    pub guidance: Option<String>,
    #[serde(default)]
    pub protected_clips: Vec<u32>,
    #[serde(default)]
    pub excluded_groups: Vec<String>,
    pub error: Option<String>,
    pub accept_label: Option<String>,
    pub accepted_saved: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_arrangement_style: Option<ArrangementStyle>,
    #[serde(skip)]
    pub review_checkpoints: Vec<u32>,
    // 重试确认只对同一来源、有效前缀和当前修订生效。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_from: Option<(Option<u32>, Option<u32>, u32)>,
}

impl Goal {
    pub fn team(id:u32, song:&Song, title:&str, model:ModelSelection, steps:Vec<String>, source_task:usize, budget:u64)->Self{
        let milestones=steps.into_iter().map(|title|Milestone{
            title,action:MilestoneAction::Team,criterion:"核对分工、目标选区和合奏测量".into(),
            section:None,sections:None,parts:None,arrangement_style:None,track_instrument:None,track_mix:None,
            midi_expression:None,audio_plan:None,reconstruction:None,audio_sources:None,
        }).collect();
        let plan=Plan{version:id,base_revision:song.revision,status:PlanStatus::Done,source_task,model,
            spec:PlanSpec{title:title.chars().take(100).collect(),milestones,constraints:Vec::new()},
            audio_range:None,sections:Vec::new(),meter:(song.time_sig_num,song.time_sig_den),timing_points:song.timing_points.clone()};
        Self::new(id,plan,Some(budget),None)
    }

    pub fn from_team(&self)->bool {
        self.plan.spec.milestones.first().is_some_and(|m|matches!(m.action,MilestoneAction::Team))
    }

    pub fn new(id: u32, plan: Plan, token_budget: Option<u64>, render_budget: Option<u64>) -> Self {
        Self {
            id,
            plan,
            status: GoalStatus::Running,
            one_step: false,
            checkpoints: Vec::new(),
            active: None,
            token_budget,
            tokens_used: 0,
            time_budget_ms: None,
            cost_budget_usd: None,
            attempts: Vec::new(),
            prior_cost_unknown: false,
            render_budget,
            renders_used: 0,
            steering: None,
            guidance: None,
            protected_clips: Vec::new(),
            excluded_groups: Vec::new(),
            error: None,
            accept_label: None,
            accepted_saved: false,
            delivery: None,
            next_arrangement_style: None,
            review_checkpoints: Vec::new(),
            retry_from: None,
        }
    }

    pub fn checkpoint(&self, id: u32) -> Option<&Checkpoint> {
        self.checkpoints.iter().find(|item| item.id == id)
    }

    pub fn completed(&self) -> usize {
        self.active
            .and_then(|id| self.checkpoint(id))
            .map_or(0, |item| item.milestone)
    }

    pub fn review_open(&self) -> bool {
        !self.review_checkpoints.is_empty()
    }

    pub fn can_branch_from(&self, checkpoint: &Checkpoint) -> bool {
        self.plan
            .spec
            .milestones
            .get(checkpoint.milestone)
            .is_some_and(|step| matches!(step.action, MilestoneAction::Arrangement))
    }

    fn checkpoint_style(&self, checkpoint: &Checkpoint) -> Option<ArrangementStyle> {
        checkpoint.arrangement_style.or_else(|| {
            let step = self
                .plan
                .spec
                .milestones
                .get(checkpoint.milestone.checked_sub(1)?)?;
            matches!(step.action, MilestoneAction::Arrangement)
                .then(|| step.arrangement_style.unwrap_or_default())
        })
    }

    pub fn checkpoint_label(&self, checkpoint: &Checkpoint) -> String {
        let mut branch = Some(checkpoint);
        while let Some(step) = branch {
            if let Some(style) = self.checkpoint_style(step) {
                return format!(
                    "#{} · {} · {}",
                    checkpoint.id,
                    checkpoint.title,
                    style.label()
                );
            }
            branch = step
                .parent
                .filter(|id| *id < step.id)
                .and_then(|id| self.checkpoint(id));
        }
        format!("#{} · {}", checkpoint.id, checkpoint.title)
    }

    pub fn start_attempt(&mut self, task_id: usize) {
        self.attempts.push(GoalAttempt {
            selection: Some(self.plan.model.clone()),
            task_id, parent: self.active, milestone: self.completed() + 1,
            ..GoalAttempt::default()
        });
    }

    pub fn elapsed_ms(&self) -> u64 {
        self.attempts.iter().map(|a| a.elapsed_ms).fold(0, u64::saturating_add)
    }

    pub fn cost_usd(&self) -> f64 {
        self.attempts.iter().map(|a| a.cost_usd).sum()
    }

    pub fn cost_unknown(&self) -> bool {
        self.prior_cost_unknown || self.attempts.iter().any(|a| a.cost_unknown || a.billing_pending)
    }

    pub fn time_reached(&self) -> bool {
        self.time_budget_ms.is_some_and(|limit| self.elapsed_ms() >= limit)
    }

    pub fn cost_reached(&self) -> bool {
        self.cost_budget_usd.is_some_and(|limit| self.cost_unknown() || self.cost_usd() >= limit)
    }

    pub fn budget_reached(&self) -> bool {
        self.token_budget
            .is_some_and(|limit| self.tokens_used >= limit)
            || self.render_budget_reached() || self.time_reached() || self.cost_reached()
    }

    pub fn render_budget_reached(&self) -> bool {
        self.render_budget
            .is_some_and(|limit| self.renders_used >= limit)
    }

    pub fn candidate(&self) -> Candidate {
        self.active.and_then(|id| self.checkpoint(id)).map_or_else(
            || Candidate { groups: Vec::new() },
            |item| item.candidate.clone(),
        )
    }

    pub fn valid_prefix(&self, workbench: &Workbench, mut active: Option<u32>) -> Option<u32> {
        while let Some(checkpoint) = active.and_then(|id| self.checkpoint(id)) {
            if self
                .restrict_candidate(workbench, checkpoint.candidate.clone())
                .and_then(|(candidate, _)| {
                    workbench.check_candidate_sources(&candidate)?;
                    workbench.candidate_preview(&candidate)
                })
                .is_ok()
            {
                break;
            }
            active = checkpoint.parent;
        }
        active
    }

    pub fn restrict_candidate(
        &self,
        workbench: &Workbench,
        candidate: Candidate,
    ) -> Result<(Candidate, Vec<String>)> {
        if self.protected_clips.is_empty() {
            return Ok((candidate, Vec::new()));
        }
        let mut guarded = workbench.project.clone();
        for &clip in &self.protected_clips {
            if guarded.clip(clip).is_some() || guarded.audio_clip(clip).is_some() {
                guarded.set_clip_agent_lock(clip, true)?;
            }
        }
        let mut kept = Candidate { groups: Vec::new() };
        let mut excluded = Vec::new();
        let mut excluded_ids = Vec::new();
        for group in candidate.groups {
            if group.depends_on.iter().any(|id| excluded_ids.contains(id))
                || group.reads_protected_audio(&guarded) {
                excluded_ids.push(group.id);
                excluded.push(group.title);
                continue;
            }
            kept.groups.push(group);
            let projected = workbench.candidate_preview(&kept)?;
            if guarded.check_candidate_protection(&projected).is_err() {
                let group = kept.groups.pop().expect("存在刚投影的改动组");
                excluded_ids.push(group.id);
                excluded.push(group.title);
            }
        }
        Ok((kept, excluded))
    }

    pub fn record_exclusions(&mut self, excluded: Vec<String>) {
        for title in excluded {
            if !self.excluded_groups.contains(&title) {
                self.excluded_groups.push(title);
            }
        }
    }

    pub fn record(&mut self, candidate: Candidate, revision: u32, evidence: String) {
        let id = self.checkpoints.last().map_or(1, |item| item.id + 1);
        let milestone = self.completed() + 1;
        let empty = candidate.groups.is_empty();
        let arrangement_style = self.next_arrangement_style.take();
        self.checkpoints.push(Checkpoint {
            team_stamp:None,
            id,
            parent: self.active,
            milestone,
            title: self.plan.spec.milestones[milestone - 1].title.clone(),
            base_revision: revision,
            candidate,
            evidence,
            task_id: self.attempts.last().map(|a| a.task_id),
            redo: None,
            arrangement_style,
        });
        self.active = Some(id);
        self.status = if milestone == self.plan.spec.milestones.len() && empty {
            self.error = Some("保护范围已排除所有候选改动，可以结束 Goal 后修订计划。".into());
            GoalStatus::Paused
        } else if milestone == self.plan.spec.milestones.len() {
            GoalStatus::AwaitReview
        } else if self.budget_reached() {
            self.error = Some(self.budget_message().into());
            GoalStatus::BudgetLimited
        } else if self.one_step {
            GoalStatus::Paused
        } else {
            GoalStatus::Running
        };
    }

    pub fn budget_stop(&self) -> super::agent::StopReason {
        use super::agent::StopReason;
        if self.cost_reached() {
            StopReason::CostBudget
        } else if self.time_reached() {
            StopReason::TimeBudget
        } else if self.render_budget_reached() {
            StopReason::RenderBudget
        } else {
            StopReason::TokenBudget
        }
    }

    pub fn budget_message(&self) -> &'static str {
        if self.cost_reached() && self.cost_unknown() {
            "部分请求费用未知，无法核实剩余预算。请结束目标并核对提供方账单。"
        } else if self.cost_reached() {
            "已达到 Goal 费用预算，请提高预算后继续。"
        } else if self.time_reached() {
            "已达到 Goal 活跃时长预算，请提高预算后继续。"
        } else if self.render_budget_reached() {
            "已达到 Goal 渲染预算，请提高预算后继续。"
        } else {
            "已达到 Goal Token 预算，请提高预算后继续。"
        }
    }

    fn redo_targets(&self, checkpoint: &Checkpoint) -> Vec<Value> {
        if checkpoint.milestone != self.plan.spec.milestones.len() {
            return Vec::new();
        }
        let mut seen = std::collections::HashSet::new();
        checkpoint
            .candidate
            .groups
            .iter()
            .filter_map(|group| group.arrangement_target())
            .filter(|&(section, _, part)| seen.insert((section, part)))
            .map(|(section, name, part)| json!({"section":section,"name":name,"part":part}))
            .collect()
    }

    pub fn view(&self) -> Value {
        json!({
            "selection":self.plan.model, "one_step":self.one_step,"from_team":self.from_team(),
            "id":self.id, "plan_version":self.plan.version, "title":self.plan.spec.title, "status":self.status,
            "checkpoints":self.checkpoints.iter().map(|item| json!({
                "id":item.id,"parent":item.parent,"milestone":item.milestone,"title":item.title,
                "base_revision":item.base_revision,"groups":item.candidate.groups.len(),"evidence":item.evidence,
                "label":self.checkpoint_label(item), "can_branch":self.can_branch_from(item),
                "arrangement_style":self.checkpoint_style(item),
                "task_id":item.task_id,"redo":item.redo,
                "redo_targets":self.redo_targets(item)
            })).collect::<Vec<_>>(),
            "retry_from":self.retry_from.and_then(|(_,prefix,_)| prefix), "resume_milestone":self.retry_from.map(|(_,prefix,_)|
                prefix.and_then(|id|self.checkpoint(id)).map_or(1,|step|step.milestone+1)),
            "active_checkpoint":self.active,"completed":self.completed(),"total":self.plan.spec.milestones.len(),
            "time_budget_ms":self.time_budget_ms,"elapsed_ms":self.elapsed_ms(),
            "cost_budget_usd":self.cost_budget_usd,"cost_usd":(!self.cost_unknown()).then(|| self.cost_usd()),
            "known_cost_usd":self.cost_usd(),"delivery":self.delivery,
            "unpriced_attempts":self.attempts.iter().filter(|a| a.cost_unknown || a.billing_pending).count(),
            "pending_attempts":self.attempts.iter().filter(|a| a.billing_pending).count(),
            "cost_unknown":self.cost_unknown(),"attempts":self.attempts.iter().map(|a| {
                let mut row=json!(a);
                row["known_cost_usd"]=json!(a.cost_usd);
                if a.cost_unknown || a.billing_pending {
                    row["cost_usd"]=Value::Null;
                    row["cost_unknown"]=Value::Bool(true);
                }
                row
            }).collect::<Vec<_>>(),
            "token_budget":self.token_budget,"tokens_used":self.tokens_used,
            "render_budget":self.render_budget,"renders_used":self.renders_used,
            "steering":self.steering,"guidance":self.guidance,"protected_clips":self.protected_clips,
            "excluded_groups":self.excluded_groups,"error":self.error,"review_open":self.review_open()
        })
    }
}
