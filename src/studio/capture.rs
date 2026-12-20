use super::*;
use std::io::{Read, Write};

// JUCE 在关闭写入器时才回填 RIFF 长度。只救援本批次的 24 位 PCM，原件始终只读。
fn recover_pcm(path: &Path) -> Result<PathBuf> {
    let mut input = std::fs::File::open(path)?;
    let size = input.metadata()?.len();
    ensure(size <= u32::MAX as u64, "录音超出 RIFF 范围，请手动检查")?;
    let mut header = vec![0u8; 12];
    input.read_exact(&mut header)?;
    ensure(
        &header[..4] == b"RIFF" && &header[8..] == b"WAVE",
        "录音头部不完整",
    )?;
    let mut align = 0;
    loop {
        let start = header.len();
        let data = start + 8;
        header.resize(data, 0);
        input.read_exact(&mut header[start..])?;
        let n = u32::from_le_bytes(header[start + 4..data].try_into()?) as usize;
        if &header[start..start + 4] == b"data" {
            ensure(
                align > 0 && n == 0 && size >= data as u64 + align,
                "空录音或未知格式",
            )?;
            let bytes = ((size - data as u64) / align * align) as u32;
            let pad = bytes & 1;
            let len = (data as u32 - 8) + bytes + pad;
            header[4..8].copy_from_slice(&len.to_le_bytes());
            header[start + 4..data].copy_from_slice(&bytes.to_le_bytes());
            let target = path.with_file_name(format!(
                "{}_recovered.wav",
                path.file_stem().unwrap().to_string_lossy()
            ));
            if target.try_exists()? {
                let meta = target.symlink_metadata()?;
                ensure(
                    meta.is_file() && meta.len() == u64::from(len) + 8,
                    "救援副本与原件不符",
                )?;
                return Ok(target);
            }
            let mut copy = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
            copy.write_all(&header)?;
            ensure(
                std::io::copy(&mut input.take(bytes.into()), &mut copy)? == bytes as u64,
                "录音复制不完整",
            )?;
            if pad != 0 {
                copy.write_all(&[0])?;
            }
            copy.as_file().sync_all()?;
            copy.persist_noclobber(&target)?;
            return Ok(target);
        }
        ensure(data + n + 1 <= 65536, "录音头部异常")?;
        header.resize(data + n + n % 2, 0);
        input.read_exact(&mut header[data..])?;
        if &header[start..start + 4] == b"fmt " {
            ensure(
                n >= 16
                    && header[data..data + 2] == [1, 0]
                    && header[data + 14..data + 16] == [24, 0],
                "非 24 位 PCM",
            )?;
            let channels = u16::from_le_bytes(header[data + 2..data + 4].try_into()?);
            ensure(
                matches!(channels, 1 | 2)
                    && header[data + 12..data + 14] == (3 * channels).to_le_bytes(),
                "通道格式无效",
            )?;
            align = u64::from(channels) * 3;
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Capture {
    batch: String,
    tracks: Vec<u32>,
    next_id: u32,
    start: u32,
    duration_ns: Option<u64>,
}

impl Workbench {
    fn check_recording_space(&self, count: usize) -> Result<()> {
        let rate = self
            .engine
            .devices
            .status()
            .and_then(|s| s.active)
            .map_or(48000, |c| c.sample_rate.max(48000));
        // 预留两秒双通道 24 位录音和写入恢复标识所需空间。
        let reserve = 2 * 6 * u64::from(rate) * count.max(1) as u64 + 1024 * 1024;
        let free = crate::studio::render::free_bytes(self.path.parent().ok_or("工程目录不可用")?)?;
        ensure(
            free >= reserve,
            &format!("录音空间不足，至少保留 {reserve} 字节，请释放空间后重试"),
        )
    }

    pub(in crate::studio) fn capture_warning(&mut self) -> Option<String> {
        if self.recording_kind != Some(RecordingKind::Audio)
            || self.space_check.elapsed().as_millis() < 500
        {
            return None;
        }
        self.space_check = std::time::Instant::now();
        let inputs = self.inputs.iter().filter(|i| i.armed).count();
        self.check_recording_space(inputs)
            .err()
            .map(|e| e.to_string())
    }

    pub(in crate::studio) fn measure_loopback(
        &self,
        clips: &[u32],
        tick: u32,
        threshold: f32,
    ) -> Result<serde_json::Value> {
        use serde_json::json;
        let timing = self.project.timing();
        ensure(
            (1..=32).contains(&clips.len())
                && threshold > 0.
                && threshold <= 1.
                && tick < timing.end_tick(),
            "请指定 1–32 个脉冲片段和有效门限",
        )?;
        let mut rows = vec![];
        let mut offsets = vec![];
        let mut rate = None;
        let mut seen = HashSet::new();
        for id in clips {
            let (track, c) = self.project.audio_clip(*id).ok_or("未找到回环片段")?;
            ensure(
                seen.insert(*id)
                    && c.stretch_ticks.is_none()
                    && c.loop_ticks.is_none()
                    && c.semitones == 0
                    && *rate.get_or_insert(c.sample_rate) == c.sample_rate,
                "请选择同采样率且未跟速、循环或移调的独立原音",
            )?;
            let sr = u64::from(c.sample_rate);
            let origin = (c.clock_start(&timing) + timing.frame_units() / 2) / timing.frame_units();
            let expected = i128::from(timing.frame(tick, c.sample_rate)) - origin;
            ensure(
                expected >= 0 && expected < i128::from(c.frames),
                "预期脉冲位置超出录音片段",
            )?;
            let expected = expected as u64;
            let left = expected.saturating_sub(sr / 2);
            let right = c.frames.min(expected + sr / 2 + 1);
            let mut first = [None; 2];
            let mut width = 0;
            let mut pos = left;
            crate::studio::reference_audio::read_audio_frames(
                &self.path.with_extension("barstride-audio").join(&c.file),
                c.offset + left,
                right - left,
                |block, hz, channels| {
                    ensure(
                        hz == c.sample_rate && (width == 0 || width == channels),
                        "素材格式已变化",
                    )?;
                    width = channels;
                    for frame in block.chunks_exact(channels) {
                        for (at, x) in first.iter_mut().zip(frame) {
                            if at.is_none() && x.abs() >= threshold {
                                *at = Some(pos);
                            }
                        }
                        pos += 1;
                    }
                    Ok(())
                },
            )?;
            for (channel, at) in first.into_iter().take(width).enumerate() {
                let delta = at.map(|f| f as i64 - expected as i64);
                if let Some(offset) = delta {
                    offsets.push(offset);
                }
                rows.push(json!({"track":track.id,"clip":id,"channel":channel,"source_frame":at.map(|f|c.offset+f),"delta_frames":delta}));
            }
        }
        let spread = if offsets.len() == rows.len() && !rows.is_empty() {
            Some(offsets.iter().max().unwrap() - offsets.iter().min().unwrap())
        } else {
            None
        };
        Ok(
            json!({"tick":tick,"sample_rate":rate,"threshold":threshold,"spread_frames":spread,"inputs":rows}),
        )
    }

    pub(in crate::studio) fn capture_path(&self) -> PathBuf {
        self.path.with_extension("barstride-capture.json")
    }

    pub(super) fn reserve_capture(
        &self,
        tracks: Vec<u32>,
        start: u32,
        end: Option<u32>,
        looping: bool,
    ) -> Result<()> {
        let path = self.capture_path();
        ensure(!path.try_exists()?, "尚有未收尾的采集记录，请重开工程恢复")?;
        self.check_recording_space(tracks.len())?;
        let timing = self.project.timing();
        let duration_ns = end
            .filter(|_| !looping)
            .map(|t| ((timing.seconds(t) - timing.seconds(start)) * 1e9).round() as u64);
        let capture = Capture {
            batch: self.engine.prepare_capture()?,
            tracks,
            start,
            duration_ns,
            next_id: self.project.next_id,
        };
        write_file(&path, |f| {
            serde_json::to_writer(f, &capture)?;
            Ok(())
        })
    }

    pub(super) fn clear_capture(&self) -> Result<()> {
        match std::fs::remove_file(self.capture_path()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    // 已知异常批次的原件长期保留。只有用户可决定如何处理不完整的 WAV。
    pub(super) fn protect_capture(&self) -> Result<()> {
        let path = self.capture_path();
        if !path.try_exists()? {
            return Ok(());
        }
        let c: Capture = serde_json::from_reader(std::fs::File::open(&path)?)?;
        ensure(
            c.batch.len() == 32 && c.batch.bytes().all(|b| b.is_ascii_hexdigit()),
            "采集标识无效",
        )?;
        let keep = self
            .path
            .with_extension(format!("barstride-protect-{}", c.batch));
        write_file(&keep, |f| {
            serde_json::to_writer(f, &c)?;
            Ok(())
        })?;
        self.clear_capture()
    }

    pub(super) fn protected_recording(&self, file: &str) -> Result<bool> {
        let Some((batch, _)) = file.strip_prefix("take-").and_then(|s| s.split_once('_')) else {
            return Ok(false);
        };
        Ok(self
            .path
            .with_extension(format!("barstride-protect-{batch}"))
            .try_exists()?)
    }

    pub(in crate::studio) fn recover_capture(&mut self) -> Result<()> {
        let path = self.capture_path();
        if !path.try_exists()? {
            return Ok(());
        }
        let c: Capture = serde_json::from_reader(std::fs::File::open(path)?)?;
        ensure(
            c.batch.len() == 32
                && c.batch.bytes().all(|b| b.is_ascii_hexdigit())
                && (1..=32).contains(&c.tracks.len())
                && c.tracks.iter().all(|t| (1..c.next_id).contains(t))
                && c.start < super::super::song::TIMELINE_END
                && c.duration_ns
                    .is_none_or(|n| n > 0 && n <= 172800_000_000_000),
            "采集记录与时间轴不匹配，请保留原件",
        )?;
        let used = self.audio_references()?;
        let mut clips = Vec::new();
        let mut issues = Vec::new();
        let mut retry = false;
        let mut found = HashSet::new();
        let prefix = format!("take-{}_", c.batch);
        if let Some(entries) = read_asset_folder(&self.path.with_extension("barstride-audio"))? {
            for entry in entries {
                let entry = entry?;
                let name = entry.file_name().to_string_lossy().into_owned();
                let Some(rest) = name
                    .strip_prefix(&prefix)
                    .and_then(|s| s.strip_suffix(".wav"))
                else {
                    continue;
                };
                if !managed_audio_entry(&name)
                    || rest.ends_with("_recovered")
                    || !entry.file_type()?.is_file()
                {
                    continue;
                }
                let Some((owner, tail)) = rest.split_once('_') else {
                    continue;
                };
                let Ok(owner) = owner.parse::<u32>() else {
                    continue;
                };
                if !c.tracks.contains(&owner) {
                    continue;
                }
                found.insert(owner);
                if used.contains(&name) {
                    continue;
                }
                let pass = match tail.split_once("_take_") {
                    None => 1,
                    Some((_, n)) => n
                        .parse::<u32>()
                        .ok()
                        .filter(|p| *p > 1)
                        .ok_or("录音遍次无效")?,
                };
                let (name, rate, frames) = match self.engine.read_wav(&entry.path()) {
                    Ok((rate, frames)) => (name, rate, frames),
                    Err(_) => match recover_pcm(&entry.path()).and_then(|p| {
                        Ok((
                            p.file_name().unwrap().to_string_lossy().into_owned(),
                            self.engine.read_wav(&p)?,
                        ))
                    }) {
                        Ok((file, (rate, frames))) => (file, rate, frames),
                        Err(error) => {
                            retry |= error
                                .downcast_ref::<std::io::Error>()
                                .is_some_and(|e| e.kind() != std::io::ErrorKind::UnexpectedEof)
                                || error.is::<tempfile::PersistError>();
                            issues.push(format!("{name} ({error})"));
                            continue;
                        }
                    },
                };
                if used.contains(&name) {
                    continue;
                }
                let mut clip = AudioClip {
                    file: name,
                    sample_rate: rate,
                    start: c.start,
                    source_frames: frames,
                    frames,
                    ..Default::default()
                };
                if let Some(ns) = c.duration_ns {
                    clip.frames = frames
                        .min(((ns as u128 * rate as u128 + 500_000_000) / 1_000_000_000) as u64);
                }
                if clip.frames > 0 {
                    clips.push((owner, pass, clip));
                }
            }
        }
        for id in &c.tracks {
            if !found.contains(id) {
                issues.push(format!("轨道 #{id} 无文件"));
            }
        }
        clips.sort_by_key(|(id, pass, _)| (*id, *pass));
        let count = clips.len();
        if count > 0 {
            self.project.next_id = self.project.next_id.max(c.next_id);
            self.recovery_queue
                .push_back((c.next_id, Some(AudioTake::Group { clips }), None));
            if !self.recording_pending() {
                self.next_recovery();
            }
            self.write_recovery(true)?;
        }
        if retry {
            issues.push("临时读写失败，解除占用或释放磁盘空间后重开可重试".into());
        } else {
            self.protect_capture()?;
        }
        self.sync_error = Some(format!(
            "发现中断录音，可恢复 {count} 段。未拆分的循环按连续原声保留。{}",
            issues.join("、")
        ));
        Ok(())
    }
}
