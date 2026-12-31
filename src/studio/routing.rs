use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::song::{AutomationCurve, AutomationPoint, BuiltinEffect, Change, EffectSource, MidiController,
    PARAMETER_SCALE, ParamRef, ParamTarget, Song, Track, TrackEffect, TrackKind};
use crate::project::{Result, ensure};

#[repr(u32)]
#[derive(schemars::JsonSchema, Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SendTap {
    PreFx,
    PreFader,
    #[default]
    PostFader,
}

#[derive(schemars::JsonSchema, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sidechain {
    pub source: u32,
    pub port: u32,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReturnChain {
    name: String,
    tap: SendTap,
    db: i32,
    effects: Vec<BuiltinEffect>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum MixerEdit {
    Rack { tracks: Vec<u32>, serial: Vec<BuiltinEffect>, parallel: Vec<ReturnChain> },
    Parallel { tracks: Vec<u32>, effects: Vec<BuiltinEffect>, name: String, db: i32, tap: SendTap },
    Trim { tracks: Vec<u32>, db: i32 },
    MapCc { clip: u32, cc: u8, track: u32, target: ParamTarget, min: u32, max: u32 },
}

impl Song {
    // 仅手工推子手势扩展联动范围，模型和自动化始终只写显式选定的目标。
    pub(super) fn fader_change(&self, track: u32, mix: super::song::Mix) -> Result<Change> {
        let one = Change::Mix { track, mix };
        let Some(group) = self.fader_links.iter().find(|g| g.contains(&track)) else { return Ok(one); };
        let source = self.tracks.iter().find(|t|t.id==track).ok_or("通道已删除")?;
        ensure((-60..=6).contains(&mix.db), "无效的音量")?;
        let db = mix.db - source.mix.db;
        if db == 0 { return Ok(one); }
        let mut changes = self.mixer_changes(MixerEdit::Trim { tracks: group.clone(), db })?;
        // 保留同次操作中对源通道声像、独奏和静音的修改。
        changes.push(one);
        Ok(Change::Batch { changes })
    }

    pub(super) fn set_fader_link(&mut self, mut tracks:Vec<u32>, enabled:bool) -> Result<()> {
        ensure(!tracks.is_empty() && tracks.len() <= 64, "请选择需要联动的推子")?;
        tracks.sort_unstable();
        if enabled {
            ensure(tracks.len()>=2 && tracks.iter().all(|id| self.tracks.iter().any(|t| t.id==*id
                && !t.mix_automation.iter().any(|a|a.target==ParamTarget::Volume))), "请选择至少两条没有音量自动化的通道")?;
            self.fader_links.push(tracks);
        } else {
            let index = self.fader_links.iter().position(|g| *g==tracks).ok_or("请按原分组解除推子联动")?;
            self.fader_links.remove(index);
        }
        Ok(())
    }

    pub(super) fn mixer_changes(&self, edit: MixerEdit) -> Result<Vec<Change>> {
        let channel = |id| self.tracks.iter().find(|t| t.id == id).ok_or("调音台通道已删除");
        if let MixerEdit::Rack { tracks, .. } | MixerEdit::Parallel { tracks, .. } | MixerEdit::Trim { tracks, .. } = &edit {
            ensure((1..=64).contains(&tracks.len()) && tracks.iter().collect::<HashSet<_>>().len() == tracks.len(),
                "请选择 1 到 64 个不重复的通道")?;
        }
        let mut changes = Vec::new();
        match edit {
            MixerEdit::Rack { tracks, serial, parallel } => {
                ensure(serial.len() <= 8 && parallel.len() <= 4 && !(serial.is_empty() && parallel.is_empty()),
                    "请配置 1 至 8 个串联效果或最多 4 条并联返回")?;
                let mut draft = self.clone();
                for &track in &tracks {
                    ensure(channel(track)?.frozen.is_none(), "请先解冻来源通道")?;
                    for &effect in &serial {
                        let add = Change::AddEffect { track, source: EffectSource::Builtin { effect } };
                        draft.apply(add.clone())?;
                        changes.push(add);
                    }
                }
                for ReturnChain { name, effects, db, tap } in parallel {
                    let branch = draft.mixer_changes(MixerEdit::Parallel { tracks: tracks.clone(), effects, db, name, tap })?;
                    for change in &branch { draft.apply(change.clone())?; }
                    changes.extend(branch);
                }
            }
            MixerEdit::Parallel { tracks, effects, name, db, tap } => {
                ensure((1..=8).contains(&effects.len()) && !name.trim().is_empty(), "并行总线需要名称和 1 到 8 个效果器")?;
                ensure((-60..=6).contains(&db), "发送电平须在 -60 到 +6 dB 范围内")?;
                let bus = self.next_id;
                changes.push(Change::AddBus);
                changes.push(Change::SetTrack { track:bus, name:name.trim().into(), color:0, role:None });
                changes.extend(effects.into_iter().map(|effect| Change::AddEffect {
                    track:bus, source:EffectSource::Builtin { effect },
                }));
                for track in tracks {
                    channel(track)?;
                    changes.push(Change::SetTrackSend { track, bus, db:Some(db), tap:Some(tap) });
                }
            }
            MixerEdit::Trim { tracks, db } => {
                ensure(db != 0 && (-66..=66).contains(&db), "请输入非零的音量调整值")?;
                for track in tracks {
                    let t = channel(track)?;
                    ensure(!t.mix_automation.iter().any(|a| a.target == ParamTarget::Volume),
                        "选中通道包含音量自动化，请先取消选择该通道")?;
                    let mut mix = t.mix;
                    mix.db += db;
                    ensure((-60..=6).contains(&mix.db), "有通道超出 -60 到 +6 dB，请缩小调整幅度")?;
                    changes.push(Change::Mix { track, mix });
                }
            }
            MixerEdit::MapCc { clip, cc, track, target, min, max } => {
                let (_, c) = self.clip(clip).ok_or("请选择 MIDI 片段")?;
                let source = self.pattern(c);
                let t = channel(track)?;
                ensure(cc < 120 && min <= PARAMETER_SCALE && max <= PARAMETER_SCALE && min != max,
                    "请设定 CC 0 到 119 和两个不同的归一化端点")?;
                ensure(!t.mix_automation.iter().any(|a| a.target == target), "目标已有自动化，请选择空泳道")?;
                let base = if target == ParamTarget::Mute { u32::from(t.mix.muted) * PARAMETER_SCALE }
                    else { super::automation_write::mix_base(t, target)? };
                let mut values = BTreeMap::new();
                for event in source.midi_controls.iter().filter(|e| e.controller == MidiController::Cc(cc)) {
                    let value = (min * (127 - event.value) + max * event.value + 63) / 127;
                    values.insert(c.start + event.tick, value);
                }
                ensure(!values.is_empty(), "源片段没有该 CC 事件")?;
                // 控制器保持到下一事件，首个事件前和片段结束后恢复原推子。
                values.entry(0).or_insert(base);
                values.insert(c.start + source.length, base);
                let points = values.into_iter().map(|(tick, value)| AutomationPoint {
                    tick, value, curve:AutomationCurve::Step, bend:50,
                }).collect();
                changes.push(ParamRef { track, target }.change(points));
            }
        }
        Ok(changes)
    }
}

impl TrackEffect {
    pub(super) fn validate_sidechain(&self, link: Sidechain) -> Result<()> {
        ensure(match self.source {
            EffectSource::Builtin { effect } => effect == BuiltinEffect::Compressor && link.port == 1,
            EffectSource::Vst3 { .. } => link.port > 0 && link.port <= i32::MAX as u32,
        }, "效果器未提供指定侧链输入")
    }
}

impl Track {
    pub(super) fn requires_live_effects(&self) -> bool {
        self.sends.iter().any(|s| s.tap == SendTap::PreFx)
            || self.effects.iter().any(|e| e.sidechain.is_some())
    }
}

type Links = HashMap<u32, Vec<u32>>;

fn reachable(links: &Links, sources: &HashSet<u32>) -> HashSet<u32> {
    let mut reached = sources.clone();
    let mut pending: Vec<_> = sources.iter().copied().collect();
    while let Some(id) = pending.pop() {
        for &target in links.get(&id).into_iter().flatten() {
            if target != 0 && reached.insert(target) {
                pending.push(target);
            }
        }
    }
    reached
}

pub(super) struct Routing {
    pub outputs: HashSet<u32>,
    pub sends: HashSet<(u32, u32)>,
    pub triggers: HashSet<u32>,
}

impl Song {
    fn effect_chains(&self) -> impl Iterator<Item = (u32, &[TrackEffect])> {
        self.tracks.iter().map(|t| (t.id, t.effects.as_slice()))
            .chain([(0, self.master_effects.as_slice())])
    }

    pub(super) fn trigger_routes(&self) -> impl Iterator<Item = (u32, u32, u32, u32)> + '_ {
        self.effect_chains().flat_map(|(target, effects)| effects.iter().filter_map(move |e| {
            e.sidechain.map(|link| (link.source, target, e.id, link.port))
        }))
    }

    pub(super) fn audio_routes(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.tracks.iter().flat_map(|t| t.output_bus.into_iter()
            .chain(t.sends.iter().map(|s| s.bus)).map(move |bus| (t.id, bus)))
    }

    pub(super) fn check_playback_cues(&self, routes: &[super::devices::TrackInput]) -> Result<()> {
        use super::devices::Monitor;
        if routes.iter().all(|r| r.playback.is_empty()) { return Ok(()); }
        let live: HashSet<_> = routes.iter().filter(|r| r.cue_output.is_none()
            && (r.monitor == Monitor::In || (r.monitor == Monitor::Auto && r.armed))).map(|r| r.track).collect();
        if live.is_empty() { return Ok(()); }
        let mut links = Links::new();
        for (from, to) in self.audio_routes() { links.entry(from).or_default().push(to); }
        let sources = reachable(&links, &live);
        ensure(routes.iter().flat_map(|r| &r.playback).all(|cue| !sources.contains(&cue.track)),
            "当前伴奏源包含主混音直监听，请改选伴奏轨或将监听送至独立输出")
    }

    fn graph(&self) -> Links {
        let mut graph = Links::new();
        for (from, to) in self.audio_routes().chain(self.trigger_routes().map(|(from, to, ..)| (from, to))) {
            graph.entry(from).or_default().push(to);
        }
        graph
    }

    pub(super) fn check_connection(&self, source: u32, target: u32) -> Result<()> {
        ensure(self.tracks.iter().any(|t| t.id == source), "未找到来源轨道")?;
        ensure(!reachable(&self.graph(), &HashSet::from([target])).contains(&source),
            "该路由会形成音频反馈环")
    }

    pub(super) fn validate_routing(&self) -> Result<()> {
        let mut members = HashSet::new();
        for group in &self.fader_links {
            ensure((2..=64).contains(&group.len()) && group.windows(2).all(|p|p[0]<p[1])
                && group.iter().all(|id| members.insert(*id) && self.tracks.iter().any(|t|t.id==*id)),
                "推子联动包含已删除或重复分组的通道")?;
        }
        let mut inputs: BTreeMap<_, usize> = self.tracks.iter().map(|t| (t.id, 0)).collect();
        ensure(!inputs.contains_key(&0) && inputs.len() == self.tracks.len(), "轨道标识无效或重复")?;
        let buses: HashSet<_> = self.tracks.iter().filter(|t| t.kind == TrackKind::Bus).map(|t| t.id).collect();
        for track in &self.tracks {
            let mut targets = HashSet::new();
            ensure(!members.contains(&track.id) || !track.mix_automation.iter().any(|a| a.target == ParamTarget::Volume),
                "请先解除推子联动再写入音量自动化")?;
            ensure(track.output_bus.is_none_or(|bus| buses.contains(&bus)), "未找到输出 Bus")?;
            ensure(track.sends.iter().all(|s| buses.contains(&s.bus)
                && targets.insert(s.bus) && (-60..=6).contains(&s.db)), "无效的轨道发送")?;
        }
        for (_, effects) in self.effect_chains() {
            for effect in effects {
                if let Some(link) = effect.sidechain {
                    ensure(inputs.contains_key(&link.source), "未找到侧链来源轨道")?;
                    effect.validate_sidechain(link)?;
                }
            }
        }
        // 图中同时计入音频和检测信号。迭代拓扑排序可校验从磁盘读入的任意长 Bus 链。
        let graph = self.graph();
        for &target in graph.values().flatten() {
            if target != 0 { *inputs.get_mut(&target).ok_or("未找到路由目标")? += 1; }
        }
        let mut pending: Vec<_> = inputs.iter().filter_map(|(&id, &n)| (n == 0).then_some(id)).collect();
        while let Some(id) = pending.pop() {
            for target in graph.get(&id).into_iter().flatten() {
                if let Some(degree) = inputs.get_mut(target) {
                    *degree -= 1;
                    if *degree == 0 { pending.push(*target); }
                }
            }
        }
        if let Some((id, _)) = inputs.iter().find(|(_, n)| **n > 0) {
            return Err(format!("音频反馈环影响轨道 #{id}").into());
        }
        Ok(())
    }

    pub(super) fn disconnect_source(&mut self, source: u32) {
        for effect in self.tracks.iter_mut().flat_map(|t| &mut t.effects).chain(&mut self.master_effects) {
            if effect.sidechain.is_some_and(|link| link.source == source) { effect.sidechain = None; }
        }
    }

    pub(super) fn routing(&self) -> Routing {
        let solo: HashSet<_> = self.tracks.iter().filter(|t| t.mix.solo).map(|t| t.id).collect();
        let muted: HashSet<_> = self.tracks.iter().filter(|t| t.mix.muted).map(|t| t.id).collect();
        let mut downstream = Links::new();
        let mut upstream = Links::new();
        for (from, to) in self.audio_routes().filter(|(from, _)| !muted.contains(from)) {
            downstream.entry(from).or_default().push(to);
            upstream.entry(to).or_default().push(from);
        }
        let after = reachable(&downstream, &solo);
        let mut before = reachable(&upstream, &solo);
        // 独奏保留目标效果器的侧链及其上游，检测信号不随之混入主输出。
        let mut keys = HashSet::new();
        for (from, to, ..) in self.trigger_routes() {
            if muted.contains(&from) { continue; }
            if to == 0 || after.contains(&to) || before.contains(&to) { keys.insert(from); }
            upstream.entry(to).or_default().push(from);
        }
        before.extend(reachable(&upstream, &keys));
        let enabled = |from, to| !muted.contains(&from)
            && (solo.is_empty() || after.contains(&from) || before.contains(&to));
        Routing {
            outputs: self.tracks.iter().filter(|t| enabled(t.id, t.output_bus.unwrap_or(0))).map(|t| t.id).collect(),
            sends: self.tracks.iter().flat_map(|t| t.sends.iter().map(move |s| (t.id, s.bus)))
                .filter(|&(from, to)| enabled(from, to)).collect(),
            triggers: self.trigger_routes().filter(|&(from, to, ..)| !muted.contains(&from)
                && (solo.is_empty() || to == 0 || after.contains(&to) || before.contains(&to)))
                .map(|(from, ..)| from).collect(),
        }
    }

    // 只沿音频输出和发送回溯，独奏时保留的侧链检测信号不算伴奏。
    pub(super) fn has_accompaniment(&self, track: u32, range: std::ops::Range<u32>) -> bool {
        let active = self.routing();
        let mut upstream = Links::new();
        for channel in &self.tracks {
            if active.outputs.contains(&channel.id) {
                upstream.entry(channel.output_bus.unwrap_or(0)).or_default().push(channel.id);
            }
        }
        for (source, bus) in active.sends {
            upstream.entry(bus).or_default().push(source);
        }
        let heard = reachable(&upstream, &HashSet::from([0]));
        let timing = self.timing();
        self.tracks.iter().any(|t| {
            t.id != track && heard.contains(&t.id) && (
                t.audio_clips.iter().any(|c| c.start < range.end &&
                    u64::from(c.start) + c.length(&timing) > u64::from(range.start))
                || t.clips.iter().any(|c| {
                    let p = self.pattern(c);
                    c.start < range.end && c.start + p.length > range.start &&
                    (!p.midi_chain.is_empty() || p.notes.iter().any(|n| {
                        let at = c.start + n.start;
                        at < range.end && at + n.length > range.start
                    }))
                })
            )
        })
    }

    pub(super) fn routing_view(&self) -> Value {
        let active = self.routing();
        let mut edges = Vec::new();
        for t in &self.tracks {
            edges.push(json!({"kind":"output","source":t.id,"target":t.output_bus.unwrap_or(0),
                "enabled":active.outputs.contains(&t.id),
                "automated_targets":t.mix_automation.iter().map(|l|l.target).chain(t.automation.iter().map(|l|l.target())).collect::<Vec<_>>()}));
            for s in &t.sends {
                edges.push(json!({"kind":"send","source":t.id,"target":s.bus,"db":s.db,
                    "tap":s.tap,"enabled":active.sends.contains(&(t.id,s.bus))}));
            }
        }
        for (source, target, effect, port) in self.trigger_routes() {
            edges.push(json!({"kind":"sidechain","source":source,"target":target,
                "effect_id":effect,"port":port,"enabled":active.triggers.contains(&source)}));
        }
        json!({"revision":self.revision,"edges":edges,
            "master":{"id":0,"db":self.master_db,"parameters":self.master_parameters,
                "automation":self.master_automation,"mixAutomation":self.master_mix_automation},
            "chains":self.effect_chains().map(|(track,effects)|json!({"track":track,
                "effects":effects.iter().map(|e| json!({"id":e.id,"source":e.source})).collect::<Vec<_>>()
            })).collect::<Vec<_>>()})
    }

    pub(super) fn prepare_stem(&mut self, id: u32) {
        let mut inputs = Links::new();
        for (from, targets) in self.graph() {
            for to in targets { inputs.entry(to).or_default().push(from); }
        }
        let needed = reachable(&inputs, &HashSet::from([id]));
        self.tracks.retain(|t| needed.contains(&t.id));
        for t in &mut self.tracks {
            t.mix.solo = t.id == id;
            if t.mix.solo { t.mix.muted = false; }
            t.output_bus = t.output_bus.filter(|bus| needed.contains(bus));
            t.sends.retain(|s| needed.contains(&s.bus));
            t.mix_automation.retain(|lane| !matches!(lane.target, super::song::ParamTarget::Send { bus } if !needed.contains(&bus)));
        }
        self.master_effects.clear();
        self.master_parameters.clear();
        self.master_automation.clear();
        self.master_mix_automation.clear();
        self.master_db = 0;
    }
}

impl super::workbench::Workbench {
    pub(super) fn check_sidechain_port(&self, song: &Song, track: u32, slot: u32, sidechain: Option<Sidechain>) -> Result<()> {
        let Some(link) = sidechain else { return Ok(()); };
        let effect = song.effect_chains().find(|(id, _)| *id == track)
            .and_then(|(_, effects)| effects.iter().find(|e| e.id == slot))
            .ok_or("未找到侧链目标效果器")?;
        effect.validate_sidechain(link)?;
        if matches!(effect.source, EffectSource::Vst3 { .. }) {
            let info = self.engine.plugin_info(track, slot)?;
            let inputs = info["inputs"].as_array().ok_or("插件未提供输入端口")?;
            ensure(inputs.iter().any(|p| p["port"] == 0 && p["channels"] == 2)
                && inputs.iter().any(|p| p["port"] == link.port && (p["channels"] == 1 || p["channels"] == 2)),
                "请选择具有立体声主输入及单声道或立体声辅助输入的插件端口")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::song::{MidiControlPoint, TrackSend};

    #[test]
    fn tuning_uses_the_same_bars_and_tracks_as_the_mix() -> Result<()> {
        let mut song = Song::empty();
        let vocal = song.apply(Change::AddAudioTrack)?.unwrap();
        let keys = song.apply(Change::AddTrack)?.unwrap();
        song.add_midi_take(keys, 3840, 3840, vec![super::super::song::Note {
            id:0, start:240, length:480, pitch:60, velocity:90,
        }], vec![])?;
        assert!(!song.has_accompaniment(vocal,0..4080));
        assert!(song.has_accompaniment(vocal,4080..4560));
        assert!(!song.has_accompaniment(vocal,4560..7680));
        song.track_mut(keys)?.mix.muted = true;
        assert!(!song.has_accompaniment(vocal,3840..7680));
        song.track_mut(keys)?.mix.muted = false;
        song.track_mut(vocal)?.mix.solo = true;
        assert!(!song.has_accompaniment(vocal,3840..7680));
        Ok(())
    }

    #[test]
    fn mixer_keeps_dry_paths_and_maps_cc_only_inside_source() -> Result<()> {
        let mut song = Song::empty();
        let a = song.apply(Change::AddTrack)?.unwrap();
        let b = song.apply(Change::AddAudioTrack)?.unwrap();
        let bus = song.next_id;
        let changes = song.mixer_changes(MixerEdit::Parallel {
            tracks:vec![a,b], effects:vec![BuiltinEffect::Compressor, BuiltinEffect::Equaliser],
            name:"鼓组".into(), db:-10, tap:SendTap::PreFader,
        })?;
        song.apply(Change::Batch { changes })?;
        assert_eq!(song.routing().sends, HashSet::from([(a,bus),(b,bus)]));
        assert!(song.tracks.iter().all(|t| t.output_bus.is_none()));
        assert_eq!(song.track_mut(bus)?.effects.len(), 2);
        assert!(song.mixer_changes(MixerEdit::Trim { tracks:vec![a,b], db:7 }).is_err());
        let changes = song.mixer_changes(MixerEdit::Trim { tracks:vec![a,b], db:-3 })?;
        let initial = song.track_mut(a)?.mix.db;
        song.apply(Change::Batch { changes })?;
        assert_eq!(song.track_mut(a)?.mix.db, initial - 3);
        assert_eq!(song.track_mut(b)?.mix.db, -3);
        let clip = song.apply(Change::AddClip { track:a, start:480, length:960 })?.unwrap();
        song.apply(Change::SetMidiControls { clip, controller:MidiController::Cc(1),
            points:vec![MidiControlPoint { tick:0, value:0 }, MidiControlPoint { tick:120, value:127 }] })?;
        let map = || MixerEdit::MapCc { clip, cc:1, track:b, target:ParamTarget::Pan, min:PARAMETER_SCALE, max:0 };
        let changes = song.mixer_changes(map())?;
        song.apply(Change::Batch { changes })?;
        let points = &song.track_mut(b)?.mix_automation[0].points;
        assert_eq!(points.iter().map(|p| (p.tick, p.value)).collect::<Vec<_>>(),
            [(0,500000),(480,1000000),(600,0),(1440,500000)]);
        assert!(song.mixer_changes(map()).is_err());
        song.set_fader_link(vec![a, b], true)?;
        let volume = song.mixer_changes(MixerEdit::MapCc {
            clip, cc:1, track:b, target:ParamTarget::Volume, min:0, max:PARAMETER_SCALE,
        })?;
        assert!(song.apply(Change::Batch { changes:volume }).is_err());
        song.validate()
    }

    #[test]
    fn cue_backing_excludes_live_input_through_buses() -> Result<()> {
        use super::super::devices::{TrackInput, Monitor, PlaybackCue};
        let mut song = Song::empty();
        let a = song.apply(Change::AddAudioTrack)?.unwrap();
        let b = song.apply(Change::AddBus)?.unwrap();
        let c = song.apply(Change::AddBus)?.unwrap();
        let mut route: TrackInput = serde_json::from_value(serde_json::json!({"track":a,"channel":0}))?;
        route.monitor = Monitor::In;
        route.playback.push(PlaybackCue { track:c, output:2, db:0, pan:0 });
        song.check_playback_cues(&[route.clone()])?;
        song.apply(Change::SetTrackOutput { track:a, bus:Some(b) })?;
        song.apply(Change::SetTrackSend { track:b, bus:c, db:Some(-12), tap:None })?;
        assert!(song.check_playback_cues(&[route.clone()]).is_err());
        route.cue_output = Some(2);
        song.check_playback_cues(&[route])
    }

    fn compressor(song: &mut Song, track: u32) -> Result<u32> {
        Ok(song.apply(Change::AddEffect { track,
            source: EffectSource::Builtin { effect: BuiltinEffect::Compressor } })?.unwrap())
    }

    #[test]
    fn nested_solo_keeps_only_requested_paths_and_rejects_feedback() -> Result<()> {
        let mut song = Song::empty();
        let input = song.apply(Change::AddTrack)?.unwrap();
        let group = song.apply(Change::AddBus)?.unwrap();
        let fx = song.apply(Change::AddBus)?.unwrap();
        let other = song.apply(Change::AddAudioTrack)?.unwrap();
        let old: TrackSend = serde_json::from_str(r#"{"bus":2,"db":-12}"#)?;
        assert_eq!(old.tap, SendTap::PostFader);
        song.apply(Change::SetTrackOutput { track: input, bus: Some(group) })?;
        song.apply(Change::SetTrackSend { track: group, bus: fx, db: Some(-6), tap: Some(SendTap::PreFader) })?;
        song.apply(Change::SetTrackSend { track: group, bus: fx, db: Some(-3), tap: None })?;
        assert_eq!(song.track_mut(group)?.sends[0].tap, SendTap::PreFader);
        song.track_mut(fx)?.mix.solo = true;
        let graph = song.routing();
        assert_eq!(graph.outputs, HashSet::from([input, fx]));
        assert_eq!(graph.sends, HashSet::from([(group, fx)]));
        assert!(!graph.outputs.contains(&other));
        assert!(song.apply(Change::SetTrackOutput { track: fx, bus: Some(group) }).is_err());
        assert!(song.apply(Change::SetTrackSend { track: fx, bus: fx, db: Some(0), tap: None }).is_err());
        let slot = compressor(&mut song, input)?;
        assert!(song.apply(Change::SetSidechain { track: input, effect_id: slot,
            sidechain: Some(Sidechain { source: fx, port: 1 }) }).is_err());
        song.validate()?;
        song.track_mut(fx)?.output_bus = Some(group);
        assert!(song.validate().is_err());
        Ok(())
    }

    #[test]
    fn sidechain_is_post_fader_but_does_not_leak_into_isolated_stem() -> Result<()> {
        let mut song = Song::empty();
        let trigger = song.apply(Change::AddTrack)?.unwrap();
        let target = song.apply(Change::AddAudioTrack)?.unwrap();
        song.apply(Change::AddTrack)?;
        let slot = compressor(&mut song, target)?;
        let master = compressor(&mut song, 0)?;
        for (track, effect_id) in [(target, slot), (0, master)] {
            assert!(song.apply(Change::SetSidechain { track, effect_id,
                sidechain: Some(Sidechain { source: trigger, port: 2 }) }).is_err());
            song.apply(Change::SetSidechain { track, effect_id,
                sidechain: Some(Sidechain { source: trigger, port: 1 }) })?;
        }
        let copy: Song = serde_json::from_value(serde_json::to_value(&song)?)?;
        copy.validate()?;
        assert_eq!(copy.routing_view(), song.routing_view());
        let mut stem = copy;
        stem.prepare_stem(target);
        assert_eq!(stem.tracks.len(), 2);
        assert_eq!(stem.routing().triggers, HashSet::from([trigger]));
        assert_eq!(stem.routing().outputs, HashSet::from([target]));
        stem.track_mut(trigger)?.mix.muted = true;
        assert!(stem.routing().triggers.is_empty());
        song.apply(Change::DeleteTrack { track: trigger })?;
        song.validate()?;
        assert!(song.trigger_routes().next().is_none());
        Ok(())
    }
}
