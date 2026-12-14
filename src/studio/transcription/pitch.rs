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

const PERIOD: f64 = 0.02;
const PITCHES: usize = 97;
const FIRST: usize = 28;

#[derive(Default, Clone, Copy)]
struct Tone {
    hz: f32,
    level: f32,
    salience: f32,
    upper: f32,
    partials: u8,
    bass: f32,
    lead: f32,
    overtones: f32,
    brightness: f32,
    series: u8,
}

type Frame = [Tone; PITCHES];

fn frequency(pitch: usize) -> f32 {
    440. * 2f32.powf((pitch as f32 - 69.) / 12.)
}

// 低频用长窗分开相邻音级，较高频用短窗保留起音。两倍补零后在峰顶插值。
fn spectrum(
    samples: &[f32],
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
    for (idx, frame) in frames.iter_mut().enumerate() {
        let center = ((idx as f64 + 0.5) * PERIOD * rate as f64).round() as usize;
        buf.fill(Complex32::default());
        for (i, w) in window.iter().enumerate() {
            if let Some(x) = samples.get((center + i).wrapping_sub(len / 2)) {
                buf[i].re = x * w;
            }
        }
        fft.process_with_scratch(&mut buf, &mut scratch);
        let mut max = 0f32;
        for (m, z) in mag.iter_mut().zip(&buf) {
            *m = z.norm();
            max = max.max(*m);
        }
        if max < 1e-6 {
            continue;
        }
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
                if k == 0 && *v < max * 0.043 {
                    break;
                }
            }
            if h[0] < max * 0.043 {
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
            tone.level = h[0];
            tone.series = series as u8;
            tone.brightness = (h[1] + h[2]) / (h[0] + h[1] + h[2]);
            tone.overtones = h[2..].iter().sum();
            tone.partials = power.iter().filter(|&&v| v > 0.14).count() as u8;
            tone.salience = base + 0.12 * upper;
            tone.upper = upper;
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
    if count < 3 {
        return;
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
    let instrument = match role {
        "bass" if t.partials >= 3 => "electric_bass",
        "bass" => "bass",
        "lead" if upper > 1.1 && decay_db < 12. => "bowed_strings",
        _ if upper > 0.42 || decay_db > 6. => "piano",
        _ => "pitched",
    };
    let mut alternatives = Vec::new();
    for q in [p - 12, p + 12] {
        if q < PITCHES && span.iter().filter(|f| f[q].level > t.level * 0.6).count() * 2 >= count {
            alternatives.push(q as u32);
        }
    }
    // 余响仍有基频时，以高次谐波持续衰减的位置作为可选的松键估计。
    let release = if role == "lead" && span.len() >= 10 {
        let energy = |frames: &[Frame]| {
            frames.iter().map(|f| f[p].overtones).sum::<f32>() / frames.len() as f32
        };
        let body = energy(&span[2..span.len() * 2 / 3]);
        let low = body * 0.48;
        (span.len() * 2 / 3..span.len() - 1)
            .find(|&i| {
                energy(&span[i..]) < low
                    && energy(&span[i..i + 2]) < low
                    && energy(&span[i - 3..i]) >= low
            })
            .map(|i| (start + i) as f64 * PERIOD)
    } else {
        None
    };
    notes.push(DetectedNote{
        start_s:start as f64*PERIOD,end_s:(end as f64*PERIOD).min(duration),
        pitch:p as u32,velocity:(127.+30.*t.level.log10()).clamp(1.,127.) as u32,
        confidence,role:role.into(),instrument:instrument.into(),alternatives,
        evidence:json!({"release_s":release,"frequency_hz":t.hz,"peak_dbfs":20.*t.level.log10(),"partials":t.partials,"upper_salience":upper,"brightness":t.brightness,"frames":count,"decay_db":decay_db,"instrument_confidence":if instrument=="pitched"{0.}else{confidence*0.7}}),
    });
}

// 取高频带中位数，避免把单根明亮的谐波当成宽带敲击。低频起伏和噪声尾部区分鼓件。
fn percussion(
    samples: &[f32],
    rate: u32,
    planner: &mut FftPlanner<f32>,
    notes: &mut Vec<DetectedNote>,
) {
    let len = (rate / 100) as usize;
    if len < 80 {
        return;
    }
    let fft = planner.plan_fft_forward(len);
    let mut scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
    let mut buf = vec![Complex32::default(); len];
    let window: Vec<_> = (0..len)
        .map(|i| (1. - (i as f32 * std::f32::consts::TAU / len as f32).cos()) * 2. / len as f32)
        .collect();
    let top = (len * 2 / 5).min(136);
    let mut noise = vec![0f32; top / 4];
    let mut bands = Vec::new();
    for chunk in samples.chunks_exact(len) {
        for ((z, x), w) in buf.iter_mut().zip(chunk).zip(&window) {
            *z = Complex32::new(x * w, 0.);
        }
        fft.process_with_scratch(&mut buf, &mut scratch);
        for (y, z) in noise.iter_mut().zip(buf[..top].iter().rev()) {
            *y = z.norm();
        }
        let mid = noise.len() / 2;
        let high = *noise.select_nth_unstable_by(mid, f32::total_cmp).1;
        bands.push((buf[0].norm().max(buf[1].norm()), high));
    }
    let mut next = 0;
    let first = notes.len();
    for (i, &(low, high)) in bands.iter().enumerate() {
        let before = &bands[i.saturating_sub(4)..i];
        let after = &bands[i + 1..(i + 6).min(bands.len())];
        if i < next || high < 1e-5 || after.len() < 2 {
            continue;
        }
        let prior_high = before.iter().map(|b| b.1).fold(1e-6f32, f32::max);
        let floor = if i >= 8 {
            let mut recent = std::array::from_fn::<_, 8, _>(|k| bands[i - k - 1].1);
            recent.sort_unstable_by(f32::total_cmp);
            recent[4].max(1e-6)
        } else {
            prior_high
        };
        if (high < prior_high * 4. && (high < floor * 1.96 || high < prior_high * 1.25))
            || high < after[0].1
            || (i == 0 && high < after[1].1 * 2.)
        {
            continue;
        }
        let tail = after.iter().map(|b| b.1).sum::<f32>() / after.len() as f32;
        let thump = after.iter().map(|b| b.0).fold(low, f32::max);
        let prior = before.iter().map(|b| b.0).fold(0f32, f32::max);
        let (pitch, instrument) = if thump > prior * 1.65 && thump > high * 5. {
            (36, "kick")
        } else if tail > high * 0.22 && thump > high * 2. {
            (38, "snare")
        } else {
            (42, "hi_hat")
        };
        let start_s = (i * len) as f64 / rate as f64;
        notes.push(DetectedNote{
            start_s,
            end_s:(start_s+0.08).min(samples.len() as f64/rate as f64),
            pitch,
            velocity:(127.+16.*high.log10()).clamp(1.,127.) as u32,
            confidence:(0.3+(high/floor).log10()*0.23).min(0.84),
            role:"drums".into(),
            instrument:instrument.into(),
            alternatives:vec![if pitch==42{38}else{42}],
            evidence:json!({"high_onset_db":20.*(high/floor).log10(),"high_tail_ratio":tail/high,"low_peak":thump}),
        });
        next = i + 8;
    }
    // 以本段打击声的长短两簇估计尾音分界，持续低音不应把很短的高频击打都判成军鼓。
    let tail = |n: &DetectedNote| n.evidence["high_tail_ratio"].as_f64().unwrap_or_default();
    let mut tails: Vec<_> = notes[first..]
        .iter()
        .filter(|n| n.pitch != 36)
        .map(tail)
        .collect();
    if tails.len() < 8 {
        return;
    }
    tails.sort_by(f64::total_cmp);
    let mut a = tails[tails.len() / 5];
    let mut b = tails[tails.len() * 4 / 5];
    for _ in 0..6 {
        let cut = tails.partition_point(|v| *v < (a + b) / 2.);
        if cut < 3 || tails.len() - cut < 3 {
            return;
        }
        a = tails[..cut].iter().sum::<f64>() / cut as f64;
        b = tails[cut..].iter().sum::<f64>() / (tails.len() - cut) as f64;
    }
    if b - a < 0.10 || b < a * 1.5 {
        return;
    }
    for n in &mut notes[first..] {
        if n.pitch == 38 && tail(n) < (a + b) / 2. {
            n.instrument = "hi_hat".into();
            n.pitch = 42;
            n.alternatives = vec![38];
            n.evidence["tail_threshold"] = json!((a + b) / 2.);
        }
    }
}

pub(super) fn analyze(samples: &[f32], rate: u32) -> Vec<DetectedNote> {
    if samples.is_empty() || rate < 1000 {
        return Vec::new();
    }
    let duration = samples.len() as f64 / rate as f64;
    let stride = (rate / 12000).max(1) as usize;
    let mono: Vec<_> = samples
        .chunks_exact(stride)
        .map(|x| x.iter().sum::<f32>() / stride as f32)
        .collect();
    let mut frames = vec![[Tone::default(); PITCHES]; (duration / PERIOD).ceil() as usize];
    let mut planner = FftPlanner::new();
    for low in [true, false] {
        spectrum(
            &mono,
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
    for (i, selected) in roles.iter_mut().enumerate() {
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
            if slot.is_empty() && smooth(&frames, i, p, "accompaniment") > 0.73 {
                *slot = "accompaniment";
            }
        }
    }
    let mut notes = Vec::new();
    for p in FIRST..PITCHES {
        let mut start = 0;
        for i in 1..=frames.len() {
            let role = roles[start][p];
            let repeat = i - start >= 5
                && i + 2 < frames.len()
                && frames[i][p].level > 0.
                && frames[i - 2][p].level < frames[i - 4][p].level * 0.47
                && frames[i + 2][p].level > frames[i - 4][p].level * 0.8
                && frames[i + 1][p].upper > frames[i - 2][p].upper * 1.24 - 0.02
                && frames[i][p].level > frames[i - 1][p].level * 1.5
                && frames[i + 2][p].level > frames[i - 2][p].level * 2.5;
            if i == frames.len() || roles[i][p] != role || repeat {
                if !role.is_empty() {
                    emit(&frames, p, role, start, i, duration, &mut notes);
                }
                start = i;
            }
        }
    }
    percussion(samples, rate, &mut planner, &mut notes);
    notes.sort_by(|a, b| a.start_s.total_cmp(&b.start_s).then(a.pitch.cmp(&b.pitch)));
    connect_voices(&mut notes);
    notes
}

// 同时起音一起匹配。短时同音只记一次，分离后允许沿此前的走向跨过缺失音。
pub(super) fn connect_voices(notes: &mut [DetectedNote]) {
    struct Voice {
        last: usize,
        step: f64,
        brightness: f64,
    }
    let brightness = |n: &DetectedNote| n.evidence["brightness"].as_f64().unwrap_or_default();
    let mut voices: Vec<Voice> = Vec::new();
    let mut start = 0;
    while start < notes.len() {
        let end = start
            + notes[start..].partition_point(|n| n.start_s <= notes[start].start_s + 2. * PERIOD);
        let mut paths = Vec::new();
        for (i, n) in notes.iter().enumerate().take(end).skip(start) {
            for (v, voice) in voices.iter().enumerate() {
                let old = &notes[voice.last];
                let gap = n.start_s - old.end_s;
                let step = n.pitch as f64 - old.pitch as f64;
                if !(-PERIOD - 1e-6..=1.5).contains(&gap)
                    || old.role != n.role
                    || (n.role == "drums" && step != 0.)
                {
                    continue;
                }
                let elapsed = (n.start_s - old.start_s) / (old.end_s - old.start_s).max(PERIOD);
                let expected = voice.step * elapsed.clamp(1., 2.);
                let timbre = (brightness(n) - voice.brightness).abs() * 5.;
                let cost = (step - expected).abs() * 0.85
                    + step.abs() * 0.15
                    + gap.max(0.) * 2.
                    + timbre
                    + if n.instrument != old.instrument {
                        0.8
                    } else {
                        0.
                    };
                if cost <= 14. {
                    paths.push((cost, i, v, step / elapsed.clamp(1., 2.)));
                }
            }
        }
        paths.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut selected = vec![None; end - start];
        for &(cost, i, v, step) in &paths {
            if selected[i - start].is_some() || voices[v].last >= start {
                continue;
            }
            let voice = &mut voices[v];
            selected[i - start] = Some((cost, v, voice.last));
            voice.step = if notes[voice.last].evidence.get("previous_index").is_some() {
                0.6 * step.clamp(-5., 5.) + 0.4 * voice.step
            } else {
                step.clamp(-5., 5.)
            };
            voice.brightness = 0.5 * (voice.brightness + brightness(&notes[i]));
            voice.last = i;
        }
        for (i, n) in notes.iter_mut().enumerate().take(end).skip(start) {
            if let Some(map) = n.evidence.as_object_mut() {
                map.remove("previous_index");
                map.remove("alternative_voice");
            }
            let voice = if let Some((cost, v, last)) = selected[i - start] {
                n.evidence["previous_index"] = json!(last);
                if let Some(&(_, _, alt, _)) = paths
                    .iter()
                    .find(|&&(c, j, a, _)| j == i && a != v && c <= cost + 2.)
                {
                    n.evidence["alternative_voice"] = json!(alt + 1);
                }
                v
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
    fn polyphony_and_transposed_chords() {
        for (pitches, name) in [
            ([(36, 0.2), (60, 0.12), (64, 0.09), (67, 0.14)], "C"),
            ([(40, 0.2), (64, 0.12), (67, 0.09), (71, 0.14)], "Em"),
        ] {
            let notes = analyze(&chord_audio(&pitches), 12000);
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
        assert!(analyze(&[0.; 6000], 12000).is_empty());
        assert_eq!(chords(&[], 1., 1.)[0]["chord"], "N");
        let mut samples = chord_audio(&[(69, 0.001)]);
        samples[4800..7200].fill(0.);
        let notes = analyze(&samples, 12000);
        assert_eq!(
            notes.iter().filter(|n| n.pitch == 69).count(),
            2,
            "{notes:?}"
        );
        assert!(notes.iter().all(|n| n.end_s <= 1. && n.end_s > n.start_s));
    }

    #[test]
    fn voices_resume_across_shared_pitch() {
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
        let notes = analyze(&samples, 12000);
        assert_eq!(notes.iter().map(|n| n.pitch).collect::<Vec<_>>(), [59]);
    }

    #[test]
    fn quiet_hits_above_a_steady_floor() {
        let mut samples = chord_audio(&[(54, 0.15)]);
        for (i, frame) in samples.chunks_exact_mut(120).enumerate() {
            // 短脉冲产生可重复的宽带底噪和两次较弱的敲击。
            frame[60] += if matches!(i, 20 | 65) { 0.009 } else { 0.003 };
        }
        let notes = analyze(&samples, 12000);
        let hits: Vec<_> = notes
            .iter()
            .filter(|n| n.role == "drums")
            .map(|n| n.start_s)
            .collect();
        assert_eq!(hits, [0.2, 0.65]);
    }
}
