use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::project::{Result, ensure};

use super::{
    agent_tools::{Sandbox, TuningRevision}, agent_workflow::valid_text, candidate::Candidate,
    workbench::{MixJob, Workbench},
};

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

// 仅从工作台的测量或试听回执取证，不接收模型自报的电平、音频交付或版本。
#[derive(Serialize)]
struct Reading {
    evidence_id: String,
    call_id: Option<String>,
    audition_lufs: Option<f64>,
    true_peak_dbtp: f64,
    clipped_samples: u64,
    peak_s: f64,
    max_step: f64,
    max_step_s: f64,
    #[serde(skip)]
    media: String,
    #[serde(skip)]
    pcm: String,
}

impl Reading {
    fn read(data: &Value, media: &str, call: Option<&str>) -> Option<Self> {
        let audio = &data["audio"];
        let wave = &audio["waveform"];
        Some(Self {
            evidence_id: data["evidence_id"].as_str().or_else(|| data["evidence"]["evidence_id"].as_str())?.into(),
            call_id: call.map(str::to_owned),
            audition_lufs: audio["integrated_lufs"].as_f64().zip(data["audition_gain_db"].as_f64()).map(|(a,b)| a+b),
            true_peak_dbtp: audio["true_peak_dbtp"].as_f64()?,
            clipped_samples: audio["clipped_samples"].as_u64()?,
            peak_s: wave["peak_s"].as_f64()?,
            max_step: wave["max_step"].as_f64()?,
            max_step_s: wave["max_step_s"].as_f64()?,
            media: media.into(),
            pcm: audio["window_pcm_id"].as_str()?.into(),
        })
    }

    fn heard(&self, delivered: &[String]) -> bool {
        self.call_id.as_ref().is_some_and(|id| delivered.contains(id))
    }

    fn matched(&self, other: &Self) -> bool {
        self.audition_lufs.zip(other.audition_lufs).is_some_and(|(a,b)| (a-b).abs() <= 0.5)
    }

    fn worse_than(&self, old: &Self) -> bool {
        self.clipped_samples > old.clipped_samples || self.true_peak_dbtp > old.true_peak_dbtp.max(-1.)
    }
}

#[derive(Default, Serialize)]
struct Pass {
    solo: Option<Reading>,
    mix: Option<Reading>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Transcripts {
    reference: String,
    first: String,
    revision: String,
}

// 听写只用于否决退化，不能代替附件送达和等响复听。回执仅保留计数。
#[derive(Deserialize, Serialize)]
#[serde(try_from = "Transcripts")]
struct LyricScore {
    characters: usize,
    first_errors: usize,
    revision_errors: usize,
    first_cer: f64,
    revision_cer: f64,
}

impl TryFrom<Transcripts> for LyricScore {
    type Error = &'static str;

    fn try_from(text: Transcripts) -> std::result::Result<Self, Self::Error> {
        if [&text.reference, &text.first, &text.revision].iter().any(|s| s.chars().count() > 256) {
            return Err("同窗歌词和听写各限 256 字符");
        }
        let letters = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<Vec<_>>();
        let reference = letters(&text.reference);
        let characters = reference.len();
        if characters == 0 {
            return Err("参考歌词至少应含一个文字或数字");
        }
        let errors = |heard: &str| {
            let mut row: Vec<_> = (0..=characters).collect();
            for c in letters(heard) {
                let mut diagonal = row[0];
                row[0] += 1;
                for (i, &expected) in reference.iter().enumerate() {
                    let cost = (diagonal + usize::from(c != expected)).min(1 + row[i].min(row[i + 1]));
                    diagonal = std::mem::replace(&mut row[i + 1], cost);
                }
            }
            row[characters]
        };
        let first_errors = errors(&text.first);
        let revision_errors = errors(&text.revision);
        Ok(Self { characters, first_errors, revision_errors,
            first_cer: first_errors as f64 / characters as f64,
            revision_cer: revision_errors as f64 / characters as f64 })
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Vote {
    preferred: String,
    reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    lyrics: Option<LyricScore>,
}

pub(super) struct TuningReview {
    revision: u32,
    groups: usize,
    window: Value,
    ticks: std::ops::Range<u32>,
    first: Pass,
    revision_pass: Pass,
    request: Option<TuningRevision>,
    vote: Option<Vote>,
}

pub(super) struct TuningDecision {
    pub keep_first: bool,
    pub summary: String,
    pub evidence: Value,
}

impl TuningReview {
    pub fn new(sandbox: &Sandbox, window: &Value) -> Option<Self> {
        let (groups, song) = sandbox.pending();
        let mut ticks = song.timing().bars(window["first_bar"].as_u64()? as u32, window["last_bar"].as_u64()? as u32);
        ticks.end = ticks.end.min(song.end());
        Some(Self {
            revision: sandbox.revision(), groups: groups.len(), window: window.clone(), ticks,
            first: Pass::default(), revision_pass: Pass::default(), request: None, vote: None,
        })
    }

    pub fn revised(&self) -> bool { self.request.is_some() }

    pub fn observe(&mut self, groups: usize, data: &Value, media: Option<&str>, call: Option<&str>) {
        if self.vote.is_some() || groups != self.groups + usize::from(self.revised())
            || data["source"] != "candidate" || data["revision"] != self.revision
            || data["start"] != self.ticks.start || data["end"] != self.ticks.end {
            return;
        }
        let pass = if self.request.is_some() { &mut self.revision_pass } else { &mut self.first };
        let slot = if data["track"] == self.window["track"] {
            &mut pass.solo
        } else if data.get("track").is_some_and(Value::is_null) && self.window["has_accompaniment"] == true {
            &mut pass.mix
        } else { return };
        let sample = media.and_then(|stamp| Reading::read(data, stamp, call));
        // 同一波形的本地复测不能把已送达的附件降成仅有静态数据。
        if call.is_none() && slot.as_ref().zip(sample.as_ref()).is_some_and(|(a,b)| a.media == b.media && a.pcm == b.pcm) {
            return;
        }
        *slot = sample;
    }

    fn authorize(&self, issue: &TuningRevision, delivered: &[String]) -> Result<&Reading> {
        ensure(!self.revised(), "每轮只能返工一次，已保留两版，请复听")?;
        ensure(self.window["clip"] == issue.clip, "请核对本轮最近一次调音的目标片段")?;
        let solo = self.first.solo.as_ref().ok_or("请先在调音候选的同窗测量独轨")?;
        let near = |s:f64| (s - issue.at_s).abs() <= 0.01;
        match issue.issue.as_str() {
            "clipping" => ensure((solo.clipped_samples > 0 || solo.true_peak_dbtp >= 0.) && near(solo.peak_s),
                "独轨没有削波证据或问题时间与峰值位置不符"),
            "click" => ensure(solo.heard(delivered) || solo.max_step >= 0.5 && near(solo.max_step_s),
                "未听到独轨时，仅可处理同位置的明显波形跃变"),
            "consonant" | "timbre" => ensure(solo.heard(delivered), "字头和音色返工需要已送达的同窗独轨"),
            "masking" => ensure(solo.heard(delivered) && self.first.mix.as_ref().is_some_and(|m|
                m.media == solo.media && m.heard(delivered)), "遮蔽返工需要已送达的同窗独轨与总混"),
            _ => return Err("未知的调音问题".into()),
        }?;
        Ok(solo)
    }

    pub fn call(&mut self, wb: &Workbench, sandbox: &mut Sandbox, delivered: &[String], name: &str, args: Value) -> Result<Value> {
        let (groups, song) = sandbox.pending();
        ensure(sandbox.assist != "off" && !sandbox.has_variants() && wb.project.revision == self.revision
            && groups.len() == self.groups + usize::from(self.revised()), "调音候选或辅助状态已变化，请重新核对")?;
        if name == "propose_tuning_revision" {
            let request: TuningRevision = serde_json::from_value(args)?;
            let evidence = self.authorize(&request, delivered)?;
            ensure(evidence.media == MixJob::team_stamp(wb, song)?, "素材已变化，请重新测量独轨")?;
            let reply = sandbox.revise_tuning(wb, &request, self.first.solo.as_ref().unwrap().media.clone(), self.ticks.clone())?;
            self.request = Some(request);
            Ok(reply)
        } else {
            let request = self.request.as_ref().ok_or("请先完成一次调音返工")?;
            ensure(self.vote.is_none(), "已记录本轮调音复听结论")?;
            let vote: Vote = serde_json::from_value(args)?;
            ensure(matches!(vote.preferred.as_str(), "first"|"revision"|"uncertain") && valid_text(&vote.reason, 400),
                "请说明更偏好的版本及复听原因")?;
            let stamp = MixJob::team_stamp(wb, song)?;
            let need_mix = request.issue == "masking"
                || vote.lyrics.is_some() && self.window["has_accompaniment"] == true;
            for pass in [&self.first, &self.revision_pass] {
                let heard = |s:&Reading| s.media == stamp && s.heard(delivered);
                ensure(pass.solo.as_ref().is_some_and(heard)
                    && (!need_mix || pass.mix.as_ref().is_some_and(heard)),
                    "请先确保模型收到了两版同窗独轨，遮蔽或带伴奏的听写还需两版总混")?;
            }
            let lyrics = json!(vote.lyrics);
            self.vote = Some(vote);
            let (prefer, reason) = self.prefer_revision(&request.issue, &stamp, delivered);
            Ok(sandbox.with_calls_left(json!({"recorded":true,"preview_only":true,"lyrics":lyrics,
                "selected":if prefer {"revision"} else {"first"}, "reason":reason})))
        }
    }

    fn prefer_revision(&self, issue: &str, media: &str, delivered: &[String]) -> (bool, &'static str) {
        let lyrics = self.vote.as_ref().and_then(|v| v.lyrics.as_ref());
        let mut heard_pair = true;
        let mut matched = true;
        let mut resolved = false;
        for mix in [false, true] {
            let (before, after) = if mix {
                if self.window["has_accompaniment"] != true { break; }
                (&self.first.mix, &self.revision_pass.mix)
            } else {
                (&self.first.solo, &self.revision_pass.solo)
            };
            let (Some(a), Some(b)) = (before, after) else {
                return (false, if mix { "缺少同窗总混对照或总混无声" } else { "缺少同窗独轨对照或独轨无声" });
            };
            if a.media != media || b.media != media { return (false, "复测素材已变化"); }
            if b.worse_than(a) { return (false, if mix { "总混峰值风险增加" } else { "独轨峰值风险增加" }); }
            if !mix {
                if a.pcm == b.pcm { return (false, "独轨波形没有变化"); }
                if issue == "clipping" {
                    if b.clipped_samples > 0 || b.true_peak_dbtp > -1. { return (false, "修订后仍未留足 1 dB 峰值余量"); }
                    resolved = true;
                }
                if issue == "click" {
                    if b.max_step > a.max_step { return (false, "独轨最大跃变增大"); }
                    resolved = a.max_step >= 0.5 && b.max_step < 0.5;
                }
            }
            if !mix || issue == "masking" || lyrics.is_some() {
                heard_pair &= a.heard(delivered) && b.heard(delivered);
                matched &= a.matched(b);
            }
        }
        match self.vote.as_ref().map(|v| v.preferred.as_str()) {
            Some("revision") if !heard_pair => (false, "复听授权或交付状态已变化"),
            Some("revision") if !matched => (false, "两版试听响度无法匹配"),
            Some("revision") if lyrics.is_some_and(|s| s.revision_errors > s.first_errors) =>
                (false, "同窗听写的歌词错误增多"),
            Some("revision") => (true, "同窗等响复听偏好修订稿"),
            Some(_) => (false, "复听未确认修订有改善"),
            None if resolved => (true, "同窗测量风险已降低，听感待确认"),
            None => (false, "缺少等响复听改善结论"),
        }
    }

    pub fn finish(self, wb: &Workbench, variants: &mut Vec<(String,Candidate)>, delivered: &[String]) -> Option<TuningDecision> {
        let request = self.request.as_ref()?;
        let (title, revised) = variants.first_mut()?;
        let mut first = revised.clone();
        let (prefer, reason) = if first.groups.len() > self.groups + 1 {
            // 返工后仍可追加手改。保留组 ID 和后续操作，只有依赖失效时才退回原始首稿。
            first.groups[self.groups].enabled = false;
            let (statuses, preview) = wb.project_candidate(&first);
            if preview.is_err() {
                for (group, status) in first.groups.iter_mut().zip(statuses).skip(self.groups + 1) {
                    if status.is_err() { group.enabled = false; }
                }
                if wb.candidate_preview(&first).is_err() { first.groups.truncate(self.groups); }
                (false, "有后续编辑无法脱离返工，完整改动保留在修订稿")
            } else { (false, "复测后候选已变化，首稿保留后续编辑") }
        } else {
            first.groups.truncate(self.groups);
            match wb.candidate_preview(revised).and_then(|song| MixJob::team_stamp(wb,&song)) {
                Ok(stamp) if wb.project.revision == self.revision => self.prefer_revision(&request.issue, &stamp, delivered),
                _ => (false, "工程或复测素材已变化"),
            }
        };
        *title = "修订稿".into();
        if let Some((title,_)) = variants.get_mut(1) { *title = "扒谱首稿".into(); }
        variants.insert(1, ("首稿".into(), first));
        if !prefer { variants.swap(0,1); }
        let selected = if prefer { "修订稿" } else { "首稿" };
        Some(TuningDecision {
            keep_first: !prefer,
            summary: format!("调音复核 · 片段 #{} · 窗口内 {:.3} 秒 · {}，当前为{}，两版待试听确认", request.clip, request.at_s, reason, selected),
            evidence: json!({"window":self.window,"request":request,"first":self.first,"revision":self.revision_pass,
                "vote":self.vote,"selected":if prefer {"revision"} else {"first"},"reason":reason}),
        })
    }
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

#[cfg(test)]
mod tuning_tests {
    use super::*;

    fn review() -> TuningReview {
        TuningReview {
            revision: 7, groups: 1, ticks: 1920..3840,
            window: json!({"track":2,"clip":3,"has_accompaniment":true}),
            first: Pass::default(), revision_pass: Pass::default(), request: None, vote: None,
        }
    }

    fn report(track: Option<u32>, id: &str) -> Value {
        json!({"revision":7,"source":"candidate","track":track,"start":1920,"end":3840,
            "audition_gain_db": -1., "evidence_id":id,
            "audio":{"true_peak_dbtp":-3.,"clipped_samples":0,"integrated_lufs":-19.,
                "window_pcm_id":id,"waveform":{"peak_s":0.25,"max_step":0.55,"max_step_s":0.18}}})
    }

    #[test]
    fn tuning_requires_current_solo_and_actual_delivery() -> Result<()> {
        let mut r = review();
        let mut issue: TuningRevision = serde_json::from_value(json!({
            "clip":3,"issue":"click","at_s":0.18,"reason":"字头处跃变"}))?;
        let mut solo = report(Some(2), "s");
        r.observe(2, &solo, Some("m"), None);
        r.observe(1, &report(Some(8),"x"), Some("m"), None);
        for (key, value) in [("revision",json!(6)),("start",json!(0)),("end",json!(3500)),("source",json!("original"))] {
            let mut bad = solo.clone();
            bad[key] = value;
            r.observe(1, &bad, Some("m"), None);
        }
        assert!(r.authorize(&issue, &[]).is_err());
        r.observe(1, &solo, Some("m"), Some("s"));
        r.authorize(&issue, &[])?;
        issue.at_s = 0.25;
        assert!(r.authorize(&issue, &[]).is_err());
        issue.issue = "clipping".into();
        assert!(r.authorize(&issue, &[]).is_err());
        solo["audio"]["true_peak_dbtp"] = json!(0.2);
        r.observe(1, &solo, Some("m"), Some("s"));
        r.authorize(&issue, &[])?;
        issue.at_s = 0.4;
        assert!(r.authorize(&issue, &[]).is_err());
        let sent = ["s".into(), "mix".into()];
        for kind in ["consonant","timbre","masking"] {
            issue.issue = kind.into();
            assert!(r.authorize(&issue, &[]).is_err());
        }
        r.observe(1, &report(None, "mix"), Some("m"), Some("mix"));
        assert!(r.authorize(&issue, &sent[..1]).is_err());
        r.authorize(&issue, &sent)?;
        issue.clip += 1;
        assert!(r.authorize(&issue, &sent).is_err());
        Ok(())
    }

    #[test]
    fn lyrics_keep_repetitions_and_cannot_override_a_missing_mix() -> Result<()> {
        let score = |reference: &str, first: &str, revision: &str| {
            serde_json::from_value::<LyricScore>(json!({ "reference":reference, "first":first, "revision":revision }))
        };
        assert!(score("！", "", "").is_err());
        assert!(score("甲", "", &"甲".repeat(257)).is_err());
        let s = score("来，来 啊", "来来啊", "來啊")?;
        assert_eq!((s.characters, s.first_errors, s.revision_errors), (3, 0, 2));
        let mut r = review();
        r.observe(1, &report(Some(2),"a"), Some("m"), Some("a"));
        r.observe(1, &report(None,"b"), Some("m"), Some("b"));
        r.request = Some(serde_json::from_value(json!({
            "clip":3,"issue":"timbre","at_s":0.25,"reason":"音色偏薄"}))?);
        r.observe(2, &report(Some(2),"c"), Some("m"), Some("c"));
        r.observe(2, &report(None,"d"), Some("m"), Some("d"));
        let sent = ["a".into(),"b".into(),"c".into(),"d".into()];
        r.vote = Some(Vote { preferred:"revision".into(), reason:"音色改善".into(), lyrics:Some(s) });
        assert!(!r.prefer_revision("timbre", "m", &sent).0);
        let s = score("来", "来来来", "")?;
        assert_eq!((s.first_cer, s.revision_cer), (2., 1.));
        r.vote.as_mut().unwrap().lyrics = Some(score("来", "", "来")?);
        assert!(!r.prefer_revision("timbre", "m", &sent[..3]).0);
        assert!(r.prefer_revision("timbre", "m", &sent).0);
        Ok(())
    }

    #[test]
    fn tuning_preference_cannot_override_missing_or_worse_evidence() -> Result<()> {
        let mut r = review();
        r.observe(1, &report(Some(2),"a"), Some("m"), Some("a"));
        r.observe(1, &report(None,"b"), Some("m"), Some("b"));
        r.request = Some(serde_json::from_value(json!({
            "clip":3,"issue":"masking","at_s":0.25,"reason":"总混遮蔽"}))?);
        let sent = ["a".into(),"b".into(),"c".into(),"d".into()];
        r.observe(2, &report(Some(2),"c"), Some("m"), Some("c"));
        assert!(!r.prefer_revision("masking", "m", &sent).0);
        r.observe(2, &report(None,"d"), Some("m"), Some("d"));
        assert!(!r.prefer_revision("masking", "m", &sent).0);
        r.vote = Some(Vote { preferred:"revision".into(), reason:"字头突出".into(), lyrics:None });
        assert!(r.prefer_revision("masking", "m", &sent).0);
        assert!(!r.prefer_revision("masking", "m", &sent[..3]).0);
        assert!(!r.prefer_revision("masking", "changed", &sent).0);
        r.revision_pass.mix.as_mut().unwrap().audition_lufs = Some(-19.);
        assert!(!r.prefer_revision("masking", "m", &sent).0);
        let mix = r.revision_pass.mix.as_mut().unwrap();
        mix.audition_lufs = Some(-20.);
        mix.true_peak_dbtp = -0.2;
        assert!(!r.prefer_revision("masking", "m", &sent).0);
        Ok(())
    }

    #[test]
    #[ignore = "需要同版本引擎"]
    fn tuning_static_recheck_keeps_both_versions_and_later_edits() -> Result<()> {
        use crate::studio::{analysis, workbench::HOSTED_ENGINE_TEST};
        let _engine = HOSTED_ENGINE_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
        let mut wb = Workbench::open(dir.path().join("调音.bar"), true)?;
        let path = dir.path().join("单音.wav");
        let pcm = (0..48000).flat_map(|i| [0.7*(std::f64::consts::TAU * 330. * i as f64 / 48000.).sin(); 2]);
        std::fs::write(&path, analysis::wave(pcm, 48000, None))?;
        let clip = wb.import_audio(None, 0, &path)?;
        let project = wb.project.clone();
        let (track, _) = project.audio_clip(clip).unwrap();
        let mut sandbox = Sandbox::new(&project, None, None, vec![], None);
        let stage = sandbox.dispatch(&wb, "propose_audio_plan", json!({"lanes":[{
            "title":"首稿","track":track.id,"operations":[{"kind":"edit","clip":clip,
                "semitones":1,"gain_db":9-track.mix.db}]}]}))?;
        let mut r = TuningReview::new(&sandbox, &stage["tuning_check"]).unwrap();
        let window = json!({"source":"candidate","track":track.id,"first_bar":1,"last_bar":1});
        let before = sandbox.dispatch(&wb, "analyze_mix", window.clone())?;
        let stamp = MixJob::team_stamp(&wb, sandbox.pending().1)?;
        r.observe(1, &before, Some(&stamp), None);
        let args = json!({"clip":clip,"issue":"clipping","at_s":before["audio"]["waveform"]["peak_s"],
            "reason":"独轨削波","gain_delta_db":-12.});
        let reply = r.call(&wb, &mut sandbox, &[], "propose_tuning_revision", args.clone())?;
        assert_eq!(reply["tuning_check"]["clip"], clip);
        assert!(r.call(&wb, &mut sandbox, &[], "propose_tuning_revision", args).is_err());
        assert_eq!(sandbox.pending().0.len(), 2);
        let after = sandbox.dispatch(&wb, "analyze_mix", window)?;
        r.observe(2, &after, Some(&stamp), None);
        assert!(r.prefer_revision("clipping", &stamp, &[]).0);
        let revised = Candidate { groups: sandbox.pending().0.to_vec() };
        wb.candidate_preview(&revised)?;
        wb.project.master_db -= 1;
        assert!(wb.candidate_preview(&revised).is_err());
        wb.project.master_db += 1;
        sandbox.dispatch(&wb, "propose_mix_adjust", json!({"track":0,"db":-1}))?;
        let mut variants = sandbox.finish();
        assert!(r.finish(&wb, &mut variants, &[]).unwrap().keep_first);
        assert_eq!(variants.len(), 2);
        for (name, draft) in variants {
            let preview = wb.candidate_preview(&draft)?;
            assert_eq!(preview.master_db, -1);
            let db = 9 - track.mix.db - if name == "首稿" { 0 } else { 12 };
            assert_eq!(preview.audio_clip(clip).unwrap().1.gain_centidb, db * 100);
        }
        assert!(wb.project == project && wb.candidate.is_none());
        Ok(())
    }
}
