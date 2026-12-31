//! 用固定触键标定音源，或用工程乐句逐个换琴复核。谱形比较排除绝对增益，推子建议单独保留峰值余量。
use super::{
    analysis,
    instrument::{self, InstrumentMacro},
    project_assets::{bundle_digest, file_digest},
    reference_audio,
    song::{BAR, BuiltinInstrument, Change, Note, Song, TrackKind},
    surge,
    transcription::compare,
    workbench::{Excerpt, ExcerptSource, Workbench},
};
use crate::project::{Result, TICKS_PER_BEAT, ensure, write_file};
use rustfft::{FftPlanner, num_complex::Complex};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{fs, path::Path};

#[derive(Serialize,Deserialize,schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Reference {
    style:String, clip:u32, start_s:Option<f64>, end_s:Option<f64>, stem:Option<String>,
}

#[derive(Default, Deserialize, schemars::JsonSchema)]
pub struct Query {
    pub clip: Option<u32>,
    pub track: Option<u32>,
    pub first_bar: Option<u32>,
    pub last_bar: Option<u32>,
    pub source: Option<ExcerptSource>,
    pub expected_candidate: Option<String>,
    pub stem: Option<String>,
    pub start_s: Option<f64>,
    pub end_s: Option<f64>,
    #[serde(default)]
    pub references: Vec<Reference>,
    pub profiles: Option<Vec<String>>,
    pub sample_key: Option<u8>,
    pub family: Option<String>,
    pub surge_search: Option<String>,
    pub limit: Option<usize>,
    #[serde(default)]
    pub optimize: bool,
    pub render_budget: Option<u64>,
}

const BANDS: [f64; 9] = [65., 125., 250., 500., 1000., 2000., 4000., 8000., 12000.];
const VELOCITIES: [u32; 3] = [52, 84, 112];
// 三次独立触键的电平低于连续演奏，给最弱的原声鼓留出推子调节空间。
const PROBE_LUFS: f64 = -36.;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Shape {
    bands: [f64; 10],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    balanced_bands: Option<[f64; 10]>,
    centroid_hz: f64,
    crest_db: f64,
    side_fraction: f64,
    attack_ms: f64,
    contour: [f64; 3],
}

impl Shape {
    pub(super) fn measure(frames: &[[f32; 2]], rate: u32) -> Result<Self> {
        let n = ((rate as usize / 24).next_power_of_two()).clamp(512, 8192);
        ensure(frames.len() >= n, "请选择至少 0.1 秒的原音")?;
        let mut fft = FftPlanner::new();
        let fft = fft.plan_fft_forward(n);
        let mut buf = vec![Complex::<f32>::default(); n];
        let window: Vec<_> = (0..n)
            .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / n as f32).cos())
            .collect();
        let mut bands = [0.; 10];
        let mut balanced = [0.; 10];
        let mut centroid = 0.;
        // 左右独立取功率，避免反相声像被当成静音。
        for block in frames.windows(n).step_by(n / 2) {
            let mut local = [0.; 10];
            for channel in 0..2 {
                for i in 0..n {
                    buf[i] = Complex::new(block[i][channel] * window[i], 0.);
                }
                fft.process(&mut buf);
                for (i, x) in buf[1..=n / 2].iter().enumerate() {
                    let hz = (i + 1) as f64 * rate as f64 / n as f64;
                    let power = f64::from(x.norm_sqr());
                    local[BANDS.partition_point(|&edge| edge <= hz)] += power;
                    centroid += hz * power;
                }
            }
            // 逐窗按幅度而非功率加权，降低孤立强起音对整段匹配的影响。
            let norm = local.iter().sum::<f64>().sqrt().max(1e-10);
            for (i, energy) in local.into_iter().enumerate() {
                bands[i] += energy;
                balanced[i] += energy / norm;
            }
        }
        let balanced_total = balanced.iter().sum::<f64>();
        let total = bands.iter().sum::<f64>();
        ensure(total.is_finite() && total > 1e-10, "该窗口无有效声音")?;
        for x in &mut bands {
            *x /= total;
        }
        let (mut energy, mut side, mut peak) = (0., 0., 0_f64);
        let mut envelope = Vec::new();
        for block in frames.chunks((rate / 200) as usize) {
            let mut power = 0.;
            for &[l, r] in block {
                let (l, r) = (l as f64, r as f64);
                power += l * l + r * r;
                side += 0.5 * (l - r).powi(2);
                peak = peak.max(l.abs()).max(r.abs());
            }
            energy += power;
            envelope.push((power / block.len() as f64).sqrt());
        }
        let max = envelope.iter().copied().fold(0., f64::max);
        // 只看首个显著起音后 200 ms，避免把下一击军鼓算进底鼓的起音时长。
        let start = envelope.iter().position(|x| *x >= max * 0.1).unwrap_or(0);
        let onset = &envelope[start..(start + 40).min(envelope.len())];
        let local_peak = onset.iter().copied().fold(0., f64::max);
        let attack = onset.iter().take_while(|x| **x < local_peak * 0.7).count();
        let mut contour = [0.; 3];
        for (i, v) in onset.iter().enumerate() {
            contour[if i < 8 {
                0
            } else if i < 20 {
                1
            } else {
                2
            }] += v * v;
        }
        let sum = contour.iter().sum::<f64>().max(1e-12);
        Ok(Self {
            contour: contour.map(|v| v / sum),
            bands,
            balanced_bands: Some(balanced.map(|v| v / balanced_total)),
            centroid_hz: centroid / total,
            crest_db: 10. * (peak * peak * 2. * frames.len() as f64 / energy).log10(),
            side_fraction: side / energy,
            attack_ms: 5. * attack as f64,
        })
    }

    fn score(&self, other: &Self, phrase: bool) -> f64 {
        let baseline = self.distance(other);
        if phrase && let (Some(a), Some(b)) = (self.balanced_bands, other.balanced_bands) {
            let spectral = a
                .iter()
                .zip(b)
                .map(|(x, y)| (x.sqrt() - y.sqrt()).powi(2))
                .sum::<f64>();
            return 0.35 * baseline + 0.65 * (0.5 * spectral).sqrt();
        }
        baseline
    }

    pub(super) fn distance(&self, other: &Self) -> f64 {
        let spectral = self
            .bands
            .iter()
            .zip(other.bands)
            .map(|(a, b)| (a.sqrt() - b.sqrt()).powi(2))
            .sum::<f64>();
        let dynamics = self
            .contour
            .iter()
            .zip(other.contour)
            .map(|(x, y)| (x.sqrt() - y.sqrt()).powi(2))
            .sum::<f64>();
        0.62 * (spectral * 0.5).sqrt()
            + 0.10 * (dynamics * 0.5).sqrt()
            + 0.10 * ((self.crest_db - other.crest_db).abs() / 18.).min(1.)
            + 0.10 * (self.side_fraction - other.side_fraction).abs()
            + 0.08 * ((self.attack_ms - other.attack_ms).abs() / 200.).min(1.)
    }
}

pub(super) fn reference(wb: &Workbench, q: &Query, id: u32) -> Result<Shape> {
    let (_, clip) = wb.project.audio_clip(id).ok_or("未找到参考音频片段")?;
    let mut inputs = Vec::new();
    wb.project.assets.iter().find(|a| a.path() == clip.file).ok_or("参考音频缺少素材记录")?
        .hold_for_render(&wb.path.with_extension("barstride-audio"), &mut inputs)?;
    let rate = f64::from(clip.sample_rate);
    let start = q.start_s.unwrap_or(0.);
    let end = q
        .end_s
        .unwrap_or((start + 4.).min(clip.frames as f64 / rate));
    ensure(
        start >= 0. && (0.1 - 1e-9..=12. + 1e-9).contains(&(end - start)),
        "参考音色窗口应为 0.1–12 秒",
    )?;
    let (a, b) = ((start * rate).round() as u64, (end * rate).round() as u64);
    ensure(a < b && b <= clip.frames, "参考窗口超出片段")?;
    if let Some(stem) = &q.stem {
        let (samples, sr) = super::transcription::stem_audio(wb, id, start, end, stem)?;
        ensure(
            (8000..=384000).contains(&sr) && samples.iter().flatten().all(|v| v.is_finite()),
            "分离音轨无效",
        )?;
        return Shape::measure(&samples, sr);
    }
    let path = wb.path.with_extension("barstride-audio").join(&clip.file);
    let mut data = Vec::new();
    reference_audio::read_audio_frames(&path, clip.offset + a, b - a, |block, sr, channels| {
        ensure(
            sr == clip.sample_rate && block.iter().all(|v| v.is_finite()),
            "参考音频采样无效",
        )?;
        data.extend(
            block
                .chunks_exact(channels)
                .map(|f| [f[0], f[channels - 1]]),
        );
        Ok(())
    })?;
    Shape::measure(&data, clip.sample_rate)
}

#[derive(Serialize, Deserialize)]
struct Calibration {
    pitches: Vec<u32>,
    shape: Shape,
    lufs: f64,
    true_peak_dbtp: f64,
    velocity_rms_dbfs: Option<[f64; 3]>,
    suggested_track_db: Option<i32>,
}

const TONE_ALGORITHM: &str = "phrase-balanced-v2";

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Evidence {
    algorithm: String,
    clip: u32,
    track: u32,
    start: u32,
    end: u32,
    audio_start: u32,
    source: ExcerptSource,
    candidate_version: Option<String>,
    stem: Option<String>,
    profile: String,
    preset: String,
    reference: String,
    projection: String,
    before: f64,
    distance: f64,
}

fn preset_version(wb: &Workbench, id: &str) -> Result<String> {
    let engine = file_digest(&std::env::current_exe()?.with_file_name("music_agent_engine.dll"))?.0;
    let bank = if let Some(sfz) = instrument::PROFILES
        .iter()
        .find(|p| p.id == id)
        .and_then(|p| p.sfz)
    {
        let path = instrument::factory_path(&wb.engine.factory_folder, sfz);
        bundle_digest(path.parent().ok_or("音色缺少采样目录")?)?.0
    } else if id.starts_with("surge:") {
        let plugin = wb.engine.discover_managed().ok_or("未安装 Surge XT")?;
        let path = Path::new(&plugin.path);
        if path.is_dir() {
            bundle_digest(path)?.0
        } else {
            file_digest(path)?.0
        }
    } else {
        String::new()
    };
    Ok(analysis::content_id(
        "preset",
        format!("{engine}/{id}/{bank}").as_bytes(),
    ))
}

// 只绑定进入干声试奏的事件和音源，不绑定轨名、颜色、工程修订和无关混音。
fn projection(song: &Song, track: u32, audio_start: u32, end: u32) -> Result<String> {
    let midi = super::midi_chain::project(song)?;
    let song = midi.as_ref();
    let t = song
        .tracks
        .iter()
        .find(|t| t.id == track && t.kind == TrackKind::Midi)
        .ok_or("试奏轨已移除")?;
    let mut notes = Vec::new();
    let mut controls = Vec::new();
    for c in &t.clips {
        let pattern = song.pattern(c);
        for n in &pattern.notes {
            let at = c.start + n.start;
            if at < end && at + n.length > audio_start {
                notes.push((at, n.length, n.pitch, n.velocity));
            }
        }
        for cc in &pattern.midi_controls {
            let at = c.start + cc.tick;
            if at < end && c.start + pattern.length > audio_start {
                controls.push((at, cc.controller, cc.value));
            }
        }
    }
    let timing = song.timing();
    let points = &timing.points[..timing.points.partition_point(|p| p.tick < end)];
    let pads = (t.builtin_instrument == BuiltinInstrument::CustomDrums).then_some(&t.drum_pads);
    let params: Vec<_> = t
        .plugin_parameters
        .iter()
        .filter(|p| p.instrument)
        .collect();
    let source = (
        &t.builtin_instrument,
        &t.builtin_preset,
        &t.instrument_macros,
        &t.instrument_uid,
        &t.instrument_state,
        &t.user_sfz,
        pads,
        params,
    );
    let mut bytes = serde_json::to_vec(&(
        track,
        audio_start,
        end,
        timing.micros_per_quarter,
        timing.numerator,
        timing.denominator,
        points,
        notes,
        controls,
        source,
    ))?;
    // 成员通道取决于前面的踏板与发声顺序，窗口内相同的音符也可能对应不同表情。
    if super::mpe::enabled(song,t){
        let events=super::mpe::messages(song,t,false)?;
        serde_json::to_writer(&mut bytes,&events[..events.partition_point(|(tick,_)|*tick<end)])?;
    }
    Ok(analysis::content_id("phrase", &bytes))
}

impl Evidence {
    pub(super) fn parse(wb: &Workbench, args: &Value, token: &str) -> Result<Box<Self>> {
        ensure(token.len() <= 8192, "试奏依据过长")?;
        let e: Self = serde_json::from_str(token)?;
        ensure(
            args["track"] == e.track
                && (args["instrument"] == e.profile || args["instrument"] == true)
                && e.before > e.distance
                && e.distance >= 0.
                && e.audio_start <= e.start
                && e.start < e.end,
            "试奏依据与建议不符，请重新试奏",
        )?;
        e.check_preset(wb)?;
        Ok(Box::new(e))
    }

    pub(super) fn check_preset(&self, wb: &Workbench) -> Result<()> {
        ensure(
            self.algorithm == TONE_ALGORITHM && self.preset == preset_version(wb, &self.profile)?,
            "试奏算法或音源版本已变化，请重新试奏",
        )
    }

    pub(super) fn check(&self, wb: &Workbench, song: &Song) -> Result<()> {
        let (_, clip) = song.audio_clip(self.clip).ok_or("试奏参考已移除")?;
        ensure(
            wb.project
                .audio_clip(self.clip)
                .is_some_and(|(_, c)| c == clip)
                && self.projection == projection(song, self.track, self.audio_start, self.end)?,
            "试奏乐句、时间图或音色已变化，请完整启用调音建议或重新试奏",
        )?;
        let timing = song.timing();
        let window = Excerpt {
            clip: 0,
            source: self.source,
            start: self.start,
            end: self.end,
            audio_start: self.audio_start,
            timing,
            revision: song.revision,
        };
        let start = compare::clip_time(&window, clip, self.start);
        let end = compare::clip_time(&window, clip, self.end);
        ensure(
            self.reference
                == super::transcription::tone_source(
                    wb,
                    self.clip,
                    start,
                    end,
                    self.stem.is_some(),
                )?,
            "试奏参考窗口或素材已变化，请重新试奏",
        )?;
        if self.profile == "builtin:drums/custom" {
            let t = song
                .tracks
                .iter()
                .find(|t| t.id == self.track)
                .ok_or("试奏轨已移除")?;
            for pad in t.drum_pads.values() {
                wb.sample_info(pad)?;
            }
        }
        Ok(())
    }

    pub(super) fn summary(&self) -> String {
        format!(
            "试奏轨 #{} · 参考 #{} · tick [{}, {}) · 谱形距离 {:.4} → {:.4}",
            self.track, self.clip, self.start, self.end, self.before, self.distance
        )
    }
}

struct Trial {
    sample_key: Option<u8>,
    song: Song,
    window: Excerpt,
    pitches: Vec<u32>,
    detail: Value,
}

fn trial(wb: &Workbench, q: &mut Query, draft: Option<&Song>) -> Result<Option<Trial>> {
    let Some(track) = q.track else {
        ensure(
            q.first_bar.is_none()
                && q.last_bar.is_none()
                && q.source.is_none()
                && q.expected_candidate.is_none(),
            "实际乐句试奏请指定 MIDI 轨 track",
        )?;
        return Ok(None);
    };
    ensure(
        q.start_s.is_none() && q.end_s.is_none(),
        "实际乐句按工程小节对齐，请移除 start_s/end_s",
    )?;
    ensure(
        q.family.is_some() || q.profiles.is_some() || q.surge_search.is_some(),
        "实际乐句请用 family、profiles 或 surge_search 指定要比较的音色",
    )?;
    let range = compare::Compare {
        clip: q.clip.ok_or("请选择参考音频 clip")?,
        first_bar: q.first_bar.ok_or("请指定 first_bar")?,
        last_bar: q.last_bar.ok_or("请指定 last_bar")?,
        source: q.source,
        expected_candidate: q.expected_candidate.take(),
        track: Some(track),
        measure_tracks: None,
        recheck: None,
        render_budget: None,
    };
    let (mut song, window, version) = compare::aligned(wb, &range, draft)?;
    let (_, clip) = wb
        .project
        .audio_clip(range.clip)
        .ok_or("未找到参考音频片段")?;
    ensure(
        clip.stretch_ticks.is_none() && clip.loop_ticks.is_none() && clip.unprocessed(),
        "实际乐句需要未变速、未循环、未移调的原音",
    )?;
    q.start_s = Some(compare::clip_time(&window, clip, window.start));
    q.end_s = Some(compare::clip_time(&window, clip, window.end));
    ensure(
        song.tracks
            .iter()
            .any(|t| t.id == track && t.kind == TrackKind::Midi),
        "试奏目标必须是所选版本中的 MIDI 轨",
    )?;
    compare::dry_track(&mut song, track);
    let t = &mut song.tracks[0];
    t.mix.db = -14;
    let mut triggered = q.sample_key.is_none();
    if let Some(key) = q.sample_key {
        ensure(
            t.builtin_instrument == BuiltinInstrument::CustomDrums
                && t.instrument.is_none()
                && t.user_sfz.is_none(),
            "请选择当前自定义采样轨",
        )?;
        let pad = t.drum_pads.get_mut(&key).ok_or("请指定已装样的采样键")?;
        pad.frames = wb.sample_info(pad)?.1;
    }

    let mut pitches = vec![];
    let midi = super::midi_chain::project(&song)?;
    for c in &midi.tracks[0].clips {
        for n in &midi.pattern(c).notes {
            let start = c.start + n.start;
            if start < window.end && start + n.length > window.start {
                if let Some(key) = q.sample_key {
                    let s = &song.tracks[0].drum_pads[&key].settings;
                    let keys = if s.chromatic {
                        s.low_key..=s.high_key
                    } else {
                        key..=key
                    };
                    triggered |= keys.contains(&(n.pitch as u8))
                        && (s.low_velocity..=s.high_velocity).contains(&(n.velocity as u8));
                }
                pitches.push(n.pitch);
            }
        }
    }
    ensure(!pitches.is_empty(), "所选 MIDI 轨在该窗口没有音符")?;
    ensure(triggered, "所选采样在该窗口没有对应的键位和力度")?;
    let frames = window.timing.frame(window.end, 48000) - window.timing.frame(window.start, 48000);
    ensure(frames >= 19200, &format!("试奏有效窗口仅 {frames} 帧（48 kHz，不含预卷），综合响度至少需要 19200 帧（400 毫秒），请扩大参考交集"))?;
    let detail = json!({"frames":frames,"sample_rate":48000,"track":track,"source":window.source,"staged":draft.is_some() && window.source==ExcerptSource::Candidate,
        "candidate_version":version,"revision":window.revision,"start":window.start,"end":window.end,"start_s":q.start_s,"end_s":q.end_s,"notes":pitches.len()});
    pitches.sort_unstable();
    pitches.dedup();
    Ok(Some(Trial {
        sample_key: q.sample_key,
        song,
        window,
        pitches,
        detail,
    }))
}

fn phrase(wb: &Workbench, id: &str, trial: Option<&Trial>) -> Result<(Song, Vec<u32>)> {
    if let Some(t) = trial {
        let mut song = t.song.clone();
        if id.starts_with("personal:") {
            for edit in super::personal::load(wb,song.tracks[0].id,id)?.1 {song.apply(edit)?;}
            return Ok((song,t.pitches.clone()));
        }
        if id == "builtin:drums/custom" {
            ensure(
                song.tracks[0].builtin_instrument == BuiltinInstrument::CustomDrums
                    && song.tracks[0].instrument.is_none()
                    && song.tracks[0].user_sfz.is_none()
                    && !song.tracks[0].drum_pads.is_empty(),
                "请选择已装载素材的采样轨",
            )?;
            return Ok((song, t.pitches.clone()));
        }
        song.tracks[0].instrument_macros.clear();
        song.tracks[0].drum_pads.clear();
        song.apply(instrument::selection(
            &wb.engine,
            song.tracks[0].id,
            Some(id),
            None,
        )?)?;
        return Ok((song, t.pitches.clone()));
    }
    let mut song = Song::empty();
    song.bpm_tenths = 1200;
    let track = song.add_track(BuiltinInstrument::Synth)?;
    song.apply(instrument::selection(&wb.engine, track, Some(id), None)?)?;
    let clip = song
        .apply(Change::AddClip {
            track,
            start: 0,
            length: BAR * 2,
        })?
        .ok_or("无法创建试奏片段")?;
    let profile = instrument::track_profile(&song.tracks[0]);
    let bass = profile
        .and_then(|p| p.comfort_range)
        .is_some_and(|[_, hi]| hi < 60)
        || id.to_ascii_lowercase().contains("bass");
    let pitches = if let Some(map) = profile.and_then(|p| p.drum_map) {
        [36, 38, 42]
            .into_iter()
            .filter(|p| map.iter().any(|(key, _)| key == p))
            .map(u32::from)
            .collect()
    } else {
        vec![if bass { 36 } else { 60 }]
    };
    for (i, velocity) in VELOCITIES.into_iter().enumerate() {
        for (j, &pitch) in pitches.iter().enumerate() {
            song.apply(Change::InsertNote {
                clip,
                note: Note {
                    id: 0,
                    pitch,
                    velocity,
                    start: i as u32 * BAR / 2 + j as u32 * TICKS_PER_BEAT / 2,
                    length: if pitches.len() > 1 {
                        TICKS_PER_BEAT / 3
                    } else {
                        TICKS_PER_BEAT * 3 / 2
                    },
                },
            })?;
        }
    }
    Ok((song, pitches))
}

fn render(
    wb: &Workbench,
    song: &Song,
    pitches: &[u32],
    trial: Option<&Trial>,
) -> Result<Calibration> {
    let probe = Excerpt {
        clip: 0,
        revision: song.revision,
        source: Default::default(),
        start: 0,
        end: BAR * 2,
        audio_start: 0,
        timing: song.timing(),
    };
    instrument::check_preview(&wb.engine,song)?;
    let x = trial.map_or(&probe, |t| &t.window);
    let pcm = wb.render_measurement(x, song)?;
    let offset =
        |tick| (x.timing.frame(tick, 48000) - x.timing.frame(x.audio_start, 48000)) as usize * 8;
    let data = pcm.pcm().get(offset(x.start)..offset(x.end)).ok_or("试奏渲染不完整")?;
    let levels = analysis::measure(&pcm, x)?;
    let true_peak_dbtp = levels.true_peak_dbtp.ok_or("试奏有效窗口静音")?;
    let lufs = levels.integrated_lufs.ok_or("试奏低于综合响度门限")?;
    let frames: Vec<_> = data.chunks_exact(8)
        .map(|x| {
            [
                f32::from_le_bytes(x[..4].try_into().unwrap()),
                f32::from_le_bytes(x[4..].try_into().unwrap()),
            ]
        })
        .collect();
    let velocity_rms_dbfs = trial.is_none().then(|| {
        std::array::from_fn(|i| {
            let power = frames[i * 48000..(i + 1) * 48000]
                .iter()
                .flatten()
                .map(|v| f64::from(*v).powi(2))
                .sum::<f64>();
            10. * (power / 96000.).max(1e-14).log10()
        })
    });
    let delta = (PROBE_LUFS - lufs).min(-3. - true_peak_dbtp);
    let suggested_track_db = (song.tracks[0].mix.db + delta.floor() as i32).clamp(-60, 6);
    Ok(Calibration {
        pitches: pitches.to_owned(),
        lufs,
        true_peak_dbtp,
        suggested_track_db: trial.is_none().then_some(suggested_track_db),
        velocity_rms_dbfs,
        shape: Shape::measure(&frames, 48000)?,
    })
}

fn calibrate(
    wb: &Workbench,
    id: &str,
    dir: Option<&Path>,
    engine: &str,
) -> Result<(Calibration, bool)> {
    // 仅缓存内置音源。Surge 的外部波表和随机调制可能随安装而变化。
    let entry = if let Some(dir) = dir
        && let Some(profile) = instrument::PROFILES.iter().find(|p| p.id == id)
    {
        ensure(id != "builtin:drums/custom", "自定义鼓垫需要先装样")?;
        let bank = if let Some(sfz) = profile.sfz {
            let path = instrument::factory_path(&wb.engine.factory_folder, sfz);
            ensure(path.is_file(), "音色包未安装")?;
            bundle_digest(path.parent().ok_or("音色缺少采样目录")?)?.0
        } else {
            String::new()
        };
        Some((
            dir.join(analysis::content_id("tone", id.as_bytes())),
            format!("v4/{id}/{engine}/{bank}"),
        ))
    } else {
        None
    };
    if let Some((file, key)) = &entry
        && fs::symlink_metadata(file).is_ok_and(|m| m.is_file() && m.len() <= 16384)
        && let Ok(bytes) = fs::read(file)
        && let Ok((saved, data)) = serde_json::from_slice::<(String, Calibration)>(&bytes)
        && *key == saved
        && data.shape.bands.iter().all(|v| (0.0..=1.0).contains(v))
    {
        return Ok((data, true));
    }
    let (song, pitches) = phrase(wb, id, None)?;
    let data = render(wb, &song, &pitches, None)?;
    if let Some((file, key)) = entry {
        write_file(&file, |f| Ok(serde_json::to_writer(f, &(key, &data))?))?;
    }
    Ok((data, false))
}

// 仅检索实际可写的参数。每次重放同一组音符，得分不改善就丢弃预演。
fn design(
    wb: &Workbench,
    target: &Shape,
    id: &str,
    base: &Calibration,
    performance: Option<&Trial>,
) -> Result<Value> {
    use super::song::PluginParameterValue;
    let (mut song, pitches) = phrase(wb, id, performance)?;
    let track = song.tracks[0].id;
    let before = base.shape.score(target, performance.is_some());
    let mut best = before;
    let mut trials = Vec::new();
    let mut groups = Vec::new();
    let mut parameters = Vec::new();
    let custom = id == "builtin:drums/custom";
    let mut repeat_error = 0.;
    let mut options = Vec::new();
    let sample_key = performance.and_then(|p| p.sample_key);
    if let Some(key) = sample_key {
        let pad = &song.tracks[0].drum_pads[&key];
        let old = pad.settings.clone();
        let mut add = |settings| {
            if settings != old {
                options.push((
                    Change::ConfigureSample {
                        track,
                        key,
                        frames: pad.frames,
                        settings,
                    },
                    json!({"key":key}),
                ));
            }
        };
        for attack_ms in [0, 10, 30] {
            add(super::drum_pads::SampleSettings { attack_ms, ..old });
        }
        for (decay_ms, sustain, release_ms) in
            [(65, 25, 30), (160, 55, 85), (320, 85, 160), (0, 100, 10)]
        {
            add(super::drum_pads::SampleSettings {
                decay_ms,
                sustain,
                release_ms,
                ..old
            });
        }
    } else {
        let mut params = instrument::parameters(wb, &song, track)?;
        let profile = super::plugin_profile::describe(&song, track, 0, &mut params)?;
        let control = render(wb, &song, &pitches, performance)?;
        repeat_error = (control.shape.score(target, performance.is_some()) - before).abs();
        let brighter = target.centroid_hz > base.shape.centroid_hz;
        let longer = target.crest_db < base.shape.crest_db;
        for (name, up) in [
            ("A Amp EG Attack", target.attack_ms > base.shape.attack_ms),
            ("A Amp EG Decay", longer),
            ("A Amp EG Sustain", longer),
            ("A Amp EG Release", longer),
            ("A Filter 1 Cutoff", brighter),
        ] {
            let Some(p) = params.iter().find(|p| {
                p.writable && p.name.eq_ignore_ascii_case(name) && p.parameter_id.is_some()
            }) else {
                continue;
            };
            let value = ((p.value + if up { 0.085 } else { -0.085 }).clamp(0., 1.) * 1_000_000.)
                .round() as u32;
            if (value as f32 / 1_000_000. - p.value).abs() < 0.001 {
                continue;
            }
            let change = Change::PluginParameter {
                track,
                value: PluginParameterValue {
                    instrument: true,
                    effect_id: None,
                    parameter: p.index,
                    value,
                },
            };
            let args = json!({"track":track,"instrument":true,"parameter_id":p.parameter_id,"expected_profile":profile["profile_id"],"value":value});
            options.push((change, json!({"name":p.name,"args":args})));
        }
    }
    for (mut change, mut report) in options {
        if spent(wb) || best <= 0.001 {
            break;
        }
        // 随机预设预留末次复测，未经确认的改善不生成提案。
        if !custom
            && wb
                .render_ceiling
                .get()
                .is_some_and(|limit| wb.excerpt_render_stats().0 + 1 >= limit)
        {
            trials.push(json!({"skipped":"confirmation_budget"}));
            break;
        }
        let mut alt = song.clone();
        if let Change::ConfigureSample { key, settings, .. } = &mut change {
            let pad = &alt.tracks[0].drum_pads[key];
            let original =
                &performance.ok_or("采样设计需要实际乐句")?.song.tracks[0].drum_pads[key];
            if settings.attack_ms == original.settings.attack_ms {
                settings.attack_ms = pad.settings.attack_ms;
            }
            report["attack_ms"] = json!(settings.attack_ms);
            report["decay_ms"] = json!(settings.decay_ms);
            report["sustain"] = json!(settings.sustain);
            report["release_ms"] = json!(settings.release_ms);
        }
        alt.apply(change)?;
        let result = match render(wb, &alt, &pitches, performance) {
            Ok(data) => data,
            Err(error) => {
                report["error"] = json!(error.to_string());
                trials.push(report);
                continue;
            }
        };
        report["lufs"] = json!(result.lufs);
        report["true_peak_dbtp"] = json!(result.true_peak_dbtp);
        let distance = result.shape.score(target, performance.is_some());
        let improved = distance + 0.001 + repeat_error < best;
        report["distance"] = json!(distance);
        report["improved"] = json!(improved);
        if improved {
            best = distance;
            song = alt;
            if !custom {
                parameters.push(report["args"].clone());
            }
        }
        trials.push(report);
    }
    if best < before && !custom {
        // 合成器可含自由振荡和随机调制，要求独立复测也优于基准。
        let confirmed = match render(wb, &song, &pitches, performance) {
            Ok(data) => data.shape.score(target, performance.is_some()),
            Err(error) => {
                trials.push(json!({"confirmation_error":error.to_string()}));
                before
            }
        };
        best = best.max(confirmed);
        if best + repeat_error + 0.001 >= before {
            best = before;
            parameters.clear();
        }
    }
    let mut args = json!({"instrument":id,"track":track});
    if let Some(key) = sample_key
        && best < before
    {
        let s = &song.tracks[0].drum_pads[&key].settings;
        args["sample"] = json!({"key":key,"attack_ms":s.attack_ms,"decay_ms":s.decay_ms,"sustain":s.sustain,"release_ms":s.release_ms});
    }
    if performance.is_some() && best < before {
        groups.push(json!({"tool":"propose_track_instrument","args":args}));
        for p in &parameters {
            groups.push(json!({"tool":"propose_plugin_parameter","args":p}));
        }
    }
    Ok(
        json!({"profile_id":id,"before":before,"distance":best,"trials":trials,"repeat_error":repeat_error,
        "projection":performance.map(|t| projection(&song,track,t.window.audio_start,t.window.end)).transpose()?,"parameters":parameters,"sample":args["sample"],"groups":groups,"preview_only":true}),
    )
}

fn optimize(
    wb: &Workbench,
    target: &Shape,
    id: &str,
    base: &Calibration,
    performance: Option<&Trial>,
) -> Result<Value> {
    if id.starts_with("surge:") || id == "builtin:drums/custom" {
        return design(wb, target, id, base, performance);
    }
    let (mut song, pitches) = phrase(wb, id, performance)?;
    let track = song.tracks[0].id;
    let before = base.shape.score(target, performance.is_some());
    let mut best = before;
    let mut trials = Vec::new();
    let mut db = base.suggested_track_db;
    use InstrumentMacro::*;
    let mut probes = vec![
        (
            Brightness,
            if target.centroid_hz > base.shape.centroid_hz {
                75
            } else {
                25
            },
        ),
        (
            Body,
            if target.bands[..3].iter().sum::<f64>() > base.shape.bands[..3].iter().sum::<f64>() {
                75
            } else {
                25
            },
        ),
        (
            Attack,
            if target.attack_ms > base.shape.attack_ms {
                75
            } else {
                20
            },
        ),
        (
            Release,
            if target.crest_db < base.shape.crest_db {
                75
            } else {
                25
            },
        ),
        (Dynamics, 35),
        (Space, 20),
    ]
    .into_iter()
    .map(|setting| vec![setting])
    .collect::<Vec<_>>();
    if performance.is_some() {
        // 两个音色宏可能相互抵消。先试单参数，再结对探测同向变化。
        probes.splice(
            2..2,
            [25, 75, 10, 90].map(|v| vec![(Brightness, v), (Body, v)]),
        );
    }
    let mut tried = Vec::new();
    for settings in probes {
        if best <= 0.001 || spent(wb) {
            break;
        }
        let mut alt = song.clone();
        if settings
            .iter()
            .any(|(key, _)| !instrument::supported_macro(&alt.tracks[0], *key))
        {
            continue;
        }
        for &(control, value) in &settings {
            alt.apply(Change::SetInstrumentMacro {
                track,
                r#macro: control,
                value,
            })?;
        }
        let values = &alt.tracks[0].instrument_macros;
        if values == &song.tracks[0].instrument_macros || tried.contains(values) {
            continue;
        }
        tried.push(values.clone());
        let trial = match render(wb, &alt, &pitches, performance) {
            Ok(data) => data,
            Err(error) => {
                trials.push(json!({"settings":settings,"error":error.to_string()}));
                continue;
            }
        };
        let distance = trial.shape.score(target, performance.is_some());
        // 阻止数值舍入或极微弱的波形波动触发调参。
        let improved = distance + 0.001 < best;
        let mut entry = json!({"settings":settings,"distance":distance,"improved":improved,
            "lufs":trial.lufs,"true_peak_dbtp":trial.true_peak_dbtp});
        if let [(key, value)] = settings.as_slice() {
            entry["macro"] = json!(key);
            entry["value"] = json!(value);
        }
        trials.push(entry);
        if improved {
            best = distance;
            db = trial.suggested_track_db;
            song = alt;
        }
    }
    let macros: Vec<_> = instrument::macro_values(&song.tracks[0])
        .into_iter()
        .map(|(key, value)| json!({"id":key,"value":value}))
        .collect();
    let groups = if performance.is_some() && best < before {
        json!([{"tool":"propose_track_instrument","args":{"track":track,"instrument":id,"macros":macros}}])
    } else {
        json!([])
    };
    Ok(
        json!({"profile_id":id,"before":before,"distance":best,"trials":trials,
        "projection":performance.map(|t| projection(&song,track,t.window.audio_start,t.window.end)).transpose()?,"macros":song.tracks[0].instrument_macros,"suggested_track_db":db,"groups":groups,"preview_only":true}),
    )
}

fn acoustic_piano(id: &str) -> bool {
    matches!(id, "builtin:keyboard/grand" | "builtin:piano/upright_kw")
}
fn in_family(profile: &instrument::InstrumentProfile, family: &str) -> bool {
    if family == "piano" {
        acoustic_piano(profile.id)
    } else {
        profile.category == family
    }
}

fn spent(wb: &Workbench) -> bool {
    wb.render_ceiling
        .get()
        .is_some_and(|n| wb.excerpt_render_stats().0 >= n)
}

pub(super) fn run(wb: &Workbench, q: Query, draft: Option<&Song>) -> Result<Value> {
    let before = wb.excerpt_render_stats().0;
    let cap = q.render_budget.unwrap_or(54);
    ensure((1..=54).contains(&cap), "试奏渲染预算为 1–54 次")?;
    let previous = wb.render_ceiling.get();
    let ceiling = previous.unwrap_or(u64::MAX).min(before.saturating_add(cap));
    wb.render_ceiling.set(Some(ceiling));
    let result = search(wb, q, draft);
    wb.render_ceiling.set(previous);
    let mut report = result?;
    let used = wb.excerpt_render_stats().0 - before;
    report["render_budget"] = json!({"limit":ceiling.saturating_sub(before),"used":used,
        "exhausted":before+used>=ceiling});
    Ok(report)
}

fn search(wb: &Workbench, mut q: Query, draft: Option<&Song>) -> Result<Value> {
    if let Some(key) = q.sample_key {
        ensure(
            (36..=51).contains(&key)
                && q.track.is_some()
                && q.family.is_none()
                && q.surge_search.is_none()
                && q.profiles.is_none(),
            "sample_key 需单独传已装样的鼓垫键 36–51 和实际 MIDI 轨",
        )?;
        q.profiles = Some(vec!["builtin:drums/custom".into()]);
    }
    let limit = q.limit.unwrap_or(6);
    ensure((1..=48).contains(&limit), "limit 应为 1–48")?;
    ensure(
        q.clip.is_some()
            || (!q.optimize && q.stem.is_none() && q.start_s.is_none() && q.end_s.is_none()),
        "指定参考音频 clip 后才能限定时间或优化音色",
    )?;
    if let Some(family) = &q.family {
        ensure(
            q.profiles.is_none() && q.surge_search.is_none(),
            "family 请单独使用，跨音源比较请传 profiles",
        )?;
        ensure(
            instrument::PROFILES.iter().any(|p| in_family(p, family)),
            "请选择 list_instruments 的 category 或 piano",
        )?;
    }
    let trial = trial(wb, &mut q, draft)?;
    let installed = instrument::installed_profiles(&wb.engine);
    let piano_controls: Vec<_> = installed
        .iter()
        .filter(|p| acoustic_piano(p.id))
        .map(|p| p.id)
        .collect();
    let search_only = trial.is_some() && q.surge_search.is_some() && q.profiles.is_none();
    let restricted = q.profiles.is_some() || search_only;
    let mut ids = if let Some(ids) = q.profiles.take() {
        ensure(
            (1..=12).contains(&ids.len()) && ids.iter().all(|id| id.len() <= 512),
            "profiles 应包含 1–12 个音色 ID",
        )?;
        ids
    } else if search_only {
        vec![]
    } else {
        installed
            .into_iter()
            .filter(|p| p.id != "builtin:drums/custom")
            .filter(|p| {
                if let Some(family) = &q.family {
                    in_family(p, family)
                } else {
                    match q.stem.as_deref() {
                        Some("drums") => p.drum_map.is_some(),
                        Some("bass") => p.category == "bass",
                        Some(_) => p.drum_map.is_none() && !matches!(p.category, "fx" | "bass"),
                        None => true,
                    }
                }
            })
            .map(|p| p.id.to_owned())
            .collect()
    };
    let mut skipped = Vec::new();
    if let Some(search) = q.surge_search.take() {
        ensure(
            !search.trim().is_empty() && search.len() <= 128,
            "请提供 Surge 预设关键词",
        )?;
        match surge::list(surge::Query {
            search: Some(search),
            offset: None,
            limit: Some(4),
        }) {
            Ok(list) => ids.extend(serde_json::from_value::<Vec<String>>(
                list["patches"].clone(),
            )?),
            Err(e) => skipped.push(json!({"surge":e.to_string()})),
        }
    }
    ensure(
        !ids.is_empty(),
        "没有匹配的可试奏音色，请检查关键词和资源下载",
    )?;
    ensure(
        trial.is_none() || ids.len() <= 12,
        "实际乐句最多试奏 12 个音色，请缩小 profiles 或 family",
    )?;
    let reference_id = if q.optimize && trial.is_some() {
        Some(super::transcription::tone_source(wb, q.clip.unwrap(), q.start_s.unwrap(), q.end_s.unwrap(), q.stem.is_some())?)
    } else { None };
    ensure(q.references.is_empty() || (q.references.len()<=5 && q.clip.is_some() && trial.is_some() && !q.optimize),
        "多风格同谱对照需要主参考、指定乐句和 1–5 个附加参考，不同时试调参数")?;
    let mut styles=std::collections::BTreeSet::new();
    let others=q.references.iter().map(|r|{
        ensure(!r.style.trim().is_empty() && r.style.len()<=120 && styles.insert(r.style.trim()),
            "请为每个附加参考指定不同的风格名称")?;
        reference(wb,&Query{start_s:r.start_s,end_s:r.end_s,stem:r.stem.clone(),..Default::default()},r.clip)
    }).collect::<Result<Vec<_>>>()?;
    let target = q.clip.map(|id| reference(wb, &q, id)).transpose()?;
    let index = if trial.is_none() {
        let exe = std::env::current_exe()?;
        let cache = super::agent_worker::installed_data_directory()
            .or_else(|| {
                exe.ancestors()
                    .find(|d| d.ends_with(".barstride"))
                    .map(Path::to_owned)
            })
            .map(|d| d.join("tone-index"));
        if let Some(dir) = &cache {
            fs::create_dir_all(dir)?;
            ensure(fs::symlink_metadata(dir)?.is_dir(), "音色索引目录不可用")?;
        }
        let engine = file_digest(&exe.with_file_name("music_agent_engine.dll"))?.0;
        Some((cache, engine))
    } else {
        None
    };
    let measure = |id: &str| -> Result<(Calibration, bool)> {
        if let Some((cache, engine)) = &index {
            return calibrate(wb, id, cache.as_deref(), engine);
        }
        let (song, pitches) = phrase(wb, id, trial.as_ref())?;
        Ok((render(wb, &song, &pitches, trial.as_ref())?, false))
    };
    let mut ranked = Vec::new();
    let mut hits = 0;
    let mut seen = std::collections::HashSet::new();
    for id in ids.iter().filter(|id| seen.insert(*id)) {
        if spent(wb) && trial.is_some() {
            skipped.push(json!({"profile_id":id,"reason":"render_budget_exhausted"}));
            continue;
        }
        match measure(id) {
            Ok((data, hit)) => {
                hits += usize::from(hit);
                let distance = target
                    .as_ref()
                    .map(|shape| (shape.score(&data.shape, trial.is_some())+others.iter().map(|s|s.score(&data.shape,true)).sum::<f64>())/(1+others.len()) as f64);
                ranked.push((distance, id, data));
            }
            Err(e) => skipped.push(json!({"profile_id":id,"reason":e.to_string()})),
        }
    }
    if ranked.is_empty() {
        return Err(format!("试奏未得到可测量结果：{skipped:?}").into());
    }
    ranked.sort_by(|a, b| a.0.unwrap_or_default().total_cmp(&b.0.unwrap_or_default()));
    let has_piano = ranked.iter().any(|(_, id, _)| acoustic_piano(id));
    let mut caveats = Vec::new();
    if restricted {
        caveats.push("只比较了指定的音源；榜首不能证明乐器身份。");
    }
    if !has_piano
        && (q.stem.as_deref() == Some("piano")
            || (restricted
                && ranked.iter().all(|(_, id, _)| {
                    id.starts_with("builtin:synth/") || id.starts_with("surge:")
                })))
    {
        caveats.push("本次没有原声钢琴对照。若听到琴键或击弦音头，用 family=piano 单独试奏，勿仅凭排名改写原声乐器。");
    }
    let nearest = ranked.first().and_then(|r| r.0);
    let gap = nearest
        .zip(ranked.get(1).and_then(|r| r.0))
        .map(|(a, b)| b - a);
    let sufficient =
        trial.is_some() && nearest.is_some_and(|v| v <= 0.05) && gap.is_some_and(|v| v >= 0.01);
    if target.is_some() && !sufficient {
        caveats.push("无充分对照。请补充音源或对齐 MIDI 复听，不能由排名推断乐器身份。");
    }
    let mut tuning = None;
    if q.optimize
        && let Some(target) = &target
        && let Some((_, id, base)) = ranked.first()
    {
        if id.starts_with("personal:") {
            caveats.push("请先暂存个人音色，再在候选上试调。");
            tuning = Some(
                json!({"profile_id":id,"status":"requires_staging","groups":[],"preview_only":true}),
            );
        } else if *id == "builtin:drums/custom" && q.sample_key.is_none() {
            tuning = Some(
                json!({"profile_id":id,"status":"requires_sample_key","groups":[],"preview_only":true}),
            );
            caveats.push("已比较整套采样映射。指定 sample_key 后可逐键优化包络。");
        } else {
            let mut result = if spent(wb) {
                json!({"profile_id":id,"trials":[],"groups":[],"preview_only":true})
            } else {
                optimize(wb, target, id, base, trial.as_ref())?
            };
            let trials = result["trials"].as_array().unwrap();
            let status = if result["groups"][0].is_object() {
                "improved"
            } else if trials
                .iter()
                .any(|row| row["error"].is_string() || row["confirmation_error"].is_string())
            {
                "render_failed"
            } else if result["before"].as_f64().is_some_and(|v| v <= 0.001) {
                "already_close"
            } else if spent(wb)
                || trials
                    .iter()
                    .any(|row| row["skipped"] == "confirmation_budget")
            {
                "budget_exhausted"
            } else if trials.is_empty() {
                "no_writable_parameters"
            } else if trial.is_none() && result["distance"].as_f64() < result["before"].as_f64() {
                "probe_only"
            } else {
                "no_improvement"
            };
            result["status"] = json!(status);
            if let (Some(t), Some(reference)) = (&trial, reference_id)
                && result["groups"][0].is_object()
            {
                let e = Evidence {
                    algorithm: TONE_ALGORITHM.into(), clip: q.clip.unwrap(), track: t.song.tracks[0].id,
                    start: t.window.start, end: t.window.end, audio_start: t.window.audio_start,
                    source: t.window.source, candidate_version: serde_json::from_value(t.detail["candidate_version"].clone())?,
                    stem: q.stem.clone(), profile: id.to_string(), preset: preset_version(wb, id)?,
                    reference, projection: serde_json::from_value(result["projection"].clone())?,
                    before: serde_json::from_value(result["before"].clone())?,
                    distance: serde_json::from_value(result["distance"].clone())?,
                };
                let token = serde_json::to_string(&e)?;
                for group in result["groups"].as_array_mut().unwrap() {
                    group["args"]["tone_evidence"] = json!(token);
                }
            }
            tuning = Some(result);
        }
    }
    let matches: Vec<_> = ranked
        .iter()
        .take(limit)
        .map(|(distance, id, data)| {
            json!({
                "reference_distances":target.iter().chain(&others).map(|s|s.score(&data.shape,trial.is_some())).collect::<Vec<_>>(),
                "profile_id":id,"category":instrument::PROFILES.iter().find(|p|p.id==id.as_str()).map(|p|p.category), "distance":distance,"baseline_distance":target.as_ref().map(|t| t.distance(&data.shape)),"calibration":data
            })
        })
        .collect();
    Ok(
        json!({"personal":super::personal::suggestions(target.as_ref())?,"reference":target,"additional_references":q.references,"stem":q.stem,"family":q.family,"coverage":{"algorithm":if trial.is_some(){TONE_ALGORITHM}else{"fixed-spectrum-v1"},
            "comparison":if target.is_none(){"calibration"}else if sufficient{"close_match"}else{"insufficient"},
            "runner_up_gap":gap,"near_tie":gap.is_some_and(|d|d<0.01),"tested":ranked.len(),"restricted":restricted,"piano_tested":has_piano,"piano_controls":piano_controls,"caveats":caveats},"matches":matches,"count":ranked.len(),"cache_hits":hits,"skipped":skipped,
        "optimization":tuning,"band_edges_hz":BANDS,"phrase":trial.as_ref().map(|t|&t.detail),"velocities":trial.is_none().then_some(VELOCITIES),"probe_db":-14,"probe_target_lufs":trial.is_none().then_some(PROBE_LUFS),
        "notes":if trial.is_some() {"同一乐句保留音符与 MIDI 控制，居中干声和统一推子。换琴从默认宏起步，自定义采样保留整套映射。距离只表示谱形接近，混音中的其他声部会干扰，须复听音头和尾音。"} else {"距离越小谱形越接近，非乐器识别概率。优先选独奏片段，混合音会干扰排序。固定乐句按 probe_target_lufs 和 −3 dBTP 余量估算推子，须按实际 MIDI 复测。"}}),
    )
}

#[cfg(test)]
#[test]
fn matching_is_gain_independent_and_preserves_side_energy() {
    let wave = |hz: f32, gain: f32| {
        Shape::measure(
            &(0..48000)
                .map(|i| {
                    let s = (std::f32::consts::TAU * hz * i as f32 / 48000.).sin() * gain;
                    [s, -s]
                })
                .collect::<Vec<_>>(),
            48000,
        )
        .unwrap()
    };
    let a = wave(220., 1.);
    assert!(a.side_fraction > 0.99 && a.distance(&wave(220., 0.125)) < 0.001);
    let other = wave(880., 1.);
    assert!(a.distance(&other) > 0.5);
    assert_eq!(a.score(&other, false), a.distance(&other));
    assert!(a.score(&wave(220., 0.125), true) < 0.001);
    assert!(a.score(&other, true) > 0.5);
    assert!(Shape::measure(&[[0.; 2]; 4800], 48000).is_err());
    let mut strikes = vec![[0.; 2]; 48000];
    strikes[..2400].fill([0.4; 2]);
    strikes[24000..26400].fill([1.; 2]);
    assert_eq!(Shape::measure(&strikes, 48000).unwrap().attack_ms, 0.);
}
