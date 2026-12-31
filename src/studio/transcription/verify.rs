use super::*;
#[derive(Deserialize, JsonSchema)]
pub struct Verify {
    pub group: u32,
    pub reference_clip: Option<u32>,
    pub expected_candidate: Option<String>,
}
#[derive(Serialize)]
struct Event {
    note_id: Option<u32>,
    pitch: u32,
    start_s: f64,
    end_s: f64,
}

// 在相同音高的容差图中做一对一最大匹配，避免密集同音被重复计数。
fn pair(edges: &[Vec<usize>], i: usize, used: &mut [bool], owners: &mut [Option<usize>]) -> bool {
    for &j in &edges[i] {
        if used[j] {
            continue;
        }
        used[j] = true;
        if owners[j].is_none_or(|other| pair(edges, other, used, owners)) {
            owners[j] = Some(i);
            return true;
        }
    }
    false
}
// 先在完整窗口一一匹配，再分页。不同来源的检测索引不能直接互换。
pub(super) fn against_mix(mix:&[DetectedNote], other:&[DetectedNote], offset:usize, limit:usize)->Value {
    let carried = |n:&DetectedNote| n.evidence["carry_in"] == true;
    let near = |a:&DetectedNote,b:&DetectedNote| !carried(a) && !carried(b)
        && (a.role=="drums") == (b.role=="drums")
        && (a.start_s-b.start_s).abs()<=0.05;
    let edges:Vec<Vec<usize>>=other.iter().map(|n| {
        let mut hits:Vec<_>=mix.iter().enumerate().filter(|(_,m)|n.pitch==m.pitch && near(n,m)).map(|(i,_)|i).collect();
        hits.sort_by(|&a,&b|(mix[a].start_s-n.start_s).abs().total_cmp(&(mix[b].start_s-n.start_s).abs()));
        hits
    }).collect();
    let mut owners=vec![None;mix.len()];
    let mut used=vec![false;mix.len()];
    for i in 0..other.len() {
        used.fill(false);
        pair(&edges,i,&mut used,&mut owners);
    }
    let mut matched=vec![None;other.len()];
    for (i,owner) in owners.iter().enumerate() {
        if let Some(j)=*owner {matched[j]=Some(i);}
    }
    let mut gaps=Vec::new();
    let mut layers=Vec::new();
    let mut sustained=Vec::new();
    for (i,n) in other.iter().enumerate().skip(offset).take(limit) {
        if carried(n) {
            sustained.push(i);
            continue;
        }
        let octaves = mix.iter().enumerate().filter(|(_,m)|n.role!="drums" && near(n,m)
            && matches!(m.pitch.abs_diff(n.pitch),12|24)).map(|(i,m)|[i as u32,m.pitch]).collect::<Vec<_>>();
        if !octaves.is_empty() {
            layers.push(json!({"index":i,"mix_unison":matched[i],"mix_octaves":octaves}));
        }
        if matched[i].is_none() {
            gaps.push(json!({"index":i,"check_release":n.end_s-n.start_s>=0.5}));
        }
    }
    json!({"matched":owners.iter().flatten().count(),"unmatched":gaps,"octave_layers":layers,
        "carry_in":sustained,"unmatched_total":matched.iter().zip(other).filter(|(m,n)|m.is_none() && !carried(n)).count()})
}

fn evaluate(expected: &[Event], actual: &[Event], offset: bool) -> Value {
    let mut by_pitch: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (i, n) in actual.iter().enumerate() {
        by_pitch.entry(n.pitch).or_default().push(i);
    }
    let edges: Vec<Vec<_>> = expected
        .iter()
        .map(|n| {
            let mut hits: Vec<_> = by_pitch
                .get(&n.pitch)
                .into_iter()
                .flatten()
                .copied()
                .filter(|&j| {
                    let m = &actual[j];
                    (m.start_s - n.start_s).abs() <= 0.05
                        && (!offset
                            || (m.end_s - n.end_s).abs()
                                <= 0.05_f64.max((n.end_s - n.start_s) * 0.2))
                })
                .collect();
            hits.sort_by(|&a, &b| {
                (actual[a].start_s - n.start_s)
                    .abs()
                    .total_cmp(&(actual[b].start_s - n.start_s).abs())
            });
            hits
        })
        .collect();
    let mut owners = vec![None; actual.len()];
    let mut missed = Vec::new();
    let mut used = vec![false; actual.len()];
    for (i, n) in expected.iter().enumerate() {
        used.fill(false);
        if !pair(&edges, i, &mut used, &mut owners) {
            missed.push(n);
        }
    }
    let extras: Vec<_> = actual
        .iter()
        .zip(owners)
        .filter(|(_, owner)| owner.is_none())
        .map(|(n, _)| n)
        .collect();
    let hits = expected.len() - missed.len();
    let ratio = |n: usize, d: usize| (d != 0).then(|| n as f64 / d as f64);
    json!({"matched":hits,"precision":ratio(hits,actual.len()),"recall":ratio(hits,expected.len()),"f1":ratio(hits*2,actual.len()+expected.len()),
       "missing_count":missed.len(),"extra_count":extras.len(),"missing":missed.iter().take(32).collect::<Vec<_>>(),"extra":extras.iter().take(32).collect::<Vec<_>>()})
}
impl Verify {
    pub(crate) fn compare(
        &self,
        wb: &Workbench,
        candidate: &super::super::candidate::Candidate,
    ) -> Result<Value> {
        let song = &wb.project;
        let (index, g) = candidate
            .groups
            .iter()
            .enumerate()
            .find(|(_, g)| g.id == self.group && g.enabled)
            .ok_or("请指定已启用的转录组")?;
        check_source(wb, g)?;
        let (ids, preview) = wb.project_candidate(candidate);
        let projected = preview?;
        let (_, clip_id) = ids[index]
            .as_ref()
            .ok()
            .copied()
            .flatten()
            .ok_or("请指定转录组")?;
        let (_, clip) = projected.clip(clip_id).ok_or("候选片段已移除")?;
        let h = g.humming.as_ref().ok_or("请选择音频转录候选")?;
        let e = h
            .transcription
            .as_ref()
            .ok_or("候选未保存逐音分析，请重新提取")?;
        let timing = song.timing();
        let base = timing.seconds(g.clip_start);
        let event = |n: &Note, start: u32| Event {
            note_id: Some(n.id),
            pitch: n.pitch,
            start_s: timing.seconds(n.start + start) - base,
            end_s: timing.seconds(n.start + start + n.length) - base,
        };
        // 读取最终投影，计入后续依赖组对转录片段的删改。
        let notes = &projected.pattern(clip).notes;
        let actual: Vec<_> = notes.iter().map(|n| event(n, clip.start)).collect();
        let (basis, expected): (&str, Vec<_>) = if let Some(id) = self.reference_clip {
            let (_, c) = song.clip(id).ok_or("请选择已对齐的 MIDI 参考片段")?;
            (
                "reference_midi",
                song.pattern(c)
                    .notes
                    .iter()
                    .filter(|n| g.range().contains(&(c.start + n.start)))
                    .map(|n| event(n, c.start))
                    .collect(),
            )
        } else {
            let (begin, end) = e.region_frames.map_or((0., f64::INFINITY), |[a,b]| {
                (a as f64 / e.sample_rate as f64, b as f64 / e.sample_rate as f64)
            });
            (
                "detector_agreement",
                e.notes
                    .iter()
                    .map(|n| Event {
                        note_id: None,
                        pitch: n.pitch,
                        start_s: (n.start_s - begin).max(0.),
                        end_s: if e.performance.as_ref().is_some_and(|p| p.pedal && (e.algorithm == super::PIANO_LONG
                            || p.gate_percent.unwrap_or(100) == 100)) {
                            n.release().unwrap_or(n.end_s)
                        } else { n.end_s }.min(end) - begin,
                    })
                    .collect(),
            )
        };
        ensure(!expected.is_empty(), "参考片段在该窗口内没有起音")?;
        Ok(
            json!({"basis":basis,"candidate_clip":clip_id,"window_start_tick":g.clip_start,"expected":expected.len(),"actual":actual.len(),"source":summary(g),
            "onset":evaluate(&expected,&actual,false),"onset_offset":evaluate(&expected,&actual,true)}),
        )
    }
}
impl StudioSession {
    pub fn verify_transcription(&self, query: Verify) -> Result<Value> {
        let wb = &self.workbench;
        if let Some(version) = &query.expected_candidate {
            ensure(
                wb.candidate_version_id()?.as_ref() == Some(version),
                "候选已变化",
            )?;
        }
        let c = wb.candidate.as_ref().ok_or("请先生成转录候选")?;
        query.compare(wb, c)
    }
}
