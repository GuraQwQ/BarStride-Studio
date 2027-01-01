use rustfft::{FftPlanner, num_complex::Complex32};
use serde_json::{Value, json};

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct DetectedNote {
    pub start_s: f64,
    pub end_s: f64,
    pub pitch: u32,
    pub velocity: u32,
    pub confidence: f32,
    pub role: String,
    pub instrument: String,
    pub alternatives: Vec<u32>,
    pub evidence: Value,
}

impl DetectedNote {
    pub(super) fn sounding_end(&self) -> f64 {
        // 对拍会把 end_s 收至松键或下一个起音，踏板仍需原声的余响终点。
        self.evidence["raw_seconds"][1].as_f64().unwrap_or(self.end_s)
    }

    pub(super) fn release(&self) -> Option<f64> {
        self.evidence["release_s"].as_f64()
            .filter(|&t| {
                let margin = if self.evidence["release_basis"] == "key_off" { 0. } else { 0.04 };
                t > self.start_s && t >= self.start_s + margin && t <= self.end_s && t <= self.sounding_end() - margin
            })
    }

    pub(super) fn review_reason(&self) -> Option<&'static str> {
        if self.evidence["alternative_voice"].is_number() { Some("voice") }
        else if self.evidence["drum_overlap"]==true { Some("drum_overlap") }
        else if self.role!="drums" && self.alternatives.iter().any(|p|p.abs_diff(self.pitch)==12) { Some("octave") }
        else if self.release().is_some() { Some("release") }
        else if self.confidence<0.6 { Some("confidence") }
        else { None }
    }
}

const PERIOD: f64 = 0.02;
const PITCHES: usize = 109; // 钢琴最高音 C8
const UPPER_OCTAVE: usize = 97;
const FIRST: usize = 28;

#[derive(Default, Clone, Copy)]
struct Tone {
    amplitude: f32,
    hz: f32,
    level: f32,
    salience: f32,
    upper: f32,
    partials: u8,
    bass: f32,
    lead: f32,
    overtones: f32,
    brightness: f32,
    pan: f32,
    series: u8,
    harmonic_parent: u8,
}

type Frame = [Tone; PITCHES];

fn frequency(pitch: usize) -> f32 {
    440. * 2f32.powf((pitch as f32 - 69.) / 12.)
}

// 将中、侧声道分别放进实部和虚部，合并对称频点的功率，避免反相信号在下混时消失。
pub(super) fn stereo_power(bins: &[Complex32], i: usize) -> f32 {
    (bins[i].norm_sqr() + bins[if i == 0 { 0 } else { bins.len() - i }].norm_sqr()) * 0.5
}

// 低频用长窗分开相邻音级，较高频用短窗保留起音。两倍补零后在峰顶插值。
fn spectrum(
    samples: &[Complex32],
    rate: f32,
    planner: &mut FftPlanner<f32>,
    frames: &mut [Frame],
    low: bool,
) {
    let len = (rate * if low { 0.185 } else { 0.092 }) as usize;
    let n = (2 * len).next_power_of_two();
    let fft = planner.plan_fft_forward(n);
    let mut scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
    let mut buf = vec![Complex32::default(); n];
    let window: Vec<_> = (0..len)
        .map(|i| (1. - (i as f32 * std::f32::consts::TAU / len as f32).cos()) * 2. / len as f32)
        .collect();
    let mut mag = vec![0f32; n / 2];
    let bin = rate / n as f32;
    let mut peaks = Vec::new();
    let mut floor = Vec::new();
    for (idx, frame) in frames.iter_mut().enumerate() {
        let center = ((idx as f64 + 0.5) * PERIOD * rate as f64).round() as usize;
        buf.fill(Complex32::default());
        for (i, w) in window.iter().enumerate() {
            if let Some(x) = samples.get((center + i).wrapping_sub(len / 2)) {
                buf[i] = x * w;
            }
        }
        fft.process_with_scratch(&mut buf, &mut scratch);
        let mut max = 0f32;
        for (i, m) in mag.iter_mut().enumerate() {
            *m = stereo_power(&buf, i).sqrt();
            max = max.max(*m);
        }
        if max < 1e-6 {
            continue;
        }
        // 宽带鼓噪声会在短窗产生许多局部峰。基频需明显高于同音区的背景中位数。
        let hz = if low { 30.0..350.0 } else { 280.0..2200.0 };
        floor.clear();
        floor.extend_from_slice(
            &mag[(hz.start / bin) as usize..((hz.end / bin) as usize).min(mag.len())],
        );
        let mid = floor.len() / 2;
        let threshold =
            (max * 0.043).max(*floor.select_nth_unstable_by(mid, f32::total_cmp).1 * 3.8);
        peaks.clear();
        for (i, w) in mag.windows(3).enumerate() {
            let [a, b, c] = [w[0], w[1], w[2]];
            if b >= max * 0.008 && b > a && b > c {
                let offset = (c - a) * 0.5 / (2. * b - a - c);
                peaks.push(((i as f32 + 1. + offset) * bin, b));
            }
        }
        for (p, tone) in frame.iter_mut().enumerate().skip(FIRST) {
            if low != (p < 62) {
                continue;
            }
            let f = frequency(p);
            if f >= rate * 0.5 {
                break;
            }
            tone.amplitude = mag.get((f / bin).round() as usize).copied().unwrap_or(0.);
            let mut h = [0.; 11];
            let mut series = 0;
            for (k, v) in h.iter_mut().enumerate() {
                let target = f * (k + 1) as f32;
                let radius = target * if k == 0 { 0.029 } else { 0.019 };
                let i = peaks.partition_point(|&(hz, _)| hz < target - radius);
                for &(hz, amp) in &peaks[i..] {
                    if hz > target + radius {
                        break;
                    }
                    if amp > *v {
                        *v = amp;
                        if k == 0 {
                            tone.hz = hz;
                        }
                        if series == k
                            && amp > max * 0.043
                            && (hz / (tone.hz * (k + 1) as f32) - 1.).abs() < 0.004
                        {
                            series += 1;
                        }
                    }
                }
                if k == 0 && *v < threshold * 0.5 {
                    break;
                }
            }
            // 密集和弦会抬高局部噪声底。仅在二、三次谐波同时支持时放宽基频门限。
            if h[0] < threshold && (h[1] < threshold || h[2] < threshold) {
                continue;
            }
            let power = h.map(|amp| ((amp / max * 100.).log10() * 0.5).max(0.));
            let mut odd = 0.;
            let upper = power[2..]
                .iter()
                .enumerate()
                .map(|(i, &a)| {
                    let hz = f * (i + 3) as f32;
                    let weight = a * (hz / 2300.).min(1.).powi(2);
                    if i % 2 == 0 {
                        odd += weight;
                    }
                    weight
                })
                .sum::<f32>();
            let base = power[0] + 0.48 * power[1] + 0.22 * power[2];
            // 从已打包的正负频点还原左右声道，避免为每个音另做频谱分析。
            let k=(tone.hz/bin).round() as usize;
            let (a,b)=(buf[k],buf[(n-k)%n].conj());
            let mid=a+b;
            let side=Complex32::new((a-b).im,(b-a).re);
            let (left,right)=((mid-side).norm(),(mid+side).norm());
            tone.pan=(right-left)/(left+right).max(1e-8);
            tone.level = h[0];
            tone.series = series as u8;
            tone.brightness = (h[1] + h[2]) / (h[0] + h[1] + h[2]);
            tone.overtones = h[2..].iter().sum();
            tone.partials = power.iter().filter(|&&v| v > 0.14).count() as u8;
            tone.upper = upper;
            // 高音区常有金属打击乐的非整数泛音。非主峰交给跨帧起音复核。
            if p >= UPPER_OCTAVE && h[0] < max * 0.5 && series < 3 {
                continue;
            }
            tone.salience = base + 0.12 * upper;
            if p <= 55 && h[0] > max * 0.17 {
                tone.bass = power[0] + 0.52 * power[1] + 0.29 * power[2] + (55 - p) as f32 * 0.012;
            }
            if p >= 50 {
                // 主奏可被较响的低音掩盖，连续的奇偶高次谐波仍能支持其基频。
                tone.lead = 0.64 * power[0] + 0.25 * power[1] + upper * 0.55 + odd * 0.95;
            }
        }
    }
}

fn suppress_harmonics(frame: &mut Frame) {
    for p in FIRST..PITCHES {
        if frame[p].level == 0. {
            continue;
        }
        for (i, offset) in [12, 19, 24, 28, 31, 34, 36].into_iter().enumerate() {
            if p < FIRST + offset {
                break;
            }
            let parent = frame[p - offset];
            let t = &mut frame[p];
            // 二次谐波有时比基频更响，需由低音的泛音列与实测频率共同支持。
            if offset == 12
                && parent.level > t.level * 0.55
                && parent.partials >= 4
                && (t.hz / (parent.hz * 2.) - 1.).abs() < 0.007
            {
                t.salience *= 0.28;
            }
            if parent.level < t.level * 0.79 {
                continue;
            }
            // 连续谐波列内按实测频率核验倍频关系，避免只凭音程削弱和弦音。
            let harmonic = (i + 2) as u8;
            if parent.series >= harmonic.max(5)
                && parent.level > t.level * 1.1
                && (t.hz / (parent.hz * harmonic as f32) - 1.).abs() < 0.004
            {
                t.salience *= 0.25;
                // 低音连续谐波列无法解释上声部的全部分音时，只降权，不否决整音。
                if t.partials <= parent.series / harmonic {
                    t.harmonic_parent = (p - offset) as u8;
                }
            }
            if offset == 12 || parent.level > t.level * 1.5 {
                t.bass *= 0.44;
                if t.lead < parent.lead * 0.85 + 0.16 {
                    t.lead *= 0.6;
                }
                // 高次谐波正好落在和弦音上时，保留足够强的独立峰。
                if (offset < 24 || parent.level > t.level * 3.)
                    && t.upper < parent.upper * 0.7 + 0.45
                {
                    t.salience *= 0.34;
                }
            }
        }
    }
}

fn smooth(frames: &[Frame], i: usize, p: usize, role: &str) -> f32 {
    let range = i.saturating_sub(3)..(i + 4).min(frames.len());
    let len = range.len() as f32;
    frames[range]
        .iter()
        .map(|f| match role {
            "lead" => f[p].lead,
            "bass" => f[p].bass,
            _ => f[p].salience,
        })
        .sum::<f32>()
        / len
}

fn attack(frames: &[Frame], p: usize, start: usize, end: usize, previous_end: usize) -> usize {
    // 起音附近基频幅值的上升沿可以校正平滑偏移。取门限前的幅值，避免把门限开关当成起音。
    let rise = |i: usize| frames[i + 1][p].amplitude - frames[i - 1][p].amplitude;
    let first = start.saturating_sub(5).max(previous_end).max(1);
    (first..(start + 6).min(end - 3))
        .filter(|&i| {
            let level = frames[i + 1][p].amplitude;
            rise(i) > level * 0.4
                && (i + 2 >= start
                    || frames[i + 1..=start]
                        .iter()
                        .all(|f| f[p].amplitude > level * 0.5))
        })
        .max_by(|&a, &b| rise(a).total_cmp(&rise(b)))
        .unwrap_or(start)
}

fn emit(
    frames: &[Frame],
    p: usize,
    role: &str,
    start: usize,
    end: usize,
    duration: f64,
    notes: &mut Vec<DetectedNote>,
) {
    if end - start < 4 {
        return;
    }
    let span = &frames[start..end];
    let t = span
        .iter()
        .map(|f| f[p])
        .max_by(|a, b| a.level.total_cmp(&b.level))
        .unwrap();
    let count = span.iter().filter(|f| f[p].level > 0.).count();
    if count < 3 || (role == "accompaniment" && count < 5 && t.partials < 5) {
        return;
    }
    // 短暂共享泛音不能截断主线，需同起音且大部分有效帧都跟随同一低音。
    let parent = t.harmonic_parent as usize;
    if role == "lead"
        && parent != 0
        && span[..3].iter().any(|f| f[parent].level > 0.)
        && (start < 3
            || frames[start - 3][parent].amplitude < frames[start + 1][parent].amplitude * 0.5)
        && span.iter().filter(|f| f[p].harmonic_parent == t.harmonic_parent).count() * 4 >= count * 3
    {
        return;
    }
    // 同起音且长期锁定低音倍频的孤立弱峰，不重复记作上方伴奏。
    if role == "accompaniment" && t.partials <= 2 {
        for (offset,multiple) in [(12,2.),(24,4.)] {
            if p<FIRST+offset || start>=3 && frames[start-3][p-offset].amplitude>=frames[start+1][p-offset].amplitude*0.5 {continue;}
            let locked = span.iter().filter(|f| {
                let low = f[p-offset];
                low.partials >= if offset==12 {3} else {4} && low.level > f[p].level * 2.
                    && f[p].level > 0.
                    && (f[p].hz / (multiple * low.hz) - 1.).abs() < 0.005
            }).count();
            if locked * 4 >= count * 3 {return;}
        }
    }
    // 平滑窗被其他声部打断后，仍在衰减的尾音不应投影为新的音头。
    if start >= 6
        && t.bass == 0.
        && notes.last().is_some_and(|n| {
            n.pitch == p as u32
                && n.end_s >= (start - 6) as f64 * PERIOD
                && n.start_s < start as f64 * PERIOD
        })
    {
        let before = &frames[start - 6..start - 1];
        let peak = span
            .iter()
            .take(6)
            .map(|f| f[p].amplitude)
            .fold(0f32, f32::max);
        if peak > 0.
            && before.iter().all(|f| f[p].amplitude >= peak * 0.85)
            && before.iter().all(|f| f[p].overtones >= t.overtones * 0.75)
            && before
                .iter()
                .any(|f| f[p].level > 0. && (f[p].hz / t.hz - 1.).abs() < 0.012)
        {
            return;
        }
    }
    let upper = span.iter().map(|f| f[p].upper).sum::<f32>() / count as f32;
    let confidence = (0.25
        + 0.25 * count as f32 / span.len() as f32
        + 0.22 * (count as f32 / 12.).min(1.)
        + 0.03 * t.partials as f32)
        .min(0.96);
    let early = span.iter().take(4).map(|f| f[p].level).fold(0f32, f32::max);
    let late = span
        .iter()
        .rev()
        .take(4)
        .map(|f| f[p].level)
        .fold(0f32, f32::max);
    let decay_db = 20. * ((early + 1e-7) / (late + 1e-7)).log10();
    // 同音高证据和音源身份分别计分。混音中同一时刻的几个亮峰不足以确定是钢琴。
    let stable = span.iter().filter(|f| f[p].level >= 0.35 * t.level).count();
    let spread = span
        .iter()
        .filter(|f| f[p].level > 0.)
        .map(|f| (1200. * (f[p].hz / t.hz).log2()).abs())
        .fold(0f32, f32::max);
    let sustained = count >= 10 && stable * 4 >= count * 3 && decay_db < 6.;
    let harmonic = span.iter().filter(|f| f[p].series >= 3).count() * 2 >= count;
    let (instrument, others, basis) = match role {
        "bass" if sustained && t.brightness < 0.18 => (
            "synth_bass",
            ["bass", "electric_bass"],
            "sustained_fundamental",
        ),
        "bass" if harmonic && decay_db > 4. => {
            ("electric_bass", ["bass", "synth_bass"], "plucked_harmonics")
        }
        "bass" => ("bass", ["electric_bass", "synth_bass"], "register"),
        _ if sustained && harmonic && t.partials >= 5 => (
            "bowed_strings",
            ["synth_pad", "electric_guitar"],
            "sustained_harmonics",
        ),
        _ if sustained => ("synth_pad", ["bowed_strings", "pitched"], "sustained_tone"),
        _ if harmonic && t.partials >= 6 && t.brightness > 0.45 => (
            "electric_guitar",
            ["synth_lead", "piano"],
            "bright_harmonics",
        ),
        _ if decay_db > 6. && count >= 7 && early > t.level * 0.75 && t.partials >= 2 => {
            ("piano", ["electric_piano", "plucked"], "early_peak_decay")
        }
        _ if role == "lead" && upper > 0.8 => {
            ("synth_lead", ["electric_guitar", "pitched"], "bright_lead")
        }
        _ => ("pitched", ["keyboard", "synth"], "insufficient"),
    };
    let risk = if spread > 35. {
        Some("pitch_drift")
    } else if count < 7 {
        Some("short_fragment")
    } else if instrument == "pitched" || instrument == "bass" {
        Some("unresolved_family")
    } else if !harmonic && t.partials >= 3 {
        Some("shared_partials")
    } else {
        None
    };
    let mut alternatives = Vec::new();
    for q in [p - 12, p + 12] {
        // 立体声钢琴的泛音也可能偏向另一侧。声像分歧只提示复听，不据此新增音符。
        if q < PITCHES && span.iter().filter(|f| f[q].level > t.level * 0.6
            || (f[p].pan-f[q].pan).abs()>0.45 && f[q].level>t.level*0.25).count() * 2 >= count {
            alternatives.push(q as u32);
        }
    }
    // 基频仍有余响、高次谐波相对基频突然衰减，才推测松键。整体自然衰减不截短音符。
    let release = span.windows(11).enumerate().filter_map(|(i,w)| {
        let energy=|a:&[Frame]| a.iter().fold((0.,0.),|(base,high),f|
            (base+f[p].level,high+f[p].overtones));
        let (a,b)=energy(&w[..4]);
        let (c,d)=energy(&w[6..10]);
        (a>t.level && c>a*0.25 && b>a*0.12 && d<b*0.35 && d*a<b*c*0.35)
            .then_some((i+5,b-d))
    }).max_by(|a,b|a.1.total_cmp(&b.1)).map(|(i,_)|(start+i) as f64 * PERIOD);
    let pan = span.iter().map(|f| f[p].pan*f[p].level).sum::<f32>()
        / span.iter().map(|f|f[p].level).sum::<f32>().max(1e-8);
    notes.push(DetectedNote {
        start_s: start as f64 * PERIOD,
        end_s: (end as f64 * PERIOD).min(duration),
        pitch: p as u32,
        velocity: (127. + 30. * t.level.log10()).clamp(1., 127.) as u32,
        confidence,
        role: role.into(),
        instrument: instrument.into(),
        alternatives,
        evidence: json!({"release_s":release,"frequency_hz":t.hz,"peak_dbfs":20.*t.level.log10(),
            "partials":t.partials,"upper_salience":upper,"brightness":t.brightness,"fundamental_pan":(pan*1000.).round()/1000.,
            "frames":count,"decay_db":decay_db,"harmonic_series":harmonic,"spread_cents":spread,
            "instrument_alternatives":others,"instrument_basis":basis,"instrument_risk":risk,
            "instrument_confidence":confidence*if risk.is_some(){0.3}else{0.65}}),
    });
}

// 20 ms Hann 窗每 10 ms 前进一步。低频包络独立触发，避免滚奏屏蔽同拍底鼓。
fn percussion(
    samples: &[f32],
    side: &[f32],
    rate: u32,
    planner: &mut FftPlanner<f32>,
    notes: &mut Vec<DetectedNote>,
) {
    if rate < 8000 {
        return;
    }
    let len = (rate / 50) as usize;
    let fft = planner.plan_fft_forward(len);
    let mut scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
    let mut buf = vec![Complex32::default(); len];
    let window: Vec<_> = (0..len)
        .map(|i| (1. - (i as f32 * std::f32::consts::TAU / len as f32).cos()) * 2. / len as f32)
        .collect();
    let top = (len / 2).min(240);
    let mut noise = Vec::with_capacity(top);
    let mut bands = Vec::new();
    let frames = samples.len() * 100 / rate as usize;
    for i in 0..frames {
        let center = ((2 * i + 1) * rate as usize / 200).max(len / 2);
        for (k, (z, w)) in buf.iter_mut().zip(&window).enumerate() {
            let j = (center + k).wrapping_sub(len / 2);
            *z = Complex32::new(
                samples.get(j).copied().unwrap_or_default(),
                side.get(j).copied().unwrap_or_default(),
            ) * w;
        }
        fft.process_with_scratch(&mut buf, &mut scratch);
        // 频带中位数避免单根明亮的谐波触发打击声。
        let mut floor = |range: std::ops::Range<usize>| {
            let index = range.len() / 2;
            noise.clear();
            noise.extend(range.map(|i| stereo_power(&buf, i)));
            noise.select_nth_unstable_by(index, f32::total_cmp).1.sqrt()
        };
        let high = floor(top / 2..top);
        let middle = floor(12..(top / 2).min(58));
        let low = (stereo_power(&buf, 1) + stereo_power(&buf, 2)).sqrt();
        let pitched = (3..12).map(|k|stereo_power(&buf,k)).fold(0f32,f32::max).sqrt();
        bands.push([low, middle, high, pitched]);
    }
    let first = notes.len();
    let mut next = [0; 3];
    let mut kicks = Vec::new();
    for (i, &[low, middle, high, pitched]) in bands.iter().enumerate() {
        let after = &bands[i + 1..(i + 9).min(frames)];
        if after.len() < 2 {
            break;
        }
        let baseline = |b: usize| {
            // 滚奏之间有明显能量谷，高频只取近两帧基线。
            let back = if b == 0 { 4 } else { 3 };
            bands[i.saturating_sub(back)..i.saturating_sub(1)]
                .iter()
                .map(|x| x[b])
                .fold(1e-6, f32::max)
        };
        let thump = after.iter().take(3).map(|b| b[0]).fold(low, f32::max);
        let tail = after.iter().take(3).map(|b| b[2]).sum::<f32>() / after.len().min(3) as f32;
        let ratio = tail / high.max(1e-6);
        let mid_tail = after
            .iter()
            .skip(1)
            .take(2)
            .map(|b| b[1])
            .fold(0f32, f32::max);
        // 强低音背景下，是否有持续的宽带尾音比频带间的绝对电平更有用。
        let broad = ratio >= 0.42 && high >= middle * 0.4 && low <= baseline(0) * 2.;
        let min_noise = thump * if ratio < 0.1 { 0.0015 } else { 0.00065 };
        for band in 0..3 {
            let v = bands[i][band];
            let floor = baseline(band);
            let rising_hat = band == 2 && i > 0 && high > bands[i - 1][2] * 1.7;
            let isolated_hat = rising_hat && high>floor*6. && high>middle*1.5;
            if i < next[band]
                || v < 1e-5
                || v < floor * if rising_hat { 1.4 } else { 1.9 }
                || (band != 0 && v < min_noise && !isolated_hat)
                || v < after[0][band]
                || (i > 0 && v <= bands[i - 1][band])
                || (i < 2 && v < after[1][band] * 2.)
            {
                continue;
            }
            let (pitch, instrument, alternative, onset) = match band {
                0 => {
                    // 低频必须既有快速上升又有衰减。延长的低音乐器只有起音，不能据此补底鼓。
                    let attack = bands[i.saturating_sub(3)..=i]
                        .iter()
                        .any(|x| x[2] > (low * 0.0007).max(1e-5));
                    let release = if attack { 0.72 } else { 0.52 };
                    if after.len() < 5
                        || low < pitched * 0.045
                        || low < middle * 12.
                        || low < high * 6.
                        || after[3..].iter().all(|x| x[0] > low * release)
                    {
                        continue;
                    }
                    let at = if i > 0 && bands[i - 1][0] > low * 0.28 {
                        i - 1
                    } else {
                        i
                    };
                    kicks.push(at as f64 / 100.);
                    (36, "kick", 38, at)
                }
                // 低鼓敲击也会产生中频冲击。军鼓还需要独立的中频尾音。
                1 if middle < high * 0.85
                    || mid_tail < middle * 0.15
                    || (!broad && (middle < high * 1.1 || low > middle * 22.)) =>
                {
                    continue;
                }
                1 => (38, "snare", 42, i),
                2 if (middle > high * 2.2 && (high < floor * 4. || i < next[0]))
                    || (middle > high * 1.6 && mid_tail < middle * 0.15) =>
                {
                    continue;
                }
                _ => (42, "hi_hat", 38, i),
            };
            let start_s = onset as f64 / 100.;
            let confidence = (0.3 + (v / floor).log10() * 0.23).min(0.84);
            notes.push(DetectedNote {
                start_s,
                end_s: (start_s + 0.08).min(samples.len() as f64 / rate as f64),
                pitch,
                velocity: (127. + 16. * v.log10()).clamp(1., 127.) as u32,
                confidence,
                role: "drums".into(),
                instrument: instrument.into(),
                alternatives: vec![alternative],
                evidence: json!({"high_onset_db":20.*(high.max(1e-6)/baseline(2)).log10(),
                    "high_tail_ratio":ratio,"low_peak":thump,"onset_db":20.*(v/floor).log10(),
                    "instrument_basis":(["low_decay","broad_noise","high_noise"][band]),
                    "instrument_confidence":confidence*0.8}),
            });
            next[band] = i + if band == 0 { 6 } else { 3 };
        }
    }
    // 低鼓扫频附近，短暂且缺乏独立谐波列的低音不能当作可靠的键盘或贝斯。
    let (tones, drums) = notes.split_at_mut(first);
    for n in tones {
        if n.end_s - n.start_s > 0.24 || n.evidence["harmonic_series"] == true {
            continue;
        }
        let k = kicks.partition_point(|&t| t < n.start_s - 0.12);
        let low = n.pitch <= 55 && kicks.get(k).is_some_and(|&t| t < n.start_s + 0.07);
        let j = drums.partition_point(|d| d.start_s < n.start_s - 0.1);
        let noisy = n.evidence["spread_cents"].as_f64().unwrap_or_default() > 30.
            && drums.get(j).is_some_and(|d| d.start_s <= n.start_s + 0.04);
        if low || noisy {
            n.evidence["drum_overlap"] = json!(true);
            n.evidence["instrument_risk"] = json!("drum_overlap");
            n.evidence["instrument_confidence"] = json!(0.1);
            n.confidence *= 0.35;
        }
    }
}

// 另一声部短暂盖住本音时，需要逐帧基频和电平都连续，不能跨过休止或重新起音。
fn continued(frames: &[Frame], p: usize, stop: usize, start: usize) -> bool {
    if stop < 2 || !(1..=25).contains(&start.saturating_sub(stop)) {
        return false;
    }
    let seam = &frames[stop - 2..start + 2];
    let peak = seam.iter().map(|f| f[p].level).fold(0f32, f32::max);
    peak > 0.
        && seam
            .iter()
            .all(|f| f[p].level >= peak * 0.55 && (f[p].hz / seam[0][p].hz - 1.).abs() < 0.014)
}

// 平滑选声部会漏掉被掩盖的窄带音。仅补回有上升沿且连续稳定、无法用低音泛音解释的峰。
fn recover_attacks(frames: &[Frame], roles: &mut [[&'static str; PITCHES]]) {
    for p in 62..PITCHES {
        let hz = frequency(p);
        for (i, body) in frames.windows(6).enumerate() {
            let first = body[0][p];
            if first.level == 0.
                || (first.hz / hz - 1.).abs() > 0.009
                || roles[i..i + 6].iter().any(|r| !r[p].is_empty())
            {
                continue;
            }
            let peak = body.iter().map(|f| f[p].level).fold(0f32, f32::max);
            if i > 1
                && frames[i.saturating_sub(6)..i]
                    .iter()
                    .all(|f| f[p].amplitude.max(f[p].level) > peak * 0.18)
            {
                continue;
            }
            let stable = body
                .iter()
                .filter(|f| {
                    let t = f[p];
                    t.level > peak * 0.45
                        && (t.hz / first.hz - 1.).abs() < 0.006
                        && (t.partials <= 2 || t.series >= 3)
                })
                .count();
            if stable < 5
                || body
                    .iter()
                    .filter(|f| f.iter().all(|t| t.level * 0.08 < f[p].level))
                    .count()
                    < 4
            {
                continue;
            }
            let shared = body
                .iter()
                .filter(|f| {
                    (FIRST..p).any(|j| {
                        let base = f[j];
                        if base.level <= peak * 0.45 {
                            return false;
                        }
                        let ratio = f[p].hz / base.hz;
                        let order = ratio.round();
                        if !(2.0..=11.0).contains(&order) || (ratio / order - 1.).abs() >= 0.016 {
                            return false;
                        }
                        // 高阶倍频密集，需有强基频和谐波列共同支持。
                        if order > 8. {
                            return base.level > peak * 2. && base.series >= 2;
                        }
                        // 低音已稳定、上方频带此前安静时，允许独立进入的八度叠奏。
                        order != 2.
                            || i < 4
                            || !frames[i - 4..i - 1].iter().all(|old| {
                                old[j].level > base.level * 0.5 && old[p].amplitude < peak * 0.1
                            })
                    })
                })
                .count();
            if shared >= 3 {
                continue;
            }
            for r in &mut roles[i..i + 6] {
                r[p] = "accompaniment";
            }
            for (f, r) in frames[i + 6..].iter().zip(&mut roles[i + 6..]) {
                if !r[p].is_empty()
                    || f[p].level < peak * 0.2
                    || (f[p].hz / first.hz - 1.).abs() > 0.013
                {
                    break;
                }
                r[p] = "accompaniment";
            }
        }
    }
}

// 在重击拆分和鼓声判定后才收短阻尼尾音，避免改变下一音的起音搜索范围。
fn refine_damped_end(frames: &[Frame], note: &mut DetectedNote) {
    if note.release().is_some() {
        return; // 独立松键与踏板余响仍需两个时间。
    }
    let start = (note.start_s / PERIOD).round() as usize;
    let end = (note.end_s / PERIOD).round() as usize;
    let amplitude = |i: usize| frames[i][note.pitch as usize].amplitude;
    let mut after = 0f32;
    let mut tail = 0f32;
    for i in (start + 4..end.saturating_sub(4)).rev() {
        // 用未过门限的基频幅值。80 ms 后应持续减弱，若仍有 200 ms 则须进一步衰减。
        after = after.max(amplitude(i + 4));
        if i + 10 < end {
            tail = tail.max(amplitude(i + 10));
            // 长尾前的比较窗不能还处于起音上升沿，否则会把拨弦本身当成止音。
            if amplitude(i - 2) > amplitude(i - 4) * 1.1 {
                continue;
            }
        }
        let level = amplitude(i);
        if level <= 1e-6
            || amplitude(i + 4) >= level * 0.4
            || after > level * 0.6
            || tail > level * 0.15
        {
            continue;
        }
        // 相邻 80 ms 窗的降幅还须增加约 4 dB，排除自然指数衰减。取首次半功率点。
        let before = (i - 4..i).map(amplitude).fold(0f32, f32::max);
        if level >= before * 0.5
            && amplitude(i + 4) * before < level * level * 0.63
            && let Some(crossing) = (i + 1..=i + 4)
                .find(|&j| amplitude(j) < level * std::f32::consts::FRAC_1_SQRT_2)
        {
            note.end_s = crossing as f64 * PERIOD;
        }
    }
}

pub(super) fn analyze(samples: &[f32], side: &[f32], rate: u32) -> Vec<DetectedNote> {
    if samples.is_empty() || rate < 1000 {
        return Vec::new();
    }
    let duration = samples.len() as f64 / rate as f64;
    let stride = (rate / 12000).max(1) as usize;
    let mut sides = side.chunks_exact(stride);
    let stereo: Vec<_> = samples
        .chunks_exact(stride)
        .map(|x| {
            Complex32::new(
                x.iter().sum(),
                sides.next().unwrap_or_default().iter().sum(),
            ) / stride as f32
        })
        .collect();
    let mut frames = vec![[Tone::default(); PITCHES]; (duration / PERIOD).ceil() as usize];
    let mut planner = FftPlanner::new();
    for low in [true, false] {
        spectrum(
            &stereo,
            rate as f32 / stride as f32,
            &mut planner,
            &mut frames,
            low,
        );
    }
    for f in &mut frames {
        suppress_harmonics(f);
    }
    let mut roles = vec![[""; PITCHES]; frames.len()];
    let mut previous = [0; 2];
    for i in 0..roles.len() {
        let (before, current) = roles.split_at_mut(i);
        let selected = &mut current[0];
        for (j, role) in ["bass", "lead"].into_iter().enumerate() {
            let threshold = if j == 0 { 0.68 } else { 0.53 };
            let mut best = threshold;
            let mut candidate = 0;
            for (p, slot) in selected.iter().enumerate().skip(FIRST) {
                if !slot.is_empty() {
                    continue;
                }
                let score = smooth(&frames, i, p, role) * if p == previous[j] { 1.13 } else { 1. };
                if score > best {
                    best = score;
                    candidate = p;
                }
            }
            if candidate != 0 {
                previous[j] = candidate;
                selected[previous[j]] = role;
            }
        }
        for (p, slot) in selected.iter_mut().enumerate().skip(FIRST) {
            let tone = frames[i][p];
            // 已有音允许自然衰减。近似纯音没有多阶泛音给显著度加分。
            let threshold = if i > 0 && !before[i - 1][p].is_empty() && tone.level > 0. {
                0.62
            } else if (1..=2).contains(&tone.partials) {
                0.73
            } else {
                1.0
            };
            if slot.is_empty() && smooth(&frames, i, p, "accompaniment") > threshold {
                *slot = "accompaniment";
            }
        }
    }
    recover_attacks(&frames, &mut roles);
    // 能量暂时被掩盖时保留相同基频。连续弱帧不延长，遇到独立起音仍由后续重击判断拆分。
    for p in FIRST..PITCHES {
        let mut last: Option<usize> = None;
        for i in 0..frames.len() {
            if roles[i][p].is_empty() { continue; }
            if let Some(prev) = last {
                let before: Tone = frames[prev][p];
                let after = frames[i][p];
                if i > prev + 1 && i <= prev + 4 && before.level > 0. && after.level > 0.
                    && after.amplitude <= before.amplitude * 1.1
                    && (after.hz / before.hz - 1.).abs() < 0.012
                    && frames[prev+1..i].iter().all(|f| f[p].amplitude > before.amplitude * 0.45)
                {
                    for j in prev+1..i { roles[j][p] = roles[prev][p]; }
                }
            }
            last = Some(i);
        }
    }
    let mut notes: Vec<DetectedNote> = Vec::new();
    for p in FIRST..PITCHES {
        let mut start = 0;
        for i in 1..=frames.len() {
            // 持续音内需见到新的幅值上升沿，且有泛音重新增强或明显的前置波谷。
            let repeat = i - start >= 5
                && i + 3 < frames.len()
                && !roles[start][p].is_empty()
                && !roles[i][p].is_empty()
                && frames[i][p].level > 0.
                // 平滑会把同一上升沿向前扩展几帧，短片段没有独立的前音就不拆成重击。
                && (i - start > 8 || frames[start..i - 2].iter()
                    .any(|f| f[p].amplitude >= frames[i - 2][p].amplitude.max(frames[i + 1][p].amplitude * 0.12)))
                && frames[i + 1][p].amplitude > frames[i - 2][p].amplitude * 1.8
                // 跨帧重击需在新音头后维持，过滤衰减尾部的瞬时尖峰。
                && frames[i + 2][p].amplitude > frames[i - 2][p].amplitude
                && frames[i + 1][p].amplitude > frames[i - 4][p].amplitude * 0.75
                && (frames[i + 1][p].overtones > frames[i - 2][p].overtones * 1.35
                    || frames[i - 2][p].amplitude < frames[i - 4][p].amplitude * 0.5);
            if i == frames.len() || roles[i][p].is_empty() != roles[start][p].is_empty() || repeat {
                if !roles[start][p].is_empty() && i - start >= 4 {
                    // 同一基频可在持续中从主奏退到伴奏，按整音的多数帧定角色。
                    let role = ["bass", "lead"]
                        .into_iter()
                        .find(|role| {
                            roles[start..i].iter().filter(|r| r[p] == *role).count() * 2 > i - start
                        })
                        .unwrap_or("accompaniment");
                    let last = notes.last().filter(|n| n.pitch == p as u32);
                    let stop = last.map_or(0, |n| (n.end_s / PERIOD).round() as usize);
                    let joined = continued(&frames, p, stop, start);
                    let mut part = role;
                    let onset = if joined {
                        let last = notes.last().unwrap();
                        if last.role != role || roles[stop..start].iter().any(|r| r.contains(&role))
                        {
                            part = "accompaniment";
                        }
                        (last.start_s / PERIOD).round() as usize
                    } else {
                        attack(&frames, p, start, i, stop)
                    };
                    let prior = notes.len();
                    emit(&frames, p, part, onset, i, duration, &mut notes);
                    if joined && notes.len() > prior {
                        let mut merged = notes.pop().unwrap();
                        merged.evidence["instrument_risk"] = json!("role_transition");
                        merged.evidence["continuous_f0"] = json!(true);
                        notes[prior - 1] = merged;
                    }
                }
                start = i;
            }
        }
    }
    percussion(samples, side, rate, &mut planner, &mut notes);
    notes.sort_by(|a, b| a.start_s.total_cmp(&b.start_s).then(a.pitch.cmp(&b.pitch)));
    let mut last = [None::<usize>; 128];
    for i in 0..notes.len() {
        if notes[i].role != "drums" {
            refine_damped_end(&frames, &mut notes[i]);
            continue;
        }
        if let Some(k) = last[notes[i].pitch as usize].replace(i) {
            let interval = notes[i].start_s - notes[k].start_s;
            if interval < 0.08 {
                notes[k].end_s = notes[i].start_s;
                notes[i].evidence["rapid_ioi_ms"] = json!((interval * 1000.).round() as u32);
            }
        }
    }
    connect_voices(&mut notes);
    notes
}

// 矩形匈牙利算法。每个起音可以接续一条旧声部，也可以支付固定代价另起声部。
fn assign(costs: &[Vec<f64>]) -> Vec<Option<usize>> {
    let n = costs.len();
    let voices = costs[0].len();
    let cols = voices + n;
    let mut u = vec![0.; n + 1];
    let mut v = vec![0.; cols + 1];
    let mut matched = vec![0; cols + 1];
    let mut prev = vec![0; cols + 1];
    for row in 1..=n {
        matched[0] = row;
        let mut best = vec![f64::INFINITY; cols + 1];
        let mut used = vec![false; cols + 1];
        let mut j = 0;
        loop {
            used[j] = true;
            let i = matched[j];
            let mut next = 0;
            for k in 1..=cols {
                if used[k] {
                    continue;
                }
                let c = costs[i - 1].get(k - 1).copied().unwrap_or(14.) - u[i] - v[k];
                if c < best[k] {
                    best[k] = c;
                    prev[k] = j;
                }
                if best[k] < best[next] {
                    next = k;
                }
            }
            let shift = best[next];
            for k in 0..=cols {
                if used[k] {
                    u[matched[k]] += shift;
                    v[k] -= shift;
                } else {
                    best[k] -= shift;
                }
            }
            j = next;
            if matched[j] == 0 {
                break;
            }
        }
        while j != 0 {
            matched[j] = matched[prev[j]];
            j = prev[j];
        }
    }
    let mut out = vec![None; n];
    for j in 1..=voices {
        if matched[j] != 0 {
            out[matched[j] - 1] = Some(j - 1);
        }
    }
    out
}

// 同时起音一起匹配。短时同音只记一次，分离后允许沿此前的走向跨过缺失音。
pub(super) fn connect_voices(notes: &mut [DetectedNote]) {
    struct Voice {
        last: usize,
        step: f64,
        brightness: f64,
    }
    let brightness = |n: &DetectedNote| n.evidence["brightness"].as_f64().unwrap_or_default();
    let upper = |n: &DetectedNote| n.evidence["upper_salience"].as_f64().unwrap_or_default();
    let duration = |n: &DetectedNote| (n.end_s - n.start_s).max(PERIOD);
    let position = |n: &DetectedNote| n.evidence["fundamental_pan"].as_f64();
    // 交叉时同一音源可能暂时成为伴奏。两侧均有连续证据才让声像主导接线。
    let stereo_lines = [-1., 1.].into_iter().all(|side| {
            notes.iter().filter_map(position).filter(|p| p * side > 0.15).take(2).count() == 2
        });
    let mut voices: Vec<Voice> = Vec::new();
    let mut start = 0;
    while start < notes.len() {
        let end = start
            + notes[start..].partition_point(|n| n.start_s <= notes[start].start_s + 2. * PERIOD);
        let active: Vec<_> = voices
            .iter()
            .enumerate()
            .filter_map(|(i, v)| (notes[start].start_s - notes[v.last].end_s <= 1.5).then_some(i))
            .collect();
        let mut costs = vec![vec![f64::INFINITY; active.len()]; end - start];
        for (row, n) in notes[start..end].iter().enumerate() {
            for (col, &id) in active.iter().enumerate() {
                let voice = &voices[id];
                let old = &notes[voice.last];
                let gap = n.start_s - old.end_s;
                // 松键后的短余响可以和下一音重叠，持续和弦仍按并行声部处理。
                let tail = gap < -PERIOD
                    && gap >= -4. * PERIOD - 1e-6
                    && old.pitch != n.pitch
                    && duration(old) >= 0.20
                    && n.evidence["brightness"].is_number()
                    && old.evidence["brightness"].is_number()
                    && old.evidence["release_s"]
                        .as_f64()
                        .is_some_and(|at| at <= n.start_s + 1e-6)
                    && (brightness(n) - voice.brightness).abs() < 0.12;
                let gap = if tail { 0. } else { gap };
                let step = n.pitch as f64 - old.pitch as f64;
                let melodic = |role: &str| matches!(role, "lead" | "accompaniment");
                if stereo_lines && melodic(&n.role) && melodic(&old.role)
                    && let Some((x, y)) = position(n).zip(position(old))
                    && x.abs().min(y.abs()) > 0.15
                {
                    if (-PERIOD - 1e-6..=1.5).contains(&gap) {
                        costs[row][col] = (x - y).abs() * 20. + step.abs() * 0.5
                            + gap.max(0.) * 3. + (brightness(n) - voice.brightness).abs() * 5.;
                    }
                    continue;
                }
                if n.evidence["upper_line"] == true || old.evidence["upper_line"] == true {
                    if n.evidence["upper_line"] == old.evidence["upper_line"] {
                        costs[row][col] = step.abs().min(12.);
                    }
                    continue;
                }
                if !(-PERIOD - 1e-6..=1.5).contains(&gap)
                    || old.role != n.role && !(melodic(&old.role) && melodic(&n.role))
                    || n.role == "drums" && step != 0.
                {
                    continue;
                }
                let elapsed = ((n.start_s - old.start_s) / duration(old)).clamp(1., 2.);
                let pan = n.evidence["fundamental_pan"]
                    .as_f64()
                    .zip(old.evidence["fundamental_pan"].as_f64())
                    .map_or(0., |(x, y)| (x - y).abs().min(1.) * 4.);
                let timbre = (brightness(n) - voice.brightness).abs() * 5.;
                // 相邻音可能有力度变化，电平差单独不足以拆线。用实测亮度和高次泛音区分同音分叉。
                let levels = n.evidence["peak_dbfs"]
                    .as_f64()
                    .zip(old.evidence["peak_dbfs"].as_f64());
                let contrast = levels.map_or(0., |(a, b)| {
                    let lengths = (duration(n) / duration(old)).log2().abs();
                    (a - b).abs().min(9.)
                        + (upper(n) - upper(old)).abs() * 4.
                        + (brightness(n) - brightness(old)).abs() * 16.
                        + (lengths - 1.).clamp(0., 1.) * 4.
                });
                let (leap, rest, change) = if levels.is_some() {
                    (0.65, 7., 5.)
                } else {
                    (0.15, 2., 2.)
                };
                costs[row][col] = (step - voice.step * elapsed).abs() * 0.85
                    + step.abs() * leap
                    + gap.max(0.) * rest
                    + timbre
                    + contrast
                    + pan
                    + if n.instrument != old.instrument {
                        0.8
                    } else {
                        0.
                    }
                    + if n.role != old.role { change } else { 0. };
            }
        }
        let selected = assign(&costs);
        for (row, choice) in selected.into_iter().enumerate() {
            let i = start + row;
            let old = choice.map(|col| {
                let id = active[col];
                let v = &mut voices[id];
                let prev = &notes[v.last];
                let elapsed = ((notes[i].start_s - prev.start_s)
                    / (prev.end_s - prev.start_s).max(PERIOD))
                .clamp(1., 2.);
                let step = ((notes[i].pitch as f64 - prev.pitch as f64) / elapsed).clamp(-5., 5.);
                v.step = if prev.evidence.get("previous_index").is_some() {
                    0.6 * step + 0.4 * v.step
                } else {
                    step
                };
                v.brightness = 0.5 * (v.brightness + brightness(&notes[i]));
                let last = v.last;
                v.last = i;
                (col, id, last)
            });
            let n = &mut notes[i];
            if let Some(map) = n.evidence.as_object_mut() {
                map.remove("previous_index");
                map.remove("alternative_voice");
            }
            let voice = if let Some((col, id, last)) = old {
                n.evidence["previous_index"] = json!(last);
                if let Some((other, _)) = costs[row]
                    .iter()
                    .enumerate()
                    .filter(|(k, c)| *k != col && **c <= costs[row][col] + 2. && **c < 14.)
                    .min_by(|a, b| a.1.total_cmp(b.1))
                {
                    n.evidence["alternative_voice"] = json!(active[other] + 1);
                }
                id
            } else {
                voices.push(Voice {
                    last: i,
                    step: 0.,
                    brightness: brightness(n),
                });
                voices.len() - 1
            };
            n.evidence["voice"] = json!(voice + 1);
            n.evidence["grid_s"] = json!(if n.role == "drums" { 0.01 } else { PERIOD });
        }
        start = end;
    }
}

pub(super) fn chords(notes: &[DetectedNote], duration: f64, step_s: f64) -> Value {
    let mut out = Vec::new();
    for i in 0..(duration / step_s).ceil() as usize {
        let start = i as f64 * step_s;
        let end = (start + step_s).min(duration);
        out.push(chord_at(notes, start, end, step_s));
    }
    Value::Array(out)
}

pub(super) fn chord_at(notes: &[DetectedNote], start: f64, end: f64, step_s: f64) -> Value {
    let names = [
        "C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
    ];
    let mut chroma = [0.; 12];
    let mut bass = [0.; 12];
    for n in notes {
        let overlap = n.end_s.min(end) - n.start_s.max(start);
        if overlap <= 0. || n.role == "drums" {
            continue;
        }
        let p = n.pitch as usize % 12;
        let w = n.confidence as f64
            * (overlap + 0.12)
            * (1. - 0.55 * (n.start_s - start).max(0.) / step_s);
        chroma[p] += w * if n.role == "lead" { 0.54 } else { 1. };
        if n.role == "bass" {
            bass[p] += w;
        }
    }
    let mut scores = Vec::with_capacity(24);
    for p in 0..12 {
        for third in [3, 4] {
            let score = chroma[p] + 1.12 * chroma[(p + third) % 12] + 0.82 * chroma[(p + 7) % 12];
            scores.push((score, p, third));
        }
    }
    scores.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (best, root, third) = scores[0];
    let label = |i: usize| {
        let (_, p, interval) = scores[i];
        format!("{}{}", names[p], if interval == 3 { "m" } else { "" })
    };
    // 低音已计入音级权重。额外假设原位只用于发现分歧，保留对应备选。
    let root_position = |i: usize| scores[i].0 + 1.4 * bass[scores[i].1];
    let mut alternate = 0;
    for i in 1..scores.len() {
        if root_position(i) > root_position(alternate) {
            alternate = i;
        }
    }
    let low = (0..12)
        .filter(|&i| bass[i] > 0.)
        .max_by(|&a, &b| bass[a].total_cmp(&bass[b]));
    let known = chroma.iter().filter(|&&x| x > 0.).count() >= 2;
    let inversion = match low.filter(|_| known).map(|p| (p + 12 - root) % 12) {
        Some(0) => "root",
        Some(n) if n == third => "first",
        Some(7) => "second",
        Some(_) => "non_chord",
        None => "unknown",
    };
    let margin = if known {
        (best - scores[1].0) / best
    } else {
        0.
    };
    let incomplete = [0, third, 7].iter().any(|&i| chroma[(root + i) % 12] == 0.);
    json!({
        "start_s": start, "end_s": end,
        "chord": if known { label(0) } else { "N".into() },
        "root": known.then_some(names[root]), "bass": low.map(|p| names[p]),
        "inversion": inversion,
        "confidence": if known { (0.45 + 1.5 * margin).min(0.96) } else { 0. },
        "ambiguous": alternate != 0 || margin < 0.10 || incomplete || inversion == "non_chord",
        "alternatives": if known { vec![label(1), label(alternate.max(2))] } else { Vec::new() }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord_audio(pitches: &[(usize, f32)]) -> Vec<f32> {
        (0..12000)
            .map(|i| {
                pitches
                    .iter()
                    .map(|&(p, gain)| {
                        gain * (frequency(p) * std::f32::consts::TAU * i as f32 / 12000.).sin()
                    })
                    .sum()
            })
            .collect()
    }

    #[test]
    fn high_attacks_need_an_independent_peak() {
        for (low, high, independent) in [(61, 108, true), (87, 99, false)] {
            let notes = analyze(&chord_audio(&[(low, 0.45), (high, 0.07)]), &[], 12000);
            assert_eq!(
                notes
                    .iter()
                    .any(|n| n.pitch == high as u32 && n.role != "drums"),
                independent,
                "{notes:?}"
            );
        }
    }

    #[test]
    fn a_harmonic_can_become_a_note_and_high_notes_can_repeat() {
        let mut handoff = chord_audio(&[(57, 0.25), (69, 0.125)]);
        handoff[6000..].copy_from_slice(&chord_audio(&[(69, 0.1)])[6000..]);
        let notes = analyze(&handoff, &[], 12000);
        assert!(
            notes
                .iter()
                .any(|n| n.pitch == 69 && n.start_s >= 0.45 && n.end_s > 0.9)
        );
        let mut twice = chord_audio(&[(100, 0.25)]);
        twice[5400..6120].fill(0.);
        assert_eq!(
            analyze(&twice, &[], 12000)
                .iter()
                .filter(|n| n.pitch == 100 && n.role == "lead")
                .count(),
            2
        );
    }

    #[test]
    fn later_bass_does_not_erase_a_lead_at_the_window_start() {
        let mut samples = chord_audio(&[(55, 0.13)]);
        for (i, s) in samples.iter_mut().enumerate().skip(2160) {
            let phase = frequency(43) * std::f32::consts::TAU * i as f32 / 12000.;
            for (k, gain) in [0.37, 0.12, 0.08, 0.07, 0.065, 0.04].iter().enumerate() {
                *s += gain * (phase * (k + 1) as f32).sin();
            }
        }
        assert!(analyze(&samples, &[], 12000).iter().any(|n| n.pitch == 55 && n.start_s < 0.05));
    }

    #[test]
    fn an_octave_with_its_own_partials_survives() {
        for (partials, parent) in [(3, 60), (4, 0)] {
            let mut frame = [Tone::default(); PITCHES];
            frame[60] = Tone { hz: 260., level: 1., series: 6, ..Tone::default() };
            frame[72] = Tone { hz: 520., level: 0.6, partials, ..Tone::default() };
            suppress_harmonics(&mut frame);
            assert_eq!(frame[72].harmonic_parent, parent);
        }
    }

    #[test]
    fn polyphony_and_transposed_chords() {
        for (pitches, name) in [
            ([(36, 0.2), (60, 0.12), (64, 0.09), (67, 0.14)], "C"),
            ([(40, 0.2), (64, 0.12), (67, 0.09), (71, 0.14)], "Em"),
        ] {
            let notes = analyze(&chord_audio(&pitches), &[], 12000);
            for (pitch, _) in pitches {
                assert!(
                    notes
                        .iter()
                        .any(|n| n.pitch == pitch as u32 && n.start_s < 0.5 && n.end_s > 0.5),
                    "{notes:?}"
                );
            }
            assert_eq!(chords(&notes, 1., 1.)[0]["chord"], name);
        }
    }

    #[test]
    fn chord_root_is_independent_of_bass_position() {
        let note = |pitch, role: &str| DetectedNote {
            start_s: 0.,
            end_s: 1.,
            pitch,
            velocity: 80,
            confidence: 0.9,
            role: role.into(),
            instrument: "pitched".into(),
            alternatives: vec![],
            evidence: json!({}),
        };
        let mut notes = [60, 64, 67].map(|p| note(p, "accompaniment")).to_vec();
        let without_bass = &chords(&notes, 1., 1.)[0];
        assert!(without_bass["bass"].is_null());
        assert_eq!(without_bass["inversion"], "unknown");
        for (pitch, bass, position) in [
            (36, "C", "root"),
            (40, "E", "first"),
            (43, "G", "second"),
            (37, "C#", "non_chord"),
        ] {
            notes.push(note(pitch, "bass"));
            let c = &chords(&notes, 1., 1.)[0];
            assert_eq!(c["chord"], "C");
            assert_eq!(c["root"], "C");
            assert_eq!(c["bass"], bass);
            assert_eq!(c["inversion"], position);
            assert_eq!(c["ambiguous"], matches!(pitch, 40 | 37));
            if pitch == 40 {
                assert_eq!(c["alternatives"][0], "Em");
            }
            notes.pop();
        }
        notes[1].pitch = 63;
        notes.push(note(39, "bass"));
        let minor = &chords(&notes, 1., 1.)[0];
        assert_eq!(minor["chord"], "Cm");
        assert_eq!(minor["root"], "C");
        assert_eq!(minor["inversion"], "first");
        let lone = &chords(&notes[3..], 1., 1.)[0];
        assert_eq!(lone["chord"], "N");
        assert_eq!(lone["bass"], "Eb");
        assert!(lone["root"].is_null());
        assert_eq!(lone["inversion"], "unknown");
        assert_eq!(lone["alternatives"], json!([]));
    }

    #[test]
    fn rests_and_soft_rearticulation() {
        assert!(analyze(&[0.; 6000], &[], 12000).is_empty());
        assert_eq!(chords(&[], 1., 1.)[0]["chord"], "N");
        let mut samples = chord_audio(&[(69, 0.001)]);
        samples[4800..7200].fill(0.);
        let notes = analyze(&samples, &[], 12000);
        assert_eq!(
            notes.iter().filter(|n| n.pitch == 69).count(),
            2,
            "{notes:?}"
        );
        assert!(notes.iter().all(|n| n.end_s <= 1. && n.end_s > n.start_s));
    }

    #[test]
    fn separated_voices_cross_without_changing_sides() {
        let mut notes = Vec::new();
        for (start_s, pitch, pan, upper) in [
            (0., 60, -0.35, false), (0., 68, 0.35, true),
            (0.5, 62, 0.35, false), (0.5, 66, -0.35, true),
        ] {
            let mut evidence = json!({"fundamental_pan":pan});
            if upper { evidence["upper_line"] = json!(true); }
            notes.push(DetectedNote {
                start_s, end_s: start_s + 0.4, pitch, velocity: 90, confidence: 0.9,
                role: if upper { "lead" } else { "accompaniment" }.into(),
                instrument: "piano".into(), alternatives: vec![], evidence,
            });
        }
        connect_voices(&mut notes);
        assert_eq!(notes[2].evidence["previous_index"], 1);
        assert_eq!(notes[3].evidence["previous_index"], 0);
        for n in &mut notes { n.evidence["fundamental_pan"] = json!(0.); }
        connect_voices(&mut notes);
        assert_eq!(notes[3].evidence["previous_index"], 1);
    }

    #[test]
    fn voices_resume_across_shared_pitch() {
        // 贪心会抢走第二条线唯一可行的接续。
        assert_eq!(
            assign(&[vec![1., 2.], vec![1.5, f64::INFINITY]]),
            vec![Some(1), Some(0)]
        );
        assert_eq!(assign(&[vec![20.], vec![3.]]), vec![None, Some(0)]);
        let mut notes = Vec::new();
        for (beat, pitches) in [[58, 70], [60, 68], [62, 66], [64, 64], [62, 66], [60, 68]]
            .iter()
            .enumerate()
        {
            for &pitch in pitches
                .iter()
                .take(if pitches[0] == pitches[1] { 1 } else { 2 })
            {
                notes.push(DetectedNote {
                    start_s: beat as f64 * 0.5,
                    end_s: (beat + 1) as f64 * 0.5,
                    pitch,
                    velocity: 80,
                    confidence: 0.9,
                    role: "accompaniment".into(),
                    instrument: "pitched".into(),
                    alternatives: vec![],
                    evidence: json!({}),
                });
            }
        }
        connect_voices(&mut notes);
        assert_eq!(notes[6].evidence["alternative_voice"], 2);
        assert_eq!(notes[7].evidence["previous_index"], 5);
        assert_eq!(notes[9].evidence["voice"], 2);
        assert_eq!(notes[10].evidence["voice"], 1);
        connect_voices(&mut notes[6..]);
        assert!(notes[6].evidence.get("alternative_voice").is_none());
        assert!(notes[6].evidence.get("previous_index").is_none());
    }

    #[test]
    fn rich_tone_does_not_invent_a_chord() {
        let samples: Vec<_> = (0..12000)
            .map(|i| {
                let phase = frequency(59) * std::f32::consts::TAU * i as f32 / 12000.;
                [1., 0.75, 0.6, 0.48, 0.4, 0.35]
                    .iter()
                    .enumerate()
                    .map(|(k, g)| 0.12 * g * (phase * (k + 1) as f32).sin())
                    .sum()
            })
            .collect();
        let notes = analyze(&samples, &[], 12000);
        assert_eq!(notes.iter().map(|n| n.pitch).collect::<Vec<_>>(), [59]);
    }

    #[test]
    fn stereo_crossing_keeps_voices_and_octave_conflicts_need_review() {
        let mut mid=vec![0.;12000];
        let mut side=mid.clone();
        for (beat,(left,right)) in [(65,74),(68,71),(71,68),(74,65)].into_iter().enumerate() {
            for i in beat*3000..beat*3000+2440 {
                let fade=(i%3000).min(2440-i%3000).min(125) as f32/125.;
                let tone=|p| 0.25*fade*(frequency(p)*std::f32::consts::TAU*i as f32/12000.).sin();
                mid[i]=tone(left)+tone(right);
                side[i]=0.7*(tone(right)-tone(left));
            }
        }
        let notes=analyze(&mid,&side,12000);
        assert_eq!(notes.len(),8,"{notes:?}");
        for (voice,line) in [(1,[65,68,71,74]),(2,[74,71,68,65])] {
            let pitches:Vec<_>=notes.iter().filter(|n|n.evidence["voice"]==voice).map(|n|n.pitch).collect();
            assert_eq!(pitches,line);
        }
        for p in [55,63] {
            let mid=chord_audio(&[(p,0.4),(p+12,0.18)]);
            let side=chord_audio(&[(p,-0.32),(p+12,0.144)]);
            // 同声像单一倍频没有独立起音，不应补出八度。
            assert_eq!(analyze(&mid,&[],12000).len(),1);
            let stereo=analyze(&mid,&side,12000);
            assert_eq!(stereo.len(),1);
            assert_eq!(stereo[0].pitch,p as u32);
            assert_eq!(stereo[0].review_reason(),Some("octave"));
            assert!(stereo[0].alternatives.contains(&(p as u32+12)));
        }
    }

    #[test]
    fn weak_high_transients_above_sustained_bass() {
        for gain in [0.,0.001,0.003,0.009] {
            let mut mix=chord_audio(&[(40,0.6),(64,0.14)]);
            let mut seed=413_u32;
            for at in [2400,7200] {
                let mut prev=0.;
                for sample in &mut mix[at..at+120] {
                    seed=seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    let noise=seed as i32 as f32/i32::MAX as f32;
                    *sample+=gain*(noise-prev);
                    prev=noise;
                }
            }
            let hits:Vec<_>=analyze(&mix,&[],12000).into_iter().filter(|n|n.role=="drums")
                .map(|n|(n.pitch,n.start_s)).collect();
            if gain==0. {assert!(hits.is_empty());} else {assert_eq!(hits,[(42,0.2),(42,0.6)]);}
        }
    }

    #[test]
    fn damping_ends_a_note_but_a_quieter_sustain_does_not() {
        for (pitch, floor, expected) in [(47, 0., 0.37), (69, 0., 0.37), (69, 0.3, 1.)] {
            let mut samples = chord_audio(&[(pitch, 0.2)]);
            for (i, s) in samples.iter_mut().enumerate() {
                let t = i as f32 / 12000.;
                *s *= (-1.5 * t).exp() * (-24. * (t - 0.37).max(0.)).exp().max(floor);
            }
            let notes = analyze(&samples, &[], 12000);
            let key: Vec<_> = notes.iter().filter(|n| n.pitch == pitch as u32).collect();
            assert_eq!(key.len(), 1);
            assert!(key[0].start_s < 0.05 && (key[0].end_s - expected).abs() < 0.05, "{key:?}");
            assert!(key[0].release().is_none());
        }
    }

    #[test]
    fn an_attack_followed_by_fast_natural_decay_is_not_a_damper() {
        let mut samples = chord_audio(&[(43, 0.2)]);
        for (i, s) in samples.iter_mut().enumerate() {
            let t = (i as f32 / 12000. - 0.12).max(0.);
            *s *= (t / 0.004).min(1.) * (-12. * t).exp();
        }
        let notes = analyze(&samples, &[], 12000);
        let key = notes.iter().find(|n| n.pitch == 43 && n.role != "drums").unwrap();
        assert!(key.end_s > 0.6, "{key:?}");
    }

    #[test]
    fn key_release_tracks_harmonic_drop_not_volume() {
        for damp in [true,false] {
            let mut mix=chord_audio(&[(59,0.16),(67,0.16)]);
            for (i,s) in mix.iter_mut().enumerate() {
                let t=i as f32/12000.;
                let tail=if damp && t>=0.34 {0.016} else {1.};
                for p in [59,67] {
                    let phase=frequency(p)*std::f32::consts::TAU*i as f32/12000.;
                    *s+=tail*(0.07*(phase*3.).sin()+0.06*(phase*4.).sin()+0.04*(phase*5.).sin());
                }
                *s*=(-1.5*t).exp();
            }
            let notes=analyze(&mix,&[],12000);
            assert_eq!(notes.iter().map(|n|n.pitch).collect::<Vec<_>>(),[59,67]);
            for n in notes {
                assert!(n.end_s > 0.95);
                if damp {assert!((n.release().unwrap()-0.34).abs()<=PERIOD);}
                else {assert!(n.release().is_none());}
            }
        }
    }

    #[test]
    fn quiet_hits_above_a_steady_floor() {
        let mut samples = chord_audio(&[(54, 0.15)]);
        for (i, frame) in samples.chunks_exact_mut(120).enumerate() {
            // 短脉冲产生可重复的宽带底噪和两次较弱的敲击。
            frame[60] += if matches!(i, 20 | 65) { 0.009 } else { 0.003 };
        }
        let notes = analyze(&samples, &[], 12000);
        let hits: Vec<_> = notes
            .iter()
            .filter(|n| n.role == "drums")
            .map(|n| n.start_s)
            .collect();
        assert_eq!(hits, [0.2, 0.65]);
    }

    #[test]
    fn syncopated_sub_kicks_and_concurrent_roll() {
        let mut samples = vec![0f32; 12000];
        for start in [1200, 4200, 6300, 10200] {
            for (i, s) in samples[start..].iter_mut().take(1500).enumerate() {
                let t = i as f32 / 12000.;
                let phase = 53. * t + 1.6 * (1. - (-48. * t).exp());
                *s += 0.6 * (-26. * t).exp() * (phase * std::f32::consts::TAU).sin();
            }
        }
        // 切分低鼓没有高频点击，后两拍与高频滚奏部分重合。
        let mut seed = 91u32;
        for start in (6300..9900).step_by(540) {
            let mut last = 0.;
            for s in &mut samples[start..start + 96] {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let x = (seed as i32) as f32 / i32::MAX as f32;
                *s += (x - last) * 0.055;
                last = x;
            }
        }
        let notes = analyze(&samples, &[], 12000);
        let drum = |pitch| {
            notes
                .iter()
                .filter(|n| n.role == "drums" && n.pitch == pitch)
                .map(|n| n.start_s)
                .collect::<Vec<_>>()
        };
        let kicks = drum(36);
        assert_eq!(kicks.len(), 4, "{kicks:?}");
        for (actual, expected) in kicks.iter().zip([0.1, 0.35, 0.525, 0.85]) {
            assert!((*actual - expected).abs() < 0.035, "{kicks:?}");
        }
        let hats = drum(42);
        assert_eq!(hats.len(), 7, "{hats:?}");
        assert!(
            notes
                .iter()
                .all(|n| n.role == "drums" || n.evidence["drum_overlap"] == true),
            "{notes:?}"
        );
    }

    #[test]
    fn side_only_melody_is_not_silence() {
        let side = chord_audio(&[(83, 0.2)]);
        let mid = vec![0.; side.len()];
        let notes = analyze(&mid, &side, 12000);
        assert!(notes.iter().any(|n| n.pitch == 83 && n.role != "drums"));
        let bass = chord_audio(&[(45, 0.22)]);
        let notes = analyze(&bass, &side, 12000);
        for pitch in [45, 83] {
            assert!(notes.iter().any(|n| n.pitch == pitch && n.role != "drums"));
        }
    }

    #[test]
    fn sustained_harmonic_stack_is_not_a_piano_attack() {
        let mut samples = chord_audio(&[(60, 0.3), (72, 0.18), (79, 0.12), (84, 0.1), (88, 0.09)]);
        for s in &mut samples[5900..6010] {
            *s *= 0.6;
        }
        let notes = analyze(&samples, &[], 12000);
        let sustained: Vec<_> = notes
            .iter()
            .filter(|n| n.pitch == 60 && n.role != "drums")
            .collect();
        assert_eq!(sustained.len(), 1, "{notes:?}");
        let n = sustained[0];
        assert_ne!(n.instrument, "piano");
        assert!(n.evidence["instrument_alternatives"].is_array());
        assert!(n.evidence["instrument_confidence"].as_f64().unwrap() < 0.7);
    }

    #[test]
    fn velocity_alone_does_not_break_a_voice() {
        let mut samples = chord_audio(&[(69, 0.18)]);
        samples[4200..6600].fill(0.);
        for s in &mut samples[6600..] {
            *s *= 0.08;
        }
        let mut notes = analyze(&samples, &[], 12000);
        notes.retain(|n| n.pitch == 69);
        assert_eq!(notes.len(), 2);
        connect_voices(&mut notes);
        assert_eq!(notes[1].evidence["previous_index"], 0);
        // 短重叠只有明确的松键证据才能连线。
        notes[1].start_s = notes[0].end_s - 0.06;
        notes[1].pitch += 1;
        notes[1].evidence["peak_dbfs"] = notes[0].evidence["peak_dbfs"].clone();
        notes[0].evidence["decay_db"] = json!(6.);
        connect_voices(&mut notes);
        assert!(notes[1].evidence.get("previous_index").is_none());
        notes[0].evidence["release_s"] = json!(notes[1].start_s);
        connect_voices(&mut notes);
        assert_eq!(notes[1].evidence["previous_index"], 0);
        notes[1].evidence["brightness"] = json!(0.85);
        connect_voices(&mut notes);
        assert!(notes[1].evidence.get("previous_index").is_none());
    }

    #[test]
    fn changing_role_does_not_retrigger_a_held_chord_tone() {
        let mut samples = chord_audio(&[(64, 0.18), (68, 0.13)]);
        let accent = chord_audio(&[(72, 0.28), (84, 0.09)]);
        for i in 3600..7800 {
            samples[i] += accent[i];
        }
        let notes = analyze(&samples, &[], 12000);
        for pitch in [64, 68] {
            let held: Vec<_> = notes.iter().filter(|n| n.pitch == pitch).collect();
            assert_eq!(held.len(), 1, "{held:?}");
            assert!(held[0].start_s < 0.05 && held[0].end_s > 0.95);
        }
        assert!(
            notes
                .iter()
                .any(|n| n.pitch == 72 && (n.start_s - 0.3).abs() <= 0.05)
        );
    }

    #[test]
    fn bs_24_single_attack_after_silence() {
        let mut samples = chord_audio(&[(70, 0.14), (82, 0.06)]);
        samples[..1200].fill(0.);
        for (i, x) in samples[1200..].iter_mut().enumerate() {
            *x *= (i as f32 / 60.).min(1.) * (-3.6 * i as f32 / 12000.).exp();
        }
        let notes = analyze(&samples, &[], 12000);
        let hits: Vec<_> = notes.iter().filter(|n| n.pitch == 70).collect();
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert!((hits[0].start_s - 0.1).abs() <= 0.05);
    }

    #[test]
    fn repeated_key_above_a_sustained_bass() {
        let mut samples = chord_audio(&[(43, 0.16)]);
        let upper = chord_audio(&[(67, 0.20), (79, 0.08)]);
        for start in [1200, 6000] {
            for i in start..start + 3000 {
                samples[i] += upper[i];
            }
        }
        let notes = analyze(&samples, &[], 12000);
        let attacks: Vec<_> = notes.iter().filter(|n| n.pitch == 67).collect();
        assert_eq!(attacks.len(), 2, "{attacks:?}");
        assert!((attacks[0].start_s - 0.1).abs() <= 0.05);
        assert!((attacks[1].start_s - 0.5).abs() <= 0.05);
        assert!(attacks[0].end_s < attacks[1].start_s);
    }

    #[test]
    fn steady_fundamental_survives_a_louder_crossing() {
        let mut samples = chord_audio(&[(69, 0.1)]);
        let crossing = chord_audio(&[(72, 0.45), (84, 0.135)]);
        for i in 3000..7200 {
            samples[i] += crossing[i];
        }
        let notes = analyze(&samples, &[], 12000);
        let held: Vec<_> = notes.iter().filter(|n| n.pitch == 69).collect();
        assert_eq!(held.len(), 1, "{notes:?}");
        assert!(held[0].start_s < 0.1 && held[0].end_s > 0.9);
        assert!(notes.iter().any(|n| n.pitch == 72 && n.role == "lead"));
    }
}
