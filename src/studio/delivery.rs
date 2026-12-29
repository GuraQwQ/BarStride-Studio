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

// 只从编译进应用的出厂表取路径，绝不按照待核验清单传入的路径扫描本机。
fn bank_evidence(factory:&Path,p:&super::instrument::InstrumentProfile)->Result<Value> {
    let Some(entry)=p.sfz else {return Ok(Value::Null)};
    let resolved=super::instrument::factory_path(factory,entry);
    let bank=resolved.parent().ok_or("缺少音色目录")?;
    let (digest,bytes)=bundle_digest(bank)?;
    let receipt=super::instrument::profile_pack(p).and_then(|pack|{
        if !resolved.starts_with(factory) {return None;}
        let path=factory.parent()?.join(format!(".resource-{pack}.json"));
        let metadata=fs::symlink_metadata(&path).ok()?;
        if !metadata.is_file() || metadata.len()>4096 { return None; }
        let value:Value=serde_json::from_slice(&fs::read(path).ok()?).ok()?;
        let signature=value["signature"].as_str()?;
        let version=value["version"].as_str()?;
        (version.len()<=64 && signature.len()==64 && signature.bytes().all(|b|b.is_ascii_hexdigit()))
            .then(||json!({"version":version,"signature":signature}))
    });
    Ok(json!({"sha256":digest,"bytes":bytes,"receipt":receipt}))
}

pub(super) fn collection<'a>(
    factory:&Path,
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
    let mut profiles=BTreeSet::new();
    if session {
        super::agent::Conversations::check_package(&path.with_extension("agent.json"),&mut BTreeSet::new(),&mut profiles)?;
    }
    let mut plugins = BTreeSet::new();
    let mut packs = BTreeSet::new();
    for song in std::iter::once(current).chain(history) {
        plugins.extend(plugin_slots(song));
        collect_profiles(song,&mut profiles);
        packs.extend(
            song.tracks
                .iter()
                .filter_map(super::instrument::resource_pack),
        );
    }
    let mut instruments=Vec::new();
    for id in profiles {
        let profile=super::instrument::PROFILES.iter().find(|p|p.id==id);
        let pack=profile.and_then(super::instrument::profile_pack);
        packs.extend(pack);
        let version=profile.map(|_|super::personal::version(pack)).transpose()?;
        let evidence=profile.map(|p|bank_evidence(factory,p).unwrap_or_else(|_|json!({"unreadable":true})));
        instruments.push(json!({"id":id,"pack":pack,"version":version,"bank":evidence}));
    }
    let plugins:Vec<_>=plugins.into_iter().map(|(track,slot,name,class_uid)|json!({"track":track,"slot":slot,"name":name,"class_uid":class_uid})).collect();
    let mut report = json!({"version":1,"kind":"collection","project":name,"revision":current.revision,
        "files":entries,"skipped":skipped,"session_included":session,"plugins":plugins,"resource_packs":packs,"instruments":instruments,
        "complete":skipped.is_empty(),"copied":files.len()-skipped.len()});
    seal(&mut report)?;
    let mut output = fs::File::create_new(parent.join("collection.json"))?;
    serde_json::to_writer_pretty(&mut output, &report)?;
    output.sync_all()?;
    Ok(report)
}

fn plugin_slots(song:&Song)->impl Iterator<Item=(u32,u32,String,Option<String>)> + '_ {
    song.vst3_slots().map(|(track,slot,path,uid)|(
        track,slot,Path::new(path).file_name().unwrap_or_default().to_string_lossy().into_owned(),uid.map(str::to_owned)))
}

fn collect_profiles(song:&Song,profiles:&mut BTreeSet<String>) {
    profiles.extend(song.tracks.iter().filter_map(super::instrument::track_profile).map(|p|p.id.to_owned()));
}

// 包内文件完整性和本机可用性分开报告。核对依赖不授权加载外部插件。
pub(super) fn verify_local(wb:&Workbench,directory:&Path)->Result<Value>{
    let mut report=verify(directory)?;
    if report["kind"]=="collection" {
        let installed=super::instrument::installed_profiles(&wb.engine);
        let mut ready=true;
        let mut unverified=false;
        if let Some(rows)=report["instruments"].as_array_mut() {
            for row in rows {
                let current=installed.iter().find(|p|row["id"]==p.id);
                let status=if let Some(p)=current {
                    let pack=super::instrument::profile_pack(p);
                    if !super::instrument::samples_ready(&wb.engine,p) {"missing_samples"}
                    else if row["version"]!=super::personal::version(pack)? || row["pack"]!=json!(pack) {"version_changed"}
                    else if p.sfz.is_some() {
                        let local=bank_evidence(&wb.engine.factory_folder,p).unwrap_or_default();
                        let expected=&row["bank"];
                        let state=if !local["sha256"].is_string() {"unreadable"}
                            else if !expected["sha256"].is_string() {"version_unverified"}
                            else if expected["sha256"]!=local["sha256"] || expected["bytes"]!=local["bytes"] {"content_changed"}
                            else if pack.is_none() {"available"}
                            else if local["receipt"].is_null() || expected["receipt"].is_null() {"version_unverified"}
                            else if expected["receipt"]!=local["receipt"] || local["receipt"]["version"]!=row["version"] {"version_changed"}
                            else {"available"};
                        row["local_bank"]=local;
                        state
                    }
                    else {"available"}
                }else{"missing"};
                if status!="available" && let Some(id)=row["id"].as_str() {
                    let alternatives=super::instrument::substitutes(&wb.engine,id,&installed);
                    row["substitutes"]=json!(alternatives);
                }
                row["status"]=json!(status);
                unverified |= status=="version_unverified";
                ready &= matches!(status,"available"|"version_unverified");
            }
        }
        if let Some(plugins)=report["plugins"].as_array_mut() {
            let catalog=wb.engine.vst3_catalog().into_iter().chain(wb.engine.vst3_effects()).collect::<Vec<_>>();
            for plugin in plugins {
                let local=catalog.iter().find(|p|plugin["class_uid"]==p.class_uid && p.instrument==(plugin["slot"]==0));
                plugin["catalog_version"]=json!(local.map(|p|&p.version));
                plugin["catalog_match"]=json!(local.is_some());
            }
        }
        let external=report["plugins"].as_array().is_some_and(|v|!v.is_empty());
        report["requires_plugin_authorization"]=json!(external);
        report["factory_profiles_match"]=if report["instruments"].is_array() && (!ready || !unverified){json!(ready)}else{Value::Null};
    }
    Ok(report)
}

pub(super) fn read_manifest(manifest:&Path)->Result<Value> {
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
    Ok(doc)
}

pub(super) fn verify(directory: &Path) -> Result<Value> {
    let collected = directory.join("collection.json").try_exists()?;
    let manifest = directory.join(if collected {
        "collection.json"
    } else {
        "manifest.json"
    });
    let doc=read_manifest(&manifest)?;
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
                && doc.get("instruments").is_none_or(|list|list.as_array().is_some_and(|rows|rows.iter().all(|r|
                    r["id"].is_string() && (r["pack"].is_null() || r["pack"].is_string())
                    && (r["version"].is_null() || r["version"].is_string()))))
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
        let mut required=BTreeSet::new();
        for item in std::iter::once(&song).chain(history.undo.iter().chain(&history.redo).map(|(s,_)|s)){
            required.extend(plugin_slots(item));
        }
        let plugins=doc["plugins"].as_array().unwrap();
        ensure(plugins.len()==required.len() && plugins.iter().zip(required).all(|(p,(track,slot,name,uid))|
            p["track"]==track && p["slot"]==slot && p["name"]==name && p["class_uid"]==json!(uid)),
            "工程或历史的插件槽与清单不一致")?;
        let mut references=BTreeSet::new();
        let raw=super::project_assets::read_project_json(&path)?.ok_or("工程主体缺失")?;
        super::project_assets::gather_audio_files(&raw,&mut references);
        let mut profiles=BTreeSet::new();
        let threads=if doc["session_included"]==true {
            super::agent::Conversations::check_package(&path.with_extension("agent.json"),&mut references,&mut profiles)?
        }else{0};
        if let Some(list)=doc.get("instruments") {
            let declared=list.as_array().ok_or("音色清单格式无效")?;
            for item in std::iter::once(&song).chain(history.undo.iter().chain(&history.redo).map(|(s,_)|s)) {
                collect_profiles(item,&mut profiles);
            }
            ensure(declared.len()==profiles.len() && declared.iter().zip(profiles).all(|(item,id)|item["id"]==id),
                "工程或协作分支与音色清单不一致")?;
        }
        let declared=rows.iter().filter(|v|matches!(v["kind"].as_str(),Some("audio"|"bundle")))
            .filter_map(|v|v["file"].as_str().map(str::to_owned)).collect::<BTreeSet<_>>();
        ensure(references==declared,"工程、历史或会话引用与归集素材清单不一致")?;
        reopen=json!({"tracks":song.tracks.len(),"undo":history.undo.len(),"redo":history.redo.len(),"threads":threads});
    }
    Ok(
        json!({"directory":directory,"kind":if collected {"collection"}else{"stems"},"revision":doc["revision"],"checked":rows.len(),"reopen":reopen,
        "complete":issues.is_empty(),"issues":issues,"instruments":doc["instruments"],
            "rights_check_required":collected && rows.iter().any(|v|matches!(v["kind"].as_str(),Some("bundle"|"audio"))),
            "plugins":if collected{&doc["plugins"]}else{&Value::Null},"resource_packs":if collected{&doc["resource_packs"]}else{&Value::Null},"delivery":doc["delivery"],"preview_review_id":doc["preview_review_id"],"warnings":doc["warnings"]}),
    )
}

impl Workbench {
    pub(super) fn restore_folder(&mut self, directory: &Path, preview: bool) -> Result<Value> {
        ensure(
            fs::symlink_metadata(directory)?.is_dir(),
            "请选择备份中的素材目录",
        )?;
        if !preview {
            self.stop(None)?;
            self.invalidate_asset_save();
        }
        let folder = self.path.with_extension("barstride-audio");
        let mut scan = super::project_assets::AssetScan::new(&self.engine, &self.path);
        if preview {scan.update(&mut self.project.clone(), true);}
        else {scan.update(&mut self.project, true);}
        let mut restored = Vec::new();
        let mut unresolved = Vec::new();
        for song in self.history_songs() {
            scan.include_history(song);
        }
        let backup=fs::canonicalize(directory)?;
        let same_folder=folder.try_exists()? && backup==fs::canonicalize(&folder)?;
        let entries:Vec<_>=fs::read_dir(directory)?.collect::<std::io::Result<_>>()?;
        let staged=if same_folder && !preview{Some(tempfile::Builder::new().prefix(".restore-").tempdir_in(&folder)?)}else{None};
        let mut fallback=Vec::new();
        for asset in scan.missing() {
            match asset.restore_from(&self.engine,&folder,directory,preview) {
                Ok(())=>restored.push(asset.id().to_owned()),
                Err(e)=>fallback.push((asset,e.to_string()))
            }
        }
        // 允许包目录和唯一入口改名。对同一目录的不同入口假设复用样本摘要。
        let mut bundles=std::collections::BTreeMap::new();
        let mut ambiguous=std::collections::BTreeMap::new();
        let names:std::collections::BTreeSet<_>=fallback.iter().filter_map(|(a,_)|a.bundle_key().map(|k|k.0)).collect();
        if !names.is_empty(){
            for entry in &entries {
                if !entry.file_type()?.is_dir() {continue;}
                let path=entry.path();
                let Ok(files)=fs::read_dir(&path) else {continue};
                let sfz:Vec<_>=files.flatten().filter(|f|f.file_type().is_ok_and(|t|t.is_file())
                    && f.path().extension().is_some_and(|e|e.eq_ignore_ascii_case("sfz")))
                    .filter_map(|f|f.file_name().into_string().ok()).collect();
                if sfz.is_empty(){continue;}
                let mut hashes=std::collections::BTreeMap::new();
                for &name in &names {
                    let mut check=|actual:&str|super::project_assets::bundle_with_entry(&path,|f|{
                        if let Some(hash)=hashes.get(f){return Ok(Clone::clone(hash));}
                        let digest=super::project_assets::file_digest(f)?;
                        hashes.insert(f.to_path_buf(),digest.clone());
                        Ok(digest)
                    },||Ok(()),Some((actual,name)));
                    let actual=if sfz.iter().any(|n|n==name){name}else if sfz.len()==1{&sfz[0]}else{
                        // 多入口只给出能重建原包摘要的选项，仍由用户明确选择。
                        for actual in &sfz {
                            if let Ok((hash,size))=check(actual)
                                && fallback.iter().any(|(a,_)|a.bundle_key()==Some((name,hash.as_str(),size))) {
                                ambiguous.entry((name,hash,size)).or_insert_with(Vec::new).push(json!({
                                    "folder":entry.file_name().to_str(),"entries":[actual]}));
                            }
                        }
                        continue
                    };
                    let Ok(key)=check(actual) else {continue};
                    let identity=(name,key.0.clone(),key.1);
                    if bundles.contains_key(&identity) || !fallback.iter().any(|(a,_)|a.bundle_key()==Some((name,key.0.as_str(),key.1))){continue;}
                    let source=if let Some(stage)=&staged {
                        let copy=stage.path().join(&key.0);
                        if !copy.try_exists()? {super::user_sfz::copy_tree(&path,&copy)?;}
                        copy
                    } else {path.clone()};
                    bundles.insert(identity,(source.join(actual),path.clone()));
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
                && let Some((source,original))=bundles.get(&(entry,hash.to_owned(),size)) {
                match if preview {Ok(())} else {asset.restore(&self.engine,&folder,source)} {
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
                match if preview {Ok(())} else {asset.restore(&self.engine,&folder,source)} {
                    Ok(())=>{
                        restored.push(asset.id().to_owned());
                        matched.push(json!({"id":asset.id(),"file":original.file_name().and_then(|n|n.to_str())}));
                        continue;
                    }
                    Err(e)=>reason=e.to_string(),
                }
            }
            let entry=asset.bundle_key().map(|k|k.0);
            let alternatives=asset.bundle_key().and_then(|(name,hash,size)|ambiguous.get(&(name,hash.to_owned(),size)));
            if let Some(name)=entry {
                reason=if alternatives.is_some(){format!("未匹配入口 {name}，存在多入口目录，请逐件核对。{reason}")}
                    else {format!("入口 {name} 或采样层缺失、内容不一致。{reason}")};
            }
            unresolved.push(json!({"id":asset.id(),"asset":asset.path(),"entry":entry,"alternatives":alternatives,"reason":reason}));
        }
        drop(scan);
        if !preview {self.refresh_assets()?;}
        let planned=if preview {std::mem::take(&mut restored)} else {Vec::new()};
        Ok(
            json!({"directory":directory,"preview":preview,"planned":planned,"restored":restored,"matched_by_content":matched,"unresolved":unresolved,"complete":unresolved.is_empty()}),
        )
    }
}
