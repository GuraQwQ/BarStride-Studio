use std::collections::{BTreeMap, VecDeque};

use crate::project::{Result, TICKS_PER_BEAT, ensure};

use super::{
    engine::{MidiFile, MidiFileEvent},
    song::{BuiltinInstrument, BuiltinPreset, MidiControlEvent, MidiController, Note, Song,
           TIMELINE_END, TimingPoint, TrackRole},
};

#[derive(serde::Serialize)]
pub(super) struct Report {
    pub tracks: Vec<u32>,
    pub first_clip: Option<u32>,
    pub ignored_events: usize,
    pub adopted_timing: bool,
    pub instruments: Vec<(u32, String)>,
}

#[derive(Default)]
struct Part<'a> {
    program: Option<u32>,
    end: u32,
    playing: BTreeMap<u32, VecDeque<(u32, u32)>>,
    notes: Vec<Note>,
    controls: Vec<MidiControlEvent>,
    name: &'a str,
}

impl Part<'_> {
    fn note_event(&mut self, event: &MidiFileEvent, tick: u32, ignored: &mut usize) {
        let pitch = event.value;
        let playing = self.playing.entry(pitch).or_default();
        if event.kind == "note_on" && event.extra > 0 {
            playing.push_back((tick, event.extra));
        } else if let Some((start, velocity)) = playing.pop_front() {
            self.notes.push(Note { id: 0, pitch, start, length: tick.saturating_sub(start).max(1), velocity });
        } else {
            *ignored += 1;
        }
    }
}

pub(super) fn apply(song: &mut Song, file: &MidiFile, start: u32) -> Result<Report> {
    let empty = song.tracks.is_empty();
    let start = if empty { 0 } else { start };
    ensure(start < song.timing().end_tick(), "导入起点超出时间轴")?;
    ensure(file.division > 0, "MIDI 文件的四分音符分辨率无效")?;
    let tick_at = |tick: u32| {
        let result = (u64::from(tick) * u64::from(TICKS_PER_BEAT) + u64::from(file.division / 2)) / u64::from(file.division);
        u32::try_from(result).unwrap_or(u32::MAX)
    };
    let mut report = Report { tracks: Vec::new(), first_clip: None, ignored_events: 0, adopted_timing: empty, instruments: Vec::new() };
    let mut timing = BTreeMap::<u32, (Option<u32>, Option<(u32, u32)>)>::new();
    let mut parts = BTreeMap::<(usize, u32), Part<'_>>::new();
    let mut expressive=Vec::new();
    for (index, track) in file.tracks.iter().enumerate() {
        let mut end = 0;
        let zones=super::mpe::zones(&track.events)?;
        let first=expressive.len();
        if !zones.is_empty(){
            let member=|ch:u32,(master,size):(u32,u32)| ch.abs_diff(master)<=size;
            ensure(track.events.iter().filter_map(|e|e.channel).all(|ch|zones.iter().any(|&z|member(ch,z))),
                "MPE 文件含区域外消息，请将普通 MIDI 分轨")?;
            for &zone in &zones{
                let events=track.events.iter().filter(|e|e.channel.is_some_and(|ch|member(ch,zone)));
                let mut name=track.name.chars().take(64).collect::<String>();
                if zones.len()>1{ name=format!("{} · {}",track.name.chars().take(55).collect::<String>(),if zone.0==1{"低区"}else{"高区"}); }
                expressive.push((name,super::mpe::decode(events,zone,tick_at)?));
            }
        }
        for event in &track.events {
            let tick = tick_at(event.tick);
            ensure(tick <= TIMELINE_END - start, "MIDI 事件超过时间轴可表示的范围")?;
            end = end.max(tick);
            match event.kind.as_str() {
                "end" => (),
                "tempo" | "meter" if empty && tick < TIMELINE_END => {
                    let point = timing.entry(tick).or_default();
                    if event.kind == "tempo" && (200_000..=3_000_000).contains(&event.value) {
                        point.0 = Some(event.value);
                    } else if event.kind == "meter" && (1..=32).contains(&event.value) && [1, 2, 4, 8, 16, 32, 64].contains(&event.extra) {
                        point.1 = Some((event.value, event.extra));
                    } else {
                        report.ignored_events += 1;
                    }
                }
                "tempo" | "meter" => report.ignored_events += 1,
                _ if !zones.is_empty() && event.channel.is_some()=>(),
                _ if event.channel.is_some() => {
                    let channel = event.channel.expect("已确认通道存在");
                    let part = parts.entry((index, channel)).or_insert_with(|| Part { name: &track.name, ..Part::default() });
                    match event.kind.as_str() {
                        "note_on" | "note_off" => part.note_event(event, tick, &mut report.ignored_events),
                        "program" => {
                            part.program.get_or_insert(event.value);
                            part.controls.push(MidiControlEvent {tick,controller:MidiController::Program,value:event.value});
                        }
                        "control" | "pitch_bend" => {
                            if let Some(controller) = controller(event) {
                                let value = if controller == MidiController::PitchBend { event.value } else { event.extra };
                                part.controls.push(MidiControlEvent { tick, controller, value });
                            } else {
                                report.ignored_events += 1;
                            }
                        }
                        _ => report.ignored_events += 1,
                    }
                }
                _ => report.ignored_events += 1,
            }
        }
        for (_,part) in &mut expressive[first..]{
            part.length=part.length.max(end);
        }
        for (_, part) in parts.range_mut((index, 0)..=(index, 16)) {
            part.end = end;
        }
    }
    if empty {
        let mut base = TimingPoint { tick: 0, micros_per_quarter: 500_000, time_sig_num: 4, time_sig_den: 4 };
        let mut points = Vec::new();
        let mut current = base;
        for (tick, (tempo, meter)) in timing {
            let mut next = TimingPoint { tick, micros_per_quarter: tempo.unwrap_or(current.micros_per_quarter), ..current };
            if let Some((num, den)) = meter { (next.time_sig_num, next.time_sig_den) = (num, den); }
            if tick == 0 { base = next; } else if next != (TimingPoint { tick, ..current }) { points.push(next); }
            current = next;
        }
        song.import_timing(base, points)?;
    }
    let limit = song.timing().end_tick() - start;
    for ((_, channel), part) in parts {
        report.ignored_events += part.playing.values().map(VecDeque::len).sum::<usize>();
        if part.notes.is_empty() && part.controls.is_empty() { continue; }
        ensure(part.end <= limit && part.notes.iter().all(|note| note.start + note.length <= limit)
            && part.controls.iter().all(|event| event.tick < limit), "MIDI 轨超出时间轴，请提前导入起点或缩短素材")?;
        let length = part.notes.iter().map(|note| note.start + note.length)
            .chain(part.controls.iter().map(|event| event.tick + 1)).max().expect("已筛出非空片段");
        let (builtin, preset, role) = instrument(channel, part.program);
        let id = song.add_track(builtin)?;
        let track = song.tracks.last_mut().expect("刚创建轨道");
        track.midi_channel = Some(u8::try_from(channel)?);
        track.builtin_preset = preset;
        track.role = Some(role);
        track.name = if part.name.trim().is_empty() { format!("MIDI 通道 {channel}") }
            else { part.name.trim().chars().take(64).collect() };
        let name = super::instrument::name(builtin, preset).to_owned();
        let created = song.add_midi_take(id, start, length.max(part.end), part.notes, part.controls)?;
        report.first_clip.get_or_insert(created);
        report.tracks.push(id);
        report.instruments.push((id, name));
    }
    for (name,part) in expressive{
        ensure(part.length<=limit,"MPE 轨超出时间轴，请提前导入起点或缩短素材")?;
        let (builtin,preset,role)=instrument(1,part.program);
        let id=song.add_track(builtin)?;
        let t=song.track_mut(id)?;
        t.builtin_preset=preset;
        t.role=Some(role);
        t.name=name;
        let clip=song.add_midi_take(id,start,part.length,part.notes,part.controls)?;
        let p=song.editable_pattern(clip)?;
        p.expression=p.notes.iter().map(|n|n.id).zip(part.curves).collect();
        report.first_clip.get_or_insert(clip);
        report.tracks.push(id);
        report.instruments.push((id,super::instrument::name(builtin,preset).to_owned()));
    }
    ensure(!report.tracks.is_empty(), "MIDI 文件没有可导入的音符或控制点")?;
    Ok(report)
}

fn controller(event: &MidiFileEvent) -> Option<MidiController> {
    if event.kind == "pitch_bend" { return Some(MidiController::PitchBend); }
    (event.value < 120).then_some(MidiController::Cc(event.value as u8))
}

fn instrument(channel: u32, program: Option<u32>) -> (BuiltinInstrument, Option<BuiltinPreset>, TrackRole) {
    use BuiltinInstrument::*;
    use BuiltinPreset::*;
    use TrackRole::*;
    if channel == 10 { return (AcousticDrums, None, Drums); }
    match program.unwrap_or(0) {
        0..=3 => (Piano, None, Chords),
        4 => (Wurlitzer, None, Chords),
        27 => (CleanGuitar, None, Chords),
        29..=30 => (DriveGuitar, None, Lead),
        39 => (LatelyBass, None, Bass),
        5 => (FmKeys, None, Chords),
        12 => (Marimba, None, Lead),
        4..=7 => (Synth, Some(ElectricKeys), Chords),
        16..=23 => (Synth, Some(Organ), Chords),
        24..=31 => (ClassicalGuitar, None, Chords),
        32..=37 => (ElectricBass, None, Bass),
        38..=39 => (Synth, Some(SubBass), Bass),
        42 => (Celli, None, Lead),
        46 => (Harp, None, Chords),
        48..=49 => (Ensemble, None, Pad),
        60 => (Horn, None, Lead),
        73 => (Flute, None, Lead),
        40..=44 => (SoloViolin, None, Lead),
        45..=47 => (Synth, Some(SoftPluck), Lead),
        81 => (Synth, Some(BrightLead), Lead),
        88..=95 => (Synth, Some(WarmPad), Pad),
        _ => (Synth, None, Other),
    }
}
