use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::project::{Result, ensure};

use super::workbench::Workbench;

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
pub(super) struct ReviewTarget {
    pub revision: u32,
    pub candidate_version: String,
    #[serde(default)]
    generation: u64,
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct ModelReview {
    pub target: ReviewTarget,
    pub task_id: Option<usize>,
    pub text: String,
    #[serde(default)]
    pub evidence: Value,
}

impl ReviewTarget {
    pub fn current(workbench: &Workbench) -> Result<Self> {
        Ok(Self {
            revision: workbench.project.revision,
            generation: workbench.review_generation,
            candidate_version: workbench
                .candidate_version_id()?
                .ok_or("没有可复核的候选")?,
        })
    }
}

pub(super) fn inspect(workbench: &Workbench) -> Result<(ReviewTarget, Value)> {
    inspect_page(workbench, None, true)
}

pub(super) fn inspect_page(workbench: &Workbench, page: Option<(u32,usize,usize)>, summary: bool) -> Result<(ReviewTarget, Value)> {
    let target = ReviewTarget::current(workbench)?;
    let candidate = workbench.candidate.as_ref().ok_or("没有可复核的候选")?;
    // 在后续分组改音或删音之前，按真实分配顺序保存本组新增音符的标识。
    let mut allocations = std::collections::HashMap::new();
    let (statuses, preview) = workbench.trace_projection(candidate, |id,clip,song,range| {
        if !range.is_empty() && page.is_none_or(|(group,_,_)|group==id)
            && let Some((_,c))=song.clip(clip) {
            let mut notes:Vec<_>=song.pattern(c).notes.iter().filter(|n|range.contains(&n.id)).copied().collect();
            notes.sort_by_key(|n|n.id);
            allocations.insert(id,(clip,notes));
        }
    });
    let project = &workbench.project;
    let group_rows = candidate.groups.iter().zip(statuses)
        .filter(|(g,_)| page.is_none_or(|(id,_,_)|g.id==id)).map(|(group, status)| {
        let (_,offset,end) = page.unwrap_or((group.id,0,group.edits.len().min(16)));
        let allocation=allocations.get(&group.id);
        let mut inserted=group.edits[..offset].iter().filter(|edit|edit.before.is_none()).count();
        let live=allocation.and_then(|(clip,notes)|{
            let song=preview.as_ref().ok()?;
            let (_,c)=song.clip(*clip)?;
            let ids=song.pattern(c).notes.iter().map(|n|n.id).collect::<std::collections::HashSet<_>>();
            Some((clip,notes,ids))
        });
        let edits=group.edits[offset..end].iter().map(|edit|{
            let mut row=json!(edit);
            if edit.before.is_none() {
                if let Some((clip,notes,ids))=&live && let Some(n)=notes.get(inserted)
                    && ids.contains(&n.id) && *n==(super::song::Note{id:n.id,..edit.after}) {
                    row["preview_note_id"]=json!(n.id);
                    row["preview_clip_id"]=json!(clip);
                }
                inserted+=1;
            }
            row
        }).collect::<Vec<_>>();
        if page.is_some() {return json!({"group":group.id,"offset":offset,"total":group.edits.len(),
            "edits":edits,"next_offset":(end<group.edits.len()).then_some(end)});}

        let span = group.range();
        let section = group.section_id().and_then(|id| project.section(id).ok());
        let insertions = group.edits.iter().filter(|edit| edit.before.is_none()).count();
        let deletions = group.edits.iter().filter(|edit| edit.deleted).count();
        let edit_count = group.edits.iter().filter(|edit| edit.before.is_some() && !edit.deleted).count();
        let mixes = group.mixes();
        let mut details = group.details();
        if summary && group.calibration_windows.is_empty() && details.len() > 8 {
            let omitted = details.len() - 8;
            details.truncate(8);
            details.push(format!("另有 {omitted} 项，完整明细见候选检查"));
        }
        let mut row = json!({
            "id":group.id, "title":group.title, "impact":group.impact(project, status.as_ref().ok().copied().flatten().filter(|_| preview.is_ok())), "enabled":group.enabled, "fresh":status.is_ok(),
            "issue":status.err(), "depends_on":group.depends_on, "clip":group.clip, "track":group.track,
            "start_tick":span.start, "end_tick":span.end, "clip_start_tick":group.clip_start,
            "locked":group.clip != 0 && project.clip_agent_locked(group.clip), "section":section,
            "transcription":super::transcription::summary(group), "tone_evidence":group.tone,
            "note_counts": {"insertions":insertions, "deletions":deletions, "edits":edit_count},
            "edits":edits,
            "edits_truncated":group.edits.len() > 16,
            "details":details,
            "mix_before":mixes.map(|pair| pair.0), "mix_after":mixes.map(|pair| pair.1),
        });
        if !group.calibration_windows.is_empty() {
            row["calibration_windows"] = json!(group.calibration_windows);
        }
        row
    }).collect::<Vec<_>>();
    let report = json!({"target":target,"variant":workbench.variant,"projectable":preview.is_ok(),
        "variants":workbench.variants.iter().enumerate().map(|(id,(title,_))|json!({"id":id,"title":title})).collect::<Vec<_>>(),
        "review_windows":windows(workbench, true),"rules":project.creative_rules,"key_signature":project.key_signature,"bar_ticks":project.bar_ticks(), "timing_points": project.timing_points,
        "issue":preview.err().map(|error| error.to_string()), "groups":group_rows});
    Ok((target, report))
}

fn enabled_rows(report: &mut Value) -> Result<&mut Vec<Value>> {
    let groups = report["groups"].as_array_mut().expect("候选分组已生成");
    groups.retain(|g| g["enabled"] == true);
    ensure(!groups.is_empty(), "请选择需要复核的改动组")?;
    for group in groups.iter_mut() {
        group.as_object_mut().unwrap().remove("title");
    }
    groups.sort_by_key(
        |g| match (g["fresh"].as_bool(), g["impact"]["level"].as_str()) {
            (Some(false), _) => 0,
            (_, Some("project" | "master")) => 1,
            (_, Some("bus" | "track")) => 2,
            _ => 3,
        },
    );
    Ok(groups)
}

pub(super) fn prompt(
    focus: Option<&str>,
    intent: Value,
    mut report: Value,
) -> Result<(String, Vec<u32>, usize)> {
    let focus = focus.map(str::trim).filter(|value| !value.is_empty());
    ensure(
        focus.is_none_or(|value| value.chars().count() <= 400),
        "复核要求最多 400 字",
    )?;
    let groups = enabled_rows(&mut report)?;
    let count = groups.len();
    let mut summary = std::collections::BTreeMap::<(u64, u64, String), Vec<u32>>::new();
    for g in groups.iter() {
        let key = (
            g["track"].as_u64().unwrap_or(0),
            g["section"]["id"].as_u64().unwrap_or(0),
            g["impact"]["level"]
                .as_str()
                .unwrap_or("unknown")
                .to_owned(),
        );
        summary
            .entry(key)
            .or_default()
            .push(g["id"].as_u64().unwrap() as u32);
    }
    groups.truncate(16);
    let detailed = groups
        .iter()
        .map(|g| g["id"].as_u64().unwrap() as u32)
        .collect();
    report["overview"] = json!(summary.into_iter().map(|((track,section,level),ids)|
        json!({"track":track,"section":section,"level":level,"groups":ids})).collect::<Vec<_>>());
    report["omitted_groups"] = json!(count.saturating_sub(16));
    Ok((
        format!(
            "复核要求：{}\n制作目标与范围：{intent}\n结构化候选证据：{report}",
            focus.unwrap_or("指出影响采纳的具体问题及需人工核对的地方。")
        ),
        detailed,
        count,
    ))
}

#[derive(Clone, Copy, Serialize, Deserialize, schemars::JsonSchema, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum JudgmentStatus {
    NotReceived,
    Indistinguishable,
    Distinguishable,
    InsufficientEvidence,
}

impl JudgmentStatus {
    fn answered(self) -> bool {
        matches!(self, Self::Indistinguishable | Self::Distinguishable)
    }
}

#[derive(Clone, Copy, Serialize)]
pub(super) struct ReviewWindow {
    first_bar: u32,
    last_bar: u32,
    listen: bool,
    pub(super) level_mode: super::analysis::ReviewLevel,
}

/// 供能在本机直接听 WAV 的独立审查者使用。令牌只在当前工作台和当前候选有效。
pub(super) struct BlindReview {
    target: ReviewTarget,
    owner: String,
    window: ReviewWindow,
    token: String,
    evidence: ReviewEvidence,
    created: std::time::Instant,
    hashes: [Vec<u8>; 2],
}

impl BlindReview {
    fn hashes(evidence: &ReviewEvidence) -> Result<[Vec<u8>; 2]> {
        use sha2::{Digest, Sha256};
        let directory = evidence.scratch.as_ref().ok_or("盲听音频已过期")?.path();
        let hash = |name: &str| -> Result<Vec<u8>> {
            use std::io::Read;
            let file = std::fs::File::open(directory.join(name))?;
            ensure(
                file.metadata()?.len() <= 6 * 1024 * 1024,
                "盲听文件大小异常",
            )?;
            let mut bytes = Vec::new();
            file.take(6 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
            Ok(Sha256::digest(&bytes).to_vec())
        };
        Ok([hash("A.wav")?, hash("B.wav")?])
    }

    pub(super) fn expired(&self, wb: &Workbench, owner: &str) -> bool {
        self.created.elapsed().as_secs() >= 900
            || self.owner != owner
            || wb.project.revision != self.target.revision
            || wb.candidate.is_none() || wb.review_generation != self.target.generation
    }
}

impl super::session::StudioSession {
    pub fn prepare_blind_review(
        &mut self,
        audio_listening: bool,
        index: usize,
        level_mode: super::analysis::ReviewLevel,
    ) -> Result<Value> {
        use std::hash::{BuildHasher, RandomState};
        ensure(audio_listening, "请显式授权本次本地盲听导出")?;
        ensure(
            !self.conversations.busy() && !self.conversations.goal_busy(),
            "请先结束当前制作任务",
        )?;
        let wb = &self.workbench;
        let owner = self.conversations.active_id().to_owned();
        ensure(
            wb.candidate_thread.as_ref().is_none_or(|id| id == &owner),
            "请先切换到候选所属会话",
        )?;
        let target = ReviewTarget::current(wb)?;
        let mut scope = windows(wb, true)
            .get(index)
            .copied()
            .ok_or("请选择 inspect_candidate.review_windows 中的窗口，从 0 起算")?;
        scope.level_mode = level_mode;
        let mut evidence = ReviewEvidence::default();
        let mut receipt = evidence.prepare(wb, &target, scope, true, false)?;
        let token = format!(
            "blind-{:016x}",
            RandomState::new().hash_one(&target.candidate_version)
        );
        let hashes = BlindReview::hashes(&evidence)?;
        receipt["review_id"] = json!(&token);
        receipt["expires_in_seconds"] = json!(900);
        self.blind_review = Some(BlindReview {
            target,
            owner,
            window: scope,
            token,
            evidence,
            hashes,
            created: std::time::Instant::now(),
        });
        Ok(receipt)
    }

    pub fn submit_blind_review(
        &mut self,
        review_id: &str,
        judgment: &str,
        status: Option<JudgmentStatus>,
    ) -> Result<Value> {
        let text = judgment.trim();
        ensure(
            !text.is_empty() && text.chars().count() <= 4000,
            "请提交 1–4000 字的盲听答卷",
        )?;
        ensure(
            !self.conversations.busy() && !self.conversations.goal_busy(),
            "请先结束当前制作任务",
        )?;
        let review = self.blind_review.as_mut().ok_or("盲听任务已过期或已取消")?;
        ensure(
            review.token == review_id
                && !review.expired(&self.workbench, self.conversations.active_id())
                && ReviewTarget::current(&self.workbench)? == review.target,
            "盲听目标或令牌已变化，请重新准备",
        )?;
        ensure(
            BlindReview::hashes(&review.evidence)? == review.hashes,
            "盲听音频已变化，请重新准备",
        )?;
        let status = match text {
            "未收到" => JudgmentStatus::NotReceived,
            "证据不足" => JudgmentStatus::InsufficientEvidence,
            "无法区分" | "听不出区别" => {
                status.unwrap_or(JudgmentStatus::Indistinguishable)
            }
            _ => status.unwrap_or(JudgmentStatus::InsufficientEvidence),
        };
        review.evidence.status = Some(status);
        review.evidence.judgment = status.answered().then(|| text.into());
        let mut evidence = review.evidence.view(Some(review.window));
        evidence["source"] = json!("external_local");
        let report = ModelReview {
            target: review.target.clone(),
            task_id: None,
            text: "外部审查者已提交匿名试听记录。".into(),
            evidence: evidence.clone(),
        };
        self.conversations
            .active_mut()
            .save_external_review(report)?;
        self.blind_review = None;
        Ok(evidence)
    }

    pub fn cancel_blind_review(&mut self) {
        self.blind_review = None;
    }
}

// 长候选从实际改动中取开头、靠近中段的段落交界与结尾。每窗独立随机化，禁止沿用前窗结论。
pub(super) fn windows(wb: &Workbench, listen: bool) -> Vec<ReviewWindow> {
    let Some(candidate) = &wb.candidate else {
        return vec![];
    };
    let timing = wb.project.timing();
    let mut spans = vec![];
    let mut calibrated = Vec::new();
    for group in candidate
        .groups
        .iter()
        .filter(|g| g.enabled && !g.is_memory_suggestion())
    {
        if !group.calibration_windows.is_empty() {
            calibrated.extend(group.calibration_windows.iter().cloned());
        } else if group.edits.is_empty() {
            spans.push(group.range());
        } else {
            for note in group
                .edits
                .iter()
                .flat_map(|e| e.before.iter().chain((!e.deleted).then_some(&e.after)))
            {
                let start = group.clip_start.saturating_add(note.start);
                spans.push(start..start.saturating_add(note.length));
            }
        }
    }
    if spans.is_empty() && calibrated.len() <= 3 {
        return calibrated.iter().map(|r| ReviewWindow {
            first_bar: timing.bar_at(r.start),
            last_bar: timing.bar_at(r.end.saturating_sub(1)),
            listen,
            level_mode: Default::default(),
        }).collect();
    }
    spans.extend(calibrated);
    let Some(start) = spans.iter().map(|r| r.start).min() else {
        return vec![];
    };
    let first = timing.bar_at(start);
    let last = timing
        .bar_at(spans.iter().map(|r| r.end).max().unwrap().saturating_sub(1))
        .max(first);
    let mid = first + (last - first) / 2;
    let transition = wb
        .project
        .sections
        .iter()
        .map(|s| timing.bar_at(s.ticks(&wb.project).start))
        .filter(|b| *b > first + 3 && b.saturating_add(3) < last)
        .min_by_key(|b| b.abs_diff(mid))
        .unwrap_or(mid);
    let mut result = Vec::new();
    let mut next = first;
    for (pivot, back) in [(first, 0), (transition, 1), (last, 3)] {
        if pivot < next {
            continue;
        }
        let mut a = pivot.saturating_sub(back).max(next);
        let mut b = (a + 3).min(last);
        while b > a
            && timing.seconds(timing.before_bar(b + 1)) - timing.seconds(timing.before_bar(a))
                > 26.0
        {
            if b > pivot { b -= 1 } else { a += 1 }
        }
        let range = timing.before_bar(a)..timing.before_bar(b + 1);
        if spans
            .iter()
            .any(|r| r.start < range.end && r.end > range.start)
        {
            result.push(ReviewWindow {
                first_bar: a,
                last_bar: b,
                listen,
                level_mode: Default::default(),
            });
            next = b + 1;
        }
    }
    result
}

#[derive(Default)]
pub(super) struct ReviewEvidence {
    pub(super) detailed: Vec<u32>,
    pub(super) total: usize,
    call: Option<String>,
    measurements: Value,
    original_first: bool,
    delivered: bool,
    revealed: bool,
    judgment: Option<String>,
    status: Option<JudgmentStatus>,
    transport: Value,
    event: Value,
    issue: Option<String>,
    scratch: Option<tempfile::TempDir>,
}

impl ReviewEvidence {
    pub(super) fn new((ids, total): &(Vec<u32>, usize)) -> Self {
        Self {
            detailed: ids.clone(),
            total: *total,
            ..Self::default()
        }
    }
    pub fn delivered(&mut self, calls: &[String]) {
        self.delivered |= self.call.as_ref().is_some_and(|id| calls.contains(id));
    }

    pub fn view(&self, window: Option<ReviewWindow>) -> Value {
        let mapping = self.judgment.as_ref().map(|_| {
            if self.original_first {
                json!({"A":"original","B":"candidate"})
            } else {
                json!({"A":"candidate","B":"original"})
            }
        });
        let listening_status = if self.judgment.is_some() {
            "judged"
        } else if self.delivered {
            "unconfirmed"
        } else {
            "local_only"
        };
        json!({"window":window, "measurements":self.measurements, "audio_delivered":self.delivered,
            "listening_status":listening_status,"judgment_status":self.status,
            "transport":self.transport,"event":self.event,
            "detailed_groups":self.detailed,"enabled_groups":self.total,
            "judgment":self.judgment, "mapping":mapping, "issue":self.issue})
    }

    pub fn call(
        &mut self,
        workbench: &Workbench,
        target: &ReviewTarget,
        window: Option<ReviewWindow>,
        authorized: bool,
        id: &str,
        name: &str,
        args: Value,
    ) -> Result<Value> {
        ensure(
            ReviewTarget::current(workbench)? == *target,
            "复核目标已变化，请重新发起复核",
        )?;
        if name == "review_groups" {
            let ids: Vec<u32> = serde_json::from_value(args["ids"].clone())?;
            ensure((1..=16).contains(&ids.len()), "每次复核 1–16 组")?;
            let (_, mut report) = inspect(workbench)?;
            let rows = enabled_rows(&mut report)?;
            rows.retain(|g| ids.contains(&(g["id"].as_u64().unwrap() as u32)));
            ensure(
                rows.len() == ids.len() && !ids.iter().any(|id| self.detailed.contains(id)),
                "请选择尚未展开的启用组，组号不能重复",
            )?;
            self.detailed.extend(ids);
            return Ok(
                json!({"groups":rows,"remaining":self.total.saturating_sub(self.detailed.len())}),
            );
        }
        let scope = window.ok_or("当前改动没有可复核的音频范围")?;
        match name {
            "review_pair" => {
                ensure(self.call.is_none(), "每次复核仅比较一对音频")?;
                self.call = Some(id.into());
                let result = self.prepare(
                    workbench,
                    target,
                    scope,
                    authorized && scope.listen && args["listen"] == true,
                    args["difference"] == true,
                );
                if let Err(error) = &result {
                    self.issue = Some(error.to_string());
                }
                let mut receipt = result?;
                if self.scratch.is_some() {
                    let hashes = BlindReview::hashes(self)?;
                    receipt["sha256"] = json!(hashes.map(|h| super::project_assets::hex(&h)));
                }
                Ok(receipt)
            }
            "review_reveal" => {
                ensure(
                    self.call.is_some() && !self.revealed,
                    "当前没有待揭晓的复核",
                )?;
                let mut status: JudgmentStatus = serde_json::from_value(args["status"].clone())?;
                let text = args["judgment"].as_str().unwrap_or("").trim();
                if !self.delivered {
                    status = JudgmentStatus::NotReceived;
                    self.issue = Some("连接未送达音频，仅使用测量证据".into());
                } else if !authorized || !scope.listen || self.scratch.is_none() {
                    status = JudgmentStatus::InsufficientEvidence;
                    self.issue = Some("听音授权或附件已失效，未采信判断".into());
                }
                if status.answered() {
                    ensure(
                        !text.is_empty() && text.chars().count() <= 4000,
                        "盲听答卷无效",
                    )?;
                    if let Some(seconds) = args["at_s"].as_f64() {
                        let window = &self.measurements["playback"];
                        let start = window["play_start_frame"].as_u64().ok_or("试听时间缺失")?;
                        let frame = start.saturating_add((seconds * 48000.).round() as u64);
                        if seconds < 0.
                            || frame < window["evaluation_start_frame"].as_u64().unwrap_or(0)
                            || frame >= window["end_frame_exclusive"].as_u64().unwrap_or(0)
                        {
                            status = JudgmentStatus::InsufficientEvidence;
                            self.issue = Some("答卷时间在有效评价窗口之外".into());
                        } else {
                            self.event = json!({"at_s":seconds,"project_frame":frame,
                                "project_tick":workbench.project.timing().tick_at_seconds(frame as f64/48000.)});
                        }
                    }
                }
                self.status = Some(status);
                if status.answered() {
                    self.judgment = Some(text.to_owned());
                } else if self.issue.is_none() {
                    self.issue = Some("模型未确认收到音频或证据不足，仅依据本地证据复核".into());
                }
                self.transport = json!({});
                for field in ["provider", "model", "protocol", "request_id", "encoding"] {
                    if let Some(value) = args[field].as_str().filter(|s| s.len() <= 160) {
                        self.transport[field] = json!(value);
                    }
                }
                self.revealed = true;
                self.scratch.take();
                Ok(self.view(window))
            }
            _ => Err("独立复核只能读取当前版本的比较证据".into()),
        }
    }

    fn prepare(
        &mut self,
        workbench: &Workbench,
        target: &ReviewTarget,
        scope: ReviewWindow,
        listen: bool,
        difference: bool,
    ) -> Result<Value> {
        use std::hash::{BuildHasher, RandomState};
        let candidate = workbench.candidate.as_ref().ok_or("候选已失效")?;
        let preview = workbench.candidate_preview(candidate)?;
        let request = super::analysis::MixAnalysisRequest {
            first_bar: scope.first_bar,
            last_bar: scope.last_bar,
            track: None,
            source: Default::default(),
            output: Default::default(),
        };
        let (report, original, candidate) = super::analysis::review_pair(
            workbench,
            &workbench.project,
            &preview,
            request,
            &target.candidate_version,
            difference,
            scope.level_mode,
        )?;
        self.measurements = report;
        if !listen {
            return Ok(self.view(Some(scope)));
        }
        // 映射仅由 Rust 持有，第一轮只交付匿名片段。
        self.original_first = RandomState::new().hash_one(&target.candidate_version) & 1 == 0;
        let (a, b) = if self.original_first {
            (original, candidate)
        } else {
            (candidate, original)
        };
        let dir = tempfile::Builder::new()
            .prefix(".barstride-review-")
            .tempdir_in(workbench.path.parent().ok_or("工程缺少目录")?)?;
        let paths = [dir.path().join("A.wav"), dir.path().join("B.wav")];
        std::fs::write(&paths[0], a)?;
        std::fs::write(&paths[1], b)?;
        self.scratch = Some(dir);
        Ok(
            json!({"paths":paths,"window":scope,"playback":self.measurements["playback"],
            "level_mode":self.measurements["level_mode"],"match_status":self.measurements["loudness_match"]["status"]}),
        )
    }
}
