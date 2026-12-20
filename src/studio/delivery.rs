//! 归集只复制工程托管内容，交付复核不加载包内的插件或工程。
use super::{
    project_assets::{bundle_digest, file_digest},
    song::Song,
    workbench::Workbench,
};
use crate::project::{Result, ensure};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, path::Path};

pub(super) fn seal(report: &mut Value) -> Result<()> {
    use sha2::{Digest, Sha256};
    let bytes = serde_json::to_vec(report)?;
    report["manifest_sha256"] = json!(super::project_assets::hex(&Sha256::digest(&bytes)));
    Ok(())
}

fn local(name: &str) -> Result<()> {
    ensure(
        !name.is_empty()
            && !name.contains(['/', '\\', ':', '\0'])
            && !name.ends_with(['.', ' '])
            && Path::new(name).file_name() == Some(name.as_ref()),
        "清单引用必须是目录内的文件名",
    )
}

fn digest(path: &Path, bundle: bool) -> Result<(String, u64)> {
    if bundle {
        ensure(fs::symlink_metadata(path)?.is_dir(), "素材包目录无效")?;
        bundle_digest(path)
    } else {
        file_digest(path)
    }
}

fn entry(folder: &Path, name: &str, kind: &str) -> Result<Value> {
    local(name)?;
    let (sha256, bytes) = digest(&folder.join(name), kind == "bundle")?;
    Ok(json!({"file":name,"kind":kind,"sha256":sha256,"bytes":bytes}))
}

pub(super) fn collection<'a>(
    path: &Path,
    current: &'a Song,
    history: impl Iterator<Item = &'a Song>,
    files: &BTreeSet<String>,
    skipped: &[Value],
    session: bool,
) -> Result<Value> {
    let parent = path.parent().ok_or("工程目录缺失")?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("工程名称不是 UTF-8")?;
    let mut entries = vec![entry(parent, name, "project")?];
    if session {
        let p = path.with_extension("agent.json");
        entries.push(entry(
            parent,
            p.file_name().unwrap().to_str().unwrap(),
            "session",
        )?);
    }
    let folder = path.with_extension("barstride-audio");
    for file in files {
        if skipped.iter().any(|s| s["path"] == *file) {
            continue;
        }
        entries.push(entry(
            &folder,
            file,
            if super::user_sfz::is_bundle(file) {
                "bundle"
            } else {
                "audio"
            },
        )?);
    }
    let mut plugins = BTreeSet::new();
    let mut packs = BTreeSet::new();
    for song in std::iter::once(current).chain(history) {
        for (track, slot, p, uid) in song.vst3_slots() {
            plugins.insert((
                track,
                slot,
                Path::new(p)
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                uid.map(str::to_owned),
            ));
        }
        packs.extend(
            song.tracks
                .iter()
                .filter_map(super::instrument::resource_pack),
        );
    }
    let plugins:Vec<_>=plugins.into_iter().map(|(track,slot,name,class_uid)|json!({"track":track,"slot":slot,"name":name,"class_uid":class_uid})).collect();
    let mut report = json!({"version":1,"kind":"collection","project":name,"revision":current.revision,
        "files":entries,"skipped":skipped,"session_included":session,"plugins":plugins,"resource_packs":packs,
        "complete":skipped.is_empty(),"copied":files.len()-skipped.len()});
    seal(&mut report)?;
    let mut output = fs::File::create_new(parent.join("collection.json"))?;
    serde_json::to_writer_pretty(&mut output, &report)?;
    output.sync_all()?;
    Ok(report)
}

pub(super) fn verify(directory: &Path) -> Result<Value> {
    let collected = directory.join("collection.json").try_exists()?;
    let manifest = directory.join(if collected {
        "collection.json"
    } else {
        "manifest.json"
    });
    let metadata = fs::symlink_metadata(&manifest)?;
    ensure(
        metadata.is_file() && metadata.len() <= 32 * 1024 * 1024,
        "清单无效或超过 32 MiB",
    )?;
    let mut doc: Value = serde_json::from_reader(fs::File::open(manifest)?)?;
    let expected = doc
        .as_object_mut()
        .and_then(|o| o.remove("manifest_sha256"))
        .ok_or("清单缺少内容摘要，请用当前版本重新生成")?;
    seal(&mut doc)?;
    ensure(
        doc["manifest_sha256"] == expected,
        "清单内容已变化，请与交付方核对原件",
    )?;
    let rows = doc["files"].as_array().ok_or("清单缺少文件列表")?;
    ensure(
        doc["version"] == 1 && !rows.is_empty(),
        "清单版本或文件列表无效",
    )?;
    let mut issues = Vec::new();
    let mut seen = BTreeSet::new();
    let mut assets = None;
    if collected {
        let project = doc["project"].as_str().ok_or("缺少工程文件名")?;
        local(project)?;
        ensure(
            doc["kind"] == "collection"
                && rows[0]["kind"] == "project"
                && rows[0]["file"] == project,
            "工程清单缺少工程主体",
        )?;
        let plugins = doc["plugins"].as_array().ok_or("缺少插件清单")?;
        ensure(
            plugins
                .iter()
                .all(|p| p["name"].is_string() && p["track"].is_u64() && p["slot"].is_u64())
                && doc["resource_packs"]
                    .as_array()
                    .is_some_and(|a| a.iter().all(Value::is_string))
                && doc["skipped"].as_array().is_some_and(|a| {
                    a.iter()
                        .all(|v| v["path"].is_string() && v["status"].is_string())
                }),
            "依赖清单格式无效",
        )?;
        let included = doc["session_included"]
            .as_bool()
            .ok_or("缺少会话归集选项")?;
        let offset = 1 + usize::from(included);
        ensure(
            rows.len() >= offset
                && doc["copied"] == rows.len() - offset
                && (!included
                    || (rows[1]["kind"] == "session"
                        && rows[1]["file"].as_str()
                            == Path::new(project).with_extension("agent.json").to_str()))
                && rows[offset..]
                    .iter()
                    .all(|e| matches!(e["kind"].as_str(), Some("audio" | "bundle"))),
            "归集清单数量或类型错误",
        )?;
        let folder = directory.join(project).with_extension("barstride-audio");
        if folder.try_exists()? {
            ensure(
                fs::symlink_metadata(&folder)?.is_dir(),
                "素材目录不能是链接",
            )?;
        }
        assets = Some(folder);
        issues.extend(
            doc["skipped"]
                .as_array()
                .ok_or("缺少归集结果")?
                .iter()
                .cloned(),
        );
    } else {
        super::render::verify_layout(&doc)?;
    }
    for row in rows {
        let name = row["file"].as_str().ok_or("缺少文件名")?;
        local(name)?;
        let kind = row["kind"].as_str().unwrap_or("");
        let folder = if collected && matches!(kind, "audio" | "bundle") {
            assets.as_deref().unwrap()
        } else {
            directory
        };
        let file = folder.join(name);
        ensure(seen.insert(file.clone()), "清单重复引用文件")?;
        let status = match digest(&file, collected && kind == "bundle") {
            Ok((sha, bytes)) if row["sha256"] == sha && row["bytes"] == bytes => continue,
            Ok(_) => "mismatch",
            Err(_) if !file.exists() => "missing",
            Err(_) => "unreadable",
        };
        issues.push(json!({"path":name,"status":status}));
    }
    if collected && issues.is_empty() && !doc["plugins"].as_array().unwrap().is_empty() {
        let path = directory.join(doc["project"].as_str().unwrap());
        let data = super::project_assets::read_project_json(&path)?.ok_or("工程主体缺失")?;
        ensure(data["portable_plugins"] == true, "工程缺少外部插件隔离标识")?;
    }
    Ok(
        json!({"directory":directory,"kind":if collected {"collection"}else{"stems"},"revision":doc["revision"],"checked":rows.len(),
        "complete":issues.is_empty(),"issues":issues,"plugins":if collected{&doc["plugins"]}else{&Value::Null},"resource_packs":if collected{&doc["resource_packs"]}else{&Value::Null},"delivery":doc["delivery"]}),
    )
}

impl Workbench {
    pub(super) fn restore_folder(&mut self, directory: &Path) -> Result<Value> {
        ensure(
            fs::symlink_metadata(directory)?.is_dir(),
            "请选择备份中的素材目录",
        )?;
        self.stop(None)?;
        let folder = self.path.with_extension("barstride-audio");
        let mut scan = super::project_assets::AssetScan::new(&self.engine, &self.path);
        scan.update(&mut self.project, true);
        let mut restored = Vec::new();
        let mut unresolved = Vec::new();
        for song in self.history_songs() {
            scan.include_history(song);
        }
        for asset in scan.missing() {
            match asset.restore_from(&self.engine, &folder, directory) {
                Ok(()) => restored.push(asset.id().to_owned()),
                Err(e) => unresolved.push(json!({"id":asset.id(),"reason":e.to_string()})),
            }
        }
        drop(scan);
        self.refresh_assets()?;
        Ok(
            json!({"directory":directory,"restored":restored,"unresolved":unresolved,"complete":unresolved.is_empty()}),
        )
    }
}
