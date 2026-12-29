//! 队列只在明确继续后写出。用每项已发布清单认领中断前最后一次提交。
use super::*;
use sha2::{Digest, Sha256};
use std::hash::{BuildHasher, RandomState};
use std::io::Write;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Recovery {
    pub(super) id: String,
    nonce: String,
    source_id: String,
    revision: u32,
    candidate_version: Option<String>,
    transcription_solo: bool,
    entries: Vec<QueueEntry>,
    destinations: Vec<PathBuf>,
    receipts: Vec<String>,
    staging: Option<(usize, String, Vec<String>)>,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

fn journal(wb: &Workbench) -> PathBuf {
    wb.path.with_added_extension("render-queue.json")
}

fn sha(value: &impl Serialize) -> Result<String> {
    Ok(crate::studio::project_assets::hex(&Sha256::digest(
        serde_json::to_vec(value)?,
    )))
}

fn recover_publication(id: &str, index: usize, path: &Path) -> Result<()> {
    let record = Publication::journal(path);
    let meta = fs::symlink_metadata(&record)?;
    ensure(
        meta.is_file() && meta.len() <= 4096,
        "导出写入记录异常，请检查目标",
    )?;
    let pending: Publication = serde_json::from_reader(fs::File::open(record)?)?;
    ensure(
        pending.previous.is_none()
            && pending
                .queue
                .as_ref()
                .is_some_and(|(q, i)| q == id && *i == index),
        "已有其他写入记录，请先核对输出",
    )?;
    let manifest = manifest_path(path, false);
    if manifest.try_exists()? {
        let doc = crate::studio::delivery::read_manifest(&manifest)?;
        ensure(
            doc["queue_id"] == id && doc["queue_index"] == index,
            "清单不属于本次队列",
        )?;
    }
    pending.finish_recovery(path)
}

// 同一批只登记一次每份实际输入，覆盖分轨、发送、侧链、独听与解冻的渲染投影。
fn queue_inputs(
    wb: &Workbench,
    song: &Song,
    entries: &[QueueEntry],
    solo: bool,
) -> Result<Vec<PathBuf>> {
    let assets = wb.path.with_extension("barstride-audio");
    let mut files = std::collections::BTreeSet::new();
    if entries.iter().any(|entry| entry.spec.include_master) {
        files.extend(song.master_vst3_slots().map(|(_, p, _)| PathBuf::from(p)));
    }
    let mut include = |projection: &Song| {
        files.extend(
            projection
                .render_asset_paths()
                .into_keys()
                .map(|file| assets.join(file)),
        );
        let routing = projection.routing();
        let mut active = routing.outputs;
        active.extend(routing.triggers);
        active.extend(routing.sends.into_iter().map(|(from, _)| from));
        for track in &projection.tracks {
            if active.contains(&track.id) && track.frozen.is_none() {
                if let Some(entry) =
                    crate::studio::instrument::track_profile(track).and_then(|p| p.sfz)
                    && let Some(folder) =
                        crate::studio::instrument::factory_path(&wb.engine.factory_folder, entry)
                            .parent()
                {
                    files.insert(folder.to_owned());
                }
                files.extend(track.vst3_slots().map(|(_, path, _)| PathBuf::from(path)));
            }
        }
    };
    let mut seen = HashSet::new();
    for e in entries {
        let thaw =
            e.spec.options(song)?.tail_ms != 0 && song.tracks.iter().any(|t| t.frozen.is_some());
        let base = seen.insert((thaw, None));
        if !base && !e.stems {
            continue;
        }
        let mut source = song.clone();
        if solo {
            let tracks = source
                .tracks
                .iter()
                .filter(|t| t.id >= wb.project.next_id)
                .map(|t| t.id)
                .collect();
            Workbench::isolate_tracks(&mut source, &tracks);
        }
        if thaw {
            for t in &mut source.tracks {
                t.frozen = None;
            }
        }
        if base {
            include(&source);
        }
        if e.stems {
            for &tap in &e.spec.stems {
                for t in source.tracks.iter().filter(|t| e.spec.includes(t, tap)) {
                    if seen.insert((thaw, Some((t.id, tap)))) {
                        include(&stem_song(&source, t.id, tap));
                    }
                }
            }
        }
    }
    Ok(files.into_iter().collect())
}

pub(super) const OWNER: &str = ".barstride-queue-owner";

fn staged_output(file: &str, outputs: &[String]) -> bool {
    if file == "manifest.json" || outputs.iter().any(|f| f == file) {
        return true;
    }
    // JUCE 在目标名中插入 _temp 和十六进制随机数，完成后再改名。
    let Some((stem, ext)) = file.rsplit_once('.') else {
        return false;
    };
    let Some((base, suffix)) = stem.rsplit_once("_temp") else {
        return false;
    };
    (1..=8).contains(&suffix.len())
        && suffix.bytes().all(|c| c.is_ascii_hexdigit())
        && outputs.iter().any(|name| {
            name.rsplit_once('.')
                .is_some_and(|(s, e)| s == base && e.eq_ignore_ascii_case(ext))
        })
}

#[test]
fn only_reclaims_files_of_the_recorded_job() {
    let files = vec!["MIX.WAV".to_owned()];
    assert!(staged_output("MIX.WAV", &files));
    assert!(staged_output("MIX_tempb1e0e5c1.wav", &files));
    assert!(!staged_output("backup.wav", &files));
    assert!(!staged_output("MIX_tempbackup.wav", &files));
}

impl Recovery {
    // 只清理本项已登记且有同批标记的暂存，不沿链接递归，不清理任何最终导出。
    fn clean_staging(&self) -> Result<()> {
        let Some((index, name, outputs)) = &self.staging else {
            return Ok(());
        };
        let Some(target) = self.destinations.get(*index) else {
            return Ok(());
        };
        let Some(parent) = target.parent() else {
            return Ok(());
        };
        if !name.starts_with(".barstride-export-")
            || name.contains(['/', '\\', ':'])
            || !parent.is_dir()
            || parent.canonicalize()? != parent
        {
            return Ok(());
        }
        let dir = parent.join(name);
        if !dir.try_exists()? || !fs::symlink_metadata(&dir)?.is_dir() {
            return Ok(());
        }
        let marker = dir.join(OWNER);
        if !marker.try_exists()?
            || !fs::symlink_metadata(&marker)?.is_file()
            || fs::metadata(&marker)?.len() != 64
            || fs::read_to_string(&marker)? != sha(&(&self.id, index, name, outputs))?
        {
            return Ok(());
        }
        let mut files = Vec::new();
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            if path == marker {
                continue;
            }
            let Some(file) = path.file_name().and_then(|s| s.to_str()) else {
                return Ok(());
            };
            if !entry.file_type()?.is_file() || !staged_output(file, outputs) {
                return Ok(());
            }
            files.push(path);
        }
        for file in files {
            fs::remove_file(file)?;
        }
        fs::remove_file(marker)?;
        fs::remove_dir(dir)?;
        Ok(())
    }

    fn identity(&self) -> Result<String> {
        sha(&(
            &self.nonce,
            &self.source_id,
            self.revision,
            &self.candidate_version,
            self.transcription_solo,
            &self.entries,
            &self.destinations,
        ))
    }

    pub(in crate::studio) fn load(wb: &Workbench) -> Option<Self> {
        let path = journal(wb);
        let read = || -> Result<Option<Self>> {
            if !path.try_exists()? {
                return Ok(None);
            }
            let meta = fs::symlink_metadata(&path)?;
            ensure(
                meta.is_file() && meta.len() <= 4 * 1024 * 1024,
                "队列记录无效或超过 4 MiB",
            )?;
            let queue: Self = serde_json::from_reader(fs::File::open(&path)?)?;
            ensure(
                (1..=32).contains(&queue.entries.len())
                    && queue.entries.len() == queue.destinations.len()
                    && queue.receipts.len() <= queue.entries.len()
                    && queue.id == queue.identity()?,
                "队列记录校验失败",
            )?;
            Ok(Some(queue))
        };
        read().unwrap_or_else(|e| {
            Some(Self {
                error: Some(e.to_string()),
                ..Self::default()
            })
        })
    }

    fn save(&self, wb: &Workbench) -> Result<()> {
        let bytes = serde_json::to_vec(self)?;
        ensure(
            bytes.len() <= 4 * 1024 * 1024,
            "队列记录过大，请缩短路径或减少项目",
        )?;
        crate::project::write_file(&journal(wb), |f| Ok(f.write_all(&bytes)?))
    }

    fn check_published(&self, index: usize) -> Result<String> {
        use crate::studio::{delivery, project_assets::file_digest};
        let entry = &self.entries[index];
        let path = &entry.path;
        let doc = delivery::read_manifest(&manifest_path(path, entry.stems))?;
        let hash = doc["manifest_sha256"].as_str().ok_or("缺少清单摘要")?;
        ensure(
            doc["queue_id"] == self.id
                && doc["queue_index"] == index
                && self.receipts.get(index).is_none_or(|h| h == hash),
            "已完成文件不属于本次队列或清单已变化",
        )?;
        if entry.stems {
            ensure(
                fs::symlink_metadata(path)?.is_dir()
                    && !path.join("collection.json").try_exists()?
                    && delivery::verify(path)?["complete"] == true,
                "已完成的分轨内容已变化",
            )?;
        } else {
            let (digest, bytes) = file_digest(path)?;
            let mix = &doc["files"][0];
            ensure(
                mix["sha256"] == digest
                    && mix["bytes"] == bytes
                    && mix["file"].as_str() == path.file_name().and_then(|s| s.to_str()),
                "已完成的音频内容已变化",
            )?;
        }
        Ok(hash.to_owned())
    }
}

impl StudioSession {
    pub(in crate::studio) fn begin_queue(
        &mut self,
        revision: u32,
        review_id: Option<String>,
        entries: Vec<QueueEntry>,
    ) -> Result<()> {
        ensure(
            self.queue_recovery.is_none() && !journal(&self.workbench).try_exists()?,
            "已有未完成队列，请继续或放弃后再新建",
        )?;
        let nonce = format!("{:016x}", RandomState::new().hash_one(()));
        self.launch_queue(
            Recovery {
                revision,
                entries,
                nonce,
                ..Default::default()
            },
            review_id,
            false,
        )
    }

    pub(in crate::studio) fn recover_queue(
        &mut self,
        id: &str,
        review_id: Option<String>,
        discard: bool,
    ) -> Result<()> {
        ensure(
            !self.export_job.as_ref().is_some_and(|job| job.running),
            "请先结束当前导出",
        )?;
        let recovery = Recovery::load(&self.workbench).ok_or("没有可恢复的队列")?;
        ensure(
            recovery.id == id && self.queue_recovery.as_ref().is_some_and(|r| r.id == id),
            "队列状态已改变，请重新打开工程核对",
        )?;
        if discard {
            recovery.clean_staging()?;
            let index = recovery.receipts.len();
            if let Some(entry) = recovery.entries.get(index)
                && !entry.stems
                && Publication::journal(&entry.path).try_exists()?
                && let (Some(dir), Some(name)) = (entry.path.parent(), entry.path.file_name())
                && dir.canonicalize()?.join(name) == recovery.destinations[index]
            {
                recover_publication(id, index, &entry.path)?;
            }
            fs::remove_file(journal(&self.workbench))?;
            self.queue_recovery = None;
            if self
                .export_job
                .as_ref()
                .and_then(|job| job.queue.as_ref())
                .is_some_and(|q| q.plan.id == id)
            {
                self.export_job = None;
            }
            return Ok(());
        }
        ensure(recovery.error.is_none(), "队列记录损坏，不能继续")?;
        self.launch_queue(recovery, review_id, true)
    }

    fn launch_queue(
        &mut self,
        mut plan: Recovery,
        review_id: Option<String>,
        resume: bool,
    ) -> Result<()> {
        ensure((1..=32).contains(&plan.entries.len()), "单队列支持 1–32 项")?;
        ensure(
            !self.export_job.as_ref().is_some_and(|job| job.running)
                && !self.workbench.recording_pending()
                && !self.separation.running()
                && !self.workbench.stretch_processing(),
            "请等待当前音频任务完成",
        )?;
        self.persist_windows()?;
        let wb = &self.workbench;
        ensure(
            plan.revision == wb.project.revision,
            "工程修订已变化，请重新建立队列",
        )?;
        let preview = if let Some(id) = &review_id {
            wb.check_review(Some(id))?;
            let candidate = wb.candidate.as_ref().ok_or("没有待审候选")?;
            ensure(
                candidate.groups.iter().any(|g| g.enabled),
                "请先启用候选改动",
            )?;
            wb.check_candidate_sources(candidate)?;
            Some(wb.candidate_preview(candidate)?)
        } else {
            None
        };
        let source = preview.as_ref().unwrap_or(&wb.project);
        let transcription_solo = review_id.is_some() && wb.transcription_solo();
        let candidate_version = if preview.is_some() {
            wb.candidate_version_id()?
        } else {
            None
        };
        ensure(
            !transcription_solo || !plan.entries.iter().any(|entry| entry.stems),
            "请先退出复刻独听，再生成整套待审分轨",
        )?;
        let files = queue_inputs(wb, source, &plan.entries, transcription_solo)?;
        let stamp = crate::studio::workbench::MixJob::inputs_stamp(&files)?;
        let source_id = sha(&(
            source,
            &stamp,
            preview.as_ref().and(wb.candidate_thread.as_ref()),
        ))?;
        if resume {
            ensure(
                plan.source_id == source_id
                    && plan.candidate_version == candidate_version
                    && plan.transcription_solo == transcription_solo,
                "工程、素材、候选或复刻独听已变化，请恢复原版后再继续",
            )?;
        }
        let mut paths = HashSet::new();
        let mut completed = vec![];
        for index in 0..plan.entries.len() {
            let entry = &mut plan.entries[index];
            let path = &entry.path;
            let parent = path.parent().ok_or("需要输出目录")?;
            ensure(
                path.is_absolute() && parent.is_dir(),
                "请填写已有本地目录内的绝对路径",
            )?;
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or("无效输出名称")?;
            ensure(
                !name.ends_with([' ', '.']) && !name.contains([':', '*', '?', '"', '<', '>', '|']),
                "文件名含无效字符",
            )?;
            let canonical = parent.canonicalize()?.join(name);
            if resume {
                ensure(
                    canonical == plan.destinations[index],
                    "输出目录指向已变化，请重新排队",
                )?;
            } else {
                plan.destinations.push(canonical.clone());
            }
            ensure(
                paths.insert(canonical.to_string_lossy().to_lowercase()),
                "队列路径重复",
            )?;
            if entry.stems {
                ensure(
                    entry
                        .spec
                        .stems
                        .iter()
                        .any(|tap| source.tracks.iter().any(|t| stem_track(t, *tap))),
                    "缺少可导出的分轨",
                )?;
            } else {
                let extension = path
                    .extension()
                    .and_then(|v| v.to_str())
                    .unwrap_or_default();
                let format = entry.spec.format.unwrap_or_else(|| {
                    if extension.eq_ignore_ascii_case("flac") {
                        AudioFormat::Flac
                    } else {
                        AudioFormat::Wav
                    }
                });
                ensure(
                    extension.eq_ignore_ascii_case(format.extension()),
                    "输出扩展名和格式不一致",
                )?;
                entry.spec.format = Some(format);
                ensure(
                    paths.insert(
                        manifest_path(&canonical, false)
                            .to_string_lossy()
                            .to_lowercase(),
                    ),
                    "清单路径重复",
                )?;
            }
            entry.spec.check_tracks(source, entry.stems)?;
            entry
                .spec
                .check_range(source)
                .map_err(|e| format!("{} · {e}", path.display()))?;
            if resume
                && index == plan.receipts.len()
                && !entry.stems
                && Publication::journal(path).try_exists()?
            {
                recover_publication(&plan.id, index, path)?;
            }
            if resume
                && (index < plan.receipts.len() || index == completed.len() && path.try_exists()?)
            {
                completed.push(path.clone());
                let hash = plan
                    .check_published(index)
                    .map_err(|e| format!("队列第 {} 项：{e}", index + 1))?;
                if index == plan.receipts.len() {
                    plan.receipts.push(hash);
                }
            } else {
                ensure(
                    !path.try_exists()?
                        && (entry.stems
                            || !manifest_path(path, false).try_exists()?
                                && !Publication::journal(path).try_exists()?),
                    "输出、清单或写入记录已存在",
                )?;
            }
        }
        if !resume {
            plan.source_id = source_id;
            plan.candidate_version = candidate_version;
            plan.transcription_solo = transcription_solo;
            plan.id = plan.identity()?;
        }
        if resume {
            plan.clean_staging()?;
        }
        if completed.len() == plan.entries.len() {
            fs::remove_file(journal(wb))?;
            self.queue_recovery = None;
            self.export_job = None;
            return Ok(());
        }
        plan.save(wb)?;
        let mut queue = Queue {
            total: plan.entries.len(),
            completed,
            failed: None,
            paused: false,
            revision: plan.revision,
            review_id,
            transcription_solo,
            plan,
            inputs: (files, stamp),
        };
        if let Err(e) = self.run_entry(&mut queue) {
            self.queue_recovery = Some(queue.plan);
            return Err(e);
        }
        self.queue_recovery = None;
        self.export_job.as_mut().expect("已开始导出").queue = Some(queue);
        Ok(())
    }

    fn run_entry(&mut self, queue: &mut Queue) -> Result<()> {
        self.persist_windows()?;
        ensure(
            queue.revision == self.workbench.project.revision,
            "工程变化，后续导出已停止",
        )?;
        let index = queue.completed.len();
        let entry = queue.plan.entries[index].clone();
        ensure(
            entry
                .path
                .parent()
                .ok_or("输出位置无效")?
                .canonicalize()?
                .join(entry.path.file_name().ok_or("输出位置无效")?)
                == queue.plan.destinations[index],
            "输出目录指向已变化，请重新排队",
        )?;
        if let Some(id) = &queue.review_id {
            ensure(
                queue.transcription_solo == self.workbench.transcription_solo(),
                "复刻独听状态已改变，后续导出已停止",
            )?;
            self.preview_candidate_file(
                entry.path,
                entry.spec,
                queue.revision,
                id.clone(),
                entry.stems,
            )
        } else {
            self.begin_render(entry.path, entry.spec, entry.stems, false, false)
        }?;
        let job = self.export_job.as_mut().expect("已启动队列任务");
        let record = (|| -> Result<()> {
            let dir = job.pending.as_ref().ok_or("导出暂存不可用")?.staged.path();
            let name = dir
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or("暂存名称无效")?;
            let mut marker = fs::File::create_new(dir.join(OWNER))?;
            let outputs: Vec<_> = job.files.iter().map(|f| f.file.clone()).collect();
            marker.write_all(sha(&(&queue.plan.id, index, name, &outputs))?.as_bytes())?;
            marker.sync_all()?;
            queue.plan.staging = Some((index, name.to_owned(), outputs));
            queue.plan.save(&self.workbench)
        })();
        if let Err(error) = record {
            job.abort(&self.workbench.engine, error.to_string());
            return Err(error);
        }
        Ok(())
    }

    pub(in crate::studio) fn poll_render(&mut self) {
        if let Some(job) = self.export_job.as_mut().filter(|j| j.running)
            && let Err(error) = job
                .step(&self.workbench)
                .and_then(|_| job.finish_bounce(&mut self.workbench))
        {
            job.abort(&self.workbench.engine, error.to_string());
        }
        let Some(job) = self.export_job.as_mut().filter(|job| !job.running) else {
            return;
        };
        let Some(mut queue) = job.queue.take() else {
            return;
        };
        if queue.paused || queue.failed.is_some() || queue.completed.len() == queue.total {
            job.queue = Some(queue);
            return;
        }
        let mut path = job.path.clone();
        let progress = (|| -> Result<()> {
            if let Some(error) = job.error.as_ref() {
                return Err(error.clone().into());
            }
            queue.completed.push(path.clone());
            if queue.completed.len() == queue.total {
                fs::remove_file(journal(&self.workbench))?;
                return Ok(());
            }
            let doc = crate::studio::delivery::read_manifest(
                job.manifest.as_ref().ok_or("缺少导出清单")?,
            )?;
            queue.plan.receipts.push(
                doc["manifest_sha256"]
                    .as_str()
                    .ok_or("缺少清单摘要")?
                    .to_owned(),
            );
            path = queue.plan.entries[queue.completed.len()].path.clone();
            queue.plan.save(&self.workbench)?;
            Ok(())
        })();
        let result = progress.and_then(|_| {
            if queue.completed.len() < queue.total {
                self.run_entry(&mut queue)
            } else {
                Ok(())
            }
        });
        if let Err(e) = result {
            queue.failed = Some(path);
            self.queue_recovery = Some(queue.plan.clone());
            if let Some(job) = &mut self.export_job {
                job.error = Some(e.to_string());
            }
        }
        if let Some(job) = &mut self.export_job {
            job.queue = Some(queue);
        }
    }

    pub(in crate::studio) fn stop_queue(&mut self, pause: bool) -> Result<()> {
        let active = self
            .export_job
            .as_ref()
            .is_some_and(|j| j.running && j.queue.is_some());
        ensure(!pause || active, "没有运行中的队列")?;
        self.cancel_render();
        if active {
            self.poll_render();
            if pause {
                if let Some(job) = &mut self.export_job {
                    job.error = Some("队列已暂停，可继续未完成项".into());
                    if let Some(queue) = job.queue.as_mut() {
                        queue.paused = true;
                        queue.failed = None;
                    }
                }
            } else {
                fs::remove_file(journal(&self.workbench))?;
                self.queue_recovery = None;
            }
        }
        Ok(())
    }
}
