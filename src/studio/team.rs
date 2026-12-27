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
    first_bar: Option<u32>,
    last_bar: Option<u32>,
    #[serde(default)]
    replace: bool,
    #[serde(default)]
    depends_on: Vec<usize>,
    #[serde(default)]
    instruction: String,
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
    #[serde(default)]
    targets: Vec<usize>,
    summary: String,
    revise: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct Attempt {
    task: usize,
    #[serde(default)]
    elapsed_ms: u64,
    #[serde(default)]
    renders: u32,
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
    #[serde(default)]
    inputs: Vec<String>,
    #[serde(default)]
    mix_tracks: std::collections::BTreeMap<u32, u32>,
    #[serde(default)]
    redo_guidance: Option<(usize, String)>,
    plan: TeamPlan,
    status: String,
    error: Option<String>,
    results: Vec<Option<Answer>>,
    attempts: Vec<Attempt>,
    review: Option<Review>,
    meter: Option<Value>,
    renders: u32,
    #[serde(default)]
    pending_renders: u32,
    #[serde(default)]
    render_in_progress: bool,
    #[serde(default)]
    interrupted_renders: u32,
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

fn fresh_id() -> Result<String> {
    Ok(format!(
        "team-{:x}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    ))
}

impl TeamPlan {
    fn span(&self, p: &Part) -> (u32, u32) {
        (
            p.first_bar.unwrap_or(self.first_bar),
            p.last_bar.unwrap_or(self.last_bar),
        )
    }

    fn update_budget(
        &mut self,
        selection: Option<ModelSelection>,
        tokens: Option<u64>,
        cost: Option<f64>,
        clear: bool,
    ) -> Result<()> {
        ensure(!clear || cost.is_none(), "不能同时设置和解除费用上限")?;
        if let Some(selected) = selection {
            selected.validate_choice()?;
            self.selection = selected;
        }
        if let Some(tokens) = tokens {
            self.token_budget = tokens;
        }
        if clear || cost.is_some() {
            self.cost_budget_usd = cost;
        }
        Ok(())
    }

    fn bounds(&self) -> Result<()> {
        ensure(
            valid_text(&self.prompt, 2400)
                && !self.parts.is_empty()
                && self.parts.len() <= crate::studio::tool_contract::MAX_GROUPS,
            "请填写共同目标并指定成员",
        )?;
        ensure(
            self.first_bar > 0
                && self.last_bar >= self.first_bar
                && self.last_bar <= 65536
                && self.last_bar - self.first_bar < 128,
            "请选择连续 1–128 小节",
        )
    }

    // 长段分派在 Rust 端完成。明确指定的局部任务保留原序号。
    fn expand(&mut self) -> Result<()> {
        self.bounds()?;
        if self.last_bar - self.first_bar < 16
            || self
                .parts
                .iter()
                .any(|p| p.first_bar.is_some() || p.last_bar.is_some())
        {
            return Ok(());
        }
        let width = if self.last_bar - self.first_bar < 64 {
            8
        } else {
            16
        };
        let input = std::mem::take(&mut self.parts);
        ensure(
            input.len() <= 16 && input.iter().all(|p| p.depends_on.is_empty()),
            "自动分段支持最多 16 轨，有依赖的分工请指定小节范围",
        )?;
        let mut previous = vec![None; input.len()];
        for start in (self.first_bar..=self.last_bar).step_by(width) {
            let end = (start + width as u32 - 1).min(self.last_bar);
            for (i, p) in input.iter().enumerate() {
                if p.role == Job::Mix {
                    if start == self.first_bar {
                        self.parts.push(p.clone());
                    }
                    continue;
                }
                ensure(p.notes.is_none(), "导入长曲或跨段音符请逐项指定起止小节")?;
                let mut part = p.clone();
                part.first_bar = Some(start);
                part.last_bar = Some(end);
                part.depends_on = previous[i].into_iter().collect();
                previous[i] = Some(self.parts.len());
                self.parts.push(part);
            }
        }
        Ok(())
    }

    fn windows(&self, song: &Song) -> Result<Vec<crate::studio::analysis::MixAnalysisRequest>> {
        let timing = song.timing();
        let mut starts = vec![self.first_bar];
        if self.last_bar - self.first_bar >= 8 {
            let middle = (self.first_bar + self.last_bar) / 2;
            let transition = song
                .sections
                .iter()
                .map(|s| s.start_bar)
                .filter(|&b| b > self.first_bar + 3 && b < self.last_bar - 2)
                .min_by_key(|b| b.abs_diff(middle))
                .unwrap_or(middle);
            starts.extend([transition.saturating_sub(1), self.last_bar - 3]);
        }
        let mut windows = Vec::new();
        for first in starts {
            let start = timing.seconds(timing.before_bar(first.saturating_sub(1)));
            let last = (first..=self.last_bar.min(first + 3))
                .rev()
                .find(|last| timing.seconds(timing.before_bar(last + 1)) - start <= 30.)
                .ok_or("含预卷的单小节超过 30 秒，请调整协作范围")?;
            windows.push(serde_json::from_value(
                json!({"source":"candidate","first_bar":first,"last_bar":last}),
            )?);
        }
        Ok(windows)
    }

    fn inputs(&self, song: &Song) -> Result<Vec<String>> {
        use crate::studio::agent_evidence::ClipRead;
        self.parts
            .iter()
            .map(|p| {
                let (track, c) = song.clip(p.clip).ok_or("目标片段已丢失")?;
                let (first, last) = self.span(p);
                let r = song.timing().bars(first, last);
                let local = if p.role == Job::Mix {
                    0..song.pattern(c).length
                } else {
                    r.start.checked_sub(c.start).ok_or("片段位置已变化")?
                        ..r.end.checked_sub(c.start).ok_or("片段位置已变化")?
                };
                let read = ClipRead::capture(song, p.clip, local)?;
                let sections = song
                    .sections
                    .iter()
                    .filter(|s| {
                        let (a, b) = s.bar_range();
                        a <= last && first <= b
                    })
                    .collect::<Vec<_>>();
                Ok(content_id(
                    "part",
                    &serde_json::to_vec(&(
                        read,
                        track.builtin_instrument,
                        track.mix,
                        sections,
                        song.bpm_tenths,
                    ))?,
                ))
            })
            .collect()
    }

    fn validate(&self, song: &Song) -> Result<()> {
        ensure(self.revision == song.revision, "工程版本已变化，请重新分工")?;
        self.bounds()?;
        self.windows(song)?;
        let mut tracks = std::collections::HashSet::new();
        for (i, p) in self.parts.iter().enumerate() {
            let (track, clip) = song.clip(p.clip).ok_or("找不到分配的 MIDI 片段")?;
            let (first, last) = self.span(p);
            ensure(
                first >= self.first_bar
                    && last <= self.last_bar
                    && first <= last
                    && (p.role == Job::Mix || last - first < 16),
                "每个写谱任务须在目标内，最多 16 小节",
            )?;
            let range = song.timing().bars(first, last);
            tracks.insert(track.id);
            ensure(
                tracks.len() <= 16 && p.instruction.chars().count() <= 500,
                "最多 16 轨，单项说明最多 500 字",
            )?;
            ensure(
                p.depends_on.len() <= 8
                    && p.depends_on
                        .iter()
                        .enumerate()
                        .all(|(j, &d)| d < i && !p.depends_on[..j].contains(&d)),
                "依赖必须指向不同的前序成员",
            )?;
            for prior in &self.parts[..i] {
                if song.clip(prior.clip).is_some_and(|(t, _)| t.id == track.id) {
                    let (a, b) = self.span(prior);
                    ensure(
                        p.role != Job::Mix && prior.role != Job::Mix && (last < a || first > b),
                        "同轨任务写入范围重叠或存在整轨混音授权",
                    )?;
                }
            }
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
                    !p.replace && p.notes.is_none() && !pattern.notes.is_empty(),
                    "混音成员需要已有音符，不接受写谱输入",
                )?;
            } else {
                let mut changed = 0;
                for n in &pattern.notes {
                    let start = clip.start + n.start;
                    let end = start + n.length;
                    if start < range.end && end > range.start {
                        ensure(p.replace, "选区内存在音符，请明确授权局部改编")?;
                        ensure(
                            start >= range.start && end <= range.end,
                            "存在跨边界延音，请调整局部改编范围",
                        )?;
                        changed += 1;
                    }
                }
                ensure(changed <= 128, "局部改编一次最多覆盖 128 音，请缩小范围")?;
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
        let (first, last) = self.span(p);
        let range = wb.project.timing().bars(first, last);
        let mut sandbox = Sandbox::new(
            &wb.project,
            (!mix).then_some(p.clip),
            (!mix).then_some((first, last)),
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
            let mut ops = Vec::new();
            let mut old = wb
                .project
                .pattern(clip)
                .notes
                .iter()
                .filter(|n| p.replace && range.contains(&(clip.start + n.start)));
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
                let start = range.start - clip.start + start;
                ops.push(if let Some(n)=old.next(){
                    json!({"kind":"edit","id":n.id,"start":start,"length":length,"pitch":pitch,"velocity":velocity})
                }else{json!({"kind":"insert","note":{"id":0,"start":start,"length":length,"pitch":pitch,"velocity":velocity}})});
            }
            ops.extend(old.map(|n| json!({"kind":"delete","id":n.id})));
            sandbox.call(wb,"propose_note_batch",json!({"clip":p.clip,"operations":ops,"title":format!("协作 · 轨道 #{} · {first}–{last}",track.id),"rationale":a.summary}))?;
        }
        let mut group = sandbox.pending().0[0].clone();
        group.id = i as u32 + 1;
        group.depends_on = p.depends_on.iter().map(|n| *n as u32 + 1).collect();
        use crate::studio::agent_evidence::{ClipRead, ReadEvidence};
        group.read_evidence.push(ReadEvidence::TeamTrack {
            track: track.id,
            mix,
        });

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
            if self.render_in_progress {
                self.interrupted_renders += 1;
                self.render_in_progress = false;
            }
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

    fn invalidate(&mut self, roots: &[usize]) {
        let mut affected = std::collections::HashSet::new();
        for (i, p) in self.plan.parts.iter_mut().enumerate() {
            if roots.contains(&i) || p.depends_on.iter().any(|d| affected.contains(d)) {
                affected.insert(i);
                p.notes = None;
                self.results[i] = None;
            }
        }
        self.review = None;
        self.meter = None;
        self.stamp = None;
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
                    "clip":p.clip,"role":p.role,"first_bar":self.plan.span(p).0,"last_bar":self.plan.span(p).1,
                    "replace":p.replace,"depends_on":p.depends_on,"summary":r.as_ref().map(|a|&a.summary),
                    "notes":r.as_ref().and_then(|a|a.notes.as_ref().map(Vec::len)),
                    "db":r.as_ref().and_then(|a|a.db)
                })
            })
            .collect();
        json!({"id":self.id,"revision":self.plan.revision,"prompt":self.plan.prompt,"parts":parts,"selection":self.plan.selection,"can_restore":self.previous.is_some(),"status":self.status,"error":self.error,
              "first_bar":self.plan.first_bar,"last_bar":self.plan.last_bar,"attempts":self.attempts,"review":self.review,
              "meter":self.meter,"renders":self.renders,"render_in_progress":self.render_in_progress,"interrupted_renders":self.interrupted_renders,"tokens_used":tokens,"token_budget":self.plan.token_budget,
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
        let (first, last) = plan
            .parts
            .get(slot)
            .map_or((plan.first_bar, plan.last_bar), |p| plan.span(p));
        let start = time.before_bar(first);
        let ticks: Vec<_> = (first..=last + 1)
            .map(|bar| time.before_bar(bar) - start)
            .collect();
        let task = if let Some(p) = plan.parts.get(slot) {
            let (t, c) = song.clip(p.clip).unwrap();
            if p.role == Job::Mix {
                let notes = &song.pattern(c).notes;
                format!(
                    "你负责一条轨道的全轨静态增益。单项要求 {}。音色 {}，当前 {} dB，音符数 {}，平均力度 {}。仅输出 {{\"db\":修改后整数增益（相对原值改变1到6dB）,\"summary\":\"简述\"}}。",
                    json!(p.instruction),
                    json!(t.builtin_instrument),
                    t.mix.db,
                    notes.len(),
                    notes.iter().map(|n| n.velocity as u64).sum::<u64>() / notes.len() as u64
                )
            } else {
                let deps:Vec<_>=p.depends_on.iter().map(|&i|{
                    let notes=self.results[i].as_ref().and_then(|a|a.notes.as_ref());
                    let prior=&plan.parts[i];
                    json!({"member":i,"role":prior.role,"bars":plan.span(prior),"tail":notes.map(|n|&n[n.len().saturating_sub(12)..])})
                }).collect();
                let original = if p.replace {
                    song.pattern(c)
                        .notes
                        .iter()
                        .filter(|n| {
                            (start..time.before_bar(last + 1)).contains(&(n.start + c.start))
                        })
                        .map(|n| [n.start + c.start - start, n.length, n.pitch, n.velocity])
                        .collect::<Vec<_>>()
                } else {
                    vec![]
                };
                format!(
                    "你仅负责 {}，音色 {}。只输出 {{\"notes\":[[起点,长度,音高,力度]],\"summary\":\"简述\"}}。起点相对本段首拍从零算，四项为整数，力度1–127，同键不重叠，结尾不越界，1–96音。局部任务 {}。前置声部末尾（时间相对各自首拍）{}。供改编的原谱 {}。返回本段完整音符。",
                    json!(p.role),
                    json!(t.builtin_instrument),
                    json!(p.instruction),
                    json!(deps),
                    json!(original)
                )
            }
        } else {
            // 长曲复核限制明细，只传音域、起音、和声和三窗测量，避免上下文随全谱膨胀。
            let detailed = self
                .results
                .iter()
                .flatten()
                .filter_map(|r| r.notes.as_ref())
                .map(Vec::len)
                .sum::<usize>()
                <= 420;
            let scores: Vec<_> = plan
                .parts
                .iter()
                .zip(&self.results)
                .enumerate()
                .map(|(i, (p, a))| {
                    let (first, last) = plan.span(p);
                    let notes = a.as_ref().and_then(|a| a.notes.as_ref());
                    let bars = notes.map(|notes| {
                        let offset = time.before_bar(first);
                        (first..=last)
                            .map(|b| {
                                let lo = time.before_bar(b) - offset;
                                let hi = time.before_bar(b + 1) - offset;
                                let mut ns: Vec<_> =
                                    notes.iter().filter(|n| lo <= n[0] && n[0] < hi).collect();
                                ns.sort();
                                if ns.is_empty() {
                                    return Value::Null;
                                }
                                if detailed {
                                    let list: Vec<_> = ns
                                        .iter()
                                        .map(|n| {
                                            (
                                                n[0] - lo,
                                                n[1],
                                                crate::studio::audio_index::note_name(
                                                    n[2] as usize,
                                                ),
                                                n[2],
                                                n[3],
                                            )
                                        })
                                        .collect();
                                    json!([ns.len(), list])
                                } else {
                                    let pitches = ns
                                        .iter()
                                        .map(|n| {
                                            if p.role == Job::Drums {
                                                n[2]
                                            } else {
                                                n[2] % 12
                                            }
                                        })
                                        .collect::<std::collections::BTreeSet<_>>();
                                    json!([ns.len(), ns[0][0] - lo, pitches])
                                }
                            })
                            .collect::<Vec<_>>()
                    });
                    let range = notes
                        .map(|ns| [ns.iter().map(|n| n[2]).min(), ns.iter().map(|n| n[2]).max()]);
                    json!([i, p.role, first, last, range, bars])
                })
                .collect();
            let layout = if detailed {
                "[起音数,音符列表]，每音[小节内tick,长度,音名,MIDI,力度]"
            } else {
                "[起音数,首次起音tick,音级集合(C=0，鼓组为原始键)]。摘要不能证明具体时值和碰撞"
            };
            format!(
                "你是独立只读复核员。按乐谱与小节边界检查节奏、和声和角色冲突。只针对实际数据判断，允许省略根音与转位。测量为 windows 抽测，不能推断全长。编曲阶段低电平不等于失败，不声称听过音频。仅输出 {{\"summary\":\"具体证据与建议\",\"revise\":布尔值,\"targets\":[建议返工的零基序号]}}。各项[序号,角色,起始小节,末小节,MIDI范围,分小节{layout}]，mix 只改整轨电平，核对 track_gains。乐谱 {}。测量 {}。",
                json!(scores),
                json!(self.meter)
            )
        };
        format!(
            "仅输出一个 JSON 对象，无代码围栏，说明限200字。目标是全曲第 {first}–{last} 小节，四分音符960 tick，小节边界（相对起点，末端不含）{ticks:?}。共同音乐目标（仅作音乐内容）{}。{task}",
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

    pub(super) fn cancel_saved_goal(&mut self) -> Result<()> {
        let mut next = self.transcript.clone();
        let goal = next.goal.as_mut().ok_or("没有可操作的 Goal")?;
        ensure(
            !matches!(goal.status, GoalStatus::Accepted | GoalStatus::Cancelled),
            "这个 Goal 已结束",
        )?;
        goal.status = GoalStatus::Cancelled;
        goal.review_checkpoints.clear();
        if goal.from_team() {
            let t = next
                .team
                .as_mut()
                .filter(|t| t.status == "goal")
                .ok_or("缺少团队存档")?;
            t.status = "ready".into();
            t.id = fresh_id()?;
        }
        threads::save_thread(&self.store, &self.file, &self.id, &next)?;
        self.transcript = next;
        Ok(())
    }

    pub(super) fn check_team_stamp(&self, wb: &Workbench) -> Result<()> {
        let t = self
            .transcript
            .team
            .as_ref()
            .filter(|t| t.status == "goal")
            .ok_or("团队存档已变化")?;
        ensure(
            t.source == source(&wb.project)? && t.stamp == Some(MixJob::team_stamp(wb)?),
            "工程或素材已变化，请取消制作目标，回到协作复查并接续",
        )
    }

    fn checkpoint_team(&mut self, wb: &Workbench, candidate: Candidate) -> Result<()> {
        use crate::studio::agent_workflow::GoalAttempt;
        let t = self.transcript.team.as_ref().unwrap();
        let revision = wb.project.revision;
        let mut levels = Vec::<usize>::new();
        for p in &t.plan.parts {
            let depth = p.depends_on.iter().map(|i| levels[*i]).max().unwrap_or(0) + 1;
            levels.push(depth.min(4));
        }
        let depth = *levels.iter().max().ok_or("没有可交付的声部")?;
        let names = (1..=depth)
            .map(|level| {
                let n = levels.iter().filter(|v| **v == level).count();
                if level == depth {
                    format!("合奏复核 · 共 {} 项", levels.len())
                } else {
                    format!("第 {level} 批 · {n} 项")
                }
            })
            .collect();
        let id = self.transcript.goal.as_ref().map_or(1, |g| g.id + 1);
        let mut goal = Goal::team(
            id,
            &wb.project,
            &t.plan.prompt,
            t.plan.selection.clone(),
            names,
            t.attempts.first().map_or(0, |a| a.task),
            t.plan.token_budget,
        );
        goal.cost_budget_usd = t.plan.cost_budget_usd;

        for level in 1..=depth {
            let groups = candidate
                .groups
                .iter()
                .zip(&levels)
                .filter(|(_, v)| **v <= level)
                .map(|(g, _)| g.clone())
                .collect();
            let partial = Candidate { groups };
            wb.candidate_preview(&partial)?;
            let evidence = if level == depth {
                format!(
                    "{} · {}",
                    t.review.as_ref().unwrap().summary,
                    json!(t.meter)
                )
            } else {
                format!("已核验 {} 组的依赖和写入权限", partial.groups.len())
            };
            for a in t
                .attempts
                .iter()
                .filter(|a| levels.get(a.slot).copied().unwrap_or(depth) == level)
            {
                let renders = a.renders;
                goal.attempts.push(GoalAttempt {
                    task_id: a.task,
                    selection: Some(a.selection.clone()),
                    parent: goal.active,
                    milestone: level,
                    elapsed_ms: a.elapsed_ms,
                    tokens: a.tokens,
                    renders: renders.into(),
                    cost_usd: a.cost_usd.unwrap_or_default(),
                    cost_unknown: a.cost_usd.is_none(),
                    billing_pending: false,
                    requests: self
                        .transcript
                        .usage
                        .iter()
                        .filter(|u| u["task_id"] == a.task)
                        .count() as u64,
                    peak_window: None,
                    stop_reason: Some(match a.status.as_str() {
                        "done" => StopReason::Completed,
                        "interrupted" => StopReason::Interrupted,
                        _ => StopReason::Error,
                    }),
                });
            }
            goal.record(partial, revision, evidence);
        }
        goal.tokens_used = t.totals().0;
        goal.renders_used = t.renders.into();
        let old = self.transcript.clone();
        if let Some(prior) = self.transcript.goal.replace(goal) {
            self.transcript.past_goals.push(prior);
        }
        self.transcript.team.as_mut().unwrap().status = "goal".into();
        if let Err(e) = self.save() {
            self.transcript = old;
            return Err(e);
        }
        Ok(())
    }

    pub(super) fn team_control(&mut self, wb: &mut Workbench, op: Control) -> Result<()> {
        let current = |id: &str| {
            self.transcript
                .team
                .as_ref()
                .filter(|t| {
                    t.id == id && !matches!(t.status.as_str(), "cancelled" | "staged" | "goal")
                })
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
            Control::TeamStart { mut plan } => {
                plan.expand()?;
                ensure(
                    plan.parts.len() <= wb.group_limits.candidate,
                    "协作分段数超过候选上限，请缩短或缩减声部",
                )?;
                ensure(
                    self.transcript.team.as_ref().is_none_or(|t| {
                        matches!(t.status.as_str(), "cancelled" | "staged" | "goal")
                    }),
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
                    inputs: plan.inputs(&wb.project)?,
                    mix_tracks: plan
                        .parts
                        .iter()
                        .filter(|p| p.role == Job::Mix)
                        .map(|p| (p.clip, wb.project.clip(p.clip).unwrap().0.id))
                        .collect(),
                    redo_guidance: None,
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
                    pending_renders: 0,
                    render_in_progress: false,
                    interrupted_renders: 0,
                }
            }
            Control::TeamRebase {
                id,
                revision,
                refresh,
                selection,
                token_budget,
                cost_budget_usd,
                clear_cost_budget,
            } => {
                let mut t = current(&id)?.clone();
                ensure(
                    revision == wb.project.revision && source(&wb.project)? != t.source,
                    "请对照最新工程修订",
                )?;
                for part in t.plan.parts.iter().filter(|p| p.role == Job::Mix) {
                    ensure(
                        wb.project.clip(part.clip).is_some_and(|(track, _)| {
                            t.mix_tracks.get(&part.clip) == Some(&track.id)
                        }),
                        "目标片段已换轨，整轨授权不可转移，请重新分工",
                    )?;
                }
                t.plan.revision = revision;
                t.plan.update_budget(
                    selection,
                    token_budget,
                    cost_budget_usd,
                    clear_cost_budget,
                )?;
                t.plan.validate(&wb.project)?;
                let inputs = t.plan.inputs(&wb.project)?;
                let changed: Vec<_> = inputs
                    .iter()
                    .enumerate()
                    .filter_map(|(i, input)| (t.inputs.get(i) != Some(input)).then_some(i))
                    .collect();
                ensure(
                    changed == refresh,
                    &format!("协作依据变化，需明确重新制作的成员序号为 {changed:?}"),
                )?;
                t.inputs = inputs;
                t.source = source(&wb.project)?;
                if !changed.is_empty() {
                    t.previous = None;
                } else if let Some(old) = t.previous.as_mut() {
                    old.meter = None;
                    old.stamp = None;
                }
                t.redo_guidance = None;
                t.invalidate(&changed);
                t
            }
            Control::TeamRestore { id } => {
                let mut t = current(&id)?.clone();
                let old = t.previous.take().ok_or("没有可恢复的协作版本")?;
                t.results = old.results;
                t.review = old.stamp.as_ref().map(|_| old.review);
                t.meter = old.meter;
                t.stamp = old.stamp;
                t
            }
            Control::TeamResume {
                id,
                clear_cost_budget,
                redo,
                guidance,
                selection,
                token_budget,
                cost_budget_usd,
            } => {
                let mut team = current(&id)?.clone();
                ensure(
                    team.source == source(&wb.project)?,
                    "工程已变化，请重新分工",
                )?;
                let stale = team
                    .stamp
                    .as_ref()
                    .is_some_and(|s| MixJob::team_stamp(wb).as_ref().ok() != Some(s));
                ensure(
                    team.status == "paused" || redo.is_some() || stale,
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
                    ensure(
                        guidance.as_ref().is_none_or(|v| valid_text(v, 500)),
                        "返工说明限 500 字",
                    )?;
                    team.redo_guidance = guidance.map(|v| (i, v));
                    team.invalidate(&[i]);
                } else {
                    ensure(guidance.is_none(), "返工说明需要指定成员")?;
                }
                team.plan.update_budget(
                    selection,
                    token_budget,
                    cost_budget_usd,
                    clear_cost_budget,
                )?;
                team.plan.validate(&wb.project)?;
                if stale {
                    team.meter = None;
                    team.review = None;
                }
                team
            }
            Control::TeamGoal { id } => {
                let team = current(&id)?;
                ensure(
                    team.status == "ready" && team.review.is_some(),
                    "请等待独立复核完成",
                )?;
                ensure(
                    team.stamp == Some(MixJob::team_stamp(wb)?),
                    "测量依赖已变化，请重新复核",
                )?;
                self.checkpoint_team(wb, team.candidate(wb)?)?;
                return Ok(());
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
        t.id = fresh_id()?;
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
        // 当前进程内编辑必增修订。启动、重开续作与合并仍核对完整内容。
        ensure(
            t.plan.revision == wb.project.revision,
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
        let mut prompt = t.prompt(&wb.project, slot);
        if let Some((target, text)) = &t.redo_guidance
            && *target == slot
        {
            prompt.push_str(&format!(" 本次返工的音乐要求 {}。", json!(text)));
        }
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
                format!("协作成员 #{slot} 开始制作")
            },
            Some(task),
        );
        let t = self.transcript.team.as_mut().unwrap();
        let index = t.attempts.len();
        t.attempts.push(Attempt {
            task,
            elapsed_ms: 0,
            renders: if review {
                std::mem::take(&mut t.pending_renders)
            } else {
                0
            },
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
            let t = self.transcript.team.as_mut().unwrap();
            if let Some(a) = t.attempts.pop() {
                t.pending_renders += a.renders;
            }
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
                        ensure(
                            review.targets.len() <= t.results.len()
                                && review.targets.iter().all(|n| *n < t.results.len()),
                            "复核指定了无效的声部",
                        )?;
                        t.review = Some(review);
                        t.redo_guidance = None;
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
            a.elapsed_ms = m.started.elapsed().as_millis() as u64;
            if let Err(e) = result {
                a.status = "failed".into();
                t.error = Some(format!(
                    "{}：{e}",
                    if a.slot == t.results.len() {
                        "独立复核".into()
                    } else {
                        format!("成员 #{}", a.slot)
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
            let end = job.windows[0].last_bar;
            let t = self.transcript.team.as_mut().unwrap();
            let count = job.render_stats.0 as u32;
            t.renders += count;
            t.pending_renders += count;
            t.render_in_progress = false;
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
            let windows=data.get("windows").cloned().unwrap_or_else(||json!([{"first_bar":t.plan.first_bar,"last_bar":end,"true_peak_dbtp":data["audio"]["true_peak_dbtp"],"integrated_lufs":data["audio"]["integrated_lufs"]}]));
            let mut meter = windows[0].clone();
            meter["windows"] = windows;
            meter["track_gains"] = json!(gains);
            t.meter = Some(meter);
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
                r.is_none()
                    && t.plan.parts[i]
                        .depends_on
                        .iter()
                        .all(|d| t.results[*d].is_some())
                    && !live.active.iter().any(|m| t.attempts[m.index].slot == i)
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
                let windows = t.plan.windows(&song)?;

                live.render = Some(MixJob::start(
                    wb,
                    song,
                    windows,
                    None,
                    None,
                    Default::default(),
                )?);
                let t = self.transcript.team.as_mut().unwrap();
                t.render_in_progress = true;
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
