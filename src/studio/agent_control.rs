use super::*;
use crate::studio::{agent_workflow::Checkpoint, arrangement::SectionArrangement, music::Part};

fn validate_limits(time: Option<u64>, cost: Option<f64>) -> Result<()> {
    ensure(time != Some(0), "请输入正整数活跃时长预算")?;
    ensure(cost.is_none_or(|n| n.is_finite() && n > 0.0), "费用预算必须为正数")
}

#[derive(Deserialize, Serialize)]
pub(super) struct PendingQuestion {
    #[serde(default)]
    pub(super) id: String,
    question: String,
    #[serde(default)]
    options: Vec<String>,
    #[serde(rename = "async", skip_deserializing)]
    pub(super) asynchronous: bool,
    #[serde(skip)]
    call: String,
}

impl PendingQuestion {
    pub fn new(thread: &str, task: usize, call: String, args: Value) -> Result<Self> {
        let mut question: Self = serde_json::from_value(args)?;
        ensure(valid_text(&question.question, 1000), "问题为空或过长")?;
        ensure(
            question.options.len() <= 4
                && question
                    .options
                    .iter()
                    .all(|option| valid_text(option, 300)),
            "请精简备选答案",
        )?;
        question.id = format!("{thread}:{task}:{call}");
        question.call = call;
        Ok(question)
    }
}

#[derive(Serialize)]
struct AuthPrompt {
    id: String,
    prompt: Value,
    url: Option<String>,
}

#[derive(Default)]
pub(super) struct Settings {
    worker: Option<Worker>,
    task: usize,
    operation: Option<String>,
    data: Value,
    error: Option<String>,
    auth_prompt: Option<AuthPrompt>,
}

impl Settings {
    pub fn poll(&mut self) {
        let Some(worker) = &self.worker else { return };
        loop {
            let event = match worker.events.try_recv() {
                Ok(message) if message.task_id == self.task => message.event,
                Ok(_) => continue,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Event::Error {
                    text: "模型设置进程已退出，可以重试。".into(),
                },
            };
            match event {
                Event::Connection { data } => self.data = data,
                Event::AuthPrompt {
                    prompt_id,
                    prompt,
                    url,
                } => {
                    self.auth_prompt = (prompt["type"] != "clear").then_some(AuthPrompt {
                        id: prompt_id,
                        prompt,
                        url,
                    });
                    continue;
                }
                Event::Error { text } => self.error = Some(text),
                Event::Cancelled | Event::Done => (),
                _ => continue,
            }
            self.worker = None;
            self.auth_prompt = None;
            break;
        }
    }

    fn start(&mut self, request: Value) -> Result<()> {
        ensure(self.worker.is_none(), "另一个模型设置操作正在运行")?;
        let operation = request["op"].as_str().ok_or("缺少模型设置操作")?;
        ensure(
            matches!(
                operation,
                "list"
                    | "save"
                    | "delete"
                    | "discover"
                    | "test"
                    | "test_audio"
                    | "login"
                    | "logout"
                    | "set_default"
            ),
            "未知的模型设置操作",
        )?;
        let worker = Worker::spawn()?;
        self.task += 1;
        worker.input.send(
            json!({"rpc":"connection","task_id":self.task,"operation":request}).to_string(),
        )?;
        self.operation = Some(operation.into());
        self.error = None;
        self.auth_prompt = None;
        self.worker = Some(worker);
        Ok(())
    }

    fn auth_reply(&mut self, id: &str, answer: Value) -> Result<()> {
        ensure(
            self.auth_prompt
                .as_ref()
                .is_some_and(|prompt| prompt.id == id),
            "登录问题已结束",
        )?;
        let worker = self.worker.as_ref().ok_or("登录已结束")?;
        worker.input.send(
            json!({"rpc":"auth_reply","task_id":self.task,"prompt_id":id,"answer":answer})
                .to_string(),
        )?;
        self.auth_prompt = None;
        Ok(())
    }

    fn auth_open(&self, id: &str) -> Result<()> {
        let url = self
            .auth_prompt
            .as_ref()
            .filter(|prompt| prompt.id == id)
            .and_then(|prompt| prompt.url.as_deref())
            .ok_or("没有可打开的登录地址")?;
        ensure(
            url.starts_with("https://")
                || url.starts_with("http://127.0.0.1:")
                || url.starts_with("http://localhost:"),
            "登录地址需要 HTTPS",
        )?;
        std::process::Command::new("explorer.exe")
            .arg(url)
            .spawn()?;
        Ok(())
    }

    pub(super) fn control(&mut self, operation: Control) -> Result<()> {
        match operation {
            Control::Connection { request } => self.start(request),
            Control::ConnectionCancel => {
                if let Some(worker) = &self.worker {
                    let _ = worker
                        .input
                        .send(json!({"rpc":"cancel","task_id":self.task}).to_string());
                }
                self.auth_prompt = None;
                Ok(())
            }
            Control::AuthReply { id, answer } => self.auth_reply(&id, answer),
            Control::AuthOpen { id } => self.auth_open(&id),
            _ => unreachable!("不是模型设置动作"),
        }
    }

    pub(super) fn view(&self) -> Value {
        json!({"running":self.worker.is_some(),"operation":self.operation,"data":self.data,"error":self.error,"auth_prompt":self.auth_prompt})
    }
}

impl Conversation {
    pub(in crate::studio) fn team_view(&self) -> Option<Value> {
        self.transcript.team.as_ref().map(team::Team::view)
    }

    pub(in crate::studio) fn workflow_view(&self) -> Value {
        let context = &self.transcript.context;
        json!({
            "usage": self.transcript.usage,
            "team": self.team_view(),
            "listening": self.running.as_ref().map(|run| run.listening.as_slice()).unwrap_or_default(),
            "trace": self.transcript.trace,
            "context": {"compactions": self.transcript.compactions, "has_history": !context.is_null(),
                "summary": context["summary"], "sources": context["sources"] },
            "plan": self.transcript.plan, "goal": self.transcript.goal.as_ref().map(Goal::view),
            "past_goals": self.transcript.past_goals.iter().map(Goal::view).collect::<Vec<_>>(),
            "question": self.question,
            "prediction": self.prediction
        })
    }

    pub fn agent_control(&mut self, workbench: &mut Workbench, operation: Control) -> Result<()> {
        match operation {
            Control::ProjectQuota{..} | Control::SetPerceptionAssist { .. } | Control::Connection { .. } | Control::ConnectionCancel | Control::AuthReply { .. }
            | Control::AuthOpen { .. } | Control::ThreadCreate { .. } | Control::ThreadSelect { .. }
            | Control::ThreadRename { .. } | Control::ThreadPin { .. } | Control::ThreadDelete { .. } => {
                unreachable!("工程会话管理器已处理此动作")
            }
            op @ (Control::TeamStart { .. } | Control::TeamStage { .. } | Control::TeamRestore { .. } | Control::TeamResume { .. } | Control::TeamCancel { .. }) => {
                if !matches!(op, Control::TeamCancel { .. }) { self.require_goal_slot(workbench)?; }
                self.team_control(workbench, op)
            }
            Control::Answer { id, answer } => {
                ensure(valid_text(&answer, 4000), "请输入有效回答")?;
                let question = self
                    .question
                    .as_ref()
                    .filter(|item| item.id == id)
                    .ok_or("这个问题已结束")?;
                let run = self.running.as_mut().ok_or("制作任务已结束")?;
                run.tool_reply(&question.call, json!({"ok":true,"data":{"answer":answer}}))?;
                if let Some(sandbox) = run.sandbox.as_mut() {
                    sandbox.record_user_text(&answer);
                }
                run.deadline = Instant::now() + REQUEST_TIMEOUT;
                let task = run.task;
                let call = question.call.clone();
                let summary = format!("{} · {answer}", question.question);
                self.question = None;
                if let Some(trace) = self.trace_mut(task)
                    && let Some(tool) = trace
                        .tool_calls
                        .iter_mut()
                        .rev()
                        .find(|tool| tool.call_id == call)
                {
                    tool.state = ToolState::Ok;
                }
                self.record(
                    Role::Activity,
                    format!("已回答 · {summary}"),
                    self.active_task(),
                );
                self.save()
            }
            Control::Compact => {
                ensure(!self.goal_running(), "请先暂停 Goal")?;
                ensure(
                    !self.transcript.context.is_null()
                        || self
                            .transcript
                            .entries
                            .iter()
                            .any(|entry| entry.role == Role::User),
                    "会话还没有可压缩的上下文",
                )?;
                let mut options = self
                    .transcript
                    .entries
                    .iter()
                    .rev()
                    .filter(|entry| entry.role == Role::User)
                    .find_map(|entry| entry.options.clone())
                    .unwrap_or_default();
                options.mode = Mode::Ask;
                options.compact = true;
                self.start_project(
                    &workbench.project,
                    None,
                    Vec::new(),
                    None,
                    None,
                    Vec::new(),
                    "压缩制作会话",
                    false,
                    options,
                )
            }
            Control::PlanRevise { version, feedback } => {
                self.revise_plan(&workbench.project, version, &feedback)
            }
            Control::PlanApprove { version } => {
                ensure(
                    !self.is_running() && !self.goal_running(),
                    "请等待当前制作任务结束",
                )?;
                let mut plan = self.plan_version(version)?.clone();
                ensure(plan.status == PlanStatus::Draft, "此计划已经批准或执行")?;
                plan.check(&workbench.project)?;
                plan.status = PlanStatus::Approved;
                self.save_plan(plan)
            }
            Control::PlanExecute { version } => {
                self.require_goal_slot(workbench)?;
                let plan = self.approved_plan(version, &workbench.project)?;
                let mut candidate = Candidate { groups: Vec::new() };
                for index in 0..plan.spec.milestones.len() {
                    candidate = plan.advance(workbench, &candidate, index, None)?;
                }
                workbench.install_variants(vec![(plan.spec.title.clone(), candidate)], false)?;
                workbench.candidate_thread = Some(self.id.clone());
                self.pending_plan = Some(version);
                self.record(Role::Result, "计划已生成可试听候选。".into(), None);
                self.save()
            }
            Control::GoalStart {
                version, one_step,
                token_budget,
                render_budget,
                time_budget_ms,
                cost_budget_usd,
            } => {
                self.require_goal_slot(workbench)?;
                validate_limits(time_budget_ms, cost_budget_usd)?;
                ensure(token_budget != Some(0), "请输入正整数 Token 预算")?;
                ensure(render_budget != Some(0), "请输入正整数渲染预算")?;
                let plan = self.approved_plan(version, &workbench.project)?;
                let old = self.transcript.goal.take();
                let id = old.as_ref().map_or(1, |goal| goal.id + 1);
                if let Some(goal) = old {
                    self.transcript.past_goals.push(goal);
                }
                let mut goal = Goal::new(id, plan, token_budget, render_budget);
                goal.one_step = one_step;
                goal.time_budget_ms = time_budget_ms;
                goal.cost_budget_usd = cost_budget_usd;
                self.transcript.goal = Some(goal);
                if let Err(error) = self.save() {
                    self.transcript.goal = self.transcript.past_goals.pop().filter(|_| id > 1);
                    return Err(error);
                }
                self.advance_goal(workbench);
                Ok(())
            }
            Control::GoalPause => {
                ensure(self.goal_running(), "没有正在执行的 Goal")?;
                self.cancel();
                self.change_goal(|goal| {
                    goal.status = GoalStatus::Paused;
                    Ok(())
                })
            }
            Control::GoalResume {
                checkpoint, one_step, selection,
                token_budget,
                render_budget,
                time_budget_ms,
                cost_budget_usd,
                arrangement_style,
            } => self.resume_goal(
                workbench,
                checkpoint, one_step, selection,
                token_budget,
                render_budget,
                time_budget_ms,
                cost_budget_usd,
                arrangement_style,
            ),
            Control::GoalSteer {
                guidance,
                protect_clip,
            } => self.steer_goal(workbench, guidance, protect_clip),
            Control::GoalCancel => {
                if self.goal_running() {
                    self.cancel();
                }
                if self.goal_review_open() {
                    workbench.close_goal_review()?;
                }
                self.change_goal(|goal| {
                    ensure(
                        !matches!(goal.status, GoalStatus::Accepted | GoalStatus::Cancelled),
                        "这个 Goal 已结束",
                    )?;
                    goal.status = GoalStatus::Cancelled;
                    goal.review_checkpoints.clear();
                    Ok(())
                })
            }
            Control::GoalReview { checkpoint } => self.open_goal_review(workbench, checkpoint),
            Control::GoalRedoPart {
                checkpoint,
                section,
                part,
                arrangement_style,
            } => self.redo_goal_part(workbench, checkpoint, section, part, arrangement_style),
        }
    }

    fn plan_version(&self, version: u32) -> Result<&Plan> {
        self.transcript
            .plan
            .as_ref()
            .filter(|plan| plan.version == version)
            .ok_or("计划版本已变更，请重新查看".into())
    }

    fn approved_plan(&self, version: u32, song: &Song) -> Result<Plan> {
        let plan = self.plan_version(version)?;
        ensure(
            plan.status == PlanStatus::Approved,
            "请先批准这个版本的计划",
        )?;
        plan.check(song)?;
        Ok(plan.clone())
    }

    fn save_plan(&mut self, plan: Plan) -> Result<()> {
        let old = self.transcript.plan.replace(plan);
        if let Err(error) = self.save() {
            self.transcript.plan = old;
            return Err(error);
        }
        Ok(())
    }

    pub(super) fn draft_plan(&mut self, run: &mut Run, workbench: &Workbench, args: Value) -> Result<Value> {
        let song = &workbench.project;
        ensure(
            run.reference_notes.is_empty(),
            "请用段落或小节范围拟定制作计划",
        )?;
        ensure(run.sandbox.as_ref().is_some_and(|sandbox| sandbox.revision() == song.revision),
            "拟定计划时工程已改变，请重新读取工程")?;
        let spec = serde_json::from_value::<PlanSpec>(args)?;
        let version = self
            .transcript
            .plan
            .as_ref()
            .map_or(1, |plan| plan.version + 1);
        let range = run.anchor.or_else(|| {
            let timing = song.timing();
            run.clip.as_ref().map(|clip| {
                (
                    timing.bar_at(clip.start),
                    timing.bar_at(clip.start + clip.length - 1),
                )
            })
        });
        run.plan = Some(Plan::draft(
            spec,
            workbench,
            version,
            run.task,
            run.options.model.clone(),
            range,
            run.clip.as_ref().map(|clip| clip.clip),
            run.section,
        )?);
        Ok(json!({"plan_version":version,"status":"draft"}))
    }

    fn revise_plan(&mut self, song: &Song, version: u32, feedback: &str) -> Result<()> {
        ensure(valid_text(feedback, 2000), "请填写计划修改意见")?;
        ensure(!self.goal_running(), "请先暂停 Goal")?;
        let plan = self.plan_version(version)?.clone();
        let source = self
            .transcript
            .entries
            .get(plan.source_task)
            .ok_or("没有找到计划的原始请求")?;
        let prompt = format!(
            "修订制作计划《{}》。先读取当前工程。旧计划：{}。用户修改意见：{feedback}",
            plan.spec.title,
            serde_json::to_string(&plan.spec)?
        );
        let target = source.target.clone();
        let section = target.as_ref().and_then(|target| target.section);
        let clip = target
            .as_ref()
            .and_then(|target| (target.clip != 0).then_some(target.clip))
            .map(|id| ClipContext::capture(song, id))
            .transpose()?;
        let companions = clip
            .as_ref()
            .map_or_else(Vec::new, |clip| clip.companions(song));
        let range = target.and_then(|target| target.first_bar.zip(target.last_bar));
        self.start_project(
            song,
            clip,
            companions,
            range,
            section,
            Vec::new(),
            &prompt,
            false,
            RunOptions {
                mode: Mode::Plan,
                model: plan.model,
                ..RunOptions::default()
            },
        )
    }

    pub fn record_usage(&mut self, task: usize, mut data: Value) -> bool {
        let request = &data["request_id"];
        if request.is_null()
            || self
                .transcript
                .usage
                .iter()
                .rev()
                .any(|item| item["task_id"] == task && &item["request_id"] == request)
        {
            return false;
        }
        let amount = ["input", "output", "cache_read", "cache_write"].iter()
            .filter_map(|key| data[*key].as_u64()).fold(0u64, u64::saturating_add);
        {
            let mut store=self.store.borrow_mut();
            store.quota.tokens_used=store.quota.tokens_used.saturating_add(amount);
        }
        if let Some(t)=self.transcript.team.as_mut() {t.record_usage(task,amount,&data);}
        if let Some(goal_id) = self.trace_mut(task).and_then(|trace| trace.goal_id) {
            data["goal_id"] = json!(goal_id);
            let transcript = &mut *self.transcript;
            if let Some(goal) = transcript.goal.as_mut().into_iter()
                .chain(transcript.past_goals.iter_mut())
                .find(|goal| goal.id == goal_id)
            {
                goal.tokens_used = goal.tokens_used.saturating_add(amount);
                if let Some(attempt) = goal.attempts.iter_mut().rev().find(|a| a.task_id == task) {
                    attempt.tokens = attempt.tokens.saturating_add(amount);
                    attempt.requests += 1;
                    if let Some(cost) = data["cost_usd"].as_f64().filter(|n| *n >= 0.0) {
                        if attempt.requests == 1 {
                            attempt.cost_unknown = false;
                        }
                        attempt.cost_usd += cost;
                    } else {
                        attempt.cost_unknown = true;
                    }
                }
            }
        }
        data["task_id"] = json!(task);
        self.transcript.usage.push(data);
        true
    }

    pub(in crate::studio) fn goal_running(&self) -> bool {
        self.transcript
            .goal
            .as_ref()
            .is_some_and(|goal| goal.status == GoalStatus::Running)
    }

    pub(in crate::studio) fn goal_review_open(&self) -> bool {
        self.transcript.goal.as_ref().is_some_and(Goal::review_open)
    }

    fn require_goal_slot(&self, workbench: &Workbench) -> Result<()> {
        ensure(!self.is_running(), "请等待当前任务结束")?;
        ensure(workbench.candidate.is_none(), "请先审查当前候选")?;
        ensure(
            self.transcript.goal.as_ref().is_none_or(|goal| {
                matches!(goal.status, GoalStatus::Accepted | GoalStatus::Cancelled)
            }),
            "请先完成或结束当前 Goal",
        )
    }

    pub(super) fn change_goal(&mut self, update: impl FnOnce(&mut Goal) -> Result<()>) -> Result<()> {
        let goal = self.transcript.goal.as_mut().ok_or("没有可操作的 Goal")?;
        let old = goal.clone();
        if let Err(error) = update(goal).and_then(|_| self.save()) {
            self.transcript.goal = Some(old);
            return Err(error);
        }
        Ok(())
    }

    fn resume_goal(
        &mut self,
        workbench: &mut Workbench,
        checkpoint: Option<u32>,
        one_step: bool,
        selection: Option<ModelSelection>,
        token_budget: Option<u64>,
        render_budget: Option<u64>,
        time_budget_ms: Option<u64>,
        cost_budget_usd: Option<f64>,
        arrangement_style: Option<ArrangementStyle>,
    ) -> Result<()> {
        ensure(!self.is_running() && self.stopping.is_empty(), "请等待当前任务结束")?;
        if let Some(chosen) = &selection {
            ensure(chosen.connection.as_ref().is_some_and(|id| valid_text(id, 256))
                && chosen.model.as_ref().is_some_and(|id| valid_text(id, 256))
                && chosen.thinking.as_ref().is_none_or(|id| valid_text(id, 32)), "续作需明确选择连接和模型")?;
        }
        validate_limits(time_budget_ms, cost_budget_usd)?;
        ensure(token_budget != Some(0), "请输入正整数 Token 预算")?;
        ensure(render_budget != Some(0), "请输入正整数渲染预算")?;
        if self
            .transcript
            .goal
            .as_ref()
            .is_some_and(|goal| goal.steering.is_some())
        {
            self.apply_goal_steering(workbench)?;
        }
        let goal = self.transcript.goal.as_ref().ok_or("没有可恢复的 Goal")?;
        ensure(
            !matches!(
                goal.status,
                GoalStatus::Running | GoalStatus::Accepted | GoalStatus::Cancelled
            ),
            "当前 Goal 不能继续",
        )?;
        ensure(
            workbench.candidate.is_none() || goal.review_open(),
            "请先审查当前候选",
        )?;
        let selected = checkpoint.or(goal.active);
        ensure(
            selected.is_none_or(|id| goal.checkpoint(id).is_some()),
            "没有找到这个存档",
        )?;
        if arrangement_style.is_some() {
            ensure(
                checkpoint
                    .and_then(|id| goal.checkpoint(id))
                    .is_some_and(|saved| goal.can_branch_from(saved)),
                "请选择下一步为段落编曲的历史存档",
            )?;
        }
        let prefix = goal.valid_prefix(workbench, selected);
        ensure(selected == prefix || arrangement_style.is_none(), "所选分支存档已失效，请先不指定风格恢复有效步骤")?;
        let confirmed = goal.status == GoalStatus::Conflict
            && goal.retry_from == Some((selected, prefix, workbench.project.revision));
        let (candidate, excluded) = goal.restrict_candidate(
            workbench,
            prefix.and_then(|id| goal.checkpoint(id)).map_or_else(
                || Candidate { groups: Vec::new() },
                |step| step.candidate.clone(),
            ),
        )?;
        self.change_goal(|goal| {
            goal.error = None;
            if selected != prefix && !confirmed {
                goal.status = GoalStatus::Conflict;
                goal.retry_from = Some((selected, prefix, workbench.project.revision));
                let valid = prefix.and_then(|id| goal.checkpoint(id)).map_or(0, |s| s.milestone);
                goal.error = Some(format!("存档依赖已变更。保留前 {valid} 步，再次继续将从第 {} 步重新校验。", valid + 1));
                return Ok(());
            }
            goal.one_step = one_step;
            if let Some(chosen) = selection {
                goal.plan.model = chosen;
            }
            if let Some(budget) = token_budget {
                goal.token_budget = Some(budget);
            }
            if let Some(budget) = render_budget {
                goal.render_budget = Some(budget);
            }
            goal.time_budget_ms = time_budget_ms.or(goal.time_budget_ms);
            goal.cost_budget_usd = cost_budget_usd.or(goal.cost_budget_usd);
            if prefix != goal.active || arrangement_style.is_some() {
                goal.next_arrangement_style = arrangement_style;
            }
            goal.active = prefix;
            goal.record_exclusions(excluded);
            if goal.completed() == goal.plan.spec.milestones.len() {
                ensure(
                    !candidate.groups.is_empty(),
                    "保护范围已排除所有候选改动，请选择较早存档或修订计划",
                )?;
                goal.status = GoalStatus::AwaitReview;
            } else {
                ensure(!goal.budget_reached(), goal.budget_message())?;
                goal.status = GoalStatus::Running;
            }
            goal.retry_from = None;
            Ok(())
        })?;
        if self.goal_review_open() {
            self.close_goal_review(workbench)?;
        }
        self.advance_goal(workbench);
        Ok(())
    }

    fn steer_goal(
        &mut self,
        workbench: &Workbench,
        guidance: Option<String>,
        protect_clip: Option<u32>,
    ) -> Result<()> {
        let guidance = guidance.map(|text| text.trim().to_owned());
        ensure(
            guidance.is_some() || protect_clip.is_some(),
            "请输入制作要求或选择保护片段",
        )?;
        ensure(
            guidance.as_ref().is_none_or(|text| valid_text(text, 400)),
            "制作要求限 1–400 字",
        )?;
        if let Some(clip) = protect_clip {
            ensure(
                workbench.project.clip(clip).is_some() || workbench.project.audio_clip(clip).is_some(),
                "未找到目标片段",
            )?;
        }
        self.change_goal(|goal| {
            ensure(
                matches!(
                    goal.status,
                    GoalStatus::Running
                        | GoalStatus::Paused
                        | GoalStatus::BudgetLimited
                        | GoalStatus::Conflict
                ),
                "请在制作或暂停时调整 Goal",
            )?;
            ensure(goal.steering.is_none(), "上一条制作调整正在应用")?;
            goal.steering = Some(GoalSteering {
                guidance,
                protect_clip,
            });
            Ok(())
        })?;
        if !self.is_running() {
            self.apply_goal_steering(workbench)?;
        }
        Ok(())
    }

    pub(super) fn apply_goal_steering(&mut self, workbench: &Workbench) -> Result<()> {
        self.change_goal(|goal| {
            let steering = goal.steering.take().ok_or("没有待应用的 Goal 调整")?;
            if let Some(guidance) = steering.guidance {
                goal.guidance = Some(guidance);
            }
            if let Some(clip) = steering
                .protect_clip
                .filter(|clip| !goal.protected_clips.contains(clip))
            {
                goal.protected_clips.push(clip);
            }
            match goal.restrict_candidate(workbench, goal.candidate()) {
                Ok((_, excluded)) => goal.record_exclusions(excluded),
                Err(_) => {
                    goal.status = GoalStatus::Conflict;
                    goal.retry_from = Some((goal.active, goal.valid_prefix(workbench, goal.active), workbench.project.revision));
                    goal.error = Some("已保留制作调整，工程依赖已变化。请从有效存档继续。".into());
                }
            }
            Ok(())
        })
    }

    pub fn advance_goal(&mut self, workbench: &mut Workbench) {
        if !self.goal_running() || workbench.recording.is_some() || !self.stopping.is_empty() {
            return;
        }
        let result = (|| {
            let goal = self.transcript.goal.as_ref().expect("Goal 正在执行");
            if goal.budget_reached() {
                return self.change_goal(|goal| {
                    goal.status = GoalStatus::BudgetLimited;
                    goal.error = Some(goal.budget_message().into());
                    Ok(())
                });
            }
            let index = goal.completed();
            let milestone = &goal.plan.spec.milestones[index];
            let (previous, mut excluded) = goal.restrict_candidate(workbench, goal.candidate())?;
            workbench.check_candidate_sources(&previous)?;
            let next = goal
                .plan
                .advance(workbench, &previous, index, goal.next_arrangement_style)?;
            let (candidate, dropped) = goal.restrict_candidate(workbench, next)?;
            excluded.extend(dropped);
            let projected = workbench.candidate_preview(&candidate)?;
            let evidence: Vec<_> = candidate.groups.iter().map(|group| json!({
                "name":group.title,"range":group.range(),"notes":group.edits.len(),
                "details":group.details(),"mix":group.mixes(),"transcription":crate::studio::transcription::summary(group),
            })).collect();
            use crate::studio::agent_workflow::MilestoneAction;
            let verification = match milestone.action {
                MilestoneAction::Reconstruction => "用 compare_transcription（source=candidate、measure_tracks=false）在 30 秒内对照参考与工作副本，报告差异和待修正小节。",
                MilestoneAction::TrackMix => "先对照混音前后数据核验指定参数。只有验收标准需要声音证据时才用 analyze_mix（source=original，含预卷最多 30 秒）测量工作副本。电平不能证明声像是否正确。",
                _ => "按验收标准需要可用 analyze_mix 测量工作副本（source=original，含预卷最多 30 秒），记录范围及实际读数。",
            };
            let prior = goal.active.and_then(|id| goal.checkpoint(id))
                .map_or("", |step| step.evidence.as_str());
            let prompt = format!(
                "上一步存档的复核记录（仅供参考，需按当前工作副本重新核对）：{prior}。核对 Goal《{}》的里程碑「{}」。已批准参数：{}。验收标准：{}。用户更新的审查目标：{}。本 Goal 保护的片段：{:?}。已排除的改动组：{:?}。工作副本已通过本地校验，未提交。累计改动组：{}。{verification}用中文简述新改动和仍需听审的内容，不要改动或声称已经听过。",
                goal.plan.spec.title,
                milestone.title,
                serde_json::to_string(milestone)?,
                milestone.criterion,
                goal.guidance.as_deref().unwrap_or("沿用已批准的制作要求"),
                goal.protected_clips,
                excluded,
                serde_json::to_string(&evidence)?
            );
            let options = RunOptions {
                mode: Mode::Goal,
                goal_action: Some(milestone.action),
                model: goal.plan.model.clone(),
                ..RunOptions::default()
            };
            self.start_inner(
                Some(&projected),
                None,
                Vec::new(),
                None,
                None,
                Vec::new(),
                &prompt,
                false,
                options,
                Some(candidate),
            )?;
            self.running
                .as_mut()
                .expect("已开始 Goal 里程碑")
                .goal_exclusions = excluded;
            Ok::<(), Box<dyn std::error::Error>>(())
        })();
        if let Err(error) = result {
            let message = error.to_string();
            let retry = self.transcript.goal.as_ref().and_then(|goal| {
                let prefix = goal.valid_prefix(workbench, goal.active);
                (prefix != goal.active).then_some((goal.active, prefix, workbench.project.revision))
            });
            if self
                .change_goal(|goal| {
                    goal.retry_from = retry;
                    goal.status = if retry.is_some() {
                        GoalStatus::Conflict
                    } else {
                        GoalStatus::Paused
                    };
                    goal.error = Some(message.clone());
                    Ok(())
                })
                .is_err()
            {
                if let Some(goal) = self.transcript.goal.as_mut() {
                    goal.status = GoalStatus::Paused;
                    goal.error = Some(message);
                }
            }
        }
    }

    pub fn finish_goal_step(
        &mut self,
        workbench: &mut Workbench,
        candidate: Candidate,
        response: &str,
        excluded: Vec<String>,
    ) -> bool {
        let result = workbench.check_candidate_sources(&candidate)
            .and_then(|_| workbench.candidate_preview(&candidate)).and_then(|_| {
            self.change_goal(|goal| {
                goal.record_exclusions(excluded);
                let peak = goal.attempts.last().and_then(|a|a.peak_window);
                let mut evidence = peak.map_or_else(String::new, |(start,end,p)|
                    format!("主输出实测最高窗口 {start}–{end} tick，{p:.2} dBTP。"));
                evidence.push_str(response);
                goal.record(candidate, workbench.project.revision, evidence.chars().take(1200).collect());
                if peak.is_some_and(|(_,_,p)|p>=0.) && goal.status == GoalStatus::Running {
                    goal.status = GoalStatus::Paused;
                    goal.error = Some("实测主输出真峰值已达 0 dBTP，请先核对存档再继续。".into());
                }
                Ok(())
            })
        });
        if let Err(error) = result {
            if let Some(goal) = self.transcript.goal.as_mut() {
                goal.status = GoalStatus::Paused;
                goal.error = Some(error.to_string());
            }
            false
        } else {
            true
        }
    }

    fn redo_goal_part(
        &mut self,
        workbench: &mut Workbench,
        checkpoint: u32,
        section: u32,
        part: Part,
        style: ArrangementStyle,
    ) -> Result<()> {
        ensure(!self.is_running(), "请等待当前任务结束")?;
        let goal = self.transcript.goal.as_ref().ok_or("没有待审查的 Goal")?;
        ensure(goal.status == GoalStatus::AwaitReview, "请先完成制作里程碑")?;
        ensure(
            workbench.candidate.is_none() || goal.review_open(),
            "请先审查当前候选",
        )?;
        let source = goal
            .checkpoint(checkpoint)
            .filter(|saved| saved.milestone == goal.plan.spec.milestones.len())
            .ok_or("请选择已经完成所有里程碑的存档")?;
        let (mut candidate, _) = goal.restrict_candidate(workbench, source.candidate.clone())?;
        workbench.candidate_preview(&candidate)?;
        let index = candidate
            .groups
            .iter()
            .rposition(|group| {
                group
                    .arrangement_target()
                    .is_some_and(|(id, _, voice)| id == section && voice == part)
            })
            .ok_or("该存档没有这个段落的伴奏声部")?;
        let before = workbench.candidate_preview(&Candidate {
            groups: candidate.groups[..index].to_vec(),
        })?;
        let replacement = SectionArrangement {
            section,
            chords: None,
            parts: Some(vec![part]),
        }
        .candidate(&before, None, style)?
        .groups.into_iter().next()
        .ok_or("该声部没有可试听的改动")?;
        candidate.groups[index].replace_arrangement(replacement)?;
        let (statuses, projected) = workbench.project_candidate(&candidate);
        if let Err(error) = projected {
            if let Some((group, _)) = candidate
                .groups
                .iter()
                .zip(statuses)
                .find(|(group, status)| group.enabled && status.is_err())
            {
                return Err(format!("重做会使「{}」失效：{error}", group.title).into());
            }
            return Err(error);
        }
        let (_, excluded) = goal.restrict_candidate(workbench, candidate.clone())?;
        ensure(excluded.is_empty(), "新编曲涉及已保护的片段")?;
        let id = goal.checkpoints.last().map_or(1, |item| item.id + 1);
        let title = format!("{} · 重做{}", before.section(section)?.name, part.label());
        let saved = Checkpoint {
            id,
            parent: Some(checkpoint),
            milestone: source.milestone,
            title,
            base_revision: workbench.project.revision,
            candidate,
            evidence: "已校验其余改动组及工程依赖。".into(),
            task_id: None,
            redo: Some(json!({"section":section,"part":part})),
            arrangement_style: Some(style),
        };
        self.change_goal(|goal| {
            goal.checkpoints.push(saved);
            goal.active = Some(id);
            goal.error = None;
            Ok(())
        })?;
        if self.goal_review_open() {
            self.close_goal_review(workbench)?;
        }
        self.open_goal_review(workbench, Some(id))
    }

    fn open_goal_review(
        &mut self,
        workbench: &mut Workbench,
        checkpoint: Option<u32>,
    ) -> Result<()> {
        ensure(!self.is_running(), "请等待当前任务结束")?;
        let goal = self.transcript.goal.as_ref().ok_or("没有待审查的 Goal")?;
        ensure(
            goal.status == GoalStatus::AwaitReview
                || (goal.status == GoalStatus::Conflict && checkpoint.is_some()),
            "请先完成制作里程碑",
        )?;
        if goal.review_open() {
            return if let Some(id) = checkpoint {
                let variant = goal
                    .review_checkpoints
                    .iter()
                    .position(|&saved| saved == id)
                    .ok_or_else(|| {
                        format!("存档 #{id} 暂不可试听，请复核工程依赖或重新打开审查")
                    })?;
                workbench.select_variant(variant)
            } else {
                Ok(())
            };
        }
        let selected = checkpoint
            .or(goal.active)
            .and_then(|id| goal.checkpoint(id))
            .filter(|step| step.milestone == goal.plan.spec.milestones.len())
            .ok_or("请选择已经完成所有里程碑的存档")?;
        let prepare = |step: &Checkpoint| -> Result<_> {
            let (candidate, _) = goal.restrict_candidate(workbench, step.candidate.clone())?;
            ensure(!candidate.groups.is_empty(), "保护范围已排除所有改动组")?;
            let end = workbench.candidate_preview(&candidate)?.end();
            Ok((step.id, (goal.checkpoint_label(step), candidate), end))
        };
        let prepared = prepare(selected);
        if checkpoint.is_some()
            && let Err(error) = &prepared
        {
            return Err(format!("存档 #{} 需要复核：{error}", selected.id).into());
        }
        let Ok(first) = prepared else {
            let prefix = goal.valid_prefix(workbench, goal.active);
            return self.change_goal(|goal| {
                goal.status = GoalStatus::Conflict;
                goal.retry_from = Some((goal.active, prefix, workbench.project.revision));
                goal.error = Some("相关工程变更使部分里程碑失效，请继续制作后重新审查。".into());
                Ok(())
            });
        };
        let mut variants = vec![first];
        variants.extend(
            goal.checkpoints
                .iter()
                .filter(|step| step.id != selected.id && step.milestone == selected.milestone)
                .filter_map(|step| prepare(step).ok()),
        );
        variants.sort_unstable_by_key(|(id, _, _)| *id);
        let selected_index = variants
            .iter()
            .position(|(id, _, _)| *id == selected.id)
            .expect("已准备所选存档");
        let end = variants
            .iter()
            .map(|(_, _, end)| *end)
            .max()
            .unwrap_or_default()
            .max(workbench.project.end());
        let (review_checkpoints, variants) = variants
            .into_iter()
            .map(|(id, variant, _)| (id, variant))
            .unzip();
        workbench.install_variants(variants, false)?;
        workbench.candidate_thread = Some(self.id.clone());
        workbench.select_variant(selected_index)?;
        if end != 0 {
            workbench.set_audition_range(0..end)?;
        }
        let goal = self.transcript.goal.as_mut().expect("已检查 Goal");
        goal.review_checkpoints = review_checkpoints;
        goal.status = GoalStatus::AwaitReview;
        goal.error = None;
        Ok(())
    }

    pub fn close_goal_review(&mut self, workbench: &mut Workbench) -> Result<()> {
        workbench.close_goal_review()?;
        if let Some(goal) = self.transcript.goal.as_mut() {
            goal.review_checkpoints.clear();
        }
        Ok(())
    }

    pub(in crate::studio) fn delivery_receipt(&self, variant:usize,review:&str)->Result<Value>{
        let goal=self.transcript.goal.as_ref().ok_or("没有待审查的制作任务")?;
        let id=*goal.review_checkpoints.get(variant).ok_or("未找到当前审查存档")?;
        ensure(goal.checkpoint(id).is_some_and(|c|c.milestone==goal.plan.spec.milestones.len()),"请先完成全部里程碑，再交付最终存档")?;
        let requests: Vec<_> = self.transcript.usage.iter().filter(|u| u["goal_id"]==goal.id).collect();
        let sum = |key:&str| {
            if requests.is_empty() { return None; }
            requests.iter().try_fold(0u64, |n,u| n.checked_add(u[key].as_u64()?))
        };
        Ok(json!({"goal":goal.id,"checkpoint":id,"review_id":review,"tokens":goal.tokens_used,
            "plan_version":goal.plan.version,"milestones":goal.plan.spec.milestones.len(),
            "attempts":goal.attempts.len(),"elapsed_ms":goal.elapsed_ms(),"requests":requests.len(),
            "usage":{"input":sum("input"),"output":sum("output"),"cache_read":sum("cache_read"),"cache_write":sum("cache_write")},
            "renders":goal.renders_used,"cost_usd":(!goal.cost_unknown()).then(||goal.cost_usd()),"cost_unknown":goal.cost_unknown()}))
    }

    pub fn accept_goal(&mut self, workbench: &mut Workbench, mut delivery: Option<Value>) -> Result<()> {
        if let Some(receipt) = &mut delivery {
            receipt["revision"] = workbench.project.revision.checked_add(1).ok_or("修订号已用尽")?.into();
        }
        let goal = self
            .transcript
            .goal
            .as_ref()
            .ok_or("没有可采纳的 Goal 候选")?;
        let checkpoint = *goal
            .review_checkpoints
            .get(workbench.variant)
            .ok_or("没有可采纳的 Goal 候选")?;
        let previous = goal.active;
        let label = if self.id == "default" {
            format!("采纳 Goal #{} · 存档 #{}", goal.id, checkpoint)
        } else {
            format!("采纳 Goal #{} · 存档 #{} · {}", goal.id, checkpoint, self.id)
        };
        self.change_goal(|goal| {
            goal.accept_label = Some(label.clone());
            goal.delivery = delivery;
            goal.active = Some(checkpoint);
            Ok(())
        })?;
        if let Err(error) = workbench.accept_named(label) {
            self.change_goal(|goal| {
                goal.accept_label = None;
                goal.delivery = None;
                goal.active = previous;
                Ok(())
            })?;
            return Err(error);
        }
        let goal = self.transcript.goal.as_mut().expect("已采纳 Goal");
        goal.review_checkpoints.clear();
        goal.status = GoalStatus::Accepted;
        goal.accepted_saved = workbench.autosave;
        self.record(
            Role::Result,
            format!("已采纳 Goal · 工程修订 {}", workbench.project.revision),
            None,
        );
        self.save().map_err(|error| format!(
            "已采纳到工程修订 {}，会话回执保存失败。{error}", workbench.project.revision
        ).into())
    }

    pub(crate) fn mark_plan_accepted(&mut self) {
        let version = self.pending_plan.take();
        if let Some(plan) = self
            .transcript
            .plan
            .as_mut()
            .filter(|plan| Some(plan.version) == version)
        {
            plan.status = PlanStatus::Done;
        }
    }

    pub(crate) fn reconcile_goal(&mut self, workbench: &Workbench) {
        let migrated = self.transcript.plan.as_mut().is_some_and(|p| p.migrate_audio_sources(&workbench.project));
        let updated = self.transcript.goal.as_mut().is_some_and(|g| g.plan.migrate_audio_sources(&workbench.project));
        if (migrated || updated) && self.save().is_err() {
            self.error = Some("计划来源更新未保存，下次打开时重试。".into());
        }
        let Some(goal) = self.transcript.goal.as_mut() else {
            return;
        };
        let Some(label) = &goal.accept_label else {
            return;
        };
        if goal.accepted_saved {
            return;
        }
        if workbench.has_history_label(label) {
            goal.status = GoalStatus::Accepted;
            goal.accepted_saved = true;
        } else if matches!(goal.status, GoalStatus::Accepted | GoalStatus::AwaitReview) {
            goal.status = GoalStatus::AwaitReview;
            goal.accept_label = None;
            goal.delivery = None;
            goal.error = Some("工程没有落盘的采纳记录，可以重新打开审查。".into());
        }
        if self.save().is_err() {
            self.error = Some("制作记录写入失败。".into());
        }
    }
}
