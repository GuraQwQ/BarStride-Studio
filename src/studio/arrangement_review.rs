use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    music::has_melodic_pitch,
    song::{ParamTarget, Song, Track, TrackRole},
    workbench::{ExcerptSource, Workbench},
};
use crate::project::{Result, TICKS_PER_BEAT, ensure};

#[derive(Clone, Copy, Default, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Query {
    #[serde(default)]
    pub source: ExcerptSource,
    pub first_bar: Option<u32>,
    pub last_bar: Option<u32>,
}

impl Workbench {
    pub fn arrangement_review(&self, query: Query) -> Result<Value> {
        match query.source {
            ExcerptSource::Original => inspect(&self.project, query),
            ExcerptSource::Candidate => {
                let candidate = self
                    .candidate
                    .as_ref()
                    .filter(|c| c.groups.iter().any(|g| g.enabled))
                    .ok_or("没有可检查的候选")?;
                let mut report = inspect(&self.candidate_preview(candidate)?, query)?;
                report["candidate_version"] = json!(self.candidate_version_id()?);
                Ok(report)
            }
        }
    }
}

const GRID: usize = 16;
const LOW: u128 = (1 << 48) - 1;

#[derive(Default)]
struct Part {
    pitches: [u128; GRID],
    attacks: Vec<(u32, u32, u32)>,
}

type Bar = BTreeMap<usize, Part>;

fn bars(song: &Song, first: u32, last: u32) -> Vec<Bar> {
    let timing = song.timing();
    let ticks: Vec<_> = (first..=last + 1).map(|b| timing.before_bar(b)).collect();
    let mut bars = vec![];
    bars.resize_with(ticks.len() - 1, Bar::new);
    let routes = song.routing();
    for (index, track) in song.tracks.iter().enumerate() {
        if !routes.outputs.contains(&track.id) && !routes.sends.iter().any(|&(id, _)| id == track.id) {
            continue;
        }
        let melodic = has_melodic_pitch(song, track.id);
        for clip in &track.audio_clips {
            let end = clip.start + clip.length(&timing) as u32;
            for (i, span) in ticks.windows(2).enumerate() {
                if span[0] < end && span[1] > clip.start {
                    bars[i].entry(index).or_default();
                }
            }
        }
        for clip in &track.clips {
            let pattern = song.pattern(clip);
            if clip.start >= ticks[bars.len()] || clip.start + pattern.length <= ticks[0] {
                continue;
            }
            for note in &pattern.notes {
                let start = clip.start + note.start;
                let end = start + note.length;
                let from = ticks.partition_point(|&tick| tick <= start).saturating_sub(1);
                let to = ticks[..bars.len()].partition_point(|&tick| tick < end);
                for i in from..to {
                    let part = bars[i].entry(index).or_default();
                    if start >= ticks[i] {
                        part.attacks.push((start - ticks[i], note.pitch, note.length));
                    }
                    if melodic {
                        // 同一格的和弦只占一次时间，避免密集和弦重复累计冲突时长。
                        for (k, pitches) in part.pitches.iter_mut().enumerate() {
                            let mid =
                                ticks[i] + (ticks[i + 1] - ticks[i]) * (2 * k + 1) as u32 / (2 * GRID) as u32;
                            if start <= mid && end > mid {
                                *pitches |= 1u128 << note.pitch;
                            }
                        }
                    }
                }
            }
        }
    }
    for part in bars.iter_mut().flat_map(|bar| bar.values_mut()) {
        part.attacks.sort_unstable();
    }
    bars
}

fn trim_target<'a>(a: &'a Track, b: &'a Track) -> Option<&'a Track> {
    let priority = |track: &Track| match track.role {
        Some(TrackRole::Lead | TrackRole::Bass) => 2,
        Some(TrackRole::Pad | TrackRole::Chords | TrackRole::Fx) => 0,
        _ => 1,
    };
    let (target, other) = if priority(a) < priority(b) { (a, b) } else { (b, a) };
    (priority(target) < priority(other)
        && target.mix.db >= -58
        && target.mix.db >= other.mix.db - 3
        && !target
            .mix_automation
            .iter()
            .any(|lane| lane.target == ParamTarget::Volume))
    .then_some(target)
}

fn repeated(window: &[Bar], track: usize) -> Option<usize> {
    let notes: Vec<_> = window
        .iter()
        .map(|bar| bar.get(&track).map_or(&[][..], |part| &part.attacks))
        .collect();
    if notes.len() < 4 || notes.iter().map(|n| n.len()).sum::<usize>() < 4 {
        return None;
    }
    (1..=window.len() / 2).find(|&period| notes[period..] == notes[..notes.len() - period])
}

pub(super) fn inspect(song: &Song, query: Query) -> Result<Value> {
    let timing = song.timing();
    let end = song.end();
    ensure(end > 0, "请先添加片段")?;
    let total = timing.bar_at(end - 1);
    let first = query.first_bar.unwrap_or(1);
    let last = query.last_bar.unwrap_or(total.min(first.saturating_add(127)));
    ensure(
        first > 0 && first <= last && last <= total && last - first < 128,
        "请选择演奏范围内连续的 1 至 128 个全曲小节",
    )?;
    let bars = bars(song, first, last);
    let tracks = &song.tracks;
    let mut segments = vec![];
    let mut findings = vec![];
    let mut proposals = BTreeMap::new();
    let mut scores = BTreeMap::<_, (u32, u32)>::new();
    let mut previous: Option<(u32, Vec<u32>, f64)> = None;
    let mut start = first;
    while start <= last {
        let section = song
            .sections
            .iter()
            .find(|s| s.start_bar <= start && start <= s.bar_range().1);
        let finish = song
            .sections
            .iter()
            .filter(|s| s.start_bar > start)
            .map(|s| s.start_bar - 1)
            .min()
            .unwrap_or(last)
            .min(last)
            .min(start + 7)
            .min(section.map_or(last, |s| s.bar_range().1));
        let window = &bars[(start - first) as usize..=(finish - first) as usize];
        let active: BTreeSet<_> = window.iter().flat_map(|b| b.keys().copied()).collect();
        let ids = active.iter().map(|&i| tracks[i].id).collect::<Vec<_>>();
        let mut hits = vec![];
        let mut check = |kind: &'static str,
                         eligible: bool,
                         affected: Vec<u32>,
                         evidence: Option<Value>,
                         suggestion: &str| {
            let (checked, flagged) = scores.entry(kind).or_default();
            if !eligible {
                return;
            }
            *checked += 1;
            if let Some(evidence) = evidence {
                *flagged += 1;
                hits.push(kind);
                if *flagged <= 3 {
                    findings.push(json!({"kind":kind,"first_bar":start,"last_bar":finish,
                        "tracks":affected,"evidence":evidence,"suggestion":suggestion}));
                }
            }
        };
        let mut pairs = BTreeMap::new();
        let mut attacks = 0;
        let mut empty = 0;
        for bar in window {
            empty += usize::from(bar.is_empty());
            for (&i, part) in bar {
                attacks += part.attacks.len();
                for (&j, other) in bar.range((i + 1)..) {
                    for (&a, &b) in part.pitches.iter().zip(&other.pitches) {
                        if a == 0 || b == 0 {
                            continue;
                        }
                        let counts = pairs.entry((i, j)).or_insert([0usize; 2]);
                        if a & LOW != 0 && b & LOW != 0 {
                            counts[0] += 1;
                        }
                        let high = a & !LOW;
                        if (high | high << 1 | high >> 1 | high << 2 | high >> 2) & b & !LOW != 0 {
                            counts[1] += 1;
                        }
                    }
                }
            }
        }
        let pitched: Vec<_> = active
            .iter()
            .copied()
            .filter(|&i| !tracks[i].clips.is_empty() && has_melodic_pitch(song, tracks[i].id))
            .collect();
        let samples = GRID * window.len();
        for (index, kind, suggestion) in [
            (
                0,
                "low_register_overlap",
                "保留低音线，将伴奏低音上移八度或缩短其尾音。",
            ),
            (1, "masking", "错开伴奏和主线起音，或试减伴奏电平后同窗试听。"),
        ] {
            let mut affected = vec![];
            let mut evidence = None;
            if let Some((&(i, j), counts)) = pairs
                .iter()
                .max_by_key(|(_, c)| c[index])
                .filter(|(_, c)| c[index] * 4 >= samples)
            {
                let (a, b) = (&tracks[i], &tracks[j]);
                affected = vec![a.id, b.id];
                evidence = Some(json!({"overlap_samples":counts[index],"samples":samples,
                    "faders_db":[a.mix.db,b.mix.db]}));
                if let Some(target) = trim_target(a, b) {
                    proposals.entry(target.id).or_insert_with(|| {
                        json!({
                            "tool":"propose_mix_gain","scope":"whole_track","reason":kind,
                            "args":{"track":target.id,"first_bar":start,"last_bar":finish,"delta_db":-2},
                            "batch_group":{"tool":"propose_mix_adjust","args":{
                                "track":target.id,"db":target.mix.db - 2,
                                "rationale":format!("第 {start}–{finish} 小节出现声部重叠，试降整轨 2 dB，需复测主输出并试听。")
                            }}
                        })
                    });
                }
            }
            check(kind, pitched.len() >= 2, affected, evidence, suggestion);
        }
        let motif = pitched
            .iter()
            .filter_map(|&i| repeated(window, i).map(|p| (p, i)))
            .min();
        check(
            "repeated_motif",
            !pitched.is_empty() && window.len() >= 4,
            motif.map_or(vec![], |(_, i)| vec![tracks[i].id]),
            motif.map(|(period, _)| json!({"period_bars":period,"cycles":window.len()/period})),
            "保留前句，在末次重复改变句尾节奏或落音。",
        );
        let quarters = timing.bars(start, finish).len() as f64 / TICKS_PER_BEAT as f64;
        let density = (attacks as f64 / quarters * 10.).round() / 10.;
        let sparse = empty * 2 >= window.len();
        check(
            "density",
            true,
            ids.clone(),
            (sparse || density >= 12.).then(|| json!({"empty_bars":empty,"attacks_per_quarter":density})),
            if sparse {
                "检查长留白是否刻意，必要时补入过渡声部。"
            } else {
                "删减弱拍重复起音，给主线留空。"
            },
        );
        let comparable = attacks > 0 && previous.as_ref().is_some_and(|(_, _, d)| *d > 0.);
        let contrast = previous.as_ref().and_then(|(bar, prior, d)| {
            (prior == &ids && (density - d).abs() <= 0.1 * d)
                .then(||json!({"previous_first_bar":bar,"previous_density":d,"density":density,"same_tracks":true}))
        });
        check(
            "section_contrast",
            comparable,
            ids.clone(),
            contrast,
            "核对相邻段落的层次，可在入口撤掉一层或延后进入。",
        );
        previous = Some((start, ids.clone(), density));
        segments.push(
            json!({"first_bar":start,"last_bar":finish,"section":section.map(|s|s.id),
            "tracks":ids,"attacks_per_quarter":density,"risks":hits}),
        );
        start = finish + 1;
    }
    let mut palette = BTreeMap::<_, Vec<u32>>::new();
    for &index in bars.iter().flat_map(|bar| bar.keys()).collect::<BTreeSet<_>>() {
        let track = &song.tracks[index];
        if let Some(profile) = super::instrument::track_profile(track) {
            palette.entry(profile.id).or_default().push(track.id);
        }
    }
    let count: u32 = scores.values().map(|(_, b)| b).sum();
    let scores: BTreeMap<_, _> = scores
        .into_iter()
        .map(|(kind, (checked, flagged))| (kind, (checked > 0).then(|| 100 * (checked - flagged) / checked)))
        .collect();
    Ok(
        json!({"source":query.source,"revision":song.revision,"first_bar":first,"last_bar":last,
        "active_builtin_tracks":palette,"next_bar":(last < total).then_some(last+1),"scores":scores,"segments":segments,
        "finding_count":count,"findings":findings,"mix_proposals":proposals.into_values().collect::<Vec<_>>(),
        "limitations":[
            "分数是可评估窗口中未触发规则的百分比，null 表示证据不足。每项只详列前三个风险窗口及窗内代表轨。",
            "按 MIDI 每小节 16 格中点估算，短音可能漏检。两轨同时低于 48 或在 48 以上相距不超过 2 半音，达 25% 格即提示。音频片段仅计入占用。",
            "重复只比较起音、音高和时值。段落对比只看轨道和密度，风格性重复可保留。",
            "未测量音频，遮蔽和混音建议置信度低。增益影响整轨，小节仅限定实测窗口。Agent 增益工具与 CLI batch_group 二选一，后者需另做同窗实测。候选须试听确认。"
        ]}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::song::{BAR, BuiltinInstrument, Change, Note};

    #[test]
    fn reports_overlap_and_repetition_without_changing_mix() -> Result<()> {
        let mut song = Song::empty();
        for (role, base) in [(TrackRole::Lead, 60), (TrackRole::Pad, 62)] {
            let track = song.add_track(BuiltinInstrument::Synth)?;
            song.tracks.last_mut().unwrap().role = Some(role);
            let clip = song
                .apply(Change::AddClip {
                    track,
                    start: 0,
                    length: 129 * BAR,
                })?
                .unwrap();
            for bar in 0..16 {
                for pitch in [base, base - 24] {
                    song.apply(Change::InsertNote {
                        clip,
                        note: Note {
                            id: 0,
                            pitch,
                            velocity: 80,
                            start: bar * BAR,
                            length: BAR,
                        },
                    })?;
                }
            }
        }
        let original = song.clone();
        let report = inspect(&song, Query::default())?;
        assert_eq!(report["next_bar"], 129);
        assert_eq!(report["active_builtin_tracks"]["builtin:synth/default"], json!([song.tracks[0].id, song.tracks[1].id]));
        assert_eq!(report["segments"].as_array().unwrap().len(), 16);
        assert_eq!(report["mix_proposals"][0]["args"]["track"], song.tracks[1].id);
        assert_eq!(report["mix_proposals"][0]["args"]["delta_db"], -2);
        assert_eq!(
            report["mix_proposals"][0]["batch_group"]["args"]["db"],
            song.tracks[1].mix.db - 2
        );
        for kind in [
            "masking",
            "low_register_overlap",
            "repeated_motif",
            "section_contrast",
            "density",
        ] {
            assert!(
                report["findings"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|f| f["kind"] == kind)
            );
        }
        assert_eq!(song, original);
        song.tracks[1].mix.muted = true;
        let report = inspect(
            &song,
            Query {
                first_bar: Some(2),
                last_bar: Some(8),
                ..Query::default()
            },
        )?;
        assert!(report["scores"]["masking"].is_null());
        assert_eq!(report["mix_proposals"], json!([]));
        for (first, last) in [(0, 1), (2, 1), (1, 129), (130, 130)] {
            assert!(
                inspect(
                    &song,
                    Query {
                        first_bar: Some(first),
                        last_bar: Some(last),
                        ..Query::default()
                    }
                )
                .is_err()
            );
        }
        Ok(())
    }
}
