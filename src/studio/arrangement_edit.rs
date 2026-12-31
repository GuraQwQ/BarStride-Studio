#[path = "bar_edit.rs"]
mod bar_edit;
pub use bar_edit::{RangeEdit,RangeMode};

use super::{
    analysis::content_id,
    session::TakeSegment,
    song::{
        BuiltinEffect, BuiltinInstrument, BuiltinPreset, Change, EffectSource, InstrumentMacro,
        Mix, Song, TrackKind, TrackRole,
    },
    workbench::{History, Workbench},
};
use crate::project::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Template {
    kind: TrackKind,
    color: u32,
    role: Option<TrackRole>,
    mix: Mix,
    instrument: BuiltinInstrument,
    preset: Option<BuiltinPreset>,
    macros: BTreeMap<InstrumentMacro, u8>,
    channel: Option<u8>,
    articulations: BTreeMap<String, [u8; 3]>,
    effects: Vec<(BuiltinEffect, Vec<(u32, u32)>)>,
}

#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Layout {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    templates: BTreeMap<String, Template>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tags: BTreeMap<String, Vec<String>>,
    pub folders: Vec<Folder>,
    pub markers: Vec<Marker>,
    pub takes: Vec<Layer>,
    pub comps: Vec<Comp>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Folder {
    id: u32,
    name: String,
    tracks: Vec<u32>,
    collapsed: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Marker {
    id: u32,
    name: String,
    start: u32,
    end: Option<u32>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Layer {
    pub batch: String,
    pub source: u32,
    pub pass: u32,
    pub clip: u32,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Comp {
    pub track: u32,
    pub group: u32,
    pub segments: Vec<TakeSegment>,
    pub stamp: String,
}
#[derive(schemars::JsonSchema, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Edit {
    Range { #[serde(flatten)] edit:RangeEdit },
    Bars {
        action: bar_edit::Action,
        first_bar: u32,
        last_bar: u32,
        before_bar: Option<u32>,
    },
    Folder {
        tracks: Vec<u32>,
        name: String,
    },
    Fold {
        id: u32,
        collapsed: bool,
    },
    Reorder {
        tracks: Vec<u32>,
        before: Option<u32>,
    },
    Rename {
        tracks: Vec<u32>,
        prefix: String,
    },
    TagMedia {
        clip: u32,
        tags: Vec<String>,
    },
    PlaceMedia {
        clip: u32,
        track: u32,
        start: u32,
    },
    SaveTemplate {
        track: u32,
        name: String,
    },
    LoadTemplate {
        name: String,
        template: Option<serde_json::Value>,
    },
    ImportArticulations {
        track:u32,
        entries:BTreeMap<String,[u8;3]>,
    },
    DeleteTemplate {
        name: String,
    },
    MidiChannel {
        track: u32,
        channel: Option<u8>,
    },
    Articulation {
        clip: u32,
        tick: u32,
        name: String,
        bank: [u8; 3],
    },
    CrossfadeSelection {clips: Vec<u32>},
    LoopSelection {clips:Vec<u32>,end:u32},
    WarpSelection {clips: Vec<u32>, markers: Vec<(u64,u32)>, #[serde(default)] crossfade_with:Vec<u32>},
    MapArticulation {clips:Vec<u32>, at:u32, name:String},
    FinishExpression { clip: u32, tick: u32 },
    BendRange { clip:u32, tick:u32, semitones:u8, #[serde(default)] cents:u8 },
    MapSamples { track:u32 },
    Remix { plan: super::audio_plan::AudioPlan },
    RegionGain {
        clip: u32,
        #[serde(default)]
        linked_clips: Vec<u32>,
        start: u32,
        end: u32,
        gain_db: f64,
    },
    Shift {
        clips: Vec<u32>,
        ticks: i32,
    },
    Marker {
        name: String,
        start: u32,
        end: Option<u32>,
    },
    RemoveMarker {
        id: u32,
    },
}

fn label(s: &str) -> bool {
    !s.trim().is_empty() && s.chars().count() <= 64
}

impl Layout {
    pub fn is_empty(&self) -> bool {
        self.tags.is_empty()
            && self.templates.is_empty()
            && self.folders.is_empty()
            && self.markers.is_empty()
            && self.takes.is_empty()
            && self.comps.is_empty()
    }
    pub fn remove_clip(&mut self, clip: u32) {
        self.takes.retain(|l| l.clip != clip);
        let affected: HashSet<_> = self
            .comps
            .iter()
            .filter(|c| c.segments.iter().any(|s| s.clip == clip))
            .map(|c| c.group)
            .collect();
        self.comps.retain(|c| !affected.contains(&c.group));
    }
    pub fn remove_track(&mut self, track: u32) {
        for f in &mut self.folders {
            f.tracks.retain(|id| *id != track);
        }
        self.folders.retain(|f| !f.tracks.is_empty());
        if let Some(group) = self
            .comps
            .iter()
            .find(|c| c.track == track)
            .map(|c| c.group)
        {
            self.comps.retain(|c| c.group != group);
        }
    }
    pub fn validate(&self, song: &Song, id: &mut impl FnMut(u32) -> bool) -> Result<()> {
        ensure(
            self.templates.len() <= 128
                && self.templates.keys().all(|name| label(name))
                && self.tags.iter().all(|(file, tags)| {
                    super::project_assets::managed_audio_entry(file)
                        && tags.len() <= 16
                        && tags.iter().all(|s| label(s))
                }),
            "无效的轨道模板或素材标签",
        )?;
        let mut members = HashSet::new();
        for f in &self.folders {
            ensure(
                id(f.id)
                    && label(&f.name)
                    && !f.tracks.is_empty()
                    && f.tracks
                        .iter()
                        .all(|t| members.insert(*t) && song.tracks.iter().any(|x| x.id == *t)),
                "轨道文件夹引用无效",
            )?;
        }
        let end = song.timing().end_tick();
        for m in &self.markers {
            ensure(
                id(m.id)
                    && label(&m.name)
                    && m.start < end
                    && m.end.is_none_or(|t| t > m.start && t <= end),
                "标记超出时间轴",
            )?;
        }
        let mut layers = HashSet::new();
        let mut clips = HashSet::new();
        for l in &self.takes {
            ensure(
                l.batch.len() == 32
                    && l.batch.bytes().all(|b| b.is_ascii_hexdigit())
                    && l.source > 0
                    && l.pass > 0
                    && layers.insert((&l.batch, l.source, l.pass))
                    && clips.insert(l.clip)
                    && song.audio_clip(l.clip).is_some(),
                "录音分层无效",
            )?;
        }
        let mut outputs = HashSet::new();
        for c in &self.comps {
            ensure(
                outputs.insert(c.track)
                    && song
                        .tracks
                        .iter()
                        .any(|t| t.id == c.track && t.kind == super::song::TrackKind::Audio)
                    && self
                        .comps
                        .iter()
                        .any(|g| g.track == c.group && g.group == c.group)
                    && (2..=128).contains(&c.segments.len())
                    && c.segments
                        .iter()
                        .all(|s| s.start < s.end && song.audio_clip(s.clip).is_some()),
                "选段来源或轨道无效",
            )?;
        }
        Ok(())
    }
}

impl Workbench {
    pub(super) fn arrange(&mut self, edit: Edit) -> Result<Option<u32>> {
        use Edit::*;
        let mut draft = self.project.clone();
        let mut created = None;
        if let Folder { tracks, .. } | Reorder { tracks, .. } | Rename { tracks, .. } = &edit {
            let mut unique = HashSet::new();
            ensure(
                !tracks.is_empty()
                    && tracks
                        .iter()
                        .all(|id| unique.insert(*id) && draft.tracks.iter().any(|t| t.id == *id)),
                "请先选择有效且不重复的轨道",
            )?;
        }
        let moving = matches!(edit, Range {..} | Bars {..} | Shift { .. } | WarpSelection { .. } | LoopSelection { .. } | RegionGain { .. } | Remix { .. } | PlaceMedia { .. });
        let action = match edit {
            Range {edit} => {edit.apply(&mut draft)?; "跨轨区间编辑"}
            Bars {action,first_bar,last_bar,before_bar} => {
                let copies = bar_edit::edit(&mut draft, action, first_bar, last_bar, before_bar)?;
                remap_takes(&self.project, &mut draft, &copies)?;
                "全轨小节编辑"
            }
            Folder { tracks, name } => {
                for f in &mut draft.layout.folders {
                    f.tracks.retain(|t| !tracks.contains(t));
                }
                if !name.trim().is_empty() {
                    if let Some(f) = draft
                        .layout
                        .folders
                        .iter_mut()
                        .find(|f| f.name == name.trim())
                    {
                        f.tracks.extend(tracks);
                        created = Some(f.id);
                    } else {
                        let id = draft.allocate()?;
                        draft.layout.folders.push(super::arrangement_edit::Folder {
                            id,
                            name: name.trim().into(),
                            tracks,
                            collapsed: false,
                        });
                        created = Some(id);
                    }
                }
                draft.layout.folders.retain(|f| !f.tracks.is_empty());
                "整理轨道文件夹"
            }
            Fold { id, collapsed } => {
                draft
                    .layout
                    .folders
                    .iter_mut()
                    .find(|f| f.id == id)
                    .ok_or("文件夹已移除")?
                    .collapsed = collapsed;
                "折叠或展开文件夹"
            }
            Reorder { tracks, before } => {
                let (selected, mut rest): (Vec<_>, Vec<_>) = draft
                    .tracks
                    .into_iter()
                    .partition(|t| tracks.contains(&t.id));
                let pos = match before {
                    Some(id) => rest
                        .iter()
                        .position(|t| t.id == id)
                        .ok_or("目标轨不能在选区内")?,
                    None => rest.len(),
                };
                rest.splice(pos..pos, selected);
                draft.tracks = rest;
                "重排轨道"
            }
            Rename { tracks, prefix } => {
                ensure(label(&prefix), "请填写名称前缀")?;
                for (i, t) in draft
                    .tracks
                    .iter_mut()
                    .filter(|t| tracks.contains(&t.id))
                    .enumerate()
                {
                    t.name = format!("{} {}", prefix.trim(), i + 1);
                    ensure(label(&t.name), "轨名过长")?;
                }
                "批量命名"
            }
            TagMedia { clip, tags } => {
                let file = draft
                    .audio_clip(clip)
                    .ok_or("未找到音频片段")?
                    .1
                    .file
                    .clone();
                let mut tags: Vec<_> = tags
                    .into_iter()
                    .map(|x| x.trim().to_owned())
                    .filter(|x| !x.is_empty())
                    .collect();
                tags.sort();
                tags.dedup();
                if tags.is_empty() {
                    draft.layout.tags.remove(&file);
                } else {
                    draft.layout.tags.insert(file, tags);
                }
                "设置素材标签"
            }
            PlaceMedia { clip, track, start } => {
                ensure(draft.track_mut(track)?.frozen.is_none(), "请先解冻目标轨道")?;
                let mut source = draft.audio_clip(clip).ok_or("未找到音频片段")?.1.clone();
                super::audio_plan::hash(&draft, &source.file)?;
                source.start = start;
                source.start_remainder = 0;
                created = draft.apply(Change::AddAudioClip {
                    track,
                    clip: source,
                })?;
                "放置媒体池片段"
            }
            SaveTemplate { track, name } => {
                let t = draft.track_mut(track)?;
                ensure(
                    t.instrument.is_none()
                        && t.user_sfz.is_none()
                        && t.drum_pads.is_empty()
                        && t.builtin_instrument != BuiltinInstrument::CustomDrums,
                    "模板只支持内置音源",
                )?;
                let effects = t
                    .effects
                    .iter()
                    .map(|e| {
                        let EffectSource::Builtin { effect } = e.source else {
                            return Err("模板只支持内置效果器".into());
                        };
                        ensure(
                            e.sidechain.is_none() && e.state.is_none(),
                            "模板不支持侧链或独立插件状态",
                        )?;
                        let params = t
                            .plugin_parameters
                            .iter()
                            .filter(|p| p.effect_id == Some(e.id))
                            .map(|p| (p.parameter, p.value))
                            .collect();
                        Ok((effect, params))
                    })
                    .collect::<Result<_>>()?;
                let template = Template {
                    kind: t.kind,
                    color: t.color,
                    role: t.role,
                    mix: Mix {
                        solo: false,
                        muted: false,
                        ..t.mix
                    },
                    instrument: t.builtin_instrument,
                    preset: t.builtin_preset,
                    macros: t.instrument_macros.clone(),
                    channel: t.midi_channel,
                    articulations: t.articulations.clone(),
                    effects,
                };
                ensure(
                    draft
                        .layout
                        .templates
                        .insert(name.trim().into(), template)
                        .is_none(),
                    "模板同名，请先改名或移除旧模板",
                )?;
                "保存工程轨道模板"
            }
            ImportArticulations {track,entries}=>{
                let t=draft.track_mut(track)?;
                ensure(t.kind==TrackKind::Midi && t.frozen.is_none() && !entries.is_empty(),"请选择可编辑的 MIDI 轨和有效演奏法")?;
                for (name,bank) in entries {
                    ensure(t.articulations.get(&name).is_none_or(|old|*old==bank),"同名演奏法音色不同，请重命名后导入")?;
                    t.articulations.insert(name,bank);
                }
                "合并演奏法表"
            }
            LoadTemplate { name,template } => {
                if let Some(data)=template {
                    let p:Template=serde_json::from_value(data)?;
                    ensure(label(&name) && p.instrument!=BuiltinInstrument::CustomDrums && !p.mix.solo && !p.mix.muted,
                        "模板仅允许内置音源和非独奏、非静音的初始状态")?;
                    ensure(draft.layout.templates.get(&name).is_none_or(|old|old==&p),"同名模板内容不同，请换名")?;
                    draft.layout.templates.insert(name.clone(),p);
                }
                let p = draft
                    .layout
                    .templates
                    .get(&name)
                    .ok_or("模板已移除")?
                    .clone();
                let track = draft.add_track(p.instrument)?;
                let t = draft.track_mut(track)?;
                t.kind = p.kind;
                t.color = p.color;
                t.name = name;
                t.role = p.role;
                t.mix = p.mix;
                t.builtin_preset = p.preset;
                t.instrument_macros = p.macros;
                t.midi_channel = p.channel;
                t.articulations = p.articulations;
                for (effect, params) in p.effects {
                    let effect_id = draft.apply(Change::AddEffect {
                        track,
                        source: EffectSource::Builtin { effect },
                    })?;
                    for (parameter, value) in params {
                        draft.apply(Change::PluginParameter {
                            track,
                            value: super::song::PluginParameterValue {
                                instrument: false,
                                effect_id,
                                parameter,
                                value,
                            },
                        })?;
                    }
                }
                created = Some(track);
                "按模板新建轨道"
            }
            DeleteTemplate { name } => {
                ensure(
                    draft.layout.templates.remove(&name).is_some(),
                    "未找到轨道模板",
                )?;
                "移除轨道模板"
            }
            MidiChannel { track, channel } => {
                let t = draft.track_mut(track)?;
                ensure(
                    t.kind == super::song::TrackKind::Midi && t.frozen.is_none(),
                    "请选择未冻结的 MIDI 轨",
                )?;
                t.midi_channel = channel;
                "设置 MIDI 通道"
            }
            Articulation {clip,tick,name,bank} => {
                insert_articulation(&mut draft,clip,tick,&name,bank)?;
                "插入 MIDI 演奏法"
            }
            MapArticulation {clips,at,name} => {
                ensure(!clips.is_empty() && label(&name),"请选择片段和已保存的演奏法")?;
                let mut tracks=HashSet::new();
                for id in clips {
                    let (track,c)=draft.clip(id).ok_or("请仅选择 MIDI 片段")?;
                    ensure(tracks.insert(track.id),"同一轨道请选择一个目标片段")?;
                    let bank=*track.articulations.get(name.trim()).ok_or_else(||format!("轨道 #{} 未定义该演奏法",track.id))?;
                    let tick=at.checked_sub(c.start).ok_or("播放头位于目标片段之前")?;
                    insert_articulation(&mut draft,id,tick,&name,bank)?;
                }
                "按轨道映射演奏法"
            }
            WarpSelection {clips, markers, crossfade_with} => {
                ensure((2..=128).contains(&clips.len()),"同步对拍请选择 2–128 条录音")?;
                let mut tracks=std::collections::BTreeSet::new();
                let mut anchor=None;
                for &id in &clips {
                    let (track,c)=draft.audio_clip(id).ok_or("请选择音频片段")?;
                    let first=*anchor.get_or_insert(c);
                    ensure(track.frozen.is_none() && tracks.insert(track.id) && c.aligned_with(first) && c.loop_ticks==first.loop_ticks,
                        "同步对拍要求每轨一段，起点、源帧范围、采样率和已有锚点一致")?;
                }
                for &clip in &clips {
                    draft.apply(Change::SetAudioWarp{clip,markers:markers.clone()})?;
                }
                if !crossfade_with.is_empty() {
                    ensure(crossfade_with.len()==clips.len(),"每条对拍录音需要同轨的淡化对象")?;
                    let mut pair=clips;
                    pair.extend(crossfade_with);
                    crossfade_pairs(&mut draft,pair)?;
                }
                if draft==self.project {return Ok(None)}
                "多轨同步对拍"
            }
            LoopSelection {clips,end} => {
                ensure((2..=128).contains(&clips.len()),"请选择 2–128 个同起点录音")?;
                let mut tracks=HashSet::new();
                let mut anchor=None;
                let time=draft.timing();
                for id in &clips{
                    let (t,c)=draft.audio_clip(*id).ok_or("请选择音频片段")?;
                    ensure(t.frozen.is_none() && tracks.insert(t.id) && c.aligned_with(anchor.get_or_insert(c)),
                        "同步循环需要每轨一段、源帧与相位一致且未冻结的录音")?;
                    ensure(u64::from(end)>=u64::from(c.start)+c.length(&time).max(c.cycle_length(&time)),"同步循环不能缩短录音或已有循环")?;
                }
                for clip in clips{draft.apply(Change::SetAudioClipLoop{clip,end})?;}
                if draft==self.project{return Ok(None)}
                "多轨同步循环"
            }
            CrossfadeSelection {clips} => {
                crossfade_pairs(&mut draft,clips)?;
                if draft==self.project{return Ok(None)}
                "多轨交叉淡化"
            }
            BendRange {clip,tick,semitones,cents} => {
                use super::song::{MidiControlEvent,MidiController::Cc};
                let (track,c)=draft.clip(clip).ok_or("请选择 MIDI 片段")?;
                let pattern=draft.pattern(c);
                ensure(track.frozen.is_none() && tick<pattern.length && semitones<=127 && cents<100,
                    "请核对片段位置、弯音半音数和音分")?;
                // RPN 0 需要成组修改，最后取消选择。不能打断用户原有的有序参数序列。
                let at=c.start+tick;
                let channel=super::midi_export::shared_channel(track);
                for lane in draft.tracks.iter().filter(|t|t.id==track.id ||
                    (channel.is_some() && super::midi_export::shared_channel(t)==channel)) {
                    let mut prior:Vec<_>=lane.clips.iter().flat_map(|other|draft.pattern(other).midi_controls.iter()
                        .filter(|e|e.controller.parameter_message()).map(move|e|(other.start+e.tick,other.id,e))).collect();
                    prior.sort_by_key(|(pos,_,_)|*pos);
                    let mut selected=[127,127];
                    for (pos,id,e) in prior {
                        if pos>at { break; }
                        ensure(pos!=at || id==clip,"同一通道同位置已有其他参数消息")?;
                        if pos==at {continue;}
                        match e.controller {
                            Cc(101|99)=>selected[0]=e.value,
                            Cc(100|98)=>selected[1]=e.value,
                            _=>()
                        }
                    }
                    ensure(selected==[127,127],"该通道仍有未结束的 RPN 或 NRPN 参数选择")?;
                }
                let sequence=MidiControlEvent::bend_range(tick,semitones,cents);
                let events=&pattern.midi_controls;
                let mut prior=None;
                let mut i=0;
                while i<events.len(){
                    let e=&events[i];
                    if !e.controller.parameter_message(){i+=1;continue;}
                    let group=events.get(i..i+sequence.len()).filter(|group|group.iter().zip(&sequence).enumerate()
                        .all(|(k,(x,y))|x.tick==e.tick && x.controller==y.controller && (matches!(k,2|3)||x.value==y.value)))
                        .ok_or("片段含有其他 RPN 或 NRPN 参数消息，不能自动插入弯音范围")?;
                    if e.tick==tick {
                        ensure(prior.is_none(),"同位置有多组弯音范围，请先整理")?;
                        prior=Some((i,group==sequence));
                    }
                    i+=sequence.len();
                }
                if prior.is_some_and(|(_,equal)|equal){return Ok(None);}
                let events=&mut draft.editable_pattern(clip)?.midi_controls;
                let (at,n)=prior.map_or_else(||(events.partition_point(|e|e.tick<tick),0),|(i,_)|(i,sequence.len()));
                events.splice(at..at+n,sequence);
                "设置 MIDI 弯音范围"
            }
            FinishExpression {clip,tick} => {
                use super::song::{MidiControlEvent, MidiController::{Cc,PitchBend}};
                let (track,c) = draft.clip(clip).ok_or("未找到 MIDI 片段")?;
                let pattern = draft.pattern(c);
                ensure(track.frozen.is_none() && tick < pattern.length, "请检查冻结状态和片段内位置")?;
                let absolute=c.start+tick;
                let mut resets = Vec::new();
                for (controller,neutral) in [(Cc(64),0),(Cc(66),0),(Cc(67),0),(PitchBend,8192)] {
                    if let Some((when,last)) = track.clips.iter().flat_map(|part| {
                        draft.pattern(part).midi_controls.iter().map(move|e|(part.start+e.tick,e))
                    }).filter(|(when,e)|e.controller==controller && *when<=absolute).max_by_key(|(when,_)|*when)
                        && if controller==PitchBend {last.value!=neutral} else {last.value>=64} {
                        ensure(when<absolute, "收束点上已有控制事件，请移到下一个 tick")?;
                        resets.push(MidiControlEvent{tick,controller,value:neutral});
                    }
                }
                ensure(!resets.is_empty(), "此处无需松开踏板或复位弯音")?;
                let events=&mut draft.editable_pattern(clip)?.midi_controls;
                events.extend(resets);
                events.sort_by_key(|e|e.tick);
                "收束踏板与弯音"
            }
            MapSamples { track } => {
                let target = draft.tracks.iter().find(|t|t.id==track).ok_or("未找到采样轨")?;
                for change in self.map_samples(target)? { draft.apply(change)?; }
                "按根音映射采样"
            }
            Remix { plan } => {
                created = plan.insert_slices(&mut draft,&self.path.with_extension("barstride-audio"))?;
                "切片重排"
            }
            RegionGain { clip, linked_clips, start, end, gain_db } => {
                let mut selected = HashSet::new();
                let mut changed=false;
                for id in std::iter::once(clip).chain(linked_clips) {
                    ensure(selected.insert(id), "请勿重复选择同一音频片段")?;
                    let region = region_gain(&mut draft, id, start, end, gain_db)?;
                    changed |= region.is_some();
                    if id==clip {created=Some(region.unwrap_or(id));}
                }
                if !changed {return Ok(created);}
                "设置选区增益"
            }
            Shift { clips, ticks } => {
                let mut unique = HashSet::new();
                ensure(!clips.is_empty() && ticks != 0, "请选中片段并指定偏移量")?;
                for clip in clips {
                    let (frozen, start) = draft
                        .clip(clip)
                        .map(|(t, c)| (t.frozen.is_some(), c.start))
                        .or_else(|| {
                            draft
                                .audio_clip(clip)
                                .map(|(t, c)| (t.frozen.is_some(), c.start))
                        })
                        .ok_or("片段已不存在")?;
                    ensure(!frozen && unique.insert(clip), "不能移动冻结或重复的片段")?;
                    let start = start.checked_add_signed(ticks).ok_or("移动范围越界")?;
                    draft.apply(Change::MoveClip { clip, start })?;
                }
                remap_takes(&self.project, &mut draft, &BTreeMap::new())?;
                "批量移动片段"
            }
            Marker { name, start, end } => {
                let id = draft.allocate()?;
                draft.layout.markers.push(super::arrangement_edit::Marker {
                    id,
                    name: name.trim().into(),
                    start,
                    end,
                });
                created = Some(id);
                "添加时间标记"
            }
            RemoveMarker { id } => {
                let index = draft
                    .layout
                    .markers
                    .iter()
                    .position(|m| m.id == id)
                    .ok_or("未找到标记")?;
                draft.layout.markers.remove(index);
                "删除时间标记"
            }
        };
        let history = History::New(action.into());
        if moving {
            self.commit_stretch_edit(draft, history)?;
        } else {
            self.commit(draft, history, false)?;
        }
        Ok(created)
    }
}

pub(super) fn switch_take(
    song: &Song, group: u32, output: u32, stamp: &str, index: usize, clip: u32,
    bounds: (Option<u32>, Option<u32>),
) -> Result<(Vec<TakeSegment>, bool)> {
    let layout = &song.layout;
    let row = layout.comps.iter().find(|c| c.group == group && c.track == output && c.stamp == stamp)
        .ok_or("选段计划已更新，请重新选择")?;
    let old = row.segments.get(index).ok_or("未找到目标选段")?;
    let source = layout.takes.iter().find(|l| l.clip == old.clip).ok_or("目标没有录音归属")?;
    ensure(clip != old.clip && layout.takes.iter().any(|l|
        l.clip == clip && l.batch == source.batch && l.source == source.source),
        "请从同批同输入选择另一遍")?;
    let (start, end) = match bounds {
        (None, None) => (old.start, old.end),
        (Some(a), Some(b)) if old.start <= a && a < b && b <= old.end => (a, b),
        _ => return Err("局部换遍请同时指定目标选段内的起点与终点".into()),
    };
    ensure((start == old.start || index == 0 || row.segments[index - 1].end <= start)
        && (end == old.end || row.segments.get(index + 1).is_none_or(|next| next.start >= end)),
        "换遍切点穿过已有淡化，请保留完整接缝")?;
    let mut segments = row.segments[..index].to_vec();
    let map = song.timing();
    // 两侧淡化均落在指定范围内，各至多 5 毫秒，按各自位置的速度反算。
    let seconds = (map.seconds(end) - map.seconds(start)) / 4.0;
    let fade = seconds.min(0.005);
    if start > old.start {
        let last = map.tick_at_seconds(map.seconds(start) + fade).min(end - 1);
        segments.push(TakeSegment { end: last, ..old.clone() });
    }
    segments.push(TakeSegment { clip, start, end });
    if end < old.end {
        let first = map.tick_at_seconds(map.seconds(end) - fade).max(start + 1);
        segments.push(TakeSegment { start: first, ..old.clone() });
    }
    segments.extend_from_slice(&row.segments[index + 1..]);
    Ok((segments, layout.comps.iter().filter(|c| c.group == group).count() > 1))
}

// 切开或复制录音时各区段有独立批次，同步换遍须逐段查找同批、同遍的麦克风。
pub(super) fn linked_rows(song: &Song, segments: &[TakeSegment], track: Option<u32>) -> Result<Vec<Vec<TakeSegment>>> {
    let layout = &song.layout;
    let layer = |id| layout.takes.iter().find(|l| l.clip == id).ok_or("同步选段需要多轨录音来源");
    let base = layer(segments[0].clip)?;
    let inputs = |batch: &str| layout.takes.iter().filter(|l| l.batch == batch).map(|l| l.source).collect::<BTreeSet<_>>();
    let sources = inputs(&base.batch);
    ensure(sources.len() > 1, "此批录音没有其他输入")?;
    let mut order: Vec<_> = sources.iter().copied().collect();
    if let Some(group) = track {
        let mut prior = Vec::new();
        for row in layout.comps.iter().filter(|c| c.group == group) {
            prior.push(layer(row.segments[0].clip)?.source);
            let batches = row.segments.iter().map(|s| layer(s.clip).map(|l| &l.batch)).collect::<std::result::Result<HashSet<_>, _>>()?;
            ensure(segments.iter().all(|s| layer(s.clip).is_ok_and(|l| batches.contains(&l.batch))),
                "联动录音批次已变化，请另建新轨")?;
        }
        ensure(prior.len() == order.len() && prior.iter().copied().collect::<BTreeSet<_>>() == sources,
            "联动来源轨已变化，请另建新轨")?;
        order = prior;
    }
    let mut rows = vec![Vec::with_capacity(segments.len()); order.len()];
    for part in segments {
        let l = layer(part.clip)?;
        ensure(l.source == base.source && inputs(&l.batch) == sources, "各段须选同一输入且对应同一组麦克风")?;
        let reference = song.audio_clip(l.clip).ok_or("录音来源已移除")?.1;
        for (row, source) in rows.iter_mut().zip(&order) {
            let paired = layout.takes.iter().find(|t| t.source == *source && t.batch == l.batch && t.pass == l.pass)
                .and_then(|t| song.audio_clip(t.clip)).ok_or("同步录音缺少对应遍次")?.1;
            ensure(reference.aligned_with(paired) && reference.loop_ticks == paired.loop_ticks,
                "同遍录音已经错位，请先对齐或分开选段")?;
            row.push(TakeSegment { clip: paired.id, ..part.clone() });
        }
    }
    Ok(rows)
}

pub(super) fn same_comp_gaps(before: &[TakeSegment], after: &[TakeSegment]) -> bool {
    fn gaps(segments: &[TakeSegment]) -> impl Iterator<Item=(u32,u32)> + '_ {
        segments.windows(2).filter(|w| w[0].end < w[1].start).map(|w| (w[0].end, w[1].start))
    }
    gaps(before).eq(gaps(after))
}

// 重新按当前时间图裁切并生成交叉淡化，防止只更新签名而认可已过期的帧边界。
fn check_comp(song: &Song, plan: &Comp) -> Result<()> {
    let output = song.tracks.iter().find(|t| t.id == plan.track).ok_or("未找到合成轨")?;
    let mut rebuilt = Song::empty();
    rebuilt.bpm_tenths = song.bpm_tenths;
    rebuilt.micros_per_quarter = song.micros_per_quarter;
    rebuilt.time_sig_num = song.time_sig_num;
    rebuilt.time_sig_den = song.time_sig_den;
    rebuilt.timing_points = song.timing_points.clone();
    let track = rebuilt.apply(Change::AddAudioTrack)?.ok_or("无法核对合成轨")?;
    song.replay_comp(&plan.segments, |change| rebuilt.apply(change).map(Option::unwrap_or_default), track,true)?;
    let expected = &mut rebuilt.track_mut(track)?.audio_clips;
    ensure(expected.len() == output.audio_clips.len(), "原选段数量已变更")?;
    for (clip, placed) in expected.iter_mut().zip(&output.audio_clips) {
        clip.id = placed.id;
        ensure(clip == placed, "选段的来源帧或交叉淡化已变化，请重新选遍")?;
    }
    Ok(())
}

fn remap_takes(before: &Song, draft: &mut Song, copies: &BTreeMap<u32, u32>) -> Result<()> {
    let movement = |id| -> Result<(i64, Option<i64>)> {
        let (owner, old) = before.audio_clip(id).ok_or("未找到联动录音")?;
        let delta = |target| -> Result<i64> {
            let new = draft.audio_clip(target).ok_or("联动录音已移除")?.1;
            Ok(i64::from(new.start) - i64::from(old.start))
        };
        let change = (delta(id)?, copies.get(&id).copied().map(delta).transpose()?);
        ensure(change == (0, None) || owner.frozen.is_none(), "请先解冻联动录音或合成轨")?;
        Ok(change)
    };
    let mut batches = BTreeMap::new();
    for layer in &before.layout.takes {
        let change = movement(layer.clip)?;
        ensure(*batches.entry(&layer.batch).or_insert(change) == change, "请一起移动或复制同批录音的全部输入和遍次")?;
    }
    let mut groups = BTreeMap::new();
    for plan in &before.layout.comps {
        let output = before.tracks.iter().find(|t| t.id == plan.track).ok_or("未找到合成轨")?;
        for id in plan.segments.iter().map(|s| s.clip).chain(output.audio_clips.iter().map(|c| c.id)) {
            let change = movement(id)?;
            ensure(*groups.entry(plan.group).or_insert(change) == change, "请一起移动或复制选遍的全部来源和合成片段")?;
        }
        if groups[&plan.group] != (0, None) {
            ensure(comp_stamp(before, plan.track, &plan.segments)? == plan.stamp, "合成轨或来源已手改，请重新选遍")?;
            check_comp(before, plan)?;
        }
    }

    let mut batch_ids = BTreeMap::new();
    for layer in &before.layout.takes {
        if let Some(&clip) = copies.get(&layer.clip) {
            let batch = batch_ids.entry(&layer.batch).or_insert_with(|| {
                use sha2::{Digest, Sha256};
                let hash = Sha256::digest(format!("take/{}/{clip}", layer.batch));
                super::project_assets::hex(&hash[..16])
            });
            draft.layout.takes.push(Layer { batch: batch.clone(), clip, ..layer.clone() });
        }
    }
    // 每条合成轨只绑定一份连续计划，副本需要独立输出才能单独换遍。
    let mut outputs = BTreeMap::new();
    let copied: HashSet<_> = copies.values().copied().collect();
    for plan in &before.layout.comps {
        if groups[&plan.group].1.is_none() { continue; }
        let mut out = draft.track_mut(plan.track)?.clone();
        ensure(out.effects.is_empty() && out.automation.is_empty() && out.mix_automation.is_empty()
            && out.detached_automation.is_empty() && !draft.tracks.iter().flat_map(|t| &t.effects)
                .chain(&draft.master_effects).any(|fx| fx.sidechain.as_ref().is_some_and(|s| s.source == plan.track)),
            "合成轨含效果、自动化或侧链依赖，无法无损复制选遍")?;
        out.id = draft.allocate()?;
        out.name = format!("{} 副本", out.name.chars().take(60).collect::<String>());
        out.audio_clips.retain(|c| copied.contains(&c.id));
        draft.track_mut(plan.track)?.audio_clips.retain(|c| !copied.contains(&c.id));
        if let Some(folder) = draft.layout.folders.iter_mut().find(|f| f.tracks.contains(&plan.track)) {
            folder.tracks.push(out.id);
        }
        outputs.insert(plan.track, out.id);
        draft.tracks.push(out);
    }
    for (index, old) in before.layout.comps.iter().enumerate() {
        let (delta, copy) = groups[&old.group];
        for (shift, duplicate) in [(Some(delta), false), (copy, true)] {
            let Some(shift) = shift else { continue };
            if !duplicate && shift == 0 { continue; }
            let mut plan = old.clone();
            if duplicate {
                plan.track = outputs[&old.track];
                plan.group = outputs[&old.group];
            }
            for segment in &mut plan.segments {
                if duplicate { segment.clip = copies[&segment.clip]; }
                let moved = |tick| u32::try_from(i64::from(tick) + shift).map_err(|_| "选段移动范围越界");
                segment.start = moved(segment.start)?;
                segment.end = moved(segment.end)?;
            }
            check_comp(draft, &plan)?;
            plan.stamp = comp_stamp(draft, plan.track, &plan.segments)?;
            if duplicate { draft.layout.comps.push(plan); } else { draft.layout.comps[index] = plan; }
        }
    }
    Ok(())
}

fn crossfade_pairs(draft:&mut Song,clips:Vec<u32>)->Result<()>{
    ensure(!clips.is_empty(),"请选择各轨的两个重叠录音")?;
    let mut pairs=BTreeMap::<u32,Vec<(f64,u32)>>::new();
    for id in clips {
        let (t,c)=draft.audio_clip(id).ok_or("请选择音频片段")?;
        ensure(t.frozen.is_none(),"请先解冻音频轨")?;
        pairs.entry(t.id).or_default().push((c.start_tick(),id));
    }
    for (_,mut pair) in pairs {
        ensure(pair.len()==2,"每条轨道需要一对重叠片段")?;
        pair.sort_by(|a,b|a.0.total_cmp(&b.0));
        let (left,right)=(pair[0].1,pair[1].1);
        let a=draft.audio_clip(left).unwrap().1;
        let b=draft.audio_clip(right).unwrap().1;
        let outside=(a.fade_in_ms,b.fade_out_ms);
        draft.apply(Change::CrossfadeAudioClips{left,right})?;
        ensure(draft.audio_clip(left).unwrap().1.fade_in_ms==outside.0 && draft.audio_clip(right).unwrap().1.fade_out_ms==outside.1,
            "交叉淡化会覆盖外侧淡化，请缩短重叠")?;
    }
    Ok(())
}

fn insert_articulation(draft:&mut Song,clip:u32,tick:u32,name:&str,bank:[u8;3])->Result<()> {
    use super::song::{
        MidiControlEvent,
        MidiController::{Cc, Program},
    };
    let (track, c) = draft.clip(clip).ok_or("未找到 MIDI 片段")?;
    ensure(
        track.frozen.is_none()
            && tick < draft.pattern(c).length
            && label(name)
            && bank.iter().all(|v| *v < 128),
        "请检查演奏法名称、音色值与片段内位置",
    )?;
    let id = track.id;
    draft
        .track_mut(id)?
        .articulations
        .insert(name.trim().into(), bank);
    let events = &mut draft.editable_pattern(clip)?.midi_controls;
    events.retain(|e| e.tick != tick || !matches!(e.controller, Cc(0 | 32) | Program));
    events.extend([Cc(0), Cc(32), Program].into_iter().zip(bank).map(
        |(controller, v)| MidiControlEvent {
            tick,
            controller,
            value: v.into(),
        },
    ));
    events.sort_by_key(|e| e.tick);
    Ok(())
}

fn region_gain(draft: &mut Song, clip: u32, start: u32, end: u32, gain_db: f64) -> Result<Option<u32>> {
    let (track, source) = draft.audio_clip(clip).ok_or("未找到音频片段")?;
    let first = source.start;
    let last = first + source.length(&draft.timing()) as u32;
    ensure(
        track.frozen.is_none()
            && first <= start
            && start < end
            && end <= last
            && (-100.0..=24.0).contains(&gain_db),
        "请检查冻结状态、增益和选区",
    )?;
    let gain_centidb = (gain_db * 100.0).round() as i32;
    if source.gain_centidb == gain_centidb {
        return Ok(None);
    }
    let timing = draft.timing();
    for at in [start, end].into_iter().filter(|&t| first < t && t < last) {
        let mut part = source.clone();
        part.fade_out_ms = Default::default();
        part.trim(first, at, &timing)?;
        let mut tail = source.clone();
        tail.fade_in_ms = Default::default();
        tail.trim(at, last, &timing)?;
        ensure(
            part.fade_in_ms == source.fade_in_ms
                && tail.fade_out_ms == source.fade_out_ms,
            "请把增益选区边缘移出淡入或淡出段",
        )?;
    }
    if end < last {
        draft.apply(Change::SplitAudioClip { clip, at: end })?;
    }
    let region = if first < start {
        draft
            .apply(Change::SplitAudioClip { clip, at: start })?
            .ok_or("无法分离选区")?
    } else {
        clip
    };
    draft.apply(Change::SetAudioClipGain {
        clip: region,
        gain_centidb,
    })?;
    Ok(Some(region))
}

pub(super) fn comp_stamp(song: &Song, track: u32, segments: &[TakeSegment]) -> Result<String> {
    let out = song
        .tracks
        .iter()
        .find(|t| t.id == track)
        .ok_or("未找到合成轨")?;
    let sources: Vec<_> = segments
        .iter()
        .map(|s| song.audio_clip(s.clip).map(|(_, c)| c))
        .collect();
    Ok(content_id(
        "comp",
        &serde_json::to_vec(&(&out.audio_clips, sources))?,
    ))
}

#[test]
fn linked_bars_keep_comp_frames() -> Result<()> {
    use super::song::{AudioClip, TimingPoint};
    use bar_edit::Action::*;
    let mut song = Song::empty();
    song.timing_points = vec![TimingPoint {
        tick: 7680, micros_per_quarter: 600_000, time_sig_num: 3, time_sig_den: 4,
    }].into();
    let mut group = None;
    for _ in 0..2 {
        let source = song.apply(Change::AddAudioTrack)?.unwrap();
        let mut segments = Vec::new();
        for (pass, start, end) in [(1, 3860, 7790), (2, 7700, 10240)] {
            let track = if pass == 1 { source } else { song.apply(Change::AddAudioTrack)?.unwrap() };
            let clip = song.apply(Change::AddAudioClip { track, clip: AudioClip {
                file: format!("test-{source}-{pass}.wav"), start: 3840, start_remainder: 1122,
                sample_rate: 48000, offset: 17, frames: 174997, source_frames: 192000, ..Default::default()
            }})?.unwrap();
            song.layout.takes.push(Layer { batch: "a".repeat(32), source, pass, clip });
            segments.push(TakeSegment { clip, start, end });
        }
        let track = song.apply(Change::AddAudioTrack)?.unwrap();
        song.clone().comp_clips(&segments, |c| song.apply(c).map(Option::unwrap_or_default), track)?;
        let stamp = comp_stamp(&song, track, &segments)?;
        song.layout.comps.push(Comp { track, group: *group.get_or_insert(track), segments, stamp });
    }
    song.validate()?;
    let primary = &song.layout.comps[0];
    let replace = |stamp, a, b| switch_take(&song, primary.group, primary.track, stamp, 0,
        primary.segments[1].clip, (a, b));
    assert!(replace("stale", None, None).is_err());
    assert!(replace(&primary.stamp, Some(7600), None).is_err());
    assert!(replace(&primary.stamp, Some(7600), Some(7740)).is_err());
    let (parts, linked) = replace(&primary.stamp, Some(7650), Some(7692))?;
    assert!(linked);
    assert_eq!((parts.len(),parts[1].start,parts[1].end), (4,7650,7692));
    assert!(parts[0].end > parts[1].start && parts[2].start < parts[1].end);
    let rows = linked_rows(&song, &parts, Some(primary.group))?;
    let mut rebuilt = song.clone();
    for (row, plan) in rows.iter().zip(&song.layout.comps) {
        rebuilt.track_mut(plan.track)?.audio_clips.clear();
        song.comp_clips(row, |c| rebuilt.apply(c).map(Option::unwrap_or_default), plan.track)?;
    }
    let clips = |track: u32| &rebuilt.tracks.iter().find(|t|t.id == track).unwrap().audio_clips;
    let first = clips(primary.track);
    let second = clips(song.layout.comps[1].track);
    assert!(first.iter().zip(second).all(|(a,b)| a.aligned_with(b)
        && a.fade_in_ms == b.fade_in_ms && a.fade_out_ms == b.fade_out_ms));
    assert_eq!(first[1].frames, 30 * 25 + 12 * 30);
    let edit = |before: &Song, action, first, last, dest| -> Result<Song> {
        let mut draft = before.clone();
        let copies = bar_edit::edit(&mut draft, action, first, last, dest)?;
        remap_takes(before, &mut draft, &copies)?;
        draft.validate()?;
        Ok(draft)
    };
    for mode in [RangeMode::Split,RangeMode::Erase,RangeMode::Insert,RangeMode::RippleDelete,RangeMode::Duplicate] {
        let mut sliced=song.clone();
        let tracks=sliced.tracks.iter().map(|t|t.id).collect();
        RangeEdit{start:5000,end:5300,mode,tracks}.apply(&mut sliced).map_err(|e|format!("{mode:?} {e}"))?;
        for plan in &sliced.layout.comps {check_comp(&sliced,plan)?;}
        let comp = &sliced.layout.comps[0];
        let rows = linked_rows(&sliced,&comp.segments,Some(comp.group))?;
        assert_eq!(rows[1],sliced.layout.comps[1].segments);
        assert!(same_comp_gaps(&comp.segments,&rows[1]));
    }
    let inserted = edit(&song, Insert, 1, 1, None)?;
    assert_eq!(inserted.layout.comps[0].segments[0].start, 7700);
    assert_eq!(edit(&inserted, Delete, 1, 1, None)?.layout, song.layout);
    let moved = edit(&song, Move, 2, 3, Some(1))?;
    assert_eq!(moved.layout.comps[0].segments[0].start, 20);
    assert_ne!(moved.layout.comps[0].stamp, song.layout.comps[0].stamp);
    let copied = edit(&song, Copy, 2, 3, Some(1))?;
    assert_eq!((copied.layout.comps.len(), copied.layout.takes.len()), (4, 8));
    assert_ne!(copied.layout.takes[0].batch, copied.layout.takes[4].batch);
    assert_ne!(copied.layout.comps[2].group, group.unwrap());
    for plan in &copied.layout.comps {
        assert_eq!(plan.stamp, comp_stamp(&copied, plan.track, &plan.segments)?);
        check_comp(&copied, plan)?;
        let batch = if Some(plan.group) == group { &copied.layout.takes[..4] } else { &copied.layout.takes[4..] };
        assert!(plan.segments.iter().all(|s| batch.iter().any(|l| l.clip == s.clip)));
    }
    assert!(edit(&song, Copy, 2, 2, Some(1)).is_err());
    assert!(edit(&song, Delete, 2, 3, None).is_err());
    let mut partial = song.clone();
    partial.tracks[0].audio_clips[0].start += 1;
    assert!(remap_takes(&song, &mut partial, &BTreeMap::new()).is_err());
    let mut retimed = song.clone();
    retimed.timing_points = Default::default();
    assert!(edit(&retimed, Insert, 1, 1, None).is_err());
    song.tracks[0].audio_clips[0].gain_centidb = -300;
    assert!(edit(&song, Insert, 1, 1, None).is_err());
    Ok(())
}
