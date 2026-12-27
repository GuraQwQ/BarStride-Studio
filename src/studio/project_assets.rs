use std::{collections::BTreeSet, fs, path::Path};

use serde_json::Value;

use crate::project::{Result, ensure};

#[path = "asset_manifest.rs"]
mod manifest;
pub(super) use manifest::{AssetRef, AssetScan, file_digest, bundle_digest, bundle_with_entry, digest_bundle_with, digest_checked, hex};

pub(super) fn gather_audio_files(value: &Value, files: &mut BTreeSet<String>) {
    match value {
        Value::Object(values) => {
            if let Some(bundle) = values.get("sfz_bundle").and_then(Value::as_str).filter(|name| super::user_sfz::is_bundle(name)) {
                files.insert(bundle.to_owned());
            }
            if let Some(name) = values.get("file").and_then(Value::as_str)
                && values.contains_key("source_frames") && values.contains_key("sample_rate")
            {
                files.insert(name.to_owned());
            }
            if values.get("kind").is_some_and(|k|k=="load_pads")
                && let Some(pads)=values.get("pads").and_then(Value::as_array) {
                files.extend(pads.iter().filter_map(|pair|pair[1]["file"].as_str().map(str::to_owned)));
            }
            if let Some(pads) = values.get("drum_pads").and_then(Value::as_object) {
                files.extend(pads.values().filter_map(|pad| pad.get("file").and_then(Value::as_str).map(str::to_owned)));
            }
            for value in values.values() { gather_audio_files(value, files); }
        }
        Value::Array(values) => {
            for value in values { gather_audio_files(value, files); }
        }
        _ => (),
    }
}

pub(super) fn read_project_json(path: &Path) -> Result<Option<Value>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let utf8 = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    Ok(Some(serde_json::from_slice(utf8).map_err(|error| format!("无法读取 {} 中的素材引用：{error}", path.display()))?))
}

pub(super) fn managed_audio_entry(name: &str) -> bool {
    let Some((base, ext)) = name.rsplit_once('.') else { return false; };
    if let Some(hash) = base.strip_prefix("index-") {
        return ext == "json" && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit());
    }
    if let Some(random) = base.strip_prefix("import-").or_else(|| base.strip_prefix("freeze-")).or_else(|| base.strip_prefix("pad-")) {
        return matches!(ext, "wav" | "part") && random.len() == 12 && random.bytes().all(|b| b.is_ascii_alphanumeric());
    }
    if let Some((uuid, take)) = base.strip_prefix("take-").and_then(|stem| stem.split_once('_')) {
        let take=take.strip_suffix("_recovered").unwrap_or(take);
        let digits = |s:&str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        let (base,pass) = take.split_once("_take_").map_or((take,"1"), |pair|pair);
        return ext == "wav" && uuid.len() == 32 && uuid.bytes().all(|b| b.is_ascii_hexdigit())
            && digits(pass) && base.split_once('_').map_or_else(||digits(base), |(track,n)| digits(track) && digits(n));
    }
    false
}

pub(super) fn publish_collection(stage: &Path, target: &Path) -> Result<()> {
    for attempt in 0..=4 {
        match fs::rename(stage, target) {
            Ok(()) => return Ok(()),
            Err(error) if attempt < 4 && matches!(error.raw_os_error(), Some(5 | 32)) && !target.try_exists()? => {
                std::thread::sleep(std::time::Duration::from_millis(30 * (attempt + 1)));
            }
            Err(error) => return Err(format!("无法发布归集目录 {}：{error}", target.display()).into()),
        }
    }
    unreachable!("已完成归集发布")
}

pub(super) fn read_asset_folder(folder: &Path) -> Result<Option<fs::ReadDir>> {
    match fs::read_dir(folder) {
        Ok(files) => Ok(Some(files)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub(super) fn copy_audio(source: &Path, target: &Path, file: &str) -> Result<()> {
    ensure(!file.is_empty() && !file.contains(['/', '\\', ':']) && !matches!(file, "." | ".."), "音频素材文件名无效")?;
    fs::create_dir_all(target)?;
    let input = source.join(file);
    ensure(fs::symlink_metadata(&input)?.file_type().is_file(), "工程音频素材不是可归集的文件")?;
    fs::copy(input, target.join(file)).map_err(|error| format!("无法归集音频素材 {file}：{error}"))?;
    fs::File::options().write(true).open(target.join(file))?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_only_recognizes_owned_names() {
        assert!(managed_audio_entry("import-uX39sN28Vsk9.wav"));
        assert!(managed_audio_entry("freeze-uX39sN28Vsk9.part"));
        assert!(managed_audio_entry("take-5001634291b54d3994772052773222db_1.wav"));
        assert!(!managed_audio_entry("notes.wav"));
        assert!(!managed_audio_entry("take-1_1.wav"));
    }
}
