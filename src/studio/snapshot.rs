use serde::Serialize;
use serde_json::{Value, json};

use std::{collections::HashMap, sync::Arc, sync::atomic::{AtomicU64, Ordering}};
use super::{engine::Transport, session::StudioSession, song::{Pattern, Song}};

// 弱引用不阻止历史释放。写时分离会使旧地址失效。
pub(super) type PatternDigests = HashMap<u32,(std::sync::Weak<Pattern>,[u8;32])>;

// 只保留本会话上一份视图。桌面丢失回执或切换工程时，基准不匹配就重发完整乐句表。
#[derive(Default)]
pub(super) struct DesktopPatterns {
    token: u64,
    items: HashMap<String, Arc<Pattern>>,
    tracks: Vec<Value>,
}

impl DesktopPatterns {
    fn register(&mut self, pattern: &Arc<Pattern>) -> String {
        let mut key = pattern.id.to_string();
        while self.items.get(&key).is_some_and(|base| base != pattern) {
            key.insert(0, 'c');
        }
        self.items.entry(key.clone()).or_insert_with(|| pattern.clone());
        key
    }

    fn publish(&mut self, items: Self, base: u64) -> Value {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let reuse = base != 0 && base == self.token;
        let mut payload = serde_json::Map::new();
        for (id, pattern) in &items.items {
            let value = if reuse && self.items.get(id) == Some(pattern) {
                Value::Null
            } else {
                // 桌面按乐句一次解包，避免大工程首帧为每个音符构造 JSON 对象。
                let packed:Vec<_>=pattern.notes.iter().flat_map(|n|[n.id,n.start,n.length,n.pitch,n.velocity]).collect();
                json!({"packed":packed,"midiControls":pattern.midi_controls,"expression":pattern.expression,
                    "stepGrid":pattern.step_grid.as_ref().map(|binding| &binding.grid)})
            };
            payload.insert(id.clone(), value);
        }
        self.items = items.items;
        self.token = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut table = json!({"token": self.token, "base": if reuse {base} else {0}});
        table["items"] = Value::Object(payload);
        table
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransportView {
    tick: f64,
    playing: bool,
    device_ready: bool,
    counting_in: bool,
    instrument_preview_playing: bool,
    instrument_preview_peak: f32,
    peak_left: f32,
    peak_right: f32,
    master_lufs: Option<f32>,
    peak_hold_left: f32,
    peak_hold_right: f32,
    track_peaks: Vec<TrackPeak>,
}

#[derive(Serialize)]
struct TrackPeak {
    id: u32,
    peak: f32,
}

impl From<Transport> for TransportView {
    fn from(transport: Transport) -> Self {
        Self {
            tick: transport.tick,
            playing: transport.playing != 0,
            device_ready: transport.device_ready != 0,
            counting_in: transport.counting_in != 0,
            instrument_preview_playing: false,
            instrument_preview_peak: 0.0,
            peak_left: 0.0,
            peak_right: 0.0,
            master_lufs: None,
            peak_hold_left: 0.0,
            peak_hold_right: 0.0,
            track_peaks: Vec::new(),
        }
    }
}

impl StudioSession {
    pub fn transport(&self) -> TransportView {
        let mut transport = TransportView::from(self.workbench.transport());
        if self.probe.bridged() {
            transport.tick=self.probe.status["tick"].as_f64().unwrap_or_default();
            transport.playing=true;
            return transport;
        }
        let preview = self.workbench.engine.instrument_preview_state();
        transport.instrument_preview_playing = preview.playing != 0;
        transport.instrument_preview_peak = preview.peak;
        [transport.peak_left, transport.peak_right] = self.workbench.engine.stereo_level(0);
        let meter = self.workbench.engine.master_meter();
        transport.master_lufs = meter.lufs.is_finite().then_some(meter.lufs);
        transport.peak_hold_left = meter.left;
        transport.peak_hold_right = meter.right;
        transport.track_peaks = self
            .workbench
            .project
            .tracks
            .iter()
            .map(|track| TrackPeak {
                id: track.id,
                peak: self.workbench.engine.level(track.id),
            })
            .collect();
        transport
    }

    pub fn review_id(&self) -> crate::project::Result<Option<String>> {
        self.workbench.review_id()
    }

    // 轮询不返回编辑凭证，避免重复散列整首工程和候选。
    pub fn isolated_status(&self)->Vec<Value>{
        let wb=&self.workbench;
        if !wb.engine.has_isolated_effects(){return Vec::new();}
        wb.project.vst3_slots().filter(|(t,s,_,_)|wb.engine.is_isolated_effect(*t,*s)).map(|(track,slot,_,_)|{
            let info=wb.engine.plugin_info(track,slot).ok();
            let report=info.as_ref().map(|v|&v["isolation"]);
            json!({"track":track,"slot":slot,"status":report.and_then(|v|v["status"].as_str()).unwrap_or("unavailable"),
                "automation_lanes":report.map(|v|&v["automation_lanes"]),"automation_writes":report.map(|v|&v["automation_writes"]),
                "midi_lost":report.map(|v|&v["midi_lost"]),"wet_frames":report.map(|v|&v["wet_frames"]),"dry_frames":report.map(|v|&v["dry_frames"])})
        }).collect()
    }

    pub fn activity(&self) -> Value {
        let wb=&self.workbench;
        let thread=self.conversations.active();
        json!({"revision":wb.project.revision,"isolated_effects":self.isolated_status(),"edit_timings":wb.timings,"playback_revision":wb.playback_revision,"sync_error":wb.sync_error,"active_thread":self.conversations.active_id(),"saving":wb.saving(),"autosaving":wb.autosaving(),"save_error":wb.save_error,"saved_revision":wb.saved_revision,
            "busy":self.conversations.busy(),"task":{"running":thread.is_running() || thread.goal_running(),"error":thread.error},
            "team":thread.team_view(),"probe":self.probe.status,"export":self.export_job.as_ref().map(|j|j.activity()),
            "render_queue_recovery":self.queue_recovery,
            "long_analysis_running":self.long_analysis.running(),"separation":self.separation.status(),
            "stretch_processing":wb.stretch_processing(),"humming_processing":wb.humming_processing(),
            "difference_job":wb.difference.status()})
    }

    pub fn context_id(&self) -> crate::project::Result<String> {
        use sha2::{Digest, Sha256};
        let wb = &self.workbench;
        let mut cache=self.context_patterns.borrow_mut();
        let mut head=wb.project.clone();
        let mut hashes=Vec::with_capacity(head.patterns.len());
        for pattern in head.patterns.drain(..) {
            let hash=if let Some((old,digest))=cache.get(&pattern.id)
                && old.upgrade().is_some_and(|p|Arc::ptr_eq(&p,&pattern)) {
                *digest
            }else{
                let digest=Sha256::digest(serde_json::to_vec(&pattern)?).into();
                cache.insert(pattern.id,(Arc::downgrade(&pattern),digest));
                digest
            };
            hashes.push(hash);
        }
        cache.retain(|_,(p,_)|p.strong_count()>0);
        let bytes = serde_json::to_vec(&(&wb.path, &head, hashes, wb.review_id()?,
            &wb.candidate_thread, self.conversations.active().draft_view(wb), self.conversations.active_id(), self.conversations.memory_enabled()))?;
        Ok(super::tool_contract::version_id("ctx", &Sha256::digest(bytes)))
    }

    pub fn cli_context(&self, thread_id: Option<&str>) -> crate::project::Result<Value> {
        let wb = &self.workbench;
        let active = self.conversations.active_id();
        let id = thread_id.unwrap_or(active);
        let thread = self.conversations.active();
        let mut state = json!({
            "safe_plugins":wb.engine.safe_mode(),"interrupted_load":wb.engine.interrupted_load,
            "has_isolated_effects":wb.engine.has_isolated_effects(),
            "isolated_slots":wb.project.vst3_slots().filter(|(t,s,_,_)|wb.engine.is_isolated_effect(*t,*s)).map(|(t,s,_,_)|json!({"track":t,"slot":s})).collect::<Vec<_>>(),
            "skipped_plugins":wb.engine.skipped_plugins(&wb.project).map(|(track,slot,path)|json!({"track":track,"slot":slot,"path":path})).collect::<Vec<_>>(),
            "memory_enabled": self.conversations.memory_enabled(),
            "creative_rules":wb.project.creative_rules, "group_limits":wb.group_limits, "project_path":wb.path.to_string_lossy(),
            "context_id":self.context_id()?,
            "revision":wb.project.revision, "saved_revision":wb.saved_revision,"saving":wb.saving(),"autosaving":wb.autosaving(),
            "playback_revision":wb.playback_revision, "save_error":wb.save_error,"sync_error":wb.sync_error,
            "candidate_review_id":wb.review_id()?, "candidate_version":wb.candidate_version_id()?, "candidate_thread":wb.candidate_thread,
            "thread_id":id, "active_thread":active, "perception":self.conversations.perception(id)?,
            "busy":self.conversations.busy() || self.conversations.goal_busy(),
            "recording":wb.recording.is_some() || wb.recording_pending(),
            "layout":wb.project.layout,"track_inputs":wb.inputs,"bank_active":wb.bank_active,"automation_write":wb.gesture.as_ref().map(|g|g.view()),"punch_end":wb.punch_end,
            "recording_pending":wb.recording_pending(),
            "stretch_processing":wb.stretch_processing(), "stretch_error":wb.stretch_error,
            "humming_processing":wb.humming_processing(), "humming_error":wb.humming_error,
            "difference_job":wb.difference.status(),
            "separation":self.separation.status(),
            "processing":self.long_analysis.running() || wb.stretch_processing() || wb.humming_processing() || self.separation.running(),
            "export":self.export_job, "can_undo":wb.can_undo(), "can_redo":wb.can_redo()
        });
        state["render_queue_recovery"] = json!(self.queue_recovery);
        if active == id {
            state["recoverable_candidate"] = json!(thread.draft_view(wb));
            state["script_replay"] = self.script_replay_view();
            state["task"] = json!({"running":thread.is_running(), "active":thread.active_task(),
                "pending":thread.pending_task(), "error":thread.error});
        }
        state["portable_plugins"]=json!(wb.portable && !super::engine::Engine::safe_plugins() && !wb.engine.interrupted_load);
        state["probe"]=self.probe.status.clone();
        state["long_analysis"]=self.long_analysis.status(wb);
        if let Some(candidate) = &wb.candidate {
            let [items,bytes]=super::tool_contract::usage(&candidate.groups);
            state["batch_used"]=json!({"groups":candidate.groups.len(),"bytes":bytes,"items":items});
            state["read_sets"] = json!(candidate.groups.iter().filter(|g| g.enabled).map(|g| json!({
                "group":g.id, "reads":g.read_evidence.iter().filter_map(|r| match r {
                    super::agent_evidence::ReadEvidence::Resource(e)=>Some(e), _=>None
                }).collect::<Vec<_>>() })).collect::<Vec<_>>());
            state["candidate_range"] = json!(candidate.range());
            state["write_scopes"] = json!(candidate.groups.iter().filter(|g| g.enabled)
                .map(|g| json!({"group":g.id,"scope":g.write_scope})).collect::<Vec<_>>());
            state["enabled_groups"] = json!(candidate.groups.iter().filter(|g| g.enabled)
                .map(|g| g.id).collect::<Vec<_>>());
        }
        Ok(state)
    }

    pub fn compact_result(&self, target: &Value) -> crate::project::Result<Value> {
        let mut state = self.cli_context(target["thread_id"].as_str())?;
        match target["kind"].as_str() {
            Some("configure_audio" | "audio_devices") => state["audioDevices"] = json!(self.workbench.engine.devices.status()),
            Some("relink_asset" | "refresh_assets") => state["assets"] = json!(self.workbench.project.assets),
            Some("measure_loopback")=>state["loopback"]=json!(self.loopback),
            Some("collect_project")=>state["collection"]=json!(self.collection),
            Some("preflight_export")=>state["preflight"]=json!(self.preflight),
            Some("verify_package"|"restore_folder")=>state["package_check"]=json!(self.package_check),
            Some("get_plugin_parameters") => state["plugin_parameters"] = json!(self.plugin_parameters),
            Some("scan_plugins") => {
                state["plugins"] = json!(self.plugins);
                state["scan_failures"] = json!(self.workbench.engine.scan_failures());
            }
            _ => {}
        }
        Ok(state)
    }

    pub fn snapshot(&mut self) -> Value {
        self.snapshot_view(None)
    }

    pub fn desktop_snapshot(&mut self, base: Option<u64>) -> Value {
        let Some(base) = base else { return self.snapshot(); };
        let mut patterns = DesktopPatterns::default();
        let mut view = self.snapshot_view(Some(&mut patterns));
        if let Some(sandbox) = self.conversations.active().live_preview()
            && sandbox.revision() == self.workbench.project.revision
            && !sandbox.has_variants()
            && let Some(group) = sandbox.pending().0.last()
        {
            let song = sandbox.pending().1;
            let clip = song.clip(group.clip).and_then(|(_, clip)| {
                let pattern = song.patterns.iter().find(|p| p.id == clip.pattern)?;
                Some(json!({"id":clip.id,"start":clip.start,"length":pattern.length,
                    "agentLocked":song.clip_agent_locked(clip.id),"sharedPattern":false,
                    "patternKey":patterns.register(pattern)}))
            });
            view["agentPreview"] = json!({"token":sandbox.preview_id(),"track":group.track,
                "group":group.id,"title":group.title,"clip":clip,"edits":group.edits});
        }
        let table=self.desktop_patterns.publish(patterns,base);
        // 必须同时校验乐句内容。只改音符时轨道元数据和乐句键可能完全不变。
        if let Some(rows)=view["project"]["tracks"].as_array_mut(){
            let cache=&mut self.desktop_patterns.tracks;
            cache.truncate(rows.len());
            for (i,row) in rows.iter_mut().enumerate(){
                if i==cache.len(){cache.push(row.clone());}
                else if table["base"]!=0 && *row==cache[i] && row["clips"].as_array().is_some_and(|clips|clips.iter().all(|clip|
                    clip["patternKey"].as_str().is_none_or(|id|table["items"].get(id).is_some_and(Value::is_null)))) {
                    *row=Value::Null;
                }else{cache[i]=row.clone();}
            }
        }
        view["patternTable"] = table;
        view
    }

    fn snapshot_view(&mut self, mut patterns: Option<&mut DesktopPatterns>) -> Value {
        self.poll();
        let transport = self.transport();
        let workbench = &self.workbench;
        let song = &workbench.project;
        let mut plugin_info = Vec::new();
        for track in song.tracks.iter().filter(|track| track.frozen.is_none()) {
            for (slot, _, uid) in track.vst3_slots() {
                if let Ok(mut info) = workbench.engine.plugin_info(track.id, slot) {
                    info["class_uid"] = json!(uid);
                    info["pendingMigration"] = json!(uid.is_none());
                    plugin_info.push(info);
                }
            }
        }
        for (slot, _, uid) in song.master_vst3_slots() {
            if let Ok(mut info) = workbench.engine.plugin_info(0, slot) {
                info["class_uid"] = json!(uid);
                info["pendingMigration"] = json!(uid.is_none());
                plugin_info.push(info);
            }
        }
        let mut tracks = track_views(song, &transport.track_peaks, patterns.as_deref_mut());
        for (track, view) in song.tracks.iter().zip(&mut tracks) {
            if workbench.audition.as_ref().is_none_or(|item| !item.candidate) {
                view["instrumentFallback"] = json!(workbench.engine.instrument_fallback(track.id));
            }
        }
        let candidate =
            workbench.candidate.as_ref().map(|candidate| {
                let range = candidate.range();
                let (statuses, preview) = workbench.project_candidate(candidate);
                let groups: Vec<_> = candidate.groups.iter().zip(statuses).map(|(group, status)| {
                    let range = group.range();
                    let created = status.as_ref().ok().copied().flatten().filter(|_| preview.is_ok());
                    let (track, clip) = created.unwrap_or((group.track, group.clip));
                    let mut entry = json!({ "id": group.id, "enabled": group.enabled, "fresh": status.is_ok(), "dependsOn": group.depends_on,
                        "title": group.title, "impact":group.impact(song, created), "rationale": group.rationale, "clip": clip, "track": track, "clipStart": group.clip_start,
                        "start": range.start, "end": range.end, "edits": group.edits, "details": group.details() });
                    if group.humming.is_some() { entry["transcription"] = json!(true); entry["transcriptionEvidence"]=super::transcription::summary(group); entry["doubtfulNotes"]=super::transcription::doubtful_notes(song,group); }
                    if let Some(tone) = &group.tone {
                        entry["toneEvidence"] = json!(tone);
                        if group.enabled && status.is_ok() && preview.is_ok() {
                            entry["rationale"] = json!(format!("{} {}", tone.summary(), group.rationale).trim());
                        }
                    }
                    if let Err(issue) = status { entry["issue"] = json!(issue); }
                    if group.is_memory_suggestion() { entry["memorySuggestion"] = json!(true); }
                    if group.arrangement_target().is_some() { entry["canRedoArrangement"] = json!(true); }
                    if let Some(section) = group.section_id() {
                        entry["section"] = json!(section);
                        entry["sectionName"] = json!(song.section(section).ok().map(|s| s.name.as_str()).or_else(|| group.section_name()));
                    }
                    if let Some((before, after)) = group.mixes() { entry["mixBefore"] = json!(before); entry["mixAfter"] = json!(after); }
                    entry
                }).collect();
                let mut view = json!({
                    "reviewId":workbench.review_id().ok().flatten(),
                    "fresh": preview.is_ok(), "threadId": workbench.candidate_thread,
                    "humming": candidate.groups.iter().any(|group| group.humming.is_some()),
                    "start": range.start, "end": range.end, "groups": null,
                    "variant": workbench.variant, "variants": workbench.variants.iter().enumerate().map(|(id, (title, _))| json!({"id": id, "title": title})).collect::<Vec<_>>(),
                    "previewRouting": preview.as_ref().ok().map(|song| song.routing_view()),
                    "previewMaster": preview.as_ref().ok().map(|song| json!({
                        "masterDb":song.master_db, "masterEffects":song.master_effects,
                        "masterMixAutomation":song.master_mix_automation,
                    })),
                    "previewTracks": null,
                });
                if let Some(note) = &workbench.note_review
                    && note["reviewId"] == view["reviewId"] && note["revision"] == song.revision {
                    view["noteReview"] = note.clone();
                }
                view["groups"] = Value::Array(groups);
                view["previewTracks"] = Value::Array(preview.map(|song|
                    track_views(&song, &transport.track_peaks, patterns.as_deref_mut())).unwrap_or_default());
                view
            });
        let audition = workbench.audition.as_ref().map(|audition| json!({
            "difference": audition.difference, "differenceMode":workbench.difference.status()["mode"], "reference": audition.reference,
            "candidate": audition.candidate, "start": audition.range.start, "end": audition.range.end,
        }));
        let thread = self.conversations.active();
        let mut conversation = self.conversations.workflow_view();
        conversation.as_object_mut().expect("会话视图是对象").extend(
            json!({
                "entries": thread.entries(), "running": thread.is_running(), "perception":thread.perception(),
                "pendingTask": thread.pending_task(), "activeTask": thread.active_task(),
                "interrupted": thread.interrupted, "lastClip": thread.last_clip(), "error": thread.error,
                "recovery": thread.recovery_view(song),
                "candidate_review": thread.candidate_review_view(workbench),
                "scripts": thread.scripts(), "script_replay": self.script_replay_view(),
                "script_limits": {"edits": super::agent_tools::script::EDITS, "batch": workbench.group_limits.batch, "candidate":workbench.group_limits.candidate,"revision":song.revision},
            }).as_object().expect("会话快照是对象").clone()
        );
        let mut snapshot = json!({
            "safePlugins": workbench.engine.safe_mode(), "interruptedLoad":workbench.engine.interrupted_load,
            "skippedPlugins":workbench.engine.skipped_plugins(song).map(|(track,slot,path)|json!({"track":track,"slot":slot,"path":path})).collect::<Vec<_>>(),
            "recoverableCandidate": thread.draft_view(workbench),
            "project": {
                "routing": song.routing_view(),
                "name": workbench.path.file_stem().unwrap_or_default().to_string_lossy(),
                "path": workbench.path.to_string_lossy(), "revision": song.revision, "tracks": null, "end": song.end(),
                "timelineEnd": song.timing().end_tick(),
                "bpmTenths": song.bpm_tenths, "timeSigNum": song.time_sig_num, "timeSigDen": song.time_sig_den,
                "barTicks": song.bar_ticks(), "timingPoints": song.timing_points_view(), "microsPerQuarter": song.timing().micros_per_quarter, "autosave": workbench.autosave, "keySignature": song.key_signature.as_deref().unwrap_or_default(),
                "sections": song.sections.iter().map(|section| json!({ "id": section.id, "name": section.name, "startBar": section.start_bar, "bars": section.bars, "chords": section.chords })).collect::<Vec<_>>(),
                "masterAutomation": song.master_automation, "masterMixAutomation": song.master_mix_automation,
                "masterDetachedAutomation": song.master_detached_automation,
                "automationClips": song.automation_clips,
                "memoryEnabled": self.conversations.memory_enabled(),
                "memorySources": self.conversations.memory_sources(&song.memory),
                "creativeRules": song.creative_rules, "memory": song.memory, "masterDb": song.master_db, "masterEffects": song.master_effects, "dirty": song.revision != workbench.saved_revision,
            },
            "transport": transport, "syncError": workbench.sync_error, "playbackRevision": workbench.playback_revision,
            "loop": workbench.loop_range.as_ref().map(|range| json!({ "enabled": true, "start": range.start, "end": range.end })),
            "pluginInfo": plugin_info, "scanFailures": workbench.engine.scan_failures(),
            "assets":song.assets, "audioDevices":workbench.engine.devices.status(),
            "stemSeparationAvailable": super::transcription::model_availability()["demucs"],
            "separation": self.separation.status(), "exportJob": self.export_job, "plugins": self.plugins, "pluginParameters": self.plugin_parameters,
            "recording": workbench.recording,
            "recordingKind": workbench.recording_kind, "hummingProcessing": workbench.humming_processing(), "hummingError": workbench.humming_error,
            "stretchProcessing": workbench.stretch_processing(), "stretchError": workbench.stretch_error,
            "collection":self.collection, "groupLimits":workbench.group_limits, "differenceJob": workbench.difference.status(),
            "recordingPending": workbench.recording_pending(),
            "metronome": {"enabled": workbench.metronome, "countIn": workbench.count_in},
            "midiInputs": workbench.engine.midi_inputs().unwrap_or_default(),
            "canUndo": workbench.can_undo(), "canRedo": workbench.can_redo(), "candidate": null, "audition": audition,
            "auditionConfig": workbench.audition_range().map(|range| json!({"start":range.start,"end":range.end,"solo":workbench.audition_solo,"exportSolo":workbench.transcription_solo()})),
            "undoLabel": workbench.undo_label(), "redoLabel": workbench.redo_label(), "history": workbench.history(),
            "conversation": conversation, "conversations": self.conversations.view(workbench),
            "instrumentProfiles": super::instrument::installed_profiles(&workbench.engine),
        });
        snapshot["renderQueueRecovery"] = json!(self.queue_recovery);
        snapshot["saving"]=json!(workbench.saving());
        snapshot["autosaving"]=json!(workbench.autosaving());
        snapshot["saveError"]=json!(workbench.save_error);
        snapshot["project"]["layout"] = serde_json::to_value(&song.layout).expect("编排数据可序列化");
        snapshot["project"]["faderLinks"] = json!(song.fader_links);
        snapshot["trackInputs"] = json!(workbench.inputs);
        snapshot["longAnalysis"]=self.long_analysis.status(workbench);
        snapshot["probe"]=self.probe.status.clone();
        snapshot["loopback"]=json!(self.loopback);
        snapshot["portablePlugins"]=json!(workbench.portable && !super::engine::Engine::safe_plugins() && !workbench.engine.interrupted_load);
        snapshot["preflight"]=json!(self.preflight.as_ref().filter(|r|r["revision"]==workbench.project.revision));
        snapshot["packageCheck"]=json!(self.package_check);
        snapshot["isolatedSlots"] = json!(song.vst3_slots().filter(|(t,s,_,_)|workbench.engine.is_isolated_effect(*t,*s)).map(|(t,s,_,_)|json!({"track":t,"slot":s})).collect::<Vec<_>>());
        snapshot["automationWrite"] = json!(workbench.gesture.as_ref().map(|g|g.view()));
        snapshot["bankActive"] = json!(workbench.bank_active);
        snapshot["punchEnd"] = json!(workbench.punch_end);
        snapshot["project"]["tracks"] = Value::Array(tracks);
        snapshot["candidate"] = candidate.unwrap_or(Value::Null);
        snapshot
    }
}

fn track_views(song: &Song, peaks: &[TrackPeak], mut table: Option<&mut DesktopPatterns>) -> Vec<Value> {
    let patterns: HashMap<_, _> = song.patterns.iter().map(|p| (p.id, p)).collect();
    let routing = song.routing();
    let timing = song.timing();
    let mut references = std::collections::HashMap::new();
    for clip in song.tracks.iter().flat_map(|track| &track.clips) {
        *references.entry(clip.pattern).or_insert(0) += 1;
    }
    song.tracks.iter().map(|track| {
        let mut clips: Vec<_> = track.clips.iter().map(|clip| {
            let pattern = patterns[&clip.pattern];
            let mut item = json!({ "id": clip.id, "start": clip.start, "length": pattern.length,
                "sharedPattern": references[&clip.pattern] > 1, "agentLocked": song.clip_agent_locked(clip.id) });
            if !pattern.midi_chain.is_empty() { item["midiChain"] = json!(pattern.midi_chain); }
            if let Some(table) = &mut table {
                item["patternKey"] = Value::String(table.register(pattern));
            } else {
                item["notes"] = json!(pattern.notes);
                item["midiControls"] = json!(pattern.midi_controls);
                item["expression"]=json!(pattern.expression);
                if let Some(binding) = &pattern.step_grid { item["stepGrid"] = json!(binding.grid); }
            }
            item
        }).collect();
        clips.extend(track.audio_clips.iter().map(|clip| json!({
            "id": clip.id, "start": clip.start, "length": clip.length(&timing), "notes": [], "midiControls": [],
            "sharedPattern": false, "agentLocked": song.clip_agent_locked(clip.id),
            "audio": { "file": clip.file, "label":clip.label, "sampleRate": clip.sample_rate, "offset": if clip.stretch_ticks.is_some() || !clip.unprocessed() || clip.loop_ticks.is_some() { 0 } else { clip.offset },
                "sourceOffset":clip.offset, "sourceLength":clip.frames, "warp":clip.warp,"warpPhase":clip.warp_phase.unwrap_or_default(),
                "frames": clip.output_frames(&timing), "stretchBeats": clip.stretch_ticks.map(|ticks| f64::from(ticks) / 960.0),
                "semitones": clip.semitones, "tuning": clip.tuning, "processed": !clip.unprocessed(), "sourceBpm": clip.source_bpm_milli.map(|bpm| f64::from(bpm) / 1000.0),
                "clockStart": clip.clock_start(&timing).to_string(), "clockEnd": clip.clock_end(&timing).to_string(),
                "clockHz": (timing.frame_units() * i128::from(clip.sample_rate)).to_string(),
                "startShiftTicks": clip.start_tick() - f64::from(clip.start),
                "gainDb": f64::from(clip.gain_centidb) / 100.0, "loopEnd": clip.loop_ticks.map(|length| clip.start + length),
                "loopTicks": clip.cycle_length(&timing),
                "fadeInMs": clip.fade_in_ms, "fadeOutMs": clip.fade_out_ms },
        })));
        let effects: Vec<_> = track.effects.iter().map(|effect| {
            let mut view = serde_json::to_value(&effect.source).expect("效果类型可序列化");
            view["id"] = json!(effect.id);
            view["sidechain"] = json!(effect.sidechain);
            view
        }).collect();
        let first = effects.first();
        let mut view = json!({ "id": track.id, "name": track.name, "color": track.color, "role": track.role,
            "routed": routing.outputs.contains(&track.id) || track.sends.iter().any(|s| routing.sends.contains(&(track.id,s.bus))),
            "kind": track.kind, "midiChannel":track.midi_channel,"articulations":track.articulations,"outputBus": track.output_bus, "sends": track.sends, "frozen": track.frozen.is_some(),
            "mix": track.mix, "builtinInstrument": track.builtin_instrument, "builtinPreset": track.builtin_preset,
            "userSfz": track.user_sfz.as_ref().map(|source| &source.entry), "drumPads": track.drum_pads, "resourcePack": super::instrument::resource_pack(track), "instrumentProfile": super::instrument::track_profile(track), "instrumentMacros": super::instrument::macro_values(track), "instrument": track.instrument, "instrumentUid": track.instrument_uid, "effects": effects, "effect": first.and_then(|effect| effect.get("path")), "builtinEffect": first.and_then(|effect| effect.get("effect")), "clips": null,
            "detachedAutomation": track.detached_automation,
            "automation": track.automation, "mixAutomation": track.mix_automation, "peak": peaks.iter().find(|peak| peak.id == track.id).map_or(0.0, |peak| peak.peak) });
        view["clips"] = Value::Array(clips);
        view
    }).collect()
}

#[cfg(test)]
#[test]
fn bs_19_patterns_resync_on_missed_reply_and_project_switch() {
    let original = Arc::new(Pattern {
        id: 3, length: 960, notes: vec![], step_grid: None, midi_chain: vec![], midi_controls: vec![], expression:Default::default(),
    });
    let mut edited = original.clone();
    Arc::make_mut(&mut edited).notes.push(super::song::Note {
        id: 4, pitch: 60, start: 0, length: 480, velocity: 80,
    });
    let table = || {
        let mut next = DesktopPatterns::default();
        assert_eq!(next.register(&original), "3");
        assert_eq!(next.register(&original), "3");
        assert_eq!(next.register(&edited), "c3");
        assert_eq!(next.items.len(), 2);
        next
    };
    let mut cache = DesktopPatterns::default();
    let first = cache.publish(table(), 0);
    let token = first["token"].as_u64().unwrap();
    assert_eq!(first["items"]["c3"]["packed"],json!([4,0,480,60,80]));
    assert_eq!(first["items"]["3"]["packed"], json!([]));
    let missed = cache.publish(table(), token);
    assert_eq!(missed["items"], json!({"3":null,"c3":null}));
    let retry = cache.publish(table(), token);
    assert_eq!(retry["base"], 0);
    assert_eq!(retry["items"], first["items"]);
    let other = DesktopPatterns::default().publish(table(), cache.token);
    assert_eq!(other["items"], first["items"]);
}
