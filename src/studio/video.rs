//! 使用用户配置的本地 FFmpeg 工具读取显示时间戳并封装已导出的总混。
use crate::project::{Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{BufRead, BufReader, Read},
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    path::{Component, Path, PathBuf, Prefix},
    process::{Command, Stdio},
};

pub(super) fn local_disk(path: &Path) -> bool {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return false;
    };
    if !path.is_absolute() || path.to_str().is_none() {
        return false;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    // 盘符也可能映射到网络共享，先检查卷类型再读取媒体。
    let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
    matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 5 | 6)
}

fn tool(exe: &str) -> Result<Command> {
    let dir = std::env::var_os("BARSTRIDE_VIDEO_TOOLS")
        .map(PathBuf::from)
        .ok_or("请用 BARSTRIDE_VIDEO_TOOLS 指向含 ffprobe.exe 和 ffmpeg.exe 的本地目录")?;
    ensure(
        local_disk(&dir) && dir.join(exe).is_file(),
        "未找到本地视频工具",
    )?;
    let mut cmd = Command::new(dir.join(exe));
    cmd.creation_flags(0x08000000)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .args(["-v", "error"]);
    Ok(cmd)
}

pub(super) fn local(path: &Path) -> Result<()> {
    ensure(
        local_disk(path) && path.symlink_metadata()?.is_file(),
        "请选择本地磁盘中的媒体文件",
    )
}

fn open_input(path: &Path) -> Result<File> {
    local(path)?;
    // FFmpeg 会按路径重新打开，处理期间只允许其他读取者共享。
    Ok(File::options().read(true).share_mode(1).open(path)?)
}

fn fingerprint(mut source: impl Read, mut bytes: u64) -> Result<String> {
    // 与 WebView 的分块 Web Crypto 摘要一致，最后一块只计实际字节。
    let mut hash = Sha256::new();
    let mut block = vec![0; 4 * 1024 * 1024];
    while bytes > 0 {
        let len = bytes.min(block.len() as u64) as usize;
        source.read_exact(&mut block[..len])?;
        hash.update(Sha256::digest(&block[..len]));
        bytes -= len as u64;
    }
    Ok(super::project_assets::hex(&hash.finalize()))
}

fn input(cmd: &mut Command, video: &Path) -> Result<()> {
    let kind = match video
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "mp4" | "mov" | "m4v" => "mov",
        "webm" | "mkv" => "matroska",
        _ => return Err("支持 MP4、MOV、M4V、WebM 和 MKV 视频".into()),
    };
    cmd.args(["-protocol_whitelist", "file", "-f", kind, "-i"])
        .arg(video);
    Ok(())
}

fn probe(video: &Path, first_only: bool) -> Result<(Vec<i64>, i64)> {
    let mut cmd = tool("ffprobe.exe")?;
    if first_only {
        cmd.args(["-read_intervals", "%+#64"]);
    }
    cmd.args([
        "-select_streams",
        "v:0",
        "-show_entries",
        "frame=best_effort_timestamp_time,duration_time:format=start_time",
        "-of",
        "compact=p=1:nk=1",
    ]);
    input(&mut cmd, video)?;
    let mut child = cmd.stdout(Stdio::piped()).spawn()?;
    let read = timestamps(BufReader::new(
        child.stdout.take().ok_or("读取视频时码失败")?,
    ));
    if read.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    let pts = read?;
    ensure(status.success(), "读取视频帧失败")?;
    Ok(pts)
}

fn timestamps(reader: impl BufRead) -> Result<(Vec<i64>, i64)> {
    let mut pts = Vec::new();
    let mut tail = None;
    let mut zero_start = false;
    for row in reader.lines() {
        let row = row?;
        if let Some(value) = row.strip_prefix("format|") {
            zero_start = value.parse::<f64>() == Ok(0.);
        } else if let Some(value) = row.strip_prefix("frame|") {
            let mut fields = value.split('|');
            let sec = fields.next().unwrap_or_default().parse::<f64>()?;
            tail = fields
                .next()
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|&s| s > 0. && s <= 604800.)
                .map(|s| (s * 1e6).round() as i64);
            let at = (sec * 1e6).round() as i64;
            ensure(
                sec.is_finite()
                    && sec.abs() <= 604800.
                    && pts.len() < 200_000
                    && pts.last().is_none_or(|&last| last < at),
                "视频最多 20 万帧，须有严格递增的显示时间戳",
            )?;
            pts.push(at);
        }
    }
    ensure(!pts.is_empty(), "未读到视频帧，请检查格式与视频工具")?;
    ensure(
        zero_start && pts[0] == 0,
        "仅支持容器与视频首帧都从 0 秒开始的素材，请先对齐视频起点",
    )?;
    let last = pts[pts.len() - 1];
    let duration = tail.unwrap_or_else(|| last - pts[pts.len().saturating_sub(2)]);
    ensure(duration > 0, "缺少视频尾帧时长")?;
    Ok((pts, last + duration))
}

pub fn index(video: &Path) -> Result<Value> {
    let source = open_input(video)?;
    let bytes = source.metadata()?.len();
    let (pts, duration) = probe(video, false)?;
    let fingerprint = fingerprint(&source, bytes)?;
    Ok(
        json!({"file":video.file_name().and_then(|s|s.to_str()),"bytes":bytes,"frames":pts.len(),
        "timestamps_us":pts,"fingerprint":fingerprint,"duration_us":duration}),
    )
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Cut {
    from_frame: usize,
    to_frame: usize,
}

fn edit_times(cuts: &[Cut], pts: &[i64], duration: i64) -> Result<(Vec<i64>, Vec<i64>, i64)> {
    ensure((1..=64).contains(&cuts.len()), "视频剪辑限 1–64 段")?;
    let mut timeline = Vec::new();
    let mut lengths = Vec::new();
    let mut offset = 0;
    for &Cut {
        from_frame: a,
        to_frame: b,
    } in cuts
    {
        ensure(
            a < b && b <= pts.len() && timeline.len() + (b - a) <= 200_000,
            "剪辑使用源视频从零开始的帧号，结束帧不含，成片最多 20 万帧",
        )?;
        let length = pts.get(b).copied().unwrap_or(duration) - pts[a];
        timeline.extend(pts[a..b].iter().map(|&t| offset + t - pts[a]));
        lengths.push(length);
        offset += length;
    }
    Ok((timeline, lengths, offset))
}

// 逐段解码避免重排长镜头时缓存全部原始画面。清单只引用临时目录中自行生成的数字文件名。
fn edit_input(
    cmd: &mut Command,
    video: &Path,
    dir: &Path,
    cuts: &[Cut],
    expected_us:Option<i64>,
) -> Result<(Vec<i64>, i64)> {
    let (pts, duration) = probe(video, false)?;
    let (timeline, lengths, end) = edit_times(cuts, &pts, duration)?;
    ensure(expected_us.is_none_or(|us|us==end),"镜头时长已变化，请重新核对配音")?;
    let mut list = String::from("ffconcat version 1.0\n");
    for (i, (cut, length)) in cuts.iter().zip(lengths).enumerate() {
        let mut encoder = tool("ffmpeg.exe")?;
        let start = (pts[cut.from_frame] - 1).max(0);
        encoder.args([
            "-nostdin",
            "-n",
            "-xerror",
            "-abort_on",
            "empty_output_stream",
            "-ss",
            &format!("{start}us"),
        ]);
        input(&mut encoder, video)?;
        let status = encoder
            .args([
                "-map",
                "0:v:0",
                "-frames:v",
                &(cut.to_frame - cut.from_frame).to_string(),
                "-an",
                "-vf",
                "settb=AVTB,setpts=PTS-STARTPTS,pad=ceil(iw/2)*2:ceil(ih/2)*2",
                "-fps_mode",
                "passthrough",
                "-enc_time_base",
                "1:1000000",
                "-pix_fmt",
                "yuv420p",
                "-c:v",
                "libx264",
                "-bf",
                "0",
                "-video_track_timescale",
                "1000000",
            ])
            .arg(dir.join(format!("{i}.mp4")))
            .status()?;
        ensure(
            status.success(),
            "视频剪辑失败，请检查本地 FFmpeg 的 libx264 支持及磁盘空间",
        )?;
        list.push_str(&format!("file {i}.mp4\nduration {length}us\n"));
    }
    let manifest = dir.join("cuts.ffconcat");
    std::fs::write(&manifest, list)?;
    cmd.args([
        "-protocol_whitelist",
        "file",
        "-f",
        "concat",
        "-safe",
        "1",
        "-i",
    ])
    .arg(manifest);
    Ok((timeline, end))
}

pub struct Soundtrack {
    _lock: File,
    path:PathBuf,
    project:super::song::Song,
    tick:u32,
    seconds:f64,
    offset:f64,
}

impl super::session::StudioSession {
    pub fn video_audio(&self,tick:u32,path:PathBuf)->Result<Soundtrack> {
        let time=self.workbench.project.timing();
        ensure(tick<=time.end_tick(),"请选择工程内的视频起点")?;
        let lock=open_input(&path)?;
        let (rate,frames)=self.workbench.engine.read_wav(&path)?;
        let offset=time.seconds(tick);
        let seconds=frames as f64/f64::from(rate);
        ensure(offset<seconds,"视频起点超出总混时长")?;
        Ok(Soundtrack{_lock:lock,path,project:self.workbench.project.clone(),tick,seconds,offset})
    }
}

impl Soundtrack {
    pub fn inspect(&self,duration_us:u64)->Result<Value> {
        ensure(duration_us>0,"请提供成片时长")?;
        let (digest,bytes)=super::project_assets::file_digest(&self.path)?;
        let projection=super::analysis::content_id("project",&serde_json::to_vec(&self.project)?);
        let sidecar=self.path.with_added_extension("manifest.json");
        let manifest=if sidecar.try_exists()? {sidecar} else {self.path.with_file_name("manifest.json")};
        let mut status="unknown";
        let mut revision=None;
        if let Ok(doc)=super::delivery::read_manifest(&manifest)
            && let Some(row)=doc["files"].as_array().and_then(|rows|rows.iter().find(|row|
                row["file"].as_str()==self.path.file_name().and_then(|s|s.to_str()))) {
            revision=doc["revision"].as_u64();
            status=if row["sha256"]!=digest || row["bytes"]!=bytes {"changed"}
                else if !doc["preview_review_id"].is_null() {"candidate"}
                else if !row["track"].is_null() || doc["spec"]["start_tick"]!=0 || row["include_master"]!=true
                    || doc["spec"]["end_tick"].as_u64().is_some_and(|end|end<u64::from(self.project.end()) && doc["revision"]==self.project.revision) {"partial"}
                else if doc.get("source_project_id").unwrap_or(&doc["projection_id"])==&projection && doc["revision"]==self.project.revision {"current"}
                else {"different"};
        }
        let padding=(duration_us as f64/1e6+self.offset-self.seconds).max(0.);
        Ok(json!({"video_start_tick":self.tick,"duration_us":duration_us,"audio":self.path,"sha256":digest,"seconds":self.seconds,"audio_offset_seconds":self.offset,
            "padding_seconds":padding,"project_revision":self.project.revision,"mix_revision":revision,
            "source_status":status,"projection_id":projection}))
    }
}

pub fn mux(
    video: &Path,
    soundtrack: Soundtrack,
    path: &Path,
    checked: Option<&Value>,
    expected: Option<&str>,
    cuts: Option<&[Cut]>,
) -> Result<Value> {
    let source = open_input(video)?;
    let audio=&soundtrack.path;
    let offset=soundtrack.offset;
    if let Some(report)=checked {
        let current=soundtrack.inspect(report["duration_us"].as_u64().ok_or("请重新核对配音时长")?)?;
        // JS 会把整秒的浮点数写成整数，只核对决定报告内容的稳定字段。
        ensure(["audio","sha256","video_start_tick","projection_id","source_status","mix_revision"]
            .iter().all(|key|report[*key]==current[*key]),"工程或音频已变化，请重新核对配音")?;
    }
    ensure(
        local_disk(path)
            && path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("mp4"))
            && !path.exists(),
        "请指定尚不存在的 MP4 输出路径",
    )?;
    ensure(offset.is_finite() && offset >= 0., "音画起点无效")?;
    if let Some(expected) = expected {
        ensure(
            fingerprint(&source, source.metadata()?.len())? == expected,
            "视频内容已变化，请重新打开并读取逐帧时码",
        )?;
    }
    let parent = path.parent().ok_or("输出缺少父目录")?;
    let staged = tempfile::Builder::new()
        .prefix(".video-")
        .suffix(".part.mp4")
        .tempfile_in(parent)?
        .into_temp_path();
    let mut cmd = tool("ffmpeg.exe")?;
    cmd.args([
        "-nostdin",
        "-y",
        "-xerror",
        "-abort_on",
        "empty_output_stream",
    ]);
    let expected_us=checked.map(|r|r["duration_us"].as_i64().ok_or("成片时长无效")).transpose()?;
    let scratch;
    let timeline = if let Some(cuts) = cuts {
        scratch = tempfile::Builder::new()
            .prefix(".cuts-")
            .tempdir_in(parent)?;
        Some(edit_input(&mut cmd, video, scratch.path(), cuts,expected_us)?)
    } else {
        let (_,duration)=probe(video, expected_us.is_none())?;
        ensure(expected_us.is_none_or(|us|us==duration),"视频时长已变化，请重新核对配音")?;
        input(&mut cmd, video)?;
        None
    };
    cmd.args([
        "-ss",
        &format!("{offset:.9}"),
        "-protocol_whitelist",
        "file",
        "-f",
        "wav",
        "-i",
    ])
    .arg(audio)
    .args([
        "-map",
        "0:v:0",
        "-map",
        "1:a:0",
        "-map_metadata",
        "-1",
        "-map_chapters",
        "-1",
        "-c:v",
        "copy",
        "-c:a",
        "aac",
        "-b:a",
        "256k",
    ]);
    if let Some((_, end)) = &timeline {
        // -shortest 会丢弃不足一包的 AAC 尾音，短镜头甚至只剩编码预卷。
        cmd.args(["-af", &format!("apad,atrim=end={end}us")]);
    } else {
        cmd.args(["-af", "apad", "-shortest"]);
    }
    let status = cmd
        .args(["-movflags", "+faststart", "-f", "mp4"])
        .arg(&staged)
        .status()?;
    ensure(
        status.success() && staged.metadata()?.len() > 0,
        "封装失败，请确认视频编码兼容 MP4，音频为全曲 WAV",
    )?;
    if let Some((expected, end)) = &timeline {
        let (actual, duration) = probe(&staged, false)?;
        ensure(
            actual.len() == expected.len()
                && duration.abs_diff(*end) <= 2
                && actual
                    .iter()
                    .zip(expected)
                    .all(|(a, b)| a.abs_diff(*b) <= 2),
            "剪辑后复查发现帧数或时码漂移，已取消写出",
        )?;
    }
    staged.persist_noclobber(path)?;
    Ok(
        json!({"path":path,"audio_offset_seconds":offset,"bytes":path.metadata()?.len(),
            "video_codec":if cuts.is_some() {"h264"} else {"copy"},"audio_codec":"aac",
            "cuts":cuts,"edited_frames":timeline.as_ref().map(|(frames, _)| frames.len())}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_require_matching_zero_origins() -> Result<()> {
        let good = "frame|0.000000|side_data|SEI\nframe|0.033333\nframe|0.080000\nformat|0.000000";
        assert_eq!(
            timestamps(good.as_bytes())?,
            (vec![0, 33333, 80000], 126667)
        );
        for bad in [
            "frame|0.500000\nformat|0.000000",
            "frame|0.000000\nformat|-0.500000",
            "frame|0.000000\nframe|0.000000\nformat|0.000000",
            "frame|0.000000",
        ] {
            assert!(timestamps(bad.as_bytes()).is_err());
        }
        Ok(())
    }

    #[test]
    fn frame_cuts_preserve_singles_and_reordered_vfr_intervals() -> Result<()> {
        let index = "frame|0|0.04\nframe|0.04|0.02\nframe|0.06|0.05\nformat|0";
        let (pts, end) = timestamps(index.as_bytes())?;
        let cut = |from_frame, to_frame| Cut {
            from_frame,
            to_frame,
        };
        assert_eq!(
            edit_times(&[cut(2, 3), cut(0, 2), cut(1, 2)], &pts, end)?,
            (
                vec![0, 50000, 90000, 110000],
                vec![50000, 60000, 20000],
                130000
            )
        );
        for cuts in [vec![], vec![cut(1, 1)], vec![cut(0, 4)]] {
            assert!(edit_times(&cuts, &pts, end).is_err());
        }
        Ok(())
    }

    #[test]
    fn fingerprint_matches_web_crypto_across_a_partial_block() -> Result<()> {
        let mut bytes = vec![0; 4 * 1024 * 1024];
        bytes.push(7);
        assert_eq!(
            fingerprint(&bytes[..], bytes.len() as u64)?,
            "01e319fe2feb560712de421d1292bd92c6b535fbbc489ef883c742bb6ea1a911"
        );
        assert!(fingerprint(&bytes[..], bytes.len() as u64 + 1).is_err());
        Ok(())
    }

    #[test]
    fn rejects_network_and_relative_paths_before_access() {
        for path in [
            r"\\server\share\file.wav",
            "//server/share/file.mp4",
            r"H:file.mp4",
            r"\file.mp4",
        ] {
            assert!(!local_disk(Path::new(path)));
        }
    }
}
