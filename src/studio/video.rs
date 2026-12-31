//! 使用用户配置的本地 FFmpeg 工具读取显示时间戳并封装已导出的总混。
use crate::project::{Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::File,
    io::{BufRead, BufReader, Read, Write},
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    path::{Component, Path, PathBuf, Prefix},
    process::{Command, Stdio},
};

pub(super) fn local_disk(path: &Path) -> bool {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    // Windows 将工作台已打开的本地工程规范化为带扩展盘符前缀的路径。
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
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

struct Index {
    pts: Vec<i64>,
    duration: i64,
    first: i64,
    origin: i64,
    size: (u32, u32),
}

fn probe(video: &Path) -> Result<Index> {
    let mut cmd = tool("ffprobe.exe")?;
    cmd.args([
        "-select_streams",
        "v:0",
        "-show_entries",
        "frame=best_effort_timestamp_time,duration_time:format=start_time:stream=width,height:stream_side_data=rotation",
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

fn timestamps(reader: impl BufRead) -> Result<Index> {
    let mut pts = Vec::new();
    let mut tail = None;
    let mut origin = None;
    let mut size = None;
    for row in reader.lines() {
        let row = row?;
        if let Some(value) = row.strip_prefix("format|") {
            let sec = value.parse::<f64>()?;
            ensure(sec.abs() <= 604800., "容器起点无效")?;
            origin = Some((sec * 1e6).round() as i64);
        } else if let Some(value) = row.strip_prefix("stream|") {
            let mut fields = value.split('|');
            let mut width: u32 = fields.next().ok_or("缺少视频宽度")?.parse()?;
            let mut height: u32 = fields.next().ok_or("缺少视频高度")?.parse()?;
            ensure(width > 0 && height > 0 && width <= 16384 && height <= 16384, "视频尺寸无效")?;
            if fields.next() == Some("side_data")
                && let Some(angle) = fields.next().and_then(|s| s.parse::<i32>().ok())
                && angle.rem_euclid(180) == 90
            {
                std::mem::swap(&mut width, &mut height);
            }
            size = Some((width.next_multiple_of(2), height.next_multiple_of(2)));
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
    let first = pts[0];
    for at in &mut pts {
        *at -= first;
    }
    let last = pts[pts.len() - 1];
    let duration = tail.unwrap_or_else(|| last - pts[pts.len().saturating_sub(2)]);
    ensure(duration > 0, "缺少视频尾帧时长")?;
    Ok(Index {
        pts, duration: last + duration, first,
        origin: origin.ok_or("缺少容器起点")?,
        size: size.ok_or("缺少视频尺寸")?,
    })
}

pub fn index(video: &Path) -> Result<Value> {
    let source = open_input(video)?;
    let bytes = source.metadata()?.len();
    let index = probe(video)?;
    let fingerprint = fingerprint(&source, bytes)?;
    Ok(
        json!({"file":video.file_name().and_then(|s|s.to_str()),"bytes":bytes,"frames":index.pts.len(),
        "timestamps_us":index.pts,"fingerprint":fingerprint,"duration_us":index.duration,
        "first_pts_us":index.first,"container_start_us":index.origin}),
    )
}

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Cut {
    from_frame: usize,
    to_frame: usize,
    #[serde(skip_serializing)]
    video: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fingerprint: Option<String>,
}

fn edit_times(cuts: &[Cut], indexes: &[&Index]) -> Result<(Vec<i64>, Vec<i64>, i64)> {
    ensure((1..=64).contains(&cuts.len()), "视频剪辑限 1–64 段")?;
    let mut timeline = Vec::new();
    let mut lengths = Vec::new();
    let mut offset = 0;
    for (cut, index) in cuts.iter().zip(indexes) {
        let (a, b) = (cut.from_frame, cut.to_frame);
        let pts = &index.pts;
        ensure(
            a < b && b <= pts.len() && timeline.len() + (b - a) <= 200_000,
            "剪辑使用源视频从零开始的帧号，结束帧不含，成片最多 20 万帧",
        )?;
        let length = pts.get(b).copied().unwrap_or(index.duration) - pts[a];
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
    ensure((1..=64).contains(&cuts.len()), "视频剪辑限 1–64 段")?;
    let mut sources = HashMap::new();
    let mut paths = Vec::new();
    for cut in cuts {
        ensure(cut.video.is_some() == cut.fingerprint.is_some(), "额外视频源须同时指定路径与指纹")?;
        let path = cut.video.as_deref().unwrap_or(video);
        if !sources.contains_key(path) {
            let lock = open_input(path)?;
            let id = fingerprint(&lock, lock.metadata()?.len())?;
            sources.insert(path, (lock, id, probe(path)?));
        }
        ensure(cut.fingerprint.as_ref().is_none_or(|f| *f == sources[path].1),
            "镜头源视频已变化，请重新读取逐帧时码")?;
        paths.push(path);
    }
    let indexes: Vec<_> = paths.iter().map(|path| &sources[path].2).collect();
    let (timeline, lengths, end) = edit_times(cuts, &indexes)?;
    let (width, height) = indexes[0].size;
    ensure(expected_us.is_none_or(|us|us==end),"镜头时长已变化，请重新核对配音")?;
    let mut list = String::from("ffconcat version 1.0\n");
    for (i, (cut, length)) in cuts.iter().zip(lengths).enumerate() {
        let mut encoder = tool("ffmpeg.exe")?;
        // 按显示顺序裁帧，避免容器起点、首帧 PTS 和关键帧寻址不同导致错一帧。
        encoder.args([
            "-nostdin",
            "-n",
            "-xerror",
            "-abort_on",
            "empty_output_stream",
        ]);
        input(&mut encoder, paths[i])?;
        let filter = format!(
            "trim=start_frame={}:end_frame={},settb=AVTB,setpts=PTS-STARTPTS,scale={width}:{height}:force_original_aspect_ratio=decrease:force_divisible_by=2,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2,setsar=1",
            cut.from_frame, cut.to_frame
        );
        let status = encoder
            .args([
                "-map",
                "0:v:0",
                "-frames:v",
                &(cut.to_frame - cut.from_frame).to_string(),
                "-an",
                "-vf",
                &filter,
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

// 只保留文件名与内容指纹。重开后须由用户重新选取原件，不从工程读取并执行媒体路径。
#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Scene {
    file: String,
    fingerprint: String,
    from_frame: usize,
    to_frame: usize,
}

#[derive(Default, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Timeline {
    cuts: Vec<Scene>,
    #[serde(skip_serializing_if = "Option::is_none")]
    anchor: Option<u32>,
}

impl Timeline {
    fn validate(&self) -> Result<()> {
        ensure(self.cuts.len() <= 64 && self.anchor != Some(0), "镜头数量或关联片段无效")?;
        let mut count = 0;
        for scene in &self.cuts {
            ensure(
                scene.file.len() <= 1024
                    && !scene.file.contains(['/', '\\', ':'])
                    && Path::new(&scene.file).file_name().is_some()
                    && !scene.file.chars().any(char::is_control)
                    && scene.fingerprint.len() == 64
                    && scene.fingerprint.bytes().all(|c| c.is_ascii_hexdigit()),
                "视频时间轴需要文件名和内容指纹",
            )?;
            ensure(scene.from_frame < scene.to_frame && scene.to_frame <= 200_000, "镜头帧范围无效")?;
            count += scene.to_frame - scene.from_frame;
        }
        ensure(count <= 200_000, "视频成片最多 20 万帧")
    }
}

fn timeline_file(project: &Path, update: Option<Timeline>) -> Result<Value> {
    const KIND: &str = "barstride-video-v1";
    let dir = std::path::absolute(project)?.with_added_extension("barstride-video");
    ensure(local_disk(&dir), "视频时间轴仅支持本地工程")?;
    if let Some(next) = &update {
        next.validate()?;
        if !dir.try_exists()? {
            std::fs::create_dir(&dir)?;
        }
    }
    if !dir.try_exists()? {
        return Ok(json!(Timeline::default()));
    }
    ensure(dir.symlink_metadata()?.is_dir(), "视频时间轴目录无效")?;
    let path = dir.join("timeline.json");
    let current = if path.try_exists()? {
        let file = open_input(&path)?;
        ensure(file.metadata()?.len() <= 128 * 1024, "视频时间轴过大")?;
        let mut doc: Value = serde_json::from_reader(BufReader::new(file))?;
        ensure(doc["kind"] == KIND, "同名文件不属于此视频时间轴")?;
        let timeline: Timeline = serde_json::from_value(doc["timeline"].take())?;
        timeline.validate()?;
        Some(timeline)
    } else {
        None
    };
    let Some(next) = update else {
        return Ok(json!(current.unwrap_or_default()));
    };
    let bytes = serde_json::to_vec(&json!({"kind":KIND, "timeline":next}))?;
    if current.is_some() {
        crate::project::write_file(&path, |file| Ok(file.write_all(&bytes)?))?;
    } else {
        let mut temp = tempfile::NamedTempFile::new_in(&dir)?;
        temp.write_all(&bytes)?;
        temp.as_file().sync_all()?;
        temp.persist_noclobber(&path)?;
    }
    Ok(json!(next))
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
    pub fn video_timeline(&self, project: &Path, timeline: Option<Timeline>) -> Result<Value> {
        ensure(project == self.project_file(), "工程已切换，请重新打开视频时间轴")?;
        timeline_file(self.project_file(), timeline)
    }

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
    let (timeline, end) = if let Some(cuts) = cuts {
        scratch = tempfile::Builder::new()
            .prefix(".cuts-")
            .tempdir_in(parent)?;
        edit_input(&mut cmd, video, scratch.path(), cuts,expected_us)?
    } else {
        let index = probe(video)?;
        ensure(expected_us.is_none_or(|us|us==index.duration),"视频时长已变化，请重新核对配音")?;
        // FFmpeg 默认先减去容器起点，配音基准则是第一帧画面。
        cmd.args(["-itsoffset", &format!("{}us", index.origin - index.first)]);
        input(&mut cmd, video)?;
        (index.pts, index.duration)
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
    // -shortest 会丢弃不足一包的 AAC 尾音，短镜头甚至只剩编码预卷。
    cmd.args(["-af", &format!("apad,atrim=end={end}us")]);
    let status = cmd
        .args(["-movflags", "+faststart", "-f", "mp4"])
        .arg(&staged)
        .status()?;
    ensure(
        status.success() && staged.metadata()?.len() > 0,
        "封装失败，请确认视频编码兼容 MP4，音频为全曲 WAV",
    )?;
    let actual = probe(&staged)?;
    ensure(
        actual.first.abs_diff(0) <= 2
            && actual.pts.len() == timeline.len()
            && actual.duration.abs_diff(end) <= 2
            && actual.pts.iter().zip(&timeline).all(|(a, b)| a.abs_diff(*b) <= 2),
        "合成后复查发现首帧、帧数或时码漂移，已取消写出",
    )?;
    staged.persist_noclobber(path)?;
    Ok(
        json!({"path":path,"audio_offset_seconds":offset,"bytes":path.metadata()?.len(),
            "video_codec":if cuts.is_some() {"h264"} else {"copy"},"audio_codec":"aac",
            "cuts":cuts,"edited_frames":cuts.map(|_|timeline.len())}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_are_relative_to_the_first_picture() -> Result<()> {
        let good = "frame|0.500000|side_data|SEI\nframe|0.533333\nframe|0.580000\nstream|640|360\nformat|-0.100000";
        let index = timestamps(good.as_bytes())?;
        assert_eq!((index.pts, index.duration), (vec![0, 33333, 80000], 126667));
        assert_eq!((index.first, index.origin), (500000, -100000));
        for bad in [
            "frame|0.500000|0.04\nstream|640|360\nformat|NaN",
            "frame|NaN|0.04\nstream|640|360\nformat|-0.500000",
            "frame|0.000000\nframe|0.000000\nstream|640|360\nformat|0.000000",
            "frame|0.000000",
        ] {
            assert!(timestamps(bad.as_bytes()).is_err());
        }
        Ok(())
    }

    #[test]
    fn frame_cuts_preserve_singles_and_reordered_vfr_intervals() -> Result<()> {
        let index = timestamps(&b"frame|0|0.04\nframe|0.04|0.02\nframe|0.06|0.05\nstream|640|360\nformat|0"[..])?;
        let second = timestamps(&b"frame|1.4|0.03\nframe|1.43|0.04\nstream|640|360\nformat|1.4"[..])?;
        let cut = |from_frame, to_frame| Cut {
            from_frame,
            to_frame,
            video: None,
            fingerprint: None,
        };
        assert_eq!(
            edit_times(&[cut(2, 3), cut(0, 2), cut(1, 2)], &[&index, &second, &index])?,
            (
                vec![0, 50000, 80000, 120000],
                vec![50000, 70000, 20000],
                140000
            )
        );
        for cuts in [vec![], vec![cut(1, 1)], vec![cut(0, 4)]] {
            assert!(edit_times(&cuts, &[&index]).is_err());
        }
        Ok(())
    }

    #[test]
    fn timeline_is_project_scoped_and_rejects_paths() -> Result<()> {
        let temp = tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
        let project = temp.path().canonicalize()?.join("片头.barstride");
        let scene = |name: &str| Timeline { cuts: vec![Scene {
            from_frame: 2, to_frame: 9, file: name.to_owned(), fingerprint: "a".repeat(64),
        }], anchor: Some(3) };
        let saved = timeline_file(&project, Some(scene("相机.mp4")))?;
        assert!(timeline_file(&project, Some(scene(r"H:\相机.mp4"))).is_err());
        assert_eq!(timeline_file(&project, None)?, saved);
        assert_eq!(timeline_file(&temp.path().join("另一个.barstride"), None)?, json!({"cuts":[]}));
        let path = project.with_added_extension("barstride-video").join("timeline.json");
        std::fs::write(&path, b"{}")?;
        assert!(timeline_file(&project, Some(Timeline::default())).is_err());
        assert_eq!(std::fs::read(path)?, b"{}");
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
            r"\\?\UNC\server\share\file.mp4",
            r"\\.\PhysicalDrive0",
            r"\\?\GLOBALROOT\Device\HarddiskVolume1\file.mp4",
            "//server/share/file.mp4",
            r"H:file.mp4",
            r"\file.mp4",
        ] {
            assert!(!local_disk(Path::new(path)));
        }
    }
}
