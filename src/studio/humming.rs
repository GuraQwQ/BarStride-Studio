use std::{collections::VecDeque, path::Path};

use pitch_estimate::{PitchDetector, YinDetector};

use crate::project::{Result, ensure};
use super::song::{AudioClip, Note, TimeMap};

pub(super) fn midi_notes(found: Vec<HummedNote>, audio: &AudioClip, timing: &TimeMap) -> Vec<Note> {
    let length = audio.length(timing) as u32;
    let start = timing.seconds(audio.start);
    found.into_iter().filter_map(|note| {
        let onset = timing.tick_at_seconds(start + note.start_seconds).saturating_sub(audio.start);
        let end = timing.tick_at_seconds(start + note.end_seconds).saturating_sub(audio.start).min(length);
        (end > onset).then_some(Note { id: 0, pitch: note.pitch, start: onset, length: end - onset, velocity: note.velocity })
    }).collect()
}

pub(super) struct HummedNote {
    pub start_seconds: f64,
    pub end_seconds: f64,
    pub pitch: u32,
    pub velocity: u32,
}

struct ActiveNote {
    start: u64,
    pitch: u32,
    rms: f32,
    count: u32,
}

struct Humming {
    rate: u32,
    detector: YinDetector<f32>,
    input: VecDeque<f32>,
    frame: Vec<f32>,
    hop: usize,
    center: u64,
    active: Option<ActiveNote>,
    pending: Option<(Option<u32>, u64, f32, u32)>,
    notes: Vec<HummedNote>,
}

impl Humming {
    fn new(rate: u32) -> Result<Self> {
        let window = (rate as usize * 64 + 500) / 1000;
        let hop = (rate as usize + 50) / 100;
        Ok(Self {
            rate,
            detector: YinDetector::new(window, window / 2)?.with_absolute_threshold(0.16),
            input: VecDeque::from(vec![0.0; window / 2]),
            frame: vec![0.0; window],
            hop,
            center: 0,
            active: None,
            pending: None,
            notes: Vec::new(),
        })
    }

    fn push(&mut self, mono: &[f32]) {
        self.input.extend(mono);
        while self.input.len() >= self.frame.len() {
            for (dest, sample) in self.frame.iter_mut().zip(&self.input) {
                *dest = *sample;
            }
            let middle = (self.frame.len() - self.hop) / 2;
            let rms = (self.frame[middle..middle + self.hop]
                .iter()
                .map(|x| x * x)
                .sum::<f32>()
                / self.hop as f32)
                .sqrt();
            let pitch = if rms >= 0.004 {
                self.detector
                    .detect(&self.frame, self.rate)
                    .filter(|value| (55.0..=1100.0).contains(&value.frequency))
                    .map(|value| 69.0 + 12.0 * (value.frequency / 440.0).log2())
            } else {
                None
            };
            self.observe(pitch, rms);
            self.input.drain(..self.hop);
            self.center += self.hop as u64;
        }
    }

    fn observe(&mut self, pitch: Option<f32>, rms: f32) {
        let bin = pitch.map(|pitch| {
            self.active
                .as_ref()
                .filter(|note| (note.pitch as f32 - pitch).abs() <= 0.65)
                .map_or(pitch.round() as u32, |note| note.pitch)
        });
        if bin == self.active.as_ref().map(|note| note.pitch) {
            self.pending = None;
            if let Some(note) = &mut self.active {
                note.rms += rms;
                note.count += 1;
            }
            return;
        }
        let edge = self.center.saturating_sub(self.hop as u64 / 2);
        let (next, start, sum, count) = self.pending.get_or_insert((bin, edge, 0.0, 0));
        if *next != bin {
            (*next, *start, *sum, *count) = (bin, edge, 0.0, 0);
        }
        *sum += rms;
        *count += 1;
        // 连续三帧才切换，单帧失声和缓慢颤音保持在当前音符里。
        if *count == 3 {
            let (next, start, rms, count) = self.pending.take().expect("待确认窗口已存在");
            self.finish_note(start);
            self.active = next.map(|pitch| ActiveNote {
                start,
                pitch,
                rms,
                count,
            });
        }
    }

    fn finish_note(&mut self, end: u64) {
        if let Some(note) = self.active.take()
            && end.saturating_sub(note.start) >= u64::from(self.rate) * 45 / 1000
        {
            let mean_db = 20.0 * (note.rms / note.count as f32).log10();
            let velocity = (96.0 + (mean_db + 16.0) * 2.0).round().clamp(1.0, 127.0) as u32;
            self.notes.push(HummedNote {
                start_seconds: note.start as f64 / f64::from(self.rate),
                end_seconds: end as f64 / f64::from(self.rate),
                pitch: note.pitch,
                velocity,
            });
        }
    }

    fn finish(mut self, frames: u64) -> Vec<HummedNote> {
        self.push(&vec![0.0; self.frame.len() / 2]);
        let end = self
            .pending
            .filter(|(next, _, _, _)| next.is_none())
            .map_or(frames, |(_, start, _, _)| start);
        self.finish_note(end.min(frames));
        self.notes
    }
}

pub(super) fn dominant_pitch(samples: &[f32], rate: u32) -> Result<Option<u32>> {
    let mut detector = Humming::new(rate)?;
    detector.push(samples);
    Ok(detector.finish(samples.len() as u64).into_iter()
        .max_by(|a,b| (a.end_seconds-a.start_seconds).total_cmp(&(b.end_seconds-b.start_seconds)))
        .map(|n| n.pitch))
}

pub(super) fn transcribe(path: &Path, offset: u64, frames: u64) -> Result<Vec<HummedNote>> {
    transcribe_until(path, offset, frames, &std::sync::atomic::AtomicBool::new(false))
}

pub(super) fn transcribe_until(path: &Path, offset: u64, frames: u64, cancelled: &std::sync::atomic::AtomicBool) -> Result<Vec<HummedNote>> {
    let mut detector = None;
    super::reference_audio::read_mono_frames(path, offset, frames, |samples, rate| {
        ensure(!cancelled.load(std::sync::atomic::Ordering::Relaxed), "哼唱分析已取消")?;
        let calculator = match &mut detector {
            Some(calculator) => calculator,
            empty => empty.insert(Humming::new(rate)?),
        };
        ensure(calculator.rate == rate, "录音中途更换了采样率")?;
        calculator.push(samples);
        Ok(())
    })?;
    Ok(detector.map_or_else(Vec::new, |detector| detector.finish(frames)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_sustained_notes_with_vibrato_across_input_blocks() -> Result<()> {
        let rate = 44_100;
        let mut phase: f32 = 0.0;
        let input: Vec<_> = (0..rate * 2)
            .map(|sample| {
                let time = sample as f32 / rate as f32;
                let frequency = if (0.2..0.8).contains(&time) {
                    220.0
                } else if (1.1..1.7).contains(&time) {
                    261.6256
                } else {
                    return 0.0;
                };
                let vibrato = (time * 5.0 * std::f32::consts::TAU).sin() * 0.015;
                phase += frequency * (1.0 + vibrato) * std::f32::consts::TAU / rate as f32;
                phase.sin() * 0.18 + (phase * 2.0).sin() * 0.08
            })
            .collect();
        let mut detector = Humming::new(rate)?;
        for packet in input.chunks(383) {
            detector.push(packet);
        }
        let notes = detector.finish(input.len() as u64);
        assert_eq!(
            notes.iter().map(|note| note.pitch).collect::<Vec<_>>(),
            [57, 60]
        );
        for (note, (expected_start, expected_end)) in notes.iter().zip([(0.2, 0.8), (1.1, 1.7)]) {
            assert!((note.start_seconds - expected_start).abs() < 0.05);
            assert!((note.end_seconds - expected_end).abs() < 0.05);
            assert!((64..=112).contains(&note.velocity));
        }
        Ok(())
    }

    #[test]
    fn silence_and_short_click_do_not_create_notes() -> Result<()> {
        let rate = 48_000;
        let mut input = vec![0.0; rate as usize];
        input[4000] = 0.5;
        let mut detector = Humming::new(rate)?;
        detector.push(&input);
        assert!(detector.finish(input.len() as u64).is_empty());
        Ok(())
    }
}
