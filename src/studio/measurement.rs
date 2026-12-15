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
