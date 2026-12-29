use super::*;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Rework {
    status: String,
    task: Option<usize>,
    first_bar: Option<u32>,
    last_bar: Option<u32>,
    first_review: Review,
    reason: Option<String>,
}

impl Team {
    pub(super) fn running_rework(&self) -> Option<&Rework> {
        self.rework.as_ref().filter(|r| r.status == "running")
    }

    pub(super) fn rework_bars(&self) -> Option<[u32; 2]> {
        self.running_rework()?.first_review.bars
    }

    pub(super) fn rework_baseline(&self, wb: &Workbench) -> Result<Option<Song>> {
        if self.running_rework().is_none() { return Ok(None); }
        let old = self.previous.as_ref().ok_or("缺少首稿，无法进行同窗复测")?;
        ensure(old.stamp.as_ref() == Some(&self.media_stamp(wb)?), "复测素材已变化，请恢复首稿后重新复核")?;
        let mut draft = self.clone();
        draft.results.clone_from(&old.results);
        draft.plan.parts.clone_from(&old.parts);
        Ok(Some(wb.candidate_preview(&draft.candidate(wb)?)?))
    }

    pub(super) fn discard_unreviewed_rework(&mut self) -> Result<()> {
        if self.running_rework().is_some() || self.patch.is_some_and(|(slot,_)|self.results.get(slot).is_some_and(Option::is_none)) {
            // 局部回复尚未完成时，以整份已复核的前版接续手改，不能把授权扩成整段。
            let old=self.previous.take().ok_or("缺少返工前的首稿")?;
            if old.pinned { self.previous=Some(old.clone()); }
            self.results=old.results;
            if !old.parts.is_empty() {self.plan.parts=old.parts;}
            if !old.inputs.is_empty() {
                self.inputs=old.inputs;
                self.mix_tracks=old.mix_tracks;
            }
            self.patch = None;
            self.redo_guidance = None;
            self.focus = None;
            self.rework = None;
            self.meter = None;
            self.stamp = None;
        }
        Ok(())
    }

    // 同一段音乐在不同分工中的相对起点可能不同。
    pub(super) fn patch_for(&self, song: &Song, slot: usize) -> Option<[u32; 2]> {
        if let Some((_, span)) = self.patch.filter(|(i, _)| *i == slot) {
            return Some(span);
        }
        let [lo, hi] = self.running_rework()?.first_review.bars?;
        let (first, last) = self.plan.span(self.plan.parts.get(slot)?);
        if first > hi || last < lo {
            return None;
        }
        let time = song.timing();
        let origin = time.before_bar(first);
        Some([
            time.before_bar(first.max(lo)) - origin,
            time.before_bar(last.min(hi) + 1) - origin,
        ])
    }

    fn prepare_rework(
        &self,
        wb: &Workbench,
        quota: threads::Quota,
        started: usize,
        memory: bool,
    ) -> Result<Self> {
        ensure(self.error.is_none(), "请先核实复核请求用量")?;
        let r = self.rework.as_ref().ok_or("缺少复核记录")?;
        let slot = r.task.ok_or("未指定返工声部")?;
        let p = self.plan.parts.get(slot).ok_or("返工任务无效")?;
        let (first, last) = self.plan.span(p);
        let [a, b] = r.first_review.bars.ok_or("未指定返工小节")?;
        ensure(
            first <= a && a <= b && b <= last && b - a < 4,
            "自动返工限同一任务内连续 1–4 小节",
        )?;
        ensure(
            p.notes.is_none() && p.points.is_none(),
            "导入声部需手动返工",
        )?;
        ensure(self.stamp == Some(self.media_stamp(wb)?), "测量依赖已变化")?;
        let mut next = self.clone();
        next.remember_review();
        next.focus = Some(slot);
        next.patch = Some((
            slot,
            self.patch_for(&wb.project, slot).ok_or("缺少返工范围")?,
        ));
        next.redo_guidance = Some((slot, r.first_review.summary.clone()));
        next.invalidate(&[slot]);
        let mut refresh = vec![];
        for (i, p) in next.plan.parts.iter().enumerate() {
            if next.results[i].is_some() {
                continue;
            }
            ensure(
                !p.role.whole() && p.controller.is_none() && !p.overlay,
                "关联配器、表情、混音或手工叠写需手动返工",
            )?;
            if next.patch_for(&wb.project, i).is_none() {
                next.results[i] = self.results[i].clone();
            } else {
                if p.replace {
                    let (_, clip) = wb.project.clip(p.clip).ok_or("改编片段已移除")?;
                    let pattern = wb.project.pattern(clip);
                    let (a, b) = self.plan.span(p);
                    let range = wb.project.timing().bars(a, b);
                    // 按顺序替换音符会重分配 ID，增删窗内音符可能牵动窗外的逐音表情。
                    ensure(
                        !pattern.notes.iter().any(|n| {
                            range.contains(&(clip.start + n.start))
                                && pattern.expression.contains_key(&n.id)
                        }),
                        "改编含逐音表情，请手动核对",
                    )?;
                }
                refresh.push(i);
            }
        }
        next.plan.validate(&wb.project)?;
        next.check_locks(wb, self)?;
        ensure(
            self.plan
                .batch_size
                .is_none_or(|max| started + refresh.len() <= max),
            "本批剩余名额不足",
        )?;
        let report = next.preview_report(wb, vec![], refresh.clone(), quota,memory)?;
        if let Some(reason) = report["conflicts"][0]["reason"].as_str() {
            return Err(reason.to_owned().into());
        }
        // 将首轮实际用量和复核提示长度纳入预检。派发时仍逐次核算真实余额。
        // 用首稿预估尚未生成的谱面，包含对照窗口、上游摘要和音频。
        next.results.clone_from(&self.results);
        next.meter.clone_from(&self.meter);
        let mut estimate = next.request_prompt(&wb.project, self.results.len(),memory).len() as u64
            + 384
            + r.first_review.summary.len() as u64
            + 64;
        if self.plan.review_audio {
            estimate += report["audio_attachments"].as_u64().unwrap_or(0) * AUDIO_WINDOW_TOKENS;
        }
        for &i in &refresh {
            let used = self
                .attempts
                .iter()
                .rev()
                .find(|a| !a.reviewer && a.slot == i)
                .map_or(0, |a| a.tokens);
            estimate =
                estimate.saturating_add(used.max(next.request_prompt(&wb.project, i,memory).len() as u64 + 384));
        }
        next.meter = None;
        for i in refresh {
            next.results[i] = None;
        }
        ensure(
            self.available_tokens(quota)? >= estimate,
            "剩余令牌不足以预留返工和再次复核",
        )?;
        next.id = fresh_id()?;
        next.passes.push(Pass {
            id: next.id.clone(),
            title: next.title.clone(),
            kind: "auto_rework".into(),
            sources: vec![self.id.clone()],
            first_attempt: self.attempts.len(),
            first_render: self.renders,
        });
        Ok(next)
    }

    pub(super) fn after_review(
        &mut self,
        wb: &Workbench,
        quota: threads::Quota,
        started: usize,
        memory: bool,
    ) -> Result<()> {
        let review = self.review.as_ref().ok_or("缺少复核意见")?;
        if self.running_rework().is_some() {
            let first = self.previous.as_mut().ok_or("缺少返工前的首稿")?;
            let r = self.rework.as_mut().unwrap();
            let changed = r
                .task
                .and_then(|i| {
                    self.results
                        .get(i)?
                        .as_ref()?
                        .notes
                        .as_ref()
                        .zip(first.results.get(i)?.as_ref()?.notes.as_ref())
                })
                .is_some_and(|(a, b)| Answer::first_change(a, b).is_some());
            let same_media = first.stamp.is_some() && first.stamp == self.stamp;
            let matched = self.meter.as_ref().is_some_and(|m| m["comparison"]["matched"] == true);
            if same_media && matched && changed && !review.revise && review.improved == Some(true) {
                r.status = "revised".into();
            } else {
                // 两版均已复核，保留备选供用户试听。换新 ID，避免过期操作命中。
                let id = fresh_id()?;
                r.status = "kept".into();
                r.reason = Some(if !same_media {
                    "两轮测量使用的素材不同，请重新复核首稿".into()
                } else if !matched {
                    "同窗等响复测不可用，保留首稿供试听".into()
                } else if !changed {
                    "目标声部没有变化，保留首稿".into()
                } else {
                    review.summary.clone()
                });
                first.key = std::mem::replace(&mut self.id, id);
                std::mem::swap(&mut self.results, &mut first.results);
                std::mem::swap(self.review.as_mut().unwrap(), &mut first.review);
                std::mem::swap(&mut self.meter, &mut first.meter);
                std::mem::swap(&mut self.stamp, &mut first.stamp);
                self.focus = None;
            }
        } else if self.plan.auto_rework
            && self.rework.is_none()
            && self.previous.is_none()
            && self.history.is_empty()
        {
            self.plan.auto_rework = false;
            if !review.revise {
                return Ok(());
            }
            self.rework = Some(Rework {
                status: "running".into(),
                task: review.targets.first().copied(),
                first_bar: review.bars.map(|b| b[0]),
                last_bar: review.bars.map(|b| b[1]),
                first_review: review.clone(),
                reason: None,
            });
            match self.prepare_rework(wb, quota, started,memory) {
                Ok(next) => {
                    *self = next;
                    return Ok(());
                }
                Err(e) => {
                    let r = self.rework.as_mut().unwrap();
                    r.status = "skipped".into();
                    r.reason = Some(e.to_string());
                }
            }
        }
        Ok(())
    }

    pub(super) fn review_brief(&self, song: &Song) -> String {
        let Some(r) = self.running_rework() else {
            return if self.plan.auto_rework {
                "确有局部缺陷才设 revise=true，targets 最先列最需要修改的写谱任务。可定位时另给 bars:[首小节,末小节]，用任务范围内连续 1–4 个工程小节，含两端。说清如何改、应保留什么；全局问题不要给 bars。".into()
            } else {
                String::new()
            };
        };
        let Some(v) = &self.previous else {
            return String::new();
        };
        let prior: Vec<_> = r
            .task
            .into_iter()
            .chain((0..v.results.len()).filter(|i| Some(*i) != r.task))
            .filter_map(|i| {
                let [lo, hi] = self.patch_for(song, i)?;
                let window = |results: &[Option<Answer>]| {
                    let notes = results.get(i)?.as_ref()?.notes.as_ref()?;
                    Some(
                        notes
                            .iter()
                            .copied()
                            .filter(|n| n[0] < hi && n[0].saturating_add(n[1]) > lo)
                            .collect::<Vec<_>>(),
                    )
                };
                Some(json!([
                    i,
                    lo,
                    hi,
                    window(&v.results)?,
                    window(&self.results)?
                ]))
            })
            .take(8)
            .collect();
        format!(
            "这是末轮复核。comparison 记录同窗等响复测，增益与复测 LUFS 顺序为首稿、修订稿。仅当本次收到两版附件才能评价听感，否则按谱面和测量说明判断边界。首稿意见 {}，同窗对照[序号,起点tick,终点tick,首稿,修订稿]（音符为任务内起点、长度、音高、力度，目标优先，最多8项）{}，首稿谱面线索 {}。核对改动是否解决具体问题、破坏原动机或挤占呼吸。另给 improved 布尔值，仅有明确净改善才为 true，仍需修改则 revise=true。",
            json!(r.first_review),
            json!(prior),
            v.meter.as_ref().map_or(&Value::Null, |m| &m["phrasing"])
        )
    }
}
