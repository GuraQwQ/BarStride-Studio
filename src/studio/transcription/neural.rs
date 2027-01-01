//! 模型进程只接收指定片段的 PCM。单窗缓存供同一段的分声部查询、分页和候选复用。
use super::{DetectedNote, Input, Result, ensure, json, windows};
use serde::Deserialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::{
    fs, io::Write, os::windows::process::CommandExt, path::PathBuf, process::Command, sync::Mutex,
};

pub(super) const STEMS: [&str; 6] = ["drums", "bass", "other", "vocals", "guitar", "piano"];
const PITCH: &str = "basic-pitch-icassp-v1-voices2";
const DEMIX: &str = "htdemucs-6s-stereo-v2";
pub(super) fn algorithm(
    backend: Option<&str>,
    stem: Option<&str>,
    follow: Option<f64>,
) -> Result<String> {
    let algo = match backend.unwrap_or("dsp") {
        "dsp" => super::ALGORITHM,
        "basic_pitch" if stem != Some("drums") => PITCH,
        "basic_pitch" => return Err("鼓组请用 stem=drums 和 backend=dsp 检测瞬态".into()),
        _ => return Err("backend 请选择 dsp 或 basic_pitch".into()),
    };
    let mut id = algo.to_owned();
    if let Some(name) = stem {
        ensure(STEMS.contains(&name), "未知分离声部")?;
        id.push_str(&format!("/{DEMIX}/{name}"));
        if matches!(name, "piano" | "guitar") && follow.is_none() && algo != PITCH {
            id.push_str("/voices3");
        }
    }
    if let Some(at) = follow {
        ensure(
            algo != PITCH && at.is_finite() && at >= 0.,
            "主线锚点仅适用于 DSP，请传窗口内的秒数",
        )?;
        id.push_str(&format!("/follow/{at}"));
    }
    Ok(id)
}
pub(super) fn fingerprint(id: &str, algorithm: &str) -> String {
    // 原音与检测版本共同定位修订序号，旧存档仍按写入时的来源摘要复查。
    if !matches!(algorithm, "yin-v1" | "polyphonic-v3" | "polyphonic-v4") {
        use sha2::{Digest, Sha256};
        Sha256::digest(format!("{id}/{algorithm}"))
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    } else {
        id.to_string()
    }
}

fn dirs() -> (PathBuf, PathBuf) {
    if let Some(data) = super::super::agent_worker::installed_data_directory() {
        (
            std::env::current_exe().unwrap().with_file_name("agent"),
            data,
        )
    } else {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        (root.join("agent"), root.join(".barstride"))
    }
}
pub(crate) fn available() -> serde_json::Value {
    let (_, root) = dirs();
    let ok = |name: &str| root.join("models").join(name).is_file();
    let runtime = ok("onnxruntime_binding.node") && ok("onnxruntime.dll");
    json!({"piano_algorithm":super::piano_algorithm(),"piano_crnn":runtime && ok("piano_crnn.onnx") && ok("PianoCRNN.txt") && ok("PianoCRNN-MIT.txt"),"basic_pitch":runtime && ok("nmp.onnx"),"demucs":runtime && ok("htdemucs_6s.onnx"),"stems":STEMS,
      "install":"设置 → 资源下载，选择 Piano CRNN、Basic Pitch 或 HTDemucs 6s。仅本地推理，未选用时不加载。"})
}

fn infer(x: &Input, model: &str, cancel: &AtomicBool) -> Result<tempfile::TempDir> {
    let (agent, root) = dirs();
    let node = if agent.join("node.exe").is_file() {
        agent.join("node.exe")
    } else {
        std::env::var_os("BARSTRIDE_NODE")
            .map(PathBuf::from)
            .unwrap_or_else(|| "node".into())
    };
    let dir = tempfile::tempdir_in(&root)?;
    let save = |name: &str, data: &[f32]| -> Result<()> {
        let mut f = fs::File::create(dir.path().join(name))?;
        let mut buf = Vec::with_capacity(65536);
        for chunk in data.chunks(16384) {
            buf.clear();
            buf.extend(chunk.iter().flat_map(|v| v.to_le_bytes()));
            f.write_all(&buf)?;
        }
        Ok(())
    };
    save("audio", &x.samples)?;
    if model == "demucs" {
        save("side", &x.side)?;
    }
    let errors = dir.path().join("stderr");
    let mut command = if model == "transkun" {
        let python = PathBuf::from(std::env::var_os(super::TRANSKUN_PYTHON).unwrap_or_default());
        ensure(python.is_absolute() && python.is_file(), "请将 BARSTRIDE_TRANSKUN_PYTHON 指向已安装 Transkun 的 Python 解释器绝对路径")?;
        let mut cmd = Command::new(python);
        // 仅本机进程配置可以指定解释器。隔离工程目录、用户模块和模型连接凭据。
        cmd.env_clear();
        for name in ["SystemRoot", "PATH", "SystemDrive", "WINDIR"] {
            if let Some(value) = std::env::var_os(name) { cmd.env(name, value); }
        }
        cmd.args(["-I", "-B", "-c", include_str!("../../../agent/transkun.py")]);
        cmd
    } else {
        let mut cmd = Command::new(node);
        cmd.arg(agent.join("neural.mjs"));
        cmd
    };
    let mut child = command
        .arg(model)
        .arg(root.join("models"))
        .arg(dir.path())
        .arg(x.clip.sample_rate.to_string())
        .env("TEMP", dir.path())
        .env("TMP", dir.path())
        .current_dir(&agent)
        .creation_flags(0x08000000)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(fs::File::create(&errors)?)
        .spawn()?;
    let started = std::time::Instant::now();
    let status = loop {
        if model == "transkun" && started.elapsed().as_secs() >= 300 {
            let _ = child.kill();
            child.wait()?;
            return Err("Transkun 单窗推理超时，已保留完成的分块".into());
        }
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            child.wait()?;
            return Err("本地推理已取消".into());
        }
        if let Some(status) = child.try_wait()? {
            break status;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    if !status.success() {
        let hint = fs::read_to_string(errors).unwrap_or_default();
        if model == "transkun" {
            return Err(format!("Transkun 推理失败，请检查本机 Python 环境和模型。{}",
                hint.lines().last().unwrap_or_default().chars().take(300).collect::<String>()).into());
        }
        return Err(format!(
            "本地模型 {model} 推理失败，请检查资源下载。{}",
            hint.chars().take(400).collect::<String>()
        )
        .into());
    }
    Ok(dir)
}
pub(super) type Layer = (Vec<f32>, Vec<f32>);
pub(super) fn layers(x: &Input, cancel: &AtomicBool) -> Result<Vec<Layer>> {
    let dir = infer(x, "demucs", cancel)?;
    let mut layers = Vec::new();
    let load = |name: String| -> Result<Vec<f32>> {
        let raw = fs::read(dir.path().join(name))?;
        ensure(raw.len() == x.samples.len() * 4, "分离声部时长不符")?;
        let samples: Vec<_> = raw
            .chunks_exact(4)
            .map(|v| f32::from_le_bytes(v.try_into().unwrap()))
            .collect();
        ensure(
            samples.iter().all(|v| v.is_finite()),
            "分离模型返回无效采样",
        )?;
        Ok(samples)
    };
    for k in 0..STEMS.len() {
        let side = if x.side.is_empty() {
            vec![]
        } else {
            load(format!("side{k}"))?
        };
        layers.push((load(format!("stem{k}"))?, side));
    }
    Ok(layers)
}
pub(super) fn split(x: &mut Input, name: &str) -> Result<()> {
    let i = STEMS
        .iter()
        .position(|s| *s == name)
        .ok_or("未知分离声部")?;
    ensure(
        available()["demucs"] == true,
        "请先在资源下载中安装 HTDemucs 6s",
    )?;
    static STEM_CACHE: Mutex<Option<(String, Vec<Layer>)>> = Mutex::new(None);
    let mut cache = STEM_CACHE.lock().map_err(|_| "分离缓存不可用")?;
    if !cache.as_ref().is_some_and(|(key, _)| key == &x.id) {
        *cache = None;
        let layers = layers(x, &AtomicBool::new(false))?;
        *cache = Some((x.id.clone(), layers));
    }
    let (mid, side) = &cache.as_ref().unwrap().1[i];
    x.samples.clone_from(mid);
    x.side.clone_from(side);
    Ok(())
}
#[derive(Deserialize)]
struct Activation {
    pitch: u32,
    velocity: u32,
    start_s: f64,
    end_s: f64,
    confidence: f32,
    onset: f32,
    pedal_start_s: Option<f64>,
    pedal_end_s: Option<f64>,
    #[serde(default)]
    carry_in: bool,
    #[serde(default)]
    reserve: bool,
    pedal_tail_s: Option<f64>,
}
fn mark_lead(notes: &mut [DetectedNote]) {
    // 未分离的高声部仅标为主线假设，同起音的次高音保留在伴奏。
    let mut next = 0;
    while next < notes.len() {
        let start = next;
        while next < notes.len() && notes[next].start_s - notes[start].start_s < 0.04 {
            next += 1;
        }
        if let Some(n) = notes[start..next]
            .iter_mut()
            .filter(|n| n.pitch >= 55)
            .max_by_key(|n| n.pitch)
        {
            n.role = "lead".into();
        }
    }
}

pub(super) fn piano(
    x: &Input,
    cancel: &AtomicBool,
    bank: Option<&super::calibration::Bank>,
    pcm: &[f32],
    channels: usize,
    pedals: &mut Vec<[f64; 2]>,
) -> Result<Vec<DetectedNote>> {
    let algorithm = super::piano_algorithm();
    let model = if algorithm == super::TRANSKUN {
        "transkun"
    } else {
        ensure(available()["piano_crnn"] == true, "请先在资源下载中安装 Piano CRNN，或关闭钢琴模型使用通用分析（dsp_long）")?;
        "piano-crnn"
    };
    let tmp = infer(x, model, cancel)?;
    let bytes = fs::read(tmp.path().join("notes.json"))?;
    let duration = x.samples.len() as f64 / x.clip.sample_rate as f64;
    let out = if algorithm == super::TRANSKUN {
        #[derive(Deserialize)]
        struct Performance {
            notes: Vec<Activation>,
            pedals: Vec<[f64; 2]>,
        }
        let parsed: Performance = serde_json::from_slice(&bytes)?;
        let mut last = 0.;
        for &[down, up] in &parsed.pedals {
            ensure(down >= last && down < up && up <= duration, "钢琴模型返回无效或重叠的踏板区间")?;
            last = up;
        }
        *pedals = parsed.pedals;
        parsed.notes
    } else {
        serde_json::from_slice(&bytes)?
    };
    let mut notes = Vec::with_capacity(out.len());
    let mut carried = Vec::new();
    let mut reserve = Vec::new();
    for a in out {
        ensure((21..=108).contains(&a.pitch) && (1..=127).contains(&a.velocity)
            && (0.0..=1.).contains(&a.confidence) && (0.0..=1.).contains(&a.onset)
            && a.start_s >= 0. && a.start_s < a.end_s && a.end_s <= duration + 0.001
            && (!a.carry_in || a.start_s == 0. && a.onset == 0.)
            && (!a.reserve || a.onset >= 0.7),
            "钢琴模型返回无效音符")?;
        let mut evidence = json!({"backend":algorithm, "onset":a.onset});
        if algorithm == super::TRANSKUN {
            evidence["confidence_kind"] = json!("decoded_event");
        }
        if let Some(up) = a.pedal_tail_s {
            ensure(up > 0. && up <= duration + 0.001, "钢琴模型返回无效抬踏时间")?;
            evidence["pedal_tail_s"] = json!(up.min(duration));
        }
        match (a.pedal_start_s, a.pedal_end_s) {
            (Some(d), Some(u)) if d >= 0. && d < u && u <= duration + 0.001 && d < a.end_s && u > a.start_s => {
                evidence["pedal_start_s"] = json!(d);
                evidence["pedal_end_s"] = json!(u.min(duration));
            }
            (None,None) => {}
            _ => return Err("钢琴模型返回无效踏板区间".into()),
        }
        let target = if a.carry_in {
            evidence["carry_in"] = json!(true);
            &mut carried
        } else if a.reserve {
            &mut reserve
        } else { &mut notes };
        target.push(DetectedNote { pitch:a.pitch, velocity:a.velocity, start_s:a.start_s,
            end_s:a.end_s.min(duration), confidence:a.confidence,
            role:if a.pitch < 48 {"bass"} else {"accompaniment"}.into(),
            instrument:"piano".into(), alternatives:vec![], evidence });
    }
    if let Some(bank) = bank {
        super::calibration::refine(bank, pcm, channels, x.clip.sample_rate, &mut notes, cancel)?;
    }
    if !reserve.is_empty() && !notes.iter().any(|n| n.evidence["calibrated"] == true) {
        notes.extend(reserve);
        notes.sort_by(|a, b| a.start_s.total_cmp(&b.start_s).then(a.pitch.cmp(&b.pitch)));
    }
    mark_lead(&mut notes);
    notes.extend(carried);
    Ok(notes)
}

pub(super) fn notes(x: &Input, stem: Option<&str>) -> Result<Vec<DetectedNote>> {
    ensure(
        available()["basic_pitch"] == true,
        "请先在资源下载中安装 Basic Pitch",
    )?;
    static CACHE: Mutex<Option<(String, Vec<DetectedNote>)>> = Mutex::new(None);
    let mut cache = CACHE.lock().map_err(|_| "音高缓存不可用")?;
    if let Some((key, notes)) = &*cache
        && key == &x.id
    {
        return Ok(notes.clone());
    }
    let tmp = infer(x, "basic-pitch", &AtomicBool::new(false))?;
    let out: Vec<Activation> = serde_json::from_slice(&fs::read(tmp.path().join("notes.json"))?)?;
    let mut notes = Vec::new();
    for a in out {
        ensure(
            (21..=108).contains(&a.pitch)
                && (1..=127).contains(&a.velocity)
                && (0.0..=1.).contains(&a.confidence)
                && a.start_s >= 0.
                && a.end_s > a.start_s
                && a.end_s <= x.samples.len() as f64 / x.clip.sample_rate as f64 + 0.001,
            "音高模型返回无效事件",
        )?;
        let role = match stem {
            Some("bass") => "bass",
            Some("vocals") => "lead",
            Some("guitar" | "piano") => "accompaniment",
            _ if a.pitch < 48 => "bass",
            _ => "accompaniment",
        };
        notes.push(DetectedNote{pitch:a.pitch,velocity:a.velocity,start_s:a.start_s,end_s:a.end_s,
          role:role.into(),instrument:stem.unwrap_or("pitched").into(),alternatives:vec![],confidence:a.confidence,
          evidence:json!({"onset":a.onset,"backend":PITCH,"stem":stem,"instrument_basis":"仅按分离通道或音域估计，未独立识别乐器","instrument_risk":"待试听确认","instrument_confidence":0.})});
    }
    if stem.is_none() || stem == Some("other") {
        mark_lead(&mut notes);
    }
    super::pitch::connect_voices(&mut notes);
    let rate = x.clip.sample_rate as f64;
    let cropped = windows::crop(notes, x.core.start as f64 / rate, x.core.end as f64 / rate);
    *cache = Some((x.id.clone(), cropped.clone()));
    Ok(cropped)
}

// 分离的弱串音会被音高网络的窗内归一化放大。仅在分析副本上抑制，不影响独听。
pub(super) fn isolate(x: &mut Input, name: &str) -> Result<()> {
    let step = (x.clip.sample_rate / 20).max(1) as usize;
    let levels: Vec<_> = x
        .samples
        .chunks(step)
        .enumerate()
        .map(|(i, m)| super::feedback::stereo_rms(m, x.side.get(i * step..i * step + m.len())))
        .collect();
    split(x, name)?;
    let mut last = 0.;
    for (i, (part, level)) in x.samples.chunks_mut(step).zip(levels).enumerate() {
        let mut side = x.side.get_mut(i * step..i * step + part.len());
        let db = 20.
            * super::feedback::stereo_rms(part, side.as_deref())
                .max(1e-10)
                .log10();
        let relative = db - 20. * level.max(1e-10).log10();
        let factor = ((db + 70.) / 10.).min((relative + 46.) / 10.).clamp(0., 1.) as f32;
        if i == 0 {
            last = factor;
        }
        let ramp = (step / 5).max(1) as f32;
        for (n, v) in part.iter_mut().enumerate() {
            let gain = last + (factor - last) * (n as f32 / ramp).min(1.);
            *v *= gain;
            if let Some(channel) = side.as_deref_mut() {
                channel[n] *= gain;
            }
        }
        last = factor;
    }
    Ok(())
}

// 鼓分轨无需混音中的短尾条件。用独立的低频包络找回尾音跨到下一拍的电子底鼓。
pub(super) fn drum_attacks(x: &Input, notes: &mut Vec<DetectedNote>) {
    let rate = x.clip.sample_rate as f32;
    let hz = 1. - (-std::f32::consts::TAU * 110. / rate).exp();
    let mut z = [0.; 4];
    let mut env = vec![];
    for frame in x.samples.chunks((rate / 100.).round() as usize) {
        let mut energy = 0.;
        for &v in frame {
            let mut s = v;
            for y in &mut z {
                *y += hz * (s - *y);
                s = *y;
            }
            energy += s * s;
        }
        env.push((energy / frame.len() as f32).sqrt());
    }
    let left = x.core.start as f64 / rate as f64;
    let duration = x.duration();
    let hop = (rate / 100.).round() as f64 / rate as f64;
    let floor = env.iter().copied().fold(0f32, f32::max) * 0.12;
    let mut skip = 0;
    for i in 0..env.len().saturating_sub(4) {
        let start = i as f64 * hop - left;
        if i < skip || start < -0.015 || start >= duration - 0.012 {
            continue;
        }
        let prior = env[i.saturating_sub(4)..i]
            .iter()
            .copied()
            .fold(0.0001, f32::max);
        let peak = env[i..i + 5].iter().copied().fold(0., f32::max);
        if peak < floor.max(0.001) || peak < prior * 2.6 || env[i] < peak * 0.23 {
            continue;
        }
        skip = i + 7;
        let start_s = start.max(0.);
        if notes
            .iter()
            .any(|n| n.pitch == 36 && (n.start_s - start_s).abs() < 0.065)
        {
            continue;
        }
        notes.push(DetectedNote{start_s,end_s:(start_s+0.09).min(duration),pitch:36,role:"drums".into(),instrument:"kick".into(),
            velocity:(115.+28.*peak.log10()).clamp(32.,120.) as u32,confidence:0.72,alternatives:vec![45],
            evidence:json!({"instrument_basis":"分离鼓组低频包络上升，可能混有通鼓","instrument_confidence":0.64,"rise_db":20.*(peak/prior).log10()})});
    }
    notes.sort_by(|a, b| a.start_s.total_cmp(&b.start_s).then(a.pitch.cmp(&b.pitch)));
}
