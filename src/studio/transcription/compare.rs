//! 参考轨与 MIDI 渲染同窗复核。所有位置回到工程时钟，不依赖候选的创建工具。
use super::super::{
    analysis::{self, Levels},
    instrument,
    song::{MidiController, Mix, Song, TrackKind, TrackRole},
    workbench::{Excerpt, ExcerptSource},
};
use super::{DetectedNote, Workbench, pitch, tracking, windows};
use crate::project::{Result, ensure};
use rustfft::{FftPlanner, num_complex::Complex32};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashSet, ops::Range};

#[derive(Deserialize, JsonSchema)]
pub struct Compare {
    pub clip: u32,
    pub first_bar: u32,
    pub last_bar: u32,
    pub source: Option<ExcerptSource>,
    pub track: Option<u32>,
    pub expected_candidate: Option<String>,
    pub measure_tracks: Option<bool>,
    #[schemars(range(min = 1, max = 10))]
    pub render_budget: Option<u64>,
    pub recheck: Option<bool>,
}

const RATE: u32 = 48000;
const HOP: usize = 480;
const HISTORY: usize = 2;
const EDGES: [usize; 9] = [30, 130, 250, 500, 1000, 2000, 4000, 6500, 16000];

fn db(power: f64) -> f64 {
    10. * power.max(1e-14).log10()
}

fn rounded(x: f64) -> f64 {
    (x * 1000.).round() / 1000.
}

fn ratio(x: usize, y: usize) -> Option<f64> {
    (y > 0).then(|| rounded(x as f64 / y as f64))
}

pub(in crate::studio) fn correlation(a: &[f64], b: &[f64]) -> Option<f64> {
    let n = a.len() as f64;
    if n < 3. || a.len() != b.len() {
        return None;
    }
    let (ma, mb) = (a.iter().sum::<f64>() / n, b.iter().sum::<f64>() / n);
    let (mut xy, mut xx, mut yy) = (0., 0., 0.);
    for (x, y) in a.iter().zip(b) {
        xy += (x - ma) * (y - mb);
        xx += (x - ma).powi(2);
        yy += (y - mb).powi(2);
    }
    (xx > 1e-6 && yy > 1e-6).then(|| rounded(xy / (xx * yy).sqrt()))
}

// 仅复用同一工作台中已剥离处理链的参考窗口，不复用 MIDI、插件或正式导出的结果。
#[derive(Default)]
pub(in crate::studio) struct ReferenceWindows(std::cell::RefCell<std::collections::VecDeque<([u8; 32], std::rc::Rc<Sound>)>>);

impl ReferenceWindows {
    fn measure(&self, wb:&Workbench, song:&Song, e:&Excerpt) -> Result<(std::rc::Rc<Sound>,bool)> {
        use sha2::{Digest,Sha256};
        let track = &song.tracks[0];
        let clip = &track.audio_clips[0];
        let _inputs = wb.engine.render_inputs(song)?;
        // render_inputs 已锁定原件并逐一核对内容摘要。
        let digest = song.assets.iter().find_map(|a| a.audio_hash(&clip.file)).ok_or("缺少参考素材摘要")?;
        let key:[u8;32] = Sha256::digest(serde_json::to_vec(&(
            track, &digest, song.timing().micros_per_quarter, &song.timing_points,
            song.time_sig_num,song.time_sig_den,e.audio_start,e.start,e.end,
        ))?).into();
        if let Some((_,sound))=self.0.borrow().iter().find(|(id,_)|*id==key) {
            return Ok((sound.clone(),true));
        }
        ensure(wb.render_ceiling.get().is_none_or(|end| end.saturating_sub(wb.excerpt_render_stats().0) >= 2),
            "首次核对当前参考窗口至少需要两次渲染预算")?;
        let measured=std::rc::Rc::new(Sound::render(wb,song,e)?);
        let mut cache=self.0.borrow_mut();
        cache.push_front((key, measured.clone()));
        cache.truncate(8);
        Ok((measured,false))
    }
}

struct Sound {
    levels: Levels,
    notes: Vec<DetectedNote>,
    bands: Vec<[f64; 8]>,
    pan: Option<f64>,
    side_fraction: Option<f64>,
}

impl Sound {
    fn render(wb: &Workbench, song: &Song, e: &Excerpt) -> Result<Self> {
        let pcm = wb.render_measurement(e, song)?;
        let levels = analysis::measure(&pcm, e)?;
        let offset =
            |tick| (e.timing.frame(tick, RATE) - e.timing.frame(e.audio_start, RATE)) as usize;
        let (start, end) = (offset(e.start), offset(e.end));
        let data = pcm.pcm().get(..end * 8).ok_or("比较窗口采样帧不完整")?;
        let (mut mid, mut side) = (Vec::with_capacity(end), Vec::with_capacity(end));
        let (mut left, mut right, mut spread) = (0., 0., 0.);
        for (i, pair) in data.chunks_exact(8).enumerate() {
            let l = f32::from_le_bytes(pair[..4].try_into().unwrap());
            let r = f32::from_le_bytes(pair[4..].try_into().unwrap());
            mid.push(0.5 * l + 0.5 * r);
            side.push(0.5 * r - 0.5 * l);
            if i >= start {
                left += f64::from(l).powi(2);
                right += f64::from(r).powi(2);
                spread += 0.5 * (f64::from(r) - f64::from(l)).powi(2);
            }
        }
        let mut notes = windows::analyze(&mid, &side, RATE);
        tracking::resolve(&mut notes, &mid, &side, RATE, None)?;
        let notes = windows::crop(notes, start as f64 / RATE as f64, end as f64 / RATE as f64);
        // 左右声道相消时，侧声道的瞬态和频色仍应参与判断。
        let bands = spectrum(&mid, &side, start);
        let power = left + right;
        Ok(Self {
            levels,
            notes,
            bands,
            pan: (power > 1e-12).then(|| rounded((right - left) / power)),
            side_fraction: (power > 1e-12).then(|| rounded(spread / power)),
        })
    }

    fn meters(&self) -> Value {
        let m = &self.levels;
        json!({"lufs":m.integrated_lufs.map(rounded),"true_peak_dbtp":m.true_peak_dbtp.map(rounded),
            "clipped_samples":m.clipped_samples,"balance":self.pan,"side_power_fraction":self.side_fraction,
            "crest_db":m.true_peak_dbtp.zip(m.rms_dbfs).map(|(p,r)|rounded(p-r))})
    }
}

fn spectrum(mid: &[f32], side: &[f32], start: usize) -> Vec<[f64; 8]> {
    const N: usize = 2048;
    let fft = FftPlanner::new().plan_fft_forward(N);
    let mut scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
    let mut buf = vec![Complex32::default(); N];
    let win: Vec<_> = (0..N)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / N as f32).cos())
        .collect();
    let bins = EDGES.map(|hz| (hz * N).div_ceil(RATE as usize));
    // 前留两帧给小节首拍的起音检测。谱形、动态和声像只统计选中窗口。
    (start..mid.len() + HISTORY * HOP)
        .step_by(HOP)
        .map(|frame| {
            buf.fill(Complex32::default());
            let center = frame + HOP / 2;
            for i in center.saturating_sub(N / 2 + HISTORY * HOP)
                ..(center + N / 2 - HISTORY * HOP).min(mid.len())
            {
                let j = i + N / 2 + HISTORY * HOP - center;
                buf[j] = Complex32::new(mid[i], side[i]) * win[j];
            }
            fft.process_with_scratch(&mut buf, &mut scratch);
            std::array::from_fn(|i| {
                // 正负频率求和，消除复数打包的两路交叉项。
                (bins[i]..bins[i + 1])
                    .map(|k| f64::from(buf[k].norm_sqr() + buf[N - k].norm_sqr()))
                    .sum::<f64>()
                    / (N * N) as f64
            })
        })
        .collect()
}

// 相对本带峰值截断底噪。短滚奏按 30 ms 分辨，先取局部最大上升沿。
fn envelope(frames: &[[f64; 8]], band: Range<usize>) -> Vec<f64> {
    let mut v: Vec<_> = frames
        .iter()
        .map(|x| db(x[band.clone()].iter().sum()))
        .collect();
    let floor = v.iter().copied().fold(-63., f64::max) - 42.;
    for x in &mut v {
        *x = x.max(floor);
    }
    v
}

fn attacks(v: &[f64]) -> Vec<usize> {
    let mut result = Vec::new();
    let mut last = 0;
    let gate = v.iter().copied().fold(-58., f64::max) - 32.;
    for i in HISTORY..v.len().saturating_sub(1) {
        if i >= last
            && v[i] >= gate
            && v[i] - v[i - HISTORY] > 4.
            && v[i] - v[i - 1] > (v[i + 1] - v[i]).max(0.)
        {
            result.push(i - HISTORY);
            last = i + 3;
        }
    }
    result
}

fn transients(a: &[f64], b: &[f64]) -> Value {
    let (ra, rb) = (attacks(a), attacks(b));
    let (mut i, mut j, mut hit) = (0, 0, 0);
    let (mut missing, mut extra) = (Vec::new(), Vec::new());
    // 各峰至多配对一次，容差 30 ms，避免把同一个实击算成多个正确音。
    while i < ra.len() || j < rb.len() {
        if i < ra.len() && j < rb.len() && ra[i].abs_diff(rb[j]) <= 3 {
            hit += 1;
            i += 1;
            j += 1;
        } else if j == rb.len() || i < ra.len() && ra[i] < rb[j] {
            missing.push(ra[i] * 10);
            i += 1;
        } else {
            extra.push(rb[j] * 10);
            j += 1;
        }
    }
    missing.truncate(4);
    extra.truncate(4);
    json!({"reference":ra.len(),"actual":rb.len(),"matched":hit,
        "f1":ratio(2*hit,ra.len()+rb.len()),"envelope_r":correlation(&a[HISTORY..],&b[HISTORY..]),
        "missing_ms":missing,"extra_ms":extra})
}

fn profile(frames: &[[f64; 8]]) -> Option<[f64; 8]> {
    let powers: [f64; 8] = std::array::from_fn(|i| frames.iter().map(|f| f[i]).sum());
    let total = powers.iter().sum::<f64>();
    (total > 1e-12).then(|| powers.map(|p| db(p / total).max(-50.)))
}

fn voice(a: &[DetectedNote], b: &[DetectedNote], role: &str, span: Range<f64>) -> Value {
    let mut matched = 0;
    let mut active = 0;
    let mut absent = 0;
    let mut extra = 0;
    let mut examples = Vec::new();
    let mut t = span.start + 0.02;
    while t < span.end {
        let current = |notes: &[DetectedNote]| {
            notes
                .iter()
                .filter(|n| n.role == role && n.start_s <= t && n.end_s > t)
                .max_by(|x, y| x.confidence.total_cmp(&y.confidence))
                .map(|n| n.pitch)
        };
        let (x, y) = (current(a), current(b));
        if x.is_some() || y.is_some() {
            active += 1;
            if x == y {
                matched += 1;
            } else {
                absent += usize::from(y.is_none());
                extra += usize::from(x.is_none());
                if examples.len() < 3 && examples.last().is_none_or(|(_, u, v)| (x, y) != (*u, *v))
                {
                    examples.push((rounded(t), x, y));
                }
            }
        }
        t += 0.04;
    }
    json!({"pitch_agreement":ratio(matched,active),"active_frames":active,"missing_frames":absent,
        "extra_frames":extra,"wrong_frames":active-matched-absent-extra,"examples":examples})
}

// 末 150 ms 相对于同窗平均能量的变化。静音、短窗和接近噪声底的两端不作判断。
fn tail_delta(x: &[[f64; 8]], y: &[[f64; 8]]) -> Option<f64> {
    let level = |frames: &[[f64; 8]]| db(beat_power(frames).iter().sum());
    if x.len() < 30 || y.len() < 30 { return None; }
    let (a, b) = (level(x), level(y));
    let end_a = level(&x[x.len()-15..]);
    let end_b = level(&y[y.len()-15..]);
    (a.min(b) > -90. && end_a.max(end_b) > -90.)
        .then(|| rounded((end_b - b) - (end_a - a)))
}

fn assess(a: &Sound, b: &Sound, span: Range<f64>) -> Value {
    let index = |s: f64| ((s * 100.).ceil() as usize).min(a.bands.len() - HISTORY);
    let range = index(span.start)..index(span.end);
    let context = range.start..range.end + HISTORY;
    let x = &a.bands[context.clone()][HISTORY..];
    let y = &b.bands[context.clone()][HISTORY..];
    let mut result = json!({"lead":voice(&a.notes,&b.notes,"lead",span.clone()),
        "bass":voice(&a.notes,&b.notes,"bass",span),
        "tail_delta_db":tail_delta(x,y),
        "dynamics_r":correlation(&envelope(x,0..8),&envelope(y,0..8))});
    for (key, band) in [("low", 0..1), ("mid", 1..6), ("high", 7..8)] {
        result[key] = transients(
            &envelope(&a.bands[context.clone()], band.clone()),
            &envelope(&b.bands[context.clone()], band),
        );
    }
    if let (Some(u), Some(v)) = (profile(x), profile(y)) {
        let deltas: [f64; 8] = std::array::from_fn(|i| rounded(v[i] - u[i]));
        result["timbre"] = json!({"shape_mae_db":rounded(deltas.iter().map(|x|x.abs()).sum::<f64>()/8.),
            "band_delta_db":deltas});
    }
    result
}

fn advice(data: &Value) -> Vec<&'static str> {
    let mut todo = Vec::new();
    if data["tail_delta_db"].as_f64().is_some_and(|db| db.abs() >= 4.) {
        todo.push("复听窗口末尾的延音、停顿与下一拍起音，不要直接据此改变音长");
    }
    for (key, text) in [
        ("lead", "分离主奏，核对争议音的八度、音长和跨拍重触发"),
        ("bass", "复听低音分轨，检查漏小节及底鼓谐波串入"),
    ] {
        if data[key]["pitch_agreement"]
            .as_f64()
            .is_some_and(|v| v < 0.8)
        {
            todo.push(text);
        }
    }
    for (key, text) in [
        ("low", "比对低频重音与低音织体，核对切分和底鼓落点"),
        ("mid", "核对反拍、军鼓与中频拨弦重击"),
        ("high", "复听高频滚奏、镲片开合与强弱变化"),
    ] {
        if data[key]["f1"].as_f64().is_some_and(|v| v < 0.55)
            || data[key]["envelope_r"].as_f64().is_some_and(|v| v < 0.3)
        {
            todo.push(text);
        }
    }
    if data["timbre"]["shape_mae_db"]
        .as_f64()
        .is_some_and(|v| v > 3.)
    {
        todo.push("对主要声部分轨做 match_timbre，固定音符复听音色与电平");
    }
    todo
}

// 同音加层常用于配器。只提示复听，不自动判为多余音符。
fn paired_onsets(a: &[(u32, u64)], b: &[(u32, u64)], offset: i32) -> usize {
    let (mut i, mut j, mut hits) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        let left = (a[i].0 as i32 + offset, a[i].1);
        let right = (b[j].0 as i32, b[j].1);
        if left.0 == right.0 && left.1.abs_diff(right.1) <= 12000 {
            hits += 1;
            i += 1;
            j += 1;
        } else if left < right {
            i += 1;
        } else {
            j += 1;
        }
    }
    hits
}

// 两版各自按整窗平均功率归一，保留强拍相对前后段落的变化。
fn beat_power(bands: &[[f64; 8]]) -> [f64; 3] {
    let mut power = [0.; 3];
    for x in bands {
        power[0] += x[0];
        power[1] += x[1..6].iter().sum::<f64>();
        power[2] += x[6] + x[7];
    }
    power.map(|v| v / bands.len().max(1) as f64)
}

fn accent_gap(a: [f64; 3], b: [f64; 3], base: [f64; 2]) -> Option<Value> {
    let level = db(a.iter().sum()) - base[0];
    if base[0] < -90. || level < -4. {
        return None;
    }
    let delta = |x: f64, y: f64| rounded(db(y) - base[1] - db(x) + base[0]);
    let total = delta(a.iter().sum(), b.iter().sum());
    let band = |i: usize| (db(a[i]) - base[0] >= -32.).then(|| delta(a[i], b[i]));
    let (low, high) = (band(0), band(2));
    (total < -3. || low.is_some_and(|v| v < -6.) || high.is_some_and(|v| v < -8.))
        .then(|| json!({"level_db":total,"low_db":low,"mid_db":band(1),"high_db":high}))
}

// 同一拍总能量接近时，仍要区分瞬态、鼓身与延续。只比较节拍前 180 ms。
fn impact_gap(x: &[[f64; 8]], y: &[[f64; 8]], base: [f64; 2]) -> Option<Value> {
    if x.len() < 18 || y.len() < 18 || base.iter().any(|v| *v < -90.) {
        return None;
    }
    let shape = |s: &[[f64; 8]], level: f64| {
        let peak = (0..12)
            .max_by(|&i, &j| s[i][0].total_cmp(&s[j][0]))
            .unwrap();
        let levels = [0..4, 4..10, 10..18].map(|r| db(beat_power(&s[r])[0]) - level);
        (peak as i32 * 10 + 5, levels)
    };
    let (a, u) = shape(x, base[0]);
    let (b, v) = shape(y, base[1]);
    if u[0].max(u[1]) < -12. || u[2] < -20. {
        return None;
    }
    let delta: [f64; 3] = std::array::from_fn(|i| rounded(v[i] - u[i]));
    if delta[1] > -3. && delta[2] > -3. && (delta[2] - delta[0]).abs() < 5. {
        return None;
    }
    let advice = if delta[2] - delta[0] < -4. {
        "尾部相对起音偏弱，检查低频下扫和衰减，避免只增大起音"
    } else if delta[2] - delta[0] > 4. {
        "低频尾部相对起音偏强，分开检查低音与底鼓的起音"
    } else {
        "低频鼓身或延续偏弱，独听低音与鼓组并检查相位"
    };
    Some(
        json!({"peak_ms":[a,b],"attack_db":delta[0],"body_db":delta[1],"tail_db":delta[2],"review":advice}),
    )
}

fn voices(
    wb: &Workbench,
    song: &Song,
    e: &Excerpt,
    q: &Compare,
    a: &Sound,
    b: &Sound,
) -> Result<Vec<Value>> {
    let routing = song.routing();
    let mut report = Vec::new();
    let base = e.timing.seconds(e.start);
    let mut active = Vec::new();
    let mut parts: Vec<(usize, u32, Vec<(u32, u64)>)> = Vec::new();
    for track in song
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Midi && q.track.is_none_or(|id| t.id == id))
    {
        let playing = routing.outputs.contains(&track.id)
            || routing.sends.iter().any(|(id, _)| *id == track.id);
        let drums = track.builtin_instrument.is_drum_kit() || track.role == Some(TrackRole::Drums);
        let mut line = Vec::new();
        let mut count = 0;
        let mut cc64 = 0;
        let mut short = 0;
        let mut unsupported = 0;
        let mut examples = vec![];
        for clip in &track.clips {
            let pattern = song.pattern(clip);
            if clip.start >= e.end || clip.start + pattern.length <= e.start {
                continue;
            }
            cc64 += pattern
                .midi_controls
                .iter()
                .filter(|p| {
                    p.controller == MidiController::Cc(64)
                        && (e.start..e.end).contains(&(clip.start + p.tick))
                })
                .count();
            for note in &pattern.notes {
                let tick = clip.start + note.start;
                if !(e.start..e.end).contains(&tick) {
                    continue;
                }
                count += 1;
                let t = e.timing.seconds(tick);
                if playing && !drums {
                    line.push((note.pitch, (t * 1e6).round() as u64));
                }
                if e.timing.seconds(tick + note.length) - t < 0.1 {
                    short += 1;
                }
                if !drums
                    && !a.notes.iter().any(|n| {
                        n.role != "drums"
                            && n.pitch == note.pitch
                            && n.start_s <= t - base + 0.055
                            && n.end_s > t - base - 0.055
                    })
                {
                    unsupported += 1;
                    if examples.len() < 3 {
                        examples.push(
                            json!({"clip":clip.id,"note":note.id,"tick":tick,"pitch":note.pitch}),
                        );
                    }
                }
            }
        }
        let mut row = json!({"track":track.id,"role":track.role,"drums":drums,
            "profile":instrument::track_profile(track).map(|p|p.id),"routed":playing,
            "onsets":count,"short_fraction":ratio(short,count),"cc64_points":cc64});
        if !drums {
            row["unsupported"] = json!(unsupported);
            row["check_notes"] = json!(examples);
        }
        if playing && count > 0 {
            active.push((report.len(), track.id));
        }
        if line.len() >= 8 {
            line.sort_unstable();
            for (prev, other, earlier) in &parts {
                for delta in [0, 12, -12] {
                    let hits = paired_onsets(&line, earlier, delta);
                    if hits < 8 || hits * 10 < line.len().min(earlier.len()) * 7 {
                        continue;
                    }
                    let key = if delta == 0 {
                        "unison_layers"
                    } else {
                        "octave_layers"
                    };
                    for (entry, id, total, offset) in [
                        (&mut row, *other, line.len(), delta),
                        (&mut report[*prev], track.id, earlier.len(), -delta),
                    ] {
                        if !entry[key].is_array() {
                            entry[key] = json!([]);
                        }
                        let mut layer =
                            json!({"track":id,"matched":hits,"fraction":ratio(hits,total)});
                        if offset != 0 {
                            layer["semitones"] = json!(offset);
                        }
                        entry[key].as_array_mut().unwrap().push(layer);
                    }
                }
            }
            parts.push((report.len(), track.id, line));
        }
        report.push(row);
    }
    if q.measure_tracks != Some(false) && q.track.is_none() && (2..=8).contains(&active.len()) {
        for (idx, id) in active {
            if wb.render_ceiling.get().is_some_and(|limit| wb.excerpt_render_stats().0 >= limit) {
                report[idx]["skipped"] = json!("render_budget_exhausted");
                continue;
            }
            let mut isolated = song.clone();
            Workbench::isolate_tracks(&mut isolated, &HashSet::from([id]));
            let levels = analysis::measure(&wb.render_measurement(e, &isolated)?, e)?;
            let row = &mut report[idx];
            let lufs = levels.integrated_lufs;
            row["solo_lufs"] = json!(lufs.map(rounded));
            if let Some((voice, mix)) = lufs.zip(b.levels.integrated_lufs) {
                row["relative_lu"] = json!(rounded(voice - mix));
                if row["drums"] == true && voice < mix - 12. {
                    row["review"] =
                        json!("鼓组相对混音较弱，先核对音色与实际电平，再决定是否提高增益");
                } else if voice > mix - 2.
                    && row["short_fraction"].as_f64().is_some_and(|n| n > 0.5)
                {
                    row["review"] = json!("密集短音轨接近总混响度，检查持续声部被拆碎或打击声串入");
                }
            } else if lufs.is_none() {
                row["review"] = json!("有起音但无有效响度，检查音源、路由和发送");
            }
        }
    }
    Ok(report)
}

pub(crate) fn run(wb: &Workbench, q: Compare) -> Result<Value> {
    compare(wb, q, None)
}

pub(crate) fn staged(wb: &Workbench, q: Compare, song: &Song) -> Result<Value> {
    compare(wb, q, Some(song))
}

pub(crate) fn aligned(
    wb: &Workbench,
    q: &Compare,
    draft: Option<&Song>,
) -> Result<(Song, Excerpt, Option<String>)> {
    let original = &wb.project;
    let source = q
        .source
        .unwrap_or(if draft.is_some() || wb.candidate.is_some() {
            ExcerptSource::Candidate
        } else {
            ExcerptSource::Original
        });
    let version = if source == ExcerptSource::Candidate && draft.is_none() {
        wb.candidate_version_id()?
    } else {
        None
    };
    ensure(
        q.expected_candidate.is_none() || q.expected_candidate == version,
        "候选版本已变化，请重新读取候选",
    )?;
    let mix = match (source, draft) {
        (ExcerptSource::Original, _) => original.clone(),
        (ExcerptSource::Candidate, Some(song)) => song.clone(),
        (ExcerptSource::Candidate, None) => {
            let candidate = wb.candidate.as_ref().filter(|c| c.groups.iter().any(|g| g.enabled))
                .ok_or("没有已启用的候选")?;
            wb.check_candidate_sources(candidate)?;
            wb.candidate_preview(candidate)?
        }
    };
    let timing = original.timing();
    ensure(timing == mix.timing(), "候选时间图已变化，请先对齐参考音频")?;
    let (_, item) = original
        .audio_clip(q.clip)
        .ok_or("请选择正式工程中的参考音频片段")?;
    ensure(
        q.first_bar > 0 && q.first_bar <= q.last_bar && q.last_bar <= timing.last_bar(),
        "请指定有效的工程小节范围",
    )?;
    let range = timing.bars(q.first_bar, q.last_bar);
    let start = range.start.max(item.start);
    let end = range
        .end
        .min(item.start.saturating_add(item.length(&timing) as u32));
    ensure(
        start < end && timing.seconds(end) - timing.seconds(start) >= 0.1,
        "参考片段与指定范围重合不足 100 毫秒",
    )?;
    let first = timing.bar_at(start);
    let audio_start = timing.before_bar(first.saturating_sub(1));
    ensure(
        timing.seconds(end) - timing.seconds(audio_start) <= 30.,
        "音频复核含一小节预卷最多 30 秒，请按小节分段比较",
    )?;
    let e = Excerpt {
        clip: 0,
        revision: original.revision,
        source,
        start,
        end,
        audio_start,
        timing,
    };
    Ok((mix, e, version))
}

pub(crate) fn dry_track(reference: &mut Song, track: u32) {
    reference.tracks.retain(|t| t.id == track);
    reference.master_db = 0;
    reference.master_effects.clear();
    reference.master_parameters.clear();
    reference.master_automation.clear();
    reference.master_mix_automation.clear();
    let dry = &mut reference.tracks[0];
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
}

pub(crate) fn clip_time(e: &Excerpt, item: &super::AudioClip, tick: u32) -> f64 {
    let t = e.timing.seconds(tick)
        - item.clock_start(&e.timing) as f64
            / e.timing.frame_units() as f64
            / item.sample_rate as f64;
    let frame = (t * item.sample_rate as f64)
        .round()
        .clamp(0., item.frames as f64);
    frame / item.sample_rate as f64
}

fn compare(wb: &Workbench, q: Compare, draft: Option<&Song>) -> Result<Value> {
    let budget = q.render_budget.unwrap_or(10);
    ensure((1..=10).contains(&budget), "核对渲染预算为 1–10 次")?;
    let prior = wb.render_ceiling.get();
    let count = wb.excerpt_render_stats().0;
    let end = count.saturating_add(budget).min(prior.unwrap_or(u64::MAX));
    wb.render_ceiling.set(Some(end));
    let result = compare_window(wb,q,draft);
    wb.render_ceiling.set(prior);
    let mut result=result?;
    let done=wb.excerpt_render_stats().0;
    result["render_budget"]=json!({"limit":end.saturating_sub(count),"used":done-count,"exhausted":done>=end});
    Ok(result)
}

fn compare_window(wb: &Workbench, q: Compare, draft: Option<&Song>) -> Result<Value> {
    let original = &wb.project;
    let (mut mix, e, version) = aligned(wb, &q, draft)?;
    let (source, start, end) = (e.source, e.start, e.end);
    let (first, last) = (e.timing.bar_at(start), e.timing.bar_at(end - 1));
    let (reference_track, item) = original.audio_clip(q.clip).ok_or("未找到参考片段")?;
    // 参考仅留指定片段，保留片段自身编辑。另一侧完全剔除音频轨，包括发送和侧链。
    let mut reference = original.clone();
    dry_track(&mut reference, reference_track.id);
    reference.tracks[0].audio_clips.retain(|x| x.id == q.clip);
    let excluded: Vec<_> = mix
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Audio)
        .map(|t| t.id)
        .collect();
    mix.tracks.retain(|t| t.kind != TrackKind::Audio);
    for &id in &excluded {
        mix.disconnect_source(id);
    }
    ensure(
        mix.tracks
            .iter()
            .any(|t| t.kind == TrackKind::Midi && q.track.is_none_or(|id| t.id == id)),
        "比较目标须包含 MIDI 轨",
    )?;
    if let Some(id) = q.track {
        Workbench::isolate_tracks(&mut mix, &HashSet::from([id]));
    }
    let (cached, reference_reused) = wb.reference_windows.measure(wb,&reference,&e)?;
    let a = cached.as_ref();
    let b = Sound::render(wb, &mix, &e)?;
    let base = e.timing.seconds(start);
    let mut summary = assess(a, &b, 0.0..e.timing.seconds(end) - base);
    summary["reference"] = a.meters();
    summary["actual"] = b.meters();
    let mut bars = Vec::new();
    let mut repairs = Vec::new();
    let mut known = 0;
    let mut matched = 0;
    let unchanged =
        item.stretch_ticks.is_none() && item.loop_ticks.is_none() && item.semitones == 0;
    let clip_time = |tick| clip_time(&e, item, tick);
    // 从实际底鼓起音取样，涵盖切分。八度低音和整拍的持续音不作为触发器。
    let routing = mix.routing();
    let mut kicks = Vec::new();
    for track in &mix.tracks {
        if !(track.builtin_instrument.is_drum_kit() || track.role == Some(TrackRole::Drums))
            || !routing.outputs.contains(&track.id)
                && !routing.sends.iter().any(|(id, _)| *id == track.id)
        {
            continue;
        }
        for clip in &track.clips {
            for note in &mix.pattern(clip).notes {
                let tick = clip.start + note.start;
                if note.pitch == 36 && (start..end).contains(&tick) {
                    kicks.push(tick);
                }
            }
        }
    }
    kicks.sort_unstable();
    kicks.dedup_by(|a, b| e.timing.seconds(*a) - e.timing.seconds(*b) < 0.012);
    let powers = [a, &b].map(|s| db(beat_power(&s.bands[HISTORY..]).iter().sum()));
    for bar in first..=last {
        let limits = e.timing.bars(bar, bar);
        let (left, right) = (limits.start.max(start), limits.end.min(end));
        let (lo, hi) = (
            e.timing.seconds(left) - base,
            e.timing.seconds(right) - base,
        );
        let report = assess(&a, &b, lo..hi);
        let mut todo = advice(&report);
        let mut accents = Vec::new();
        let mut impacts = Vec::new();
        for (i, &tick) in kicks
            .iter()
            .enumerate()
            .filter(|(_, t)| (left..right).contains(*t))
        {
            let at = e.timing.seconds(tick) - base;
            let next = kicks.get(i + 1).copied().unwrap_or(end);
            if e.timing.seconds(next) - e.timing.seconds(tick) < 0.18 {
                continue;
            }
            let first = HISTORY + (at * 100.).round() as usize;
            let range = first..(first + 18).min(a.bands.len()).min(b.bands.len());
            if let Some(mut gap) = impact_gap(&a.bands[range.clone()], &b.bands[range], powers) {
                gap["tick"] = json!(tick);
                gap["at_s"] = json!(rounded(at));
                impacts.push(gap);
            }
        }
        let beat = e.timing.beat_ticks_at(limits.start);
        for tick in limits.clone().step_by(beat as usize) {
            if tick < left || tick + beat > right {
                continue;
            }
            let index = |t| HISTORY + ((e.timing.seconds(t) - base) * 100.).round() as usize;
            let range = index(tick)..index(tick + beat).min(a.bands.len()).min(b.bands.len());
            if range.is_empty() {
                continue;
            }
            if let Some(mut gap) = accent_gap(
                beat_power(&a.bands[range.clone()]),
                beat_power(&b.bands[range]),
                powers,
            ) {
                gap["tick"] = json!(tick);
                gap["at_s"] = json!(rounded(e.timing.seconds(tick) - base));
                accents.push(gap);
            }
        }
        if !accents.is_empty() {
            todo.push("复听此拍的音头、延音与编配层次，先排查电平，勿直接补音");
        }
        if !impacts.is_empty() {
            todo.push("低频包络失配，按 impact_gaps 逐拍核对起音与延续");
        }
        let mut harmony = Vec::new();
        let mut chord_changed = false;
        let mid = limits.start + (limits.end - limits.start) / 2;
        for (l, r) in [(left, right.min(mid)), (left.max(mid), right)] {
            if r <= l {
                continue;
            }
            let (t0, t1) = (e.timing.seconds(l) - base, e.timing.seconds(r) - base);
            let chord = |s: &Sound| pitch::chord_at(&s.notes, t0, t1, t1 - t0);
            let (u, v) = (chord(a), chord(&b));
            let uncertain = u["ambiguous"] == true || v["ambiguous"] == true;
            if !uncertain {
                known += 1;
                matched += usize::from(u["chord"] == v["chord"]);
            }
            chord_changed |= u["chord"] != v["chord"] && u["chord"] != "N";
            harmony.push(
                json!({"tick":l,"reference":u["chord"],"actual":v["chord"],"uncertain":uncertain}),
            );
        }
        if chord_changed {
            todo.push("分开核对和弦边界、三音和转位低音");
        }
        let quiet = |s: &Sound| {
            s.bands
                .iter()
                .skip((lo * 100.).ceil() as usize + HISTORY)
                .take((hi * 100.).ceil() as usize - (lo * 100.).ceil() as usize)
                .all(|xs| xs.iter().sum::<f64>() < 1e-10)
        };
        match (quiet(&a), quiet(&b)) {
            (true, false) => todo.push("参考近静音，检查多余音符和尾音"),
            (false, true) => todo.push("目标近静音，检查漏段、静音和音源"),
            _ => {}
        }
        if !todo.is_empty() {
            repairs.push(json!({"bar":bar,"ticks":[left,right],"actions":todo,
                "recheck":unchanged.then(||json!({"clip":q.clip,"start_s":clip_time(left),"end_s":clip_time(right),"prompt":"逐音扒谱，复查声部、音色和鼓点"}))}));
        }
        bars.push(json!({"bar":bar,"accent_gaps":accents,"impact_gaps":impacts,"harmony":harmony,"lead":report["lead"]["pitch_agreement"],
            "bass":report["bass"]["pitch_agreement"],"shape_mae_db":report["timbre"]["shape_mae_db"],"tail_delta_db":report["tail_delta_db"],
            "onset_f1":[report["low"]["f1"],report["mid"]["f1"],report["high"]["f1"]]}));
    }
    summary["harmony"] = json!({"unambiguous":known,"agreement":ratio(matched,known)});
    let voices = voices(wb, &mix, &e, &q, &a, &b)?;
    // 另读未经效果和主输出处理的原始窗口，保留上下文重新分声部。只给证据，修改仍走候选。
    let mut local = Value::Null;
    if unchanged && q.recheck.unwrap_or(true) {
        if let Some(worst) = repairs
            .iter()
            .filter(|w| {
                w["recheck"]["end_s"].as_f64().unwrap_or(0.)
                    > w["recheck"]["start_s"].as_f64().unwrap_or(0.)
            })
            .max_by_key(|w| w["actions"].as_array().map_or(0, Vec::len))
        {
            let mut args = worst["recheck"].clone();
            args["focus"] = json!("notes");
            args["limit"] = json!(24);
            let request: super::Query = serde_json::from_value(args.clone())?;
            local = match request.analyze(wb, original, "enhanced", false) {
                Ok(mut fresh) => {
                    if let Some(notes) = fresh["notes"].as_array_mut() {
                        for note in notes {
                            if let Some(m) = note.as_object_mut() {
                                m.remove("evidence");
                            }
                        }
                    }
                    json!({"bar":worst["bar"],"query":args,"source":fresh["source"],"algorithm":fresh["algorithm"],
                        "notes":fresh["notes"],"next_offset":fresh["next_offset"],"roles":fresh["roles"],"chords":fresh["chords"]})
                }
                Err(error) => json!({"bar":worst["bar"],"issue":error.to_string()}),
            };
        }
    }
    let mut retest = json!({"clip":q.clip,"first_bar":q.first_bar,"last_bar":q.last_bar,
        "track":q.track,"measure_tracks":q.measure_tracks,"render_budget":q.render_budget,"recheck":q.recheck});
    retest.as_object_mut().unwrap().retain(|_, v| !v.is_null());
    Ok(
        json!({"algorithm":"score-audio-v1","revision":e.revision,"candidate_version":version,
        "clip":q.clip,"source":source,"staged":source==ExcerptSource::Candidate && draft.is_some(),
        "track":q.track,"excluded_audio_tracks":excluded,"reference_reused":reference_reused,
        "start":start,"end":end,"band_edges_hz":EDGES,"summary":summary,"bars":bars,
        "voices":voices,"repair_windows":repairs,"local_recheck":local,
        "retest":retest,
        "limitations":["tail_delta_db 为末 150 ms 相对同窗平均能量的偏差，正值代表目标较强，可能含新起音，不能单独推断松键。","impact_gaps 按鼓轨 MIDI 36 的实际起音对比 30–130 Hz 的 0–40、40–100、100–180 ms 相对电平。peak_ms 为前 120 ms 参考与目标的低频峰位。混音含低音，不能据此认定鼓件。","accent_gaps 按整窗能量对齐，列出参考较强但目标偏弱的拍。at_s 为窗内秒，low/mid/high 为 30–130、130–4000、4000–16000 Hz 的相对差值，单位 dB。","unison_layers 同音，octave_layers 相差八度，semitones 是另一轨相对本轨的半音数。均为非鼓轨、起音相差不超过 12ms 的一对一重叠。疑似叠层先逐轨独听，保留有原音依据的加层。","旋律与低音按两版听觉检测每40毫秒比较，examples 为[窗内秒,参考音高,目标音高]。混音检测可能串声，不能充当真值。",
        "起音按低、中、高频能量突增配对，容差30毫秒，missing_ms 与 extra_ms 为窗内位置。频带不唯一对应鼓件。",
        "音色为归一化频谱形状偏差，动态为能量包络相关。unsupported 为缺少参考同音证据的 MIDI 起音，删除前须复听。",
        "独奏响度仅在同时有起音的2–8条可路由 MIDI 轨上默认测量。人工核对和弦歧义、音色和演奏法。"]}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_energy_can_hide_a_short_kick() {
        let mut x = vec![[0.; 8]; 20];
        for frame in &mut x {
            frame[0] = 0.1;
        }
        let mut y = x.clone();
        for frame in &mut y[..4] {
            frame[0] = 0.28;
        }
        for frame in &mut y[10..18] {
            frame[0] = 0.01;
        }
        assert!(impact_gap(&x, &x, [-10., -10.]).is_none());
        assert!(impact_gap(&x[..17], &y, [-10., -10.]).is_none());
        assert!(accent_gap(beat_power(&x), beat_power(&y), [-10., -10.]).is_none());
        assert_eq!(impact_gap(&x, &y, [-10., -10.]).unwrap()["tail_db"], -10.);
    }

    #[test]
    fn end_energy_is_relative_to_the_window() {
        let x = [[0.1; 8]; 40];
        let mut y = [[0.02; 8]; 40];
        assert_eq!(tail_delta(&x, &y), Some(0.));
        y[25..].fill([0.001; 8]);
        assert!(tail_delta(&x, &y).unwrap() < -6.);
        assert!(tail_delta(&x, &y[..15]).is_none());
    }

    #[test]
    fn gain_alone_is_not_a_missing_accent() {
        let a = [0.1, 0.2, 0.01];
        let base = [db(0.3), db(0.003)];
        assert!(accent_gap(a, a.map(|x| x * 0.01), base).is_none());
        let gap = accent_gap(a, [0.001, 0.002, 0.000001], base).unwrap();
        assert_eq!(gap["high_db"], -20.);
        assert_eq!(gap["low_db"], 0.);
        assert!(accent_gap([0.; 3], [0.; 3], base).is_none());
    }

    #[test]
    fn doubled_notes_are_one_to_one_and_pitch_specific() {
        assert_eq!(paired_onsets(&[(60, 0), (60, 10)], &[(72, 5)], 12), 1);
        assert_eq!(paired_onsets(&[(72, 0)], &[(60, 0)], -12), 1);
        assert_eq!(
            paired_onsets(
                &[(60, 0), (60, 10000), (62, 30000)],
                &[(60, 10000), (61, 30000)],
                0
            ),
            1
        );
        assert_eq!(
            paired_onsets(&[(60, 0), (62, 50000)], &[(60, 12000), (62, 62001)], 0),
            1
        );
    }

    #[test]
    fn silence_unavailable_hits_matched_once() {
        let empty = vec![-100.; 20];
        let mut a = empty.clone();
        a[4] = -20.;
        a[9] = -20.;
        let mut b = empty.clone();
        b[6] = -20.;
        let both = transients(&a, &b);
        assert_eq!(both["reference"], 2);
        assert_eq!(both["matched"], 1);
        assert_eq!(both["missing_ms"], json!([70]));
        let mut downbeat = empty.clone();
        downbeat[HISTORY] = -12.;
        assert_eq!(attacks(&downbeat), vec![0]);
        assert!(transients(&empty, &empty)["f1"].is_null());
        assert!(correlation(&empty, &a).is_none());
        assert_eq!(correlation(&a, &a), Some(1.));
    }

    #[test]
    fn anti_phase_and_gain_preserve_spectral_shape() {
        let tone: Vec<_> = (0..4800)
            .map(|i| (i as f32 * std::f32::consts::TAU * 880. / 48000.).sin())
            .collect();
        let quiet: Vec<_> = tone.iter().map(|x| x * 0.125).collect();
        let silent = vec![0.; tone.len()];
        let a = profile(&spectrum(&tone, &silent, 0)).unwrap();
        let b = profile(&spectrum(&silent, &quiet, 0)).unwrap();
        assert!(a[3] > -1.);
        assert!(a.into_iter().zip(b).all(|(x, y)| (x - y).abs() < 0.01));
        assert!(profile(&spectrum(&silent, &silent, 0)).is_none());
    }
}
