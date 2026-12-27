//! 按整曲起音的间隙组织短窗。段号只对当前分析有效，引用音符仍使用整曲序号。
use super::*;
use crate::studio::music::{MAJOR, MINOR, PITCHES};

fn key(weights: &[f64; 12]) -> Option<String> {
    let total: f64 = weights.iter().sum();
    if weights.iter().filter(|&&w| w > total * 0.02).count() < 4 {
        return None;
    }
    let mut keys = Vec::new();
    for root in 0..12 {
        for (name, scale) in [("major", MAJOR), ("minor", MINOR)] {
            let sum: f64 = scale
                .iter()
                .map(|&n| weights[(root + n as usize) % 12])
                .sum();
            let score = (sum + weights[root] * 0.4 + weights[(root + 7) % 12] * 0.15) / total;
            keys.push((score, root, name));
        }
    }
    keys.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (score, root, mode) = keys[0];
    (score > 0.83 && score - keys[1].0 > 0.015).then(|| format!("{} {mode}", PITCHES[root]))
}

fn frame(n: &DetectedNote, sr: u64) -> u64 {
    (n.start_s * sr as f64).round() as u64
}

// 每段最多 16 秒。优先选靠近 12 秒的休止，保证半开窗连续并避免产生极短尾段。
fn cut(notes: &[DetectedNote], start: u64, end: u64, sr: u64) -> u64 {
    if end - start <= 16 * sr {
        return end;
    }
    let target = start + 12 * sr;
    let mut best = (0., target);
    let mut last = start;
    for note in notes {
        let at = frame(note, sr);
        if at > start + 16 * sr {
            break;
        }
        if at >= start + 8 * sr && end - at >= 4 * sr {
            let score =
                at.saturating_sub(last).min(2 * sr) as f64 - at.abs_diff(target) as f64 * 0.2;
            if score > best.0 {
                best = (score, at);
            }
        }
        last = last.max((note.end_s * sr as f64).round() as u64);
    }
    best.1
}

fn layout(notes: &[DetectedNote], sr: u64, end: u64) -> Vec<Value> {
    let (mut start, mut index) = (0, 0);
    let mut segments = vec![];
    let mut patterns: Vec<([f64; 48], usize, u64)> = vec![];
    let mut total = [0.; 12];
    while start < end {
        let stop = cut(&notes[index..], start, end, sr);
        let next = index + notes[index..].partition_point(|n| frame(n, sr) < stop);
        let part = &notes[index..next];
        let mut roles = BTreeMap::new();
        let mut instruments = BTreeMap::new();
        let mut chroma = [0.; 12];
        let mut shape = [0.; 48];
        let mut risks = 0;
        let mut pitched = 0;
        for n in part {
            *roles.entry(n.role.as_str()).or_insert(0usize) += 1;
            *instruments.entry(n.instrument.as_str()).or_insert(0usize) += 1;
            if n.confidence < 0.6
                || n.evidence["alternative_voice"].is_number()
                || n.evidence["drum_overlap"] == true
            {
                risks += 1;
            }
            if n.role == "drums" {
                continue;
            }
            pitched += 1;
            let pc = n.pitch as usize % 12;
            let weight = (n.end_s - n.start_s).clamp(0.05, 2.) * f64::from(n.confidence);
            chroma[pc] += weight;
            total[pc] += weight;
            let quarter = ((frame(n, sr) - start) * 4 / (stop - start)) as usize;
            shape[quarter * 12 + pc] += weight;
        }
        let norm = shape.iter().map(|v| v * v).sum::<f64>().sqrt();
        if norm > 0. {
            for v in &mut shape {
                *v /= norm;
            }
        }
        let repeated = patterns
            .iter()
            .enumerate()
            .filter(|(_, (_, count, len))| {
                pitched >= 6
                    && *count >= 6
                    && len.abs_diff(stop - start) * 5 <= stop - start
                    && count.abs_diff(pitched) * 3 <= pitched
            })
            .filter_map(|(i, (other, _, _))| {
                let similarity = other.iter().zip(shape).map(|(a, b)| a * b).sum::<f64>();
                (similarity >= 0.90).then_some((i, similarity))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1));
        let mut check = vec![];
        if pitched > 0 {
            check.push("mix");
        }
        if roles.contains_key("drums") {
            check.push("drums");
        }
        if risks > 0 && roles.contains_key("bass") {
            check.push("bass");
        } else if risks > 0 && instruments.contains_key("piano") {
            check.push("piano");
        }
        segments.push(json!({"segment":segments.len(),"region_frames":[start,stop],
            "start_s":start as f64/sr as f64,"end_s":stop as f64/sr as f64,"index_range":[index,next],
            "roles":roles,"instruments":instruments,"risks":risks,"key":key(&chroma),
            "repeat_of":repeated.map(|p|p.0),"similarity":repeated.map(|p|p.1),"suggested_checks":check}));
        patterns.push((shape, pitched, stop - start));
        start = stop;
        index = next;
    }
    let overall = key(&total);
    for row in &mut segments {
        row["overall_key"] = json!(overall);
    }
    segments
}

fn checksum(id: &str, body: &[u8]) -> [u8; 32] {
    Sha256::new()
        .chain_update(id)
        .chain_update(body)
        .finalize()
        .into()
}

fn cached<T: serde::de::DeserializeOwned>(folder: &Path, id: &str) -> Option<T> {
    let data = std::fs::read(folder.join(format!("{id}.sections"))).ok()?;
    let (sum, body) = data.split_at_checked(32)?;
    if checksum(id, body) != sum {
        return None;
    }
    serde_json::from_slice(body).ok()
}

fn save(folder: &Path, id: &str, bytes: &[u8]) -> Result<()> {
    std::fs::create_dir_all(folder)?;
    write_file(&folder.join(format!("{id}.sections")), |out| {
        out.write_all(&checksum(id, bytes))?;
        out.write_all(bytes)?;
        Ok(())
    })
}

pub(super) fn describe(
    path: &Path,
    clip: &AudioClip,
    run: &LongRun,
    job: Option<&background::Progress>,
) -> Result<Vec<Value>> {
    let sr = u64::from(clip.sample_rate);
    let mut rows = layout(&run.notes, sr, clip.frames);
    let folder = path.with_extension("barstride-stretch-cache");
    let id = super::super::project_assets::hex(&Sha256::digest(format!("structure-v1/{}", run.id)));
    if let Some(tempos) = cached::<Vec<Value>>(&folder, &id)
        && tempos.len() == rows.len()
    {
        for (row, t) in rows.iter_mut().zip(tempos) {
            row["tempo"] = t;
        }
        return Ok(rows);
    }
    let mut pending = vec![];
    let mut index = 0;
    reference_audio::read_audio_frames(
        &path.with_extension("barstride-audio").join(&clip.file),
        clip.offset,
        clip.frames,
        |data, rate, channels| {
            if let Some(p) = job {
                p.check()?;
            }
            ensure(
                rate == clip.sample_rate && data.iter().all(|v| v.is_finite()),
                "分析期间音频发生变化",
            )?;
            pending.extend(
                data.chunks_exact(channels)
                    .map(|x| x.iter().sum::<f32>() / channels as f32),
            );
            while let Some(row) = rows.get_mut(index) {
                let frames = &row["region_frames"];
                let len = (frames[1].as_u64().unwrap() - frames[0].as_u64().unwrap()) as usize;
                if pending.len() < len {
                    break;
                }
                let r = rhythm::analyze(&pending[..len], rate);
                row["tempo"] = json!({"bpm":r["bpm"],"confidence":r["confidence"],"trend":r["tempo_trend"],"map":r["tempo_map"]});
                pending.drain(..len);
                index += 1;
            }
            Ok(())
        },
    )?;
    ensure(index == rows.len(), "素材缺少完整乐段")?;
    let bytes = serde_json::to_vec(&rows.iter().map(|r| &r["tempo"]).collect::<Vec<_>>())?;
    if let Some(p) = job {
        p.check()?;
    }
    save(&folder, &id, &bytes)?;
    Ok(rows)
}

impl Query {
    pub(super) fn structure(
        &self,
        wb: &Workbench,
        song: &Song,
        clip: &AudioClip,
        run: &LongRun,
        result: &mut Value,
    ) -> Result<()> {
        let offset = self.offset.unwrap_or(0);
        let checks = self.crosscheck.as_deref();
        let limit = self.limit.unwrap_or(if checks.is_some() { 1 } else { 32 });
        ensure(
            checks.is_none() || limit == 1,
            "每次只对一个乐段追加取证，使用 offset 选择乐段并设置 limit=1",
        )?;
        let mut rows = describe(&wb.path, clip, run, None)?;
        ensure(offset < rows.len(), "乐段页超出范围")?;
        result["total"] = json!(rows.len());
        result["key"] = rows[0]["overall_key"].take();
        let end = (offset + limit).min(rows.len());
        let timing = song.timing();
        let base = clip.clock_start(&timing) as f64
            / timing.frame_units() as f64
            / clip.sample_rate as f64;
        for row in &mut rows[offset..end] {
            let a = row["start_s"].as_f64().unwrap();
            let b = row["end_s"].as_f64().unwrap();
            row["project_ticks"] = json!([
                timing.tick_at_seconds(base + a),
                timing.tick_at_seconds(base + b)
            ]);
            row.as_object_mut().unwrap().remove("overall_key");
            if let Some(checks) = checks {
                let suggested: Vec<String> =
                    serde_json::from_value(row["suggested_checks"].clone())?;
                let selected = if checks.len() == 1 && checks[0] == "auto" {
                    &suggested
                } else {
                    checks
                };
                let window = Window {
                    clip: clip.id,
                    start_s: Some(a),
                    end_s: Some(b),
                };
                let query = Query {
                    window,
                    offset: None,
                    limit: Some(128),
                    focus: Some(Focus::Guide),
                    ..Default::default()
                };
                let input = window.load(wb, song, true)?;
                let algorithms = selected
                    .iter()
                    .map(|name| {
                        let backend = if name == "drums" {
                            "dsp"
                        } else {
                            "basic_pitch"
                        };
                        neural::algorithm(
                            Some(backend),
                            (name != "mix").then_some(name.as_str()),
                            None,
                        )
                    })
                    .collect::<Result<Vec<_>>>()?;
                let id =
                    super::super::project_assets::hex(&Sha256::digest(serde_json::to_vec(&(
                        "guide-v2",
                        ALGORITHM,
                        input.info(),
                        &algorithms,
                        clip.clock_start(&timing),
                        timing.micros_per_quarter,
                        &song.timing_points,
                        neural::available(),
                    ))?));
                let folder = wb.path.with_extension("barstride-stretch-cache");
                let evidence = if let Some(saved) = cached::<Value>(&folder, &id) {
                    row["guide_reused"] = json!(true);
                    saved
                } else {
                    let data = query.guide(input, song, selected)?;
                    // 缺模型或执行失败的分轨下次仍须重试。
                    if data["crosscheck"]
                        .as_array()
                        .is_some_and(|v| v.iter().all(|item| item["issue"].is_null()))
                    {
                        save(&folder, &id, &serde_json::to_vec(&data)?)?;
                    }
                    row["guide_reused"] = json!(false);
                    data
                };
                row["guide"] = evidence;
            }
        }
        result["segments"] = json!(&rows[offset..end]);
        result["next_offset"] = json!((end < rows.len()).then_some(end));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn segments_own_each_onset_and_find_repeats() {
        let notes: Vec<_> = (0..24)
            .map(|i| DetectedNote {
                pitch: 60 + [0, 2, 4, 5, 7, 9][i % 6],
                start_s: i as f64,
                end_s: i as f64 + 0.5,
                role: "lead".into(),
                velocity: 90,
                confidence: 0.9,
                instrument: "piano".into(),
                alternatives: vec![],
                evidence: json!({}),
            })
            .collect();
        let pages = layout(&notes, 1000, 24000);
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0]["index_range"], json!([0, 12]));
        assert_eq!(pages[1]["index_range"], json!([12, 24]));
        assert_eq!(pages[1]["repeat_of"], 0);
        assert_eq!(pages[0]["region_frames"][1], pages[1]["region_frames"][0]);
        assert!(layout(&[], 1000, 500)[0]["key"].is_null());
    }
}
