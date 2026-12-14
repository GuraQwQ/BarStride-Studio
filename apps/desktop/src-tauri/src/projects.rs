use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    fs::{self, File},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};

use barstride_studio::project::{Result, write_file};
use windows_sys::Win32::UI::Controls::Dialogs::{
    CommDlgExtendedError, GetOpenFileNameW, GetSaveFileNameW, OFN_DONTADDTORECENT,
    OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};

pub struct RecentProjects(PathBuf);

fn replace_paths(items: &mut Vec<PathBuf>, migrated: &HashMap<PathBuf, PathBuf>) {
    let mut seen = HashSet::new();
    items.retain_mut(|path| {
        if let Some(new) = migrated.get(path) {
            path.clone_from(new);
        }
        seen.insert(path.clone())
    });
}

impl RecentProjects {
    pub fn new(data: &Path) -> Self {
        Self(data.join("recent-projects.json"))
    }

    fn read(&self) -> Vec<PathBuf> {
        File::open(&self.0)
            .ok()
            .and_then(|file| serde_json::from_reader(std::io::BufReader::new(file)).ok())
            .unwrap_or_default()
    }

    pub fn available(&self) -> Vec<PathBuf> {
        let mut items = self.read();
        // 浏览列表不改名。只有打开工程时才迁移，这里修复迁移后尚未更新的记录。
        let migrated: HashMap<_, _> = items.iter()
            .filter(|path| path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("json")))
            .filter_map(|old| {
                if old.try_exists().ok()? { return None; }
                let path = old.with_extension("bar");
                path.is_file().then_some((old.clone(), path))
            })
            .collect();
        if !migrated.is_empty() {
            replace_paths(&mut items, &migrated);
            let _ = self.update(|latest| replace_paths(latest, &migrated));
        }
        items.retain(|path| {
            path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("bar") || ext.eq_ignore_ascii_case("json")) && path.is_file()
        });
        items
    }

    pub fn remember(&self, path: &Path) -> Result<()> {
        self.update(|items| {
            items.retain(|item| item != path);
            items.insert(0, path.to_path_buf());
            items.truncate(12);
        })
    }

    fn update(&self, edit: impl FnOnce(&mut Vec<PathBuf>)) -> Result<()> {
        let directory = self.0.parent().ok_or("缺少桌面数据目录")?;
        fs::create_dir_all(directory)?;
        let lock = File::options().read(true).write(true).create(true).truncate(false)
            .open(directory.join("recent-projects.lock"))?;
        lock.lock()?;
        let previous = self.read();
        let mut items = previous.clone();
        edit(&mut items);
        if items == previous { return Ok(()); }
        write_file(&self.0, |file| Ok(serde_json::to_writer_pretty(file, &items)?))
    }
}

#[test]
fn migrated_recents_keep_order_across_retries() {
    let old = PathBuf::from("序曲.json");
    let project = old.with_extension("bar");
    let other = PathBuf::from("尾声.bar");
    let mut items = vec![old.clone(), other.clone(), project.clone()];
    let migrated = HashMap::from([(old, project.clone())]);
    for _ in 0..2 {
        replace_paths(&mut items, &migrated);
        assert_eq!(items, [project.clone(), other.clone()]);
    }
}

pub fn choose(window: &tauri::WebviewWindow, folder: Option<&Path>, create: bool) -> Result<Option<PathBuf>> {
    let owner = window.hwnd()?;
    let filter: Vec<u16> = if create {
        "BarStride 工程 (*.bar)\0*.bar\0\0"
    } else {
        "BarStride 工程 (*.bar)\0*.bar\0旧版 BarStride 工程 (*.json)\0*.json\0\0"
    }.encode_utf16().collect();
    let title: Vec<u16> = if create { "新建 BarStride 工程\0" } else { "打开 BarStride 工程\0" }
        .encode_utf16().collect();
    let extension: Vec<u16> = "bar\0".encode_utf16().collect();
    let initial = folder.map(|folder| folder.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>());
    let mut file = vec![0u16; 32768];
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner.0,
        lpstrFilter: filter.as_ptr(),
        nFilterIndex: 1,
        lpstrFile: file.as_mut_ptr(),
        nMaxFile: file.len() as u32,
        lpstrInitialDir: initial.as_ref().map_or(std::ptr::null(), |path| path.as_ptr()),
        lpstrTitle: title.as_ptr(),
        lpstrDefExt: extension.as_ptr(),
        Flags: OFN_EXPLORER | OFN_NOCHANGEDIR | OFN_DONTADDTORECENT | OFN_PATHMUSTEXIST,
        ..Default::default()
    };
    if !create { dialog.Flags |= OFN_FILEMUSTEXIST; }
    let selected = unsafe {
        if create { GetSaveFileNameW(&mut dialog) } else { GetOpenFileNameW(&mut dialog) }
    };
    if selected == 0 {
        let error = unsafe { CommDlgExtendedError() };
        return if error == 0 { Ok(None) } else { Err(format!("工程文件选择失败（{error}）").into()) };
    }
    let end = file.iter().position(|&unit| unit == 0).unwrap_or(file.len());
    Ok(Some(PathBuf::from(OsString::from_wide(&file[..end]))))
}
