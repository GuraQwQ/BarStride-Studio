use std::collections::HashMap;

use serde::Serialize;

use super::{instrument::track_profile, song::{Song, TrackRole}};

const MAX_ITEMS: usize = 16;
const LOW_LIMIT: usize = 48;

#[derive(Clone, Copy, Serialize)]
struct NoteAt {
    track: u32,
    clip: u32,
    note: u32,
    pitch: u32,
    start: u32,
    end: u32,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Issue {
    OutsidePlayableRange { note: NoteAt, range: [u8; 2] },
    OutsideComfortRange { note: NoteAt, range: [u8; 2] },
    LowRegisterOverlap { first: NoteAt, second: NoteAt, overlap_ticks: u32 },
}

#[derive(Default, Serialize)]
pub(super) struct MidiLint {
    issues: Vec<Issue>,
    issue_count: usize,
}

impl MidiLint {
    fn push(&mut self, issue: Issue) {
        self.issue_count += 1;
        if self.issues.len() < MAX_ITEMS {
            self.issues.push(issue);
        }
    }
}

pub(super) fn inspect(base: &Song, song: &Song) -> MidiLint {
    let mut report = MidiLint::default();
    let mut low = Vec::new();
    let old_clips: HashMap<_, _> = base.tracks.iter()
        .flat_map(|track| track.clips.iter().map(move |clip| (clip.id, (track, clip))))
        .collect();
    for track in &song.tracks {
        let profile = track_profile(track);
        let percussion = track.role == Some(TrackRole::Drums)
            || profile.is_some_and(|item| item.drum_map.is_some());
        for clip in &track.clips {
            let previous = old_clips.get(&clip.id).filter(|(before, old)| {
                before.id == track.id && old.start == clip.start
                    && before.instrument == track.instrument && before.instrument_uid == track.instrument_uid && before.user_sfz == track.user_sfz
                    && before.builtin_instrument == track.builtin_instrument
                    && before.builtin_preset == track.builtin_preset
                    && before.mix.muted == track.mix.muted
            });
            let old_notes: HashMap<_, _> = previous.into_iter()
                .flat_map(|(_, clip)| &base.pattern(clip).notes)
                .map(|note| (note.id, (note.pitch, note.start, note.length)))
                .collect();
            for note in &song.pattern(clip).notes {
                let at = NoteAt { track: track.id, clip: clip.id, note: note.id, pitch: note.pitch,
                    start: clip.start + note.start, end: clip.start + note.start + note.length };
                let changed = old_notes.get(&note.id) != Some(&(note.pitch, note.start, note.length));
                if changed && !percussion {
                    if let Some(range) = profile.and_then(|item| item.playable_range).filter(|r| outside(at.pitch, *r)) {
                        report.push(Issue::OutsidePlayableRange { note: at, range });
                    } else if let Some(range) = profile.and_then(|item| item.comfort_range).filter(|r| outside(at.pitch, *r)) {
                        report.push(Issue::OutsideComfortRange { note: at, range });
                    }
                }
                if !percussion && !track.mix.muted && at.pitch < LOW_LIMIT as u32 {
                    low.push((at, changed));
                }
            }
        }
    }
    low.sort_unstable_by_key(|(at, _)| (at.start, at.track, at.clip, at.note));
    let mut active = [[None; 2]; LOW_LIMIT];
    let mut edited = active;
    for (at, changed) in low {
        let pitch = at.pitch as usize;
        let window = pitch.saturating_sub(3)..=(pitch + 3).min(LOW_LIMIT - 1);
        let prior = if changed { &active } else { &edited };
        // 每个音高保留结束最晚的两个不同轨，足以找到最长的异轨重叠。
        if let Some(first) = prior[window].iter().flatten().flatten()
            .filter(|note: &&NoteAt| note.track != at.track)
            .max_by_key(|note| note.end)
            .copied()
        {
            let overlap_ticks = first.end.min(at.end).saturating_sub(at.start);
            if overlap_ticks >= 120 {
                report.push(Issue::LowRegisterOverlap { first, second: at, overlap_ticks });
            }
        }
        remember(&mut active[pitch], at);
        if changed { remember(&mut edited[pitch], at); }
    }
    report
}

// 复核用实际同时发声的交集，不能从同一小节出现过的音级推断冲突。
pub(super) fn review_overlaps(song:&Song, window:std::ops::Range<u32>, clips:&std::collections::HashSet<u32>)->Vec<(u32,serde_json::Value)>{
    let mut notes=Vec::new();
    let solo=song.tracks.iter().any(|t|t.mix.solo);
    for track in &song.tracks {
        if track.mix.muted || solo && !track.mix.solo || track.role==Some(TrackRole::Drums)
            || track_profile(track).is_some_and(|p|p.drum_map.is_some()){continue}
        for c in &track.clips {
            if c.start>=window.end {continue}
            for note in &song.pattern(c).notes {
                let start=c.start+note.start;
                let end=start+note.length;
                if start<window.end && end>window.start{
                    notes.push(NoteAt{track:track.id,clip:c.id,note:note.id,pitch:note.pitch,start,end});
                }
            }
        }
    }
    notes.sort_unstable_by_key(|n|(n.start,n.track,n.note));
    let clock=song.timing();
    let mut active:[[Option<NoteAt>;2];128]=[[None;2];128];
    let mut hits=std::collections::BTreeMap::<u32,(u32,NoteAt,NoteAt)>::new();
    for at in notes {
        let p=at.pitch as usize;
        for first in active[p.saturating_sub(1)..=(p+1).min(127)].iter().flatten().flatten().copied(){
            if first.track==at.track || !clips.contains(&at.clip) && !clips.contains(&first.clip){continue}
            let start=at.start.max(window.start);
            let len=first.end.min(at.end).min(window.end).saturating_sub(start);
            if len<120 {continue}
            let bar=clock.bar_at(start);
            if hits.get(&bar).is_none_or(|h|len>h.0){hits.insert(bar,(len,first,at));}
        }
        remember(&mut active[p],at);
    }
    let mut hits:Vec<_>=hits.into_iter().collect();
    hits.sort_by_key(|(bar,(len,_,_))|(std::cmp::Reverse(*len),*bar));
    hits.into_iter().take(8).map(|(bar,(len,a,b))|(bar,serde_json::json!({"bar":bar,"overlap_ticks":len,"interval":a.pitch.abs_diff(b.pitch),"together":a.start==b.start,"first":a,"second":b}))).collect()
}

fn outside(pitch: u32, [low, high]: [u8; 2]) -> bool {
    !(u32::from(low)..=u32::from(high)).contains(&pitch)
}

fn remember(latest: &mut [Option<NoteAt>; 2], note: NoteAt) {
    if let Some(slot) = latest.iter_mut().find(|slot| slot.is_some_and(|item| item.track == note.track)) {
        if slot.is_some_and(|item| item.end < note.end) { *slot = Some(note); }
    } else if latest[1].is_none_or(|item| item.end < note.end) {
        latest[1] = Some(note);
    }
    if latest[0].map_or(0, |item| item.end) < latest[1].map_or(0, |item| item.end) {
        latest.swap(0, 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::song::{BuiltinInstrument, Change, Note};

    #[test]
    fn reports_changed_ranges_and_cross_track_overlap() {
        let mut base = Song::empty();
        let bass = base.add_track(BuiltinInstrument::ElectricBass).unwrap();
        let chords = base.add_track(BuiltinInstrument::Synth).unwrap();
        let add_clip = |song: &mut Song, track| song.apply(Change::AddClip { track, start: 0, length: 1920 }).unwrap().unwrap();
        let a = add_clip(&mut base, bass);
        let b = add_clip(&mut base, chords);
        let harmonic = |pitch| Note { id: 0, pitch, velocity: 70, start: 0, length: 240 };
        base.apply(Change::InsertNote { clip: b, note: harmonic(44) }).unwrap();
        let mut staged = base.clone();
        staged.apply(Change::InsertNote { clip: a, note: harmonic(46) }).unwrap();
        staged.apply(Change::InsertNote { clip: a, note: harmonic(61) }).unwrap();
        let report = inspect(&base, &staged);
        assert!(report.issues.iter().any(|issue| matches!(issue, Issue::OutsidePlayableRange { .. })));
        assert!(report.issues.iter().any(|issue| matches!(issue, Issue::LowRegisterOverlap { overlap_ticks: 240, .. })));
        assert_eq!(inspect(&staged, &staged).issue_count, 0);
    }
}
