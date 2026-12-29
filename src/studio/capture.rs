use super::*;
use std::io::{Read, Write};

// JUCE 在关闭写入器时才回填 RIFF 长度。只救援本批次的 24 位 PCM，原件始终只读。
pub(super) fn recover_pcm(path: &Path) -> Result<PathBuf> {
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
                let mut prior = std::fs::File::open(&target)?;
                let mut expected = header.as_slice().chain(input.take(bytes.into()));
                let mut source = [0u8; 16384];
                let mut saved = [0u8; 16384];
                loop {
                    let n = expected.read(&mut source)?;
                    if n == 0 { break; }
                    prior.read_exact(&mut saved[..n])?;
                    ensure(saved[..n] == source[..n], "救援副本与原件内容不符")?;
                }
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
    // 记录开始时的精确工程时钟，重开时工程可能尚未保存最近的变速。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bounds: Option<[u64; 2]>,
}

impl Capture {
    fn restore_ranges(&self, clips: &mut Vec<(u32, u32, AudioClip)>, unit: i128) -> Result<()> {
        clips.sort_by_key(|(id, pass, _)| (*id, *pass));
        let Some([start, end]) = self.bounds else {
            // 没有工程时钟的采集标识只记录了补录长度。
            if let Some(ns) = self.duration_ns {
                for (_, _, clip) in clips {
                    let frames = (u128::from(ns) * u128::from(clip.sample_rate) + 500_000_000) / 1_000_000_000;
                    clip.frames = clip.frames.min(frames as u64);
                }
            }
            return Ok(());
        };
        let (start, end) = (i128::from(start), i128::from(end));
        ensure(start < end && end <= unit * 172800, "采集范围无效，请保留原件")?;
        let frame = |clock: i128, rate: u32| ((clock * i128::from(rate) + unit / 2) / unit) as u64;
        if self.duration_ns.is_some() {
            for (_, _, clip) in clips {
                let rate = clip.sample_rate;
                clip.frames = clip.frames.min(frame(end, rate) - frame(start, rate));
            }
            return Ok(());
        }
        ensure(end - start >= unit * 2, "循环录音范围无效，请保留原件")?;
        // Tracktion 先用两个双精度时间点相减，再换算帧。半帧边界需与已分卷的其他轨完全一致。
        let seconds = |clock: i128| (clock / 600) as f64 / (unit / 600) as f64;
        let period = seconds(end) - seconds(start);
        let boundary = |pass:u32,rate:u32| (period * f64::from(pass) * f64::from(rate)).round() as u64;
        // 崩溃可能发生在拆分中间。原件仍含整段时，忽略同轨已复制的遍次，以偏移量引用原声。
        let mut expanded = None;
        for (owner, pass, clip) in std::mem::take(clips) {
            if expanded == Some(owner) {
                continue;
            }
            if pass != 1 || clip.frames <= boundary(1, clip.sample_rate) {
                clips.push((owner, pass, clip));
                continue;
            }
            expanded = Some(owner);
            let mut offset = 0;
            let mut pass = 1u32;
            while offset < clip.frames {
                // 与引擎按绝对帧取整，避免非整数周期累积误差。
                let next = boundary(pass, clip.sample_rate).min(clip.frames);
                ensure(next > offset, "循环录音的采样率无效")?;
                clips.push((owner, pass, AudioClip {
                    offset: clip.offset + offset,
                    frames: next - offset,
                    ..clip.clone()
                }));
                offset = next;
                pass += 1;
            }
        }
        Ok(())
    }
}

#[test]
fn interrupted_loop_uses_engine_half_frame_boundary() -> Result<()> {
    let clock = |tick:u64| tick * 625000 * 600;
    let c=Capture{batch:String::new(),tracks:vec![1],next_id:2,start:3840,duration_ns:None,
        bounds:Some([clock(3840),clock(7682)])};
    let mut clips=vec![(1,1,AudioClip{sample_rate:48000,frames:120063,source_frames:120063,..Default::default()})];
    c.restore_ranges(&mut clips,600*960*1_000_000)?;
    assert_eq!(clips.len(),2);
    assert_eq!((clips[0].2.frames,clips[1].2.offset,clips[1].2.frames),(120062,120062,1));
    Ok(())
}

fn near_riff_limit(size:u64,rate:u32)->bool {
    // JUCE 会在超过 4 GiB 后切换 RF64，给写盘队列与停录留十秒双声道 24 位余量。
    size >= u64::from(u32::MAX) - 65536 - 10 * 6 * u64::from(rate)
}

#[test]
fn recording_stops_with_room_for_buffered_audio() {
    assert!(!near_riff_limit(4_000_000_000,192000));
    assert!(near_riff_limit(4_290_000_000,192000));
    assert!(!near_riff_limit(4_290_000_000,48000));
}

impl Workbench {
    fn check_recording_space(&self, count: usize) -> Result<()> {
        let rate = self
            .engine
            .devices
            .status()
            .and_then(|s| s.active)
            .map_or(48000, |c| c.sample_rate.max(48000));
        if self.recording_kind==Some(RecordingKind::Audio) {
            for file in &self.capture_files.1 {
                ensure(!near_riff_limit(std::fs::metadata(file)?.len(),rate),"单个录音文件接近 4 GiB，请开始新一段录音")?;
            }
        }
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
        if self.capture_files.1.len()<inputs.max(1)
            && let Ok(entries)=std::fs::read_dir(self.path.with_extension("barstride-audio")) {
            self.capture_files.1=entries.flatten().filter(|e|{
                let name=e.file_name();
                let name=name.to_string_lossy();
                name.starts_with(&self.capture_files.0) && name.ends_with(".wav")
            }).map(|f|f.path()).collect();
        }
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
            (1..=64).contains(&clips.len())
                && threshold > 0.
                && threshold <= 1.
                && tick < timing.end_tick(),
            "请指定 1–64 个脉冲片段和有效门限",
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
                    && c.unprocessed()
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
        &mut self,
        tracks: Vec<u32>,
        start: u32,
        end: Option<u32>,
        looping: bool,
    ) -> Result<()> {
        let path = self.capture_path();
        ensure(!path.try_exists()?, "尚有未收尾的采集记录，请重开工程恢复")?;
        self.check_recording_space(tracks.len())?;
        let timing = self.project.timing();
        let clock = |tick| timing.clock_units(i128::from(tick) * 600, 1) as u64;
        let duration_ns = end
            .filter(|_| !looping)
            .map(|t| ((timing.seconds(t) - timing.seconds(start)) * 1e9).round() as u64);
        let capture = Capture {
            batch: self.engine.prepare_capture()?,
            tracks,
            start,
            duration_ns,
            bounds: end.map(|tick| [clock(start), clock(tick)]),
            next_id: self.project.next_id,
        };
        self.capture_files=(format!("take-{}_",capture.batch),vec![]);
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

    pub(super) fn restore_interrupted_ranges(&self, clips: &mut Vec<(u32, u32, AudioClip)>) -> Result<()> {
        let capture: Capture = serde_json::from_reader(std::fs::File::open(self.capture_path())?)?;
        capture.restore_ranges(clips, self.project.timing().frame_units())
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
                && (1..=64).contains(&c.tracks.len())
                && c.tracks.iter().all(|t| (1..c.next_id).contains(t))
                && c.start < super::super::song::TIMELINE_END
                && c.duration_ns
                    .is_none_or(|n| n > 0 && n <= 172800_000_000_000),
            "采集记录与时间轴不匹配，请保留原件",
        )?;
        let used = self.audio_references()?;
        let mut clips = Vec::new();
        let mut issues = Vec::new();
        let mut deferred = HashSet::new();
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
                            if error.downcast_ref::<std::io::Error>()
                                .is_some_and(|e| e.kind() != std::io::ErrorKind::UnexpectedEof)
                                || error.is::<tempfile::PersistError>() {
                                deferred.insert(owner);
                            }
                            issues.push(format!("{name} ({error})"));
                            continue;
                        }
                    },
                };
                let clip = AudioClip {
                    file: name,
                    sample_rate: rate,
                    start: c.start,
                    source_frames: frames,
                    frames,
                    ..Default::default()
                };
                clips.push((owner, pass, clip));
            }
        }
        for id in &c.tracks {
            if !found.contains(id) {
                issues.push(format!("轨道 #{id} 无文件"));
            }
        }
        let timing = self.project.timing();
        // 首遍占用时无法判断后续遍次是否只是副本，整轨留到重试。
        clips.retain(|(owner, _, _)| !deferred.contains(owner));
        c.restore_ranges(&mut clips, timing.frame_units())?;
        // 恢复记录落盘后可能再次中断。先用完整原件识别半拆分的副本，再排除已入队的录音。
        clips.retain(|(_, _, clip)| !used.contains(&clip.file));
        for (_, _, clip) in &mut clips {
            clip.fit_timeline(&timing);
        }
        clips.retain(|(_, _, clip)| clip.frames > 0);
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
        if !deferred.is_empty() {
            issues.push("临时读写失败，解除占用或释放磁盘空间后重开可重试".into());
        } else {
            self.protect_capture()?;
        }
        self.sync_error = Some(format!(
            "发现中断录音，可恢复 {count} 段，已保留原件。{}",
            issues.join("、")
        ));
        Ok(())
    }
}
