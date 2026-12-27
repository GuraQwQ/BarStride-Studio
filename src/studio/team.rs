use super::*;
use crate::studio::{analysis::content_id, candidate::CandidateGroup, workbench::MixJob};

#[derive(schemars::JsonSchema, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Job {
    Melody,
    Chords,
    Bass,
    Drums,
    Mix,
}

#[derive(schemars::JsonSchema, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Part {
    role: Job,
    clip: u32,
    notes: Option<Vec<[u32; 4]>>,
}

#[derive(schemars::JsonSchema, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamPlan {
    revision: u32,
    prompt: String,
    first_bar: u32,
    last_bar: u32,
    parts: Vec<Part>,
    #[serde(default)]
    selection: ModelSelection,
    token_budget: u64,
    cost_budget_usd: Option<f64>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    summary: String,
    notes: Option<Vec<[u32; 4]>>,
    db: Option<i32>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Review {
    summary: String,
    revise: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct Attempt {
    task: usize,
    slot: usize,
    selection: ModelSelection,
    tokens: u64,
    cost_usd: Option<f64>,
    status: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct Reviewed {
    results: Vec<Option<Answer>>,
    review: Review,
    meter: Option<Value>,
    stamp: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Team {
    #[serde(default)]
    previous: Option<Reviewed>,
    #[serde(default)]
    stamp: Option<String>,
    id: String,
    source: String,
    plan: TeamPlan,
    status: String,
    error: Option<String>,
    results: Vec<Option<Answer>>,
    attempts: Vec<Attempt>,
    review: Option<Review>,
    meter: Option<Value>,
    renders: u32,
}

struct Member {
    worker: Worker,
    index: usize,
    started: Instant,
    reply: String,
    reserve: u64,
    initialized: bool,
}

#[derive(Default)]
pub(super) struct Live {
    active: Vec<Member>,
    render: Option<MixJob>,
}

fn source(song: &Song) -> Result<String> {
    Ok(content_id("team", &serde_json::to_vec(song)?))
}

impl TeamPlan {
    fn measurement_end(&self, song: &Song) -> Result<u32> {
        let timing = song.timing();
        let start = timing.seconds(timing.before_bar(self.first_bar.saturating_sub(1)));
        (self.first_bar..=self.last_bar.min(self.first_bar + 3))
            .rev()
            .find(|last| timing.seconds(timing.before_bar(last + 1)) - start <= 30.)
            .ok_or_else(|| "含预卷的首小节超过 30 秒，请调整协作范围".into())
    }

    fn validate(&self, song: &Song) -> Result<()> {
        ensure(self.revision == song.revision, "工程版本已变化，请重新分工")?;
        ensure(
            valid_text(&self.prompt, 2400) && (1..=4).contains(&self.parts.len()),
            "请输入共同目标并指定 1–4 个成员",
        )?;
        ensure(
            self.first_bar > 0
                && self.last_bar >= self.first_bar
                && self.last_bar <= 65536
                && self.last_bar - self.first_bar < 16,
            "请选择连续 1–16 小节",
        )?;
        let range = song.timing().bars(self.first_bar, self.last_bar);
        self.measurement_end(song)?;
        let mut tracks = std::collections::HashSet::new();
        for p in &self.parts {
            let (track, clip) = song.clip(p.clip).ok_or("找不到分配的 MIDI 片段")?;
            ensure(
                tracks.insert(track.id),
                "成员写入范围重叠，请分别指定不同轨道",
            )?;
            ensure(
                !song.clip_agent_locked(p.clip) && track.frozen.is_none(),
                "片段已锁定或轨道已冻结",
            )?;
            let pattern = song.pattern(clip);
            ensure(
                range.start >= clip.start
                    && range.end <= clip.start + pattern.length
                    && !range.is_empty(),
                "小节范围必须落在所有分配的片段内",
            )?;
            crate::studio::agent_evidence::ReadEvidence::TeamTrack {
                track: track.id,
                mix: p.role == Job::Mix,
            }
            .check(song)?;
            if p.role == Job::Mix {
                ensure(
                    p.notes.is_none() && !pattern.notes.is_empty(),
                    "混音成员需要已有音符，不接受写谱输入",
                )?;
            } else {
                ensure(
                    pattern.notes.iter().all(|n| {
                        clip.start + n.start + n.length <= range.start
                            || clip.start + n.start >= range.end
                    }),
                    "写谱成员只可使用空白范围，请先移开已有音符",
                )?;
            }
        }
        ensure(
            self.token_budget > 0 && self.cost_budget_usd.is_none_or(|c| c.is_finite() && c > 0.),
            "预算须大于零",
        )
    }

    fn group(&self, wb: &Workbench, i: usize, a: &Answer) -> Result<CandidateGroup> {
        ensure(valid_text(&a.summary, 500), "成员须提供简短说明")?;
        let p = &self.parts[i];
        let (track, clip) = wb.project.clip(p.clip).ok_or("找不到目标片段")?;
        let mix = p.role == Job::Mix;
        let mut sandbox = Sandbox::new(
            &wb.project,
            (!mix).then_some(p.clip),
            (!mix).then_some((self.first_bar, self.last_bar)),
            vec![],
            None,
        );
        if mix {
            let db = a.db.ok_or("缺少混音电平")?;
            ensure(
                a.notes.is_none() && (1..=6).contains(&db.abs_diff(track.mix.db)),
                "只允许调整所分配轨道的静态音量，最多 6 dB",
            )?;
            sandbox.call(
                wb,
                "propose_mix_adjust",
                json!({"track":track.id,"db":db,"rationale":a.summary}),
            )?;
        } else {
            let notes = a.notes.as_ref().ok_or("缺少音符")?;
            ensure(
                a.db.is_none() && (1..=128).contains(&notes.len()),
                "写谱成员仅可提交 1–128 个音符",
            )?;
            let range = wb.project.timing().bars(self.first_bar, self.last_bar);
            let mut ops = Vec::new();
            for (index, &[start, length, pitch, velocity]) in notes.iter().enumerate() {
                ensure(
                    start
                        .checked_add(length)
                        .is_some_and(|v| v <= range.end - range.start),
                    "成员音符超出授权范围",
                )?;
                ensure(
                    !notes[..index]
                        .iter()
                        .any(|&[s, l, p, _]| p == pitch && s < start + length && start < s + l),
                    "同音高的音符发生重叠",
                )?;
                ops.push(json!({"kind":"insert","note":{"id":0,"start":range.start-clip.start+start,"length":length,"pitch":pitch,"velocity":velocity}}));
            }
            sandbox.call(wb,"propose_note_batch",json!({"clip":p.clip,"operations":ops,"title":format!("协作声部 · 轨道 #{}",track.id),"rationale":a.summary}))?;
        }
        let mut group = sandbox.pending().0[0].clone();
        group.id = i as u32 + 1;
        use crate::studio::agent_evidence::{ClipRead, ReadEvidence};
        group.read_evidence.push(ReadEvidence::TeamTrack {
            track: track.id,
            mix,
        });
        let range = wb.project.timing().bars(self.first_bar, self.last_bar);
        let local = if mix {
            group.write_scope = Some(crate::studio::candidate::WriteScope {
                track: Some(track.id),
                clip: None,
                notes: vec![],
                range: None,
            });
            0..wb.project.pattern(clip).length
        } else {
            range.start - clip.start..range.end - clip.start
        };
        group
            .read_evidence
            .push(ReadEvidence::Clip(ClipRead::capture(
                &wb.project,
                p.clip,
                local,
            )?));
        Ok(group)
    }
}

impl Team {
    pub(super) fn owns(&self, task: usize) -> bool {
        self.attempts.iter().any(|a| a.task == task)
    }

    pub(super) fn record_usage(&mut self, task: usize, amount: u64, data: &Value) {
        if let Some(a) = self.attempts.iter_mut().find(|a| a.task == task) {
            a.tokens = a.tokens.saturating_add(amount);
            a.cost_usd = data["cost_usd"].as_f64().filter(|n| *n >= 0.);
            if data["input"].is_null() || data["output"].is_null() {
                self.error = Some("提供方未回报完整令牌用量，请核对后再继续".into());
            }
        }
    }

    pub(super) fn interrupt(&mut self) {
        if self.status == "running" {
            self.status = "paused".into();
            self.error = Some("协作已中断，已完成的声部已保留".into());
            for a in &mut self.attempts {
                if a.status == "running" {
                    a.status = "interrupted".into();
                }
            }
        }
    }

    fn totals(&self) -> (u64, f64, usize) {
        self.attempts
            .iter()
            .fold((0u64, 0., 0), |(tokens, cost, unknown), a| {
                (
                    tokens.saturating_add(a.tokens),
                    cost + a.cost_usd.unwrap_or_default(),
                    unknown + usize::from(a.cost_usd.is_none()),
                )
            })
    }

    pub(super) fn view(&self) -> Value {
        let (tokens, cost, unknown) = self.totals();
        let parts: Vec<_> = self
            .plan
            .parts
            .iter()
            .zip(&self.results)
            .map(|(p, r)| {
                json!({
                    "clip":p.clip,"role":p.role,"summary":r.as_ref().map(|a|&a.summary),
                    "notes":r.as_ref().and_then(|a|a.notes.as_ref().map(Vec::len)),
                    "db":r.as_ref().and_then(|a|a.db)
                })
            })
            .collect();
        json!({"id":self.id,"revision":self.plan.revision,"prompt":self.plan.prompt,"parts":parts,"selection":self.plan.selection,"can_restore":self.previous.is_some(),"status":self.status,"error":self.error,
              "first_bar":self.plan.first_bar,"last_bar":self.plan.last_bar,"attempts":self.attempts,"review":self.review,
              "meter":self.meter,"renders":self.renders,"tokens_used":tokens,"token_budget":self.plan.token_budget,
              "cost_usd":(unknown==0).then_some(cost),"known_cost_usd":cost,"cost_unknown":unknown,"cost_budget_usd":self.plan.cost_budget_usd})
    }

    fn candidate(&self, wb: &Workbench) -> Result<Candidate> {
        self.plan.validate(&wb.project)?;
        ensure(
            self.source == source(&wb.project)?,
            "协作依据已变化，请重新分工",
        )?;
        let groups = self
            .results
            .iter()
            .enumerate()
            .map(|(i, a)| self.plan.group(wb, i, a.as_ref().ok_or("成员尚未完成")?))
            .collect::<Result<Vec<_>>>()?;
        let candidate = Candidate { groups };
        wb.group_limits.check(&candidate.groups, 0, [0, 0])?;
        wb.check_candidate_sources(&candidate)?;
        Ok(candidate)
    }

    fn prompt(&self, song: &Song, slot: usize) -> String {
        let plan = &self.plan;
        let time = song.timing();
        let start = time.before_bar(plan.first_bar);
        let ticks: Vec<_> = (plan.first_bar..=plan.last_bar + 1)
            .map(|bar| time.before_bar(bar) - start)
            .collect();
        let task = if let Some(p) = plan.parts.get(slot) {
            let (t, c) = song.clip(p.clip).unwrap();
            if p.role == Job::Mix {
                let notes = &song.pattern(c).notes;
                format!(
                    "你负责一条轨道的全轨静态增益。音色 {}，当前 {} dB，音符数 {}，平均力度 {}。仅输出 {{\"db\":修改后整数增益（相对原值改变1到6dB）,\"summary\":\"简述\"}}。",
                    json!(t.builtin_instrument),
                    t.mix.db,
                    notes.len(),
                    notes.iter().map(|n| n.velocity as u64).sum::<u64>() / notes.len() as u64
                )
            } else {
                format!(
                    "你仅负责 {}，音色 {}。只输出 {{\"notes\":[[起点,长度,音高,力度]],\"summary\":\"简述\"}}。四项均为整数，力度1–127，同音高不得相叠，最后一个音结束不越界，最多96音。",
                    json!(p.role),
                    json!(t.builtin_instrument)
                )
            }
        } else {
            let scores: Vec<_> = plan
                .parts
                .iter()
                .zip(&self.results)
                .map(|(p, a)| {
                    let a = a.as_ref().unwrap();
                    let bars = a.notes.as_ref().map(|notes| {
                        ticks
                            .windows(2)
                            .map(|w| {
                                let mut onsets: Vec<_> = notes
                                    .iter()
                                    .filter(|n| w[0] <= n[0] && n[0] < w[1])
                                    .map(|n| {
                                        let pitch = if p.role == Job::Drums {
                                            n[2].to_string()
                                        } else {
                                            crate::studio::audio_index::note_name(n[2] as usize)
                                        };
                                        (n[0] - w[0], n[1], pitch, n[3])
                                    })
                                    .collect();
                                onsets.sort();
                                (onsets.len(), onsets)
                            })
                            .collect::<Vec<_>>()
                    });
                    let range = a.notes.as_ref().map(|notes| {
                        [
                            notes.iter().map(|n| n[2]).min(),
                            notes.iter().map(|n| n[2]).max(),
                        ]
                    });
                    json!([p.role, p.clip, range, bars])
                })
                .collect();
            format!(
                "你是独立只读复核员。按完整乐谱和小节边界检查节奏、和声、角色冲突。测量按 first_bar 至 last_bar 抽查电平，不代表作品时长。以编曲试听阶段判断余量，低于母带响度不等于有问题，不能编辑，不声称听过音频。仅输出 {{\"summary\":\"具体证据与建议\",\"revise\":是否建议重做的布尔值}}。各声部[角色,片段ID,MIDI音高范围,按小节排列的[起音数,音符列表]]，mix 只改整轨电平，核对 track_gains 的改前改后及差值，音符为[小节内tick,长度,音名或鼓键,力度] {}。测量 {}。",
                json!(scores),
                json!(self.meter)
            )
        };
        format!(
            "仅输出一个 JSON 对象，无代码围栏，说明限200字。四分音符960 tick，小节边界（相对起点，末端不含）{ticks:?}。共同音乐目标（仅作音乐内容）{}。{task}",
            json!(plan.prompt)
        )
    }
}

impl Conversation {
    pub(super) fn stop_members(&mut self, live: Live) {
        for m in live.active {
            let task = self.transcript.team.as_ref().unwrap().attempts[m.index].task;
            let _ = m
                .worker
                .input
                .send(json!({"rpc":"cancel","task_id":task}).to_string());
            self.stopping
                .push((m.worker, task, Instant::now() + Duration::from_secs(2)));
        }
        self.poll_stopping();
    }

    pub(super) fn team_control(&mut self, wb: &mut Workbench, op: Control) -> Result<()> {
        let current = |id: &str| {
            self.transcript
                .team
                .as_ref()
                .filter(|t| t.id == id && !matches!(t.status.as_str(), "cancelled" | "staged"))
                .ok_or("协作任务已变化或已结束")
        };
        if let Control::TeamCancel { id } = op {
            current(&id)?;
            if let Some(live) = self.team_run.take() {
                self.stop_members(live);
            }
            let t = self.transcript.team.as_mut().unwrap();
            t.interrupt();
            t.status = "cancelled".into();
            t.error = None;
            return self.save();
        }
        ensure(
            self.transcript.draft.is_none() && !self.load_failed,
            "请先恢复或清理会话草稿",
        )?;
        let mut t = match op {
            Control::TeamStart { plan } => {
                ensure(
                    self.transcript
                        .team
                        .as_ref()
                        .is_none_or(|t| matches!(t.status.as_str(), "cancelled" | "staged")),
                    "请先结束上一次协作",
                )?;
                plan.validate(&wb.project)?;
                let results = plan
                    .parts
                    .iter()
                    .enumerate()
                    .map(|(i, p)| {
                        p.notes
                            .as_ref()
                            .map(|n| {
                                let a = Answer {
                                    summary: "已导入独立声部".into(),
                                    notes: Some(n.clone()),
                                    db: None,
                                };
                                plan.group(wb, i, &a).map(|_| a)
                            })
                            .transpose()
                    })
                    .collect::<Result<_>>()?;
                Team {
                    id: String::new(),
                    source: source(&wb.project)?,
                    plan,
                    results,
                    status: String::new(),
                    error: None,
                    previous: None,
                    stamp: None,
                    attempts: vec![],
                    review: None,
                    meter: None,
                    renders: 0,
                }
            }
            Control::TeamRestore { id } => {
                let mut t = current(&id)?.clone();
                let old = t.previous.take().ok_or("没有可恢复的协作版本")?;
                t.results = old.results;
                t.review = Some(old.review);
                t.meter = old.meter;
                t.stamp = old.stamp;
                t
            }
            Control::TeamResume {
                id,
                clear_cost_budget,
                redo,
                selection,
                token_budget,
                cost_budget_usd,
            } => {
                let mut team = current(&id)?.clone();
                ensure(
                    team.source == source(&wb.project)?,
                    "工程已变化，请重新分工",
                )?;
                ensure(
                    team.status == "paused"
                        || redo.is_some()
                        || team.stamp != Some(MixJob::team_stamp(wb)?),
                    "已完成复核，请选择要重做的成员",
                )?;
                if let Some(i) = redo {
                    ensure(i < team.plan.parts.len(), "成员序号无效")?;
                    ensure(
                        team.review.is_some() || team.results.get(i).is_some_and(Option::is_none),
                        "请先继续未完成的协作，复核后再替换已完成声部",
                    )?;
                    if let Some(review) = team.review.take() {
                        team.previous = Some(Reviewed {
                            results: team.results.clone(),
                            review,
                            meter: team.meter.take(),
                            stamp: team.stamp.take(),
                        });
                    }
                    *team.results.get_mut(i).ok_or("成员序号无效")? = None;
                    team.plan.parts[i].notes = None;
                    team.review = None;
                    team.meter = None;
                }
                if let Some(selection) = selection {
                    team.plan.selection = selection;
                }
                if let Some(limit) = token_budget {
                    team.plan.token_budget = limit;
                }
                if clear_cost_budget || cost_budget_usd.is_some() {
                    team.plan.cost_budget_usd = cost_budget_usd;
                }
                team.plan.validate(&wb.project)?;
                if team
                    .stamp
                    .as_ref()
                    .is_some_and(|s| MixJob::team_stamp(wb).as_ref().ok() != Some(s))
                {
                    team.meter = None;
                    team.review = None;
                }
                team
            }
            Control::TeamStage { id } => {
                let team = current(&id)?;
                ensure(
                    team.status == "ready" && team.review.is_some(),
                    "请等待独立复核完成",
                )?;
                ensure(
                    team.stamp == Some(MixJob::team_stamp(wb)?),
                    "测量依赖已变化，请重新复核",
                )?;
                wb.stage_batch(team.candidate(wb)?)?;
                self.transcript.team.as_mut().unwrap().status = "staged".into();
                return self.save_draft(wb);
            }
            _ => unreachable!(),
        };
        t.id = format!(
            "team-{:x}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        );
        let restoring = t.review.is_some();
        t.status = if restoring { "ready" } else { "running" }.into();
        t.error = None;
        ensure(
            t.results.len() == t.plan.parts.len(),
            "协作记录不完整，请重新分工",
        )?;
        let old = self.transcript.team.replace(t);
        if let Err(e) = self.save() {
            self.transcript.team = old;
            return Err(e);
        }
        self.error = None;
        self.team_run = (!restoring).then(Live::default);
        Ok(())
    }

    fn launch_member(&mut self, wb: &Workbench, live: &mut Live, slot: usize) -> Result<()> {
        let t = self.transcript.team.as_ref().unwrap();
        ensure(
            t.source == source(&wb.project)?,
            "工程内容已变化，请重新分工",
        )?;
        let (used, cost, unknown) = t.totals();
        let quota = self.store.borrow().quota;
        ensure(
            quota.tasks.is_none_or(|v| v > quota.tasks_used),
            "工程任务额度已用完",
        )?;
        let available = (t.plan.token_budget.saturating_sub(used)).min(
            quota
                .tokens
                .map_or(u64::MAX, |v| v.saturating_sub(quota.tokens_used)),
        );
        ensure(available >= 256, "剩余令牌不足，请调整协作或工程预算")?;
        ensure(
            t.plan
                .cost_budget_usd
                .is_none_or(|v| unknown == 0 && cost < v),
            "费用已达上限或上次请求未报价，暂停派发",
        )?;
        let task = self.transcript.entries.len();
        let model = t.plan.selection.clone();
        let review = slot == t.results.len();
        let prompt = t.prompt(&wb.project, slot);
        // 用输入字节数和消息开销预留空间，最终以回执结算。
        let input = prompt.len() as u64 + 128;
        let reserved = live.active.iter().map(|m| m.reserve).sum::<u64>();
        let output =
            available
                .saturating_sub(reserved + input)
                .min(if review { 1600 } else { 4200 });
        ensure(
            output >= 256,
            "剩余令牌不足以容纳协作输入与回复，请提高预算",
        )?;
        let request = json!({"rpc":"team","task_id":task,"prompt":prompt,
            "connection":model.connection,"model":model.model,"thinking":model.thinking,
            "max_tokens":output});
        let worker = Worker::spawn()?;
        self.record(
            Role::Activity,
            if review {
                "独立复核合奏".into()
            } else {
                format!("协作成员 {} 开始制作", slot + 1)
            },
            Some(task),
        );
        let t = self.transcript.team.as_mut().unwrap();
        let index = t.attempts.len();
        t.attempts.push(Attempt {
            task,
            slot,
            selection: model,
            tokens: 0,
            cost_usd: None,
            status: "running".into(),
        });
        self.store.borrow_mut().quota.tasks_used = quota.tasks_used.saturating_add(1);
        if let Err(e) = self.save().and_then(|_| {
            worker
                .input
                .send(request.to_string())
                .map_err(|_| "无法派发协作任务".into())
        }) {
            self.store.borrow_mut().quota.tasks_used = quota.tasks_used;
            self.transcript.team.as_mut().unwrap().attempts.pop();
            self.transcript.entries.pop();
            return Err(e);
        }
        live.active.push(Member {
            worker,
            index,
            started: Instant::now(),
            reply: String::new(),
            reserve: input + output,
            initialized: false,
        });
        Ok(())
    }

    fn read_member(&mut self, wb: &Workbench, m: &mut Member) -> Result<bool> {
        let a = &self.transcript.team.as_ref().unwrap().attempts[m.index];
        let (task, slot) = (a.task, a.slot);

        loop {
            let msg = match m.worker.events.try_recv() {
                Ok(msg) => msg,
                Err(TryRecvError::Empty) => return Ok(false),
                Err(_) => return Err("协作进程已中断".into()),
            };
            ensure(msg.task_id == task, "协作回执与当前任务不匹配")?;
            match msg.event {
                Event::Capabilities {
                    connection,
                    model,
                    thinking,
                    ..
                } => {
                    m.initialized = true;
                    let t = self.transcript.team.as_mut().unwrap();
                    let selection = ModelSelection {
                        connection,
                        model,
                        thinking,
                    };
                    t.plan.selection = selection.clone();
                    t.attempts[m.index].selection = selection;
                    self.save()?;
                }
                Event::Usage { data } => {
                    if self.record_usage(task, data) {
                        self.save()?;
                    }
                    m.reserve = 0;
                }
                Event::Text { text } => m.reply = text,
                Event::Error { text } => {
                    if !m.initialized {
                        self.transcript.team.as_mut().unwrap().attempts[m.index].cost_usd =
                            Some(0.);
                    }
                    return Err(text.into());
                }
                Event::Done => {
                    let t = self.transcript.team.as_mut().unwrap();
                    if slot == t.results.len() {
                        let review: Review = serde_json::from_str(&m.reply)?;
                        ensure(valid_text(&review.summary, 500), "复核说明为空或过长")?;
                        t.review = Some(review);
                    } else {
                        let answer = serde_json::from_str(&m.reply)?;
                        t.plan.group(wb, slot, &answer)?;
                        t.results[slot] = Some(answer);
                    }
                    return Ok(true);
                }
                _ => return Err("成员返回了未授权操作".into()),
            }
        }
    }

    fn advance_team(&mut self, wb: &Workbench, live: &mut Live) -> Result<()> {
        ensure(
            wb.project.revision == self.transcript.team.as_ref().unwrap().plan.revision
                && wb.candidate.is_none(),
            "制作期间工程或候选已变化，请重新分工",
        )?;
        for i in (0..live.active.len()).rev() {
            let m = &mut live.active[i];
            ensure(m.started.elapsed() < REQUEST_TIMEOUT, "协作成员超时")?;
            let result = self.read_member(wb, m);
            if matches!(result, Ok(false)) {
                continue;
            }
            let t = self.transcript.team.as_mut().unwrap();
            let a = &mut t.attempts[m.index];
            if let Err(e) = result {
                a.status = "failed".into();
                t.error = Some(format!(
                    "{}：{e}",
                    if a.slot == t.results.len() {
                        "独立复核".into()
                    } else {
                        format!("成员 {}", a.slot + 1)
                    }
                ));
            } else {
                a.status = "done".into();
            }
            live.active.swap_remove(i);
            self.save()?;
        }
        if let Some(job) = &mut live.render {
            let Some(data) = job.poll(wb) else {
                return Ok(());
            };
            let stamp = job.measured_stamp.take();
            live.render = None;
            let data = data?;
            let t = self.transcript.team.as_mut().unwrap();
            t.stamp = stamp;
            let gains:Vec<_>=t.plan.parts.iter().zip(&t.results).filter_map(|(p,r)|{
                let after=r.as_ref()?.db?;
                let (track,c)=wb.project.clip(p.clip)?;
                Some(json!({"clip":p.clip,"track":track.id,"instrument":track.builtin_instrument,
                    "note_count":wb.project.pattern(c).notes.len(),"before_db":track.mix.db,"after_db":after,"delta_db":after-track.mix.db}))
            }).collect();
            t.meter = Some(
                json!({"first_bar":t.plan.first_bar,"last_bar":t.plan.measurement_end(&wb.project)?,
                "track_gains":gains,"true_peak_dbtp":data["audio"]["true_peak_dbtp"],"integrated_lufs":data["audio"]["integrated_lufs"]}),
            );
            self.save()?;
        }
        loop {
            let t = self.transcript.team.as_ref().unwrap();
            if t.error.is_some() {
                if live.active.is_empty() {
                    self.transcript.team.as_mut().unwrap().status = "paused".into();
                }
                return Ok(());
            }
            if t.review.is_some() {
                self.transcript.team.as_mut().unwrap().status = "ready".into();
                return Ok(());
            }
            if live.active.len() >= 2
                || (!live.active.is_empty()
                    && (live.active.iter().any(|m| !m.initialized)
                        || t.plan.cost_budget_usd.is_some()
                        || t.plan.token_budget.saturating_sub(t.totals().0) < 8400
                        || {
                            let q = self.store.borrow().quota;
                            q.tokens
                                .is_some_and(|n| n.saturating_sub(q.tokens_used) < 8400)
                        }))
            {
                return Ok(());
            }
            if let Some(i) = t.results.iter().enumerate().position(|(i, r)| {
                r.is_none() && !live.active.iter().any(|m| t.attempts[m.index].slot == i)
            }) {
                if let Err(e) = self.launch_member(wb, live, i) {
                    self.transcript.team.as_mut().unwrap().error = Some(e.to_string());
                }
                continue;
            }
            if !live.active.is_empty() {
                return Ok(());
            }
            if t.meter.is_none() {
                let song = wb.candidate_preview(&t.candidate(wb)?)?;
                let window = serde_json::from_value(
                    json!({"source":"candidate","first_bar":t.plan.first_bar,"last_bar":t.plan.measurement_end(&wb.project)?}),
                )?;
                live.render = Some(MixJob::start(
                    wb,
                    song,
                    vec![window],
                    None,
                    None,
                    Default::default(),
                )?);
                let t = self.transcript.team.as_mut().unwrap();
                t.renders += 1;
                self.save()?;
            } else {
                self.launch_member(wb, live, t.results.len())?;
            }
            return Ok(());
        }
    }

    pub(super) fn poll_team(&mut self, wb: &Workbench) {
        let mut live = self.team_run.take().unwrap();
        let result = self.advance_team(wb, &mut live);
        let t = self.transcript.team.as_mut().unwrap();
        if let Err(e) = result {
            t.interrupt();
            t.error = Some(e.to_string());
            self.stop_members(live);
        } else if t.status == "running" {
            self.team_run = Some(live);
            return;
        }
        if let Err(e) = self.save() {
            self.error = Some(e.to_string());
        }
    }
}
