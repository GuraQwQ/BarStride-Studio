use super::{
    analysis::content_id,
    session::TakeSegment,
    song::{Change, Song},
    workbench::{History, Workbench},
};
use crate::project::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Layout {
    pub folders: Vec<Folder>,
    pub markers: Vec<Marker>,
    pub takes: Vec<Layer>,
    pub comps: Vec<Comp>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Folder {
    id: u32,
    name: String,
    tracks: Vec<u32>,
    collapsed: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Marker {
    id: u32,
    name: String,
    start: u32,
    end: Option<u32>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Layer {
    pub batch: String,
    pub source: u32,
    pub pass: u32,
    pub clip: u32,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Comp {
    pub track: u32,
    pub group: u32,
    pub segments: Vec<TakeSegment>,
    pub stamp: String,
}
#[derive(schemars::JsonSchema, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Edit {
    Folder {
        tracks: Vec<u32>,
        name: String,
    },
    Fold {
        id: u32,
        collapsed: bool,
    },
    Reorder {
        tracks: Vec<u32>,
        before: Option<u32>,
    },
    Rename {
        tracks: Vec<u32>,
        prefix: String,
    },
    Shift {
        clips: Vec<u32>,
        ticks: i32,
    },
    Marker {
        name: String,
        start: u32,
        end: Option<u32>,
    },
    RemoveMarker {
        id: u32,
    },
}

fn label(s: &str) -> bool {
    !s.trim().is_empty() && s.chars().count() <= 64
}

impl Layout {
    pub fn is_empty(&self) -> bool {
        self.folders.is_empty()
            && self.markers.is_empty()
            && self.takes.is_empty()
            && self.comps.is_empty()
    }
    pub fn remove_clip(&mut self, clip: u32) {
        self.takes.retain(|l| l.clip != clip);
        let affected: HashSet<_> = self
            .comps
            .iter()
            .filter(|c| c.segments.iter().any(|s| s.clip == clip))
            .map(|c| c.group)
            .collect();
        self.comps.retain(|c| !affected.contains(&c.group));
    }
    pub fn remove_track(&mut self, track: u32) {
        for f in &mut self.folders {
            f.tracks.retain(|id| *id != track);
        }
        self.folders.retain(|f| !f.tracks.is_empty());
        if let Some(group) = self
            .comps
            .iter()
            .find(|c| c.track == track)
            .map(|c| c.group)
        {
            self.comps.retain(|c| c.group != group);
        }
    }
    pub fn validate(&self, song: &Song, id: &mut impl FnMut(u32) -> bool) -> Result<()> {
        let mut members = HashSet::new();
        for f in &self.folders {
            ensure(
                id(f.id)
                    && label(&f.name)
                    && !f.tracks.is_empty()
                    && f.tracks
                        .iter()
                        .all(|t| members.insert(*t) && song.tracks.iter().any(|x| x.id == *t)),
                "轨道文件夹引用无效",
            )?;
        }
        let end = song.timing().end_tick();
        for m in &self.markers {
            ensure(
                id(m.id)
                    && label(&m.name)
                    && m.start < end
                    && m.end.is_none_or(|t| t > m.start && t <= end),
                "标记超出时间轴",
            )?;
        }
        let mut layers = HashSet::new();
        let mut clips = HashSet::new();
        for l in &self.takes {
            ensure(
                l.batch.len() == 32
                    && l.batch.bytes().all(|b| b.is_ascii_hexdigit())
                    && l.source > 0
                    && l.pass > 0
                    && layers.insert((&l.batch, l.source, l.pass))
                    && clips.insert(l.clip)
                    && song.audio_clip(l.clip).is_some(),
                "录音分层无效",
            )?;
        }
        let mut outputs = HashSet::new();
        for c in &self.comps {
            ensure(
                outputs.insert(c.track)
                    && song
                        .tracks
                        .iter()
                        .any(|t| t.id == c.track && t.kind == super::song::TrackKind::Audio)
                    && self
                        .comps
                        .iter()
                        .any(|g| g.track == c.group && g.group == c.group)
                    && (2..=128).contains(&c.segments.len())
                    && c.segments
                        .iter()
                        .all(|s| s.start < s.end && song.audio_clip(s.clip).is_some()),
                "选段来源或轨道无效",
            )?;
        }
        Ok(())
    }
}

impl Workbench {
    pub(super) fn arrange(&mut self, edit: Edit) -> Result<Option<u32>> {
        use Edit::*;
        let mut draft = self.project.clone();
        let mut created = None;
        if let Folder { tracks, .. } | Reorder { tracks, .. } | Rename { tracks, .. } = &edit {
            let mut unique = HashSet::new();
            ensure(
                !tracks.is_empty()
                    && tracks
                        .iter()
                        .all(|id| unique.insert(*id) && draft.tracks.iter().any(|t| t.id == *id)),
                "请先选择有效且不重复的轨道",
            )?;
        }
        let moving = matches!(edit, Shift { .. });
        let action = match edit {
            Folder { tracks, name } => {
                for f in &mut draft.layout.folders {
                    f.tracks.retain(|t| !tracks.contains(t));
                }
                if !name.trim().is_empty() {
                    if let Some(f) = draft
                        .layout
                        .folders
                        .iter_mut()
                        .find(|f| f.name == name.trim())
                    {
                        f.tracks.extend(tracks);
                        created = Some(f.id);
                    } else {
                        let id = draft.allocate()?;
                        draft.layout.folders.push(super::arrangement_edit::Folder {
                            id,
                            name: name.trim().into(),
                            tracks,
                            collapsed: false,
                        });
                        created = Some(id);
                    }
                }
                draft.layout.folders.retain(|f| !f.tracks.is_empty());
                "整理轨道文件夹"
            }
            Fold { id, collapsed } => {
                draft
                    .layout
                    .folders
                    .iter_mut()
                    .find(|f| f.id == id)
                    .ok_or("文件夹已移除")?
                    .collapsed = collapsed;
                "折叠或展开文件夹"
            }
            Reorder { tracks, before } => {
                let (selected, mut rest): (Vec<_>, Vec<_>) = draft
                    .tracks
                    .into_iter()
                    .partition(|t| tracks.contains(&t.id));
                let pos = match before {
                    Some(id) => rest
                        .iter()
                        .position(|t| t.id == id)
                        .ok_or("目标轨不能在选区内")?,
                    None => rest.len(),
                };
                rest.splice(pos..pos, selected);
                draft.tracks = rest;
                "重排轨道"
            }
            Rename { tracks, prefix } => {
                ensure(label(&prefix), "请填写名称前缀")?;
                for (i, t) in draft
                    .tracks
                    .iter_mut()
                    .filter(|t| tracks.contains(&t.id))
                    .enumerate()
                {
                    t.name = format!("{} {}", prefix.trim(), i + 1);
                    ensure(label(&t.name), "轨名过长")?;
                }
                "批量命名"
            }
            Shift { clips, ticks } => {
                let mut unique = HashSet::new();
                ensure(!clips.is_empty() && ticks != 0, "请选中片段并指定偏移量")?;
                for clip in clips {
                    let (frozen, start) = draft
                        .clip(clip)
                        .map(|(t, c)| (t.frozen.is_some(), c.start))
                        .or_else(|| {
                            draft
                                .audio_clip(clip)
                                .map(|(t, c)| (t.frozen.is_some(), c.start))
                        })
                        .ok_or("片段已不存在")?;
                    ensure(!frozen && unique.insert(clip), "不能移动冻结或重复的片段")?;
                    let start = start.checked_add_signed(ticks).ok_or("移动范围越界")?;
                    draft.apply(Change::MoveClip { clip, start })?;
                }
                "批量移动片段"
            }
            Marker { name, start, end } => {
                let id = draft.allocate()?;
                draft.layout.markers.push(super::arrangement_edit::Marker {
                    id,
                    name: name.trim().into(),
                    start,
                    end,
                });
                created = Some(id);
                "添加时间标记"
            }
            RemoveMarker { id } => {
                let index = draft
                    .layout
                    .markers
                    .iter()
                    .position(|m| m.id == id)
                    .ok_or("未找到标记")?;
                draft.layout.markers.remove(index);
                "删除时间标记"
            }
        };
        let history = History::New(action.into());
        if moving {
            self.commit_stretch_edit(draft, history)?;
        } else {
            self.commit(draft, history, false)?;
        }
        Ok(created)
    }
}

pub(super) fn comp_stamp(song: &Song, track: u32, segments: &[TakeSegment]) -> Result<String> {
    let out = song
        .tracks
        .iter()
        .find(|t| t.id == track)
        .ok_or("未找到合成轨")?;
    let sources: Vec<_> = segments
        .iter()
        .map(|s| song.audio_clip(s.clip).map(|(_, c)| c))
        .collect();
    Ok(content_id(
        "comp",
        &serde_json::to_vec(&(&out.audio_clips, sources))?,
    ))
}
