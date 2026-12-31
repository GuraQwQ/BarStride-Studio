use std::{
    io::{ErrorKind, Write},
    path::Path,
};

use crate::project::{Result, TICKS_PER_BEAT, ensure};
use tempfile::NamedTempFile;

use super::song::{
    BuiltinInstrument, BuiltinPreset, MidiController, Song, Track, TrackKind, TrackRole,
};

pub(super) fn export(song: &Song, path: &Path, overwrite: bool) -> Result<()> {
    let midi = super::midi_chain::project(song)?;
    let song = midi.as_ref();
    ensure(
        path.is_absolute()
            && path.extension().is_some_and(|extension| {
                extension.eq_ignore_ascii_case("mid") || extension.eq_ignore_ascii_case("midi")
            })
            && !path.as_os_str().as_encoded_bytes().contains(&0),
        "请输入有效的 MID 或 MIDI 输出路径",
    )?;
    let tracks: Vec<_> = song
        .tracks
        .iter()
        .filter(|track| track.kind == TrackKind::Midi)
        .collect();
    ensure(!tracks.is_empty(), "工程没有可导出的 MIDI 轨道")?;
    let mut channels = (0u8..16).filter(|&c| c!=9 && !tracks.iter().any(|t| t.midi_channel==Some(c+1))).collect::<Vec<_>>().into_iter();
    let track_count = u16::try_from(tracks.len() + 1)?;
    let end = tracks
        .iter()
        .flat_map(|track| &track.clips)
        .map(|clip| clip.start + song.pattern(clip).length)
        .max()
        .unwrap_or(0);
    let mut output = NamedTempFile::new_in(path.parent().ok_or("缺少 MIDI 输出目录")?)?;
    let file = output.as_file_mut();
    file.write_all(b"MThd\0\0\0\x06\0\x01")?;
    file.write_all(&track_count.to_be_bytes())?;
    file.write_all(&(TICKS_PER_BEAT as u16).to_be_bytes())?;
    write_track(file, &conductor(song, end))?;
    let mut port=0u8;
    for track in tracks {
        if super::mpe::enabled(song,track) {
            port=port.checked_add(1).filter(|v|*v<128).ok_or("MPE MIDI 端口不足")?;
            let mut data=Vec::new();
            meta(&mut data,0,0x21,&[port]);
            meta(&mut data,0,0x03,track.name.as_bytes());
            if !track.clips.iter().any(|c|c.start==0 && song.pattern(c).midi_controls.iter().any(|e|e.tick==0 && e.controller==MidiController::Program)){
                data.extend_from_slice(&[0,0xc0,program(track)]);
            }
            let mut last=0;
            for (tick,msg) in super::mpe::messages(song,track,true)?{
                write_delta(&mut data,tick-last);
                data.extend_from_slice(&msg[..if msg[0]&0xe0==0xc0 {2}else{3}]);
                last=tick;
            }
            let track_end=track.clips.iter().map(|c|c.start+song.pattern(c).length).max().unwrap_or(last);
            meta(&mut data,track_end-last,0x2f,&[]);
            write_track(file,&data)?;
            continue;
        }
        let channel = if let Some(c) = shared_channel(track) { c - 1 }
            else { channels.next().ok_or("可自动分配的 MIDI 通道不足，请明确分配共享通道")? };
        write_track(file, &instrument_track(song, track, channel))?;
    }
    file.sync_all()?;
    if overwrite {
        output.persist(path)?;
    } else if let Err(error) = output.persist_noclobber(path) {
        if error.error.kind() == ErrorKind::AlreadyExists {
            return Err("MIDI 文件已存在，请确认覆盖后重试".into());
        }
        return Err(error.into());
    }
    Ok(())
}

fn write_track(file: &mut impl Write, bytes: &[u8]) -> Result<()> {
    file.write_all(b"MTrk")?;
    file.write_all(&u32::try_from(bytes.len())?.to_be_bytes())?;
    file.write_all(bytes)?;
    Ok(())
}

fn conductor(song: &Song, end: u32) -> Vec<u8> {
    let timing = song.timing();
    let mut data = Vec::new();
    let mut tempo = timing.micros_per_quarter;
    let mut meter = (timing.numerator, timing.denominator);
    meta(&mut data, 0, 0x51, &tempo.to_be_bytes()[1..]);
    write_meter(&mut data, 0, meter);
    let mut last = 0;
    for point in timing.points.iter() {
        if point.micros_per_quarter != tempo {
            tempo = point.micros_per_quarter;
            meta(&mut data, point.tick - last, 0x51, &tempo.to_be_bytes()[1..]);
            last = point.tick;
        }
        let next_meter = (point.time_sig_num, point.time_sig_den);
        if next_meter != meter {
            meter = next_meter;
            write_meter(&mut data, point.tick - last, meter);
            last = point.tick;
        }
    }
    meta(&mut data, end.saturating_sub(last), 0x2f, &[]);
    data
}

fn write_meter(data: &mut Vec<u8>, delta: u32, (numerator, denominator): (u32, u32)) {
    meta(data, delta, 0x58, &[numerator as u8, denominator.trailing_zeros() as u8, 24, 8]);
}

fn instrument_track(song: &Song, track: &Track, channel: u8) -> Vec<u8> {
    let mut data = Vec::new();
    if !track.name.is_empty() {
        meta(&mut data, 0, 0x03, track.name.as_bytes());
    }
    let auto_program = track.midi_channel.is_none() && channel != 9 && !track.clips.iter()
        .any(|c|c.start==0 && song.pattern(c).midi_controls.iter().any(|e|e.tick==0 && e.controller==MidiController::Program));
    let mut events = Vec::new();
    let mut end = 0;
    for clip in &track.clips {
        let pattern = song.pattern(clip);
        end = end.max(clip.start + pattern.length);
        for note in &pattern.notes {
            let start = clip.start + note.start;
            events.push((
                start,
                2,
                [0x90 | channel, note.pitch as u8, note.velocity as u8],
            ));
            events.push((
                start + note.length,
                0,
                [0x80 | channel, note.pitch as u8, 0],
            ));
        }
        for event in &pattern.midi_controls {
            let value = event.value;
            let message = match event.controller {
                MidiController::PitchBend => {
                    [0xe0 | channel, (value & 0x7f) as u8, (value >> 7) as u8]
                }
                MidiController::Program => [0xc0 | channel, value as u8, 0],
                MidiController::Cc(id) => [0xb0 | channel, id, value as u8],
            };
            if auto_program && clip.start == 0 && event.tick == 0 && matches!(event.controller,MidiController::Cc(0 | 32)) {
                data.push(0);
                data.extend_from_slice(&message);
            } else {
                events.push((clip.start + event.tick, 1, message));
            }
        }
    }
    if auto_program {
        data.extend_from_slice(&[0, 0xc0 | channel, program(track)]);
    }
    // 同一位置先释放音符，再设置控制器，最后触发新音符。
    events.sort_by_key(|&(tick, priority, _)| (tick, priority));
    let mut last = 0;
    for (tick, _, message) in events {
        write_delta(&mut data, tick - last);
        let len = if message[0] & 0xf0 == 0xc0 { 2 } else { 3 };
        data.extend_from_slice(&message[..len]);
        last = tick;
    }
    meta(&mut data, end - last, 0x2f, &[]);
    data
}

pub(super) fn shared_channel(track:&Track)->Option<u8>{
    track.midi_channel.or_else(||is_percussion(track).then_some(10))
}

fn is_percussion(track: &Track) -> bool {
    track.role == Some(TrackRole::Drums)
        || track.instrument.is_none() && track.builtin_instrument.is_drum_kit()
}

fn program(track: &Track) -> u8 {
    if track.instrument.is_some() {
        return 0;
    }
    match track.builtin_instrument {
        BuiltinInstrument::Piano
        | BuiltinInstrument::AcousticDrums
        | BuiltinInstrument::DrumKit
        | BuiltinInstrument::CustomDrums => 0,
        BuiltinInstrument::Grand => 0,
        BuiltinInstrument::FmKeys => 5,
        BuiltinInstrument::Ensemble => 48,
        BuiltinInstrument::Spiccato => 48,
        BuiltinInstrument::Celli => 42,
        BuiltinInstrument::Harp => 46,
        BuiltinInstrument::Flute => 73,
        BuiltinInstrument::Horn => 60,
        BuiltinInstrument::Marimba => 12,
        BuiltinInstrument::CircuitKit => 0,
        BuiltinInstrument::DriveKit => 0,
        BuiltinInstrument::PulseKit => 0,
        BuiltinInstrument::CleanGuitar => 27,
        BuiltinInstrument::DriveGuitar => 30,
        BuiltinInstrument::LatelyBass => 39,
        BuiltinInstrument::Wurlitzer => 4,
        BuiltinInstrument::ShakerKit | BuiltinInstrument::FoundKit => 0,
        BuiltinInstrument::ElectricBass => 33,
        BuiltinInstrument::ClassicalGuitar => 24,
        BuiltinInstrument::SoloViolin => 40,
        BuiltinInstrument::Synth => match track.builtin_preset {
            None => 80,
            Some(BuiltinPreset::BrightLead) => 81,
            Some(BuiltinPreset::ElectricKeys) => 4,
            Some(BuiltinPreset::SubBass) => 38,
            Some(BuiltinPreset::WarmPad) => 89,
            Some(BuiltinPreset::SoftPluck) => 45,
            Some(BuiltinPreset::Organ) => 16,
            Some(BuiltinPreset::StackedSaw) => 81,
            Some(BuiltinPreset::PulseArp) => 80,
            Some(BuiltinPreset::ReeseBass) => 39,
            Some(BuiltinPreset::DeepSub) => 38,
            Some(BuiltinPreset::GaragePluck) => 87,
            Some(BuiltinPreset::GlassBell) => 14,
            Some(BuiltinPreset::GrainVeil) => 103,
            Some(BuiltinPreset::AirPad) => 91,
            Some(BuiltinPreset::FilterRise) => 95,
            Some(BuiltinPreset::ChordStab) => 62,
            Some(BuiltinPreset::LiquidKeys) => 5,
            Some(BuiltinPreset::DownSweep) => 95,
        },
    }
}

fn meta(data: &mut Vec<u8>, delta: u32, kind: u8, payload: &[u8]) {
    write_delta(data, delta);
    data.extend_from_slice(&[0xff, kind]);
    variable_length(data, payload.len() as u32);
    data.extend_from_slice(payload);
}

// SMF 的单个事件间隔只有 28 位，以空文本事件跨过更长的静默区。
fn write_delta(data: &mut Vec<u8>, mut ticks: u32) {
    const MAX_DELTA: u32 = 0x0fff_ffff;
    while ticks > MAX_DELTA {
        variable_length(data, MAX_DELTA);
        data.extend_from_slice(&[0xff, 0x01, 0]);
        ticks -= MAX_DELTA;
    }
    variable_length(data, ticks);
}

fn variable_length(data: &mut Vec<u8>, mut value: u32) {
    debug_assert!(value <= 0x0fff_ffff);
    let mut bytes = [0; 4];
    let mut index = 3;
    bytes[index] = (value & 0x7f) as u8;
    while value > 0x7f {
        value >>= 7;
        index -= 1;
        bytes[index] = (value & 0x7f) as u8 | 0x80;
    }
    data.extend_from_slice(&bytes[index..]);
}

#[cfg(test)]
mod tests {
    use super::{variable_length, write_delta};

    #[test]
    fn long_silence_keeps_absolute_tick() {
        let mut bytes = Vec::new();
        write_delta(&mut bytes, 0x1000_0000);
        assert_eq!(bytes, [0xff, 0xff, 0xff, 0x7f, 0xff, 1, 0, 1]);
    }

    #[test]
    fn smf_variable_lengths() {
        for (value, expected) in [
            (0, &[0][..]),
            (127, &[0x7f][..]),
            (128, &[0x81, 0][..]),
            (16_384, &[0x81, 0x80, 0][..]),
            (0x0fff_ffff, &[0xff, 0xff, 0xff, 0x7f][..]),
        ] {
            let mut bytes = Vec::new();
            variable_length(&mut bytes, value);
            assert_eq!(bytes, expected);
        }
    }
}
