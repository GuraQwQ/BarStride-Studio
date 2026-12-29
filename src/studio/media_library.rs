//! 素材库仅登记本机目录，试听按需解码短窗，正式导入仍走统一工程命令。
use super::{analysis, music, reference_audio, session::StudioSession, video};
use crate::project::{Result, ensure, write_file};
use base64::prelude::*;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    sync::{Arc,Mutex},
    collections::BTreeMap,
    fs,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Query {
    bank: Option<String>,
    directory: Option<PathBuf>,
    query: Option<String>,
    offset: Option<usize>,
    limit: Option<usize>,
    media_id: Option<String>,
    tick: Option<u32>,
    source_bpm: Option<f64>,
    source_key: Option<String>,
}

fn registry() -> Result<PathBuf> {
    let data =
        super::session::installed_data_directory().unwrap_or_else(|| PathBuf::from(".barstride"));
    Ok(std::path::absolute(data)?.join("media-library.json"))
}

fn banks() -> Result<BTreeMap<String, PathBuf>> {
    match fs::read(registry()?) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(e.into()),
    }
}

fn directory(root: &Path) -> Result<()> {
    ensure(
        video::local_disk(root)
            && root.file_name().is_some()
            && !root
                .components()
                .any(|p| matches!(p, std::path::Component::ParentDir)),
        "请选择本地素材目录，不能选整个磁盘",
    )?;
    for path in root.ancestors() {
        let info = fs::symlink_metadata(path)?;
        ensure(
            info.is_dir() && info.file_attributes() & 0x400 == 0,
            "素材目录不支持链接或重解析点",
        )?;
    }
    Ok(())
}

pub fn register(path: Option<PathBuf>, remove: Option<String>) -> Result<Option<String>> {
    if path.is_none() && remove.is_none() {
        return Ok(None);
    }
    let file = registry()?;
    fs::create_dir_all(file.parent().ok_or("缺少应用目录")?)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(file.with_extension("lock"))?;
    lock.try_lock().map_err(|_| "素材库正在更新，请重试")?;
    let mut map = banks()?;
    let bank = if let Some(path) = path {
        directory(&path)?;
        let id = super::project_assets::hex(&Sha256::digest(path.as_os_str().as_encoded_bytes()));
        map.insert(id.clone(), path);
        Some(id)
    } else if let Some(id) = remove {
        map.remove(&id);
        None
    } else {
        return Ok(None);
    };
    write_file(&file, |f| Ok(serde_json::to_writer(f, &map)?))?;
    Ok(bank)
}

struct Item {
    path: PathBuf,
    relative: String,
    bytes: u64,
    id: String,
}

fn media_id(path: &Path, info: &fs::Metadata) -> String {
    let hash = Sha256::new()
        .chain_update(path.as_os_str().as_encoded_bytes())
        .chain_update(info.len().to_le_bytes())
        .chain_update(info.creation_time().to_le_bytes())
        .chain_update(info.last_write_time().to_le_bytes());
    super::project_assets::hex(&hash.finalize())
}

fn hold(path: &Path, id: &str) -> Result<fs::File> {
    directory(path.parent().ok_or("素材缺少所在目录")?)?;
    let info = fs::symlink_metadata(path)?;
    ensure(
        info.is_file() && info.file_attributes() & 0x400 == 0,
        "素材不支持链接或重解析点",
    )?;
    let file = fs::File::options().read(true).share_mode(1).open(path)?;
    ensure(
        media_id(path, &file.metadata()?) == id,
        "素材已变化，请刷新目录",
    )?;
    Ok(file)
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    bank: String,
    media_id: String,
}

impl Selection {
    pub(super) fn hold(&self, path: &Path) -> Result<fs::File> {
        let map = banks()?;
        let root = map.get(&self.bank).ok_or("素材库不存在")?;
        ensure(path.starts_with(root), "素材不在所选目录中")?;
        hold(path, &self.media_id)
    }
}

struct Index {
    root:PathBuf,
    watch:super::workbench::BundleWatch,
    items:Arc<Vec<Item>>,
}

// 只复用最近一个目录。先监听再扫描，扫描期间的变化也会让下次查询重新建表。
fn indexed(root:&Path)->Result<Arc<Vec<Item>>> {
    static INDEX:Mutex<Option<Index>>=Mutex::new(None);
    directory(root)?;
    if let Some(index)=INDEX.lock().unwrap_or_else(|e|e.into_inner()).as_ref()
        && index.root==root && index.watch.unchanged() {
        return Ok(index.items.clone());
    }
    let watch=super::workbench::BundleWatch::start(root);
    let items=Arc::new(files(root)?);
    *INDEX.lock().unwrap_or_else(|e|e.into_inner())=watch.map(|watch|Index{
        root:root.to_owned(),watch,items:items.clone()
    });
    Ok(items)
}

fn files(root: &Path) -> Result<Vec<Item>> {
    let mut queue = vec![root.to_owned()];
    let mut found = Vec::new();
    let mut scanned = 0;
    while let Some(dir) = queue.pop() {
        for entry in fs::read_dir(dir)? {
            scanned += 1;
            ensure(scanned <= 200000, "目录超过二十万项，请选更小的子目录")?;
            let entry = entry?;
            let info = entry.metadata()?;
            if info.file_attributes() & 0x400 != 0 {
                continue;
            }
            let path = entry.path();
            if info.is_dir() {
                queue.push(path);
                continue;
            }
            if !info.is_file()
                || !path.extension().and_then(|s| s.to_str()).is_some_and(|s| {
                    matches!(
                        s.to_ascii_lowercase().as_str(),
                        "wav" | "ogg" | "oga" | "mp3" | "flac"
                    )
                })
            {
                continue;
            }
            let relative = path.strip_prefix(root)?.to_string_lossy().into_owned();
            found.push(Item {
                id: media_id(&path, &info),
                path,
                relative,
                bytes: info.len(),
            });
        }
    }
    found.sort_unstable_by(|a, b| a.relative.cmp(&b.relative));
    Ok(found)
}

// 大小调不同时按关系调匹配音集，保持原来的音程关系。
fn key(text: &str) -> Option<i32> {
    let (root, _) = music::pitch_class(text.trim())?;
    let scale = music::key_scale(text.trim())?;
    let minor = scale.contains(&((root as i32 + 3) % 12));
    Some((root as i32 + if minor { 3 } else { 0 }) % 12)
}

fn shift(source: &str, target: &str) -> Option<i32> {
    Some((key(target)? - key(source)? + 6).rem_euclid(12) - 6)
}

fn name_tags(stem: &str) -> (Option<f64>, Option<String>) {
    let mut bpm = None;
    let mut tonic = None;
    let words: Vec<_> = stem
        .split(|c: char| !c.is_alphanumeric() && !"#♯♭.".contains(c))
        .filter(|s| !s.is_empty())
        .collect();
    for (i, word) in words.iter().copied().enumerate() {
        let lower = word.to_ascii_lowercase();
        if let Some(token) = lower
            .strip_suffix("bpm")
            .filter(|s| !s.is_empty())
            .or_else(|| {
                words
                    .get(i + 1)
                    .is_some_and(|w| w.eq_ignore_ascii_case("bpm"))
                    .then_some(word)
            })
        {
            bpm = token
                .parse()
                .ok()
                .filter(|x| (20.0..=300.).contains(x))
                .or(bpm);
        } else if key(word).is_some() {
            tonic = Some(
                words
                    .get(i + 1)
                    .map(|quality| format!("{word} {quality}"))
                    .filter(|name| key(name).is_some())
                    .unwrap_or_else(|| word.to_owned()),
            );
        }
    }
    (bpm, tonic)
}

pub struct Browse {
    query: Query,
    bpm: f64,
    target: String,
    desktop: bool,
}

fn target_at(song: &super::song::Song, tick: u32) -> Result<(f64, String)> {
    let map = song.timing();
    ensure(tick <= map.end_tick(), "试听位置超出工程")?;
    let micros = map
        .points
        .iter()
        .rev()
        .find(|p| p.tick <= tick)
        .map_or(map.micros_per_quarter, |p| p.micros_per_quarter);
    Ok((
        60_000_000. / f64::from(micros),
        song.key_signature.clone().unwrap_or_default(),
    ))
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MatchTiming {
    tick: u32,
    source_bpm: f64,
    source_key: Option<String>,
}

impl MatchTiming {
    pub(super) fn inspect(self, song: &super::song::Song) -> Result<Value> {
        ensure(
            (20.0..=300.0).contains(&self.source_bpm),
            "请给出 20–300 的源速度",
        )?;
        let (bpm, key) = target_at(song, self.tick)?;
        let shift = self.source_key.and_then(|s| shift(&s, &key));
        Ok(
            json!({"target_bpm":bpm,"target_key":key,"tempo_ratio":bpm/self.source_bpm,"semitones":shift}),
        )
    }
}

impl StudioSession {
    pub fn prepare_library(&self, query: Query, desktop: bool) -> Result<Browse> {
        ensure(
            !desktop || query.directory.is_none(),
            "请先通过文件夹选择器登记素材库",
        )?;
        let (bpm, target) = target_at(&self.workbench.project, query.tick.unwrap_or_default())?;
        Ok(Browse {
            query,
            bpm,
            target,
            desktop,
        })
    }
    pub fn browse_media(&self, query: Query) -> Result<Value> {
        self.prepare_library(query, false)?.read()
    }
}

impl Browse {
    pub fn read(self) -> Result<Value> {
        let q = &self.query;
        let (first, limit) = (q.offset.unwrap_or(0), q.limit.unwrap_or(40));
        ensure(
            (1..=100).contains(&limit) && !(q.bank.is_some() && q.directory.is_some()),
            "每页 1–100 项，库 ID 和目录只能指定一项",
        )?;
        let map = if q.directory.is_none() {
            banks()?
        } else {
            BTreeMap::new()
        };
        let banks: Vec<_> = map
            .iter()
            .map(|(id, path)| json!({"id":id,"name":path.file_name().and_then(|s|s.to_str())}))
            .collect();
        let root = match &q.bank {
            Some(id) => Some(map.get(id).ok_or("素材库不存在")?),
            None => q.directory.as_ref(),
        };
        let list=root.map(|path|indexed(path)).transpose()?.unwrap_or_default();
        let filter=q.query.as_deref().unwrap_or_default().trim().to_lowercase();
        let matches=|item:&&Item|filter.is_empty() || item.relative.to_lowercase().contains(&filter);
        let total=if filter.is_empty() {list.len()}else{list.iter().filter(matches).count()};
        let mut items = Vec::new();
        for item in list.iter().filter(matches).skip(first).take(limit) {
            let mut row = json!({"id":item.id,"name":item.relative,"bytes":item.bytes});
            if self.desktop {
                row["path"] = json!(item.path);
            }
            items.push(row);
        }
        let analysis = if let Some(id) = &q.media_id {
            let item = list
                .iter()
                .find(|item| item.id == *id && matches(item))
                .ok_or("素材已变化，请刷新目录")?;
            self.analyze(item)?
        } else {
            Value::Null
        };
        let next = first.saturating_add(items.len());
        Ok(
            json!({"banks":banks,"items":items,"total":total,"next_offset":(next<total).then_some(next),"analysis":analysis}),
        )
    }

    fn analyze(&self, item: &Item) -> Result<Value> {
        let path = &item.path;
        let _guard = hold(path, &item.id)?;
        let q = &self.query;
        let (pcm, rate, channels) = reference_audio::preview(path)?;
        let (named_bpm, named_key) = name_tags(
            path.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default(),
        );
        let tagged = reference_audio::source_bpm(path)?;
        let hop = (rate / 100) as usize;
        let energy: Vec<_> = pcm
            .chunks(hop * channels)
            .map(|samples| {
                (samples.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>() / samples.len() as f64)
                    .sqrt()
            })
            .collect();
        let hits = analysis::source_onsets(&energy);
        let estimate = analysis::estimate_source_bpm(&hits, hop as f64 / rate as f64);
        let bpm = q.source_bpm.or(tagged).or(named_bpm).or(estimate);
        let tonic = q.source_key.as_deref().or(named_key.as_deref());
        ensure(
            bpm.is_none_or(|v| (20.0..=300.).contains(&v))
                && tonic.is_none_or(|k| key(k).is_some()),
            "原速限 20–300 BPM，调号请用 D、F#m 或 Eb 小调等格式",
        )?;
        let semitones = tonic.and_then(|src| shift(src, &self.target));
        let frames = pcm.len() / channels;
        let mut info = json!({"sample_rate":rate,"channels":channels,"preview_seconds":frames as f64/rate as f64,
            "source_bpm":bpm,"estimated_bpm":estimate,"tagged_bpm":tagged,"source_key":tonic,
            "source_key_origin":if q.source_key.is_some() {"input"}else if named_key.is_some() {"filename"}else{"unknown"},
            "target_bpm":self.bpm,"target_key":self.target,"semitones":semitones,
            "tempo_ratio":bpm.map(|v|self.bpm/v)});
        if self.desktop {
            let mut wav = analysis::wave_header(frames, rate, channels as u16, true);
            wav.extend(
                pcm.iter()
                    .flat_map(|s| ((*s * 32768.).round() as i16).to_le_bytes()),
            );
            info["wav"] = json!(BASE64_STANDARD.encode(wav));
        }
        Ok(info)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_media_rechecks_identity_and_holds_source() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("loop.wav");
        fs::write(&path, b"first")?;
        let item = files(dir.path())?.pop().unwrap();
        let guard = hold(&path, &item.id)?;
        assert!(fs::write(&path, b"replacement").is_err());
        drop(guard);
        fs::write(&path, b"replacement")?;
        assert!(hold(&path, &item.id).is_err());
        Ok(())
    }

    #[test]
    fn index_reuses_pages_and_invalidates_nested_changes() -> Result<()> {
        let dir=tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
        let sub=dir.path().join("鼓");
        fs::create_dir(&sub)?;
        fs::write(sub.join("a.wav"),b"a")?;
        // 刚关闭的文件仍可能产生一次延迟的写入通知。
        let mut first=indexed(dir.path())?;
        assert_eq!(first.len(),1);
        let mut reused=false;
        for _ in 0..50 {
            let next=indexed(dir.path())?;
            if Arc::ptr_eq(&first,&next) {reused=true; break;}
            first=next;
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(reused);
        fs::write(sub.join("b.wav"),b"b")?;
        for _ in 0..50 {
            if indexed(dir.path())?.len()==2 {return Ok(());}
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        Err("目录变化后没有刷新".into())
    }

    #[test]
    fn sync_uses_relative_keys_and_explicit_tempo_tags() {
        assert_eq!(
            name_tags("loop_124.5bpm_F#m"),
            (Some(124.5), Some("F#m".into()))
        );
        assert_eq!(
            name_tags("Bass_Eb minor_90 BPM"),
            (Some(90.), Some("Eb minor".into()))
        );
        assert_eq!(name_tags("bass_2026_65 BPM"), (Some(65.), None));
        assert_eq!(shift("D 小调", "F 大调"), Some(0));
        assert_eq!(shift("D 小调", "C"), Some(-5));
        assert_eq!(shift("D 小调", "C 小调"), Some(-2));
        assert_eq!(shift("Eb", "F 大调"), Some(2));
        assert_eq!(shift("未知", "C"), None);
    }
}
