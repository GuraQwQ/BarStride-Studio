//! 参数语义仅来自受控内置定义、用户明确绑定的类与版本、宿主元数据。
use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{
    engine::PluginParameter,
    song::{BuiltinEffect, EffectSource, PARAMETER_SCALE, Song},
    tool_contract::version_id,
};
use crate::project::{Result, ensure};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    class_uid: String,
    version: String,
    parameters: BTreeMap<String, Definition>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Definition {
    role: String,
    unit: Option<String>,
    min: Option<f64>,
    max: Option<f64>,
    curve: Option<String>,
}

fn configured() -> Result<Vec<Profile>> {
    let Some(path) = std::env::var_os("BARSTRIDE_PLUGIN_PROFILES") else {
        return Ok(vec![]);
    };
    let file = std::fs::File::open(path)?;
    ensure(file.metadata()?.len() <= 1024 * 1024, "插件档案超过 1 MiB")?;
    let profiles: Vec<Profile> = serde_json::from_reader(std::io::BufReader::new(file))?;
    let mut ids = std::collections::HashSet::new();
    for profile in &profiles {
        ensure(
            !profile.version.trim().is_empty()
                && !profile.class_uid.trim().is_empty()
                && ids.insert((profile.class_uid.to_ascii_lowercase(), &profile.version)),
            "插件档案身份缺失或重复",
        )?;
        for (id, def) in &profile.parameters {
            ensure(
                !id.is_empty() && !def.role.trim().is_empty() && def.role.len() <= 128,
                "插件参数角色无效",
            )?;
            match (def.min, def.max, def.curve.as_deref()) {
                (None, None, None) => (),
                (Some(lo), Some(hi), Some(kind))
                    if lo < hi
                        && (hi - lo).is_finite()
                        && def
                            .unit
                            .as_deref()
                            .is_some_and(|v| !v.is_empty() && v.len() <= 32)
                        && (kind == "linear" || (kind == "log" && lo > 0.)) =>
                {
                    ()
                }
                _ => return Err("插件档案须同时声明有效单位、范围和 linear 或 log 映射".into()),
            }
        }
    }
    Ok(profiles)
}

pub(super) fn describe(
    song: &Song,
    track: u32,
    slot: u32,
    items: &mut [PluginParameter],
) -> Result<Value> {
    let target = song.tracks.iter().find(|t| t.id == track);
    let effects = if track == 0 {
        Some(&song.master_effects)
    } else {
        target.map(|t| &t.effects)
    };
    let effect = effects
        .and_then(|fx| fx.iter().find(|f| f.id == slot))
        .map(|fx| &fx.source);
    let builtin = match effect {
        Some(EffectSource::Builtin { effect }) => Some(*effect),
        _ => None,
    };
    let expected = match effect {
        Some(EffectSource::Vst3 { class_uid, .. }) => class_uid.as_deref(),
        _ if slot == 0 => target.and_then(|t| t.instrument_uid.as_deref()),
        _ => None,
    };
    let uid = items.first_mut().and_then(|p| p.class_uid.take());
    let version = items.first_mut().and_then(|p| p.plugin_version.take());
    let matched = expected
        .zip(uid.as_deref())
        .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b));
    let configured = if matched { configured() } else { Ok(vec![]) };
    let mapping = configured.as_ref().ok().and_then(|profiles| {
        profiles.iter().find(|p| {
            uid.as_deref()
                .is_some_and(|id| id.eq_ignore_ascii_case(&p.class_uid))
                && version.as_ref() == Some(&p.version)
        })
    });
    let source = if items.is_empty() {
        "unavailable"
    } else if builtin.is_some() {
        "builtin"
    } else if mapping.is_some() {
        "user"
    } else {
        "host"
    };
    let warning = if items.is_empty() {
        Some("插件缺失或没有公开参数")
    } else if configured.is_err() {
        Some("用户档案无效，已退回宿主参数")
    } else if builtin.is_none() && !matched {
        Some("插件类无法确认，不应用用户档案")
    } else if mapping.is_none()
        && configured.as_ref().is_ok_and(|profiles| {
            profiles.iter().any(|p| {
                uid.as_deref()
                    .is_some_and(|id| id.eq_ignore_ascii_case(&p.class_uid))
            })
        })
    {
        Some("插件版本不匹配，仅支持归一化值")
    } else {
        None
    };
    let mut metadata = Vec::new();
    for p in items {
        let id = p.parameter_id.as_deref().unwrap_or_default();
        let mut role = None;
        let mut curve = None;
        if let Some(kind) = builtin {
            role = Some(id.to_owned());
            if kind == BuiltinEffect::Compressor && id == "threshold" {
                p.physical_min = Some(-40.);
                p.physical_max = Some(0.);
                curve = Some("gain_db");
            } else if kind == BuiltinEffect::Compressor && id == "ratio" {
                p.physical_min = Some(1. / 0.95);
                p.physical_max = Some(1000.);
                curve = Some("reciprocal");
            } else if p.physical_min.is_some() && p.physical_max.is_some() {
                curve = Some("linear");
            }
        } else if let Some(def) = mapping.and_then(|m| m.parameters.get(id)) {
            role = Some(def.role.clone());
            if let (Some(min), Some(max), Some(kind)) = (def.min, def.max, def.curve.as_deref()) {
                p.unit.clone_from(&def.unit);
                p.physical_min = Some(min);
                p.physical_max = Some(max);
                curve = Some(kind);
            }
        }
        p.role = role;
        p.curve = curve.map(str::to_owned);
        metadata.push(json!([
            p.index,
            id,
            p.role,
            p.unit,
            p.physical_min,
            p.physical_max,
            p.curve,
            p.writable,
            p.automatable,
            p.steps,
            p.choices
        ]));
    }
    let identity = serde_json::to_vec(&(builtin, &uid, &version, source, metadata))?;
    Ok(
        json!({"profile_id":version_id("plugin",&Sha256::digest(identity)), "source":source,
        "class_uid":uid,"version":version,"builtin":builtin,"warning":warning,"normalized_scale":PARAMETER_SCALE}),
    )
}

impl PluginParameter {
    pub(super) fn physical(&self, number: f64, unit: &str) -> Result<u32> {
        let (Some(lo), Some(hi), Some(curve)) =
            (self.physical_min, self.physical_max, self.curve.as_deref())
        else {
            return Err("该参数不支持物理值写入，请用归一化值".into());
        };
        ensure(
            self.unit.as_deref() == Some(unit) && (lo..=hi).contains(&number),
            "参数单位不匹配或物理值超出档案范围",
        )?;
        let v = match curve {
            "linear" => (number - lo) / (hi - lo),
            "log" => (number.ln() - lo.ln()) / (hi.ln() - lo.ln()),
            "gain_db" => (10_f64.powf(number / 20.) - 0.01) / 0.99,
            "reciprocal" => 1. / number / 0.95,
            _ => return Err("不支持该参数映射".into()),
        };
        ensure(v.is_finite(), "参数换算失败")?;
        Ok((v.clamp(0., 1.) * f64::from(PARAMETER_SCALE)).round() as u32)
    }
}
