//! 离线修复。选区和上下文均使用原采样率，时域与频域只回写选区内的差值。
use crate::project::{Result, ensure};
use rustfft::{Fft, FftPlanner, num_complex::Complex32};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{f32::consts::TAU, ops::Range, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RepairMode {
    Declick,
    Dehum50,
    Dehum60,
    Denoise,
    Declip,
    Spectral,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Repair {
    pub start_frame: u64,
    pub end_frame: u64,
    pub low_hz: f64,
    pub high_hz: f64,
    pub strength: f64,
    pub mode: RepairMode,
}

fn validate_pcm(pcm: &[f32], rate: u32, channels: usize) -> Result<usize> {
    ensure(
        rate > 0
            && matches!(channels, 1 | 2)
            && !pcm.is_empty()
            && pcm.len().is_multiple_of(channels),
        "音频修复需要完整的单声道或双声道采样",
    )?;
    ensure(pcm.iter().all(|s| s.is_finite()), "音频含非有限采样")?;
    Ok(pcm.len() / channels)
}

fn window_size(rate: u32) -> usize {
    (rate as usize / 32).clamp(256, 16384).next_power_of_two()
}

fn hann(i: usize, size: usize) -> f32 {
    0.5 - 0.5 * (TAU * i as f32 / size as f32).cos()
}

struct Spectrum {
    window: Vec<f32>,
    forward: Arc<dyn Fft<f32>>,
    scratch: Vec<Complex32>,
}

impl Spectrum {
    fn new(size: usize) -> Self {
        let forward = FftPlanner::new().plan_fft_forward(size);
        Self {
            window: (0..size).map(|i| hann(i, size)).collect(),
            scratch: vec![Complex32::default(); forward.get_inplace_scratch_len()],
            forward,
        }
    }

    fn read(&mut self, samples: &[f32], offset: isize, block: &mut [Complex32]) {
        for (i, bin) in block.iter_mut().enumerate() {
            let sample = samples
                .get((offset + i as isize) as usize)
                .copied()
                .unwrap_or(0.0);
            *bin = Complex32::new(sample * self.window[i], 0.0);
        }
        self.forward.process_with_scratch(block, &mut self.scratch);
    }
}

pub(crate) fn spectrogram(pcm: &[f32], rate: u32, channels: usize) -> Result<serde_json::Value> {
    const COLUMNS: usize = 256;
    const ROWS: usize = 128;
    let frames = validate_pcm(pcm, rate, channels)?;
    let size = window_size(rate);
    let mut spectrum = Spectrum::new(size);
    let mut block = vec![Complex32::default(); size];
    let mut peaks = vec![0.0f32; COLUMNS * ROWS];
    // 每列保留整列时间内的频带峰值，单独分析两声道，避免反相抵消。
    for ch in 0..channels {
        let samples: Vec<_> = pcm.iter().skip(ch).step_by(channels).copied().collect();
        for col in 0..COLUMNS {
            let start = col * frames / COLUMNS;
            let span = (col + 1) * frames / COLUMNS - start;
            let count = span.div_ceil(size / 2).max(1);
            for j in 0..count {
                let center = start + (2 * j + 1) * span / (2 * count);
                spectrum.read(&samples, center as isize - size as isize / 2, &mut block);
                for (k, bin) in block[..=size / 2].iter().enumerate() {
                    let row = (k * ROWS / (size / 2)).min(ROWS - 1);
                    let peak = &mut peaks[row * COLUMNS + col];
                    let scale = if k == 0 || k == size / 2 { 0.5 } else { 1.0 };
                    *peak = peak.max(bin.norm_sqr() * scale * scale);
                }
            }
        }
    }
    let levels: Vec<_> = peaks
        .into_iter()
        .map(|p| {
            let db = 20.0 * (4.0 * p.sqrt() / size as f32).log10();
            ((db + 96.0) * (255.0 / 96.0)).round() as u8
        })
        .collect();
    Ok(serde_json::json!({
        "columns": COLUMNS, "rows": ROWS, "levels": levels,
        "maxHz": rate as f64 / 2.0, "frames": frames,
    }))
}

// 仅在突升和突降均明显超过邻近波形的正常斜率时桥接短脉冲。
fn declick(x: &[f32], range: Range<usize>, rate: u32, delta: &mut [f32]) {
    let slope = |s: &[f32]| {
        s.windows(2).map(|p| (p[1] - p[0]).abs()).sum::<f32>()
            / s.len().saturating_sub(1).max(1) as f32
    };
    let mut i = range.start.max(1);
    while i < range.end {
        let jump = x[i] - x[i - 1];
        if jump.abs() > 0.002 && jump.abs() > 7.0 * slope(&x[i.saturating_sub(10)..i]) {
            let limit = (i + (rate as usize / 1000).max(1))
                .min(range.end)
                .min(x.len() - 1);
            if let Some(end) = (i + 1..=limit).find(|&j| {
                let back = x[j - 1] - x[j];
                jump * back > 0.0
                    && back.abs() > jump.abs() * 0.5
                    && (x[j] - x[i - 1]).abs() < jump.abs() * 0.5
                    && back.abs() > 7.0 * slope(&x[j..(j + 10).min(x.len())])
            }) {
                for k in i..end {
                    let t = (k - i + 1) as f32 / (end - i + 1) as f32;
                    delta[k - range.start] = x[i - 1] + t * (x[end] - x[i - 1]) - x[k];
                }
                i = end;
            }
        }
        i += 1;
    }
}

// 从平顶两侧未削波的斜率做 Hermite 插值。超过 5 ms 的平台缺乏可靠曲率。
fn declip(x: &[f32], range: Range<usize>, rate: u32, delta: &mut [f32]) {
    let mut i = range.start.max(2);
    while i < range.end {
        let sign = x[i].signum();
        let peak = x[i].abs();
        let mut end = i + 1;
        while end < x.len() && (x[end] - x[i]).abs() <= 1e-6 {
            end += 1;
        }
        if peak > 0.01
            && (2..=rate as usize / 200).contains(&(end - i))
            && end <= range.end
            && end + 1 < x.len()
            && sign * x[i - 1] < peak
            && sign * x[end] < peak
        {
            let width = (end - i + 1) as f32;
            let left = sign * x[i - 1];
            let right = sign * x[end];
            let rise = (left - sign * x[i - 2]) * width;
            let fall = (right - sign * x[end + 1]) * width;
            if rise > 0.0 && fall > 0.0 {
                for k in i..end {
                    let t = (k - i + 1) as f32 / width;
                    let height = left
                        + (right - left) * t * t * (3.0 - 2.0 * t)
                        + t * (1.0 - t) * ((1.0 - t) * rise + t * fall);
                    delta[k - range.start] = sign * height.clamp(peak, 1.5 * peak) - x[k];
                }
            }
        }
        i = end;
    }
}

// 200 ms 恰含整数个 50/60 Hz 周期，逐窗估计各谐波的幅度与相位。
fn dehum(x: &[f32], range: Range<usize>, rate: u32, spec: &Repair, delta: &mut [f32]) {
    let base = if spec.mode == RepairMode::Dehum50 {
        50
    } else {
        60
    };
    let size = (rate as usize / 5).min(x.len());
    if size < 4 || size * base < 2 * rate as usize {
        return;
    }
    let hop = size / 2;
    let window: Vec<_> = (0..size)
        .map(|i| hann(i, size) * (4.0 / size as f32))
        .collect();
    for h in 1..=8 {
        let hz = (base * h) as f64;
        if !(spec.low_hz..=spec.high_hz).contains(&hz) {
            continue;
        }
        let phase: Vec<_> = (0..size)
            .map(|i| {
                Complex32::from_polar(
                    1.0,
                    (std::f64::consts::TAU * hz * i as f64 / rate as f64) as f32,
                )
            })
            .collect();
        for center in (range.start..range.end + hop).step_by(hop) {
            let start = center.saturating_sub(hop).min(x.len() - size);
            let tone: Complex32 = (0..size)
                .map(|i| phase[i] * (x[start + i] * window[i]))
                .sum();
            if tone.norm_sqr() < 1e-12 {
                continue;
            }
            for k in center.saturating_sub(hop).max(range.start)..(center + hop).min(range.end) {
                let weight = 1.0 - k.abs_diff(center) as f32 / hop as f32;
                delta[k - range.start] -= weight * (tone * phase[k - start].conj()).re;
            }
        }
    }
}

// 只从选区外读取连续两窗。按实测相位增量延伸每个频点，缺一侧时使用另一侧。
fn prediction(
    x: &[f32],
    spectrum: &mut Spectrum,
    boundary: usize,
    left: bool,
    first: isize,
) -> Vec<(Complex32, Complex32)> {
    let size = spectrum.window.len();
    let hop = size / 4;
    let available = if left { boundary } else { x.len() - boundary };
    if available < size + hop {
        return Vec::new();
    }
    let anchor = if left { boundary - size } else { boundary };
    let neighbor = if left { anchor - hop } else { anchor + hop };
    let mut a = vec![Complex32::default(); size];
    let mut b = a.clone();
    spectrum.read(x, anchor as isize, &mut a);
    spectrum.read(x, neighbor as isize, &mut b);
    let distance = (first - anchor as isize) as f64 / hop as f64;
    (0..=size / 2)
        .map(|k| {
            let phase = if left {
                a[k] * b[k].conj()
            } else {
                b[k] * a[k].conj()
            }
            .arg() as f64;
            let expected = std::f64::consts::TAU * k as f64 / 4.0;
            let cycles = ((expected - phase) / std::f64::consts::TAU).round();
            let initial = ((phase + cycles * std::f64::consts::TAU) * distance)
                .rem_euclid(std::f64::consts::TAU) as f32;
            (
                a[k] * Complex32::from_polar(1.0, initial),
                Complex32::from_polar(1.0, phase as f32),
            )
        })
        .collect()
}

fn spectral_delta(
    x: &[f32],
    range: Range<usize>,
    rate: u32,
    spec: &Repair,
    delta: &mut [f32],
) -> Result<()> {
    let mut size = window_size(rate);
    if spec.mode == RepairMode::Spectral {
        let context = range.start.max(x.len() - range.end);
        ensure(
            context >= 160,
            "局部频谱修补需在选区前或后保留至少 160 帧原声",
        )?;
        while size + size / 4 > context {
            size /= 2;
        }
    }
    let hop = size / 4;
    let low = (spec.low_hz * size as f64 / rate as f64).ceil() as usize;
    let high = (spec.high_hz * size as f64 / rate as f64).floor() as usize;
    ensure(low <= high, "频带过窄，请扩大频率选区")?;
    let mut spectrum = Spectrum::new(size);
    let inverse = FftPlanner::new().plan_fft_inverse(size);
    spectrum.scratch.resize(
        spectrum
            .scratch
            .len()
            .max(inverse.get_inplace_scratch_len()),
        Complex32::default(),
    );
    let first = range.start as isize - (3 * hop) as isize;
    let (mut left, mut right) = if spec.mode == RepairMode::Spectral {
        (
            prediction(x, &mut spectrum, range.start, true, first),
            prediction(x, &mut spectrum, range.end, false, first),
        )
    } else {
        (Vec::new(), Vec::new())
    };
    let mut block = vec![Complex32::default(); size];
    let mut diff = block.clone();
    for at in (first..range.end as isize).step_by(hop) {
        spectrum.read(x, at, &mut block);
        let t = if left.is_empty() {
            1.0
        } else if right.is_empty() {
            0.0
        } else {
            ((at + size as isize / 2 - range.start as isize) as f32 / range.len() as f32)
                .clamp(0.0, 1.0)
        };
        diff.fill(Complex32::default());
        for k in low..=high {
            diff[k] = match spec.mode {
                RepairMode::Spectral => {
                    let mut estimate = Complex32::default();
                    for (prediction, weight) in [(&mut left, 1.0 - t), (&mut right, t)] {
                        if let Some((bin, step)) = prediction.get_mut(k) {
                            estimate += *bin * weight;
                            *bin *= *step;
                        }
                    }
                    estimate - block[k]
                }
                RepairMode::Denoise => {
                    // 用邻频能量中位数估计宽带底噪，窄带谐波不会抬高整窗阈值。
                    let mut powers: [f32; 9] = std::array::from_fn(|i| {
                        block[(k + i * 2).saturating_sub(8).min(size / 2)].norm_sqr()
                    });
                    powers.sort_unstable_by(f32::total_cmp);
                    let noise = 3.0 * powers[4];
                    -block[k] * (noise / (block[k].norm_sqr() + noise + 1e-25))
                }
                _ => block[k],
            };
            if k != 0 && k != size / 2 {
                diff[size - k] = diff[k].conj();
            }
        }
        inverse.process_with_scratch(&mut diff, &mut spectrum.scratch);
        // 四倍重叠的周期 Hann 窗平方和为 3/2。
        let start = range.start.max(at.max(0) as usize);
        let end = range.end.min((at + size as isize) as usize);
        for k in start..end {
            let i = (k as isize - at) as usize;
            delta[k - range.start] += diff[i].re * spectrum.window[i] / (1.5 * size as f32);
        }
    }
    Ok(())
}

pub(crate) fn apply(pcm: &mut [f32], rate: u32, channels: usize, spec: &Repair) -> Result<usize> {
    let frames = validate_pcm(pcm, rate, channels)?;
    let nyquist = rate as f64 / 2.0;
    ensure(
        spec.start_frame < spec.end_frame && spec.end_frame <= frames as u64,
        "音频修复选区超出片段",
    )?;
    ensure(
        spec.low_hz >= 0.0 && spec.low_hz < spec.high_hz && spec.high_hz <= nyquist,
        "修复频带需在 0 到采样率一半之间",
    )?;
    ensure(
        spec.strength > 0.0 && spec.strength <= 1.0,
        "音频修复强度需大于 0 且不超过 1",
    )?;
    let range = spec.start_frame as usize..spec.end_frame as usize;
    let mut result = vec![0.0; range.len() * channels];
    for ch in 0..channels {
        let x: Vec<_> = pcm.iter().skip(ch).step_by(channels).copied().collect();
        let mut delta = vec![0.0; range.len()];
        match spec.mode {
            RepairMode::Dehum50 | RepairMode::Dehum60 => {
                dehum(&x, range.clone(), rate, spec, &mut delta)
            }
            RepairMode::Denoise | RepairMode::Spectral => {
                spectral_delta(&x, range.clone(), rate, spec, &mut delta)?
            }
            RepairMode::Declick | RepairMode::Declip => {
                if spec.mode == RepairMode::Declick {
                    declick(&x, range.clone(), rate, &mut delta);
                } else {
                    declip(&x, range.clone(), rate, &mut delta);
                }
                if spec.low_hz > 0.0 || spec.high_hz < nyquist {
                    let raw = std::mem::replace(&mut delta, vec![0.0; range.len()]);
                    spectral_delta(&raw, 0..range.len(), rate, spec, &mut delta)?;
                }
            }
        }
        let fade = if matches!(spec.mode, RepairMode::Declick | RepairMode::Declip) {
            0
        } else {
            (rate as usize / 250).min(range.len() / 8)
        };
        for (i, change) in delta.into_iter().enumerate() {
            let edge = if range.start > 0 { i.min(fade) } else { fade };
            let edge = if range.end < frames {
                edge.min(range.len() - 1 - i)
            } else {
                edge
            };
            let gain = if edge < fade {
                hann(edge, 2 * fade)
            } else {
                1.0
            };
            result[i * channels + ch] = x[range.start + i] + change * gain * spec.strength as f32;
        }
    }
    ensure(result.iter().all(|s| s.is_finite()), "修复产生非有限采样")?;
    let selected = &mut pcm[range.start * channels..range.end * channels];
    let changed = selected
        .chunks_exact(channels)
        .zip(result.chunks_exact(channels))
        .filter(|(a, b)| a != b)
        .count();
    selected.copy_from_slice(&result);
    Ok(changed)
}
