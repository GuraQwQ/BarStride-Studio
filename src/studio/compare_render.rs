use std::path::PathBuf;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    ExcerptSource, Levels, Measurement, MixAnalysis, MixAnalysisRequest, Song, Workbench, dbfs,
    measure_mix_range,
    measurement::{audition_gain, audition_id, samples},
};
use crate::{
    project::{Result, ensure},
    studio::session::StudioSession,
};

#[derive(Deserialize, JsonSchema)]
pub struct CompareRequest {
    scope: Scope,
    expected_revision: Option<u32>,
    expected_candidate: Option<String>,
    baseline_variant:Option<usize>,
    expected_review:Option<String>,
    directory: Option<PathBuf>,
    #[serde(default = "all_outputs")]
    outputs: Vec<Output>,
    #[serde(default)]
    loudness_match: bool,
    #[serde(default)]
    difference_mode: DifferenceMode,
    #[serde(default = "default_budget")]
    render_budget: u32,
}

#[derive(Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "basis", rename_all = "snake_case", deny_unknown_fields)]
enum Scope {
    ProjectBars {
        first_bar: u32,
        last_bar: u32,
        track: Option<u32>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Output {
    Original,
    Candidate,
    Difference,
}

fn all_outputs() -> Vec<Output> {
    vec![Output::Original, Output::Candidate, Output::Difference]
}

fn default_budget() -> u32 {
    4
}

fn aligned(a: &Levels, b: &Levels) -> bool {
    a.render_start_frame == b.render_start_frame
        && a.start_frame == b.start_frame
        && a.frames == b.frames
        && a.render_frames == b.render_frames
        && a.sample_rate == b.sample_rate
        && a.channels == b.channels
}

// 保留与原版相同的帧坐标。预卷只用于建立插件状态，不计入选区差分和试听增益。
#[derive(Clone,Copy,Default,Serialize,Deserialize,JsonSchema,PartialEq)]
#[serde(rename_all="snake_case")]
pub enum DifferenceMode { Raw, #[default] Enhanced }

pub(in crate::studio) fn subtract(a: &[u8], b: &[u8], window: std::ops::Range<usize>,mode:DifferenceMode) -> Result<(Vec<u8>, Value)> {
    ensure(
        a.len() == b.len() && a.len().is_multiple_of(8),
        "比较窗口长度不一致",
    )?;
    let frames = a.len() / 8;
    ensure(
        window.start < window.end && window.end <= frames,
        "比较窗口超出采样范围",
    )?;
    let bytes = window.start * 8..window.end * 8;
    let first = &a[bytes.clone()];
    let second = &b[bytes];
    let deltas = || samples(first).zip(samples(second)).map(|(a, b)| b - a);
    let mut start = None;
    let mut end = 0;
    let mut peak = 0_f64;
    let mut sum = 0_f64;
    for (index, change) in deltas().enumerate() {
        if change != 0.0 {
            let frame = window.start + index / 2;
            start.get_or_insert(frame);
            end = frame + 1;
            peak = peak.max(change.abs());
            sum += change * change;
        }
    }
    let Some(start) = start else {
        return Ok((Vec::new(), json!({"status":"identical"})));
    };
    let raw=mode==DifferenceMode::Raw;
    let gain = if raw {1.0} else {0.8 / peak};
    let values = std::iter::repeat_n(0.0, window.start * 2)
        .chain(deltas())
        .chain(std::iter::repeat_n(0.0, (frames - window.end) * 2));
    let out = super::measurement::wave(values,frames,(!raw).then_some(gain));
    let id = if raw {super::measurement::pcm_id("f32le",&out[44..])} else {audition_id(&out)};
    Ok((
        out,
        json!({
            "status":"available", "first_frame":start, "end_frame_exclusive":end,
            "mode":mode, "audition_gain_db":dbfs(gain), "peak_dbfs":dbfs(peak), "audition_pcm_id":id,
            "rms_dbfs":dbfs((sum / (2*window.len()) as f64).sqrt()), "calculation":"f64_from_f32"
        }),
    ))
}

struct Pair {
    a: MixAnalysis,
    b: MixAnalysis,
    left: Measurement,
    right: Measurement,
    comparable: bool,
    gain: f64,
}

fn render_pair(
    wb: &Workbench,
    original: &Song,
    candidate: &Song,
    mut request: MixAnalysisRequest,
    version: Option<&str>,
    baseline: Option<String>,
) -> Result<Pair> {
    request.source = if baseline.is_some() {ExcerptSource::Candidate} else {ExcerptSource::Original};
    let edited = MixAnalysisRequest {
        source: ExcerptSource::Candidate,
        ..request
    };
    let same_clock = original.timing() == candidate.timing();
    // 允许候选增加或删去结尾的片段，较短一版的尾段按相同工程时钟渲染。
    let range_a = request.range(if same_clock && candidate.end() > original.end() {
        candidate
    } else {
        original
    })?;
    let range_b = if same_clock {
        range_a.clone()
    } else {
        edited.range(candidate)?
    };
    let (mut a, left) = measure_mix_range(wb, original, request, range_a, None)?;
    a.evidence.candidate_version=baseline;
    let (mut b, right) = measure_mix_range(wb, candidate, edited, range_b, None)?;
    b.evidence.candidate_version = version.map(str::to_owned);
    let comparable = same_clock
        && a.evidence.render_spec_id == b.evidence.render_spec_id
        && aligned(&a.audio, &b.audio);
    let gain = audition_gain(left.peak.max(right.peak));
    Ok(Pair {
        a,
        b,
        left,
        right,
        comparable,
        gain,
    })
}

fn stable_pair(
    wb: &Workbench,
    original: &Song,
    candidate: &Song,
    mut request: MixAnalysisRequest,
    a: &MixAnalysis,
    b: &MixAnalysis,
) -> Result<bool> {
    for (song, first) in [(original, a), (candidate, b)] {
        request.source = first.source;
        let (repeat, _) = measure_mix_range(wb, song, request, first.start..first.end, None)?;
        if !aligned(&first.audio, &repeat.audio)
            || first.audio.window_pcm_id != repeat.audio.window_pcm_id
        {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(in crate::studio) fn verified_pcm(
    engine: &crate::studio::engine::Engine,
    folder: &std::path::Path,
    original: &Song,
    start: u32,
    range: std::ops::Range<u32>,
) -> Result<(Vec<u8>, [u64; 2])> {
    let clock = original.timing();
    let frame = |tick| (clock.frame(tick, 48_000) - clock.frame(start, 48_000)) as usize;
    let render = |song| engine.render_measurement(song, folder, start..range.end);
    let started = std::time::Instant::now();
    let a = render(original)?;
    let first_pass = started.elapsed();
    let window = frame(range.start)..frame(range.end).min(a.pcm().len() / 8);
    ensure(!window.is_empty(), "选区没有可测量的采样")?;
    let bytes = window.start * 8..window.end * 8;
    let repeat = render(original)?;
    ensure(a.pcm().len() == repeat.pcm().len() && a.pcm()[bytes.clone()] == repeat.pcm()[bytes],
        "重复渲染结果不一致，无法区分随机声音与候选改动，请分别试听")?;
    let elapsed = started.elapsed();
    Ok((a.pcm().to_vec(), [first_pass, elapsed - first_pass].map(|d| d.as_micros() as u64)))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReviewLevel {
    #[default]
    Raw,
    LoudnessMatched,
}

fn playback_window(m: &Levels) -> Value {
    let start = m.render_start_frame + m.start_frame as u64;
    json!({"sample_rate":m.sample_rate,"origin":"file_start","play_start_frame":m.render_start_frame,
        "evaluation_start_frame":start,"end_frame_exclusive":start+m.frames as u64,
        "evaluation_start_s":m.start_frame as f64 / f64::from(m.sample_rate),
        "evaluation_end_s":(m.start_frame+m.frames) as f64 / f64::from(m.sample_rate)})
}

struct Matched {
    gains: [f64; 2],
    waves: [Vec<u8>; 2],
    report: Value,
}

// 在同一浮点渲染上调增益，用最终 PCM16 的有效窗口复测，预卷只参与防削波。
fn matched_pair(
    song: &Song,
    a: &MixAnalysis,
    b: &MixAnalysis,
    left: &Measurement,
    right: &Measurement,
) -> Result<Option<Matched>> {
    let (Some(x), Some(y)) = (a.audio.integrated_lufs, b.audio.integrated_lufs) else {
        return Ok(None);
    };
    let ceiling = |m: &Levels, pcm: &Measurement| {
        m.true_peak_dbtp
            .unwrap_or(-120.)
            .max(dbfs(pcm.peak).unwrap_or(-120.))
    };
    let target = x
        .min(y)
        .min(x - ceiling(&a.audio, left) - 1.)
        .min(y - ceiling(&b.audio, right) - 1.);
    let gains = [x, y].map(|lufs| 10_f64.powf((target - lufs) / 20.));
    let waves = [left.audition(gains[0]), right.audition(gains[1])];
    let excerpt = super::Excerpt {
        clip: 0,
        revision: song.revision,
        source: ExcerptSource::Original,
        start: a.start,
        end: a.end,
        audio_start: a.audio_start,
        timing: song.timing(),
    };
    let measure = |wav: &[u8]| {
        let data: Vec<u8> = wav[44..]
            .chunks_exact(2)
            .flat_map(|v| (f32::from(i16::from_le_bytes([v[0], v[1]])) / 32768.).to_le_bytes())
            .collect();
        super::measure_pcm(&data, "audition", &excerpt)
    };
    let first = measure(&waves[0])?;
    let second = measure(&waves[1])?;
    let delta = first
        .integrated_lufs
        .zip(second.integrated_lufs)
        .map(|(l, r)| r - l);
    let ok = delta.is_some_and(|d| d.abs() <= 0.1)
        && [first.integrated_lufs, second.integrated_lufs]
            .into_iter()
            .all(|l| l.is_some_and(|l| (l - target).abs() <= 0.1));
    let report = json!({"status":if ok {"available"} else {"unavailable"},
        "reason":(!ok).then_some("post_quantization_mismatch"),"target_lufs":target,"tolerance_lu":0.1,
        "original_pcm_id":audition_id(&waves[0]), "candidate_pcm_id":audition_id(&waves[1]),
        "original_gain_db":target-x,"candidate_gain_db":target-y,
        "original_lufs":first.integrated_lufs,"candidate_lufs":second.integrated_lufs,"delta_lu":delta,
        "original_headroom_db":first.true_peak_dbtp.map(|v| -v),"candidate_headroom_db":second.true_peak_dbtp.map(|v| -v)});
    Ok(Some(Matched {
        gains,
        waves,
        report,
    }))
}

pub(in crate::studio) fn review_pair(
    wb: &Workbench,
    original: &Song,
    candidate: &Song,
    request: MixAnalysisRequest,
    candidate_version: &str,
    verify_difference: bool,
    level_mode: ReviewLevel,
) -> Result<(Value, Vec<u8>, Vec<u8>)> {
    let stats = wb.excerpt_render_stats();
    let Pair {
        mut a,
        mut b,
        left,
        right,
        comparable,
        gain,
    } = render_pair(wb, original, candidate, request, Some(candidate_version),None)?;
    ensure(comparable, "原版与候选无法对齐到同一测量窗口")?;
    let difference = if !verify_difference {
        json!({"status":"not_requested"})
    } else if a.audio.window_pcm_id == b.audio.window_pcm_id {
        json!({"status":"identical"})
    } else {
        match stable_pair(wb, original, candidate, request, &a, &b) {
            Ok(true) => {
                let offset = a.audio.start_frame;
                let (_, stats) = subtract(left.pcm(),right.pcm(),offset..offset+a.audio.frames,DifferenceMode::Enhanced)?;
                stats
            }
            Ok(false) => json!({"status":"unavailable","reason":"unstable_render"}),
            Err(_) => json!({"status":"unavailable","reason":"repeat_failed"}),
        }
    };
    let (renders, elapsed) = wb.excerpt_render_stats();
    let mut matched = json!({"status":"not_requested"});
    let mut prepared = None;
    if level_mode == ReviewLevel::LoudnessMatched {
        if let Some(pair) = matched_pair(original, &a, &b, &left, &right)? {
            matched = pair.report;
            if matched["status"] == "available" {
                a.record_audition(&pair.waves[0], pair.gains[0]);
                b.record_audition(&pair.waves[1], pair.gains[1]);
                prepared = Some(pair.waves);
            }
        } else {
            matched = json!({"status":"unavailable","reason":"unmeasurable_loudness"});
        }
    }
    let applied = if prepared.is_some() {
        ReviewLevel::LoudnessMatched
    } else {
        ReviewLevel::Raw
    };
    let [first, second] =
        prepared.unwrap_or_else(|| [a.audition(&left, gain), b.audition(&right, gain)]);
    let report = json!({"original":a,"candidate":b,"aligned":true,"candidate_version":candidate_version,
        "level_mode":applied,"requested_level_mode":level_mode,"loudness_match":matched,"playback":playback_window(&a.audio),
        "renders":renders.saturating_sub(stats.0), "difference":difference,
        "audition_gain_db":(applied==ReviewLevel::Raw).then(||dbfs(gain)), "render_ms":elapsed.saturating_sub(stats.1).as_millis()});
    Ok((report, first, second))
}

pub fn compare_render(session: &mut StudioSession, request: CompareRequest) -> Result<Value> {
    compare(&session.workbench, request)
}

impl StudioSession {
    pub fn matched_variants(&self,review:&str,first_bar:u32)->Result<Vec<u8>>{
        let wb=&self.workbench;
        ensure(wb.variants.len()==2 && wb.variant<2 && (1..=65536).contains(&first_bar),"请选择两个候选版本和有效的起始小节")?;
        let mut audio=Vec::new();
        compare_into(wb,CompareRequest{
            scope:Scope::ProjectBars{first_bar,last_bar:first_bar,track:None},
            baseline_variant:Some(1-wb.variant),expected_review:Some(review.into()),
            expected_candidate:wb.candidate_version_id()?,expected_revision:Some(wb.project.revision),
            outputs:vec![],loudness_match:true,difference_mode:Default::default(),render_budget:2,directory:None
        },Some(&mut audio))?;
        ensure(!audio.is_empty(),"本小节无法匹配响度，请选择两个方案均有声音的小节")?;
        Ok(audio)
    }
}

fn compare(wb:&Workbench,request:CompareRequest)->Result<Value>{
    compare_into(wb,request,None)
}

fn compare_into(wb: &Workbench, request: CompareRequest,preview:Option<&mut Vec<u8>>) -> Result<Value> {
    let baseline;
    if request.baseline_variant.is_some() || request.expected_review.is_some() {
        wb.check_review(request.expected_review.as_deref())?;
    }
    let mut baseline_version=None;
    let original=if let Some(i)=request.baseline_variant{
        ensure(i!=wb.variant && request.expected_candidate.is_some(),"对比候选版本需指定另一版和当前候选标识")?;
        let prior=&wb.variants.get(i).ok_or("候选对照版本不存在")?.1;
        wb.check_candidate_sources(prior)?;
        baseline_version=Some(crate::studio::analysis::content_id("candidate",&serde_json::to_vec(&(i,prior))?));
        baseline=wb.candidate_preview(prior)?;
        &baseline
    }else{&wb.project};
    ensure(
        request
            .expected_revision
            .is_none_or(|v| v == wb.project.revision),
        "工程修订已变化，请重新查询原版",
    )?;
    let version = wb.candidate_version_id()?;
    ensure(
        request
            .expected_candidate
            .as_ref()
            .is_none_or(|v| Some(v) == version.as_ref()),
        "候选版本已变化，请重新检查候选",
    )?;
    let pending = wb.candidate.as_ref().ok_or("没有可试听的候选")?;
    wb.check_candidate_sources(pending)?;
    let groups: Vec<_> = pending
        .groups
        .iter()
        .filter(|g| g.enabled)
        .map(|g| g.id)
        .collect();
    ensure(!groups.is_empty(), "没有启用的候选组")?;
    ensure(request.render_budget >= 2, "原版与候选至少需要两次渲染预算")?;
    let candidate = wb.candidate_preview(pending)?;
    let Scope::ProjectBars {
        first_bar,
        last_bar,
        track,
    } = request.scope;
    let base = MixAnalysisRequest {
        first_bar,
        last_bar,
        track,
        source: ExcerptSource::Original,
        output: Default::default(),
    };
    let timing = original.timing();
    let parent = request
        .directory
        .map(std::path::absolute)
        .transpose()?
        .unwrap_or(wb.path.parent().ok_or("工程缺少目录")?.to_owned());
    std::fs::create_dir_all(&parent)?;
    let dir = tempfile::Builder::new()
        .prefix("compare-")
        .tempdir_in(&parent)?;
    let stats = wb.excerpt_render_stats();
    let Pair {
        mut a,
        mut b,
        left,
        right,
        comparable,
        gain,
    } = render_pair(wb, original, &candidate, base, version.as_deref(),baseline_version)?;
    let mut paths = json!({});
    let mut save = |name: &str, bytes: &[u8]| -> Result<()> {
        let path = dir.path().join(format!("{name}.wav"));
        std::fs::write(&path, bytes)?;
        paths[name] = json!(path);
        Ok(())
    };
    let mut difference = json!({"status":"not_requested"});
    if request.outputs.contains(&Output::Difference) {
        difference = if !comparable {
            json!({"status":"unavailable","reason":"window_mismatch"})
        } else if a.audio.window_pcm_id == b.audio.window_pcm_id {
            json!({"status":"identical"})
        } else if request.render_budget < 4 {
            json!({"status":"unavailable","reason":"insufficient_repeat_budget"})
        } else {
            // 两侧都可能含随机音源。复测失败或不稳定时仍保留首轮原始 A/B。
            let stable = stable_pair(wb, original, &candidate, base, &a, &b);
            match stable {
                Err(error) => {
                    json!({"status":"unavailable","reason":"repeat_failed","error":error.to_string()})
                }
                Ok(false) => json!({"status":"unavailable","reason":"unstable_render"}),
                Ok(true) => {
                    let offset = a.audio.start_frame;
                    let (wav, mut result) =
                        subtract(left.pcm(), right.pcm(), offset..offset + a.audio.frames,request.difference_mode)?;
                    if let (Some(start), Some(end)) = (
                        result["first_frame"].as_u64(),
                        result["end_frame_exclusive"].as_u64(),
                    ) {
                        let first = start + a.audio.render_start_frame;
                        let after_last = end + a.audio.render_start_frame;
                        let rate = a.audio.sample_rate;
                        // TimeMap 返回最近的 tick，落在边界前的采样应归到前一个 tick。
                        let containing_tick = |frame: u64| {
                            let tick = timing.tick_at_seconds(frame as f64 / f64::from(rate));
                            tick.saturating_sub(u32::from(timing.frame(tick, rate) > frame))
                        };
                        let start_tick = containing_tick(first);
                        let last_tick = containing_tick(after_last - 1);
                        result["first_project_frame"] = json!(first);
                        result["end_project_frame_exclusive"] = json!(after_last);
                        result["first_tick"] = json!(start_tick);
                        result["last_tick"] = json!(last_tick);
                        result["first_bar"] = json!(timing.bar_at(start_tick));
                        result["last_bar"] = json!(timing.bar_at(last_tick));
                        save("difference", &wav)?;
                    }
                    result
                }
            }
        };
    }
    let fallback = difference["status"] == "unavailable";
    if fallback || request.outputs.contains(&Output::Original) {
        save("original", &a.audition(&left, gain))?;
    }
    if fallback || request.outputs.contains(&Output::Candidate) {
        save("candidate", &b.audition(&right, gain))?;
    }

    let loudness_match = if !request.loudness_match {
        json!({"status":"not_requested"})
    } else if !comparable {
        json!({"status":"unavailable","reason":"window_mismatch"})
    } else if let Some(pair) = matched_pair(original, &a, &b, &left, &right)? {
        if pair.report["status"] == "available" {
            if let Some(buffer)=preview {
                // 桌面固定 A、B 次序，头部为首个 WAV 长度和预卷秒数，试听数据不写盘。
                let index=1-wb.variant;
                buffer.extend_from_slice(&u32::try_from(pair.waves[index].len())?.to_le_bytes());
                buffer.extend_from_slice(&(a.audio.start_frame as f64/f64::from(a.audio.sample_rate)).to_le_bytes());
                buffer.extend_from_slice(&pair.waves[index]);
                buffer.extend_from_slice(&pair.waves[1-index]);
            }else{
                save("matched_original", &pair.waves[0])?;
                save("matched_candidate", &pair.waves[1])?;
            }
        }
        pair.report
    } else {
        json!({"status":"unavailable","reason":"unmeasurable_loudness"})
    };
    let (count, elapsed) = wb.excerpt_render_stats();
    if paths.as_object().is_some_and(|paths| !paths.is_empty()) {
        let _ = dir.keep();
    }
    let delta = |x: Option<f64>, y: Option<f64>| Some(y? - x?);
    Ok(json!({
        "revision":wb.project.revision, "review_id":wb.review_id()?, "candidate_version":version, "enabled_groups":groups,
        "baseline_variant":request.baseline_variant,
        "scope":request.scope, "paths":paths, "aligned":comparable,
        "audition_gain_db":dbfs(gain),
        "renders":count-stats.0, "render_ms":(elapsed-stats.1).as_millis(),
        "original":a, "candidate":b, "difference":difference, "loudness_match":loudness_match,
        "playback":playback_window(&a.audio),
        "candidate_minus_original":comparable.then(|| json!({
            "rms_db":delta(a.audio.rms_dbfs, b.audio.rms_dbfs),
            "integrated_lu":delta(a.audio.integrated_lufs, b.audio.integrated_lufs),
            "true_peak_db":delta(a.audio.true_peak_dbtp, b.audio.true_peak_dbtp)
        }))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_b_minus_a_skips_preroll_and_preserves_polarity() -> Result<()> {
        let pcm = |samples: [f32; 8]| {
            samples
                .into_iter()
                .flat_map(f32::to_le_bytes)
                .collect::<Vec<_>>()
        };
        let a = pcm([1., 0., 0., 0., 2., 0., 0., -2.]);
        let b = pcm([0., 0., 0., 0., -2., 0., 0., 2.]);
        assert_eq!(subtract(&a, &b, 1..2,DifferenceMode::Enhanced)?.1["status"], "identical");
        assert!(subtract(&a, &b, 1..5,DifferenceMode::Enhanced).is_err());
        let (out, info) = subtract(&a, &b, 1..4,DifferenceMode::Enhanced)?;
        assert_eq!(info["first_frame"], 2);
        assert_eq!(info["end_frame_exclusive"], 4);
        assert_eq!(info["peak_dbfs"], dbfs(4.0).unwrap());
        let values: Vec<_> = out[44..]
            .chunks_exact(2)
            .map(|word| i16::from_le_bytes(word.try_into().unwrap()))
            .collect();
        assert_eq!(values, [0, 0, 0, 0, -26214, 0, 0, 26214]);
        Ok(())
    }

    #[cfg(all(windows, barstride_local_verify))]
    #[test]
    fn comparison_guards_versions_and_never_commits() -> Result<()> {
        use crate::studio::{
            song::{BuiltinInstrument, Change, Note},
            workbench::{Command, HOSTED_ENGINE_TEST},
        };
        let _engine = HOSTED_ENGINE_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let root = tempfile::tempdir_in(std::path::absolute(".barstride")?)?;
        let mut wb = Workbench::open(root.path().join("比较.json"), true)?;
        let clip = wb.dispatch(Command::CreateFirstClip(None))?.unwrap();
        // 固定采样的底鼓与军鼓可逐帧复测。
        wb.dispatch(Command::Edit(Change::SetTrackInstrument {
            track: wb.project.clip(clip).unwrap().0.id,
            builtin: BuiltinInstrument::DrumKit,
            preset: None,
        }))?;
        let mut note = Note {
            id: 0,
            pitch: 36,
            start: 240,
            length: 1440,
            velocity: 90,
        };
        note.id = wb
            .dispatch(Command::Edit(Change::InsertNote { clip, note }))?
            .unwrap();
        wb.propose(clip, note)?;
        let version = wb.candidate_version_id()?;
        let before = std::fs::read(&wb.path)?;
        let mut request = json!({
            "scope":{"basis":"project_bars","first_bar":1,"last_bar":1},
            "expected_revision":wb.project.revision,"expected_candidate":"stale",
            "outputs":["difference"],"render_budget":2,"loudness_match":true
        });
        assert!(compare(&wb, serde_json::from_value(request.clone())?).is_err());
        assert_eq!(wb.excerpt_render_stats().0, 0);
        request["expected_candidate"] = json!(version);
        request["expected_revision"] = json!(wb.project.revision - 1);
        assert!(compare(&wb, serde_json::from_value(request.clone())?).is_err());
        assert_eq!(wb.excerpt_render_stats().0, 0);
        request["expected_revision"] = json!(wb.project.revision);
        let result = compare(&wb, serde_json::from_value(request)?)?;
        assert_eq!(result["renders"], 2);
        assert_eq!(result["difference"]["reason"], "insufficient_repeat_budget");
        for key in [
            "original",
            "candidate",
            "matched_original",
            "matched_candidate",
        ] {
            assert!(std::path::Path::new(result["paths"][key].as_str().unwrap()).is_file());
        }
        wb.set_audition_range(0..wb.project.timing().end_tick())?;
        assert!(wb.audition_difference(DifferenceMode::Enhanced).unwrap_err().to_string().contains("30 秒"));
        // 进程间播放、暂停与切换由 verify_difference.py 通过正式 CLI 验证。
        let edited = wb.candidate_preview(wb.candidate.as_ref().unwrap())?;
        let render = |range: std::ops::Range<u32>| -> Result<Vec<u8>> {
            let (a, _) = verified_pcm(&wb.engine, root.path(), &wb.project, 0, range.clone())?;
            let (b, _) = verified_pcm(&wb.engine, root.path(), &edited, 0, range.clone())?;
            let (wav, _) = subtract(&a,&b,range.start as usize*25..a.len()/8,DifferenceMode::Enhanced)?;
            ensure(!wav.is_empty(), "声音相同")?;
            Ok(wav)
        };
        assert!(render(0..120).unwrap_err().to_string().contains("声音相同"));
        let first = render(351..1257)?;
        assert!(first.starts_with(b"RIFF"));
        assert_eq!(first, render(351..1257)?);
        assert_eq!(std::fs::read(&wb.path)?, before);
        assert_eq!(wb.candidate_version_id()?, version);
        Ok(())
    }
}
