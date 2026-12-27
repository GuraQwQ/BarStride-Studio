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
    let mut reopen = Value::Null;
    if collected && issues.is_empty() {
        let path=directory.join(doc["project"].as_str().unwrap());
        let (song,history)=super::song::Song::open_project(&path,true)?;
        ensure(doc["revision"]==song.revision,"工程修订与交付清单不一致")?;
        let has_plugins=std::iter::once(&song).chain(history.undo.iter().chain(&history.redo).map(|(s,_)|s)).any(|s|s.vst3_slots().next().is_some());
        ensure(!has_plugins || history.portable,"工程缺少外部插件隔离标识")?;
        ensure(has_plugins==!doc["plugins"].as_array().unwrap().is_empty(),"插件依赖与清单不一致")?;
        let mut references=BTreeSet::new();
        let raw=super::project_assets::read_project_json(&path)?.ok_or("工程主体缺失")?;
        super::project_assets::gather_audio_files(&raw,&mut references);
        let threads=if doc["session_included"]==true {
            super::agent::Conversations::check_package(&path.with_extension("agent.json"),&mut references)?
        }else{0};
        let declared=rows.iter().filter(|v|matches!(v["kind"].as_str(),Some("audio"|"bundle")))
            .filter_map(|v|v["file"].as_str().map(str::to_owned)).collect::<BTreeSet<_>>();
        ensure(references==declared,"工程、历史或会话引用与归集素材清单不一致")?;
        reopen=json!({"tracks":song.tracks.len(),"undo":history.undo.len(),"redo":history.redo.len(),"threads":threads});
    }
    Ok(
        json!({"directory":directory,"kind":if collected {"collection"}else{"stems"},"revision":doc["revision"],"checked":rows.len(),"reopen":reopen,
        "complete":issues.is_empty(),"issues":issues,"plugins":if collected{&doc["plugins"]}else{&Value::Null},"resource_packs":if collected{&doc["resource_packs"]}else{&Value::Null},"delivery":doc["delivery"],"preview_review_id":doc["preview_review_id"],"warnings":doc["warnings"]}),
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
        self.invalidate_asset_save();
        let mut scan = super::project_assets::AssetScan::new(&self.engine, &self.path);
        scan.update(&mut self.project, true);
        let mut restored = Vec::new();
        let mut unresolved = Vec::new();
        for song in self.history_songs() {
            scan.include_history(song);
        }
        let backup=fs::canonicalize(directory)?;
        let same_folder=folder.try_exists()? && backup==fs::canonicalize(&folder)?;
        let entries:Vec<_>=fs::read_dir(directory)?.collect::<std::io::Result<_>>()?;
        let staged=if same_folder{Some(tempfile::Builder::new().prefix(".restore-").tempdir_in(&folder)?)}else{None};
        let mut fallback=Vec::new();
        for asset in scan.missing() {
            match asset.restore_from(&self.engine,&folder,directory) {
                Ok(())=>restored.push(asset.id().to_owned()),
                Err(e)=>fallback.push((asset,e.to_string()))
            }
        }
        // 入口名先筛选候选包，摘要覆盖全部相对路径和内容。恢复时再校验暂存副本。
        let mut bundles=std::collections::BTreeMap::new();
        let names:std::collections::BTreeSet<_>=fallback.iter().filter_map(|(a,_)|a.bundle_key().map(|k|k.0)).collect();
        if !names.is_empty(){
            for entry in &entries {
                let path=entry.path();
                if entry.file_type()?.is_dir()
                    && names.iter().any(|name| fs::symlink_metadata(path.join(name)).is_ok_and(|m|m.is_file()))
                    && let Ok(key)=super::project_assets::bundle_digest(&path){
                    if bundles.contains_key(&key) || !fallback.iter().any(|(a,_)|a.bundle_key().is_some_and(|(_,hash,size)| hash==key.0 && size==key.1)){continue;}
                    let source=if let Some(stage)=&staged {
                        let copy=stage.path().join(&key.0);
                        super::user_sfz::copy_tree(&path,&copy)?;
                        ensure(super::project_assets::bundle_digest(&copy)?==key,"备份已变化，请重试")?;
                        copy
                    } else {path.clone()};
                    bundles.insert(key,(source,path));
                }
            }
        }
        // 只回查所选目录第一层的普通 WAV。先筛长度，再共享一次内容校验。
        let wanted:std::collections::BTreeSet<_>=fallback.iter().filter_map(|(a,_)|a.audio_key().map(|(_,bytes)|bytes)).collect();
        let mut index=std::collections::BTreeMap::new();
        if !wanted.is_empty(){
            for entry in entries {
                let path=entry.path();
                if path.extension().is_some_and(|s|s.eq_ignore_ascii_case("wav"))
                    && fs::symlink_metadata(&path).is_ok_and(|m|m.is_file() && wanted.contains(&m.len()))
                    && let Ok((hash,_))=super::project_assets::file_digest(&path) {
                    if !fallback.iter().any(|(asset,_)|asset.audio_key().is_some_and(|(key,_)|key==hash)){continue;}
                    let source=if let Some(stage)=&staged {
                        let copy=stage.path().join(format!("{hash}.wav"));
                        if !index.contains_key(&hash) && fs::copy(&path,&copy).is_err(){continue;}
                        copy
                    }else{path.clone()};
                    index.entry(hash).or_insert((source,path));
                }
            }
        }
        let mut matched=Vec::new();
        for (asset,mut reason) in fallback {
            if let Some((entry,hash,size))=asset.bundle_key()
                && let Some((root,original))=bundles.get(&(hash.to_owned(),size)) {
                match asset.restore(&self.engine,&folder,&root.join(entry)) {
                    Ok(())=>{
                        restored.push(asset.id().to_owned());
                        matched.push(json!({"id":asset.id(),"file":original.file_name().and_then(|n|n.to_str())}));
                        continue;
                    }
                    Err(e)=>reason=e.to_string(),
                }
            }
            if let Some((hash,_))=asset.audio_key()
                && let Some((source,original))=index.get(hash){
                match asset.restore(&self.engine,&folder,source) {
                    Ok(())=>{
                        restored.push(asset.id().to_owned());
                        matched.push(json!({"id":asset.id(),"file":original.file_name().and_then(|n|n.to_str())}));
                        continue;
                    }
                    Err(e)=>reason=e.to_string(),
                }
            }
            unresolved.push(json!({"id":asset.id(),"reason":reason}));
        }
        drop(scan);
        self.refresh_assets()?;
        Ok(
            json!({"directory":directory,"restored":restored,"matched_by_content":matched,"unresolved":unresolved,"complete":unresolved.is_empty()}),
        )
    }
}
