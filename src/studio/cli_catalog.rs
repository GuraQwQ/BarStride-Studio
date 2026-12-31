use super::{Request, Result, Value, json};
use crate::studio::session::{BATCH_TOOLS, batch_schema};
use std::sync::OnceLock;

fn catalog() -> &'static Value {
    static ROOT: OnceLock<Value> = OnceLock::new();
    ROOT.get_or_init(|| json!(schemars::schema_for!(Request)))
}

fn variants<'a>(root: &'a Value, tag: &'a str) -> impl Iterator<Item = (&'a str, &'a Value)> {
    root["oneOf"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(move |schema| Some((schema["properties"][tag]["enum"][0].as_str()?, schema)))
}

fn variant(root: &Value, tag: &str, name: &str) -> Result<Value> {
    variants(root, tag)
        .find(|(key, _)| *key == name)
        .map(|(_, schema)| schema.clone())
        .ok_or_else(|| {
            crate::studio::tool_contract::fault(
                "UNSUPPORTED_CAPABILITY",
                "capabilities",
                &format!("未知命令 {name}，请用 capabilities 查询目录"),
            )
        })
}

// 只附上所选分支实际使用的定义，先登记引用以处理递归类型。
fn collect_refs(schema: &Value, defs: &mut Value) {
    if let Some(key) = schema["$ref"]
        .as_str()
        .and_then(|s| s.strip_prefix("#/definitions/"))
        && defs.get(key).is_none()
    {
        let definition = &catalog()["definitions"][key];
        defs[key] = definition.clone();
        collect_refs(definition, defs);
    }
    match schema {
        Value::Object(fields) => fields.values().for_each(|v| collect_refs(v, defs)),
        Value::Array(items) => items.iter().for_each(|v| collect_refs(v, defs)),
        _ => {}
    }
}

fn schema(command: &str) -> Result<Value> {
    let root = catalog();
    let defs = &root["definitions"];
    let mut selected = if let Some(kind) = command.strip_prefix("dispatch.") {
        let mut request = variant(root, "op", "dispatch")?;
        request["properties"]["action"] = variant(&defs["Action"], "kind", kind)?;
        request
    } else if let Some(operation) = command.strip_prefix("agent_control.") {
        let mut request = variant(root, "op", "dispatch")?;
        let mut action = variant(&defs["Action"], "kind", "agent_control")?;
        action["properties"]["operation"] = variant(&defs["Control"], "op", operation)?;
        request["properties"]["action"] = action;
        request
    } else {
        variant(root, "op", command)?
    };
    selected["properties"]["id"] = json!({});
    selected["properties"]["reply"] = json!({"enum":["compact","full"],"default":"full"});
    selected["properties"]["if_review"] =
        json!({"type":"string","description":"审查时看到的 candidate_review_id，候选被替换或改动时拒绝旧动作"});
    selected["properties"]["if_context"] =
        json!({"type":"string","description":"由 capabilities 或精简快照取得的 context_id"});
    selected["properties"]["if_reads"] = json!({"type":"array","minItems":1,"maxItems":32,
        "items":{"$ref":"#/definitions/EvidenceRef"}});
    let mut used = json!({});
    collect_refs(&selected, &mut used);
    selected["definitions"] = used;
    Ok(selected)
}

fn access(command: &str) -> &'static str {
    match command {
        "video_timeline" | "authorize_music_script" | "run_music_script" | "cancel_music_script" => "workbench",
        "dispatch.replay_music_script" | "dispatch.cancel_script_replay" => "workbench",
        "propose_studio_pass" | "propose_music_script" | "dispatch.stage_script_replay" => "candidate",
        "review_personal_preset" | "dispatch.deliver_goal" | "dispatch.accept" => "user_confirmation",
        "propose_personal_preset" => "candidate",
        "prepare_blind_review" => "output",
        "submit_blind_review" | "cancel_blind_review" => "workbench",
        "propose_batch"
        | "dispatch.discard"
        | "dispatch.restore_candidate"
        | "dispatch.toggle_candidate_group"
        | "dispatch.toggle_candidate_section"
        | "dispatch.select_variant"
        | "dispatch.redo_candidate_arrangement"
        | "dispatch.edit_candidate_notes" | "dispatch.revert_candidate_region"
        | "dispatch.edit_humming_candidate" | "dispatch.revert_transcription_region" => "candidate",
        name if name.starts_with("dispatch.propose_") => "candidate",
        "agent_tool" => "agent",
        "dispatch" => "by_action",
        "dispatch.agent_control"
        | "dispatch.send"
        | "dispatch.review_candidate"
        | "dispatch.regenerate_candidate"
        | "dispatch.resume_agent"
        | "dispatch.cancel_agent" => "agent",
        name if name.starts_with("agent_control.") => "agent",
        "mux_video" | "export_midi"
        | "render_source"
        | "render_excerpt"
        | "compare_render"
        | "preview_instrument"
        | "dispatch.save" | "dispatch.start_save" | "dispatch.cancel_save"
        | "dispatch.export_midi"
        | "dispatch.export_flac"
        | "dispatch.export_wav"
        | "dispatch.start_candidate_preview"
        | "dispatch.start_export"
        | "dispatch.start_render_queue" | "dispatch.resume_render_queue"
        | "dispatch.start_stems"
        | "dispatch.collect_project" => "output",
        "dispatch.preflight_export" | "dispatch.verify_package" | "dispatch.measure_loopback" | "dispatch.get_plugin_parameters" | "dispatch.audio_devices" => "read",
        "dispatch.probe_playback" | "dispatch.adjust_probe_slot" | "dispatch.restart_probe_slot" | "dispatch.seek_probe" | "dispatch.cancel_probe" | "dispatch.cancel_long" | "dispatch.analyze_long" | "dispatch.page_long_risks" | "dispatch.retry_capture"
        | "dispatch.set_memory_enabled"
        | "dispatch.set_group_limits"
        | "dispatch.preview_take"
        | "dispatch.calibrate_input"
        | "dispatch.set_track_inputs"
        | "dispatch.configure_audio"
        | "dispatch.retry_projection"
        | "dispatch.refresh_assets"
        | "dispatch.cancel_recording"
        | "dispatch.cancel_humming"
        | "dispatch.cancel_separation"
        | "dispatch.cancel_stretch" => "workbench",
        "quit" => "close",
        "dispatch.play"
        | "dispatch.stop"
        | "dispatch.rewind"
        | "dispatch.seek"
        | "dispatch.preview_note"
        | "dispatch.preview_slice"
        | "dispatch.retry_plugin_startup"
        | "dispatch.restore_plugin"
        | "dispatch.audition"
        | "dispatch.audition_difference"
        | "dispatch.cancel_difference"
        | "dispatch.inspect_transcription_note"
        | "dispatch.audition_humming"
        | "dispatch.toggle_audition_playback"
        | "dispatch.set_audition_solo"
        | "dispatch.set_audition_range"
        | "dispatch.computer_midi_note"
        | "dispatch.all_notes_off"
        | "dispatch.preview_mix"
        | "dispatch.set_loop"
        | "dispatch.set_metronome"
        | "dispatch.reopen_device"
        | "dispatch.plugin_ui"
        | "dispatch.close_plugin_ui"
        | "dispatch.scan_plugins"
        | "dispatch.pause_render_queue" | "dispatch.discard_render_queue" | "dispatch.cancel_export" => "workbench",
        "import_midi" => "edit",
        name if name.starts_with("dispatch.") => "edit",
        _ => "read",
    }
}

fn blocked(command: &str, state: &Value) -> Option<&'static str> {
    match command {
        "dispatch.relink_plugin" if state["safe_plugins"]==true && state["portable_plugins"]!=true=>Some("safe_plugins"),
        "dispatch.scan_plugins" if state["safe_plugins"] == true => Some("safe_plugins"),
        "dispatch.skip_isolated_plugin" if state["has_isolated_effects"] != true => Some("no_isolated_plugins"),
        "dispatch.restore_plugin" if state["safe_plugins"] != true || (state["skipped_plugins"] == json!([]) && state["has_isolated_effects"]!=true) => Some("no_skipped_plugins"),
        "dispatch.bounce_track" if state["export"]["running"] == true || state["processing"] == true => Some("audio_processing"),
        "dispatch.separate_audio" if state["processing"]==true=>Some("audio_processing"),
        "dispatch.separate_audio" if !state["candidate_version"].is_null()=>Some("candidate_open"),
        "dispatch.discard" if state["recoverable_candidate"].is_object() => None,
        "dispatch.restore_candidate" if !state["candidate_version"].is_null() => Some("candidate_open"),
        "propose_batch" | "dispatch.propose_batch" if state["recoverable_candidate"].is_object() => Some("restore_or_discard_candidate"),
        "prepare_blind_review"
        | "verify_transcription"
        | "compare_render"
        | "inspect_candidate"
        | "dispatch.inspect_transcription_note"
        | "dispatch.accept" | "dispatch.deliver_goal" | "dispatch.start_candidate_preview"
        | "dispatch.regenerate_candidate"
        | "dispatch.discard"
        | "dispatch.audition_difference"
            if state["candidate_version"].is_null() =>
        {
            Some("no_candidate")
        }
        "prepare_blind_review"
        | "compare_render"
        | "dispatch.accept" | "dispatch.deliver_goal" | "dispatch.start_candidate_preview"
        | "dispatch.audition_difference"
            if state["enabled_groups"] == json!([]) =>
        {
            Some("no_enabled_groups")
        }
        "dispatch.undo" if state["can_undo"] == false => Some("no_undo"),
        "dispatch.redo" if state["can_redo"] == false => Some("no_redo"),
        "propose_batch" | "dispatch.propose_batch" => {
            if state["batch_used"]["groups"].as_u64().unwrap_or(0)
                >= state["group_limits"]["candidate"].as_u64().unwrap_or(128)
            {
                Some("candidate_full")
            } else if state["busy"] == true {
                Some("agent_busy")
            } else if state["recording"] == true {
                Some("recording")
            } else if state["processing"] == true {
                Some("audio_processing")
            } else if !state["candidate_thread"].is_null()
                && state["candidate_thread"] != state["active_thread"]
            {
                Some("switch_to_candidate_thread")
            } else {
                None
            }
        }
        _ => None,
    }
}

fn contract(name: &str, access: &str) -> Value {
    let (projection, renders, fallback) = match name {
        "inspect_clip" => ("selected_source", 0, Some("inspect_song")),
        "compare_transcription" => ("selected_source", 10, Some("analyze_transcription")),
        "propose_personal_preset" => ("selected_source", 1, Some("list_personal_presets")),
        "match_timbre" => ("selected_source", 54, Some("list_instruments")),
        "compare_render" | "dispatch.audition_difference" => ("pair", 4, Some("dispatch.audition")),
        "propose_studio_pass" => ("pair", 13, Some("inspect_arrangement")),
        "dispatch.review_candidate" => ("pair", 12, Some("inspect_candidate")),
        "prepare_blind_review" => {
            ("pair", 2, Some("inspect_candidate"))
        }
        "analyze_mix" | "render_excerpt" => ("selected_source", 1, Some("inspect_song")),
        "dispatch.audition" | "inspect_candidate" | "dispatch.deliver_goal" | "dispatch.start_candidate_preview" | "dispatch.accept" => ("candidate", 0, None),
        _ if access == "candidate" => ("candidate", 0, None),
        _ => ("project", 0, None),
    };
    let dependencies = match name {
        "poll_activity" => vec!["saving","autosaving","saved_revision","save_error","revision","active_thread","busy","task","team","probe","export"],
        "agent_tool" => vec!["context_id","name","args"],
        "dispatch.replay_music_script" | "dispatch.cancel_script_replay" => vec!["change_set_id"],
        "dispatch.stage_script_replay" => vec!["preview_id"],
        "authorize_music_script" => vec!["context_id","scope","actions"],
        "propose_studio_pass" => vec!["context_id","pass"],
        "run_music_script" | "poll_music_script" | "cancel_music_script" => vec!["token"],
        "propose_music_script" => vec!["token","preview_id"],
        "dispatch.deliver_goal" | "dispatch.start_candidate_preview"=>vec!["revision","candidate_review_id","enabled_groups"],
        "dispatch.accept"
        | "compare_render"
        | "dispatch.audition_difference"
        | "prepare_blind_review" => vec!["candidate_version", "enabled_groups"],
        "propose_batch" | "dispatch.propose_batch" => {
            vec!["expected_revision", "expected_candidate"]
        }
        "submit_blind_review" => vec!["review_id", "judgment"],
        _ => vec![],
    };
    let required = match name {
        "agent_tool" => vec!["context_id","candidate_review_id","candidate_version","result"],
        "authorize_music_script" => vec!["token","revision","expires_in_seconds"],
        "run_music_script" | "poll_music_script" => vec!["running"],
        "propose_music_script" => vec!["candidate_version","preview_only","change_set_id","groups"],
        "music_script_history" => vec!["scripts"],
        "cancel_music_script" => vec!["cancelled"],
        "list_personal_presets" => vec!["total","presets","recommended_id","pending","next_offset","candidate_version"],
        "propose_personal_preset" => vec!["pending","requires_user_confirmation","replaces"],
        "preview_personal_preset" => vec!["path"],
        "review_personal_preset" => vec!["preset_id","approved"],
        "list_surge_patches" => vec!["total","patches","next_offset"],
        "inspect_assets" => vec!["assets", "total", "next_offset", "context_id"],
        "inspect_clip" => vec!["clip","source", "start", "end", "context_id"],
        "inspect_candidate" => vec!["target", "variant", "projectable", "groups", "context_id"],
        "dispatch.separate_audio" | "dispatch.cancel_separation" => vec!["separation","revision"],
        "search_audio" => vec!["matches","phrase","curve_page","contour","region","cuts","cache_hits","total","next_offset","algorithm","context_id"],
        "match_timbre" => vec!["phrase","render_budget","coverage","matches","personal","optimization","cache_hits","skipped","context_id"],
        "compare_transcription" => vec!["summary","voices","bars","repair_windows","local_recheck","reference_reused","render_budget","retest","context_id"],
        "analyze_transcription" => vec!["source","algorithm","context_id"],
        "preview_repair" => vec!["source","columns","rows","levels","maxHz","frames","wav","changed"],
        "match_media_timing" => vec!["target_bpm","target_key","tempo_ratio","semitones"],
        "dispatch.start_render_queue" | "dispatch.resume_render_queue" | "dispatch.pause_render_queue"
        | "dispatch.discard_render_queue" => vec!["export","render_queue_recovery","revision"],
        "plan_render_queue" => vec!["revision","entries","written"],
        "browse_media" => vec!["banks","items","total","next_offset","analysis"],
        "inspect_video_audio" => vec!["video_start_tick","duration_us","audio","sha256","seconds","audio_offset_seconds","padding_seconds","project_revision","mix_revision","source_status","projection_id"],
        "video_timeline" => vec!["cuts","anchor"],
        "video_index" => vec!["file","bytes","frames","timestamps_us","fingerprint","duration_us","first_pts_us","container_start_us"],
        "mux_video" => vec!["path","bytes","audio_offset_seconds","video_codec","audio_codec","cuts","edited_frames"],
        "measure_render" => vec!["delivery","comparison","stem_balance","mono_power_ratio","stereo_correlation","active_400ms_lufs","algorithm","sample_rate","channels","frames","integrated_lufs",
            "true_peak_dbtp","peak_dbfs","rms_dbfs","clipped_samples","full_scale_samples"],
        "submit_blind_review" => vec!["judgment", "judgment_status", "mapping", "source"],
        "propose_studio_pass" => vec!["variants","before","candidate_version","renders","preview_only"],
        "inspect_arrangement" => vec!["source","revision","findings","segments","scores","context_id"],
        "inspect_music_blocks" => vec!["revision","blocks","read_set","context_id"],
        "inspect_resources" => vec!["revision", "read_set", "context_id"],
        "inspect_plugin_parameters" => vec![
            "parameters",
            "total",
            "next_offset",
            "profile",
            "context_id",
        ],
        "prepare_blind_review" => vec!["review_id", "paths", "window", "playback", "level_mode", "match_status"],
        "compare_render" => vec![
            "revision",
            "candidate_version",
            "original",
            "candidate",
            "context_id",
        ],
        "propose_batch" | "dispatch.propose_batch" => {
            vec!["preview_only", "candidate_version", "groups"]
        }
        _ => vec![],
    };
    let output = match name {
        "quit" | "cancel_blind_review" | "export_midi" | "preview_instrument" => {
            json!({"type":"null"})
        }
        _ if !required.is_empty() => json!({"type":"object","required":required}),
        _ if name.starts_with("dispatch.") || name.starts_with("agent_control.") => {
            json!({"type":"object","anyOf":[{"required":["snapshot"]},{"required":["context_id"]}]})
        }
        _ => json!({"type":["object","array"]}),
    };
    json!({"name":name,"version":2,"access":access,"projection":projection,
        "dependencies":dependencies,"output_schema":output,
        "error_codes":["STALE_CONTEXT","STALE_REVIEW","MISSING_OBJECT","OUT_OF_SCOPE","LOCKED_OBJECT","UNSUPPORTED_CAPABILITY",
            "NEEDS_USER_INPUT","BUDGET_EXHAUSTED","ENGINE_FAILURE","IO_FAILURE","INVALID_ARGUMENT"],
        "pagination":match name {"inspect_clip"|"inspect_plugin_parameters"|"inspect_song"|"inspect_assets"|"analyze_transcription"=>Some("next_offset"), _=>None},
        "comparison_render_budget":renders,"fallback":fallback,
        "writes_candidate":access=="candidate","requires_confirmation":access=="user_confirmation"})
}

pub fn describe(mut state: Value, command: Option<&str>) -> Result<Value> {
    use crate::studio::tool_contract::{
        GroupLimits, MAX_BATCH_BYTES, MAX_BATCH_ITEMS, MAX_LINE,
    };
    let root = catalog();
    static VERSION: OnceLock<String> = OnceLock::new();
    state["registry_id"] = json!(VERSION.get_or_init(|| {
        use sha2::{Digest, Sha256};
        let mut digest = Sha256::new();
        digest.update(b"barstride-contracts-v2");
        digest.update(root.to_string());
        for (prefix, source, tag) in [
            ("", root, "op"),
            ("dispatch.", &root["definitions"]["Action"], "kind"),
            ("agent_control.", &root["definitions"]["Control"], "op"),
        ] {
            for (name, _) in variants(source, tag) {
                let key = format!("{prefix}{name}");
                digest.update(contract(&key, access(&key)).to_string());
            }
        }
        for tool in BATCH_TOOLS {
            if let Some(schema) = batch_schema(tool) {
                digest.update(schema.to_string());
            }
        }
        crate::studio::tool_contract::version_id("registry", &digest.finalize())
    }));
    let defs = &root["definitions"];
    let limits: GroupLimits =
        serde_json::from_value(state["group_limits"].clone()).unwrap_or_default();
    state["limits"] = json!({"music_script":crate::studio::session::script::limits(),"audio_format":"wav", "seconds_including_preroll":30,
        "measure_render":{"sample_rate":48000,"channels":2,"standalone":true,"lead_path_max_seconds":30},
        "transcription":{"seconds":180,"stem":"HTDemucs 6s","backend":["dsp","basic_pitch","dsp_long","piano_long"],"long_seconds":1800,"blocks_per_call":6,"piano_blocks_per_call":2,"models_query":"analyze_transcription","page_limit":256,"timbre_seconds":12,"verify_any_midi":"compare_transcription"},
        "tool_calls_per_turn":crate::studio::tool_contract::TOOL_CALLS, "audio_attachments_per_turn":crate::studio::tool_contract::AUDIO_EXCERPTS, "review_pairs_per_turn":3, "compare_render":{"ab":2,"with_repeats":4},
        "batch_groups":limits.batch, "candidate_groups":limits.candidate,"jsonl_bytes":MAX_LINE,"batch_bytes":MAX_BATCH_BYTES,"batch_items":MAX_BATCH_ITEMS,
        "inspect_assets":{"limit":128},"inspect_song":{"track_limit":16,"clip_limit_per_track":32},
        "inspect_plugin_parameters":{"limit":32}, "inspect_clip":{"window":"[start,end)","unit":"clip_ticks","limit":128}});
    if let Some(name) = command {
        if let Some(tool) = name.strip_prefix("propose_batch.") {
            state["args_schema"] =
                batch_schema(tool).ok_or("未知提案工具，请查阅 capabilities.batch_tools")?;
            state["tool"] = json!(tool);
            state["access"] = json!("candidate");
            state["contract"] = contract(name, "candidate");
            state["unavailable_reason"] = json!(blocked("propose_batch", &state));
            return Ok(state);
        }
        state["schema"] = schema(name)?;
        let schema = &mut state["schema"];
        for path in [
            "/properties/groups",
            "/properties/action/properties/groups",
            "/definitions/BatchRequest/properties/groups",
        ] {
            if let Some(groups) = schema.pointer_mut(path) {
                groups["maxItems"] = json!(limits.batch);
            }
        }
        if let Some(props) = schema.pointer_mut("/definitions/GroupLimits/properties") {
            props["batch"]["enum"] = json!(crate::studio::tool_contract::BATCH_LEVELS);
            props["candidate"]["enum"] = json!(crate::studio::tool_contract::CANDIDATE_LEVELS);
        }
        state["command"] = json!(name);
        state["access"] = json!(access(name));
        state["contract"] = contract(name, access(name));
        state["unavailable_reason"] = json!(blocked(name, &state));
        let example = match name {
            "dispatch.replay_music_script" | "dispatch.cancel_script_replay" => json!({"op":"dispatch","action":{"kind":name.trim_start_matches("dispatch."),"change_set_id":"填写历史变更 ID"}}),
            "dispatch.stage_script_replay" => json!({"op":"dispatch","action":{"kind":"stage_script_replay","preview_id":"填写本次重放凭证"}}),
            "authorize_music_script"=>json!({"op":name,"context_id":state["context_id"].as_str().unwrap_or("填写 context_id"),"scope":{"kind":"selection","target":{"clip":2}},"actions":["read","transform"]}),
            "run_music_script"=>json!({"op":name,"token":"填写已授权 generate 和 cc 的 token","mode":"dry_run","script":{"version":1,"seed":42,"steps":[
                {"op":"phrase","clip":2,"start":0,"repeat":2,"velocity":76,"events":[{"ticks":480,"pitches":[60,64,67],"length":360},{"ticks":480,"pitches":[]}]},
                {"op":"cc","clip":2,"controller":"cc11","start":0,"end":1920,"from":70,"to":102,"points":8}
            ]}}),
            "propose_studio_pass" => json!({"op":name,"context_id":state["context_id"].as_str().unwrap_or("填写 context_id"),"pass":{"mode":"expression","tracks":[1,4],"first_bar":1,"last_bar":4,"take_b":[4]}}),
            "list_surge_patches" => json!({"op":name,"query":{"search":"keys","limit":16}}),
            "inspect_arrangement" => json!({"op":name,"query":{"source":"original","first_bar":1,"last_bar":8}}),
            "dispatch.set_memory_enabled" => json!({"op":"dispatch","action":{"kind":"set_memory_enabled","enabled":false}}),
            "dispatch.set_project_memory" => json!({"op":"dispatch","action":{"kind":"set_project_memory","revision":state["revision"],"memory":["保留主奏呼吸"]}}),
            "inspect_music_blocks" => json!({"op":name,"query":{"clips":[2],"first_bar":1,"last_bar":4,"note_limit":8}}),
            "inspect_resources" => {
                json!({"op":name,"scopes":[{"kind":"timeline"},{"kind":"track","track":1}]})
            }
            "agent_tool" => json!({"op":name,"context_id":state["context_id"].as_str().unwrap_or("填写 context_id"),"name":"inspect_song_overview","args":{}}),
            "prepare_blind_review" => json!({"op":name,"audio_listening":true}),
            "submit_blind_review" => {
                json!({"op":name,"review_id":"填写当前令牌","status":"indistinguishable","judgment":"无法区分"})
            }
            "capabilities" => json!({"op":name,"command":"dispatch.add_clip"}),
            "agent_control.set_perception_assist" => {
                json!({"op":"dispatch","action":{"kind":"agent_control",
                "operation":{"op":"set_perception_assist","thread_id":state["thread_id"],"value":"light"}}})
            }
            "propose_batch" => {
                json!({"op":name,"reply":"compact","expected_revision":state["revision"],
                "expected_candidate":state["candidate_version"], "groups":[{"tool":"propose_track_and_clip",
                "args":{"title":"新建片段","operation":"add_clip","start":0,"length":1920}}]})
            }
            "compare_render" => json!({"op":name,"expected_revision":state["revision"],
                "expected_candidate":state["candidate_version"],"scope":{"basis":"project_bars","first_bar":1,"last_bar":1},
                "loudness_match":true}),
            "check_audio_hypotheses" => {
                json!({"op":name,"clip":2,"claims":[{"at_s":0.2,"pitch":69,"confidence":0.5,"octave_base":57},{"at_s":1.2,"pitch":69,"confidence":0.6,"octave_base":57,"repeat_of":0}],"chords":[{"start_s":0.0,"end_s":2.0,"chord":"F/A"}]})
            }
            "analyze_transcription" => {
                json!({"op":name,"clip":2,"start_s":0,"end_s":8,"prompt":"扒谱","role":"lead"})
            }
            "search_audio" => json!({"op":name,"clips":[2],"target_pitch":64,"target_seconds":0.82}),
            "match_timbre" => json!({"op":name,"clip":2,"track":3,"first_bar":2,"last_bar":5,"family":"piano","optimize":true}),
            "compare_transcription" => json!({"op":name,"clip":2,"first_bar":1,"last_bar":4,"measure_tracks":true}),
            "verify_transcription" => {
                json!({"op":name,"group":1,"expected_candidate":state["candidate_version"]})
            }
            "time_map" => json!({"op":name,"bar":1}),
            "dispatch.add_clip" => {
                json!({"op":"dispatch","action":{"kind":"add_clip","track":1,"start":0,"length":1920}})
            }
            "inspect_song" => json!({"op":name,"page":{"limit":8}}),
            "inspect_plugin_parameters" => {
                json!({"op":name,"track":1,"instrument":true,"limit":16})
            }
            "inspect_clip" => json!({"op":name,"clip":1,"start":0,"end":1920}),
            _ => Value::Null,
        };
        if !example.is_null() {
            state["example"] = example;
        }
    } else {
        let mut commands = json!({});
        let mut unavailable = json!({});
        for (prefix, root, tag) in [
            ("", root, "op"),
            ("dispatch.", &defs["Action"], "kind"),
            ("agent_control.", &defs["Control"], "op"),
        ] {
            for (name, _) in variants(root, tag) {
                let key = format!("{prefix}{name}");
                commands[&key] = json!(access(&key));
                if let Some(reason) = blocked(&key, &state) {
                    unavailable[&key] = json!(reason);
                }
            }
        }
        state["commands"] = commands;
        state["unavailable"] = unavailable;
        state["batch_tools"] = json!(BATCH_TOOLS);
    }
    Ok(state)
}

pub fn filter(report: &mut Value, access: Option<&str>, available_only: bool) -> Result<()> {
    if access.is_none() && !available_only {
        return Ok(());
    }
    let mut commands = report["commands"].take();
    let map = commands.as_object_mut().ok_or("过滤仅用于查询完整目录")?;
    if let Some(tag) = access {
        if !map.values().any(|v| v == tag) {
            return Err("未知权限分类".into());
        }
        map.retain(|_, v| *v == tag);
    }
    if available_only {
        map.retain(|name, _| report["unavailable"].get(name).is_none());
    }
    if !map.contains_key("propose_batch") {
        report["batch_tools"] = json!([]);
    }
    if let Some(reasons) = report["unavailable"].as_object_mut() {
        reasons.retain(|name, _| map.contains_key(name));
    }
    report["commands"] = commands;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_covers_tagged_requests_and_resolves_examples() {
        assert!(super::super::authorize(&json!({"op":"propose_batch"})).is_ok());
        for rejected in [json!({"op":"dispatch","action":{"kind":"accept"}}),json!({"op":"review_personal_preset"}),json!({"op":"analyze_mix","path":"out.wav"})] {
            assert!(super::super::authorize(&rejected).is_err());
        }
        let state = json!({"thread_id":"t1","revision":2});
        let listing = describe(state.clone(), None).unwrap();
        let commands = listing["commands"].as_object().unwrap();
        let root = catalog();
        let expected = [
            root,
            &root["definitions"]["Action"],
            &root["definitions"]["Control"],
        ]
        .iter()
        .map(|s| s["oneOf"].as_array().unwrap().len())
        .sum::<usize>();
        assert_eq!(commands.len(), expected);
        for name in commands.keys() {
            let info = describe(state.clone(), Some(name)).unwrap();
            if let Some(example) = info.get("example") {
                serde_json::from_value::<Request>(example.clone())
                    .unwrap_or_else(|error| panic!("{name}: {error}"));
            }
            assert!(
                info["schema"]["definitions"]
                    .as_object()
                    .unwrap()
                    .values()
                    .all(|v| !v.is_null()),
                "{name}"
            );
        }
        for name in [
            "compare_render",
            "compare_transcription",
            "match_timbre",
            "propose_batch",
            "dispatch.add_clip",
            "agent_control.set_perception_assist",
        ] {
            assert!(commands.contains_key(name), "{name}");
        }
    }
}
