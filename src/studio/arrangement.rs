use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::project::{Result, ensure};

use super::{
    candidate::{Candidate, CandidateEdit, CandidateGroup, ClipContext, TransitionEvidence},
    music::{self, ArrangementStyle, Part},
    song::{BuiltinInstrument, Note, Section, SectionClip, Song, TrackRole},
    workbench::Workbench,
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HarmonyBar {
    bar: u32,
    pitch_classes: Vec<&'static str>,
    matches: Vec<String>,
    suggestion: Option<String>,
}

pub(super) fn analyze_section_harmony(song: &Song, id: u32) -> Result<serde_json::Value> {
    let song = &*super::midi_chain::project(song)?;
    let section = song.section(id)?;
    let timing = song.timing();
    let section_ticks = section.ticks(song);
    let mut pitched = Vec::new();
    let mut chords = Vec::new();
    for track in &song.tracks {
        if matches!(track.role, Some(TrackRole::Drums | TrackRole::Fx))
            || (track.instrument.is_none()
                && track.builtin_instrument.is_drum_kit())
        {
            continue;
        }
        let destination = if track.role == Some(TrackRole::Chords) {
            &mut chords
        } else {
            &mut pitched
        };
        for clip in &track.clips {
            let pattern = song.pattern(clip);
            if clip.start >= section_ticks.end || clip.start + pattern.length <= section_ticks.start
            {
                continue;
            }
            destination.extend(pattern.notes.iter().filter_map(|note| {
                let start = clip.start + note.start;
                (start < section_ticks.end && start + note.length > section_ticks.start)
                    .then_some(Note { start, ..*note })
            }));
        }
    }
    let bars: Vec<_> = (0..section.bars)
        .map(|offset| {
            let bar = section.start_bar + offset;
            let Range { start, end } = timing.bars(bar, bar);
            let within_bar = |note: &Note| note.start < end && note.start + note.length > start;
            let mut notes: Vec<_> = chords.iter().copied().filter(within_bar).collect();
            let from_chord_track = !notes.is_empty();
            if !from_chord_track {
                notes.extend(pitched.iter().copied().filter(within_bar));
            }
            let (pitch_classes, matches) = music::chord_evidence(&notes, start..end);
            // 和弦轨可提供分解和弦。普通声部要求小节内有完整叠音，保留单旋律的多种解释。
            let suggestion = (matches.len() == 1
                && (from_chord_track
                    || music::sounded_together(&notes, start..end, pitch_classes.len())))
            .then(|| matches[0].clone());
            HarmonyBar {
                bar: section.start_bar + offset,
                pitch_classes,
                matches,
                suggestion,
            }
        })
        .collect();
    Ok(
        serde_json::json!({ "section": id, "revision": song.revision, "chords": section.chords, "bars": bars }),
    )
}

#[derive(schemars::JsonSchema, Deserialize)]
pub struct SectionArrangement {
    pub(super) section: u32,
    pub(super) chords: Option<String>,
    pub(super) parts: Option<Vec<Part>>,
}

#[derive(schemars::JsonSchema, Deserialize)]
pub struct SectionsArrangement {
    pub(super) sections: [u32; 2],
    parts: Option<Vec<Part>>,
}

fn adjacent_sections(song: &Song, [a, b]: [u32; 2]) -> Result<(&Section, &Section)> {
    let (mut first, mut second) = (song.section(a)?, song.section(b)?);
    if first.start_bar > second.start_bar {
        std::mem::swap(&mut first, &mut second);
    }
    ensure(
        first.start_bar + first.bars == second.start_bar,
        "请选择两个相邻且不重叠的段落",
    )?;
    Ok((first, second))
}

impl SectionsArrangement {
    pub(super) fn variants(
        &self,
        song: &Song,
        allowed: Option<&Range<u32>>,
    ) -> Result<Vec<(String, Candidate)>> {
        let (first, second) = adjacent_sections(song, self.sections)?;
        let variants = |section: &Section| -> Result<_> {
            SectionArrangement {
                section: section.id,
                chords: None,
                parts: self.parts.clone(),
            }
            .variants(song, allowed)
            .map_err(|error| format!("{} · {error}", section.name).into())
        };
        Ok(variants(first)?
            .into_iter()
            .zip(variants(second)?)
            .map(|((title, mut a), (_, b))| {
                a.groups.extend(b.groups);
                for (index, group) in a.groups.iter_mut().enumerate() {
                    group.id = index as u32 + 1;
                }
                (title, a)
            })
            .collect())
    }
}

impl SectionArrangement {
    pub(super) fn variants(
        &self,
        song: &Song,
        allowed: Option<&Range<u32>>,
    ) -> Result<Vec<(String, Candidate)>> {
        ArrangementStyle::ALL.into_iter().map(|style| {
            self.candidate(song, allowed, style).map(|candidate| (style.label().into(), candidate))
        }).collect()
    }

    pub(super) fn candidate(
        &self,
        song: &Song,
        allowed: Option<&Range<u32>>,
        style: ArrangementStyle,
    ) -> Result<Candidate> {
        let section = song.section(self.section)?;
        let timing = song.timing();
        let range = section.ticks(song);
        ensure((1..=16).contains(&section.bars), "每次可编排 1–16 小节")?;
        ensure(
            allowed.is_none_or(|allowed| allowed.start <= range.start && range.end <= allowed.end),
            "段落超出用户选择的范围",
        )?;
        let chords = self
            .chords
            .as_deref()
            .or(section.chords.as_deref())
            .ok_or("请填写和弦进行，或先保存段落和弦")?;
        let progression = music::parse_progression(chords)?;
        let mut pending = song.clone();
        let mut groups = Vec::new();
        for part in [Part::Chords, Part::Bass, Part::Drums] {
            let role = part.role();
            let label = part.label();
            if self
                .parts
                .as_ref()
                .is_some_and(|parts| !parts.contains(&part))
            {
                continue;
            }
            let target = song
                .section_clip(role, &range)
                .map_err(|error| format!("{label}：{error}"))?;
            let piano = part == Part::Chords && section_uses_piano(song, target);
            let replacement = music::section_notes(
                &progression,
                part,
                style,
                piano,
                (section.start_bar..section.start_bar + section.bars).map(|bar| {
                    let span = timing.bars(bar, bar);
                    (
                        span.start - range.start,
                        span.end - span.start,
                        timing.beat_ticks_at(span.start),
                    )
                }),
            )?;
            let mut dependency = section.clone();
            if self.chords.is_some() || part == Part::Drums {
                dependency.chords = None;
            }
            let mut group = replace_section_notes(
                song,
                &dependency,
                role,
                target,
                range.clone(),
                replacement.notes,
            )?;
            if let Some(points) = replacement.pedal {
                group.set_section_pedal(song, points);
            }
            group.arrangement_progression = self.chords.clone();
            group.title = label.into();
            group.rationale = format!("{} · {}", section.name, style.label());
            Workbench::append_built_group(&mut pending, &mut groups, group)?;
        }
        ensure(!groups.is_empty(), "请至少选择一个伴奏声部")?;
        Ok(Candidate { groups })
    }
}

pub(super) fn section_uses_piano(song: &Song, target: SectionClip) -> bool {
    let track = match target {
        SectionClip::OnNewTrack => return true,
        SectionClip::OnTrack(id) => song.tracks.iter().find(|track| track.id == id),
        SectionClip::Existing(id) => song.clip(id).map(|(track, _)| track),
    };
    track.is_some_and(|track| track.instrument.is_none() && track.builtin_instrument == BuiltinInstrument::Piano)
}

fn replace_section_notes(
    song: &Song,
    section: &Section,
    role: TrackRole,
    target: SectionClip,
    range: Range<u32>,
    replacement: Vec<Note>,
) -> Result<CandidateGroup> {
    let context = match target {
        SectionClip::Existing(clip) => Some(ClipContext::capture(song, clip)?),
        _ => None,
    };
    let clip_start = context.as_ref().map_or(range.start, |clip| clip.start);
    let scope = range.start - clip_start..range.end - clip_start;
    let deletes = context
        .iter()
        .flat_map(|clip| &clip.notes)
        .filter(|note| inside(note, &scope))
        .map(|&note| CandidateEdit {
            before: Some(note),
            after: note,
            deleted: true,
        });
    let edits = deletes
        .chain(replacement.into_iter().map(|note| CandidateEdit {
            before: None,
            after: Note {
                start: note.start + scope.start,
                ..note
            },
            deleted: false,
        }))
        .collect();
    if let Some(context) = context {
        let mut group = context.group(scope, edits);
        group.limit_to_section(section, role, &context);
        Ok(group)
    } else {
        Ok(CandidateGroup::new_section_clip(
            song, section, role, target, range, edits,
        ))
    }
}

fn inside(note: &Note, range: &Range<u32>) -> bool {
    range.contains(&note.start) && note.start + note.length <= range.end
}

#[derive(schemars::JsonSchema, Deserialize)]
pub struct SectionTransition {
    pub(super) sections: [u32; 2],
}

pub(super) enum TransitionKind {
    DrumFill,
    Bass,
    VoiceLeading,
}

impl SectionTransition {
    pub(super) fn variants(
        &self,
        song: &Song,
        allowed: Option<&Range<u32>>,
        kind: TransitionKind,
    ) -> Result<Vec<(String, Candidate)>> {
        let (first, second) = adjacent_sections(song, self.sections)?;
        let end = first.ticks(song).end;
        let beat = song.timing().beat_ticks_at(end - 1);
        let range = end - beat..end;
        let group = match kind {
            TransitionKind::VoiceLeading => voice_leading_group(
                song,
                first,
                second,
                song.timing().beat_ticks_at(end),
                allowed,
            )?,
            TransitionKind::DrumFill => fill_group(song, first, second, range, allowed, None)?,
            TransitionKind::Bass => {
                let basses = music::boundary_basses(first, second)?;
                fill_group(song, first, second, range, allowed, Some(basses))?
            }
        };
        let title = group.title.clone();
        let mut groups = Vec::new();
        Workbench::append_built_group(&mut song.clone(), &mut groups, group)?;
        Ok(vec![(title, Candidate { groups })])
    }
}

fn fill_group(
    song: &Song,
    first: &Section,
    second: &Section,
    range: Range<u32>,
    allowed: Option<&Range<u32>>,
    basses: Option<(u32, u32)>,
) -> Result<CandidateGroup> {
    ensure(
        allowed.is_none_or(|scope| scope.start <= range.start && range.end <= scope.end),
        "段落衔接超出用户选定的范围",
    )?;
    let beat = range.end - range.start;
    let (role, title, mut replacement, target_hint) = match basses {
        None => (TrackRole::Drums, "鼓组填花", music::drum_fill(beat), None),
        Some(basses) => {
            let (notes, pitch) = music::bass_transition(basses, beat);
            (TrackRole::Bass, "贝斯连接音", notes, Some(pitch))
        }
    };
    let target = song.section_clip(role, &range)?;
    if let SectionClip::Existing(id) = target {
        let (_, clip) = song.clip(id).ok_or("未找到伴奏片段")?;
        // 贝斯保持单音，鼓组继续允许不同鼓件同时发声。
        let scope = range.start - clip.start..range.end - clip.start;
        replacement.retain(|hit| {
            let start = scope.start + hit.start;
            !song.pattern(clip).notes.iter().any(|note| {
                (role == TrackRole::Bass || note.pitch == hit.pitch)
                    && !inside(note, &scope)
                    && note.start < start + hit.length
                    && start < note.start + note.length
            })
        });
    }
    ensure(!replacement.is_empty(), "跨边界的长音已占用衔接位置")?;
    let mut section = first.clone();
    section.chords = None;
    let mut group = replace_section_notes(song, &section, role, target, range, replacement)?;
    group.set_transition_target(
        second,
        basses.map_or(TransitionEvidence::Position, TransitionEvidence::Basses),
    );
    group.title = title.into();
    group.rationale = format!("{} → {} · 前一段最后一拍", first.name, second.name);
    if let Some(pitch) = target_hint {
        group.rationale.push_str(&format!(" · 接向低音 {pitch}"));
    }
    Ok(group)
}

pub(super) fn departing_voicing(song: &Song, track_id: u32, boundary: u32) -> Vec<u32> {
    let beat = song.timing().beat_ticks_at(boundary - 1);
    let notes: Vec<_> = song
        .tracks
        .iter()
        .filter(|track| track.id == track_id)
        .flat_map(|track| &track.clips)
        .filter(|clip| {
            clip.start < boundary && clip.start + song.pattern(clip).length > boundary - beat
        })
        .flat_map(|clip| {
            song.pattern(clip).notes.iter().filter_map(|note| {
                let start = clip.start + note.start;
                let end = start + note.length;
                (start < boundary && end > boundary - beat).then_some((start, end, note.pitch))
            })
        })
        .collect();
    let Some(at) = notes.iter().map(|&(start, _, _)| start).max() else {
        return Vec::new();
    };
    let mut pitches: Vec<_> = notes
        .into_iter()
        .filter_map(|(_, end, pitch)| (end > at).then_some(pitch))
        .collect();
    pitches.sort_unstable();
    pitches.dedup();
    pitches
}

fn voice_leading_group(
    song: &Song,
    first: &Section,
    second: &Section,
    beat: u32,
    allowed: Option<&Range<u32>>,
) -> Result<CandidateGroup> {
    let section = second.ticks(song);
    let role = TrackRole::Chords;
    let SectionClip::Existing(id) = song.section_clip(role, &(section.start..section.start + 1))?
    else {
        return Err("请在后段起点放置包含开头和弦的 MIDI 片段，并将轨道用途设为和弦".into());
    };
    let context = ClipContext::capture(song, id)?;
    let boundary = section.start - context.start;
    let first_beat = boundary..boundary + beat;
    let onset = context
        .notes
        .iter()
        .map(|note| note.start)
        .filter(|tick| first_beat.contains(tick))
        .min()
        .ok_or("后段首拍没有和弦音符")?;
    let spread = if section_uses_piano(song, SectionClip::Existing(id)) {
        music::PIANO_ROLL_TICKS
    } else {
        0
    };
    let mut notes: Vec<_> = context
        .notes
        .iter()
        .filter(|note| (onset..=onset + spread).contains(&note.start) && first_beat.contains(&note.start))
        .collect();
    notes.sort_unstable_by_key(|note| note.pitch);
    let mut tones: Vec<_> = notes.iter().map(|note| note.pitch % 12).collect();
    tones.sort_unstable();
    tones.dedup();
    // shortcut: 首组和弦只处理每个音高类一个音，扩展加倍声部时再分配八度。
    let last_onset = notes.iter().map(|note| note.start).max().unwrap_or(onset);
    ensure(
        notes.len() >= 2
            && notes.len() == tones.len()
            && notes.iter().all(|note| last_onset < note.start + note.length),
        "后段首组需要至少两个同时发声、音高类各异的音符",
    )?;
    let end = notes
        .iter()
        .map(|note| note.start + note.length)
        .max()
        .unwrap_or(onset);
    let global = section.start..context.start + end;
    ensure(global.end <= section.end, "开头和弦跨越了后段边界")?;
    ensure(
        allowed.is_none_or(|range| range.start <= global.start && global.end <= range.end),
        "开头和弦超出用户选定的范围",
    )?;
    ensure(
        song.section_clip(role, &global)? == SectionClip::Existing(id)
            && !context.notes.iter().any(|note| {
                !notes.contains(&note) && note.start < end && onset < note.start + note.length
            }),
        "开头和弦与其他音符重叠，请先整理和弦轨",
    )?;
    let source = departing_voicing(song, context.track, section.start);
    ensure(source.len() >= 2, "同一和弦轨在前段末拍需要有和弦音符")?;
    let original: Vec<_> = notes.iter().map(|note| note.pitch).collect();
    let slash_bass = music::opening_slash_bass(second);
    let bass = slash_bass.filter(|bass| tones.contains(bass));
    let (pitches, before, after) = music::closer_voicing(&source, &original, &tones, bass)
        .ok_or("当前开头和弦已是最接近前段的排列")?;
    let edits = notes
        .into_iter()
        .filter_map(|note| {
            let pitch = pitches
                .iter()
                .copied()
                .find(|pitch| pitch % 12 == note.pitch % 12)?;
            (pitch != note.pitch).then_some(CandidateEdit {
                before: Some(*note),
                after: Note { pitch, ..*note },
                deleted: false,
            })
        })
        .collect();
    let mut section = second.clone();
    section.chords = None;
    let mut group = context.group(boundary..end, edits);
    group.limit_to_section(&section, role, &context);
    group.set_transition_target(first, TransitionEvidence::Voices { source, slash_bass });
    group.title = "和弦声部进行".into();
    group.rationale = format!(
        "{} → {} · 声部移动 {before} → {after} 半音",
        first.name, second.name,
    );
    Ok(group)
}
