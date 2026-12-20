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
    cancel: &'a AtomicBool,
}
impl Progress<'_> {
    pub fn check(&self) -> Result<()> {
        ensure(!self.cancel.load(Ordering::Relaxed), "已取消长曲分析")
    }
}

struct Task {
    worker: AudioWorker,
    rx: mpsc::Receiver<std::result::Result<Value, String>>,
    source: AudioClip,
    hash: String,
    done: Arc<AtomicUsize>,
    cancelling: bool,
}
#[derive(Default)]
pub(crate) struct AnalysisJob {
    task: Option<Task>,
    last: Value,
    completed: Option<(AudioClip, String)>,
}

impl AnalysisJob {
    pub fn running(&self) -> bool {
        self.task.is_some()
    }
    pub fn status(&self, wb: &Workbench) -> Value {
        match &self.task {
            Some(t) => {
                json!({"state":if t.cancelling{"cancelling"}else{"running"},"clip":t.source.id,
                "blocks":t.source.frames.div_ceil(u64::from(t.source.sample_rate)*30),"done":t.done.load(Ordering::Relaxed)})
            }
            None => {
                if let Some((source, hash)) = &self.completed
                    && (wb
                        .project
                        .audio_clip(source.id)
                        .is_none_or(|(_, c)| c != source)
                        || crate::studio::audio_plan::hash(&wb.project, &source.file).ok()
                            != Some(hash.as_str()))
                {
                    return json!({"state":"stale","clip":source.id});
                }
                self.last.clone()
            }
        }
    }
    pub fn start(&mut self, wb: &Workbench, clip: u32, redo: Option<[u64; 2]>) -> Result<()> {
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
                && source.semitones == 0
                && source.frames <= 1800 * u64::from(source.sample_rate),
            "请选择最长 30 分钟的原始片段",
        )?;
        ensure(
            redo.is_none_or(|[a, b]| a < b && b <= source.frames),
            "重算范围须为片段内相对帧",
        )?;
        let path = wb.path.clone();
        let file = path.with_extension("barstride-audio").join(&source.file);
        let hash = crate::studio::audio_plan::hash(&wb.project, &source.file)?.to_owned();
        let c = source.clone();
        let expected = hash.clone();
        let (tx, rx) = mpsc::channel();
        let done = Arc::new(AtomicUsize::new(0));
        let count = done.clone();
        let worker = AudioWorker::start("长曲转录", move |cancel| {
            let run = || -> Result<Value> {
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
                let result = window.run_blocks(&path, &c, Some(60), Some(&progress))?;
                progress.check()?;
                ensure(
                    !result.id.is_empty()
                        && crate::studio::project_assets::file_digest(&file)?.0 == expected,
                    "素材已变化，请刷新清单后重新分析",
                )?;
                let mut risks = Vec::new();
                for (index, n) in result.notes.iter().enumerate() {
                    let reason = if n.evidence["alternative_voice"].is_number() {
                        "voice"
                    } else if n.evidence["drum_overlap"] == true {
                        "drum_overlap"
                    } else if n.confidence < 0.6 {
                        "confidence"
                    } else {
                        continue;
                    };
                    risks.push(
                        json!({"index":index,"pitch":n.pitch,"start_s":n.start_s,"end_s":n.end_s,
                        "voice":n.evidence["voice"],"confidence":n.confidence,"reason":reason}),
                    );
                    if risks.len() == 64 {
                        break;
                    }
                }
                Ok(
                    json!({"state":"ready","clip":clip,"source_id":result.id,"total":result.notes.len(),
                    "blocks":result.total,"computed":result.computed,"reused":result.reused,"risks":risks}),
                )
            };
            let _ = tx.send(run().map_err(|e| e.to_string()));
        })?;
        self.task = Some(Task {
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
            result.unwrap_or_else(|error| json!({"state":"error","clip":id,"error":error}))
        };
        self.completed = if self.last["state"] == "ready" {
            Some((t.source.clone(), t.hash.clone()))
        } else {
            None
        };
        self.task = None;
    }
}
