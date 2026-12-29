use std::{
    fs::File,
    io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::Path,
};

use symphonia::core::{
    audio::{GenericAudioBufferRef, sample::i24},
    codecs::audio::{AudioDecoder, AudioDecoderOptions, well_known::CODEC_ID_FLAC},
    formats::{FormatReader, TrackType, probe::Hint},
    io::MediaSourceStream,
    meta::{RawValue, StandardTag, Tag},
};

use crate::project::{Result, ensure};

pub(super) struct DecodedAudio {
    pub sample_rate: u32,
    pub frames: u64,
    pub source_bpm: Option<f64>,
}

fn probe(path: &Path) -> Result<Box<dyn FormatReader>> {
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|ext| ext.to_str()) {
        hint.with_extension(ext);
    }
    let input = MediaSourceStream::new(Box::new(File::open(path)?), Default::default());
    Ok(symphonia::default::get_probe().probe(
        &hint,
        input,
        Default::default(),
        Default::default(),
    )?)
}

fn tempo_tag(tag: &Tag) -> Option<f64> {
    let bpm = |key: &str| key.eq_ignore_ascii_case("bpm") || key.eq_ignore_ascii_case("tbpm");
    let custom_comment = tag.raw.key == "TXXX"
        && tag.raw.sub_fields.as_deref().is_some_and(|fields| {
            fields.iter().any(|field| {
                field.field == "DESCRIPTION"
                    && matches!(&field.value, RawValue::String(value) if bpm(value))
            })
        });
    let value = if bpm(&tag.raw.key) || custom_comment {
        match &tag.raw.value {
            RawValue::Float(value) => Some(*value),
            RawValue::String(value) => value.trim().parse().ok(),
            RawValue::StringList(values) => values.first()?.trim().parse().ok(),
            _ => None,
        }
    } else {
        None
    };
    value
        .or(match tag.std {
            Some(StandardTag::Bpm(tempo)) => Some(tempo as f64),
            _ => None,
        })
        .filter(|tempo| (20.0..=300.0).contains(tempo))
}

fn tagged_tempo(format: &mut dyn FormatReader, track: u32) -> Option<f64> {
    let mut metadata = format.metadata();
    loop {
        if let Some(revision) = metadata.current()
            && let Some(bpm) = revision
                .media
                .tags
                .iter()
                .chain(
                    revision
                        .per_track
                        .iter()
                        .filter(|item| item.track_id == u64::from(track))
                        .flat_map(|item| &item.metadata.tags),
                )
                .find_map(tempo_tag)
        {
            return Some(bpm);
        }
        metadata.pop()?;
    }
}

fn wav_loop_tempo(path: &Path) -> Result<Option<f64>> {
    let mut wav = BufReader::new(File::open(path)?);
    let mut riff = [0; 12];
    wav.read_exact(&mut riff)?;
    if &riff[..4] != b"RIFF" || &riff[8..] != b"WAVE" {
        return Ok(None);
    }
    let end = u64::from(u32::from_le_bytes(riff[4..8].try_into()?)) + 8;
    let mut at = 12;
    while at + 8 <= end {
        let mut header = [0; 8];
        wav.read_exact(&mut header)?;
        let size = u64::from(u32::from_le_bytes(header[4..8].try_into()?));
        if at + 8 + size > end {
            break;
        }
        if &header[..4] == b"acid" && size >= 24 {
            let mut acid = [0; 24];
            wav.read_exact(&mut acid)?;
            let flags = u32::from_le_bytes(acid[..4].try_into()?);
            let bpm = f64::from(f32::from_le_bytes(acid[20..24].try_into()?));
            // ACID 的 one-shot 标记优先于 tempo，避免把单次采样误识别为循环。
            return Ok((flags & 1 == 0 && (20.0..=300.0).contains(&bpm)).then_some(bpm));
        }
        at += 8 + size + size % 2;
        wav.seek(SeekFrom::Start(at))?;
    }
    Ok(None)
}

pub(super) fn source_bpm(path: &Path) -> Result<Option<f64>> {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
        && let Some(bpm) = wav_loop_tempo(path)?
    {
        return Ok(Some(bpm));
    }
    let mut format = probe(path)?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or("素材没有音频轨")?
        .id;
    Ok(tagged_tempo(format.as_mut(), track))
}

struct AudioSource {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track: u32,
    verify_frames: Option<u64>,
}

impl AudioSource {
    fn new(path: &Path) -> Result<Self> {
        let format = probe(path)?;
        let track = format
            .default_track(TrackType::Audio)
            .ok_or("素材没有音频轨")?;
        let params = track
            .codec_params
            .as_ref()
            .and_then(|codec| codec.audio())
            .ok_or("无法识别音频格式")?;
        let decoder = symphonia::default::get_codecs()
            .make_audio_decoder(params, &AudioDecoderOptions::default().verify(true))?;
        let verify_frames = if params.codec == CODEC_ID_FLAC {
            track.num_frames
        } else {
            None
        };
        let track = track.id;
        Ok(Self {
            format,
            decoder,
            track,
            verify_frames,
        })
    }

    fn read(
        &mut self,
        mut visit: impl FnMut(GenericAudioBufferRef<'_>) -> Result<bool>,
    ) -> Result<()> {
        let mut frames = 0;
        while let Some(packet) = self.format.next_packet()? {
            if packet.track_id == self.track {
                let audio = self.decoder.decode(&packet)?;
                if audio.frames() == 0 {
                    continue;
                }
                frames += audio.frames() as u64;
                if !visit(audio)? {
                    return Ok(());
                }
            }
        }
        ensure(
            self.verify_frames.is_none_or(|expected| frames == expected)
                && self.decoder.finalize().verify_ok != Some(false),
            "音频素材损坏或数据不完整",
        )
    }
}

pub(super) fn preview(path: &Path) -> Result<(Vec<f32>, u32, usize)> {
    let (mut rate, mut channels) = (0, 0);
    let mut pcm = Vec::new();
    let mut block = Vec::<f32>::new();
    AudioSource::new(path)?.read(|audio| {
        let spec = (audio.spec().rate(), audio.spec().channels().count());
        if rate == 0 {
            (rate, channels) = spec;
        }
        ensure(
            spec == (rate, channels)
                && (8000..=192000).contains(&rate)
                && (1..=2).contains(&channels),
            "素材试听支持 8–192 kHz 单声道或双声道文件",
        )?;
        block.clear();
        audio.copy_to_vec_interleaved(&mut block);
        let limit = rate as usize * channels * 12;
        pcm.extend_from_slice(&block[..block.len().min(limit - pcm.len())]);
        Ok(pcm.len() < limit)
    })?;
    ensure(
        !pcm.is_empty() && pcm.iter().all(|x| x.is_finite()),
        "没有可试听的音频",
    )?;
    Ok((pcm, rate, channels))
}

// 先流式写入 PCM，再补齐 RIFF 长度。调用方负责发布或清理临时文件。
pub(super) fn decode_to_wav(
    input: &Path,
    output: &mut File,
    max_seconds: f64,
) -> Result<DecodedAudio> {
    let mut source = AudioSource::new(input)?;
    let mut source_bpm = tagged_tempo(source.format.as_mut(), source.track);
    let mut wav = BufWriter::new(output);
    wav.write_all(&[0; 44])?;
    let mut samples = Vec::<i24>::new();
    let mut bytes = Vec::new();
    let (mut sample_rate, mut channels, mut frames) = (0, 0, 0_u64);
    source.read(|audio| {
        let next_rate = audio.spec().rate();
        let next_channels = audio.spec().channels().count();
        ensure(
            (8_000..=384_000).contains(&next_rate) && (1..=2).contains(&next_channels),
            "请导入单声道或双声道音频",
        )?;
        if sample_rate == 0 {
            sample_rate = next_rate;
            channels = next_channels;
        }
        ensure(
            next_rate == sample_rate && next_channels == channels,
            "素材中途更换了采样率或声道数",
        )?;
        frames += audio.frames() as u64;
        ensure(
            frames <= (max_seconds * f64::from(sample_rate)).round() as u64,
            "音频素材超出时间轴",
        )?;
        ensure(
            frames * channels as u64 * 3 <= u64::from(u32::MAX - 37),
            "素材超出 WAV 容量",
        )?;
        samples.clear();
        audio.copy_to_vec_interleaved(&mut samples);
        bytes.clear();
        bytes.extend(samples.iter().flat_map(|sample| {
            let [a, b, c, _] = sample.inner().to_le_bytes();
            [a, b, c]
        }));
        wav.write_all(&bytes)?;
        Ok(true)
    })?;
    ensure(frames > 0, "素材没有可用采样")?;
    let data = (frames * channels as u64 * 3) as u32;
    let padding = data % 2;
    if padding == 1 {
        wav.write_all(&[0])?;
    }
    let stride = channels as u16 * 3;
    wav.rewind()?;
    wav.write_all(b"RIFF")?;
    wav.write_all(&(36 + data + padding).to_le_bytes())?;
    wav.write_all(b"WAVEfmt ")?;
    wav.write_all(&16_u32.to_le_bytes())?;
    wav.write_all(&1_u16.to_le_bytes())?;
    wav.write_all(&(channels as u16).to_le_bytes())?;
    wav.write_all(&sample_rate.to_le_bytes())?;
    wav.write_all(&(sample_rate * u32::from(stride)).to_le_bytes())?;
    wav.write_all(&stride.to_le_bytes())?;
    wav.write_all(&24_u16.to_le_bytes())?;
    wav.write_all(b"data")?;
    wav.write_all(&data.to_le_bytes())?;
    wav.flush()?;
    if source_bpm.is_none() {
        source_bpm = tagged_tempo(source.format.as_mut(), source.track);
    }
    Ok(DecodedAudio {
        sample_rate,
        frames,
        source_bpm,
    })
}

pub(super) fn read_render(
    path: &Path,
    mut visit: impl FnMut(&[f64], f64) -> Result<()>,
) -> Result<()> {
    ensure(
        path.is_absolute() && path.is_file(),
        "请指定本地音频文件的绝对路径",
    )?;
    let mut samples = Vec::new();
    AudioSource::new(path)?.read(|audio| {
        ensure(
            audio.spec().rate() == 48000 && audio.spec().channels().count() == 2,
            "成品测量需要 48 kHz 双声道音频",
        )?;
        let ceiling = match audio {
            GenericAudioBufferRef::S32(_) | GenericAudioBufferRef::U32(_) => 1. - 1. / 2147483648.,
            GenericAudioBufferRef::S16(_) | GenericAudioBufferRef::U16(_) => 1. - 1. / 32768.,
            GenericAudioBufferRef::S24(_) | GenericAudioBufferRef::U24(_) => 1. - 1. / 8388608.,
            GenericAudioBufferRef::S8(_) | GenericAudioBufferRef::U8(_) => 1. - 1. / 128.,
            _ => 1.,
        };
        samples.clear();
        audio.copy_to_vec_interleaved(&mut samples);
        visit(&samples, ceiling)?;
        Ok(true)
    })
}

pub(super) fn read_audio_frames(
    path: &Path,
    offset: u64,
    frames: u64,
    mut visit: impl FnMut(&[f32], u32, usize) -> Result<()>,
) -> Result<()> {
    let mut source = AudioSource::new(path)?;
    let end = offset.checked_add(frames).ok_or("无效的音频采样范围")?;
    let mut at = 0_u64;
    let mut interleaved = Vec::<f32>::new();
    source.read(|audio| {
        let from = at;
        at += audio.frames() as u64;
        if at > offset && from < end {
            let first = offset.saturating_sub(from) as usize;
            let last = (end.min(at) - from) as usize;
            let channels = audio.spec().channels().count();
            let rate = audio.spec().rate();
            ensure(
                (8_000..=384_000).contains(&rate) && (1..=2).contains(&channels),
                "请使用单声道或双声道录音",
            )?;
            interleaved.clear();
            audio.copy_to_vec_interleaved(&mut interleaved);
            visit(
                &interleaved[first * channels..last * channels],
                rate,
                channels,
            )?;
        }
        Ok(at < end)
    })?;
    ensure(at >= end, "音频素材数据不完整")
}

pub(super) fn read_mono_frames(
    path: &Path,
    offset: u64,
    frames: u64,
    mut visit: impl FnMut(&[f32], u32) -> Result<()>,
) -> Result<()> {
    let mut mono = Vec::new();
    read_audio_frames(path, offset, frames, |samples, rate, channels| {
        if channels == 1 {
            return visit(samples, rate);
        }
        mono.clear();
        mono.extend(
            samples
                .chunks_exact(2)
                .map(|frame| (frame[0] + frame[1]) * 0.5),
        );
        visit(&mono, rate)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acid_metadata_reads_fractional_tempo_and_respects_one_shots() -> Result<()> {
        let folder = tempfile::tempdir_in(if cfg!(windows) { "." } else { "/tmp" })?;
        let path = folder.path().join("loop.wav");
        let mut acid = [0_u8; 24];
        acid[20..].copy_from_slice(&127.5_f32.to_le_bytes());
        let mut wav = b"RIFF\x24\0\0\0WAVEacid\x18\0\0\0".to_vec();
        wav.extend(acid);
        std::fs::write(&path, &wav)?;
        assert_eq!(source_bpm(&path)?, Some(127.5));
        wav[20] = 1;
        std::fs::write(&path, &wav)?;
        assert_eq!(wav_loop_tempo(&path)?, None);
        Ok(())
    }
}
