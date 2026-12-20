use super::{
    song::{
        AutomationCurve as Curve, AutomationPoint as Point, PARAMETER_SCALE, ParamRef, ParamTarget,
    },
    workbench::{History, Workbench},
};
use crate::project::{Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, schemars::JsonSchema, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Touch,
    Latch,
}

#[derive(Serialize, Clone)]
pub(super) struct Gesture {
    pub failed: bool,
    pub track: u32,
    pub target: ParamTarget,
    mode: Mode,
    #[serde(skip)]
    points: Vec<Point>,
}

fn normalized(target: ParamTarget, value: i32) -> Result<u32> {
    let ratio = match target {
        ParamTarget::Volume if (-60..=6).contains(&value) => {
            let floor = (-66f64 / 20.).exp();
            (((value - 6) as f64 / 20.).exp() - floor) / (1. - floor)
        }
        ParamTarget::Pan if (-100..=100).contains(&value) => (value + 100) as f64 / 200.,
        _ => return Err("只支持轨道音量 -60 到 6 dB、声像 -100 到 100".into()),
    };
    Ok((ratio * PARAMETER_SCALE as f64).round() as u32)
}

fn point(tick: u32, value: u32) -> Point {
    Point {
        tick,
        value,
        curve: Curve::Linear,
        bend: 50,
    }
}

impl Workbench {
    pub(super) fn write_automation(
        &mut self,
        track: u32,
        target: ParamTarget,
        mode: Mode,
        value: i32,
        release: bool,
    ) -> Result<()> {
        let clock = self.transport();
        ensure(
            clock.playing != 0
                && self.audition.is_none()
                && self.recording.is_none()
                && !self.recording_pending()
                && self.loop_range.is_none(),
            "请在正式工程非循环播放时录制自动化",
        )?;
        let tick = (clock.tick.round() as u32).min(self.project.timing().end_tick() - 1);
        let mut input = point(tick, normalized(target, value)?);
        if release && mode == Mode::Latch {
            input.curve = Curve::Step;
        }
        let reference = ParamRef { track, target };
        ensure(
            !self
                .project
                .automation_clips
                .iter()
                .any(|clip| clip.linked_to(reference)),
            "请先解除此参数的包络片段联动",
        )?;
        if let Some(g) = &self.gesture {
            ensure(!g.failed, "上次写入失败，请重试结束或取消写入")?;
            ensure(
                (g.track, g.target, g.mode) == (track, target, mode),
                "请先结束上一条自动化录制",
            )?;
            ensure(
                g.points.last().is_none_or(|p| p.tick <= tick),
                "播放头已回跳，请先结束自动化录制",
            )?;
        }
        let mut preview = self.project.clone();
        let t = preview.track_mut(track)?;
        if self.gesture.is_none()
            && tick > 0
            && let Some(lane) = t.mix_automation.iter().find(|l| l.target == target)
        {
            ensure(
                !lane.points.windows(2).any(|p| {
                    p[0].tick < tick - 1 && p[1].tick > tick - 1 && p[0].curve == Curve::Bezier
                }),
                "请在写入起点前一 tick 添加贝塞尔边界点",
            )?;
        }
        t.mix_automation.retain(|l| l.target != target);
        if target == ParamTarget::Volume {
            t.mix.db = value;
        } else {
            t.mix.pan = value;
        }
        if let Err(error) = self.engine.set_project(&preview) {
            if let Some(g) = &mut self.gesture {
                g.failed = true;
            }
            let _ = self.sync_committed();
            return Err(error);
        }
        let g = self.gesture.get_or_insert_with(|| Gesture {
            track,
            target,
            mode,
            failed: false,
            points: Vec::new(),
        });
        if g.points.last().is_some_and(|p| p.tick == tick) {
            g.points.pop();
        }
        g.points.push(input);
        if release && mode == Mode::Touch {
            self.finish_automation(false)?;
        }
        Ok(())
    }

    pub(super) fn finish_automation(&mut self, cancel: bool) -> Result<()> {
        let Some(mut g) = self.gesture.take() else {
            return Ok(());
        };
        if cancel {
            return self.sync_committed();
        }
        let mut retry = g.clone();
        let result = (|| {
            let timing = self.project.timing();
            let limit = timing.end_tick() - 1;
            let first = g.points[0].tick;
            let last = *g.points.last().unwrap();
            let end = if g.mode == Mode::Latch {
                (self.transport().tick.round() as u32)
                    .min(limit)
                    .max(last.tick)
            } else {
                last.tick
            };
            if end > last.tick {
                g.points.push(point(end, last.value));
            }
            let mut draft = self.project.clone();
            let t = draft.track_mut(g.track)?;
            let old = t
                .mix_automation
                .iter()
                .find(|l| l.target == g.target)
                .map_or(&[][..], |l| l.points.as_slice());
            let base = normalized(
                g.target,
                if g.target == ParamTarget::Volume {
                    t.mix.db
                } else {
                    t.mix.pan
                },
            )?;
            let boundary = |tick: u32| -> Result<Point> {
                let index = old.partition_point(|p| p.tick < tick);
                if let Some(p) = old.get(index)
                    && p.tick == tick
                {
                    return Ok(*p);
                }
                if index == 0 {
                    return Ok(point(tick, old.first().map_or(base, |p| p.value)));
                }
                let a = old[index - 1];
                let Some(b) = old.get(index) else {
                    return Ok(point(tick, a.value));
                };
                // 切入曲线会改变原控制点，不能让手势修改写入范围之外的形状。
                ensure(
                    a.curve != Curve::Bezier,
                    "录制边界在贝塞尔段内，请先添加边界点",
                )?;
                if a.curve == Curve::Step {
                    return Ok(Point { tick, ..a });
                }
                let x = (timing.seconds(tick) - timing.seconds(a.tick))
                    / (timing.seconds(b.tick) - timing.seconds(a.tick));
                Ok(point(
                    tick,
                    (a.value as f64 + (b.value as f64 - a.value as f64) * x).round() as u32,
                ))
            };
            let mut points: Vec<_> = old
                .iter()
                .copied()
                .filter(|p| p.tick < first.saturating_sub(1))
                .collect();
            if first > 0 {
                let mut left = boundary(first - 1)?;
                left.curve = Curve::Step;
                points.push(left);
            }
            points.append(&mut g.points);
            if end < limit {
                points.push(boundary(end + 1)?);
            }
            points.extend(old.iter().copied().filter(|p| p.tick > end + 1));
            draft.apply(
                ParamRef {
                    track: g.track,
                    target: g.target,
                }
                .change(points),
            )?;
            self.commit(draft, History::New("录制自动化".into()), false)
        })();
        if result.is_err() {
            retry.failed = true;
            self.gesture = Some(retry);
            let _ = self.sync_committed();
        }
        result
    }
}
