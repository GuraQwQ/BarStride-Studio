use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::mpsc::TryRecvError,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::project::{Result, ensure, write_file};

use super::{
    agent_tools::{Sandbox, overview},
    agent_worker::{Event, ListeningLevel, Worker},
    agent_workflow::{
        ArrangementStyle, Control, Goal, GoalStatus, GoalSteering, Mode, ModelSelection, Plan,
        PlanSpec, PlanStatus, ToolCatalog, valid_text,
    },
    candidate::Candidate,
    candidate_review::{self, ModelReview, ReviewTarget, TuningReview},
    song::Song,
    workbench::{ClipContext, Workbench, bar_span_at},
};

#[path = "team.rs"]
pub(super) mod team;
#[path = "agent_control.rs"]
mod controls;
use controls::PendingQuestion;
#[path = "agent_threads.rs"]
mod threads;
pub(super) use threads::Conversations;
use threads::{SharedStore, ThreadState};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct RunOptions {
    pub mode: Mode,
    #[serde(flatten)]
    pub model: ModelSelection,
    #[serde(default)]
    pub(super) compact: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_catalog: Option<ToolCatalog>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub music_skills: Option<bool>,
    #[serde(default)]
    pub async_questions: bool,
    #[serde(default)]
    pub predict_input: bool,
    pub language: Option<String>,
    #[serde(skip)]
    pub(super) review: Option<ReviewTarget>,
    #[serde(skip)]
    pub(super) goal_action: Option<super::agent_workflow::MilestoneAction>,
    #[serde(skip)]
    pub(super) replace_review: Option<String>,
    #[serde(skip)]
    pub(super) review_groups: (Vec<u32>,usize),
    #[serde(skip)]
    pub(super) review_windows: Vec<candidate_review::ReviewWindow>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    User,
    Assistant,
    Activity,
    Result,
    Error,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    pub role: Role,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<TaskTarget>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub anchors: Vec<TaskTarget>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proposal_summary: Vec<ProposalSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_revision: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    options: Option<RunOptions>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct TaskTarget {
    pub clip: u32,
    pub track: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_id: Option<u32>,
    pub start: u32,
    pub length: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<u32>,
    #[serde(default, rename = "firstBar", skip_serializing_if = "Option::is_none")]
    pub first_bar: Option<u32>,
    #[serde(default, rename = "lastBar", skip_serializing_if = "Option::is_none")]
    pub last_bar: Option<u32>,
    #[serde(default, rename = "noteIds", skip_serializing_if = "Vec::is_empty")]
    pub note_ids: Vec<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bar_ticks: Option<u32>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ProposalSummary {
    title: String,
    rationale: String,
    start: u32,
    end: u32,
}

#[derive(Default)]
pub(super) struct ResolvedTarget {
    pub clip: Option<ClipContext>,
    pub range: Option<(u32,u32)>,
    pub section: Option<u32>,
    pub notes: Vec<u32>,
}

impl TaskTarget {
    fn unchanged_section(&self, song: &Song) -> bool {
        let Some(id) = self.section else { return true };
        let Ok(section) = song.section(id) else { return false };
        let bars = section.bar_range();
        let current = song.timing().bars(bars.0, bars.1);
        self.first_bar.zip(self.last_bar) == Some(bars)
            && current.start == self.start && current.end == self.start.saturating_add(self.length)
    }

    pub(super) fn resolve(&self, song:&Song, selected:Option<u32>, selected_section:Option<u32>) -> Result<ResolvedTarget> {
        let section = if let Some(id)=self.section {
            let id=if song.section(id).is_ok() {id} else {selected_section.ok_or("原段落已移除，请重新选择")?};
            song.section(id)?;
            if self.section == Some(id) {
                ensure(self.unchanged_section(song),
                    "原段落范围已变化，请重新选择后发起制作任务")?;
            }
            Some(id)
        } else {None};
        let range=match (self.first_bar,self.last_bar) {
            (Some(a),Some(b)) if a>0 && a<=b && b<=song.timing().last_bar()=>Some((a,b)),
            (None,None)=>None,
            _=>return Err("原小节范围已变化，请重新选择".into()),
        };
        let clip=if self.clip==0 {None} else {
            let id=if song.clip(self.clip).is_some() {self.clip} else {selected.ok_or("原片段已移除，请重新选择")?};
            let c=ClipContext::capture(song,id)?;
            if id==self.clip {
                ensure(self.track_id.map_or(self.track==c.track_number,|t|t==c.track),"原片段已移轨，请在新轨道重新选择")?;
            }
            Some(c)
        };
        ensure(clip.is_some() || range.is_some() || section.is_some(),"原编辑范围已丢失，请重新选择")?;
        ensure(self.note_ids.is_empty() || clip.as_ref().is_some_and(|c|c.clip==self.clip &&
            self.note_ids.iter().all(|id|c.notes.iter().any(|note|note.id==*id))),"原音符选区已变化，请重新选择")?;
        Ok(ResolvedTarget{clip,range,section,notes:self.note_ids.clone()})
    }

    pub fn label(&self) -> String {
        let bars = if let Some((first, last)) = self.first_bar.zip(self.last_bar) {
            super::workbench::bar_span_numbers(first, last)
        } else {
            bar_span_at(self.start..self.start.saturating_add(self.length), self.bar_ticks.unwrap_or(super::song::BAR))
        };
        if self.section.is_some() {
            format!("曲式段落 · {bars}")
        } else {
            format!("MIDI 轨 {} · 全曲{bars}", self.track)
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct ReviewDraft {
    revision: u32,
    version: String,
    selected: usize,
    variants: Vec<(String, Candidate)>,
    single: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Transcript {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    team: Option<team::Team>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    draft: Option<ReviewDraft>,
    #[serde(default)]
    perception_assist: super::agent_workflow::PerceptionAssist,
    entries: Vec<Entry>,
    in_progress: bool,
    last_clip: Option<u32>,
    #[serde(default)]
    summary: Vec<String>,
    #[serde(default)]
    pending_review: Option<usize>,
    #[serde(default)]
    usage: Vec<Value>,
    #[serde(default)]
    trace: Vec<TaskTrace>,
    #[serde(default)]
    model_review: Option<ModelReview>,
    #[serde(default,skip_serializing_if="Vec::is_empty")]
    scripts:Vec<Value>,
    #[serde(default)]
    context: Value,
    #[serde(default)]
    compactions: u32,
    #[serde(default)]
    plan: Option<Plan>,
    #[serde(default)]
    goal: Option<Goal>,
    #[serde(default)]
    past_goals: Vec<Goal>,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum StopReason {
    Completed,
    Cancelled,
    Error,
    Timeout,
    RenderBudget,
    TokenBudget,
    TimeBudget,
    CostBudget,
    NoProgress,
    RepeatedToolFailure,
    Steered,
    Interrupted,
}

#[derive(Clone, Serialize, Deserialize)]
struct TaskTrace {
    #[serde(default, skip_serializing_if = "Value::is_null")]
    perception: Value,
    task_id: usize,
    mode: Mode,
    goal_id: Option<u32>,
    start_revision: Option<u32>,
    end_revision: Option<u32>,
    elapsed_ms: u64,
    stop_reason: Option<StopReason>,
    tool_calls: Vec<ToolTrace>,
    candidate_groups: Vec<TraceGroup>,
}

#[derive(Clone, Serialize, Deserialize)]
struct ToolTrace {
    call_id: String,
    request_id: Option<String>,
    name: String,
    state: ToolState,
    revision: u32,
    elapsed_ms: u64,
    renders: u64,
    render_ms: u64,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ToolState {
    Ok,
    Error,
    Waiting,
    Interrupted,
}

impl ToolState {
    fn result(ok: bool) -> Self {
        if ok { Self::Ok } else { Self::Error }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct TraceGroup {
    id: u32,
    clip: u32,
    track: u32,
    start: u32,
    end: u32,
}

impl TaskTrace {
    fn push_tool(&mut self, tool: ToolTrace) {
        if self.tool_calls.len() == 48 {
            self.tool_calls.remove(0);
        }
        self.tool_calls.push(tool);
    }

    fn stop(&mut self, reason: StopReason) {
        self.stop_reason = Some(reason);
        for tool in &mut self.tool_calls {
            if matches!(tool.state, ToolState::Waiting) {
                tool.state = ToolState::Interrupted;
            }
        }
    }
}

pub struct Conversation {
    file: PathBuf,
    id: String,
    store: SharedStore,
    transcript: ThreadState,
    pub error: Option<String>,
    pub interrupted: bool,
    load_failed: bool,
    team_run: Option<team::Live>,
    running: Option<Run>,
    pending_task: Option<usize>,
    pending_plan: Option<u32>,
    idle: Option<Worker>,
    stopping: Vec<(Worker, usize, Instant)>,
    recovery: Option<(&'static str, usize)>,
    question: Option<PendingQuestion>,
    prediction: Option<String>,
}

pub(super) fn memory_view(mut overview: Value, enabled: bool) -> Value {
    if !enabled {
        overview["memory"] = json!([]);
    }
    overview
}

impl Conversation {
    #[cfg(barstride_local_verify)]
    pub fn open(project_path: &Path) -> Self {
        Conversations::open(project_path).into_active()
    }

    fn from_thread(file: PathBuf, store: SharedStore, id: String, mut transcript: ThreadState, load_failed: bool) -> Self {
        if let Some(team) = &mut transcript.team { team.interrupt(); }
        if transcript.trace.iter().any(|task| task.stop_reason.is_none()) {
            for task in transcript.trace.iter_mut().filter(|task| task.stop_reason.is_none()) {
                task.stop(StopReason::Interrupted);
            }
        }
        for index in 0..transcript.entries.len() {
            let entry = &transcript.entries[index];
            if entry.role != Role::Activity || entry.task.is_some() {
                continue;
            }
            let role = if ["已暂存", "已提交候选", "已放弃候选", "任务已停止"]
                .iter()
                .any(|s| entry.text.starts_with(s))
            {
                Some(Role::Result)
            } else if ["候选未暂存", "任务超过", "限流", "配额", "请求失败", "连接中断"]
                .iter()
                .any(|s| entry.text.contains(s))
            {
                Some(Role::Error)
            } else {
                None
            };
            if let Some(role) = role {
                transcript.entries[index].role = role;
            }
        }
        let state = &mut *transcript;
        for goal in state.goal.iter_mut().chain(&mut state.past_goals) {
            for a in goal.attempts.iter_mut().filter(|a| a.billing_pending) {
                a.billing_pending = false;
                a.cost_unknown = true;
            }
        }
        if let Some(goal) = transcript.goal.as_mut() {
            if goal.attempts.is_empty() && (goal.tokens_used > 0 || !goal.checkpoints.is_empty() || goal.status == GoalStatus::Running) {
                goal.prior_cost_unknown = true;
            }
            if let Some(attempt) = goal.attempts.last_mut().filter(|a| a.stop_reason.is_none()) {
                attempt.stop_reason = Some(StopReason::Interrupted);
                attempt.cost_unknown = true;
            }
        }
        let goal_interrupted = transcript
            .goal
            .as_ref()
            .is_some_and(|goal| goal.status == GoalStatus::Running);
        if goal_interrupted {
            let goal = transcript.goal.as_mut().expect("Goal 已存档");
            goal.status = GoalStatus::Paused;
            goal.error = Some("上一次制作中断，可从存档继续。".into());
            transcript.in_progress = false;
        }
        if transcript.in_progress
            && transcript.trace.last().is_some_and(|task| task.mode == Mode::Review)
        {
            transcript.in_progress = false;
        }
        let interrupted = transcript.in_progress && !goal_interrupted;
        let recovery = if interrupted {
            transcript
                .entries
                .iter()
                .rposition(|entry| entry.role == Role::User)
                .map(|index| ("interrupted", index))
        } else if transcript.draft.is_some() {
            None
        } else {
            transcript.pending_review.map(|index| ("expired", index))
        };
        if interrupted {
            transcript.entries.push(Entry {
                role: Role::Activity,
                text: "上一次任务中断，可重新发起。".to_owned(),
                target: None,
                anchors: Vec::new(),
                proposal_summary: Vec::new(),
                base_revision: None,
                task: None,
                options: None,
            });
        }
        Self {
            file,
            id,
            store,
            transcript,
            interrupted,
            load_failed,
            error: load_failed.then(|| "无法读取会话记录，请检查会话文件。".to_owned()),
            team_run: None,
            running: None,
            pending_task: None,
            pending_plan: None,
            idle: None,
            stopping: Vec::new(),
            recovery,
            question: None,
            prediction: None,
        }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.transcript.entries
    }

    pub(super) fn perception(&self) -> Value {
        let mut view = json!({"requested":self.transcript.perception_assist, "effective":null,
            "reason":"unbound", "can_listen":null, "audio_delivered":false, "sources":[]});
        if let Some(task) = self.transcript.trace.last().filter(|t| !t.perception.is_null()) {
            let sources: std::collections::BTreeSet<_> = task.tool_calls.iter()
                .filter(|call| matches!(call.state, ToolState::Ok) && (read_only_tool(&call.name) || matches!(call.name.as_str(), "review_pair" | "review_reveal" | "review_groups"))
                    && (call.name != "listen_excerpt" || task.perception["audio_delivered"] == true))
                .map(|call| &call.name).collect();
            let mut last = task.perception.clone();
            last["sources"] = json!(sources);
            last["task_id"] = json!(task.task_id);
            if self.active_task() == Some(task.task_id) {
                last["next_requested"] = view["requested"].take();
                return last;
            }
            view["last_task"] = last;
        }
        view
    }

    pub fn last_clip(&self) -> Option<u32> {
        self.transcript.last_clip
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some() || self.team_run.is_some()
    }

    pub(super) fn live_preview(&self) -> Option<&Sandbox> {
        self.running.as_ref().and_then(|run| run.sandbox.as_ref())
    }

    pub(super) fn edit_preview(&mut self, wb: &Workbench, token: &str, clip: u32, group: u32,
        operations: Vec<super::candidate::NoteOperation>) -> Result<()> {
        let run = self.running.as_mut().ok_or("制作已结束，请在最新候选上修改")?;
        ensure(run.options.mode == Mode::Edit && run.script.is_none(), "请等待当前工具完成")?;
        let sandbox = run.sandbox.as_mut().ok_or("未取得制作预览")?;
        ensure(sandbox.preview_id() == token && sandbox.revision() == wb.project.revision,
            "制作预览已更新，请重新选择音符")?;
        sandbox.edit_preview(wb, clip, group, operations)
    }

    pub fn active_task(&self) -> Option<usize> {
        self.running.as_ref().map(|run| run.task)
    }

    pub fn pending_task(&self) -> Option<usize> {
        self.pending_task
    }

    pub fn recovery_view(&self, song: &Song) -> Option<Value> {
        let (kind, index) = self.recovery?;
        let entry = self.transcript.entries.get(index)?;
        let clip = entry
            .target
            .as_ref()
            .and_then(|target| (target.clip != 0).then_some(target.clip));
        let valid = clip.is_none_or(|id| song.clip(id).is_some());
        let section = entry.target.as_ref().and_then(|target| target.section);
        Some(
            json!({"kind":kind, "text":entry.text, "clip":clip, "section":section,
            "anchorValid":valid && entry.target.as_ref().is_none_or(|t|t.unchanged_section(song)),
            "rangeChanged":section.is_some_and(|id|song.section(id).is_ok())
                && entry.target.as_ref().is_some_and(|t|!t.unchanged_section(song))}),
        )
    }

    pub fn resume(
        &mut self,
        song: &Song,
        selected: Option<u32>,
        selected_section: Option<u32>,
    ) -> Result<()> {
        let (_, index) = self.recovery.ok_or("没有可继续的任务")?;
        self.restart(song,index,selected,selected_section,None)
    }

    pub(super) fn regenerate(&mut self,workbench:&Workbench)->Result<()> {
        let index=self.pending_task.ok_or("没有可重新生成的原任务")?;
        self.restart(&workbench.project,index,None,None,workbench.review_id()?)
    }

    fn restart(&mut self,song:&Song,index:usize,selected:Option<u32>,selected_section:Option<u32>,replace_review:Option<String>)->Result<()> {
        let prior=self.transcript.entries.get(index).ok_or("无法读取原始制作指令")?;
        ensure(prior.role==Role::User,"请选择原始用户任务")?;
        let mut options=prior.options.clone().unwrap_or_default();
        let replace = replace_review.is_some();
        options.replace_review = replace_review;
        ensure(!replace || options.mode==Mode::Edit,"只能重新生成编辑任务")?;
        let target=prior.target.as_ref().map(|t|t.resolve(song,selected,selected_section)).transpose()?.unwrap_or_default();
        let companions=target.clip.as_ref().map_or_else(Vec::new,|c|c.companions(song));
        let prompt=prior.text.clone();
        self.start_project(song,target.clip,companions,target.range,target.section,target.notes,&prompt,replace,options)
    }

    #[cfg(barstride_local_verify)]
    pub fn start(
        &mut self,
        clip: impl Into<Option<ClipContext>>,
        companions: Vec<ClipContext>,
        prompt: &str,
        replace: bool,
    ) -> Result<()> {
        self.start_inner(
            None,
            clip.into(),
            companions,
            None,
            None,
            Vec::new(),
            prompt,
            replace,
            RunOptions::default(),
            None,
        )
    }

    pub fn start_project(
        &mut self,
        project: &Song,
        clip: Option<ClipContext>,
        companions: Vec<ClipContext>,
        anchor: Option<(u32, u32)>,
        section: Option<u32>,
        note_ids: Vec<u32>,
        prompt: &str,
        replace: bool,
        options: RunOptions,
    ) -> Result<()> {
        self.start_inner(
            Some(project),
            clip,
            companions,
            anchor,
            section,
            note_ids,
            prompt,
            replace,
            options,
            None,
        )
    }

    pub(super) fn review_candidate(
        &mut self,
        workbench: &Workbench,
        focus: Option<&str>,
        model: ModelSelection,
        listen: bool,
        level_mode: super::analysis::ReviewLevel,
    ) -> Result<()> {
        ensure(!self.goal_running(), "请先暂停当前 Goal")?;
        let (target, report) = candidate_review::inspect(workbench)?;
        let intent = if self.goal_review_open() {
            self.transcript.goal.as_ref().map_or(Value::Null, |goal| {
                json!({"plan":goal.plan.spec,"guidance":goal.guidance,"protected_clips":goal.protected_clips})
            })
        } else {
            self.pending_task
                .and_then(|index| self.transcript.entries.get(index))
                .filter(|entry| entry.role == Role::User)
                .map_or(Value::Null, |entry| json!({"prompt":entry.text,"selection":entry.target}))
        };
        let mut review_windows = if report["projectable"] == true { candidate_review::windows(workbench, listen) } else { vec![] };
        for window in &mut review_windows { window.level_mode = level_mode; }
        let (prompt,ids,total) = candidate_review::prompt(focus, intent, report)?;
        self.start_inner(
            Some(&workbench.project),
            None,
            Vec::new(),
            None,
            None,
            Vec::new(),
            &prompt,
            false,
            RunOptions { mode: Mode::Review, model, review: Some(target), review_groups:(ids,total), review_windows, ..RunOptions::default() },
            None,
        )
    }

    pub(super) fn record_script(&mut self,record:Value){
        self.transcript.scripts.retain(|item| item["change_set_id"] != record["change_set_id"]);
        if self.transcript.scripts.len()>=4 { self.transcript.scripts.remove(0); }
        self.transcript.scripts.push(record);
    }
    pub(super) fn scripts(&self) -> &[Value] { &self.transcript.scripts }

    pub(super) fn save_external_review(&mut self, review:ModelReview) -> Result<()> {
        let previous=self.transcript.model_review.replace(review);
        if let Err(error)=self.save() {
            self.transcript.model_review=previous;
            return Err(error);
        }
        Ok(())
    }

    pub(super) fn candidate_review_view(&self, workbench: &Workbench) -> Value {
        self.transcript.model_review.as_ref().map_or(Value::Null, |report| {
            let fresh = report.target.revision == workbench.project.revision
                && ReviewTarget::current(workbench).is_ok_and(|target| target == report.target);
            json!({"target":report.target,"task_id":report.task_id,"text":report.text,"fresh":fresh,"evidence":report.evidence})
        })
    }

    fn start_inner(
        &mut self,
        project: Option<&Song>,
        clip: Option<ClipContext>,
        companions: Vec<ClipContext>,
        anchor: Option<(u32, u32)>,
        section: Option<u32>,
        note_ids: Vec<u32>,
        prompt: &str,
        replace: bool,
        options: RunOptions,
        goal_candidate: Option<Candidate>,
    ) -> Result<()> {
        ensure(!self.is_running(), "当前任务仍在运行")?;
        ensure(!self.load_failed, "先恢复会话文件，再发起任务")?;
        let prompt = prompt.trim();
        ensure(!prompt.is_empty(), "请输入制作指令")?;
        self.poll_stopping();
        ensure(self.stopping.is_empty(), "上一任务正在结算，请稍后重试")?;
        let quota=self.store.borrow().quota;
        ensure(quota.tasks.is_none_or(|n|quota.tasks_used<n) && quota.tokens.is_none_or(|n|quota.tokens_used<n),
            "工程共享任务或 Token 配额已用完，请在用量与上下文中调整")?;
        let is_goal = goal_candidate.is_some();
        let isolated = is_goal || options.mode == Mode::Review;
        let memory_enabled = !self.store.borrow().memory_disabled;
        let memory = project.filter(|_| memory_enabled).map(|song| song.memory.as_slice()).unwrap_or_default();
        let memory_id = {
            use sha2::{Digest, Sha256};
            super::tool_contract::version_id("memory", &Sha256::digest(serde_json::to_vec(&(memory_enabled,memory))?))
        };
        // 旧工程索引和工具回执也含记忆，变动后只从可见对话重建上下文。
        let replay = !isolated && self.transcript.context["memory_id"].as_str() == Some(&memory_id);
        let history: Vec<_> = self
            .transcript
            .entries
            .iter()
            .filter(|e| {
                !replay
                    && !isolated
                    && matches!(e.role, Role::User | Role::Assistant)
                    && e.task.is_none_or(|task| {
                        !self.transcript.trace.iter().any(|trace| trace.task_id == task && trace.mode == Mode::Review)
                    })
            })
            .collect();
        let nearby: Vec<_> = companions
            .iter()
            .map(|item| {
                serde_json::json!({
                    "clip": item.clip, "track": item.track, "track_number": item.track_number,
                    "start": item.start, "length": item.length, "note_count": item.notes.len()
                })
            })
            .collect();
        let task = self.transcript.entries.len();
        let bar_ticks = project
            .map(Song::bar_ticks)
            .or_else(|| clip.as_ref().map(|clip| clip.bar_ticks))
            .unwrap_or(super::song::BAR);
        let selected_section = section
            .map(|id| project.ok_or("请先打开工程")?.section(id))
            .transpose()?;
        let anchor = selected_section
            .map(|section| section.bar_range())
            .or(anchor);
        let anchor_ticks = anchor.map(|(first, last)| {
            project.map_or_else(
                || (first - 1) * bar_ticks..last * bar_ticks,
                |song| song.timing().bars(first, last),
            )
        });
        let selection = anchor_ticks
            .as_ref()
            .map(|range| (range.start, range.end - range.start));
        let target = if clip.is_some() || selection.is_some() {
            let (start, length) = selection.unwrap_or_else(|| {
                clip.as_ref()
                    .map_or((0, 0), |clip| (clip.start, clip.length))
            });
            Some(TaskTarget {
                clip: clip.as_ref().map_or(0, |clip| clip.clip),
                track: clip.as_ref().map_or(0, |clip| clip.track_number),
                track_id: clip.as_ref().map(|c|c.track),
                start,
                length,
                section,
                first_bar: anchor.map(|pair| pair.0),
                last_bar: anchor.map(|pair| pair.1),
                note_ids: note_ids.clone(),
                bar_ticks: Some(bar_ticks),
            })
        } else {
            None
        };
        let mut session = DefaultHasher::new();
        self.file.hash(&mut session);
        if self.id != "default" {
            self.id.hash(&mut session);
        }
        let remaining_tokens = self
            .transcript
            .goal
            .as_ref()
            .filter(|_| is_goal)
            .and_then(|goal| {
                goal.token_budget
                    .map(|budget| budget.saturating_sub(goal.tokens_used))
            });
        let precision = super::transcription::precision(prompt);
        let request = json!({ "precision":precision, "max_rounds":super::tool_contract::TOOL_CALLS, "rpc":"start", "task_id": task, "prompt": prompt,
            "clip": clip.as_ref().map(|clip| json!({"clip": clip.clip,"track": clip.track,"length": clip.length,"bar_ticks":clip.bar_ticks,"bar_count":clip.bar_count(),"note_count": clip.notes.len(),"agent_locked": clip.agent_locked})),
            "history": history, "summary": if isolated { &[][..] } else { &self.transcript.summary[..] }, "companions": nearby, "anchor": anchor, "anchor_ticks": anchor_ticks.filter(|_| project.is_some_and(|song| !song.timing_points.is_empty())).map(|range| [range.start, range.end]), "note_ids": note_ids, "section": selected_section,
            "context": if replay { &self.transcript.context } else { &Value::Null },
            "session_id": if options.mode == Mode::Review { format!("barstride-{:016x}-review-{task}", session.finish()) } else { format!("barstride-{:016x}", session.finish()) },
            "mode": options.mode, "connection": options.model.connection, "model": options.model.model,
            "thinking": options.model.thinking, "compact": options.compact,
            "perception_assist": self.transcript.perception_assist, "review_window": options.review_windows.first(), "review_windows": options.review_windows, "review_pages":options.review_groups.1>16,
            "tool_catalog": options.tool_catalog, "music_skills": options.music_skills,
            "async_questions": options.async_questions, "predict_input": options.predict_input,
            "language": options.language,
            "goal_action":options.goal_action,
            "remaining_tokens": remaining_tokens,
            "remaining_cost_usd": self.transcript.goal.as_ref().filter(|_| is_goal)
                .and_then(|goal| goal.cost_budget_usd.map(|limit| limit - goal.cost_usd())),
            "project": project.filter(|_| options.mode != Mode::Review).map(|song| memory_view(overview(song), memory_enabled)), "bar_ticks": bar_ticks }).to_string();
        let worker = if self.idle.as_mut().is_some_and(Worker::alive) {
            self.idle.take().expect("工作进程可用")
        } else {
            Worker::spawn()?
        };
        let sandbox = project.filter(|_| options.mode != Mode::Review).map(|project| {
            let mut sandbox = Sandbox::new(project, clip.as_ref().map(|clip| clip.clip), anchor, note_ids.clone(), section);
            sandbox.auto_assist = self.transcript.perception_assist == super::agent_workflow::PerceptionAssist::Auto;
            if !isolated && !options.compact { sandbox.record_user_text(prompt); }
            sandbox
        });
        let audio_listening = worker.audio_listening;
        let started = Instant::now();
        let run = Run {
            memory_id,
            memory_enabled,
            worker,
            clip,
            task,
            replace,
            started,
            deadline: started + REQUEST_TIMEOUT,
            excerpts: Vec::new(),
            delivered: Vec::new(),
            listening: Vec::new(),
            tuning: None,
            review_calls: 0,
            review_evidence: (0..options.review_windows.len().max(1)).map(|_|candidate_review::ReviewEvidence::new(&options.review_groups)).collect(),
            sandbox,
            anchor,
            section,
            options: options.clone(),
            goal_candidate,
            goal_exclusions: Vec::new(),
            plan: None,
            audio_listening,
            reference_notes: note_ids,
            response: String::new(),
            script:None,
            mix:None,
            transcription: None,
            last_tool: None,
        };
        let old_clip = self.transcript.last_clip;
        let old_review = self.transcript.pending_review;
        if let Some(clip) = &run.clip {
            self.transcript.last_clip = Some(clip.clip);
        }
        self.transcript.in_progress = true;
        if self.recovery.is_some() && self.pending_task.is_none() {
            self.transcript.pending_review = None;
        }
        self.transcript.entries.push(Entry {
            role: if isolated || options.compact {
                Role::Activity
            } else {
                Role::User
            },
            text: if is_goal {
                "检查制作里程碑".into()
            } else if options.mode == Mode::Review {
                "独立复核候选".into()
            } else if options.compact {
                "压缩对话上下文".into()
            } else {
                prompt.to_owned()
            },
            target,
            anchors: Vec::new(),
            proposal_summary: Vec::new(),
            base_revision: project.map(|song| song.revision),
            task: None,
            options: Some(options),
        });
        let oldest_trace =
            (self.transcript.trace.len() == 32).then(|| self.transcript.trace.remove(0));
        let goal_id = self.transcript.goal.as_ref().filter(|_| is_goal).map(|goal| goal.id);
        if is_goal && let Some(goal) = self.transcript.goal.as_mut() {
            goal.start_attempt(task);
        }
        let requested = self.transcript.perception_assist;
        self.transcript.trace.push(TaskTrace {
            perception: json!({"requested":requested}),
            task_id: task,
            mode: run.options.mode,
            goal_id,
            start_revision: project.map(|song| song.revision),
            end_revision: project.map(|song| song.revision),
            elapsed_ms: 0,
            stop_reason: None,
            tool_calls: Vec::new(),
            candidate_groups: Vec::new(),
        });
        self.store.borrow_mut().quota.tasks_used=quota.tasks_used.saturating_add(1);
        if let Err(error) = self.save() {
            self.store.borrow_mut().quota.tasks_used=quota.tasks_used;
            self.transcript.entries.pop();
            self.transcript.trace.pop();
            if is_goal && let Some(goal) = self.transcript.goal.as_mut() {
                goal.attempts.pop();
            }
            if let Some(oldest) = oldest_trace {
                self.transcript.trace.insert(0, oldest);
            }
            self.transcript.last_clip = old_clip;
            self.transcript.pending_review = old_review;
            self.transcript.in_progress = self.interrupted;
            return Err(error);
        }
        self.interrupted = false;
        self.recovery = None;
        self.prediction = None;
        self.error = None;
        if run.worker.input.send(request).is_err() {
            self.finish_trace(&run, StopReason::Error, project.map(|song| song.revision));
            self.transcript.in_progress = false;
            self.save()?;
            return Err("Agent 与工作台连接中断，可以重试。".into());
        }
        self.running = Some(run);
        Ok(())
    }

    pub fn cancel(&mut self) {
        if let Some(live) = self.team_run.take() {
            self.stop_members(live);
            if let Some(team) = &mut self.transcript.team { team.interrupt(); }
            if let Err(e) = self.save() { self.error = Some(e.to_string()); }
            return;
        }
        if let Some(run) = self.running.take() {
            if run.goal_candidate.is_some()
                && let Some(goal) = self.transcript.goal.as_mut()
            {
                goal.status = GoalStatus::Paused;
            }
            self.record(Role::Result, "任务已停止。".into(), Some(run.task));
            self.finish_trace(&run, StopReason::Cancelled, None);
            self.stop_worker(run);
            if self.save().is_err() {
                self.error = Some("会话记录写入失败。".into());
            }
        }
    }

    fn stop_worker(&mut self, run: Run) {
        // 等待模型关闭时先持久化未结算状态。本地测量阻塞期间，Worker 正在等待工具回复。
        if run.mix.is_none() && run.transcription.is_none() && let Some(a)=self.transcript.goal.as_mut()
            .and_then(|g|g.attempts.last_mut()).filter(|a|a.task_id==run.task) {
            a.billing_pending=true;
        }
        let _ = run
            .worker
            .input
            .send(json!({"rpc":"cancel","task_id":run.task}).to_string());
        self.prediction = None;
        self.stopping.push((
            run.worker,
            run.task,
            Instant::now() + Duration::from_secs(2),
        ));
        self.question = None;
        self.transcript.in_progress = false;
    }

    fn trace_mut(&mut self, task: usize) -> Option<&mut TaskTrace> {
        self.transcript
            .trace
            .iter_mut()
            .rev()
            .find(|item| item.task_id == task)
    }

    fn finish_trace(&mut self, run: &Run, reason: StopReason, revision: Option<u32>) {
        if run.options.mode == Mode::Goal && let Some(goal) = self.transcript.goal.as_mut()
            && let Some(a) = goal.attempts.last_mut().filter(|a| a.task_id == run.task)
        {
            a.elapsed_ms = milliseconds(run.started.elapsed());
            a.stop_reason = Some(reason);
            a.cost_unknown |= a.requests == 0;
        }
        if let Some(trace) = self.trace_mut(run.task) {
            trace.elapsed_ms = milliseconds(run.started.elapsed());
            trace.end_revision = revision.or(trace.end_revision);
            trace.stop(reason);
        }
    }

    fn trace_candidate(&mut self, task: usize, candidate: &Candidate) {
        if let Some(trace) = self.trace_mut(task) {
            trace.candidate_groups = candidate
                .groups
                .iter()
                .map(|group| {
                    let range = group.range();
                    TraceGroup {
                        id: group.id,
                        clip: group.clip,
                        track: group.track,
                        start: range.start,
                        end: range.end,
                    }
                })
                .collect();
        }
    }

    fn poll_stopping(&mut self) {
        for (worker, task, timeout) in std::mem::take(&mut self.stopping) {
            self.settle_worker(worker, task, timeout);
        }
    }

    fn settle_worker(&mut self, worker:Worker, task:usize, timeout:Instant) {
        let mut done = false;
        let mut usage_updated = false;
        while let Ok(message) = worker.events.try_recv() {
            if message.task_id != task {
                continue;
            }
            match message.event {
                Event::Usage { data } => {
                    usage_updated |= self.record_usage(task, data);
                }
                Event::Cancelled | Event::Done | Event::Error { .. } => {
                    done = true;
                    break;
                }
                _ => (),
            }
        }
        if done {
            if self.idle.is_none() && !self.transcript.team.as_ref().is_some_and(|t|t.owns(task)) {
                self.idle = Some(worker);
            }
        } else if Instant::now() < timeout {
            self.stopping.push((worker, task, timeout));
        }
        let transcript = &mut *self.transcript;
        if (done || Instant::now()>=timeout)
            && let Some(a) = transcript.goal.as_mut().into_iter().chain(transcript.past_goals.iter_mut())
                .flat_map(|g| &mut g.attempts).find(|a| a.task_id == task && a.billing_pending) {
            a.cost_unknown |= !done;
            a.billing_pending = false;
            usage_updated = true;
        }
        if usage_updated && self.save().is_err() {
            self.error = Some("会话记录写入失败。".into());
        }
    }

    pub fn poll(&mut self, workbench: &mut Workbench) {
        self.poll_stopping();
        if self.team_run.is_some() { self.poll_team(workbench); return; }
        if self.goal_running()
            && self
                .transcript
                .goal
                .as_ref()
                .is_some_and(|goal| goal.steering.is_some())
        {
            let stopped = match self.apply_goal_steering(workbench) {
                Ok(()) => StopReason::Steered,
                Err(error) => {
                    self.error = Some(error.to_string());
                    if let Some(goal) = self.transcript.goal.as_mut() {
                        goal.status = GoalStatus::Paused;
                        goal.error = self.error.clone();
                    }
                    StopReason::Error
                }
            };
            if let Some(run) = self.running.take() {
                self.finish_trace(&run, stopped, Some(workbench.project.revision));
                self.stop_worker(run);
            }
            if self.save().is_err() {
                self.error = Some("会话记录写入失败。".into());
            }
            return;
        }
        let Some(mut run) = self.running.take() else {
            self.advance_goal(workbench);
            return;
        };
        let goal_run = run.options.mode == Mode::Goal;
        if run.sandbox.is_none() && run.options.review.is_none() {
            run.sandbox = Some(Sandbox::new(
                &workbench.project,
                run.clip.as_ref().map(|clip| clip.clip),
                run.anchor,
                Vec::new(),
                None,
            ));
        }
        let mut stopped = None;
        let mut reusable = false;
        let mut cancel_worker = false;
        let mut changed = false;
        for _ in 0..128 {
            if goal_run && run.sandbox.as_ref().is_some_and(|s| s.revision() != workbench.project.revision) {
                self.error = Some("核对期间工程已改变，已暂停。继续时将重新校验当前步骤。".into());
                stopped = Some(StopReason::Error);
                cancel_worker = true;
                break;
            }
            if goal_run && let Some(goal) = self.transcript.goal.as_mut() {
                if let Some(a) = goal.attempts.last_mut() {
                    let elapsed = milliseconds(run.started.elapsed());
                    changed |= elapsed / 1000 != a.elapsed_ms / 1000;
                    a.elapsed_ms = elapsed;
                }
                if goal.time_reached() {
                    goal.status = GoalStatus::BudgetLimited;
                    goal.error = Some(goal.budget_message().into());
                    stopped = Some(StopReason::TimeBudget);
                    cancel_worker = true;
                    break;
                }
            }
            let mut completed=None;
            let mut mix_ms = None;
            let mut mix_renders = 0;
            let event = if let Some((event, started, preview, mut job)) = run.mix.take() {
                let pending = if run.sandbox.as_ref().is_some_and(|s| s.preview_id() == preview) {
                    job.poll(workbench)
                } else {
                    Some(Err(super::tool_contract::fault("STALE_CONTEXT", "snapshot", "测量期间预览已手动修改，请重新测量")))
                };
                let Some(result) = pending else {
                    run.mix = Some((event, started, preview, job));
                    break;
                };
                mix_renders = job.render_stats.0;
                mix_ms = Some(job.render_stats.1);
                let result = result.and_then(|data| run.sandbox.as_mut().expect("已有测量工作副本")
                    .finish_mix(workbench, &job, data));
                if job.plan.tracks.is_empty() && let (Some(review), Some(sandbox), Ok(data)) = (&mut run.tuning, &run.sandbox, &result) {
                    review.observe(sandbox.pending().0.len(), data, job.measured_stamp.as_deref(), None);
                }
                if run.goal_candidate.is_some() && let Ok(data) = &result
                    && data.get("track").is_some_and(Value::is_null)
                    && let (Some(start), Some(end), Some(peak)) = (data["start"].as_u64(), data["end"].as_u64(), data["audio"]["true_peak_dbtp"].as_f64())
                    && let Some(attempt) = self.transcript.goal.as_mut().and_then(|g|g.attempts.last_mut())
                    && attempt.task_id == run.task && attempt.peak_window.is_none_or(|(_,_,p)|peak>p)
                {
                    attempt.peak_window = Some((start as u32, end as u32, peak));
                }
                completed = Some((started, result));
                event
            } else if let Some((event, started, job)) = run.transcription.take() {
                let sandbox = run.sandbox.as_ref().expect("已有转录工作副本");
                let Some(result) = sandbox.poll_transcription(workbench, &job) else {
                    run.transcription = Some((event, started, job));
                    break;
                };
                completed = Some((started, result));
                event
            } else if let Some((event,started,mut job))=run.script.take(){
                match job.tick(workbench) {
                    Ok(false)=>{run.script=Some((event,started,job));break;}
                    result=>{
                        let data=result.and_then(|_|run.sandbox.as_mut().expect("已有脚本工作副本").finish_script(workbench,job));
                        completed=Some((started,data));
                    }
                }
                event
            }else{match run.worker.events.try_recv() {
                Ok(message) if message.task_id == run.task => message.event,
                Ok(_) => continue,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if let Some(a)=self.transcript.goal.as_mut().and_then(|g|g.attempts.last_mut())
                        .filter(|a|a.task_id==run.task) {
                        a.cost_unknown=true;
                    }
                    Event::Error {text: run.worker.failure_hint(&self.file)}
                },
            }};
            changed |= !matches!(event, Event::Listening { .. });
            match event {
                Event::Listening { levels } => run.listening = levels,
                Event::Text { text } => {
                    if run.goal_candidate.is_some() || run.options.review.is_some() {
                        run.response.push_str(&text);
                    }
                    if let Some(last) =
                        self.transcript.entries.last_mut().filter(|last| {
                            last.role == Role::Assistant && last.task == Some(run.task)
                        })
                    {
                        last.text.push_str(&text);
                    } else {
                        self.record(Role::Assistant, text, Some(run.task));
                    }
                }
                Event::Activity { text } => self.record(Role::Activity, text, Some(run.task)),
                Event::Capabilities { connection, thinking, audio_listening, audio_delivered, delivered_calls, precision, profile, transport_supported, model, provider, protocol, effective, reason } => {
                    // 计划和后续里程碑绑定实际选择，避免默认连接被改动后静默切换。
                    if connection.is_some() && model.is_some() {
                        let selected = ModelSelection {connection, model:model.clone(), thinking};
                        run.options.model = selected.clone();
                        if run.goal_candidate.is_some() && let Some(goal)=self.transcript.goal.as_mut()
                            && let Some(attempt)=goal.attempts.iter_mut().find(|a|a.task_id==run.task) {
                            attempt.selection=Some(selected.clone());
                            goal.plan.model=selected;
                        }
                    }
                    run.audio_listening = audio_listening;
                    run.delivered = delivered_calls.clone();
                    if let Some(sandbox)=run.sandbox.as_mut() {
                        use super::agent_workflow::PerceptionAssist::*;
                        sandbox.assist = match effective {
                            Some(Off) => "off", Some(Light) => "light", Some(Standard) => "standard", Some(Enhanced) => "enhanced", _ => "auto",
                        };
                    }
                    for evidence in &mut run.review_evidence { evidence.delivered(&delivered_calls); }
                    if let Some(trace) = self.trace_mut(run.task) {
                        let delivered: Vec<_> = run.excerpts.iter()
                            .filter(|(id, _, _)| delivered_calls.contains(id))
                            .map(|(id, excerpt, _)| json!({"call_id":id, "excerpt":excerpt})).collect();
                        trace.perception = json!({
                            "delivered":delivered, "precision":precision, "profile":profile, "transport_supported":transport_supported,
                            "delivered_calls":delivered_calls,
                            "requested": trace.perception["requested"], "effective": effective, "reason": reason,
                            "can_listen": audio_listening, "audio_delivered": audio_delivered,
                            "provider": provider, "model": model, "protocol": protocol
                        });
                    }
                }
                Event::Usage { data } => {
                    // 每个请求只续期一次。Goal 和等待用户回答沿用各自的时限。
                    let completed = self.record_usage(run.task, data);
                    let now = Instant::now();
                    if completed && !goal_run && self.question.is_none() && now < run.deadline {
                        run.deadline = now + REQUEST_TIMEOUT;
                    }
                }
                Event::LocalTool {
                    call_id,
                    name,
                    request_id,
                    ok,
                    elapsed_ms,
                } => {
                    if let Some(trace) = self.trace_mut(run.task) {
                        trace.push_tool(ToolTrace {
                            call_id,
                            request_id,
                            name,
                            state: ToolState::result(ok),
                            revision: workbench.project.revision,
                            elapsed_ms,
                            renders: 0,
                            render_ms: 0,
                        });
                    }
                }
                Event::Context { mut state, compactions, prediction } => {
                    if run.goal_candidate.is_none() && run.options.review.is_none() {
                        if state.is_object() { state["memory_id"] = json!(run.memory_id); }
                        self.transcript.context = state;
                        self.transcript.compactions = compactions;
                        self.prediction = prediction.filter(|s| run.options.predict_input && valid_text(s, 300));
                    }
                }
                Event::Connection { .. } | Event::AuthPrompt { .. } => {}
                Event::ToolCall {
                    call_id,
                    name,
                    args,
                    request_id,
                } => {
                    // 工具前的过渡语不能充当里程碑验收结论。
                    if goal_run && completed.is_none() { run.response.clear(); }
                    let started = completed.as_ref().map_or_else(Instant::now,|c|c.0);
                    let revision = workbench.project.revision;
                    if name == "ask_user" && run.options.review.is_none() {
                        let state = match PendingQuestion::new(&self.id, run.task, call_id.clone(), args) {
                            Ok(mut question) if self.question.is_none() => {
                                question.asynchronous = run.options.async_questions;
                                if question.asynchronous && run.tool_reply(&call_id, json!({"ok":true,"data":{"pending":true}})).is_err() {
                                    self.error = Some("Agent 与工作台连接中断，可以重试。".into());
                                    stopped = Some(StopReason::Error);
                                    break;
                                }
                                run.deadline = Instant::now() + Duration::from_secs(20 * 60);
                                self.question = Some(question);
                                ToolState::Waiting
                            }
                            _ => {
                                let _ = run.tool_reply(&call_id, json!({"ok":false,"text":"无法登记问题，请一次提出一个有效的问题。"}));
                                ToolState::Error
                            }
                        };
                        if let Some(trace) = self.trace_mut(run.task) {
                            trace.push_tool(ToolTrace {
                                call_id,
                                request_id,
                                name,
                                state,
                                revision,
                                elapsed_ms: milliseconds(started.elapsed()),
                                renders: 0,
                                render_ms: 0,
                            });
                        }
                        continue;
                    }
                    let calibration = name == "propose_mix_calibration" && run.options.mode == Mode::Edit;
                    let budget_exhausted = completed.is_none() && goal_run
                        && (matches!(
                            name.as_str(),
                            "analyze_mix" | "analyze_rendered_audio" | "listen_excerpt" | "match_timbre" | "compare_transcription" | "propose_studio_pass"
                        ) || name == "analyze_excerpt"
                            && args["measure_audio"].as_bool() == Some(true))
                        && self
                            .transcript
                            .goal
                            .as_ref()
                            .is_some_and(Goal::render_budget_reached);
                    let render_stats = workbench.excerpt_render_stats();
                    let failure_args = goal_run.then(|| args.clone());
                    // 音色检索和逐轨复核会在同一工具内多次渲染，按每次实际渲染计费。
                    if goal_run && matches!(name.as_str(),"compare_transcription"|"match_timbre"|"propose_studio_pass")
                        && let Some(goal)=&self.transcript.goal {
                        workbench.render_ceiling.set(goal.render_budget.map(|n|render_stats.0.saturating_add(n.saturating_sub(goal.renders_used))));
                    }
                    let result = if let Some((_,result))=completed {
                        result
                    } else if let Some(target) = &run.options.review {
                        run.review_calls = run.review_calls.saturating_add(1);
                        let index=args["window_index"].as_u64().unwrap_or_default() as usize;
                        match run.review_evidence.get_mut(index) {
                            _ if run.review_calls > super::tool_contract::TOOL_CALLS => Err("本轮已达到 24 次工具调用".into()),
                            Some(evidence)=>evidence.call(workbench, target, run.options.review_windows.get(index).copied(),
                                run.audio_listening, &call_id, &name, args),
                            None=>Err("超出已授权审查窗口".into()),
                        }
                    } else if let Some(sandbox) = &mut run.sandbox && let Err(error) = sandbox.count_call() {
                        Err(error)
                    } else if self.question.is_some() && name != "inspect_music_script" && !read_only_tool(&name) {
                        Err("用户尚未回复，只可继续与问题无关的只读工作".into())
                    } else if budget_exhausted {
                        Err("已达到 Goal 渲染预算，请提高预算后继续。".into())
                    } else if goal_run && name == "compare_transcription" {
                        let draft = run.sandbox.as_ref().expect("已载入工作副本").pending().1;
                        serde_json::from_value(args).map_err(Into::into)
                            .and_then(|q| super::transcription::compare_staged(workbench, q, draft))
                    } else if name == "analyze_transcription" && args["backend"] == "piano_long" {
                        let sandbox = run.sandbox.as_mut().expect("已载入工作副本");
                        match sandbox.start_transcription(workbench, args.clone()) {
                            Ok(job) => {
                                run.transcription = Some((Event::ToolCall { call_id, name, args, request_id }, started, job));
                                break;
                            }
                            Err(error) => Err(error),
                        }
                    } else if name == "analyze_mix" || calibration {
                        let sandbox = run.sandbox.as_mut().expect("已载入工作副本");
                        // 后台任务可能在回执前中断，先持久化一次预占。启动失败不计费。
                        if goal_run && let Err(e) = self.change_goal(|goal| {
                            goal.renders_used = goal.renders_used.saturating_add(1);
                            if let Some(a) = goal.attempts.last_mut() { a.renders = a.renders.saturating_add(1); }
                            Ok(())
                        }) {
                            self.error = Some(format!("无法保存 Goal 渲染预算，已暂停。{e}"));
                            stopped = Some(StopReason::Error);
                            cancel_worker = true;
                            break;
                        }
                        match sandbox.start_mix(workbench, &name, args.clone()) {
                            Ok(job) => {
                                run.mix = Some((Event::ToolCall { call_id, name, args, request_id }, started, sandbox.preview_id(), job));
                                break;
                            }
                            Err(e) => {
                                if goal_run && let Some(goal) = self.transcript.goal.as_mut() {
                                    goal.renders_used = goal.renders_used.saturating_sub(1);
                                    if let Some(a) = goal.attempts.last_mut() { a.renders = a.renders.saturating_sub(1); }
                                }
                                Err(e)
                            }
                        }
                    } else if name=="inspect_music_script" && matches!(run.options.mode,Mode::Ask|Mode::Edit) {
                        let sandbox=run.sandbox.as_mut().expect("已有脚本工作副本");
                        match sandbox.start_script(workbench,args,run.options.mode==Mode::Edit,run.deadline) {
                            Ok(job)=>{
                                run.script=Some((Event::ToolCall{call_id,name,args:Value::Null,request_id},started,job));
                                break;
                            }
                            Err(e)=>Err(e),
                        }
                    } else if matches!(name.as_str(),"propose_project_memory"|"propose_listening_memory") && (!run.memory_enabled || self.store.borrow().memory_disabled) {
                        Err("本工程已关闭记忆，请勿提出记忆建议。".into())
                    } else if name == "submit_plan" && run.options.mode == Mode::Plan {
                        self.draft_plan(&mut run, workbench, args)
                    } else if run.options.mode != Mode::Edit && !read_only_tool(&name) {
                        Err("当前模式只允许读取工程和分析音乐".into())
                    } else if name=="propose_listening_memory" {
                        let heard=run.excerpts.iter().find(|(id,data,_)|run.delivered.contains(id)
                            && data["mix"]==true && data["evidence_id"]==args["evidence_id"]);
                        match heard {
                            Some((_,segment,_))=>run.sandbox.as_mut().expect("已有工作副本")
                                .remember_listening(workbench,segment,args),
                            None=>Err("只能引用本轮已交付给模型的正式混音听辨证据".into()),
                        }
                    } else if matches!(name.as_str(), "propose_tuning_revision" | "report_tuning_review") {
                        let delivered = if run.audio_listening { run.delivered.as_slice() } else { &[] };
                        match (&mut run.tuning, &mut run.sandbox) {
                            (Some(review), Some(sandbox)) => workbench.check_review(run.options.replace_review.as_deref())
                                .and_then(|()| review.call(workbench, sandbox, delivered, &name, args)),
                            _ => Err("请先在本轮制作中暂存调音并复核候选".into()),
                        }
                    } else if name == "listen_excerpt" {
                        run.listen_excerpt(workbench, &call_id, args)
                    } else {
                        run.sandbox
                            .as_mut()
                            .expect("已载入工作副本")
                            .dispatch(workbench, &name, args)
                            .map(|value| if name == "inspect_song_overview" {
                                memory_view(value, run.memory_enabled)
                            } else { value })
                    };
                    if run.options.mode == Mode::Edit && run.goal_candidate.is_none() && run.options.goal_action.is_none()
                        && matches!(name.as_str(), "propose_audio_plan" | "propose_audio_stretch")
                        && !run.tuning.as_ref().is_some_and(TuningReview::revised)
                        && let (Some(sandbox), Ok(data)) = (&run.sandbox, &result) {
                        run.tuning = TuningReview::new(sandbox, &data["tuning_check"]);
                    }
                    let elapsed_ms = milliseconds(started.elapsed());
                    workbench.render_ceiling.set(None);
                    let (render_count, render_total) = workbench.excerpt_render_stats();
                    let renders = render_count.saturating_sub(render_stats.0) + mix_renders;
                    let render_ms = mix_ms.unwrap_or_else(|| milliseconds(render_total.saturating_sub(render_stats.1)));
                    if goal_run && let Some(goal) = self.transcript.goal.as_mut() {
                        // Goal 的单窗分析即使进程中断也占用一次预算，工具记录仅统计收到的实际渲染。
                        let renders = renders.saturating_sub(u64::from(mix_ms.is_some()));
                        goal.renders_used = goal.renders_used.saturating_add(renders);
                        if let Some(a) = goal.attempts.last_mut() {
                            a.renders = a.renders.saturating_add(renders);
                        }
                    }
                    // 冷缓存的整曲分析分批续算，参数相同但每轮有新完成的分块。
                    let progressed = name == "analyze_transcription" && result.as_ref().is_ok_and(|value|
                        value["computed"].as_u64().is_some_and(|n| n > 0));
                    let repeated = if progressed {
                        run.last_tool = None;
                        false
                    } else {
                        failure_args.is_some_and(|args| run.repeated_call(&name, args, result.is_ok()))
                    };
                    let no_progress = repeated && result.is_ok();
                    let label = tool_label(&name);
                    if let Some(trace) = self.trace_mut(run.task) {
                        trace.push_tool(ToolTrace {
                            call_id: call_id.clone(),
                            request_id,
                            name,
                            state: ToolState::result(result.is_ok()),
                            revision,
                            elapsed_ms,
                            renders,
                            render_ms,
                        });
                    }
                    let reply = match result {
                        Ok(value) => {
                            self.record(Role::Activity, label.into(), Some(run.task));
                            json!({"ok":true,"data":value})
                        }
                        Err(error) => {
                            self.record(
                                Role::Activity,
                                format!("{label} · {error}"),
                                Some(run.task),
                            );
                            json!({"ok":false,"text":error.to_string(),
                                "error_info":super::tool_contract::error_info(error.as_ref())})
                        }
                    };
                    // 停止时直接取消，先发工具结果会让 Worker 抢先发起下一次请求。
                    if !budget_exhausted && !repeated && run.tool_reply(&call_id, reply).is_err() {
                        self.error = Some("Agent 与工作台连接中断，可以重试。".into());
                        stopped = Some(StopReason::Error);
                    }
                    if budget_exhausted || repeated {
                        let (reason, status, message) = if budget_exhausted {
                            (
                                StopReason::RenderBudget,
                                GoalStatus::BudgetLimited,
                                "已达到 Goal 渲染预算，请提高预算后继续。",
                            )
                        } else if no_progress {
                            (StopReason::NoProgress, GoalStatus::Paused, "连续三次重复同一查询，没有新进展，已保留最近有效存档。")
                        } else {
                            (
                                StopReason::RepeatedToolFailure,
                                GoalStatus::Paused,
                                "同一工具和参数连续失败三次，已保留最近有效存档。",
                            )
                        };
                        if let Some(goal) = self.transcript.goal.as_mut() {
                            goal.status = status;
                            goal.error = Some(message.into());
                        }
                        self.record(Role::Result, message.into(), Some(run.task));
                        stopped = Some(reason);
                        cancel_worker = true;
                    }
                }
                Event::Done => {
                    stopped = Some(StopReason::Completed);
                    if let Some(target) = run.options.review.take() {
                        let text = std::mem::take(&mut run.response);
                        let fresh = ReviewTarget::current(workbench).is_ok_and(|current| current == target);
                        if text.trim().is_empty() {
                            self.error = Some("模型未返回候选复核意见，可以重试。".into());
                            stopped = Some(StopReason::Error);
                        } else {
                            self.transcript.model_review = Some(ModelReview { target, task_id: Some(run.task), text,
                                evidence: {
                                    let mut view = run.review_evidence[0].view(run.options.review_windows.first().copied());
                                    view["windows"] = json!(run.review_evidence.iter().zip(&run.options.review_windows)
                                        .map(|(e,w)|e.view(Some(*w))).collect::<Vec<_>>());
                                    view
                                } });
                            let message = if fresh { "候选复核完成" } else { "候选已变化，复核意见记录在原候选版本" };
                            self.record(Role::Result, message.into(), Some(run.task));
                        }
                        reusable = true;
                        break;
                    }
                    if let Some(candidate) = run.goal_candidate.take() {
                        let goal = self.transcript.goal.as_mut().expect("Goal 已存档");
                        if let Some(a) = goal.attempts.last_mut() {
                            a.cost_unknown |= a.requests == 0;
                        }
                        if run.response.trim().is_empty() {
                            let (status, reason, message) = if goal.budget_reached() {
                                (GoalStatus::BudgetLimited, goal.budget_stop(), goal.budget_message())
                            } else {
                                (GoalStatus::Paused, StopReason::NoProgress, "里程碑未返回核对意见，已保留最近有效存档。")
                            };
                            goal.status = status;
                            goal.error = Some(message.into());
                            stopped = Some(reason);
                            reusable = true;
                            break;
                        }
                        if self.finish_goal_step(
                            workbench,
                            candidate,
                            &run.response,
                            std::mem::take(&mut run.goal_exclusions),
                        ) {
                            let goal = self.transcript.goal.as_ref().expect("Goal 已存档");
                            if goal.status == GoalStatus::BudgetLimited {
                                stopped = Some(goal.budget_stop());
                            }
                            let candidate = goal.candidate();
                            self.trace_candidate(run.task, &candidate);
                        } else {
                            stopped = Some(StopReason::Error);
                        }
                        reusable = true;
                        break;
                    }
                    if let Some(plan) = run.plan.take() {
                        self.record(Role::Result, "制作计划待审阅。".into(), Some(run.task));
                        self.transcript.plan = Some(plan);
                    } else if run.options.mode == Mode::Plan {
                        let text = "这轮没有提交可审阅的制作计划，可以补充要求后重试。".to_owned();
                        self.error = Some(text.clone());
                        self.record(Role::Error, text, Some(run.task));
                        stopped = Some(StopReason::Error);
                    }
                    let mut sandbox=run.sandbox.take().expect("已载入工作副本");
                    let scripts=std::mem::take(&mut sandbox.script_records);
                    let mut variants=sandbox.finish();
                    let delivered = if run.audio_listening { run.delivered.as_slice() } else { &[] };
                    let tuning = run.tuning.take().and_then(|review| review.finish(workbench, &mut variants, delivered));
                    if !variants.is_empty() {
                        let groups = &variants[0].1.groups;
                        let summary = if let [group] = groups.as_slice()
                            && !group.edits.is_empty()
                            && group.edits.iter().all(|edit| edit.before.is_none())
                        {
                            format!("新增 {} 个音符", group.edits.len())
                        } else {
                            format!("{} 组改动", groups.len())
                        };
                        let installed = workbench.check_review(run.options.replace_review.as_deref())
                            .and_then(|()| workbench.install_variants(variants, run.replace));
                        match installed {
                            Ok(()) => {
                                if let Some(decision) = tuning {
                                    if decision.keep_first {
                                        // 只安装选中稿，再恢复首稿只读槽位，避免短暂激活退化稿。
                                        workbench.variants.swap(0, 1);
                                        workbench.variant = 1;
                                    }
                                    if let Some(trace) = self.trace_mut(run.task) {
                                        trace.perception["tuning_review"] = decision.evidence;
                                    }
                                    self.record(Role::Result, decision.summary, Some(run.task));
                                }
                                for script in scripts {self.record_script(script);}
                                workbench.candidate_thread = Some(self.id.clone());
                                self.pending_plan = None;
                                if let Some(previous) = self
                                    .pending_task
                                    .replace(run.task)
                                    .filter(|previous| *previous != run.task)
                                {
                                    self.record(Role::Result, "候选已替换".into(), Some(previous));
                                }
                                self.transcript.pending_review = Some(run.task);
                                if let Err(e) = self.capture_draft(workbench) {
                                    self.error = Some(e.to_string());
                                }
                                let range =
                                    workbench.candidate.as_ref().expect("刚生成候选").range();
                                self.record(
                                    Role::Result,
                                    format!(
                                        "已暂存 · {summary} · 全曲{}",
                                        workbench.project.bar_span(range)
                                    ),
                                    Some(run.task),
                                );
                                let candidate = workbench.candidate.as_ref().expect("刚生成候选");
                                self.trace_candidate(run.task, candidate);
                                let timing = workbench.project.timing();
                                self.transcript
                                    .entries
                                    .last_mut()
                                    .expect("已记录候选")
                                    .anchors = candidate
                                    .groups
                                    .iter()
                                    .map(|group| {
                                        let range = group.range();
                                        TaskTarget {
                                            section: group.section_id(),
                                            clip: group.clip,
                                            track_id: (group.track!=0).then_some(group.track),
                                            track: workbench
                                                .project
                                                .tracks
                                                .iter()
                                                .position(|track| track.id == group.track)
                                                .map_or(0, |index| index + 1),
                                            start: range.start,
                                            length: range.end - range.start,
                                            first_bar: Some(timing.bar_at(range.start)),
                                            last_bar: Some(timing.bar_at(
                                                range.end.saturating_sub(1).max(range.start),
                                            )),
                                            bar_ticks: Some(timing.bar_ticks()),
                                            note_ids: Vec::new(),
                                        }
                                    })
                                    .collect();
                                self.transcript
                                    .entries
                                    .last_mut()
                                    .expect("已记录候选")
                                    .proposal_summary = candidate
                                    .groups
                                    .iter()
                                    .map(|group| {
                                        let range = group.range();
                                        ProposalSummary {
                                            title: group.title.clone(),
                                            rationale: group.rationale.clone(),
                                            start: range.start,
                                            end: range.end,
                                        }
                                    })
                                    .collect();
                            }
                            Err(error) => {
                                self.record(
                                    Role::Error,
                                    format!("候选未暂存 · {error}"),
                                    Some(run.task),
                                );
                                stopped = Some(StopReason::Error);
                            }
                        }
                    }
                    reusable = true;
                }
                Event::Cancelled => {
                    reusable = true;
                    stopped = Some(StopReason::Cancelled);
                }
                Event::Error { text } => {
                    self.error = Some(text.clone());
                    self.record(Role::Error, text, Some(run.task));
                    stopped = Some(StopReason::Error);
                }
            }
            if stopped.is_some() {
                break;
            }
        }
        if stopped.is_none() && Instant::now() >= run.deadline {
            let error = if self.question.is_some() {
                "等待回答超时，可以重新运行。"
            } else if goal_run {
                "任务超过 120 秒，可以重新运行。"
            } else {
                "本轮请求超过 120 秒，可以重新运行。"
            }.to_owned();
            self.error = Some(error.clone());
            self.record(Role::Error, error, Some(run.task));
            stopped = Some(StopReason::Timeout);
            cancel_worker = true;
        }
        if let Some(reason) = stopped {
            self.finish_trace(&run, reason, Some(workbench.project.revision));
            if cancel_worker {
                self.stop_worker(run);
            } else if reusable {
                self.idle = Some(run.worker);
            }
            self.transcript.in_progress = false;
            self.question = None;
            if let Some(goal) = self
                .transcript
                .goal
                .as_mut()
                .filter(|goal| goal.status == GoalStatus::Running)
                && (!reusable || matches!(reason, StopReason::Cancelled))
                && goal_run
            {
                goal.status = GoalStatus::Paused;
                goal.error = self.error.clone();
            }
        } else {
            if changed && let Some(trace) = self.trace_mut(run.task) {
                trace.elapsed_ms = milliseconds(run.started.elapsed());
                trace.end_revision = Some(workbench.project.revision);
            }
            self.running = Some(run);
        }
        if (changed || stopped.is_some()) && self.save().is_err() {
            self.error = Some("会话记录写入失败。".into());
        }
    }

    fn record(&mut self, role: Role, text: String, task: Option<usize>) {
        self.transcript.entries.push(Entry {
            role,
            text,
            target: None,
            anchors: Vec::new(),
            proposal_summary: Vec::new(),
            base_revision: None,
            task,
            options: None,
        });
    }

    // 仅保留本会话最后一次待审状态，Goal 继续使用独立里程碑。
    fn capture_draft(&mut self, wb: &Workbench) -> Result<()> {
        let candidate = wb.candidate.as_ref().ok_or("没有待审候选")?;
        let single = wb.variants.is_empty();
        let variants = if single {
            vec![(String::new(), candidate.clone())]
        } else {
            wb.variants.iter().enumerate().map(|(i, (name, saved))| {
                (name.clone(), if i == wb.variant { candidate } else { saved }.clone())
            }).collect()
        };
        self.transcript.draft = Some(ReviewDraft {
            revision: wb.project.revision,
            version: wb.candidate_version_id()?.ok_or("缺少候选版本")?,
            selected: wb.variant, variants, single,
        });
        Ok(())
    }

    pub(super) fn save_draft(&mut self, wb: &Workbench) -> Result<()> {
        if self.goal_review_open() { return Ok(()); }
        self.capture_draft(wb)?;
        self.save().map_err(|e| format!("候选已暂存但会话保存失败，关闭前请重试：{e}").into())
    }

    pub(super) fn draft_label(&self) -> Option<String> {
        let d = self.transcript.draft.as_ref()?;
        Some(format!("应用候选改动 · {} · r{} · {}", self.id, d.revision, d.version))
    }

    pub(super) fn draft_view(&self, wb: &Workbench) -> Option<Value> {
        let d = self.transcript.draft.as_ref()?;
        let candidate = &d.variants.get(d.selected)?.1;
        wb.candidate.is_none().then(|| json!({"version":d.version,"revision":d.revision,
            "groups":candidate.groups.len(),"variants":d.variants.len()}))
    }

    pub(super) fn restore_draft(&mut self, wb: &mut Workbench) -> Result<()> {
        ensure(wb.candidate.is_none(), "请先审查当前候选")?;
        let Some(d) = self.transcript.draft.as_ref() else { return wb.restore_candidate() };
        let candidate = &d.variants.get(d.selected).ok_or("候选方案编号无效")?.1;
        ensure(!candidate.groups.is_empty() && (!d.single || d.variants.len() == 1), "候选存档无效")?;
        let version = super::analysis::content_id("candidate", &serde_json::to_vec(&(d.selected, candidate))?);
        ensure(version == d.version, "候选存档校验失败，请重新生成")?;
        for (_, plan) in &d.variants {
            wb.group_limits.check(&plan.groups, 0, [0,0])?;
        }
        // 失效的校准仍可恢复后停用。若同一素材还阻止了编辑投影，提示先恢复原件。
        if let Err(error)=wb.check_candidate_references(candidate).and_then(|_|wb.stage_batch(candidate.clone())) {
            if let Err(issue)=candidate.check_measurements(wb) {
                return Err(format!("{error}。{issue}。草稿已保留，请先恢复原素材再打开").into());
            }
            return Err(error);
        }
        wb.variants = if d.single { Vec::new() } else { d.variants.clone() };
        wb.variant = d.selected;
        wb.candidate_thread = Some(self.id.clone());
        self.pending_task = self.transcript.pending_review;
        Ok(())
    }

    pub fn finish_candidate(&mut self, text: String) {
        self.transcript.draft = None;
        self.pending_plan = None;
        let task = self.pending_task.take();
        self.transcript.pending_review = None;
        self.record(Role::Result, text, task);
        if self.save().is_err() {
            self.error = Some("会话记录写入失败。".into());
        }
    }

    pub(super) fn detach_candidate(&mut self) {
        self.pending_plan = None;
        if self.pending_task.is_some() || self.transcript.draft.is_some() {
            self.finish_candidate("候选已替换".to_owned());
        }
    }

    pub fn save(&self) -> Result<()> {
        ensure(!self.load_failed, "会话文件无法读取")?;
        threads::save_thread(&self.store, &self.file, &self.id, &self.transcript)
    }
}

fn tool_label(name: &str) -> &'static str {
    if name=="inspect_music_script" {return "预演音乐脚本";}
    if name=="propose_music_script" {return "暂存脚本改动";}
    if name == "inspect_arrangement" { return "分段检查编曲"; }
    if name == "inspect_music_blocks" { return "读取音符块"; }
    if name == "inspect_resources" { return "核对读取范围"; }
    match name {
        "propose_section_arrangement" => "生成段落编曲方案",
        "propose_sections_arrangement" => "生成联合编曲方案",
        "propose_drum_fill" => "生成段落鼓组填花",
        "propose_bass_transition" => "生成段落贝斯连接音",
        "propose_voice_leading" => "生成和弦声部进行",
        "propose_melody_variation" => "生成旋律变奏",
        "propose_rhythm_variation" => "生成反拍变奏",
        "propose_track_output" => "暂存轨道输出",
        "propose_track_send" => "暂存轨道发送",
        "inspect_routing" => "读取混音路由",
        "propose_sidechain" => "暂存侧链连接",
        "list_personal_presets" => "查询个人音色库",
        "propose_personal_preset" => "建议保存个人音色",
        "list_instruments" => "读取可用乐器与预设",
        "propose_track_instrument" => "暂存轨道音色",
        "propose_midi_cc" => "暂存 MIDI 控制点",
        "time_map" => "换算工程时间",
        "inspect_song_overview" => "读取工程编排",
        "read_clip_notes" => "读取片段音符",
        "read_clip_notes_batch" => "读取多个音符范围",
        "analyze_harmony_and_scale" => "分析和声与调性",
        "analyze_section_harmony" => "读取段落和声建议",
        "find_motif" => "查找音乐动机",
        "analyze_excerpt" | "analyze_rendered_audio" => "分析指定片段",
        "analyze_audio_clip" => "分析音频片段",
        "compare_reference" => "比较参考音频与混音",
        "propose_audio_plan" => "暂存音频编排",
        "propose_audio_stretch" => "暂存音频跟速",
        "propose_tuning_revision" => "根据同窗证据返工调音",
        "report_tuning_review" => "记录两版调音复听结论",
        "check_audio_hypotheses" => "核对局部听辨与音高冲突",
        "analyze_transcription" => "分析声部、音高与节奏",
        "match_timbre" => "试奏乐句并与参考音色对照",
        "compare_transcription" => "逐段核对参考与 MIDI",
        "verify_transcription" => "核对转录事件",
        "propose_reconstruction" => "按声部复刻多轨候选",
        "propose_audio_transcription" => "暂存音频转录",
        "search_audio" => "检索音频素材",
        "analyze_mix" => "测量选区混音",
        "lint_candidate" => "检查已暂存的候选",
        "propose_effect_chain" => "暂存效果链改动",
        "propose_bus" => "暂存总线路由",
        "plan_listening" => "规划分段听辨",
        "propose_listening_memory" => "建议记入分段听辨",
        "propose_project_memory" => "建议记入工程偏好",
        "listen_excerpt" => "已渲染听音片段",
        "review_pair" => "同窗复核测量",
        "review_reveal" => "核对复核证据",
        "review_groups" => "展开候选组详情",
        "propose_track_and_clip" => "暂存编排改动",
        "propose_mix_adjust" => "暂存混音改动",
        "propose_mix_gain" => "测量并暂存轨道增益",
        "propose_mix_calibration" => "校准分轨响度",
        "refine_mix_gain" => "精修并暂存轨道增益",
        "inspect_plugin_parameters" => "读取插件参数",
        "propose_mix_automation" => "暂存混音自动化",
        "propose_plugin_parameter" => "暂存插件参数改动",
        "propose_orchestration" => "比较两套配器",
        "propose_performance" => "设计演奏表情",
        "propose_variants" => "暂存多个方案",
        "submit_plan" => "提交制作计划",
        _ => "暂存 MIDI 改动",
    }
}

fn read_only_tool(name: &str) -> bool {
    if matches!(name,"list_instruments"|"list_surge_patches"|"list_personal_presets"|"inspect_resources"|"inspect_music_blocks"|"inspect_arrangement") { return true; }
    matches!(
        name,
        "time_map"
            | "inspect_song_overview"
            | "inspect_routing"
            | "read_clip_notes"
            | "read_clip_notes_batch"
            | "analyze_harmony_and_scale"
            | "analyze_section_harmony"
            | "find_motif"
            | "analyze_excerpt"
            | "analyze_rendered_audio"
            | "analyze_mix"
            | "search_audio"
            | "analyze_audio_clip"
            | "analyze_transcription"
            | "check_audio_hypotheses"
            | "match_timbre"
            | "compare_transcription"
            | "verify_transcription"
            | "compare_reference"
            | "listen_excerpt"
            | "plan_listening"
            | "inspect_plugin_parameters"
    )
}

fn milliseconds(duration: Duration) -> u64 {
    duration.as_millis().try_into().unwrap_or(u64::MAX)
}

struct Run {
    memory_enabled: bool,
    memory_id: String,
    worker: Worker,
    clip: Option<ClipContext>,
    task: usize,
    replace: bool,
    started: Instant,
    deadline: Instant,
    excerpts: Vec<(String, Value, tempfile::TempDir)>,
    delivered: Vec<String>,
    listening: Vec<ListeningLevel>,
    tuning: Option<TuningReview>,
    review_calls: u32,
    review_evidence: Vec<candidate_review::ReviewEvidence>,
    sandbox: Option<Sandbox>,
    anchor: Option<(u32, u32)>,
    section: Option<u32>,
    options: RunOptions,
    goal_candidate: Option<Candidate>,
    goal_exclusions: Vec<String>,
    plan: Option<Plan>,
    audio_listening: bool,
    reference_notes: Vec<u32>,
    response: String,
    script:Option<(Event,Instant,super::agent_tools::script::Job)>,
    mix: Option<(Event, Instant, String, super::workbench::MixJob)>,
    transcription: Option<(Event, Instant, super::transcription::QueryJob)>,
    last_tool: Option<(String, Value, bool, u8)>,
}

impl Run {
    fn repeated_call(&mut self, name: &str, args: Value, ok: bool) -> bool {
        let count = self.last_tool.as_ref()
            .filter(|(prev, params, result, _)| prev == name && *params == args && *result == ok)
            .map_or(1, |(_, _, _, count)| count + 1);
        self.last_tool = Some((name.into(), args, ok, count));
        count >= 3
    }

    fn tool_reply(&self, call: &str, reply: Value) -> Result<()> {
        self.worker.input.send(
            json!({"rpc":"tool_reply","task_id":self.task,"call_id":call,"reply":reply})
                .to_string(),
        )?;
        Ok(())
    }

    fn listen_excerpt(&mut self, wb: &Workbench, id: &str, mut args: Value) -> Result<Value> {
        ensure(self.audio_listening, "模型听音未启用，请使用本地片段分析")?;
        ensure(!id.is_empty() && self.excerpts.iter().all(|(call, _, _)| call != id), "本轮听音调用标识无效或重复")?;
        ensure(self.excerpts.len() < super::tool_contract::AUDIO_EXCERPTS, "每轮最多渲染四段音频")?;
        if args["mix"] == true || !args["audio_clip"].is_null() {
            ensure(self.clip.is_none(), "请在音频范围内开启听音")?;
        } else {
            let clip = self.clip.as_ref().ok_or("请先选择 MIDI 片段")?;
            ensure(wb.project.revision == clip.revision, "工程已修改，请基于最新修订重新发送")?;
            ensure(args.is_object() && (args["clip"].is_null() || args["clip"] == clip.clip), "试听片段超出选择范围")?;
            args["clip"] = clip.clip.into();
        }
        let directory = tempfile::tempdir_in(wb.path.parent().ok_or("工程缺少目录")?)?;
        let path = directory.path().join("excerpt.wav");
        let sandbox = self.sandbox.as_ref().ok_or("缺少工作副本")?;
        let mut excerpt = sandbox.listen_excerpt(wb, args, &path)?;
        excerpt.as_object_mut().unwrap().remove("path");
        if let Some(review) = &mut self.tuning && excerpt["mix"] == true {
            review.observe(sandbox.pending().0.len(), &excerpt, excerpt["media_stamp"].as_str(), Some(id));
        }
        self.excerpts.push((id.into(), excerpt.clone(), directory));
        Ok(sandbox.with_calls_left(json!({"path":path, "excerpt":excerpt})))
    }
}
