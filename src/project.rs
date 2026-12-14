use serde::{Deserialize, Serialize};
use std::{error::Error, fs, path::Path};
use tempfile::NamedTempFile;

pub type Result<T> = std::result::Result<T, Box<dyn Error>>;
pub const TICKS_PER_BEAT: u32 = 960;
pub const PATTERN_END: u32 = 7680;

#[repr(C)]
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Note {
    #[serde(rename = "@id")]
    pub id: u32,
    #[serde(rename = "@pitch")]
    pub pitch: u32,
    #[serde(rename = "@start")]
    pub start: u32,
    #[serde(rename = "@length")]
    pub length: u32,
    #[serde(rename = "@velocity", default = "default_velocity")]
    pub velocity: u32,
}

fn default_velocity() -> u32 {
    90
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename = "MusicAgentP0")]
pub struct Project {
    #[serde(rename = "@version")]
    version: u32,
    #[serde(rename = "@revision")]
    pub revision: u32,
    #[serde(rename = "Note")]
    pub notes: Vec<Note>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoteEdit {
    pub before: Note,
    pub after: Note,
}

impl NoteEdit {
    pub fn inverse(self) -> Self {
        Self {
            before: self.after,
            after: self.before,
        }
    }
}

impl Project {
    pub fn starter() -> Self {
        let notes = [
            (0, 60, 960, 90),
            (0, 55, 1920, 66),
            (960, 64, 480, 84),
            (1440, 67, 480, 95),
            (1920, 69, 720, 98),
            (1920, 57, 1920, 64),
            (2640, 67, 240, 78),
            (2880, 64, 480, 85),
            (3360, 62, 480, 79),
            (3840, 60, 960, 92),
            (3840, 53, 1920, 65),
            (4800, 65, 480, 89),
            (5280, 69, 480, 96),
            (5760, 67, 720, 92),
            (5760, 55, 1920, 72),
            (6480, 64, 240, 86),
            (6720, 60, 960, 90),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (start, pitch, length, velocity))| Note {
            id: i as u32 + 1,
            pitch,
            start,
            length,
            velocity,
        })
        .collect();
        Self {
            version: 1,
            revision: 0,
            notes,
        }
    }

    pub fn load(path: &Path) -> Result<Self> {
        let xml = fs::read_to_string(path)?;
        let project: Self = quick_xml::de::from_str(&xml)?;
        ensure(project.version == 1, "无效的工程格式")?;
        let mut ids = std::collections::HashSet::new();
        for &note in &project.notes {
            ensure(ids.insert(note.id), "重复的音符标识")?;
            validate_note(note)?;
        }
        Ok(project)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let xml = quick_xml::se::to_string(self)?;
        write_file(path, |file| {
            use std::io::Write;
            file.write_all(xml.as_bytes())?;
            Ok(())
        })
    }

    pub fn apply(&mut self, command: NoteEdit) -> Result<bool> {
        ensure(
            command.before.id == command.after.id,
            "编辑必须保留音符标识",
        )?;
        validate_note(command.after)?;
        let note = self
            .notes
            .iter_mut()
            .find(|note| note.id == command.before.id)
            .ok_or("未找到目标音符")?;
        ensure(*note == command.before, "目标音符已修改，请重新生成候选")?;
        if *note != command.after {
            self.revision = self.revision.checked_add(1).ok_or("修订号已用尽")?;
            *note = command.after;
            return Ok(true);
        }
        Ok(false)
    }
}

fn validate_note(note: Note) -> Result<()> {
    ensure(
        note.id > 0
            && note.pitch < 128
            && (1..=127).contains(&note.velocity)
            && note.length > 0
            && note.length <= PATTERN_END
            && note.start <= PATTERN_END - note.length,
        "音符属性超出范围",
    )
}

pub fn ensure(ok: bool, message: &str) -> Result<()> {
    if ok { Ok(()) } else { Err(message.into()) }
}

pub fn write_file(path: &Path, write: impl FnOnce(&mut fs::File) -> Result<()>) -> Result<()> {
    let mut temp = NamedTempFile::new_in(path.parent().ok_or("缺少输出目录")?)?;
    write(temp.as_file_mut())?;
    temp.as_file().sync_all()?;
    temp.persist(path)?;
    Ok(())
}
