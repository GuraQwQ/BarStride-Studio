//! 从同一个工程基线构造两个可撤销的方案。选择部分轨道后可再生成组合版。
use super::{
    agent_evidence::ReadEvidence,
    analysis::{MixAnalysis, MixAnalysisRequest, measure_mix},
    arrangement_review::{self, Query},
    resource::ReadScope,
    song::{
        BuiltinEffect, Change, EffectSource, NoteEdit, PluginParameterValue, Song, Track,
        TrackKind, TrackRole,
    },
    workbench::{Candidate, ExcerptSource, PlannedGroup, Workbench},
};
use crate::project::{Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Expression,
    Mix,
    Dynamics,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Pass {
    pub mode: Mode,
    pub tracks: Vec<u32>,
    pub first_bar: u32,
    pub last_bar: u32,
    #[serde(default)]
    pub take_b: Vec<u32>,
    #[serde(default)]
    pub whole_track: bool,
    #[serde(default)]
    pub polish: bool,
    pub target_lufs: Option<f64>,
    pub energy: Option<Vec<u8>>,
    pub rounds: Option<usize>,
    pub render_budget: Option<usize>,
    pub target_peak_dbtp: Option<f64>,
}

fn meter(r: &MixAnalysis) -> Value {
    json!({"lufs":r.audio.integrated_lufs,"rms_dbfs":r.audio.rms_dbfs,"true_peak_dbtp":r.audio.true_peak_dbtp,"clipped":r.audio.clipped_samples,"band_rms_dbfs":r.audio.band_rms_dbfs,
        "crest_db":r.audio.true_peak_dbtp.zip(r.audio.rms_dbfs).map(|(peak,rms)|peak-rms)})
}

fn expression(
    song: &Song,
    t: &Track,
    window: std::ops::Range<u32>,
    b: bool,
) -> Result<Vec<PlannedGroup>> {
    let mut plans = Vec::new();
    let mut total = 0;
    let rule = song.creative_rules.iter().find(|r| r.track == t.id);
    for c in &t.clips {
        let mut changes = Vec::new();
        for n in &song.pattern(c).notes {
            let tick = c.start + n.start;
            if tick < window.start || tick + n.length > window.end {
                continue;
            }
            ensure(!song.clip_agent_locked(c.id), "目标片段已锁定")?;
            let timing = song.timing();
            let bar = timing.bar_at(tick);
            let within = tick - timing.before_bar(bar);
            let beat = crate::project::TICKS_PER_BEAT;
            let accent = within % beat == 0;
            let end_phrase = bar % 4 == 0;
            let mut after = *n;
            let delta = if b {
                if end_phrase {
                    -8
                } else if accent {
                    4
                } else {
                    -4
                }
            } else if within == 0 {
                7
            } else if accent {
                -2
            } else {
                3
            };
            let limit = rule.and_then(|r| r.max_velocity).unwrap_or(127);
            after.velocity = (n.velocity as i32 + delta).clamp(1, i32::from(limit)) as u32;
            if !rule.is_some_and(|r| r.preserve_melody) {
                let percent = if b {
                    if end_phrase { 76 } else { 96 }
                } else if accent {
                    91
                } else {
                    82
                };
                after.length = ((u64::from(n.length) * percent / 100) as u32).max(1);
                if !b && !accent && within % beat >= beat / 2 {
                    after.start += (n.length - after.length).min(beat / 48);
                }
            }
            if after != *n {
                total += 1;
                ensure(total <= 2048, "单轨变换超过 2048 项，请缩小窗口")?;
                changes.push(Change::EditNote(NoteEdit {
                    clip: c.id,
                    before: *n,
                    after,
                }));
            }
        }
        for chunk in changes.chunks(128) {
            plans.push(PlannedGroup {
                title: format!(
                    "轨道 #{} · {}",
                    t.id,
                    if b { "句尾呼吸" } else { "反拍律动" }
                ),
                rationale: "保留原音高，按小节和拍位重排轻重。".into(),
                depends_on: vec![],
                changes: chunk.to_vec(),
            });
        }
    }
    Ok(plans)
}

fn effect(
    changes: &mut Vec<Change>,
    t: &Track,
    id: &mut u32,
    fx: BuiltinEffect,
    values: &[f64],
) -> Result<()> {
    if t.effects
        .iter()
        .any(|e| e.source == EffectSource::Builtin { effect: fx })
    {
        return Ok(());
    }
    changes.push(Change::AddEffect {
        track: t.id,
        source: EffectSource::Builtin { effect: fx },
    });
    for (i, n) in values.iter().enumerate() {
        changes.push(Change::PluginParameter {
            track: t.id,
            value: PluginParameterValue {
                instrument: false,
                effect_id: Some(*id),
                parameter: i as u32,
                value: (n.clamp(0., 1.) * 1_000_000.).round() as u32,
            },
        });
    }
    *id = id.checked_add(1).ok_or("效果器编号耗尽")?;
    Ok(())
}

fn role_adjustment(t: &Track, probe: &MixAnalysis, master: &MixAnalysis) -> f64 {
    let relative = match t.role {
        Some(TrackRole::Lead) => -4.,
        Some(TrackRole::Drums | TrackRole::Bass) => -6.,
        Some(TrackRole::Pad | TrackRole::Fx) => -14.,
        _ => -9.,
    };
    let levels = master
        .audio
        .integrated_lufs
        .zip(probe.audio.integrated_lufs)
        .or_else(|| master.audio.rms_dbfs.zip(probe.audio.rms_dbfs));
    levels.map_or(0., |(full, part)| (full + relative - part).clamp(-5., 5.))
}

// 独听包含共同的返回与主链，能量和只用于估算补偿，最后仍以整首同窗重渲染为准。
fn compensate(
    tracks: &[&Track],
    probes: &[MixAnalysis],
    master: &MixAnalysis,
    strength: f64,
) -> f64 {
    let (mut before, mut after) = (0., 0.);
    for (t, p) in tracks.iter().zip(probes) {
        let level = p
            .audio
            .integrated_lufs
            .or(p.audio.rms_dbfs)
            .unwrap_or(-100.);
        let power = 10f64.powf(level / 10.);
        before += power;
        after += power * 10f64.powf(strength * role_adjustment(t, p, master) / 10.);
    }
    if before > 0. {
        10. * (after / before).log10()
    } else {
        0.
    }
}

fn balance(
    t: &Track,
    probe: &MixAnalysis,
    master: &MixAnalysis,
    trim: f64,
    b: bool,
    polish: bool,
    next: &mut u32,
) -> Result<Vec<PlannedGroup>> {
    ensure(
        t.mix_automation.is_empty(),
        "自动混音跳过已有混音自动化的轨道，请从请求中移除该轨",
    )?;
    let rms = probe
        .audio
        .rms_dbfs
        .filter(|v| *v > -78.)
        .ok_or("独听窗口太轻或无声，请换窗")?;
    ensure(master.audio.rms_dbfs.is_some(), "主混音无声")?;
    let backing = matches!(
        t.role,
        Some(TrackRole::Pad | TrackRole::Chords | TrackRole::Fx)
    );
    let shape = role_adjustment(t, probe, master);
    let delta = (trim + shape * if b { 0.85 } else { 0.45 })
        .round()
        .clamp(-6., 5.) as i32;
    let mut mix = t.mix;
    mix.db = (mix.db + delta).clamp(-60, 6);
    if b {
        match t.role {
            Some(TrackRole::Bass) => mix.pan = 0,
            Some(TrackRole::Pad | TrackRole::Chords | TrackRole::Fx) if mix.pan.abs() < 20 => {
                mix.pan = if t.role == Some(TrackRole::Chords) {
                    -24
                } else {
                    24
                }
            }
            _ => (),
        }
    }
    let mut changes = vec![];
    if mix != t.mix {
        changes.push(Change::Mix { track: t.id, mix });
    }
    let peak = probe.audio.true_peak_dbtp.unwrap_or(rms);
    if b && polish {
        if backing && probe.audio.band_rms_dbfs[0].is_some_and(|v| v > rms - 9.) {
            effect(
                &mut changes,
                t,
                next,
                BuiltinEffect::HighPass,
                &[(100. - 10.) / 21990.],
            )?;
        }
        if peak - rms > 13. {
            // Tracktion 的阈值存放在线性增益域，比例存倒数，均转换为参数的归一化值。
            let db = (peak - f64::from(t.mix.db) - 6.).clamp(-36., -5.);
            effect(
                &mut changes,
                t,
                next,
                BuiltinEffect::Compressor,
                &[
                    (10f64.powf(db / 20.) - 0.01) / 0.99,
                    0.5 / 0.95,
                    14.7 / 199.7,
                    90. / 290.,
                ],
            )?;
        }
    }
    if changes.is_empty() {
        return Ok(vec![]);
    }
    Ok(vec![PlannedGroup {
        title: format!("轨道 #{} · 电平与空间", t.id),
        rationale: format!(
            "独听 RMS {rms:.1} dBFS，推子 {} → {} dB，声像 {} → {}。",
            t.mix.db, mix.db, t.mix.pan, mix.pan
        ),
        changes,
        depends_on: vec![],
    }])
}

impl Pass {
    pub(super) fn build(&self, wb: &Workbench) -> Result<(Vec<(String, Candidate)>, Value)> {
        let song = &wb.project;
        let mixing = matches!(self.mode, Mode::Mix);
        let dynamic = matches!(self.mode, Mode::Dynamics);
        ensure(dynamic || self.energy.is_none(), "energy 仅用于动态设计")?;
        ensure(
            !dynamic || self.whole_track,
            "自动化作用于轨道，请明确 whole_track",
        )?;
        ensure(
            !mixing || self.whole_track,
            "混音分析限于窗口，修改影响整轨，请明确 whole_track",
        )?;
        ensure(
            (1..=6).contains(&self.tracks.len())
                && self.first_bar > 0
                && self.last_bar >= self.first_bar
                && self.last_bar - self.first_bar < if dynamic { 128 } else { 8 },
            "请选择 1–6 轨，动态设计最多 128 小节，其他模式最多 8 小节",
        )?;
        let target = self.target_lufs.unwrap_or(-18.);
        ensure(
            (-30.0..=-10.0).contains(&target),
            "响度参考须为 −30 至 −10 LUFS",
        )?;
        ensure(
            mixing
                || self.rounds.is_none()
                    && self.render_budget.is_none()
                    && self.target_peak_dbtp.is_none(),
            "轮次、真峰值上限与渲染预算仅用于混音",
        )?;
        let rounds = self.rounds.unwrap_or(1);
        let peak_limit = self.target_peak_dbtp.unwrap_or(-0.5);
        let budget = self.render_budget.unwrap_or(13);
        ensure(
            (1..=4).contains(&rounds)
                && (-12.0..=-0.5).contains(&peak_limit)
                && (!mixing || (self.tracks.len() + 2..=13).contains(&budget)),
            "混音支持 1–4 轮、−12 至 −0.5 dBTP，渲染预算至少为轨数加二、最多 13",
        )?;
        let mut tracks = vec![];
        for (i, id) in self.tracks.iter().enumerate() {
            ensure(!self.tracks[..i].contains(id), "轨道重复")?;
            let t = song
                .tracks
                .iter()
                .find(|t| t.id == *id)
                .ok_or("轨道不存在")?;
            ensure(
                t.frozen.is_none() && t.kind != TrackKind::Bus && !t.mix.muted,
                "轨道已冻结、静音或为总线",
            )?;
            ensure(
                !(mixing || dynamic)
                    || !song
                        .creative_rules
                        .iter()
                        .any(|r| r.track == *id && r.hold_mix),
                "该轨混音受保护",
            )?;
            if dynamic {
                ensure(
                    !t.clips.iter().any(|c| song.clip_agent_locked(c.id)),
                    "轨道包含受保护片段",
                )?;
            }
            tracks.push(t);
        }
        ensure(
            self.take_b.len() < tracks.len()
                && self
                    .take_b
                    .iter()
                    .enumerate()
                    .all(|(i, id)| self.tracks.contains(id) && !self.take_b[..i].contains(id)),
            "组合轨道必须是所选轨道的真子集",
        )?;
        let req = MixAnalysisRequest {
            first_bar: self.first_bar,
            last_bar: self.last_bar,
            source: ExcerptSource::Original,
            track: None,
            output: Default::default(),
        };
        let window = req.range(song)?;
        ensure(
            dynamic
                || song.timing().seconds(window.end) - song.timing().seconds(window.start) <= 24.,
            "请缩短测量窗口至 24 秒以内",
        )?;
        let query = Query {
            first_bar: Some(self.first_bar),
            last_bar: Some(self.last_bar),
            ..Default::default()
        };
        let original = arrangement_review::inspect(song, query)?;
        let contour = dynamic
            .then(|| {
                super::dynamics::Contour::new(
                    song,
                    self.first_bar,
                    self.last_bar,
                    self.energy.as_deref(),
                )
            })
            .transpose()?;
        let windows = contour
            .as_ref()
            .map(|c| {
                c.windows()
                    .into_iter()
                    .map(|bar| MixAnalysisRequest {
                        first_bar: bar,
                        last_bar: bar,
                        ..req
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_else(|| vec![req]);
        let measure = |s: &Song, source: ExcerptSource| {
            windows
                .iter()
                .map(|r| measure_mix(wb, s, MixAnalysisRequest { source, ..*r }))
                .collect::<Result<Vec<_>>>()
        };
        let originals = measure(song, ExcerptSource::Original)?;
        let before = &originals[0];
        let mut probes = vec![];
        if mixing {
            for id in &self.tracks {
                probes.push(measure_mix(
                    wb,
                    song,
                    MixAnalysisRequest {
                        track: Some(*id),
                        ..req
                    },
                )?);
            }
        }
        let trim = (target - before.audio.integrated_lufs.unwrap_or(target)).clamp(-4., 3.);
        let trims = [0.45, 0.85].map(|s| trim - compensate(&tracks, &probes, before, s));
        let mut variants = vec![];
        let mut reports = vec![];
        let mut rejected = vec![];
        let mut renders = windows.len() + probes.len();
        let reference = ReadEvidence::Resource(ReadScope::Mix.capture(song)?);
        let count = if self.take_b.is_empty() { 2 } else { 3 };
        let mut history = vec![];
        let mut stop = "round_limit";
        let mut best: Option<(usize, usize, f64, f64)> = None;
        let mut correction = 0.;
        // 首轮同窗比较，随后仅从原工程重建最佳方案，防止重复串入压缩器。
        for trial in 0..count + rounds - 1 {
            let round = 1 + trial.saturating_sub(count - 1);
            if mixing && renders >= budget {
                stop = "render_budget";
                break;
            }
            let index = if round == 1 {
                trial
            } else {
                let Some((_, choice, error, step)) = best else {
                    stop = "no_safe_trial";
                    break;
                };
                if error <= 0.5 {
                    stop = "target";
                    break;
                }
                if step.abs() < 0.5 {
                    stop = "headroom";
                    break;
                }
                correction += step;
                choice
            };
            let mut groups = vec![];
            let mut staged = song.clone();
            let title = match (mixing, index) {
                (_, 2) => "分轨组合",
                (_, 0) if dynamic => "细微动态",
                (_, _) if dynamic => "段落起伏",
                (true, 0) => "电平平衡",
                (true, 1) => "空间与动态",
                (false, 0) => "反拍律动",
                _ => "句尾呼吸",
            };
            for (i, t) in tracks.iter().enumerate() {
                let b = index == 1 || index == 2 && self.take_b.contains(&t.id);
                let mut next = staged.next_id;
                let plans = if let Some(c) = &contour {
                    c.plan(wb, t, b)?
                } else if mixing {
                    balance(
                        t,
                        &probes[i],
                        before,
                        trims[usize::from(b)] + correction,
                        b,
                        self.polish,
                        &mut next,
                    )?
                } else {
                    expression(song, t, window.clone(), b)?
                };
                for mut plan in plans {
                    super::tool_contract::budget(
                        "batch_groups",
                        groups.len(),
                        1,
                        wb.group_limits.batch,
                    )?;
                    if !groups.is_empty() {
                        plan.depends_on.push(groups.len() as u32)
                    }
                    Workbench::append_group(&mut staged, &mut groups, plan)?;
                    let g = groups.last_mut().unwrap();
                    if g.id == 1 {
                        g.read_evidence.push(reference.clone());
                    }
                    g.charge([0, 0]);
                }
            }
            if groups.is_empty() {
                rejected.push(json!({"title":title,"round":round,"reason":"unchanged"}));
                if round > 1 {
                    stop = "unchanged";
                    break;
                }
                continue;
            }
            wb.group_limits.check(&groups, 0, [0, 0])?;
            let candidate = Candidate { groups };
            let preview = wb.candidate_preview(&candidate)?;
            let measured = measure(&preview, ExcerptSource::Candidate)?;
            renders += measured.len();
            let after = &measured[0];
            let delta = after.audio.integrated_lufs.map(|l| target - l);
            if mixing {
                history.push(json!({"round":round,"title":title,"correction_db":correction,"meter":meter(after),"target_error_lu":delta.map(|v|-v)}));
            }
            if let Some(bad) = measured
                .iter()
                .find(|m| {
                    m.audio.clipped_samples > 0
                        || m.audio.true_peak_dbtp.is_some_and(|p| p > peak_limit)
                })
                .or_else(|| {
                    measured
                        .iter()
                        .all(|m| m.audio.true_peak_dbtp.is_none())
                        .then_some(after)
                })
            {
                rejected.push(
                    json!({"title":title,"round":round,"reason":"headroom","meter":meter(bad)}),
                );
                if round > 1 {
                    stop = "headroom";
                    break;
                }
                continue;
            }
            let mut slot = variants.len();
            if let Some(diff) = delta.filter(|_| mixing) {
                let room = peak_limit - after.audio.true_peak_dbtp.unwrap_or(peak_limit);
                let step = diff.clamp(-3., 3.).min(room);
                if let Some((previous, _, error, _)) = best
                    && round > 1
                {
                    if diff.abs() >= error - 0.05 {
                        stop = "no_improvement";
                        rejected.push(
                            json!({"title":title,"round":round,"reason":stop,"meter":meter(after)}),
                        );
                        break;
                    }
                    slot = previous;
                }
                if best.is_none_or(|(_, _, error, _)| diff.abs() < error) {
                    best = Some((slot, index, diff.abs(), step));
                }
            } else if round > 1 {
                stop = "unmeasurable";
                break;
            }
            let check = arrangement_review::inspect(&preview, query)?;
            let report = json!({"variant":slot,"round":round,"title":title,"meter":meter(after),"windows":measured.iter().map(meter).collect::<Vec<_>>(),"scores":check["scores"],"groups":candidate.groups.len(),
     "target_error_lu": if mixing {after.audio.integrated_lufs.map(|x|x-target)} else {None},
     "take_b":if index==2{&self.take_b[..]}else if index==1{&self.tracks[..]}else{&[][..]}});
            if slot == variants.len() {
                reports.push(report);
                variants.push((title.to_string(), candidate));
            } else {
                reports[slot] = report;
                variants[slot] = (title.to_string(), candidate);
            }
        }
        ensure(
            !variants.is_empty(),
            "没有可安全试听的方案，请检查选区与电平余量",
        )?;
        let mut recommendation = None;
        if let Some((slot, _, error, _)) = best {
            let baseline = before.audio.clipped_samples == 0
                && before.audio.true_peak_dbtp.is_some_and(|p| p <= peak_limit)
                && before
                    .audio
                    .integrated_lufs
                    .is_some_and(|v| (v - target).abs() <= error);
            recommendation = Some(if baseline { "original" } else { "candidate" });
            if rounds > 1 {
                variants.swap(0, slot);
                reports.swap(0, slot);
                reports[0]["variant"] = json!(0);
                reports[slot]["variant"] = json!(slot);
            }
            if error <= 0.5 && stop == "round_limit" {
                stop = "target";
            }
        }
        Ok((
            variants,
            json!({"preview_only":true,"before":meter(before),"before_windows":originals.iter().map(meter).collect::<Vec<_>>(),"contour":contour.as_ref().map(|c|c.report()),"scores_before":original["scores"],"variants":reports,
    "track_meters":probes.iter().map(|r|json!({"track":r.track,"level":meter(r)})).collect::<Vec<_>>(),
    "optimization":mixing.then(||json!({"history":history,"target_lufs":target,"target_peak_dbtp":peak_limit,"render_budget":budget,
        "stop":stop,"best_variant":best.map(|b|if rounds>1{0}else{b.0}),"recommendation":recommendation})),
    "rejected":rejected,"renders":renders,"whole_track":mixing || dynamic,"first_bar":self.first_bar,"last_bar":self.last_bar}),
        ))
    }
}

impl super::session::StudioSession {
    pub fn propose_studio_pass(&mut self, context: &str, pass: Pass) -> Result<Value> {
        self.check_proposal_ready()?;
        if self.context_id()? != context {
            return Err(super::tool_contract::fault(
                "STALE_CONTEXT",
                "snapshot",
                "请刷新工程上下文",
            ));
        }
        ensure(self.workbench.candidate.is_none(), "请先处理已有候选")?;
        let (plans, mut report) = pass.build(&self.workbench)?;
        self.workbench.install_variants(plans, false)?;
        self.conversations
            .claim_candidate(&mut self.workbench, None)?;
        report["candidate_version"] = json!(self.workbench.candidate_version_id()?);
        Ok(report)
    }
}
