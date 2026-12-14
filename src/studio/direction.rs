use super::{song::Song, tool_contract::fault};
use crate::project::{Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub track: u32,
    #[serde(default)]
    pub preserve_melody: bool,
    #[serde(default)]
    pub hold_mix: bool,
    pub pitch: Option<[u8; 2]>,
    pub max_velocity: Option<u8>,
    #[serde(default)]
    pub style: String,
}

pub(super) fn validate(song: &Song) -> Result<()> {
    let mut ids = std::collections::BTreeSet::new();
    ensure(song.creative_rules.len() <= 64, "创作约束最多设 64 条")?;
    for r in &song.creative_rules {
        ensure(
            ids.insert(r.track) && song.tracks.iter().any(|t| t.id == r.track),
            "约束轨道重复或不存在",
        )?;
        ensure(
            r.pitch.is_none_or(|[a, b]| a <= b && b <= 127)
                && r.max_velocity.is_none_or(|n| (1..=127).contains(&n))
                && r.style.chars().count() <= 160,
            "请检查音域、力度上限和风格提示",
        )?;
    }
    Ok(())
}

// 手工编辑不受此限制。对比候选前后，保留原本已超出音域的未改动音符。
pub(super) fn check(base: &Song, after: &Song) -> Result<()> {
    for r in &base.creative_rules {
        let conflict = |why: &str| {
            fault(
                "OUT_OF_SCOPE",
                "inspect_song",
                &format!("轨道 #{} 的创作约束冲突，{why}", r.track),
            )
        };
        let a = base
            .tracks
            .iter()
            .find(|t| t.id == r.track)
            .ok_or("约束轨道已移除")?;
        let b = after
            .tracks
            .iter()
            .find(|t| t.id == r.track)
            .ok_or_else(|| conflict("不能移除受保护轨道"))?;
        if r.hold_mix && (a.mix != b.mix || a.mix_automation != b.mix_automation) {
            return Err(conflict("请保留音量、声像及混音自动化"));
        }
        if r.preserve_melody && a.clips.len() != b.clips.len() {
            return Err(conflict("请保留旋律片段"));
        }
        if !r.preserve_melody && r.pitch.is_none() && r.max_velocity.is_none() {
            continue;
        }
        for clip in &b.clips {
            let old = a
                .clips
                .iter()
                .find(|c| c.id == clip.id && c.start == clip.start);
            let prior = old.map(|c| &base.pattern(c).notes);
            let notes = &after.pattern(clip).notes;
            if prior.is_some_and(|n| n == notes) {
                continue;
            }
            if r.preserve_melody && prior.is_none_or(|n| n.len() != notes.len()) {
                return Err(conflict("请保留旋律音符与位置"));
            }
            let by_id = prior
                .into_iter()
                .flatten()
                .map(|n| (n.id, n))
                .collect::<std::collections::HashMap<_, _>>();
            for n in notes {
                let old = by_id.get(&n.id);
                if old.is_some_and(|x| *x == n) {
                    continue;
                }
                if r.preserve_melody
                    && old.is_none_or(|x| {
                        x.pitch != n.pitch || x.start != n.start || x.length != n.length
                    })
                {
                    return Err(conflict("请保留旋律音高、起音与时值"));
                }
                if r.pitch
                    .is_some_and(|[lo, hi]| !(u32::from(lo)..=u32::from(hi)).contains(&n.pitch))
                    || r.max_velocity.is_some_and(|v| n.velocity > u32::from(v))
                {
                    return Err(conflict(&format!(
                        "片段 #{} 的 tick {} 超出音域或力度限制",
                        clip.id, n.start
                    )));
                }
            }
        }
    }
    Ok(())
}
