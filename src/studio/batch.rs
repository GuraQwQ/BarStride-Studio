use super::{Candidate, Deserialize, Result, Sandbox, Value, Workbench, ensure, indexed, json};
use crate::studio::{candidate::OperationError, song::TrackKind};

use schemars::{JsonSchema, r#gen::SchemaGenerator, schema::Schema};

macro_rules! batch_tools {
    ($($name:literal => $args:ident),+ $(,)?) => {
        pub const BATCH_TOOLS: &[&str] = &[$($name),+];

        pub fn batch_schema(tool: &str) -> Option<Value> {
            match tool {
                $($name => Some(json!(schemars::schema_for!(super::$args))),)+
                _ => None,
            }
        }
    };
}

batch_tools! {
    "propose_audio_plan" => AudioPlan,
    "propose_audio_transcription" => AudioProposal,
    "propose_reconstruction" => Reconstruction,
    "propose_section_arrangement" => FixedSection,
    "propose_note_batch" => NoteBatch,
    "propose_step_grid" => GridProposal,
    "propose_range_edit" => RangeProposal,
    "propose_midi_cc" => MidiCc,
    "propose_performance" => Performance,
    "propose_midi_transform" => Transform,
    "propose_track_instrument" => InstrumentChoice,
    "propose_track_and_clip" => Arrange,
    "propose_effect_chain" => EffectChain,
    "propose_bus" => BusProposal,
    "propose_mixer_edit" => MixerEdit,
    "propose_track_output" => TrackOutput,
    "propose_track_send" => SendChange,
    "propose_sidechain" => SidechainProposal,
    "propose_mix_adjust" => MixAdjust,
    "propose_mix_automation" => MixCurve,
    "propose_plugin_parameter" => PluginChange,
}

pub(super) fn insert_note_schema(generator: &mut SchemaGenerator) -> Schema {
    let mut schema = super::Note::json_schema(generator).into_object();
    schema.object().required.remove("id");
    schema.into()
}

fn version_schema(generator: &mut SchemaGenerator) -> Schema {
    Option::<String>::json_schema(generator)
}

fn tool_schema(generator: &mut SchemaGenerator) -> Schema {
    let mut schema = String::json_schema(generator).into_object();
    schema.enum_values = Some(BATCH_TOOLS.iter().map(|name| json!(name)).collect());
    schema.into()
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct BatchRequest {
    /// 首次追加修订时保留可切换的原稿。
    #[serde(default)]
    pub keep_first: bool,
    #[serde(default)]
    #[schemars(length(max = 32))]
    pub read_set: Vec<crate::studio::resource::EvidenceRef>,
    /// 省略时追加沿用原候选范围，新建默认允许整个工程。
    pub scope: Option<BatchScope>,
    pub expected_revision: u32,
    /// 新候选显式传 null，追加时传 inspect_candidate 返回的版本。
    #[schemars(schema_with = "version_schema")]
    pub expected_candidate: Value,
    #[schemars(length(min = 1, max = "crate::studio::tool_contract::MAX_BATCH"))]
    pub groups: Vec<BatchGroup>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BatchScope {
    track: Option<u32>,
    clip: Option<u32>,
    #[serde(default)]
    note_ids: Vec<u32>,
    first_bar: Option<u32>,
    last_bar: Option<u32>,
}

impl BatchScope {
    pub(super) fn resolve(self, song: &super::Song) -> Result<crate::studio::candidate::WriteScope> {
        let range = match (self.first_bar, self.last_bar) {
            (Some(a), Some(b)) if a > 0 && a <= b && b <= song.timing().last_bar() => {
                Some(song.timing().bars(a, b))
            }
            (None, None) => None,
            _ => return Err("请指定有效的全曲首尾小节".into()),
        };
        let track = if let Some(id) = self.clip {
            let track = if let Some((track, clip)) = song.clip(id) {
                ensure(self.note_ids.iter().all(|id| song.pattern(clip).notes.iter().any(|n| n.id == *id)),
                    "音符选区已变化")?;
                track
            } else {
                ensure(self.note_ids.is_empty(), "音频片段没有 MIDI 音符")?;
                song.audio_clip(id).ok_or("请指定当前工程的片段")?.0
            };
            ensure(
                self.track.is_none_or(|id| track.id == id),
                "选区轨道与片段不匹配",
            )?;
            Some(track.id)
        } else {
            ensure(self.note_ids.is_empty(), "音符选区需要片段 ID")?;
            ensure(
                self.track
                    .is_none_or(|id| id == 0 || song.tracks.iter().any(|t| t.id == id)),
                "选区轨道不存在",
            )?;
            self.track
        };
        ensure(
            track.is_some() || range.is_some(),
            "请指定轨道、片段或小节范围",
        )?;
        Ok(crate::studio::candidate::WriteScope {
                controller: None,
            track,
            clip: self.clip,
            notes: self.note_ids,
            range,
        })
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct BatchGroup {
    #[schemars(schema_with = "tool_schema")]
    pub tool: String,
    /// 可用 {"$ref":"1.clip"} 引用本批前组回执中的 ID。
    #[schemars(with = "serde_json::Map<String, Value>")]
    pub args: Value,
    #[serde(default)]
    pub depends_on: Vec<u32>,
}

#[derive(Debug)]
pub struct BatchError {
    pub info: Value,
    pub group: usize,
    pub operation: usize,
    pub tool: String,
    pub reason: String,
}

impl std::fmt::Display for BatchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "第 {} 组 {} 操作 {}：{}",
            self.group, self.tool, self.operation, self.reason
        )
    }
}

impl std::error::Error for BatchError {}

impl BatchRequest {
    pub(crate) fn stage(self, workbench: &mut Workbench) -> Result<Value> {
        use crate::studio::tool_contract::fault;
        if self.expected_revision != workbench.project.revision {
            return Err(fault(
                "STALE_CONTEXT",
                "inspect_song",
                "工程修订已变化，请通过 inspect_song 重新读取",
            ));
        }
        if self.expected_candidate != json!(workbench.candidate_version_id()?) {
            return Err(fault(
                "STALE_CONTEXT",
                "inspect_candidate",
                "候选版本已变化，请通过 inspect_candidate 重新读取",
            ));
        }
        use crate::studio::tool_contract::{budget, cost};
        let prior = workbench
            .candidate
            .as_ref()
            .map_or(&[][..], |c| c.groups.as_slice());
        let prior_count = prior.len();
        ensure(workbench.variant != 1 || workbench.variants[1].0 != "首稿", "请切回修订稿再追加改动")?;
        if self.keep_first {
            ensure(prior_count > 0 && workbench.variants.len() <= 1, "保留首稿需要正在审查的单一候选")?;
        }
        ensure(!self.groups.is_empty(), "请提供至少一组改动")?;
        budget(
            "batch_groups",
            0,
            self.groups.len(),
            workbench.group_limits.batch,
        )?;
        budget("read_set", 0, self.read_set.len(), 32)?;
        let costs: Vec<_> = self
            .groups
            .iter()
            .map(|g| cost(&g.tool, &g.args, g.depends_on.len()))
            .collect();
        let total = costs.iter().fold([0, 0], |[i, b], c| [i + c[0], b + c[1]]);
        workbench
            .group_limits
            .check(prior, self.groups.len(), total)?;
        for reference in &self.read_set {
            reference.check(&workbench.project)?;
        }
        let mut sandbox = Sandbox::from_candidate(workbench, self.scope)?;
        let mut replies = Vec::new();
        for (i, group) in self.groups.into_iter().enumerate() {
            let first = sandbox.groups.len();
            let reply = sandbox
                .batch_group(
                    workbench,
                    &group.tool,
                    group.args,
                    group.depends_on,
                    &replies,
                )
                .map_err(|error| {
                    let (operation, cause) = match error.downcast::<OperationError>() {
                        Ok(error) => (error.index, error.cause),
                        Err(error) => (1, error),
                    };
                    BatchError {
                        group: i + 1,
                        operation,
                        tool: group.tool,
                        info: crate::studio::tool_contract::error_info(cause.as_ref()),
                        reason: cause.to_string(),
                    }
                })?;
            budget("batch_groups",0,sandbox.groups.len()-prior_count,workbench.group_limits.batch)?;
            sandbox.groups[first].charge(costs[i]);
            for staged in &mut sandbox.groups[first..] {
                staged.read_evidence.extend(self.read_set.iter().cloned().map(super::ReadEvidence::Resource));
            }
            replies.push(reply);
        }
        let candidate = Candidate {
            groups: sandbox.groups,
        };
        let version = workbench.version_for_candidate(&candidate)?;
        let first = workbench.candidate.as_ref().filter(|_| self.keep_first).cloned();
        workbench.stage_batch(candidate)?;
        if let Some(first) = first {
            workbench.keep_first(first);
        }
        Ok(json!({
            "first_preserved":self.keep_first,
            "revision": workbench.project.revision,
            "candidate_version": version,
            "preview_only": true,
            "read_set":self.read_set,
            "groups": replies,
        }))
    }
}

impl Sandbox {
    pub(in crate::studio) fn from_candidate(workbench: &Workbench, scope: Option<BatchScope>) -> Result<Self> {
        let mut sandbox = match &workbench.candidate {
            Some(candidate) => Self::from_review(workbench, candidate)?,
            None => Self::new(&workbench.project, None, None, Vec::new(), None),
        };

        let prior = sandbox.groups.iter().find_map(|g| g.write_scope.as_ref());
        let scope = scope
            .map(|s| s.resolve(&workbench.project))
            .transpose()?;
        if let (Some(previous), Some(requested)) = (prior, &scope) {
            ensure(
                previous == requested,
                "OUT_OF_SCOPE：追加时请沿用原候选的授权范围",
            )?;
        }
        if let Some(scope) = scope.or_else(|| prior.cloned()) {
            sandbox.clip = scope.clip;
            sandbox.anchor = scope.range.clone();
            sandbox.selected_notes = scope.notes.clone();
            sandbox.write_scope = Some(scope);
        }
        Ok(sandbox)
    }

    fn batch_group(
        &mut self,
        workbench: &Workbench,
        tool: &str,
        mut args: Value,
        mut dependencies: Vec<u32>,
        replies: &[Value],
    ) -> Result<Value> {
        if !BATCH_TOOLS.contains(&tool) {
            return Err(crate::studio::tool_contract::fault(
                "UNSUPPORTED_CAPABILITY",
                "capabilities",
                "请选择 capabilities 中支持批量提案的工具",
            ));
        }
        let fields = args.as_object_mut().ok_or("args 须为对象")?;
        ensure(tool!="propose_section_arrangement" || fields.contains_key("arrangement_style"),
            "批量编曲需指定 arrangement_style，三版对照请单独调用 agent_tool")?;
        for (key, value) in fields.iter_mut() {
            if key == "operations"
                && let Some(operations) = value.as_array_mut()
            {
                for (i, op) in operations.iter_mut().enumerate() {
                    indexed(i, resolve_ids(op, replies, &mut dependencies))?;
                    if tool == "propose_note_batch"
                        && op["kind"] == "insert"
                        && let Some(note) = op["note"].as_object_mut()
                    {
                        note.insert("id".into(), json!(0));
                    }
                }
            } else {
                resolve_ids(value, replies, &mut dependencies)?;
            }
        }
        if let Some(ids) = fields.remove("depends_on") {
            dependencies.extend(serde_json::from_value::<Vec<u32>>(ids)?);
        }
        dependencies.sort_unstable();
        dependencies.dedup();
        for id in &dependencies {
            ensure(
                self.groups.iter().any(|g| g.id == *id && g.enabled),
                &format!("依赖组 {id} 未启用或不存在，请通过 inspect_candidate 核对"),
            )?;
        }
        if matches!(tool, "propose_track_send" | "propose_track_output")
            && let Some(bus) = args["bus"].as_u64()
            && (bus != 0 || tool == "propose_track_send")
        {
            ensure(
                self.song
                    .tracks
                    .iter()
                    .any(|t| u64::from(t.id) == bus && t.kind == TrackKind::Bus),
                &format!("找不到 Bus {bus}，请通过 inspect_routing 重新查询路由"),
            )?;
        }

        let next = self.song.next_id;
        let previous = self.groups.len();
        let mut reply = self.execute(workbench, tool, args)?;
        ensure(
            self.groups.len() == previous + 1 || matches!(tool, "propose_audio_plan" | "propose_reconstruction" | "propose_audio_transcription" | "propose_section_arrangement" | "propose_performance") && self.groups.len() > previous,
            "提案工具产生的候选组数无效",
        )?;
        if tool=="propose_performance"{
            reply["review_groups"]=json!(self.groups[previous..].iter().map(|g|json!({"group":g.id,"clip":g.clip,"track":g.track})).collect::<Vec<_>>());
            reply["clip"]=json!(self.groups[previous].clip);
            reply["track"]=json!(self.groups[previous].track);
        }
        if matches!(tool,"propose_section_arrangement"|"propose_performance") {
            for (row, group) in reply["review_groups"].as_array_mut().unwrap().iter_mut().zip(&mut self.groups[previous..]) {
                group.depends_on.extend_from_slice(&dependencies);
                group.depends_on.sort_unstable();
                group.depends_on.dedup();
                row["depends_on"]=json!(group.depends_on);
                row["range"]=json!(group.range());
            }
            reply["tool"]=json!(tool);
            reply["created_ids"]=json!((next..self.song.next_id).collect::<Vec<_>>());
            reply["depends_on"]=reply["review_groups"][0]["depends_on"].clone();
            return Ok(reply);
        }
        if matches!(tool, "propose_reconstruction" | "propose_audio_transcription")
            && let Some(rows) = reply["review_groups"].as_array_mut() {
            for (item,row) in self.groups[previous..].iter_mut().zip(rows) {
                item.depends_on.extend_from_slice(&dependencies);
                item.depends_on.sort_unstable();
                item.depends_on.dedup();
                row["depends_on"] = json!(item.depends_on);
                row["range"] = json!(item.range());
                row["created_ids"] = json!(item.created_ids());
            }
        }
        let group = &mut self.groups[previous];
        group.depends_on.extend(dependencies);
        group.depends_on.sort_unstable();
        group.depends_on.dedup();
        group.batch_cost = None;
        reply["depends_on"] = json!(group.depends_on);
        reply["range"] = json!(group.range());
        reply["tool"] = json!(tool);
        if reply.get("created_ids").is_none() {
            reply["created_ids"] = json!((next..self.song.next_id).collect::<Vec<_>>());
        }
        if tool == "propose_reconstruction" { return Ok(reply); }
        if tool == "propose_audio_plan" {
            reply["track"] = reply["tracks"][0].clone();
            reply["clip"] = reply["clips"][0].clone();
            for (row, group) in reply["review_groups"].as_array_mut().unwrap().iter_mut().zip(&self.groups[previous..]) {
                row["impact"]=group.impact(&self.song,None);
                row["depends_on"]=json!(group.depends_on);
            }
            return Ok(reply);
        }
        let mut track = group.track;
        let mut clip = group.clip;
        for t in &self.song.tracks {
            if t.id >= next {
                track = t.id;
            }
            if let Some(c) = t.clips.iter().find(|c| c.id >= next) {
                (track, clip) = (t.id, c.id);
                break;
            }
        }
        reply["impact"] = group.impact(
            &self.song,
            (group.humming.is_some() && clip != 0).then_some((track, clip)),
        );
        if track != 0 {
            reply["track"] = json!(track);
        }
        if clip != 0 {
            reply["clip"] = json!(clip);
        }
        Ok(reply)
    }
}

fn resolve_ids(value: &mut Value, replies: &[Value], dependencies: &mut Vec<u32>) -> Result<()> {
    match value {
        Value::Object(map) if map.contains_key("$ref") => {
            ensure(map.len() == 1, "临时引用只接受一个 $ref 字段")?;
            let reference = map["$ref"].as_str().ok_or("请使用 1.clip 形式的引用")?;
            let (index, field) = reference.split_once('.').ok_or("请指定引用的组号和字段")?;
            let prior = index
                .parse::<usize>()?
                .checked_sub(1)
                .and_then(|n| replies.get(n))
                .ok_or("只能引用本批次前面的组，序号从 1 开始")?;
            let id = match field {
                "track" | "clip" | "bus" | "group" => prior.get(field),
                _ => field
                    .strip_prefix("created_ids.")
                    .and_then(|i| i.parse::<usize>().ok())
                    .and_then(|i| prior["created_ids"].get(i)),
            }
            .and_then(Value::as_u64)
            .ok_or_else(|| format!("找不到临时引用 {reference}"))?;
            let owner = prior["review_groups"].as_array().filter(|_| field != "group").and_then(|rows|rows.iter()
                .find(|row|row["created_ids"].as_array().is_some_and(|items|items.iter().any(|v|v.as_u64()==Some(id)))));
            dependencies.push(owner.unwrap_or(prior)["group"].as_u64().ok_or("缺少候选组编号")? as u32);
            *value = json!(id);
        }
        Value::Object(map) => {
            for item in map.values_mut() {
                resolve_ids(item, replies, dependencies)?;
            }
        }
        Value::Array(items) => {
            for item in items {
                resolve_ids(item, replies, dependencies)?;
            }
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_exposes_every_tool_and_required_nullable_version() {
        let schema = json!(schemars::schema_for!(BatchRequest));
        assert!(
            schema["required"]
                .as_array()
                .unwrap()
                .contains(&json!("expected_candidate"))
        );
        let types = schema["properties"]["expected_candidate"]["type"]
            .as_array()
            .unwrap();
        assert!(types.contains(&json!("string")) && types.contains(&json!("null")));
        for name in BATCH_TOOLS {
            let args = batch_schema(name).unwrap();
            if *name=="propose_mixer_edit" {
                let variants=args["oneOf"].as_array().unwrap();
                assert_eq!(variants.iter().map(|v|v["properties"]["kind"]["enum"][0].as_str().unwrap())
                    .collect::<Vec<_>>(),["rack","parallel","trim","map_cc"]);
            } else {
                assert!(args["properties"].is_object(), "{name}");
            }
        }
        assert!(batch_schema("accept").is_none());
    }

    #[test]
    fn version_guard_requires_explicit_null_or_version() {
        let mut value = json!({"expected_revision":4, "groups":[]});
        assert!(serde_json::from_value::<BatchRequest>(value.clone()).is_err());
        value["expected_candidate"] = Value::Null;
        assert!(serde_json::from_value::<BatchRequest>(value.clone()).is_ok());
        value["expected_candidate"] = json!("candidate-345");
        assert!(serde_json::from_value::<BatchRequest>(value).is_ok());
    }

    #[test]
    fn references_use_batch_positions_and_actual_candidate_group_ids() -> Result<()> {
        let replies = [json!({"group":5, "track":18, "created_ids":[18,19]})];
        let mut dependencies = Vec::new();
        let mut args = json!({"routes":[{"track":{"$ref":"1.created_ids.0"}}]});
        resolve_ids(&mut args, &replies, &mut dependencies)?;
        assert_eq!(args["routes"][0]["track"], 18);
        assert_eq!(dependencies, [5]);
        for reference in [
            "0.track",
            "2.track",
            "1.clip",
            "1.created_ids.2",
            "1.depends_on",
        ] {
            let mut bad = json!({"$ref":reference});
            assert!(resolve_ids(&mut bad, &replies, &mut dependencies).is_err());
        }
        Ok(())
    }

    #[cfg(barstride_local_verify)]
    #[test]
    fn toggled_piano_tracks_keep_their_actual_owner_on_append() -> Result<()> {
        use crate::studio::{candidate::CandidateGroup, song::Note, workbench::HOSTED_ENGINE_TEST};
        let _engine=HOSTED_ENGINE_TEST.lock().unwrap_or_else(|e|e.into_inner());
        let folder=tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
        let mut bench=Workbench::open(folder.path().join("分轨.bar"),true)?;
        let mut song=bench.project.clone();
        let mut groups=vec![];
        for pitch in [48,72] {
            let group=CandidateGroup::humming(&song,None,0,1920,vec![
                Note{id:0,pitch,start:0,length:960,velocity:80}]);
            Workbench::append_built_group(&mut song,&mut groups,group)?;
        }
        bench.stage_batch(Candidate{groups})?;
        bench.toggle_group(1,false)?;
        let preview = Sandbox::from_candidate(&bench, None)?;
        assert_eq!(bench.candidate_version_id()?, Some(bench.version_for_candidate(
            &Candidate { groups: preview.groups })?));
        let track=bench.candidate_preview(bench.candidate.as_ref().unwrap())?.tracks.last().unwrap().id;
        let request:BatchRequest=serde_json::from_value(json!({
            "expected_revision":bench.project.revision,"expected_candidate":bench.candidate_version_id()?,
            "groups":[{"tool":"propose_mix_adjust","args":{"track":track,"muted":true}}]
        }))?;
        let result=request.stage(&mut bench)?;
        assert_eq!(result["groups"][0]["depends_on"],json!([2]));
        let saved = serde_json::to_vec(&bench.candidate)?;
        bench.candidate = serde_json::from_slice(&saved)?;
        let restored = bench.candidate_preview(bench.candidate.as_ref().unwrap())?;
        assert!(restored.tracks.iter().find(|t|t.id==track).unwrap().mix.muted);
        if bench.toggle_group(1,true).is_ok() && let Ok(projection)=bench.candidate_preview(bench.candidate.as_ref().unwrap()){
            assert!(!projection.tracks.iter().find(|t|t.id==track).unwrap().mix.muted);
        }
        Ok(())
    }

    #[cfg(barstride_local_verify)]
    #[test]
    fn batch_is_atomic_versioned_and_undoable() -> Result<()> {
        use crate::studio::workbench::{Command, HOSTED_ENGINE_TEST};

        let _engine = HOSTED_ENGINE_TEST
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let folder = tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
        let mut bench = Workbench::open(folder.path().join("跨轨批次.json"), true)?;
        let original = bench.project.clone();
        let request = |version: Value, groups: Value| -> Result<BatchRequest> {
            Ok(serde_json::from_value(json!({
                "expected_revision":original.revision, "expected_candidate":version, "groups":groups
            }))?)
        };
        let add = json!({"tool":"propose_track_and_clip", "args":{
            "operation":"add_clip", "title":"新乐句", "start":0, "length":3840
        }});
        let note =
            json!({"kind":"insert","note":{"pitch":64,"velocity":85,"start":0,"length":480}});
        let notes = json!({"tool":"propose_note_batch", "args":{
            "title":"首音", "clip":{"$ref":"1.clip"}, "operations":[note]
        }});
        let first = request(Value::Null, json!([add, notes]))?.stage(&mut bench)?;
        let version = first["candidate_version"].clone();
        assert_eq!(version, json!(bench.candidate_version_id()?));
        assert_eq!(first["groups"][1]["depends_on"], json!([1]));
        assert!(bench.project == original);
        assert!(
            request(Value::Null, json!([add]))?
                .stage(&mut bench)
                .is_err()
        );
        let mut invalid = notes.clone();
        invalid["args"]["operations"] = json!([note,{"kind":"delete","id":999999}]);
        let error = request(version.clone(), json!([add, invalid]))?
            .stage(&mut bench)
            .unwrap_err();
        let error = error.downcast_ref::<BatchError>().unwrap();
        assert_eq!((error.group, error.operation), (2, 2));
        assert_eq!(version, json!(bench.candidate_version_id()?));
        assert!(bench.project == original);

        let second = request(version.clone(), json!([add, notes]))?.stage(&mut bench)?;
        assert_eq!(second["groups"][1]["depends_on"], json!([3]));
        assert!(request(version, json!([add]))?.stage(&mut bench).is_err());
        bench.toggle_group(3, false)?;
        assert!(!bench.candidate.as_ref().unwrap().groups[3].enabled);
        bench.toggle_group(3, true)?;
        bench.toggle_group(4, true)?;
        bench.accept()?;
        assert_eq!(bench.project.tracks.len(), original.tracks.len() + 2);
        assert_eq!(bench.project.revision, original.revision + 1);
        bench.dispatch(Command::Undo)?;
        assert_eq!(bench.project.tracks.len(), original.tracks.len());
        Ok(())
    }
}
