use std::{fs, path::{Path, PathBuf}};

use serde::{Deserialize, Serialize};

use crate::project::{Result, ensure};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub(super) struct UserSfz {
    pub sfz_bundle: String,
    pub entry: String,
}

pub(super) fn is_bundle(name: &str) -> bool {
    name.strip_prefix("sfz-").is_some_and(|id| id.len() == 12 && id.bytes().all(|b| b.is_ascii_alphanumeric()))
}

pub(super) fn copy_tree(source: &Path, target: &Path) -> Result<()> {
    ensure(fs::symlink_metadata(source)?.file_type().is_dir(), "SFZ 素材目录必须是本地目录")?;
    fs::create_dir_all(target)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let path = entry.path();
        let out = target.join(entry.file_name());
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if fs::symlink_metadata(&path)?.file_attributes() & 0x400 != 0 { continue; }
        }
        if kind.is_dir() {
            copy_tree(&path, &out)?;
        } else if kind.is_file() {
            fs::copy(path, out)?;
        }
    }
    Ok(())
}

impl UserSfz {
    pub(super) fn valid(&self) -> bool {
        is_bundle(&self.sfz_bundle) && !self.entry.contains(['/', '\\', ':'])
            && Path::new(&self.entry).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("sfz"))
    }

    pub(super) fn path(&self, folder: &Path) -> PathBuf {
        folder.join(&self.sfz_bundle).join(&self.entry)
    }

    pub(super) fn stage(file: &Path, assets: &Path) -> Result<(tempfile::TempDir, Self)> {
        let file = fs::canonicalize(file)?;
        let source = file.parent().ok_or("请选择音色目录内的 SFZ 文件")?;
        let entry = file.file_name().and_then(|value| value.to_str()).ok_or("SFZ 文件名无效")?.to_owned();
        ensure(file.is_file() && file.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("sfz")), "请选择有效的 .sfz 文件")?;
        let absolute_assets = if assets.exists() { fs::canonicalize(assets)? } else {
            fs::canonicalize(assets.parent().ok_or("工程目录不可用")?)?.join(assets.file_name().ok_or("工程素材目录不可用")?)
        };
        ensure(!absolute_assets.starts_with(source), "请将 SFZ 和采样放在独立音色目录后导入")?;
        fs::create_dir_all(assets)?;
        let stage = tempfile::Builder::new().prefix("sfz-").rand_bytes(12).tempdir_in(assets)?;
        let sfz_bundle = stage.path().file_name().and_then(|name| name.to_str()).ok_or("无法生成采样音色目录")?.to_owned();
        let preset = Self { sfz_bundle, entry };
        copy_tree(source, stage.path())?;
        Ok((stage, preset))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_bundle_identity_and_entry() {
        let make = |entry: &str| UserSfz { sfz_bundle: "sfz-1234567890ab".into(), entry: entry.into() };
        assert!(make("钢琴 A.sfz").valid());
        assert!(!make("../钢琴 A.sfz").valid());
        assert!(!is_bundle("sfz-../1234567890"));
    }
}
