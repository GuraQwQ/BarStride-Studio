//! 正式版分段听辨。仅 Worker 的实际音频送达回执可用于提议记忆。
use super::*;
use crate::studio::workbench::MixJob;

impl Sandbox {
    fn mix_window(&self, request: MixAnalysisRequest) -> Result<Range<u32>> {
        ensure(
            self.clip.is_none()
                && request.track.is_none()
                && request.source == ExcerptSource::Original,
            "请在全曲或小节范围内听正式混音",
        )?;
        let range = request.range(&self.base)?;
        ensure(
            self.anchor
                .as_ref()
                .is_none_or(|a| a.start <= range.start && range.end <= a.end)
                && self.write_scope.as_ref().is_none_or(|s| {
                    s.track.is_none()
                        && s.clip.is_none()
                        && s.notes.is_empty()
                        && s.range
                            .as_ref()
                            .is_none_or(|w| w.start <= range.start && range.end <= w.end)
                }),
            "听辨窗口超出选择范围",
        )?;
        Ok(range)
    }

    pub(super) fn plan_listening(&self, args: Value) -> Result<Value> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Plan {
            first_bar: Option<u32>,
            last_bar: Option<u32>,
            bars: Option<u32>,
        }
        let plan: Plan = read(args)?;
        let song = &self.base;
        let timing = song.timing();
        let scope = self.anchor.clone().unwrap_or(0..song.end());
        let mut first = plan.first_bar.unwrap_or_else(|| timing.bar_at(scope.start));
        let last = plan
            .last_bar
            .unwrap_or_else(|| timing.bar_at(scope.end.min(song.end()).saturating_sub(1)));
        let bars = plan.bars.unwrap_or(4);
        ensure((1..=16).contains(&bars), "分段长度须为 1–16 小节")?;
        self.mix_window(MixAnalysisRequest {
            first_bar: first,
            last_bar: last,
            track: None,
            source: ExcerptSource::Original,
            output: Default::default(),
        })?;
        let mut windows = Vec::new();
        while first <= last && windows.len() < crate::studio::tool_contract::AUDIO_EXCERPTS {
            let mut end = last.min(first.saturating_add(bars - 1));
            for section in &song.sections {
                let (a, b) = section.bar_range();
                if first < a {
                    end = end.min(a - 1)
                } else if first <= b {
                    end = end.min(b)
                }
            }
            let start = timing.seconds(timing.before_bar(first - 1));
            while timing.seconds(timing.bars(first, end).end.min(song.end())) - start > 30.0 {
                ensure(end > first, "单小节含预卷超过 30 秒，请用本地分析")?;
                end -= 1;
            }
            windows.push(json!({"mix":true,"first_bar":first,"last_bar":end}));
            first = end + 1;
        }
        Ok(
            json!({"revision":song.revision,"windows":windows,"next_bar":(first<=last).then_some(first)}),
        )
    }

    pub(in crate::studio) fn listen_mix(
        &self,
        wb: &Workbench,
        args: Value,
        path: &std::path::Path,
    ) -> Result<Value> {
        ensure(
            self.revision() == wb.project.revision,
            "工程已修改，请重新听辨",
        )?;
        ensure(
            !args["audio_clip"].is_u64() && !args["clip"].is_u64(),
            "请单独指定混音窗口",
        )?;
        let req: MixAnalysisRequest = read(args)?;
        let range = self.mix_window(req)?;
        let stamp = MixJob::team_stamp(wb, &wb.project)?;
        let (evidence, gain_db) = analysis::listen_mix(wb, req, path)?;
        ensure(
            stamp == MixJob::team_stamp(wb, &wb.project)?,
            "渲染期间素材已变化，请重试",
        )?;
        Ok(
            json!({"mix":true,"source":"original","revision":self.revision(),"first_bar":req.first_bar,
            "last_bar":req.last_bar,"audio_start":range.start,"start":range.start,"end":range.end,
            "audition_gain_db":gain_db,"evidence_id":evidence,"media_stamp":stamp}),
        )
    }

    pub(in crate::studio) fn remember_listening(
        &mut self,
        wb: &Workbench,
        segment: &Value,
        args: Value,
    ) -> Result<Value> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Note {
            evidence_id: String,
            text: String,
        }
        let note: Note = read(args)?;
        let range = read(segment["start"].clone())?..read(segment["end"].clone())?;
        ensure(
            segment["revision"] == wb.project.revision
                && self.revision() == wb.project.revision
                && self.groups.iter().all(CandidateGroup::is_memory_suggestion),
            "请在修改音乐前基于当前正式版记录听辨",
        )?;
        let stamp = MixJob::team_stamp(wb, &wb.project)?;
        ensure(
            segment["media_stamp"] == stamp,
            "听辨来源已变化，请重新听辨",
        )?;
        let text = note.text.trim();
        ensure(
            !text.is_empty() && !text.contains(['\r', '\n']) && text.chars().count() <= 440,
            "单条听辨记录须为 1–440 字单行文本",
        )?;
        let bars = format!("{}–{} 小节", segment["first_bar"], segment["last_bar"]);
        let entry = format!("听辨 · {bars} · r{} · {text}", self.revision());
        if self.song.memory.contains(&entry) {
            return Ok(json!({"already_recorded":true}));
        }
        let mut memory = self.song.memory.clone();
        memory.push(entry);
        let result = self.group(PlannedGroup {
            title: format!("记入分段听辨 · {bars}"),
            rationale: format!(
                "模型收到正式混音 r{} · {bars} · {}",
                self.revision(),
                note.evidence_id
            ),
            depends_on: self
                .groups
                .iter()
                .filter(|g| g.is_memory_suggestion())
                .map(|g| g.id)
                .collect(),
            changes: vec![Change::SetMemory {
                key_signature: self.song.key_signature.clone(),
                memory,
            }],
        })?;
        self.groups
            .last_mut()
            .expect("已追加听辨组")
            .bind_listening(stamp, range);
        Ok(result)
    }
}
