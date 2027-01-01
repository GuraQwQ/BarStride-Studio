use super::*;
use crate::studio::engine::AudioWorker;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc,
};

pub(super) struct Progress<'a> {
    pub done: &'a AtomicUsize,
    pub redo: Option<std::ops::Range<u64>>,
    pub(super) cancel: &'a AtomicBool,
}
impl Progress<'_> {
    pub fn check(&self) -> Result<()> {
        ensure(!self.cancel.load(Ordering::Relaxed), "已取消长曲分析")
    }
}

const PAGE_SIZE: usize = 64;

// 后台只保留复听所需的字段，快照只携带当前页。index 始终对应原始检测序号。
#[derive(Serialize)]
struct Risk {
    index: usize,
    pitch: u32,
    velocity: u32,
    release_s: Option<f64>,
    alternatives: Vec<u32>,
    drums: bool,
    start_s: f64,
    end_s: f64,
    voice: Option<u64>,
    confidence: f32,
    confidence_kind: Option<&'static str>,
    reason: &'static str,
}

type Analysis = (Value, Vec<Risk>);

fn file_stamp(wb: &Workbench, source: &AudioClip) -> Result<(u64, std::time::SystemTime)> {
    let meta = std::fs::metadata(wb.engine.asset_folder.join(&source.file))?;
    Ok((meta.len(), meta.modified()?))
}

// Agent 的单次查询仍按两块续算。停止会话或超时时随 Run 释放工作线程，取消正在执行的模型。
pub(crate) struct QueryJob {
    _worker: AudioWorker,
    rx: mpsc::Receiver<std::result::Result<LongRun, String>>,
    query: Query,
    source: AudioClip,
    stamp: (u64, std::time::SystemTime),
}

impl QueryJob {
    pub(crate) fn start(wb: &Workbench, song: &Song, query: Query) -> Result<Self> {
        query.validate_long()?;
        let window = query.window;
        let source = song.audio_clip(window.clip).ok_or("未找到音频片段")?.1;
        let stamp = file_stamp(wb, source)?;
        let expected = crate::studio::audio_plan::hash(song, &source.file)?.to_owned();
        let file = wb.engine.asset_folder.join(&source.file);
        let path = wb.path.clone();
        let factory = wb.engine.factory_folder.clone();
        let structure = query.focus == Some(Focus::Structure);
        let clip = source.clone();
        let (tx, rx) = mpsc::channel();
        let worker = AudioWorker::start("钢琴转录", move |cancel| {
            let progress = Progress { done: &AtomicUsize::new(0), redo: None, cancel };
            let run = || -> Result<LongRun> {
                let run = window.run_blocks(&path, &clip, Some(2), Some(&progress), Some((&factory, piano_algorithm())))?;
                progress.check()?;
                if !run.id.is_empty() {
                    let mut input = std::fs::File::open(&file)?;
                    let (hash, _) = crate::studio::project_assets::digest_checked(&mut input, || progress.check())?;
                    ensure(hash == expected, "素材已变化，请刷新清单后重新分析")?;
                    if structure {
                        super::structure::describe(&path, &clip, &run, Some(&progress))?;
                    }
                }
                Ok(run)
            };
            let _ = tx.send(run().map_err(|e| e.to_string()));
        })?;
        Ok(Self { _worker: worker, rx, query, source: source.clone(), stamp })
    }

    pub(crate) fn poll(&self, wb: &Workbench, song: &Song) -> Option<Result<Value>> {
        let run = match self.rx.try_recv() {
            Ok(Ok(run)) => run,
            Ok(Err(error)) => return Some(Err(error.into())),
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => return Some(Err("钢琴转录线程已中断".into())),
        };
        if song.audio_clip(self.source.id).is_none_or(|(_, clip)| *clip != self.source)
            || file_stamp(wb, &self.source).ok() != Some(self.stamp)
        {
            return Some(Err(crate::studio::tool_contract::fault(
                "STALE_CONTEXT", "snapshot", "转录期间音频已变化，请重新分析",
            )));
        }
        Some(self.query.long_result(wb, song, &self.source, run))
    }
}

struct Task {
    stamp: (u64, std::time::SystemTime),
    worker: AudioWorker,
    rx: mpsc::Receiver<std::result::Result<Analysis, String>>,
    source: AudioClip,
    hash: String,
    done: Arc<AtomicUsize>,
    cancelling: bool,
}
#[derive(Default)]
pub(crate) struct AnalysisJob {
    task: Option<Task>,
    piano: bool,
    last: Value,
    completed: Option<(AudioClip, String, (u64, std::time::SystemTime))>,
    risks: Vec<Risk>,
}

impl AnalysisJob {
    pub fn running(&self) -> bool {
        self.task.is_some()
    }
    pub fn status(&self, wb: &Workbench) -> Value {
        match &self.task {
            Some(t) => {
                json!({"state":if t.cancelling{"cancelling"}else{"running"},"clip":t.source.id,"piano":self.piano,
                "blocks":t.source.frames.div_ceil(u64::from(t.source.sample_rate)*if self.piano { piano::STEP } else { 30 }),"done":t.done.load(Ordering::Relaxed)})
            }
            None => {
                if let Some((source, hash, stamp)) = &self.completed
                    && (wb
                        .project
                        .audio_clip(source.id)
                        .is_none_or(|(_, c)| c != source)
                        || crate::studio::audio_plan::hash(&wb.project, &source.file).ok()
                            != Some(hash.as_str())
                        || file_stamp(wb, source).ok() != Some(*stamp))
                {
                    return json!({"state":"stale","clip":source.id,"piano":self.piano});
                }
                self.last.clone()
            }
        }
    }
    fn select_page(&mut self, offset: usize) {
        let total = self.risks.len();
        let end = (offset + PAGE_SIZE).min(total);
        self.last["risk_count"] = json!(total);
        self.last["risk_offset"] = json!(offset);
        self.last["previous_offset"] =
            json!((offset > 0).then(|| offset.saturating_sub(PAGE_SIZE)));
        self.last["next_offset"] = json!((end < total).then_some(end));
        self.last["risks"] = json!(&self.risks[offset..end]);
    }
    pub fn check(&self, wb: &Workbench, clip: u32, source_id: &str) -> Result<()> {
        ensure(
            self.status(wb)["state"] == "ready"
                && self.last["clip"] == clip
                && self.last["source_id"] == source_id,
            "长曲分析结果已变化，请刷新后重试",
        )
    }
    pub fn page(
        &mut self,
        wb: &Workbench,
        clip: u32,
        source_id: &str,
        offset: usize,
    ) -> Result<()> {
        self.check(wb, clip, source_id)?;
        ensure(
            offset == 0 || offset < self.risks.len(),
            "疑点页超出分析范围",
        )?;
        self.select_page(offset);
        Ok(())
    }
    pub fn start(&mut self, wb: &Workbench, clip: u32, redo: Option<[u64; 2]>, piano: bool) -> Result<()> {
        ensure(!self.running(), "已有长曲任务")?;
        let source = wb
            .project
            .audio_clip(clip)
            .ok_or("未找到音频片段")?
            .1
            .clone();
        ensure(
            source.stretch_ticks.is_none()
                && source.loop_ticks.is_none()
                && source.unprocessed()
                && source.frames <= 1800 * u64::from(source.sample_rate),
            "请选择最长 30 分钟的原始片段",
        )?;
        ensure(
            redo.is_none_or(|[a, b]| a < b && b <= source.frames),
            "重算范围须为片段内相对帧",
        )?;
        let stamp = file_stamp(wb, &source)?;
        let path = wb.path.clone();
        let file = path.with_extension("barstride-audio").join(&source.file);
        let hash = crate::studio::audio_plan::hash(&wb.project, &source.file)?.to_owned();
        let c = source.clone();
        let expected = hash.clone();
        let factory = piano.then(|| wb.engine.factory_folder.clone());
        let (tx, rx) = mpsc::channel();
        let done = Arc::new(AtomicUsize::new(0));
        let count = done.clone();
        let worker = AudioWorker::start("长曲转录", move |cancel| {
            let run = || -> Result<Analysis> {
                let progress = Progress {
                    done: &count,
                    redo: redo.map(|[a, b]| a..b),
                    cancel,
                };
                let window = Window {
                    clip,
                    start_s: None,
                    end_s: None,
                };
                let result = window.run_blocks(&path, &c, Some(70), Some(&progress), factory.as_deref().map(|path| (path, piano_algorithm())))?;
                progress.check()?;
                ensure(
                    !result.id.is_empty()
                        && crate::studio::project_assets::file_digest(&file)?.0 == expected,
                    "素材已变化，请刷新清单后重新分析",
                )?;
                let segments = super::structure::describe(&path,&c,&result,Some(&progress))?;
                progress.check()?;
                let mut risks = Vec::new();
                for (index, n) in result.notes.iter().enumerate() {
                    let Some(reason) = n.review_reason() else { continue; };
                    risks.push(Risk {
                        index,
                        pitch: n.pitch,
                        velocity: n.velocity,
                        release_s: n.release(),
                        alternatives: n.alternatives.clone(),
                        drums: n.role == "drums",
                        start_s: n.start_s,
                        end_s: n.end_s,
                        voice: n.evidence["voice"].as_u64(),
                        confidence: n.confidence,
                        confidence_kind: (n.evidence["confidence_kind"] == "decoded_event").then_some("decoded_event"),
                        reason,
                    });
                }
                Ok((
                    json!({"state":"ready","clip":clip,"source_id":result.id,"total":result.notes.len(),"segments":segments,
                    "blocks":result.total,"computed":result.computed,"reused":result.reused}),
                    risks,
                ))
            };
            let _ = tx.send(run().map_err(|e| e.to_string()));
        })?;
        self.piano = piano;
        self.risks = Vec::new();
        self.task = Some(Task {
            stamp,
            worker,
            rx,
            source,
            hash,
            done,
            cancelling: false,
        });
        Ok(())
    }
    pub fn cancel(&mut self) {
        if let Some(t) = &mut self.task {
            t.cancelling = true;
            t.worker.cancel();
        }
    }
    pub fn poll(&mut self, wb: &Workbench) {
        let Some(t) = &self.task else { return };
        let result = match t.rx.try_recv() {
            Ok(v) => v,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("长曲分析线程已中断".into()),
        };
        let id = t.source.id;
        self.last = if t.cancelling {
            json!({"state":"cancelled","clip":id,"done":t.done.load(Ordering::Relaxed)})
        } else if wb
            .project
            .audio_clip(id)
            .is_none_or(|(_, c)| *c != t.source)
        {
            json!({"state":"stale","clip":id})
        } else {
            match result {
                Ok((summary, risks)) => {
                    self.risks = risks;
                    summary
                }
                Err(error) => json!({"state":"error","clip":id,"error":error}),
            }
        };
        self.last["piano"] = json!(self.piano);
        self.completed = if self.last["state"] == "ready" {
            let identity = (t.source.clone(), t.hash.clone(), t.stamp);
            self.select_page(0);
            Some(identity)
        } else {
            None
        };
        self.task = None;
    }
}

#[cfg(all(test, barstride_local_verify))]
#[test]
fn agent_piano_query_resumes_and_rejects_stale_results() -> Result<()> {
    use crate::studio::{agent_tools::Sandbox, analysis, project_assets::AssetScan, workbench::HOSTED_ENGINE_TEST};
    use std::time::{Duration, Instant};

    let _engine = HOSTED_ENGINE_TEST.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
    let mut wb = Workbench::open(dir.path().join("query.bar"), true)?;
    let track = wb.project.apply(Change::AddAudioTrack)?.unwrap();
    let file = "import-abcdefghijkl.wav";
    std::fs::create_dir_all(&wb.engine.asset_folder)?;
    // 静音走相同的分块和落盘路径，无需本机安装钢琴模型。
    let frames = 53 * 8000;
    let mut wav = analysis::wave_header(frames, 8000, 1, true);
    wav.resize(44 + frames * 2, 0);
    let path = wb.engine.asset_folder.join(file);
    std::fs::write(&path, &wav)?;
    let clip = wb.project.apply(Change::AddAudioClip { track, clip: AudioClip {
        file: file.into(), frames: frames as u64, source_frames: frames as u64, sample_rate: 8000,
        ..Default::default()
    }})?.unwrap();
    AssetScan::new(&wb.engine, &wb.path).update(&mut wb.project, true);
    let args = json!({"clip":clip,"backend":"piano_long","focus":"notes"});
    let query = |wb: &Workbench| -> Result<Value> {
        let mut sandbox = Sandbox::new(&wb.project, None, None, vec![], None);
        sandbox.count_call()?;
        let job = sandbox.start_transcription(wb, args.clone())?;
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(result) = sandbox.poll_transcription(wb, &job) {
                return result;
            }
            ensure(Instant::now() < deadline, "后台转录超时")?;
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let first = query(&wb)?;
    assert!(first["complete"] == false && first["computed"] == 2);
    assert_eq!(first["tool_calls_left"], crate::studio::tool_contract::TOOL_CALLS - 1);
    let next = query(&wb)?;
    assert!(next["complete"] == true && next["computed"] == 1 && next["reused"] == 2);
    assert!(next["source"]["source_id"].as_str().unwrap().starts_with("piano-"));
    let input = wb.project.audio_clip(clip).unwrap().1;
    let media = Window { clip, start_s: None, end_s: None }
        .run_blocks(&wb.path, input, None, None, Some((&wb.engine.factory_folder, piano_algorithm())))?;
    let analysis = if super::piano_algorithm() == super::TRANSKUN { super::TRANSKUN_ANALYSIS } else { super::PIANO_ANALYSIS };
    assert_eq!(next["source"]["source_id"], format!("{}{}", media.id, analysis));
    let mut sandbox = Sandbox::new(&wb.project, None, None, vec![], None);
    let job = sandbox.start_transcription(&wb, args.clone())?;
    wb.project.revision += 1;
    assert!(sandbox.poll_transcription(&wb, &job).unwrap().is_err());
    drop(job);
    wav.push(0);
    std::fs::write(path, wav)?;
    assert!(query(&wb).unwrap_err().to_string().contains("素材已变化"));
    Ok(())
}
