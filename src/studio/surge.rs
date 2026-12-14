//! 只枚举 install 校验过的便携安装目录。音色 ID 不能指定任意外部文件。
use super::{
    engine::{Engine, Vst3Plugin},
    song::Change,
};
use crate::project::{Result, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::OnceLock,
};

const UID: &str = "ABCDEF019182FAEB566D624153675854";

pub(super) fn is_surge(uid: &str) -> bool {
    uid.eq_ignore_ascii_case(UID)
}

fn directory() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let base = super::agent_worker::installed_data_directory().or_else(|| {
        exe.ancestors()
            .find(|p| p.ends_with(".barstride"))
            .map(Path::to_owned)
    })?;
    Some(base.join("surge-xt").join("Surge Synth Team"))
}

pub(super) fn managed_path(path: &str) -> bool {
    directory().is_some_and(|dir| dir.join("Surge XT.vst3") == Path::new(path))
}

fn root() -> Option<PathBuf> {
    let dir = directory()?;
    dir.join("Surge XT.vst3/Contents/x86_64-win/Surge XT.vst3")
        .is_file()
        .then_some(dir)
}

pub(super) fn available(plugin: &Vst3Plugin) -> bool {
    !is_surge(&plugin.class_uid) || !managed_path(&plugin.path) || root().is_some()
}

pub(super) fn managed() -> Option<Vst3Plugin> {
    let path = root()?.join("Surge XT.vst3").to_str()?.to_owned();
    Some(Vst3Plugin {
        path,
        class_uid: UID.into(),
        vendor: "Surge Synth Team".into(),
        version: "1.3.4".into(),
        name: "Surge XT".into(),
        instrument: true,
    })
}

fn index() -> Result<&'static [(String, PathBuf)]> {
    static INDEX: OnceLock<Vec<(String, PathBuf)>> = OnceLock::new();
    fn visit(base: &Path, dir: &Path, rows: &mut Vec<(String, PathBuf)>) -> Result<()> {
        for item in fs::read_dir(dir)? {
            let item = item?;
            let ty = item.file_type()?;
            let path = item.path();
            if ty.is_dir() {
                visit(base, &path, rows)?
            } else if ty.is_file() && path.extension().is_some_and(|e| e == "fxp") {
                let name = path
                    .strip_prefix(base)?
                    .with_extension("")
                    .to_string_lossy()
                    .replace('\\', "/");
                rows.push((
                    format!("surge:{}", name.trim_start_matches("patches_")),
                    path,
                ));
            }
        }
        Ok(())
    }
    let base = root()
        .ok_or("请先在资源下载中安装 Surge XT")?
        .join("SurgeXTData");
    if let Some(rows) = INDEX.get() {
        return Ok(rows);
    }
    let mut rows = vec![];
    for bank in ["patches_factory", "patches_3rdparty"] {
        visit(&base, &base.join(bank), &mut rows)?
    }
    rows.sort();
    Ok(INDEX.get_or_init(|| rows))
}

#[derive(serde::Deserialize, schemars::JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub search: Option<String>,
    pub offset: Option<usize>,
    pub limit: Option<usize>,
}
pub fn list(q: Query) -> Result<Value> {
    let start = q.offset.unwrap_or(0);
    let limit = q.limit.unwrap_or(24);
    ensure((1..=64).contains(&limit), "音色分页限制为 1–64")?;
    let term = q.search.unwrap_or_default().to_lowercase();
    let rows = index()?;
    let hits: Vec<_> = rows
        .iter()
        .map(|(id, _)| id)
        .filter(|id| {
            let s = id.to_lowercase();
            term.split_whitespace().all(|word| s.contains(word))
        })
        .collect();
    let end = start.saturating_add(limit).min(hits.len());
    Ok(
        json!({"total":hits.len(),"patches":&hits[start.min(end)..end],"next_offset":(end<hits.len()).then_some(end)}),
    )
}

fn chunk(data: &[u8]) -> Result<&[u8]> {
    ensure(
        data.len() >= 80
            && &data[..4] == b"CcnK"
            && &data[8..12] == b"FPCh"
            && &data[16..20] == b"cjs3"
            && &data[60..64] == b"sub3",
        "Surge 音色格式无效",
    )?;
    let len = u32::from_be_bytes(data[56..60].try_into()?) as usize;
    let raw = &data[60..];
    // 部分原厂 FXP 在数据块后还有换行。只传递头部声明的有效载荷。
    ensure(
        len >= 20 && matches!(raw.get(len..), Some(b"" | b"\n" | b"\r\n")),
        "Surge 音色长度无效",
    )?;
    Ok(&raw[..len])
}

#[cfg(test)]
#[test]
fn fxp_uses_declared_chunk_only() {
    let mut data = [0u8; 81];
    data[..4].copy_from_slice(b"CcnK");
    data[8..12].copy_from_slice(b"FPCh");
    data[16..20].copy_from_slice(b"cjs3");
    data[60..64].copy_from_slice(b"sub3");
    data[59] = 20;
    data[80] = 10;
    assert_eq!(chunk(&data).unwrap(), &data[60..80]);
    data[80] = 42;
    assert!(chunk(&data).is_err());
    data[59] = 22;
    assert!(chunk(&data).is_err());
}

pub(super) fn choose(engine: &Engine, track: u32, key: &str) -> Result<Change> {
    let rows = index()?;
    let i = rows
        .binary_search_by(|(id, _)| id.as_str().cmp(key))
        .map_err(|_| "请用 list_surge_patches 查询音色 ID")?;
    let plugin = engine
        .discover_managed()
        .ok_or("未安装 Surge XT 或扫描失败")?;
    let file = &rows[i].1;
    ensure(
        fs::metadata(file)?.len() <= 16 * 1024 * 1024,
        "Surge 音色过大",
    )?;
    let state = engine.surge_state(chunk(&fs::read(file)?)?)?;
    Ok(Change::Plugin {
        track,
        instrument: true,
        path: Some(plugin.path),
        class_uid: Some(plugin.class_uid),
        patch: Some((key.into(), state)),
    })
}
