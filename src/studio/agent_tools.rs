use std::{
    hash::{BuildHasher, Hasher, RandomState},
    ops::Range,
};

use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::project::{Result, ensure};
use super::audio_plan::AudioPlan;

use super::{
    agent_evidence::{ClipRead, ReadEvidence},
    analysis::{self, MixAnalysis, MixAnalysisRequest, measure_mix, mix_gain_is_safe, try_mix_gain},
    arrangement::{
        SectionArrangement, SectionTransition, SectionsArrangement, TransitionKind,
        analyze_section_harmony,
    },
    candidate::{Variation, indexed},
    transcription::{Proposal as AudioProposal, QueryJob, Reconstruction},
    candidate_lint,
    engine::PluginParameter,
    instrument::{self, InstrumentMacro},
    music,
    song::{AutomationPoint, ParamRef, ParamTarget, BuiltinEffect, Change, EffectSource, MidiControlPoint, MidiController, Mix, Note, NoteEdit, PluginParameterValue, Song, Track, TrackRole},
    workbench::{
        Candidate, CandidateGroup, ClipContext, ExcerptRequest, ExcerptSource, PlannedGroup,
        PlannedVariant, VariationSelection, Workbench,
    },
};

// 曲线点使用源文件的绝对帧。区间外的点只参与边界插值。
fn tuning_peak(clip: &super::song::AudioClip, timing: &super::song::TimeMap) -> (i32, u64) {
    let base = 100 * clip.semitones + clip.tuning.cents;
    let curve = &clip.tuning.curve;
    let at = |f| {
        let i = curve.partition_point(|&(frame, _)| frame < f);
        match (i.checked_sub(1).and_then(|j| curve.get(j)), curve.get(i)) {
            (Some(&(a, x)), Some(&(b, y))) =>
                x + ((y - x) as f64 * (f - a) as f64 / (b - a) as f64).round() as i32,
            (Some(&(_, x)), None) | (None, Some(&(_, x))) => x,
            _ => 0,
        }
    };
    let first = clip.loop_phase_frames;
    let end = clip.start.saturating_add(clip.length(timing) as u32);
    let limit = clip.playback_frame(end, timing).min(first + clip.frames).max(first + 1);
    let source = |pos: u64| {
        let f = pos % clip.frames;
        clip.offset + if clip.tuning.reverse { clip.frames - 1 - f } else { f }
    };
    let mut peak = ((base + at(source(first))).abs(), first);
    for pos in [limit - 1, clip.frames - 1, clip.frames] {
        if (first..limit).contains(&pos) && (base + at(source(pos))).abs() > peak.0 {
            peak = ((base + at(source(pos))).abs(), pos);
        }
    }
    for &(frame, delta) in curve.iter() {
        if !(clip.offset..clip.offset + clip.frames).contains(&frame) { continue; }
        let relative = frame - clip.offset;
        let mut pos = if clip.tuning.reverse { clip.frames - 1 - relative } else { relative };
        if pos < first { pos += clip.frames; }
        if pos < limit && (base + delta).abs() > peak.0 { peak = ((base + delta).abs(), pos); }
    }
    peak
}

#[test]
fn tuning_peak_respects_trimmed_loops_and_bar_boundaries() {
    let song = Song::empty();
    let timing = song.timing();
    let mut clip = super::song::AudioClip { frames:192000, source_frames:192000, sample_rate:48000,
        stretch_ticks:Some(7680), ..Default::default() };
    clip.tuning.curve = vec![(0,0),(95999,1200),(96000,0)].into();
    let (peak, frame) = tuning_peak(&clip, &timing);
    assert_eq!((peak, frame), (1200,95999));
    assert_eq!(clip.tick_for_playback_frame(frame+1, &timing)-1,3839);
    clip.loop_ticks = Some(1920);
    clip.loop_phase_frames = 96000;
    assert_eq!(tuning_peak(&clip, &timing), (0,96000));
    clip.tuning.reverse = true;
    assert_eq!(tuning_peak(&clip, &timing), (1200,96000));
}

#[path = "listening.rs"]
mod listening;
#[path = "music_script.rs"]
pub mod script;
#[path = "batch.rs"]
mod batch;
use super::routing::MixerEdit;
#[path = "sequencer.rs"]
pub mod sequencer;
pub(super) use batch::BatchScope;
pub use batch::{BATCH_TOOLS, BatchError, BatchGroup, BatchRequest, batch_schema};

fn overview_header(song: &Song) -> Value {
    let mut overview = json!({"revision": song.revision, "bpm_tenths": song.bpm_tenths, "time_sig_num": song.time_sig_num,
        "time_sig_den": song.time_sig_den, "bar_ticks": song.bar_ticks(), "end": song.end(),
        "key_signature": song.key_signature, "sections": song.sections, "memory": song.memory });
    overview["creative_rules"] = json!(song.creative_rules);
    overview["master_db"] = json!(song.master_db);
    overview["master_automated_targets"] = json!(song.master_mix_automation.iter().map(|l|l.target).chain(song.master_automation.iter().map(|l|l.target())).collect::<Vec<_>>());
    overview["master_effects"] = json!(song.master_effects);
    overview["timeline_end"] = json!(song.timing().end_tick());
    overview["timing_points"] = json!(song.timing_points);
    overview["micros_per_quarter"] = json!(song.timing().micros_per_quarter);
    overview
}

fn overview_track(
    song: &Song,
    track: &Track,
    range: Option<&Range<u32>>,
    page: Option<(usize, usize)>,
) -> Value {
    let (offset, limit) = page.unwrap_or((0, usize::MAX));
    let overlaps = |start: u32, length: u64| {
        range.is_none_or(|range| {
            start < range.end && u64::from(start) + length > u64::from(range.start)
        })
    };
    let midi = track.clips.iter().filter_map(|clip| {
        let pattern = song.pattern(clip);
        overlaps(clip.start, u64::from(pattern.length)).then_some((clip, pattern))
    });
    let audio = track.audio_clips.iter().filter_map(|clip| {
        let length = clip.length(&song.timing());
        overlaps(clip.start, length).then_some((clip, length))
    });
    let midi_total = if range.is_some() {
        midi.clone().count()
    } else {
        track.clips.len()
    };
    let clips = midi
        .skip(offset)
        .take(limit)
        .map(|(clip, pattern)| {
            json!({
                "id":clip.id, "start":clip.start, "length":pattern.length,
                "note_count":pattern.notes.len(), "agent_locked":song.clip_agent_locked(clip.id),
            })
        })
        .collect::<Vec<_>>();
    let audio_clips = audio
        .clone()
        .skip(offset.saturating_sub(midi_total))
        .take(limit - clips.len())
        .map(|(clip, length)| json!({"id":clip.id, "start":clip.start, "length":length, "label":clip.label, "duration_s":clip.frames as f64/clip.sample_rate as f64, "raw":clip.stretch_ticks.is_none() && clip.unprocessed() && clip.loop_ticks.is_none(),
            "take":song.layout.takes.iter().find(|l|l.clip==clip.id),
            "tags":song.layout.tags.get(&clip.file),
            "warp":clip.warp,"source_start_frame":clip.offset,"source_end_frame":clip.offset+clip.frames,"sample_rate":clip.sample_rate,
            "agent_locked":song.clip_agent_locked(clip.id),"semitones":clip.semitones,"tuning":{
                "cents":clip.tuning.cents,"preserve_formants":clip.tuning.preserve_formants,"formant_cents":clip.tuning.formant_cents,
                "reverse":clip.tuning.reverse,"curve_count":clip.tuning.curve.len()},"gain_db":clip.gain_centidb as f64/100.}))
        .collect::<Vec<_>>();
    let mut result = json!({"id": track.id, "name": track.name, "role":track.role, "kind": track.kind,
        "comp":song.layout.comps.iter().find(|c|c.track==track.id).map(|c|json!({"group":c.group,"segments":c.segments})),
        "midi_channel":track.midi_channel,"articulations":track.articulations,
        "output_bus": track.output_bus, "sends":track.sends, "mix": track.mix,
        "automated_targets":track.mix_automation.iter().map(|l|l.target).chain(track.automation.iter().map(|l|l.target())).collect::<Vec<_>>(),
        "builtin_instrument": track.builtin_instrument, "instrument_loaded": track.instrument.is_some(),
        "effect_loaded": !track.effects.is_empty(),
        "user_sfz": track.user_sfz.as_ref().map(|source| &source.entry),
        "effects": track.effects.iter().map(|effect| json!({ "id": effect.id, "source": effect.source, "sidechain":effect.sidechain })).collect::<Vec<_>>(),
        "clips": clips, "audio_clips": audio_clips,
    });
    if !track.drum_pads.is_empty() { result["drum_pads"]=json!(track.drum_pads); }
    if let Some(preset) = track.builtin_preset {
        result["builtin_preset"] = json!(preset);
    }
    if let Some((offset, limit)) = page {
        let audio_total = if range.is_some() {
            audio.count()
        } else {
            track.audio_clips.len()
        };
        let total = midi_total + audio_total;
        let next = offset.saturating_add(limit);
        result["instrument_profile"] = json!(instrument::track_profile(track));
        result["instrument_macros"] = json!(instrument::macro_values(track));
        result["clip_count"] = json!(total);
        result["next_clip_offset"] = json!((next < total).then_some(next));
    }
    result
}

pub(super) fn overview(song: &Song) -> Value {
    let mut result = overview_header(song);
    if let Ok(items)=super::personal::suggestions(None){result["personal_presets"]=items;}
    result["tracks"] = json!(
        song.tracks
            .iter()
            .map(|track| overview_track(song, track, None, None))
            .collect::<Vec<_>>()
    );
    result
}

#[derive(Deserialize, schemars::JsonSchema)]
pub struct OverviewQuery {
    track: Option<u32>,
    section: Option<u32>,
    offset: Option<usize>,
    limit: Option<usize>,
    clip_offset: Option<usize>,
    clip_limit: Option<usize>,
}

impl OverviewQuery {
    pub(super) fn page(self, song: &Song) -> Result<Value> {
        if let Some(track) = self.track {
            ensure(
                song.tracks.iter().any(|item| item.id == track),
                "未找到音轨",
            )?;
        }
        let range = self
            .section
            .map(|id| song.section(id).map(|section| section.ticks(song)))
            .transpose()?;
        let offset = self.offset.unwrap_or_default();
        let limit = self.limit.unwrap_or(8).clamp(1, 16);
        let clip_offset = self.track.and(self.clip_offset).unwrap_or_default();
        let clip_limit = if self.track.is_some() {
            self.clip_limit.unwrap_or(16).clamp(1, 32)
        } else {
            8
        };
        let mut tracks = Vec::new();
        let mut total = 0;
        for track in &song.tracks {
            if self.track.is_some_and(|id| id != track.id) {
                continue;
            }
            let matches_range = range.as_ref().is_none_or(|range| {
                track.clips.iter().any(|clip| {
                    clip.start < range.end && clip.start + song.pattern(clip).length > range.start
                }) || track.audio_clips.iter().any(|clip| {
                    clip.start < range.end
                        && u64::from(clip.start) + clip.length(&song.timing())
                            > u64::from(range.start)
                })
            });
            if self.track.is_none() && !matches_range {
                continue;
            }
            if total >= offset && tracks.len() < limit {
                tracks.push(overview_track(
                    song,
                    track,
                    range.as_ref(),
                    Some((clip_offset, clip_limit)),
                ));
            }
            total += 1;
        }
        let next = offset.saturating_add(tracks.len());
        let mut result = overview_header(song);
        result["tracks"] = json!(tracks);
        result["tracks_total"] = json!(total);
        result["next_offset"] = json!((next < total).then_some(next));
        Ok(result)
    }
}

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TuningRevision {
    pub(super) clip: u32,
    pub(super) issue: String,
    pub(super) at_s: f64,
    pub(super) reason: String,
    gain_delta_db: Option<f64>,
    formant_delta_cents: Option<i32>,
}

impl TuningRevision {
    fn adjust(&self, clip: &super::song::AudioClip, check: &Value) -> Result<Value> {
        let start = check["clip_start_s"].as_f64().ok_or("缺少候选调音窗口")?;
        let end = check["clip_end_s"].as_f64().ok_or("缺少调音片段终点")?;
        let duration = check["duration_s"].as_f64().ok_or("缺少复核时长")?;
        // 从片尾跳到静音的采样落在片段右端，渲染时允许一帧舍入误差。
        let edge = self.issue == "click" && (self.at_s - end).abs() <= 1./48000.;
        ensure((0.0..duration).contains(&self.at_s) && (edge || (start..end).contains(&self.at_s)),
            "问题位置须在当前试听窗口内的目标片段上")?;
        ensure(!self.reason.trim().is_empty() && self.reason.chars().count() <= 400, "请简述问题和修订理由")?;
        let mut op = json!({"kind":"edit","clip":self.clip});
        let inside = start >= -1e-6 && end <= duration + 1e-6;
        match self.issue.as_str() {
            "clipping" | "masking" if self.formant_delta_cents.is_none() => {
                ensure(inside, "片段超出复听范围，不能整段改增益")?;
                let delta = self.gain_delta_db.ok_or("请给出增益变化量")?;
                let limit = if self.issue == "clipping" { -12.0..=-0.1 } else { 0.1..=3.0 };
                ensure(limit.contains(&delta), "削波限衰减 0.1–12 dB，遮蔽限提升 0.1–3 dB")?;
                op["gain_db"] = json!(f64::from(clip.gain_centidb)/100. + delta);
            }
            "timbre" if self.gain_delta_db.is_none() => {
                ensure(inside, "片段超出复听范围，不能整段改共振峰")?;
                let delta = self.formant_delta_cents.unwrap_or_default();
                let mut tuning = clip.tuning.clone();
                ensure((-100..=100).contains(&delta) && (!tuning.preserve_formants || delta != 0),
                    "请启用共振峰保护或微调共振峰，变化量限 ±100 音分")?;
                tuning.preserve_formants = true;
                tuning.formant_cents += delta;
                op["tuning"] = json!(tuning);
            }
            "consonant" | "click" if self.gain_delta_db.is_none() && self.formant_delta_cents.is_none() => {
                let left = self.at_s - start;
                let right = end - self.at_s;
                let attack = left <= right || self.issue == "consonant";
                let prior = f64::from(if attack {clip.fade_in_ms} else {clip.fade_out_ms});
                let fade = if self.issue == "consonant" {
                    ensure(start >= -1e-6 && left <= 0.12 && prior > 2., "仅可缩短字头处已有的淡入")?;
                    2.
                } else {
                    ensure(left.min(right) <= 0.02 && prior < 15. &&
                        (if attack {start >= -1e-6} else {end <= duration+1e-6}),
                        "仅可修订试听范围内片段边缘的跃变")?;
                    (prior+5.).min(15.)
                };
                let span = prior.max(fade) / 1000.;
                ensure(if attack { start + span <= duration+1e-6 } else { end - span >= -1e-6 },
                    "原有或调整后的淡化超出复听范围")?;
                op[if attack {"fade_in_ms"} else {"fade_out_ms"}] = json!(fade);
            }
            _ => return Err("调音问题与修订参数不匹配".into()),
        }
        Ok(op)
    }
}

#[test]
fn tuning_revision_keeps_pitch_curve_and_rejects_unheard_edits() -> Result<()> {
    let mut clip = super::song::AudioClip {id: 7, ..Default::default()};
    clip.tuning.curve = std::sync::Arc::new(vec![(10,30),(500,-20)]);
    let mut check = json!({"duration_s":2.,"clip_start_s":0.2,"clip_end_s":1.5});
    let mut r: TuningRevision = read(json!({"clip":7,"at_s":0.3,"issue":"timbre","reason":"元音偏薄"}))?;
    let op = r.adjust(&clip, &check)?;
    assert_eq!(op["tuning"]["curve"],json!([[10,30],[500,-20]]));
    assert_eq!(op["tuning"]["preserve_formants"],true);
    r.issue = "click".into();
    assert!(r.adjust(&clip, &check).is_err());
    r.at_s = 1.499;
    assert_eq!(r.adjust(&clip, &check)?["fade_out_ms"],5.);
    r.at_s = 1.5;
    assert_eq!(r.adjust(&clip, &check)?["fade_out_ms"],5.);
    r.at_s = 0.25;
    r.issue = "consonant".into();
    clip.fade_in_ms = super::song::FadeDuration::try_from(10000.).unwrap();
    assert!(r.adjust(&clip, &json!({"duration_s":8.,"clip_start_s":0.2,"clip_end_s":12.})).is_err());
    r.issue = "clipping".into();
    r.gain_delta_db = Some(-2.);
    assert_eq!(r.adjust(&clip, &check)?["gain_db"],-2.);
    check["clip_end_s"] = json!(2.5);
    assert!(r.adjust(&clip, &check).is_err());
    Ok(())
}

pub(super) struct Sandbox {
    preview:Option<script::Preview>,
    pub(super) script_records:Vec<Value>,
    base: Song,
    song: Song,
    groups: Vec<CandidateGroup>,
    alternatives: Vec<(String, Candidate)>,
    first_comparison: Option<(usize, Value)>,
    clip: Option<u32>,
    anchor: Option<Range<u32>>,
    section: Option<u32>,
    selected_notes: Vec<u32>,
    write_scope: Option<super::candidate::WriteScope>,
    pub(super) assist: &'static str,
    pub(super) auto_assist: bool,
    calls: u32,
    read_nonce: u64,
    readings: Vec<(String, ReadEvidence)>,
    user_text: Vec<String>,
}

impl Sandbox {
    pub(super) fn new(
        song: &Song,
        clip: Option<u32>,
        anchor: Option<(u32, u32)>,
        selected_notes: Vec<u32>,
        section: Option<u32>,
    ) -> Self {
        let range = anchor.map(|(first, last)| song.timing().bars(first, last));
        let write_scope = (clip.is_some() || range.is_some() || !selected_notes.is_empty()).then(|| {
            super::candidate::WriteScope {
                controller: None,
                track: clip.and_then(|id| song.clip(id).map(|(t, _)| t.id)),
                clip, range: range.clone(), notes: selected_notes.clone(),
            }
        });
        Self {
            write_scope, preview:None,script_records:Vec::new(),
            base: song.clone(),
            song: song.clone(),
            groups: Vec::new(),
            alternatives: Vec::new(),
            first_comparison: None,
            clip,
            anchor: range,
            section,
            selected_notes,
            assist: "auto",
            auto_assist: true,
            calls: 0,
            read_nonce: RandomState::new().build_hasher().finish(),
            readings: Vec::new(),
            user_text: Vec::new(),
        }
    }

    pub(super) fn from_review(wb:&Workbench,candidate:&Candidate)->Result<Self>{
        let mut sandbox=Self::new(&wb.project,None,None,vec![],None);
        sandbox.groups = candidate.groups.clone();
        let (_, preview) = wb.trace_projection(candidate, |id,clip,_,range| {
            if let Some(group) = sandbox.groups.iter_mut().find(|g|g.id==id) {
                group.bind_projection(range,clip);
            }
        });
        sandbox.song = preview?;
        for group in sandbox.groups.iter_mut().filter(|g| !g.enabled) {
            if let Some(target) = &mut group.humming { target.projected_clip = None; }
        }
        Ok(sandbox)
    }

    pub(super) fn revision(&self) -> u32 { self.base.revision }

    pub(super) fn record_user_text(&mut self, text: &str) {
        self.user_text.push(text.to_owned());
    }

    pub(super) fn finish(self) -> Vec<(String, Candidate)> {
        if !self.alternatives.is_empty() {
            return self.alternatives;
        }
        if self.groups.is_empty() {
            return Vec::new();
        }
        if let Some((count, _)) = self.first_comparison && count < self.groups.len() {
            let first = Candidate { groups: self.groups[..count].to_vec() };
            return vec![("修订稿".into(), Candidate { groups: self.groups }), ("首稿".into(), first)];
        }
        vec![("主方案".into(), Candidate { groups: self.groups })]
    }

    pub(super) fn publish(&mut self, session: &mut super::session::StudioSession, manual_revision: bool) -> Result<()> {
        let wb = &mut session.workbench;
        if self.alternatives.is_empty() {
            let preserve = manual_revision || self.first_comparison.as_ref()
                .is_some_and(|(count, _)| *count < self.groups.len());
            let first = wb.candidate.as_ref().filter(|_| preserve && wb.variants.len() <= 1).cloned();
            wb.stage_batch(Candidate { groups: self.groups.clone() })?;
            if let Some(first) = first { wb.keep_first(first); }
        } else {
            wb.install_variants(self.alternatives.clone(), false)?;
        }
        for record in self.script_records.drain(..) {
            session.conversations.active_mut().record_script(record);
        }
        session.conversations.claim_candidate(wb, None)
    }

    pub(super) fn pending(&self) -> (&[CandidateGroup], &Song) {
        (&self.groups, &self.song)
    }

    pub(super) fn preview_id(&self) -> String {
        format!("{:016x}-{}", self.read_nonce, self.groups.len())
    }

    // 手势和模型都追加同一种音符组。先用完整 before 验证手势，防止覆盖途中替换的音符。
    pub(super) fn edit_preview(&mut self, wb: &Workbench, clip: u32, group: u32,
        ops: Vec<super::candidate::NoteOperation>) -> Result<()> {
        use super::candidate::{apply_notes, NoteOperation::*};
        let target=self.groups.iter().find(|g| g.id == group && g.enabled && g.clip == clip)
            .ok_or("跟随的改动组已变化，请重新选择")?;
        ensure((1..=128).contains(&ops.len()), "每次可修改 1–128 个音符")?;
        ensure(!ops.iter().any(|op|matches!(op,Insert{expression:Some(_),..})),"请在正式工程中粘贴含逐音表情的音符")?;
        apply_notes(&mut self.song.clone(), clip, ops.clone())?;
        let operations = ops.into_iter().map(|op| match op {
            Insert { note,.. } => json!({"kind":"insert","note":note}),
            Delete { note } => json!({"kind":"delete","id":note.id}),
            Edit { before, after } => json!({"kind":"edit","id":before.id,"pitch":after.pitch,
                "start":after.start,"length":after.length,"velocity":after.velocity}),
        }).collect::<Vec<_>>();
        let prior=(self.clip,self.anchor.clone(),self.selected_notes.clone(),self.write_scope.clone());
        if let Some(scope)=target.write_scope.clone() {
            self.clip=scope.clip;
            self.anchor=scope.range.clone();
            self.selected_notes=scope.notes.clone();
            self.write_scope=Some(scope);
        }
        let result=self.execute(wb, "propose_note_batch", json!({"clip":clip,"title":"手动调整候选音符",
            "operations":operations,"depends_on":[group]}));
        (self.clip,self.anchor,self.selected_notes,self.write_scope)=prior;
        result.map(|_|())
    }

    pub(super) fn has_variants(&self) -> bool { !self.alternatives.is_empty() }

    pub(super) fn staged_song(&self) -> Option<&Song> {
        (!self.groups.is_empty()).then_some(&self.song)
    }

    fn context(&self, clip: Option<u32>) -> Result<ClipContext> {
        ClipContext::capture(&self.song, clip.or(self.clip).ok_or("请指定 MIDI 片段")?)
    }

    fn group(&mut self, plan: PlannedGroup) -> Result<Value> {
        ensure(self.alternatives.is_empty(), "替代方案已建立，请结束这一轮")?;
        let before = self.song.next_id;
        Workbench::append_group(&mut self.song, &mut self.groups, plan)?;
        Ok(
            json!({"group": self.groups.len(), "created_ids": (before..self.song.next_id).collect::<Vec<_>>(), "preview_only": true}),
        )
    }

    fn note_group(
        &mut self,
        title: &str,
        rationale: String,
        changes: Vec<Change>,
        depends_on: Vec<u32>,
    ) -> Result<Value> {
        self.group(PlannedGroup {
            title: title.into(),
            rationale,
            depends_on,
            changes,
        })
    }

    fn refresh_read_view(&mut self, workbench: &Workbench) {
        let current = &workbench.project;
        if self.base.revision == current.revision || !self.alternatives.is_empty() {
            return;
        }
        // 保留本轮已告知模型的暂存 ID，避免在正式工程分配新 ID 后换绑。
        if self.song.next_id != self.base.next_id && current.next_id != self.base.next_id {
            return;
        }
        self.song = if self.groups.is_empty() {
            current.clone()
        } else {
            let Ok(projected) = workbench.candidate_preview(&Candidate {
                groups: self.groups.clone(),
            }) else {
                return;
            };
            projected
        };
        self.base = current.clone();
    }

    fn register_read(&mut self, song: &Song, evidence: ReadEvidence) -> Option<String> {
        if evidence.check(song).is_err() {
            return None;
        }
        let id = format!("{:016x}-{}", self.read_nonce, self.readings.len());
        self.readings.push((id.clone(), evidence));
        Some(id)
    }

    fn note_evidence(
        &self,
        song: &Song,
        references: &[String],
        clip: u32,
        changes: &[Change],
    ) -> Result<Vec<ReadEvidence>> {
        let mut used = Vec::new();
        for id in references {
            let index = self
                .readings
                .iter()
                .position(|(known, _)| known == id)
                .ok_or("读取引用不属于本轮或已过期，请重新读取相关片段或段落和声")?;
            used.push(index);
        }
        for change in changes {
            let (note, after) = match change {
                Change::InsertNote { note, .. } | Change::DeleteNote { note, .. } => (*note, None),
                Change::EditNote(edit) => (edit.before, Some(edit.after)),
                _ => continue,
            };
            for note in std::iter::once(note).chain(after) {
                if let Some(index) = self
                    .readings
                    .iter()
                    .rposition(|(_, read)| read.covers(clip, note))
                {
                    used.push(index);
                }
            }
        }
        used.sort_unstable();
        used.dedup();
        used.into_iter()
            .map(|index| {
                let read = &self.readings[index].1;
                read.check(song)?;
                Ok(read.clone())
            })
            .collect()
    }

    fn note_page(&mut self, original: &Song, query: ReadNotes, max_notes: usize) -> Result<Value> {
        let clip = self.context(query.clip)?;
        let range = bars(&clip, query.first_bar, query.last_bar)?;
        let evidence = ClipRead::capture(&self.song, clip.clip, range.clone())?;
        let total = evidence.notes.len();
        let limit = query.limit.unwrap_or(max_notes).clamp(1, max_notes);
        let notes = evidence
            .notes
            .iter()
            .skip(query.offset)
            .take(limit)
            .copied()
            .collect::<Vec<_>>();
        let next = query.offset.saturating_add(notes.len());
        let reference = self.register_read(original, ReadEvidence::Clip(evidence));
        let (source, revision) = if reference.is_some() {
            ("original", original.revision)
        } else {
            ("candidate", clip.revision)
        };
        Ok(json!({"clip": clip.clip, "agent_locked": clip.agent_locked, "start": range.start,
            "end": range.end, "total": total, "notes": notes, "next_offset": (next < total).then_some(next),
            "step_grid":self.song.clip(clip.clip).and_then(|(_,c)|self.song.pattern(c).step_grid.as_ref().map(|b|&b.grid)),
            "source": source, "revision": revision, "evidence_ref": reference}))
    }

    // 只核对本次调音涉及的来源轨。挑伸缩和移调幅度最大的字，给出可重放的短窗。
    fn tuning_check(&self, clips: &[u32], reply: &mut Value) {
        let timing = self.song.timing();
        let mut best = None;
        let mut strongest = f64::NEG_INFINITY;
        let end = self.anchor.as_ref().map_or(self.song.end(), |r| r.end.min(self.song.end()));
        for &id in clips {
            let Some((track, clip)) = self.song.audio_clip(id) else { continue; };
            if clip.unprocessed() && clip.stretch_ticks.is_none() && clip.warp.is_empty() { continue; }
            let ratio = clip.stretch_ticks.map_or(1., |cycle| {
                let start = timing.frame(clip.start, clip.sample_rate);
                (timing.frame(clip.start.saturating_add(cycle), clip.sample_rate) - start) as f64 / clip.frames as f64
            });
            let (peak, frame) = tuning_peak(clip, &timing);
            let deviation = ratio.log2().abs() + peak as f64 / 1200.;
            if deviation <= strongest { continue; }
            strongest = deviation;
            // 峰值帧属于覆盖它的 tick，不能上取整到下一小节。
            let tick = clip.tick_for_playback_frame(frame + 1, &timing).saturating_sub(1).max(clip.start);
            // 短句尽量包含字头和字尾，不能只听到峰值所在的最后一个小节。
            let begin = timing.bar_at(clip.start);
            let finish = timing.bar_at(clip.start.saturating_add(clip.length(&timing) as u32).saturating_sub(1));
            let first = if finish < begin + 4
                && timing.seconds(timing.before_bar(finish+1).min(end)) - timing.seconds(timing.before_bar(begin)) <= 8.
            { begin } else { timing.bar_at(tick) };
            let mut last = first;
            let start = timing.before_bar(first);
            while last < first+3 && timing.before_bar(last+1) < end &&
                timing.before_bar(last+2).min(self.song.end()) <= end &&
                timing.seconds(timing.before_bar(last+2).min(end)) - timing.seconds(start) <= 8. {
                last+=1;
            }
            let duration = timing.seconds(timing.before_bar(last+1).min(end)) - timing.seconds(start);
            best = Some((track.id, clip, ratio, peak, first, last, duration));
        }
        if let Some((track, clip, ratio, peak, first, last, duration)) = best {
            let window = timing.bars(first,last);
            let master_allowed = self.write_scope.as_ref().is_none_or(|s|
                s.track.is_none() && s.clip.is_none() && s.notes.is_empty());
            let has_accompaniment = master_allowed && self.song.has_accompaniment(track, window.start..window.end.min(end));
            let unit = timing.frame_units() as f64 * clip.sample_rate as f64;
            let start = timing.seconds(window.start);
            reply["tuning_check"] = json!({"track":track,"clip":clip.id,"stretch_ratio":ratio,
                "clip_start_s":clip.clock_start(&timing) as f64 / unit - start,
                "clip_end_s":clip.clock_end(&timing) as f64 / unit - start,
                "fade_in_ms":clip.fade_in_ms,"fade_out_ms":clip.fade_out_ms,
                "preserve_formants":clip.tuning.preserve_formants,"formant_cents":clip.tuning.formant_cents,
                "peak_shift_cents":peak,"first_bar":first,"last_bar":last,"duration_s":duration,
                "has_accompaniment":has_accompaniment});
        }
    }

    // 仅由本轮已核验听评的制作会话调用，不对通用工具入口开放。
    pub(super) fn revise_tuning(&mut self, wb: &Workbench, revision: &TuningRevision,
        stamp: String, window: Range<u32>) -> Result<Value> {
        ensure(self.first_comparison.is_none() && self.alternatives.is_empty() && !self.groups.is_empty(),
            "已有对照或缺少调音首稿")?;
        let mut draft = json!({});
        self.tuning_check(&[revision.clip], &mut draft);
        let check = &draft["tuning_check"];
        let clip = self.song.audio_clip(revision.clip).ok_or("调音目标已变化")?.1;
        let operation = revision.adjust(clip, check)?;
        let prior = self.groups.last().unwrap().id;
        let mut reply = self.dispatch(wb, "propose_audio_plan", json!({"lanes":[{
            "title":format!("复核调音片段 #{} · {:.3} 秒", revision.clip, revision.at_s),
            "track":check["track"], "operations":[operation]
        }]}))?;
        // 单一片段的一项 edit 只生成一个组，停用原调音时同步停用返工。
        let group = self.groups.last_mut().unwrap();
        if !group.depends_on.contains(&prior) { group.depends_on.push(prior); }
        group.rationale = revision.reason.clone();
        group.bind_listening(stamp, window);
        self.tuning_check(&[revision.clip], &mut reply);
        Ok(reply)
    }

    pub(super) fn start_mix(&mut self, wb: &Workbench, name: &str, mut args: Value) -> Result<super::workbench::MixJob> {
        if name == "analyze_mix" {
            let request = read(args)?;
            let (song, _) = self.mix_projection(wb, request)?;
            return super::workbench::MixJob::start(wb, song.into_owned(), vec![request], None, None, Default::default());
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Window { first_bar: u32, last_bar: u32 }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Query {
            tracks: Vec<u32>, first_bar: u32, last_bar: u32,
            #[serde(default)]
            check_windows: Vec<Window>,
            #[serde(default)]
            restore_backing: bool,
            lead:Option<u32>,
            max_boost_db:Option<u32>,
        }
        let reads = proposal_reads(wb, &mut args)?;
        let Query { tracks, first_bar, last_bar, check_windows, restore_backing, lead, max_boost_db } = read(args)?;
        ensure(self.base.revision == wb.project.revision && self.alternatives.is_empty(),
            "请刷新后在单一候选上校准")?;
        ensure(self.write_scope.is_none() && self.section.is_none(), "OUT_OF_SCOPE：整轨校准需在整个工程中操作")?;
        ensure((1..=8).contains(&tracks.len()), "请指定 1–8 条校准轨道")?;
        ensure(!self.song.tracks.iter().any(|t| t.mix.solo), "请先关闭独奏")?;
        for (i, &id) in tracks.iter().enumerate() {
            ensure(!tracks[..i].contains(&id), "轨道重复")?;
            let t = self.song.tracks.iter().find(|t| t.id == id).ok_or("未找到目标轨道")?;
            ensure(t.kind != super::song::TrackKind::Bus && t.frozen.is_none() && !t.mix.muted,
                "请选择未冻结、未静音的来源轨")?;
            ensure(!t.mix_automation.iter().any(|l| matches!(l.target, ParamTarget::Volume | ParamTarget::Mute)),
                "轨道已有音量或静音自动化")?;
            ensure(!self.song.creative_rules.iter().any(|r| r.track == id && r.hold_mix)
                && !t.clips.iter().any(|c| self.song.clip_agent_locked(c.id))
                && !t.audio_clips.iter().any(|c| self.song.clip_agent_locked(c.id)), "轨道混音或片段受保护")?;
        }
        wb.group_limits.check(&self.groups, 1, [tracks.len(), 0])?;
        let request = MixAnalysisRequest {
            first_bar, last_bar, track: None, output: analysis::MixOutput::Measurement,
            source: if self.groups.is_empty() { ExcerptSource::Original } else { ExcerptSource::Candidate },
        };
        let mut windows = vec![request];
        windows.extend(check_windows.into_iter().map(|Window { first_bar, last_bar }|
            MixAnalysisRequest { first_bar, last_bar, ..request }));
        ensure(lead.is_none_or(|id|tracks.contains(&id)),"临时主奏须在本次校准轨道内")?;
        ensure(max_boost_db.is_none_or(|db|db<=18),"单轨提升上限为 0–18 dB")?;
        let plan = analysis::Calibration { tracks, restore_backing, lead, max_boost_db };
        let mut job = super::workbench::MixJob::start(wb, self.song.clone(), windows, None, None, plan)?;
        job.reads = reads;
        Ok(job)
    }

    pub(super) fn finish_mix(&mut self, wb: &Workbench, job: &super::workbench::MixJob, mut data: Value) -> Result<Value> {
        if job.plan.tracks.is_empty() { return Ok(self.with_calls_left(data)); }
        let rows = data["tracks"].as_array_mut().ok_or("缺少分轨测量")?;
        let count = job.plan.tracks.len();
        ensure(rows.len() == count, "分轨数不一致")?;
        let mut changes = Vec::new();
        let mut automated = 0;
        for (&track, row) in job.plan.tracks.iter().zip(rows) {
            let target = self.song.tracks.iter().find(|t| t.id == track).ok_or("目标轨道已变化")?;
            let mut mix = target.mix;
            ensure(row["track"] == track && row["before_db"] == mix.db, "校准来源已变化")?;
            let db = serde_json::from_value::<i32>(row["db"].clone())?;
            if db != mix.db {
                mix.db = db;
                changes.push(Change::Mix { track, mix });
            }
            if let Some(points) = row.as_object_mut().and_then(|v| v.remove("volume_points")) {
                ensure(job.plan.restore_backing && analysis::is_backing(job.plan.role(target)), "未授权伴奏音量自动化")?;
                let points: Vec<AutomationPoint> = read(points)?;
                row["automation_points"] = json!(points.len());
                changes.push(ParamRef { track, target: ParamTarget::Volume }.change(points));
                automated += 1;
            }
        }
        if changes.is_empty() { return Ok(data); }
        let range = job.windows[0].range(&self.song)?;
        let spans = job.windows.iter().map(|w| w.range(&self.song).map(|r| self.song.bar_span(r)))
            .collect::<Result<Vec<_>>>()?.join("、");
        let mut group = Workbench::build_group(&self.song, PlannedGroup {
            title: if automated > 0 { "校准分轨响度与伴奏音量自动化" } else { "校准分轨响度" }.into(),
            rationale: format!("测量{spans}，按 {count} 条分轨调整整轨推子。{}首窗主输出 {:.1} LUFS，所测窗口最高真峰值 {:.1} dBTP。",
                if automated > 0 { format!("{automated} 条伴奏轨在测量窗内自动回升，窗外恢复基值。") } else { String::new() },
                data["after_lufs"].as_f64().ok_or("缺少响度")?,
                data["max_true_peak_dbtp"].as_f64().ok_or("缺少真峰值")?),
            depends_on: self.groups.iter().filter(|g| g.enabled).map(|g| g.id).collect(),
            changes,
        }, self.groups.len() as u32 + 1)?;
        group.set_calibration(range, &self.song, job.measured_stamp.clone().ok_or("缺少校准测量指纹")?);
        if automated > 0 {
            group.calibration_windows = job.windows.iter().map(|w| w.range(&self.song)).collect::<Result<_>>()?;
        }
        group.read_evidence.extend(job.reads.iter().cloned().map(ReadEvidence::Resource));
        wb.group_limits.check(&self.groups, 1, group.cost())?;
        Workbench::append_built_group(&mut self.song, &mut self.groups, group)?;
        Ok(data)
    }

    pub(super) fn count_call(&mut self) -> Result<()> {
        self.calls = self.calls.saturating_add(1);
        ensure(self.calls <= super::tool_contract::TOOL_CALLS, "本轮已达到 24 次工具调用")
    }

    pub(super) fn call(&mut self, workbench: &Workbench, name: &str, args: Value) -> Result<Value> {
        self.count_call()?;
        self.dispatch(workbench, name, args)
    }

    pub(super) fn start_transcription(&mut self, wb: &Workbench, args: Value) -> Result<QueryJob> {
        self.refresh_read_view(wb);
        ensure(self.base.revision == wb.project.revision, "工程已变化，请重新读取")?;
        QueryJob::start(wb, &self.song, read(args)?)
    }

    pub(super) fn poll_transcription(&self, wb: &Workbench, job: &QueryJob) -> Option<Result<Value>> {
        if self.base.revision != wb.project.revision {
            return Some(Err(super::tool_contract::fault("STALE_CONTEXT", "snapshot", "转录期间工程已变化，请重新分析")));
        }
        Some(job.poll(wb, &self.song)?.map(|reply| self.with_calls_left(reply)))
    }

    pub(super) fn with_calls_left(&self, mut reply: Value) -> Value {
        if let Some(object) = reply.as_object_mut() {
            object.insert("tool_calls_left".into(), json!(super::tool_contract::TOOL_CALLS.saturating_sub(self.calls)));
        }
        reply
    }

    pub(super) fn dispatch(&mut self, workbench: &Workbench, name: &str, args: Value) -> Result<Value> {
        if name=="propose_music_script" {return self.propose_script(workbench,args);}
        if self.section.is_some()
            && (name.starts_with("propose_")
                && !matches!(
                    name,
                    "propose_section_arrangement"
                        | "propose_audio_transcription"
                        | "propose_reconstruction"
                        | "propose_sections_arrangement"
                        | "propose_drum_fill"
                        | "propose_bass_transition"
                        | "propose_voice_leading"
                        | "propose_mix_gain"
                        | "propose_track_instrument"
                        | "propose_midi_cc"
                        | "propose_mix_automation"
                        | "propose_plugin_parameter"
                        | "propose_project_memory"
                        | "propose_personal_preset"
                )
                || name == "generate_accompaniment")
        {
            return Err("在曲式段落中使用段落编曲工具，按声部选择伴奏".into());
        }
        let before = (self.groups.len(), self.alternatives.len());
        let mut reply = self.execute(workbench, name, args)?;
        reply = self.with_calls_left(reply);
        if before != (self.groups.len(), self.alternatives.len()) {
            reply["lint"] = self.lint(workbench, false, None, None, None)
                .unwrap_or_else(|error| json!({"unavailable":error.to_string()}));
        }
        Ok(reply)
    }

    fn execute(&mut self, workbench: &Workbench, name: &str, mut args: Value) -> Result<Value> {
        if name == "inspect_arrangement" {
            let query = read::<super::arrangement_review::Query>(args)?;
            let song = match query.source {
                ExcerptSource::Original => &workbench.project,
                ExcerptSource::Candidate => self.staged_song().ok_or("没有暂存方案")?,
            };
            return super::arrangement_review::inspect(song, query);
        }
        if name=="plan_listening" {return self.plan_listening(args);}
        if name=="plan_render_queue" {return read::<super::render::RenderPlan>(args)?.inspect(&self.song);}
        if name=="match_media_timing" {return read::<super::media_library::MatchTiming>(args)?.inspect(&self.song);}
        if name == "inspect_music_blocks" {
            return read::<super::resource::MusicBlocks>(args)?.read(&workbench.project);
        }
        if name == "inspect_resources" {
            return super::resource::capture(workbench, serde_json::from_value(args["scopes"].clone())?);
        }
        if name=="list_personal_presets" {return super::personal::search(workbench,read(args)?);}
        if name=="propose_personal_preset" {
            ensure(workbench.project.revision==self.base.revision,"工程已变化，请重新读取")?;
            return super::personal::propose(workbench,&self.song,read(args)?);
        }
        if !(name.starts_with("propose_") || matches!(name, "generate_accompaniment" | "refine_mix_gain")) {
            return self.execute_inner(workbench, name, args);
        }
        let input=super::tool_contract::cost(name,&args,0);
        workbench.group_limits.check(&self.groups,1,input)?;
        let reads = proposal_reads(workbench, &mut args)?;
        let tone = if matches!(name, "propose_track_instrument" | "propose_plugin_parameter") && !args["tone_evidence"].is_null() {
            let token = args["tone_evidence"].as_str().ok_or("请原样传入 tone_evidence")?;
            Some(super::tone::Evidence::parse(workbench, &args, token)?)
        } else { None };
        let scope = self.write_scope.clone();
        // 同时覆盖直接提案、批量组、衍生变奏和多方案。失败仅撤销本次工具调用。
        let prior = self.song.clone();
        let count = self.groups.len();
        let alternatives = self.alternatives.clone();
        let bind = |group: &mut CandidateGroup| -> Result<()> {
            if let Some(scope)=&scope {group.write_scope = Some(scope.clone());}
            group.read_evidence.extend(reads.iter().cloned().map(ReadEvidence::Resource));
            group.check_initial_scope(&prior)
        };
        let result = self.execute_inner(workbench, name, args).and_then(|reply| {
            let added=&mut self.groups[count..];
            super::tool_contract::budget("batch_groups",0,added.len(),workbench.group_limits.batch)?;
            for (i,group) in added.iter_mut().enumerate() {
                bind(group)?;
                if tone.is_some() { group.tone = tone.clone(); }
                group.charge(if i==0 {input} else {[0,0]});
            }
            workbench.group_limits.check(&self.groups,0,[0,0])?;
            for (_, variant) in &mut self.alternatives {
                for group in &mut variant.groups { bind(group)?; }
                if let Some(group)=variant.groups.first_mut(){group.charge(input);}
                super::tool_contract::budget("batch_groups",0,variant.groups.len(),workbench.group_limits.batch)?;
                workbench.group_limits.check(&variant.groups,0,[0,0])?;
            }
            Ok(reply)
        });
        if result.is_err() {
            self.groups.truncate(count);
            self.song = prior;
            self.alternatives = alternatives;
        }
        result
    }

    fn execute_inner(&mut self, workbench: &Workbench, name: &str, args: Value) -> Result<Value> {
        match name {
            "time_map" => {
                self.refresh_read_view(workbench);
                self.song.timing().query(read(args)?)
            }
            "inspect_song_overview" => {
                let query: OverviewQuery = read(args)?;
                self.refresh_read_view(workbench);
                query.page(&self.song)
            }
            "inspect_routing" => {
                self.refresh_read_view(workbench);
                let mut routing = self.song.routing_view();
                let mut ports = Vec::new();
                for track in &self.song.tracks {
                    for effect in &track.effects {
                        if matches!(effect.source, EffectSource::Vst3 { .. }) {
                            if let Ok(info) = workbench.engine.plugin_info(track.id, effect.id) {
                                ports.push(json!({"track":track.id,"effect_id":effect.id,"inputs":info["inputs"]}));
                            }
                        }
                    }
                }
                for (slot, _, _) in self.song.master_vst3_slots() {
                    if let Ok(info) = workbench.engine.plugin_info(0, slot) {
                        ports.push(json!({"track":0,"effect_id":slot,"inputs":info["inputs"]}));
                    }
                }
                routing["vst3_inputs"] = json!(ports);
                routing["vst3_effects"] = json!(workbench.engine.vst3_effects());
                Ok(routing)
            }
            "list_surge_patches" => super::surge::list(read(args)?),
            "list_instruments" => instrument::catalog(&workbench.engine),
            "propose_track_instrument" => {
                let input: InstrumentChoice = read(args)?;
                let track = self.song.tracks.iter().find(|track| track.id == input.track).ok_or("未找到目标轨道")?;
                if let Some(clip) = self.clip {
                    ensure(track.clips.iter().any(|item| item.id == clip), "请选择当前片段所在轨道")?;
                } else if let Some(anchor) = &self.anchor {
                    ensure(track.clips.iter().any(|clip| clip.start < anchor.end && clip.start + self.song.pattern(clip).length > anchor.start),
                        "目标轨道在选区内没有片段")?;
                }
                let mut unique = std::collections::BTreeSet::new();
                ensure(input.macros.iter().all(|value| unique.insert(value.id)), "同一个宏只能设置一次")?;
                let key = input.instrument.trim();
                if input.slice.is_some() || input.slices.is_some() {
                    ensure(key=="builtin:drums/custom" && input.sample.is_none() && !input.auto_map && input.macros.is_empty(),
                        "请单独切分已有自定义采样轨的鼓垫")?;
                    let batch = input.slices.is_some();
                    ensure(!batch || input.slice.is_none(), "请在 slice 和 slices 中选择一种切片方式")?;
                    let mut target = track.clone();
                    let slices = input.slices.unwrap_or_else(|| input.slice.into_iter().collect());
                    let mapped = sequencer::slice_pads(workbench, &mut target, slices)?;
                    let mut reply = self.note_group("切片到采样矩阵", input.rationale,
                        vec![Change::LoadPads { track: input.track, pads: target.drum_pads.into_iter().collect() }],input.depends_on)?;
                    if batch {
                        reply["slices"] = json!(mapped);
                    } else {
                        reply["cuts"] = json!(mapped[0].cuts);
                        reply["keys"] = json!(mapped[0].keys);
                    }
                    return Ok(reply);
                }
                if input.auto_map {
                    ensure(self.assist!="off" && key=="builtin:drums/custom" && input.sample.is_none() && input.macros.is_empty(),
                        "请开启听音辅助，单独为自定义采样轨按根音映射")?;
                    return self.note_group("按根音映射采样",input.rationale,workbench.map_samples(track)?,input.depends_on);
                }
                if key.starts_with("personal:"){
                    ensure(track.frozen.is_none() && input.sample.is_none() && input.macros.is_empty(),"请在未冻结轨单独载入个人音色，再调整参数")?;
                    let (name,changes)=super::personal::load(workbench,input.track,key)?;
                    return self.note_group(&format!("载入个人音色 · {name}"),input.rationale,changes,input.depends_on);
                }
                if let Some(edit)=input.sample {
                    ensure(key=="builtin:drums/custom" && input.macros.is_empty(),"采样编辑仅用于已有自定义采样轨，不与宏混用")?;
                    let pad=track.drum_pads.get(&edit.key).ok_or("请先载入 WAV 采样")?;
                    let settings=super::drum_pads::SampleSettings{
                        attack_ms:edit.attack_ms.unwrap_or(pad.settings.attack_ms),
                        decay_ms:edit.decay_ms.unwrap_or(pad.settings.decay_ms),
                        sustain:edit.sustain.unwrap_or(pad.settings.sustain),
                        release_ms:edit.release_ms.unwrap_or(pad.settings.release_ms),
                        tune_cents:edit.tune_cents.unwrap_or(pad.settings.tune_cents),
                        round_robin:edit.round_robin.unwrap_or(pad.settings.round_robin),
                        random_cents:edit.random_cents.unwrap_or(pad.settings.random_cents),
                        random_centidb:edit.random_centidb.unwrap_or(pad.settings.random_centidb),
                        loop_crossfade_frames:edit.loop_crossfade_frames.unwrap_or(pad.settings.loop_crossfade_frames),
                        chromatic:edit.chromatic.unwrap_or(pad.settings.chromatic),
                        low_key:edit.low_key.unwrap_or(pad.settings.low_key),
                        high_key:edit.high_key.unwrap_or(pad.settings.high_key),
                        low_velocity:edit.low_velocity.unwrap_or(pad.settings.low_velocity),
                        high_velocity:edit.high_velocity.unwrap_or(pad.settings.high_velocity),
                        mode:edit.mode.unwrap_or(pad.settings.mode),
                        reverse:edit.reverse.unwrap_or(pad.settings.reverse),
                        root:edit.root.or(pad.settings.root),
                        gain_centidb:edit.gain_centidb.unwrap_or(pad.settings.gain_centidb),
                        pan:edit.pan.unwrap_or(pad.settings.pan),
                        polyphony:edit.polyphony.unwrap_or(pad.settings.polyphony),
                        choke:edit.choke.unwrap_or(pad.settings.choke),
                        ..pad.settings
                    };
                    ensure(settings!=pad.settings,"采样参数没有变化")?;
                    let (_,frames)=workbench.sample_info(pad)?;
                    return self.note_group("编辑采样参数",input.rationale,vec![Change::ConfigureSample{track:input.track,key:edit.key,settings,frames}],input.depends_on);
                }
                let builtin = key.starts_with("builtin:") || key.starts_with("surge:");
                let selection = instrument::selection(&workbench.engine, input.track, builtin.then_some(key), (!builtin).then_some(key))?;
                let mut changes = vec![selection];
                changes.extend(input.macros.into_iter().map(|value| Change::SetInstrumentMacro {
                    track: input.track, r#macro: value.id, value: value.value,
                }));
                self.note_group("更换轨道音色", input.rationale, changes, input.depends_on)
            }
            "propose_midi_cc" => {
                let input: MidiCc = read(args)?;
                let target = self.context(input.clip)?;
                ensure(self.clip.is_none_or(|clip| clip == target.clip), "请选择当前 MIDI 片段")?;
                ensure(!target.agent_locked, "该 MIDI 片段已锁定 Agent 编辑")?;
                ensure(input.points.len() <= 128, "每组最多支持 128 个控制点")?;
                let mut range = bars(&target, input.first_bar, input.last_bar)?;
                if let Some(anchor) = &self.anchor {
                    range.start = range.start.max(anchor.start.saturating_sub(target.start));
                    range.end = range.end.min(anchor.end.saturating_sub(target.start));
                }
                ensure(range.start < range.end && input.points.iter().all(|point| range.contains(&point.tick)), "MIDI 控制点超出用户选区")?;
                let title = format!("编辑 {}", input.controller.label());
                self.note_group(&title, input.rationale, vec![Change::ReplaceMidiControlRange {
                    clip: target.clip, controller: input.controller, range, points: input.points,
                }], input.depends_on)
            }
            "find_motif" => Ok(serde_json::to_value(music::find_motif(
                &workbench.project,
                read(args)?,
            )?)?),
            "analyze_section_harmony" => {
                #[derive(Deserialize)]
                struct Target {
                    section: u32,
                }
                let target: Target = read(args)?;
                self.refresh_read_view(workbench);
                let mut report = analyze_section_harmony(&self.song, target.section)?;
                let evidence = ReadEvidence::harmony(&self.song, target.section, &report)?;
                let reference = self.register_read(&workbench.project, evidence);
                report["evidence_ref"] = json!(reference);
                report["source"] = json!(if reference.is_some() {
                    "original"
                } else {
                    "candidate"
                });
                if reference.is_some() {
                    report["revision"] = json!(workbench.project.revision);
                }
                Ok(report)
            }
            "read_clip_notes" => {
                let query = read(args)?;
                self.refresh_read_view(workbench);
                self.note_page(&workbench.project, query, 128)
            }
            "read_clip_notes_batch" => {
                #[derive(Deserialize)]
                struct Batch {
                    ranges: Vec<ReadNotes>,
                }
                let Batch { ranges } = read(args)?;
                ensure((2..=4).contains(&ranges.len()), "请提供 2–4 个音符读取范围")?;
                let additional = ranges.len() as u32 - 1;
                ensure(self.calls + additional <= super::tool_contract::TOOL_CALLS, "本轮已达到 24 次工具调用")?;
                self.calls += additional;
                self.refresh_read_view(workbench);
                let page_limit = 128 / ranges.len();
                let pages = ranges
                    .into_iter()
                    .map(|range| {
                        self.note_page(&workbench.project, range, page_limit)
                            .unwrap_or_else(|error| json!({"error": error.to_string()}))
                    })
                    .collect::<Vec<_>>();
                Ok(json!({"ranges": pages}))
            }
            "analyze_harmony_and_scale" => {
                let args: ReadNotes = read(args)?;
                let clip = ClipContext::performed(&self.song, args.clip.or(self.clip).ok_or("请指定 MIDI 片段")?)?;
                let range = bars(&clip, args.first_bar, args.last_bar)?;
                let bars = (clip.bar_of_offset(range.start)..=clip.bar_of_offset(range.end - 1))
                    .filter_map(|bar| clip.bars(bar, bar));
                Ok(serde_json::to_value(music::analyze(&clip.notes, range, bars))?)
            }
            "analyze_excerpt" | "analyze_rendered_audio" => {
                let args: Analyze = read(args)?;
                let clip = args.clip.or(self.clip).ok_or("请指定 MIDI 片段")?;
                let measure = args.measure_audio || name == "analyze_rendered_audio";
                let report =
                    if args.request.source == ExcerptSource::Candidate && !self.groups.is_empty() {
                        workbench.analyze_staged(
                            &self.song,
                            clip,
                            args.request.first_bar,
                            args.request.last_bar,
                            measure,
                        )?
                    } else {
                        ensure(
                            workbench.project.revision == self.base.revision,
                            "工程已修改，请重新发送分析请求",
                        )?;
                        workbench.analyze_excerpt(clip, args.request, measure)?
                    };
                Ok(serde_json::to_value(report)?)
            }
            "search_audio" => {
                ensure(self.assist != "off", "请先开启听音辅助")?;
                self.refresh_read_view(workbench);
                read::<super::audio_index::Query>(args)?.search(workbench,&self.song,false)
            }
            "analyze_audio_clip" => {
                #[derive(Deserialize)]
                struct Query { clip: u32 }
                let args: Query = read(args)?;
                self.refresh_read_view(workbench);
                Ok(serde_json::to_value(analysis::analyze_audio_clip(workbench, &self.song, args.clip)?)?)
            }
            "compare_reference" => {
                #[derive(Deserialize)]
                struct Query { clip: u32, #[serde(flatten)] request: MixAnalysisRequest }
                let args: Query = read(args)?;
                ensure(workbench.project.revision == self.base.revision, "工程已修改，请重新发送分析请求")?;
                let projection;
                let song = if args.request.source == ExcerptSource::Original { &self.base } else {
                    ensure(!self.groups.is_empty() && self.alternatives.is_empty(), "请指定含单个已暂存版本的候选")?;
                    projection = workbench.candidate_preview(&Candidate { groups: self.groups.clone() })?;
                    &projection
                };
                Ok(serde_json::to_value(analysis::compare_reference(workbench, song, args.clip, args.request)?)?)
            }
            "propose_audio_plan" => {
                ensure(self.alternatives.is_empty() && self.section.is_none(),"请先完成多方案或段落审查")?;
                let plan:AudioPlan = read(args)?;
                let first=self.song.next_id;
                let mut parts=Vec::new();
                let mut changed = Vec::new();
                for mut group in plan.compile(&self.song,workbench.group_limits.batch)? {
                    changed.extend(group.changes.iter().filter_map(|c| match c {
                        Change::SetAudioStretch {clip,..} | Change::SetAudioWarp {clip,..} => Some(*clip),
                        _ => None,
                    }));
                    let start=self.song.next_id;
                    if !parts.is_empty(){ group.depends_on.push(self.groups.len() as u32); }
                    let n=group.changes.len();
                    Workbench::append_group(&mut self.song,&mut self.groups,group)?;
                    parts.push(json!({"group":self.groups.len(),"commands":n,"created_ids":(start..self.song.next_id).collect::<Vec<_>>()}));
                }
                self.base.check_pitch_budget(&self.song)?;
                let tracks:Vec<_>=self.song.tracks.iter().filter(|t|t.id>=first).map(|t|t.id).collect();
                let clips:Vec<_>=self.song.tracks.iter().flat_map(|t|t.audio_clips.iter()).filter(|c|c.id>=first).map(|c|c.id).collect();
                let mut reply=json!({"preview_only":true,"group":self.groups.len(),"review_groups":parts,"tracks":tracks,"clips":clips});
                changed.extend(clips);
                self.tuning_check(&changed,&mut reply);
                Ok(reply)
            }
            "propose_audio_stretch" => {
                #[derive(Deserialize)]
                struct Request { clip: u32, beats: Option<f64>, source_bpm: Option<f64>, semitones: Option<i32>, tuning: Option<super::song::AudioTuning>, rationale: String }
                let args: Request = read(args)?;
                let (_, clip) = self.song.audio_clip(args.clip).ok_or("未找到音频片段")?;
                let timing = self.song.timing();
                self.check_span(clip.start, clip.length(&timing) as u32)?;
                ensure(self.clip.is_none() && self.selected_notes.is_empty(), "请选全曲或音频所在时间范围")?;
                ensure(clip.loop_ticks.is_none(), "请先选择未循环的音频片段")?;
                let beats = match (args.beats, args.source_bpm) {
                    (Some(beats), None) => beats,
                    (None, Some(bpm)) if (20.0..=400.0).contains(&bpm) => clip.frames as f64 * bpm / (60.0 * f64::from(clip.sample_rate)),
                    _ => return Err("请提供拍数或 20–400 BPM 的源速度之一".into()),
                };
                let ticks = (beats * f64::from(crate::project::TICKS_PER_BEAT)).round();
                ensure((1.0..=f64::from(timing.end_tick() - clip.start)).contains(&ticks), "拉伸超出时间轴")?;
                self.check_span(clip.start, ticks as u32)?;
                let mut reply = self.group(PlannedGroup { title: "音频片段跟速".into(), rationale: args.rationale,
                    depends_on: Vec::new(), changes: vec![Change::SetAudioStretch { clip: args.clip, ticks: Some(ticks as u32),
                        semitones: args.semitones, tuning: args.tuning }] })?;
                self.tuning_check(&[args.clip], &mut reply);
                Ok(reply)
            }
            "check_audio_hypotheses" => {
                let check:super::transcription::Check=read(args)?;
                check.analyze(workbench,&self.song,if self.auto_assist {"auto"} else {self.assist})
            }
            "analyze_transcription" => {
                let query:super::transcription::Query=read(args)?;
                query.analyze(workbench,&self.song, self.assist, self.auto_assist)
            }
            "match_timbre" => {
                ensure(workbench.project.revision==self.base.revision,"工程已修改，请重新选取参考")?;
                super::tone::run(workbench,read(args)?,self.staged_song())
            }
            "compare_transcription" => {
                ensure(workbench.project.revision==self.base.revision,"工程已修改，请重新核对")?;
                let q:super::transcription::Compare=read(args)?;
                if let Some(song)=self.staged_song(){
                    let mut report = super::transcription::compare_staged(workbench,q,song)?;
                    if report["staged"] == true {
                        // 仅复用同一首稿、参考片段、时间范围和目标轨的测量。
                        let key = ["revision", "clip", "track", "start", "end"];
                        if let Some((count, first)) = &self.first_comparison {
                            if key.iter().all(|&k| first[k] == report[k]) && *count < self.groups.len() {
                                report["first_pass"] = first.clone();
                            }
                        } else {
                            let mut view = json!({"summary":report["summary"],"bars":report["bars"]});
                            for k in key { view[k] = report[k].clone(); }
                            self.first_comparison = Some((self.groups.len(), view));
                            report["first_saved"] = json!(true);
                        }
                    }
                    Ok(report)
                }else{
                    super::transcription::compare_project(workbench,q)
                }
            }
            "verify_transcription" => {
                let request:super::transcription::Verify=read(args)?;
                request.compare(workbench,&Candidate{groups:self.groups.clone()})
            }
            "propose_reconstruction" | "propose_audio_transcription" => {
                ensure(self.clip.is_none() && self.selected_notes.is_empty() && self.alternatives.is_empty(), "请选全曲或音频所在时间范围")?;
                let reconstruction = name == "propose_reconstruction";
                let groups = if reconstruction {
                    read::<Reconstruction>(args)?.build(workbench, &self.song)?.groups
                } else {
                    read::<AudioProposal>(args)?.groups(workbench, &self.song)?
                };
                let mut rows = Vec::new();
                let mut total = 0;
                for group in groups {
                    self.check_span(group.clip_start, group.range().len() as u32)?;
                    total += group.edits.len();
                    let mut row = super::transcription::summary(&group);
                    let start = self.song.next_id;
                    Workbench::append_built_group(&mut self.song, &mut self.groups, group)?;
                    let (track, clip) = self.song.tracks.iter().find_map(|track| track.clips.iter()
                        .find(|clip| clip.id >= start).map(|clip| (track,clip))).ok_or("转录片段缺失")?;
                    let controls = &self.song.pattern(clip).midi_controls;
                    row["track"] = json!(track.id);
                    row["clip"] = json!(clip.id);
                    row["group"] = json!(self.groups.len());
                    row["control_points"] = json!(controls.len());
                    row["pedal_points"] = json!(controls.iter().filter(|e|e.controller==super::song::MidiController::Cc(64)).count());
                    if row["performance"]["bend"] == true && !controls.iter().any(|e|e.controller==super::song::MidiController::PitchBend) {
                        row["bend_skipped"] = json!("无可用的稳定单音偏移证据，未生成弯音");
                    }
                    row["instrument"] = json!(super::instrument::track_profile(track).map(|p| p.id));
                    rows.push(row);
                }
                let mut reply = rows.first().ok_or("缺少转录声部")?.clone();
                if reconstruction {
                    reply = json!({"track":reply["track"],"clip":reply["clip"],"group":reply["group"]});
                }
                if reconstruction || rows.len()>1 {
                    reply["transcribed_notes"] = json!(total);
                    for key in ["control_points","pedal_points"] {
                        reply[key] = json!(rows.iter().filter_map(|row| row[key].as_u64()).sum::<u64>());
                    }
                    reply["review_groups"] = Value::Array(rows);
                }
                reply["preview_only"] = json!(true);
                Ok(reply)
            }
            "propose_project_memory" => {
                #[derive(Deserialize)]
                struct Preference { text: String, quote: String }
                let preference: Preference = read(args)?;
                let text = preference.text.trim();
                let quote = preference.quote.trim();
                ensure(!text.starts_with("听辨 · "), "分段听辨请引用本轮音频证据，使用 propose_listening_memory")?;
                ensure(!text.is_empty() && text.chars().count() <= 512, "请将单条工程偏好整理在 512 字内")?;
                ensure(!quote.is_empty() && self.user_text.iter().any(|message| message.contains(quote)),
                    "请引用本次制作指令或提问回答中的用户原话")?;
                if self.song.memory.iter().any(|item| item.trim() == text) {
                    return Ok(json!({"already_recorded":true}));
                }
                let plan = |song: &Song, groups: &[CandidateGroup]| {
                    let mut memory = song.memory.clone();
                    memory.push(text.to_owned());
                    PlannedGroup {
                        title: "记入工程偏好".into(), rationale: format!("用户原话：{}", quote.chars().take(380).collect::<String>()),
                        depends_on: groups.iter().filter(|group| group.is_memory_suggestion()).map(|group| group.id).collect(),
                        changes: vec![Change::SetMemory { key_signature: song.key_signature.clone(), memory }],
                    }
                };
                if self.alternatives.is_empty() {
                    return self.group(plan(&self.song, &self.groups));
                }
                ensure(workbench.project.revision == self.base.revision, "工程已修改，请重新生成候选")?;
                let mut alternatives = self.alternatives.clone();
                for (_, candidate) in &mut alternatives {
                    let mut projected = workbench.candidate_preview(candidate)?;
                    if projected.memory.iter().any(|item| item.trim() == text) { continue; }
                    let proposal = plan(&projected, &candidate.groups);
                    Workbench::append_group(&mut projected, &mut candidate.groups, proposal)?;
                }
                self.alternatives = alternatives;
                Ok(json!({"variants":self.alternatives.len(), "preview_only":true}))
            }
            "lint_candidate" => {
                #[derive(Deserialize)]
                struct Query { variant: Option<usize>, measure_audio: Option<bool>, first_bar: Option<u32>, last_bar: Option<u32> }
                let args: Query = read(args)?;
                self.lint(workbench, args.measure_audio.unwrap_or(false), args.variant, args.first_bar, args.last_bar)
            }
            "analyze_mix" => {
                let request = read(args)?;
                let (song, _) = self.mix_projection(workbench, request)?;
                Ok(serde_json::to_value(measure_mix(
                    workbench, &song, request,
                )?)?)
            }
            "propose_studio_pass" => {
                ensure(self.groups.is_empty() && self.alternatives.is_empty() && self.write_scope.is_none()
                    && self.section.is_none() && self.base.revision==workbench.project.revision,
                    "请在当前整个工程中单独生成制作方案")?;
                let pass:super::production::Pass=read(args)?;
                let (plans,report)=pass.build(workbench)?;
                self.alternatives=plans;
                Ok(report)
            }
            "propose_mix_gain" => self.propose_mix_gain(workbench, read(args)?),
            "refine_mix_gain" => self.refine_mix_gain(workbench, read(args)?),
            "propose_range_edit" => {
                let input: RangeProposal = read(args)?;
                ensure(self.clip.is_none() && self.section.is_none() && self.anchor.is_none()
                    && self.selected_notes.is_empty() && self.write_scope.is_none(), "区间联动需要整曲编辑授权")?;
                self.note_group(&input.title, input.rationale, vec![Change::EditRange { edit: input.edit }],input.depends_on)
            }
            "propose_step_grid" => {
                let input: GridProposal = read(args)?;
                let clip = self.context(Some(input.clip))?;
                ensure(self.selected_notes.is_empty() && self.clip.is_none_or(|id| id==input.clip)
                    && !clip.agent_locked, "请授权整个未锁定的步进片段")?;
                self.check_span(clip.start, clip.length)?;
                let mut reply = self.note_group(&input.title, input.rationale,
                    vec![Change::SetStepGrid { clip:input.clip, grid:input.grid }],input.depends_on)?;
                let pattern = self.song.pattern(self.song.clip(input.clip).ok_or("找不到步进片段")?.1);
                let binding = pattern.step_grid.as_ref().ok_or("步进网格未写入")?;
                reply["clip"] = json!(input.clip);
                reply["generated"] = json!(binding.ids.iter().filter(|&&id| id!=0).count());
                reply["preserved"] = json!(binding.ids.iter().filter(|&&id| id==0).count());
                Ok(reply)
            }
            "propose_note_batch" => {
                let args: NoteBatch = read(args)?;
                let clip = self.context(args.clip)?;
                let to_change = |edit| -> Result<Change> {
                    let change = match edit {
                        Edit::Insert { mut note } => {
                            note.id = 0;
                            self.check_note(&clip, note)?;
                            Change::InsertNote {
                                clip: clip.clip,
                                note,
                            }
                        }
                        Edit::Delete { id } => {
                            let note = find_note(&clip, id)?;
                            self.check_note(&clip, note)?;
                            Change::DeleteNote {
                                clip: clip.clip,
                                note,
                            }
                        }
                        Edit::Edit {
                            id,
                            pitch,
                            start,
                            length,
                            velocity,
                        } => {
                            let before = find_note(&clip, id)?;
                            let after = Note {
                                id,
                                pitch: pitch.unwrap_or(before.pitch),
                                start: start.unwrap_or(before.start),
                                length: length.unwrap_or(before.length),
                                velocity: velocity.unwrap_or(before.velocity),
                            };
                            self.check_note(&clip, before)?;
                            self.check_note(&clip, after)?;
                            Change::EditNote(NoteEdit {
                                clip: clip.clip,
                                before,
                                after,
                            })
                        }
                    };
                    Ok(change)
                };
                let changes = args.operations.into_iter().enumerate()
                    .map(|(index, edit)| indexed(index, read::<Edit>(edit).and_then(&to_change)))
                    .collect::<Result<Vec<_>>>()?;
                let evidence = self.note_evidence(
                    &workbench.project,
                    &args.evidence_refs,
                    clip.clip,
                    &changes,
                )?;
                let reply =
                    self.note_group(&args.title, args.rationale, changes, args.depends_on)?;
                self.groups
                    .last_mut()
                    .expect("刚已暂存改动组")
                    .read_evidence = evidence;
                Ok(reply)
            }
            "propose_melody_variation" | "propose_rhythm_variation" => {
                ensure(self.alternatives.is_empty(), "替代方案已建立，请结束这一轮")?;
                let variation = if name == "propose_melody_variation" {
                    Variation::Melody(read(
                        args.get("steps").cloned().ok_or("请指定移动的音级数")?,
                    )?)
                } else {
                    Variation::Offbeat
                };
                let mut plan: VariationSelection = read(args)?;
                let clip = self.context(plan.clip)?;
                if !self.selected_notes.is_empty() {
                    ensure(self.clip == Some(clip.clip), "请对用户选中的音符变奏")?;
                    if plan.note_ids.is_none() {
                        plan.note_ids = Some(self.selected_notes.clone());
                    }
                }
                let group = plan.group(&self.song, &clip, variation, self.anchor.as_ref())?;
                ensure(
                    self.anchor.as_ref().is_none_or(|anchor| {
                        let range = group.range();
                        anchor.start <= range.start && range.end <= anchor.end
                    }),
                    "变奏超出用户的时间选区",
                )?;
                for edit in &group.edits {
                    if let Some(before) = edit.before {
                        self.check_note(&clip, before)?;
                    }
                    self.check_note(&clip, edit.after)?;
                }
                let rationale = group.rationale.clone();
                Workbench::append_built_group(&mut self.song, &mut self.groups, group)?;
                Ok(
                    json!({"group": self.groups.len(), "rationale": rationale, "preview_only": true}),
                )
            }
            "propose_midi_transform" => {
                let args: Transform = read(args)?;
                let clip = self.context(args.range.clip)?;
                let range = bars(&clip, args.range.first_bar, args.range.last_bar)?;
                let selected_only = self.clip == Some(clip.clip) && !self.selected_notes.is_empty();
                let ids:std::collections::BTreeSet<_> = args.ids.iter().copied().collect();
                let selected:Vec<_>=clip.notes.iter().copied().filter(|note|range.contains(&note.start)
                    && (!selected_only || self.selected_notes.contains(&note.id))
                    && (ids.is_empty() || ids.contains(&note.id))).collect();
                ensure(!selected.is_empty() && (ids.is_empty() || selected.len()==ids.len() && args.ids.len()==ids.len()),
                    "请选择范围内有效且不重复的音符 ID")?;
                if matches!(args.kind.as_str(), "arpeggio"|"strum"|"chop"|"retrigger"|"grace"|"groove"|"reverse"|"flam"|"crescendo") {
                    ensure(self.alternatives.is_empty(), "替代方案已建立，请结束这一轮")?;
                    let edits = sequencer::transform(selected.clone(), &args.kind, args.amount, &args.groove, range.clone())?;
                    for edit in &edits {
                        if let Some(before) = edit.before {self.check_note(&clip,before)?;}
                        self.check_note(&clip,edit.after)?;
                    }
                    let count = edits.len();
                    let mut group = clip.transform_group(range, edits, selected, args.kind, args.amount, args.groove);
                    group.title=args.title;
                    group.rationale=args.rationale;
                    group.depends_on=args.depends_on;
                    Workbench::append_built_group(&mut self.song, &mut self.groups, group)?;
                    return Ok(json!({"group":self.groups.len(), "edits":count,"preview_only":true}));
                }
                if args.kind == "transpose" && !selected_only && ids.is_empty() {
                    ensure(self.alternatives.is_empty(), "替代方案已建立，请结束这一轮")?;
                    self.check_span(clip.start + range.start, range.end - range.start)?;
                    let mut group = Workbench::transpose_group(
                        &clip,
                        clip.bar_of_offset(range.start),
                        clip.bar_of_offset(range.end - 1),
                        args.amount,
                    )?;
                    group.title = args.title;
                    group.rationale = args.rationale;
                    group.depends_on = args.depends_on;
                    Workbench::append_built_group(&mut self.song, &mut self.groups, group)?;
                    return Ok(json!({"group": self.groups.len(), "preview_only": true}));
                }
                let changes = selected.into_iter().map(|before| {
                        let mut after = before;
                        let delta = i64::from(args.amount);
                        match args.kind.as_str() {
                            "transpose" => {
                                let pitch = i64::from(before.pitch) + delta;
                                ensure(
                                    (-24..=24).contains(&args.amount)
                                        && args.amount != 0
                                        && (0..128).contains(&pitch),
                                    "移调幅度或 MIDI 音高超出范围",
                                )?;
                                after.pitch = pitch as u32;
                            }
                            "quantize" => {
                                let grid = u32::try_from(args.amount)?;
                                ensure((1..=clip.bar_ticks).contains(&grid), "吸附网格超出范围")?;
                                after.start = ((before.start + grid / 2) / grid * grid)
                                    .min(clip.length - before.length);
                            }
                            "velocity" => {
                                after.velocity =
                                    (i64::from(before.velocity) + delta).clamp(1, 127) as u32
                            }
                            "length" => {
                                after.length = (i64::from(before.length) + delta)
                                    .clamp(1, i64::from(clip.length - before.start))
                                    as u32
                            }
                            "humanize" => {
                                let amplitude = delta.unsigned_abs().min(120) as i64;
                                let noise = i64::from(before.id.wrapping_mul(2654435761))
                                    % (2 * amplitude + 1)
                                    - amplitude;
                                after.start = (i64::from(before.start) + noise).clamp(
                                    i64::from(range.start),
                                    i64::from((clip.length - before.length).min(range.end - 1))
                                        .max(i64::from(range.start)),
                                ) as u32;
                            }
                            _ => Err("未知的 MIDI 变换")?,
                        }
                        self.check_note(&clip, before)?;
                        self.check_note(&clip, after)?;
                        Ok(Change::EditNote(NoteEdit {
                            clip: clip.clip,
                            before,
                            after,
                        }))
                    })
                    .collect::<Result<Vec<_>>>()?;
                let changes = changes.into_iter().filter(|change| matches!(change, Change::EditNote(note) if note.before != note.after)).collect();
                self.note_group(&args.title, args.rationale, changes, args.depends_on)
            }
            "propose_track_and_clip" => {
                let args: Arrange = read(args)?;
                let mut changes = Vec::new();
                let mut track = args.track;
                if args.operation == "add_track"
                    || (args.operation == "add_clip" && track.is_none())
                {
                    track = Some(self.song.next_id);
                    changes.push(Change::AddTrack);
                    if let Some(name) = args.name {
                        changes.push(Change::SetTrack {
                            track: self.song.next_id,
                            name,
                            color: 0,
                            role: args.role,
                        });
                    }
                    if let Some(db) = args.db {
                        changes.push(Change::Mix { track: self.song.next_id, mix: Mix { db, ..Mix::default() } });
                    }
                } else {
                    ensure(args.db.is_none(), "仅新建轨道可设初始推子")?;
                }
                let start = args
                    .start
                    .unwrap_or_else(|| self.anchor.as_ref().map_or(0, |r| r.start));
                let length = args
                    .length
                    .unwrap_or_else(|| self.song.timing().clip_bar(start, 4));
                match args.operation.as_str() {
                    "add_track" => (),
                    "add_clip" => {
                        self.check_span(start, length)?;
                        changes.push(Change::AddClip {
                            track: track.ok_or("请指定轨道")?,
                            start,
                            length,
                        });
                    }
                    "move_clip" | "resize_clip" | "duplicate_clip" | "delete_clip" => {
                        let clip = self.context(args.clip)?;
                        self.check_span(clip.start, clip.length)?;
                        match args.operation.as_str() {
                            "move_clip" => {
                                self.check_span(start, clip.length)?;
                                changes.push(if let Some(track) = track {
                                    Change::MoveClipToTrack {
                                        clip: clip.clip,
                                        track,
                                        start,
                                    }
                                } else {
                                    Change::MoveClip {
                                        clip: clip.clip,
                                        start,
                                    }
                                });
                            }
                            "resize_clip" => {
                                self.check_span(clip.start, length)?;
                                changes.push(Change::ResizeClip {
                                    clip: clip.clip,
                                    length,
                                });
                            }
                            "duplicate_clip" => {
                                let start = args.start.unwrap_or(clip.start + clip.length);
                                self.check_span(start, clip.length)?;
                                changes.push(Change::DuplicateClip {
                                    clip: clip.clip,
                                    track,
                                    start: Some(start),
                                    shared_pattern: false,
                                });
                            }
                            _ => changes.push(Change::DeleteClip { clip: clip.clip }),
                        }
                    }
                    _ => Err("未知编排动作")?,
                }
                self.note_group(&args.title, args.rationale, changes, args.depends_on)
            }
            "propose_effect_chain" => {
                let args: EffectChain = read(args)?;
                if args.track == 0 {
                    ensure(self.anchor.is_none() && self.clip.is_none() && self.section.is_none(), "请选全曲后调整主输出效果链")?;
                } else {
                    self.check_mix_track(args.track)?;
                }
                ensure((1..=12).contains(&args.operations.len()), "每次暂存 1–12 个效果操作")?;
                let to_change = |operation| -> Result<Change> { Ok(match operation {
                    EffectOperation::Add { effect } => Change::AddEffect {
                        track: args.track, source: EffectSource::Builtin { effect },
                    },
                    EffectOperation::AddVst3 { path, class_uid } => {
                        let item = workbench.engine.vst3_effects().into_iter().find(|v|
                            v.class_uid.eq_ignore_ascii_case(&class_uid) && v.path.eq_ignore_ascii_case(&path))
                            .ok_or("请通过 inspect_routing.vst3_effects 选择已扫描的效果器及类 UID")?;
                        Change::AddEffect { track:args.track, source:EffectSource::Vst3 {
                            path:item.path, class_uid:Some(item.class_uid),
                        }}
                    }
                    EffectOperation::Remove { effect_id } => Change::RemoveEffect { track: args.track, effect_id },
                    EffectOperation::Move { effect_id, index } => Change::MoveEffect { track: args.track, effect_id, index },
                }) };
                let changes = args.operations.into_iter().enumerate()
                    .map(|(index, op)| indexed(index, read::<EffectOperation>(op).and_then(&to_change)))
                    .collect::<Result<Vec<_>>>()?;
                self.note_group("调整轨道效果链", args.rationale, changes, args.depends_on)
            }
            "propose_mixer_edit" => {
                ensure(self.anchor.is_none() && self.clip.is_none() && self.section.is_none()
                    && self.write_scope.is_none() && self.selected_notes.is_empty(),"请选择整个工程后调整调音台")?;
                let edit=read::<MixerEdit>(args)?;
                let evidence=match &edit {
                    MixerEdit::MapCc{clip,cc,track,..}=>{
                        self.check_mix_track(*track)?;
                        Some(ReadEvidence::mapped_cc(&self.song,*clip,*cc)?)
                    }
                    MixerEdit::Trim{tracks,..}|MixerEdit::Rack{tracks,..}|MixerEdit::Parallel{tracks,..}=>{
                        for &id in tracks {self.check_mix_track(id)?;}
                        None
                    }
                };
                let rack = matches!(edit, MixerEdit::Rack { .. });
                let changes=self.song.mixer_changes(edit)?;
                let changes = if rack { vec![Change::Batch { changes }] } else { changes };
                let result=self.note_group("调音台联动",String::new(),changes,Vec::new())?;
                if let Some(evidence)=evidence {self.groups.last_mut().ok_or("未建立 CC 映射候选")?.read_evidence.push(evidence);}
                Ok(result)
            }
            "propose_bus" => {
                ensure(self.anchor.is_none() && self.clip.is_none() && self.section.is_none(), "请选择整个工程后新建 Bus")?;
                let args: BusProposal = read(args)?;
                ensure((1..=12).contains(&args.routes.len()) && args.effects.len() <= 8,
                    "新 Bus 需要 1–12 条来源轨路由，最多 8 个效果器")?;
                let name = args.name.trim();
                ensure(!name.is_empty(), "请填写 Bus 名称")?;
                let bus = self.song.next_id;
                let mut changes = vec![Change::AddBus, Change::SetTrack {
                    track: bus, name: name.into(), color: 0, role: None,
                }];
                changes.extend(args.effects.into_iter().map(|effect| Change::AddEffect {
                    track: bus, source: EffectSource::Builtin { effect },
                }));
                let mut tracks = std::collections::HashSet::new();
                for route in args.routes {
                    let track = route.track;
                    ensure(tracks.insert(track), "同一条轨道只能指定一种 Bus 路由")?;
                    self.check_mix_track(track)?;
                    changes.push(match route.send_db {
                        Some(db) => Change::SetTrackSend { track, bus, db: Some(db), tap: route.tap },
                        None => Change::SetTrackOutput { track, bus: Some(bus) },
                    });
                }
                let mut reply = self.note_group("新建 Bus 与路由", args.rationale, changes, args.depends_on)?;
                reply["bus"] = json!(bus);
                Ok(reply)
            }
            "propose_track_output" => {
                let args: TrackOutput = read(args)?;
                ensure(
                    self.anchor.is_none() && self.clip.is_none() && self.section.is_none(),
                    "请选择整个工程后调整轨道输出",
                )?;
                self.note_group(
                    "调整轨道输出",
                    String::new(),
                    vec![Change::SetTrackOutput {
                        track: args.track,
                        bus: (args.bus != 0).then_some(args.bus),
                    }],
                    Vec::new(),
                )
            }
            "propose_track_send" => {
                let args: SendChange = read(args)?;
                ensure(
                    self.anchor.is_none() && self.clip.is_none() && self.section.is_none(),
                    "请选择整个工程后调整轨道发送",
                )?;
                self.note_group(
                    "调整轨道发送",
                    String::new(),
                    vec![Change::SetTrackSend {
                        track: args.track,
                        bus: args.bus,
                        db: args.db,
                        tap: args.tap,
                    }],
                    Vec::new(),
                )
            }
            "propose_sidechain" => {
                ensure(self.anchor.is_none() && self.clip.is_none() && self.section.is_none(), "请选择整个工程后调整侧链")?;
                let SidechainProposal { track, effect_id, source, port, depends_on } = read(args)?;
                let sidechain = (source != 0).then_some(super::song::Sidechain { source, port: port.unwrap_or(1) });
                workbench.check_sidechain_port(&self.song, track, effect_id, sidechain)?;
                self.note_group("调整侧链", String::new(), vec![Change::SetSidechain {
                    track, effect_id, sidechain,
                }], depends_on)
            }
            "propose_mix_adjust" => {
                let args: MixAdjust = read(args)?;
                if args.track == 0 {
                    ensure(self.anchor.is_none() && self.clip.is_none() && self.section.is_none(), "请选择整个工程后调整主输出")?;
                    ensure(args.pan.is_none() && args.solo.is_none() && args.muted.is_none(), "主输出支持调整音量")?;
                    return self.note_group("调整主输出音量", args.rationale,
                        vec![Change::SetMaster { db: args.db.ok_or("请指定主输出音量")? }], args.depends_on);
                }
                let t = self.song.tracks.iter().find(|t| t.id == args.track).ok_or("未找到目标轨道")?;
                if args.db.is_some_and(|db| db != t.mix.db) { check_static_gain(t)?; }
                let mix = t.mix;
                let mix = Mix {
                    db: args.db.unwrap_or(mix.db),
                    pan: args.pan.unwrap_or(mix.pan),
                    muted: args.muted.unwrap_or(mix.muted),
                    solo: args.solo.unwrap_or(mix.solo),
                };
                self.note_group(
                    "调整混音",
                    args.rationale,
                    vec![Change::Mix {
                        track: args.track,
                        mix,
                    }],
                    args.depends_on,
                )
            }
            "generate_accompaniment" => {
                let args: Accompaniment = read(args)?;
                let clip = self.context(args.clip)?;
                let last = args
                    .first_bar
                    .saturating_add(args.chords.len().saturating_sub(1) as u32);
                bars(&clip, Some(args.first_bar), Some(last))?;
                let timing = self.song.timing();
                let bars = (args.first_bar..=last)
                    .filter_map(|bar| clip.bars(bar, bar))
                    .map(|span| {
                        (
                            span.start,
                            span.end - span.start,
                            timing.beat_ticks_at(clip.start + span.start),
                        )
                    });
                let notes = music::generate(&args.chords, args.part, bars)?;
                for &note in &notes {
                    self.check_note(&clip, note)?;
                }
                let changes: Vec<_> = notes
                    .into_iter()
                    .map(|note| Change::InsertNote {
                        clip: clip.clip,
                        note,
                    })
                    .collect();
                ensure(self.alternatives.is_empty(), "替代方案已建立，请结束这一轮")?;
                let mut pending = self.song.clone();
                let mut groups = self.groups.clone();
                let before = groups.len();
                for changes in changes.chunks(128) {
                    Workbench::append_group(
                        &mut pending,
                        &mut groups,
                        PlannedGroup {
                            title: "生成伴奏".into(),
                            rationale: args.rationale.clone(),
                            depends_on: args.depends_on.clone(),
                            changes: changes.to_vec(),
                        },
                    )?;
                }
                self.song = pending;
                self.groups = groups;
                Ok(
                    json!({"groups": (before + 1..=self.groups.len()).collect::<Vec<_>>(), "preview_only": true}),
                )
            }
            "inspect_plugin_parameters" => {
                let args: PluginQuery = read(args)?;
                args.page(&self.song, |track, id| self.plugin_parameters(workbench, track, id))
            }
            "propose_mix_automation" => {
                let args: MixCurve = read(args)?;
                ensure(!matches!(args.reference.target, ParamTarget::Plugin { .. }), "插件参数请用 propose_plugin_parameter")?;
                let change = self.automation_change(args.reference, args.points)?;
                self.note_group("混音自动化", args.rationale, vec![change], args.depends_on)
            }
            "propose_plugin_parameter" => {
                let args: PluginChange = read(args)?;
                let slot = self.song.plugin_slot(
                    args.slot.track,
                    args.slot.instrument,
                    args.slot.effect_id,
                )?;
                let effect_id = (slot != 0).then_some(slot);
                let mut parameters = self.plugin_parameters(workbench, args.slot.track, slot)?;
                let profile = super::plugin_profile::describe(&self.song, args.slot.track, slot, &mut parameters)?;
                ensure(args.expected_profile.as_ref().is_none_or(|id| profile["profile_id"] == *id),
                    "插件档案已变化，请重新查询参数")?;
                let parameter = PluginParameter::resolve(
                    &parameters,
                    args.parameter,
                    args.parameter_id.as_deref(),
                )?;
                ensure(parameter.writable, "该插件参数只读")?;
                let physical = args.value_physical.is_some() || args.points_physical.is_some() || args.choice.is_some();
                ensure(!physical || (args.expected_profile.is_some() && args.parameter_id.is_some()),
                    "物理值和枚举需要 parameter_id 与 expected_profile")?;
                ensure(profile["source"] != "user" || (args.value_hz.is_none() && args.points_hz.is_none()),
                    "用户档案请传 expected_profile、unit 和物理值")?;
                let mut value = args.value;
                let mut points = args.points;
                if let Some(number) = args.value_physical {
                    ensure(value.is_none(), "不能重复指定参数值")?;
                    value = Some(parameter.physical(number, args.unit.as_deref().unwrap_or(""))?);
                }
                if let Some(choice) = args.choice {
                    let n = parameter.choices.len();
                    ensure(value.is_none() && n > 1 && choice < n, "请选择已公布的枚举下标")?;
                    value = Some((choice as f64 * f64::from(super::song::PARAMETER_SCALE) / (n-1) as f64).round() as u32);
                }
                if let Some(curve) = args.points_physical {
                    ensure(points.is_none() && !curve.is_empty(), "物理值曲线必须非空且只能提供一次")?;
                    points = Some(curve.into_iter().map(|p| Ok(super::song::AutomationPoint {
                        tick:p.tick, value:parameter.physical(p.value, args.unit.as_deref().unwrap_or(""))?,
                        curve:p.curve, bend:p.bend.unwrap_or(50),
                    })).collect::<Result<Vec<_>>>()?);
                }
                let (value, points) = match (value, args.value_hz, points, args.points_hz)
                {
                    (Some(value), None, None, None) => (Some(value), None),
                    (None, Some(hz), None, None) => (Some(parameter.hz(hz)?), None),
                    (None, None, Some(points), None) => (None, Some(points)),
                    (None, None, None, Some(hz_points)) => (
                        None,
                        Some(
                            hz_points
                                .into_iter()
                                .map(|point| {
                                    Ok(super::song::AutomationPoint {
                                        tick: point.tick,
                                        value: parameter.hz(point.hz)?,
                                        curve: point.curve,
                                        bend: point.bend.unwrap_or(50),
                                    })
                                })
                                .collect::<Result<Vec<_>>>()?,
                        ),
                    ),
                    _ => return Err("请选择一种参数值或自动化点表示".into()),
                };
                ensure(points.is_some() || self.section.is_none(), "段落选区仅可编辑自动化，请传入曲线点")?;
                let suffix = if points.is_some() {
                    "自动化"
                } else {
                    "参数"
                };
                let change = if let Some(points) = points {
                    ensure(
                        points.is_empty() || parameter.automatable,
                        "该插件参数未公开自动化能力",
                    )?;
                    self.automation_change(ParamRef {
                        track: args.slot.track,
                        target: ParamTarget::Plugin { effect_id, parameter: parameter.index },
                    }, points)?
                } else {
                    Change::PluginParameter {
                        track: args.slot.track,
                        value: PluginParameterValue {
                            instrument: args.slot.instrument,
                            effect_id,
                            parameter: parameter.index,
                            value: value.ok_or("请给出参数值")?,
                        },
                    }
                };
                let title = format!(
                    "{} · {suffix}",
                    parameter.name.chars().take(70).collect::<String>()
                );
                let mut reply =
                    self.note_group(&title, args.rationale, vec![change], args.depends_on)?;
                reply["parameter"] = serde_json::to_value(parameter)?;
                reply["profile"] = profile;
                Ok(reply)
            }
            "propose_orchestration" => {
                ensure(self.groups.is_empty() && self.alternatives.is_empty() && self.clip.is_none()
                    && self.anchor.is_none() && self.section.is_none() && self.selected_notes.is_empty(),
                    "请在全曲空白候选上比较整轨配器")?;
                let plan:Orchestration=read(args)?;
                let label=|v:&str|!v.trim().is_empty() && v.chars().count()<=60;
                ensure(label(&plan.style) && plan.directions.len()==2,"请指定风格和两套音色方向")?;
                let mut first=std::collections::BTreeMap::new();
                for (i,d) in plan.directions.into_iter().enumerate(){
                    ensure(label(&d.title) && self.alternatives.iter().all(|(s,_)|s.trim()!=d.title.trim())
                        && (1..=16).contains(&d.parts.len()),"请为两套方案提供不同标题和 1–16 个声部")?;
                    super::tool_contract::budget("batch_groups",0,d.parts.len(),workbench.group_limits.batch)?;
                    let mut branch=Sandbox::new(&self.base,None,None,vec![],None);
                    let mut palette=std::collections::BTreeMap::new();
                    for part in d.parts {
                        let id=part.track;
                        let key=part.instrument.trim();
                        ensure(label(&part.role) && part.effects.len()<=4 && !palette.contains_key(&id),
                            "请说明各轨的功能，不重复分配，每轨最多追加 4 个内置效果")?;
                        let track=self.base.tracks.iter().find(|t|t.id==id).ok_or("配器目标轨不存在")?;
                        ensure(track.frozen.is_none() && track.clips.iter().all(|c|!self.base.clip_agent_locked(c.id)),
                            "不能更换冻结或含锁定片段的轨道音色")?;
                        let why=format!("{} · {} · {}",plan.style,d.title,part.role);
                        let mut changes=if key.starts_with("personal:"){
                            super::personal::load(workbench,id,key)?.1
                        }else{
                            let builtin=key.starts_with("builtin:") || key.starts_with("surge:");
                            vec![instrument::selection(&workbench.engine,id,builtin.then_some(key),(!builtin).then_some(key))?]
                        };
                        palette.insert(id,changes.clone());
                        if !part.effects.is_empty(){
                            branch.check_mix_track(id)?;
                            changes.extend(part.effects.into_iter().map(|effect|Change::AddEffect{track:id,source:EffectSource::Builtin{effect}}));
                        }
                        branch.note_group("配器与效果链",why,changes,vec![])?;
                        let group=branch.groups.last_mut().ok_or("缺少配器组")?;
                        group.read_evidence.push(ReadEvidence::track_score(&self.base,track)?);
                        group.read_evidence.push(ReadEvidence::TeamTrack{track:id,mix:false});
                    }
                    if i==0{first=palette;}else{
                        ensure(first.keys().eq(palette.keys()) && first!=palette,"两套方案须覆盖相同轨道，至少更换一种音色")?;
                    }
                    self.alternatives.push((d.title,Candidate{groups:branch.groups}));
                }
                Ok(json!({"variants":2,"style":plan.style,"preview_only":true}))
            }
            "propose_performance" => {
                use super::song::BuiltinInstrument::*;
                let Performance{clip,pedal,breath,bend}=read(args)?;
                ensure(self.clip.is_none_or(|id|clip==id) && self.anchor.is_none() && self.selected_notes.is_empty(),
                    "演奏建议针对完整片段，请先取消局部选区")?;
                let target=self.context(Some(clip))?;
                let (t,c)=self.song.clip(clip).ok_or("找不到 MIDI 片段")?;
                let pattern=self.song.pattern(c);
                ensure(!target.agent_locked && t.frozen.is_none() && (1..=128).contains(&pattern.notes.len()),"请选择未锁定、未冻结且含 1–128 个音符的片段")?;
                let profile=instrument::track_profile(t).ok_or("第三方音源请先核对演奏法映射，再指定 MIDI 控制点")?;
                let sustained=matches!(t.builtin_instrument,SoloViolin|Celli|Ensemble|Flute|Horn);
                let short=matches!(t.builtin_instrument,Spiccato|Marimba|ClassicalGuitar|CleanGuitar|DriveGuitar);
                let mut notes=pattern.notes.clone();
                notes.sort_by_key(|n|n.start);
                let first=notes[0].start;
                let end=notes.iter().map(|n|n.start+n.length).max().unwrap();
                let mut changes=Vec::new();
                let timing=self.song.timing();
                let downbeat=|offset|{let at=target.start+offset;timing.before_bar(timing.bar_at(at))==at};
                for &before in &notes{
                    let next=notes.get(notes.partition_point(|n|n.start<=before.start));
                    let mut after=before;
                    let accent=before.start==first || downbeat(before.start);
                    let delta=if accent {if sustained{3}else{6}}else if short{-4}else{-2};
                    after.velocity=(before.velocity as i32+delta).clamp(1,127) as u32;
                    if short{after.length=(before.length-before.length/5).max(1);}
                    else if sustained && let Some(n)=next {
                        let step=n.start-before.start;
                        if step.abs_diff(before.length)<=120{after.length=step.saturating_sub(if breath && downbeat(n.start){96}else{8}).max(1);}
                    }
                    if before!=after{self.check_note(&target,after)?;changes.push(Change::EditNote(NoteEdit{clip,before,after}));}
                }
                let mut controls=Vec::new();
                let mut lane=|controller,points:Vec<MidiControlPoint>|->Result<()> {
                    ensure(profile.supports_cc.contains(&controller) && !t.clips.iter().any(|other|{
                        let p=self.song.pattern(other);
                        p.midi_controls.iter().any(|e|e.controller==controller || controller==MidiController::PitchBend && e.controller.parameter_message())
                            || !p.expression.is_empty() || other.id!=clip && other.start<c.start+pattern.length && c.start<other.start+p.length
                    }),"该控制器不受支持，或轨道已有控制、逐音表情或重叠片段，请改为手动编辑")?;
                    ensure(points.len()<=128 && points.windows(2).all(|p|p[0].tick<p[1].tick),"控制点过密，请缩小片段")?;
                    controls.push(Change::ReplaceMidiControlRange{clip,controller,range:0..pattern.length,points});
                    Ok(())
                };
                let pt=|tick,value|MidiControlPoint{tick,value};
                if pedal {
                    let mut points=vec![];
                    let mut at=first;
                    while at+2<end{
                        let stop=(at+crate::project::TICKS_PER_BEAT).min(end);
                        points.extend([pt(at,127),pt(stop-1,0)]);
                        at=stop;
                    }
                    ensure(!points.is_empty(),"踏板需要更长的乐句")?;
                    lane(MidiController::Cc(64),points)?;
                }
                if breath {
                    ensure(end-first>=8,"气息曲线需要更长的乐句")?;
                    let span=end-first;
                    lane(MidiController::Cc(11),vec![pt(first,84),pt(first+span/4,110),pt(first+span/2,119),pt(end-2,88),pt(end-1,127)])?;
                }
                if bend {
                    ensure(notes[0].length>=12 && notes.windows(2).all(|w|w[0].start+w[0].length<=w[1].start),"起音滑入只适用于单声部，复音请使用逐音表情")?;
                    lane(MidiController::PitchBend,vec![pt(first,7168),pt(first+notes[0].length.min(120)/2,7808),pt(first+notes[0].length.min(120)-1,8192)])?;
                }
                let evidence=ReadEvidence::performance(&self.song,t)?;
                let mut deps:Vec<_>=self.groups.iter().filter(|g|g.supplies_performance(t.id)).map(|g|g.id).collect();
                let why=format!("{} · 力度与奏法，踏板 {pedal}，气息 {breath}，滑入 {bend}",profile.id);
                let begin=self.groups.len();
                let mut reply=None;
                for (title,edits) in [("演奏力度与连断",changes),("演奏控制器",controls)]{
                    if edits.is_empty(){continue;}
                    reply=Some(self.note_group(title,why.clone(),edits,deps)?);
                    let group=self.groups.last_mut().ok_or("缺少演奏组")?;
                    if group.id==begin as u32+1{group.read_evidence.push(evidence.clone());}
                    deps=vec![group.id];
                }
                let mut reply=reply.ok_or("演奏表情没有变化")?;
                reply["groups"]=json!(self.groups[begin..].iter().map(|g|g.id).collect::<Vec<_>>());
                Ok(reply)
            }
            "propose_variants" => {
                ensure(
                    self.groups.is_empty() && self.alternatives.is_empty(),
                    "请在普通暂存操作之前生成多方案",
                )?;
                let plans: Alternatives = read(args)?;
                ensure((2..=3).contains(&plans.variants.len()), "请提供 2–3 个方案")?;
                for variant in &plans.variants {
                    for group in &variant.groups {
                        for change in &group.changes {
                            let (clip, notes) = match change {
                                Change::InsertNote { clip, note }
                                | Change::DeleteNote { clip, note } => (*clip, vec![*note]),
                                Change::EditNote(edit) => {
                                    (edit.clip, vec![edit.before, edit.after])
                                }
                                Change::Mix { .. } => continue,
                                _ => Err("多方案支持音符与混音改动")?,
                            };
                            let clip = self.context(Some(clip))?;
                            for note in notes {
                                self.check_note(&clip, note)?;
                            }
                        }
                    }
                }
                self.alternatives = workbench.build_variants(&self.base, plans.variants)?;
                Ok(json!({"variants": self.alternatives.len(), "preview_only": true}))
            }
            "propose_section_arrangement" if args.get("arrangement_style").is_some() => {
                let fixed: FixedSection = read(args)?;
                ensure(self.alternatives.is_empty() && self.clip.is_none() && self.selected_notes.is_empty()
                    && self.section.is_none_or(|s|s==fixed.plan.section), "请选择目标段落或整个工程")?;
                let candidate = fixed.plan.candidate(&self.song, self.anchor.as_ref(), fixed.arrangement_style)?;
                let mut rows = vec![];
                for mut group in candidate.groups {
                    group.mark_staged_references(&self.base);
                    group.depends_on = self.groups.iter().filter(|g|g.enabled && group.relies_on_created_track(g))
                        .map(|g|g.id).collect();
                    let title = group.title.clone();
                    let next=self.song.next_id;
                    Workbench::append_built_group(&mut self.song, &mut self.groups, group)?;
                    rows.push(json!({"group":self.groups.len(),"title":title,"created_ids":(next..self.song.next_id).collect::<Vec<_>>()}));
                }
                Ok(json!({"group":rows[0]["group"],"section":fixed.plan.section,"review_groups":rows,"preview_only":true}))
            }
            "propose_section_arrangement"
            | "propose_sections_arrangement"
            | "propose_drum_fill"
            | "propose_bass_transition"
            | "propose_voice_leading" => {
                ensure(
                    self.groups.is_empty() && self.alternatives.is_empty(),
                    "请在暂存其他改动前生成段落方案",
                )?;
                ensure(
                    self.clip.is_none() && self.selected_notes.is_empty(),
                    "请切换到曲式段落或整个工程，再编排伴奏",
                )?;
                let mut reply = match name {
                    "propose_drum_fill" | "propose_bass_transition" | "propose_voice_leading" => {
                        let plan: SectionTransition = read(args)?;
                        let kind = match name {
                            "propose_drum_fill" => TransitionKind::DrumFill,
                            "propose_bass_transition" => TransitionKind::Bass,
                            _ => TransitionKind::VoiceLeading,
                        };
                        self.alternatives =
                            plan.variants(&self.base, self.anchor.as_ref(), kind)?;
                        json!({"sections": plan.sections})
                    }
                    "propose_sections_arrangement" => {
                        ensure(
                            self.section.is_none(),
                            "联合编曲需要选择覆盖两段的范围或整个工程",
                        )?;
                        let plan: SectionsArrangement = read(args)?;
                        self.alternatives = plan.variants(&self.base, self.anchor.as_ref())?;
                        json!({"sections": plan.sections})
                    }
                    _ => {
                        let plan: SectionArrangement = read(args)?;
                        ensure(
                            self.section.is_none_or(|id| id == plan.section),
                            "请选择当前段落的 ID",
                        )?;
                        self.alternatives = plan.variants(&self.base, self.anchor.as_ref())?;
                        json!({"section": plan.section})
                    }
                };
                let summary = self.alternatives.iter().map(|(title, candidate)| {
                    json!({"title": title, "parts": candidate.groups.iter().map(|group| &group.title).collect::<Vec<_>>()})
                }).collect::<Vec<_>>();
                reply["variants"] = json!(summary);
                reply["preview_only"] = json!(true);
                Ok(reply)
            }
            _ => Err("未知的音乐工具")?,
        }
    }

    fn automation_change(&self, reference: ParamRef, mut points: Vec<AutomationPoint>) -> Result<Change> {
        if let Some(clip) = self.clip {
            ensure(self.song.clip(clip).is_some_and(|(track, _)| track.id == reference.track),
                "请在片段所在轨道暂存自动化")?;
        }
        if let Some(range) = &self.anchor {
            ensure(points.iter().all(|point| range.contains(&point.tick)), "自动化点超出所选小节")?;
            let (plugins, mix) = if reference.track == 0 {
                (&self.song.master_automation, &self.song.master_mix_automation)
            } else {
                let track = self.song.tracks.iter().find(|t| t.id == reference.track).ok_or("未找到轨道")?;
                (&track.automation, &track.mix_automation)
            };
            let prior = plugins.iter().map(|lane| (lane.target(), &lane.points))
                .chain(mix.iter().map(|lane| (lane.target, &lane.points)))
                .find(|(target, _)| *target == reference.target);
            if let Some((_, prior)) = prior {
                points.extend(prior.iter().filter(|point| !range.contains(&point.tick)).copied());
                points.sort_unstable_by_key(|p| p.tick);
            }
        }
        Ok(reference.change(points))
    }

    fn plugin_parameters(&self, workbench: &Workbench, track: u32, slot: u32) -> Result<Vec<PluginParameter>> {
        let effect = |song: &Song| {
            let effects = if track == 0 { Some(&song.master_effects) } else {
                song.tracks.iter().find(|item| item.id == track).map(|item| &item.effects)
            };
            effects.and_then(|effects| effects.iter().find(|effect| effect.id == slot)).map(|effect| effect.source.clone())
        };
        if slot == 0 { return instrument::parameters(workbench, &self.song, track); }
        if slot != 0 && effect(&self.base).is_none() {
            return match effect(&self.song) {
                Some(EffectSource::Builtin { effect }) => workbench.engine.builtin_effect_parameters(effect),
                Some(EffectSource::Vst3 { path, class_uid:Some(uid) }) => workbench.engine.vst3_parameters(&path, &uid),
                _ => Err("候选效果器缺少有效的插件类".into()),
            };
        }
        workbench.engine.plugin_parameters(track, slot)
    }

    fn lint(&self, workbench: &Workbench, audio: bool, variant: Option<usize>, first: Option<u32>, last: Option<u32>) -> Result<Value> {
        ensure(workbench.project.revision == self.base.revision, "工程已修改，请重新生成候选")?;
        let measure = |song: &Song| -> Result<Value> {
            let midi = candidate_lint::inspect(&self.base, song);
            let output = if audio && song.end() > 0 {
                let timing = song.timing();
                let first_bar = first.unwrap_or_else(|| self.anchor.as_ref().map_or(1, |range| timing.bar_at(range.start)));
                let max_end = timing.tick_at_seconds(timing.seconds(timing.before_bar(first_bar.saturating_sub(1))) + 30.0);
                let last_complete = timing.bar_at(max_end).saturating_sub(1).max(first_bar);
                let request = MixAnalysisRequest {
                    output: Default::default(),
                    first_bar,
                    last_bar: last.unwrap_or_else(|| last_complete.min(timing.bar_at(song.end() - 1))),
                    track: None,
                    source: ExcerptSource::Candidate,
                };
                let report = measure_mix(workbench, song, request)?;
                let peak = report.audio.true_peak_dbtp;
                json!({"measured":true,"start":report.start,"end":report.end,"true_peak_dbtp":peak,
                    "clipped_samples": report.audio.clipped_samples, "above_headroom": peak.is_some_and(|value| value > -1.0),
                    "true_peak_clipping":peak.is_some_and(|value| value >= 0.0),
                    "covers_full_project":report.start == 0 && report.end == song.end(), "evidence":report.evidence})
            } else {
                json!({"measured":false,"reason":if audio { "empty_project" } else { "render_not_requested" }})
            };
            Ok(json!({"midi":midi,"mix":output}))
        };
        if self.alternatives.is_empty() {
            ensure(variant.is_none_or(|id| id == 1), "没有该候选方案")?;
            if audio && !self.groups.is_empty() {
                return measure(&workbench.candidate_preview(&Candidate { groups: self.groups.clone() })?);
            }
            ensure(!audio, "没有已暂存的候选")?;
            return measure(&self.song);
        }
        ensure(variant.is_none_or(|id| (1..=self.alternatives.len()).contains(&id)), "没有该候选方案")?;
        ensure(!audio || variant.is_some() || self.alternatives.len() == 1, "请指定要渲染的方案编号")?;
        let variants = self.alternatives.iter().enumerate()
            .filter(|(index, _)| variant.is_none_or(|id| id == index + 1))
            .map(|(index, (title, candidate))| -> Result<Value> {
                let song = workbench.candidate_preview(candidate)?;
                Ok(json!({"variant":index + 1, "title":title, "report":measure(&song)?}))
            }).collect::<Result<Vec<_>>>()?;
        Ok(json!({"variants":variants}))
    }

    fn check_mix_track(&self, id: u32) -> Result<()> {
        let track = self.song.tracks.iter().find(|track| track.id == id).ok_or("未找到目标轨道")?;
        ensure(self.selected_notes.is_empty() && self.clip.is_none_or(|id| {
            track.clips.iter().any(|clip| clip.id == id) || track.audio_clips.iter().any(|clip| clip.id == id)
        }), "请选择目标轨道或整个工程后调整效果链")?;
        ensure(self.anchor.as_ref().is_none_or(|range| {
            let overlaps = |start, length| start < range.end && u64::from(start) + length > u64::from(range.start);
            track.clips.iter().any(|clip| overlaps(clip.start, u64::from(self.song.pattern(clip).length)))
                || track.audio_clips.iter().any(|clip| overlaps(clip.start, clip.length(&self.song.timing())))
        }), "目标轨道在选区内没有片段")
    }

    fn propose_mix_gain(&mut self, workbench: &Workbench, args: MixGain) -> Result<Value> {
        ensure(
            (-6..=6).contains(&args.delta_db) && args.delta_db != 0,
            "请选择 1 至 6 dB 的增益调整幅度",
        )?;
        let (range, mix, track, before, request, stamp) = self.mix_input(workbench, args.scope)?;
        let change = Change::Mix {
            track: args.scope.track,
            mix: Mix {
                db: mix.db + args.delta_db,
                ..mix
            },
        };
        let mut pending = self.song.clone();
        pending.apply(change.clone())?;
        let after = measure_mix(workbench, &pending, request)?;
        ensure(
            mix_gain_is_safe(args.delta_db, &before.audio, &after.audio),
            "主混音余量不足，请减小增益调整或降低轨道电平",
        )?;
        self.stage_mix_gain(change, range, &track, &before, &after, "",workbench,stamp)?;
        Ok(
            json!({"group": 1, "track": track, "before": before, "after": after, "preview_only": true}),
        )
    }

    fn refine_mix_gain(&mut self, workbench: &Workbench, args: RefineMixGain) -> Result<Value> {
        let target = args.target_peak_dbtp;
        ensure(
            (-24.0..=-1.0).contains(&target),
            "主输出真峰值目标须在 −24 至 −1 dBTP",
        )?;
        let (range, mix, track, before, request, stamp) = self.mix_input(workbench, args.scope)?;
        let (trials, best) = try_mix_gain(
            workbench,
            &self.song,
            args.scope.track,
            mix,
            &before,
            request,
            target,
        )?;
        let peak = best.map_or(before.audio.true_peak_dbtp, |index| {
            trials[index].measurement.audio.true_peak_dbtp
        });
        let reached = peak.is_some_and(|peak| (target - peak).abs() <= 0.5);
        let mut reply = json!({"track":track, "before":before, "target_peak_dbtp":target,
            "trials":trials, "selected_trial":best, "target_reached":reached, "preview_only":true});
        if let Some(index) = best {
            let best = &trials[index];
            let change = Change::Mix {
                track: args.scope.track,
                mix: Mix {
                    db: mix.db + best.delta_db,
                    ..mix
                },
            };
            let note = format!(
                "评估 {} 次，真峰值目标 {target:.1} dBTP，{}。",
                trials.len(),
                if reached {
                    "已达到"
                } else {
                    "保留最接近的一版"
                }
            );
            self.stage_mix_gain(change, range, &track, &before, &best.measurement, &note,workbench,stamp)?;
            reply["group"] = json!(1);
            reply["after"] = json!(best.measurement);
        }
        reply["stop_reason"] = json!(if reached {
            "target_reached"
        } else if best.is_some() {
            "best_trial"
        } else {
            "no_improvement"
        });
        Ok(reply)
    }

    fn mix_input(
        &self,
        workbench: &Workbench,
        scope: MixGainScope,
    ) -> Result<(
        Range<u32>,
        Mix,
        MixAnalysis,
        MixAnalysis,
        MixAnalysisRequest,
        String,
    )> {
        ensure(
            workbench.project.revision == self.base.revision,
            "工程已修改，请重新发送混音请求",
        )?;
        ensure(
            self.groups.is_empty() && self.alternatives.is_empty(),
            "请在当前轮单独暂存轨道增益",
        )?;
        let request = MixAnalysisRequest {
            output: Default::default(),
            first_bar: scope.first_bar,
            last_bar: scope.last_bar,
            track: Some(scope.track),
            source: ExcerptSource::Original,
        };
        let range = request.range(&self.song)?;
        self.check_span(range.start, range.end - range.start)?;
        if let Some(section) = self.section {
            let span = self.song.section(section)?.ticks(&self.song);
            ensure(
                range.start >= span.start && range.end <= span.end,
                "请选择当前段落内的全曲小节",
            )?;
        }
        let target = self.song.tracks.iter().find(|t| t.id == scope.track).ok_or("未找到目标轨道")?;
        check_static_gain(target)?;
        let mix = target.mix;
        let stamp=super::workbench::MixJob::team_stamp(workbench,&self.song)?;
        let track = measure_mix(workbench, &self.song, request)?;
        ensure(track.audio.rms_dbfs.is_some(), "目标轨在选区内没有可测信号")?;
        let master = MixAnalysisRequest {
            track: None,
            ..request
        };
        let before = measure_mix(workbench, &self.song, master)?;
        Ok((
            range,
            mix,
            track,
            before,
            MixAnalysisRequest {
                source: ExcerptSource::Candidate,
                ..master
            },
            stamp,
        ))
    }

    fn stage_mix_gain(
        &mut self,
        change: Change,
        range: Range<u32>,
        track: &MixAnalysis,
        before: &MixAnalysis,
        after: &MixAnalysis,
        refinement: &str,
        workbench:&Workbench,
        stamp:String,
    ) -> Result<()> {
        let track_id = track.track.ok_or("请指定来源轨")?;
        let track_rms = track.audio.rms_dbfs.ok_or("目标轨在选区内没有可测信号")?;
        let level = |value: Option<f64>, unit: &str| {
            value.map_or_else(|| "未检出".into(), |db| format!("{db:.1} {unit}"))
        };
        let rationale = format!(
            "{}，修订 {}。轨道 #{track_id} 独听 RMS {track_rms:.1} dBFS。主输出真峰值 {} → {}，响度 {} → {}，满幅样本 {} → {}。增益应用于整轨。{refinement}",
            self.song.bar_span(range.clone()),
            self.base.revision,
            level(before.audio.true_peak_dbtp, "dBTP"),
            level(after.audio.true_peak_dbtp, "dBTP"),
            level(before.audio.integrated_lufs, "LUFS"),
            level(after.audio.integrated_lufs, "LUFS"),
            before.audio.clipped_samples,
            after.audio.clipped_samples,
        );
        let mut group = Workbench::build_group(
            &self.song,
            PlannedGroup {
                title: "调整轨道增益".into(),
                rationale,
                depends_on: Vec::new(),
                changes: vec![change],
            },
            1,
        )?;
        group.set_mix_window(range, &self.song,stamp);
        group.check_calibration(workbench)?;
        Workbench::append_built_group(&mut self.song, &mut self.groups, group)
    }

    fn check_span(&self, start: u32, length: u32) -> Result<()> {
        let end = start.checked_add(length).ok_or("时间范围超出时间轴")?;
        ensure(
            self.anchor
                .as_ref()
                .is_none_or(|anchor| anchor.start <= start && end <= anchor.end),
            "改动超出用户选定的全曲小节范围",
        )
    }

    fn check_note(&self, clip: &ClipContext, note: Note) -> Result<()> {
        ensure(
            note.id == 0
                || self.clip != Some(clip.clip)
                || self.selected_notes.is_empty()
                || self.selected_notes.contains(&note.id),
            "该音符不在用户的音符选区内",
        )?;
        ensure(note.pitch < 128 && (1..=127).contains(&note.velocity), "音高须在 0–127，力度须在 1–127")?;
        let start = clip.start.checked_add(note.start).ok_or("音符超出时间轴")?;
        ensure(
            note.length > 0
                && note
                    .start
                    .checked_add(note.length)
                    .is_some_and(|end| end <= clip.length),
            "音符超出 MIDI 片段",
        )?;
        self.check_span(start, note.length)
    }
}

fn find_note(clip: &ClipContext, id: u32) -> Result<Note> {
    clip.notes
        .iter()
        .copied()
        .find(|note| note.id == id)
        .ok_or_else(|| "未找到目标音符".into())
}

pub(super) fn check_static_gain(track: &Track) -> Result<()> {
    ensure(!track.mix_automation.iter().any(|lane| lane.target == ParamTarget::Volume),
        "该轨由音量自动化控制，请编辑曲线或先移除自动化")
}

fn proposal_reads(wb: &Workbench, args: &mut Value) -> Result<Vec<super::resource::EvidenceRef>> {
    let reads: Vec<super::resource::EvidenceRef> = args.as_object_mut().and_then(|obj| obj.remove("read_set"))
        .map(serde_json::from_value).transpose()?.unwrap_or_default();
    ensure(reads.len() <= 32, "读取引用最多 32 个")?;
    for reference in &reads { reference.check(&wb.project)?; }
    Ok(reads)
}

fn read<T: DeserializeOwned>(args: Value) -> Result<T> {
    Ok(serde_json::from_value(args)?)
}

fn bars(clip: &ClipContext, first: Option<u32>, last: Option<u32>) -> Result<Range<u32>> {
    clip.bars(first.unwrap_or(1), last.unwrap_or_else(|| clip.bar_count()))
        .ok_or_else(|| "指定小节超出片段".into())
}

#[derive(Deserialize, schemars::JsonSchema)]
struct ReadNotes {
    #[schemars(required)]
    clip: Option<u32>,
    first_bar: Option<u32>,
    last_bar: Option<u32>,
    #[serde(default)]
    offset: usize,
    limit: Option<usize>,
}
#[derive(Deserialize)]
struct Analyze {
    clip: Option<u32>,
    #[serde(default)]
    measure_audio: bool,
    #[serde(flatten)]
    request: ExcerptRequest,
}
#[derive(Deserialize, schemars::JsonSchema)]
struct MacroValue { id: InstrumentMacro, value: u8 }
#[derive(Deserialize, schemars::JsonSchema)]
struct SampleEdit {
    key:u8,
    attack_ms:Option<u32>,
    decay_ms:Option<u32>,
    sustain:Option<u8>,
    release_ms:Option<u32>,
    tune_cents:Option<i32>,
    round_robin:Option<u8>,
    random_cents:Option<u8>,
    random_centidb:Option<u16>,
    loop_crossfade_frames:Option<u32>,
    chromatic:Option<bool>,
    low_key:Option<u8>,
    high_key:Option<u8>,
    low_velocity:Option<u8>,
    high_velocity:Option<u8>,
    mode:Option<super::drum_pads::SampleMode>,
    reverse:Option<bool>,
    root:Option<u8>,
    gain_centidb:Option<i32>,
    pan:Option<i32>,
    polyphony:Option<u8>,
    choke:Option<u8>,
}
#[derive(serde::Serialize,Deserialize,schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Orchestration {
    style:String,
    directions:Vec<Direction>,
}
#[derive(serde::Serialize,Deserialize,schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Direction { title:String, parts:Vec<Voice> }
#[derive(serde::Serialize,Deserialize,schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Voice {
    track:u32, role:String, instrument:String,
    #[serde(default)] effects:Vec<BuiltinEffect>,
}
#[derive(Deserialize,schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Performance {
    clip:u32,
    #[serde(default)] pedal:bool,
    #[serde(default)] bend:bool,
    #[serde(default)] breath:bool,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct InstrumentChoice {
    #[serde(rename = "tone_evidence")] _tone_evidence: Option<String>,
    sample:Option<SampleEdit>,
    slice:Option<super::drum_pads::SampleSlice>,
    #[schemars(length(max=8))]
    slices:Option<Vec<super::drum_pads::SampleSlice>>,
    #[serde(default)] auto_map:bool,
    track: u32,
    instrument: String,
    #[serde(default)] macros: Vec<MacroValue>,
    #[serde(default)] rationale: String,
    #[serde(default)] depends_on: Vec<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct MidiCc {
    #[schemars(required)]
    clip: Option<u32>,
    controller: MidiController,
    #[schemars(length(max = 128))]
    points: Vec<MidiControlPoint>,
    first_bar: Option<u32>,
    last_bar: Option<u32>,
    #[serde(default)] rationale: String,
    #[serde(default)] depends_on: Vec<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct SidechainProposal {
    track: u32, effect_id: u32, source: u32, port: Option<u32>,
    #[serde(default)] depends_on: Vec<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct RangeProposal {
    title:String,
    edit:super::arrangement_edit::RangeEdit,
    #[serde(default)] rationale:String,
    #[serde(default)] depends_on:Vec<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct GridProposal {
    title:String,
    clip:u32,
    grid:sequencer::StepGrid,
    #[serde(default)] rationale:String,
    #[serde(default)] depends_on:Vec<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct NoteBatch {
    #[schemars(required)]
    clip: Option<u32>,
    title: String,
    #[serde(default)]
    rationale: String,
    #[serde(default)]
    depends_on: Vec<u32>,
    #[serde(default)]
    evidence_refs: Vec<String>,
    #[schemars(with = "Vec<Edit>", length(min = 1, max = 128))]
    operations: Vec<Value>,
}
#[derive(Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Edit {
    Insert {
        #[schemars(schema_with = "batch::insert_note_schema")]
        note: Note,
    },
    Delete {
        id: u32,
    },
    Edit {
        id: u32,
        pitch: Option<u32>,
        start: Option<u32>,
        length: Option<u32>,
        velocity: Option<u32>,
    },
}
#[derive(Deserialize, schemars::JsonSchema)]
struct FixedSection {
    #[serde(flatten)]
    plan: SectionArrangement,
    arrangement_style: super::music::ArrangementStyle,
}
#[derive(Deserialize, schemars::JsonSchema)]
struct Transform {
    #[serde(flatten)]
    range: ReadNotes,
    #[serde(default)] ids:Vec<u32>,
    #[serde(default)] groove:Vec<i32>,
    /// 支持 transpose、quantize、velocity、length、humanize、arpeggio、strum、chop、grace、groove、reverse、flam、crescendo。
    kind: String,
    amount: i32,
    title: String,
    #[serde(default)]
    rationale: String,
    #[serde(default)]
    depends_on: Vec<u32>,
}
#[derive(Deserialize, schemars::JsonSchema)]
struct Arrange {
    /// 支持 add_track、add_clip、move_clip、resize_clip、duplicate_clip、delete_clip。
    operation: String,
    title: String,
    #[serde(default)]
    rationale: String,
    #[serde(default)]
    depends_on: Vec<u32>,
    clip: Option<u32>,
    track: Option<u32>,
    name: Option<String>,
    role: Option<TrackRole>,
    db: Option<i32>,
    start: Option<u32>,
    length: Option<u32>,
}
#[derive(Deserialize, schemars::JsonSchema)]
struct EffectChain {
    track: u32,
    #[schemars(with = "Vec<EffectOperation>")]
    operations: Vec<Value>,
    #[serde(default)]
    rationale: String,
    #[serde(default)]
    depends_on: Vec<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum EffectOperation {
    AddVst3 { path: String, class_uid: String },
    Add { effect: BuiltinEffect },
    Remove { effect_id: u32 },
    Move { effect_id: u32, index: usize },
}

#[derive(Deserialize, schemars::JsonSchema)]
struct BusProposal {
    name: String,
    routes: Vec<BusRoute>,
    #[serde(default)]
    effects: Vec<BuiltinEffect>,
    #[serde(default)]
    rationale: String,
    #[serde(default)]
    depends_on: Vec<u32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct BusRoute {
    tap: Option<super::song::SendTap>,
    track: u32,
    send_db: Option<i32>,
}

#[derive(Deserialize, schemars::JsonSchema)]
struct MixAdjust {
    track: u32,
    #[serde(default)]
    rationale: String,
    #[serde(default)]
    depends_on: Vec<u32>,
    db: Option<i32>,
    pan: Option<i32>,
    muted: Option<bool>,
    solo: Option<bool>,
}
#[derive(Deserialize)]
struct MixGain {
    #[serde(flatten)]
    scope: MixGainScope,
    delta_db: i32,
}
#[derive(Deserialize)]
struct RefineMixGain {
    #[serde(flatten)]
    scope: MixGainScope,
    target_peak_dbtp: f64,
}
#[derive(Clone, Copy, Deserialize)]
struct MixGainScope {
    track: u32,
    first_bar: u32,
    last_bar: u32,
}
#[derive(Deserialize)]
struct Accompaniment {
    clip: Option<u32>,
    part: music::Part,
    chords: Vec<String>,
    first_bar: u32,
    #[serde(default)]
    rationale: String,
    #[serde(default)]
    depends_on: Vec<u32>,
}
#[derive(Deserialize, schemars::JsonSchema)]
struct TrackOutput {
    track: u32,
    bus: u32,
}
#[derive(Deserialize, schemars::JsonSchema)]
struct SendChange {
    tap: Option<super::song::SendTap>,
    track: u32,
    bus: u32,
    db: Option<i32>,
}
#[derive(Deserialize, schemars::JsonSchema)]
struct PluginSlot {
    track: u32,
    instrument: bool,
    effect_id: Option<u32>,
}
#[derive(Deserialize, schemars::JsonSchema)]
pub struct PluginQuery {
    #[serde(flatten)]
    slot: PluginSlot,
    parameter_id: Option<String>,
    name: Option<String>,
    offset: Option<usize>,
    limit: Option<usize>,
}
impl PluginQuery {
    pub(super) fn page(self, song: &Song, fetch: impl FnOnce(u32, u32) -> Result<Vec<PluginParameter>>) -> Result<Value> {
        let slot = self.slot;
        let id = song.plugin_slot(slot.track, slot.instrument, slot.effect_id)?;
        let name = self
            .name
            .as_deref()
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        let mut parameters = fetch(slot.track, id)?;
        let profile = super::plugin_profile::describe(song, slot.track, id, &mut parameters)?;
        parameters.retain(|parameter| {
            self.parameter_id
                .as_ref()
                .is_none_or(|id| parameter.parameter_id.as_ref() == Some(id))
                && (name.is_empty() || parameter.name.to_lowercase().contains(&name))
        });
        let total = parameters.len();
        let offset = self.offset.unwrap_or_default().min(total);
        let limit = self.limit.unwrap_or(16).clamp(1, 32);
        let next = offset.saturating_add(limit).min(total);
        Ok(json!({
            "parameters": &parameters[offset..next],
            "profile":profile, "revision":song.revision,
            "total": total,
            "next_offset": (next < total).then_some(next),
        }))
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
struct PluginChange {
    #[serde(rename = "tone_evidence")] _tone_evidence: Option<String>,
    #[serde(flatten)]
    slot: PluginSlot,
    parameter: Option<u32>,
    parameter_id: Option<String>,
    expected_profile: Option<String>,
    value_physical: Option<f64>,
    unit: Option<String>,
    choice: Option<usize>,
    points_physical: Option<Vec<PhysicalPoint>>,
    value: Option<u32>,
    value_hz: Option<f64>,
    points: Option<Vec<super::song::AutomationPoint>>,
    points_hz: Option<Vec<FrequencyPoint>>,
    #[serde(default)]
    rationale: String,
    #[serde(default)]
    depends_on: Vec<u32>,
}
#[derive(Deserialize, schemars::JsonSchema)]
struct MixCurve {
    #[serde(flatten)]
    reference: ParamRef,
    points: Vec<AutomationPoint>,
    #[serde(default)]
    rationale: String,
    #[serde(default)]
    depends_on: Vec<u32>,
}
#[derive(Deserialize, schemars::JsonSchema)]
struct PhysicalPoint {
    tick: u32,
    value: f64,
    #[serde(default)]
    curve: super::song::AutomationCurve,
    bend: Option<i32>,
}
#[derive(Deserialize, schemars::JsonSchema)]
struct FrequencyPoint {
    tick: u32,
    hz: f64,
    #[serde(default)]
    curve: super::song::AutomationCurve,
    bend: Option<i32>,
}
#[derive(Deserialize)]
struct Alternatives {
    variants: Vec<PlannedVariant>,
}
