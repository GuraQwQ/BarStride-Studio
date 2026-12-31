//! 分段听辨。仅 Worker 实际送达的正式主混音可用于提议记忆。
use super::*;
use crate::studio::{project_assets, song::TrackKind, transcription::Listen, workbench::MixJob};

#[test]
fn listening_plan_respects_track_and_bar_limits() -> Result<()> {
    let mut song = Song::empty();
    let track = song.apply(Change::AddTrack)?.unwrap();
    let audio = song.apply(Change::AddAudioTrack)?.unwrap();
    song.apply(Change::AddClip {track, start:0, length:song.timing().before_bar(4)})?;
    let mut sandbox = Sandbox::new(&song, None, Some((2, 3)), vec![], None);
    sandbox.write_scope.as_mut().unwrap().track = Some(audio);
    let plan = sandbox.plan_listening(json!({"track":audio}))?;
    assert_eq!(plan["windows"], json!([{"mix":true,"track":audio,"first_bar":2,"last_bar":3}]));
    for args in [json!({}), json!({"track":track}), json!({"track":audio,"first_bar":1}),
        json!({"track":audio,"source":"candidate"})] {
        assert!(sandbox.plan_listening(args).is_err());
    }
    Ok(())
}

impl Sandbox {
    fn mix_window(&self, song: &Song, request: MixAnalysisRequest) -> Result<()> {
        ensure(
            self.clip.is_none() && self.selected_notes.is_empty(),
            "请在全曲或小节范围内听混音",
        )?;
        ensure(
            request.track.is_none_or(|id| song.tracks.iter().any(|t| t.id == id && t.kind != TrackKind::Bus)),
            "请选择 MIDI 或音频来源轨",
        )?;
        let range = request.range(song)?;
        ensure(
            self.anchor
                .as_ref()
                .is_none_or(|a| a.start <= range.start && range.end <= a.end)
                && self.write_scope.as_ref().is_none_or(|s| {
                    s.track.is_none_or(|id| request.track == Some(id))
                        && s.clip.is_none()
                        && s.notes.is_empty()
                        && s.range
                            .as_ref()
                            .is_none_or(|w| w.start <= range.start && range.end <= w.end)
                }),
            "听辨窗口超出选择范围",
        )?;
        Ok(())
    }

    pub(super) fn plan_listening(&self, args: Value) -> Result<Value> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Plan {
            first_bar: Option<u32>,
            last_bar: Option<u32>,
            bars: Option<u32>,
            track: Option<u32>,
            #[serde(default)]
            source: ExcerptSource,
        }
        let plan: Plan = read(args)?;
        let song = match plan.source {
            ExcerptSource::Original => &self.base,
            ExcerptSource::Candidate => self.listening_candidate()?,
        };
        let timing = song.timing();
        let scope = self.anchor.clone().unwrap_or(0..song.end());
        let mut first = plan.first_bar.unwrap_or_else(|| timing.bar_at(scope.start));
        let last = plan
            .last_bar
            .unwrap_or_else(|| timing.bar_at(scope.end.min(song.end()).saturating_sub(1)));
        let bars = plan.bars.unwrap_or(4);
        ensure((1..=16).contains(&bars), "分段长度须为 1–16 小节")?;
        self.mix_window(song, MixAnalysisRequest {
            first_bar: first,
            last_bar: last,
            track: plan.track,
            source: plan.source,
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
            let mut window = json!({"mix":true,"first_bar":first,"last_bar":end});
            if let Some(track) = plan.track { window["track"] = track.into(); }
            if plan.source == ExcerptSource::Candidate { window["source"] = json!(plan.source); }
            windows.push(window);
            first = end + 1;
        }
        Ok(
            json!({"revision":song.revision,"windows":windows,"next_bar":(first<=last).then_some(first)}),
        )
    }

    fn listening_candidate(&self) -> Result<&Song> {
        ensure(self.alternatives.is_empty() && self.groups.iter().any(|g| g.enabled),
            "请指定含单个已启用版本的候选")?;
        Ok(&self.song)
    }

    pub(super) fn mix_projection(&self, wb: &Workbench, req: MixAnalysisRequest)
        -> Result<(std::borrow::Cow<'_, Song>, Option<String>)> {
        use std::borrow::Cow;
        ensure(wb.project.revision == self.base.revision, "工程已修改，请重新发送分析请求")?;
        let (song, version) = match req.source {
            ExcerptSource::Original => (Cow::Borrowed(&self.base), None),
            ExcerptSource::Candidate => {
                self.listening_candidate()?;
                let candidate = Candidate { groups: self.groups.clone() };
                wb.check_candidate_sources(&candidate)?;
                (Cow::Owned(wb.candidate_preview(&candidate)?), Some(wb.version_for_candidate(&candidate)?))
            }
        };
        self.mix_window(&song, req)?;
        Ok((song, version))
    }

    fn listen_mix(
        &self,
        wb: &Workbench,
        args: Value,
        path: &std::path::Path,
    ) -> Result<Value> {
        ensure(
            args["audio_clip"].is_null() && args["clip"].is_null(),
            "请单独指定混音窗口",
        )?;
        let tuning = args["tuning_review"] == true && args["source"] == "candidate";
        let req: MixAnalysisRequest = read(args)?;
        let (song, version) = self.mix_projection(wb, req)?;
        let song = song.as_ref();
        let stamp = MixJob::team_stamp(wb, song)?;
        let mut excerpt = analysis::listen_mix(wb, song, req, path, tuning)?;
        ensure(
            stamp == MixJob::team_stamp(wb, song)?,
            "渲染期间素材已变化，请重试",
        )?;
        excerpt["media_stamp"] = stamp.into();
        excerpt["candidate_version"] = json!(version);
        Ok(excerpt)
    }

    fn listen_midi(
        &self, wb: &Workbench, clip: u32, request: ExcerptRequest, path: &std::path::Path,
    ) -> Result<Value> {
        use std::borrow::Cow;
        let (mut excerpt, mut song) = if request.source == ExcerptSource::Candidate
            && (!self.groups.is_empty() || self.has_variants())
        {
            let staged = self.listening_candidate()?;
            wb.check_candidate_sources(&Candidate { groups: self.groups.clone() })?;
            (Workbench::clip_excerpt(staged, clip, request)?, Cow::Borrowed(staged))
        } else {
            let (excerpt, edited) = wb.excerpt(clip, request)?;
            (excerpt, edited.map_or(Cow::Borrowed(&wb.project), Cow::Owned))
        };
        if let Some(range) = &self.anchor {
            ensure(range.start <= excerpt.start && excerpt.end <= range.end, "试听窗口超出选择范围")?;
        }
        if let Some(scope) = &self.write_scope && let Some(track) = scope.track {
            ensure(song.clip(clip).is_some_and(|(owner, _)| owner.id == track), "试听轨道超出选择范围")?;
            let song = song.to_mut();
            Workbench::isolate_tracks(song, &[track].into());
            if scope.clip.is_some() {
                let owner = song.track_mut(track)?;
                ensure(owner.frozen.is_none(), "请先解冻再独听 MIDI 片段")?;
                owner.clips.retain(|c| c.id == clip);
                if !scope.notes.is_empty() {
                    let pattern = song.editable_pattern(clip)?;
                    pattern.notes.retain(|n| scope.notes.contains(&n.id));
                    pattern.expression.retain(|id, _| scope.notes.contains(id));
                }
            }
        }
        let pcm = wb.render_measurement(&excerpt, &song)?;
        let levels = analysis::measure(&pcm, &excerpt)?;
        let gain_db = analysis::write_listening_window(&pcm, &levels, path, false)?;
        excerpt.audio_start = excerpt.start;
        let mut result = json!(excerpt);
        result["audio"] = json!(levels);
        result["audition_gain_db"] = gain_db.into();
        Ok(result)
    }

    pub(in crate::studio) fn listen_excerpt(
        &self, wb: &Workbench, mut args: Value, path: &std::path::Path,
    ) -> Result<Value> {
        ensure(self.revision() == wb.project.revision, "工程已修改，请重新听辨")?;
        let mut excerpt = if args["mix"] == true {
            self.listen_mix(wb, args, path)?
        } else {
            ensure(args["track"].is_null(), "独听来源轨请传 mix=true")?;
            let reference = !args["audio_clip"].is_null();
            if reference {
                ensure(args["clip"].is_null() && (args["source"].is_null() || args["source"] == "original"),
                    "原素材试听请单独指定 audio_clip 和 original")?;
                args["clip"] = args["audio_clip"].take();
            }
            let clip: u32 = read(args["clip"].clone())?;
            ensure(self.clip.is_none_or(|id| id == clip), "试听片段超出选择范围")?;
            if reference {
                if let Some(track) = self.write_scope.as_ref().and_then(|s| s.track) {
                    ensure(self.base.audio_clip(clip).is_some_and(|(t, _)| t.id == track), "试听轨道超出选择范围")?;
                }
                read::<Listen>(args)?.render_scoped(wb, path, self.anchor.as_ref())?
            } else {
                self.listen_midi(wb, clip, read(args)?, path)?
            }
        };
        if let Some(range) = &self.anchor {
            ensure(excerpt["start"].as_u64().is_some_and(|v| v >= u64::from(range.start))
                && excerpt["end"].as_u64().is_some_and(|v| v <= u64::from(range.end)),
                "试听窗口超出选择范围")?;
        }
        excerpt["sha256"] = project_assets::file_digest(path)?.0.into();
        Ok(excerpt)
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
            segment["mix"] == true && segment["source"] == "original" && segment["track"].is_null()
                && segment["evidence_id"] == note.evidence_id
                && segment["revision"] == wb.project.revision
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
