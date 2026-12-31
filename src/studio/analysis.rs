use std::{collections::HashSet, io::Write, ops::Range, path::Path};

use serde::{Deserialize, Serialize};

use crate::project::{Result, ensure, write_file};

use super::{
    reference_audio,
    song::{AudioClip, AutomationPoint, Change, Mix, Note, ParamRef, ParamTarget, Song, TrackKind, TrackRole},
    workbench::{Excerpt, ExcerptSource, Workbench},
};

#[path = "compare_render.rs"]
mod comparison;
pub use comparison::DifferenceMode;
pub(super) use comparison::{review_pair, subtract, verified_pcm};
pub use comparison::{CompareRequest, ReviewLevel, compare_render};
#[path = "measurement.rs"]
mod measurement;
pub(super) use measurement::{Measurement, wave, wave_header};

#[derive(Clone, Copy, Deserialize, Serialize, Default, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MixOutput {
    #[default]
    Audition,
    Measurement,
}

#[derive(Clone, Copy, Deserialize, Serialize, schemars::JsonSchema)]
pub struct MixAnalysisRequest {
    pub first_bar: u32,
    pub last_bar: u32,
    pub track: Option<u32>,
    #[serde(default)]
    pub source: ExcerptSource,
    #[serde(default)]
    pub output: MixOutput,
}

impl MixAnalysisRequest {
    pub(super) fn range(self, song: &Song) -> Result<Range<u32>> {
        let timing = song.timing();
        let end = song.end();
        let range = timing.bars(self.first_bar, self.last_bar);
        ensure(
            self.first_bar > 0
                && self.first_bar <= self.last_bar
                && range.start < end
                && timing.before_bar(self.last_bar) < end,
            "指定的全曲小节超出演奏范围",
        )?;
        Ok(range.start..range.end.min(end))
    }
}

#[derive(Serialize)]
pub struct MixAnalysis {
    pub revision: u32,
    pub source: ExcerptSource,
    pub track: Option<u32>,
    pub start: u32,
    pub end: u32,
    pub audio_start: u32,
    pub render_ms: u64,
    pub audio: Levels,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub read_set: Vec<super::resource::EvidenceRef>,
    pub evidence: MixEvidence,
}

#[derive(Serialize)]
pub struct MixEvidence {
    evidence_id: String,
    algorithm: &'static str,
    read_scope: serde_json::Value,
    projection_id: String,
    render_spec_id: String,
    render_spec: super::render::RenderSpec,
    candidate_version: Option<String>,
    pcm_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    audition_pcm_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    audition_gain_db: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    audition_spec: Option<super::render::RenderSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output: Option<MixOutput>,
    bpm_tenths: u32,
}

// 同一测量窗优先覆盖峰值。余下的附件额度用于补听窗首、窗尾，绝不发送预卷。
fn review_spans(pcm:&[u8],rate:usize,slots:usize)->Vec<Range<usize>> {
    let frames=pcm.len()/8;
    let limit=rate*8;
    if frames<=limit {return vec![0..frames];}
    let peak=measurement::samples(pcm).enumerate().fold((0,0.),|(at,peak),(i,s)|
        if s.abs()>peak {(i/2,s.abs())} else {(at,peak)}).0;
    let mut parts=Vec::new();
    let mut from=0;
    for slot in 0..slots {
        if from==frames {break;}
        if slot+1==slots && frames-from>limit {
            from=if peak>=from+limit {peak.saturating_sub(limit/2).min(frames-limit)}
                else if peak<from {frames-limit} else {from};
        }
        let end=frames.min(from+limit);
        parts.push(from..end);
        from=end;
    }
    parts
}

#[test]
fn review_reaches_late_peak_without_preroll() {
    let mut pcm=vec![0;16*48000*8];
    let at=15*48000*8+4;
    pcm[at..at+4].copy_from_slice(&1f32.to_le_bytes());
    assert_eq!(review_spans(&pcm,48000,1),[384000..768000]);
    assert_eq!(review_spans(&pcm,48000,3),[0..384000,384000..768000]);
}

// 在实际截取的同一段上估算 LUFS，量化为试听 WAV 后再复测，避免整段响度掩盖局部差异。
fn team_loudness(samples: impl Iterator<Item = f64>) -> (Option<f64>, f64) {
    let mut filters = [KWeight::default(), KWeight::default()];
    let mut power = Vec::new();
    let mut peak = 0_f64;
    let mut samples = samples;
    while let (Some(l), Some(r)) = (samples.next(), samples.next()) {
        peak = peak.max(l.abs()).max(r.abs());
        power.push(filters[0].power(l) + filters[1].power(r));
    }
    (integrated_lufs(&power, 48000), peak)
}

fn matched_team_pair(pair: [&[u8]; 2]) -> Option<([Vec<u8>; 2], [f64; 2], [f64; 2])> {
    let levels = pair.map(|pcm| team_loudness(measurement::samples(pcm)));
    let lufs = [levels[0].0?, levels[1].0?];
    // 只衰减，两边都留至少 1 dB 采样峰值余量。
    let target = (0..2).map(|i| lufs[i] - (1.0 + 20.0 * levels[i].1.log10()).max(0.0))
        .fold(f64::INFINITY, f64::min);
    let gains = lufs.map(|v| target - v);
    let wav = [0, 1].map(|i| measurement::audition(measurement::samples(pair[i]),
        pair[i].len() / 8, 10f64.powf(gains[i] / 20.0)));
    let final_levels = [0, 1].map(|i| team_loudness(wav[i][44..].chunks_exact(2)
        .map(|s| i16::from_le_bytes([s[0],s[1]]) as f64 / 32768.0)).0);
    let checked = [final_levels[0]?, final_levels[1]?];
    ((checked[0] - checked[1]).abs() <= 0.2).then_some((wav, gains, checked))
}

#[test]
fn team_pair_rechecks_the_encoded_wavs_and_rejects_silence() {
    let tone = |amplitude: f32| (0..48000).flat_map(|i| {
        let sample = amplitude * (std::f32::consts::TAU * 440.0 * i as f32 / 48000.0).sin();
        [sample, sample].into_iter().flat_map(f32::to_le_bytes)
    }).collect::<Vec<_>>();
    let (a, b) = (tone(0.8), tone(0.2));
    let (_, gain, checked) = matched_team_pair([&a,&b]).unwrap();
    assert!((gain[0] + 12.04).abs() < 0.1 && gain[1].abs() < 0.01);
    assert!((checked[0] - checked[1]).abs() <= 0.2);
    assert!(matched_team_pair([&a,&tone(0.0)]).is_none());
}

impl MixAnalysis {
    pub(super) fn team_pair(&self, pcm: &Measurement, prior: (&Self, &Measurement),
        time: &super::song::TimeMap, listen: bool, audio: &mut Vec<serde_json::Value>)
        -> Result<(serde_json::Value, Vec<serde_json::Value>)>
    {
        use base64::prelude::*;
        use serde_json::json;
        let (old, before) = prior;
        ensure(self.start == old.start && self.end == old.end && self.audio.frames == old.audio.frames
            && self.audio.sample_rate == 48000 && old.audio.sample_rate == 48000, "两版测量窗不一致")?;
        let frames = self.audio.frames;
        let pair = [(before, old), (pcm, self)].map(|(p, m)| {
            let at = m.audio.start_frame * 8;
            &p.pcm()[at..at + frames * 8]
        });
        // 超过单附件上限，围绕版本差异最大处截同一段，两版均排除预卷。
        let len = frames.min(8 * 48000);
        let at = if len == frames { 0 } else {
            let peak = measurement::samples(pair[0]).zip(measurement::samples(pair[1]))
                .enumerate().fold((0, 0.0), |(pos, max), (i, (a,b))| {
                    if (a-b).abs() > max { (i/2, (a-b).abs()) } else { (pos, max) }
                }).0;
            peak.saturating_sub(len / 2).min(frames - len)
        };
        let tick = |i| if i == frames { self.end }
            else { time.tick_at_seconds(time.seconds(self.start) + i as f64 / 48000.0).min(self.end) };
        let mut info = json!({"start_tick":tick(at),"end_tick":tick(at+len),"seconds":len as f64 / 48000.0,
            "gain_db":[],"matched":false,"delivered":false});
        let mut descriptions = Vec::new();
        let slice = pair.map(|p| &p[at*8..(at+len)*8]);
        if let Some((waves, gain, checked)) = matched_team_pair(slice) {
            info["matched"] = json!(true);
            info["gain_db"] = json!(gain);
            info["matched_lufs"] = json!(checked);
            if listen {
                for (label, wav) in ["首稿", "修订稿"].into_iter().zip(waves) {
                    let mut item = json!({"id":format!("team-window-{}",audio.len()+1),
                        "version_label":label,"start_tick":tick(at),"end_tick":tick(at+len),"seconds":info["seconds"]});
                    descriptions.push(item.clone());
                    item["wav_base64"] = BASE64_STANDARD.encode(wav).into();
                    audio.push(item);
                }
            }
        } else {
            info["reason"] = json!("静音、有效时长不足或量化后响度差超过 0.2 LU");
        }
        Ok((info, descriptions))
    }

    pub(super) fn team_excerpts(&self,pcm:&Measurement,time:&super::song::TimeMap,
        slots:usize,audio:&mut Vec<serde_json::Value>)->Vec<serde_json::Value>{
        use base64::prelude::*;
        let rate=self.audio.sample_rate as usize;
        let window=&pcm.pcm()[self.audio.start_frame*8..(self.audio.start_frame+self.audio.frames)*8];
        let mut descriptions=Vec::new();
        for span in review_spans(window,rate,slots) {
            let tick=|i|time.tick_at_seconds(time.seconds(self.start)+i as f64/rate as f64).min(self.end);
            let end=if span.end==self.audio.frames {self.end} else {tick(span.end)};
            let mut item=serde_json::json!({"id":format!("team-window-{}",audio.len()+1),
                "start_tick":tick(span.start),"end_tick":end,"seconds":span.len() as f64/rate as f64});
            descriptions.push(item.clone());
            let samples=measurement::samples(&window[span.start*8..span.end*8]);
            item["wav_base64"]=BASE64_STANDARD.encode(measurement::audition(samples,span.len(),1.0)).into();
            audio.push(item);
        }
        descriptions
    }

    fn audition(&mut self, pcm: &Measurement, gain: f64) -> Vec<u8> {
        let wav = pcm.audition(gain);
        self.record_audition(&wav, gain);
        wav
    }

    fn record_audition(&mut self, wav: &[u8], gain: f64) {
        self.evidence.audition_pcm_id = Some(measurement::audition_id(wav));
        self.evidence.audition_gain_db = dbfs(gain);
        self.evidence.audition_spec = Some(super::render::RenderSpec::audition(
            self.audio_start,
            self.end,
        ));
        self.evidence.output = Some(MixOutput::Audition);
    }
}

pub(super) fn content_id(kind: &str, bytes: &[u8]) -> String {
    let hash = bytes.iter().fold(0xcbf29ce484222325u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
    });
    format!("{kind}-1-{hash:016x}")
}

pub(super) fn analyze_mix(
    workbench: &Workbench,
    request: MixAnalysisRequest,
    output: Option<&Path>,
    expected_projection: Option<&str>,
    expected_candidate: Option<&str>,
) -> Result<MixAnalysis> {
    let (song, candidate_version) = mix_source(workbench, request, expected_candidate)?;
    let mut report = measure_mix_window(workbench, &song, request, output, expected_projection)?;
    report.evidence.candidate_version = candidate_version;
    Ok(report)
}

pub(super) fn mix_source<'a>(
    workbench: &'a Workbench,
    request: MixAnalysisRequest,
    expected_candidate: Option<&str>,
) -> Result<(std::borrow::Cow<'a, Song>, Option<String>)> {
    use std::borrow::Cow;
    let (song, candidate_version) = match request.source {
        ExcerptSource::Original => (Cow::Borrowed(&workbench.project), None),
        ExcerptSource::Candidate => {
            let candidate = workbench.candidate_preview(
                workbench
                    .candidate
                    .as_ref()
                    .filter(|candidate| candidate.groups.iter().any(|group| group.enabled))
                    .ok_or("没有可试听的候选")?,
            )?;
            (Cow::Owned(candidate), workbench.candidate_version_id()?)
        }
    };
    ensure(
        expected_candidate.is_none_or(|version| candidate_version.as_deref() == Some(version)),
        "候选版本已变化，请重新试听并测量",
    )?;
    Ok((song, candidate_version))
}

pub(super) fn measure_mix(
    workbench: &Workbench,
    song: &Song,
    request: MixAnalysisRequest,
) -> Result<MixAnalysis> {
    measure_mix_window(workbench, song, request, None, None)
}

fn measure_mix_window(
    workbench: &Workbench,
    song: &Song,
    request: MixAnalysisRequest,
    output: Option<&Path>,
    expected_projection: Option<&str>,
) -> Result<MixAnalysis> {
    if let Some(output) = output {
        Workbench::validate_wav_output(output)?;
    }
    let (mut report, pcm) = measure_mix_range(
        workbench,
        song,
        request,
        request.range(song)?,
        expected_projection,
    )?;
    if let Some(path) = output {
        let bytes = match request.output {
            MixOutput::Measurement => {
                report.evidence.output = Some(MixOutput::Measurement);
                pcm.wav
            }
            MixOutput::Audition => report.audition(&pcm, measurement::audition_gain(pcm.peak)),
        };
        write_file(path, |file| Ok(file.write_all(&bytes)?))?;
    }
    Ok(report)
}

// 仅调音返工的试听副本匹配响度。测量、工程增益和普通试听均保留原值。
fn tuning_gain(lufs: f64, true_peak: f64) -> f64 {
    10_f64.powf((-23. - lufs).min(6.).min(-1. - true_peak) / 20.)
}

#[test]
fn tuning_audition_limits_boost_and_peak() {
    for (lufs, peak, expected) in [(-14., -1., -9.), (-40., -20., 6.), (-25., 1., -2.), (-27.7, -14., 4.7)] {
        assert!((20. * tuning_gain(lufs, peak).log10() - expected).abs() < 1e-6);
    }
}

pub(super) fn write_listening_window(pcm: &Measurement, levels: &Levels, path: &Path, tuning: bool) -> Result<f64> {
    // 预卷只预热音源和效果，不传给模型。
    let window=&pcm.pcm()[levels.start_frame*8..(levels.start_frame+levels.frames)*8];
    let peak=measurement::samples(window).map(f64::abs).fold(0.,f64::max);
    let gain = if tuning && let (Some(lufs), Some(tp)) = (levels.integrated_lufs, levels.true_peak_dbtp) {
        tuning_gain(lufs, tp.max(dbfs(peak).unwrap_or(tp)))
    } else {
        measurement::audition_gain(peak)
    };
    let wav=measurement::audition(measurement::samples(window),levels.frames,gain);
    write_file(path,|f|Ok(f.write_all(&wav)?))?;
    Ok(20. * gain.log10())
}

pub(super) fn listen_mix(wb:&Workbench, song:&Song, request:MixAnalysisRequest, path:&Path, tuning:bool)->Result<serde_json::Value> {
    let (report,pcm)=measure_mix_range(wb,song,request,request.range(song)?,None)?;
    let levels=report.audio;
    let gain_db = write_listening_window(&pcm, &levels, path, tuning)?;
    Ok(serde_json::json!({"mix":true,"source":report.source,"track":report.track,
        "revision":report.revision,"first_bar":request.first_bar,"last_bar":request.last_bar,
        "audio_start":report.start,"start":report.start,"end":report.end,
        "audition_gain_db":gain_db,"evidence_id":report.evidence.evidence_id,
        "projection_id":report.evidence.projection_id,"audio":levels}))
}

fn measure_mix_range(
    workbench: &Workbench,
    song: &Song,
    request: MixAnalysisRequest,
    range: Range<u32>,
    expected_projection: Option<&str>,
) -> Result<(MixAnalysis, Measurement)> {
    measure_with(&workbench.project, song, request, range, expected_projection, |excerpt, song| {
        let (_, started) = workbench.excerpt_render_stats();
        let pcm = workbench.render_measurement(excerpt, song)?;
        Ok((pcm, (workbench.excerpt_render_stats().1 - started).as_millis() as u64))
    })
}

// 48 kHz 双声道，40 ms Hann 窗、10 ms 步长。正负频率功率相加，避免反相声道抵消。
// 约三分之一倍频程，250–2500 Hz；同一宽频段里的不同音区不能都算遮挡。
type Spectrum = [f64;10];

fn mid_band(data:&[u8]) -> Vec<f64> {
    spectra(data).iter().map(|s|s.iter().sum()).collect()
}

fn spectra(data:&[u8]) -> Vec<Spectrum> {
    use rustfft::{FftPlanner, num_complex::Complex32};
    const N: usize = 1920;
    let fft = FftPlanner::new().plan_fft_forward(N);
    let mut scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
    let mut buf = vec![Complex32::default(); N];
    let hann: Vec<_> = (0..N).map(|i|
        0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / (N-1) as f32).cos()
    ).collect();
    data.windows(N*8).step_by(480*8).map(|window| {
        for ((x, &weight), frame) in buf.iter_mut().zip(&hann).zip(window.chunks_exact(8)) {
            let mut samples = measurement::samples(frame);
            *x = Complex32::new(samples.next().unwrap() as f32, samples.next().unwrap() as f32) * weight;
        }
        fft.process_with_scratch(&mut buf, &mut scratch);
        const BIN:[usize;11]=[10,13,16,20,25,32,40,50,63,80,100];
        std::array::from_fn(|i|(BIN[i]..BIN[i+1])
            .map(|k| f64::from(buf[k].norm_sqr() + buf[N-k].norm_sqr())).sum())
    }).collect()
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Calibration {
    pub tracks: Vec<u32>,
    pub restore_backing: bool,
    pub lead: Option<u32>,
    pub max_boost_db: Option<u32>,
}

impl Calibration {
    // 临时主奏仅影响本次测量，用户原有的工程角色保持不变。
    pub(super) fn role(&self,track:&super::song::Track)->Option<TrackRole> {
        match self.lead {
            Some(id) if id==track.id => Some(TrackRole::Lead),
            Some(_) => track.role.or(Some(TrackRole::Chords)),
            None => track.role,
        }
    }
}

pub(super) fn is_backing(role: Option<TrackRole>) -> bool {
    matches!(role, Some(TrackRole::Chords | TrackRole::Pad | TrackRole::Bass))
}

#[derive(Serialize)]
struct Fader {
    track: u32,
    lufs: f64,
    target_lufs: f64,
    before_db: i32,
    db: i32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    volume_points: Vec<AutomationPoint>,
}

#[derive(Default)]
struct MidWindow {
    lead: Vec<f64>,
    adjusted_lead: Vec<f64>,
    backing: Vec<(usize, Vec<f64>, bool)>,
    melody: Vec<Spectrum>,
    others: Vec<Spectrum>,
    accompaniment: Vec<(usize,Vec<Spectrum>)>,
}

fn combine(target:&mut Vec<Spectrum>, source:&[Spectrum]) {
    target.resize(source.len(),[0.;10]);
    for (sum,frame) in target.iter_mut().zip(source) {
        for (x,y) in sum.iter_mut().zip(frame) { *x+=y; }
    }
}

// 主奏占比至少 5% 的频带才计入伴奏竞争能量。
fn competing(lead:&Spectrum, other:&Spectrum)->f64 {
    let threshold=lead.iter().sum::<f64>()*0.05;
    lead.iter().zip(other).filter(|(a,_)|**a>threshold).map(|(_,b)|b).sum()
}

#[cfg(test)]
#[test]
fn measured_masking_requires_coincident_bands() {
    let lead=[0.996,0.004,0.,0.,0.,0.,0.,0.,0.,0.];
    let high=[0.,0.,0.,0.,0.,0.,0.,0.,0.,1.];
    let mut mid=MidWindow::default();
    mid.add_lead(&[1.;20],0);
    mid.melody=vec![lead;20];
    mid.others=vec![high;20];
    assert_eq!(mid.conflicts(),(20,Some(0.),Some(0.),0));
    mid.others=vec![lead;20];
    assert_eq!(mid.conflicts(),(20,Some(0.),Some(100.),0));
    assert_eq!(attacks(&[0.,0.,0.,1.,1.]),[3]);
    mid.others.fill([0.;10]);
    assert_eq!(mid.conflicts(),(20,None,Some(0.),0));
}

fn attacks(power:&[f64])->Vec<usize> {
    let gate=power.iter().copied().fold(0.,f64::max)*0.01;
    let mut result=vec![];
    // 只计有完整 30 ms 前文可对照的起音，不把跨窗长音的裁剪点当作起音。
    for (i,&p) in power.iter().enumerate().skip(3) {
        if p>gate && p>4.*power[i-3]
            && result.last().is_none_or(|&last|i-last>6) {
            result.push(i);
        }
    }
    result
}

impl MidWindow {
    fn analyze(&mut self) {
        for (index,frames) in self.accompaniment.drain(..) {
            let power=self.melody.iter().zip(&frames).map(|(a,b)|competing(a,b)).collect();
            self.backing.push((index,power,frames.iter().flatten().any(|&p|p>0.)));
        }
    }

    fn conflicts(&self)->(usize,Option<f64>,Option<f64>,usize) {
        let gate=self.lead.iter().copied().fold(0.,f64::max)*10f64.powf(-2.4);
        let mut active=0;
        let mut masked=0;
        let (mut lead,mut other)=(0.,0.);
        for ((a,b),&p) in self.melody.iter().zip(&self.others).zip(&self.lead) {
            if p<=0. || p<gate {continue;}
            active+=1;
            lead+=p;
            other+=b.iter().sum::<f64>();
            if competing(a,b)>=competing(a,a) {masked+=1;}
        }
        let attacks_other=attacks(&self.others.iter().map(|x|x.iter().sum()).collect::<Vec<_>>());
        let collisions=attacks(&self.lead).into_iter()
            .filter(|i|attacks_other.iter().any(|j|i.abs_diff(*j)<=3)).count();
        (active,(other>0.).then(||10.*(lead/other).log10()),
            (active>0).then(||100.*f64::from(masked)/active as f64),collisions)
    }


    fn add_lead(&mut self, power: &[f64], gain_db: i32) {
        self.lead.resize(power.len(), 0.);
        self.adjusted_lead.resize(power.len(), 0.);
        let gain = 10f64.powf(f64::from(gain_db) / 10.);
        for (i, p) in power.iter().enumerate() {
            self.lead[i] += p;
            self.adjusted_lead[i] += p * gain;
        }
    }

    // 只在主奏发声的同一批帧上比较。推子变化按功率估算，主输出另行实测。
    fn limit(&self, gate: f64, faders: &mut [Fader]) -> Result<(usize, Vec<(usize, f64, f64)>)> {
        let active = self.adjusted_lead.iter().filter(|&&p| p > 0. && p >= gate).count();
        let mut ratios = Vec::new();
        if active == 0 { return Ok((active, ratios)); }
        let sum = |power: &[f64]| power.iter().zip(&self.adjusted_lead)
            .filter(|&(_, &p)| p >= gate).map(|(p, _)| p).sum::<f64>();
        let before = sum(&self.lead);
        let after = sum(&self.adjusted_lead);
        for (index, power, _) in &self.backing {
            let energy = sum(power);
            if energy == 0. { continue; }
            let relative = 10. * (energy / after).log10();
            let fader = &mut faders[*index];
            // 沿用跨段复核的 8 dB 中频余量，取所有窗口里最严格的整数推子上限。
            fader.db = fader.db.min(fader.before_db + (-8. - relative).floor() as i32);
            ensure(fader.db >= -60 && fader.db >= fader.before_db - 18,
                "主奏与伴奏中频差距过大，超出单次推子调整范围，请先检查配器")?;
            ratios.push((*index, 10. * (energy / before).log10(), relative));
        }
        // 多轨叠加时，单轨均达标仍可能遮挡主奏。只修正同频部分累积超出 3 dB 余量的窗。
        let combined=ratios.iter().map(|(i,_,relative)|{
            let t=&faders[*i];
            10f64.powf((relative+f64::from(t.db-t.before_db))/10.)
        }).sum::<f64>();
        if combined>10f64.powf(-0.3) {
            let trim=(3.+10.*combined.log10()).ceil() as i32;
            for (i,_,_) in &ratios {
                let t=&mut faders[*i];
                t.db=(t.db-trim).max(-60).max(t.before_db-18);
            }
        }
        Ok((active, ratios))
    }

    // 只在测过的窗口内回升。长留白两侧给主奏收尾和下一次起音让出余量。
    fn restore(&self, gate: f64, song: &Song, range: Range<u32>, fader: &mut Fader, active_db: i32, rest_db: i32) {
        if rest_db <= fader.db { return; }
        let time = song.timing();
        let start = time.seconds(range.start);
        let end = time.seconds(range.end) - start;
        let ramp = 0.2_f64.min(end / 3.);
        let mut points = std::collections::BTreeMap::new();
        let mut add = |offset: f64, db: i32| {
            let tick = time.tick_at_seconds(start + offset).clamp(range.start, range.end);
            points.insert(tick, db);
        };
        if active_db > fader.db {
            add(ramp, active_db);
            add(end - ramp, active_db);
        }
        if rest_db > active_db {
            let mut left = 0.;
            for (i, &power) in self.adjusted_lead.iter().enumerate() {
                if power < gate { continue; }
                let onset = i as f64 * 0.01;
                let right = onset - 0.06;
                if right - left >= 0.7 {
                    add(left, active_db);
                    add(left + ramp, rest_db);
                    add(right - ramp, rest_db);
                    add(right, active_db);
                }
                left = onset + 0.04 + 0.06;
            }
            if end - left >= 0.7 {
                add(left, active_db);
                add(left + ramp, rest_db);
                add(end - ramp, rest_db);
            }
        }
        if points.is_empty() { return; }
        points.insert(range.start, fader.db);
        points.insert(range.end, fader.db);
        fader.volume_points.extend(points.into_iter().map(|(tick, db)| AutomationPoint {
            tick, value: (super::dynamics::fader(f64::from(db)) * 1_000_000.).round() as u32,
            curve: Default::default(), bend: 50,
        }));
    }
}

pub(super) fn calibrate(
    song: &Song,
    plan: &Calibration,
    windows: &[MixAnalysisRequest],
    mut render: impl FnMut(&Song, MixAnalysisRequest) -> Result<(MixAnalysis, Measurement)>,
) -> Result<serde_json::Value> {
    use serde_json::json;
    let selected = plan.tracks.iter().map(|id| song.tracks.iter().find(|t| t.id == *id)
        .ok_or("未找到目标轨道")).collect::<std::result::Result<Vec<_>, _>>()?;
    let inspect = selected.iter().any(|t| plan.role(t)==Some(TrackRole::Lead))
        && selected.iter().any(|t|plan.role(t)!=Some(TrackRole::Lead));
    let check_mid = inspect && windows.len()>1 && selected.iter().any(|t|is_backing(plan.role(t)));
    if plan.restore_backing {
        ensure(check_mid, "伴奏回升需要主奏、和声或贝斯，以及至少一个复核窗")?;
        let compared = selected.iter().filter(|t| is_backing(plan.role(t)) || plan.role(t) == Some(TrackRole::Lead)).count();
        ensure(1 + selected.len() + windows.len() + (windows.len()-1) * compared <= 14,
            "伴奏回升将超过 14 次渲染，请减少轨道或复核窗")?;
        for (i, w) in windows.iter().enumerate() {
            ensure(windows[..i].iter().all(|p| p.last_bar < w.first_bar || p.first_bar > w.last_bar),
                "伴奏回升的测量窗口不能重叠")?;
        }
    }
    let (before, _) = render(song, windows[0])?;
    let mut proposed = song.clone();
    let mut tracks: Vec<Fader> = Vec::new();
    let mut bands = Vec::new();
    for (w, &request) in windows.iter().enumerate() {
        let mut mid = MidWindow::default();
        for (i, track) in selected.iter().enumerate() {
            let lead = plan.role(track) == Some(TrackRole::Lead);
            let compare = check_mid && (lead || is_backing(plan.role(track)));
            if w != 0 && !compare { continue; }
            let (stem, pcm) = render(song, MixAnalysisRequest { track: Some(track.id), ..request })?;
            if w == 0 {
                let lufs = stem.audio.integrated_lufs.filter(|v| v.is_finite() && *v > -60.)
                    .ok_or_else(|| format!("轨道 #{} 在主窗口内信号不足，请检查静音、路由或选区", track.id))?;
                let target_lufs = match plan.role(track) {
                    Some(TrackRole::Lead) => -35.,
                    Some(TrackRole::Bass | TrackRole::Drums) => -37.,
                    _ => -39.,
                };
                let before_db = track.mix.db;
                let db = (before_db + (target_lufs - lufs).round().clamp(-18., f64::from(plan.max_boost_db.unwrap_or(18))) as i32).clamp(-60, 6);
                tracks.push(Fader { track: track.id, lufs, target_lufs, before_db, db, volume_points: vec![] });
            }
            if inspect {
                let levels=stem.audio;
                let frames=spectra(&pcm.pcm()[levels.start_frame*8..(levels.start_frame+levels.frames)*8]);
                if lead {
                    let power:Vec<f64>=frames.iter().map(|x|x.iter().sum()).collect();
                    mid.add_lead(&power, tracks[i].db - tracks[i].before_db);
                    combine(&mut mid.melody,&frames);
                } else {
                    combine(&mut mid.others,&frames);
                    if compare {mid.accompaniment.push((i,frames));}
                }
            }
        }
        mid.analyze();
        bands.push(mid);
    }
    let gate = bands.iter().flat_map(|w| w.adjusted_lead.iter().copied()).fold(0., f64::max) * 10f64.powf(-2.4);
    let targets: Vec<_> = tracks.iter().map(|t| t.db).collect();
    let mut checks = bands.iter().map(|w| w.limit(gate, &mut tracks)).collect::<Result<Vec<_>>>()?;
    if plan.restore_backing {
        ensure(gate > 0., "主奏中频信号不足，无法判断留白")?;
        for ((mid, w), (_, ratios)) in bands.iter().zip(windows).zip(&mut checks) {
            for (index, _, audible) in &mid.backing {
                if !audible { continue; }
                let t = &mut tracks[*index];
                let rest = targets[*index].min(t.db + 6);
                let mut active = t.db;
                if let Some((_, _, relative)) = ratios.iter_mut().find(|(i, ..)| i == index) {
                    let limit=(-8.0_f64).min(-3.-10.*(mid.backing.len() as f64).log10());
                    active = rest.min(t.db + 3).min(t.before_db + (limit - *relative).floor() as i32).max(t.db);
                    *relative += f64::from(active - t.db);
                }
                mid.restore(gate, song, w.range(song)?, t, active, rest);
            }
        }
    }
    let changed = tracks.iter().any(|t| t.db != t.before_db || !t.volume_points.is_empty());
    for t in &mut tracks {
        proposed.track_mut(t.track)?.mix.db = t.db;
        if !t.volume_points.is_empty() {
            t.volume_points.sort_by_key(|p| p.tick);
            // 相邻窗口共享边界，沿用两侧较低的增益，避免先跌回基值再抬升。
            let points = &mut t.volume_points;
            for i in 1..points.len().saturating_sub(2) {
                if points[i].tick == points[i+1].tick {
                    points[i].value = points[i-1].value.min(points[i+2].value);
                }
            }
            t.volume_points.dedup_by_key(|p| p.tick);
            proposed.apply(ParamRef { track: t.track, target: ParamTarget::Volume }.change(t.volume_points.clone()))?;
        }
    }

    let mut reports = Vec::new();
    let mut max_peak = f64::NEG_INFINITY;
    for (i, (&request, (_, ratios))) in windows.iter().zip(checks).enumerate() {
        let measured = if i == 0 && !changed { None } else { Some(render(&proposed, request)?.0) };
        let audio = &measured.as_ref().unwrap_or(&before).audio;
        ensure(audio.clipped_samples == 0 && audio.true_peak_dbtp.is_some_and(|p| p <= -1.)
            && audio.integrated_lufs.is_some(), &format!("第 {}–{} 小节校准后主输出静音或真峰值余量不足，未暂存", request.first_bar, request.last_bar))?;
        max_peak = max_peak.max(audio.true_peak_dbtp.unwrap());
        let masking: Vec<_> = ratios.into_iter().map(|(index, prior, relative)| {
            let t = &tracks[index];
            json!({"track":t.track, "before_db":prior, "projected_db":relative + f64::from(t.db - t.before_db)})
        }).collect();
        let (active,margin,masked,collisions)=bands[i].conflicts();
        reports.push(json!({"first_bar":request.first_bar, "last_bar":request.last_bar,
            "lead_margin_db":margin,"masked_percent":masked,"onset_collisions":collisions,
            "review_priority":if masked.is_some_and(|p|p>=25.) {"check_masking"}
                else if collisions>0 {"check_attacks"} else {"none"},
            "compared_tracks":selected.iter().filter(|t|inspect && (i==0 || check_mid && (plan.role(t)==Some(TrackRole::Lead) || is_backing(plan.role(t))))).map(|t|t.id).collect::<Vec<_>>(),
            "after_lufs":audio.integrated_lufs, "true_peak_dbtp":audio.true_peak_dbtp,
            "clipped_samples":audio.clipped_samples, "lead_active_frames":(!bands[i].lead.is_empty()).then_some(active), "masking":masking}));
    }
    Ok(json!({
        "tracks":tracks, "changed":changed, "preview_only":true, "before_lufs":before.audio.integrated_lufs,
        "after_lufs":reports[0]["after_lufs"], "true_peak_dbtp":reports[0]["true_peak_dbtp"],
        "max_true_peak_dbtp":max_peak, "windows":reports,
        "dynamic_range_lu":reports.iter().filter_map(|r|r["after_lufs"].as_f64()).fold(f64::NEG_INFINITY,f64::max)
            - reports.iter().filter_map(|r|r["after_lufs"].as_f64()).fold(f64::INFINITY,f64::min)
    }))
}

pub(super) fn measure_with(
    original: &Song,
    song: &Song,
    request: MixAnalysisRequest,
    range: Range<u32>,
    expected_projection: Option<&str>,
    render: impl FnOnce(&Excerpt, &Song) -> Result<(Measurement, u64)>,
) -> Result<(MixAnalysis, Measurement)> {
    let excerpt = Excerpt {
        clip: 0,
        revision: song.revision,
        source: request.source,
        start: range.start,
        end: range.end,
        audio_start: song
            .timing()
            .before_bar(request.first_bar.saturating_sub(1)),
        timing: song.timing(),
    };
    let mut isolated;
    let song = if let Some(track) = request.track {
        ensure(
            song.tracks
                .iter()
                .any(|item| item.id == track && item.kind != TrackKind::Bus),
            "请选择 MIDI 或音频来源轨",
        )?;
        isolated = song.clone();
        Workbench::isolate_tracks(&mut isolated, &HashSet::from([track]));
        &isolated
    } else {
        song
    };
    let render_spec = super::render::RenderSpec::measurement(excerpt.audio_start, excerpt.end);
    let render_spec_id = content_id("render", &serde_json::to_vec(&render_spec)?);
    let projection_id = content_id(
        "mix",
        &serde_json::to_vec(&(song, request.track, &excerpt, &render_spec_id))?,
    );
    ensure(
        expected_projection.is_none_or(|expected| expected == projection_id),
        "音频测量来源已变化，请重新试听并测量",
    )?;
    let (pcm, render_ms) = render(&excerpt, song)?;
    let audio = measure(&pcm, &excerpt)?;
    Ok((
        MixAnalysis {
            read_set: if matches!(request.source, ExcerptSource::Original) {
                vec![super::resource::ReadScope::Mix.capture(original)?]
            } else { Vec::new() },
            revision: excerpt.revision,
            source: excerpt.source,
            track: request.track,
            start: excerpt.start,
            end: excerpt.end,
            audio_start: excerpt.audio_start,
            render_ms,
            evidence: MixEvidence {
                evidence_id: content_id("mix-evidence", &serde_json::to_vec(&(&projection_id,
                    &render_spec_id, &audio.window_pcm_id, audio.algorithm))?),
                algorithm: audio.algorithm,
                read_scope: serde_json::json!({"revision":song.revision, "track":request.track,
                    "source":request.source, "start_tick":excerpt.start,"end_tick":excerpt.end}),
                projection_id,
                render_spec_id,
                render_spec,
                audition_pcm_id: None,
                audition_gain_db: None,
                audition_spec: None,
                output: None,
                candidate_version: None,
                pcm_id: audio.pcm_id.clone(),
                bpm_tenths: excerpt.timing.bpm_tenths,
            },
            audio,
        },
        pcm,
    ))
}

#[derive(Serialize)]
struct AudioClipScope {
    source_start_frame: u64,
    source_end_frame: u64,
    source_start_seconds: f64,
    source_end_seconds: f64,
    sample_rate: u32,
    project_start_tick: f64,
    project_end_tick: u32,
    project_duration_seconds: f64,
    gain_centidb: i32,
    stretch_ticks: Option<u32>,
    semitones: i32,
    tuning: super::song::AudioTuning,
    loop_ticks: Option<u32>,
    loop_phase_frames: u64,
}

fn audio_clip_scope(song: &Song, clip: &AudioClip) -> AudioClipScope {
    let timing = song.timing();
    let rate = f64::from(clip.sample_rate);
    let source_end_frame = clip.offset + clip.frames;
    AudioClipScope {
        source_start_frame: clip.offset,
        source_end_frame,
        source_start_seconds: clip.offset as f64 / rate,
        source_end_seconds: source_end_frame as f64 / rate,
        sample_rate: clip.sample_rate,
        project_start_tick: clip.start_tick(),
        project_end_tick: clip.start + clip.length(&timing) as u32,
        project_duration_seconds: clip.output_frames(&timing) as f64 / rate,
        gain_centidb: clip.gain_centidb,
        stretch_ticks: clip.stretch_ticks,
        semitones: clip.semitones,
        tuning: clip.tuning.clone(),
        loop_ticks: clip.loop_ticks,
        loop_phase_frames: clip.loop_phase_frames,
    }
}

#[derive(Serialize)]
pub(super) struct AudioClipAnalysis {
    revision: u32,
    clip: u32,
    track: u32,
    file: String,
    scope: AudioClipScope,
    source_bpm: Option<f64>,
    tagged_bpm: Option<f64>,
    estimated_bpm: Option<f64>,
    channels: usize,
    source_rms_dbfs: Option<f64>,
    source_peak_dbfs: Option<f64>,
    source_band_rms_dbfs: [Option<f64>; 3],
    band_cutoffs_hz: [u32; 2],
    energy_segments: Vec<EnergySegment>,
    onsets: Vec<SourceOnset>,
    onset_count: usize,
}

#[derive(Serialize)]
struct EnergySegment {
    source_start_frame: u64,
    source_end_frame: u64,
    clip_start_seconds: f64,
    clip_end_seconds: f64,
    rms_dbfs: Option<f64>,
}

#[derive(Serialize)]
struct SourceOnset {
    source_frame: u64,
    source_seconds: f64,
    clip_seconds: f64,
}

// 统计修剪后的原始采样坐标，工程处理后的响度由参考对照单独测量。
pub(super) fn analyze_audio_clip(
    workbench: &Workbench,
    song: &Song,
    clip: u32,
) -> Result<AudioClipAnalysis> {
    let (track, item) = song.audio_clip(clip).ok_or("未找到音频片段")?;
    let path = workbench
        .path
        .with_extension("barstride-audio")
        .join(&item.file);
    let stats = measure_audio_source(&path, item)?;
    let times = source_onsets(&stats.envelope);
    let onset_count = times.len();
    let hop_seconds = stats.hop as f64 / f64::from(item.sample_rate);
    let estimated_bpm = estimate_source_bpm(&times, hop_seconds);
    let mut strongest = times;
    strongest.sort_unstable_by(|a, b| b.1.total_cmp(&a.1));
    strongest.truncate(48);
    strongest.sort_unstable_by_key(|hit| hit.0);
    let rate = f64::from(item.sample_rate);
    let onsets = strongest
        .into_iter()
        .map(|(start, _)| {
            let frame = start as u64 * stats.hop;
            SourceOnset {
                source_frame: item.offset + frame,
                source_seconds: (item.offset + frame) as f64 / rate,
                clip_seconds: frame as f64 / rate,
            }
        })
        .collect();
    let energy_segments = stats
        .segments
        .iter()
        .filter(|entry| entry.1 > 0)
        .scan(0_u64, |start, &(energy, count)| {
            let end = *start + count;
            let segment = EnergySegment {
                source_start_frame: item.offset + *start,
                source_end_frame: item.offset + end,
                clip_start_seconds: *start as f64 / rate,
                clip_end_seconds: end as f64 / rate,
                rms_dbfs: dbfs((energy / count as f64).sqrt()),
            };
            *start = end;
            Some(segment)
        })
        .collect();
    let tagged_bpm = reference_audio::source_bpm(&path)?;
    Ok(AudioClipAnalysis {
        revision: song.revision,
        clip,
        track: track.id,
        file: item.file.clone(),
        scope: audio_clip_scope(song, item),
        source_bpm: item
            .source_bpm_milli
            .map(|value| f64::from(value) / 1000.0)
            .or(tagged_bpm),
        tagged_bpm,
        estimated_bpm,
        channels: stats.channels,
        source_rms_dbfs: dbfs((stats.energy / item.frames as f64).sqrt()),
        source_peak_dbfs: dbfs(stats.peak),
        source_band_rms_dbfs: stats.bands.rms(item.frames as f64 * stats.channels as f64),
        band_cutoffs_hz: BAND_CUTOFFS,
        energy_segments,
        onsets,
        onset_count,
    })
}

struct SourceStats {
    channels: usize,
    hop: u64,
    peak: f64,
    energy: f64,
    bands: BandMeter,
    envelope: Vec<f64>,
    segments: [(f64, u64); 16],
}

fn measure_audio_source(path: &Path, clip: &AudioClip) -> Result<SourceStats> {
    ensure(clip.frames > 0, "音频片段没有可测量的采样")?;
    let mut stats = SourceStats {
        channels: 0,
        hop: u64::from((clip.sample_rate / 100).max(1)),
        peak: 0.0,
        energy: 0.0,
        bands: BandMeter::new(clip.sample_rate),
        envelope: Vec::new(),
        segments: [(0.0, 0); 16],
    };
    let segment_frames = clip.frames.div_ceil(stats.segments.len() as u64);
    let mut position = 0_u64;
    let mut hop_energy = 0.0;
    reference_audio::read_audio_frames(
        path,
        clip.offset,
        clip.frames,
        |samples, rate, channels| {
            ensure(
                rate == clip.sample_rate && (stats.channels == 0 || stats.channels == channels),
                "音频素材的采样率或声道配置已变化",
            )?;
            stats.channels = channels;
            for frame in samples.chunks_exact(channels) {
                let mut energy = 0.0;
                for (channel, sample) in frame.iter().enumerate() {
                    let x = f64::from(*sample);
                    ensure(x.is_finite(), "音频素材包含无效采样")?;
                    energy += x * x;
                    stats.peak = stats.peak.max(x.abs());
                    stats.bands.push(channel, x);
                }
                energy /= channels as f64;
                stats.energy += energy;
                let segment = &mut stats.segments[(position / segment_frames) as usize];
                segment.0 += energy;
                segment.1 += 1;
                hop_energy += energy;
                position += 1;
                if position.is_multiple_of(stats.hop) {
                    stats.envelope.push((hop_energy / stats.hop as f64).sqrt());
                    hop_energy = 0.0;
                }
            }
            Ok(())
        },
    )?;
    let tail = position % stats.hop;
    if tail != 0 {
        stats.envelope.push((hop_energy / tail as f64).sqrt());
    }
    Ok(stats)
}

pub(super) fn source_onsets(envelope: &[f64]) -> Vec<(usize, f64)> {
    let mut previous = 0.0;
    let novelty: Vec<_> = envelope
        .iter()
        .map(|&value| {
            let rise = (value - previous).max(0.0);
            previous = value;
            rise
        })
        .collect();
    let peak = novelty.iter().copied().fold(0.0_f64, f64::max);
    let threshold = (peak * 0.12).max(0.001);
    let mut hits: Vec<(usize, f64)> = Vec::new();
    for (frame, &strength) in novelty.iter().enumerate() {
        if strength < threshold {
            continue;
        }
        if let Some(last) = hits.last_mut().filter(|last| frame - last.0 < 9) {
            if strength > last.1 {
                *last = (frame, strength);
            }
        } else {
            hits.push((frame, strength));
        }
    }
    hits
}

pub(super) fn estimate_source_bpm(hits: &[(usize, f64)], hop_seconds: f64) -> Option<f64> {
    if hits.len() < 5 {
        return None;
    }
    let gaps: Vec<_> = hits
        .windows(2)
        .map(|pair| (pair[1].0 - pair[0].0) as f64 * hop_seconds)
        .collect();
    let mut best = None;
    for step in 24..=120 {
        let beat = f64::from(step) / 100.0;
        let tolerance = (beat * 0.04).max(hop_seconds * 1.5);
        let (mut direct, mut consistent, mut sum) = (0, 0, 0.0);
        for &gap in &gaps {
            if (gap - beat).abs() <= tolerance {
                direct += 1;
                consistent += 1;
                sum += gap;
            } else if (gap - 2.0 * beat).abs() <= 2.0 * tolerance {
                consistent += 1;
            }
        }
        if direct >= 4
            && direct * 3 >= gaps.len() * 2
            && consistent * 4 >= gaps.len() * 3
            && best.is_none_or(|(seen, agree, _)| (direct, consistent) > (seen, agree))
        {
            best = Some((direct, consistent, 60.0 * direct as f64 / sum));
        }
    }
    best.map(|(_, _, bpm)| bpm)
}

#[derive(Serialize)]
pub(super) struct ReferenceComparison {
    revision: u32,
    reference: ReferenceWindow,
    mix: MixAnalysis,
    mix_minus_reference: LevelDifference,
}

#[derive(Serialize)]
struct ReferenceWindow {
    clip: u32,
    track: u32,
    scope: AudioClipScope,
    start: u32,
    end: u32,
    pcm_id: String,
    audio: Levels,
}

#[derive(Serialize)]
struct LevelDifference {
    rms_dbfs: Option<f64>,
    integrated_lufs: Option<f64>,
    true_peak_dbtp: Option<f64>,
    pub(super) band_rms_dbfs: [Option<f64>; 3],
}

pub(super) fn compare_reference(
    workbench: &Workbench,
    song: &Song,
    clip: u32,
    request: MixAnalysisRequest,
) -> Result<ReferenceComparison> {
    let (track, item) = song.audio_clip(clip).ok_or("未找到参考音频片段")?;
    ensure(
        request.track != Some(track.id),
        "比较目标不能是参考曲所在轨道",
    )?;
    let range = request.range(song)?;
    let timing = song.timing();
    let scope = audio_clip_scope(song, item);
    let duration = timing.seconds(range.end) - timing.seconds(range.start);
    let start = item.start;
    let target = timing.seconds(start) + duration;
    let mut end = scope
        .project_end_tick
        .min(timing.tick_at_seconds(target).max(start + 1));
    if end > start + 1 && timing.seconds(end) > target {
        end -= 1;
    }
    let mut reference = song.clone();
    reference.tracks.retain(|other| other.id == track.id);
    reference.master_db = 0;
    reference.master_effects.clear();
    reference.master_parameters.clear();
    reference.master_automation.clear();
    reference.master_mix_automation.clear();
    let dry = &mut reference.tracks[0];
    dry.audio_clips.retain(|other| other.id == clip);
    dry.frozen = None;
    dry.mix = Mix {
        db: 0,
        ..Mix::default()
    };
    dry.output_bus = None;
    dry.sends.clear();
    dry.effects.clear();
    dry.plugin_parameters.clear();
    dry.automation.clear();
    dry.mix_automation.clear();
    let excerpt = Excerpt {
        clip,
        revision: song.revision,
        source: request.source,
        start,
        end,
        audio_start: start,
        timing,
    };
    let audio = measure(
        &workbench.render_measurement(&excerpt, &reference)?,
        &excerpt,
    )?;

    // 移除来源也移除其独奏和发送，其余轨道仍走原混音图。
    let mut mix_song = song.clone();
    mix_song.tracks.retain(|other| other.id != track.id);
    mix_song.disconnect_source(track.id);
    let mix = measure_mix_range(workbench, &mix_song, request, range, None)?.0;
    let diff = |mix: Option<f64>, reference: Option<f64>| Some(mix? - reference?);
    let mix_minus_reference = LevelDifference {
        rms_dbfs: diff(mix.audio.rms_dbfs, audio.rms_dbfs),
        integrated_lufs: diff(mix.audio.integrated_lufs, audio.integrated_lufs),
        true_peak_dbtp: diff(mix.audio.true_peak_dbtp, audio.true_peak_dbtp),
        band_rms_dbfs: std::array::from_fn(|index| {
            diff(mix.audio.band_rms_dbfs[index], audio.band_rms_dbfs[index])
        }),
    };
    Ok(ReferenceComparison {
        revision: song.revision,
        reference: ReferenceWindow {
            clip,
            track: track.id,
            scope,
            start,
            end,
            pcm_id: audio.pcm_id.clone(),
            audio,
        },
        mix,
        mix_minus_reference,
    })
}

pub(super) fn mix_gain_is_safe(delta_db: i32, before: &Levels, after: &Levels) -> bool {
    if delta_db > 0 {
        after.true_peak_dbtp.is_none_or(|peak| peak <= -1.0) && after.clipped_samples == 0
    } else {
        after.clipped_samples <= before.clipped_samples
            && after.true_peak_dbtp.unwrap_or(f64::NEG_INFINITY)
                <= before.true_peak_dbtp.unwrap_or(f64::NEG_INFINITY).max(-1.0)
    }
}

#[derive(Serialize)]
pub(super) struct MixTrial {
    pub delta_db: i32,
    pub measurement: MixAnalysis,
    pub safe: bool,
}

pub(super) fn try_mix_gain(
    workbench: &Workbench,
    song: &Song,
    track: u32,
    mix: Mix,
    before: &MixAnalysis,
    request: MixAnalysisRequest,
    target: f64,
) -> Result<(Vec<MixTrial>, Option<usize>)> {
    let peak = before
        .audio
        .true_peak_dbtp
        .ok_or("主输出在选区内没有可测信号")?;
    let min = (-60 - mix.db).max(-6);
    let max = (6 - mix.db).min(6);
    let mut distance = (target - peak).abs();
    let mut delta = ((target - peak).round() as i32).clamp(min, max);
    let mut trials: Vec<MixTrial> = Vec::new();
    let mut best = None;
    // 整数推子以半分贝作为目标容差，最多比较两个候选。
    for _ in 0..2 {
        if distance <= 0.5 || delta == 0 || trials.iter().any(|trial| trial.delta_db == delta) {
            break;
        }
        let mut pending = song.clone();
        pending.apply(Change::Mix {
            track,
            mix: Mix {
                db: mix.db + delta,
                ..mix
            },
        })?;
        let measurement = measure_mix(workbench, &pending, request)?;
        let safe = mix_gain_is_safe(delta, &before.audio, &measurement.audio);
        let peak = measurement.audio.true_peak_dbtp;
        if let Some(peak) = peak {
            let difference = (target - peak).abs();
            if safe && difference < distance {
                best = Some(trials.len());
                distance = difference;
            }
        }
        trials.push(MixTrial {
            delta_db: delta,
            measurement,
            safe,
        });
        let Some(peak) = peak else { break };
        delta = (delta + (target - peak).round() as i32).clamp(min, max);
    }
    Ok((trials, best))
}

#[derive(Serialize)]
pub struct Analysis {
    pub excerpt: Excerpt,
    pub track: u32,
    pub note_count: usize,
    pub onset_count: usize,
    pub notes: Vec<Note>,
    pub notes_truncated: bool,
    pub audio: Option<Levels>,
    pub audio_error: Option<String>,
}

pub(super) fn inspect(song: &Song, excerpt: Excerpt) -> Result<Analysis> {
    let (track, clip) = song.clip(excerpt.clip).ok_or("未找到目标片段")?;
    let mut notes: Vec<_> = song
        .pattern(clip)
        .notes
        .iter()
        .copied()
        .filter(|note| (excerpt.start..excerpt.end).contains(&(clip.start + note.start)))
        .collect();
    notes.sort_unstable_by_key(|note| (note.start, note.pitch, note.id));
    let note_count = notes.len();
    let onset_count = notes.first().map_or(0, |_| {
        1 + notes
            .windows(2)
            .filter(|pair| pair[0].start != pair[1].start)
            .count()
    });
    notes.truncate(128);
    Ok(Analysis {
        excerpt,
        track: track.id,
        note_count,
        onset_count,
        notes,
        notes_truncated: note_count > 128,
        audio: None,
        audio_error: None,
    })
}

#[derive(Serialize)]
pub struct Levels {
    frames: usize,
    start_frame: usize,
    render_frames: usize,
    render_start_frame: u64,
    pcm_id: String,
    window_pcm_id: String,
    format: &'static str,
    algorithm: &'static str,
    sample_rate: u32,
    channels: u16,
    peak_dbfs: Option<f64>,
    pub(super) rms_dbfs: Option<f64>,
    pub(super) clipped_samples: usize,
    pub(super) integrated_lufs: Option<f64>,
    pub(super) true_peak_dbtp: Option<f64>,
    pub(super) band_rms_dbfs: [Option<f64>; 3],
    band_cutoffs_hz: [u32; 2],
    pub(super) waveform: serde_json::Value,
}

fn rendered_pcm(wav: &[u8]) -> Result<Range<usize>> {
    ensure(
        wav.starts_with(b"RIFF") && wav.get(8..12) == Some(b"WAVE"),
        "无法读取渲染后的 WAV",
    )?;
    let mut format = None;
    let mut data = None;
    let mut at = 12;
    while let Some(header) = wav.get(at..at + 8) {
        let length = u32::from_le_bytes(header[4..8].try_into()?) as usize;
        let begin = at + 8;
        let end = begin.checked_add(length).ok_or("WAV 块长度无效")?;
        let chunk = wav.get(begin..end).ok_or("WAV 数据不完整")?;
        match &header[..4] {
            b"fmt " => format = Some(chunk),
            b"data" => data = Some(begin..end),
            _ => {}
        }
        at = end + (length % 2);
    }
    let format = format
        .filter(|format| format.len() >= 16)
        .ok_or("WAV 缺少格式")?;
    let data = data.ok_or("WAV 缺少采样数据")?;
    let code = u16::from_le_bytes(format[..2].try_into()?);
    let channels = u16::from_le_bytes(format[2..4].try_into()?);
    let sample_rate = u32::from_le_bytes(format[4..8].try_into()?);
    let bits = u16::from_le_bytes(format[14..16].try_into()?);
    let pcm = code == 3 || (code == 0xfffe && format.get(24..26) == Some(&[3, 0]));
    ensure(
        pcm && bits == 32 && channels == 2 && sample_rate == 48000,
        "测量需要 48 kHz Float32 立体声 WAV",
    )?;
    ensure(
        !data.is_empty() && data.len().is_multiple_of(8),
        "渲染后的 WAV 含有不完整的音频帧",
    )?;
    ensure(data.len() <= 30 * 48000 * 8, "音频含预卷最多 30 秒")?;
    Ok(data)
}

pub(super) fn measure(pcm: &Measurement, excerpt: &Excerpt) -> Result<Levels> {
    measure_pcm(pcm.pcm(), &pcm.pcm_id, excerpt)
}

fn measure_pcm(data: &[u8], source_id: &str, excerpt: &Excerpt) -> Result<Levels> {
    let (channels, sample_rate) = (2, 48000);
    let frame = |tick| excerpt.timing.frame(tick, sample_rate);
    let stride = 8;
    let render_frames = data.len() / stride;
    let pcm_id = source_id.to_owned();
    let render_start_frame = frame(excerpt.audio_start);
    // Tracktion 从四舍五入后的工程帧开始渲染，先取整再减去预卷起点。
    let first = (frame(excerpt.start) - render_start_frame) as usize * stride;
    let last = ((frame(excerpt.end) - render_start_frame) as usize * stride).min(data.len());
    let data = data
        .get(first..last)
        .filter(|data| data.len() >= stride)
        .ok_or("选区没有可测量的采样")?;
    let mut peak = 0.0_f64;
    let mut squares = 0.0_f64;
    let mut clipped_samples = 0;
    let mut weighted_frames = Vec::with_capacity(data.len() / stride);
    let mut samples = [
        Vec::with_capacity(data.len() / stride),
        Vec::with_capacity(data.len() / stride),
    ];
    let mut filters = [KWeight::default(), KWeight::default()];
    let mut bands = BandMeter::new(sample_rate);
    for frame in data.chunks_exact(stride) {
        let mut weighted = 0.0;
        for (channel, x) in measurement::samples(frame).enumerate() {
            clipped_samples += usize::from(x.abs() > 1.0);
            samples[channel].push(x);
            peak = peak.max(x.abs());
            squares += x * x;
            weighted += filters[channel].power(x);
            bands.push(channel, x);
        }
        weighted_frames.push(weighted);
    }
    let count = (data.len() / 4) as f64;
    Ok(Levels {
        frames: data.len() / stride,
        start_frame: first / stride,
        render_frames,
        render_start_frame,
        pcm_id,
        window_pcm_id: if first == 0 && last == render_frames * stride {
            source_id.to_owned()
        } else {
            measurement::pcm_id("f32le", data)
        },
        format: "f32le",
        algorithm: "stereo-k-gated-4x-sinc-v3",
        sample_rate,
        channels,
        peak_dbfs: dbfs(peak),
        rms_dbfs: dbfs((squares / count).sqrt()),
        clipped_samples,
        integrated_lufs: integrated_lufs(&weighted_frames, sample_rate),
        true_peak_dbtp: dbfs(true_peak(&samples, peak)),
        band_rms_dbfs: bands.rms(count),
        band_cutoffs_hz: BAND_CUTOFFS,
        waveform: measurement::waveform(data),
    })
}

const BAND_CUTOFFS: [u32; 2] = [250, 2500];

fn dbfs(amplitude: f64) -> Option<f64> {
    (amplitude > 0.0).then(|| 20.0 * amplitude.log10())
}

struct BandMeter {
    low: [f64; 2],
    mid: [f64; 2],
    alpha: [f64; 2],
    energy: [f64; 3],
}

impl BandMeter {
    fn new(rate: u32) -> Self {
        Self {
            low: [0.0; 2],
            mid: [0.0; 2],
            alpha: BAND_CUTOFFS
                .map(|hz| 1.0 - (-std::f64::consts::TAU * f64::from(hz) / f64::from(rate)).exp()),
            energy: [0.0; 3],
        }
    }

    fn push(&mut self, channel: usize, sample: f64) {
        let low = &mut self.low[channel];
        let mid = &mut self.mid[channel];
        *low += self.alpha[0] * (sample - *low);
        *mid += self.alpha[1] * (sample - *mid);
        for (energy, amplitude) in self
            .energy
            .iter_mut()
            .zip([*low, *mid - *low, sample - *mid])
        {
            *energy += amplitude * amplitude;
        }
    }

    fn rms(&self, count: f64) -> [Option<f64>; 3] {
        self.energy.map(|energy| dbfs((energy / count).sqrt()))
    }
}

fn biquad(x: f64, history: &mut [f64; 4], [b0, b1, b2, a1, a2]: [f64; 5]) -> f64 {
    let [x1, x2, y1, y2] = *history;
    let y = b0 * x + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2;
    *history = [x, x1, y, y1];
    y
}

#[derive(Default)]
struct KWeight {
    shelf: [f64; 4],
    high_pass: [f64; 4],
}

impl KWeight {
    fn power(&mut self, x: f64) -> f64 {
        let boosted = biquad(
            x,
            &mut self.shelf,
            [
                1.53512485958697,
                -2.69169618940638,
                1.19839281085285,
                -1.69065929318241,
                0.73248077421585,
            ],
        );
        let k = biquad(
            boosted,
            &mut self.high_pass,
            [1.0, -2.0, 1.0, -1.99004745483398, 0.99007225036621],
        );
        k * k
    }
}

fn integrated_lufs(frames: &[f64], sample_rate: u32) -> Option<f64> {
    let hop = (sample_rate / 10) as usize;
    let size = 4 * hop;
    if frames.len() < size {
        return None;
    }
    gated_lufs(
        frames
            .windows(size)
            .step_by(hop)
            .map(|w| w.iter().sum::<f64>() / size as f64),
    )
}

fn gated_lufs(power: impl Iterator<Item = f64>) -> Option<f64> {
    let loudness = |power: f64| -0.691 + 10.0 * power.log10();
    let blocks: Vec<_> = power.filter(|&p| loudness(p) >= -70.0).collect();
    if blocks.is_empty() {
        return None;
    }
    let gate = loudness(blocks.iter().sum::<f64>() / blocks.len() as f64) - 10.0;
    let (count, power) = blocks
        .into_iter()
        .filter(|&power| loudness(power) >= gate)
        .fold((0u32, 0.0), |(count, energy), value| {
            (count + 1, energy + value)
        });
    (count > 0).then(|| loudness(power / f64::from(count)))
}

fn true_peak(channels: &[Vec<f64>; 2], sample_peak: f64) -> f64 {
    peak_range(
        channels,
        sample_peak,
        0..channels[0].len().saturating_sub(1),
    )
}

fn peak_range(channels: &[Vec<f64>; 2], sample_peak: f64, range: Range<usize>) -> f64 {
    const TAPS: usize = 16;
    let weights = [0.25, 0.5, 0.75].map(|phase| {
        std::array::from_fn::<_, TAPS, _>(|index| {
            let x = index as f64 - 7.0 - phase;
            let angle = std::f64::consts::PI * x;
            angle.sin() / angle * (0.5 + 0.5 * (angle / 8.0).cos())
        })
    });
    let mut peak = sample_peak;
    for samples in channels {
        // 选区外补零，只检查相邻真实帧之间的三个相位。短音频也要检测采样间峰值。
        let mut edge = [0.; TAPS];
        for index in range.clone() {
            let window = if index >= 7 && index + 8 < samples.len() {
                &samples[index - 7..=index + 8]
            } else {
                edge.fill(0.);
                let first = index.saturating_sub(7);
                let end = (index + 9).min(samples.len());
                let offset = (7usize).saturating_sub(index);
                edge[offset..offset + end - first].copy_from_slice(&samples[first..end]);
                &edge[..]
            };
            for kernel in weights {
                let estimate = window
                    .iter()
                    .zip(kernel)
                    .map(|(sample, coefficient)| sample * coefficient)
                    .sum::<f64>();
                peak = peak.max(estimate.abs());
            }
        }
    }
    peak
}

// 长文件仅保留一个响度窗口和真峰值插值所需的边界。跨块延用滤波状态。
#[derive(Default)]
struct RenderMeter {
    filters: [KWeight; 2],
    powers: Vec<f64>,
    blocks: Vec<f64>,
    samples: [Vec<f64>; 2],
    frames: usize,
    peak: f64,
    interpolated: f64,
    left_energy: f64,
    cross: f64,
    over: usize,
    energy: f64,
}

impl RenderMeter {
    fn push(&mut self, data: &[f64]) -> Result<()> {
        ensure(
            data.len().is_multiple_of(2) && data.iter().all(|v| v.is_finite()),
            "音频包含无效采样",
        )?;
        const HOP: usize = 4_800;
        for frame in data.chunks_exact(2) {
            self.left_energy += frame[0] * frame[0];
            self.cross += frame[0] * frame[1];
            let mut power = 0.;
            for (channel, &x) in frame.iter().enumerate() {
                self.samples[channel].push(x);
                self.peak = self.peak.max(x.abs());
                self.over += usize::from(x.abs() > 1.);
                self.energy += x * x;
                power += self.filters[channel].power(x);
            }
            self.frames += 1;
            self.powers.push(power);
            if self.powers.len() == 4 * HOP {
                self.blocks
                    .push(self.powers.iter().sum::<f64>() / (4 * HOP) as f64);
                self.powers.drain(..HOP);
            }
        }
        if self.samples[0].len() >= 48_000 {
            self.scan_peak(false);
        }
        Ok(())
    }

    fn scan_peak(&mut self, last: bool) {
        let len = self.samples[0].len();
        let start = if self.frames == len { 0 } else { 7 };
        let end = len.saturating_sub(if last { 1 } else { 8 });
        self.interpolated = peak_range(&self.samples, self.interpolated, start..end);
        if !last {
            for samples in &mut self.samples {
                samples.drain(..len - 15);
            }
        }
    }

    fn finish(mut self) -> Result<serde_json::Value> {
        ensure(self.frames > 0, "未找到可测量的采样")?;
        self.scan_peak(true);
        let stereo = (self.left_energy * (self.energy - self.left_energy)).sqrt();
        let mono = (self.energy + 2. * self.cross).max(0.) / 2.;
        let lufs = gated_lufs(self.blocks.iter().copied());
        // 400 ms 活跃块的分位数只描述段间起伏，不冒充标准 LRA。
        self.blocks.retain(|p| -0.691 + 10. * p.log10() >= -70.);
        self.blocks.sort_unstable_by(f64::total_cmp);
        let quantile = |q| self.blocks.get((self.blocks.len().saturating_sub(1) * q) / 100)
            .map(|p: &f64| -0.691 + 10. * p.log10());
        Ok(serde_json::json!({
            "algorithm":"stereo-k-gated-4x-sinc-v3", "sample_rate":48000, "channels":2, "frames":self.frames,
            "stereo_correlation":(stereo>0.).then(||(self.cross/stereo).clamp(-1.,1.)),
            "mono_power_ratio":(self.energy>0.).then(||(mono/self.energy).clamp(0.,1.)),
            "active_400ms_lufs":{"p10":quantile(10usize),"p95":quantile(95usize)},
            "integrated_lufs":lufs, "true_peak_dbtp":dbfs(self.interpolated.max(self.peak)),
            "peak_dbfs":dbfs(self.peak),"rms_dbfs":dbfs((self.energy / (self.frames*2) as f64).sqrt()),
            "clipped_samples":self.over,
        }))
    }
}

// 按乐句能量差给出相对起伏。只为干净的独立参考工程提供主输出建议。
fn envelope_points(
    source: &[f64],
    actual: &[f64],
    hop: f64,
    start: f64,
    duration: f64,
    song: &Song,
    peak: f64,
) -> Vec<AutomationPoint> {
    let count = (source.len() / 10).min(126);
    if count < 2
        || peak > -1.
        || song.master_db != 0
        || !song.master_mix_automation.is_empty()
        || !song.master_effects.is_empty()
        || song.tracks.len() != 1
        || song.tracks[0].audio_clips.len() != 1
    {
        return vec![];
    }
    let timing = song.timing();
    let windows: Vec<_> = (0..count)
        .map(|i| {
            let a = i * source.len() / count;
            let b = (i + 1) * source.len() / count;
            let level = |values: &[f64]| {
                let power = values[a..b].iter().map(|x| x * x).sum::<f64>() / (b - a) as f64;
                (power > 1e-6).then(|| 10. * power.log10())
            };
            let tick = timing.tick_at_seconds(start + (a + b) as f64 * 0.5 * hop);
            (tick, level(source).zip(level(actual)).map(|(x, y)| x - y))
        })
        .collect();
    let mut active: Vec<_> = windows.iter().filter_map(|p| p.1).collect();
    if active.len() < 2 {
        return vec![];
    }
    active.sort_by(f64::total_cmp);
    let center = (active[active.len() / 2] + active[(active.len() - 1) / 2]) * 0.5;
    let point = |tick, db| AutomationPoint {
        tick,
        value: (super::dynamics::fader(db) * 1_000_000.).round() as u32,
        curve: Default::default(),
        bend: 50,
    };
    let mut points = vec![point(timing.tick_at_seconds(start), 0.)];
    for (tick, delta) in windows {
        let db = (delta.unwrap_or(center) - center).clamp(-3., 3_f64.min((-1.1 - peak).max(0.)));
        points.push(point(tick, db));
    }
    points.push(point(
        timing
            .tick_at_seconds(start + duration)
            .saturating_sub(1),
        0.,
    ));
    if points.windows(2).any(|w| w[0].tick >= w[1].tick)
        || points.iter().all(|p| p.value == points[0].value)
    {
        return vec![];
    }
    points
}

// 同一时间窗内比较两条已有分轨。仅提供主奏活跃时的相对能量，听感和编配意图由听评判断。
fn stem_balance(lead:&Path, other:&mut Vec<u8>)->Result<serde_json::Value>{
    let frames=other.len()/8;
    ensure(frames>=1920,"分轨对照至少需要 40 毫秒")?;
    let backing=mid_band(other);
    other.clear();
    reference_audio::read_render(lead,|samples,_|{
        ensure(other.len()+samples.len()*4<=frames*8,"请提供起点相同、等长的两条分轨")?;
        ensure(samples.iter().all(|&s| (s as f32).is_finite()),"主奏分轨包含非有限采样")?;
        other.extend(samples.iter().flat_map(|&x|(x as f32).to_le_bytes()));
        Ok(())
    })?;
    ensure(other.len()==frames*8,"请提供起点相同、等长的两条分轨")?;
    let power=mid_band(other);
    let gate=power.iter().copied().fold(0.,f64::max)*10f64.powf(-2.4);
    let mut count=0;
    let mut sums=[0.,0.];
    for (a,b) in power.into_iter().zip(backing) {
        if a>0. && a>=gate {
            count+=1;
            sums[0]+=a;
            sums[1]+=b;
        }
    }
    let db=(sums[0]>0. && sums[1]>0.).then(||10.*(sums[1]/sums[0]).log10());
    Ok(serde_json::json!({"band_hz":[250,2500],"hop_ms":10,"window_ms":40,
        "lead_active_frames":count,"other_minus_lead_db":db,"other_silent":count>0 && sums[1]==0.,"renders":0}))
}

pub(super) fn measure_render(
    wb: &Workbench,
    path: &Path,
    reference_clip: Option<u32>,
    compare_path: Option<&Path>,
    lead_path: Option<&Path>,
    target_lufs: Option<f64>,
    target_peak_dbtp: Option<f64>,
) -> Result<serde_json::Value> {
    let ceiling = target_peak_dbtp.unwrap_or(-1.);
    ensure((-18.0..=0.).contains(&ceiling) && target_lufs.is_none_or(|v|(-36.0..=-6.).contains(&v)),
        "目标响度为 −36 至 −6 LUFS，真峰值上限为 −18 至 0 dBTP")?;
    let mut meter = RenderMeter::default();
    let mut full_scale = 0_u64;
    let reference = if let Some(id) = reference_clip {
        let clip = wb.project.audio_clip(id).ok_or("未找到参考音频片段")?.1;
        ensure(
            clip.stretch_ticks.is_none() && clip.loop_ticks.is_none() && clip.unprocessed(),
            "全曲对照需要原速、未移调的非循环片段",
        )?;
        let timing = wb.project.timing();
        let rate = f64::from(clip.sample_rate);
        let offset = clip.clock_start(&timing) as f64 / timing.frame_units() as f64 / rate;
        ensure(offset >= 0., "请使用起点在工程内的参考片段")?;
        let source = wb.path.with_extension("barstride-audio").join(&clip.file);
        let stats = measure_audio_source(&source, clip)?;
        Some((clip, offset, stats))
    } else {
        None
    };
    // 每个边界独立换算到成品采样帧，不能先把录音起点舍入为 10 ms 的整数倍。
    let boundary = |index: usize| -> usize {
        let Some((clip, start, stats)) = &reference else {
            return 0;
        };
        let frames = (index as u64 * stats.hop).min(clip.frames);
        ((start + frames as f64 / f64::from(clip.sample_rate)) * 48000.).round() as usize
    };
    let mut actual = Vec::new();
    let (mut left, mut right) = (boundary(0), boundary(1));
    let mut energy = 0_f64;
    let mut stem=Vec::new();
    reference_audio::read_render(path, |samples, ceiling| {
        if lead_path.is_some(){
            ensure(stem.len()+samples.len()*4<=30*48000*8,"分轨对照每窗最多 30 秒")?;
            stem.extend(samples.iter().flat_map(|&x|(x as f32).to_le_bytes()));
        }
        // 整数文件无法反推量化前的过载，只统计达到编码端点的样本。
        full_scale += samples
            .iter()
            .filter(|&&s| s >= ceiling || s <= -1.)
            .count() as u64;
        for (i, frame) in samples.chunks_exact(2).enumerate() {
            let at = meter.frames + i;
            if at >= right {
                break;
            }
            if at < left {
                continue;
            }
            energy += frame[0] * frame[0] + frame[1] * frame[1];
            if at + 1 == right {
                actual.push((energy / (2 * (right - left)) as f64).sqrt());
                energy = 0.;
                left = right;
                right = boundary(actual.len() + 1);
            }
        }
        meter.push(samples)
    })?;
    let frames = meter.frames;
    let mut result = meter.finish()?;
    if let Some(lead)=lead_path { result["stem_balance"]=stem_balance(lead,&mut stem)?; }
    result["full_scale_samples"] = serde_json::json!(full_scale);
    let loudness = result["integrated_lufs"].as_f64();
    let peak = result["true_peak_dbtp"].as_f64();
    let gain = loudness.zip(peak).zip(target_lufs).map(|((l,p),t)| (t-l).min(ceiling-p));
    result["delivery"] = serde_json::json!({
        "target_lufs":target_lufs, "target_peak_dbtp":ceiling,
        "peak_ok":peak.map(|p|p<=ceiling && full_scale==0),
        "gain_db":gain.filter(|_|full_scale==0),
        "peak_limited":loudness.zip(target_lufs).zip(gain).map(|((l,t),g)|l+g<t-0.001),
        "review_full_scale":full_scale>0
    });
    result["comparison"] = serde_json::Value::Null;
    if let Some(path) = compare_path {
        let mut other = RenderMeter::default();
        reference_audio::read_render(path, |samples,_| other.push(samples))?;
        let before = other.finish()?;
        let pair = loudness.zip(before["integrated_lufs"].as_f64());
        // 等响对照只衰减，额外保留两份文件都需要的峰值余量。
        let matching = pair.zip(peak.zip(before["true_peak_dbtp"].as_f64())).map(|((a,b),(pa,pb))| {
            let target = a.min(b).min(a+ceiling-pa).min(b+ceiling-pb);
            serde_json::json!({"current_db":target-a,"comparison_db":target-b,"lufs":target})
        });
        result["comparison"] = serde_json::json!({"meters":before,"match":matching,
            "delta_lu":pair.map(|(a,b)|a-b),"same_length":before["frames"]==frames});
    }
    if let Some((clip, offset, stats)) = &reference {
        let rate = f64::from(clip.sample_rate);
        let duration = clip.frames as f64 / rate;
        // 导出边界按工程 tick 取整，末尾不足一个分析窗时只比较有效交集。
        ensure(
            offset + duration <= frames as f64 / 48000. + 0.001,
            "对照文件须从工程起点开始且覆盖整个参考片段",
        )?;
        if frames > left && frames < right {
            actual.push((energy / (2 * (frames - left)) as f64).sqrt());
        }
        let source = &stats.envelope[..actual.len()];
        let correlation = super::transcription::compare::correlation(source, &actual);
        let suggestions = result["true_peak_dbtp"]
            .as_f64()
            .zip(correlation)
            .map(|(peak, _)| {
                envelope_points(
                    source,
                    &actual,
                    stats.hop as f64 / rate,
                    *offset,
                    duration,
                    &wb.project,
                    peak,
                )
            })
            .unwrap_or_default();
        result["reference"] = serde_json::json!({"clip":clip.id,"start_s":offset,"duration_s":duration,
            "dynamics_points":suggestions,
            "envelope_r":correlation, "windows":actual.len(), "hop_frames":stats.hop,"sample_rate":clip.sample_rate});
    }
    Ok(result)
}

#[cfg(test)]
#[test]
fn render_meter_keeps_block_edges() -> Result<()> {
    let mut data = vec![0.1_f64; 2 * 95_999];
    data[95_998] = 0.9;
    data[96_000] = 0.9;
    let mut meter = RenderMeter::default();
    for chunk in data.chunks(2_000) {
        meter.push(chunk)?;
    }
    let result = meter.finish()?;
    let channels = [0, 1].map(|i| data.iter().skip(i).step_by(2).copied().collect());
    let peak = true_peak(&channels, 0.9);
    assert!(peak > 1.);
    assert_eq!(result["true_peak_dbtp"], serde_json::json!(dbfs(peak)));
    let mut filters = [KWeight::default(), KWeight::default()];
    let power: Vec<_> = data
        .chunks_exact(2)
        .map(|f| filters[0].power(f[0]) + filters[1].power(f[1]))
        .collect();
    assert_eq!(
        result["integrated_lufs"],
        serde_json::json!(integrated_lufs(&power, 48000))
    );
    Ok(())
}

#[cfg(all(test, barstride_local_verify))]
mod tests {
    include!("../../fixtures/analysis_tests.rs");
}

#[cfg(test)]
mod audio_analysis_tests {
    use super::*;
    use std::fs;

    #[test]
    fn bs_15_loudness_requires_a_complete_block() -> Result<()> {
        let window = Excerpt {
            clip: 0, revision: 0, source: Default::default(), start: 0, end: 960,
            audio_start: 0, timing: Default::default(),
        };
        for (frames, gain, audible, measurable) in [
            (19199, 0.25, true, false), (19200, 0.25, true, true), (19201, 0.25, true, true),
            (19200, 0., false, false), (19200, 0.00001, true, false),
        ] {
            let data: Vec<_> = (0..frames).flat_map(|i| {
                let x = gain * (i as f32 * std::f32::consts::TAU * 440. / 48000.).sin();
                [x, x].into_iter().flat_map(f32::to_le_bytes)
            }).collect();
            let levels = measure_pcm(&data, "test", &window)?;
            assert_eq!(levels.true_peak_dbtp.is_some(), audible);
            assert_eq!(levels.integrated_lufs.is_some(), measurable);
        }
        Ok(())
    }

    fn write_wav(path: &Path, rate: u32, channels: u16, frames: u32, pulsed: bool) -> Result<()> {
        let size = frames * u32::from(channels) * 2;
        let mut wav = b"RIFF".to_vec();
        wav.extend((size + 36).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0");
        wav.extend(channels.to_le_bytes());
        wav.extend(rate.to_le_bytes());
        wav.extend((rate * u32::from(channels) * 2).to_le_bytes());
        wav.extend((channels * 2).to_le_bytes());
        wav.extend(b"\x10\0data");
        wav.extend(size.to_le_bytes());
        for frame in 0..frames {
            let attack = !pulsed || frame % (rate / 2) < rate / 20;
            let sample = if attack {
                let phase = std::f64::consts::TAU * 440.0 * f64::from(frame) / f64::from(rate);
                (12_000.0 * phase.sin()).round() as i16
            } else {
                0
            };
            wav.extend(sample.to_le_bytes());
            if channels == 2 {
                wav.extend((-sample).to_le_bytes());
            }
        }
        fs::write(path, wav)?;
        Ok(())
    }

    #[cfg(all(windows, barstride_local_verify))]
    #[test]
    fn listening_midi_limits_the_render_to_the_authorized_track_and_bar() -> Result<()> {
        use super::super::{agent_tools::Sandbox, song::Change, workbench::HOSTED_ENGINE_TEST};
        use serde_json::json;

        let _engine = HOSTED_ENGINE_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
        let mut wb = Workbench::open(dir.path().join("scope.bar"), true)?;
        let timing = wb.project.timing();
        let start = timing.before_bar(2);
        let end = timing.before_bar(3);
        let other = dir.path().join("other.wav");
        write_wav(&other, 48_000, 1, 48_000, false)?;
        wb.import_audio(None, start, &other)?;
        let track = wb.project.apply(Change::AddTrack)?.unwrap();
        let clip = wb.project.apply(Change::AddClip { track, start: 0, length: end })?.unwrap();
        let scope = serde_json::from_value(json!({"track":track,"first_bar":2,"last_bar":2}))?;
        let draft = Sandbox::from_candidate(&wb, Some(scope))?;
        let path = dir.path().join("excerpt.wav");
        let request = |bar| json!({"clip":clip,"first_bar":bar,"last_bar":bar});
        assert!(draft.listen_excerpt(&wb, request(1), &path).is_err());
        assert!(!path.exists());
        let excerpt = draft.listen_excerpt(&wb, request(2), &path)?;
        assert_eq!(excerpt["audio_start"], start);
        let wav = fs::read(&path)?;
        let frames = timing.frame(end, 48_000) - timing.frame(start, 48_000);
        assert_eq!(wav.len(), 44 + 4 * frames as usize);
        assert!(wav[44..].iter().all(|&b| b == 0));
        let full = Sandbox::from_candidate(&wb, None)?;
        let heard = full.listen_excerpt(&wb, request(2), &dir.path().join("full.wav"))?;
        assert!(heard["audio"]["rms_dbfs"].is_number());
        Ok(())
    }

    #[cfg(all(windows, barstride_local_verify))]
    #[test]
    fn original_listening_maps_stretched_and_reversed_frames_into_authorized_bars() -> Result<()> {
        use super::super::{agent_tools::Sandbox, workbench::HOSTED_ENGINE_TEST};
        use serde_json::json;

        let _engine = HOSTED_ENGINE_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
        let source = dir.path().join("voice.wav");
        write_wav(&source, 48_000, 1, 192_000, false)?;
        let mut wb = Workbench::open(dir.path().join("voice.bar"), true)?;
        let id = wb.import_audio(None, 0, &source)?;
        let length = wb.project.timing().before_bar(5);
        wb.project.audio_clip_mut(id).unwrap().stretch_ticks = Some(length);
        for (reverse, allowed, denied) in [(false, 1, 2), (true, 2, 1)] {
            wb.project.audio_clip_mut(id).unwrap().tuning.reverse = reverse;
            let scope = serde_json::from_value(json!({"first_bar":2,"last_bar":2}))?;
            let sandbox = Sandbox::from_candidate(&wb, Some(scope))?;
            let path = dir.path().join(format!("listen-{reverse}.wav"));
            let args = |s: u32| json!({"audio_clip":id, "start_s":s, "end_s":s+1});
            assert!(sandbox.listen_excerpt(&wb, args(denied), &path).is_err());
            assert!(!path.exists());
            let heard = sandbox.listen_excerpt(&wb, args(allowed), &path)?;
            assert_eq!(heard["start"], wb.project.timing().before_bar(2));
            assert_eq!(heard["end"], wb.project.timing().before_bar(3));
        }
        Ok(())
    }

    #[cfg(all(windows, barstride_local_verify))]
    #[test]
    fn listening_binds_audio_solo_to_the_staged_tuning_and_only_remembers_original_master() -> Result<()> {
        use super::super::{agent_tools::Sandbox, project_assets, workbench::HOSTED_ENGINE_TEST};
        use serde_json::json;

        let _engine = HOSTED_ENGINE_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
        let source = dir.path().join("tone.wav");
        write_wav(&source, 48_000, 1, 96_000, false)?;
        let mut wb = Workbench::open(dir.path().join("tuning.bar"), true)?;
        let clip = wb.import_audio(None, 0, &source)?;
        let track = wb.project.audio_clip(clip).unwrap().0.id;
        let mut draft = Sandbox::new(&wb.project, None, None, vec![], None);
        let master = json!({"mix":true,"first_bar":1,"last_bar":1});
        let mut solo = master.clone();
        solo["track"] = track.into();
        let before = draft.listen_excerpt(&wb, master.clone(), &dir.path().join("master.wav"))?;
        let isolated = draft.listen_excerpt(&wb, solo.clone(), &dir.path().join("solo.wav"))?;
        draft.dispatch(&wb, "propose_audio_stretch", json!({
            "clip":clip,"beats":4,"semitones":3,"rationale":"同窗复听移调"
        }))?;
        solo["source"] = "candidate".into();
        let plan = draft.dispatch(&wb, "plan_listening", json!({"source":"candidate","track":track}))?;
        assert_eq!(plan["windows"][0], solo);
        let path = dir.path().join("candidate.wav");
        let after = draft.listen_excerpt(&wb, solo.clone(), &path)?;
        assert_eq!(after["sha256"], project_assets::file_digest(&path)?.0);
        assert_ne!(after["sha256"], isolated["sha256"]);
        assert_ne!(after["projection_id"], isolated["projection_id"]);
        assert!(after["audio"]["rms_dbfs"].is_number() && after["candidate_version"].is_string());
        assert!(wb.candidate.is_none());
        let mut memory = Sandbox::new(&wb.project, None, None, vec![], None);
        let note = |e: &serde_json::Value| json!({"evidence_id":e["evidence_id"],"text":"长音"});
        assert!(memory.remember_listening(&wb, &isolated, note(&isolated)).is_err());
        let mut candidate = master;
        candidate["source"] = "candidate".into();
        let mix = draft.listen_excerpt(&wb, candidate, &dir.path().join("candidate-mix.wav"))?;
        assert!(memory.remember_listening(&wb, &mix, note(&mix)).is_err());
        memory.remember_listening(&wb, &before, note(&before))?;
        let file = wb.path.with_extension("barstride-audio").join(&wb.project.audio_clip(clip).unwrap().1.file);
        wb.engine.release_audio_file_paths(std::slice::from_ref(&file))?;
        write_wav(&file, 48_000, 1, 96_000, true)?;
        assert!(draft.listen_excerpt(&wb, solo, &dir.path().join("changed.wav")).is_err());
        assert!(draft.dispatch(&wb, "analyze_mix", json!({"source":"candidate","track":track,
            "first_bar":1,"last_bar":1})).is_err());
        Ok(())
    }

    #[test]
    fn stereo_reference_survives_listening_and_pitch_review() -> Result<()> {
        use super::super::{tone, transcription, workbench::HOSTED_ENGINE_TEST};
        use serde_json::{from_value, json};

        let _engine = HOSTED_ENGINE_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("source.wav");
        write_wav(&source, 48_000, 2, 96_000, false)?;
        let mut wb = Workbench::open(dir.path().join("stereo.bar"), true)?;
        let clip = wb.import_audio(None, 0, &source)?;
        let path = dir.path().join("review.wav");
        let listen: transcription::Listen = from_value(json!({"clip":clip}))?;
        assert_eq!(listen.render(&wb, &path)?["channels"], 2);
        assert_eq!(fs::read(&path)?, fs::read(&source)?);
        let check: transcription::Check = from_value(json!({
            "clip":clip,"claims":[{"at_s":0.4,"pitch":69,"confidence":0.9,"octave_base":57},
                {"at_s":1.4,"pitch":69,"confidence":0.9,"octave_base":57,"repeat_of":0}]
        }))?;
        let result = check.analyze(&wb, &wb.project, "auto")?;
        assert_eq!(result["checks"][0]["strongest_pitch"], 69);
        assert!(result["checks"][0]["upper_minus_lower_db"].as_f64().unwrap() > 20.);
        assert_eq!(result["checks"][1]["repeat_peak_flip"], false);
        let query: transcription::Query = from_value(json!({"clip":clip,"focus":"notes"}))?;
        let found=query.analyze(&wb,&wb.project,"enhanced",false)?;
        let voice=&found["notes"][0]["voice_id"];
        assert!(voice.is_u64());
        let proposal: transcription::Proposal = from_value(json!({"clip":clip,"voice_id":voice,
            "expected_source":found["source"]["source_id"]}))?;
        let group = proposal.build(&wb, &wb.project)?;
        let bytes=serde_json::to_vec(&group)?;
        let reopened:super::super::candidate::CandidateGroup=serde_json::from_slice(&bytes)?;
        assert_eq!(serde_json::to_vec(&reopened)?,bytes);
        let summary = transcription::summary(&group);
        assert!(matches!(summary["instrument"].as_str(),
            Some("builtin:piano/upright_kw" | "builtin:keyboard/grand")));
        let mut draft = wb.project.clone();
        Workbench::append_built_group(&mut draft, &mut vec![], group)?;
        let track = draft.tracks.last().unwrap().id;
        let query = json!({"clip":clip,"track":track,"first_bar":1,"last_bar":1,
            "source":"candidate","profiles":["builtin:synth/bright_lead"]});
        assert!(tone::run(&wb, from_value(query.clone())?, None).is_err());
        let result = tone::run(&wb, from_value(query)?, Some(&draft))?;
        assert_eq!(result["phrase"]["staged"], true);
        assert_eq!(result["cache_hits"], 0);
        assert_eq!(result["matches"][0]["calibration"]["pitches"], json!([69]));
        assert_eq!(super::super::instrument::track_profile(draft.tracks.last().unwrap()).unwrap().id,
            summary["instrument"]);
        assert!(wb.candidate.is_none());
        Ok(())
    }

    #[test]
    fn trimmed_pulses_measure_antiphase_stereo_and_mono_at_44100() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("rhythm.wav");
        let rate = 44_100;
        let item = AudioClip {
            sample_rate: rate,
            offset: u64::from(rate / 4),
            frames: u64::from(rate * 3),
            ..AudioClip::default()
        };
        write_wav(&path, rate, 2, rate * 4, true)?;
        let stereo = measure_audio_source(&path, &item)?;
        write_wav(&path, rate, 1, rate * 4, true)?;
        let mono = measure_audio_source(&path, &item)?;
        assert_eq!((stereo.channels, mono.channels), (2, 1));
        assert!(stereo.energy > 0.0);
        assert_eq!(stereo.energy, mono.energy);
        assert_eq!(
            stereo.segments.iter().map(|segment| segment.1).sum::<u64>(),
            item.frames
        );
        let hits = source_onsets(&stereo.envelope);
        assert_eq!(hits.len(), 6);
        assert_eq!(
            hits[0].0 as u64 * stereo.hop + item.offset,
            u64::from(rate / 2)
        );
        assert_eq!(estimate_source_bpm(&hits, 0.01), Some(120.0));
        assert!(stereo.bands.rms(item.frames as f64 * 2.0)[1].is_some());
        Ok(())
    }

    #[test]
    fn silence_and_irregular_attacks_have_no_tempo() {
        assert!(source_onsets(&[0.0; 1000]).is_empty());
        assert_eq!(estimate_source_bpm(&[], 0.01), None);
        let irregular = [12, 28, 66, 117, 197, 254].map(|frame| (frame, 1.0));
        assert_eq!(estimate_source_bpm(&irregular, 0.01), None);
    }

    #[cfg(all(windows, barstride_local_verify))]
    #[test]
    fn comparison_uses_clip_gain_and_keeps_bus_and_master_gain_with_reference_solo() -> Result<()> {
        let _engine = super::super::workbench::HOSTED_ENGINE_TEST
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("tone.wav");
        write_wav(&path, 44_100, 1, 88_200, false)?;
        let bench = &mut Workbench::open(directory.path().join("comparison.json"), true)?;
        let reference = bench.import_audio(None, 0, &path)?;
        let music = bench.import_audio(None, 0, &path)?;
        let mut song = bench.project.clone();
        let reference_track = song.audio_clip(reference).unwrap().0.id;
        let music_track = song.audio_clip(music).unwrap().0.id;
        let bus = song.apply(Change::AddBus)?.unwrap();
        song.apply(Change::SetTrackOutput {
            track: music_track,
            bus: Some(bus),
        })?;
        for (track, db, solo) in [
            (reference_track, -25, true),
            (music_track, 0, false),
            (bus, -6, false),
        ] {
            song.apply(Change::Mix {
                track,
                mix: Mix {
                    db,
                    solo,
                    ..Mix::default()
                },
            })?;
        }
        song.apply(Change::SetMaster { db: -3 })?;
        song.apply(Change::SetAudioClipGain {
            clip: reference,
            gain_centidb: -300,
        })?;
        let request = MixAnalysisRequest {
            first_bar: 1,
            last_bar: 1,
            track: None,
            source: ExcerptSource::Original,
            output: MixOutput::Audition,
        };
        let report = compare_reference(bench, &song, reference, request)?;
        assert_eq!(report.reference.audio.frames, report.mix.audio.frames);
        let delta = report.mix_minus_reference.rms_dbfs.unwrap();
        assert!(
            (delta + 6.0).abs() < 0.1,
            "分轨路由与主输出的 RMS 差值为 {delta}"
        );
        assert!(
            song.tracks
                .iter()
                .find(|track| track.id == reference_track)
                .unwrap()
                .mix
                .solo
        );
        assert_eq!(bench.excerpt_render_stats().0, 2);
        Ok(())
    }
}
