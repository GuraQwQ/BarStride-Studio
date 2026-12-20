//! 用正式工程的乐句和鼓点生成自动化候选。已有曲线和关联自动化片段保留原状。
use super::{
    instrument::{self, InstrumentMacro as Macro},
    song::{AutomationPoint, ParamRef, ParamTarget as Target, Song, Track, TrackRole},
    workbench::{PlannedGroup, Workbench},
};
use crate::project::{Result, TICKS_PER_BEAT, ensure};
use serde_json::json;
use std::collections::BTreeMap;

pub(super) struct Contour {
    ticks: Vec<u32>,
    levels: Vec<u8>,
    kicks: Vec<u32>,
    first: u32,
}

impl Contour {
    pub(super) fn new(song: &Song, first: u32, last: u32, levels: Option<&[u8]>) -> Result<Self> {
        let timing = song.timing();
        let mut ticks: Vec<_> = (first..=last).map(|b| timing.before_bar(b)).collect();
        ticks.push(timing.bars(first, last).end.min(song.end()));
        let mut load = vec![0.0f64; ticks.len() - 1];
        let mut kicks = vec![];
        let routes = song.routing();
        for t in &song.tracks {
            if !routes.outputs.contains(&t.id) && !routes.sends.iter().any(|(id, _)| *id == t.id) {
                continue;
            }
            let kick = t.builtin_instrument.is_drum_kit()
                && instrument::track_profile(t)
                    .and_then(|p| p.drum_map)
                    .is_some_and(|map| map.contains(&(36, "底鼓")));
            for c in &t.clips {
                for n in &song.pattern(c).notes {
                    let start = c.start + n.start;
                    let end = start + n.length;
                    if end <= ticks[0] || start >= *ticks.last().unwrap() {
                        continue;
                    }
                    let i = ticks
                        .partition_point(|tick| *tick <= start)
                        .saturating_sub(1);
                    if kick && n.pitch == 36 && start >= ticks[0] {
                        kicks.push(start);
                    }
                    for j in i..load.len() {
                        if ticks[j] >= end {
                            break;
                        }
                        let held = (end.min(ticks[j + 1]) - start.max(ticks[j])) as f64
                            / (ticks[j + 1] - ticks[j]) as f64;
                        load[j] += (held + if start >= ticks[j] { 0.25 } else { 0.0 })
                            * f64::from(n.velocity)
                            / 127.;
                    }
                }
            }
        }
        kicks.sort_unstable();
        kicks.dedup();
        let levels = if let Some(values) = levels {
            ensure(
                values.len() == load.len() && values.iter().all(|&v| v <= 100),
                "每小节需一个 0–100 的能量值",
            )?;
            values.to_vec()
        } else {
            let peak = load.iter().copied().fold(0., f64::max);
            ensure(peak > 0., "没有可分析的 MIDI，请提供逐小节 energy")?;
            // 在各自段落内平滑，保留换段的能量落差。
            let mut y = vec![];
            for (i, v) in load.iter().enumerate() {
                let bar = first + i as u32;
                let reset = i == 0 || song.sections.iter().any(|s| s.start_bar == bar);
                let level = 100. * v / peak;
                y.push(if reset {
                    level.round() as u8
                } else {
                    (0.7 * level + 0.3 * f64::from(y[i - 1])).round() as u8
                });
            }
            y
        };
        Ok(Self {
            ticks,
            levels,
            kicks,
            first,
        })
    }
    pub(super) fn windows(&self) -> Vec<u32> {
        let low = self
            .levels
            .iter()
            .enumerate()
            .min_by_key(|(_, v)| *v)
            .unwrap()
            .0;
        let high = self
            .levels
            .iter()
            .enumerate()
            .max_by_key(|(_, v)| *v)
            .unwrap()
            .0;
        let mut bars = vec![self.first + low as u32, self.first + high as u32];
        bars.dedup();
        bars
    }
    pub(super) fn report(&self) -> serde_json::Value {
        json!({"energy":self.levels,"kick_count":self.kicks.len(),"measured_bars":self.windows()})
    }

    pub(super) fn plan(&self, wb: &Workbench, t: &Track, b: bool) -> Result<Vec<PlannedGroup>> {
        let start = self.ticks[0];
        let end = *self.ticks.last().unwrap() - 1;
        ensure(end > start + 2, "自动化窗口过短")?;
        let backing = matches!(
            t.role,
            Some(TrackRole::Pad | TrackRole::Chords | TrackRole::Fx)
        );
        let bass = t.role == Some(TrackRole::Bass);
        let mut changes = vec![];
        let mut targets = vec![];
        let mut lane = |target: Target, base: f64, depth: f64, duck: bool| {
            if t.mix_automation.iter().any(|x| x.target == target)
                || t.automation.iter().any(|x| x.target() == target)
                || t.detached_automation.iter().any(|x| x.target == target)
            {
                return;
            }
            let mut points = BTreeMap::new();
            let strength = if b { 1.0 } else { 0.52 };
            let distance = depth * strength;
            let value = |i: usize| base + distance * (f64::from(self.levels[i]) / 100. - 0.5);
            for (i, pair) in self.ticks.windows(2).enumerate() {
                let ramp = ((pair[1] - pair[0]) / 5).min(TICKS_PER_BEAT / 2);
                points.insert(pair[0] + ramp, value(i));
                points.insert((pair[1] - ramp).min(end), value(i));
            }
            if duck {
                for &tick in &self.kicks {
                    let i = self.ticks.partition_point(|x| *x <= tick) - 1;
                    let recovery = tick.saturating_add(TICKS_PER_BEAT / 3).min(end);
                    if recovery <= tick + 1 {
                        continue;
                    }
                    while let Some((&key, _)) = points.range(tick..=recovery).next() {
                        points.remove(&key);
                    }
                    points.insert(tick.saturating_sub(24).max(start), value(i));
                    points.insert(
                        (tick + 12).min(recovery - 1),
                        value(i) - strength * if bass { 3.0 } else { 1.6 },
                    );
                    points.insert(recovery, value(i));
                }
            }
            points.insert(start, base);
            points.insert(end, base);
            let norm = |v: f64| match target {
                Target::Volume | Target::Send { .. } => fader(v),
                _ => v.clamp(0., 1.),
            };
            let points: Vec<_> = points
                .into_iter()
                .map(|(tick, v)| AutomationPoint {
                    tick,
                    value: (norm(v) * 1_000_000.).round() as u32,
                    curve: Default::default(),
                    bend: 50,
                })
                .collect();
            if points.iter().all(|p| p.value == points[0].value) {
                return;
            }
            targets.push(match target {
                Target::Macro { id } => id.label().into(),
                Target::Volume => {
                    if duck && !self.kicks.is_empty() {
                        "音量与底鼓闪避".to_string()
                    } else {
                        "音量".to_string()
                    }
                }
                Target::Send { bus } => format!("发送到总线 #{bus}"),
                Target::Plugin { parameter, .. } => format!("Surge XT 参数 #{parameter}"),
                _ => unreachable!(),
            });
            changes.push(
                ParamRef {
                    track: t.id,
                    target,
                }
                .change(points),
            );
        };
        if t.instrument_uid
            .as_deref()
            .is_some_and(super::surge::is_surge)
        {
            let params = instrument::parameters(wb, &wb.project, t.id)?;
            for (name, depth) in [
                ("A Filter 1 Cutoff", 0.20),
                ("A Amp EG Release", -0.08),
                ("Send FX 1 Return", -0.12),
            ] {
                if let Some(p) = params
                    .iter()
                    .find(|p| p.name == name && p.writable && p.automatable)
                {
                    lane(
                        Target::Plugin {
                            effect_id: None,
                            parameter: p.index,
                        },
                        p.value as f64,
                        depth,
                        false,
                    );
                }
            }
        } else {
            for (id, base) in instrument::macro_values(t) {
                let depth = match id {
                    Macro::Brightness => {
                        if backing {
                            0.12
                        } else {
                            0.23
                        }
                    }
                    Macro::Space if !bass => -0.16,
                    Macro::Release => -0.09,
                    Macro::Attack => -0.06,
                    _ => continue,
                };
                lane(Target::Macro { id }, f64::from(base) / 100., depth, false);
            }
        }
        if backing || bass {
            lane(
                Target::Volume,
                f64::from(t.mix.db),
                if backing { 2.6 } else { 0.8 },
                true,
            );
        }
        if backing {
            for send in &t.sends {
                lane(Target::Send { bus: send.bus }, send.db as f64, -3., false);
            }
        }
        ensure(
            !changes.is_empty(),
            "目标曲线已有自动化、音色不支持或没有可用的能量变化",
        )?;
        Ok(vec![PlannedGroup {
            title: format!(
                "轨道 #{} · {}",
                t.id,
                if b { "段落起伏" } else { "细微动态" }
            ),
            rationale: format!(
                "按小节能量调制 {}。窗口两端恢复基值，保留已有曲线。",
                targets.join("、")
            ),
            depends_on: vec![],
            changes,
        }])
    }
}

// 引擎将归一化音量映射到 Tracktion −60 至 +6 dB 的推子行程。
pub(super) fn fader(db: f64) -> f64 {
    let lo = (-66.0_f64 / 20.).exp();
    ((((db.clamp(-60., 6.) - 6.) / 20.).exp() - lo) / (1. - lo)).clamp(0., 1.)
}
#[test]
fn contour_preserves_sections_and_only_counts_mapped_kicks() -> Result<()> {
    use super::song::{BAR, BuiltinInstrument, Change, Note, Section};
    let mut song = Song::empty();
    let id = song.add_track(BuiltinInstrument::DrumKit)?;
    let clip = song
        .apply(Change::AddClip {
            track: id,
            start: 0,
            length: BAR * 3,
        })?
        .unwrap();
    for (bar, pitch) in [(0, 36), (0, 38), (2, 36)] {
        song.apply(Change::InsertNote {
            clip,
            note: Note {
                id: 0,
                pitch,
                start: bar * BAR,
                length: 200,
                velocity: 80,
            },
        })?;
    }
    song.sections.push(Section {
        id: 99,
        name: "留白".into(),
        start_bar: 2,
        bars: 1,
        chords: None,
    });
    let c = Contour::new(&song, 1, 3, None)?;
    assert_eq!(c.kicks, vec![0, 2 * BAR]);
    assert_eq!(c.windows(), [2, 1]);
    assert_eq!(c.levels[1], 0);
    assert!(Contour::new(&song, 1, 3, Some(&[0, 99])).is_err());
    assert_eq!(fader(6.), 1.);
    assert_eq!(fader(-60.), 0.);
    Ok(())
}
