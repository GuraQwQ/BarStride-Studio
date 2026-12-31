//! 多轨复刻复用已缝合的整曲检测。按角色分组，每个起音只归一个轨道。
use super::*;
use crate::studio::candidate::Candidate;
use crate::studio::song::{MidiControlEvent as Event, MidiController as Control};

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Reconstruction {
    pub clip: u32,
    pub expected_source: String,
    pub region_frames: Option<[u64; 2]>,
    pub parts: Vec<Lane>,
    pub min_confidence: Option<f32>,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Lane {
    pub role: String,
    pub instrument: Option<String>,
    pub performance: Option<Performance>,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Performance {
    pub velocity_percent: Option<u32>,
    pub gate_percent: Option<u32>,
    pub pedal: bool,
    pub bend: bool,
    pub dynamics: bool,
}

impl Performance {
    pub(super) fn apply(&self, group: &mut CandidateGroup) -> Result<()> {
        let velocity = self.velocity_percent.unwrap_or(100);
        let gate = self.gate_percent.unwrap_or(100);
        ensure(
            (25..=175).contains(&velocity) && (25..=125).contains(&gate),
            "力度比例为 25–175，时值比例为 25–125",
        )?;
        let e = group
            .humming
            .as_ref()
            .and_then(|h| h.transcription.as_ref())
            .ok_or("没有转录证据")?;
        let (sound, _, role) = e.instrument();
        ensure(
            !self.pedal || matches!(sound, BuiltinInstrument::Piano | BuiltinInstrument::Grand),
            "延音踏板仅用于支持 CC64 的原声钢琴",
        )?;
        ensure(
            !self.bend || matches!(role, TrackRole::Lead | TrackRole::Bass),
            "弯音仅适用于主奏或低音",
        )?;
        ensure(
            role != TrackRole::Drums || !self.dynamics,
            "鼓组请使用力度而非表情曲线",
        )?;
        let mut next = [group.range().len() as u32; 128];
        for edit in group.edits.iter_mut().rev() {
            let n = &mut edit.after;
            let limit = next[n.pitch as usize];
            if gate != 100 {
                let ticks = ((u64::from(n.length) * u64::from(gate) + 50) / 100) as u32;
                n.length = ticks.max(1).min(limit.saturating_sub(n.start).max(1));
            }
            next[n.pitch as usize] = n.start;
            n.velocity = ((n.velocity * velocity + 50) / 100).clamp(1, 127);
        }
        Ok(())
    }
}

impl Evidence {
    // 后续组可能改音符。只更新仍与自动生成结果一致的曲线，保留显式编辑。
    pub(crate) fn refresh_controls(&self, before: &Song, song: &mut Song, group: &CandidateGroup, id: u32) -> Result<()> {
        let Some(style) = &self.performance else { return Ok(()) };
        if !style.pedal && !style.bend && !style.dynamics { return Ok(()) }
        let Some((_, original)) = before.clip(id) else { return Ok(()) };
        let Some((_, clip)) = song.clip(id) else { return Ok(()) };
        let previous = before.pattern(original);
        let pattern = song.pattern(clip);
        if std::ptr::eq(previous, pattern) || previous.notes == pattern.notes
            || clip.start != group.clip_start || pattern.length as usize != group.range().len() {
            return Ok(());
        }
        let old = self.perform(before, group, previous.notes.clone());
        let new = self.perform(song, group, pattern.notes.clone());
        let controls = pattern.midi_controls.clone();
        for (enabled, controller) in [(style.pedal, Control::Cc(64)), (style.dynamics, Control::Cc(11)), (style.bend, Control::PitchBend)] {
            if !enabled { continue; }
            let curve = |events: &[Event]| events.iter().filter(|e| e.controller == controller)
                .map(|e| crate::studio::song::MidiControlPoint { tick: e.tick, value: e.value }).collect::<Vec<_>>();
            let current = curve(&controls);
            let points = curve(&new);
            if current == curve(&old) && points != current {
                song.apply(Change::SetMidiControls { clip: id, controller, points })?;
            }
        }
        Ok(())
    }

    pub(crate) fn controls(&self, song: &Song, group: &CandidateGroup) -> Vec<Event> {
        self.perform(song, group, group.edits.iter().filter(|n| !n.deleted).map(|n| n.after).collect())
    }

    fn perform(&self, song: &Song, group: &CandidateGroup, mut notes: Vec<Note>) -> Vec<Event> {
        let Some(style) = &self.performance else {
            return vec![];
        };
        if !style.pedal && !style.dynamics && !style.bend {
            return vec![];
        }
        notes.sort_by_key(|n| n.start);
        let mut result = Vec::new();
        let mut held_until = 0;
        let mut pedal_until = 0;
        let timing = song.timing();
        let mut bends = BTreeMap::new();
        let mut tails = BTreeMap::new();
        if (style.bend || style.pedal)
            && let Some(clip) = group.humming.as_ref().and_then(|h| h.audio_source.as_ref())
        {
            let origin = (clip.clock_start(&timing) as f64 / timing.frame_units() as f64
                + self.start_frame.saturating_sub(clip.offset) as f64) / self.sample_rate as f64;
            for event in &self.notes {
                if style.pedal && style.gate_percent.unwrap_or(100)==100 && let Some(release)=event.release() {
                    let tick=|s:f64| timing.tick_at_seconds(origin+s).saturating_sub(group.clip_start);
                    tails.insert((tick(event.start_s),event.pitch,tick(release)),tick(event.sounding_end()));
                }
                if !style.bend {continue;}
                let Some(hz) = event.evidence["frequency_hz"].as_f64() else {
                    continue;
                };
                if event.evidence["spread_cents"]
                    .as_f64()
                    .is_none_or(|s| s > 35.)
                {
                    continue;
                }
                let cents = 1200. * (hz / 440.).log2() - (event.pitch as f64 - 69.) * 100.;
                if (4.0..=45.).contains(&cents.abs()) {
                    let tick = timing.tick_at_seconds(origin + event.start_s);
                    bends.insert(
                        (tick, event.pitch),
                        (8192. + 8192. * cents / 200.).round() as u32,
                    );
                }
            }
        }
        let mut i = 0;
        while i < notes.len() {
            let n = notes[i];
            let j = i + notes[i..].partition_point(|a| a.start == n.start);
            let chord = &notes[i..j];
            let end = chord.iter().map(|n| n.start + n.length).max().unwrap();
            let next = notes.get(j).map_or(group.range().len() as u32, |n| n.start);
            if style.dynamics {
                let velocity = chord.iter().map(|n| n.velocity).max().unwrap();
                result.push(Event {
                    tick: n.start,
                    controller: Control::Cc(11),
                    value: 64 + velocity / 2,
                });
            }
            // 滚奏和弦允许错开 50 ms，下一次独立起音前释放踏板。
            if style.pedal && n.start >= pedal_until {
                let limit = timing.tick_at_seconds(timing.seconds(group.clip_start+n.start)+0.05);
                let count = notes[i..].partition_point(|p| group.clip_start + p.start <= limit);
                let keys = &notes[i..i+count];
                let next_start = notes.get(i+count).map_or(group.range().len() as u32, |p|p.start);
                // 仅起音、音高和松键都仍匹配的音符沿用原声余响。手改时长后不再补回旧音尾。
                let tail=keys.iter().filter_map(|p|tails.get(&(p.start,p.pitch,p.start+p.length))).copied().max();
                if (tail.is_some() || keys.iter().any(|p| p.pitch != n.pitch && p.start < n.start + n.length)) && next_start > n.start + 2 {
                    let release = keys.iter().map(|p| p.start + p.length).max().unwrap();
                    pedal_until = tail.unwrap_or(release + crate::project::TICKS_PER_BEAT / 4).min(next_start - 1);
                    result.push(Event {tick:n.start + 1, controller:Control::Cc(64), value:127});
                    result.push(Event {tick:pedal_until, controller:Control::Cc(64), value:0});
                }
            }
            // Pitch Bend 影响整条通道，只能在无重叠单音上使用。
            if chord.len() == 1
                && held_until <= n.start
                && pedal_until <= n.start
                && end <= next
                && n.length > 1
                && let Some(&value) = bends.get(&(group.clip_start + n.start, n.pitch))
            {
                result.push(Event {
                    tick: n.start,
                    controller: Control::PitchBend,
                    value,
                });
                result.push(Event {
                    tick: end - 1,
                    controller: Control::PitchBend,
                    value: 8192,
                });
            }
            held_until = held_until.max(end);
            i = j;
        }
        if style.dynamics
            && notes
                .last()
                .is_some_and(|n| n.start + 1 < group.range().len() as u32)
        {
            result.push(Event {
                tick: group.range().len() as u32 - 1,
                controller: Control::Cc(11),
                value: 127,
            });
        }
        result
    }
}

#[test]
fn measured_pedal_tail_follows_source_but_not_manual_lengths() {
    let song=Song::empty();
    let key=Note { id:1, pitch:67, velocity:80, start:240, length:480 };
    let mut group=CandidateGroup::humming(&song,None,1440,1920,vec![key]);
    group.humming.as_mut().unwrap().audio_source=Some(AudioClip {
        start:960, sample_rate:48000, offset:2400, frames:60000, source_frames:62400, ..Default::default()
    });
    let mut evidence=Evidence {
        bpm_tenths:1200, source_id:"test".into(), algorithm:ALGORITHM.into(), start_frame:14400, end_frame:62400,
        sample_rate:48000, role:None, region_frames:None, voice_id:None, new_track_sound:None,
        performance:Some(Performance {pedal:true,..Default::default()}),
        notes:vec![DetectedNote {
            start_s:0.125, end_s:0.625, pitch:67, velocity:80, confidence:0.95,
            role:"lead".into(), instrument:"piano".into(), alternatives:vec![],
            evidence:json!({"release_s":0.375}),
        }],
    };
    let controls=evidence.controls(&song,&group);
    assert_eq!(controls.iter().map(|e|(e.tick,e.value)).collect::<Vec<_>>(),[(241,127),(1200,0)]);
    assert!(controls.iter().all(|e|e.controller==Control::Cc(64)));
    let event=&mut evidence.notes[0];
    event.evidence["raw_seconds"]=json!([0.14, event.end_s]);
    event.end_s=0.375;
    assert_eq!(evidence.controls(&song,&group),controls);
    group.edits[0].after.length+=1;
    assert!(evidence.controls(&song,&group).is_empty());
}

impl Reconstruction {
    pub(crate) fn sources(&self, song: &Song) -> Result<String> {
        let (track, clip) = song.audio_clip(self.clip).ok_or("原始音频已移除")?;
        Ok(super::super::analysis::content_id(
            "reconstruction",
            &serde_json::to_vec(&(
                track.id,
                clip,
                song.timing().micros_per_quarter,
                &song.timing_points,
            ))?,
        ))
    }

    pub(crate) fn build(&self, wb: &Workbench, song: &Song) -> Result<Candidate> {
        ensure((1..=4).contains(&self.parts.len()), "请选择 1–4 个声部")?;
        let threshold = self.min_confidence.unwrap_or(0.);
        ensure((0.0..=1.).contains(&threshold), "置信度应在 0 到 1 之间")?;
        for (i, part) in self.parts.iter().enumerate() {
            check_role(Some(&part.role))?;
            ensure(
                !self.parts[..i].iter().any(|p| p.role == part.role),
                "同一批复刻不能重复声部",
            )?;
        }
        let clip = song.audio_clip(self.clip).ok_or("原始音频已移除")?.1;
        let window = Window {
            clip: self.clip,
            ..Default::default()
        };
        let run = window.long(wb, clip, Some(0))?;
        ensure(
            !run.id.is_empty() && self.expected_source == run.id,
            "整曲证据已变化或未完成，请重新分析",
        )?;
        let [from, to] = self.region_frames.unwrap_or([0, clip.frames]);
        ensure(from < to && to <= clip.frames, "复刻范围超出片段")?;
        let mut groups = Vec::new();
        for lane in &self.parts {
            let mut selected = Vec::new();
            let mut timbres = BTreeMap::new();
            for n in &run.notes {
                let onset = (n.start_s * clip.sample_rate as f64).round() as u64;
                if n.evidence["outside_window"] == true
                    || lane.role != n.role
                    || !(from..to).contains(&onset)
                    || n.confidence < threshold
                    || (self.min_confidence.is_none() && n.evidence["drum_overlap"] == true)
                {
                    continue;
                }
                selected.push(n.clone());
                if n.evidence["instrument_confidence"]
                    .as_f64()
                    .is_some_and(|v| v >= 0.35)
                {
                    *timbres.entry(n.instrument.as_str()).or_insert(0usize) += 1;
                }
            }
            if selected.is_empty() {
                continue;
            }
            let suggested = timbres
                .into_iter()
                .find(|(_, count)| *count * 2 > selected.len())
                .and_then(|(name, _)| match name {
                    "bowed_strings" => Some("builtin:strings/ensemble"),
                    "synth_pad" => Some("builtin:synth/warm_pad"),
                    "electric_guitar" => Some("builtin:guitar/fsbs_clean"),
                    "synth_lead" => Some("builtin:synth/bright_lead"),
                    "synth_bass" => Some("builtin:synth/sub_bass"),
                    _ => None,
                })
                .filter(|id| {
                    super::super::instrument::installed_profiles(&wb.engine)
                        .iter()
                        .any(|p| p.id == *id)
                });
            let instrument = lane
                .instrument
                .clone()
                .or_else(|| suggested.filter(|_|!lane.performance.as_ref().is_some_and(|p|p.pedal)).map(str::to_owned));
            let data = LongRun {
                notes: selected,
                id: run.id.clone(),
                total: run.total,
                reused: run.reused,
                computed: 0,
            };
            let mut group = Proposal {
                window,
                backend: Some("dsp_long".into()),
                instrument,
                expected_source: Some(run.id.clone()),
                region_frames: Some([from, to]),
                role: Some(lane.role.clone()),
                min_confidence: self.min_confidence,
                performance: lane.performance.clone(),
                ..Default::default()
            }
            .build_cached(wb, song, Some(data))?;
            group.id = groups.len() as u32 + 1;
            groups.push(group);
        }
        ensure(!groups.is_empty(), "选段中没有符合条件的起音")?;
        wb.group_limits.check(&groups, 0, [0, 0])?;
        Ok(Candidate { groups })
    }
}
