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

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Input {
    track: u32,
    target: ParamTarget,
    mode: Mode,
    value: i32,
    #[serde(default)]
    release: bool,
}

#[derive(Clone, Default)]
pub(super) struct Gesture {
    pub failed: bool,
    lanes: Vec<Lane>,
    completed: Option<std::sync::Arc<super::song::Song>>,
}

#[derive(Serialize, Clone)]
struct Lane {
    closed: bool,
    pub track: u32,
    pub target: ParamTarget,
    #[serde(skip)]
    base: u32,
    mode: Mode,
    #[serde(skip)]
    points: Vec<Point>,
}

fn normalized(target: ParamTarget, value: i32) -> Result<u32> {
    let ratio = match target {
        ParamTarget::Plugin { .. } if (0..=PARAMETER_SCALE as i32).contains(&value) => {
            return Ok(value as u32);
        }
        ParamTarget::Volume | ParamTarget::Send { .. } if (-60..=6).contains(&value) => {
            let floor = (-66f64 / 20.).exp();
            (((value - 6) as f64 / 20.).exp() - floor) / (1. - floor)
        }
        ParamTarget::Pan if (-100..=100).contains(&value) => (value + 100) as f64 / 200.,
        _ => return Err("音量与发送 -60 到 6 dB、声像 -100 到 100、插件参数 0 到 1000000".into()),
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

fn lane(t: &super::song::Track, target: ParamTarget) -> &[Point] {
    t.mix_automation
        .iter()
        .find(|l| l.target == target)
        .map(|l| l.points.as_slice())
        .or_else(|| {
            t.automation
                .iter()
                .find(|l| l.target() == target)
                .map(|l| l.points.as_slice())
        })
        .unwrap_or(&[])
}

pub(super) fn mix_base(t: &super::song::Track, target: ParamTarget) -> Result<u32> {
    let value = match target {
        ParamTarget::Volume => t.mix.db,
        ParamTarget::Pan => t.mix.pan,
        ParamTarget::Send { bus } => {
            t.sends
                .iter()
                .find(|s| s.bus == bus)
                .ok_or("未找到发送")?
                .db
        }
        _ => return Err("不支持此混音参数".into()),
    };
    normalized(target, value)
}

pub(super) fn boundary(
    timing: &super::song::TimeMap,
    old: &[Point],
    base: u32,
    tick: u32,
) -> Result<Point> {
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
}

pub(super) fn splice(
    timing: &super::song::TimeMap,
    old: &[Point],
    base: u32,
    input: &[Point],
) -> Result<Vec<Point>> {
    let first = input[0].tick;
    let end = input.last().unwrap().tick;
    let limit = timing.end_tick() - 1;
    ensure(end <= limit, "写入超出时间轴")?;
    let boundary = |tick| boundary(timing, old, base, tick);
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
    points.extend_from_slice(input);
    if end < limit {
        points.push(boundary(end + 1)?);
    }
    points.extend(old.iter().copied().filter(|p| p.tick > end + 1));
    Ok(points)
}

impl Gesture {
    pub(super) fn view(&self) -> serde_json::Value {
        let mut active = serde_json::json!(
            self.lanes
                .iter()
                .rev()
                .find(|l| !l.closed)
                .or_else(|| self.lanes.last())
        );
        active["targets"] =
            serde_json::json!(self.lanes.iter().filter(|l| !l.closed).collect::<Vec<_>>());
        active["failed"] = self.failed.into();
        active
    }

    fn project(
        &self,
        project: &super::song::Song,
        finish: Option<u32>,
    ) -> Result<super::song::Song> {
        let timing = project.timing();
        let mut draft = self.completed.as_deref().unwrap_or(project).clone();
        for g in &self.lanes {
            let last = *g.points.last().ok_or("缺少自动化采样")?;
            let points = if g.closed || finish.is_some() {
                let old = lane(draft.track_mut(g.track)?, g.target);
                let mut values = g.points.clone();
                if let Some(end) = finish
                    && !g.closed
                    && g.mode == Mode::Latch
                    && end > last.tick
                {
                    values.push(point(end, last.value));
                }
                splice(&timing, old, g.base, &values)?
            } else {
                vec![point(0, last.value)]
            };
            draft.apply(
                ParamRef {
                    track: g.track,
                    target: g.target,
                }
                .change(points),
            )?;
        }
        Ok(draft)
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
        self.write_automations(vec![Input {
            track,
            target,
            mode,
            value,
            release,
        }])
    }

    pub(super) fn write_automations(&mut self, updates: Vec<Input>) -> Result<()> {
        let clock = self.transport();
        ensure(
            clock.playing != 0
                && self.audition.is_none()
                && self.recording.is_none()
                && !self.recording_pending()
                && self.loop_range.is_none(),
            "请在正式工程非循环播放时录制自动化",
        )?;
        ensure((1..=64).contains(&updates.len()), "每批录制 1–64 个目标")?;
        let tick = (clock.tick.round() as u32).min(self.project.timing().end_tick() - 1);
        let mut pass = self.gesture.clone().unwrap_or_default();
        ensure(!pass.failed, "上次写入失败，请重试结束或取消写入")?;
        let mut seen = Vec::new();
        for Input {
            track,
            target,
            mode,
            value,
            release,
        } in updates
        {
            let reference = ParamRef { track, target };
            ensure(!seen.contains(&reference), "同一批次不能重复写入同一参数")?;
            seen.push(reference);
            ensure(
                !self
                    .project
                    .automation_clips
                    .iter()
                    .any(|clip| clip.linked_to(reference)),
                "请先解除此参数的包络片段联动",
            )?;
            let mut input = point(tick, normalized(target, value)?);
            if release && mode == Mode::Latch {
                input.curve = Curve::Step;
            }
            let index = pass
                .lanes
                .iter()
                .position(|l| !l.closed && (l.track, l.target) == (track, target));
            let g = if let Some(i) = index {
                let g = &mut pass.lanes[i];
                ensure(g.mode == mode, "请先结束该参数的自动化录制再切换模式")?;
                ensure(
                    g.points.last().is_none_or(|p| p.tick <= tick),
                    "播放头已回跳，请先结束自动化录制",
                )?;
                g
            } else {
                ensure(
                    pass.lanes.iter().filter(|g| !g.closed).count() < 64,
                    "最多同时录制 64 个目标",
                )?;
                let t = self
                    .project
                    .tracks
                    .iter()
                    .find(|t| t.id == track)
                    .ok_or("找不到自动化轨道")?;
                ensure(
                    tick == 0
                        || !lane(t, target).windows(2).any(|p| {
                            p[0].tick < tick - 1
                                && p[1].tick > tick - 1
                                && p[0].curve == Curve::Bezier
                        }),
                    "请在写入起点前一 tick 添加贝塞尔边界点",
                )?;
                let base = match target {
                    ParamTarget::Volume | ParamTarget::Pan | ParamTarget::Send { .. } => {
                        mix_base(t, target)?
                    }
                    ParamTarget::Plugin {
                        effect_id,
                        parameter,
                    } => {
                        ensure(t.frozen.is_none(), "请先解冻轨道")?;
                        let slot = t.plugin_slot(effect_id.is_none(), effect_id)?;
                        let items = self.engine.plugin_parameters(track, slot)?;
                        let item =
                            super::engine::PluginParameter::resolve(&items, Some(parameter), None)?;
                        ensure(
                            item.automatable && item.writable && item.value.is_finite(),
                            "参数不支持自动化写入",
                        )?;
                        (item.value.clamp(0., 1.) * PARAMETER_SCALE as f32).round() as u32
                    }
                    _ => return Err("该目标尚未开放自动化录制".into()),
                };
                pass.lanes.push(Lane {
                    track,
                    target,
                    mode,
                    base,
                    points: vec![],
                    closed: false,
                });
                pass.lanes.last_mut().unwrap()
            };
            if g.points.last().is_some_and(|p| p.tick == tick) {
                g.points.pop();
            }
            g.points.push(input);
            g.closed = release && mode == Mode::Touch;
        }
        self.preview_pass(pass)
    }

    fn preview_pass(&mut self, mut pass: Gesture) -> Result<()> {
        if pass.lanes.is_empty() && pass.completed.is_none() {
            self.gesture = None;
            return self.sync_committed();
        }
        if pass.lanes.iter().all(|g| g.closed) {
            self.gesture = Some(pass);
            return self.finish_automation(false);
        }
        // 抬手后的片段只拼接一次，其他推子保持 Latch 时无需反复回放全部写入历史。
        if pass.lanes.iter().any(|g| g.closed) {
            let finished = Gesture {
                lanes: pass.lanes.extract_if(.., |g| g.closed).collect(),
                completed: pass.completed.take(),
                failed: false,
            };
            pass.completed = Some(std::sync::Arc::new(finished.project(&self.project, None)?));
        }
        let preview = pass.project(&self.project, None)?;
        if let Err(e) = self.engine.set_project(&preview) {
            if let Some(g) = &mut self.gesture {
                g.failed = true;
            }
            let _ = self.sync_committed();
            return Err(e);
        }
        self.gesture = Some(pass);
        Ok(())
    }

    pub(super) fn finish_target(
        &mut self,
        cancel: bool,
        track: Option<u32>,
        target: Option<ParamTarget>,
    ) -> Result<()> {
        if track.is_none() && target.is_none() {
            return self.finish_automation(cancel);
        }
        let Some(mut pass) = self.gesture.clone() else {
            return Ok(());
        };
        let tick = (self.transport().tick.round() as u32).min(self.project.timing().end_tick() - 1);
        let mut found = false;
        pass.lanes.retain_mut(|g| {
            if g.closed
                || track.is_some_and(|id| id != g.track)
                || target.is_some_and(|t| t != g.target)
            {
                return true;
            }
            found = true;
            if cancel {
                return false;
            }
            if g.mode == Mode::Latch
                && let Some(last) = g.points.last()
                && tick > last.tick
            {
                g.points.push(point(tick, last.value));
            }
            g.closed = true;
            true
        });
        ensure(found, "写入目标已变化")?;
        self.preview_pass(pass)
    }

    pub(super) fn finish_automation(&mut self, cancel: bool) -> Result<()> {
        let Some(mut pass) = self.gesture.take() else {
            return Ok(());
        };
        if cancel {
            return self.sync_committed();
        }
        let end = (self.transport().tick.round() as u32).min(self.project.timing().end_tick() - 1);
        let result = pass
            .project(&self.project, Some(end))
            .and_then(|draft| self.commit(draft, History::New("录制自动化".into()), false));
        if result.is_err() {
            pass.failed = true;
            self.gesture = Some(pass);
            let _ = self.sync_committed();
        }
        result
    }
}
