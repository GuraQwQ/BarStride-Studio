use std::{collections::HashMap, path::Path};

use super::{
    engine::{Engine, Vst3Plugin},
    song::{AutomationLane, Change, EffectSource, PluginParameterValue, ProjectHistory, Song, Track, TrackEffect},
};
use crate::project::{Result, ensure};

fn effect_slots(effects: &[TrackEffect]) -> impl Iterator<Item = (u32, &str, Option<&str>)> {
    effects.iter().filter_map(|effect| match &effect.source {
        EffectSource::Vst3 { path, class_uid } => Some((effect.id, path.as_str(), class_uid.as_deref())),
        _ => None,
    })
}

fn migrate_parameter_ids(slot: u32, parameters: &mut [PluginParameterValue], automation: &mut [AutomationLane],
    ids: Option<&[u32]>) -> Result<()> {
    let Some(ids) = ids else { return Ok(()); };
    let parameters = parameters.iter_mut()
        .filter(|value| value.effect_id.unwrap_or(0) == slot).map(|value| &mut value.parameter);
    let lanes = automation.iter_mut()
        .filter(|lane| lane.effect_id.unwrap_or(0) == slot).map(|lane| &mut lane.parameter);
    let mut refs: Vec<_> = parameters.chain(lanes).collect();
    ensure(refs.iter().all(|index| (**index as usize) < ids.len()), "旧插件参数表不完整，保留原始引用")?;
    for index in &mut refs { **index = ids[**index as usize]; }
    Ok(())
}

fn bind_effect(effects: &mut [TrackEffect], slot: u32, path: String, uid: String) -> Result<()> {
    effects.iter_mut().find(|item| item.id == slot).ok_or("未找到效果槽")?.source =
        EffectSource::Vst3 { path, class_uid: Some(uid) };
    Ok(())
}

impl Track {
    pub(super) fn vst3_slots(&self) -> impl Iterator<Item = (u32, &str, Option<&str>)> {
        self.instrument.as_deref().map(|path| (0, path, self.instrument_uid.as_deref()))
            .into_iter().chain(effect_slots(&self.effects))
    }

    fn bind(&mut self, slot: u32, path: String, uid: String, ids: Option<&[u32]>) -> Result<()> {
        migrate_parameter_ids(slot, &mut self.plugin_parameters, &mut self.automation, ids)?;
        if slot == 0 {
            self.instrument = Some(path);
            self.instrument_uid = Some(uid);
        } else {
            bind_effect(&mut self.effects, slot, path, uid)?;
        }
        Ok(())
    }
}

impl Song {
    pub(super) fn master_vst3_slots(&self) -> impl Iterator<Item = (u32, &str, Option<&str>)> {
        effect_slots(&self.master_effects)
    }

    pub(super) fn vst3_slots(&self) -> impl Iterator<Item = (u32, u32, &str, Option<&str>)> {
        self.master_vst3_slots().map(|(slot, path, uid)| (0, slot, path, uid))
            .chain(self.tracks.iter().flat_map(|track| track.vst3_slots()
                .map(move |(slot, path, uid)| (track.id, slot, path, uid))))
    }

    fn bind_vst3(&mut self, track: u32, slot: u32, path: String, uid: String, ids: Option<&[u32]>) -> Result<()> {
        if track == 0 {
            migrate_parameter_ids(slot, &mut self.master_parameters, &mut self.master_automation, ids)?;
            bind_effect(&mut self.master_effects, slot, path, uid)
        } else {
            self.track_mut(track)?.bind(slot, path, uid, ids)
        }
    }
}

fn select(entries: &[Vst3Plugin], instrument: bool, uid: Option<&str>) -> Result<String> {
    let mut matches = entries.iter().filter(|entry| entry.instrument == instrument
        && uid.is_none_or(|id| entry.class_uid.eq_ignore_ascii_case(id)));
    let selected = matches.next().ok_or("找不到指定 VST3 类，请检查插件路径和 class_uid")?;
    ensure(matches.next().is_none(), "同文件有多个可用插件，请指定 class_uid")?;
    Ok(selected.class_uid.clone())
}

pub(super) fn resolve_edit(engine:&Engine,change: &mut Change) -> Result<()> {
    match change {
        Change::Batch { changes } => changes.iter_mut().try_for_each(|c|resolve_edit(engine,c)),
        Change::Plugin { instrument, path: Some(path), class_uid, .. } => resolve(engine,path, *instrument, class_uid),
        Change::AddEffect { source: EffectSource::Vst3 { path, class_uid }, .. } => resolve(engine,path, false, class_uid),
        _ => Ok(()),
    }
}

fn resolve(engine:&Engine,path: &str, instrument: bool, uid: &mut Option<String>) -> Result<()> {
    if let Some(uid) = uid {
        uid.make_ascii_uppercase();
    } else {
        ensure(!engine.safe_mode(),"安全模式下关闭 VST3 探测")?;
        ensure(Path::new(path).exists(), "未找到 VST3 文件")?;
        *uid = Some(select(&Engine::probe_vst3(Path::new(path))?, instrument, None)?);
    }
    Ok(())
}

// 缺少 UID 表示该槽的旧下标尚未转换。整槽转换成功后才写入 UID，重开可继续。
pub(super) fn migrate(engine: &Engine, project: &mut Song, history: &mut ProjectHistory) -> Result<()> {
    let mut catalog = HashMap::new();
    let mut tables = HashMap::new();
    let saved = history.undo.iter_mut().chain(&mut history.redo).map(|(song, _)| song);
    for song in std::iter::once(project).chain(saved) {
        let pending: Vec<_> = song.vst3_slots().filter(|(_, _, _, uid)| uid.is_none())
            .map(|(track, slot, path, _)| (track, slot, path.to_owned())).collect();
        for (track, slot, path) in pending {
            let entries = catalog.entry(path.clone()).or_insert_with(|| {
                let file = Path::new(&path);
                if file.exists() { Engine::probe_vst3(file).unwrap_or_default() } else { vec![] }
            });
            let Ok(uid) = select(entries, slot == 0, None) else { continue };
            let ids = tables.entry((path.clone(), uid.clone()))
                .or_insert_with(|| engine.vst3_parameter_ids(&path, &uid).ok());
            if let Some(ids) = ids { let _ = song.bind_vst3(track, slot, path, uid, Some(ids)); }
        }
        song.validate()?;
    }
    Ok(())
}

pub(super) fn relink(engine: &Engine, song: &mut Song, track: u32, slot: u32, path: String, uid: Option<String>) -> Result<()> {
    if track != 0 { ensure(song.track_mut(track)?.frozen.is_none(), "请先解冻轨道")?; }
    let (_, _, _, current) = song.vst3_slots().find(|(owner, id, _, _)| (*owner, *id) == (track, slot))
        .ok_or("未找到 VST3 槽")?;
    ensure(!engine.safe_mode(),"安全模式下关闭 VST3 重定位")?;
    let entries = Engine::probe_vst3(Path::new(&path))?;
    let selected = select(&entries, slot == 0, current.or(uid.as_deref()))?;
    ensure(uid.is_none_or(|id| id.eq_ignore_ascii_case(&selected)), "重定位须使用原有插件类")?;
    let ids = current.is_none().then(|| engine.vst3_parameter_ids(&path, &selected)).transpose()?;
    song.bind_vst3(track, slot, path, selected, ids.as_deref())
}

pub(super) fn check_loaded(engine: &Engine, before: &Song, after: &Song) -> Result<()> {
    let old: std::collections::HashSet<_> = before.vst3_slots().collect();
    for item in after.vst3_slots() {
        if !old.contains(&item) {
            ensure(engine.plugin_info(item.0, item.1)?["missing"] == false, "无法加载指定 VST3 类，已保留原工程")?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::song::{BuiltinInstrument, PluginParameterValue};

    #[test]
    fn master_slot_state_and_native_ids_survive_migration_and_reorder() -> Result<()> {
        use crate::studio::song::{AutomationCurve, AutomationPoint, BuiltinEffect};

        let mut song = Song::empty();
        let path = std::env::current_dir()?.join("missing.vst3").to_string_lossy().into_owned();
        let source = EffectSource::Vst3 { path: path.clone(), class_uid: None };
        let slot = song.apply(Change::AddEffect { track: 0, source })?.unwrap();
        song.apply(Change::PluginState { track: 0, slot, state: Some("AQID".into()) })?;
        song.apply(Change::PluginParameter { track: 0, value: PluginParameterValue {
            instrument: false, effect_id: Some(slot), parameter: 0, value: 400_000,
        }})?;
        song.apply(Change::SetAutomation { track: 0, lane: AutomationLane {
            instrument: false, effect_id: Some(slot), parameter: 1,
            points: vec![AutomationPoint { tick: 0, value: 500_000, curve: AutomationCurve::Step, bend: 50 }],
        }})?;
        let uid = "A".repeat(32);
        let previous = song.clone();
        assert!(song.bind_vst3(0, slot, path.clone(), uid.clone(), Some(&[66])).is_err());
        assert_eq!(song, previous);
        song.bind_vst3(0, slot, path, uid, Some(&[66, u32::MAX]))?;
        song.apply(Change::AddEffect { track: 0, source: EffectSource::Builtin { effect: BuiltinEffect::Limiter } })?;
        song.apply(Change::MoveEffect { track: 0, effect_id: slot, index: 1 })?;
        song.validate()?;
        let mut reopened: Song = serde_json::from_slice(&serde_json::to_vec(&song)?)?;
        assert_eq!(reopened.master_effects[1].state.as_deref(), Some("AQID"));
        assert_eq!(reopened.master_parameters[0].parameter, 66);
        assert_eq!(reopened.master_automation[0].parameter, u32::MAX);
        reopened.apply(Change::RemoveEffect { track: 0, effect_id: slot })?;
        assert!(reopened.master_parameters.is_empty() && reopened.master_automation.is_empty());
        assert_eq!(reopened.master_detached_automation.len(), 1);
        reopened.validate()
    }

    #[test]
    fn class_selection_and_parameter_migration() {
        let entries = ["A", "B"].map(|uid| Vst3Plugin {
            name: "FX".into(), path: "shared.vst3".into(), class_uid: uid.repeat(32),
            vendor: "test".into(), version: "1".into(), instrument: false,
        });
        assert!(select(&entries, false, None).is_err());
        assert!(select(&entries, true, Some(&entries[0].class_uid)).is_err());
        assert_eq!(select(&entries, false, Some(&"b".repeat(32))).unwrap(), entries[1].class_uid);
        let mut song = Song::empty();
        song.add_track(BuiltinInstrument::Synth).unwrap();
        let track = &mut song.tracks[0];
        for parameter in [0, 2] {
            track.plugin_parameters.push(PluginParameterValue { instrument: true, effect_id: None, parameter, value: 13 });
        }
        assert!(track.bind(0, "a".into(), "b".into(), Some(&[21])).is_err());
        assert_eq!(track.plugin_parameters[0].parameter, 0);
        track.bind(0, "a".into(), "b".into(), Some(&[21, 12, u32::MAX])).unwrap();
        assert_eq!(track.plugin_parameters[0].parameter, 21);
        assert_eq!(track.plugin_parameters[1].parameter, u32::MAX);
    }
}
