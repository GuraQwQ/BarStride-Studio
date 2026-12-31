use std::{io::{self, BufRead, Write}, path::{Path, PathBuf}, time::Duration};
use crate::{
    project::{Result, ensure, write_file},
    studio::{
        transcription::{Query,Listen,Verify,Check},
        analysis::{CompareRequest, MixAnalysisRequest, compare_render},
        session::{script,Action, BatchError, BatchRequest, OverviewQuery, PluginQuery, StudioSession},
        workbench::{ExcerptRequest, ExcerptSource},
    },
};
use serde::Deserialize;
use serde_json::{Value, json};

#[path = "cli_catalog.rs"]
mod catalog;

pub const VERSION: u32 = 2;
#[derive(schemars::JsonSchema, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Request {
    AgentTool {
        context_id: String,
        name: String,
        args: Value,
        scope: Option<super::agent_tools::BatchScope>,
    },
    Capabilities {
        thread_id: Option<String>,
        command: Option<String>,
        access: Option<String>,
        #[serde(default)]
        available_only: bool,
    },
    CompareRender {
        #[serde(flatten)]
        request: CompareRequest,
    },
    ProposeBatch {
        #[serde(flatten)]
        request: BatchRequest,
    },
    Snapshot,
    PollActivity,
    Transport,
    History,
    InspectSong { page: Option<OverviewQuery> },
    InspectPluginParameters {
        #[serde(default)] source: ExcerptSource,
        #[serde(flatten)]
        query: PluginQuery,
    },
    VideoIndex {video:PathBuf},
    VideoTimeline { timeline: Option<super::video::Timeline> },
    PreviewRepair { #[serde(flatten)] query: super::repair_clip::RepairQuery },
    PlanRenderQueue { #[serde(flatten)] query:super::render::RenderPlan },
    MatchMediaTiming { #[serde(flatten)] query:super::media_library::MatchTiming },
    BrowseMedia { #[serde(flatten)] query:super::media_library::Query },
    InspectVideoAudio {audio:PathBuf,duration_us:u64,#[serde(default)] video_start_tick:u32},
    MuxVideo {audio_check:Option<Value>,video:PathBuf,audio:PathBuf,path:PathBuf,#[serde(default)] video_start_tick:u32,fingerprint:Option<String>,cuts:Option<Vec<super::video::Cut>>},
    TimeMap {
        #[serde(flatten)]
        input: crate::studio::time_map::TimeQuery,
    },
    InspectRouting { #[serde(default)] source: ExcerptSource },
    InspectCandidate { group: Option<u32>, #[serde(default)] offset: usize, limit: Option<usize> },
    AuthorizeMusicScript { context_id:String, scope:script::Scope, actions:Vec<script::Access>, #[serde(default)] assets:Vec<String> },
    RunMusicScript { token:String, mode:script::Mode, script:script::Program },
    PollMusicScript { token:String },
    CancelMusicScript { token:String },
    ProposeMusicScript { token:String, preview_id:String },
    MusicScriptHistory,
    PrepareBlindReview { audio_listening: bool, #[serde(default)] window_index: usize, #[serde(default)] level_mode: crate::studio::analysis::ReviewLevel },
    SubmitBlindReview { review_id:String, judgment:String, status:Option<crate::studio::JudgmentStatus> },
    CancelBlindReview,
    ProposeStudioPass { context_id:String, pass:crate::studio::production::Pass },
    InspectArrangement { query: crate::studio::arrangement_review::Query },
    InspectMusicBlocks { query: crate::studio::resource::MusicBlocks },
    InspectResources { scopes: Vec<crate::studio::resource::ReadScope> },
    CheckAudioHypotheses { #[serde(flatten)] query:Check },
    CompareTranscription { #[serde(flatten)] query: crate::studio::transcription::Compare },
    SearchAudio { #[serde(flatten)] query: crate::studio::audio_index::Query },
    MatchTimbre { #[serde(flatten)] query: crate::studio::tone::Query },
    VerifyTranscription { #[serde(flatten)] query:Verify },
    AnalyzeTranscription { #[serde(flatten)] query:Query },
    MeasureRender { path: PathBuf, reference_clip: Option<u32>, compare_path: Option<PathBuf>, lead_path: Option<PathBuf>, target_lufs: Option<f64>, target_peak_dbtp: Option<f64> },
    RenderSource { #[serde(flatten)] listen:Listen, path:PathBuf },
    InspectAssets { offset: Option<usize>, limit: Option<usize> },
    ListPersonalPresets {#[serde(flatten)] query:crate::studio::personal::Search},
    ProposePersonalPreset {#[serde(flatten)] proposal:crate::studio::personal::Proposal},
    ReviewPersonalPreset {preset_id:String,approve:bool},
    PreviewPersonalPreset {preset_id:String},
    ListInstruments,
    ListSurgePatches { #[serde(default)] query: crate::studio::surge::Query },
    PreviewInstrument {
        profile_id: Option<String>,
        vst3_path: Option<String>,
        path: PathBuf,
    },
    ImportMidi {
        path: PathBuf,
        #[serde(default)]
        start: u32,
    },
    ExportMidi {
        path: PathBuf,
        #[serde(default)]
        overwrite: bool,
    },
    InspectClip {
        clip: u32,
        #[serde(default)] source:ExcerptSource,
        offset: Option<usize>,
        limit: Option<usize>,
        #[serde(default)]
        start: u32,
        end: Option<u32>,
    },
    AnalyzeHarmony {
        clip: u32,
        #[serde(default)]
        start: u32,
        end: Option<u32>,
    },
    AnalyzeSectionHarmony {
        section: u32,
    },
    FindMotif {
        clip: u32,
        start: u32,
        end: u32,
        section: u32,
    },
    RenderExcerpt {
        clip: u32,
        path: PathBuf,
        #[serde(flatten)]
        request: ExcerptRequest,
    },
    AnalyzeExcerpt {
        clip: u32,
        #[serde(default)]
        measure_audio: bool,
        #[serde(flatten)]
        request: ExcerptRequest,
    },
    AnalyzeMix {
        #[serde(flatten)]
        request: MixAnalysisRequest,
        path: Option<PathBuf>,
        expected_projection: Option<String>,
        expected_candidate: Option<String>,
    },
    Dispatch {
        action: Action,
    },
    Quit { save_changes:Option<bool> },
}

fn dispatch(session: &mut StudioSession, mut input: Value, client: &mut Client) -> Result<(Value, bool)> {
    use crate::studio::tool_contract::fault;
    if input["op"]=="inspect_clip" && (input.get("target").is_some() || input.get("candidate").is_some()){
        return Err("读取候选音符请使用 source=candidate".into());
    }
    let review=input.as_object_mut().and_then(|obj|obj.remove("if_review"));
    let expected=review.as_ref().map(|v|v.as_str().ok_or("if_review 需要字符串")).transpose()?;
    if expected.is_some() { session.check_review(expected)?; }
    if let Some(value) = input.as_object_mut().and_then(|obj| obj.remove("if_reads")) {
        let reads: Vec<crate::studio::resource::EvidenceRef> = serde_json::from_value(value)?;
        session.check_resources(&reads)?;
    }
    if let Some(guard) = input.as_object_mut().and_then(|obj| obj.remove("if_context")) {
        let id = guard.as_str().ok_or("if_context 需要 context_id 字符串")?;
        if id != session.context_id()? { return Err(fault("STALE_CONTEXT","snapshot","工程或会话上下文已变化，请重新读取快照")); }
    }
    let compact = match input.get("reply") {
        None => false,
        Some(value) if value == "full" => false,
        Some(value) if value == "compact" => true,
        _ => return Err("reply 请选择 full 或 compact".into()),
    };
    let mut target = json!({});
    if compact && let Some(action) = input.get("action") {
        for key in ["kind", "track", "clip", "note", "section", "group", "effect_id", "bus", "tick", "start", "end"] {
            if let Some(value) = action.get(key).filter(|v| v.is_u64() || key == "kind") {
                target[key] = value.clone();
            }
        }
        for field in ["note", "after", "before"] {
            if let Some(id) = action[field]["id"].as_u64().filter(|id| *id != 0) {
                target["note"] = json!(id);
                break;
            }
        }
        if action["kind"] == "agent_control" && action["operation"]["op"] == "set_perception_assist" {
            target["thread_id"] = action["operation"]["thread_id"].clone();
        }
    }
    if input["op"]=="run_music_script" {
        crate::studio::tool_contract::budget("script_bytes",0,input["script"].to_string().len(),script::SOURCE)?;
    }
    if let Some(obj)=input.as_object_mut(){obj.remove("id");obj.remove("reply");}
    let request: Request = serde_json::from_value(input)?;
    let quit = matches!(request, Request::Quit{..});
    let observed = client.observed.as_deref();
    if client.attached && quit {
        return Ok((Value::Null, true));
    }
    if client.attached && matches!(request, Request::ProposeBatch {..} | Request::ProposeStudioPass {..}
        | Request::Dispatch { action: Action::ProposeBatch {..} }) {
        session.check_review(expected.or(observed))?;
    }
    if let Request::AgentTool {context_id, name, args, scope} = request {
        let data = client.tool(session, context_id, &name, args, scope)?;
        return Ok((data, false));
    }
    if client.attached && let Request::AnalyzeMix {
        request, expected_candidate, expected_projection, path: None
    } = request {
        let wb = &session.workbench;
        let (song, version) = super::analysis::mix_source(wb, request, expected_candidate.as_deref())?;
        client.mix = Some(PendingMix {
            id: Value::Null, context: session.context_id()?, tool: false,
            job: super::workbench::MixJob::start(wb, song.into_owned(), vec![request], expected_projection, version, Default::default())?,
        });
        return Ok((Value::Null, false));
    }
    let versioned = matches!(request, Request::InspectArrangement{..} | Request::InspectMusicBlocks{..} | Request::InspectResources{..} | Request::InspectPluginParameters{..}
        | Request::InspectClip{..} | Request::InspectSong{..} | Request::InspectCandidate{..} | Request::InspectRouting{..}
        | Request::AnalyzeMix{..} | Request::SearchAudio{..} | Request::ProposeBatch{..} | Request::InspectAssets{..}
        | Request::AnalyzeTranscription{..} | Request::MatchTimbre{..} | Request::CompareTranscription{..} | Request::Dispatch { action: Action::ProposeBatch{..} });
    let review_response=matches!(request, Request::InspectCandidate{..} | Request::Snapshot
        | Request::ProposeBatch{..} | Request::ProposeStudioPass{..} | Request::ProposeMusicScript{..}
        | Request::Dispatch{..});
    let mut data = execute(session, request, compact, target, expected.or(observed))?;
    if data.is_object() && review_response {
        data["candidate_review_id"]=json!(session.review_id()?);
    }
    if versioned && data.is_object() { data["context_id"] = json!(session.context_id()?); }
    Ok((data, quit))
}

fn execute(session: &mut StudioSession, request: Request, compact: bool, target: Value, review:Option<&str>) -> Result<Value> {
    match request {
        Request::AgentTool {..} => unreachable!(),
        Request::Capabilities { thread_id, command, access, available_only } => {
            let mut report=catalog::describe(session.cli_context(thread_id.as_deref())?, command.as_deref())?;
            catalog::filter(&mut report, access.as_deref(), available_only)?;
            Ok(report)
        }
        Request::CheckAudioHypotheses{query}=>session.check_audio_hypotheses(query),
        Request::CompareTranscription{query}=>session.compare_transcription(query),
        Request::SearchAudio{query}=>session.search_audio(query),
        Request::MatchTimbre{query}=>session.match_timbre(query),
        Request::VerifyTranscription{query}=>session.verify_transcription(query),
        Request::MeasureRender { path, reference_clip, compare_path, lead_path, target_lufs, target_peak_dbtp } =>
            super::analysis::measure_render(&session.workbench, &path, reference_clip, compare_path.as_deref(), lead_path.as_deref(), target_lufs, target_peak_dbtp),
        Request::AnalyzeTranscription{query}=>session.analyze_transcription(query),
        Request::RenderSource{listen,path}=>session.render_source(listen,&path),
        Request::CompareRender { request } => {
            let mut report = compare_render(session, request)?;
            report["context_id"] = json!(session.context_id()?);
            Ok(report)
        }
        Request::ProposeBatch { request } | Request::Dispatch { action: Action::ProposeBatch { request } } => {
            let mut data = session.propose_batch(request)?;
            if !compact {
                data["snapshot"] = session.snapshot();
            }
            Ok(data)
        }
        Request::PollActivity => Ok(session.activity()),
        Request::Snapshot if compact => session.cli_context(None),
        Request::Snapshot => Ok(session.snapshot()),
        Request::Transport => Ok(serde_json::to_value(session.transport())?),
        Request::History => Ok(session.history()),
        Request::VideoIndex {video}=>super::video::index(&video),
        Request::VideoTimeline { timeline } => session.video_timeline(session.project_file(), timeline),
        Request::PlanRenderQueue{query}=>query.inspect(&session.workbench.project),
        Request::PreviewRepair { query } => session.repair_source(query)?.preview(),
        Request::MatchMediaTiming{query}=>query.inspect(&session.workbench.project),
        Request::BrowseMedia{query}=>session.browse_media(query),
        Request::InspectVideoAudio{audio,duration_us,video_start_tick}=>session.video_audio(video_start_tick,audio)?.inspect(duration_us),
        Request::MuxVideo {video,audio,path,video_start_tick,fingerprint,cuts,audio_check}=>{
            super::video::mux(&video,session.video_audio(video_start_tick,audio)?,&path,audio_check.as_ref(),fingerprint.as_deref(),cuts.as_deref())
        }
        Request::TimeMap { input } => session.time_map(input),
        Request::InspectSong { page: None } => Ok(session.inspect_song()),
        Request::InspectSong { page: Some(page) } => session.inspect_song_page(page),
        Request::InspectPluginParameters { query, source } => session.inspect_plugin_parameters(query, source),
        Request::InspectRouting { source } => session.inspect_routing(source),
        Request::InspectCandidate {group,offset,limit} => session.inspect_candidate(group,offset,limit),
        Request::AuthorizeMusicScript{context_id,scope,actions,assets}=>session.authorize_music_script(scope,actions,assets,&context_id),
        Request::RunMusicScript{token,mode,script}=>session.run_music_script(&token,mode,script),
        Request::PollMusicScript{token}=>session.poll_music_script(&token,compact),
        Request::CancelMusicScript{token}=>session.cancel_music_script(&token),
        Request::ProposeMusicScript{token,preview_id}=>session.propose_music_script(&token,&preview_id),
        Request::MusicScriptHistory=>Ok(session.music_script_history()),
        Request::PrepareBlindReview{audio_listening,window_index,level_mode} => session.prepare_blind_review(audio_listening,window_index,level_mode),
        Request::SubmitBlindReview{review_id,judgment,status} => session.submit_blind_review(&review_id,&judgment,status),
        Request::CancelBlindReview => { session.cancel_blind_review(); Ok(Value::Null) },
        Request::ProposeStudioPass {context_id,pass} => session.propose_studio_pass(&context_id, pass),
        Request::InspectArrangement { query } => session.inspect_arrangement(query),
        Request::InspectMusicBlocks { query } => session.inspect_music_blocks(query),
        Request::InspectResources { scopes } => session.inspect_resources(scopes),
        Request::InspectAssets { offset, limit } => Ok(session.inspect_assets(offset, limit)),
        Request::ListSurgePatches { query } => crate::studio::surge::list(query),
        Request::ListPersonalPresets{query}=>session.list_personal_presets(query),
        Request::ProposePersonalPreset{proposal}=>session.propose_personal_preset(proposal),
        Request::ReviewPersonalPreset{preset_id,approve}=>session.review_personal_preset(&preset_id,approve),
        Request::PreviewPersonalPreset{preset_id}=>Ok(json!({"path":session.preview_personal_preset(&preset_id)?})),
        Request::ListInstruments => session.list_instruments(),
        Request::PreviewInstrument {
            profile_id,
            vst3_path,
            path,
        } => {
            validate_preview_path(&path)?;
            let wave = session.preview_instrument(profile_id.as_deref(), vst3_path.as_deref())?;
            write_file(&path, |file| Ok(file.write_all(&wave)?))?;
            Ok(Value::Null)
        }
        Request::ImportMidi { path, start } => {
            let imported = session.import_midi(&path, start)?;
            if compact {
                let mut state = session.cli_context(None)?;
                state["imported"] = json!(imported);
                return Ok(state);
            }
            Ok(json!({ "imported": imported, "snapshot": session.snapshot() }))
        }
        Request::ExportMidi { path, overwrite } => {
            session.export_midi(&path, overwrite)?;
            Ok(Value::Null)
        }
        Request::InspectClip { clip, start, end, offset, limit,source } => {
            let mut context = session.inspect_clip(clip, start, end,source)?;
            let mut data = json!({"start":start,"end":end.unwrap_or(context.length),"source":source});
            if matches!(source,ExcerptSource::Candidate) {data["candidate_review_id"]=json!(session.review_id()?);}
            if offset.is_some() || limit.is_some() {
                let total = context.notes.len();
                let first = offset.unwrap_or_default().min(total);
                let next = first.saturating_add(limit.unwrap_or(128).clamp(1, 128)).min(total);
                context.notes = context.notes[first..next].to_vec();
                context.expression.retain(|id,_|context.notes.iter().any(|n|n.id==*id));
                data["total"] = json!(total);
                data["next_offset"] = json!((next < total).then_some(next));
            }
            data["clip"] = serde_json::to_value(context)?;
            Ok(data)
        }
        Request::AnalyzeHarmony { clip, start, end } => session.analyze_harmony(clip, start, end),
        Request::AnalyzeSectionHarmony { section } => session.analyze_section_harmony(section),
        Request::FindMotif {
            clip,
            start,
            end,
            section,
        } => session.find_motif(clip, start, end, section),
        Request::AnalyzeMix {
            request,
            path,
            expected_projection,
            expected_candidate,
        } => Ok(serde_json::to_value(session.analyze_mix(
            request,
            path.as_deref(),
            expected_projection.as_deref(),
            expected_candidate.as_deref(),
        )?)?),
        Request::Dispatch { action } => {
            let created = session.checked_dispatch(action,review)?;
            if compact {
                let mut state = session.compact_result(&target)?;
                if target["kind"]=="collect_project"{state["collection"]=json!(session.collection);}
                state["created"] = json!(created);
                state["target"] = target;
                return Ok(state);
            }
            Ok(json!({ "created": created, "snapshot": session.snapshot() }))
        }
        Request::RenderExcerpt {
            clip,
            path,
            request,
        } => Ok(serde_json::to_value(
            session.render_excerpt(clip, request, &path)?,
        )?),
        Request::AnalyzeExcerpt {
            clip,
            request,
            measure_audio,
        } => Ok(serde_json::to_value(session.analyze_excerpt(
            clip,
            request,
            measure_audio,
        )?)?),
        Request::Quit{save_changes} => {
            ensure(session.close_with_choice(save_changes==Some(false),||save_changes)?, "工程有未保存的修改，请指定 save_changes 或取消退出")?;
            Ok(Value::Null)
        },
    }
}

fn validate_preview_path(path: &Path) -> Result<()> {
    ensure(
        path.is_absolute()
            && path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("wav"))
            && !path.as_os_str().as_encoded_bytes().contains(&0),
        "请输入有效的 WAV 输出路径",
    )
}

// 受限管道只开放明确列出的查询和候选命令。新增命令默认不开放。
fn permitted(name:&str)->bool {
    matches!(name,"agent_tool"|"capabilities"|"snapshot"|"transport"|"history"|"inspect_song"|"inspect_clip"|"inspect_resources"|"poll_activity"|"inspect_music_blocks"|"inspect_plugin_parameters"|"inspect_routing"|"inspect_candidate"|"inspect_assets"|"inspect_arrangement"|"time_map"|"analyze_harmony"|"analyze_section_harmony"|"find_motif"|"list_instruments"|"list_surge_patches"|"list_personal_presets"|"preview_personal_preset"|"match_timbre"|"search_audio"|"analyze_transcription"|"check_audio_hypotheses"|"verify_transcription"|"compare_transcription"|"analyze_excerpt"|"analyze_mix"|"propose_batch"|"propose_studio_pass"|"propose_personal_preset"|"dispatch.propose_batch"|"dispatch.restore_candidate"|"quit")
}
fn authorize(input:&Value)->Result<()> {
    let op=input["op"].as_str().unwrap_or_default();
    let key=if op=="dispatch"{format!("dispatch.{}",input["action"]["kind"].as_str().unwrap_or_default())}else{op.to_owned()};
    if !permitted(&key) || (op=="quit" && !input["save_changes"].is_null()) || input.get("path").is_some_and(|p|!p.is_null()) ||
        (op=="capabilities" && input["command"].as_str().is_some_and(|name|!permitted(name)&& !name.starts_with("propose_batch."))) {
        return Err(crate::studio::tool_contract::fault("CANDIDATE_ONLY","capabilities","受限 CLI 仅允许查询和暂存，确认或直接编辑请由用户操作"));
    }
    Ok(())
}


pub fn read_request(source: &mut impl BufRead) -> io::Result<Option<(Vec<u8>, usize)>> {
    use crate::studio::tool_contract::MAX_LINE;
    let mut bytes = Vec::new();
    let mut length = 0usize;
    loop {
        let block = source.fill_buf()?;
        if block.is_empty() { return Ok((length != 0).then_some((bytes,length))); }
        let newline = block.iter().position(|b| *b == b'\n');
        let end = newline.unwrap_or(block.len());
        length = length.saturating_add(end);
        if length <= MAX_LINE { bytes.extend_from_slice(&block[..end]); }
        source.consume(end + usize::from(newline.is_some()));
        if newline.is_some() { return Ok(Some((bytes,length))); }
    }
}

// 同一工程只由持锁的会话执行。审查游标属于连接，不能借用其他客户端的读操作。
#[derive(Default)]
pub struct Client {
    restricted: bool,
    attached: bool,
    observed: Option<String>,
    tools: Option<(String, super::agent_tools::Sandbox)>,
    audio: Vec<tempfile::TempDir>,
    changed: bool,
    mix: Option<PendingMix>,
    script: Option<(Value, String, Box<super::agent_tools::script::Job>)>,
}

struct PendingMix {
    id: Value,
    context: String,
    tool: bool,
    job: super::workbench::MixJob,
}

impl Client {
    pub fn standalone(restricted: bool) -> Self {
        Self { restricted, ..Self::default() }
    }

    pub fn attached() -> Self {
        Self { restricted: true, attached: true, ..Self::default() }
    }

    fn tool(&mut self, session: &mut StudioSession, context: String, name: &str, mut args: Value,
        scope: Option<super::agent_tools::BatchScope>) -> Result<Value> {
        use super::agent_tools::Sandbox;
        if session.context_id()? != context {
            return Err(super::tool_contract::fault("STALE_CONTEXT", "snapshot", "工程、会话或候选已变化，请刷新"));
        }
        ensure(args.is_object(), "工具参数须为对象")?;
        let memory = session.conversations.memory_enabled();
        ensure(memory || name != "propose_project_memory", "本工程已关闭记忆")?;
        let wb = &session.workbench;
        let writing = name.starts_with("propose_") || matches!(name, "generate_accompaniment" | "refine_mix_gain");
        if writing {
            session.check_proposal_ready()?;
            ensure(session.conversations.active().draft_view(wb).is_none(), "请先恢复或放弃待审候选")?;
        }
        if self.tools.as_ref().is_none_or(|(id, _)| *id != context) {
            self.tools = Some((context.clone(), Sandbox::from_candidate(wb, scope)?));
            self.audio.clear();
        } else {
            ensure(scope.is_none(), "本轮已限定范围，只在首个工具调用传 scope")?;
        }
        let (_, sandbox) = self.tools.as_mut().unwrap();
        sandbox.count_call()?;
        if name == "listen_excerpt" {
            ensure(super::agent_worker::Worker::listening_enabled()? && args["audio_input"] == true,
                "需开启模型听音，并确认外部模型支持音频输入")?;
            ensure(self.audio.len() < super::tool_contract::AUDIO_EXCERPTS, "本轮最多试听四段")?;
            let directory = tempfile::tempdir_in(wb.path.parent().ok_or("工程缺少目录")?)?;
            let path = directory.path().join("excerpt.wav");
            let excerpt = if args["mix"] == true {
                sandbox.listen_mix(wb,args,&path)?
            } else if args["audio_clip"].is_u64() {
                ensure(args["source"] != "candidate", "原素材试听请指定 original")?;
                args["clip"] = args["audio_clip"].take();
                serde_json::from_value::<Listen>(args)?.render(wb, &path)?
            } else {
                let clip = serde_json::from_value(args["clip"].clone())?;
                json!(wb.render_excerpt(clip, serde_json::from_value(args)?, &path)?)
            };
            self.audio.push(directory);
            return Ok(json!({"result":{"path":path,"excerpt":excerpt},"context_id":context,
                "candidate_version":wb.candidate_version_id()?,"candidate_review_id":wb.review_id()?}));
        }
        if (self.attached && name == "analyze_mix") || name == "propose_mix_calibration" {
            self.mix = Some(PendingMix {
                id: Value::Null, context: session.context_id()?, tool: true,
                job: sandbox.start_mix(wb, name, args)?,
            });
            return Ok(Value::Null);
        }
        let before = sandbox.pending().0.len();
        if name == "inspect_music_script" {
            let job = sandbox.start_script(wb, args, true, std::time::Instant::now() + Duration::from_secs(120))?;
            self.script = Some((Value::Null, session.context_id()?, Box::new(job)));
            return Ok(Value::Null);
        }
        let mut result = sandbox.dispatch(wb, name, args)?;
        if name == "inspect_song_overview" { result = super::agent::memory_view(result, memory); }
        if sandbox.pending().0.len() != before || (writing && sandbox.has_variants()) {
            if let Err(error) = sandbox.publish(session, false) {
                self.tools = None;
                return Err(error);
            }
        }
        let next = session.context_id()?;
        self.tools.as_mut().unwrap().0 = next.clone();
        Ok(json!({"result":result,"context_id":next,"candidate_version":session.workbench.candidate_version_id()?,
            "candidate_review_id":session.review_id()?}))
    }

    pub fn take_changed(&mut self) -> bool { std::mem::take(&mut self.changed) }

    // 每条连接按序处理，脚本每轮最多推进一组。与混音测量共用桌面的让出点。
    pub fn poll_pending(&mut self, session: &mut StudioSession) -> Option<(Value, bool)> {
        if let Some((id, context, mut job)) = self.script.take() {
            let wb = &session.workbench;
            let result = match job.tick(wb) {
                Ok(false) => {
                    self.script = Some((id, context, job));
                    return None;
                }
                done => done.and_then(|_| {
                    if session.context_id()? != context {
                        return Err(super::tool_contract::fault("STALE_CONTEXT", "snapshot", "预演期间会话已变化，请刷新"));
                    }
                    let (_, sandbox) = self.tools.as_mut().ok_or("预演会话已关闭")?;
                    let report = sandbox.finish_script(wb, *job)?;
                    self.observed = session.review_id()?;
                    Ok(json!({"result":report, "context_id":context,
                        "candidate_version":wb.candidate_version_id()?, "candidate_review_id":self.observed}))
                }),
            };
            return Some((Self::reply(id, result), false));
        }
        let mix = self.mix.as_mut()?;
        let result = mix.job.poll(&session.workbench)?;
        let PendingMix { id, mut context, tool, job } = self.mix.take().unwrap();
        let result = result.and_then(|mut data| {
            if session.context_id()? != context {
                return Err(super::tool_contract::fault("STALE_CONTEXT", "snapshot", "测量期间会话已变化，请刷新"));
            }
            if !job.plan.tracks.is_empty() {
                session.check_proposal_ready()?;
                let (key, sandbox) = self.tools.as_mut().ok_or("测量会话已关闭")?;
                let count = sandbox.pending().0.len();
                data = sandbox.finish_mix(&session.workbench, &job, data)?;
                if sandbox.pending().0.len() != count {
                    if let Err(error) = sandbox.publish(session, false) {
                        self.tools = None;
                        return Err(error);
                    }
                    self.changed = true;
                    context = session.context_id()?;
                    *key = context.clone();
                }
            }
            if tool {
                self.observed = session.review_id()?;
                data = json!({"result":data, "candidate_version":session.workbench.candidate_version_id()?,
                    "candidate_review_id":self.observed});
            }
            data["context_id"] = json!(context);
            Ok(data)
        });
        Some((Self::reply(id, result), false))
    }

    pub fn handle(&mut self, session: &mut StudioSession, line: (Vec<u8>, usize)) -> Option<(Value, bool)> {
        let mut id = Value::Null;
        let mut quit = false;
        let result = (|| -> Result<Value> {
            use crate::studio::tool_contract::{budget,MAX_LINE};
            budget("jsonl_bytes",0,line.1,MAX_LINE)?;
            let mut value: Value = serde_json::from_slice(&line.0)?;
            if let Some(request_id) = value.get_mut("id") {
                id = request_id.take();
            }
            if self.restricted {authorize(&value)?;}
            let capabilities=value["op"]=="capabilities";
            self.changed = matches!(value["op"].as_str(), Some("propose_batch" | "propose_studio_pass" | "dispatch" | "propose_personal_preset"))
                || value["op"] == "agent_tool" && value["name"].as_str().is_some_and(|s| s.starts_with("propose_") || matches!(s, "generate_accompaniment" | "refine_mix_gain"));
            let (mut data, should_quit) = dispatch(session, value, self)?;
            if let Some(id)=data.get("candidate_review_id") && !capabilities {
                self.observed=id.as_str().map(str::to_owned);
            }
            if capabilities {
                data["candidate_only"]=json!(self.restricted);
                if self.attached { data["attached"]=json!(true); }
                if self.restricted {
                    for field in ["commands","unavailable"] {
                        if let Some(obj)=data[field].as_object_mut(){obj.retain(|name,_|permitted(name));}
                    }
                }
            }
            quit = should_quit;
            Ok(data)
        })();
        if let Some((request_id, _, _)) = &mut self.script {
            *request_id = id;
            return None;
        }
        if let Some(mix) = &mut self.mix {
            self.changed = false;
            mix.id = id;
            return None;
        }
        Some((Self::reply(id, result), quit))
    }

    fn reply(id: Value, result: Result<Value>) -> Value {
        match result {
            Ok(data) => json!({ "version": VERSION, "id": id, "ok": true, "data": data }),
            Err(error) => {
                let mut reply = json!({ "version": VERSION, "id": id, "ok": false, "error": error.to_string() });
                let mut info = crate::studio::tool_contract::error_info(error.as_ref());
                if let Some(issue) = error.downcast_ref::<BatchError>() {
                    info = issue.info.clone();
                    info["group"] = json!(issue.group);
                    info["operation"] = json!(issue.operation);
                    info["tool"] = json!(issue.tool);
                    info["reason"] = json!(issue.reason);
                    info["retry"] = json!("propose_batch");
                }
                reply["error_info"] = info;
                reply
            }
        }
    }
}

pub fn pipe_name(project: &Path) -> String {
    use sha2::{Digest, Sha256};
    use std::os::windows::ffi::OsStrExt;
    let key = project.as_os_str().encode_wide().flat_map(u16::to_le_bytes).collect::<Vec<_>>();
    format!(r"\\.\pipe\BarStride-{}", super::project_assets::hex(&Sha256::digest(key)))
}
