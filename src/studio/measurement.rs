//! 测量保留渲染器的原始浮点采样。整数转换只发生在生成试听副本时。
use std::{io::Write, ops::Range, path::Path};

use crate::project::{Result, ensure, write_file};
use sha2::{Digest, Sha256};

pub(crate) struct Measurement {
    pub(super) wav: Vec<u8>,
    data: Range<usize>,
    pub(super) peak: f64,
    pub(super) pcm_id: String,
}

pub(super) fn pcm_id(format: &str, bytes: &[u8]) -> String {
    let mut id = format!("pcm-{format}-48000x2-sha256-");
    for byte in Sha256::digest(bytes) {
        use std::fmt::Write;
        write!(&mut id, "{byte:02x}").unwrap();
    }
    id
}

pub(super) fn samples(pcm: &[u8]) -> impl Iterator<Item = f64> + '_ {
    pcm.chunks_exact(4)
        .map(|word| f64::from(f32::from_le_bytes(word.try_into().unwrap())))
}

impl Measurement {
    pub(crate) fn open(path: &Path) -> Result<Self> {
        let wav = std::fs::read(path)?;
        let data = super::rendered_pcm(&wav)?;
        let mut peak = 0_f64;
        for value in samples(&wav[data.clone()]) {
            ensure(
                value.is_finite(),
                "浮点渲染含非有限采样，请检查音源与效果链",
            )?;
            peak = peak.max(value.abs());
        }
        let pcm_id = pcm_id("f32le", &wav[data.clone()]);
        Ok(Self {
            wav,
            data,
            peak,
            pcm_id,
        })
    }

    pub(crate) fn pcm(&self) -> &[u8] {
        &self.wav[self.data.clone()]
    }

    pub(super) fn audition(&self, gain: f64) -> Vec<u8> {
        audition(samples(self.pcm()), self.data.len() / 8, gain)
    }

    pub(crate) fn write_audition(&self, path: &Path) -> Result<()> {
        let wav = self.audition(audition_gain(self.peak));
        write_file(path, |file| Ok(file.write_all(&wav)?))
    }
}

// 只测实际选区的未补偿渲染。跃变可能来自鼓点或辅音，返回时间供复听，不能直接判成爆音。
pub(super) fn waveform(data: &[u8]) -> serde_json::Value {
    const RATE: usize = 48_000;
    const BLOCK: usize = RATE / 100;
    let frames = data.len() / 8;
    let mut sums = [0.0; 8];
    let mut counts = [0usize; 8];
    let mut previous = [0.0; 2];
    let mut largest = (0.0, 0usize);
    let mut peak = (0.0, 0usize);
    let mut power = Vec::with_capacity(frames.div_ceil(BLOCK));
    for (block, pcm) in data.chunks(BLOCK * 8).enumerate() {
        let mut energy = 0.0;
        for (i, sample) in samples(pcm).enumerate() {
            let frame = block * BLOCK + i / 2;
            let channel = i % 2;
            let jump = (sample - previous[channel]).abs();
            if frame > 0 && jump > largest.0 { largest = (jump, frame); }
            if sample.abs() > peak.0 { peak = (sample.abs(), frame); }
            previous[channel] = sample;
            let bin = frame * 8 / frames;
            counts[bin] += 1;
            sums[bin] += sample * sample;
            energy += sample * sample;
        }
        power.push(energy / (pcm.len()/4) as f64);
    }
    let rms = std::array::from_fn::<_,8,_>(|i| {
        (sums[i] > 0.).then(|| 10. * (sums[i] / counts[i] as f64).log10())
    });
    let mut gaps = Vec::new();
    // 仅报告两端都有信号且连续至少 80 ms 的低电平段，最多八处。
    let threshold = (power.iter().copied().fold(0.0_f64, f64::max) * 0.001).min(1e-5);
    let mut last = None;
    for (index, level) in power.iter().enumerate() {
        if *level <= threshold { continue; }
        if let Some(end) = last && index >= end+8 {
            gaps.push([end as f64/100.,index as f64/100.]);
            if gaps.len() == 8 { break; }
        }
        last = Some(index+1);
    }
    serde_json::json!({"max_step":largest.0, "max_step_s":largest.1 as f64 / RATE as f64,
        "peak_s":(peak.0 > 0.).then_some(peak.1 as f64 / RATE as f64),
        "internal_gaps_s":gaps,"rms_8_dbfs":rms})
}

#[test]
fn waveform_tracks_channels_gaps_and_silence() {
    let pcm:Vec<_>=(0..9600).flat_map(|i| {
        let level=if (960..2400).contains(&i) || (7200..8400).contains(&i) {0.5_f32} else {0.};
        [level,-level].into_iter().flat_map(f32::to_le_bytes)
    }).collect();
    let v=waveform(&pcm);
    assert_eq!(v["internal_gaps_s"],serde_json::json!([[0.05,0.15]]));
    assert_eq!(v["max_step_s"],0.02);
    assert_eq!(v["peak_s"],0.02);
    assert!(waveform(&pcm[..800])["peak_s"].is_null());
    assert_eq!(v["max_step"],0.5);
    assert!(v["rms_8_dbfs"][4].is_null());
    assert_eq!(waveform(&pcm[..800])["max_step"],0.0);
}

// 双方共用增益，保留电平差。超满刻度时留 1 dB 余量，极小信号抬到 -24 dBFS。
pub(super) fn audition_gain(peak: f64) -> f64 {
    if peak > 1.0 {
        10_f64.powf(-1.0 / 20.0) / peak
    } else if peak > 0.0 && peak < 10_f64.powf(-60.0 / 20.0) {
        10_f64.powf(-24.0 / 20.0) / peak
    } else {
        1.0
    }
}

pub(super) fn audition(samples: impl Iterator<Item = f64>, frames: usize, gain: f64) -> Vec<u8> {
    wave(samples,frames,Some(gain))
}

pub(crate) fn wave_header(frames:usize,rate:u32,channels:u16,pcm16:bool)->Vec<u8>{
    let bytes=channels * if pcm16 {2}else{4};
    let size = frames as u32 * u32::from(bytes);
    let mut wav = Vec::with_capacity(44);
    wav.extend(b"RIFF");
    wav.extend((size + 36).to_le_bytes());
    wav.extend(b"WAVEfmt \x10\0\0\0");
    wav.extend(if pcm16{1u16}else{3}.to_le_bytes());
    wav.extend(channels.to_le_bytes());
    wav.extend(rate.to_le_bytes());
    wav.extend((rate*u32::from(bytes)).to_le_bytes());
    wav.extend(bytes.to_le_bytes());
    wav.extend((bytes*8/channels).to_le_bytes());
    wav.extend(b"data");
    wav.extend(size.to_le_bytes());
    wav
}

pub(in crate::studio) fn wave(samples: impl Iterator<Item=f64>,frames:usize,gain:Option<f64>)->Vec<u8> {
    let mut wav=wave_header(frames,48000,2,gain.is_some());
    let size=frames*if gain.is_some(){4}else{8};
    wav.reserve(size);
    for value in samples {
        if let Some(gain)=gain {
            wav.extend(((value * gain * 32768.0).round() as i16).to_le_bytes());
        }else{
            wav.extend((value as f32).to_le_bytes());
        }
    }
    debug_assert_eq!(wav.len(), size as usize + 44);
    wav
}

pub(super) fn audition_id(wav: &[u8]) -> String {
    pcm_id("s16le", &wav[44..])
}
