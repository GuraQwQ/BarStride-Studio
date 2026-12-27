//! 工程自身携带状态池。当前版本和两条历史栈共用它，不依赖工程外缓存。
use crate::project::{Result, ensure};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

const MIN_BYTES: usize = 4096;
const MAX_EXPANSION: usize = 512 << 20;

fn visit(doc: &mut Value, mut apply: impl FnMut(&mut Value) -> Result<()>) -> Result<()> {
    let mut song = |s: &mut Value| -> Result<()> {
        for t in s
            .get_mut("tracks")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if let Some(v) = t.get_mut("instrument_state") {
                apply(v)?;
            }
            for fx in t
                .get_mut("effects")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                if let Some(v) = fx.get_mut("state") {
                    apply(v)?;
                }
            }
        }
        for fx in s
            .get_mut("master_effects")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if let Some(v) = fx.get_mut("state") {
                apply(v)?;
            }
        }
        Ok(())
    };
    song(doc)?;
    if let Some(h) = doc.get_mut("history") {
        for key in ["undo", "redo"] {
            for row in h
                .get_mut(key)
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                if let Some(v) = row.get_mut(0) {
                    song(v)?;
                }
            }
        }
    }
    Ok(())
}

fn digest(state: &str) -> String {
    Sha256::digest(state.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

pub(super) fn pack<'a>(doc: &'a mut Value, history:impl Iterator<Item=&'a mut Value>) -> Result<()> {
    let mut pool = Map::new();
    let mut budget = MAX_EXPANSION;
    let mut collect = |v:&mut Value| -> Result<()> {
        if let Some(text) = v
            .as_str()
            .filter(|s| s.len() >= MIN_BYTES && s.len() <= budget)
        {
            budget -= text.len();
            let id = digest(text);
            if let Some(prev) = pool.get(&id) {
                ensure(prev == v, "插件状态哈希冲突")?;
            } else {
                pool.insert(id.clone(), v.take());
            }
            *v = json!({"blob":id});
        }
        Ok(())
    };
    visit(doc,&mut collect)?;
    for row in history { visit(row,&mut collect)?; }
    if !pool.is_empty() {
        doc["plugin_states"] = Value::Object(pool);
    }
    Ok(())
}

pub(super) fn unpack(doc: &mut Value) -> Result<()> {
    let Some(pool) = doc.as_object_mut().and_then(|m| m.remove("plugin_states")) else {
        return Ok(());
    };
    let pool = pool.as_object().ok_or("插件状态池格式无效")?;
    for (key, value) in pool {
        ensure(
            value.as_str().is_some_and(|s| digest(s) == *key),
            "插件状态校验失败",
        )?;
    }
    let mut budget = MAX_EXPANSION;
    visit(doc, |v| {
        if let Some(obj) = v.as_object() {
            ensure(obj.len() == 1, "插件状态引用格式无效")?;
            let state = obj
                .get("blob")
                .and_then(Value::as_str)
                .and_then(|key| pool.get(key))
                .and_then(Value::as_str)
                .ok_or("插件状态缺失")?;
            budget = budget
                .checked_sub(state.len())
                .ok_or("插件状态展开超过预算")?;
            *v = Value::String(state.to_owned());
        }
        Ok(())
    })
}

#[test]
fn shared_state_round_trip() -> Result<()> {
    let a = "A".repeat(8192);
    let song = json!({"tracks":[{"instrument_state":a,"effects":[{"state":a},{"state":"小"}]}],
        "master_effects":[{"state":"B".repeat(8192)}]});
    let mut data = song.clone();
    data["history"] = json!({"undo":[[song,"甲"]],"redo":[[song,"乙"]]});
    let original = data.clone();
    pack(&mut data,std::iter::empty())?;
    assert_eq!(data["plugin_states"].as_object().unwrap().len(), 2);
    let mut bad = data.clone();
    bad["plugin_states"][digest(&a)] = "x".into();
    assert!(unpack(&mut bad).is_err());
    let mut missing = data.clone();
    missing["tracks"][0]["instrument_state"]["blob"] = "missing".into();
    assert!(unpack(&mut missing).is_err());
    unpack(&mut data)?;
    assert_eq!(data, original);
    Ok(())
}
