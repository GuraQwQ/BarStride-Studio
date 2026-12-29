use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::project::{Result, TICKS_PER_BEAT, ensure};

use super::song::{Clip, MidiControlPoint, Note, Section, Song, Track, TrackRole};

pub(super) const PITCHES: [&str; 12] = [
    "C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
];
pub(super) const MAJOR: &[u32] = &[0, 2, 4, 5, 7, 9, 11];
pub(super) const MINOR: &[u32] = &[0, 2, 3, 5, 7, 8, 10];
const CHORDS: [(&str, &[u32]); 9] = [
    ("", &[0, 4, 7]),
    ("m", &[0, 3, 7]),
    ("7", &[0, 4, 7, 10]),
    ("maj7", &[0, 4, 7, 11]),
    ("m7", &[0, 3, 7, 10]),
    ("dim", &[0, 3, 6]),
    ("sus2", &[0, 2, 7]),
    ("sus4", &[0, 5, 7]),
    ("aug", &[0, 4, 8]),
];

pub(super) fn pitch_class(mut text: &str) -> Option<(u32, &str)> {
    let root: i32 = match text.chars().next()?.to_ascii_uppercase() {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    text = &text[1..];
    let (root, tail) = if let Some(tail) = text.strip_prefix('#').or_else(|| text.strip_prefix('♯'))
    {
        (root + 1, tail)
    } else if let Some(tail) = text.strip_prefix('b').or_else(|| text.strip_prefix('♭')) {
        (root - 1, tail)
    } else {
        (root, text)
    };
    Some((root.rem_euclid(12) as u32, tail))
}

pub(super) fn chord(text: &str) -> Result<(Vec<u32>, u32)> {
    let (symbol, inversion) = text
        .trim()
        .split_once('/')
        .map_or((text.trim(), None), |(a, b)| (a, Some(b)));
    let (root, quality) = pitch_class(symbol).ok_or("无效的和弦根音")?;
    let quality = match quality {
        "maj" | "M" => "",
        "min" | "-" => "m",
        "M7" => "maj7",
        "min7" => "m7",
        value => value,
    };
    let (_, intervals) = CHORDS
        .iter()
        .find(|entry| entry.0 == quality)
        .ok_or("不支持的和弦类型")?;
    let bass = if let Some(inversion) = inversion {
        let (bass, suffix) = pitch_class(inversion).ok_or("无效的转位低音")?;
        ensure(suffix.is_empty(), "无效的转位低音")?;
        bass
    } else {
        root
    };
    Ok((
        intervals
            .iter()
            .map(|interval| (root + interval) % 12)
            .collect(),
        bass,
    ))
}

pub(super) fn has_melodic_pitch(song: &Song, track: u32) -> bool {
    song.tracks
        .iter()
        .any(|item| item.id == track && melodic(item))
}

fn melodic(track: &Track) -> bool {
    track.role != Some(TrackRole::Drums)
        && (track.instrument.is_some() || !track.builtin_instrument.is_drum_kit())
}

#[derive(Deserialize)]
pub(super) struct MotifQuery {
    pub clip: u32,
    pub start: u32,
    pub end: u32,
    pub section: u32,
}

#[derive(Serialize)]
pub(super) struct MotifReport {
    revision: u32,
    section: u32,
    rhythm_tolerance_ticks: u32,
    source: MotifLocation,
    matches: Vec<MotifMatch>,
    truncated: bool,
}

#[derive(Serialize)]
struct MotifLocation {
    track: u32,
    clip: u32,
    start: u32,
    end: u32,
    note_ids: Vec<u32>,
    agent_locked: bool,
}

#[derive(Serialize)]
struct MotifMatch {
    #[serde(flatten)]
    location: MotifLocation,
    #[serde(flatten)]
    fit: MotifFit,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
enum MotifKind {
    Exact,
    Transposed,
    Variation,
}

#[derive(Serialize)]
struct MotifFit {
    kind: MotifKind,
    transpose: i32,
    interval_edits: usize,
    max_rhythm_error_ticks: u32,
}

impl MotifFit {
    fn rank(&self) -> (MotifKind, usize, u32) {
        (self.kind, self.interval_edits, self.max_rhythm_error_ticks)
    }
}

fn motif_notes(notes: &[Note], range: Range<u32>) -> Vec<&Note> {
    let mut notes: Vec<_> = notes
        .iter()
        .filter(|note| range.contains(&note.start))
        .collect();
    notes.sort_unstable_by_key(|note| (note.start, note.id));
    notes
}

fn motif_end(notes: &[&Note]) -> u32 {
    notes
        .iter()
        .map(|note| note.start + note.length)
        .max()
        .unwrap_or(0)
}

fn motif_location(song: &Song, track: &Track, clip: &Clip, notes: &[&Note]) -> MotifLocation {
    MotifLocation {
        track: track.id,
        clip: clip.id,
        start: clip.start + notes[0].start,
        end: clip.start + motif_end(notes),
        note_ids: notes.iter().map(|note| note.id).collect(),
        agent_locked: song.clip_agent_locked(clip.id),
    }
}

fn motif_fit(source: &[&Note], candidate: &[&Note], tolerance: u32) -> Option<MotifFit> {
    let mut pitches = [0, source.len() / 2, source.len() - 1]
        .map(|i| candidate[i].pitch as i32 - source[i].pitch as i32);
    // 至多一个变化音，三处取中值可找到其余音符的共同移调量。
    pitches.sort_unstable();
    let transpose = pitches[1];
    let mut changed = 0;
    let mut rhythm_error = 0;
    for (original, target) in source.iter().zip(candidate) {
        let pitch_error = (target.pitch as i32 - original.pitch as i32).abs_diff(transpose);
        changed += usize::from(pitch_error != 0);
        let onset = original.start - source[0].start;
        let target_onset = target.start - candidate[0].start;
        rhythm_error = rhythm_error.max(onset.abs_diff(target_onset));
        if changed > 1 || pitch_error > 2 || rhythm_error > tolerance {
            return None;
        }
    }
    let mut interval_edits = 0;
    for (from, to) in source.windows(2).zip(candidate.windows(2)) {
        let original = from[1].pitch as i32 - from[0].pitch as i32;
        let target = to[1].pitch as i32 - to[0].pitch as i32;
        if to[1].start == to[0].start || original.signum() != target.signum() {
            return None;
        }
        interval_edits += usize::from(original != target);
    }
    let kind = match (interval_edits, rhythm_error, transpose) {
        (0, 0, 0) => MotifKind::Exact,
        (0, 0, _) => MotifKind::Transposed,
        _ => MotifKind::Variation,
    };
    Some(MotifFit {
        kind,
        transpose,
        interval_edits,
        max_rhythm_error_ticks: rhythm_error,
    })
}

pub(super) fn find_motif(song: &Song, query: MotifQuery) -> Result<MotifReport> {
    const MAX_MATCHES: usize = 16;
    let section = song.section(query.section)?.ticks(song);
    let (track, clip) = song.clip(query.clip).ok_or("未找到动机的 MIDI 片段")?;
    let pattern = song.pattern(clip);
    ensure(
        query.start < query.end && query.end <= pattern.length && melodic(track),
        "动机范围须位于有旋律音高的 MIDI 片段内",
    )?;
    let selected = motif_notes(&pattern.notes, query.start..query.end);
    let count = selected.len();
    ensure((3..=16).contains(&count), "动机须包含 3–16 个音符")?;
    let gap = selected
        .windows(2)
        .map(|pair| pair[1].start - pair[0].start)
        .min()
        .unwrap();
    ensure(
        gap > 0 && selected.iter().any(|note| note.pitch != selected[0].pitch),
        "动机须具有互异的起音位置和至少两种音高",
    )?;
    let tolerance = (TICKS_PER_BEAT / 16).min(gap / 4);
    let source = motif_location(song, track, clip, &selected);
    let mut matches = Vec::<MotifMatch>::new();
    let mut truncated = false;
    // shortcut: 逐片段找单声部连续起音，制作任务需要时再支持跨片段和复声部匹配。
    for track in song.tracks.iter().filter(|track| melodic(track)) {
        for clip in track.clips.iter().filter(|clip| clip.start < section.end) {
            let range = section.start.saturating_sub(clip.start)..section.end - clip.start;
            let notes = motif_notes(&song.pattern(clip).notes, range.clone());
            let mut hits: Vec<_> = notes
                .windows(count)
                .enumerate()
                .filter_map(|(index, window)| {
                    if motif_end(window) > range.end
                        || (index > 0 && notes[index - 1].start == window[0].start)
                        || notes
                            .get(index + count)
                            .is_some_and(|note| note.start == window[count - 1].start)
                        || (clip.id == query.clip
                            && window
                                .iter()
                                .any(|note| (query.start..query.end).contains(&note.start)))
                    {
                        return None;
                    }
                    motif_fit(&selected, window, tolerance).map(|fit| (index, fit))
                })
                .collect();
            hits.sort_unstable_by_key(|(index, fit)| (fit.rank(), *index));
            let mut reported = Vec::<usize>::new();
            for (index, fit) in hits {
                if reported.iter().any(|&other| other.abs_diff(index) < count) {
                    continue;
                }
                reported.push(index);
                matches.push(MotifMatch {
                    location: motif_location(song, track, clip, &notes[index..index + count]),
                    fit,
                });
                if reported.len() > MAX_MATCHES {
                    break;
                }
            }
            matches.sort_unstable_by_key(|hit| {
                (
                    hit.fit.rank(),
                    hit.location.start,
                    hit.location.track,
                    hit.location.clip,
                )
            });
            truncated |= matches.len() > MAX_MATCHES;
            matches.truncate(MAX_MATCHES);
        }
    }
    Ok(MotifReport {
        revision: song.revision,
        section: query.section,
        rhythm_tolerance_ticks: tolerance,
        source,
        matches,
        truncated,
    })
}

pub(super) fn key_scale(key: &str) -> Option<Vec<i32>> {
    let (root, quality) = pitch_class(key.trim())?;
    let intervals = match quality.trim().to_ascii_lowercase().as_str() {
        "" | "maj" | "major" | "大调" => MAJOR,
        "m" | "min" | "minor" | "小调" | "自然小调" => MINOR,
        _ => return None,
    };
    Some(sorted_scale(
        intervals.iter().map(|interval| (root + interval) % 12),
    ))
}

fn sorted_scale(pitches: impl IntoIterator<Item = u32>) -> Vec<i32> {
    let mut scale: Vec<_> = pitches.into_iter().map(|pitch| pitch as i32).collect();
    scale.sort_unstable();
    scale.dedup();
    scale
}

pub(super) fn variation_scale(song: &Song, start: u32, notes: &[Note]) -> Vec<i32> {
    if let Some(scale) = song.key_signature.as_deref().and_then(key_scale) {
        return scale;
    }
    // 沿用 Muser sequence_scale 的和弦与动机取音规则。只读取起音处的已确认和弦。
    let timing = song.timing();
    let mut root = None;
    let mut pitches: Vec<_> = notes.iter().map(|note| note.pitch % 12).collect();
    for section in &song.sections {
        let ticks = section.ticks(song);
        let local: Vec<_> = notes
            .iter()
            .filter_map(|note| {
                let tick = start + note.start;
                ticks.contains(&tick).then_some(tick)
            })
            .collect();
        if local.is_empty() {
            continue;
        }
        let Some(progression) = section
            .chords
            .as_deref()
            .and_then(|chords| parse_progression(chords).ok())
        else {
            continue;
        };
        for tick in local {
            let bar = timing.bar_at(tick);
            let chords = &progression[(bar - section.start_bar) as usize % progression.len()];
            let span = timing.bars(bar, bar);
            let index =
                ((tick - span.start + 1) * chords.len() as u32 - 1) / (span.end - span.start);
            let (tones, _) = &chords[index as usize];
            root.get_or_insert(tones[0]);
            pitches.extend(tones);
        }
    }
    let scale = sorted_scale(pitches);
    if scale.len() >= 5 {
        scale
    } else {
        sorted_scale(
            MAJOR
                .iter()
                .map(|interval| (root.unwrap_or(0) + interval) % 12),
        )
    }
}

pub(super) fn scale_step(pitch: u32, steps: i32, scale: &[i32]) -> Result<u32> {
    // 沿用 Muser scale_step 的跨八度索引及变化音偏移。
    let pitch = pitch as i32;
    let degrees = scale.len() as i32;
    let at =
        |index: i32| scale[index.rem_euclid(degrees) as usize] + 12 * index.div_euclid(degrees);
    let degree = scale.partition_point(|&tone| tone <= pitch % 12) as i32 - 1;
    let index = pitch / 12 * degrees + degree;
    let shifted = at(index + steps) + pitch - at(index);
    ensure(
        (0..128).contains(&shifted),
        "变奏后有音符超出 MIDI 音高范围",
    )?;
    Ok(shifted as u32)
}

#[derive(Serialize)]
pub(super) struct Harmony {
    pub histogram: [u64; 12],
    pub scale_hints: Vec<String>,
    pub chord_hints: Vec<Option<String>>,
}

fn pitch_weights(notes: &[Note], range: Range<u32>) -> [u64; 12] {
    let mut weights = [0; 12];
    for note in notes {
        let overlap = range
            .end
            .min(note.start + note.length)
            .saturating_sub(range.start.max(note.start));
        weights[note.pitch as usize % 12] += u64::from(overlap) * u64::from(note.velocity);
    }
    weights
}

pub(super) fn analyze(
    notes: &[Note],
    range: Range<u32>,
    bars: impl IntoIterator<Item = Range<u32>>,
) -> Harmony {
    let histogram = pitch_weights(notes, range.clone());
    let mut scales = Vec::new();
    if histogram.iter().any(|&weight| weight > 0) {
        for (root, pitch) in PITCHES.iter().enumerate() {
            for (quality, intervals) in [("大调", MAJOR), ("小调", MINOR)] {
                let score: u64 = intervals
                    .iter()
                    .map(|interval| histogram[(root + *interval as usize) % 12])
                    .sum();
                scales.push((score, histogram[root], format!("{pitch}{quality}")));
            }
        }
        scales.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)));
    }
    let chord_hints = bars
        .into_iter()
        .map(|bar| {
            let weights = pitch_weights(notes, bar.start.max(range.start)..bar.end.min(range.end));
            let total = weights.iter().sum::<u64>();
            if total == 0 {
                return None;
            }
            let mut best = (i64::MIN, String::new());
            for (root, pitch) in PITCHES.iter().enumerate() {
                for (quality, intervals) in CHORDS {
                    let present = intervals
                        .iter()
                        .filter(|interval| weights[(root + **interval as usize) % 12] != 0)
                        .count();
                    if present < 2 {
                        continue;
                    }
                    let matching: u64 = intervals
                        .iter()
                        .map(|interval| weights[(root + *interval as usize) % 12])
                        .sum();
                    let score = (matching as i64 * 8 - total as i64 * 3) / total as i64 * 16
                        + present as i64
                        - intervals.len() as i64;
                    if score > best.0 {
                        best = (score, format!("{pitch}{quality}"));
                    }
                }
            }
            (!best.1.is_empty()).then_some(best.1)
        })
        .collect();
    Harmony {
        histogram,
        scale_hints: scales
            .into_iter()
            .take(3)
            .map(|(_, _, name)| name)
            .collect(),
        chord_hints,
    }
}

pub(super) fn chord_evidence(
    notes: &[Note],
    range: Range<u32>,
) -> (Vec<&'static str>, Vec<String>) {
    let weights = pitch_weights(notes, range);
    let present: Vec<_> = (0..12).filter(|&pitch| weights[pitch] > 0).collect();
    let mut matches = Vec::new();
    for (root, pitch) in PITCHES.iter().enumerate() {
        for (quality, intervals) in CHORDS {
            if intervals.len() == present.len()
                && intervals
                    .iter()
                    .all(|&step| weights[(root + step as usize) % 12] > 0)
            {
                matches.push(format!("{pitch}{quality}"));
            }
        }
    }
    (
        present.into_iter().map(|pitch| PITCHES[pitch]).collect(),
        matches,
    )
}

pub(super) fn sounded_together(notes: &[Note], range: Range<u32>, classes: usize) -> bool {
    let mut events = Vec::with_capacity(2 * notes.len());
    for note in notes {
        let start = range.start.max(note.start);
        let end = range.end.min(note.start + note.length);
        if start < end {
            let class = note.pitch as usize % 12;
            events.push((start, true, class));
            events.push((end, false, class));
        }
    }
    // 同 tick 先处理音尾，区分相邻音符与真正同时发声的音符。
    events.sort_unstable();
    let mut active = [0; 12];
    let mut sounding = 0;
    for (_, on, class) in events {
        if on {
            sounding += usize::from(active[class] == 0);
            active[class] += 1;
            if sounding == classes {
                return true;
            }
        } else {
            active[class] -= 1;
            sounding -= usize::from(active[class] == 0);
        }
    }
    false
}

#[derive(schemars::JsonSchema, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    Chords,
    Bass,
    Drums,
}

impl Part {
    pub(super) fn role(self) -> TrackRole {
        match self {
            Self::Chords => TrackRole::Chords,
            Self::Bass => TrackRole::Bass,
            Self::Drums => TrackRole::Drums,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Chords => "和弦",
            Self::Bass => "贝斯",
            Self::Drums => "鼓组",
        }
    }
}

#[derive(schemars::JsonSchema, Clone, Copy, Default, serde::Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArrangementStyle {
    #[default]
    Sustained,
    Syncopated,
    Arpeggiated,
}

impl ArrangementStyle {
    pub(super) const ALL: [Self; 3] = [Self::Sustained, Self::Syncopated, Self::Arpeggiated];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Sustained => "长音铺底",
            Self::Syncopated => "切分伴奏",
            Self::Arpeggiated => "琶音伴奏",
        }
    }
}

fn compact_voicing(tones: &[u32], bottom: u32) -> Vec<u32> {
    let mut pitches: Vec<_> = tones
        .iter()
        .filter(|&&tone| tone != bottom % 12)
        .map(|tone| bottom + (tone + 12 - bottom % 12) % 12)
        .collect();
    pitches.push(bottom);
    pitches.sort_unstable();
    pitches
}

fn voicing(tones: &[u32], bass: u32, previous: &[u32], piano: bool) -> Result<Vec<u32>> {
    (48..=67)
        .filter(|pitch| pitch % 12 == bass)
        .map(|bottom| {
            let mut pitches = compact_voicing(tones, bottom);
            if piano && bottom < 52 {
                for pitch in &mut pitches[1..] {
                    if *pitch - bottom < 7 {
                        *pitch += 12;
                    }
                }
                pitches.sort_unstable();
            }
            let movement: u32 = pitches
                .iter()
                .zip(previous)
                .map(|(a, b)| a.abs_diff(*b))
                .sum();
            (movement * 4 + bottom.abs_diff(57), pitches)
        })
        .min_by_key(|(cost, _)| *cost)
        .map(|(_, pitches)| pitches)
        .ok_or_else(|| "没有可用的和弦声部".into())
}

pub(super) fn opening_slash_bass(section: &Section) -> Option<u32> {
    let first = section
        .chords
        .as_deref()?
        .split(|c: char| c == '|' || c.is_whitespace())
        .find(|symbol| !symbol.is_empty())?;
    first
        .contains('/')
        .then(|| chord(first).ok())
        .flatten()
        .map(|(_, bass)| bass)
}

fn voice_motion(a: &[u32], b: &[u32]) -> u32 {
    if a.len() == b.len() {
        return a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).sum();
    }
    // 沿用 Muser voice 的双向最近音距离，覆盖三和弦与七和弦间的变化。
    let near = |from: &[u32], to: &[u32]| -> u32 {
        from.iter()
            .map(|x| to.iter().map(|y| x.abs_diff(*y)).min().unwrap_or(0))
            .sum()
    };
    near(a, b) + near(b, a)
}

pub(super) fn closer_voicing(
    source: &[u32],
    original: &[u32],
    tones: &[u32],
    bass: Option<u32>,
) -> Option<(Vec<u32>, u32, u32)> {
    let before = voice_motion(source, original);
    // 沿用 Muser voice 的密集转位搜索，保留原有音高类及和弦轨实际演奏的斜杠低音。
    let (after, _, pitches) = (0..=127)
        .filter(|bottom| {
            let pc = bottom % 12;
            tones.contains(&pc) && bass.is_none_or(|bass| pc == bass)
        })
        .map(|bottom| compact_voicing(tones, bottom))
        .filter(|pitches| pitches.last().is_some_and(|&top| top <= 127))
        .map(|pitches| {
            let movement = voice_motion(source, &pitches);
            let change = voice_motion(original, &pitches);
            (movement, change, pitches)
        })
        .min()?;
    (after < before).then_some((pitches, before, after))
}

pub(super) fn generate(
    symbols: &[String],
    part: Part,
    bars: impl IntoIterator<Item = (u32, u32, u32)>,
) -> Result<Vec<Note>> {
    ensure((1..=16).contains(&symbols.len()), "和弦进行需要 1–16 小节")?;
    let mut notes: Vec<Note> = Vec::new();
    let mut previous: Vec<u32> = Vec::new();
    let note = |start, pitch, length, velocity| Note {
        id: 0,
        start,
        pitch,
        length,
        velocity,
    };
    for (index, (symbol, (start, bar, beat))) in symbols.iter().zip(bars).enumerate() {
        let (tones, bass) = chord(symbol)?;
        match part {
            Part::Chords => {
                let voicing = voicing(&tones, bass, &previous, false)?;
                for &pitch in &voicing {
                    notes.push(note(start, pitch, bar.saturating_sub(24).max(1), 72));
                }
                previous = voicing;
            }
            Part::Bass => {
                for pulse in (0..bar).step_by(beat as usize) {
                    notes.push(note(
                        start + pulse,
                        bass_pitch(bass),
                        (beat * 3 / 4).min(bar - pulse),
                        if pulse == 0 { 90 } else { 72 },
                    ));
                }
            }
            Part::Drums => drum_bar(
                &mut notes,
                (start, bar, beat),
                index == 0,
                ArrangementStyle::Syncopated,
            ),
        }
    }
    Ok(notes)
}

type ChordBar = Vec<(Vec<u32>, u32)>;

pub(super) fn parse_progression(text: &str) -> Result<Vec<ChordBar>> {
    ensure(text.chars().count() <= 512, "和弦进行最多 512 字")?;
    // 移植 Muser chord::progression 的分栏与逐小节循环规则，保留本项目的整数 tick 与和弦解析器。
    let text = text.trim().trim_matches('|').trim();
    let bars: Vec<ChordBar> = if text.contains('|') {
        text.split('|')
            .map(|bar| bar.split_whitespace().map(chord).collect())
            .collect::<Result<_>>()?
    } else {
        text.split_whitespace()
            .map(|symbol| chord(symbol).map(|chord| vec![chord]))
            .collect::<Result<_>>()?
    };
    ensure(
        (1..=16).contains(&bars.len()) && bars.iter().all(|bar| (1..=8).contains(&bar.len())),
        "请输入 1–16 小节和弦，每小节最多 8 个和弦；用 | 分隔小节",
    )?;
    Ok(bars)
}

#[derive(Clone, Copy)]
enum Step {
    Rest,
    Hold,
    Notes(u32),
}

pub(super) const PIANO_ROLL_TICKS: u32 = 15;

pub(super) struct SectionNotes {
    pub(super) notes: Vec<Note>,
    pub(super) pedal: Option<Vec<MidiControlPoint>>,
}

pub(super) fn section_notes(
    progression: &[ChordBar],
    part: Part,
    style: ArrangementStyle,
    piano: bool,
    bars: impl IntoIterator<Item = (u32, u32, u32)>,
) -> Result<SectionNotes> {
    use Step::{Hold, Notes, Rest};
    let mut notes = Vec::new();
    let mut pedal = piano.then(|| vec![MidiControlPoint { tick: 0, value: 0 }]);
    let mut previous = Vec::new();
    let add = |pitch, start, length, velocity| Note {
        id: 0,
        pitch,
        start,
        length,
        velocity,
    };
    for (index, (origin, bar, beat)) in bars.into_iter().enumerate() {
        if matches!(part, Part::Drums) {
            drum_bar(&mut notes, (origin, bar, beat), index == 0, style);
            continue;
        }
        let chords = &progression[index % progression.len()];
        for (index, (tones, bass)) in chords.iter().enumerate() {
            let left = bar * index as u32 / chords.len() as u32;
            let right = bar * (index as u32 + 1) / chords.len() as u32;
            let pitches = if matches!(part, Part::Chords) {
                previous = voicing(tones, *bass, &previous, piano)?;
                previous.clone()
            } else {
                vec![bass_pitch(*bass)]
            };
            let strike = |index: usize, pitch, start, length: u32, velocity: u32| {
                if !piano {
                    return add(pitch, start, length, velocity);
                }
                let spread = (index as u32 * 5).min(PIANO_ROLL_TICKS).min(length - 1);
                let velocity = if index + 1 == pitches.len() {
                    velocity + 7
                } else if index == 0 {
                    velocity
                } else {
                    velocity - 5
                };
                add(pitch, start + spread, length - spread, velocity)
            };
            if let Some(points) = &mut pedal {
                // 切分伴奏只保留较短踏板，给后续休止留出空间。
                let held = if matches!(style, ArrangementStyle::Syncopated) {
                    (right - left).min(beat / 2)
                } else {
                    right - left
                };
                if held > 48 {
                    points.extend([
                        MidiControlPoint { tick: origin + left + 16, value: 127 },
                        MidiControlPoint { tick: origin + left + held - 30, value: 0 },
                    ]);
                }
            }
            if matches!((part, style), (Part::Chords, ArrangementStyle::Arpeggiated)) {
                // 和声变化密集时加快分解，短和弦也能奏全其音高类。
                let step = (beat / 2).min((right - left) / pitches.len() as u32).max(1);
                let cycle = 2 * (pitches.len() - 1);
                for (index, offset) in (left..right).step_by(step as usize).enumerate() {
                    let phase = index % cycle;
                    let pitch = pitches[phase.min(cycle - phase)];
                    let length = (step * 3 / 4).max(1).min(right - offset);
                    let velocity = if index == 0 { 82 } else if index % 2 == 0 { 74 } else { 66 };
                    notes.push(add(pitch, origin + offset, length, velocity));
                }
                continue;
            }
            if matches!((part, style), (Part::Chords, ArrangementStyle::Sustained)) {
                let length = right - left;
                let length = if piano && length > 180 { length - 90 } else { length };
                notes.extend(pitches.iter().enumerate()
                    .map(|(index, &pitch)| strike(index, pitch, origin + left, length, 72)));
                continue;
            }
            let grid: &[Step] = match (part, style) {
                (Part::Chords, ArrangementStyle::Syncopated) => &[
                    Notes(83),
                    Rest,
                    Rest,
                    Notes(68),
                    Rest,
                    Notes(76),
                    Hold,
                    Rest,
                ],
                (Part::Bass, ArrangementStyle::Sustained) => &[Notes(86), Hold, Notes(70), Hold],
                (Part::Bass, ArrangementStyle::Arpeggiated) => &[Notes(85), Hold, Rest, Notes(64)],
                _ => &[
                    Notes(90),
                    Rest,
                    Rest,
                    Notes(74),
                    Rest,
                    Notes(80),
                    Hold,
                    Rest,
                ],
            };
            // 沿用 Muser chordal_notes 的发音、休止、延音槽；在和弦边界切断，尾端不会超出段落。
            let mut sounding = notes.len()..notes.len();
            for (index, offset) in (left..right).step_by((beat / 2) as usize).enumerate() {
                let length = (right - offset).min(beat / 2);
                match grid[index % grid.len()] {
                    Rest => sounding = notes.len()..notes.len(),
                    Hold => {
                        for note in &mut notes[sounding.clone()] {
                            note.length += length;
                        }
                    }
                    Notes(velocity) => {
                        let first = notes.len();
                        notes.extend(
                            pitches
                                .iter()
                                .enumerate()
                                .map(|(index, &pitch)| strike(index, pitch, origin + offset, length, velocity)),
                        );
                        sounding = first..notes.len();
                    }
                }
            }
        }
    }
    Ok(SectionNotes { notes, pedal })
}

fn drum_bar(
    notes: &mut Vec<Note>,
    (origin, bar, beat): (u32, u32, u32),
    opening: bool,
    style: ArrangementStyle,
) {
    let mut hit = |pitch, offset, length: u32, velocity| {
        notes.push(Note {
            id: 0,
            pitch,
            start: origin + offset,
            length: length.min(bar - offset),
            velocity,
        });
    };
    for (pulse, offset) in (0..bar).step_by(beat as usize).enumerate() {
        let downbeat = pulse % 2 == 0;
        hit(if downbeat { 36 } else { 38 }, offset, 100, 98);
        if opening && offset == 0 {
            hit(49, offset, 100, 90);
        } else {
            hit(42, offset, 70, 64);
        }
        let offbeat = offset + beat / 2;
        if offbeat >= bar {
            continue;
        }
        if offset + beat >= bar {
            hit(46, offbeat, 100, 68);
        } else if matches!(style, ArrangementStyle::Syncopated | ArrangementStyle::Arpeggiated) {
            hit(if downbeat { 36 } else { 42 }, offbeat, 70, 55);
        }
        let ghost = offset + 3 * beat / 4;
        if matches!(style, ArrangementStyle::Arpeggiated) && downbeat && ghost < bar {
            hit(38, ghost, (beat / 8).min(60), 42);
        }
    }
}

pub(super) fn drum_fill(beat: u32) -> Vec<Note> {
    let step = beat / 4;
    [
        (0, 36, 96),
        (0, 38, 74),
        (0, 46, 72),
        (1, 45, 84),
        (2, 50, 95),
        (3, 49, 94),
    ]
    .into_iter()
    .map(|(index, pitch, velocity)| Note {
        id: 0,
        pitch,
        start: index * step,
        length: step.min(100),
        velocity,
    })
    .collect()
}

const BASS_RANGE: std::ops::RangeInclusive<u32> = 28..=45;

fn bass_pitch(pitch_class: u32) -> u32 {
    let pitch = 36 + pitch_class;
    if pitch > *BASS_RANGE.end() {
        pitch - 12
    } else {
        pitch
    }
}

pub(super) fn boundary_basses(first: &Section, second: &Section) -> Result<(u32, u32)> {
    let progression = |section: &Section| {
        let chords = section
            .chords
            .as_deref()
            .ok_or_else(|| format!("请先保存「{}」的和弦进行", section.name))?;
        parse_progression(chords)
    };
    let outgoing = progression(first)?;
    let last_bar = (first.bars as usize - 1) % outgoing.len();
    let outgoing_bass = outgoing[last_bar].last().expect("每栏至少一个和弦").1;
    let incoming = progression(second)?;
    Ok((outgoing_bass, incoming[0][0].1))
}

pub(super) fn bass_transition((from, to): (u32, u32), beat: u32) -> (Vec<Note>, &'static str) {
    let source = bass_pitch(from);
    let target = bass_pitch(to);
    let approach = [target - 1, target + 1]
        .into_iter()
        .filter(|pitch| BASS_RANGE.contains(pitch))
        .min_by_key(|pitch| pitch.abs_diff(source))
        .expect("目标低音至少有一个相邻半音可奏");
    let half = beat / 2;
    let note = |pitch, start, length| Note {
        id: 0,
        pitch,
        start,
        length,
        velocity: 82,
    };
    let notes = if source == approach {
        vec![note(source, 0, beat)]
    } else {
        vec![note(source, 0, half), note(approach, half, half)]
    };
    (notes, PITCHES[to as usize])
}

#[cfg(all(test, barstride_local_verify))]
mod tests {
    include!("../../fixtures/music_tests.rs");
}
