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

fn local_disk(path: &Path) -> bool {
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

fn probe(video: &Path, first_only: bool) -> Result<Vec<i64>> {
    let mut cmd = tool("ffprobe.exe")?;
    if first_only {
        cmd.args(["-read_intervals", "%+#64"]);
    }
    cmd.args([
        "-select_streams",
        "v:0",
        "-show_entries",
        "frame=best_effort_timestamp_time:format=start_time",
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

fn timestamps(reader: impl BufRead) -> Result<Vec<i64>> {
    let mut pts = Vec::new();
    let mut zero_start = false;
    for row in reader.lines() {
        let row = row?;
        if let Some(value) = row.strip_prefix("format|") {
            zero_start = value.parse::<f64>() == Ok(0.);
        } else if let Some(value) = row.strip_prefix("frame|") {
            let sec = value.split('|').next().unwrap_or_default().parse::<f64>()?;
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
    Ok(pts)
}

pub fn index(video: &Path) -> Result<Value> {
    let source = open_input(video)?;
    let bytes = source.metadata()?.len();
    let pts = probe(video, false)?;
    let fingerprint = fingerprint(&source, bytes)?;
    Ok(
        json!({"file":video.file_name().and_then(|s|s.to_str()),"bytes":bytes,"frames":pts.len(),
        "timestamps_us":pts,"fingerprint":fingerprint}),
    )
}

pub fn mux(
    video: &Path,
    audio: &Path,
    path: &Path,
    offset: f64,
    expected: Option<&str>,
) -> Result<Value> {
    let source = open_input(video)?;
    let _audio = open_input(audio)?;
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
    probe(video, true)?;
    let staged = tempfile::Builder::new()
        .prefix(".video-")
        .suffix(".part")
        .tempfile_in(path.parent().ok_or("输出缺少父目录")?)?
        .into_temp_path();
    let mut cmd = tool("ffmpeg.exe")?;
    cmd.args([
        "-nostdin",
        "-y",
        "-xerror",
        "-abort_on",
        "empty_output_stream",
    ]);
    input(&mut cmd, video)?;
    let status = cmd
        .args([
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
            "-af",
            "apad",
            "-shortest",
            "-movflags",
            "+faststart",
            "-f",
            "mp4",
        ])
        .arg(&staged)
        .status()?;
    ensure(
        status.success() && staged.metadata()?.len() > 0,
        "封装失败，请确认视频编码兼容 MP4，音频为全曲 WAV",
    )?;
    staged.persist_noclobber(path)?;
    Ok(
        json!({"path":path,"audio_offset_seconds":offset,"bytes":path.metadata()?.len(),"video_codec":"copy","audio_codec":"aac"}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_require_matching_zero_origins() -> Result<()> {
        let good = "frame|0.000000|side_data|SEI\nframe|0.033333\nframe|0.080000\nformat|0.000000";
        assert_eq!(timestamps(good.as_bytes())?, [0, 33333, 80000]);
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
