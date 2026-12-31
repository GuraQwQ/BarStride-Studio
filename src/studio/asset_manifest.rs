use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    project::{Result, ensure},
    studio::{
        engine::Engine,
        reference_audio,
        song::{AudioClip, Song},
        user_sfz::UserSfz,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Audio,
    Recording,
    Freeze,
    DrumPad,
    Sfz,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Ready,
    Missing,
    Mismatch,
    Unreadable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AssetRef {
    id: String,
    path: String,
    kind: Kind,
    status: Status,
    sha256: Option<String>,
    bytes: Option<u64>,
    sample_rate: Option<u32>,
    source_frames: Option<u64>,
    channels: Option<u16>,
    entry: Option<String>,
    #[serde(default)]
    track_ids: Vec<u32>,
    #[serde(default)]
    clip_ids: Vec<u32>,
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut output = String::with_capacity(bytes.len() * 2);
    for value in bytes {
        write!(&mut output, "{value:02x}").expect("写入字符串");
    }
    output
}

impl AssetRef {
    fn new(path: &str, kind: Kind) -> Self {
        // 同一工程内托管名不可变。工程改名、移动或首次打开时源文件缺失均不影响身份。
        let identity = Sha256::digest(path.as_bytes());
        Self {
            id: format!("asset-{}", hex(&identity[..16])),
            path: path.into(),
            kind,
            status: Status::Missing,
            sha256: None,
            bytes: None,
            sample_rate: None,
            source_frames: None,
            channels: None,
            entry: None,
            track_ids: Vec::new(),
            clip_ids: Vec::new(),
        }
    }

    fn audio(clip: &AudioClip, kind: Kind) -> Self {
        let mut asset = Self::new(&clip.file, kind);
        asset.sample_rate = Some(clip.sample_rate);
        asset.source_frames = Some(clip.source_frames);
        asset
    }

    pub(crate) fn repaired_audio(clip: &AudioClip, channels: u16, hash: String, bytes: u64) -> Self {
        let mut asset = Self::audio(clip, Kind::Audio);
        asset.channels = Some(channels);
        asset.sha256 = Some(hash);
        asset.bytes = Some(bytes);
        asset.status = Status::Ready;
        asset
    }

    pub(crate) fn hold_for_render(&self, folder: &Path, files: &mut Vec<File>) -> Result<()> {
        let mut retain = |path: &Path| -> Result<(String, u64)> {
            ensure(fs::symlink_metadata(path)?.is_file(), "请选择普通素材文件")?;
            let mut options = File::options();
            options.read(true);
            // 原生渲染器会按需重开 WAV。持有本次投影的共享读句柄，避免文件被中途替换。
            #[cfg(windows)]
            std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 1);
            let mut input = options.open(path)?;
            let digest = digest_reader(&mut input)?;
            files.push(input);
            Ok(digest)
        };
        let path = folder.join(&self.path);
        let (hash, _) = if self.entry.is_some() {digest_bundle_with(&path, &mut retain, ||Ok(()))?} else {retain(&path)?};
        ensure(self.ready() && self.sha256.as_ref()==Some(&hash), "素材已离线或内容变化")
    }

    pub(crate) fn ready(&self) -> bool {
        self.status == Status::Ready
    }
    pub(crate) fn path(&self) -> &str { &self.path }
    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    pub(crate) fn audio_hash(&self, file: &str) -> Option<&str> {
        (self.path == file && self.ready() && matches!(self.kind, Kind::Audio | Kind::Recording))
            .then_some(self.sha256.as_deref()).flatten()
    }

    pub(crate) fn pad_info(&self, engine: &Engine, path: &Path) -> Result<(u32, u64)> {
        ensure(self.kind == Kind::DrumPad && self.ready(), "鼓垫素材离线或已变化，请重新载入")?;
        let mut verified = self.clone();
        verified.observe(engine, path)?;
        verified.sample_rate.zip(verified.source_frames).ok_or_else(|| "鼓垫 WAV 信息不完整".into())
    }

    pub(crate) fn is_pad(&self, file: &str) -> bool {
        self.kind == Kind::DrumPad && self.path == file
    }

    fn observe(&mut self, engine: &Engine, path: &Path) -> Result<()> {
        let (digest, bytes, audio) = if let Some(entry) = &self.entry {
            ensure(path.join(entry).is_file(), "找不到 SFZ 入口")?;
            let (hash, bytes) = bundle_digest(path)?;
            (hash, bytes, None)
        } else {
            let (rate, frames) = engine.read_wav(path)?;
            let channels = wav_channels(path)?;
            ensure(
                self.sample_rate.is_none_or(|n| n == rate)
                    && self.source_frames.is_none_or(|n| n == frames)
                    && self.channels.is_none_or(|n| n == channels),
                "素材采样率、帧数或声道与工程不一致",
            )?;
            if self.kind == Kind::DrumPad {
                ensure(
                    frames <= u64::from(rate) * 10
                        && path.metadata()?.len() <= crate::studio::drum_pads::MAX_WAV_BYTES as u64,
                    "鼓垫采样超过 10 秒或 16 MiB",
                )?;
            }
            let (hash, bytes) = file_digest(path)?;
            (hash, bytes, Some((rate, frames, channels)))
        };
        ensure(
            self.sha256.as_ref().is_none_or(|hash| hash == &digest),
            "素材 SHA-256 与工程记录不一致",
        )?;
        if let Some((rate, frames, channels)) = audio {
            self.sample_rate = Some(rate);
            self.source_frames = Some(frames);
            self.channels = Some(channels);
        }
        self.sha256 = Some(digest);
        self.bytes = Some(bytes);
        self.status = Status::Ready;
        Ok(())
    }

    pub(crate) fn bundle_key(&self)->Option<(&str,&str,u64)> {
        Some((self.entry.as_deref()?,self.sha256.as_deref()?,self.bytes?))
    }

    pub(crate) fn audio_key(&self)->Option<(&str,u64)> {
        if self.entry.is_some(){return None}
        self.sha256.as_deref().zip(self.bytes)
    }

    pub(crate) fn restore_from(&self,engine:&Engine,folder:&Path,directory:&Path,preview:bool)->Result<()> {
        ensure(self.sha256.is_some(),"旧素材无摘要，请逐件确认")?;
        let mut source=directory.join(&self.path);
        if let Some(entry)=&self.entry {
            ensure(fs::symlink_metadata(&source)?.is_dir(),"缺少原始 SFZ 素材包")?;
            source.push(entry);
        }
        ensure(fs::symlink_metadata(&source)?.is_file() && fs::canonicalize(&source)?.starts_with(fs::canonicalize(directory)?),"备份素材越出所选目录")?;
        if preview {return self.clone().observe(engine,&directory.join(&self.path));}
        self.restore(engine,folder,&source)
    }

    pub(crate) fn restore(&self, engine: &Engine, folder: &Path, source: &Path) -> Result<()> {
        let target = folder.join(&self.path);
        let mut verified = self.clone();
        ensure(source.is_file(), "请选择要重新链接的素材文件")?;
        fs::create_dir_all(folder)?;
        let temp = tempfile::Builder::new()
            .prefix(".relink-")
            .tempdir_in(folder)?;
        let prepared = temp.path().join(&self.path);
        if let Some(entry) = &self.entry {
            let (stage, sfz) = UserSfz::stage(source, folder)?;
            if &sfz.entry!=entry {
                ensure(self.sha256.is_some() && !entry.contains(['/','\\',':'])
                    && Path::new(entry).extension().is_some_and(|ext|ext.eq_ignore_ascii_case("sfz")),
                    "缺少可核对的 SFZ 入口记录")?;
                let dest=stage.path().join(entry);
                // 先移到同卷的私有暂存目录，允许 Windows 上只改变大小写。
                let scratch=temp.path().join("entry.tmp");
                fs::rename(stage.path().join(sfz.entry),&scratch)?;
                ensure(!dest.try_exists()?,"原入口已存在，无法替换")?;
                fs::rename(scratch,dest)?;
            }
            fs::rename(stage.path(), &prepared)?;
        } else {
            let mut staged = File::create_new(&prepared)?;
            if source
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
            {
                io::copy(&mut File::open(source)?, &mut staged)?;
            } else {
                let seconds = match (self.source_frames, self.sample_rate) {
                    (Some(frames), Some(rate)) => frames as f64 / f64::from(rate),
                    _ => 10.0,
                };
                reference_audio::decode_to_wav(source, &mut staged, seconds)?;
            }
            staged.sync_all()?;
        }
        verified.observe(engine, &prepared)?;
        if target.try_exists()? {
            if verified.observe(engine, &target).is_ok() {
                return Ok(());
            }
            engine.release_audio_file_paths(std::slice::from_ref(&target))?;
        }
        // 只在校验成功后发布。保留同名异物，意外中断后可用同一来源重试。
        let backup = if target.try_exists()? {
            let backup = tempfile::Builder::new()
                .prefix("replaced-")
                .tempdir_in(folder)?;
            fs::rename(&target, backup.path().join(&self.path))?;
            Some(backup.keep().join(&self.path))
        } else {
            None
        };
        if let Err(error) = fs::rename(&prepared, &target) {
            if let Some(backup) = backup {
                fs::rename(&backup, &target)?;
            }
            return Err(error.into());
        }
        Ok(())
    }
}

pub(crate) fn file_digest(path: &Path) -> Result<(String, u64)> {
    ensure(fs::symlink_metadata(path)?.is_file(), "请选择普通素材文件")?;
    digest_reader(&mut File::open(path)?)
}

fn digest_reader(input: &mut File) -> Result<(String, u64)> {
    digest_checked(input,||Ok(()))
}

pub(crate) fn digest_checked(input:&mut File, mut check:impl FnMut()->Result<()>) -> Result<(String, u64)> {
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut bytes = 0;
    loop {
        check()?;
        let len = input.read(&mut buffer)?;
        if len == 0 {
            break;
        }
        hash.update(&buffer[..len]);
        bytes += len as u64;
    }
    Ok((hex(&hash.finalize()), bytes))
}

pub(crate) fn bundle_digest(path: &Path) -> Result<(String, u64)> {
    digest_bundle_with(path, file_digest, ||Ok(()))
}

pub(crate) fn digest_bundle_with(path: &Path, read: impl FnMut(&Path) -> Result<(String,u64)>, check:impl Fn()->Result<()>) -> Result<(String,u64)> {
    bundle_with_entry(path,read,check,None)
}

pub(crate) fn bundle_with_entry(path:&Path,mut read:impl FnMut(&Path)->Result<(String,u64)>,check:impl Fn()->Result<()>,rename:Option<(&str,&str)>)->Result<(String,u64)> {
    fn enumerate(
        root: &Path,
        folder: &Path,
        entries: &mut BTreeMap<String, PathBuf>,
        check:&dyn Fn()->Result<()>,
    ) -> Result<()> {
        ensure(fs::symlink_metadata(folder)?.is_dir(), "SFZ 包目录不可用")?;
        for item in fs::read_dir(folder)? {
            check()?;
            let item = item?;
            let kind = item.file_type()?;
            if kind.is_dir() {
                enumerate(root, &item.path(), entries,check)?;
            } else if kind.is_file() {
                let relative = item
                    .path()
                    .strip_prefix(root)?
                    .to_str()
                    .ok_or("SFZ 文件名无效")?
                    .replace('\\', "/");
                entries.insert(relative, item.path());
            } else { return Err("音色或插件包包含不可校验的链接".into()); }
        }
        Ok(())
    }
    let mut entries = BTreeMap::new();
    enumerate(path, path, &mut entries,&check)?;
    // 仅在摘要输入中还原入口名。样本和其他相对路径的校验不变。
    if let Some((actual,expected))=rename {
        let file=entries.remove(actual).ok_or("SFZ 入口已变化")?;
        ensure(entries.insert(expected.into(),file).is_none(),"原入口已存在")?;
    }
    let mut digest = Sha256::new();
    let mut bytes = 0;
    for (name, file) in entries {
        let (hash, size) = read(&file)?;
        digest.update((name.len() as u64).to_le_bytes());
        digest.update(name.as_bytes());
        digest.update(hash.as_bytes());
        bytes += size;
    }
    Ok((hex(&digest.finalize()), bytes))
}

fn wav_channels(path: &Path) -> Result<u16> {
    let mut input = File::open(path)?;
    input.seek(SeekFrom::Start(12))?;
    loop {
        let mut chunk = [0; 8];
        input.read_exact(&mut chunk)?;
        let size = u32::from_le_bytes(chunk[4..].try_into()?) as i64;
        if &chunk[..4] == b"fmt " {
            let mut format = [0; 4];
            input.read_exact(&mut format)?;
            return Ok(u16::from_le_bytes([format[2], format[3]]));
        }
        input.seek(SeekFrom::Current(size + size % 2))?;
    }
}

// 一次打开、刷新或归集共用一个索引，历史修订对同一托管文件只读一次。
pub(crate) struct AssetScan<'a> {
    engine: &'a Engine,
    folder: PathBuf,
    entries: HashMap<String, AssetRef>,
}

impl<'a> AssetScan<'a> {
    pub(crate) fn new(engine: &'a Engine, project: &Path) -> Self {
        Self {
            engine,
            folder: project.with_extension("barstride-audio"),
            entries: HashMap::new(),
        }
    }

    fn verify(&mut self, mut asset: AssetRef) -> AssetRef {
        if let Some(current) = self.entries.get(&asset.path) {
            return current.clone();
        }
        let file = self.folder.join(&asset.path);
        let source = asset
            .entry
            .as_ref()
            .map_or_else(|| file.clone(), |entry| file.join(entry));
        asset.status = Status::Missing;
        if source.is_file()
            && let Err(error) = asset.observe(self.engine, &file)
        {
            asset.status = if error.is::<io::Error>() || asset.sha256.is_none() {
                Status::Unreadable
            } else {
                Status::Mismatch
            };
        }
        self.entries.insert(asset.path.clone(), asset.clone());
        asset
    }

    pub(crate) fn missing(&self)->impl Iterator<Item=&AssetRef>{
        self.entries.values().filter(|a|!a.ready())
    }

    pub(crate) fn include_history(&mut self, song: &Song) {
        for asset in &song.assets {
            if !self.entries.contains_key(&asset.path) {
                self.verify(asset.clone());
            }
        }
    }

    pub(crate) fn copy(&self, name: &str, destination: &Path) -> Result<Option<serde_json::Value>> {
        ensure(
            !name.is_empty() && !name.contains(['/', '\\', ':']) && !matches!(name, "." | ".."),
            "素材引用必须位于工程素材目录内",
        )?;
        let input = self.folder.join(name);
        let entry = self.entries.get(name);
        if entry.is_some_and(|a| !a.ready()) || !input.exists() {
            let status=entry.map(|a|a.status).filter(|s|*s!=Status::Ready).unwrap_or(Status::Missing);
            return Ok(Some(serde_json::json!({"path":name,"status":status})));
        }
        let output = destination.join(name);
        if crate::studio::user_sfz::is_bundle(name) {
            crate::studio::user_sfz::copy_tree(&input, &output)?;
        } else {
            if entry.is_none() && self.engine.read_wav(&input).is_err() {
                return Ok(Some(serde_json::json!({"path":name,"status":Status::Unreadable})));
            }
            super::copy_audio(&self.folder, destination, name)?;
        }
        if let Some(mut check) = entry.cloned() {
            check
                .observe(self.engine, &output)
                .map_err(|e| format!("归集时素材 {name} 校验失败：{e}"))?;
        }
        else {
            let digest=if input.is_dir(){bundle_digest}else{file_digest};
            ensure(digest(&input)?==digest(&output)?,"会话素材归集校验失败")?;
        }
        Ok(None)
    }

    pub(crate) fn update(&mut self, song: &mut Song, verify: bool) {
        let mut old: HashMap<_, _> = std::mem::take(&mut song.assets)
            .into_iter()
            .map(|a| (a.path.clone(), a))
            .collect();
        let mut assets = BTreeMap::new();
        let mut register =
            |path: &str, track: u32, clip: Option<u32>, create: &dyn Fn() -> AssetRef| {
                let asset = assets.entry(path.to_owned()).or_insert_with(|| {
                    let known = old.remove(path);
                    let mut entry = if !verify && let Some(previous) = known {
                        previous
                    } else {
                        let mut a = create();
                        if let Some(previous) = known {
                            a.sha256 = previous.sha256;
                            a.bytes = previous.bytes;
                            a.sample_rate = a.sample_rate.or(previous.sample_rate);
                            a.source_frames = a.source_frames.or(previous.source_frames);
                            a.channels = previous.channels;
                        }
                        self.verify(a)
                    };
                    entry.track_ids.clear();
                    entry.clip_ids.clear();
                    entry
                });
                if asset.track_ids.last() != Some(&track) {
                    asset.track_ids.push(track);
                }
                if let Some(id) = clip {
                    asset.clip_ids.push(id);
                }
            };
        for track in &song.tracks {
            for clip in &track.audio_clips {
                let kind = if clip.file.starts_with("take-") {
                    Kind::Recording
                } else {
                    Kind::Audio
                };
                register(&clip.file, track.id, Some(clip.id), &|| {
                    AssetRef::audio(clip, kind)
                });
            }
            if let Some(freeze) = &track.frozen {
                register(&freeze.audio.file, track.id, Some(freeze.audio.id), &|| {
                    AssetRef::audio(&freeze.audio, Kind::Freeze)
                });
            }
            for pad in track.drum_pads.values() {
                register(&pad.file, track.id, None, &|| {
                    AssetRef::new(&pad.file, Kind::DrumPad)
                });
            }
            if let Some(sfz) = &track.user_sfz {
                register(&sfz.sfz_bundle, track.id, None, &|| {
                    let mut a = AssetRef::new(&sfz.sfz_bundle, Kind::Sfz);
                    a.entry = Some(sfz.entry.clone());
                    a
                });
            }
        }
        song.assets = assets.into_values().collect();
    }
}

impl Song {
    // 正式导出只允许使用当前播放图中可验证的素材。冻结轨使用冻结文件，干声分轨使用原件。
    pub(crate) fn render_asset_paths(&self) -> BTreeMap<&String, (u32, Option<u32>)> {
        let routing = self.routing();
        let mut needed = BTreeMap::new();
        for t in &self.tracks {
            if !routing.outputs.contains(&t.id) && !routing.triggers.contains(&t.id)
                && !t.sends.iter().any(|s| routing.sends.contains(&(t.id, s.bus))) {
                continue;
            }
            if let Some(frozen) = &t.frozen {
                needed.insert(&frozen.audio.file, (t.id, Some(frozen.audio.id)));
                continue;
            }
            for clip in &t.audio_clips {
                needed.insert(&clip.file, (t.id, Some(clip.id)));
            }
            for pad in t.drum_pads.values() {
                needed.insert(&pad.file, (t.id, None));
            }
            if let Some(sfz) = &t.user_sfz {
                needed.insert(&sfz.sfz_bundle, (t.id, None));
            }
        }
        needed
    }

    pub(crate) fn render_inputs(&self, folder: &Path) -> Result<Vec<File>> {
        let mut files = Vec::new();
        let mut needed = self.render_asset_paths();
        for a in &self.assets {
            let Some((track, clip)) = needed.remove(&a.path) else {continue};
            if a.hold_for_render(folder, &mut files).is_err() {
                let clip = clip.map_or(String::new(),|id| format!(" 片段 #{id}"));
                let kind=match a.kind {
                    Kind::Audio=>"音频",Kind::Recording=>"录音",Kind::Freeze=>"冻结",
                    Kind::DrumPad=>"鼓垫",Kind::Sfz=>"SFZ",
                };
                return Err(crate::studio::tool_contract::fault("MISSING_OBJECT","inspect_assets",
                    &format!("导出已中止：轨道 #{track}{clip} 的{kind}素材 {}（{}）离线或内容变化，请恢复并刷新工程素材",a.id,a.path)));
            }
        }
        if let Some((name,(track,_))) = needed.first_key_value() {
            return Err(format!("轨道 #{track} 的素材 {name} 未登记，请刷新工程素材").into());
        }
        Ok(files)
    }

    pub(crate) fn available_assets(&self, folder: &Path) -> Cow<'_, Song> {
        let offline: std::collections::HashSet<_> = self
            .assets
            .iter()
            .filter(|a| {
                !a.ready()
                    || !a
                        .entry
                        .as_ref()
                        .map_or_else(
                            || folder.join(&a.path),
                            |name| folder.join(&a.path).join(name),
                        )
                        .is_file()
            })
            .map(|a| a.path.as_str())
            .collect();
        if offline.is_empty() {
            return Cow::Borrowed(self);
        }
        let mut playback = self.clone();
        for track in &mut playback.tracks {
            track
                .audio_clips
                .retain(|clip| !offline.contains(clip.file.as_str()));
            if track
                .frozen
                .as_ref()
                .is_some_and(|f| offline.contains(f.audio.file.as_str()))
            {
                track.frozen = None;
            }
            track
                .drum_pads
                .retain(|_, pad| !offline.contains(pad.file.as_str()));
            if track
                .user_sfz
                .as_ref()
                .is_some_and(|sfz| offline.contains(sfz.sfz_bundle.as_str()))
            {
                track.user_sfz = None;
                track.clips.clear();
            }
        }
        Cow::Owned(playback)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::song::{Change, migrate_song};

    #[test]
    fn asset_migration_repeats_without_changing_existing_records() -> Result<()> {
        let mut old = serde_json::to_value(Song::empty())?;
        old["schema"] = serde_json::json!(7);
        old.as_object_mut().unwrap().remove("assets");
        migrate_song(&mut old)?;
        assert_eq!(old["schema"], 11);
        assert_eq!(old["assets"], serde_json::json!([]));
        old["assets"] = serde_json::json!([AssetRef::new("sample.wav", Kind::Audio)]);
        let saved = old.clone();
        old["schema"] = serde_json::json!(8);
        migrate_song(&mut old)?;
        migrate_song(&mut old)?;
        assert_eq!(old, saved);
        Ok(())
    }

    #[test]
    fn content_hash_ignores_package_location_and_detects_changed_samples() -> Result<()> {
        let directory = tempfile::tempdir_in(std::env::current_dir()?)?;
        let source = directory.path().join("琴");
        fs::create_dir_all(source.join("采样"))?;
        let sample = source.join("采样").join("a.wav");
        fs::write(&sample, b"abc")?;
        assert_eq!(
            file_digest(&sample)?.0,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        fs::write(source.join("entry.sfz"), "<region> sample=采样/a.wav")?;
        let moved = directory.path().join("另一处");
        crate::studio::user_sfz::copy_tree(&source, &moved)?;
        let expected = bundle_digest(&source)?;
        assert_eq!(expected, bundle_digest(&moved)?);
        fs::write(&sample, b"abd")?;
        assert_ne!(expected, bundle_digest(&source)?);
        Ok(())
    }

    #[test]
    fn missing_audio_only_changes_the_playback_copy() -> Result<()> {
        let mut song = Song::empty();
        let track = song.apply(Change::AddAudioTrack)?.unwrap();
        let clip = AudioClip {
            sample_rate: 48000,
            source_frames: 48000,
            frames: 48000,
            start: 120,
            file: "import-Fixture12345.wav".into(),
            ..AudioClip::default()
        };
        song.assets.push(AssetRef::audio(&clip, Kind::Audio));
        let id = song.apply(Change::AddAudioClip { track, clip })?.unwrap();
        let playback = song.available_assets(Path::new("."));
        assert!(playback.audio_clip(id).is_none());
        assert!(song.audio_clip(id).is_some());
        assert!(song.end() > 120);
        song.validate()
    }
}
