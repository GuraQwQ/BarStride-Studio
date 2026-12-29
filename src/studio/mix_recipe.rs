use super::song::{
    AutomationPoint, PARAMETER_SCALE, ParamRef, ParamTarget, Song, TIMELINE_END, valid_automation_points,
};
use crate::project::{Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutomationClip {
    pub id: u32,
    name: String,
    points: Vec<AutomationPoint>,
    links: Vec<Mapping>,
}

#[derive(schemars::JsonSchema, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mapping {
    reference: ParamRef,
    start: u32,
    low: u32,
    high: u32,
}

#[derive(schemars::JsonSchema, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum AutomationClipEdit {
    Save { name: String, points: Vec<AutomationPoint> },
    Place { id: u32, #[serde(flatten)] mapping: Mapping, linked: bool },
    Update { id: u32, points: Vec<AutomationPoint> },
    Unlink { id: u32, reference: ParamRef, start: u32 },
    Remove { id: u32 },
}

fn relative(mut points: Vec<AutomationPoint>) -> Result<Vec<AutomationPoint>> {
    ensure(points.len() >= 2 && valid_automation_points(&points), "请选择至少两个按时间排列的有效自动化点")?;
    let first = points[0].tick;
    for p in &mut points {
        p.tick -= first;
    }
    Ok(points)
}

impl AutomationClip {
    pub(super) fn remap(&mut self, positions:impl Fn(u32,u32,u32)->Result<Vec<u32>>)->Result<()> {
        let length=self.points.last().ok_or("自动化片段为空")?.tick;
        for link in std::mem::take(&mut self.links) {
            for start in positions(link.reference.track,link.start,link.start+length)? {
                self.links.push(Mapping {start,..link.clone()});
            }
        }
        Ok(())
    }

    pub(super) fn linked_to(&self, reference:ParamRef)->bool {
        self.links.iter().any(|link|link.reference==reference)
    }

    pub(super) fn validate(&self) -> Result<()> {
        ensure(!self.name.trim().is_empty() && self.name.chars().count() <= 64, "片段名须为 1 至 64 字")?;
        ensure(self.points.len() >= 2 && self.points[0].tick == 0 && valid_automation_points(&self.points),
            "自动化片段的包络无效")?;
        for link in &self.links {
            link.validate(&self.points)?;
        }
        Ok(())
    }
}

impl Mapping {
    fn validate(&self, points: &[AutomationPoint]) -> Result<()> {
        ensure(self.low <= PARAMETER_SCALE && self.high <= PARAMETER_SCALE
            && self.start <= TIMELINE_END - points.last().unwrap().tick, "映射范围或放置位置无效")
    }

    fn map(&self, p: &AutomationPoint) -> AutomationPoint {
        let scale = u64::from(PARAMETER_SCALE);
        let x = u64::from(p.value);
        let value = ((u64::from(self.low) * (scale - x) + u64::from(self.high) * x + scale / 2) / scale) as u32;
        AutomationPoint { tick: self.start + p.tick, value, ..*p }
    }

    fn write(&self, song: &mut Song, old: &[AutomationPoint], points: &[AutomationPoint],
        check: &impl Fn(u32, u32, u32) -> Result<()>) -> Result<()> {
        self.validate(points)?;
        let ParamRef { track, target } = self.reference;
        let (plugins, mix) = if track == 0 {
            (&song.master_automation, &song.master_mix_automation)
        } else {
            let t = song.tracks.iter().find(|t| t.id == track).ok_or("关联轨道已移除，请先解除关联")?;
            ensure(t.frozen.is_none() || !(target.pre_fader() || matches!(target, ParamTarget::Plugin { .. })),
                "请先解冻关联轨道")?;
            (&t.automation, &t.mix_automation)
        };
        let mut lane = if let ParamTarget::Plugin { effect_id, parameter } = target {
            let slot = song.plugin_slot(track, effect_id.is_none(), effect_id)?;
            check(track, slot, parameter)?;
            plugins.iter().find(|l| l.target() == target).map(|l| l.points.clone())
        } else {
            mix.iter().find(|l| l.target == target).map(|l| l.points.clone())
        }.unwrap_or_default();
        // 联动只替换上次投影的原点，避免覆盖手工改动及相邻片段。
        let begin = lane.partition_point(|p| p.tick < self.start);
        if let Some(last) = old.last() {
            let end = lane.partition_point(|p| p.tick <= self.start + last.tick);
            ensure(lane[begin..end].iter().copied().eq(old.iter().map(|p| self.map(p))),
                "关联片段已手工修改，请先解除关联")?;
            lane.drain(begin..end);
        }
        let end = self.start + points.last().unwrap().tick;
        ensure(lane.get(begin).is_none_or(|p| p.tick > end), "目标区间已有自动化点，请换一个位置")?;
        lane.extend(points.iter().map(|p| self.map(p)));
        song.apply(self.reference.change(lane))?;
        Ok(())
    }
}

impl Song {
    pub(super) fn edit_automation_clip(&mut self, edit: AutomationClipEdit,
        check: impl Fn(u32, u32, u32) -> Result<()>) -> Result<u32> {
        use AutomationClipEdit::*;
        let find = |song: &Self, id| song.automation_clips.iter().position(|clip| clip.id == id)
            .ok_or("未找到自动化片段");
        match edit {
            Save { name, points } => {
                let clip = AutomationClip { id: self.allocate()?, name: name.trim().to_owned(),
                    points: relative(points)?, links: vec![] };
                clip.validate()?;
                let id = clip.id;
                self.automation_clips.push(clip);
                Ok(id)
            }
            Place { id, mapping, linked } => {
                let index = find(self, id)?;
                let points = self.automation_clips[index].points.clone();
                mapping.write(self, &[], &points, &check)?;
                if linked {
                    self.automation_clips[index].links.push(mapping);
                }
                Ok(id)
            }
            Update { id, points } => {
                let index = find(self, id)?;
                let clip = self.automation_clips[index].clone();
                let points = relative(points)?;
                for link in clip.links {
                    link.write(self, &clip.points, &points, &check)?;
                }
                self.automation_clips[index].points = points;
                Ok(id)
            }
            Unlink { id, reference, start } => {
                let index = find(self, id)?;
                let links = &mut self.automation_clips[index].links;
                let position = links.iter().position(|m| m.reference == reference && m.start == start)
                    .ok_or("未找到关联实例")?;
                links.remove(position);
                Ok(id)
            }
            Remove { id } => {
                let index = find(self, id)?;
                self.automation_clips.remove(index);
                Ok(id)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn linked_envelopes_roundtrip_without_overwriting_manual_points() -> Result<()> {
        let mut song = Song::empty();
        let target = ParamRef { track: 0, target: ParamTarget::Volume };
        let apply = |song: &mut Song, edit| -> Result<_> {
            let mut pending = song.clone();
            let id = pending.edit_automation_clip(serde_json::from_value(edit)?, |_, _, _| unreachable!())?;
            pending.validate()?;
            *song = pending;
            Ok(id)
        };
        let points = json!([{"tick":80,"value":0,"curve":"bezier","bend":-50},{"tick":120,"value":1000000}]);
        let id = apply(&mut song, json!({"op":"save","name":"渐强","points":points}))?;
        let place = |start: u32, linked: bool| json!({"op":"place","id":id,"reference":target,
            "start":start,"low":800000,"high":200000,"linked":linked});
        apply(&mut song, place(40, true))?;
        apply(&mut song, place(120, false))?;
        apply(&mut song, place(200, true))?;
        assert!(apply(&mut song, place(25, false)).is_err());
        song = serde_json::from_slice(&serde_json::to_vec(&song)?)?;
        let updated = json!({"op":"update","id":id,"points":[{"tick":0,"value":500000},{"tick":40,"value":0}]});
        apply(&mut song, updated.clone())?;
        let lane = &song.master_mix_automation[0].points;
        assert_eq!(lane.iter().map(|p| p.value).collect::<Vec<_>>(), [500000,800000,800000,200000,500000,800000]);
        assert_eq!(lane[2].bend, -50);
        song.master_mix_automation[0].points[4].value = 123;
        let before = song.clone();
        assert!(apply(&mut song, json!({"op":"update","id":id,"points":points})).is_err());
        assert_eq!(song, before);
        apply(&mut song, json!({"op":"unlink","id":id,"reference":target,"start":200}))?;
        apply(&mut song, updated)?;
        apply(&mut song, json!({"op":"remove","id":id}))?;
        assert_eq!(song.master_mix_automation, before.master_mix_automation);
        Ok(())
    }
}
