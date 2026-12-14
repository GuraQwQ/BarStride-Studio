use super::DetectedNote;
use rustfft::{FftPlanner, num_complex::Complex32};
use std::f32::consts::TAU;

fn median(mut power: [f32; 9]) -> f32 {
    power.sort_unstable_by(f32::total_cmp);
    power[4]
}

// 用置信度和泛音衰减区分重叠音高。窗内起止渐变，保留滑音及轻微失谐。
fn pitch_weights(weights: &mut [[f32; 3]], notes: &[DetectedNote], time: f64, bin_hz: f32) {
    // 未被音符解释的持续成分保留在伴奏中。
    weights.fill([0.0, 0.0, 0.015]);
    for note in notes {
        let role = match note.role.as_str() {
            "bass" => 0,
            "lead" => 1,
            "accompaniment" => 2,
            _ => continue,
        };
        let distance = (note.start_s - time).max(time - note.end_s).max(0.0) as f32;
        let gain = note.confidence * (1.0 - distance * 2.0 * bin_hz);
        if gain <= 0.0 {
            continue;
        }
        let base = 440.0 * 2.0_f32.powf((note.pitch as f32 - 69.0) / 12.0) / bin_hz;
        for harmonic in 1..=16 {
            let center = base * harmonic as f32;
            if center >= weights.len() as f32 {
                break;
            }
            let width = 0.85 + 0.016 * center;
            let first = (center - 4.0 * width).ceil() as usize;
            let last = ((center + 4.0 * width) as usize).min(weights.len() - 1);
            let power = (gain / harmonic as f32).powi(2);
            for (i, bin) in weights[first..=last].iter_mut().enumerate() {
                let offset = ((first + i) as f32 - center) / width;
                bin[role] += power * (-0.5 * offset * offset).exp();
            }
        }
    }
}

pub(super) fn isolate(samples: &[f32], rate: u32, notes: &[DetectedNote], role: &str) -> Vec<f32> {
    let mut output = vec![0.0; samples.len()];
    if samples.is_empty() || rate == 0 {
        return output;
    }
    let part = match role {
        "bass" => 0,
        "lead" => 1,
        "accompaniment" => 2,
        "drums" => 3,
        _ => return output,
    };
    let size = (rate as usize / 16).max(64).next_power_of_two();
    let hop = size / 4;
    let bins = size / 2 + 1;
    let window: Vec<_> = (0..size)
        .map(|i| 0.5 - 0.5 * (TAU * i as f32 / size as f32).cos())
        .collect();
    let mut planner = FftPlanner::new();
    let forward = planner.plan_fft_forward(size);
    let inverse = planner.plan_fft_inverse(size);
    let mut block = vec![Complex32::default(); size];
    let mut scratch = vec![
        Complex32::default();
        forward
            .get_inplace_scratch_len()
            .max(inverse.get_inplace_scratch_len())
    ];
    let mut weights = vec![[0.0; 3]; bins];
    let mut spectra = std::array::from_fn::<_, 9, _>(|_| vec![Complex32::default(); bins]);
    let count = samples.len().div_ceil(hop) + 3;
    let span = |frame: usize| {
        (frame * hop).max(3 * hop)..(frame * hop + size).min(3 * hop + samples.len())
    };

    // 滚动九帧，前后各看四帧。仅保存正频率，频谱内存不随片段时长增长。
    for next in 0..count + 4 {
        spectra.rotate_left(1);
        if next < count {
            block.fill(Complex32::default());
            for pos in span(next) {
                let i = pos - next * hop;
                block[i].re = samples[pos - 3 * hop] * window[i];
            }
            forward.process_with_scratch(&mut block, &mut scratch);
            spectra[8].copy_from_slice(&block[..bins]);
        }
        if next < 4 {
            continue;
        }
        let frame = next - 4;
        let time = (frame as f64 - 1.0) * hop as f64 / rate as f64;
        if part != 3 {
            pitch_weights(&mut weights, notes, time, rate as f32 / size as f32);
        }
        // 边界重复有效帧，避免补零把短音一律判成打击。帧号 1..=count-2 加上前瞻偏移 4。
        let rows: [_; 9] =
            std::array::from_fn(|i| &spectra[(frame + i).clamp(5, count + 2) - frame]);
        for (k, bin) in weights.iter().enumerate() {
            let harmonic = median(rows.map(|row| row[k].norm_sqr()));
            let transient = median(std::array::from_fn(|i| {
                spectra[4][(k + i).saturating_sub(4).min(bins - 1)].norm_sqr()
            }));
            let drum = transient / (harmonic + transient + 1e-20);
            let mask = if part == 3 {
                drum
            } else {
                (1.0 - drum) * bin[part] / (bin[0] + bin[1] + bin[2])
            };
            block[k] = spectra[4][k] * mask;
            if k > 0 && k < bins - 1 {
                block[size - k] = block[k].conj();
            }
        }
        inverse.process_with_scratch(&mut block, &mut scratch);
        // 周期 Hann 窗四倍重叠的平方和恒为 3/2，补齐两端后同样成立。
        for pos in span(frame) {
            let i = pos - frame * hop;
            output[pos - 3 * hop] += block[i].re * window[i] / (1.5 * size as f32);
        }
    }
    output
}
