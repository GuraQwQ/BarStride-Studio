//! 编辑授权由用户选区生成。读取参考资料、工具参数或候选开关都不能扩大授权。
use super::{CandidateGroup, Change, GroupDependency, Range, Result, Song};

fn require_scope(allowed: bool, message: &str) -> Result<()> {
    if allowed { Ok(()) } else { Err(crate::studio::tool_contract::fault("OUT_OF_SCOPE","request_scope",message)) }
}
use crate::studio::song::{AutomationPoint, ParamTarget, TrackKind};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct WriteScope {
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub controller:Option<crate::studio::song::MidiController>,
    pub track: Option<u32>,
    pub clip: Option<u32>,
    pub range: Option<Range<u32>>,
    pub notes: Vec<u32>,
}

#[derive(Default)]
struct Impact {
    tracks: BTreeSet<u32>,
    clips: BTreeSet<u32>,
    notes: BTreeSet<u32>,
    note_edit: bool,
    range: Option<Range<u32>>,
    whole: bool,
    project: bool,
    creates: bool,
    automation: bool,
    routes: BTreeSet<u32>,
}

impl Impact {
    fn span(&mut self, start: u32, end: u32) {
        self.range = Some(match self.range.take() {
            Some(old) => old.start.min(start)..old.end.max(end),
            None => start..end,
        });
    }

    fn clip(&mut self, song: &Song, id: u32) -> Option<(u32, u32)> {
        self.clips.insert(id);
        if let Some((track, clip)) = song.clip(id) {
            self.tracks.insert(track.id);
            Some((clip.start, song.pattern(clip).length))
        } else if let Some((track, clip)) = song.audio_clip(id) {
            self.tracks.insert(track.id);
            Some((clip.start, clip.length(&song.timing()) as u32))
        } else {
            self.project = true;
            None
        }
    }

    fn note(&mut self, song: &Song, id: u32, note: &super::Note) {
        if let Some((start, _)) = self.clip(song, id) {
            self.note_edit = true;
            if note.id != 0 {
                self.notes.insert(note.id);
            }
            self.span(start + note.start, start + note.start + note.length);
        }
    }

    fn curve(&mut self, song: &Song, track: u32, target: ParamTarget, points: &[AutomationPoint]) {
        self.tracks.insert(track);
        self.automation = true;
        let (plugins, mix) = if track == 0 {
            (&song.master_automation, &song.master_mix_automation)
        } else if let Some(t) = song.tracks.iter().find(|t| t.id == track) {
            (&t.automation, &t.mix_automation)
        } else {
            self.whole = true;
            return;
        };
        let prior = plugins
            .iter()
            .map(|l| (l.target(), &l.points))
            .chain(mix.iter().map(|l| (l.target, &l.points)))
            .find(|(t, _)| *t == target)
            .map_or(&[][..], |(_, p)| p.as_slice());
        // 插值会改变相邻控制点之间的整段，首末点以外仍保持端点值。
        // 空泳道的首尾若回到静态值，外推区间没有参数变化。
        if prior.is_empty() && let (Some(first),Some(last))=(points.first(),points.last())
            && let Some(t)=song.tracks.iter().find(|t|t.id==track)
            && let Ok(base)=crate::studio::automation_write::mix_base(t,target)
            && first.value==base && last.value==base {
            let left=if first.curve==crate::studio::song::AutomationCurve::Step {points.get(1).unwrap_or(first).tick} else {first.tick};
            self.span(left,last.tick);
            return;
        }
        let left = prior
            .iter()
            .zip(points)
            .take_while(|(a, b)| a == b)
            .last()
            .map_or(0, |(p, _)| p.tick);
        let right = prior
            .iter()
            .rev()
            .zip(points.iter().rev())
            .take_while(|(a, b)| a == b)
            .last()
            .map_or(song.timing().end_tick(), |(p, _)| p.tick);
        if left < right {
            self.span(left, right);
        }
    }

    fn change(&mut self, song: &Song, change: &Change) {
        use Change::*;
        match change {
            EditRange { edit } => {
                self.tracks.extend(&edit.tracks);
                self.span(edit.start, if matches!(edit.mode, crate::studio::arrangement_edit::RangeMode::Split | crate::studio::arrangement_edit::RangeMode::Erase) { edit.end } else { song.timing().end_tick() });
            }
            Batch { changes } => {
                for change in changes {
                    self.change(song, change);
                }
            }
            InsertNote { clip, note } | DeleteNote { clip, note } => self.note(song, *clip, note),
            EditNote(edit) => {
                self.note(song, edit.clip, &edit.before);
                self.note(song, edit.clip, &edit.after);
            }
            ReplaceMidiControlRange {
                clip,
                controller,
                range,
                points,
            } => {
                if let Some((start, _)) = self.clip(song, *clip) {
                    let (track, _) = song.clip(*clip).unwrap();
                    // 控制器一直保持最后的值，直至同类事件重新设值。
                    let prior = |tick| song.controller_before(track,*controller,start+tick);
                    let after = points
                        .iter()
                        .max_by_key(|p| p.tick)
                        .map(|p| p.value)
                        .or_else(|| prior(range.start));
                    let boundary=start+range.end;
                    let end = if after == prior(range.end) {
                        boundary
                    } else {
                        // 同一轨的后续片段也会继承控制器，直至下一次同类事件。
                        track.clips.iter().flat_map(|c|song.pattern(c).midi_controls.iter()
                            .filter(|e|e.controller==*controller).map(move|e|c.start+e.tick))
                            .filter(|tick|*tick>=boundary).min()
                            .unwrap_or_else(||track.clips.iter().map(|c|c.start+song.pattern(c).length).max().unwrap_or(boundary))
                    };
                    self.span(start + range.start, end);
                }
            }
            AddClip {
                track,
                start,
                length,
            } => {
                self.creates = true;
                self.tracks.insert(*track);
                self.span(*start, start + length);
            }
            AddAudioClip { track, clip } => {
                self.creates = true;
                self.tracks.insert(*track);
                self.span(clip.start, clip.start + clip.length(&song.timing()) as u32);
            }
            DuplicateClip {
                clip, track, start, ..
            } => {
                self.creates = true;
                if let Some((at, len)) = self.clip(song, *clip) {
                    let at = start.unwrap_or(at + len);
                    self.span(at, at + len);
                    self.tracks.extend(track);
                }
            }
            MoveClip { clip, .. }
            | MoveClipToTrack { clip, .. }
            | ResizeClip { clip, .. }
            | DeleteClip { clip }
            | SetNoteExpression{clip,..}
            | SetStepGrid { clip, .. }
            | SetMidiControls { clip, .. }
            | SetAudioStretch { clip, .. }
            | SetAudioWarp { clip, .. }
            | SetAudioClipGain { clip, .. }
            | SetAudioClipFades { clip, .. }
            | TrimAudioClip { clip, .. }
            | SplitAudioClip { clip, .. }
            | SetAudioClipLoop { clip, .. } => {
                if let Some((start, len)) = self.clip(song, *clip) {
                    self.span(start, start + len);
                    match change {
                        MoveClip { start, .. } | MoveClipToTrack { start, .. } => {
                            self.span(*start, start + len)
                        }
                        ResizeClip { length, .. } | SetAudioStretch { ticks: Some(length), .. } => {
                            self.span(start, start + length)
                        }
                        SetAudioClipLoop { end, .. } => self.span(start, *end),
                        TrimAudioClip { start: at, end, .. } => self.span(*at, *end),
                        _ => {}
                    }
                    if let MoveClipToTrack { track, .. } = change {
                        self.tracks.insert(*track);
                    }
                }
            }
            CrossfadeAudioClips { left, right } => {
                for id in [*left, *right] {
                    if let Some((start, len)) = self.clip(song, id) {
                        self.span(start, start + len);
                    }
                }
            }
            SetAutomation { track, lane } => self.curve(song, *track, lane.target(), &lane.points),
            SetMixAutomation { track, lane } => self.curve(song, *track, lane.target, &lane.points),
            SetMaster { .. } => {
                self.whole = true;
                self.tracks.insert(0);
            }
            SetTrackOutput { track, .. }
            | SetTrackSend { track, .. }
            | SetSidechain { track, .. }
            | DeleteTrack { track }
            | SetTrack { track, .. }
            | Mix { track, .. }
            | Plugin { track, .. }
            | LoadPads {track,..}
            | ConfigureSample {track,..}
            | SetInstrumentMacro { track, .. }
            | SetTrackInstrument { track, .. }
            | SetBuiltinEffect { track, .. }
            | AddEffect { track, .. }
            | MoveEffect { track, .. }
            | RemoveEffect { track, .. }
            | PluginState { track, .. }
            | PluginParameter { track, .. } => {
                self.whole = true;
                self.tracks.insert(*track);
                match change {
                    DeleteTrack { .. } => {
                        for (source, _, _, lane) in super::bus_inputs(song, *track) {
                            self.tracks.insert(source);
                            self.automation |= lane.is_some();
                        }
                        self.tracks.extend(song.trigger_routes()
                            .filter(|(source, ..)| source == track).map(|(_, target, ..)| target));
                    }
                    SetTrackSend { bus, .. } => {
                        self.routes.insert(*bus);
                    }
                    SetTrackOutput { bus, .. } => self.routes.extend(bus),
                    Mix { mix, .. }
                        if song
                            .tracks
                            .iter()
                            .any(|t| t.id == *track && t.mix.solo != mix.solo) =>
                    {
                        self.project = true
                    }
                    _ => {}
                }
            }
            AddTrack
            | AddAudioTrack
            | AddBus
            | SetTiming { .. }
            | SetTimingChange(_)
            | SetTimingPoints(_)
            | SetMemory { .. }
            | UpsertSection { .. }
            | DeleteSection { .. }
            | SetSectionChords { .. } => self.project = true,
        }
    }
}

impl CandidateGroup {
    fn affected(&self, song: &Song) -> Impact {
        let mut impact = Impact::default();
        if self.changes.is_empty() {
            if self.track != 0 {
                impact.tracks.insert(self.track);
            }
            if self.clip != 0 {
                impact.clips.insert(self.clip);
            } else {
                impact.creates = true;
            }
            for edit in &self.edits {
                impact.note_edit = true;
                if let Some(note) = edit.before {
                    impact.notes.insert(note.id);
                }
                for note in edit.before.iter().chain([&edit.after]) {
                    let start = self.clip_start + note.start;
                    impact.span(start, start + note.length);
                }
            }
            if impact.creates || self.section_pedal.is_some() || impact.range.is_none() {
                let range = self.range();
                impact.span(range.start, range.end);
            }
        } else {
            for change in &self.changes {
                impact.change(song, change);
            }
        }
        impact
    }

    pub(super) fn referenced_objects(&self, song:&Song) -> BTreeSet<u32> {
        let mut ids=self.affected(song);
        ids.tracks.append(&mut ids.clips);
        ids.tracks.append(&mut ids.routes);
        ids.tracks
    }

    pub(super) fn audio_range(&self, song:&Song)->Option<std::ops::Range<u32>> {
        self.affected(song).range
    }

    pub(in crate::studio) fn check_initial_scope(&self, song:&Song)->Result<()> {
        // 后续组可能引用本批新建的片段。实际投影仍按当前工程逐组复查。
        self.check_scope(match &self.dependency {
            Some(GroupDependency::Project(base)) => base,
            _=>song,
        })
    }

    pub(in crate::studio) fn check_scope(&self, song: &Song) -> Result<()> {
        let Some(scope) = &self.write_scope else {
            return Ok(());
        };
        let impact = self.affected(song);
        let outside =
            "OUT_OF_SCOPE：改动超出所选对象或时间，请改为局部编辑，或由用户切换到整个工程后重试";
        require_scope(!impact.project && !self.changes.iter().any(|c|matches!(c,Change::EditRange{..})), outside)?;
        if let Some(allowed)=scope.controller {
            require_scope(self.edits.is_empty() && !self.changes.is_empty() && self.changes.iter().all(|op|matches!(op,
                Change::ReplaceMidiControlRange{controller,..} if *controller==allowed)),outside)?;
        }
        if let Some(track) = scope.track {
            require_scope(
                impact.tracks.len() == 1 && impact.tracks.contains(&track),
                outside,
            )?;
        }
        if let Some(clip) = scope.clip {
            require_scope(
                !impact.creates
                    && !impact.whole
                    && !impact.automation
                    && impact.clips.len() == 1
                    && impact.clips.contains(&clip),
                outside,
            )?;
        }
        if !scope.notes.is_empty() {
            // 仅确定性变换可从授权音派生附加音，投影会从原音重算并逐项核对。
            let derived = self.dependency.is_none() && self.section.is_none() && self.humming.is_none()
                && self.variation.as_ref().is_some_and(|v|v.by_id && matches!(v.evidence,super::VariationEvidence::Transform{..}))
                && !self.before.is_empty() && self.before.iter().all(|n|scope.notes.contains(&n.id));
            require_scope(
                !self.edits.is_empty()
                    && self.changes.is_empty()
                    && self.edits.iter().all(|e| e.before.map_or(derived,|n|scope.notes.contains(&n.id))),
                outside,
            )?;
        }
        if let Some(window) = &scope.range {
            require_scope(
                !impact.whole
                    && !impact.tracks.contains(&0)
                    && impact
                        .range
                        .is_some_and(|r| r.start >= window.start && r.end <= window.end),
                outside,
            )?;
        }
        Ok(())
    }

    pub(in crate::studio) fn impact(&self, song: &Song, created: Option<(u32, u32)>) -> Value {
        let source = match &self.dependency {
            Some(GroupDependency::Project(base)) => base,
            _ => song,
        };
        let mut impact = self.affected(source);
        if let Some((track, clip)) = created {
            impact.tracks.insert(track);
            impact.clips.insert(clip);
        }
        let level = if impact.project {
            "project"
        } else if impact.tracks.contains(&0) {
            "master"
        } else if impact.whole
            && source
                .tracks
                .iter()
                .any(|t| t.kind == TrackKind::Bus && impact.tracks.contains(&t.id))
        {
            "bus"
        } else if impact.whole {
            "track"
        } else if impact.automation {
            "time_range"
        } else if impact.note_edit && !impact.creates && self.section_pedal.is_none() {
            "note"
        } else {
            "clip"
        };
        let mut affected = impact.tracks.clone();
        affected.extend(impact.routes);
        loop {
            let count = affected.len();
            for (from, to) in source
                .audio_routes()
                .chain(source.trigger_routes().map(|(a, b, ..)| (a, b)))
            {
                if affected.contains(&from) {
                    affected.insert(to);
                }
            }
            if count == affected.len() {
                break;
            }
        }
        if !affected.is_empty() {
            affected.insert(0);
        }
        let downstream: Vec<_> = affected.difference(&impact.tracks).copied().collect();
        let range = if impact.project || impact.whole {
            None
        } else {
            impact.range
        };
        json!({"level":level,"tracks":impact.tracks,"clips":impact.clips,"notes":impact.notes,
            "range":range,"downstream":downstream,"write_scope":self.write_scope})
    }
}
