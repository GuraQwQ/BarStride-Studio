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

const PAGE_SIZE: usize = 64;

// 后台只保留复听所需的字段，快照只携带当前页。index 始终对应原始检测序号。
#[derive(Serialize)]
struct Risk {
    index: usize,
    pitch: u32,
    drums: bool,
    start_s: f64,
    end_s: f64,
    voice: Option<u64>,
    confidence: f32,
    reason: &'static str,
}

type Analysis = (Value, Vec<Risk>);

fn file_stamp(wb: &Workbench, source: &AudioClip) -> Result<(u64, std::time::SystemTime)> {
    let meta = std::fs::metadata(wb.engine.asset_folder.join(&source.file))?;
    Ok((meta.len(), meta.modified()?))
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
                json!({"state":if t.cancelling{"cancelling"}else{"running"},"clip":t.source.id,
                "blocks":t.source.frames.div_ceil(u64::from(t.source.sample_rate)*30),"done":t.done.load(Ordering::Relaxed)})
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
                    return json!({"state":"stale","clip":source.id});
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
        let stamp = file_stamp(wb, &source)?;
        let path = wb.path.clone();
        let file = path.with_extension("barstride-audio").join(&source.file);
        let hash = crate::studio::audio_plan::hash(&wb.project, &source.file)?.to_owned();
        let c = source.clone();
        let expected = hash.clone();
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
                let result = window.run_blocks(&path, &c, Some(60), Some(&progress))?;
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
                    let reason = if n.evidence["alternative_voice"].is_number() {
                        "voice"
                    } else if n.evidence["drum_overlap"] == true {
                        "drum_overlap"
                    } else if n.confidence < 0.6 {
                        "confidence"
                    } else {
                        continue;
                    };
                    risks.push(Risk {
                        index,
                        pitch: n.pitch,
                        drums: n.role == "drums",
                        start_s: n.start_s,
                        end_s: n.end_s,
                        voice: n.evidence["voice"].as_u64(),
                        confidence: n.confidence,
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
