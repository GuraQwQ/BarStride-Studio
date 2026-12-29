//! 个人音色与工程候选分别审查。只归集经确认的采样和乐器设置，不携带音乐片段或混音。
use super::{
    drum_pads::{DrumPad, MAX_WAV_BYTES, PAD_KEYS},
    instrument::{self, InstrumentMacro},
    project_assets::file_digest,
    session::StudioSession,
    song::{BAR, BuiltinInstrument, Change, Note, PluginParameterValue, Song, Track, TrackKind},
    surge,
    tone::{self, Shape},
    workbench::{Excerpt, Workbench},
};
use crate::project::{Result, TICKS_PER_BEAT, ensure, write_file};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Deserialize, schemars::JsonSchema, Default)]
pub struct Search {
    pub search: Option<String>,
    pub instrument: Option<String>,
    pub style: Option<String>,
    pub pitch: Option<u8>,
    pub favorite: Option<bool>,
    pub offset: Option<usize>,
    pub limit: Option<usize>,
    pub clip: Option<u32>,
    pub phrase: Option<u32>,
    pub start_s: Option<f64>,
    pub end_s: Option<f64>,
    pub stem: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    pub track: Option<u32>,
    pub preset_id: Option<String>,
    pub name: Option<String>,
    pub instrument: Option<String>,
    pub style: Option<String>,
    pub range: Option<[u8; 2]>,
    pub favorite: Option<bool>,
    pub expected_candidate: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Sound {
    profile: String,
    pack: Option<String>,
    version: String,
    macros: BTreeMap<InstrumentMacro, u8>,
    pads: BTreeMap<u8, DrumPad>,
    hashes: BTreeMap<u8, String>,
    state: Option<String>,
    parameters: Vec<PluginParameterValue>,
}
#[derive(Clone, Serialize, Deserialize)]
struct Preset {
    id: String,
    name: String,
    instrument: String,
    style: String,
    range: [u8; 2],
    favorite: bool,
    sound: Sound,
    shape: Shape,
    preview: String,
}
#[derive(Serialize, Deserialize)]
struct Pending {
    owner: String,
    replaces: Option<String>,
    track: Option<u32>,
    item: Preset,
}
#[derive(Serialize, Deserialize, Default)]
struct Catalog {
    saved: Vec<Preset>,
    pending: Vec<Pending>,
}

#[cfg(test)]
fn folder() -> Result<PathBuf> {
    thread_local! {static TEMP:tempfile::TempDir=tempfile::tempdir().unwrap();}
    Ok(TEMP.with(|dir| dir.path().to_owned()))
}
#[cfg(not(test))]
fn folder() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let data = std::env::var_os("BARSTRIDE_PRESET_DIR").map(PathBuf::from);
    if let Some(path) = data {
        ensure(path.is_absolute(), "个人音色库须使用绝对路径")?;
        return Ok(path);
    }
    let base = super::agent_worker::installed_data_directory()
        .or_else(|| {
            exe.ancestors()
                .find(|p| p.ends_with(".barstride"))
                .map(Path::to_owned)
        })
        .or_else(|| std::env::current_dir().ok().map(|p| p.join(".barstride")))
        .ok_or("个人音色库目录不可用")?;
    Ok(base.join("personal-presets"))
}
fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn owner(wb: &Workbench) -> String {
    digest(
        wb.path
            .canonicalize()
            .unwrap_or_else(|_| wb.path.clone())
            .as_os_str()
            .as_encoded_bytes(),
    )
}
fn catalog() -> Result<Catalog> {
    match fs::read(folder()?.join("catalog.json")) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Catalog::default()),
        Err(e) => Err(e.into()),
    }
}
fn update(f: impl FnOnce(&mut Catalog) -> Result<Value>) -> Result<Value> {
    let dir = folder()?;
    fs::create_dir_all(&dir)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("catalog.lock"))?;
    lock.try_lock().map_err(|_| "音色库正在更新，请重试")?;
    let mut data = catalog()?;
    let before = assets(&data);
    let result = f(&mut data)?;
    write_file(&dir.join("catalog.json"), |w| {
        Ok(serde_json::to_writer(w, &data)?)
    })?;
    for file in before.difference(&assets(&data)) {
        let path = dir.join(file);
        if let Err(e) = fs::remove_file(&path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("清理未引用的个人音色素材失败：{e}");
        }
    }
    Ok(result)
}
fn assets(data: &Catalog) -> std::collections::BTreeSet<String> {
    let valid = |h: &str| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit());
    let mut files = std::collections::BTreeSet::new();
    for item in data
        .saved
        .iter()
        .chain(data.pending.iter().map(|p| &p.item))
    {
        if valid(&item.preview) {
            files.insert(format!("preview-{}.wav", item.preview));
        }
        for hash in item.sound.hashes.values().filter(|s| valid(s)) {
            files.insert(format!("{hash}.wav"));
        }
    }
    files
}
pub(super) fn version(pack: Option<&str>) -> Result<String> {
    let Some(id) = pack else {
        return Ok(env!("CARGO_PKG_VERSION").into());
    };
    let packs: Value = serde_json::from_str(include_str!("../../assets/instruments/packs.json"))?;
    Ok(packs
        .as_array()
        .and_then(|a| a.iter().find(|r| r["id"] == id))
        .and_then(|r| r["version"].as_str())
        .ok_or("找不到资源包版本")?
        .into())
}
fn put(path: &Path, bytes: &[u8], hash: &str) -> Result<()> {
    ensure(digest(bytes) == hash, "音色素材内容变化，请重新提案")?;
    if path.exists() {
        return ensure(file_digest(path)?.0 == hash, "同名素材内容冲突，已停止写入");
    }
    let mut staged = tempfile::NamedTempFile::new_in(path.parent().ok_or("缺少素材目录")?)?;
    staged.write_all(bytes)?;
    staged.as_file().sync_all()?;
    if let Err(e) = staged.persist_noclobber(path) {
        if e.error.kind() != std::io::ErrorKind::AlreadyExists {
            return Err(e.error.into());
        }
        ensure(file_digest(path)?.0 == hash, "素材写入冲突")?;
    }
    Ok(())
}
fn pad_bytes(path: &Path) -> Result<Vec<u8>> {
    let meta = fs::symlink_metadata(path)?;
    ensure(
        meta.is_file() && meta.len() <= MAX_WAV_BYTES as u64,
        "采样文件无效或超限",
    )?;
    Ok(fs::read(path)?)
}
impl Sound {
    fn capture(wb: &Workbench, t: &Track) -> Result<Self> {
        ensure(
            t.kind == TrackKind::Midi && t.user_sfz.is_none() && t.frozen.is_none(),
            "请选择未冻结的内置、采样器或受管 Surge XT 乐器轨",
        )?;
        let profile = if let Some(p) = instrument::track_profile(t) {
            p.id
        } else {
            ensure(
                t.instrument_uid.as_deref().is_some_and(surge::is_surge)
                    && t.instrument.as_deref().is_some_and(surge::managed_path)
                    && t.instrument_state.is_some(),
                "仅支持已加载受管预设的 Surge XT",
            )?;
            "surge"
        };
        let pack = instrument::resource_pack(t).map(str::to_owned);
        let mut pads = BTreeMap::new();
        let mut hashes = BTreeMap::new();
        if profile == "builtin:drums/custom" {
            ensure(!t.drum_pads.is_empty(), "请先装载采样")?;
            for (&k, pad) in &t.drum_pads {
                ensure(PAD_KEYS.contains(&k) && pad.is_valid(), "无效的采样映射")?;
                let path = wb.path.with_extension("barstride-audio").join(&pad.file);
                hashes.insert(k, digest(&pad_bytes(&path)?));
                pads.insert(k, pad.clone());
            }
        }
        Ok(Self {
            profile: profile.into(),
            version: version(pack.as_deref())?,
            pack,
            macros: t.instrument_macros.clone(),
            pads,
            hashes,
            state: t.instrument_state.clone(),
            parameters: t
                .plugin_parameters
                .iter()
                .copied()
                .filter(|v| v.instrument)
                .collect(),
        })
    }
    fn changes(&self, wb: &Workbench, track: u32, import: bool) -> Result<Vec<Change>> {
        let mut edits = vec![];
        if self.pack.is_some() {
            ensure(
                self.version == version(self.pack.as_deref())?,
                "个人音色的依赖版本发生变化，请先核对资源包",
            )?;
        }
        if self.profile == "surge" {
            ensure(
                self.pack.as_deref() == Some("surge"),
                "缺少 Surge XT 依赖版本",
            )?;
            let plugin = wb.engine.discover_managed().ok_or("请安装受管 Surge XT")?;
            edits.push(Change::Plugin {
                track,
                instrument: true,
                path: Some(plugin.path),
                class_uid: Some(plugin.class_uid),
                patch: Some((
                    "个人音色".into(),
                    self.state.clone().ok_or("缺少 Surge XT 状态")?,
                )),
            });
            edits.extend(
                self.parameters
                    .iter()
                    .map(|&value| Change::PluginParameter { track, value }),
            );
        } else {
            let selection = instrument::selection(&wb.engine, track, Some(&self.profile), None)?;
            let Change::SetTrackInstrument {
                builtin, preset, ..
            } = selection
            else {
                return Err("个人音色类型错误".into());
            };
            if builtin == BuiltinInstrument::CustomDrums {
                let mut pads = self.pads.clone();
                if import {
                    let dest = wb.path.with_extension("barstride-audio");
                    fs::create_dir_all(&dest)?;
                    ensure(fs::symlink_metadata(&dest)?.is_dir(), "工程素材目录不可用")?;
                    for (&key, pad) in &mut pads {
                        let hash = self.hashes.get(&key).ok_or("缺少采样摘要")?;
                        ensure(
                            hash.len() == 64 && hash.bytes().all(|v| v.is_ascii_hexdigit()),
                            "采样摘要无效",
                        )?;
                        let wav = pad_bytes(&folder()?.join(format!("{hash}.wav")))?;
                        pad.file = format!("pad-{}.wav", &hash[..12]);
                        pad.source_digest=Some(hash.clone());
                        put(&dest.join(&pad.file), &wav, hash)?;
                    }
                }
                edits.push(Change::LoadPads {
                    track,
                    pads: pads.into_iter().collect(),
                });
            } else {
                edits.push(selection);
                let mut t = Song::empty();
                let id = t.add_track(builtin)?;
                t.apply(Change::SetTrackInstrument {
                    track: id,
                    builtin,
                    preset,
                })?;
                for (key, default) in instrument::macro_values(&t.tracks[0]) {
                    edits.push(Change::SetInstrumentMacro {
                        track,
                        r#macro: key,
                        value: self.macros.get(&key).copied().unwrap_or(default),
                    });
                }
            }
        }
        Ok(edits)
    }
    fn preview(&self, wb: &Workbench, range: [u8; 2]) -> Result<(Shape, Vec<u8>)> {
        let mut song = Song::empty();
        song.bpm_tenths = 1200;
        let track = song.add_track(BuiltinInstrument::Synth)?;
        for change in self.changes(wb, track, false)? {
            song.apply(change)?;
        }
        instrument::check_preview(&wb.engine,&song)?;
        let clip = song
            .apply(Change::AddClip {
                track,
                start: 0,
                length: BAR,
            })?
            .ok_or("无法试奏")?;
        let profile=instrument::track_profile(&song.tracks[0]);
        let drum_keys=profile.and_then(|p|p.drum_map).map(|map|map.iter()
            .filter_map(|&(key,_)|(range[0]..=range[1]).contains(&key).then_some(key))
            .collect::<Vec<_>>());
        ensure(drum_keys.as_ref().is_none_or(|keys|!keys.is_empty()),"所选音域没有可用鼓键")?;
        for (i, velocity) in [80, 96, 110, 90].into_iter().enumerate() {
            let target = drum_keys.as_ref().map_or_else(
                ||60u8.saturating_add([0, 7, 12, 4][i]).clamp(range[0],range[1]),
                |keys|keys[i%keys.len()]);
            let (pitch, velocity) = self
                .pads
                .iter()
                .map(|(&key, p)| {
                    let s = &p.settings;
                    (
                        if s.chromatic {
                            target.clamp(s.low_key, s.high_key)
                        } else {
                            key
                        },
                        velocity.clamp(s.low_velocity, s.high_velocity),
                    )
                })
                .min_by_key(|(p, v)| (p.abs_diff(target), v.abs_diff(velocity)))
                .unwrap_or((target, velocity));
            song.apply(Change::InsertNote {
                clip,
                note: Note {
                    id: 0,
                    pitch: pitch.into(),
                    velocity: velocity.into(),
                    start: i as u32 * TICKS_PER_BEAT,
                    length: 3 * TICKS_PER_BEAT / 4,
                },
            })?;
        }
        let excerpt = Excerpt {
            clip,
            revision: song.revision,
            source: Default::default(),
            start: 0,
            end: BAR,
            audio_start: 0,
            timing: song.timing(),
        };
        let pcm = wb.render_measurement(&excerpt, &song)?;
        let frames: Vec<_> = pcm
            .pcm()
            .chunks_exact(8)
            .map(|b| {
                [
                    f32::from_le_bytes(b[..4].try_into().unwrap()),
                    f32::from_le_bytes(b[4..].try_into().unwrap()),
                ]
            })
            .collect();
        let peak = frames
            .iter()
            .flatten()
            .map(|x| x.abs())
            .fold(0f32, f32::max);
        ensure(
            peak > 1e-6 && frames.iter().flatten().all(|x| x.is_finite()),
            "试奏静音或音频无效，请检查音域和资源",
        )?;
        Ok((
            Shape::measure(&frames, 48000)?,
            super::analysis::wave(
                frames.iter().flatten().map(|&x| x as f64),
                frames.len(),
                Some(0.72 / peak as f64),
            ),
        ))
    }
}

impl Preset {
    fn summary(&self, target: Option<&Shape>) -> Value {
        json!({"id":self.id,"name":self.name,"instrument":self.instrument,"style":self.style,"range":self.range,"favorite":self.favorite,
 "profile":self.sound.profile,"pack":self.sound.pack,"version":self.sound.version,"pads":self.sound.pads.len(),
 "parameters":self.sound.parameters.len(),"macros":self.sound.macros,"distance":target.map(|s|s.distance(&self.shape))})
    }
}
fn published(id: &str) -> Result<Preset> {
    catalog()?
        .saved
        .into_iter()
        .find(|x| x.id == id)
        .ok_or_else(|| "个人音色未确认或已更新，请重新查询".into())
}
pub(super) fn load(wb: &Workbench, track: u32, id: &str) -> Result<(String, Vec<Change>)> {
    let item = published(id)?;
    Ok((item.name, item.sound.changes(wb, track, true)?))
}
fn preview_path(hash: &str) -> Result<PathBuf> {
    ensure(
        hash.len() == 64 && hash.bytes().all(|v| v.is_ascii_hexdigit()),
        "试听摘要无效",
    )?;
    Ok(folder()?.join(format!("preview-{hash}.wav")))
}
fn rank<'a>(catalog: &'a Catalog, q: &Search, target: Option<&Shape>) -> Vec<&'a Preset> {
    let contains = |value: &str, term: &Option<String>| {
        term.as_ref()
            .is_none_or(|s| value.to_lowercase().contains(&s.trim().to_lowercase()))
    };
    let mut items: Vec<_> = catalog
        .saved
        .iter()
        .rev()
        .filter(|x| {
            contains(&x.instrument, &q.instrument)
                && contains(&x.style, &q.style)
                && contains(
                    &format!(
                        "{} {} {} {}",
                        x.name, x.style, x.instrument, x.sound.profile
                    ),
                    &q.search,
                )
                && q.pitch
                    .is_none_or(|p| (x.range[0]..=x.range[1]).contains(&p))
                && q.favorite.is_none_or(|f| x.favorite == f)
        })
        .collect();
    items.sort_by(|a, b| {
        target
            .map(|t| t.distance(&a.shape).total_cmp(&t.distance(&b.shape)))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(b.favorite.cmp(&a.favorite))
    });
    items
}
pub(super) fn suggestions(target: Option<&Shape>) -> Result<Value> {
    let data = catalog()?;
    Ok(json!(
        rank(&data, &Search::default(), target)
            .iter()
            .take(5)
            .map(|x| x.summary(target))
            .collect::<Vec<_>>()
    ))
}
pub(super) fn search(wb: &Workbench, q: Search) -> Result<Value> {
    let data = catalog()?;
    let target = if let Some(id) = q.clip {
        Some(tone::reference(
            wb,
            &tone::Query {
                start_s: q.start_s,
                end_s: q.end_s,
                stem: q.stem.clone(),
                ..Default::default()
            },
            id,
        )?)
    } else {
        ensure(
            q.stem.is_none() && q.start_s.is_none() && q.end_s.is_none(),
            "按声音搜索请指定参考片段",
        )?;
        None
    };
    let mut items = rank(&data, &q, target.as_ref());
    let mut pitches = BTreeMap::<(u8,u8),usize>::new();
    let mut count = 0;
    if let Some(id) = q.phrase {
        let (_, clip) = wb.project.clip(id).ok_or("请指定 MIDI 乐句")?;
        for n in &wb.project.pattern(clip).notes {
            *pitches.entry((n.pitch as u8,n.velocity as u8)).or_default()+=1;
            count += 1;
        }
        ensure(count>0,"乐句没有音符")?;
    }
    let mut verified = BTreeMap::new();
    let covers = |item: &Preset,unavailable:&[&u8],pitch:u8,velocity:u8| if item.sound.pads.is_empty() {
            instrument::PROFILES.iter().find(|p|p.id==item.sound.profile).is_some_and(|p|
                p.drum_map.map_or_else(||p.playable_range.is_none_or(|[lo,hi]|(lo..=hi).contains(&pitch)),
                    |map|map.iter().any(|(key,_)|*key==pitch)))
        } else {item.sound.pads.iter().any(|(key,pad)|{
            if unavailable.contains(&key){return false;}
            let key=*key;
            let s=&pad.settings;
            let keys=if s.chromatic {s.low_key..=s.high_key} else {key..=key};
            keys.contains(&pitch) && (s.low_velocity..=s.high_velocity).contains(&velocity)
        })};
    let coverage = |item: &Preset,unavailable:&[&u8]| pitches.iter().filter(|&(&(p,v),_)|covers(item,unavailable,p,v))
        .map(|(_,n)|*n).sum::<usize>();
    let outside = |x:&Preset| pitches.iter().filter(|&(&(p,_),_)|!(x.range[0]..=x.range[1]).contains(&p))
        .map(|(_,n)|*n).sum::<usize>();
    if count>0 { items.sort_by_cached_key(|item| (std::cmp::Reverse(coverage(item,&[])),outside(item))); }
    let start = q.offset.unwrap_or(0);
    let size = q.limit.unwrap_or(16);
    ensure(
        (1..=64).contains(&size) && q.pitch.is_none_or(|p| p <= 127),
        "每页 1–64 条，音高 0–127",
    )?;
    let key = owner(wb);
    let pending: Vec<_> = data
        .pending
        .iter()
        .filter(|p| p.owner == key)
        .map(|p| {
            let mut v = p.item.summary(None);
            v["replaces"] = json!(p.replaces);
            v["track"] = json!(p.track);
            v
        })
        .collect();
    let mut recommended = None;
    let presets = items.iter().skip(start).take(size).map(|x|{
            let mut row=x.summary(target.as_ref());
            if let Some(clip)=q.phrase {
                let unavailable:Vec<_>=x.sound.pads.keys().filter(|key|{
                    let Some(hash)=x.sound.hashes.get(key) else {return true};
                    if hash.len()!=64 || !hash.bytes().all(|v|v.is_ascii_hexdigit()) {return true}
                    *verified.entry(hash.clone()).or_insert_with(||folder().and_then(|p|pad_bytes(&p.join(format!("{hash}.wav"))))
                        .map_or(true, |wav|digest(&wav)!=*hash))
                }).collect();
                let gaps:Vec<_>=pitches.iter().filter(|&(&(p,v),_)|!covers(x,&unavailable,p,v)).take(16)
                    .map(|(&(p,v),n)|json!({"pitch":p,"velocity":v,"notes":n,
                        "reason":if covers(x,&[],p,v){"missing_sample"}else{"unmapped"}})).collect();
                let outside=outside(x);
                let changed=x.sound.pack.is_some() && version(x.sound.pack.as_deref()).ok().as_ref()!=Some(&x.sound.version);
                if recommended.is_none() && outside==0 && !changed && unavailable.is_empty() && coverage(x,&[])==count
                    && instrument::PROFILES.iter().find(|p|p.id==x.sound.profile).is_some_and(|p|instrument::samples_ready(&wb.engine,p)) {
                    recommended=Some(&x.id);
                }
                row["phrase"]=json!({"clip":clip,"notes":count,"outside_preferred_range":outside,"gaps":gaps,"covered":coverage(x,&[]),"playable_with_present_pads":coverage(x,&unavailable),"unavailable_pads":unavailable,
                    "pack_changed":changed});
            }
            row
        }).collect::<Vec<_>>();
    Ok(
        json!({"total":items.len(),"presets":presets,"recommended_id":recommended,"pending":pending,"next_offset":start.checked_add(size).filter(|&n|n<items.len())}),
    )
}
pub(super) fn propose(wb: &Workbench, song: &Song, q: Proposal) -> Result<Value> {
    let base = q.preset_id.as_deref().map(published).transpose()?;
    let mut preview_data = None;
    let mut item = if let Some(id) = q.track {
        let t = song
            .tracks
            .iter()
            .find(|t| t.id == id)
            .ok_or("未找到音色来源轨")?;
        let sound = Sound::capture(wb, t)?;
        let profile = instrument::track_profile(t);
        let range = q.range.unwrap_or_else(|| {
            let mut keys = sound.pads.iter().map(|(&k, p)| {
                if p.settings.chromatic {
                    [p.settings.low_key, p.settings.high_key]
                } else {
                    [k, k]
                }
            });
            if let Some(first) = keys.next() {
                keys.fold(first, |a, b| [a[0].min(b[0]), a[1].max(b[1])])
            } else {
                profile.and_then(|p| p.comfort_range).unwrap_or([36, 84])
            }
        });
        ensure(
            range[0] <= range[1] && range[1] <= 127,
            "音域须为 0–127 的升序区间",
        )?;
        let (shape, bytes) = sound.preview(wb, range)?;
        let preview = digest(&bytes);
        preview_data = Some(bytes);
        Preset {
            id: String::new(),
            name: base
                .as_ref()
                .map_or_else(|| t.name.clone(), |v| v.name.clone()),
            instrument: base.as_ref().map_or_else(
                || profile.map_or("Surge XT", |v| v.category).into(),
                |v| v.instrument.clone(),
            ),
            style: base.as_ref().map_or_else(String::new, |v| v.style.clone()),
            range,
            favorite: base.as_ref().is_some_and(|v| v.favorite),
            sound,
            shape,
            preview,
        }
    } else {
        base.clone()
            .ok_or("新建音色请指定来源轨，修改或收藏请指定个人音色 ID")?
    };
    for (value, input) in [
        (&mut item.name, q.name),
        (&mut item.instrument, q.instrument),
        (&mut item.style, q.style),
    ] {
        if let Some(s) = input {
            *value = s.trim().into();
        }
        ensure(
            value.chars().count() <= 64 && !value.chars().any(char::is_control),
            "名称和标签最多 64 字，不含控制字符",
        )?;
    }
    ensure(
        !item.name.is_empty() && !item.instrument.is_empty(),
        "请填写名称和乐器",
    )?;
    if let Some(range) = q.range {
        ensure(range[0] <= range[1] && range[1] <= 127, "音域无效")?;
        item.range = range;
    }
    if let Some(f) = q.favorite {
        item.favorite = f;
    }
    item.id.clear();
    item.id = format!("personal:{}", digest(&serde_json::to_vec(&item)?));
    let key = owner(wb);
    update(|data| {
        ensure(
            !data.saved.iter().any(|x| x.id == item.id),
            "该音色已保存，无新变化",
        )?;
        if let Some(prev) = &q.preset_id {
            ensure(
                data.saved.iter().any(|x| x.id == *prev),
                "原音色已变化，请重新查询",
            )?;
        }
        let result = json!({"pending":item.summary(None),"requires_user_confirmation":true,"replaces":q.preset_id});
        let existing: Vec<_> = data.pending.iter().filter(|p| p.owner == key).collect();
        if let Some(p) = existing.iter().find(|p| p.item.id == item.id) {
            ensure(p.replaces == q.preset_id, "同一音色已在等待其他审查")?;
            return Ok(result);
        }
        ensure(existing.len() < 8, "当前工程已有 8 个音色待审，请先处理")?;
        if let Some(bytes) = preview_data {
            put(&preview_path(&item.preview)?, &bytes, &item.preview)?;
        }
        data.pending.push(Pending {
            owner: key,
            replaces: q.preset_id,
            track: q.track,
            item,
        });
        Ok(result)
    })
}

impl StudioSession {
    pub fn list_personal_presets(&self, q: Search) -> Result<Value> {
        let mut data = search(&self.workbench, q)?;
        data["candidate_version"] = json!(self.workbench.candidate_version_id()?);
        Ok(data)
    }
    pub fn propose_personal_preset(&self, q: Proposal) -> Result<Value> {
        let wb = &self.workbench;
        let projection = if let Some(v) = &q.expected_candidate {
            ensure(
                wb.candidate_version_id()?.as_ref() == Some(v),
                "候选已变化，请重新读取",
            )?;
            Some(wb.candidate_preview(wb.candidate.as_ref().ok_or("没有待审候选")?)?)
        } else {
            None
        };
        propose(wb, projection.as_ref().unwrap_or(&wb.project), q)
    }
    pub fn preview_personal_preset(&self, id: &str) -> Result<PathBuf> {
        let data = catalog()?;
        let key = owner(&self.workbench);
        let item = data
            .saved
            .iter()
            .chain(
                data.pending
                    .iter()
                    .filter(|p| p.owner == key)
                    .map(|p| &p.item),
            )
            .find(|x| x.id == id)
            .ok_or("未找到音色")?;
        let path = preview_path(&item.preview)?;
        ensure(
            file_digest(&path)?.0 == item.preview,
            "试听文件缺失或已损坏",
        )?;
        Ok(path)
    }
    pub fn review_personal_preset(&self, id: &str, approve: bool) -> Result<Value> {
        let wb = &self.workbench;
        let key = owner(wb);
        update(|data| {
            let index = data
                .pending
                .iter()
                .position(|p| p.owner == key && p.item.id == id)
                .ok_or("没有对应的待审音色")?;
            let req = data.pending.remove(index);
            if approve {
                let item = req.item;
                if let Some(old) = req.replaces {
                    let i = data
                        .saved
                        .iter()
                        .position(|v| v.id == old)
                        .ok_or("音色已被更新，请重新提案")?;
                    data.saved.remove(i);
                }
                ensure(
                    !data.saved.iter().any(|x| x.id == id),
                    "音色已保存，请放弃重复请求",
                )?;
                ensure(
                    file_digest(&preview_path(&item.preview)?)?.0 == item.preview,
                    "试听文件已失效",
                )?;
                if req.track.is_some() {
                    for (&k, pad) in &item.sound.pads {
                        ensure(pad.is_valid(), "无效的采样映射")?;
                        let hash = item.sound.hashes.get(&k).ok_or("缺少采样摘要")?;
                        let source = wb.path.with_extension("barstride-audio").join(&pad.file);
                        put(
                            &folder()?.join(format!("{hash}.wav")),
                            &pad_bytes(&source)?,
                            hash,
                        )?;
                    }
                }
                data.saved.push(item);
            }
            Ok(json!({"preset_id":id,"approved":approve}))
        })
    }
}

#[cfg(test)]
#[test]
fn agent_saves_only_after_review_and_recalls_in_another_project() -> Result<()> {
    use super::{agent_tools::Sandbox, workbench::HOSTED_ENGINE_TEST};
    let _guard = HOSTED_ENGINE_TEST.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir()?;
    let mut s = StudioSession::open(dir.path().join("source.bar"))?;
    let wb = &mut s.workbench;
    let id = wb.project.add_track(BuiltinInstrument::Synth)?;
    let mut agent = Sandbox::new(&wb.project, None, None, vec![], None);
    agent.call(wb,"propose_track_instrument",json!({"track":id,"instrument":"builtin:synth/bright_lead","macros":[{"id":"brightness","value":73}]}))?;
    let pending = agent.call(
        wb,
        "propose_personal_preset",
        json!({"track":id,"name":"明亮主奏","style":"J-Pop","favorite":true}),
    )?;
    let key = pending["pending"]["id"].as_str().unwrap();
    assert!(load(wb, id, key).is_err());
    assert_eq!(
        agent.call(wb, "list_personal_presets", json!({}))?["total"],
        0
    );
    s.review_personal_preset(key, true)?;
    drop(s);
    let mut other = StudioSession::open(dir.path().join("target.bar"))?;
    let wb = &mut other.workbench;
    let id = wb.project.add_track(BuiltinInstrument::Synth)?;
    let mut agent = Sandbox::new(&wb.project, None, None, vec![], None);
    let found = agent.call(
        wb,
        "list_personal_presets",
        json!({"pitch":65,"favorite":true,"style":"pop"}),
    )?;
    assert_eq!(found["presets"][0]["id"], key);
    agent.call(
        wb,
        "propose_track_instrument",
        json!({"track":id,"instrument":key}),
    )?;
    assert_eq!(
        agent.staged_song().unwrap().tracks[0].instrument_macros[&InstrumentMacro::Brightness],
        73
    );
    assert!(wb.project.tracks[0].instrument_macros.is_empty());
    Ok(())
}
