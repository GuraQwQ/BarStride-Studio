//! 可跨请求复核的只读依赖。引用只描述输入，不授予写权限。
use super::{
    agent_evidence::ClipRead,
    song::Song,
    tool_contract::{fault, version_id},
};
use crate::project::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReadScope {
    Project,
    Mix,
    Timeline,
    Routing,
    Assets,
    Master,
    Track {
        track: u32,
    },
    Clip {
        clip: u32,
        start: u32,
        end: u32,
    },
    Pattern {
        pattern: u32,
    },
    Section {
        section: u32,
    },
    Parameter {
        track: u32,
        instrument: bool,
        effect_id: Option<u32>,
        parameter: u32,
    },
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidenceRef {
    scope: ReadScope,
    id: String,
}

impl ReadScope {
    pub(super) fn capture(self, song: &Song) -> Result<EvidenceRef> {
        Ok(EvidenceRef {
            id: self.digest(song)?,
            scope: self,
        })
    }
    fn digest(&self, song: &Song) -> Result<String> {
        let mut sha = Sha256::new();
        sha.update(serde_json::to_vec(self)?);
        let track = |id: u32| {
            song.tracks
                .iter()
                .find(|t| t.id == id)
                .ok_or("未找到读取轨道")
        };
        let timing = (
            &song.timing_points,
            song.bpm_tenths,
            song.micros_per_quarter,
            song.time_sig_num,
            song.time_sig_den,
        );
        match *self {
            Self::Project => sha.update(serde_json::to_vec(song)?),
            Self::Mix => {
                // 效果尾音、侧链与预卷可能跨轨跨窗，混音引用保留整张播放图。
                let mut audio = song.clone();
                audio.revision = 0;
                audio.memory.clear();
                audio.creative_rules.clear();
                audio.key_signature = None;
                audio.sections.clear();
                sha.update(serde_json::to_vec(&audio)?);
            }
            Self::Timeline => sha.update(serde_json::to_vec(&timing)?),
            Self::Routing => sha.update(serde_json::to_vec(&song.routing_view())?),
            Self::Assets => sha.update(serde_json::to_vec(&song.assets)?),
            Self::Master => sha.update(serde_json::to_vec(&(
                song.master_db,
                &song.master_effects,
                &song.master_parameters,
                &song.master_automation,
                &song.master_mix_automation,
            ))?),
            Self::Track { track: id } => {
                let t = track(id)?;
                sha.update(serde_json::to_vec(&(t, timing))?);
                for c in &t.clips {
                    sha.update(serde_json::to_vec(&(
                        song.pattern(c),
                        song.clip_agent_locked(c.id),
                    ))?);
                }
            }
            Self::Clip { clip, start, end } => {
                let (_, c) = song.clip(clip).ok_or("未找到读取片段")?;
                let p = song.pattern(c);
                ensure(start < end && end <= p.length, "读取窗口超出片段范围")?;
                let notes = ClipRead::capture(song, clip, start..end)?;
                let controls: Vec<_> = p
                    .midi_controls
                    .iter()
                    .filter(|v| v.tick >= start && v.tick < end)
                    .collect();
                sha.update(serde_json::to_vec(&(notes, controls, timing))?);
            }
            Self::Pattern { pattern } => {
                let c = song
                    .tracks
                    .iter()
                    .flat_map(|t| &t.clips)
                    .find(|c| c.pattern == pattern)
                    .ok_or("未找到共享 Pattern")?;
                sha.update(serde_json::to_vec(song.pattern(c))?);
            }
            Self::Section { section } => {
                let s = song.section(section)?;
                let harmony = super::arrangement::analyze_section_harmony(song, section)?;
                sha.update(serde_json::to_vec(&(
                    s,
                    timing,
                    &harmony["chords"],
                    &harmony["bars"],
                ))?);
            }
            Self::Parameter {
                track: id,
                instrument,
                effect_id,
                parameter,
            } => {
                let actual = song.plugin_slot(id, instrument, effect_id)?;
                let (effects, values, lanes) = if id == 0 {
                    (
                        &song.master_effects,
                        &song.master_parameters,
                        &song.master_automation,
                    )
                } else {
                    let t = track(id)?;
                    if instrument {
                        sha.update(serde_json::to_vec(&(
                            &t.instrument,
                            &t.instrument_uid,
                            &t.instrument_state,
                            t.builtin_instrument,
                            t.builtin_preset,
                        ))?);
                    }
                    (&t.effects, &t.plugin_parameters, &t.automation)
                };
                let source = effects.iter().find(|e| e.id == actual);
                let value = values.iter().find(|p| {
                    p.instrument == instrument
                        && p.effect_id == effect_id
                        && p.parameter == parameter
                });
                let lane = lanes.iter().find(|p| {
                    p.instrument == instrument
                        && p.effect_id == effect_id
                        && p.parameter == parameter
                });
                sha.update(serde_json::to_vec(&(source, value, lane))?);
            }
        }
        Ok(version_id("read", &sha.finalize()))
    }
}

impl EvidenceRef {
    pub(super) fn check(&self, song: &Song) -> Result<()> {
        if self.scope.digest(song).is_ok_and(|v| v == self.id) {
            Ok(())
        } else {
            Err(fault(
                "STALE_CONTEXT",
                "inspect_resources",
                "读取依据已变化或已移除，请重新读取",
            ))
        }
    }
}

pub(super) fn capture(
    workbench: &super::workbench::Workbench,
    scopes: Vec<ReadScope>,
) -> Result<Value> {
    let song = &workbench.project;
    ensure((1..=32).contains(&scopes.len()), "每次读取 1–32 个范围")?;
    let mut slots = std::collections::HashMap::new();
    for scope in &scopes {
        if let ReadScope::Parameter {
            track,
            instrument,
            effect_id,
            parameter,
        } = *scope
        {
            let slot = song.plugin_slot(track, instrument, effect_id)?;
            let parameters = match slots.entry((track, slot)) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(workbench.engine.plugin_parameters(track, slot)?)
                }
            };
            ensure(
                parameters.iter().any(|p| p.index == parameter),
                "找不到指定的插件参数",
            )?;
        }
    }
    let refs = scopes
        .into_iter()
        .map(|scope| scope.capture(song))
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({"revision":song.revision,"read_set":refs}))
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MusicBlocks {
    pub clips: Vec<u32>,
    pub first_bar: u32,
    pub last_bar: u32,
    pub note_limit: Option<usize>,
}

impl MusicBlocks {
    pub(super) fn read(self, song: &Song) -> Result<Value> {
        let limit = self.note_limit.unwrap_or(12);
        ensure(
            (1..=16).contains(&self.clips.len()) && limit <= 32,
            "每次 1–16 个片段，每块最多 32 个样本",
        )?;
        let timing = song.timing();
        ensure(
            self.first_bar > 0
                && self.first_bar <= self.last_bar
                && self.last_bar <= timing.last_bar(),
            "请选择有效全曲小节",
        )?;
        let window = timing.bars(self.first_bar, self.last_bar);
        let mut blocks = Vec::new();
        let mut reads = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for clip in self.clips {
            ensure(seen.insert(clip), "请勿重复读取同一片段")?;
            let (track, c) = song.clip(clip).ok_or("找不到 MIDI 片段")?;
            let p = song.pattern(c);
            let start = window.start.saturating_sub(c.start);
            let end = window.end.saturating_sub(c.start).min(p.length);
            ensure(start < end, &format!("片段 #{clip} 与所选小节没有交集"))?;
            let mut notes = ClipRead::capture(song, clip, start..end)?.notes;
            notes.sort_unstable_by_key(|n| (n.start, n.pitch, n.id));
            let mut chroma = [0u32; 12];
            for n in &notes {
                chroma[n.pitch as usize % 12] += 1;
            }
            let read = ReadScope::Clip { clip, start, end }.capture(song)?;
            let rows = notes
                .iter()
                .take(limit)
                .map(|n| [n.id, n.start, n.pitch, n.length, n.velocity])
                .collect::<Vec<_>>();
            blocks.push(json!({"clip":clip,"track":track.id,"clip_start":c.start,"start":start,"end":end,
                "locked":song.clip_agent_locked(clip),"count":notes.len(),"chroma":chroma,"notes":rows,"truncated":notes.len()>limit,
                "controls":p.midi_controls.iter().filter(|v|v.tick>=start && v.tick<end).count()}));
            reads.push(read);
        }
        Ok(
            json!({"revision":song.revision,"columns":["id","clip_tick","pitch","length","velocity"],"blocks":blocks,"read_set":reads}),
        )
    }
}
