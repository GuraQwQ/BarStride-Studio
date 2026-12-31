use std::ops::Range;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::project::Result;

use super::{
    arrangement::analyze_section_harmony,
    song::{Note, Song, TimingPoint},
};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum ReadEvidence {
    Resource(super::resource::EvidenceRef),
    Clip(ClipRead),
    TeamTrack { track:u32, mix:bool },
    VoiceCues { range: Range<u32>, digest:String },
    TrackScore {track:u32,digest:String},
    Performance {track:u32,digest:String},
    MappedCc {clip:u32,cc:u8,digest:String},
    Controller { clip:u32, at:u32, controller:super::song::MidiController, value:Option<u32> },
    Section {
        section: u32,
        range: Range<u32>,
        harmony: Value,
    },
}

impl ReadEvidence {
    pub(super) fn mapped_cc(song:&Song,clip:u32,cc:u8)->Result<Self> {
        let (track,c)=song.clip(clip).ok_or("用于映射的 MIDI 片段已移除")?;
        let pattern=song.pattern(c);
        let events:Vec<_>=pattern.midi_controls.iter().filter(|e|e.controller==super::song::MidiController::Cc(cc)).collect();
        let digest=super::analysis::content_id("mapped-cc",&serde_json::to_vec(&(track.id,c.start,pattern.length,events))?);
        Ok(Self::MappedCc{clip,cc,digest})
    }

    pub(super) fn track_score(song:&Song,track:&super::song::Track)->Result<Self>{
        let contents:Vec<_>=track.clips.iter().map(|clip|(clip,song.pattern(clip),song.clip_agent_locked(clip.id))).collect();
        let digest=super::analysis::content_id("score",&serde_json::to_vec(&(contents,track.builtin_instrument,track.builtin_preset,&track.instrument_macros,&track.mix_automation))?);
        Ok(Self::TrackScore{track:track.id,digest})
    }

    pub(super) fn performance(song:&Song,t:&super::song::Track)->Result<Self>{
        let profile=super::instrument::track_profile(t).ok_or("演奏音源已变化")?;
        crate::project::ensure(t.frozen.is_none(),"演奏轨道已冻结")?;
        let Self::TrackScore{track,digest}=Self::track_score(song,t)? else{unreachable!()};
        Ok(Self::Performance{track,digest:format!("{}-{digest}",profile.id)})
    }

    pub(super) fn harmony(song: &Song, section: u32, report: &Value) -> Result<Self> {
        Ok(Self::Section {
            section,
            range: song.section(section)?.ticks(song),
            harmony: serde_json::json!({"chords": report["chords"], "bars": report["bars"]}),
        })
    }

    pub(super) fn covers(&self, clip: u32, note: Note) -> bool {
        matches!(self, Self::Clip(read) if read.clip == clip && overlaps(note, &read.range))
    }

    pub(super) fn check(&self, song: &Song) -> Result<()> {
        match self {
            Self::Resource(reference) => reference.check(song),
            Self::VoiceCues {range,digest} => crate::project::ensure(
                super::analysis::content_id("voice",super::agent::team::voice_cues(song,range).unwrap_or_default().as_bytes())==*digest,
                "协作参考的人声时间表已变化，请重做受影响声部"),
            Self::Clip(read) => read.check(song),
            Self::Controller{clip,at,controller,value}=>{
                let (track,_)=song.clip(*clip).ok_or("控制器目标已移除")?;
                crate::project::ensure(song.controller_before(track,*controller,*at)==*value,"控制器继承状态变化，请重新复核")
            }
            Self::MappedCc{clip,cc,..}=>crate::project::ensure(*self==Self::mapped_cc(song,*clip,*cc)?,
                "用于映射的 CC 来源或时间位置已变化，请重新映射"),
            Self::Performance{track,..}=>{
                let t=song.tracks.iter().find(|t|t.id==*track).ok_or("演奏轨道已移除")?;
                crate::project::ensure(*self==Self::performance(song,t)?,"演奏音源、乐谱或控制器发生变化，请重新制作")
            }
            Self::TrackScore{track,..}=>{
                let t=song.tracks.iter().find(|t|t.id==*track).ok_or("协作轨道已移除")?;
                crate::project::ensure(*self==Self::track_score(song,t)?,"整轨乐谱、音色或保护状态发生变化，请重新制作")
            }
            Self::TeamTrack{track,mix} => {
                let track=song.tracks.iter().find(|t|t.id==*track).ok_or("协作轨道已移除")?;
                crate::project::ensure(track.frozen.is_none(),"协作轨道已冻结")?;
                if *mix {
                    super::agent_tools::check_static_gain(track)?;
                    crate::project::ensure(!song.creative_rules.iter().any(|r|r.track==track.id && r.hold_mix)
                        && !track.clips.iter().any(|c|song.clip_agent_locked(c.id))
                        && !track.audio_clips.iter().any(|c|song.clip_agent_locked(c.id)),
                        "混音目标轨道受保护")?;
                }
                Ok(())
            }
            Self::Section { section, .. } => {
                let current = analyze_section_harmony(song, *section)
                    .map_err(|_| format!("段落 #{section} 已移除，请重新读取段落和声"))?;
                if self != &Self::harmony(song, *section, &current)? {
                    return Err(format!(
                        "段落 #{section} 的和弦或 MIDI 和声依据已变化，请重新读取段落和声"
                    )
                    .into());
                }
                Ok(())
            }
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ClipRead {
    clip: u32,
    track: u32,
    pattern: u32,
    start: u32,
    length: u32,
    timing: (u32, u32),
    #[serde(default, skip_serializing_if = "<[TimingPoint]>::is_empty")]
    timing_points: std::sync::Arc<[TimingPoint]>,
    locked: bool,
    range: Range<u32>,
    pub(super) notes: Vec<Note>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    midi_chain: Vec<super::midi_chain::Stage>,
    #[serde(default,skip_serializing_if="std::collections::BTreeMap::is_empty")]
    expression: std::collections::BTreeMap<u32,super::mpe::Expression>,
}

impl ClipRead {
    pub(super) fn capture(song: &Song, id: u32, range: Range<u32>) -> Result<Self> {
        let (track, clip) = song.clip(id).ok_or("未找到目标 MIDI 片段")?;
        let pattern = song.pattern(clip);
        Ok(Self {
            clip: id,
            track: track.id,
            pattern: clip.pattern,
            start: clip.start,
            length: pattern.length,
            timing: (song.time_sig_num, song.time_sig_den),
            timing_points: song.timing_points.clone(),
            locked: song.clip_agent_locked(id),
            midi_chain: pattern.midi_chain.clone(),
            expression:overlapping(&pattern.notes,&range).filter_map(|n|Some((n.id,pattern.expression.get(&n.id)?.clone()))).collect(),
            notes: overlapping(&pattern.notes, &range).collect(),
            range,
        })
    }

    fn check(&self, song: &Song) -> Result<()> {
        let id = self.clip;
        let (track, clip) = song
            .clip(id)
            .ok_or_else(|| format!("片段 #{id} 已移除，请重新读取工程编排"))?;
        if self.locked != song.clip_agent_locked(id) {
            return Err(format!("片段 #{id} 的保护状态已变化，请重新读取片段").into());
        }
        let pattern = song.pattern(clip);
        if self.midi_chain != pattern.midi_chain {
            return Err(format!("片段 #{id} 的 MIDI 处理链已变化，请重新读取片段").into());
        }
        if (
            self.track,
            self.pattern,
            self.start,
            self.length,
            self.timing,
            &self.timing_points,
        ) != (
            track.id,
            clip.pattern,
            clip.start,
            pattern.length,
            (song.time_sig_num, song.time_sig_den),
            &song.timing_points,
        ) {
            return Err(
                format!("片段 #{id} 的轨道、乐句实例或时间位置已变化，请重新读取片段").into(),
            );
        }
        if !self
            .notes
            .iter()
            .copied()
            .eq(overlapping(&pattern.notes, &self.range)) || self.notes.iter().any(|n|pattern.expression.get(&n.id)!=self.expression.get(&n.id))
        {
            return Err(format!(
                "片段 #{id} 的 {}–{} tick 内读取过的音符已变化，请重新读取该范围",
                self.range.start, self.range.end
            )
            .into());
        }
        Ok(())
    }
}

fn overlaps(note: Note, range: &Range<u32>) -> bool {
    note.start < range.end && range.start < note.start + note.length
}

fn overlapping<'a>(notes: &'a [Note], range: &'a Range<u32>) -> impl Iterator<Item = Note> + 'a {
    notes.iter().copied().filter(|&note| overlaps(note, range))
}
