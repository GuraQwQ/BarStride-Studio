use super::song::{TimingPoint, bpm_at};
use crate::project::{Result, TICKS_PER_BEAT, ensure};
use serde_json::{Value, json};

// Tracktion Edit 最长 48 小时。300 BPM 对应每秒 5 个四分音符，实际边界由速度图反算。
const MAX_EDIT_SECONDS: u32 = 48 * 3600;
pub const TIMELINE_END: u32 = MAX_EDIT_SECONDS * 5 * TICKS_PER_BEAT;

#[repr(C)]
pub(super) struct ClockPoint {
    pub point: TimingPoint,
    pub micros_ticks: u64,
    pub meter_ticks: u64,
}

#[derive(schemars::JsonSchema, Default, serde::Deserialize)]
pub struct TimeQuery {
    tick: Option<u32>,
    bar: Option<u32>,
    beat: Option<u32>,
    tick_in_beat: Option<u32>,
    seconds: Option<f64>,
    frame: Option<u64>,
    sample_rate: Option<u32>,
    video_frame: Option<u64>,
    fps: Option<f64>,
    video_start_tick: Option<u32>,
    video_time_us: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TimeMap {
    pub bpm_tenths: u32,
    pub numerator: u32,
    pub denominator: u32,
    pub micros_per_quarter: u32,
    pub points: std::sync::Arc<[TimingPoint]>,
}

impl Default for TimeMap {
    fn default() -> Self {
        Self { bpm_tenths: 1200, numerator: 4, denominator: 4,
            micros_per_quarter: 500_000, points: Default::default() }
    }
}

impl TimeMap {
    // 只累计整数。在发送给宿主和前端前才换成秒或拍，避免多变点反复舍入。
    pub fn boundaries(&self) -> impl Iterator<Item = (ClockPoint, u32)> + '_ {
        let (mut last, mut micros, mut meter) = (0, self.micros_per_quarter, (self.numerator, self.denominator));
        let (mut micros_ticks, mut meter_ticks) = (0, 0);
        let (mut start, mut bar) = (0, 1);
        self.points.iter().copied().map(move |point| {
            let ticks = u64::from(point.tick - last);
            micros_ticks += ticks * u64::from(micros);
            meter_ticks += ticks * u64::from(meter.1);
            let length = 4 * TICKS_PER_BEAT * meter.0 / meter.1;
            if meter != (point.time_sig_num, point.time_sig_den) {
                bar += (point.tick - start).div_ceil(length);
                start = point.tick;
                meter = (point.time_sig_num, point.time_sig_den);
            }
            (last, micros) = (point.tick, point.micros_per_quarter);
            (ClockPoint { point, micros_ticks, meter_ticks }, bar + (point.tick - start) / length)
        })
    }

    pub fn query(&self, input: TimeQuery) -> Result<Value> {
        let rate = input.sample_rate.unwrap_or(48_000);
        ensure((8_000..=384_000).contains(&rate), "采样率须为 8000–384000 Hz")?;
        let end = self.end_tick();
        ensure(input.bar.is_some() || (input.beat.is_none() && input.tick_in_beat.is_none()), "请同时指定小节")?;
        let anchor = input.video_start_tick.unwrap_or(0);
        ensure(anchor <= end && input.fps.is_none_or(|v|(1.0..=240.).contains(&v))
            && (input.fps.is_some() || input.video_frame.is_none() && (input.video_start_tick.is_none() || input.video_time_us.is_some())),
            "视频帧率须为 1–240，视频起点须在时间轴内")?;
        let seconds = if let Some(us) = input.video_time_us {
            ensure(input.video_frame.is_none() && input.seconds.is_none(), "视频显示时间戳不能与视频帧或秒数同时使用")?;
            Some(self.seconds(anchor) + us as f64/1e6)
        } else if let Some(frame) = input.video_frame {
            ensure(input.seconds.is_none(), "秒数和视频帧只能传一项")?;
            Some(self.seconds(anchor) + frame as f64/input.fps.unwrap())
        } else { input.seconds };
        let tick = match (input.tick, input.bar, seconds, input.frame) {
            (Some(tick), None, None, None) => tick,
            (None, Some(bar), None, None) => {
                let start = self.before_bar(bar);
                let beat = input.beat.unwrap_or(1);
                let offset = input.tick_in_beat.unwrap_or(0);
                let length = self.beat_ticks_at(start);
                ensure(bar > 0 && start <= end && beat > 0 && offset < length, "小节、拍或拍内位置无效")?;
                let delta = (beat - 1).saturating_mul(length).saturating_add(offset);
                ensure(delta < self.bar_len_at(start), "拍位超出当前小节")?;
                start + delta
            }
            (None, None, Some(seconds), None) => {
                ensure((0.0..=self.seconds(end)).contains(&seconds), "秒数超出时间轴")?;
                self.tick_at_seconds(seconds)
            }
            (None, None, None, Some(frame)) => {
                ensure(frame <= self.frame(end, rate), "采样帧超出时间轴")?;
                self.nearest_tick(i128::from(frame) * self.frame_units(), rate)
            }
            _ => return Err("请指定 tick、bar、seconds、frame、video_frame、video_time_us 之一".into()),
        };
        ensure(tick <= end, "位置超出时间轴")?;
        let bar = self.bar_at(tick);
        let offset = tick - self.before_bar(bar);
        let beat_ticks = self.beat_ticks_at(tick);
        let active = self.points.iter().rev().find(|p| p.tick <= tick);
        let micros = active.map_or(self.micros_per_quarter, |p| p.micros_per_quarter);
        let mut result = json!({
            "tick": tick, "bar": bar, "beat": offset / beat_ticks + 1, "tick_in_beat": offset % beat_ticks,
            "seconds": self.seconds(tick), "frame": self.frame(tick, rate), "sample_rate": rate,
            "micros_per_quarter": micros, "bpm_tenths": bpm_at(micros),
            "time_sig_num": active.map_or(self.numerator, |p| p.time_sig_num),
            "time_sig_den": active.map_or(self.denominator, |p| p.time_sig_den),
            "ticks_per_quarter": TICKS_PER_BEAT, "timeline_end": end,
        });
        if let Some(fps) = input.fps {
            result["fps"] = json!(fps);
            result["video_start_tick"] = json!(anchor);
            let elapsed = self.clock_units(i128::from(tick)*600,1)-self.clock_units(i128::from(anchor)*600,1);
            result["video_frame"] = json!((tick>=anchor).then(|| (elapsed as f64*fps/self.frame_units() as f64).round() as u64));
        }
        Ok(result)
    }

    pub(super) fn validate(&self) -> Result<()> {
        let valid = |micros, num, den| (200_000..=3_000_000).contains(&micros)
            && (1..=32).contains(&num) && [1, 2, 4, 8, 16, 32, 64].contains(&den);
        ensure(valid(self.micros_per_quarter, self.numerator, self.denominator)
            && self.bpm_tenths == bpm_at(self.micros_per_quarter), "无效的速度或拍号")?;
        let mut last = 0;
        for point in self.points.iter() {
            ensure(last < point.tick && point.tick < TIMELINE_END
                && valid(point.micros_per_quarter, point.time_sig_num, point.time_sig_den),
                "速度与拍号点须按不同的有效 tick 排列")?;
            last = point.tick;
        }
        ensure(last < self.end_tick(), "速度或拍号变点超过可用时间轴")
    }

    pub fn bar_ticks(&self) -> u32 { TICKS_PER_BEAT * 4 * self.numerator / self.denominator }

    fn meter_points(&self) -> impl Iterator<Item = TimingPoint> + '_ {
        let mut previous = (self.numerator, self.denominator);
        self.points.iter().copied().filter(move |point| {
            let meter = (point.time_sig_num, point.time_sig_den);
            std::mem::replace(&mut previous, meter) != meter
        })
    }

    fn bars_from(&self, start: u32) -> impl Iterator<Item = (u32, u32, u32)> + '_ {
        let mut beginning = start;
        let mut length = self.beat_ticks_at(start) * self.points.iter().rev()
            .find(|point| point.tick <= start).map_or(self.numerator, |point| point.time_sig_num);
        let first = (beginning, length, 0);
        let mut index = 0;
        std::iter::once(first).chain(self.meter_points().filter(move |point| point.tick > start).map(move |point| {
            index += (point.tick - beginning).div_ceil(length);
            beginning = point.tick;
            length = TICKS_PER_BEAT * 4 * point.time_sig_num / point.time_sig_den;
            (beginning, length, index)
        }))
    }

    pub fn before_bar(&self, bar: u32) -> u32 { self.clip_bar(0, bar.saturating_sub(1)) }

    pub fn bar_at(&self, tick: u32) -> u32 { self.bars_through(0, tick) + 1 }

    pub fn bars(&self, first: u32, last: u32) -> std::ops::Range<u32> {
        self.before_bar(first)..self.before_bar(last.saturating_add(1))
    }

    pub fn bar_len_at(&self, tick: u32) -> u32 {
        let bar = self.bar_at(tick);
        self.before_bar(bar + 1) - self.before_bar(bar)
    }

    pub fn clip_bar(&self, start: u32, index: u32) -> u32 {
        let (tick, length, preceding) = self.bars_from(start).take_while(|&(_, _, preceding)| preceding <= index)
            .last().expect("片段起点为第 1 小节");
        (tick - start).saturating_add((index - preceding).saturating_mul(length))
    }

    fn bars_through(&self, start: u32, tick: u32) -> u32 {
        let (beginning, length, index) = self.bars_from(start).take_while(|&(beginning, _, _)| beginning <= tick)
            .last().expect("片段起点为第 1 小节");
        index + (tick - beginning) / length
    }

    pub fn clip_bars(&self, start: u32, length: u32) -> u32 {
        if length == 0 { 0 } else { self.bars_through(start, start + length - 1) + 1 }
    }

    pub fn beat_ticks_at(&self, tick: u32) -> u32 {
        TICKS_PER_BEAT * 4 / self.points.iter().rev().find(|point| point.tick <= tick)
            .map_or(self.denominator, |point| point.time_sig_den)
    }

    pub fn seconds(&self, tick: u32) -> f64 {
        self.clock_units(i128::from(tick) * 600, 1) as f64 / self.frame_units() as f64
    }

    pub fn end_tick(&self) -> u32 {
        let (units, divisor) = self.tick_units(i128::from(MAX_EDIT_SECONDS) * self.frame_units(), 1);
        (units / (divisor * 600)) as u32
    }

    pub fn last_bar(&self) -> u32 { self.bar_at(self.end_tick() - 1) }

    pub fn tick_at_seconds(&self, seconds: f64) -> u32 {
        let clock = (seconds.clamp(0.0, f64::from(MAX_EDIT_SECONDS)) * self.frame_units() as f64).round() as i128;
        self.nearest_tick(clock, 1)
    }

    fn nearest_tick(&self, clock: i128, rate: u32) -> u32 {
        let (units, divisor) = self.tick_units(clock, rate);
        let scale = divisor * i128::from(rate) * 600;
        ((units + scale / 2) / scale) as u32
    }

    pub fn frame(&self, tick: u32, rate: u32) -> u64 {
        let units = self.clock_units(i128::from(tick) * i128::from(rate) * 600, rate);
        ((units + self.frame_units() / 2) / self.frame_units()) as u64
    }

    pub(super) fn clock_units(&self, tick_units: i128, rate: u32) -> i128 {
        let mut previous = 0;
        let mut micros = i128::from(self.micros_per_quarter);
        let mut clock = 0;
        for point in self.points.iter() {
            let at = i128::from(point.tick) * i128::from(rate) * 600;
            if at >= tick_units { break; }
            clock += (at - previous) * micros;
            (previous, micros) = (at, i128::from(point.micros_per_quarter));
        }
        clock + (tick_units - previous) * micros
    }

    pub(super) fn tick_units(&self, clock: i128, rate: u32) -> (i128, i128) {
        let mut units = 0;
        let mut previous = 0;
        let mut micros = i128::from(self.micros_per_quarter);
        for point in self.points.iter() {
            let at = i128::from(point.tick) * i128::from(rate) * 600;
            let next = previous + (at - units) * micros;
            if next >= clock { break; }
            (units, previous, micros) = (at, next, i128::from(point.micros_per_quarter));
        }
        (units * micros + clock - previous, micros)
    }

    pub(super) const fn frame_units(&self) -> i128 { 600 * TICKS_PER_BEAT as i128 * 1_000_000 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::song::{AudioClip, BAR, Change, Song};

    fn mixed_map() -> TimeMap {
        TimeMap {
            points: [
                TimingPoint { tick: 1200, micros_per_quarter: 350_001, time_sig_num: 4, time_sig_den: 4 },
                TimingPoint { tick: 2399, micros_per_quarter: 750_000, time_sig_num: 7, time_sig_den: 8 },
                TimingPoint { tick: 2399 + 7 * 480, micros_per_quarter: 500_003, time_sig_num: 3, time_sig_den: 4 },
            ].into(),
            ..Default::default()
        }
    }

    #[test]
    fn tick_bar_seconds_and_frames_round_trip_at_changes_and_edit_end() -> Result<()> {
        let map = mixed_map();
        map.validate()?;
        for tick in [0, 1199, 1200, 1201, 2398, 2399, 2400, 5758, 5759, 5760, 4096 * BAR, map.end_tick()] {
            for rate in [8000, 44_100, 48_000, 384_000] {
                let result = map.query(TimeQuery { tick: Some(tick), sample_rate: Some(rate), ..Default::default() })?;
                let bar = json!({"bar":result["bar"], "beat":result["beat"], "tick_in_beat":result["tick_in_beat"]});
                let frame = json!({"sample_rate":rate, "frame":result["frame"]});
                let seconds = json!({"seconds":result["seconds"]});
                for query in [bar, frame, seconds] {
                    assert_eq!(map.query(serde_json::from_value(query)?)?["tick"], tick);
                }
            }
        }
        assert_eq!(map.before_bar(2), 2399);
        assert_eq!(map.before_bar(3), 5759);
        for query in [
            json!({"tick":0, "frame":1}), json!({"seconds":-1}), json!({"bar":1, "beat":3, "tick_in_beat":479}),
            json!({"bar":2, "beat":8}), json!({"bar":2, "tick_in_beat":480}), json!({"frame":u64::MAX}),
            json!({"bar":u32::MAX, "beat":u32::MAX}), json!({"tick":map.end_tick()+1}), json!({"tick":0, "sample_rate":0}),
        ] {
            assert!(map.query(serde_json::from_value(query)?).is_err());
        }
        Ok(())
    }

    #[test]
    fn video_timestamps_follow_the_anchor_across_tempo_changes() -> Result<()> {
        let map = mixed_map();
        let query = |v:Value| -> Result<Value> { map.query(serde_json::from_value(v)?) };
        let elapsed = ((map.seconds(2400) - map.seconds(1199)) * 1e6).round() as u64;
        assert_eq!(query(json!({"video_start_tick":1199,"video_time_us":elapsed}))?["tick"],2400);
        assert!(query(json!({"video_time_us":0,"video_frame":0,"fps":30})).is_err());
        assert!(query(json!({"video_time_us":0,"seconds":0})).is_err());
        Ok(())
    }

    #[test]
    fn projection_uses_the_same_clock_as_audio_and_bar_grid() {
        let map = mixed_map();
        let mut beats = 0_u64;
        let mut last = 0;
        for (boundary, bar) in map.boundaries() {
            let tick = boundary.point.tick;
            assert_eq!(bar, map.bar_at(tick));
            let micros_ticks = map.clock_units(i128::from(tick) * 600, 1) / 600;
            assert_eq!(i128::from(boundary.micros_ticks), micros_ticks);
            beats += u64::from((tick - last) * (4 * TICKS_PER_BEAT / map.beat_ticks_at(last)));
            assert_eq!(boundary.meter_ticks, beats);
            last = tick;
        }
        let clip = AudioClip { start: 1200, stretch_ticks: Some(6039), sample_rate: 44_100, ..Default::default() };
        assert_eq!(clip.output_frames(&map), map.frame(7239, 44_100) - map.frame(1200, 44_100));
    }

    #[test]
    fn import_scales_notes_controls_and_timing_beyond_256_bars() -> Result<()> {
        use super::super::{engine::MidiFile, midi_import};
        let start = 1024 * BAR;
        let midi: MidiFile = serde_json::from_value(json!({
            "division": 480,
            "tracks": [{"name":"旋律", "events":[
                {"tick": start / 2, "kind":"tempo", "value":750000, "extra":0},
                {"tick": start / 2, "kind":"meter", "value":7, "extra":8},
                {"tick": start / 2, "kind":"note_on", "channel":1, "value":64, "extra":96},
                {"tick": start / 2 + 120, "kind":"control", "channel":1, "value":11, "extra":77},
                {"tick": start / 2 + 240, "kind":"note_off", "channel":1, "value":64, "extra":0}
            ]}]
        }))?;
        let mut song = Song::empty();
        let report = midi_import::apply(&mut song, &midi, 0)?;
        song.validate()?;
        let clip = song.clip(report.first_clip.unwrap()).unwrap().1;
        let pattern = song.pattern(clip);
        assert_eq!((pattern.notes[0].start, pattern.notes[0].length), (start, 480));
        assert_eq!(pattern.midi_controls[0].tick, start + 240);
        let timing = song.timing();
        assert_eq!(timing.before_bar(1025), start);
        assert_eq!(timing.beat_ticks_at(start), 480);
        assert_eq!(timing.frame(start + 480, 48_000) - timing.frame(start, 48_000), 18000);
        assert!(midi_import::apply(&mut song, &midi, timing.end_tick() - 1).is_err());
        Ok(())
    }

    #[test]
    fn long_song_respects_host_duration_and_smf_delta_without_truncation() -> Result<()> {
        let mut song = Song::empty();
        let track = song.apply(Change::AddTrack)?.unwrap();
        let end = song.timing().end_tick();
        assert_eq!(end, 48 * 3600 * 2 * TICKS_PER_BEAT);
        let clip = song.apply(Change::AddClip { track, start: end - BAR, length: BAR })?.unwrap();
        song.apply(Change::InsertNote {
            clip, note: super::super::song::Note { id:0, pitch:64, start:0, length:BAR, velocity:96 },
        })?;
        song.validate()?;
        let file = tempfile::tempdir()?;
        let path = file.path().join("长工程.json");
        song.save(&path)?;
        let reopened = Song::open_project(&path, true)?.0;
        assert_eq!(reopened.end(), end);
        super::super::midi_export::export(&reopened, &file.path().join("长工程.mid"), false)?;
        assert!(song.apply(Change::ResizeClip { clip, length: BAR + 1 }).is_err());
        song.apply(Change::SetTiming { bpm_tenths: 200, time_sig_num: 4, time_sig_den: 4 })?;
        assert!(song.validate().is_err());
        let fast = TimeMap { bpm_tenths: 3000, micros_per_quarter: 200_000, ..Default::default() };
        assert_eq!(fast.end_tick(), TIMELINE_END);
        let slow = TimeMap { bpm_tenths: 200, micros_per_quarter: 3_000_000, ..Default::default() };
        assert_eq!(slow.end_tick(), MAX_EDIT_SECONDS * TICKS_PER_BEAT / 3);
        let mixed = mixed_map();
        assert!(mixed.seconds(mixed.end_tick()) <= f64::from(MAX_EDIT_SECONDS));
        assert!(mixed.seconds(mixed.end_tick() + 1) > f64::from(MAX_EDIT_SECONDS));
        Ok(())
    }
}
