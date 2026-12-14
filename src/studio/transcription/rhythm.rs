use rustfft::{FftPlanner, num_complex::Complex32};
use serde_json::{Value, json};

const FPS: usize = 200;
const MIN: usize = 54;
const MAX: usize = 267;

fn rounded(x: f32) -> f64 {
    (x * 1000.).round() as f64 / 1000.
}

#[derive(Clone, Copy)]
struct Hit {
    frame: usize,
    strength: f32,
    bass: f32,
}

// 每 5 ms 取一次正向谱通量。分开保留低频重音，避免把高频打击声直接当成小节首拍。
fn detect(samples: &[f32], rate: usize, frames: usize) -> Vec<Hit> {
    let size = (rate / 32).max(32).next_power_of_two();
    let window: Vec<_> = (0..size)
        .map(|i| {
            (std::f32::consts::PI * i as f32 / size as f32)
                .sin()
                .powi(2)
        })
        .collect();
    let fft = FftPlanner::new().plan_fft_forward(size);
    let mut data = vec![Complex32::default(); size];
    let mut scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
    let mut previous = vec![0.0f32; (12000 * size / rate).min(size / 2)];
    let mut current = previous.clone();
    let mut flux = Vec::with_capacity(frames);
    let mut low = Vec::with_capacity(frames);
    for frame in 0..frames {
        let center = frame * rate / FPS;
        for (i, sample) in data.iter_mut().enumerate() {
            let x = samples
                .get((center + i).wrapping_sub(size / 2))
                .copied()
                .unwrap_or(0.);
            *sample = Complex32::new(x * window[i], 0.);
        }
        fft.process_with_scratch(&mut data, &mut scratch);
        let (mut onset, mut bass) = (0., 0.);
        // 在相邻频格中取上帧最大值，压制长音漂移和颤音反复触发起音。
        let (mut total, mut increase) = (0., 0.);
        for k in 0..previous.len() {
            let magnitude = data[k].norm();
            let last = previous[k.saturating_sub(1)]
                .max(previous[k])
                .max(previous[(k + 1).min(previous.len() - 1)]);
            let delta = (magnitude.sqrt() - previous[k].sqrt()).max(0.);
            onset += delta;
            if k * rate < 180 * size {
                bass += delta;
            }
            current[k] = magnitude;
            total += magnitude;
            increase += (magnitude - last).max(0.);
        }
        std::mem::swap(&mut previous, &mut current);
        if increase < total * 0.02 {
            onset = 0.;
        }
        // 左边缘缺少历史半窗，按窗长降低第一帧的权重。
        flux.push(if frame == 0 {
            onset * rate as f32 / (size * FPS) as f32 * 2.
        } else {
            onset
        });
        low.push(bass);
    }
    let mean = flux.iter().sum::<f32>() / frames as f32;
    let mut hits = Vec::new();
    for (i, &value) in flux.iter().enumerate() {
        if value <= mean * 0.45
            || i + 2 >= frames
            || flux[i.saturating_sub(8)..i].iter().any(|v| *v >= value)
            || flux[i + 1..(i + 9).min(frames)].iter().any(|v| *v > value)
        {
            continue;
        }
        let local = &flux[i.saturating_sub(35)..(i + 36).min(frames)];
        let floor = local.iter().sum::<f32>() / local.len() as f32;
        if value > 1.28 * floor {
            hits.push(Hit {
                frame: (i + 1).min(frames - 1),
                strength: value - floor,
                bass: low[i.saturating_sub(2)..(i + 5).min(frames)]
                    .iter()
                    .copied()
                    .fold(0., f32::max),
            });
        }
    }
    if !hits.is_empty() {
        let mut strengths: Vec<_> = hits.iter().map(|h| h.strength).collect();
        let top = *strengths
            .select_nth_unstable_by(hits.len() * 9 / 10, f32::total_cmp)
            .1;
        if top < mean {
            return Vec::new();
        }
        let bass = hits.iter().map(|h| h.bass).fold(1e-6, f32::max);
        for h in &mut hits {
            h.strength = (h.strength / top).min(1.4) / 1.4;
            h.bass /= bass;
        }
    }
    hits
}

// 在拍点与拍长的联合空间求最优路径，允许漏拍；速度变化惩罚只作用在相邻拍长之间。
fn track(hits: &[Hit], frames: usize) -> Vec<usize> {
    let mut support = vec![0.0f32; frames];
    for h in hits {
        for i in h.frame.saturating_sub(8)..(h.frame + 9).min(frames) {
            let distance = i.abs_diff(h.frame) as f32;
            let weight = (0.8 * h.strength + 0.2 * h.bass).sqrt();
            support[i] = support[i].max(weight / (1. + distance * distance / 18.));
        }
    }
    let mut last = vec![[0u16; MAX + 1]; frames];
    let mut scores = vec![[0f32; MAX + 1]; MAX + 1];
    let mut best = (0., 0, 0);
    let mut broad = [(0., 0); MAX + 1];
    let mut bias = [0.; MAX + 1];
    for p in MIN..=MAX {
        let bpm = 60. * FPS as f32 / p as f32;
        bias[p] = (p as f32 / 100.).sqrt() / (1. + 0.75 * (bpm / 115.).ln().powi(2));
    }
    for (i, &value) in support.iter().enumerate() {
        let slot = i % (MAX + 1);
        broad[slot] = (0., 0);
        for p in MIN..=MAX {
            let mut prev = (0., 0);
            if i >= p {
                let source = (i - p) % (MAX + 1);
                let (top, index) = broad[source];
                if top > 1.55 {
                    prev = (top - 1.55, index);
                }
                for q in (p - p / 6).max(MIN)..=(p + p / 6).min(MAX) {
                    let change = (p as f32 - q as f32) / p as f32;
                    let score = scores[source][q] - 56. * change * change;
                    if score > prev.0 {
                        prev = (score, q);
                    }
                }
            }
            let score = prev.0 + value * bias[p] - 0.20;
            last[i][p] = prev.1 as u16;
            scores[slot][p] = score;
            if score > broad[slot].0 {
                broad[slot] = (score, p);
            }
            if score > best.0 {
                best = (score, i, p);
            }
        }
    }
    let (_, mut i, mut p) = best;
    let mut beats = vec![];
    while p != 0 {
        beats.push(i);
        let next = last[i][p] as usize;
        i = i.saturating_sub(p);
        p = next;
    }
    beats.reverse();
    beats
}

fn median(samples: &mut [f32]) -> f32 {
    *samples
        .select_nth_unstable_by(samples.len() / 2, f32::total_cmp)
        .1
}

fn meter(accents: &[f32], confidence: f32) -> (Option<&'static str>, usize, usize, Vec<Value>) {
    let mut choices = Vec::new();
    for (size, name) in [(4, "4/4"), (3, "3/4"), (2, "2/4")] {
        if accents.len() < size * 2 {
            continue;
        }
        let mut best = (0., 0);
        for phase in 0..size {
            let mut differences = vec![];
            for bar in accents.chunks_exact(size) {
                let weak = (bar.iter().sum::<f32>() - bar[phase]) / (size - 1) as f32;
                differences.push((bar[phase] - weak) / (bar[phase] + weak + 0.15));
            }
            let mean = differences.iter().sum::<f32>() / differences.len() as f32;
            let score = 0.65 * mean + 0.35 * median(&mut differences);
            if score > best.0 {
                best = (score, phase);
            }
        }
        choices.push((name, size, best.1, (best.0 * 2.5).min(1.) * confidence));
    }
    choices.sort_by(|a, b| b.3.total_cmp(&a.3));
    let candidates = choices
        .iter()
        .map(|(name, _, _, score)| json!({"meter":name,"confidence":rounded(*score)}))
        .collect();
    match choices.first() {
        Some(&(name, size, phase, score)) if score >= 0.16 => (Some(name), size, phase, candidates),
        _ => (None, 1, 0, candidates),
    }
}

pub(super) fn analyze(samples: &[f32], rate: u32) -> Value {
    let mut out = json!({
        "bpm":null,"confidence":0.0,"beats":[],"downbeats":[],"beat_strengths":[],
        "meter":null,"meter_candidates":[],"tempo_candidates":[],"tempo_map":[],
        "tempo_trend":null,"swing":null,"timing_deviations_ms":[],"onsets":[]
    });
    if rate == 0 || !samples.iter().any(|x| x.abs() > 0.0001) {
        return out;
    }
    let frames = (samples.len() * FPS).div_ceil(rate as usize);
    let hits = detect(samples, rate as usize, frames);
    let seconds = |frame: usize| rounded(frame as f32 / FPS as f32);
    out["onsets"] = Value::Array(
        hits.iter()
            .map(|h| json!({"seconds":seconds(h.frame),"strength":rounded(h.strength)}))
            .collect(),
    );
    if hits.len() < 4 {
        return out;
    }
    let beats = track(&hits, frames);
    let n = beats.len();
    if n < 4 {
        return out;
    }
    let near: Vec<_> = beats
        .iter()
        .map(|&i| {
            hits.iter()
                .filter(|h| i.abs_diff(h.frame) <= 7)
                .min_by_key(|h| i.abs_diff(h.frame))
        })
        .collect();
    let accents: Vec<_> = near
        .iter()
        .map(|h| h.map_or(0., |h| 0.7 * h.strength + 0.3 * h.bass))
        .collect();
    let supported = near.iter().flatten().count() as f32 / n as f32;
    let intervals: Vec<_> = beats.windows(2).map(|w| (w[1] - w[0]) as f32).collect();
    let mean = intervals.iter().sum::<f32>() / (n - 1) as f32;
    let curvature = intervals
        .windows(2)
        .map(|w| ((w[0] - w[1]) / mean).abs().min(0.12))
        .sum::<f32>()
        / (n - 2) as f32;
    let chance = (14. * hits.len() as f32 / frames as f32).min(0.75);
    let confidence = (((supported - chance) / (1. - chance)).clamp(0., 1.)
        * (n as f32 / 10.).sqrt().min(1.)
        / (1. + 8. * curvature))
        .min(0.99);
    if confidence < 0.60 {
        return out;
    }
    let bpm = 60. * FPS as f32 / mean;
    let even = accents.iter().step_by(2).sum::<f32>();
    let odd = accents.iter().skip(1).step_by(2).sum::<f32>();
    let half = even.max(odd) / (even + odd);
    let mut tempos = [
        (bpm, confidence),
        (bpm * 0.5, confidence * half),
        (bpm * 2., confidence * 0.25),
    ];
    let mut subdivisions = vec![];
    for w in beats.windows(2) {
        let phase = |h: &Hit| (h.frame as f32 - w[0] as f32) / (w[1] - w[0]) as f32;
        if let Some(h) = hits
            .iter()
            .filter(|h| (0.38..=0.76).contains(&phase(h)))
            .max_by(|a, b| a.strength.total_cmp(&b.strength))
        {
            subdivisions.push(phase(h));
        }
    }
    if subdivisions.len() >= 3 && subdivisions.len() * 3 >= n - 1 {
        let ratio = median(&mut subdivisions);
        let close = subdivisions
            .iter()
            .filter(|&&r| (r - ratio).abs() < 0.055)
            .count();
        if close * 3 >= subdivisions.len() * 2 {
            out["swing"] = json!(rounded(ratio));
        }
        let middle = subdivisions
            .iter()
            .filter(|&&r| (r - 0.5).abs() < 0.055)
            .count();
        tempos[2].1 = confidence * (0.25 + 0.55 * middle as f32 / (n - 1) as f32);
    }
    tempos.sort_by(|a, b| b.1.total_cmp(&a.1));
    let (meter_name, size, phase, candidates) = meter(&accents, confidence);
    let mut map = vec![];
    let mut deviations = vec![];
    let local_period = |i: usize| {
        let lo = i.saturating_sub(2);
        let hi = (i + 2).min(n - 1);
        (beats[hi] - beats[lo]) as f32 / (hi - lo) as f32
    };
    for (i, &frame) in beats.iter().enumerate() {
        if i % 4 == 0 && i < n - 1 {
            map.push(
                json!({"seconds":seconds(frame),"bpm":rounded(60.*FPS as f32/local_period(i))}),
            );
        }
        let center = if i == 0 || i == n - 1 {
            frame as f32
        } else {
            (beats[i - 1] + beats[i + 1]) as f32 / 2.
        };
        deviations.push(near[i].map(|h| rounded((h.frame as f32 - center) * 1000. / FPS as f32)));
    }
    let span = n / 4;
    let change = (beats[span] - beats[0]) as f32 / (beats[n - 1] - beats[n - 1 - span]) as f32;
    let trend = if change > 1.05 {
        "accelerating"
    } else if change < 0.95 {
        "slowing"
    } else if (0..n).any(|i| (local_period(i) / mean - 1.).abs() > 0.06) {
        "variable"
    } else {
        "steady"
    };
    out["confidence"] = json!(rounded(confidence));
    out["bpm"] = json!(rounded(bpm));
    out["tempo_candidates"] = Value::Array(
        tempos
            .iter()
            .map(|&(b, c)| json!({"bpm":rounded(b),"confidence":rounded(c)}))
            .collect(),
    );
    out["beats"] = json!(beats.iter().copied().map(seconds).collect::<Vec<_>>());
    out["beat_strengths"] = json!(accents.into_iter().map(rounded).collect::<Vec<_>>());
    out["meter"] = json!(meter_name);
    out["meter_candidates"] = Value::Array(candidates);
    if meter_name.is_some() {
        out["downbeats"] = json!(
            beats
                .iter()
                .copied()
                .skip(phase)
                .step_by(size)
                .map(seconds)
                .collect::<Vec<_>>()
        );
    }
    out["tempo_map"] = Value::Array(map);
    out["tempo_trend"] = json!(trend);
    out["timing_deviations_ms"] = json!(deviations);
    out
}
