//! 仅对波形确实来自出厂立式钢琴的立体声块，用同键采样复测按键和阻尼。
use super::{DetectedNote, reference_audio};
use crate::project::{Result, ensure};
use crate::studio::project_assets::{digest_checked, file_digest, hex};
use rustfft::{Fft, FftPlanner, num_complex::Complex32};
use sha2::{Digest, Sha256};
use std::{
    cell::OnceCell,
    fs::File,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const SFZ: &str = "BarstrideUprightPianoKW.sfz";
const RATE: usize = 12000;
const FFT: usize = 4096;
const SECONDS: usize = 4;
const HEAD: usize = 1440; // 前 120 ms
const STEP: usize = 240;
const SEARCH: usize = 540; // 起音两侧各 45 ms
type Spectrum = [Vec<Complex32>; 2];

struct Sample {
    pcm: Vec<f32>,
    spectrum: Spectrum,
    head_energy: f32,
}

impl Sample {
    fn phase_score(&self, signal: &Spectrum) -> f32 {
        self.spectrum
            .iter()
            .flatten()
            .zip(signal.iter().flatten())
            .map(|(a, b)| a.re * b.re + a.im * b.im)
            .sum()
    }
}

// 两个声道各自做带噪声底的近似 PHAT 白化，再联合归一化，保留左右相位。
fn whiten(pcm: &[f32], fade: usize, fft: &dyn Fft<f32>) -> Spectrum {
    let mut energy = 0.;
    let mut channels: Spectrum = std::array::from_fn(|ch| {
        let mut bins = vec![Complex32::default(); FFT];
        for (i, pair) in pcm.chunks_exact(2).enumerate() {
            let edge = i.min(pcm.len() / 2 - i - 1);
            let w = if edge < fade {
                0.5 - 0.5 * (std::f32::consts::PI * edge as f32 / fade as f32).cos()
            } else {
                1.
            };
            bins[i].re = pair[ch] * w;
        }
        fft.process(&mut bins);
        let floor = bins
            .iter()
            .map(|b| b.norm_sqr())
            .fold(0f32, f32::max)
            .sqrt()
            * 0.001
            + 1e-8;
        for b in &mut bins {
            *b /= (b.norm() + floor).powf(0.95);
            energy += b.norm_sqr();
        }
        bins
    });
    let norm = energy.sqrt().max(1e-8);
    for b in channels.iter_mut().flatten() {
        *b /= norm;
    }
    channels
}

// 只接受由键中心和力度层推导出的厂方样本名，不把 SFZ 字符串直接交给文件系统。
fn sample_name(center: usize, source: &str) -> Option<String> {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let layer = if source.ends_with("vH.flac") {
        'H'
    } else {
        'L'
    };
    let file = format!("{}{}v{layer}.flac", NAMES[center % 12], center / 12 - 1);
    (source.strip_prefix("samples/") == Some(file.as_str())).then_some(file)
}

pub(super) struct Bank {
    pub(super) id: String,
    regions: Vec<Region>,
}

struct Region {
    lo: usize,
    hi: usize,
    center: usize,
    path: PathBuf,
    hash: String,
    audio: OnceCell<Result<(Vec<f32>, u32)>>,
}

impl Bank {
    pub(super) fn open(factory: &Path) -> Option<Self> {
        let folder = factory.canonicalize().ok()?.join("piano");
        let sfz = folder.join(SFZ);
        let bank = folder.join("samples");
        if sfz.canonicalize().ok()? != sfz
            || bank.canonicalize().ok()? != bank
            || sfz.metadata().ok()?.len() > 65536
        {
            return None;
        }
        let config = std::fs::read_to_string(sfz).ok()?;
        let mut digest = Sha256::new()
            .chain_update(SFZ)
            .chain_update(Sha256::digest(&config));
        let mut regions = Vec::new();
        let mut layers = [0u8; 109];
        for region in config.split("<region>").skip(1) {
            let field = |key: &str| region.split_whitespace().find_map(|s| s.strip_prefix(key));
            let center: usize = field("key=")
                .or_else(|| field("pitch_keycenter="))?
                .parse()
                .ok()?;
            let lo = field("lokey=").map_or(Some(center), |x| x.parse().ok())?;
            let hi = field("hikey=").map_or(Some(center), |x| x.parse().ok())?;
            if lo < 21 || lo > center || center > hi || hi > 108 {
                return None;
            }
            let name = sample_name(center, field("sample=")?)?;
            let layer = if name.ends_with("vH.flac") { 2 } else { 1 };
            for mask in &mut layers[lo..=hi] {
                if *mask & layer != 0 {
                    return None;
                }
                *mask |= layer;
            }
            let path = bank.join(&name);
            if path.canonicalize().ok()? != path {
                return None;
            }
            let (hash, _) = file_digest(&path).ok()?;
            digest.update(name);
            digest.update(&hash);
            regions.push(Region {
                lo,
                hi,
                center,
                path,
                hash,
                audio: OnceCell::new(),
            });
        }
        layers[21..].iter().all(|&mask| mask == 3).then(|| Self {
            id: hex(&digest.finalize()),
            regions,
        })
    }
}

impl Region {
    fn decode(&self) -> Result<(Vec<f32>, u32)> {
        // 首次用到时在只读共享句柄下复核并解码，后续块复用内存，不锁住音色安装目录。
        let mut input = File::options().read(true).share_mode(1).open(&self.path)?;
        ensure(
            self.path.canonicalize()? == self.path
                && digest_checked(&mut input, || Ok(()))?.0 == self.hash,
            "校准采样已变化，请重新分析",
        )?;
        let (mut pcm, rate, channels) = reference_audio::preview(&self.path)?;
        ensure(channels == 2, "出厂钢琴校准需要双声道采样")?;
        let max_ratio = 2f64.powf((self.hi - self.center) as f64 / 12.);
        pcm.truncate((SECONDS as f64 * rate as f64 * max_ratio).ceil() as usize * 2 + 2);
        pcm.shrink_to_fit();
        Ok((pcm, rate))
    }
}

fn samples(
    bank: &Bank,
    needed: &[bool; 109],
    phase: f64,
    fft: &dyn Fft<f32>,
    cancel: &AtomicBool,
) -> Result<Vec<Vec<Sample>>> {
    let mut keys: Vec<Vec<Sample>> = (0..109).map(|_| Vec::new()).collect();
    for region in &bank.regions {
        ensure(!cancel.load(Ordering::Relaxed), "已取消长曲分析")?;
        let (lo, hi, center) = (region.lo, region.hi, region.center);
        if !needed[lo..=hi].contains(&true) {
            continue;
        }
        let (pcm, rate) = region
            .audio
            .get_or_init(|| region.decode())
            .as_ref()
            .map_err(|e| format!("无法读取钢琴校准采样：{e}"))?;
        for pitch in lo..=hi {
            if !needed[pitch] {
                continue;
            }
            let ratio =
                *rate as f64 * 2f64.powf((pitch as f64 - center as f64) / 12.) / RATE as f64;
            let mut wave = Vec::with_capacity(2 * SECONDS * RATE);
            for i in 0..SECONDS * RATE {
                let pos = (i as f64 + phase) * ratio;
                let k = pos as usize * 2;
                if k + 3 >= pcm.len() {
                    break;
                }
                for ch in k..k + 2 {
                    wave.push(pcm[ch] + (pcm[ch + 2] - pcm[ch]) * pos.fract() as f32);
                }
            }
            let spectrum = whiten(wave.get(..2 * HEAD).ok_or("钢琴校准采样过短")?, 108, fft);
            let head_energy = dot(&wave[..2 * HEAD], &wave[..2 * HEAD]);
            keys[pitch].push(Sample {
                pcm: wave,
                spectrum,
                head_energy,
            });
        }
    }
    Ok(keys)
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

struct Match<'a> {
    note: usize,
    start: usize,
    wave: &'a [f32],
    gains: Vec<f32>,
    finished: bool,
}

// 多个同时发声的音共享谐波，联合求每个模板的增益。小对角项避免近同音时奇异。
fn fit(waves: &[&[f32]], target: &[f32]) -> Vec<f32> {
    let n = waves.len();
    let mut a = vec![vec![0f64; n + 1]; n];
    for (i, w) in waves.iter().enumerate() {
        for j in 0..=i {
            a[i][j] = f64::from(dot(w, waves[j]));
            a[j][i] = a[i][j];
        }
        a[i][i] += 0.0001;
        a[i][n] = f64::from(dot(w, target));
    }
    for i in 0..n {
        let pivot = a[i][i];
        for v in &mut a[i][i..] {
            *v /= pivot;
        }
        for j in 0..n {
            if i == j {
                continue;
            }
            let scale = a[j][i];
            for k in i..=n {
                a[j][k] -= scale * a[i][k];
            }
        }
    }
    a.iter().map(|row| row[n] as f32).collect()
}

fn median(v: &[f32]) -> f32 {
    let mut values = [0.; 5];
    values[..v.len()].copy_from_slice(v);
    values[..v.len()].sort_unstable_by(f32::total_cmp);
    (values[v.len() / 2] + values[(v.len() - 1) / 2]) * 0.5
}

fn damping(gains: &[f32], level: f32) -> Option<usize> {
    // 一个低谷可能是其他声部的瞬时干涉，连续两种窗宽都下降才算阻尼。
    (3..gains.len().saturating_sub(2)).find(|&j| {
        gains[j] < level * 0.52
            && median(&gains[j..j + 3]) < level * 0.5
            && median(&gains[j..(j + 5).min(gains.len())]) < level * 0.45
    })
}

// 和弦拍频和短促的谐波相消也可能产生持续数十毫秒的低谷。键仍在发声时，
// 同一相位模板的增益会稳定回到前段范围；真正的阻尼之后不应出现这种恢复。
fn sustained_damping(gains: &[f32], level: f32) -> Option<usize> {
    let first = damping(gains, level)?;
    if first < 20 || gains.len() < first + 12 {
        return Some(first);
    }
    let recovery = gains[first + 2..].windows(10).rposition(|window| {
        window
            .iter()
            .filter(|&&g| (0.6 * level..1.45 * level).contains(&g))
            .count()
            >= 8
    });
    if let Some(at) = recovery {
        let resume = first + 2 + at;
        return damping(&gains[resume..], level).map(|j| j + resume);
    }
    Some(first)
}

// 重击后的增益受新触键干扰。只取重击前完整的三帧，要求连续衰减至半幅以下。
fn restrike_damping(gains: &[f32], level: f32, start: usize, next: usize) -> Option<usize> {
    let frames = (next / STEP).checked_sub(start.div_ceil(STEP))?;
    if frames < 6 {
        return None;
    }
    let tail = gains.get(frames - 3..frames)?;
    (tail[0] > tail[1]
        && tail[1] > tail[2]
        && tail[0] < 0.9 * level
        && tail[1] < 0.65 * level
        && tail[2] < 0.5 * level)
        .then_some(frames - 2)
}

pub(super) fn refine(
    bank: &Bank,
    pcm: &[f32],
    channels: usize,
    rate: u32,
    notes: &mut Vec<DetectedNote>,
    cancel: &AtomicBool,
) -> Result<()> {
    let check = || ensure(!cancel.load(Ordering::Relaxed), "已取消长曲分析");
    check()?;
    if channels != 2
        || !(RATE as u32..=384000).contains(&rate)
        || !(3..=4096).contains(&notes.len())
        || pcm.len() / 2 > rate as usize * 33
    {
        return Ok(());
    }
    let mut needed = [false; 109];
    for n in notes.iter() {
        if !(21..=108).contains(&n.pitch)
            || n.role == "drums"
            || !(0.0..=33.).contains(&n.start_s)
            || !(n.start_s..=33.).contains(&n.end_s)
        {
            return Ok(());
        }
        let pitch = n.pitch as usize;
        needed[pitch] = true;
        if pitch >= 33 {
            needed[pitch - 12] = true;
        }
        if pitch <= 96 {
            needed[pitch + 12] = true;
        }
    }
    let mut planner = FftPlanner::new();
    let forward = planner.plan_fft_forward(FFT);
    let inverse = planner.plan_fft_inverse(FFT);
    let stride = rate as usize / RATE;
    let phase = 0.5 - 0.5 * RATE as f64 / rate as f64;
    let keys = samples(bank, &needed, phase, forward.as_ref(), cancel)?;
    let mut audio = Vec::with_capacity(pcm.len() / stride);
    for i in 0..pcm.len() / 2 * RATE / rate as usize {
        let first = i * rate as usize / RATE;
        let last = (i + 1) * rate as usize / RATE;
        for ch in 0..2 {
            audio.push((first..last).map(|j| pcm[2 * j + ch]).sum::<f32>() / (last - first) as f32);
        }
    }
    let mut hits = Vec::new();
    let mut strong = 0;
    let mut window = vec![0.; FFT * 2];
    let mut corr = vec![Complex32::default(); FFT];
    for (index, n) in notes.iter().enumerate() {
        check()?;
        let at = (n.start_s * RATE as f64).round() as usize;
        let origin = at.saturating_sub(SEARCH);
        let pad = SEARCH.saturating_sub(at) * 2;
        let Some(segment) = audio.get(origin * 2..) else {
            continue;
        };
        let len = segment.len().min(window.len() - pad);
        window.fill(0.);
        window[pad..pad + len].copy_from_slice(&segment[..len]);
        let signal = whiten(&window, 61, forward.as_ref());
        let mut best = (0f32, 0, 0);
        for (layer, sample) in keys[n.pitch as usize].iter().enumerate() {
            for (i, v) in corr.iter_mut().enumerate() {
                *v = sample.spectrum[0][i].conj() * signal[0][i]
                    + sample.spectrum[1][i].conj() * signal[1][i];
            }
            inverse.process(&mut corr);
            for (lag, c) in corr[..=SEARCH * 2].iter().enumerate() {
                if c.re > best.0 {
                    best = (c.re, layer, lag);
                }
            }
        }
        let (score, layer, lag) = best;
        if score < 0.085 {
            continue;
        }
        let start = (at + lag).saturating_sub(SEARCH);
        let wave = &keys[n.pitch as usize][layer].pcm;
        let a = &wave[..HEAD * 2];
        let Some(b) = audio.get(2 * start..2 * (start + HEAD)) else {
            continue;
        };
        let similarity = dot(a, b) / (dot(a, a) * dot(b, b)).sqrt().max(1e-9);
        if similarity < 0.12 {
            continue;
        }
        if score > 0.17 && similarity > 0.2 {
            strong += 1;
        }
        // 慢速和弦中，个别键的帧概率可能比真实阻尼早消失数秒。保留整段模板，
        // 由联合拟合的连续静音控制退出，避免模型的首次止音估计限制可测范围。
        let wave = wave.as_slice();
        hits.push(Match {
            note: index,
            start,
            wave,
            gains: Vec::new(),
            finished: false,
        });
    }
    if strong * 2 <= notes.len() || strong < 3 {
        return Ok(());
    }
    // 和弦中的内声部和同键重击也会被泛音过滤器抑制。只在定位过的触键帧
    // 核对本窗涉及的键，波形和白化相位都匹配后再联合拟合，避免把串音补成音符。
    let mut recovered = Vec::new();
    let mut extra = Vec::new();
    let mut last = [None; 109];
    let mut supported = vec![None; notes.len()];
    for hit in &hits {
        supported[hit.note] = Some(true);
    }
    hits.sort_by_key(|hit| hit.start);
    let mut tested = None;
    for hit in &hits {
        check()?;
        if tested == Some(hit.start) {
            continue;
        }
        tested = Some(hit.start);
        let anchor = &notes[hit.note];
        let at = hit.start as f64 / RATE as f64;
        let target = &audio[hit.start * 2..(hit.start + HEAD) * 2];
        let energy = dot(target, target);
        let mut spectrum = None;
        let from = notes.partition_point(|n| n.start_s < at - 0.05);
        let to = notes.partition_point(|n| n.start_s <= at + 0.05);
        // 仅在本窗以已校准音源为主时排除同击串声。独立起音和强起音保留。
        if hits.len() >= 12 && hits.len() * 5 >= notes.len() * 4 {
            for i in from..to {
                if supported[i] == Some(true) || notes[i].confidence >= 0.9 {
                    continue;
                }
                let signal = spectrum.get_or_insert_with(|| whiten(target, 108, forward.as_ref()));
                supported[i] = Some(
                    keys[notes[i].pitch as usize]
                        .iter()
                        .any(|sample| sample.phase_score(signal) >= 0.085),
                );
            }
        }
        for (pitch, layers) in keys.iter().enumerate() {
            if layers.is_empty() || last[pitch].is_some_and(|t| at - t < 0.05) {
                continue;
            }
            if notes[from..to].iter().any(|n| n.pitch as usize == pitch) {
                continue;
            }
            let mut best = None;
            for sample in layers {
                let wave = &sample.pcm[..2 * HEAD];
                if dot(wave, target) < 0.12 * (sample.head_energy * energy).sqrt() {
                    continue;
                }
                let signal = spectrum.get_or_insert_with(|| whiten(target, 108, forward.as_ref()));
                let score = sample.phase_score(signal);
                if score >= 0.20 && best.is_none_or(|(s, _)| score > s) {
                    best = Some((score, sample));
                }
            }
            if let Some((score, sample)) = best {
                last[pitch] = Some(at);
                extra.push(Match {
                    note: notes.len() + recovered.len(),
                    start: hit.start,
                    wave: &sample.pcm,
                    gains: Vec::new(),
                    finished: false,
                });
                let mut note = anchor.clone();
                note.pitch = pitch as u32;
                note.role = if pitch < 48 { "bass" } else { "accompaniment" }.into();
                note.confidence = score.clamp(0., 1.);
                note.evidence =
                    serde_json::json!({"backend":super::PIANO_LONG,"chord_match":score});
                recovered.push(note);
            }
        }
    }
    let original = notes.len();
    hits.extend(extra);
    hits.sort_by_key(|hit| hit.start);
    let mut indices = Vec::new();
    for (i, frame) in audio.chunks_exact(STEP * 2).enumerate() {
        check()?;
        indices.clear();
        let mut waves = Vec::with_capacity(32);
        for (j, hit) in hits.iter().enumerate() {
            if hit.finished {
                continue;
            }
            let len = hit.gains.len();
            if len >= 12
                && hit.gains[len - 7..]
                    .iter()
                    .all(|v| v.abs() < 0.12 * hit.gains[2])
            {
                continue;
            }
            if let Some(offset) = (i * STEP).checked_sub(hit.start)
                && let Some(wave) = hit.wave.get(offset * 2..(offset + STEP) * 2)
            {
                indices.push(j);
                waves.push(wave);
            }
        }
        if waves.is_empty() {
            continue;
        }
        // 密集快速音型中残留的弱模板不能让整窗退回模型估计。
        // 保留最近的 32 个触键；退出的模板不再进入，保证增益序列时间连续。
        let skip = waves.len().saturating_sub(32);
        let dense = waves.len() > 16;
        let gains = fit(&waves[skip..], frame);
        drop(waves);
        for &idx in &indices[..skip] {
            hits[idx].finished = true;
        }
        for (&idx, gain) in indices[skip..].iter().zip(gains) {
            let hit = &mut hits[idx];
            hit.gains.push(gain);
            let len = hit.gains.len();
            if dense && len >= 14 && len % 4 == 2 {
                let level = median(&hit.gains[1..4]);
                hit.finished = level > 0.002
                    && damping(&hit.gains[len - 14..], level).is_some()
                    && median(&hit.gains[len - 5..]) < level * 0.18;
            }
        }
    }
    check()?;
    let mut next_attack = [None; 109];
    for hit in hits.into_iter().rev() {
        let gains = &hit.gains;
        if gains.len() < 6 {
            continue;
        }
        let level = median(&gains[1..4]);
        if !level.is_finite() || level <= 0.002 {
            continue;
        }
        let n = if hit.note < original {
            &mut notes[hit.note]
        } else {
            // 弱奏和响奏共用相对稳定性门槛，不用固定响度排除内声部。
            if gains[1..4]
                .iter()
                .any(|&g| g < level * 0.6 || g > level * 1.4)
            {
                continue;
            }
            &mut recovered[hit.note - original]
        };
        let next = &mut next_attack[n.pitch as usize];
        let release = sustained_damping(gains, level)
            .into_iter()
            .chain(next.and_then(|at| restrike_damping(gains, level, hit.start, at)))
            .min();
        if hit.note >= original && release.is_none() {
            continue;
        }
        let onset = hit.start as f64 / RATE as f64;
        let mut end = n.end_s;
        if let Some(j) = release {
            // 出厂采样器释放后约 50 ms 才降到半幅。
            end = ((hit.start.div_ceil(STEP) + j) * STEP + STEP / 2) as f64 / RATE as f64 - 0.05;
        }
        if end > onset + 0.035 {
            *next = Some(hit.start);
            n.start_s = onset;
            n.end_s = end;
            n.evidence["calibrated"] = serde_json::json!(true);
        }
    }
    // 模型把整块开头的抬踏时刻附在首个事件上，筛掉串音时要保留这条跨窗证据。
    let pedal_tail = notes
        .first_mut()
        .and_then(|n| n.evidence.as_object_mut()?.remove("pedal_tail_s"));
    let mut keep = supported.into_iter();
    notes.retain(|_| keep.next() != Some(Some(false)));
    notes.extend(
        recovered
            .into_iter()
            .filter(|n| n.evidence["calibrated"] == true),
    );
    notes.sort_by(|a, b| a.start_s.total_cmp(&b.start_s).then(a.pitch.cmp(&b.pitch)));
    if let (Some(up), Some(first)) = (pedal_tail, notes.first_mut()) {
        first.evidence["pedal_tail_s"] = up;
    }
    // 有独立采样证据的下一次同键触发，是上一次按键的最迟松键点。
    let mut next = [f64::INFINITY; 109];
    for n in notes
        .iter_mut()
        .rev()
        .filter(|n| n.evidence["calibrated"] == true)
    {
        let limit = &mut next[n.pitch as usize];
        if *limit > n.start_s + 0.035 {
            n.end_s = n.end_s.min(*limit);
        }
        *limit = n.start_s;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bank_identity_tracks_samples_and_rechecks_before_decoding() -> Result<()> {
        let factory = tempfile::tempdir_in(std::env::current_dir()?)?;
        let folder = factory.path().join("piano");
        let samples = folder.join("samples");
        std::fs::create_dir_all(&samples)?;
        std::fs::write(
            folder.join(SFZ),
            "<region> lokey=21 hikey=108 pitch_keycenter=60 sample=samples/C4vL.flac\n\
             <region> lokey=21 hikey=108 pitch_keycenter=60 sample=samples/C4vH.flac",
        )?;
        let low = samples.join("C4vL.flac");
        std::fs::write(&low, b"first")?;
        assert!(Bank::open(factory.path()).is_none());
        std::fs::write(samples.join("C4vH.flac"), b"other")?;
        let bank = Bank::open(factory.path()).unwrap();
        std::fs::write(folder.join(".barstride-archive.json"), b"{}")?;
        assert_eq!(bank.id, Bank::open(factory.path()).unwrap().id);
        std::fs::write(low, b"later")?;
        assert_ne!(bank.id, Bank::open(factory.path()).unwrap().id);
        let err = bank.regions[0].decode().unwrap_err();
        assert!(err.to_string().contains("校准采样已变化"));
        assert!(bank.regions[1].decode().is_err());
        Ok(())
    }

    #[test]
    fn factory_keys_only_accept_their_own_sample_names() {
        assert_eq!(
            sample_name(63, "samples/D#4vH.flac").as_deref(),
            Some("D#4vH.flac")
        );
        for file in [
            "samples/../C4vL.flac",
            "samples/C5vL.flac",
            "samples/C4vX.flac",
        ] {
            assert!(sample_name(60, file).is_none());
        }
    }

    #[test]
    fn a_held_chord_can_recover_after_a_deep_beat() {
        let mut gains = [1f32; 68];
        gains[31..39].fill(0.26);
        gains[56..].fill(0.08);
        assert_eq!(damping(&gains, 1.), Some(31));
        assert_eq!(sustained_damping(&gains, 1.), Some(56));
        assert_eq!(sustained_damping(&gains[..53], 1.), None);
    }

    #[test]
    fn restrike_only_uses_complete_frames_before_the_new_attack() {
        let gains = [1., 1., 1., 1., 1., 0.71, 0.52, 0.34, 1.7, 1.6];
        let start = STEP / 2;
        let next = 9 * STEP + STEP / 2;
        assert_eq!(restrike_damping(&gains, 1., start, next), Some(6));
        assert_eq!(restrike_damping(&gains, 1., start, next - STEP), None);
        assert_eq!(restrike_damping(&gains, 1., start, next + STEP), None);
        assert_eq!(restrike_damping(&gains[..7], 1., start, next), None);
        assert_eq!(restrike_damping(&gains, 1., start, start), None);
    }

    #[test]
    fn chord_fit_recovers_a_quiet_inner_key_and_rejects_an_unmatched_attack() -> Result<()> {
        // 用不同的可重复宽带波形模拟各键，测试无需安装音色包。
        let mut mix = vec![0.; RATE * 4];
        let mut notes = Vec::new();
        let mut regions = Vec::new();
        for key in [48, 52, 55, 59, 66] {
            let mut state = key as u32;
            let wave: Vec<f32> = (0..RATE)
                .map(|_| {
                    state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                    state as i32 as f32 / i32::MAX as f32
                })
                .collect();
            for beat in 0..4 {
                if key != 66 {
                    for (x, y) in mix[beat * RATE..].iter_mut().zip(&wave[..RATE / 2]) {
                        *x += 0.008 * y;
                    }
                }
                if (key == 52 && beat == 3) || (key == 66 && beat != 0) {
                    continue;
                }
                let start_s = beat as f64 * 0.5;
                notes.push(DetectedNote {
                    pitch: key as u32,
                    start_s,
                    end_s: start_s + 0.4,
                    velocity: 65,
                    confidence: 0.7,
                    role: "accompaniment".into(),
                    instrument: "piano".into(),
                    alternatives: vec![],
                    evidence: serde_json::json!({}),
                });
            }
            regions.push(Region {
                lo: key,
                hi: key,
                center: key,
                path: PathBuf::new(),
                hash: String::new(),
                audio: OnceCell::from(Ok((wave, RATE as u32))),
            });
        }
        let bank = Bank {
            id: String::new(),
            regions,
        };
        notes.sort_by(|a, b| a.start_s.total_cmp(&b.start_s).then(b.pitch.cmp(&a.pitch)));
        assert_eq!(notes[0].pitch, 66);
        notes[0].evidence["pedal_tail_s"] = serde_json::json!(0.4);
        refine(
            &bank,
            &mix,
            2,
            RATE as u32,
            &mut notes,
            &AtomicBool::new(false),
        )?;
        assert_eq!(notes.len(), 16);
        assert!(notes.iter().all(|n| n.pitch != 66));
        assert_eq!(notes[0].evidence["pedal_tail_s"], 0.4);
        let recovered = notes
            .iter()
            .find(|n| n.evidence["chord_match"].is_number())
            .unwrap();
        assert_eq!((recovered.pitch, recovered.start_s), (52, 1.5));
        assert!((1.65..1.78).contains(&recovered.end_s));
        Ok(())
    }

    #[test]
    fn overlapping_keys_keep_independent_gains_and_ignore_short_dips() {
        let upper = [1., 0., 0.4, -0.4];
        let lower = [0., 1., 0.4, -0.4];
        let mut envelope = Vec::new();
        for gain in [1., 1., 1., 0.1, 1., 1., 1., 0.4, 0.3, 0.15, 0.1, 0.05] {
            let mixed: [f32; 4] = std::array::from_fn(|i| gain * upper[i] + 0.7 * lower[i]);
            let levels = fit(&[&upper, &lower], &mixed);
            assert!((levels[1] - 0.7).abs() < 0.001);
            envelope.push(levels[0]);
        }
        let reference = median(&envelope[1..4]);
        assert_eq!(damping(&envelope[..7], reference), None);
        assert_eq!(damping(&envelope, reference), Some(7));
    }
}
