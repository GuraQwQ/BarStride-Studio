#[path = "capture.rs"]
mod capture;
use std::{
    cell::Cell,
    collections::{BTreeSet, HashMap, HashSet},
    ops::Range,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use crate::project::{Result, ensure, write_file};
use serde::{Deserialize, Serialize};

use super::{
    analysis::{self, Analysis, MixAnalysis, MixAnalysisRequest},
    candidate::{Variation, apply_notes, needs_plugin_check, notes_in},
    engine::{Engine, MidiTake, Transport},
    project_assets::{AssetScan, gather_audio_files, managed_audio_entry, publish_collection, read_asset_folder, read_project_json},
    song::{AudioClip, BAR, Change, FrozenTrack, Mix, Note, Song, TimeMap, TrackKind},
};

pub use super::candidate::{
    ArrangementInsert, Candidate, CandidateEdit, CandidateGroup, ClipContext, NoteOperation,
    PlannedGroup, PlannedVariant, VariationSelection,
};

#[path = "difference.rs"]
mod difference;
pub use difference::run_difference_worker;
pub(super) use difference::{BundleWatch,MixJob};

pub enum Command {
    Edit(Change),
    EditNotes {
        clip: u32,
        operations: Vec<NoteOperation>,
    },
    CreateFirstClip(Option<u32>),
    SetClipAgentLock {
        clip: u32,
        locked: bool,
    },
    ApplyCandidate(String),
    Undo,
    Redo,
    RestoreRevision(u32),
}

pub struct Audition {
    pub candidate: bool,
    pub difference: bool,
    pub reference: bool,
    pub range: Range<u32>,
    audio: Option<tempfile::TempPath>,
}

#[derive(schemars::JsonSchema, Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExcerptSource {
    #[default]
    Original,
    Candidate,
}

#[derive(schemars::JsonSchema, Deserialize)]
pub struct ExcerptRequest {
    pub first_bar: u32,
    pub last_bar: u32,
    #[serde(default)]
    pub source: ExcerptSource,
}

#[derive(Serialize)]
pub struct Excerpt {
    pub clip: u32,
    pub revision: u32,
    pub source: ExcerptSource,
    pub start: u32,
    pub end: u32,
    pub audio_start: u32,
    #[serde(skip_serializing)]
    pub(super) timing: TimeMap,
}

pub fn bar_span(range: Range<u32>) -> String {
    bar_span_at(range, BAR)
}

pub fn bar_span_at(range: Range<u32>, bar_ticks: u32) -> String {
    let first = range.start / bar_ticks + 1;
    let last = range.end.saturating_sub(1).max(range.start) / bar_ticks + 1;
    bar_span_numbers(first, last)
}

pub(super) fn bar_span_numbers(first: u32, last: u32) -> String {
    if first == last {
        format!("第 {first} 小节")
    } else {
        format!("第 {first}–{last} 小节")
    }
}

type DiscardedCandidate = (Candidate, Vec<(String, Candidate)>, usize, Option<String>);

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RecordingKind { Audio, Midi, Humming }

struct StretchEdit {
    pending: Song,
    history: History,
    base_revision: u32,
    job: super::engine::StretchPreparation,
    repair: Option<super::repair_clip::RepairFile>,
}

// 同一次采集始终作为一个恢复单元，旧日志的单轨记录读入后也走同一条提交路径。
#[derive(Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum AudioTake {
    One((u32, AudioClip)),
    Group { clips: Vec<(u32, u32, AudioClip)> },
}

impl AudioTake {
    fn clips(&self) -> impl Iterator<Item = (u32, u32, &AudioClip)> {
        let (one, group) = match self {
            Self::One((id,clip)) => (Some((*id,1,clip)), &[][..]),
            Self::Group {clips} => (None, clips.as_slice()),
        };
        one.into_iter().chain(group.iter().map(|(id,pass,c)| (*id,*pass,c)))
    }
}

type Take = (u32, Option<AudioTake>, Option<(u32, u32, MidiTake)>);
#[derive(Deserialize)]
#[serde(untagged)]
enum TakeFile {
    Multiple { takes: Vec<Take> },
    Single(Take),
}

#[derive(Default, serde::Serialize)]
pub(super) struct EditTimings {
    pub save_revision: u32,
    pub serialize_us: u64,
    pub sync_file_us: u64,
    pub publish_us: u64,
    pub graph_us: u64,
}

struct SaveOutputFile {
    // 手动保存仍须由工作台核对修订后发布。
    pending: Option<tempfile::NamedTempFile>,
    timings: EditTimings,
}

struct SaveJob{
    automatic:bool,
    revision:u32,
    cancel:std::sync::Arc<std::sync::atomic::AtomicBool>,
    task:Option<std::thread::JoinHandle<std::result::Result<SaveOutputFile,String>>>,
}

impl Drop for SaveJob {
    fn drop(&mut self) {
        // 释放工程独占锁前保证旧工作台再也不能替换文件。
        if let Some(task)=self.task.take(){
            self.cancel.store(true,std::sync::atomic::Ordering::Release);
            let _=task.join();
        }
    }
}

struct SaveOutput<'a>(&'a mut std::fs::File,&'a std::sync::atomic::AtomicBool);
impl std::io::Write for SaveOutput<'_>{
    fn write(&mut self,buf:&[u8])->std::io::Result<usize>{
        if self.1.load(std::sync::atomic::Ordering::Relaxed){return Err(std::io::Error::other("已取消保存"));}
        self.0.write(buf)
    }
    fn flush(&mut self)->std::io::Result<()>{self.0.flush()}
}

pub struct Workbench {
    pub project: Song,
    pub path: PathBuf,
    pub engine: Engine,
    pub(super) group_limits: super::tool_contract::GroupLimits,
    pub(super) recording: Option<u32>,
    pub(super) pending_recording: Option<AudioTake>,
    pub(super) inputs: Vec<super::devices::TrackInput>,
    pub(super) bank_active: bool,
    pub(super) gesture: Option<super::automation_write::Gesture>,
    space_check: std::time::Instant,
    capture_files: (String,Vec<PathBuf>),
    pub(super) punch_end: Option<u32>,
    pub(super) recording_kind: Option<RecordingKind>,
    pending_midi: Option<(u32, u32, MidiTake)>,
    unsaved_takes: Vec<Take>,
    recovery_queue: std::collections::VecDeque<Take>,
    recovery_blocked: bool,
    pub(super) portable:bool,
    recording_start: u32,
    humming_target: Option<u32>,
    humming_worker: Option<(u32, super::engine::AudioWorker)>,
    pub(super) humming_error: Option<String>,
    stretch_edit: Option<StretchEdit>,
    pub(super) stretch_error: Option<String>,
    humming_audio: Option<(AudioClip, bool)>,
    pub(super) note_review: Option<serde_json::Value>,
    humming_analysis: Option<std::sync::mpsc::Receiver<std::result::Result<Vec<super::humming::HummedNote>, String>>>,
    pub(super) metronome: bool,
    pub(super) count_in: bool,
    pub candidate: Option<Candidate>,
    pub(super) review_generation: u64,
    pub(super) candidate_thread: Option<String>,
    pub audition: Option<Audition>,
    pub(super) difference: difference::Difference,
    pub audition_solo: bool,
    audition_window: Option<Range<u32>>,
    pub playback_revision: Option<u32>,
    pub sync_error: Option<String>,
    pub(super) save_error: Option<String>,
    save_job:Option<SaveJob>,
    pub(super) timings:EditTimings,
    polled_edits: bool,
    preview_active: std::cell::Cell<bool>,
    live_edit:Option<(std::time::Instant,std::time::Instant)>,
    pub variants: Vec<(String, Candidate)>,
    pub variant: usize,
    pub loop_range: Option<Range<u32>>,
    pub autosave: bool,
    pub saved_revision: u32,
    pub playback_anchor: f64,
    excerpt_renders: Cell<(u64, Duration)>,
    pub(super) render_ceiling: Cell<Option<u64>>,
    pub(super) reference_windows: super::transcription::compare::ReferenceWindows,
    discarded: Option<DiscardedCandidate>,
    preview_param_baselines: HashMap<(u32, u32, u32), f32>,
    undo: Vec<(Song, String)>,
    redo: Vec<(Song, String)>,
}

impl Workbench {
    pub(super) fn project_path(mut path: PathBuf) -> PathBuf {
        if path.extension().is_none_or(|ext| ext.eq_ignore_ascii_case("xml") || ext.eq_ignore_ascii_case("json")) {
            path.set_extension("bar");
        }
        path
    }

    pub fn open(path: PathBuf, hosted: bool) -> Result<Self> {
        Self::open_with_policy(path, hosted, false)
    }

    pub(super) fn open_with_policy(path: PathBuf, hosted: bool, require_file: bool) -> Result<Self> {
        let (app,marker,portable) = Self::prepare_open(path,hosted,require_file)?;
        app.finish_open(marker,portable)
    }

    pub(super) fn prepare_open(path: PathBuf, hosted: bool, require_file: bool) -> Result<(Self,Option<PathBuf>,bool)> {
        let path = Self::project_path(path);
        let folder = path.parent().ok_or("工程缺少目录")?;
        std::fs::create_dir_all(folder)?;
        let (mut project, mut history) = Song::open_project(&path, require_file)?;
        let saved_revision = project.revision;
        let mut engine = Engine::open(folder, path.with_extension("barstride-audio"), hosted)?;
        let marker=path.with_extension("barstride-loading.json");
        let has_plugins=project.vst3_slots().next().is_some() || history.undo.iter().chain(&history.redo)
            .any(|(s,_)|s.vst3_slots().any(|(_,_,_,uid)|uid.is_none()));
        engine.interrupted_load=has_plugins && marker.try_exists()?;
        let portable=history.portable;
        engine.guarded_session=engine.interrupted_load || portable;
        let guard=has_plugins && !engine.safe_mode();
        if guard {
            write_file(&marker,|f| {
                serde_json::to_writer(f,&serde_json::json!({"revision":project.revision,
                    "slots":project.vst3_slots().map(|(track,slot,_,_)|(track,slot)).collect::<Vec<_>>()}))?;
                Ok(())
            })?;
        }
        if !engine.safe_mode() {
            super::vst3::migrate(&engine, &mut project, &mut history)?;
        }
        let mut scan = AssetScan::new(&engine, &path);
        scan.update(&mut project, true);
        for (prior, _) in history.undo.iter_mut().chain(&mut history.redo) {
            scan.update(prior, true);
        }
        let autosave = !path.with_extension("barstride-no-autosave").try_exists()?;
        let app = Self {
            group_limits: super::tool_contract::GroupLimits::load(),
            playback_revision: None,
            sync_error: None,
            save_error: None,
            save_job:None,
            timings:EditTimings::default(),
            polled_edits:false,
            preview_active:std::cell::Cell::new(false),
            live_edit:None,
            project,
            engine,
            recording: None,
            pending_recording: None,
            space_check:std::time::Instant::now(),
            capture_files:Default::default(),
            inputs: Vec::new(), bank_active: false, punch_end: None, gesture:None,
            recording_kind: None,
            pending_midi: None,
            unsaved_takes: Vec::new(),
            recovery_queue: Default::default(),
            recovery_blocked: false, portable,
            recording_start: 0,
            humming_target: None,
            humming_worker: None,
            humming_error: None,
            stretch_edit: None,
            stretch_error: None,
            humming_audio: None,
            note_review: None,
            humming_analysis: None,
            metronome: false,
            count_in: true,
            path,
            candidate: None,
            review_generation: 0,
            candidate_thread: None,
            audition: None,
            difference: Default::default(),
            audition_solo: false,
            audition_window: None,
            variants: Vec::new(),
            variant: 0,
            loop_range: None,
            autosave,
            saved_revision,
            playback_anchor: 0.0,
            excerpt_renders: Cell::default(),
            render_ceiling: Cell::default(),
            reference_windows: Default::default(),
            discarded: None,
            preview_param_baselines: HashMap::new(),
            undo: history.undo,
            redo: history.redo,
        };
        Ok((app, guard.then_some(marker), portable))
    }

    pub(super) fn finish_open(self, marker: Option<PathBuf>, portable: bool) -> Result<Self> {
        let mut app = self;
        // 保留可编辑的工程，插件缺失时可以从轨道移除或重新选择。
        let loaded=app.sync_committed();
        if let Some(marker) = marker && loaded.is_ok() {
            std::fs::remove_file(marker)?;
        }
        if portable && app.project.vst3_slots().next().is_some() {
            app.sync_error=Some("归集工程已隔离外部插件，请核对依赖并按槽恢复".into());
        }
        if app.engine.interrupted_load {
            app.sync_error=Some("上次插件加载未完成，本次跳过外部插件。请核对并逐槽恢复".into());
        }
        if let Err(error) = app.recover_take().and_then(|()|app.recover_capture()) {
            app.recovery_blocked = true;
            app.sync_error = Some(format!("读取待保存录音失败：{error}"));
        }
        Ok(app)
    }

    pub(super) fn saving(&self)->bool{self.save_job.is_some()}

    fn save_prefix(path:&Path)->String{
        let id=super::analysis::content_id("save",path.file_name().unwrap_or_default().as_encoded_bytes());
        format!(".barstride-{id}-")
    }

    // 工程独占锁拿到后，遗留的临时副本尚未经会话确认，不能用于恢复。
    pub(super) fn clean_unpublished(path:&Path)->Result<()>{
        let parent=path.parent().ok_or("缺少工程目录")?;
        let prefix=Self::save_prefix(path);
        let entries=match std::fs::read_dir(parent){
            Ok(entries)=>entries,
            Err(e)=>{eprintln!("无法查找未发布的保存副本：{e}");return Ok(())}
        };
        for entry in entries.flatten() {
            let name=entry.file_name();
            if name.to_str().and_then(|s|s.strip_prefix(&prefix)).is_some_and(|tail|tail.len()==12 && tail.bytes().all(|b|b.is_ascii_alphanumeric())) && entry.file_type().is_ok_and(|kind|kind.is_file()){
                if let Err(e)=std::fs::remove_file(entry.path()){eprintln!("清理未发布的保存副本失败：{e}");}
            }
        }
        Ok(())
    }

    pub(super) fn autosaving(&self)->bool{self.save_job.as_ref().is_some_and(|job|job.automatic && !job.cancel.load(std::sync::atomic::Ordering::Relaxed))}

    pub(super) fn start_save(&mut self)->Result<()> { self.launch_save(false) }

    fn launch_save(&mut self,automatic:bool)->Result<()> {
        ensure(!self.saving(),"已有后台保存任务")?;
        let (song,undo,redo,portable)=(self.project.clone(),self.undo.clone(),self.redo.clone(),self.portable);
        let cancel=std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag=cancel.clone();
        let path=self.path.clone();
        let task=std::thread::Builder::new().name("project-save".into()).spawn(move||{
            let write=||->Result<SaveOutputFile>{
                let start=std::time::Instant::now();
                use std::io::Write;
                let parent=path.parent().ok_or("缺少工程目录")?;
                let mut tmp=tempfile::Builder::new().prefix(&Self::save_prefix(&path)).rand_bytes(12).tempfile_in(parent)?;
                let mut out=std::io::BufWriter::with_capacity(64*1024,SaveOutput(tmp.as_file_mut(),&flag));
                fn entries(stack:&[(Song,String)])->Vec<(&Song,&str)>{stack.iter().map(|(s,l)|(s,l.as_str())).collect()}
                super::song::ProjectHistory::write(&mut out,&song,portable,entries(&undo),entries(&redo))?;
                out.flush()?;
                drop(out);
                ensure(!flag.load(std::sync::atomic::Ordering::Relaxed),"已取消保存")?;
                let serialize_us=start.elapsed().as_micros() as u64;
                let sync=std::time::Instant::now();
                tmp.as_file().sync_all()?;
                let mut timings=EditTimings{save_revision:song.revision,serialize_us,
                    sync_file_us:sync.elapsed().as_micros() as u64,..Default::default()};
                let pending=if automatic {
                    ensure(!flag.load(std::sync::atomic::Ordering::Acquire),"已取消自动保存")?;
                    let publish=std::time::Instant::now();
                    tmp.persist(&path)?;
                    timings.publish_us=publish.elapsed().as_micros() as u64;
                    None
                } else {Some(tmp)};
                Ok(SaveOutputFile{pending,timings})
            };
            write().map_err(|e|e.to_string())
        })?;
        self.save_job=Some(SaveJob{automatic,revision:self.project.revision,cancel,task:Some(task)});
        self.save_error=None;
        Ok(())
    }

    pub(super) fn cancel_save(&mut self){
        if let Some(job)=&self.save_job{job.cancel.store(true,std::sync::atomic::Ordering::Relaxed);}
    }

    pub(super) fn poll_save(&mut self,wait:bool){
        loop {
        if !self.save_job.as_ref().is_some_and(|j|wait||j.task.as_ref().is_some_and(|t|t.is_finished())){return;}
        let mut job=self.save_job.take().unwrap();
        let (automatic,revision)=(job.automatic,job.revision);
        let cancelled=job.cancel.load(std::sync::atomic::Ordering::Acquire);
        let outcome=job.task.take().unwrap().join();
        // 取消到达时文件可能已经原子发布，成功回执必须和磁盘保持一致。
        if cancelled && (!automatic || !matches!(outcome,Ok(Ok(_)))) {return;}
        let finish=||->Result<()>{
            let mut result=outcome.map_err(|_|"后台保存线程退出")??;
            if !automatic && self.project.revision!=revision{
                ensure(self.project.revision==self.saved_revision,"保存期间工程已变化，请保存最新修订")?;
                return Ok(())
            }
            if let Some(tmp)=result.pending{
                let publish=std::time::Instant::now();
                tmp.persist(&self.path)?;
                result.timings.publish_us=publish.elapsed().as_micros() as u64;
            }
            result.timings.graph_us=self.timings.graph_us;
            self.timings=result.timings;
            self.saved_revision=revision;
            if revision==self.project.revision{self.clear_saved_takes()?;}
            Ok(())
        };
        if let Err(e)=finish(){self.save_error=Some(format!("后台保存失败，请重试：{e}"));return;}
        // 同一时刻只有一份副本在写。发布后若有新编辑，直接取最新修订。
        if cancelled || !automatic || !self.autosave || self.project.revision==self.saved_revision{return;}
        if let Err(e)=self.launch_save(true){self.save_error=Some(e.to_string());return;}
        }
    }

    /// 仅由能持续调用 advance_edits 且关闭前等待落盘的宿主启用。
    pub fn enable_edit_polling(&mut self) { self.polled_edits=true; }

    /// 由拥有播放图的会话线程轮询。连续 MIDI 手势共享一次播放图更新。
    pub fn advance_edits(&mut self) {
        self.poll_save(false);
        if self.live_edit.is_some_and(|(first,last)|first.elapsed().as_millis()>=150 || last.elapsed().as_millis()>=75){
            self.live_edit=None;
            if self.playback_revision!=Some(self.project.revision) && self.audition.is_none() && self.recording.is_none() && self.gesture.is_none(){
                self.sync_midi();
            }
        }
    }

    fn sync_midi(&mut self) {
        let began=std::time::Instant::now();
        if self.playback_revision.is_some() && self.sync_error.is_none() && !self.preview_active.get()
            && self.engine.refresh_midi(&self.project).is_ok() {
            self.mark_synced();
        } else {
            let _=self.sync_committed();
        }
        self.timings.graph_us=began.elapsed().as_micros() as u64;
    }

    pub fn save(&mut self) -> Result<()> {
        if self.autosaving() && self.save_job.as_ref().is_some_and(|j| j.revision==self.project.revision) {
            self.poll_save(true);
            if self.saved_revision==self.project.revision && self.save_error.is_none() {return Ok(());}
        }
        self.cancel_save();
        self.poll_save(true);
        self.save_project(&self.project, None)?;
        self.saved_revision = self.project.revision;
        self.save_error = None;
        self.clear_saved_takes()?;
        Ok(())
    }

    fn save_project(&self, song: &Song, edit: Option<&History>) -> Result<()> {
        self.write_project(&self.path, song, edit)
    }

    fn write_project(&self, path: &Path, song: &Song, edit: Option<&History>) -> Result<()> {
        type Entry<'a> = (&'a Song, &'a str);
        let mut undo: Vec<Entry<'_>> = self.undo.iter().map(|(s, l)| (s, l.as_str())).collect();
        let mut redo: Vec<Entry<'_>> = self.redo.iter().map(|(s, l)| (s, l.as_str())).collect();
        match edit {
            Some(History::New(label)) => {
                undo.push((&self.project, label));
                redo.clear();
            }
            Some(History::Undo(index)) => {
                navigate_history(&mut undo, &mut redo, &self.project, *index)
            }
            Some(History::Redo(index)) => {
                navigate_history(&mut redo, &mut undo, &self.project, *index)
            }
            None => (),
        }
        write_file(path, |file| {
            use std::io::{BufWriter, Write};
            let mut out = BufWriter::with_capacity(64 * 1024, file);
            let portable=self.portable || (path!=self.path && (song.vst3_slots().next().is_some()
                || undo.iter().chain(&redo).any(|(s,_)|s.vst3_slots().next().is_some())));
            super::song::ProjectHistory::write(&mut out,song,portable,undo,redo)?;
            out.flush()?;
            Ok(())
        })
    }

    pub fn set_autosave(&mut self, enabled: bool) -> Result<()> {
        if self.autosave == enabled {
            return Ok(());
        }
        let path = self.path.with_extension("barstride-no-autosave");
        if enabled {
            self.save()?;
            match std::fs::remove_file(path) {
                Ok(()) => (),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
                Err(error) => return Err(error.into()),
            }
        } else {
            self.poll_save(true);
            write_file(&path, |_| Ok(()))?;
        }
        self.autosave = enabled;
        Ok(())
    }

    pub fn dispatch(&mut self, command: Command) -> Result<Option<u32>> {
        ensure(self.recording.is_none(), "请先停止录音")?;
        ensure(!self.stretch_processing(), "请等待音频拉伸完成")?;
        self.poll_save(false);
        let (pending, history) = match command {
            Command::CreateFirstClip(track) => {
                ensure(self.project.end() == 0, "请在编辑器中选取现有片段")?;
                let mut pending = self.project.clone();
                let track = match track.or_else(|| {
                    pending
                        .tracks
                        .iter()
                        .find(|t| t.kind == TrackKind::Midi)
                        .map(|t| t.id)
                }) {
                    Some(id) => id,
                    None => pending.apply(Change::AddTrack)?.ok_or("无法创建 MIDI 轨")?,
                };
                let clip = pending.apply(Change::AddClip {
                    track,
                    start: 0,
                    length: self.project.timing().before_bar(5),
                })?;
                self.commit(pending, History::New("创建四小节片段".into()), false)?;
                return Ok(clip);
            }
            Command::Undo => (
                self.undo.last().map(|(song, _)| song),
                History::Undo(self.undo.len().saturating_sub(1)),
            ),
            Command::Redo => (
                self.redo.last().map(|(song, _)| song),
                History::Redo(self.redo.len().saturating_sub(1)),
            ),
            Command::RestoreRevision(revision) => {
                if revision == self.project.revision {
                    return Ok(None);
                }
                if let Some(index) = self
                    .undo
                    .iter()
                    .position(|(song, _)| song.revision == revision)
                {
                    (Some(&self.undo[index].0), History::Undo(index))
                } else if let Some(index) = self
                    .redo
                    .iter()
                    .position(|(song, _)| song.revision == revision)
                {
                    (Some(&self.redo[index].0), History::Redo(index))
                } else {
                    return Err("未找到该工程修订".into());
                }
            }
            Command::Edit(mut edit) => {
                super::vst3::resolve_edit(&self.engine,&mut edit)?;
                let check_plugin = needs_plugin_check(&edit);
                let prepare_audio = matches!(edit, Change::SetTiming { .. } | Change::SetTimingChange(_) | Change::SetTimingPoints(_)
                    | Change::MoveClip { .. } | Change::SetAudioWarp { .. } | Change::TrimAudioClip { .. } | Change::SplitAudioClip { .. } | Change::SetAudioClipLoop { .. });
                let label = change_label(&edit);
                let mut pending = self.project.clone();
                let result = pending.apply(edit)?;
                if pending != self.project {
                    if prepare_audio {
                        self.commit_stretch_edit(pending, History::New(label.into()))?;
                    } else {
                        self.commit(pending, History::New(label.into()), check_plugin)?;
                    }
                } else if matches!(label, "调整轨道混音" | "调整乐器宏控制") {
                    self.sync_committed()?;
                }
                return Ok(result);
            }
            Command::EditNotes { clip, operations } => {
                ensure(!operations.is_empty(), "请提供至少一条音符操作")?;
                let (track, _) = self.project.clip(clip).ok_or("未找到片段")?;
                ensure(track.frozen.is_none() && !self.project.clip_agent_locked(clip), "请先解除片段保护或轨道冻结")?;
                let mut pending = self.project.clone();
                apply_notes(&mut pending, clip, operations)?;
                if pending != self.project {
                    self.commit(pending, History::New("批量编辑音符".into()), false)?;
                }
                return Ok(None);
            }
            Command::SetClipAgentLock { clip, locked } => {
                let mut pending = self.project.clone();
                if pending.set_clip_agent_lock(clip, locked)? {
                    let label = if locked {
                        "锁定 Agent 编辑"
                    } else {
                        "解锁 Agent 编辑"
                    };
                    self.commit(pending, History::New(label.into()), false)?;
                }
                return Ok(None);
            }
            Command::ApplyCandidate(label) => {
                let candidate = self.candidate.as_ref().ok_or("请选择一个候选")?;
                ensure(
                    candidate.groups.iter().any(|group| group.enabled),
                    "请选择要提交的改动",
                )?;
                self.check_candidate_sources(candidate)?;
                let pending = self.candidate_preview(candidate)?;
                self.commit(
                    pending,
                    History::New(label),
                    candidate.needs_plugin_check(),
                )?;
                self.candidate = None;
                self.candidate_thread = None;
                self.variants.clear();
                self.discarded = None;
                return Ok(None);
            }
        };
        if let Some(pending) = pending.cloned() {
            self.commit_stretch_edit(pending, history)?;
        }
        Ok(None)
    }
    pub(super) fn stretch_processing(&self) -> bool { self.stretch_edit.is_some() }

    pub(super) fn commit_stretch_edit(&mut self, pending: Song, history: History) -> Result<()> {
        self.stretch_error = None;
        pending.validate()?;
        if let Some(job) = self.engine.begin_prepare_stretch(&pending)? {
            self.stretch_edit = Some(StretchEdit { base_revision: self.project.revision, pending, history, job, repair: None });
            return Ok(());
        }
        self.commit(pending, history, false)
    }

    pub(super) fn retain_repair(&mut self, mut file: super::repair_clip::RepairFile) {
        if let Some(edit) = &mut self.stretch_edit {
            edit.repair = Some(file);
        } else {
            file.keep();
        }
    }

    pub(super) fn poll_stretch(&mut self) -> Result<()> {
        let Some(result) = self.stretch_edit.as_ref().and_then(|edit| edit.job.poll()) else { return Ok(()); };
        let edit = self.stretch_edit.take().expect("拉伸任务存在");
        result?;
        ensure(self.project.revision == edit.base_revision, "工程已修改，请重新应用音频拉伸")?;
        self.commit(edit.pending, edit.history, false)?;
        if let Some(mut file) = edit.repair { file.keep(); }
        Ok(())
    }

    pub(super) fn prepare_commit(&self,pending:&mut Song,new_edit:bool)->Result<()>{
        self.engine.check_isolated_effects(pending)?;
        ensure(self.gesture.is_none(), "请先结束自动化录制")?;
        if new_edit {
            pending.invalidate_freezes(&self.project);
        }
        pending.revision = self.project.revision.checked_add(1).ok_or("修订号已用尽")?;
        pending.next_id = pending.next_id.max(self.project.next_id);
        pending.validate_against(Some(&self.project))?;
        pending.check_playback_cues(&self.inputs)?;
        AssetScan::new(&self.engine, &self.path).update(pending, false);
        Ok(())
    }

    pub(super) fn commit(&mut self, mut pending: Song, history: History, check_plugin: bool) -> Result<()> {
        self.prepare_commit(&mut pending,matches!(history,History::New(_)))?;
        if check_plugin {
            self.restore_preview_plugin_parameters();
            let result = self.engine.set_project(&pending)
                .and_then(|()| super::vst3::check_loaded(&self.engine, &self.project, &pending));
            self.restore_on_error(result)?;
        }
        let midi_only=self.polled_edits && !check_plugin && self.candidate.is_none() && self.recording.is_none()
            && self.audition.is_none() && self.inputs.is_empty() && !self.recording_pending()
            && self.project.tracks.len()==pending.tracks.len() && self.project.patterns.len()==pending.patterns.len()
            && {
                let mut old=self.project.clone();
                old.revision=pending.revision;
                old.next_id=pending.next_id;
                for (a,b) in old.tracks.iter_mut().zip(&pending.tracks){
                    for (x,y) in a.clips.iter_mut().zip(&b.clips){x.start=y.start;}
                }
                old.patterns.clone_from(&pending.patterns);
                old==pending
            };
        let background=self.autosave && midi_only && (!self.saving() || self.autosaving());
        if self.autosave && !background && self.saving() {
            // 同步写之前先结束旧写入。不能让较早的自动保存覆盖这次提交。
            self.cancel_save();
            self.poll_save(true);
        }
        if self.autosave && !background
            && let Err(error) = self.save_project(&pending, Some(&history))
        {
            return if check_plugin { self.restore_on_error(Err(error)) } else { Err(error) };
        }
        self.difference.invalidate();
        let prior = std::mem::replace(&mut self.project, pending);
        self.engine.retire_removed_effects(&self.project);
        let prior_end=prior.end();
        let prior_revision=prior.revision;
        let previous_inputs = self.inputs.len();
        self.inputs.retain(|r| self.project.tracks.iter().any(|t| t.id == r.track && t.kind == TrackKind::Audio && t.frozen.is_none()));
        let mut reroute = previous_inputs != self.inputs.len();
        for r in &mut self.inputs {
            let before = r.playback.len();
            r.playback.retain(|cue| self.project.tracks.iter().any(|t| t.id == cue.track));
            reroute |= before != r.playback.len();
        }
        if prior.timing() != self.project.timing() {
            let end = self.project.timing().end_tick();
            self.playback_anchor = self.playback_anchor.min(f64::from(end));
            self.loop_range = self.loop_range.take().filter(|range| range.end <= end);
            self.audition_window = self.audition_window.take().filter(|range| range.end <= end);
        }
        if self.autosave && !background {
            self.saved_revision = self.project.revision;
            self.save_error = None;
        }
        match history {
            History::New(label) => {
                self.undo.push((prior, label));
                self.redo.clear();
            }
            History::Undo(index) => navigate_history(&mut self.undo, &mut self.redo, prior, index),
            History::Redo(index) => navigate_history(&mut self.redo, &mut self.undo, prior, index),
        }
        if background && !self.saving() && let Err(e)=self.launch_save(true){
            self.save_error=Some(format!("自动保存未启动，请重试：{e}"));
        }
        if check_plugin {
            self.mark_synced();
            if let Err(error) = self.engine.set_metronome(self.metronome).and_then(|_| self.refresh_loop()) {
                self.playback_revision = None;
                self.sync_error = Some(error.to_string());
            }
        } else if midi_only && self.project.vst3_slots().next().is_some() {
            // 原生窗口可在任意一次编辑后立即捕获参数，播放修订不能延后发布。
            if self.playback_revision==Some(prior_revision) { self.sync_midi(); }
            else { let _=self.sync_committed(); }
        } else if midi_only && self.engine.status().playing!=0 && (self.live_edit.is_some() || self.playback_revision==Some(prior_revision)) {
            let timing=self.project.timing();
            let tick=self.engine.status().tick as u32;
            if timing.seconds(self.project.end().min(prior_end)) - timing.seconds(tick) < 0.3 {
                let _=self.sync_committed();
                return Ok(());
            }
            let now=std::time::Instant::now();
            self.live_edit.get_or_insert((now,now)).1=now;
        } else if !midi_only || self.engine.status().playing!=0 {
            let _ = self.sync_committed();
        }
        if reroute { self.resume_inputs(); }
        Ok(())
    }

    fn clear_audition(&mut self) {
        if let Some(path) = self.audition.take().and_then(|item| item.audio) {
            // Windows 上实时图和音频缓存可能仍持有临时 WAV。
            let _ = self.engine.release_audio_file_paths(&[path.to_path_buf()]);
        }
    }

    fn mark_synced(&mut self) {
        self.preview_active.set(false);
        self.playback_revision = Some(self.project.revision);
        self.sync_error = None;
        self.clear_audition();
    }

    fn project_for_playback(&self, song: &Song) -> Result<()> {
        song.check_playback_cues(&self.inputs)?;
        self.engine.set_project(song)?;
        self.engine.set_metronome(self.metronome)?;
        self.refresh_loop()
    }

    // 工程和历史已独立落盘。播放图失败只恢复最近可用投影，下一次播放重试当前修订。
    pub(super) fn sync_committed(&mut self) -> Result<()> {
        self.live_edit=None;
        self.difference.cancel();
        let previous = self.playback_revision.take();
        self.clear_audition();
        self.restore_preview_plugin_parameters();
        if let Err(error) = self.project_for_playback(&self.project) {
            let _ = self.engine.play(false, None);
            let mut message = error.to_string();
            if let Some((song, _)) = self.undo.iter().chain(&self.redo)
                .find(|(song, _)| Some(song.revision) == previous)
            {
                match self.project_for_playback(song) {
                    Ok(()) => {
                        self.playback_revision = previous;
                        message.push_str(&format!("，播放已回到修订 {}", song.revision));
                    }
                    Err(rollback) => message.push_str(&format!("，恢复播放失败：{rollback}")),
                }
            }
            self.sync_error = Some(message.clone());
            return Err(message.into());
        }
        self.mark_synced();
        Ok(())
    }

    fn restore_on_error(&mut self, result: Result<()>) -> Result<()> {
        if let Err(error) = result {
            if let Err(rollback) = self.sync_committed() {
                return Err(format!("{error}，恢复正式工程播放失败：{rollback}").into());
            }
            return Err(error);
        }
        Ok(())
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|(_, label)| label.as_str())
    }
    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|(_, label)| label.as_str())
    }

    pub(super) fn history(&self) -> serde_json::Value {
        let entries = |stack: &[(Song, String)]| -> Vec<_> {
            stack.iter().rev().map(|(song, label)| {
                serde_json::json!({ "revision": song.revision, "label": label })
            }).collect()
        };
        serde_json::json!({
            "revision": self.project.revision, "saved_revision": self.saved_revision,
            "undo": entries(&self.undo), "redo": entries(&self.redo),
        })
    }

    pub(super) fn preview_instrument_macro(&self, track: u32, r#macro: super::instrument::InstrumentMacro, value: Option<u8>) -> Result<()> {
        if self.gesture.is_some() || self.audition.is_some() || self.recording.is_some() {
            return Ok(());
        }
        if let Some(value) = value {
            let mut song = self.project.clone();
            song.apply(Change::SetInstrumentMacro { track, r#macro, value })?;
            song.invalidate_freezes(&self.project);
            self.preview_active.set(true);
            self.engine.set_project(&song)
        } else {
            self.engine.set_project(&self.project)
        }
    }

    pub fn preview_mix(&self, track: u32, mix: Mix) -> Result<()> {
        if self.gesture.is_some() || self.audition.is_some() || self.recording.is_some() {
            return Ok(());
        }
        let mut song = self.project.clone();
        song.apply(self.project.fader_change(track, mix)?)?;
        song.validate()?;
        self.preview_active.set(true);
        self.engine.set_project(&song)
    }

    pub fn preview_master(&self, db: Option<i32>) -> Result<()> {
        if self.gesture.is_some() || self.audition.is_some() || self.recording.is_some() {
            return Ok(());
        }
        if let Some(db) = db {
            ensure((-60..=6).contains(&db), "无效的主音量")?;
        }
        if self.engine.status().device_ready == 0 {
            return Ok(());
        }
        if let Some(db) = db {
            let mut song = self.project.clone();
            song.apply(Change::SetMaster { db })?;
            song.validate()?;
            self.preview_active.set(true);
            self.engine.set_project(&song)
        } else {
            self.engine.set_project(&self.project)
        }
    }

    fn committed_plugin_parameter(
        &self,
        track: u32,
        instrument: bool,
        slot: u32,
        parameter: u32,
    ) -> Option<f32> {
        let effect_id = (slot != 0).then_some(slot);
        let list = if track == 0 {
            self.project.master_parameters.as_slice()
        } else {
            self.project
                .tracks
                .iter()
                .find(|item| item.id == track)?
                .plugin_parameters
                .as_slice()
        };
        list.iter()
            .find(|item| {
                item.instrument == instrument
                    && item.effect_id == effect_id
                    && item.parameter == parameter
            })
            .map(|item| (f64::from(item.value) / f64::from(super::song::PARAMETER_SCALE)) as f32)
    }

    pub(super) fn restore_preview_plugin_parameters(&mut self) {
        if self.preview_param_baselines.is_empty() {
            return;
        }
        let baselines = std::mem::take(&mut self.preview_param_baselines);
        if self.engine.status().device_ready == 0 {
            return;
        }
        for ((track, slot, parameter), baseline) in baselines {
            let _ = self.engine.set_plugin_parameter(track, slot, parameter, baseline);
        }
    }

    pub fn preview_plugin_parameter(
        &mut self,
        track: u32,
        instrument: bool,
        effect_id: Option<u32>,
        parameter: u32,
        value: Option<f32>,
    ) -> Result<()> {
        if self.gesture.is_some() || self.audition.is_some() || self.recording.is_some() {
            return Ok(());
        }
        let Some(value) = value else {
            let Ok(slot) = self.project.plugin_slot(track, instrument, effect_id) else {
                return Ok(());
            };
            let baseline = self.preview_param_baselines.remove(&(track, slot, parameter));
            if self.engine.status().device_ready == 0 {
                return Ok(());
            }
            if let Some(restore) = self
                .committed_plugin_parameter(track, instrument, slot, parameter)
                .or(baseline)
            {
                let _ = self.engine.set_plugin_parameter(track, slot, parameter, restore);
            }
            return Ok(());
        };
        ensure(value.is_finite() && (0.0..=1.0).contains(&value), "插件参数须在 0–1 范围")?;
        let slot = self.project.plugin_slot(track, instrument, effect_id)?;
        if track != 0
            && self
                .project
                .tracks
                .iter()
                .any(|item| item.id == track && item.frozen.is_some())
        {
            return Ok(());
        }
        if self.engine.status().device_ready == 0 {
            return Ok(());
        }
        self.preview_active.set(true);
        let key = (track, slot, parameter);
        if !self.preview_param_baselines.contains_key(&key) {
            let baseline = self
                .committed_plugin_parameter(track, instrument, slot, parameter)
                .or_else(|| {
                    self.engine.plugin_parameters(track, slot).ok().and_then(|items| {
                        items
                            .into_iter()
                            .find(|item| item.index == parameter)
                            .map(|item| item.value)
                    })
                });
            if let Some(baseline) = baseline {
                self.preview_param_baselines.insert(key, baseline);
            }
        }
        let _ = self.engine.set_plugin_parameter(track, slot, parameter, value);
        Ok(())
    }

    #[cfg(barstride_local_verify)]
    pub fn propose(&mut self, clip: u32, note: Note) -> Result<()> {
        ensure(self.project.has_note(clip, note), "目标音符已修改")?;
        let pitch = if note.pitch <= 125 {
            note.pitch + 2
        } else {
            note.pitch - 2
        };
        let edit = CandidateEdit {
            before: Some(note),
            after: Note { pitch, ..note },
            deleted: false,
        };
        let context = ClipContext::capture(&self.project, clip)?;
        self.stage(Candidate {
            groups: vec![context.group(note.start..note.start + 1, vec![edit])],
        })
    }

    pub fn propose_transpose(
        &mut self,
        context: &ClipContext,
        first_bar: u32,
        last_bar: u32,
        semitones: i32,
        replace: bool,
    ) -> Result<usize> {
        ensure(
            replace || self.candidate.is_none(),
            "请先审查候选，或使用替换候选",
        )?;
        let group = Self::transpose_group(context, first_bar, last_bar, semitones)?;
        let count = group.edits.len();
        self.stage(Candidate {
            groups: vec![group],
        })?;
        Ok(count)
    }

    pub fn transpose_group(
        context: &ClipContext,
        first_bar: u32,
        last_bar: u32,
        semitones: i32,
    ) -> Result<CandidateGroup> {
        let scope = context
            .bars(first_bar, last_bar)
            .ok_or("小节范围超出当前 MIDI 片段")?;
        ensure(
            (-24..=24).contains(&semitones) && semitones != 0,
            "移调须为非零的 ±24 半音以内",
        )?;
        let edits = notes_in(&context.notes, &scope)
            .into_iter()
            .map(|before| {
                let pitch = before.pitch as i32 + semitones;
                ensure((0..128).contains(&pitch), "移调后有音符超出 MIDI 音高范围")?;
                Ok(CandidateEdit {
                    before: Some(before),
                    after: Note {
                        pitch: pitch as u32,
                        ..before
                    },
                    deleted: false,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        ensure(!edits.is_empty(), "所选小节没有起音的音符")?;
        Ok(context.group(scope, edits))
    }

    pub fn propose_insert(
        &mut self,
        context: &ClipContext,
        notes: Vec<Note>,
        replace: bool,
    ) -> Result<usize> {
        ensure(
            replace || self.candidate.is_none(),
            "请先审查候选，或使用替换候选",
        )?;
        let group = context.insertion(notes)?;
        let count = group.edits.len();
        self.stage(Candidate {
            groups: vec![group],
        })?;
        Ok(count)
    }

    pub(super) fn propose_variation(
        &mut self,
        plan: &VariationSelection,
        variation: Variation,
        replace: bool,
    ) -> Result<()> {
        ensure(
            replace || self.candidate.is_none(),
            "请先审查候选，或使用替换候选",
        )?;
        let clip = ClipContext::capture(&self.project, plan.clip.ok_or("请指定 MIDI 片段")?)?;
        let group = plan.group(&self.project, &clip, variation, None)?;
        self.stage(Candidate {
            groups: vec![group],
        })
    }

    pub fn propose_arrangement(
        &mut self,
        parts: [(&ClipContext, Vec<Note>); 2],
        replace: bool,
    ) -> Result<usize> {
        ensure(
            replace || self.candidate.is_none(),
            "请先审查候选，或使用替换候选",
        )?;
        let [(first, first_notes), (second, second_notes)] = parts;
        ensure(
            first.track != second.track
                && first.start < second.start + second.length
                && second.start < first.start + first.length,
            "请选择时间有交叠的两条轨道片段",
        )?;
        let groups = vec![
            first.insertion(first_notes)?,
            second.insertion(second_notes)?,
        ];
        let count = groups.iter().map(|group| group.edits.len()).sum();
        self.stage(Candidate { groups })?;
        Ok(count)
    }

    fn stage(&mut self, candidate: Candidate) -> Result<()> {
        self.stage_batch(candidate)?;
        self.candidate_thread = None;
        self.variants.clear();
        self.variant = 0;
        Ok(())
    }

    // 追加批次只替换正在审查的方案，其他方案和会话归属保持不变。
    pub(super) fn stage_batch(&mut self, mut candidate: Candidate) -> Result<()> {
        self.group_limits.check(&candidate.groups,0,[0,0])?;
        for (index, group) in candidate.groups.iter_mut().enumerate() {
            if group.id == 0 {
                group.id = index as u32 + 1;
            }
        }
        self.candidate_preview(&candidate)?;
        self.difference.invalidate();
        if self.audition.is_some() {
            self.engine.play(false, None)?;
            self.sync_committed()?;
        }
        if self.candidate.is_none() {
            self.variant = 0;
        }
        self.renew_review();
        // 局部转录按原声选段独听新音轨，不让原录音和修订版叠响。
        let region = self.transcription_reference(&candidate).map(|_| candidate.range());
        self.candidate = Some(candidate);
        self.audition_solo = region.is_some();
        self.audition_window = region;
        self.discarded = None;
        Ok(())
    }

    // 修订稿保持当前槽位和候选摘要，首稿使用已有多方案审查与会话持久化。
    pub(super) fn keep_first(&mut self, first: Candidate) {
        if self.variants.len() <= 1 && let Some(current) = &self.candidate {
            self.variants = vec![("修订稿".into(), current.clone()), ("首稿".into(), first)];
        }
    }

    pub fn install_variants(
        &mut self,
        variants: Vec<(String, Candidate)>,
        replace: bool,
    ) -> Result<()> {
        ensure(
            replace || self.candidate.is_none(),
            "请先审查候选，或使用替换候选",
        )?;
        for (_, variant) in variants.iter().skip(1) { self.group_limits.check(&variant.groups,0,[0,0])?; }
        let first = variants.first().ok_or("没有可审查的方案")?.1.clone();
        self.stage(first)?;
        self.variants = variants;
        Ok(())
    }

    pub fn select_variant(&mut self, variant: usize) -> Result<()> {
        if variant == self.variant && self.candidate.is_some() {
            return Ok(());
        }
        let mut next = self
            .variants
            .get(variant)
            .ok_or("未找到该候选方案")?
            .1
            .clone();
        self.check_candidate_sources(&next)?;
        self.candidate_preview(&next)?;
        std::mem::swap(self.candidate.as_mut().ok_or("没有候选")?, &mut next);
        self.variants[self.variant].1 = next;
        self.variant = variant;
        self.refresh_candidate_audition()
    }

    pub(super) fn redo_arrangement_group(&mut self, id: u32, style: super::music::ArrangementStyle, bars: Option<(u32, u32)>) -> Result<()> {
        ensure(!self.reviewing_first(), "请切回修订稿后再编辑")?;
        let mut candidate = self.candidate.clone().ok_or("没有候选")?;
        self.group_limits.check(&candidate.groups,1,[0,0])?;
        let index = candidate.groups.iter().position(|group| group.id == id).ok_or("未找到对应的候选改动")?;
        let (section, _, part) = candidate.groups[index].arrangement_target().ok_or("请选择待审的段落伴奏声部")?;
        let chords = candidate.groups[index].arrangement_progression.clone();
        let (statuses, projected) = self.project_candidate(&candidate);
        let mut projected = projected?;
        let mut replacement = super::arrangement::SectionArrangement { section, chords, parts: Some(vec![part]) }
            .candidate(&projected, None, style)?.groups.into_iter().next().ok_or("该声部没有可试听的改动")?;
        let target = statuses[index].as_ref().ok().copied().flatten().unwrap_or((candidate.groups[index].track, candidate.groups[index].clip));
        ensure(target.1 != 0 && target == (replacement.track, replacement.clip), "原声部片段已变化")?;
        if let Some((first, last)) = bars {
            let timing = projected.timing();
            ensure(first > 0 && first <= last && last <= timing.last_bar(), "请输入有效的全曲小节")?;
            replacement.limit_arrangement_redo(timing.bars(first, last))?;
        }
        replacement.title = format!("重做{} · {}", part.label(), style.label());
        replacement.depends_on = vec![id];
        replacement.write_scope = candidate.groups[index].write_scope.clone();
        replacement.mark_staged_references(&self.project);
        Self::append_built_group(&mut projected, &mut candidate.groups, replacement)?;
        self.group_limits.check(&candidate.groups,0,[0,0])?;
        self.candidate_preview(&candidate)?;
        self.candidate = Some(candidate);
        self.refresh_candidate_audition()
    }

    pub fn toggle_group(&mut self, id: u32, enabled: bool) -> Result<()> {
        self.toggle_groups(|group| group.id == id, enabled)
    }

    pub fn toggle_section(&mut self, id: u32, enabled: bool) -> Result<()> {
        self.toggle_groups(|group| group.section_id() == Some(id), enabled)
    }

    fn toggle_groups(
        &mut self,
        matches: impl Fn(&CandidateGroup) -> bool,
        enabled: bool,
    ) -> Result<()> {
        ensure(!self.reviewing_first(), "请切回修订稿后再编辑")?;
        let candidate = self.candidate.as_mut().ok_or("没有可审查的候选")?;
        let mut found = false;
        let mut disabled = Vec::new();
        for group in &mut candidate.groups {
            if matches(group) {
                found = true;
                group.enabled = enabled;
                if !enabled {
                    disabled.push(group.id);
                }
            } else if group.depends_on.iter().any(|id| disabled.contains(id)) {
                group.enabled = false;
                disabled.push(group.id);
            }
        }
        ensure(found, "未找到对应的候选改动")?;
        self.refresh_candidate_audition()
    }

    fn refresh_candidate_audition(&mut self) -> Result<()> {
        self.renew_review();
        self.difference.invalidate();
        if self.audition.as_ref().is_some_and(|item| item.difference || item.reference) {
            return self.stop(None);
        }
        if self
            .audition
            .as_ref()
            .is_some_and(|preview| preview.candidate)
        {
            if self.candidate.as_ref().is_some_and(|candidate| {
                candidate.groups.iter().any(|group| group.enabled)
                    && self.candidate_preview(candidate).is_ok()
            }) {
                let state = self.engine.status();
                self.audition(true)?;
                if state.playing == 0 {
                    self.engine.play(false, Some(state.tick))?;
                }
            } else {
                self.engine.play(false, None)?;
                self.sync_committed()?;
            }
        }
        Ok(())
    }

    pub(super) fn transcription_reference<'a>(&self, candidate: &'a Candidate) -> Option<&'a AudioClip> {
        let mut source = None;
        for group in candidate.groups.iter().filter(|g| g.enabled) {
            if group.humming.is_none() && group.clip >= self.project.next_id && !group.edits.is_empty()
                && candidate.groups.iter().any(|other| other.enabled && other.humming.is_some()
                    && group.depends_on.contains(&other.id)) { continue; }
            let h = group.humming.as_ref()?;
            h.transcription.as_ref()?.region_frames?;
            let audio = h.audio_source.as_ref()?;
            if h.track.is_some() || source.is_some_and(|s| s != audio) { return None; }
            source = Some(audio);
        }
        source
    }

    pub(super) fn check_candidate_sources(&self, candidate: &Candidate) -> Result<()> {
        self.check_candidate_references(candidate)?;
        candidate.check_measurements(self)
    }

    pub(super) fn check_candidate_references(&self, candidate: &Candidate) -> Result<()> {
        let mut verified = HashSet::new();
        for group in candidate.groups.iter().filter(|g| g.enabled) {
            if let Some(h) = &group.humming && let (Some(clip), Some(e)) = (&h.audio_source, &h.transcription)
                && verified.insert((clip.id, clip.offset, clip.sample_rate, &e.source_id, &e.algorithm, e.start_frame, e.end_frame)) {
                super::transcription::check_source(self, group)?;
            }
            if let Some(tone) = &group.tone { tone.check_preset(self)?; }
        }
        Ok(())
    }

    fn original_audition(&self, solo: &HashSet<u32>) -> Result<Song> {
        if !solo.is_empty() && let Some(candidate) = &self.candidate
            && let Some(audio) = self.transcription_reference(candidate) {
            self.check_candidate_sources(candidate)?;
            return self.reference_song(audio.clone());
        }
        let mut original = self.project.clone();
        if !solo.is_empty() { Self::isolate_tracks(&mut original, solo); }
        Ok(original)
    }

    fn audition_selection(&self) -> Result<(Song, HashSet<u32>, Range<u32>)> {
        let selected = self.candidate.as_ref().ok_or("请选择一个候选")?;
        ensure(
            selected.groups.iter().any(|group| group.enabled),
            "请选择要试听的改动",
        )?;
        let range = self.audition_range().ok_or("请选择试听区间")?;
        ensure(!range.is_empty(), "请选择试听区间")?;
        selected.check_measurements(self)?;
        let edited = self.candidate_preview(selected)?;
        let solo = if self.audition_solo {
            self.project
                .tracks
                .iter()
                .chain(&edited.tracks)
                .filter_map(|track| {
                    let base = self.project.tracks.iter().find(|item| item.id == track.id);
                    let changed = edited.tracks.iter().find(|item| item.id == track.id);
                    (base != changed
                        || selected
                            .groups
                            .iter()
                            .any(|group| group.enabled && group.track == track.id)
                        || track.clips.iter().any(|clip| {
                            match (self.project.clip(clip.id), edited.clip(clip.id)) {
                                (Some((_, a)), Some((_, b))) => {
                                    self.project.pattern(a) != edited.pattern(b)
                                }
                                _ => true,
                            }
                        }))
                    .then_some(track.id)
                })
                .collect()
        } else {
            Default::default()
        };
        Ok((edited, solo, range))
    }

    pub fn audition(&mut self, candidate: bool) -> Result<()> {
        let (edited, solo, range) = self.audition_selection()?;
        let end = range.end;
        let mut preview = if candidate { edited } else { self.original_audition(&solo)? };
        if candidate && !solo.is_empty() { Self::isolate_tracks(&mut preview, &solo); }
        let timed_silence = preview.end() < end;
        if timed_silence {
            // 两版试听共用时长，较短的一版用临时空片段补足。
            let start = preview.end();
            let track = match preview
                .tracks
                .iter()
                .find(|track| track.kind == TrackKind::Midi)
            {
                Some(track) => track.id,
                None => preview.apply(Change::AddTrack)?.ok_or("无法准备试听")?,
            };
            preview.apply(Change::AddClip {
                track,
                start,
                length: end - start,
            })?;
        }
        let synced = !candidate && solo.is_empty() && !timed_silence;
        self.play_audition(&preview, Audition {
            candidate, difference: false, reference: false, range, audio: None,
        }, synced, false)
    }

    fn play_audition(&mut self, preview: &Song, audition: Audition, synced: bool, paused: bool) -> Result<()> {
        preview.check_playback_cues(&self.inputs)?;
        self.difference.background();
        let status = self.engine.status();
        let start = f64::from(audition.range.start);
        let switching_file = self.audition.as_ref().is_some_and(|item| item.difference);
        // 差分复测期间原走带仍在前进。首次进入时从窗口开头播放，避免短片段直接结束。
        let in_range = self.audition.is_some() && (!audition.difference || switching_file)
            && (start..f64::from(audition.range.end)).contains(&status.tick);
        if switching_file || audition.difference {
            self.engine.play(false, None)?;
        }
        self.playback_revision = None;
        self.clear_audition();
        let difference = audition.difference;
        self.audition = Some(audition);
        let result = (|| -> Result<()> {
            self.engine.set_playback_project(preview, difference)?;
            self.engine.set_metronome(false)?;
            if synced {
                self.playback_revision = Some(self.project.revision);
                self.sync_error = None;
            }
            self.refresh_loop()?;
            if in_range && status.playing != 0 && !switching_file && !paused {
                Ok(())
            } else {
                self.engine.play(!paused, Some(if in_range { status.tick } else { start }))
            }
        })();
        self.restore_on_error(result)
    }

    fn play_difference(&mut self, wav: &[u8], start: u32, range: Range<u32>, paused: bool) -> Result<()> {
        let folder = self.path.with_extension("barstride-audio");
        std::fs::create_dir_all(&folder)?;
        let path = tempfile::Builder::new().prefix("difference-").suffix(".wav")
            .tempfile_in(folder)?.into_temp_path();
        std::fs::write(&path, wav)?;
        let (sample_rate, frames) = self.engine.read_wav(&path)?;
        let mut audio = AudioClip {
            start, sample_rate, source_frames: frames, frames,
            file: path.file_name().and_then(|name| name.to_str()).ok_or("无法建立差分试听路径")?.into(),
            ..AudioClip::default()
        };
        audio.fit_timeline(&self.project.timing());
        self.audition_audio(audio, range, Some(path), paused)
    }

    pub fn audition_range(&self) -> Option<Range<u32>> {
        let candidate = self.candidate.as_ref()?;
        let selected = candidate.range();
        let beat = self.project.timing().beat_ticks_at(selected.start);
        let range = self.audition_window.clone().unwrap_or_else(|| {
            if candidate.measured_mix() {
                return selected.clone();
            }
            let limit = if candidate.has_transition() {
                self.project.timing().end_tick()
            } else {
                self.project.end().max(selected.end)
            };
            selected.start.saturating_sub(beat)..(selected.end + beat).min(limit)
        });
        Some(range)
    }

    pub(super) fn isolate_tracks(song: &mut Song, direct: &HashSet<u32>) {
        let present = song.tracks.iter().any(|t| direct.contains(&t.id));
        for track in &mut song.tracks {
            track.mix.solo = direct.contains(&track.id);
            track.mix.muted |= !present;
        }
    }

    pub fn set_audition_range(&mut self, range: Range<u32>) -> Result<()> {
        ensure(self.candidate.is_some(), "请先选择候选")?;
        ensure(
            range.start < range.end && range.end <= self.project.timing().end_tick(),
            "试听区间超出时间轴",
        )?;
        if self.audition_range().as_ref() == Some(&range) { return Ok(()); }
        if self.wants_difference() {
            let prior = self.audition_window.replace(range);
            return self.retarget_difference().inspect_err(|_| self.audition_window = prior);
        }
        self.difference.invalidate();
        if let Some(audition) = self.audition.as_mut() {
            let prior = std::mem::replace(&mut audition.range, range.clone());
            if let Err(error) = self.refresh_loop() {
                self.audition.as_mut().expect("正在试听").range = prior;
                return Err(error);
            }
            let status = self.engine.status();
            if status.playing != 0
                && !(f64::from(range.start)..f64::from(range.end)).contains(&status.tick)
            {
                self.engine.seek(f64::from(range.start))?;
            }
        }
        self.audition_window = Some(range);
        Ok(())
    }

    pub fn set_audition_solo(&mut self, enabled: bool) -> Result<()> {
        ensure(self.candidate.is_some(), "请先选择候选")?;
        if self.audition_solo == enabled {
            return Ok(());
        }
        let prior = std::mem::replace(&mut self.audition_solo, enabled);
        if self.wants_difference() {
            return self.retarget_difference().inspect_err(|_| self.audition_solo = prior);
        }
        self.difference.invalidate();
        if let Some(audition) = &self.audition {
            if audition.reference {
                return Ok(());
            }
            let state = self.engine.status();
            if let Err(error) = self.audition(audition.candidate) {
                self.audition_solo = prior;
                return Err(error);
            }
            if state.playing == 0 {
                self.engine.play(false, Some(state.tick))?;
            }
        }
        Ok(())
    }

    pub fn toggle_audition_playback(&mut self) -> Result<()> {
        self.difference.background();
        let audition = self.audition.as_ref().ok_or("请先开始试听")?;
        let status = self.engine.status();
        if status.playing != 0 {
            return self.engine.play(false, None);
        }
        let start = f64::from(audition.range.start);
        let end = f64::from(audition.range.end);
        self.engine.play(
            true,
            Some(if (start..end).contains(&status.tick) {
                status.tick
            } else {
                start
            }),
        )
    }

    pub fn set_loop(&mut self, range: Option<Range<u32>>) -> Result<()> {
        if let Some(range) = &range {
            ensure(
                range.start < range.end && range.end <= self.project.timing().end_tick(),
                "循环区间超出时间轴",
            )?;
        }
        let old = std::mem::replace(&mut self.loop_range, range);
        if let Err(error) = self.refresh_loop() {
            self.loop_range = old;
            return Err(error);
        }
        Ok(())
    }

    fn refresh_loop(&self) -> Result<()> {
        self.engine.set_loop(self.loop_range.as_ref().map(|range| {
            self.audition
                .as_ref()
                .map_or_else(|| range.clone(), |audition| audition.range.clone())
        }))
    }

    pub fn reconnect(&mut self) -> Result<()> {
        self.engine.reopen_device()?;
        self.sync_committed()
    }

    pub fn transport(&self) -> Transport {
        let state = self.engine.status();
        if self.loop_range.is_none()
            && let Some(audition) = &self.audition
            && state.playing != 0
            && state.tick >= f64::from(audition.range.end)
        {
            let _ = self.engine.play(false, Some(f64::from(audition.range.end)));
            return self.engine.status();
        }
        state
    }

    pub fn discard(&mut self) -> Result<()> {
        self.difference.invalidate();
        if let Some(candidate) = self.candidate.take() {
            self.discarded = Some((candidate, std::mem::take(&mut self.variants), self.variant, self.candidate_thread.take()));
        }
        if self.audition.is_some() {
            self.engine.play(false, None)?;
            self.sync_committed()?;
        }
        Ok(())
    }

    pub fn restore_candidate(&mut self) -> Result<()> {
        ensure(self.candidate.is_none(), "请先审查当前候选")?;
        let (candidate, variants, index, thread) = self.discarded.take().ok_or_else(||super::tool_contract::fault("MISSING_OBJECT","music_script_history",
            "当前工作台没有已放弃的候选。重开工程后请从音乐脚本历史重放，Goal 请从检查点继续"))?;
        self.renew_review();
        self.candidate = Some(candidate);
        self.candidate_thread = thread;
        self.variants = variants;
        self.variant = index;
        Ok(())
    }

    pub(super) fn remove_thread_candidate(&mut self, id: &str) {
        if self.candidate_thread.as_deref() == Some(id)
            && let Err(error) = self.discard()
        {
            self.sync_error = Some(error.to_string());
        }
        if self.discarded.as_ref().is_some_and(|(_, _, _, owner)| owner.as_deref() == Some(id)) {
            self.discarded = None;
        }
    }

    pub fn accept(&mut self) -> Result<()> {
        self.accept_named("应用候选改动".into())
    }

    pub(super) fn accept_named(&mut self, label: String) -> Result<()> {
        self.dispatch(Command::ApplyCandidate(label)).map(|_| ())
    }

    pub(super) fn has_history_label(&self, label: &str) -> bool {
        self.undo.iter().chain(&self.redo).any(|(_, item)| item == label)
    }

    pub(super) fn close_goal_review(&mut self) -> Result<()> {
        self.discard()?;
        self.discarded = None;
        Ok(())
    }

    pub fn start(&mut self, tick: f64) -> Result<()> {
        self.difference.cancel();
        ensure(
            tick.is_finite() && tick >= 0.0 && self.project.end() != 0,
            "请先添加片段",
        )?;
        if self.playback_revision != Some(self.project.revision) {
            self.sync_committed()?;
        }
        self.audition = None;
        self.refresh_loop()?;
        self.engine.play(true, Some(tick))
    }

    #[cfg(all(test, barstride_local_verify))]
    pub(super) fn start_recording(&mut self, track: u32, tick: u32) -> Result<()> {
        self.start_take(track, tick, None, false,false)
    }

    pub(super) fn recording_pending(&self) -> bool {
        self.pending_recording.is_some() || self.pending_midi.is_some()
    }

    pub(super) fn set_metronome(&mut self, enabled: bool, count_in: Option<bool>) -> Result<()> {
        if self.audition.is_none() {
            self.engine.set_metronome(enabled)?;
        }
        self.metronome = enabled;
        if let Some(count_in) = count_in {
            self.count_in = count_in;
        }
        Ok(())
    }

    pub(super) fn preview_take(&mut self, clip:u32, start:u32, end:u32) -> Result<()> {
        let audio = self.project.audio_clip(clip).ok_or("未找到录音来源")?.1.clone();
        ensure(start>=audio.start && end>start && end<=audio.start+audio.length(&self.project.timing()) as u32, "试听范围超出录音")?;
        self.stop(None)?;
        self.audition_audio(audio,start..end,None,false)
    }

    pub(super) fn comp_takes(&mut self, segments: Vec<super::session::TakeSegment>, track: Option<u32>, linked:bool, fork:bool) -> Result<u32> {
        use super::arrangement_edit::{Comp,comp_stamp};
        ensure((2..=128).contains(&segments.len()), "合成录音需要 2–128 段")?;
        let layout=&self.project.layout;
        let rows=if linked {
            super::arrangement_edit::linked_rows(&self.project,&segments,track)?
        } else {vec![segments]};
        let previous:Vec<_>=layout.comps.iter().filter(|c|Some(c.group)==track).collect();
        if track.is_some() && !fork {
            ensure(previous.len()==rows.len(),"合成轨已变化，请按原有联动方式重选")?;
            for old in &previous {
                ensure(comp_stamp(&self.project,old.track,&old.segments)?==old.stamp,"合成轨或来源已手改，请另建新轨")?;
                let output=self.project.tracks.iter().find(|t|t.id==old.track).ok_or("合成轨已移除")?;
                ensure(output.audio_clips.len()==old.segments.len(),"原选段数量已变更")?;
                for (part,placed) in old.segments.iter().zip(&output.audio_clips) {
                    let mut original=self.project.audio_clip(part.clip).ok_or("原选段已移除")?.1.clone();
                    original.trim(part.start,part.end,&self.project.timing())?;
                    ensure((original.offset,original.frames,original.start_remainder)==(placed.offset,placed.frames,placed.start_remainder),
                        "时间图已改变原选段的帧边界，请另建合成轨")?;
                    ensure(!layout.comps.iter().any(|c|c.segments.iter().any(|s|s.clip==placed.id)),
                        "其他合成计划仍依赖此成品，请另建合成轨")?;
                }
            }
        }
        let mut draft=self.project.clone();
        let mut group=track.filter(|_| !fork);
        let mut first_linked=None;
        for (i,row) in rows.into_iter().enumerate() {
            // 另建轨沿用原计划的空白，不覆盖原轨或复用其片段 ID。
            let replace=previous.get(i).filter(|_| !fork);
            let output=if let Some(c)=replace {
                ensure(!row.iter().any(|s| self.project.audio_clip(s.clip).is_some_and(|(t,_)|previous.iter().any(|p|p.track==t.id))),"不能用合成轨覆盖自身")?;
                let target=draft.track_mut(c.track)?;
                ensure(target.frozen.is_none(),"请先解冻合成轨")?;
                let ids:Vec<_>=target.audio_clips.iter().map(|c|c.id).collect();
                for clip in ids {
                    ensure(!draft.clip_agent_locked(clip),"请先解除成品片段保护")?;
                    draft.apply(Change::DeleteClip{clip})?;
                }
                c.track
            } else {
                let id=draft.apply(Change::AddAudioTrack)?.ok_or("无法添加合成轨")?;
                let out=draft.track_mut(id)?;
                out.name=if linked {format!("联动选段 {}",i+1)} else {"选段合成".into()};
                out.mix.muted=true;
                out.mix.db=0;
                id
            };
            let allow_gap=previous.get(i).is_some_and(|old|super::arrangement_edit::same_comp_gaps(&old.segments,&row));
            self.place_comp(&mut draft,output,&row,allow_gap)?;
            if linked && let Some(primary)=first_linked.replace(output) {
                let clips=|id|draft.tracks.iter().find(|t|t.id==id).map(|t|t.audio_clips.as_slice());
                let first=clips(primary).ok_or("主选段已移除")?;
                let other=clips(output).ok_or("联动选段已移除")?;
                let boundary=|c:&super::song::AudioClip|(c.start,c.start_remainder,c.offset,c.frames,c.sample_rate,c.fade_in_ms,c.fade_out_ms);
                ensure(first.iter().map(boundary).eq(other.iter().map(boundary)),
                    "联动选段的源帧或接缝已错位，请核对录音边界")?;
            }
            // 同一选段且淡化和采样边界都不变时，保留未触及片段的身份。
            if let Some(old) = replace {
                let originals = &self.project.tracks.iter().find(|t|t.id==output).ok_or("原合成轨已移除")?.audio_clips;
                for (segment, placed) in row.iter().zip(&mut draft.track_mut(output)?.audio_clips) {
                    if let Some(k)=old.segments.iter().position(|s|s==segment) {
                        let original=&originals[k];
                        let mut kept = placed.clone();
                        kept.id = original.id;
                        if kept == *original { placed.id = original.id; }
                    }
                }
            }
            let stamp=comp_stamp(&draft,output,&row)?;
            draft.layout.comps.retain(|c|c.track!=output);
            draft.layout.comps.push(Comp{track:output,group:*group.get_or_insert(output),segments:row,stamp});
        }
        self.commit(draft,History::New("选段合成录音".into()),false)?;
        Ok(group.unwrap())
    }

    fn place_comp(&self, draft:&mut Song, track:u32, segments:&[super::session::TakeSegment], allow_gap:bool)->Result<()> {
        self.project.replay_comp(segments, |change|draft.apply(change).map(|v|v.unwrap_or_default()), track,allow_gap)?;
        let mut isolated = draft.clone();
        isolated.tracks.retain(|t|t.id == track);
        isolated.tracks[0].mix.muted = false;
        let _inputs = self.engine.render_inputs(&isolated)?;
        Ok(())
    }

    pub(super) fn remap_cc(&mut self, clip: u32, from: super::song::MidiController, to: super::song::MidiController) -> Result<()> {
        use super::song::{MidiController::Cc, MidiControlPoint};
        let (track,item)=self.project.clip(clip).ok_or("请选择 MIDI 片段")?;
        ensure(matches!((from,to),(Cc(a),Cc(b)) if a!=b) && track.frozen.is_none()
            && !self.project.clip_agent_locked(clip), "请选择不同的 CC 和可编辑片段")?;
        let events = &self.project.pattern(item).midi_controls;
        ensure(!events.iter().any(|e|e.controller==to),"目标控制器已有数据")?;
        let points:Vec<_> = events.iter().filter(|e|e.controller==from)
            .map(|e|MidiControlPoint{tick:e.tick,value:e.value}).collect();
        ensure(!points.is_empty(),"源控制器没有数据")?;
        let mut draft = self.project.clone();
        draft.apply(Change::SetMidiControls{clip,controller:from,points:vec![]})?;
        draft.apply(Change::SetMidiControls{clip,controller:to,points})?;
        self.commit(draft, History::New("重映射 MIDI 控制器".into()),false)
    }

    pub(super) fn perform_notes(&mut self, clip: u32, ids: Vec<u32>, style: super::session::Phrasing) -> Result<Option<u32>> {
        use super::session::Phrasing;
        let (_, item) = self.project.clip(clip).ok_or("请选择 MIDI 片段")?;
        let pattern = self.project.pattern(item);
        let selected: HashSet<_> = ids.iter().copied().collect();
        let mut notes:Vec<_>=pattern.notes.iter().copied().filter(|n|selected.contains(&n.id)).collect();
        ensure(!notes.is_empty() && notes.len()==ids.len(), "请选择现有且不重复的音符")?;
        notes.sort_by_key(|n| n.start);
        let operations = if let Phrasing::Keyswitch { pitch } = style {
            let start = notes[0].start;
            ensure(pitch<=127 && start>0, "键位切换需要有效音高和至少 1 tick 的前置时间")?;
            let length = start.min(60);
            ensure(!pattern.notes.iter().any(|n|n.pitch==pitch && n.start<start && n.start+n.length>start-length), "切换音已被占用")?;
            vec![NoteOperation::Insert {expression:None,note:Note{id:0,start:start-length,pitch,length,velocity:96}}]
        } else {
            let mut ops = vec![];
            for &before in &notes {
                let mut after=before;
                match style {
                    Phrasing::Staccato => after.length = (before.length/2).max(1),
                    Phrasing::Legato => {
                        if let Some(next)=notes.get(notes.partition_point(|n|n.start<=before.start)) {
                            after.length = next.start-before.start;
                        }
                    }
                    Phrasing::Swing { ticks } => {
                        ensure((1..=240).contains(&ticks), "摇摆偏移为 1–240 tick")?;
                        if (item.start + before.start)%960 == 480 {
                            let shift=ticks.min(before.length.saturating_sub(1));
                            after.start+=shift;
                            after.length-=shift;
                        }
                    }
                    Phrasing::Keyswitch { .. } => unreachable!(),
                }
                if before!=after { ops.push(NoteOperation::Edit {before,after}); }
            }
            ops
        };
        ensure(!operations.is_empty(),"选中的音符没有可调整的时值或拍位")?;
        self.dispatch(Command::EditNotes {clip, operations})
    }

    pub(super) fn set_inputs(&mut self, routes: Vec<super::devices::TrackInput>) -> Result<()> {
        ensure(!self.recording_pending(), "请先处理录音保存")?;
        let mut tracks = HashSet::new();
        ensure(routes.len()<=64,"最多配置 64 条录音轨")?;
        let mut playback = HashSet::new();
        for r in &routes {
            ensure(tracks.insert(r.track) && self.project.tracks.iter().any(|t| t.id == r.track
                && t.kind == TrackKind::Audio && t.frozen.is_none()), "请选择不重复的未冻结音频轨")?;
            ensure(r.channel < 64 && (!r.stereo || r.channel % 2 == 0),
                "输入索引范围 0–63，立体声从第 1、3、5 等输入开始")?;
            let mut outputs = HashSet::new();
            let valid_pair = |out: u32| (2..=62).contains(&out) && out % 2 == 0;
            let mut valid_output = |out: u32| valid_pair(out) && outputs.insert(out);
            let valid_level = |db: i32, pan: i32| (-960..=60).contains(&db) && (-100..=100).contains(&pan);
            ensure(r.cue_output.is_none_or(&mut valid_output) && valid_level(r.cue_db, r.cue_pan)
                && r.cues.iter().all(|c| valid_output(c.output) && valid_level(c.db, c.pan)),
                "独立返听请选主输出以外且不重复的立体声对，增益为 -96 至 +6 dB，声像为 -100 至 100")?;
            for cue in &r.playback {
                ensure(self.project.tracks.iter().any(|t| t.id == cue.track) && valid_pair(cue.output)
                    && playback.insert((cue.track, cue.output)) && valid_level(cue.db, cue.pan),
                    "耳返伴奏源轨须存在，同一源轨与输出对不能重复，增益为 -96 至 +6 dB，声像为 -100 至 100")?;
            }
        }
        self.project.check_playback_cues(&routes)?;
        if !routes.is_empty() && routes.len() == self.inputs.len()
            && routes.iter().zip(&self.inputs).all(|(a,b)| a.same_routing(b))
        {
            self.engine.set_cue_levels(&routes)?;
            self.inputs = routes;
            return Ok(());
        }
        ensure(self.recording.is_none(), "录音中只能调整现有耳返的增益和声像")?;
        self.stop(None)?;
        if !routes.is_empty() && self.playback_revision != Some(self.project.revision) { self.sync_committed()?; }
        if let Err(e) = self.engine.route_inputs(&routes, None, false, 0) {
            if self.engine.route_inputs(&self.inputs, None, false, 0).is_err() {
                self.inputs.clear();
                return Err(format!("{e}。旧输入也已断开，请重新配置").into());
            }
            return Err(e);
        }
        self.inputs = routes;
        Ok(())
    }

    pub(super) fn record_armed(&mut self, start: u32, end: Option<u32>, looping: bool) -> Result<()> {
        ensure(!self.recovery_blocked && self.recording.is_none() && !self.recording_pending()
            && !self.humming_processing() && !self.stretch_processing(), "请先处理录音恢复或后台任务")?;
        let id = self.inputs.iter().find(|r| r.armed).ok_or("请至少待命一条音频轨")?.track;
        let timing = self.project.timing();
        ensure(start < timing.end_tick() && end.is_none_or(|n| start < n && n <= timing.end_tick())
            && (!looping || end.is_some_and(|n| timing.seconds(n) - timing.seconds(start) >= 2.0)), "录音范围无效，Tracktion 循环录音至少需要两秒")?;
        self.stop(None)?;
        if self.playback_revision != Some(self.project.revision) { self.sync_committed()?; }
        ensure(self.inputs.iter().all(|r| self.project.tracks.iter().any(|t| t.id == r.track
            && t.kind == TrackKind::Audio && t.frozen.is_none())), "轨道已变更，请重新指定输入")?;
        self.reserve_capture(self.inputs.iter().filter(|r|r.armed).map(|r|r.track).collect(),start,end,looping)?;
        if let Err(error) = self.engine.route_inputs(&self.inputs, Some(start), self.count_in, if looping {end.unwrap()} else {0}) {
            self.resume_inputs();
            self.protect_capture()?;
            return Err(error);
        }
        self.recording = Some(id);
        self.recording_kind = Some(RecordingKind::Audio);
        self.bank_active = true;
        self.punch_end = end.filter(|_| !looping);
        self.recording_start = start;
        Ok(())
    }

    fn resume_inputs(&mut self) {
        if let Err(e) = self.engine.route_inputs(&self.inputs, None, false, 0) {
            self.inputs.clear();
            self.sync_error = Some(format!("录音输入已断开，请重新配置。{e}"));
        }
    }

    pub(super) fn start_take(&mut self, track: u32, tick: u32, device: Option<&str>, count_in: bool,mpe:bool) -> Result<()> {
        ensure(!mpe || device.is_some() && self.project.tracks.iter().any(|t|t.id==track && t.midi_channel.is_none()),"MPE 录弹请选择 MIDI 输入并使用自动通道")?;
        ensure(!self.recovery_blocked, "请先处理无法读取的录音恢复文件，避免覆盖")?;
        ensure(!self.recording_pending(), "请先重试保存上一段录音")?;
        ensure(tick < self.project.timing().end_tick(), "录音起点超出时间轴")?;
        ensure(device.is_some() || self.inputs.is_empty(), "已设置逐轨输入，请使用待命录音或清空输入")?;
        let kind = if device.is_some() { TrackKind::Midi } else { TrackKind::Audio };
        ensure(self.project.tracks.iter().any(|item| item.id == track && item.kind == kind && item.frozen.is_none()),
            "请选择与输入匹配且未冻结的轨道")?;
        ensure(!self.humming_processing(), "正在分析哼唱")?;
        self.stop(None)?;
        if self.playback_revision != Some(self.project.revision) {
            self.sync_committed()?;
        }
        if let Some(device) = device {
            self.engine.start_midi_recording(track, tick, u32::from(count_in), device,mpe)?;
            self.recording_kind = Some(RecordingKind::Midi);
        } else {
            self.reserve_capture(vec![track],tick,None,false)?;
            if let Err(e) = self.engine.start_audio_recording(track, tick, u32::from(count_in)) {
                self.protect_capture()?;
                return Err(e);
            }
            self.recording_kind = Some(RecordingKind::Audio);
        }
        self.recording_start = tick;
        self.recording = Some(track);
        Ok(())
    }

    pub(super) fn humming_processing(&self) -> bool { self.humming_analysis.is_some() }

    fn check_humming_target(&self, target: Option<u32>) -> Result<()> {
        ensure(self.candidate.is_none() && !self.humming_processing(), "请先完成当前候选审查或哼唱分析")?;
        ensure(target.is_none_or(|id| self.project.tracks.iter().any(|track| track.id == id && track.kind == TrackKind::Midi && track.frozen.is_none())),
            "请选择未冻结的 MIDI 轨")
    }

    pub(super) fn start_humming(&mut self, tick: u32, target: Option<u32>) -> Result<()> {
        self.check_humming_target(target)?;
        self.humming_error = None;
        ensure(self.inputs.is_empty(), "哼唱前请清空逐轨输入")?;
        ensure(!self.recording_pending() && tick < self.project.timing().end_tick(), "请处理上一段录音并检查录音起点")?;
        self.stop(None)?;
        let mut monitoring = self.project.clone();
        let input = monitoring.apply(Change::AddAudioTrack)?.ok_or("无法准备麦克风")?;
        self.playback_revision = None;
        if let Err(error) = self.engine.set_project(&monitoring).and_then(|()| self.engine.start_audio_recording(input, tick, u32::from(self.count_in))) {
            let _ = self.sync_committed();
            return Err(error);
        }
        self.recording = Some(target.unwrap_or(input));
        self.humming_target = target;
        self.recording_kind = Some(RecordingKind::Humming);
        Ok(())
    }

    pub(super) fn transcribe_audio(&mut self, clip: u32, target: Option<u32>) -> Result<()> {
        self.check_humming_target(target)?;
        let source = self.project.audio_clip(clip).ok_or("请选择录有单声部哼唱的音频片段")?.1.clone();
        ensure(source.stretch_ticks.is_none() && source.loop_ticks.is_none() && source.unprocessed(), "请选择原始哼唱片段")?;
        self.humming_target = target;
        self.begin_humming_analysis(source, false)
    }

    fn begin_humming_analysis(&mut self, audio: AudioClip, temporary: bool) -> Result<()> {
        self.clear_humming_audio();
        self.humming_error = None;
        let source = self.path.with_extension("barstride-audio").join(&audio.file);
        let (tx, rx) = std::sync::mpsc::channel();
        let (offset, frames) = (audio.offset, audio.frames);
        let worker = super::engine::AudioWorker::start("哼唱音高分析", move |cancelled| {
            let result = super::humming::transcribe_until(&source, offset, frames, cancelled).map_err(|error| error.to_string());
            let _ = tx.send(result);
        });
        self.humming_audio = Some((audio, temporary));
        let worker = worker.inspect_err(|_| self.clear_humming_audio())?;
        self.humming_worker = Some((self.project.revision, worker));
        self.humming_analysis = Some(rx);
        Ok(())
    }

    pub(super) fn poll_humming(&mut self) -> Result<()> {
        let Some(receiver) = &self.humming_analysis else { return Ok(()); };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return Ok(()),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err("哼唱分析线程已退出".into()),
        };
        self.humming_analysis = None;
        let worker = self.humming_worker.take();
        let result = (|| {
            ensure(worker.is_none_or(|(revision, _)| revision == self.project.revision),
                "工程已变化，请重新分析哼唱")?;
            let found = result?;
            ensure(!found.is_empty(), "没有识别到稳定的单声部音高，请重录一段")?;
            let audio = &self.humming_audio.as_ref().ok_or("哼唱素材不存在")?.0;
            let timing = self.project.timing();
            let length = audio.length(&timing) as u32;
            let notes = super::humming::midi_notes(found, audio, &timing);
            ensure(!notes.is_empty() && self.candidate.is_none(), "哼唱时间范围已失效，或已有候选待审")?;
            let mut group = CandidateGroup::humming(&self.project, self.humming_target, audio.start, length, notes);
            if self.humming_audio.as_ref().is_some_and(|(_, temporary)| !temporary) {
                group.humming.as_mut().unwrap().audio_source = Some(audio.clone());
            }
            self.stage(Candidate { groups: vec![group] })
        })();
        if result.is_err() {
            self.clear_humming_audio();
        }
        result
    }

    fn transcription_clip(&self, candidate: &Candidate, id: u32) -> Result<(Song, u32)> {
        let (statuses, working) = self.project_candidate(candidate);
        let working = working?;
        let clip = statuses.into_iter().zip(&candidate.groups)
            .find(|(_, g)| g.id == id && g.enabled && g.humming.is_some())
            .and_then(|(status, _)| status.ok().flatten()).ok_or("请启用要修改的转录声部")?.1;
        ensure(working.clip(clip).is_some(), "转录片段已移除")?;
        Ok((working, clip))
    }

    pub(super) fn reviewing_first(&self) -> bool {
        self.variant == 1 && self.variants.get(1).is_some_and(|(title,_)| title == "首稿")
    }

    pub(super) fn revert_notes(&mut self, clip: u32, range: Range<u32>) -> Result<()> {
        ensure(self.variant == 0 && self.variants.len() == 2 && self.variants[1].0 == "首稿", "请在修订稿中回退")?;
        let first = &self.variants[1].1;
        let current = self.candidate.as_ref().ok_or("没有候选")?;
        self.check_candidate_sources(first)?;
        self.check_candidate_sources(current)?;
        let prefix = first.groups.len();
        ensure(current.groups.len() >= prefix
            && serde_json::to_vec(&current.groups[..prefix])? == serde_json::to_vec(&first.groups)?,
            "首稿步骤或启用状态已变化，请先恢复首稿步骤")?;
        let original = self.candidate_preview(first)?;
        let (statuses, projected) = self.project_candidate(current);
        let projected = projected?;
        ensure(!current.groups.iter().zip(statuses).any(|(g,s)| g.humming.is_some()
            && s.ok().flatten().is_some_and(|(_,id)| id == clip)), "请使用转录声部的区间回退")?;
        let (track, old) = original.clip(clip).ok_or("首稿中没有目标片段")?;
        let (t, c) = projected.clip(clip).ok_or("修订稿中没有目标片段")?;
        ensure(track.id == t.id && old.start == c.start && original.timing() == projected.timing()
            && !range.is_empty() && range.start >= old.start
            && range.end <= old.start + original.pattern(old).length.min(projected.pattern(c).length),
            "两稿时间图、轨道或片段范围不一致")?;
        let inside = |n: &Note| range.contains(&(old.start + n.start));
        let notes = |song:&Song, selected:bool| -> Result<Vec<_>> {
            let c = song.clip(clip).ok_or("目标片段已移除")?.1;
            let mut keys = song.pattern(c).notes.iter().filter(|n|inside(n)==selected)
                .map(|n|(n.start,n.length,n.pitch,n.velocity)).collect::<Vec<_>>();
            keys.sort_unstable();
            Ok(keys)
        };
        let expected = notes(&original,true)?;
        ensure(notes(&projected,true)? != expected, "此区间的音符与首稿一致")?;
        // 从修订步骤中撤去对应操作，删音回退仍使用原 ID，不消耗新组或扩大写入权限。
        let mut draft = current.clone();
        for g in draft.groups[prefix..].iter_mut().filter(|g|g.enabled && g.clip == clip && !g.edits.is_empty()) {
            ensure(g.edits.iter().all(|e|e.deleted || e.before.as_ref().is_none_or(|n|inside(n)==inside(&e.after))),
                "有起音跨过回退边界，请扩大选区")?;
            if g.edits.iter().all(|e|inside(e.before.as_ref().unwrap_or(&e.after))) {
                g.enabled = false;
            } else {
                g.edits.retain(|e|!inside(e.before.as_ref().unwrap_or(&e.after)));
            }
        }
        let result = self.candidate_preview(&draft)?;
        ensure(notes(&result,true)? == expected && notes(&result,false)? == notes(&projected,false)?,
            "回退与其他改动相互依赖，请先检查关联步骤")?;
        self.candidate = Some(draft);
        self.refresh_candidate_audition()
    }

    pub(super) fn revert_transcription_region(&mut self, id: u32, range: Range<u32>) -> Result<()> {
        ensure(self.variant == 0 && self.variants.len() == 2 && self.variants[1].0 == "首稿", "请在修订稿中回退")?;
        let candidate = self.candidate.as_ref().ok_or("没有候选")?;
        let base = &self.variants[1].1;
        let first = base.groups.iter().find(|g| g.id == id).ok_or("首稿中没有这个声部")?;
        let group = candidate.groups.iter().find(|g| g.id == id).ok_or("请选择转录声部")?;
        let original = first.humming.as_ref().and_then(|h| h.transcription.as_ref()).ok_or("首稿不是转录")?;
        let current = group.humming.as_ref().and_then(|h| h.transcription.as_ref()).ok_or("请选择转录声部")?;
        ensure(first.range() == group.range() && original.source_id == current.source_id
            && original.role == current.role && original.voice_id == current.voice_id
            && original.region_frames == current.region_frames && group.clip_start == first.clip_start,
            "声部来源或范围已变化")?;
        ensure(!range.is_empty() && range.start >= group.range().start && range.end <= group.range().end,
            "请选择声部内的回退范围")?;
        let notes = |draft| -> Result<Vec<Note>> {
            let (song, clip) = self.transcription_clip(draft, id)?;
            let item = song.clip(clip).ok_or("找不到转录片段")?.1;
            ensure(item.start == group.clip_start, "转录片段已移动")?;
            Ok(song.pattern(item).notes.iter().copied().filter(|n| range.contains(&(item.start + n.start))).collect())
        };
        let mut restore = notes(base)?;
        let mut edits = Vec::new();
        for note in notes(candidate)? {
            if let Some(i) = restore.iter().position(|n| *n == Note { id: n.id, ..note }) {
                restore.swap_remove(i);
            } else {
                edits.push(NoteOperation::Delete { note });
            }
        }
        edits.extend(restore.into_iter().map(|n| NoteOperation::Insert { expression:None,note: Note { id: 0, ..n } }));
        ensure(!edits.is_empty(), "此区间的音符与首稿一致")?;
        self.edit_humming_candidate(id, edits)
    }

    pub(super) fn edit_humming_candidate(&mut self, id: u32, operations: Vec<NoteOperation>) -> Result<()> {
        let mut candidate = self.candidate.clone().ok_or("没有候选")?;
        ensure(self.variant != 1 || self.variants[1].0 != "首稿", "请切回修订稿后再编辑")?;
        self.check_candidate_sources(&candidate)?;
        let (mut working, clip) = self.transcription_clip(&candidate, id)?;
        let index = candidate.groups.iter().position(|g| g.id == id).ok_or("找不到转录组")?;
        let mut dependencies = vec![id];
        dependencies.extend(candidate.groups[index+1..].iter()
            .filter(|g| g.enabled && g.clip == clip && !g.edits.is_empty()).map(|g|g.id));
        if dependencies.len() > 1 {
            // 后续改音组已经投影到 working，不能把它们再次写进源声部。
            for batch in operations.chunks(128) {
                let changes = batch.iter().cloned().map(|op| op.change(clip)).collect();
                let mut group = Self::build_group(&working, PlannedGroup {
                    title: "修订转录音符".into(), rationale: String::new(), depends_on: dependencies.clone(), changes,
                },candidate.groups.len() as u32 + 1)?;
                group.write_scope = candidate.groups[index].write_scope.clone();
                group.check_initial_scope(&working)?;
                group.mark_staged_references(&self.project);
                dependencies.push(group.id);
                Self::append_built_group(&mut working, &mut candidate.groups, group)?;
            }
        } else {
            apply_notes(&mut working, clip, operations)?;
            working.validate()?;
            let notes = working.pattern(working.clip(clip).ok_or("找不到转录片段")?.1).notes.clone();
            let group = &mut candidate.groups[index];
            let previous_cost=group.batch_cost.take().unwrap_or_default();
            group.edits = notes.into_iter().map(|note| CandidateEdit {
                before: None, after: Note { id: 0, ..note }, deleted: false,
            }).collect();
            group.charge(previous_cost);
        }
        ensure(!working.pattern(working.clip(clip).ok_or("找不到转录片段")?.1).notes.is_empty(),
            "请保留至少一个候选音符，或直接放弃候选")?;
        self.group_limits.check(&candidate.groups,0,[0,0])?;
        self.candidate_preview(&candidate)?;
        let first = self.candidate.replace(candidate).expect("已检查候选");
        self.keep_first(first);
        self.refresh_candidate_audition()
    }

    pub(super) fn inspect_transcription_note(&mut self, id: u32, note: u32, listen: bool) -> Result<()> {
        let candidate = self.candidate.as_ref().ok_or("没有候选")?;
        let (statuses, working) = self.project_candidate(candidate);
        let working = working?;
        let (group,status) = candidate.groups.iter().zip(statuses)
            .find(|(g,_)| g.id == id && g.enabled).ok_or("请启用转录候选")?;
        let (_,clip) = status?.ok_or("找不到转录候选片段")?;
        super::transcription::check_source(self, group)?;
        let h = group.humming.as_ref().ok_or("请选择转录组")?;
        let audio = h.audio_source.as_ref().or_else(|| self.humming_audio.as_ref().map(|(a,_)|a))
            .ok_or("原始音频不可用")?;
        let (_,item) = working.clip(clip).ok_or("找不到转录候选片段")?;
        let n = working.pattern(item).notes.iter().find(|n|n.id==note).ok_or("转录音符已变化")?;
        let start = item.start + n.start;
        let range = start..start+n.length;
        let mut review = super::transcription::inspect_note(self, audio, range.clone())?;
        review["reviewId"] = serde_json::json!(self.review_id()?);
        review["group"] = id.into();
        review["note"] = note.into();
        review["revision"] = self.project.revision.into();
        if listen {
            let audio = audio.clone();
            self.stop(None)?;
            self.audition_audio(audio, range, None, false)?;
        }
        self.note_review = Some(review);
        Ok(())
    }

    pub(super) fn audition_humming(&mut self, id: Option<u32>) -> Result<()> {
        let candidate = self.candidate.as_ref().ok_or("没有候选")?;
        let group = candidate.groups.iter().find(|g| g.enabled && g.humming.is_some() && id.is_none_or(|id|id==g.id))
            .ok_or("请选择已启用的转录组")?;
        self.candidate_preview(candidate)?;
        super::transcription::check_source(self, group)?;
        let audio = group.humming.as_ref().and_then(|h|h.audio_source.clone())
            .or_else(||self.humming_audio.as_ref().map(|(clip,_)|clip.clone())).ok_or("原始音频不可用")?;
        let range = self.audition_window.clone().unwrap_or_else(|| group.range());
        self.audition_audio(audio, range, None, false)
    }

    fn reference_song(&self, audio: AudioClip) -> Result<Song> {
        // 原声只带来源素材和时间图，不能把别的轨道锁、文件夹或录音分层带入差分子进程。
        let mut probe = Song::empty();
        probe.next_id = self.project.next_id;
        probe.bpm_tenths = self.project.bpm_tenths;
        probe.time_sig_num = self.project.time_sig_num;
        probe.time_sig_den = self.project.time_sig_den;
        probe.micros_per_quarter = self.project.micros_per_quarter;
        probe.timing_points = self.project.timing_points.clone();
        probe.assets = self.project.assets.iter().filter(|a| a.path()==audio.file).cloned().collect();
        let track = probe.apply(Change::AddAudioTrack)?.ok_or("无法准备试听")?;
        probe.apply(Change::AddAudioClip { track, clip: audio })?;
        Ok(probe)
    }

    fn audition_audio(&mut self, audio: AudioClip, range: Range<u32>, path: Option<tempfile::TempPath>, paused: bool) -> Result<()> {
        let probe = self.reference_song(audio)?;
        self.play_audition(&probe, Audition {
            candidate: true, difference: path.is_some(), reference: path.is_none(), range, audio: path,
        }, false, paused)
    }

    pub(super) fn clear_humming_audio(&mut self) {
        if let Some((audio, true)) = self.humming_audio.take() {
            let source = self.path.with_extension("barstride-audio").join(audio.file);
            if let Err(error) = std::fs::remove_file(&source)
                && error.kind() != std::io::ErrorKind::NotFound
                && self.engine.release_audio_file_paths(std::slice::from_ref(&source)).is_ok()
            {
                self.playback_revision = None;
                let _ = std::fs::remove_file(source);
            }
        }
    }

    pub(super) fn set_track_frozen(&mut self, track: u32, frozen: bool) -> Result<()> {
        let source = self
            .project
            .tracks
            .iter()
            .find(|item| item.id == track)
            .ok_or("未找到轨道")?;
        ensure(source.kind != TrackKind::Bus, "请选择 MIDI 或音频来源轨")?;
        if source.frozen.is_some() == frozen {
            return Ok(());
        }
        let mut pending = self.project.clone();
        if !frozen {
            pending.set_freeze(track, None)?;
            return self.commit(pending, History::New("解冻轨道".into()), false);
        }
        ensure(
            !source.clips.is_empty() || !source.audio_clips.is_empty(),
            "请先为该轨道添加片段",
        )?;
        ensure(!source.requires_live_effects(), "此轨道需要实时效果前发送或侧链输入，请先断开再冻结")?;
        let end = self.project.end();
        let mut stem = self.project.clone();
        stem.tracks.retain(|item| item.id == track);
        stem.master_db = 0;
        let source = &mut stem.tracks[0];
        source.mix = Mix {
            db: 0,
            ..Mix::default()
        };
        source.output_bus = None;
        source.sends.clear();
        source.mix_automation.retain(|lane| lane.target.pre_fader());

        let folder = self.path.with_extension("barstride-audio");
        std::fs::create_dir_all(&folder)?;
        let temp = tempfile::Builder::new()
            .prefix("freeze-")
            .suffix(".part")
            .rand_bytes(12)
            .tempfile_in(&folder)?
            .into_temp_path();
        let expected = stem.timing().frame(end, 48000);
        super::render::wav_bytes(expected, 32, 1)?;
        self.engine.render_stem(&stem, &temp, 0..end)?;
        let (sample_rate, frames) = self.engine.read_wav(&temp)?;
        ensure(sample_rate == 48000 && frames.abs_diff(expected) <= 1, "冻结音频的采样率或长度与工程不符")?;
        let asset = temp.with_extension("wav");
        let file = asset
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("无法建立冻结素材路径")?
            .to_owned();
        let mut audio = AudioClip {
            id: 0,
            start: 0,
            file,
            sample_rate,
            source_frames: frames,
            offset: 0,
            frames,
            start_remainder: 0,
            fade_in_ms: Default::default(),
            fade_out_ms: Default::default(),
            ..AudioClip::default()
        };
        audio.fit_timeline(&self.project.timing());
        pending.set_freeze(
            track,
            Some(FrozenTrack {
                audio,
                through: end,
            }),
        )?;
        std::fs::OpenOptions::new()
            .write(true)
            .open(&temp)?
            .sync_all()?;
        temp.persist_noclobber(&asset)?;
        let result = self.commit(pending, History::New("冻结轨道".into()), false);
        if result.is_err() {
            let _ = std::fs::remove_file(&asset);
        }
        result
    }

    pub(super) fn cancel_stretch(&mut self) {
        self.stretch_edit = None;
        self.stretch_error = None;
    }

    pub(super) fn cancel_humming(&mut self) {
        if self.humming_analysis.take().is_some() {
            self.humming_worker = None;
            self.clear_humming_audio();
            self.humming_error = None;
        }
    }

    pub(super) fn cancel_recording(&mut self) -> Result<()> {
        if self.recording.take().is_some() {
            let kind = self.recording_kind.take();
            let stopped = if kind == Some(RecordingKind::Midi) {
                self.engine.finish_midi_recording().map(|_| ())
            } else {
                self.engine.finish_audio(true).map(|_| ())
            };
            self.punch_end = None;
            let sync = self.sync_committed();
            if std::mem::take(&mut self.bank_active) { self.resume_inputs(); }
            stopped?;
            if kind == Some(RecordingKind::Audio) {
                self.clear_capture()?;
                let _=self.engine.devices.inspect(None);
            }
            sync?;
        }
        if self.recording_pending() {
            self.write_recovery(false)?;
            self.next_recovery();
            self.recording_kind = None;
        }
        Ok(())
    }

    fn recovery_path(&self) -> PathBuf {
        self.path.with_extension("barstride-take.json")
    }

    fn remove_recovery(&self) -> Result<()> {
        match std::fs::remove_file(self.recovery_path()) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }

    fn write_recovery(&self, include_pending: bool) -> Result<()> {
        if self.unsaved_takes.is_empty() && self.recovery_queue.is_empty() && !include_pending {
            return self.remove_recovery();
        }
        let mut takes: Vec<_> = self.unsaved_takes.iter().map(|(id,a,m)| (*id,a,m)).collect();
        if include_pending {
            takes.push((self.project.next_id, &self.pending_recording, &self.pending_midi));
        }
        // 未尝试恢复的录音还没有对应片段，不能与本次写入的同内容录音去重。
        takes.extend(self.recovery_queue.iter().map(|(_,a,m)| (u32::MAX,a,m)));
        write_file(&self.recovery_path(), |file| {
            serde_json::to_writer(file, &serde_json::json!({"takes":takes}))?;
            Ok(())
        })
    }

    pub(super) fn clear_saved_takes(&mut self) -> Result<()> {
        if !self.unsaved_takes.is_empty() {
            let saved = std::mem::take(&mut self.unsaved_takes);
            if let Err(error) = self.write_recovery(self.recording_pending()) {
                self.unsaved_takes = saved;
                return Err(format!("清理录音恢复记录失败：{error}").into());
            }
        }
        Ok(())
    }

    fn next_recovery(&mut self) {
        let (_, audio, midi) = self.recovery_queue.pop_front().unwrap_or_default();
        self.pending_recording = audio;
        self.pending_midi = midi;
    }

    pub(super) fn retry_capture(&mut self)->Result<()>{
        ensure(!self.recording_pending() && self.recovery_queue.is_empty(),"请先处理待保存的录音")?;
        ensure(self.recovery_blocked || self.capture_path().try_exists()?,"没有待恢复的采集日志")?;
        if self.recovery_blocked {
            self.recover_take()?;
        }
        self.recover_capture()?;
        self.recovery_blocked=false;
        Ok(())
    }

    fn recover_take(&mut self) -> Result<()> {
        let path = self.recovery_path();
        if !path.try_exists()? { return Ok(()); }
        let takes = match serde_json::from_reader(std::fs::File::open(path)?)? {
            TakeFile::Single(take) => vec![take],
            TakeFile::Multiple { takes } => takes,
        };
        ensure(!takes.is_empty(), "待恢复录音格式错误")?;
        let mut queue = std::collections::VecDeque::new();
        let mut reserved = self.project.next_id;
        for (next_id, audio, midi) in takes {
            let track = match (&audio, &midi) {
                (Some(take), None) if take.clips().all(|(id,pass,c)| (1..next_id).contains(&id) && pass > 0
                    && super::project_assets::managed_audio_entry(&c.file) && c.file.ends_with(".wav")) =>
                    take.clips().map(|(id,_,_)| id).max().ok_or("录音恢复列表为空")?,
                (None, Some((id, _, _))) if (1..next_id).contains(id) => *id,
                _ => return Err("待恢复录音格式错误".into()),
            };
            // 同时检查撤销与重做历史，覆盖正式文件已替换、恢复文件尚未清理的中断。
            let recorded = |song: &Song| {
                if let Some(take) = &audio {
                    return take.clips().all(|(_,_,c)|song.tracks.iter().any(|track| track.audio_clips.iter().any(|clip| clip.file == c.file)));
                }
                let Some((track, start, take)) = &midi else { return false; };
                song.tracks.iter().filter(|item| item.id == *track).any(|item| item.clips.iter().any(|clip| {
                    if clip.id < next_id || clip.start != *start { return false; }
                    let pattern = song.pattern(clip);
                    pattern.length == take.length && pattern.midi_controls == take.controls && take.raw_mpe.is_empty()
                        && pattern.notes.iter().filter_map(|note|pattern.expression.get(&note.id)).eq(&take.curves)
                        && pattern.notes.iter().map(|&note| Note { id: 0, ..note }).eq(take.notes.iter().copied())
                }))
            };
            if !recorded(&self.project) && !self.undo.iter().chain(&self.redo).any(|(song, _)| recorded(song)) {
                // 先保留录音目标的 ID，避免重开后用户新增对象占用它。
                reserved = reserved.max(track + 1);
                queue.push_back((next_id,audio,midi));
            }
        }
        if queue.is_empty() { return self.remove_recovery(); }
        self.project.next_id = reserved;
        self.recovery_queue = queue;
        self.next_recovery();
        Ok(())
    }

    pub(super) fn stop_recording(&mut self) -> Result<Option<u32>> {
        let next_id = self.project.next_id;
        let retry = self.recording_pending();
        let bank = self.bank_active;
        let capturing = self.recording_kind == Some(RecordingKind::Audio) && self.recording.is_some();
        let result = self.finish_take();
        if bank { self.resume_inputs(); }
        if capturing {let _=self.engine.devices.inspect(None);}
        if !self.recording_pending() {
            if capturing {
                if result.is_ok(){self.clear_capture()?;}
                else {self.recover_capture()?;}
            }
            return result;
        }
        if let Err(error) = &result {
            self.write_recovery(true).map_err(|save| format!("{error}，录音仍在内存中，写入恢复文件失败：{save}"))?;
            if capturing {self.protect_capture()?;}
            return result;
        }
        if capturing && let Err(error) = self.clear_capture() {
            self.sync_error=Some(format!("已收尾，清理采集标识失败：{error}"));
        }
        if !self.autosave && result.as_ref().is_ok_and(Option::is_some) {
            self.unsaved_takes.push((next_id,self.pending_recording.take(),self.pending_midi.take()));
        } else if (retry || self.pending_recording.is_some()) && let Err(error) = self.write_recovery(false) {
            self.sync_error = Some(format!("录音已处理，清理恢复文件失败：{error}"));
        }
        self.next_recovery();
        result
    }

    fn take_project(&self, track: u32, create: Change) -> Result<Song> {
        let mut pending = self.project.clone();
        if !pending.tracks.iter().any(|t| t.id == track) {
            // 手动保存前崩溃时，目标轨可能只在内存中。重建与录音一起提交、撤销。
            let id = pending.apply(create)?.ok_or("无法恢复录音轨道")?;
            pending.track_mut(id)?.id = track;
        }
        Ok(pending)
    }

    fn finish_take(&mut self) -> Result<Option<u32>> {
        if self.recording_kind == Some(RecordingKind::Humming) {
            self.recording.take().ok_or("当前没有哼唱录音")?;
            self.recording_kind = None;
            let audio = self.engine.finish_recording();
            self.sync_committed()?;
            let mut audio = match audio {
                Ok(Some((audio,true))) => audio,
                Ok(Some((_,false)))=>{self.humming_error=Some("哼唱录制被设备中断".into());return Ok(None);},
                Ok(None) => return Ok(None),
                Err(error) => { self.humming_error = Some(error.to_string()); return Ok(None); }
            };
            audio.fit_timeline(&self.project.timing());
            if audio.frames > 0 { self.begin_humming_analysis(audio, true)?; }
            return Ok(None);
        }
        if self.recording_kind == Some(RecordingKind::Midi) || self.pending_midi.is_some() {
            if let Some(track) = self.recording.take() {
                self.recording_kind = None;
                let Some(take) = self.engine.finish_midi_recording()? else { return Ok(None); };
                self.pending_midi = Some((track, self.recording_start, take));
            }
            if let Some((_,_,take))=&mut self.pending_midi{ super::mpe::finish_take(take)?; }
            let (track, start, take) = self.pending_midi.as_ref().ok_or("当前没有 MIDI 录音")?;
            let length = take.length.min(self.project.timing().end_tick().saturating_sub(*start));
            let notes = take.notes.iter().copied().filter(|note| note.start < length).map(|mut note| {
                note.length = note.length.min(length - note.start);
                note
            }).collect::<Vec<_>>();
            let controls = take.controls.iter().copied().filter(|event| event.tick < length).collect::<Vec<_>>();
            let created = if notes.is_empty() && controls.is_empty() {
                ensure(take.notes.is_empty() && take.controls.is_empty(), "录音超出了当前时间轴，请调整工程范围后重试")?;
                None
            } else {
                let mut pending = self.take_project(*track, Change::AddTrack)?;
                let clip = pending.add_midi_take(*track, *start, length, notes, controls)?;
                if !take.curves.is_empty(){
                    ensure(take.curves.len()==take.notes.len(),"录音逐音表情与音符数量不符")?;
                    let pattern=pending.editable_pattern(clip)?;
                    let curves=take.curves.iter().zip(&take.notes).filter(|(_,n)|n.start<length);
                    for (note,(curve,_)) in pattern.notes.iter().zip(curves){
                        let mut value=curve.clone();
                        value.points.retain(|p|p.tick<note.length);
                        pattern.expression.insert(note.id,value);
                    }
                }
                if !self.autosave || self.recovery_path().try_exists()? {
                    // 保存裁剪和控制器去重后的实际内容，便于重开识别已落盘的同一条录音。
                    let pattern = pending.pattern(pending.clip(clip).unwrap().1);
                    self.pending_midi = Some((*track,*start,MidiTake {
                        length, notes:pattern.notes.iter().map(|&n|Note{id:0,..n}).collect(),
                        controls:pattern.midi_controls.clone(),raw_mpe:vec![],
                        curves:pattern.notes.iter().filter_map(|n|pattern.expression.get(&n.id).cloned()).collect(),
                    }));
                    self.write_recovery(true)?;
                }
                self.commit(pending, History::New("录制 MIDI 片段".into()), false)?;
                Some(clip)
            };
            self.recording_kind = None;
            return Ok(created);
        }
        if let Some(track) = self.recording.take() {
            self.recording_kind = None;
            if std::mem::take(&mut self.bank_active) {
                let end = self.punch_end.take();
                let (mut clips, complete) = self.engine.finish_bank()?;
                if !complete && end.is_none() && self.capture_path().try_exists()? {
                    self.restore_interrupted_ranges(&mut clips)?;
                }
                let timing = self.project.timing();
                for (_, _, clip) in &mut clips {
                    clip.fit_timeline(&timing);
                    if let Some(end) = end {
                        let frames = timing.frame(end, clip.sample_rate).saturating_sub(timing.frame(clip.start, clip.sample_rate));
                        clip.frames = clip.frames.min(frames);
                    }
                }
                clips.retain(|(_,_,c)|c.frames > 0);
                if clips.is_empty() {
                    ensure(complete,"录音写入中断，请保留原件并重试恢复")?;
                    return Ok(None);
                }
                let passes = clips.iter().map(|(_,pass,_)| *pass).max().unwrap();
                let missing: Vec<_> = self.inputs.iter().filter(|r|r.armed)
                    .filter(|r| clips.iter().filter(|(id,_,_)| *id == r.track).count() != passes as usize)
                    .map(|r|r.track).collect();
                self.pending_recording = Some(AudioTake::Group { clips });
                if !complete || !missing.is_empty() {
                    return Err(format!("录音文件或遍次不完整，缺遍轨道 {missing:?}。已保留可读录音，请核对素材后重试保存").into());
                }
            } else {
                let Some((mut clip,complete)) = self.engine.finish_recording()? else { return Ok(None); };
                clip.fit_timeline(&self.project.timing());
                ensure(clip.frames > 0, "录音范围内没有采样")?;
                self.pending_recording = Some(AudioTake::One((track, clip)));
                ensure(complete,"录音被中断，已保留可读片段，请核对后重试保存")?;
            }
        }
        let take = self.pending_recording.as_ref().ok_or("当前没有录音")?;
        let mut pending = self.project.clone();
        let mut created = None;
        let mut checked = std::collections::HashMap::new();
        for (source, pass, clip) in take.clips() {
            let path = self.path.with_extension("barstride-audio").join(&clip.file);
            if !checked.contains_key(&path) {
                if let Some(original)=clip.file.strip_suffix("_recovered.wav") {
                    let raw=path.with_file_name(format!("{original}.wav"));
                    ensure(capture::recover_pcm(&raw)?==path,"请复核恢复文件和原录音")?;
                }
                std::fs::OpenOptions::new().write(true).open(&path)?.sync_all()?;
                checked.insert(path.clone(),self.engine.read_wav(&path)?);
            }
            let (rate, frames)=checked[&path];
            ensure(rate == clip.sample_rate && frames == clip.source_frames, "录音文件规格已变更")?;
            let track = if pass == 1 {
                if !pending.tracks.iter().any(|t| t.id == source) {
                    let id = pending.apply(Change::AddAudioTrack)?.ok_or("无法恢复录音轨道")?;
                    pending.track_mut(id)?.id = source;
                }
                source
            } else {
                let id = pending.apply(Change::AddAudioTrack)?.ok_or("无法建立备选录音轨")?;
                let target = pending.track_mut(id)?;
                target.mix.muted = true;
                target.name = format!("#{source} · Take {pass}");
                id
            };
            ensure(pending.track_mut(track)?.frozen.is_none(), "录音目标已冻结，请先解冻")?;
            let id = pending.apply(Change::AddAudioClip { track, clip: clip.clone() })?;
            if let Some(clip_id)=id
                && let Some((batch,rest))=clip.file.strip_prefix("take-").and_then(|s|s.split_once('_'))
                && rest.starts_with(&format!("{source}_")) && batch.len()==32 {
                pending.layout.takes.push(super::arrangement_edit::Layer{batch:batch.into(),source,pass,clip:clip_id});
            }
            created = created.or(id);
        }
        self.write_recovery(true)?;
        self.commit(pending, History::New("录制音频片段".into()), false)?;
        Ok(created)
    }

    pub(super) fn set_drum_pad(
        &mut self,
        track: u32,
        key: u8,
        source: Option<(&str, &[u8])>,
        replace_source: bool,
    ) -> Result<()> {
        use std::io::Write;
        use super::{drum_pads::{DrumPad, MAX_WAV_BYTES, PAD_KEYS}, song::BuiltinInstrument};

        ensure(PAD_KEYS.contains(&key), "鼓垫音高超出 MIDI 36–51")?;
        ensure(!replace_source || source.is_some(), "替换同源切片需要选择 WAV 文件")?;
        let mut pending = self.project.clone();
        let target = pending.track_mut(track)?;
        ensure(target.kind == TrackKind::Midi && target.builtin_instrument == BuiltinInstrument::CustomDrums
            && target.instrument.is_none() && target.user_sfz.is_none() && target.frozen.is_none(), "请选择未冻结的自定义鼓垫轨")?;
        let mut asset = None;
        if let Some((name, wav)) = source {
            ensure(name.to_ascii_lowercase().ends_with(".wav") && wav.len() <= MAX_WAV_BYTES,
                "请选择不超过 16 MiB 的 WAV 采样")?;
            let folder = self.path.with_extension("barstride-audio");
            std::fs::create_dir_all(&folder)?;
            let mut staged = tempfile::Builder::new().prefix("pad-").suffix(".part").rand_bytes(12).tempfile_in(&folder)?;
            staged.write_all(wav)?;
            staged.as_file().sync_all()?;
            let (rate, frames) = self.engine.read_wav(staged.path())?;
            ensure(frames <= u64::from(rate) * 10, "鼓垫 WAV 采样最长为 10 秒")?;
            let path = staged.path().with_extension("wav");
            let file = path.file_name().and_then(|part| part.to_str()).ok_or("无法建立鼓垫素材路径")?.to_owned();
            ensure(frames >= 2, "采样至少需要两帧")?;
            let name: String = name.chars().take(96).collect();
            if replace_source {
                let original = target.drum_pads.get(&key).ok_or("请先载入采样")?.file.clone();
                for pad in target.drum_pads.values_mut().filter(|p| p.file == original) {
                    pad.replace_source(&file, &name, frames)?;
                }
            } else {
                target.drum_pads.insert(key, DrumPad { file, source_digest:None, name, frames, settings: Default::default() });
            }
            drop(staged.persist_noclobber(&path)?);
            asset = Some(path);
        } else if target.drum_pads.remove(&key).is_none() {
            return Ok(());
        }
        if let Err(error) = self.commit(pending, History::New("设置鼓垫采样".into()), true) {
            if let Some(path) = asset { let _ = std::fs::remove_file(path); }
            return Err(error);
        }
        Ok(())
    }

    pub(super) fn sample_info(&self, pad: &super::drum_pads::DrumPad) -> Result<(u32, u64)> {
        ensure(pad.is_valid(), "采样映射无效")?;
        let asset = self.project.assets.iter().find(|a| a.is_pad(&pad.file));
        let path = self.path.with_extension("barstride-audio").join(&pad.file);
        ensure(path.is_file(), "鼓垫 WAV 素材缺失，请重新载入")?;
        let (rate, frames) = if let Some(asset) = asset {
            asset.pad_info(&self.engine, &path)?
        } else {
            // 个人音色刚暂存时，素材尚未进入正式工程的清单。
            let hash=pad.source_digest.as_ref().ok_or("鼓垫素材未登记")?;
            ensure(super::project_assets::file_digest(&path)?.0==*hash,"个人采样内容已变化")?;
            self.engine.read_wav(&path)?
        };
        ensure(frames >= 2, "采样至少需要两帧")?;
        ensure(pad.frames == 0 || frames == pad.frames, "采样长度变化，请重新载入")?;
        Ok((rate, frames))
    }

    pub(super) fn pad_audio(&self, track: u32, key: u8) -> Result<AudioClip> {
        let pad = self.project.tracks.iter().find(|t| t.id == track).and_then(|t| t.drum_pads.get(&key)).ok_or("请先载入采样")?;
        let (sample_rate, source_frames) = self.sample_info(pad)?;
        pad.settings.validate(source_frames)?;
        let offset = pad.settings.start_frame;
        Ok(AudioClip { sample_rate, source_frames, offset, file: pad.file.clone(),
            frames: pad.settings.end_frame.unwrap_or(source_frames) - offset, ..Default::default() })
    }

    pub(super) fn preview_slice(&mut self, audio: AudioClip) -> Result<()> {
        let length = audio.length(&self.project.timing()) as u32;
        self.stop(None)?;
        self.audition_audio(audio, 0..length, None, false)
    }

    pub(super) fn slice_samples(&mut self, track: u32, slices: Vec<super::drum_pads::SampleSlice>, midi_start: Option<u32>) -> Result<Option<u32>> {
        let mut pending = self.project.clone();
        let mapped = super::agent_tools::sequencer::slice_pads(self, pending.track_mut(track)?, slices)?;
        let mut created = None;
        if let Some(start) = midi_start {
            let timing = pending.timing();
            ensure(start < timing.end_tick(), "切片起点超出工程")?;
            let mut origin = timing.seconds(start);
            let mut notes = Vec::new();
            let mut elapsed = 0;
            let pads = &pending.track_mut(track)?.drum_pads;
            for source in mapped {
                // 始终从原始秒数换算，避免逐片取整后在变速点累积误差。
                for (&key, frames) in source.keys.iter().zip(source.cuts.windows(2)) {
                    let pad = &pads[&key].settings;
                    let velocity = 100u32.clamp(pad.low_velocity.into(), pad.high_velocity.into());
                    origin += (frames[1] - frames[0]) as f64 / f64::from(source.rate);
                    ensure(origin <= timing.seconds(timing.end_tick()), "切片超出时间轴")?;
                    let next = timing.tick_at_seconds(origin).saturating_sub(start);
                    ensure(next > elapsed, "切片过短，无法按当前速度生成独立 MIDI 音符")?;
                    notes.push(Note { id:0, pitch:u32::from(key), start:elapsed, length:next-elapsed, velocity });
                    elapsed = next;
                }
            }
            created = Some(pending.add_midi_take(track, start, elapsed, notes, vec![])?);
        }
        self.commit(pending, History::New("采样切片到鼓垫".into()), true)?;
        Ok(created)
    }

    pub(super) fn configure_sample(&mut self, track: u32, key: u8, settings: super::drum_pads::SampleSettings) -> Result<()> {
        let mut pending = self.project.clone();
        let target = pending.track_mut(track)?;
        let pad = target.drum_pads.get(&key).ok_or("请先载入 WAV 采样")?;
        let (_, frames) = self.sample_info(pad)?;
        pending.apply(Change::ConfigureSample{track,key,settings,frames})?;
        if self.project==pending{return Ok(());}
        self.commit(pending, History::New("编辑采样参数".into()), true)
    }

    pub(super) fn import_wav(&mut self, track: u32, start: u32, path: &Path) -> Result<Option<u32>> {
        ensure(path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("wav")), "请选择 WAV 文件")?;
        self.import_audio(Some(track), start, path).map(Some)
    }

    pub(super) fn import_audio(&mut self, track: Option<u32>, start: u32, path: &Path) -> Result<u32> {
        let timing = self.project.timing();
        let end = timing.end_tick();
        ensure(start < end, "导入起点超出时间轴")?;
        ensure(path.is_file(), "找不到要导入的音频文件")?;
        let mut pending = self.project.clone();
        let track = match track {
            Some(id) => {
                ensure(pending.tracks.iter().any(|item| item.id == id && item.kind == TrackKind::Audio && item.frozen.is_none()), "请选择未冻结的音频轨")?;
                id
            }
            None => {
                let id = pending.apply(Change::AddAudioTrack)?.ok_or("无法创建音频轨")?;
                pending.tracks.last_mut().expect("已添加音频轨").name = path.file_stem().and_then(|name| name.to_str()).unwrap_or("参考音频").chars().take(64).collect();
                id
            }
        };
        let folder = self.path.with_extension("barstride-audio");
        std::fs::create_dir_all(&folder)?;
        let mut staged = tempfile::Builder::new().prefix("import-").suffix(".part").rand_bytes(12).tempfile_in(&folder)?;
        let (sample_rate, frames, bpm) = if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("wav")) {
            std::io::copy(&mut std::fs::File::open(path)?, staged.as_file_mut())?;
            let (rate, frames) = self.engine.read_wav(staged.path())?;
            (rate, frames, super::reference_audio::source_bpm(path).ok().flatten())
        } else {
            let max_seconds = timing.seconds(end) - timing.seconds(start);
            let decoded = super::reference_audio::decode_to_wav(path, staged.as_file_mut(), max_seconds)?;
            (decoded.sample_rate, decoded.frames, decoded.source_bpm)
        };
        let digest = super::project_assets::file_digest(staged.path())?;
        let reused = pending.assets.iter().filter(|item| item.path().starts_with("import-")
            && item.audio_hash(item.path()) == Some(digest.0.as_str()))
            .map(|item| folder.join(item.path()))
            .find(|path| path.parent() == Some(folder.as_path())
                && super::project_assets::file_digest(path).is_ok_and(|actual| actual == digest));
        let asset = reused.clone().unwrap_or_else(|| staged.path().with_extension("wav"));
        let clip = AudioClip {
            id: 0, start, file: asset.file_name().and_then(|name| name.to_str()).ok_or("无法建立工程素材路径")?.into(),
            sample_rate, source_frames: frames, offset: 0, frames, start_remainder: 0,
            source_bpm_milli: bpm.map(|bpm| (bpm * 1000.0).round() as u32),
            ..AudioClip::default()
        };
        ensure(clip.length(&timing) <= u64::from(end - start), "音频放不进剩余时间轴，请调整起点或换较短的文件")?;
        let created = pending.apply(Change::AddAudioClip { track, clip })?.ok_or("没有创建音频片段")?;
        if reused.is_none() {
            staged.as_file().sync_all()?;
            drop(staged.persist_noclobber(&asset)?);
        }
        if let Err(error) = self.commit(pending, History::New("导入参考音频".into()), false) {
            if reused.is_none() { let _ = std::fs::remove_file(&asset); }
            return Err(error);
        }
        Ok(created)
    }

    pub fn stop(&mut self, position: Option<f64>) -> Result<()> {
        self.difference.cancel();
        self.engine.play(false, position)?;
        if self.audition.is_some() {
            self.engine.set_metronome(self.metronome)?;
        }
        if self
            .audition
            .as_ref()
            .is_some_and(|audition| audition.candidate || self.audition_solo || self.playback_revision.is_none())
        {
            self.sync_committed()?;
        } else if self.audition.take().is_some() {
            self.refresh_loop()?;
        }
        Ok(())
    }

    fn audio_references(&self) -> Result<BTreeSet<String>> {
        let mut files = BTreeSet::new();
        for song in std::iter::once(&self.project).chain(self.undo.iter().chain(&self.redo).map(|(song, _)| song)) {
            for track in &song.tracks {
                files.extend(track.audio_clips.iter().map(|item| item.file.clone()));
                files.extend(track.user_sfz.as_ref().map(|preset| preset.sfz_bundle.clone()));
                files.extend(track.frozen.as_ref().map(|item| item.audio.file.clone()));
                files.extend(track.drum_pads.values().map(|item| item.file.clone()));
            }
        }
        gather_audio_files(&serde_json::to_value((&self.candidate, &self.variants, &self.discarded))?, &mut files);
        files.extend(self.unsaved_takes.iter().chain(&self.recovery_queue)
            .flat_map(|(_,audio,_)|audio.iter().flat_map(|a|a.clips().map(|(_,_,clip)|clip.file.clone()))));
        files.extend(self.pending_recording.iter().flat_map(|a|a.clips().map(|(_,_,clip)|clip.file.clone())));
        files.extend(self.humming_audio.as_ref().map(|(clip, _)| clip.file.clone()));
        for path in [&self.path, &self.path.with_extension("agent.json")] {
            if let Some(json) = read_project_json(path)? { gather_audio_files(&json, &mut files); }
        }
        Ok(files)
    }

    pub(super) fn import_user_sfz(&mut self, track: u32, path: &Path) -> Result<()> {
        let mut pending = self.project.clone();
        let target = pending.track_mut(track)?;
        ensure(target.kind == TrackKind::Midi && target.frozen.is_none(), "请选择未冻结的 MIDI 轨道")?;
        let folder = self.path.with_extension("barstride-audio");
        let (stage, source) = super::user_sfz::UserSfz::stage(path, &folder)?;
        target.instrument = None;
        target.instrument_uid = None;
        target.instrument_state = None;
        target.builtin_instrument = super::song::BuiltinInstrument::Synth;
        target.builtin_preset = None;
        target.instrument_macros.clear();
        target.reset_plugin_settings(0);
        target.user_sfz = Some(source);
        self.commit(pending, History::New("导入 SFZ 音色".into()), true)
            .map_err(|error| format!("无法加载 SFZ。请检查采样和 include 是否与入口同目录或位于子目录：{error}"))?;
        let _ = stage.keep();
        Ok(())
    }

    pub(super) fn clean_project_assets(&mut self) -> Result<u32> {
        ensure(!self.recovery_blocked && !self.recording_pending() && self.recording.is_none() && !self.capture_path().try_exists()?, "请先处理录音和恢复日志，再清理素材")?;
        let folder = self.path.with_extension("barstride-audio");
        let Some(entries) = read_asset_folder(&folder)? else { return Ok(0); };
        let used = self.audio_references()?;
        let mut unused = Vec::new();
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            if name.to_str().is_some_and(|name| managed_audio_entry(name) && !used.contains(name)) && entry.file_type()?.is_file() {
                if !self.protected_recording(&name.to_string_lossy())? { unused.push(entry.path()); }
            }
        }
        if unused.is_empty() { return Ok(0); }
        self.stop(None)?;
        self.playback_revision = None;
        self.engine.release_audio_file_paths(&unused)?;
        let mut deleted = 0;
        for path in unused {
            match std::fs::remove_file(&path) {
                Ok(()) => deleted += 1,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
                Err(error) => return Err(format!("无法清理 {}：{error}", path.display()).into()),
            }
        }
        Ok(deleted)
    }

    pub(super) fn collect_project(&self, directory: &Path, include_session:bool) -> Result<(u32,serde_json::Value)> {
        let target = std::path::absolute(directory)?;
        ensure(!target.try_exists()?, "请为归集工程选择一个新目录")?;
        let parent = target.parent().filter(|path| path.is_dir()).ok_or("归集目录的上级目录不可用")?;
        let stage = tempfile::Builder::new().prefix(".barstride-collect-").tempdir_in(parent)?;
        let path = stage.path().join(self.path.file_name().ok_or("工程文件名无效")?);
        let mut current = self.project.clone();
        let mut scan = AssetScan::new(&self.engine, &self.path);
        scan.update(&mut current, true);
        self.write_project(&path, &current, None)?;
        let agent = self.path.with_extension("agent.json");
        let session_included=include_session && agent.try_exists()?;
        if session_included { std::fs::copy(&agent, path.with_extension("agent.json"))?; }
        let mut files = BTreeSet::new();
        for entry in [&path, &path.with_extension("agent.json")] {
            if let Some(json) = read_project_json(entry)? { gather_audio_files(&json, &mut files); }
        }
        let folder = path.with_extension("barstride-audio");
        for (song, _) in self.undo.iter().chain(&self.redo) {
            scan.include_history(song);
        }
        let mut skipped=Vec::new();
        for file in &files {
            if let Some(issue)=scan.copy(file, &folder)? {skipped.push(issue);}
        }
        let report=super::delivery::collection(&self.engine.factory_folder,&path,&current,self.undo.iter().chain(&self.redo).map(|(s,_)|s),&files,&skipped,session_included)?;
        if report["complete"]==true {
            let check=super::delivery::verify(stage.path())?;
            ensure(check["complete"]==true,"归集复读校验未通过，未发布工程包")?;
        }
        publish_collection(stage.path(), &target)?;
        Ok(((files.len()-skipped.len()) as u32,report))
    }

    pub(super) fn history_songs(&self)->impl Iterator<Item=&Song>{
        self.undo.iter().chain(&self.redo).map(|(song,_)|song)
    }

    pub(super) fn invalidate_asset_save(&mut self) {
        if self.saving(){
            self.cancel_save();
            self.save_error=Some("素材状态已更新，请重新保存工程".into());
        }
    }

    pub(super) fn refresh_assets(&mut self) -> Result<()> {
        self.invalidate_asset_save();
        let mut scan = AssetScan::new(&self.engine, &self.path);
        scan.update(&mut self.project, true);
        for (song, _) in self.undo.iter_mut().chain(&mut self.redo) {
            scan.update(song, true);
        }
        if self.autosave {
            self.save()?;
        }
        self.sync_committed()
    }

    pub(super) fn relink_asset(&mut self, id: &str, source: &Path) -> Result<()> {
        self.invalidate_asset_save();
        let asset = self.project.assets.iter().find(|entry| entry.id() == id)
            .ok_or("工程未引用该素材，请重新读取素材清单")?.clone();
        let folder = self.path.with_extension("barstride-audio");
        self.stop(None)?;
        asset.restore(&self.engine, &folder, source)?;
        self.refresh_assets()
    }

    pub(super) fn clean_stretch_cache(&mut self) -> Result<()> {
        self.stop(None)?;
        self.playback_revision = None;
        self.engine.clean_stretch_cache()?;
        super::drum_pads::clean_mapping_cache(&self.path.with_extension("barstride-audio"))
    }

    pub fn seek(&mut self, tick: f64) -> Result<()> {
        self.difference.background();
        self.engine.seek(tick)?;
        if self.audition.is_none() {
            self.playback_anchor = tick;
        }
        Ok(())
    }

    pub fn export_wav(&mut self, output: &Path) -> Result<()> {
        super::render::ExportJob::export_wav(self, output)
    }

    pub fn render_excerpt(
        &self,
        clip_id: u32,
        request: ExcerptRequest,
        output: &Path,
    ) -> Result<Excerpt> {
        Self::validate_wav_output(output)?;
        let (excerpt, edited) = self.excerpt(clip_id, request)?;
        self.render_window(&excerpt, edited.as_ref().unwrap_or(&self.project), output)?;
        Ok(excerpt)
    }

    pub(super) fn validate_wav_output(output: &Path) -> Result<()> {
        ensure(
            output.is_absolute()
                && output
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
                && !output.as_os_str().as_encoded_bytes().contains(&0),
            "请输入有效的 WAV 输出路径",
        )
    }

    fn renew_review(&mut self) {
        use std::hash::{BuildHasher, RandomState};
        self.review_generation = RandomState::new().hash_one(());
    }

    // 供交互使用，不能用工程修订替代。相同内容被重新安装时也要重新审查。
    pub fn review_id(&self) -> Result<Option<String>> {
        Ok(self.candidate_version_id()?.map(|version| format!(
            "{:016x}-{}-{version}", self.review_generation, self.candidate_thread.as_deref().unwrap_or("")
        )))
    }

    pub(super) fn check_review(&self, expected: Option<&str>) -> Result<()> {
        if self.review_id()?.as_deref() != expected {
            return Err(super::tool_contract::fault("STALE_REVIEW","inspect_candidate","候选已变化，请刷新并重新审查"));
        }
        Ok(())
    }

    pub fn candidate_version_id(&self) -> Result<Option<String>> {
        self.candidate
            .as_ref()
            .map(|candidate| self.version_for_candidate(candidate))
            .transpose()
    }

    pub(super) fn version_for_candidate(&self, candidate: &Candidate) -> Result<String> {
        let variant = if self.candidate.is_some() { self.variant } else { 0 };
        Ok(analysis::content_id(
            "candidate",
            &serde_json::to_vec(&(variant, candidate))?,
        ))
    }

    pub fn analyze_mix_evidence(
        &self,
        request: MixAnalysisRequest,
        output: Option<&Path>,
        expected_projection: Option<&str>,
        expected_candidate: Option<&str>,
    ) -> Result<MixAnalysis> {
        analysis::analyze_mix(
            self,
            request,
            output,
            expected_projection,
            expected_candidate,
        )
    }

    pub fn analyze_excerpt(
        &self,
        clip_id: u32,
        request: ExcerptRequest,
        measure_audio: bool,
    ) -> Result<Analysis> {
        let (excerpt, edited) = self.excerpt(clip_id, request)?;
        let song = edited.as_ref().unwrap_or(&self.project);
        self.measure_song(song, excerpt, measure_audio)
    }

    pub(super) fn analyze_staged(
        &self,
        song: &Song,
        clip: u32,
        first: u32,
        last: u32,
        measure_audio: bool,
    ) -> Result<Analysis> {
        let excerpt = Self::clip_excerpt(
            song,
            clip,
            ExcerptRequest {
                first_bar: first,
                last_bar: last,
                source: ExcerptSource::Candidate,
            },
        )?;
        self.measure_song(song, excerpt, measure_audio)
    }

    pub(super) fn render_staged(
        &self,
        song: &Song,
        clip: u32,
        request: ExcerptRequest,
        path: &Path,
    ) -> Result<Excerpt> {
        let excerpt = Self::clip_excerpt(song, clip, request)?;
        self.render_window(&excerpt, song, path)?;
        Ok(excerpt)
    }

    fn clip_excerpt(song: &Song, clip: u32, request: ExcerptRequest) -> Result<Excerpt> {
        let context = ClipContext::capture(song, clip)?;
        let timing = song.timing();
        let ExcerptRequest {
            first_bar: first,
            last_bar: last,
            source,
        } = request;
        let scope = context.bars(first, last).ok_or("指定小节超出片段")?;
        let start = context.start + scope.start;
        let end = context.start + scope.end;
        let prior = timing.clip_bar(context.start, first.saturating_sub(2));
        let preroll = if first == 1 {
            timing.bar_len_at(start)
        } else {
            scope.start - prior
        };
        Ok(Excerpt {
            clip,
            revision: song.revision,
            source,
            start,
            end,
            audio_start: start.saturating_sub(preroll),
            timing,
        })
    }

    fn measure_song(&self, song: &Song, excerpt: Excerpt, measure_audio: bool) -> Result<Analysis> {
        let mut report = analysis::inspect(song, excerpt)?;
        if measure_audio {
            let result = self
                .render_measurement(&report.excerpt, song)
                .and_then(|pcm| analysis::measure(&pcm, &report.excerpt));
            match result {
                Ok(levels) => report.audio = Some(levels),
                Err(error) => report.audio_error = Some(error.to_string()),
            }
        }
        Ok(report)
    }

    pub(super) fn render_window(
        &self,
        excerpt: &Excerpt,
        song: &Song,
        output: &Path,
    ) -> Result<()> {
        self.render_measurement(excerpt, song)?.write_audition(output)
    }

    pub(super) fn render_measurement(
        &self,
        excerpt: &Excerpt,
        song: &Song,
    ) -> Result<analysis::Measurement> {
        ensure(
            song.timing().seconds(excerpt.end) - song.timing().seconds(excerpt.audio_start) <= 30.0,
            "渲染文件含预卷最多 30 秒，请缩短范围",
        )?;
        let started = Instant::now();
        ensure(self.render_ceiling.get().is_none_or(|limit| self.excerpt_renders.get().0 < limit),
            "已达到 Goal 渲染预算，请缩小请求或提高预算后继续")?;
        let result = self.engine.render_measurement(
            song,
            self.path.parent().ok_or("工程缺少目录")?,
            excerpt.audio_start..excerpt.end,
        );
        let (count, elapsed) = self.excerpt_renders.get();
        self.excerpt_renders
            .set((count + 1, elapsed + started.elapsed()));
        result
    }

    pub(super) fn excerpt_render_stats(&self) -> (u64, Duration) {
        self.excerpt_renders.get()
    }

    fn excerpt(&self, clip_id: u32, request: ExcerptRequest) -> Result<(Excerpt, Option<Song>)> {
        let edited = if request.source == ExcerptSource::Candidate {
            let candidate = self
                .candidate
                .as_ref()
                .filter(|candidate| candidate.groups.iter().any(|group| group.enabled))
                .ok_or("没有可试听的候选")?;
            Some(self.candidate_preview(candidate)?)
        } else {
            None
        };
        let excerpt =
            Self::clip_excerpt(edited.as_ref().unwrap_or(&self.project), clip_id, request)?;
        Ok((excerpt, edited))
    }
}

pub(super) enum History {
    New(String),
    Undo(usize),
    Redo(usize),
}

fn navigate_history<T, L>(
    from: &mut Vec<(T, L)>,
    to: &mut Vec<(T, L)>,
    mut current: T,
    index: usize,
) {
    while from.len() > index {
        let (next, label) = from.pop().expect("存在目标修订");
        to.push((current, label));
        current = next;
    }
}

fn change_label(change: &Change) -> &'static str {
    match change {
        Change::AddTrack => "新增轨道",
        Change::SetStepGrid{..}=>"步进网格",
        Change::EditRange{..}=>"多轨区间编辑",
        Change::AddBus => "新增 Bus 总线",
        Change::AddAudioTrack => "新增音频轨",
        Change::AddAudioClip { .. } => "添加音频片段",
        Change::TrimAudioClip { .. } => "裁切音频片段",
        Change::SplitAudioClip { .. } => "拆分音频片段",
        Change::SetAudioWarp { .. } => "编辑局部对拍锚点",
        Change::SetAudioStretch { .. } => "设置音频拉伸与移调",
        Change::SetAudioClipGain { .. } => "设置片段增益",
        Change::SetAudioClipLoop { .. } => "调整音频循环长度",
        Change::SetAudioClipFades { .. } => "设置片段淡化",
        Change::CrossfadeAudioClips { .. } => "应用交叉淡化",
        Change::SetTrackOutput { .. } => "更改轨道输出",
        Change::SetTrackSend { .. } => "更改轨道发送",
        Change::SetSidechain { .. } => "更改效果器侧链",
        Change::DeleteTrack { .. } => "删除轨道",
        Change::SetTrack { .. } => "编辑轨道信息",
        Change::AddClip { .. } => "新增片段",
        Change::DeleteClip { .. } => "删除片段",
        Change::DuplicateClip { .. } => "复制片段",
        Change::ResizeClip { .. } => "调整片段长度",
        Change::MoveClip { .. } | Change::MoveClipToTrack { .. } => "移动片段",
        Change::InsertNote { .. } => "新增音符",
        Change::EditNote(_) => "编辑音符",
        Change::DeleteNote { .. } => "删除音符",
        Change::Mix { .. } => "调整轨道混音",
        Change::SetMaster { .. } => "调整主输出音量",
        Change::SetTiming { .. } => "调整速度或拍号",
        Change::SetTimingChange(_) | Change::SetTimingPoints(_) => "调整速度与拍号变化点",
        Change::SetTrackInstrument { .. } => "更换内置音色",
        Change::LoadPads { .. } => "载入采样映射",
        Change::ConfigureSample { .. } => "编辑采样参数",
        Change::SetInstrumentMacro { .. } => "调整音色宏",
        Change::Plugin { .. } | Change::SetBuiltinEffect { .. } => "更换插件",
        Change::AddEffect { .. } => "添加效果器",
        Change::MoveEffect { .. } => "移动效果器",
        Change::RemoveEffect { .. } => "移除效果器",
        Change::PluginState { .. } | Change::PluginParameter { .. } => "调整插件参数",
        Change::SetAutomation { .. } | Change::SetMixAutomation { .. } => "编辑自动化",
        Change::SetNoteExpression{..}=>"编辑逐音表情",
        Change::Batch{changes} if changes.iter().all(|c|matches!(c,Change::SetNoteExpression{..}))=>"编辑逐音表情",
        Change::SetMidiControls { .. } | Change::ReplaceMidiControlRange { .. } => "编辑 MIDI 控制点",
        Change::SetSectionChords { .. } => "编辑段落和弦",
        Change::SetMemory { .. }
        | Change::UpsertSection { .. }
        | Change::DeleteSection { .. }
        | Change::Batch { .. } => "编辑工程信息",
    }
}

#[cfg(all(test, windows))]
#[path = "reliability.rs"]
mod reliability;

#[cfg(test)]
pub(super) static HOSTED_ENGINE_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(all(test, barstride_local_verify))]
mod recording_tests {
    use super::*;

    #[test]
    #[cfg(barstride_local_verify)]
    fn calibrated_accept_rechecks_same_size_audio() -> Result<()> {
        let _engine=HOSTED_ENGINE_TEST.lock().unwrap_or_else(|e|e.into_inner());
        let dir=tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
        let path=dir.path().join("校准.bar");
        let mut wb=Workbench::open(path.clone(),true)?;
        let track=wb.project.apply(Change::AddAudioTrack)?.unwrap();
        let wav=path.with_extension("barstride-audio").join("import-abcdefghijkl.wav");
        std::fs::create_dir_all(wav.parent().unwrap())?;
        let audio=|level|analysis::wave(std::iter::repeat_n(level,9600),4800,None);
        std::fs::write(&wav,audio(0.1))?;
        wb.project.apply(Change::AddAudioClip{track,clip:AudioClip{file:"import-abcdefghijkl.wav".into(),
            frames:4800,source_frames:4800,sample_rate:48000,..Default::default()}})?;
        // 只建立素材证据，避免播放图的异步读盘与测试的原位替换争用。
        AssetScan::new(&wb.engine, &wb.path).update(&mut wb.project, true);
        let mut mix=wb.project.tracks[0].mix;
        mix.db-=12;
        let mut group=Workbench::build_group(&wb.project,PlannedGroup{title:"校准".into(),rationale:String::new(),
            depends_on:vec![],changes:vec![Change::Mix{track,mix}]},1)?;
        group.set_calibration(0..wb.project.end(),&wb.project,MixJob::team_stamp(&wb,&wb.project)?);
        wb.candidate=Some(serde_json::from_slice(&serde_json::to_vec(&Candidate{groups:vec![group]})?)?);
        let revision=wb.project.revision;
        std::fs::write(&wav,audio(0.2))?;
        assert!(wb.accept().unwrap_err().to_string().contains("重新测量"));
        assert!(wb.candidate.is_some() && wb.project.revision==revision);
        std::fs::write(&wav,audio(0.1))?;
        wb.accept()?;
        assert_eq!(wb.project.tracks[0].mix,mix);
        Ok(())
    }

    #[test]
    fn midi_take_commits_once_and_survives_reopen() -> Result<()> {
        let _engine = HOSTED_ENGINE_TEST.lock().unwrap_or_else(|error| error.into_inner());
        let folder = tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
        let path = folder.path().join("键盘.json");
        let mut bench = Workbench::open(path.clone(), true)?;
        let track = bench.dispatch(Command::Edit(Change::AddTrack))?.unwrap();
        let device = (0..10).find_map(|_| {
            bench.engine.pump_messages();
            let result = bench.engine.midi_inputs().ok()?.into_iter()
                .find(|input| input.id != "computer-keyboard");
            if result.is_none() { std::thread::sleep(std::time::Duration::from_millis(25)); }
            result
        }).ok_or("托管 MIDI 输入未就绪")?;
        let before = bench.project.revision;
        bench.start_take(track, 960, Some(&device.id), false,false)?;
        for _ in 0..8 { bench.engine.test_midi_message(0, 0, 0); }
        bench.engine.test_midi_message(0xb0, 64, 127);
        bench.engine.test_midi_message(0x90, 67, 104);
        for _ in 0..20 { bench.engine.test_midi_message(0, 0, 0); }
        bench.engine.test_midi_message(0x80, 67, 0);
        bench.engine.test_midi_message(0xb0, 64, 0);
        for _ in 0..8 { bench.engine.test_midi_message(0, 0, 0); }
        assert_eq!(bench.project.revision, before);
        let clip = bench.stop_recording()?.expect("MIDI 片段已保存");
        assert_eq!(bench.project.revision, before + 1);
        let pattern = bench.project.pattern(bench.project.clip(clip).unwrap().1);
        assert_eq!((pattern.notes[0].pitch, pattern.notes[0].velocity), (67, 104));
        assert_eq!(pattern.midi_controls.iter().map(|event| event.value).collect::<Vec<_>>(), [127, 0]);
        bench.dispatch(Command::Undo)?;
        assert!(bench.project.clip(clip).is_none());
        bench.dispatch(Command::Redo)?;
        drop(bench);
        let restored = Workbench::open(path, true)?;
        assert_eq!(restored.project.clip(clip).unwrap().1.start, 960);
        Ok(())
    }

    #[test]
    #[cfg(barstride_local_verify)]
    fn microphone_pitch_is_staged_before_acceptance() -> Result<()> {
        let _engine = HOSTED_ENGINE_TEST.lock().unwrap_or_else(|error| error.into_inner());
        let folder = tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
        let mut bench = Workbench::open(folder.path().join("哼唱.json"), true)?;
        bench.count_in = false;
        bench.start_humming(0, None)?;
        for _ in 0..90 { bench.engine.test_block(); }
        bench.stop_recording()?;
        for _ in 0..200 {
            bench.poll_humming()?;
            if !bench.humming_processing() { break; }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(bench.project.revision, 0);
        let candidate = bench.candidate.as_ref().expect("麦克风音高已生成候选");
        assert_eq!(candidate.groups[0].edits[0].after.pitch, 78);
        bench.accept()?;
        assert_eq!(bench.project.revision, 1);
        bench.dispatch(Command::Undo)?;
        assert!(bench.project.tracks.is_empty());
        let audio = bench.humming_audio.as_ref().unwrap().0.clone();
        let source = bench.path.with_extension("barstride-audio").join(&audio.file);
        for temporary in [false, true] {
            let (tx, rx) = std::sync::mpsc::channel();
            tx.send(Ok(Vec::new()))?;
            bench.humming_audio = Some((audio.clone(), temporary));
            bench.humming_analysis = Some(rx);
            assert!(bench.poll_humming().unwrap_err().to_string().contains("稳定的单声部音高"));
            assert!(bench.humming_audio.is_none() && !bench.humming_processing());
            assert_eq!(source.is_file(), !temporary);
        }
        Ok(())
    }

    fn pcm(wav: &[u8]) -> &[u8] {
        let mut offset = 12;
        while offset + 8 <= wav.len() {
            let size = u32::from_le_bytes(wav[offset + 4..offset + 8].try_into().unwrap()) as usize;
            if &wav[offset..offset + 4] == b"data" {
                return &wav[offset + 8..offset + 8 + size];
            }
            offset += 8 + size + (size % 2);
        }
        panic!("WAV 没有采样数据");
    }

    #[test]
    fn interrupted_capture() -> Result<()> {
        let _engine = HOSTED_ENGINE_TEST.lock().unwrap_or_else(|e|e.into_inner());
        if let Some(root)=std::env::var_os("BARSTRIDE_TEST_INTERRUPTION") {
            let path=PathBuf::from(root).join("interrupt.bar");
            ensure(!path.exists() && path.starts_with(std::path::absolute(".barstride")?),"测试目录无效")?;
            let mut wb=Workbench::open(path,true)?;
            let id=wb.dispatch(Command::Edit(Change::AddAudioTrack))?.unwrap();
            if std::env::var_os("BARSTRIDE_TEST_LOOP").is_some() {
                wb.count_in = false;
                wb.set_inputs(vec![crate::studio::devices::TrackInput { track:id, armed:true, ..Default::default() }])?;
                wb.record_armed(480,Some(4320),true)?;
            } else {
                wb.start_recording(id,480)?;
            }
            for i in 0..752 {
                wb.engine.test_block();
                if i%16==0 {std::thread::sleep(Duration::from_millis(6));}
            }
            std::thread::sleep(Duration::from_millis(160));
            std::process::exit(86);
        }
        for looping in [false, true] {
            let root=tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
            let mut child=std::process::Command::new(std::env::current_exe()?);
            if looping { child.env("BARSTRIDE_TEST_LOOP","1"); }
            let status=child.args(["interrupted_capture","--nocapture"])
                .env("BARSTRIDE_TEST_INTERRUPTION",root.path()).status()?;
            assert_eq!(status.code(),Some(86));
            let path=root.path().join("interrupt.bar");
            if looping {
                // 模拟第二遍已写入，但首遍还没截短，且恢复记录写完后又一次退出。
                let folder=path.with_extension("barstride-audio");
                let raw=std::fs::read_dir(&folder)?.filter_map(|e|e.ok().map(|f|f.path()))
                    .find(|p|p.extension().is_some_and(|s|s=="wav")).ok_or("未生成循环录音")?;
                let copy=folder.join(format!("{}_take_2.wav",raw.file_stem().unwrap().to_string_lossy()));
                std::fs::copy(&raw,copy)?;
                let marker=path.with_extension("barstride-capture.json");
                let capture=std::fs::read(&marker)?;
                #[cfg(windows)]
                {
                    use std::os::windows::fs::OpenOptionsExt;
                    let _lock=std::fs::OpenOptions::new().read(true).share_mode(0).open(&raw)?;
                    let blocked=Workbench::open(path.clone(),true)?;
                    assert!(!blocked.recording_pending() && marker.exists(), "首遍被占用时应暂缓该轨恢复");
                }
                let first=Workbench::open(path.clone(),true)?;
                assert!(first.recording_pending());
                drop(first);
                std::fs::write(marker,capture)?;
            }
            let mut wb=Workbench::open(path.clone(),true)?;
            assert!(wb.recording_pending(),"{:?}",wb.sync_error);
            wb.stop_recording()?;
            assert!(!wb.recording_pending(), "同一批循环重复入队");
            let segments = |wb: &Workbench| wb.project.tracks.iter().flat_map(|t|t.audio_clips.iter())
                .map(|c|(c.start,c.offset,c.frames,c.source_frames)).collect::<Vec<_>>();
            let first=segments(&wb);
            let saved=first[0].3;
            // 未关闭的写入器只能救回已实际落盘的完整采样。
            assert!(saved>96000 && saved<=752*256);
            assert_eq!(first.iter().map(|c|c.2).sum::<u64>(),saved);
            for (i,&(start,offset,frames,source)) in first.iter().enumerate() {
                let at=if looping {96000*i as u64} else {0};
                assert_eq!((start,offset,source),(480,at,saved));
                assert_eq!(frames,if looping {96000.min(saved-at)} else {saved});
            }
            drop(wb);
            let wb=Workbench::open(path,true)?;
            assert!(!wb.recording_pending());
            assert_eq!(segments(&wb),first);
        }
        Ok(())
    }

    #[test]
    fn shared_recording_cue_and_automation_pass() -> Result<()> {
        use crate::studio::{devices::{TrackInput,Monitor},automation_write::{Input,Mode},song::ParamTarget};
        let _engine=HOSTED_ENGINE_TEST.lock().unwrap_or_else(|e|e.into_inner());
        let temp=tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
        let mut wb=Workbench::open(temp.path().join("返听.bar"),true)?;
        wb.count_in=false;
        let a=wb.dispatch(Command::Edit(Change::AddAudioTrack))?.unwrap();
        let b=wb.dispatch(Command::Edit(Change::AddAudioTrack))?.unwrap();
        let mic=TrackInput{track:a,channel:0,armed:true,monitor:Monitor::In,cue_output:Some(2),cue_pan:-50,..Default::default()};
        assert!(wb.set_inputs(vec![TrackInput{cue_pan:101,..mic.clone()}]).is_err());
        wb.set_inputs(vec![mic, TrackInput{track:b,channel:0,stereo:true,armed:true,..Default::default()}])?;
        wb.record_armed(0,None,false)?;
        let mut peaks=[0.0f32;4];
        // 四路虚拟设备用 48 kHz / 256 帧回调连续写同一输入的单声道和立体声版本。
        let blocks=if std::env::var_os("BARSTRIDE_LONG_VIRTUAL").is_some(){112500}else{240};
        for i in 0..blocks{
            if i%64==0{wb.engine.pump_messages();}
            for (peak,rms) in peaks.iter_mut().zip(wb.engine.test_cue_block()){ *peak=peak.max(rms); }
        }
        wb.stop_recording()?;
        assert!(peaks[0]<0.001 && peaks[1]<0.001 && peaks[2]>peaks[3] && peaks[3]>0.001,"主输出和直监听未分开 {peaks:?}");
        let mut frames=vec![];
        for track in &wb.project.tracks{
            let c=&track.audio_clips[0];
            frames.push(c.frames);
            assert_eq!(c.frames,blocks as u64*256);
            assert_eq!(c.frames,c.source_frames);
        }
        assert_eq!(frames[0],frames[1]);
        eprintln!("录音 {frames:?} 帧，主输出和返听 RMS {peaks:?}");
        wb.set_inputs(vec![])?;
        wb.start(0.)?;
        for _ in 0..16{wb.engine.test_block();}
        let revision=wb.project.revision;
        let data:Vec<Input>=serde_json::from_value(serde_json::json!([
            {"track":a,"target":{"kind":"volume"},"mode":"touch","value":-12},
            {"track":b,"target":{"kind":"pan"},"mode":"latch","value":40}
        ]))?;
        wb.write_automations(data)?;
        for _ in 0..12{wb.engine.test_block();}
        wb.write_automation(a,ParamTarget::Volume,Mode::Touch,-5,true)?;
        assert_eq!(wb.project.revision,revision);
        for _ in 0..12{wb.engine.test_block();}
        wb.finish_automation(false)?;
        wb.stop(None)?;
        assert_eq!(wb.project.revision,revision+1);
        assert!(wb.project.tracks.iter().all(|t| t.mix_automation.len()==1));
        wb.dispatch(Command::Undo)?;
        assert!(wb.project.tracks.iter().all(|t|t.mix_automation.is_empty()));
        Ok(())
    }

    #[test]
    fn routed_audio_take() -> Result<()> {
        use crate::studio::devices::{TrackInput,Monitor};
        let _engine = HOSTED_ENGINE_TEST.lock().unwrap_or_else(|e|e.into_inner());
        let temp = tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
        let path = temp.path().join("inputs.bar");
        let mut wb = Workbench::open(path.clone(), true)?;
        let mut routes = Vec::new();
        for channel in 0..4 {
            let track = wb.dispatch(Command::Edit(Change::AddAudioTrack))?.unwrap();
            routes.push(TrackInput {track,channel,stereo:false,armed:true,monitor:Monitor::Off,..Default::default()});
        }
        let mut pair = routes[0].clone();
        pair.stereo = true;
        let mut listen = routes[2].clone();
        listen.armed = false;
        listen.monitor = Monitor::In;
        wb.set_inputs(vec![pair, listen])?;
        wb.record_armed(3840,None,false)?;
        let mut level = 0_f32;
        for i in 0..560 {
            let rms = wb.engine.test_block();
            if i > 420 { level = level.max(rms); }
        }
        assert!(level > 0.01, "非待命轨的常开监听无声");
        wb.stop_recording()?;
        assert!(wb.project.tracks[2].audio_clips.is_empty());
        let stereo = &wb.project.tracks[0].audio_clips[0];
        assert_eq!(stereo.start,3840);
        // 四拍倒数和引擎预留的半拍恰好是 108000 帧。
        assert_eq!((stereo.frames,stereo.source_frames),(35360,35360));
        crate::studio::reference_audio::read_audio_frames(&path.with_extension("barstride-audio").join(&stereo.file),stereo.offset,stereo.frames,
            |_,_,channels| {assert_eq!(channels,2); Ok(())})?;
        wb.dispatch(Command::Undo)?;
        wb.count_in = false;
        wb.set_inputs(routes.clone())?;
        assert!(wb.set_inputs(vec![routes[0].clone(),routes[0].clone()]).is_err());
        let revision = wb.project.revision;
        wb.record_armed(240,Some(2160),false).map_err(|e|format!("四路启动：{e}"))?;
        for _ in 0..300 { assert!(wb.engine.test_block()<0.001, "关闭监听时有输入泄漏"); }
        wb.stop_recording()?;
        assert_eq!(wb.project.revision, revision+1);
        for (i,t) in wb.project.tracks.iter().enumerate() {
            let c = &t.audio_clips[0];
            assert_eq!((c.start,c.frames),(240,48000));
            let mut samples=vec![];
            crate::studio::reference_audio::read_audio_frames(&path.with_extension("barstride-audio").join(&c.file), c.offset, c.frames,
                |x,_,channels| { assert_eq!(channels,1); samples.extend_from_slice(x); Ok(()) })?;
            let crossings = samples.windows(2).filter(|w|w[0] <= 0. && w[1] > 0.).count();
            assert!(crossings.abs_diff(750+i*375)<24, "输入 {i} 过零 {crossings}");
        }
        wb.dispatch(Command::Undo)?;
        assert!(wb.project.tracks.iter().all(|t| t.audio_clips.is_empty()));
        wb.set_autosave(false)?;
        routes[0].monitor = Monitor::Auto;
        wb.set_inputs(routes[..2].to_vec())?;
        assert!(wb.record_armed(0, Some(1920), true).is_err());
        wb.record_armed(0, Some(3840), true).map_err(|e|format!("循环启动：{e}"))?;
        let mut level = 0_f32;
        for i in 0..752 {
            if i % 64 == 0 { wb.engine.pump_messages(); }
            level = level.max(wb.engine.test_block());
            assert_eq!(wb.engine.status().recording, 1);
        }
        assert!(level > 0.01, "Auto 监听无声");
        wb.stop_recording()?;
        let mut files = HashSet::new();
        for (i, route) in routes[..2].iter().enumerate() {
            let tail=wb.project.layout.takes.iter().find(|l|l.source==route.track && l.pass==3).ok_or("没有尾遍")?;
            let tail=wb.project.audio_clip(tail.clip).unwrap().1;
            assert_eq!((tail.offset,tail.frames,tail.source_frames),(0,512,512));
            assert!(files.insert(tail.file.clone()));
            let name = format!("#{} · Take 2",route.track);
            let extra = wb.project.tracks.iter().find(|t| t.name == name && t.mix.muted).ok_or("没有第二遍")?;
            for (pass,t) in [&wb.project.tracks[i],extra].into_iter().enumerate() {
                let clip = &t.audio_clips[0];
                assert_eq!((clip.frames,clip.source_frames),(96000,96000));
                assert!(files.insert(clip.file.clone()), "遍次文件重复");
                let mut samples = vec![];
                crate::studio::reference_audio::read_audio_frames(&path.with_extension("barstride-audio").join(&clip.file), clip.offset, clip.frames,
                    |x,_,_| { samples.extend_from_slice(x); Ok(()) })?;
                let crossings = samples.windows(2).filter(|w| w[0]<=0. && w[1]>0.).count();
                assert!(crossings.abs_diff(1500 + pass*1500 + i*750)<60, "输入 {i} 遍 {pass} 过零 {crossings} 帧 {}", clip.frames);
            }
        }
        drop(wb);
        let mut wb = Workbench::open(path.clone(), true)?;
        assert!(wb.recording_pending() && wb.inputs.is_empty());
        wb.stop_recording()?;
        assert!(files.iter().all(|f|wb.project.tracks.iter().any(|t|t.audio_clips.iter().any(|c|&c.file==f))));
        wb.save()?;
        let source=routes[0].track;
        let take=|n|wb.project.layout.takes.iter().find(|t|t.source==source && t.pass==n).unwrap().clip;
        use crate::studio::session::TakeSegment;
        let mut slices=vec![TakeSegment{clip:take(1),start:0,end:1800},TakeSegment{clip:take(2),start:1720,end:3500}];
        let shifted=wb.project.layout.takes.iter().find(|l|l.source!=source && l.pass==2).unwrap().clip;
        wb.dispatch(Command::Edit(Change::MoveClip{clip:shifted,start:120}))?;
        assert!(wb.comp_takes(slices.clone(),None,true,false).is_err());
        wb.dispatch(Command::Undo)?;
        let out=wb.comp_takes(slices.clone(),None,true,false)?;
        assert_eq!(wb.project.layout.comps.len(),2);
        slices[0].clip=slices[1].clip;
        wb.comp_takes(slices,Some(out),true,false)?;
        assert_eq!(wb.project.layout.comps.len(),2);
        wb.dispatch(Command::Undo)?;
        assert_eq!(wb.project.layout.comps.len(),2);
        use crate::studio::arrangement_edit::{Edit,RangeEdit,RangeMode,switch_take};
        let tracks=wb.project.tracks.iter().map(|t|t.id).collect();
        wb.arrange(Edit::Range{edit:RangeEdit{tracks,start:480,end:960,mode:RangeMode::Erase}})?;
        let original=wb.project.layout.comps.clone();
        let layer=wb.project.layout.takes.iter().find(|l|l.clip==original[0].segments[0].clip).unwrap();
        let alternate=wb.project.layout.takes.iter().find(|l|l.source==layer.source && l.batch==layer.batch && l.pass==2).unwrap();
        let (parts,linked)=switch_take(&wb.project,out,out,&original[0].stamp,0,alternate.clip,(Some(100),Some(300)))?;
        assert!(wb.comp_takes(parts.clone(),None,linked,false).is_err());
        let fork=wb.comp_takes(parts,Some(out),linked,true)?;
        assert_ne!(fork,out);
        assert_eq!(&wb.project.layout.comps[..2],original.as_slice());
        assert_eq!(wb.project.layout.comps.len(),4);
        for plan in &wb.project.layout.comps[2..] {
            assert_eq!(plan.group,fork);
            assert!(plan.segments.windows(2).any(|s|s[0].end==480 && s[1].start==960));
        }
        wb.dispatch(Command::Undo)?;
        wb.dispatch(Command::Undo)?;
        wb.save()?;
        drop(wb);
        let mut wb=Workbench::open(path.clone(),true)?;
        assert_eq!(wb.project.layout.comps.len(),2);
        wb.clean_project_assets()?;
        assert!(files.iter().all(|f| path.with_extension("barstride-audio").join(f).exists()));
        drop(wb);
        std::fs::write(path.with_extension("barstride-take.json"), b"{")?;
        assert!(Workbench::open(path, true)?.clean_project_assets().is_err());
        Ok(())
    }

    #[test]
    fn records_and_trims_source_samples() -> Result<()> {
        let _engine = HOSTED_ENGINE_TEST.lock().unwrap_or_else(|error| error.into_inner());
        let temp = tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
        let folder = temp.path();
        let path = folder.join("project.json");
        let mut bench = Workbench::open(path.clone(), true)?;
        let track = bench
            .dispatch(Command::Edit(Change::AddAudioTrack))?
            .unwrap();
        let start = 240;
        bench.start_recording(track, start)?;
        let before = bench.project.revision;
        for _ in 0..300 {
            bench.engine.test_block();
        }
        assert_eq!(bench.project.revision, before);
        assert!(
            bench.transport().tick > 2400.0,
            "{}",
            bench.transport().tick
        );
        let id = bench.stop_recording()?.unwrap();
        assert_eq!(bench.project.revision, before + 1);
        let original = bench.project.audio_clip(id).unwrap().1.clone();
        assert_eq!(original.start, start);
        assert_eq!(original.sample_rate, 48000);
        assert_eq!((original.frames,original.source_frames),(76800,76800));
        let source = path.with_extension("barstride-audio").join(&original.file);
        let wav = std::fs::read(&source)?;
        bench.export_wav(&folder.join("original.wav"))?;

        let (trim_start, trim_end) = (start + 960, start + 2400);
        bench.dispatch(Command::Edit(Change::TrimAudioClip {
            clip: id,
            start: trim_start,
            end: trim_end,
        }))?;
        let trimmed = bench.project.audio_clip(id).unwrap().1.clone();
        assert_eq!(
            (trimmed.start, trimmed.offset, trimmed.frames),
            (trim_start, original.offset + 24000, 36000)
        );
        assert!(std::fs::read(&source)? == wav, "剪裁修改了源 WAV");
        bench.export_wav(&folder.join("trimmed.wav"))?;
        let rendered = std::fs::read(folder.join("trimmed.wav"))?;
        let samples = pcm(&rendered);
        let start_frame = 30000;
        assert_eq!(samples.len(), (start_frame + 36000) * 6);
        assert!(samples[..start_frame * 6].iter().all(|sample| *sample == 0));
        assert!(samples[start_frame * 6..].iter().any(|sample| *sample != 0));
        bench.dispatch(Command::Undo)?;
        assert_eq!(bench.project.audio_clip(id).unwrap().1, &original);
        bench.dispatch(Command::Redo)?;
        drop(bench);

        let mut reopened = Workbench::open(path, true)?;
        assert_eq!(reopened.project.audio_clip(id).unwrap().1, &trimmed);
        reopened.start(f64::from(trimmed.start))?;
        assert!(
            (0..40)
                .map(|_| reopened.engine.test_block())
                .any(|rms| rms > 0.01)
        );
        reopened.stop(None)?;
        reopened.export_wav(&folder.join("reopened.wav"))?;
        assert!(
            samples == pcm(&std::fs::read(folder.join("reopened.wav"))?),
            "重开后导出采样不一致"
        );
        let mut pending = reopened.project.clone();
        pending.set_audio_stretch(id, Some(3.0), 3, None)?;
        reopened.commit(pending, History::New("测试音频拉伸".into()), false)?;
        let revision = reopened.project.revision;
        let cache = reopened.path.with_extension("barstride-stretch-cache");
        let processed = std::fs::read_dir(&cache)?.next().unwrap()?.path();
        let unrelated = cache.join("other.wav");
        std::fs::write(&unrelated, b"unrelated")?;
        let clip = reopened.project.audio_clip(id).unwrap().1;
        reopened.engine.audio_waveform(clip, Some(&reopened.project))?;
        reopened.export_wav(&folder.join("stretched.wav"))?;
        reopened.start(f64::from(trimmed.start))?;
        assert!((0..40).any(|_| reopened.engine.test_block() > 0.01));
        reopened.clean_stretch_cache()?;
        assert!(!processed.exists() && unrelated.is_file() && source.is_file());
        assert_eq!(reopened.playback_revision, None);
        reopened.start(f64::from(trimmed.start))?;
        assert!(processed.is_file());
        assert_eq!(reopened.playback_revision, Some(revision));
        assert_eq!(reopened.project.revision, revision);
        assert!((0..40).any(|_| {
            reopened.engine.pump_messages();
            std::thread::sleep(Duration::from_millis(5));
            reopened.engine.test_block() > 0.01
        }));
        reopened.stop(None)?;
        reopened.export_wav(&folder.join("rebuilt.wav"))?;
        assert_eq!(pcm(&std::fs::read(folder.join("stretched.wav"))?), pcm(&std::fs::read(folder.join("rebuilt.wav"))?));
        Ok(())
    }
}

#[cfg(all(test, barstride_local_verify))]
#[path = "../../fixtures/recovery_tests.rs"]
mod recovery_tests;
