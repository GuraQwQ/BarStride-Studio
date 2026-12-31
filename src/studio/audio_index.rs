//! 按素材内容和原始帧区间复用分析。工程移调和拉伸不改变源音高。
pub(super) fn note_name(m: usize) -> String {
    format!(
        "{}{}",
        [
            "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"
        ][m % 12],
        m as i32 / 12 - 1
    )
}

use super::{
    audio_plan::hash, project_assets::file_digest, reference_audio, song::Song,
    workbench::Workbench,
};
use crate::project::{Result, ensure, write_file};
use pitch_estimate::{McLeodDetector, PitchDetector, YinDetector};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, fs, path::Path};

const VERSION: &str = "yin-onset-2";

#[derive(Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub(super) clips: Option<Vec<u32>>,
    from_frame: Option<u64>,
    to_frame: Option<u64>,
    target_pitch: Option<f64>,
    target_seconds: Option<f64>,
    max_semitones: Option<f64>,
    nominal_pitch: Option<u8>,
    contour: Option<bool>,
    curve_offset: Option<usize>,
    phrase: Option<Vec<PhraseNote>>,
    guide_clip: Option<u32>,
    guide_offset: Option<usize>,
    fit_notes: Option<bool>,
    label: Option<String>,
    voiced: Option<bool>,
    feature: Option<String>,
    offset: Option<usize>,
    limit: Option<usize>,
}


// 歌词由制作者提供。按短时能量谷分配字界，连续发音允许传入人工边界。
#[derive(Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PhraseNote {
    pub label: String,
    pub phoneme: Option<String>,
    pub pitch: Option<f64>,
    #[serde(default)]
    pub start: u32,
    #[serde(default)]
    pub length: u32,
    pub from_frame: Option<u64>,
    pub vowel_frame: Option<u64>,
    pub consonant_ms: Option<f64>,
    pub slide_cents: Option<i32>,
    pub slide_ms: Option<f64>,
    pub vibrato_cents: Option<f64>,
    pub vibrato_hz: Option<f64>,
    pub protect_breath: Option<bool>,
    pub note_count: Option<usize>,
    pub melisma: Option<Vec<(u32,f64)>>,
}

fn guide_notes(song:&Song, id:u32, offset:usize) -> Result<Vec<super::song::Note>> {
    let (_,clip) = song.clip(id).ok_or("请选择工程中的 MIDI 引导片段")?;
    let mut notes = song.pattern(clip).notes.clone();
    notes.sort_unstable_by_key(|n| (n.start,n.id));
    ensure(offset < notes.len(), "引导起点超出 MIDI 音符范围")?;
    Ok(notes.into_iter().skip(offset).take(64*16).map(|mut n|{
        n.start+=clip.start;
        n
    }).collect())
}

fn follow_guide(phrase:&mut [PhraseNote], mut notes:&[super::song::Note]) -> Result<()> {
    for word in phrase {
        let count=word.note_count.take().unwrap_or(1);
        ensure((1..=16).contains(&count) && count<=notes.len(), "每字需 1–16 个引导音，且引导音符须足够")?;
        ensure(word.melisma.is_none() && word.pitch.is_none() && word.length==0 && word.start==0,
            "引导模式只需传歌词、音素、字界和每字音符数，旋律由 MIDI 提供")?;
        let (group,tail)=notes.split_at(count);
        ensure(group.windows(2).all(|p|p[0].start+p[0].length==p[1].start),
            "拖腔只支持首尾相接的单声部引导音")?;
        word.pitch=Some(f64::from(group[0].pitch));
        word.start=group[0].start;
        word.length=group[count-1].start+group[count-1].length-word.start;
        word.melisma=Some(group[1..].iter().map(|n|(n.start-word.start,f64::from(n.pitch))).collect());
        notes=tail;
    }
    Ok(())
}

pub(super) fn valid_label(label: &str) -> bool {
    !label.trim().is_empty() && label.chars().count() <= 48 && !label.chars().any(char::is_control)
}

fn has_vowel(points:&[(u64,f64)], hop:u64) -> bool {
    points.windows(3).any(|w|w.windows(2).all(|p|
        p[1].0-p[0].0<=hop*3/2 && (p[1].1-p[0].1).abs()<=1.5))
}

// 只从连续发声中找元音，孤立的倍频误判用两侧相近的基频修正。
fn stable_vowel(points: &mut Vec<(u64,f64)>, hop:u64) {
    for i in 1..points.len().saturating_sub(1) {
        let ((left,a),(right,b))=(points[i-1],points[i+1]);
        let p=&mut points[i].1;
        if right-left<=hop*5/2 && (a-b).abs()<0.8 && (*p-a).abs()>1.5 && (*p-b).abs()>1.5 {
            *p=(a+b)/2.;
        }
    }
    let mut stable=vec![false;points.len()];
    for (i,w) in points.windows(3).enumerate() {
        if has_vowel(w,hop) {
            stable[i..i+3].fill(true);
        }
    }
    let mut keep=stable.into_iter();
    points.retain(|_|keep.next().unwrap());
}

// 转音预检和曲线生成按同一方向取整，避免锚点之间的临界帧被分给不同音符。
fn phrase_tick(slice:&super::song::AudioClip, frame:u64) -> u32 {
    let j=slice.warp.partition_point(|&(f,_)|f<=frame);
    let (first,at)=if j==0 {(slice.offset,0)} else {slice.warp[j-1]};
    let (end,next)=slice.warp.get(j).copied().unwrap_or((slice.offset+slice.frames,slice.stretch_ticks.unwrap()));
    at+((frame-first)*u64::from(next-at)/(end-first)) as u32
}

// 尽量按原速保留辅音和收尾。短字或跨变速点时逐步退回等比例，始终经过引擎逐段校验。
fn preserve_edges(slice:&mut super::song::AudioClip, timing:&super::song::TimeMap,
    vowel:u64, tail:u64, hop:u64, points:&[(u64,f64)], turns:&[(u32,f64)]) {
    let lo=slice.offset;
    let hi=lo+slice.frames;
    let length=slice.stretch_ticks.unwrap();
    let start=timing.seconds(slice.start);
    let end=timing.seconds(slice.start+length);
    let rate=f64::from(slice.sample_rate);
    let head_s=(vowel-lo) as f64/rate;
    let tail_s=(hi-tail) as f64/rate;
    if ((end-start)*rate-slice.frames as f64).abs()<hop as f64/2.
        && !timing.points.iter().any(|p|p.tick>slice.start && p.tick<slice.start+length) {return;}
    for amount in [1.,0.75,0.5,0.25] {
        for (frame,seconds,frames) in [(vowel,start+head_s,vowel-lo),(tail,end-tail_s,hi-tail)] {
            if frames<2*hop {continue;}
            let linear=(frame-lo) as f64/slice.frames as f64*f64::from(length);
            let natural=f64::from(timing.tick_at_seconds(seconds))-f64::from(slice.start);
            let at=(linear+amount*(natural-linear)).round() as u32;
            slice.warp.push((frame,at));
        }
        if slice.warp.is_empty() {return;}
        if super::engine::Engine::validate_stretch(slice,timing).is_ok() {
            // 不允许自动锚点挤掉拖腔的任一目标音。
            let mut rest=points;
            if turns.iter().all(|&(at,_)|{
                let count=rest.partition_point(|&(f,_)|phrase_tick(slice,f)<at);
                let (part,tail)=rest.split_at(count);
                rest=tail;
                has_vowel(part,hop)
            }) && has_vowel(rest,hop) {return;}
        }
        slice.warp.clear();
    }
}

fn ease(t:f64) -> f64 {
    let t=t.clamp(0.,1.);
    t*t*(3.-2.*t)
}

fn phrase_plan(notes: &[PhraseNote], mono: &[f32], guide: &Value, clip: u32, sha: &str,
    timing: &super::song::TimeMap, fit:bool) -> Result<Value> {
    let from = guide["from"].as_u64().unwrap();
    let rate = guide["sample_rate"].as_u64().unwrap() as u32;
    let total = mono.len() as u64;
    let hop = u64::from(rate)/100;
    let minimum = u64::from(rate).div_ceil(25);
    ensure((1..=64).contains(&notes.len()) && total >= notes.len() as u64*minimum
        && notes.iter().all(|n| valid_label(&n.label) && n.length>0
            && n.start.checked_add(n.length).is_some_and(|t| t<=timing.end_tick())
            && n.pitch.is_none_or(|x|(0.0..=127.).contains(&x)))
        && notes.windows(2).all(|pair|pair[0].start+pair[0].length<=pair[1].start)
        && notes[0].from_frame.is_none_or(|f|f==from),
        "请按演唱顺序提供 1–64 个字或音素，每项至少 40 ms，目标音符不可重叠，首字从选区起点开始")?;
    let energy: Vec<f32> = mono.chunks(hop as usize).map(|w|
        (w.iter().map(|x|x*x).sum::<f32>()/w.len() as f32).sqrt()).collect();
    let peak = energy.iter().copied().fold(0.0_f32,f32::max).max(0.001);
    let contour = guide["points"].as_array().unwrap();
    // 先压低静音的时间权重，再在相邻音节的候选边界上找累计代价最小的路径。
    let mut mass = vec![0.0_f64];
    let mut voiced = vec![0_u32; energy.len()+1];
    let mut pitches=vec![None;energy.len()];
    for p in contour {
        if p[1].is_number() && p[2].as_f64().unwrap_or(0.) >= 0.78 {
            let bin = ((p[0].as_u64().unwrap()-from)/hop) as usize;
            pitches[bin]=p[1].as_f64();
            voiced[bin+1]+=1;
        }
    }
    for (j,&rms) in energy.iter().enumerate() {
        let activity = (rms/peak*12.0).min(1.) as f64;
        mass.push(mass[j]+0.015+activity+f64::from(voiced[j+1]));
        voiced[j+1]+=voiced[j];
    }
    let bin = |f:u64| ((f-from)/hop) as usize;
    let (mut left,mut start) = (0,from);
    let mut layers = vec![vec![(from,0.,0usize)]];
    for i in 1..=notes.len() {
        // 人工切点两侧独立分配发声权重，不要求人工起点落在分析网格上。
        let (right,end) = notes.iter().enumerate().skip(i)
            .find_map(|(k,n)|n.from_frame.map(|f|(k,f))).unwrap_or((notes.len(),from+total));
        ensure(end<=from+total && end.saturating_sub(start)>=minimum*(right-left) as u64,
            "字界须在源区间内递增，相邻间隔至少 40 ms")?;
        let base = mass[bin(start)];
        let units = (mass[bin(end)]-base)/(right-left) as f64;
        let mut next = Vec::new();
        let prior=layers.last().unwrap();
        let mut first = if i==right {end} else {prior[0].0+minimum};
        let mut last = end-minimum*(right-i) as u64;
        // 左字须包含自己的元音，右字可从元音开始，包括恰好夹在网格之间的人工位置。
        if let Some(f)=notes[i-1].vowel_frame {first=first.max(f.saturating_add(1));}
        if let Some(f)=notes.get(i).and_then(|n|n.vowel_frame) {last=last.min(f);}
        ensure(first<=last,"字界须容纳手动元音起点，请核对字界和元音")?;
        let off_grid=(last>first && (last-from)%hop!=0).then_some(last);
        // 保留最早可行点，避免剪枝丢掉刚好满足最小间隔的路径。
        for edge in std::iter::once(first).chain((bin(first)+1..=bin(last)).map(|j|from+j as u64*hop)).chain(off_grid) {
            let j=bin(edge);
            let dist = (mass[j]-base)/units - (i-left) as f64;
            if edge!=first && dist.abs()>1.6 { continue; }
            let boundary=if i==right {0.} else {
                let level = energy[j-1].min(energy[j])/peak;
                // 优先保留深静音谷，强连读时寻找基频转折。长清辅音尽量留给下一字。
                let cut=match (pitches[j-1],pitches[j]) {
                    (Some(a),Some(b))=>0.88-0.55*(a-b).abs().min(1.5),
                    (None,None) if voiced[j]==voiced[j.saturating_sub(10)]=>0.35,
                    (None,None) if voiced[j]==voiced[j.saturating_sub(4)]=>0.25,
                    (None,None)=>0.,
                    _=>0.88,
                };
                0.12*dist*dist + 1.2*f64::from(level) + 1.6*f64::from((20.*level).min(1.)) + cut
            };
            let best=prior.iter().enumerate().take_while(|(_,p)|p.0+minimum<=edge).map(|(idx,&(prev,cost,_))|{
                let k=bin(prev);
                let weight = (mass[j]-mass[k])/units;
                let deficit=if notes[i-1].pitch.is_some(){3u32.saturating_sub(voiced[j]-voiced[k])}else{0};
                (cost+boundary+0.24*(weight-1.).powi(2)+2.*f64::from(deficit),idx)
            }).min_by(|a,b|a.0.total_cmp(&b.0));
            if let Some((cost,parent))=best {next.push((edge,cost,parent));}
        }
        ensure(!next.is_empty(),"字界间距不足，请核对歌词与手动起点")?;
        layers.push(next);
        if i==right { (left,start)=(right,end); }
    }
    let mut edges = vec![0;notes.len()+1];
    let mut weak=vec![false;edges.len()];
    let mut pick=0;
    for i in (0..=notes.len()).rev() {
        let (f,_,parent)=layers[i][pick];
        edges[i]=f;
        if i>0 && i<notes.len() && notes[i].from_frame.is_none() {
            let j=bin(f);
            weak[i]=energy[j-1].min(energy[j])>peak*0.13 || voiced[j+1]>voiced[j-1];
        }
        pick=parent;
    }
    let mut operations:Vec<Value> = Vec::new();
    let mut previous=None;
    let mut syllables = Vec::new();
    for (i,n) in notes.iter().enumerate() {
        let (mut lo,mut hi)=(edges[i],edges[i+1]);
        let label=if let Some(phoneme)=&n.phoneme {
            ensure(valid_label(phoneme),"请提供有效音素")?;
            format!("{} [{}]",n.label,phoneme)
        } else {n.label.clone()};
        ensure(valid_label(&label),"歌词和音素合计限 48 字符（含空格和方括号）")?;
        let turns=n.melisma.as_deref().unwrap_or_default();
        let slide=n.slide_cents.unwrap_or_default();
        let slide_ms=n.slide_ms.unwrap_or(100.);
        let depth=n.vibrato_cents.unwrap_or_default();
        let hz=n.vibrato_hz.unwrap_or(5.);
        let automatic=n.from_frame.is_none() && n.vowel_frame.is_none() && n.consonant_ms.is_none();
        let protect=n.protect_breath.unwrap_or(automatic);
        ensure((-1200..=1200).contains(&slide) && (1.0..=2000.).contains(&slide_ms)
            && (0.0..=200.).contains(&depth) && (1.0..=12.).contains(&hz),
            "滑入限 ±1200 音分、1–2000 ms，颤音限 0–200 音分、1–12 Hz")?;
        ensure(n.pitch.is_some() || (slide==0 && depth==0.), "逐字滑音和颤音需要目标音高")?;
        ensure(n.note_count.is_none() && turns.len()<=15 && (turns.is_empty() || n.pitch.is_some())
            && turns.iter().all(|&(at,p)| at>0 && at<n.length && (0.0..=127.).contains(&p))
            && turns.windows(2).all(|w|w[0].0<w[1].0),
            "拖腔请指定首音和最多 15 个递增的 [字内 tick, MIDI]，note_count 仅用于引导片段")?;
        // 不把句外静音和换气间隔拉成歌词。手动给出的边界保持精确。
        let a=bin(lo);
        let b=bin(hi);
        if n.from_frame.is_none() && n.vowel_frame.is_none() && let Some(j)=energy[a..b].iter().position(|x|*x>peak*0.012) && j>6 {
            lo=(from+(a+j-3) as u64*hop).min(hi-minimum);
        }
        if n.vowel_frame.is_none() && notes.get(i+1).is_none_or(|p|p.from_frame.is_none())
            && let Some(j)=energy[a..b].iter().rposition(|x|*x>peak*0.012) && j+7<b-a {
            hi=(from+(a+j+4) as u64*hop).max(lo+minimum);
        }
        let vowel=n.vowel_frame.unwrap_or(lo);
        ensure((lo..hi).contains(&vowel),"元音起点须在当前字的源帧区间内")?;
        let mut protected=0;
        let quiet=energy[bin(lo)..=bin(hi-1)].iter().copied().fold(0_f32,f32::max)*0.05;
        let mut points: Vec<_> = contour.iter().filter_map(|p| {
            let f=p[0].as_u64()?;
            if f<vowel || f>=hi { return None; }
            let clarity=p[2].as_f64()?;
            if protect && (clarity<0.78 || (n.protect_breath==Some(true) && clarity<0.84) || energy[bin(f)]<quiet) {
                protected+=hop.min(hi-f);
                return None;
            }
            (clarity>=0.78).then_some((f,p[1].as_f64()?))
        }).collect();
        let before=points.len();
        if automatic {stable_vowel(&mut points,hop);}
        if automatic && protect && let Some(&(first,_))=points.first() {
            // 鼻音也有基频。若随后出现持续且明显更亮的发声段，把前面的弱起保留在原调。
            let brightness=|f:u64| {
                let i=(f-from) as usize;
                let block=&mono[i..(i+hop as usize).min((hi-from) as usize)];
                let power=block.iter().map(|v|v*v).sum::<f32>();
                let slope=block.windows(2).map(|w|(w[1]-w[0]).powi(2)).sum::<f32>();
                (slope/power.max(1e-12)).sqrt()*rate as f32/std::f32::consts::TAU
            };
            let onset=brightness(first);
            if onset<900. && let Some(j)=points.windows(3).take_while(|w|w[0].0-first<=hop*14)
                .position(|w|w[2].0-w[0].0<=hop*5/2 && w.iter().all(|&(f,_)|
                    brightness(f)>onset*1.6 && energy[bin(f)]>=energy[bin(first)])) {
                points.drain(..j);
            }
        }
        if protect {protected+=(before-points.len()) as u64*hop;}
        let vowel=n.vowel_frame.or_else(||points.first().map(|p|p.0)).unwrap_or(lo);
        let voiced_end=points.last().map(|p|(p.0+hop).min(hi));
        let mut slice = super::song::AudioClip { start:n.start, sample_rate:rate, offset:lo, frames:hi-lo,
            source_frames:from+total, stretch_ticks:Some(n.length), ..Default::default() };
        let mut length=n.length;
        let mut playable=super::engine::Engine::validate_stretch(&slice,timing).is_ok();
        if fit && !playable {
            // 每段按实际速度限制拉伸，允许在变速点收尾以保留之前的快段。
            let first=timing.points.partition_point(|p|p.tick<=n.start);
            let initial=timing.points[..first].last().map_or(timing.micros_per_quarter,|p|p.micros_per_quarter);
            let changes=timing.points[first..].iter().map(|p|(p.tick-n.start,p.micros_per_quarter));
            for (at,micros) in std::iter::once((0,initial)).chain(changes) {
                if at>=length {break;}
                let limit=4*slice.frames*u64::from(crate::project::TICKS_PER_BEAT)*1_000_000
                    /(u64::from(rate)*u64::from(micros));
                length=length.min(at.max(limit as u32));
            }
            // 变速点左右独立取整，短段仍可能超限。按引擎的逐段校验收窄音尾。
            let (mut lower,mut upper)=(1,length);
            let mut ticks=length;
            while lower<=upper {
                slice.stretch_ticks=Some(ticks);
                if super::engine::Engine::validate_stretch(&slice,timing).is_ok() {
                    length=ticks;
                    playable=true;
                    lower=ticks+1;
                } else {
                    upper=ticks-1;
                }
                ticks=(lower+upper)/2;
            }
        }
        slice.stretch_ticks=Some(length);
        let start_time=timing.seconds(n.start);
        if let Some(ms)=n.consonant_ms {
            ensure(ms>0. && ms<1000.*(timing.seconds(n.start+length)-start_time), "辅音时长须大于零且短于该字")?;
            let at=timing.tick_at_seconds(start_time+ms/1000.).saturating_sub(n.start);
            ensure(vowel>lo && (1..length).contains(&at), "请在字内指定元音起点，并为辅音和元音各保留至少一个 tick")?;
            slice.warp.push((vowel,at));
            playable=super::engine::Engine::validate_stretch(&slice,timing).is_ok();
        } else if automatic && playable && protect && n.pitch.is_some() && let Some(tail)=voiced_end {
            preserve_edges(&mut slice,timing,vowel,tail,hop,&points,turns);
        }
        // 曲线按源帧存储，滑音、颤音和拖腔分段按当前速度图下的目标时间计算。
        let tick=|f:u64| phrase_tick(&slice,f);
        let segment=|f:u64| {
            let t=tick(f);
            turns.partition_point(|&(at,_)| at<=t)
        };
        let vowel_time=timing.seconds(n.start+tick(vowel));
        let mut pitches=vec![Vec::new();turns.len()+1];
        for &(f,p) in &points { pitches[segment(f)].push((f,p)); }
        let roots:Vec<_>=pitches.iter_mut().map(|values|{
            if !has_vowel(values,hop) {return None;}
            values.sort_unstable_by(|a,b|a.1.total_cmp(&b.1));
            Some(values[values.len()/2].1)
        }).collect();
        let root=roots[0];
        let shift=n.pitch.zip(root).map(|(goal,mid)| ((goal-mid)*100.).round() as i32);
        let mut reason = if !playable { Some("局部时长超出拉伸范围") }
            else if !turns.is_empty() && roots.contains(&None) {Some("拖腔部分缺少稳定元音，请调整字界或音长")}
            else if n.pitch.is_some() && root.is_none() { Some("发声不足，请核对元音或取消该字的目标音高") }
            else if shift.is_some_and(|s|s.abs()>2400) { Some("目标超出移调范围") } else { None };
        let mut curve: Vec<(u64,i32)> = Vec::new();
        let legato=previous.take().filter(|&(frame,end,_)|automatic && frame==lo && end==n.start &&
            points.first().is_some_and(|&(f,_)|f-lo<hop));
        if let (Some(base),Some(goal)) = (shift,n.pitch) {
            let release=timing.seconds(n.start+tick(voiced_end.unwrap()));
            let tolerance=if automatic {6.} else {3.};
            // 极短音直接落到谱面音高。较长的连唱最多用首段连续发声的前三分之一过渡。
            let first_end=points.windows(2).find(|w|w[1].0-w[0].0>hop*3/2)
                .map_or(voiced_end.unwrap(),|w|w[0].0+hop);
            let first_tick=tick(first_end).min(turns.first().map_or(length,|t|t.0));
            let join=((timing.seconds(n.start+first_tick)-vowel_time)/3.).min(0.035);
            // 拖腔只改变同一个字的调音曲线，避免重复字头。未发声的间隔回到原调。
            for &(f,p) in &points {
                let k=segment(f);
                if let Some(mid)=roots[k] && (p-mid).abs()<=tolerance {
                    let target=if k==0 {goal} else {turns[k-1].1};
                    let now=timing.seconds(n.start+tick(f));
                    let t=now-vowel_time;
                    let mut glide=(1.-1000.*t/slide_ms).max(0.);
                    let mut vibrato=depth*(std::f64::consts::TAU*hz*t).sin();
                    if automatic {
                        glide=ease(glide);
                        vibrato*=ease(t/0.08)*ease((release-now)/0.05);
                    }
                    let mut offset=f64::from(slide)*glide+vibrato;
                    // 连唱时平滑衔接所需的移调量，原声本身已换音的部分不再补一次滑音。
                    if k==0 && slide==0 && join>=0.015 && let Some((_,_,last))=legato {
                        offset+=(last-(goal-points[0].1)*100.)*ease(1.-t/join);
                    }
                    if automatic && let Some(&(at,next))=turns.get(k) && let Some(other)=roots[k+1] {
                        let end=timing.seconds(n.start+at);
                        let start=if k==0 {vowel_time} else {timing.seconds(n.start+turns[k-1].0)};
                        let span=((end-start)/3.).min(0.045);
                        offset+=((next-other)-(target-mid))*100.*ease(1.-(end-now)/span);
                    }
                    let cents = ((target-p)*100.+offset).round() as i32;
                    if ((target-mid)*100.).round().abs()>2400. || (offset!=0. && cents.abs()>2400) {reason=Some("目标超出移调范围");}
                    if let Some(&(prev,_))=curve.last() {
                        if f>prev+2*hop {
                            curve.push((prev+hop,-base));
                            curve.push((f-hop,-base));
                        } else if protect && f>prev+hop*3/2 {
                            curve.push(((prev+f)/2,-base));
                        }
                    } else if f>lo && legato.is_none() {
                        curve.push((n.vowel_frame.unwrap_or(lo).max(f.saturating_sub(hop)).min(f-1),-base));
                    }
                    curve.push((f,cents.clamp(-2400,2400)-base));
                }
            }
            if let Some(&(f,c))=curve.last() {
                if hi>f+hop { curve.push((f+hop,-base)); }
                else if automatic {previous=Some((hi,n.start+length,f64::from(base+c)));}
            }
        }
        syllables.push(json!({"label":n.label,"phoneme":n.phoneme,"start":n.start,"pitch":n.pitch,"melisma":turns,
            "from_frame":lo,"to_frame":hi,
            "vowel_frame":vowel,"consonant_ms":(vowel_time-start_time)*1000.,"protected_ms":protected*1000/u64::from(rate),
            "voiced_start":points.first().map(|p|p.0),"voiced_end":voiced_end,
            "root":root,"length":length,"shortened":length<n.length,"review_boundary":weak[i]||weak[i+1],"issue":reason}));
        if reason.is_none() {
            let cents = shift.unwrap_or_default();
            let mut op=json!({"kind":"place","clip":clip,"sha256":sha,"label":label,
                "start":n.start,"length":length,"from_frame":lo,"to_frame":hi,
                "semitones":cents/100,"tuning":{"cents":cents%100,"preserve_formants":shift.is_some(),"curve":curve},
                "fade_in_ms":2,"fade_out_ms":3});
            if !slice.warp.is_empty() {op["warp"]=json!(slice.warp);}
            if legato.is_some() && shift.is_some() && let Some(last)=operations.last_mut() {
                last["fade_out_ms"]=json!(1);
                op["fade_in_ms"]=json!(1);
            }
            operations.push(op);
        }
    }
    Ok(json!({"method":"voiced_alignment","syllables":syllables,
        "operations":(operations.len()==notes.len()).then_some(operations)}))
}

#[test]
fn phrase_stretches_vowel_between_unvoiced_edges() -> Result<()> {
    let mut noise=1234_u32;
    let mono:Vec<_>=(0..4000).map(|i| {
        noise=noise.wrapping_mul(1664525).wrapping_add(1013904223);
        if (800..3200).contains(&i) {
            0.25*(std::f32::consts::TAU*220.*i as f32/8000.).sin()
        } else { 0.06*(noise as i32 as f32/i32::MAX as f32) }
    }).collect();
    let guide=pitch_track(&mono,8000,123,0.25)?;
    let words=[PhraseNote{label:"沙".into(),length:1920,pitch:Some(60.),..Default::default()}];
    let result=phrase_plan(&words,&mono,&guide,1,"",&Default::default(),false)?;
    let row=&result["syllables"][0];
    let op=&result["operations"][0];
    let warp=op["warp"].as_array().ok_or("未保护字头和尾气")?;
    assert_eq!(warp.len(),2);
    assert_eq!(warp[0][0],row["vowel_frame"]);
    assert_eq!(warp[1][0],row["voiced_end"]);
    assert!((80.0..130.).contains(&row["consonant_ms"].as_f64().unwrap()));
    assert!((1660..1780).contains(&warp[1][1].as_u64().unwrap()));
    let curve=op["tuning"]["curve"].as_array().unwrap();
    let original=-(op["semitones"].as_i64().unwrap()*100+op["tuning"]["cents"].as_i64().unwrap());
    assert_eq!(curve.first().unwrap()[1],original);
    assert_eq!(curve.last().unwrap()[1],original);
    Ok(())
}

#[test]
fn phrase_distinguishes_nasal_onset_from_crescendo() -> Result<()> {
    let points:Vec<_>=(0..50).map(|i|json!([80*i,57,0.97])).collect();
    let guide=json!({"from":0,"sample_rate":8000,"points":points});
    for nasal in [true,false] {
        let mono:Vec<_>=(0..4000).map(|i|{
            let phase=std::f32::consts::TAU*220.*i as f32/8000.;
            if i<800 {0.08*phase.sin()} else {
                0.2*phase.sin()+if nasal {0.16*(phase*4.).sin()} else {0.}
            }
        }).collect();
        let mut word=PhraseNote{label:"嘛".into(),length:960,pitch:Some(59.),..Default::default()};
        let plan=|w:&PhraseNote|phrase_plan(std::slice::from_ref(w),&mono,&guide,1,"",&Default::default(),false);
        assert_eq!(plan(&word)?["syllables"][0]["vowel_frame"],if nasal {800} else {0});
        word.vowel_frame=Some(400);
        assert_eq!(plan(&word)?["syllables"][0]["vowel_frame"],400);
    }
    Ok(())
}

#[test]
fn phrase_requires_continuous_voicing_and_repairs_octave_spikes() -> Result<()> {
    let words=[PhraseNote{label:"啊".into(),length:960,pitch:Some(62.),..Default::default()}];
    let plan=|points:Vec<Value>| {
        let guide=json!({"from":0,"sample_rate":8000,"points":points});
        phrase_plan(&words,&[0.2;4000],&guide,1,"",&Default::default(),false)
    };
    let scattered=plan((1..=3).map(|i|json!([i*800,60,0.98])).collect())?;
    assert!(scattered["operations"].is_null());
    let stable=plan((0..50).map(|i|json!([i*80,if i==20 {48} else {60},0.98])).collect())?;
    let curve=stable["operations"][0]["tuning"]["curve"].as_array().unwrap();
    assert!(curve.contains(&json!([1600,0])));
    Ok(())
}

#[test]
fn phrase_checks_each_melisma_with_the_final_frame_rounding() -> Result<()> {
    let mut word=PhraseNote{label:"啊".into(),length:960,pitch:Some(60.),
        melisma:Some(vec![(480,65.)]),..Default::default()};
    let plan=|n:&PhraseNote,frames:usize,points:Vec<Value>| {
        let guide=json!({"from":0,"sample_rate":8000,"points":points});
        phrase_plan(std::slice::from_ref(n),&vec![0.2;frames],&guide,1,"",&Default::default(),false)
    };
    let points=(912..2512).step_by(80).map(|f|json!([f,60,0.98])).collect();
    let result=plan(&word,4320,points)?;
    assert!(result["operations"].is_array());
    assert_ne!(result["operations"][0]["warp"],json!([[912,219],[2512,526]]));
    word.vowel_frame=Some(0);
    word.protect_breath=Some(true);
    let points=(0..4000).step_by(80).map(|f|
        json!([f,60,if f<2000 || matches!(f,2400|2880|3360) {0.98} else {0.}])).collect();
    let result=plan(&word,4000,points)?;
    assert!(result["operations"].is_null());
    assert_eq!(result["syllables"][0]["vowel_frame"],0);
    assert!(result["syllables"][0]["root"].is_number());
    Ok(())
}

#[test]
fn phrase_preserves_edges_across_tempo_change_at_equal_total_duration() -> Result<()> {
    use super::song::{TimeMap,TimingPoint};
    let timing=TimeMap{points:[TimingPoint{tick:480,micros_per_quarter:1_000_000,
        time_sig_num:4,time_sig_den:4}].into(),..Default::default()};
    let points:Vec<_>=(1200..4800).step_by(80).map(|f|json!([f,60,0.98])).collect();
    let guide=json!({"from":0,"sample_rate":8000,"points":points});
    let words=[PhraseNote{label:"唱".into(),length:960,pitch:Some(62.),..Default::default()}];
    let plan=phrase_plan(&words,&[0.2;6000],&guide,1,"",&timing,false)?;
    assert_eq!(plan["operations"][0]["warp"],json!([[1200,288],[4800,816]]));
    Ok(())
}

#[test]
fn phrase_reserves_short_note_pitch_after_legato() -> Result<()> {
    let words:Vec<PhraseNote>=serde_json::from_value(json!([
        {"label":"连","length":154,"pitch":60},{"label":"音","start":154,"length":40,"pitch":67}
    ]))?;
    let points:Vec<_>=(192..=1072).step_by(80).map(|f|json!([f,60,0.98])).collect();
    let guide=json!({"from":0,"sample_rate":8000,"points":points});
    let plan=phrase_plan(&words,&[0.2;1280],&guide,1,"",&Default::default(),false)?;
    let op=&plan["operations"][1];
    assert_eq!(op["semitones"],7);
    assert!(op["tuning"]["curve"].as_array().unwrap().iter().any(|p|p[1]==0));
    Ok(())
}

#[test]
fn phrase_reserves_both_manual_vowels_during_boundary_search() -> Result<()> {
    let points:Vec<_>=(0..100).map(|i|json!([80*i,if i<60 {60} else {62},0.98])).collect();
    let guide=json!({"from":0,"sample_rate":8000,"points":points});
    let mut words:Vec<PhraseNote>=serde_json::from_value(json!([
        {"label":"你","length":960,"pitch":60},{"label":"好","start":960,"length":960,"pitch":62,"vowel_frame":4000}
    ]))?;
    let plan=|words:&[PhraseNote]|phrase_plan(words,&[0.2;8000],&guide,1,"",&Default::default(),false);
    let result=plan(&words)?;
    assert!(result["operations"].is_array());
    assert!(result["syllables"][1]["from_frame"].as_u64().unwrap()<=4000);
    words[0].pitch=None;
    words[0].vowel_frame=Some(4000);
    words[1].vowel_frame=Some(4001);
    assert_eq!(plan(&words)?["syllables"][1]["from_frame"],4001);
    words[1].from_frame=Some(4000);
    assert!(plan(&words).is_err());
    Ok(())
}

#[test]
fn phrase_manual_markers_keep_timing_and_expression() -> Result<()> {
    let points:Vec<_>=(10..40).map(|i|json!([80*i,60,0.98])).collect();
    let guide=json!({"from":0,"sample_rate":8000,"points":points});
    for (from_frame,vowel_frame) in [(Some(0),None),(None,Some(800))] {
        let words=[PhraseNote{label:"说".into(),length:1920,pitch:Some(62.),from_frame,vowel_frame,
            protect_breath:Some(true),slide_cents:Some(-100),melisma:Some(vec![(960,65.)]),..Default::default()}];
        let plan=phrase_plan(&words,&[0.2;4000],&guide,1,"",&Default::default(),false)?;
        let op=&plan["operations"][0];
        assert!(op.get("warp").is_none());
        let curve=op["tuning"]["curve"].as_array().unwrap();
        assert!(curve.contains(&json!([880,-80])));
        assert!(curve.contains(&json!([1920,0])) && curve.contains(&json!([2000,300])));
    }
    Ok(())
}

#[test]
fn phrase_keeps_long_unvoiced_attack_after_comparable_valleys() -> Result<()> {
    let points:Vec<_>=(0..40).chain(60..100).map(|i|json!([80*i,60,0.98])).collect();
    let guide=json!({"from":0,"sample_rate":8000,"points":points});
    let mut mono=[0.2;8000];
    mono[47*80..48*80].fill(0.0075);
    mono[55*80..56*80].fill(0.0074);
    let words:Vec<_>=(0..2).map(|i|PhraseNote{label:"音".into(),start:i*960,length:960,
        pitch:Some(60.),..Default::default()}).collect();
    let plan=phrase_plan(&words,&mono,&guide,1,"",&Default::default(),false)?;
    let cut=plan["syllables"][1]["from_frame"].as_u64().unwrap();
    assert!((47*80..=48*80).contains(&cut));
    Ok(())
}

#[test]
fn phrase_joins_voiced_words_and_eases_melisma() -> Result<()> {
    let words:Vec<PhraseNote>=serde_json::from_value(json!([
        {"label":"连","pitch":62,"length":960},
        {"label":"啊","pitch":65,"length":960,"start":960,"melisma":[[480,67]]}
    ]))?;
    let points:Vec<_>=(0..100).map(|i|json!([80*i,60,0.98])).collect();
    let guide=json!({"from":0,"sample_rate":8000,"points":points});
    let plan=phrase_plan(&words,&[0.2;8000],&guide,1,"",&Default::default(),false)?;
    let ops=&plan["operations"];
    assert_eq!(ops[0]["fade_out_ms"],1);
    assert_eq!(ops[1]["fade_in_ms"],1);
    let curve=ops[1]["tuning"]["curve"].as_array().unwrap();
    let delta=|frame:i32|curve.iter().find(|p|p[0]==frame).unwrap()[1].as_i64().unwrap();
    assert_eq!(delta(4000),-300);
    assert!((-300..0).contains(&delta(4160)));
    assert_eq!(delta(4400),0);
    assert!((1..200).contains(&delta(5840)));
    assert_eq!(delta(6000),200);
    Ok(())
}

#[test]
fn guided_melisma_keeps_one_onset_and_unshifted_consonant() -> Result<()> {
    use super::song::Note;
    let melody=[Note{id:1,pitch:62,start:800,length:480,velocity:96},
        Note{id:2,pitch:65,start:1280,length:480,velocity:96}];
    let mut words:Vec<PhraseNote>=serde_json::from_value(json!([
        {"label":"说","phoneme":"shuo","vowel_frame":800,"note_count":2}
    ]))?;
    assert!(follow_guide(&mut words.clone(),&melody[..1]).is_err());
    follow_guide(&mut words,&melody)?;
    let points:Vec<_>=(0..50).map(|i|json!([i*80,60,0.95])).collect();
    let guide=json!({"from":0,"sample_rate":8000,"points":points});
    let plan=|notes:&[PhraseNote]|phrase_plan(notes,&[0.2;4000],&guide,7,"sha",&Default::default(),false);
    let result=plan(&words)?;
    let operations=result["operations"].as_array().ok_or("未生成拖腔")?;
    assert_eq!(operations.len(),1);
    let op=&operations[0];
    assert_eq!(op["label"],"说 [shuo]");
    assert_eq!(op["start"],800);
    assert_eq!(op["length"],960);
    assert_eq!(op["semitones"],2);
    let curve=op["tuning"]["curve"].as_array().unwrap();
    assert_eq!(curve[0],json!([799,-200]));
    assert!(curve.contains(&json!([800,0])));
    assert!(curve.contains(&json!([2000,300])));
    words[0].vowel_frame=Some(2200);
    assert!(plan(&words)?["operations"].is_null());
    words[0].vowel_frame=Some(4000);
    assert!(plan(&words).is_err());
    Ok(())
}

#[test]
fn phrase_warps_consonant_and_protects_unvoiced_frames() -> Result<()> {
    let mut notes:Vec<PhraseNote>=serde_json::from_value(json!([{
        "label":"说","length":960,"pitch":62,"vowel_frame":923,"consonant_ms":200,
        "slide_cents":-100,"slide_ms":100,"vibrato_cents":25,"vibrato_hz":5,"protect_breath":true
    }]))?;
    let points:Vec<_>=(0..50).map(|i|json!([123+80*i,60,if i==20 {0.81}else{0.95}])).collect();
    let guide=json!({"from":123,"sample_rate":8000,"points":points});
    let mut mono=[0.2;4000];
    mono[2000..2080].fill(0.001);
    let plan=|notes:&[PhraseNote]|phrase_plan(notes,&mono,&guide,7,"sha",&Default::default(),false);
    let result=plan(&notes)?;
    let op=&result["operations"][0];
    assert_eq!(op["warp"],json!([[923,384]]));
    assert_eq!(result["syllables"][0]["protected_ms"],20);
    let curve=op["tuning"]["curve"].as_array().unwrap();
    assert!(curve.contains(&json!([923,-100])));
    assert!(curve.contains(&json!([1723,-200])) && curve.contains(&json!([2123,-200])));
    assert!(curve.iter().any(|p|p[0].as_u64().unwrap()>2123 && p[1].as_i64().unwrap()>15));
    let _:super::audio_plan::AudioPlan=serde_json::from_value(json!({"lanes":[{
        "title":"逐字演唱","new_track":"人声","operations":result["operations"]
    }]}))?;
    notes[0].consonant_ms=Some(490.);
    assert!(plan(&notes)?["operations"].is_null());
    notes[0].consonant_ms=Some(500.);
    assert!(plan(&notes).is_err());
    notes[0].consonant_ms=None;
    notes[0].vibrato_hz=Some(13.);
    assert!(plan(&notes).is_err());
    Ok(())
}

#[test]
fn melisma_measures_each_vowel_segment() -> Result<()> {
    for (a,b) in [(60.,67.),(67.,60.)] {
        let words:Vec<PhraseNote>=serde_json::from_value(json!([{"label":"啊","start":0,
            "pitch":a,"length":960,"melisma":[[480,b]]}]))?;
        for mode in ["准音","颤音","滑音","静音"] {
            let points:Vec<_>=(0..50).map(|i|{
                let p=if i<25 {a} else {b};
                let f=match mode {
                    "颤音"=>p+0.3*(i as f64).sin(),
                    "滑音"=>a+(b-a)*((i as f64-20.)/10.).clamp(0.,1.),
                    _=>p,
                };
                json!([i*80,f,if mode=="静音" && i>=25 {0.}else{0.95}])
            }).collect();
            let guide=json!({"from":0,"sample_rate":8000,"points":points});
            let plan=phrase_plan(&words,&[0.2;4000],&guide,7,"sha",&Default::default(),false)?;
            if mode=="静音" {
                assert!(plan["operations"].is_null() && plan["syllables"][0]["issue"].is_string());
            } else {
                assert_eq!(plan["operations"].as_array().unwrap().len(),1);
                if mode=="准音" {
                    assert_eq!(plan["operations"][0]["semitones"],0);
                    assert!(plan["operations"][0]["tuning"]["curve"].as_array().unwrap().iter().all(|p|p[1]==0));
                }
            }
        }
    }
    Ok(())
}

#[test]
fn melisma_rejects_actual_silent_tail() -> Result<()> {
    let mono:Vec<_>=(0..8000).map(|i|if i<4000 {
        0.25*(std::f32::consts::TAU*220.*i as f32/8000.).sin()
    }else{0.}).collect();
    let guide=pitch_track(&mono,8000,0,0.25)?;
    let words:Vec<PhraseNote>=serde_json::from_value(json!([{"label":"啊","start":0,
        "pitch":57,"length":1920,"vowel_frame":0,"melisma":[[960,64]]}]))?;
    let plan=phrase_plan(&words,&mono,&guide,1,"",&Default::default(),false)?;
    assert!(plan["operations"].is_null() && plan["syllables"][0]["root"].is_number());
    Ok(())
}

#[test]
fn phrase_respects_partial_and_off_grid_boundaries() -> Result<()> {
    let guide=json!({"from":100,"sample_rate":22050,"points":[]});
    let mut notes:Vec<_>=(0..8).map(|i| PhraseNote {
        label:"啊".into(), start:i*480, length:480, ..Default::default()
    }).collect();
    let anchor=100+3*22050+1;
    notes[1].from_frame=Some(anchor);
    notes[3].from_frame=Some(anchor+2*882);
    let mono=vec![0.2;4*22050];
    let plan=|notes:&[PhraseNote]| phrase_plan(notes,&mono,&guide,1,"",&Default::default(),false);
    let result=plan(&notes)?;
    let rows=&result["syllables"];
    assert_eq!(rows[0]["to_frame"],anchor);
    assert_eq!(rows[1]["from_frame"],anchor);
    assert_eq!(rows[2]["from_frame"],anchor+882);
    assert_eq!(rows[3]["from_frame"],anchor+2*882);
    notes[3].from_frame=Some(anchor+2*882-1);
    assert!(plan(&notes).is_err());
    Ok(())
}

#[test]
fn phrase_fit_respects_global_and_local_stretch_limits() -> Result<()> {
    use super::song::{TimeMap, TimingPoint};
    let guide=json!({"from":0,"sample_rate":48000,"points":[]});
    let notes=[PhraseNote {label:"唱".into(),length:180,..Default::default()}];
    let slow=TimeMap {bpm_tenths:300,micros_per_quarter:2_000_000,..Default::default()};
    let mixed=TimeMap {points:[TimingPoint {tick:96,micros_per_quarter:2_000_000,
        time_sig_num:4,time_sig_den:4}].into(),..Default::default()};
    for timing in [slow,mixed] {
        let plan=phrase_plan(&notes,&[0.2;2970],&guide,1,"",&timing,true)?;
        assert_eq!(plan["operations"][0]["length"],118);
        assert_eq!(plan["syllables"][0]["shortened"],true);
    }
    let change=TimeMap {bpm_tenths:300,micros_per_quarter:2_000_000,
        points:[TimingPoint {tick:1,micros_per_quarter:500_000,
            time_sig_num:4,time_sig_den:4}].into(),..Default::default()};
    let guide=json!({"from":0,"sample_rate":8000,"points":[]});
    let plan=phrase_plan(&notes,&[0.2;320],&guide,1,"",&change,true)?;
    assert_eq!(plan["operations"][0]["length"],71);
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct Segment {
    from_frame: u64,
    to_frame: u64,
    f0_hz: Option<f32>,
    confidence: f32,
    feature: String,
    onset_strength: f64,
}

fn read(path: &Path, rate: u32, start: u64, end: u64) -> Result<(Vec<f32>,f32)> {
    let mut mono = Vec::new();
    let mut peak = 0_f32;
    reference_audio::read_audio_frames(path, start, end - start, |block, sr, channels| {
        ensure(
            sr == rate && block.iter().all(|s| s.is_finite()),
            "采样率已变化或采样值无效",
        )?;
        for frame in block.chunks_exact(channels) {
            peak = frame.iter().fold(peak, |p, v| p.max(v.abs()));
            mono.push(frame.iter().sum::<f32>() / channels as f32);
        }
        Ok(())
    })?;
    ensure(mono.len() as u64 == end - start, "音频帧数已变化")?;
    Ok((mono,peak))
}

// 以源帧为坐标，静音与低可信帧保留空音高，避免把气声强行量化到音阶。
fn pitch_track(mono: &[f32], rate: u32, start: u64, peak: f32) -> Result<Value> {
    let step = (rate / 12000).max(1) as usize;
    let sr = (rate as f64 / step as f64).round() as usize;
    let window = sr * 48 / 1000;
    let input: Vec<_> = mono.chunks_exact(step)
        .map(|block| block.iter().sum::<f32>() / step as f32).collect();
    let mut detector = YinDetector::<f32>::new(window, window / 2)?.with_absolute_threshold(0.16);
    // 短元音在 48 ms 窗内可能混入辅音，中心短窗的归一化相关作为第二证据。
    let width = sr * 32 / 1000;
    let mut short = McLeodDetector::<f32>::new(width, width / 2)?.with_clarity_threshold(0.72);
    let mut points = Vec::new();
    let mut voiced = Vec::new();
    let mut audible = 0;
    for offset in (0..=input.len().saturating_sub(window)).step_by(sr/100) {
        let Some(samples) = input.get(offset..offset + window) else { break };
        let rms = (samples.iter().map(|v| v*v).sum::<f32>()/window as f32).sqrt();
        let pitch = if rms < 0.001 { None } else {
            audible += 1;
            let center = (window - width) / 2;
            let fallback = short.detect(&samples[center..center+width], sr as u32)
                .filter(|p| (65.0..=1250.0).contains(&p.frequency) && p.clarity >= 0.72);
            let base = detector.detect(samples, sr as u32)
                .filter(|p| (55.0..=1600.0).contains(&p.frequency) && p.clarity >= 0.75);
            match (base, fallback) {
                (Some(a), Some(b)) if b.clarity > a.clarity + 0.04 => Some(b),
                (base, fallback) => base.or(fallback),
            }
        };
        let frame = start + ((offset + window / 2) * step) as u64;
        let midi = pitch.as_ref().map(|p| (6900. + 1200. * (p.frequency / 440.).log2()).round() / 100.);
        let clarity = pitch.map_or(0., |p| (p.clarity * 100.).round() / 100.);
        if let Some(p) = midi { voiced.push(p); }
        points.push(json!([frame,midi,clarity]));
    }
    voiced.sort_unstable_by(f32::total_cmp);
    let median = voiced.get(voiced.len()/2).copied();
    let consistent = median.map_or(0, |root| voiced.iter().filter(|p| (**p-root).abs()<1.).count());
    let confidence = consistent as f64 / audible.max(1) as f64;
    let root = median.filter(|_| consistent >= 3 && confidence >= 0.35);
    let end = start + mono.len() as u64;
    let zeros = mono.windows(2).enumerate().filter(|(_,w)| (w[0]<0.) != (w[1]<0.))
        .map(|(i,_)| start + i as u64 + 1).collect::<Vec<_>>();
    let range = u64::from(rate) / 200;
    let left = zeros.first().copied().filter(|f| f-start<=range).unwrap_or(start);
    let right = zeros.last().copied().filter(|f| end-f<=range && *f>left).unwrap_or(end);
    let peaks: Vec<_> = mono.chunks(mono.len().div_ceil(1200).max(1)).map(|x| {
        let (lo,hi) = x.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo,hi),&v| (lo.min(v),hi.max(v)));
        [(lo*32767.).round() as i32, (hi*32767.).round() as i32]
    }).collect();
    Ok(json!({"points":points, "peaks":peaks, "from":start, "to":end, "sample_rate":rate,
        "root":root,"confidence":confidence,"zero_range":[left,right],
        "normalization_db": (peak>0.).then(|| (-1.0-20.0*peak.log10()).clamp(-100.,24.))}))
}

fn analyze(path: &Path, rate: u32, start: u64, end: u64) -> Result<Vec<Segment>> {
    let hop = (rate / 100) as usize;
    let (mono,_) = read(path, rate, start, end)?;
    let env: Vec<_> = mono
        .chunks(hop)
        .map(|frame| {
            (frame.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / frame.len() as f64).sqrt()
        })
        .collect();
    let mut hits = super::analysis::source_onsets(&env);
    // 低音的短窗能量随相位周期波动，要求起音相对前窗至少上升 1 dB。
    hits.retain(|&(i, _)| i == 0 || env[i] > env[i-1] * 10f64.powf(1./20.));
    if let Some(first) = hits.first_mut().filter(|h| h.0 < 3) { first.0 = 0; }
    if hits.first().is_none_or(|h| h.0 > 0) {
        hits.insert(0, (0, 0.));
    }
    hits.push((env.len(), 0.));
    let step = (rate / 12000).max(1) as usize;
    let sr = rate as f32 / step as f32;
    let window = (sr * 0.048).round() as usize;
    let mut detector = YinDetector::<f32>::new(window, window / 2)?.with_absolute_threshold(0.16);
    let mut segments = Vec::new();
    for pair in hits.windows(2) {
        let a = pair[0].0 * hop;
        let b = (pair[1].0 * hop).min(mono.len());
        let peak = env[pair[0].0..pair[1].0].iter().copied().fold(0., f64::max);
        let mut pitches = vec![];
        let mut count = 0;
        if peak >= 0.001 && b - a >= window * step {
            let samples: Vec<_> = mono[a..b]
                .chunks_exact(step)
                .map(|s| s.iter().sum::<f32>() / step as f32)
                .collect();
            let stride = (window / 2).max(samples.len() / 80);
            for frame in samples.windows(window).step_by(stride) {
                if frame.iter().map(|s| s * s).sum::<f32>() < window as f32 * 0.000001 {
                    continue;
                }
                count += 1;
                if let Some(p) = detector
                    .detect(frame, sr.round() as u32)
                    .filter(|p| (55.0..=1600.0).contains(&p.frequency) && p.clarity >= 0.75)
                {
                    pitches.push((p.frequency, p.clarity));
                }
            }
        }
        pitches.sort_unstable_by(|x, y| x.0.total_cmp(&y.0));
        let median = pitches.get(pitches.len() / 2).map(|p| p.0);
        let confidence = median.map_or(0., |hz| {
            pitches
                .iter()
                .filter(|p| (p.0 / hz).log2().abs() < 1. / 12.)
                .map(|p| p.1)
                .sum::<f32>()
                / count as f32
        });
        let f0_hz = median.filter(|_| confidence >= 0.45);
        let feature = if peak < 0.001 {
            "silence"
        } else if f0_hz.is_none() {
            "unpitched"
        } else if (b - a) as f64 >= rate as f64 * 0.35 && confidence >= 0.8 {
            "sustained"
        } else {
            "pitched"
        };
        segments.push(Segment {
            from_frame: start + a as u64,
            to_frame: start + b as u64,
            f0_hz,
            confidence,
            feature: feature.into(),
            onset_strength: pair[0].1,
        });
    }
    Ok(segments)
}

impl Workbench {
    pub(super) fn map_samples(&self, track:&super::song::Track) -> Result<Vec<super::song::Change>> {
        ensure(!track.drum_pads.is_empty() && track.frozen.is_none(),"请先载入采样或解除冻结")?;
        let mut pads = Vec::new();
        for (&key,pad) in &track.drum_pads {
            let (rate,frames) = self.sample_info(pad)?;
            let mut settings = pad.settings.clone();
            settings.validate(frames)?;
            let root = if let Some(root) = settings.root { root } else {
                let from = settings.start_frame;
                let to = settings.end_frame.unwrap_or(frames).min(from+2*u64::from(rate));
                let path = self.path.with_extension("barstride-audio").join(&pad.file);
                let (mono,peak) = read(&path,rate,from,to)?;
                let guide = pitch_track(&mono,rate,from,peak)?;
                let mid = guide["root"].as_f64().filter(|p|(0.0..=127.).contains(p))
                    .ok_or_else(||format!("采样键 {key} 起音不稳定，请先手动指定根音"))?;
                let root = mid.round() as u8;
                settings.root = Some(root);
                settings.tune_cents += ((f64::from(root)-mid)*100.).round() as i32;
                root
            };
            pads.push((key,root,frames,settings));
        }
        let mut changes = Vec::new();
        for (key,root,frames,mut settings) in pads.iter().cloned() {
            let mut low_key = 0;
            let mut high_key = 127;
            let mut alternate = false;
            for (other,pitch,_,s) in &pads {
                if *other==key || (s.low_velocity,s.high_velocity)!=(settings.low_velocity,settings.high_velocity) { continue; }
                let mid = (root+pitch)/2;
                if *pitch<root { low_key=low_key.max(mid+1); }
                else if *pitch>root { high_key=high_key.min(mid); }
                else { alternate=true; }
            }
            settings.chromatic=true;
            settings.low_key=low_key;
            settings.high_key=high_key;
            settings.round_robin=u8::from(alternate);
            settings.validate(frames)?;
            if track.drum_pads[&key].settings!=settings {
                changes.push(super::song::Change::ConfigureSample{track:track.id,key,frames,settings});
            }
        }
        ensure(!changes.is_empty(),"当前采样已按根音映射")?;
        Ok(changes)
    }
}

impl Query {
    pub(super) fn search(&self, wb: &Workbench, song: &Song, cached_only: bool) -> Result<Value> {
        let limit = self.limit.unwrap_or(20);
        ensure(self.guide_offset.is_none() || self.guide_clip.is_some(), "请指定 MIDI 引导片段")?;
        let mut phrase_notes=self.phrase.clone();
        if let Some(id)=self.guide_clip {
            let words=phrase_notes.as_mut().ok_or("使用 MIDI 引导时请传入歌词")?;
            follow_guide(words,&guide_notes(song,id,self.guide_offset.unwrap_or_default())?)?;
        }
        ensure(
            (1..=100).contains(&limit)
                && self.target_pitch.is_none_or(|p| (0.0..=127.0).contains(&p))
                && self.target_seconds.is_none_or(|s| s > 0. && s <= 720.)
                && self
                    .max_semitones
                    .is_none_or(|n| (0.0..=24.0).contains(&n) && self.target_pitch.is_some())
                && self.nominal_pitch.is_none_or(|n| n <= 127)
                && self
                    .feature
                    .as_deref()
                    .is_none_or(|f| matches!(f, "pitched" | "sustained" | "unpitched" | "silence")),
            "检索参数无效",
        )?;
        ensure(self.label.as_deref().is_none_or(valid_label), "检索字词限 1–48 个字符")?;
        let ids = self.clips.clone().unwrap_or_else(|| {
            song.tracks
                .iter()
                .flat_map(|t| t.audio_clips.iter().filter(|c|self.label.as_ref().is_none_or(|q|c.label.contains(q))).map(|c| c.id))
                .collect()
        });
        ensure(
            (ids.len()<=512 && (!ids.is_empty() || self.label.is_some()))
                && ids.iter().collect::<BTreeSet<_>>().len() == ids.len(),
            "请选择 1–512 个不同音频片段",
        )?;
        ensure(
            ids.len() == 1
                || self.from_frame.is_none()
                    && self.to_frame.is_none()
                    && self.nominal_pitch.is_none(),
            "帧区间与标称音高限单片段查询",
        )?;
        let dir = wb.path.with_extension("barstride-audio");
        let mut verified = BTreeSet::new();
        let mut matches = Vec::new();
        let mut cache_hits = 0;
        let mut cuts = Vec::new();
        let single = ids.len() == 1;
        ensure(self.curve_offset.is_none() || single, "调音曲线分页限一个片段")?;
        let mut curve_page = None;
        let mut contour = None;
        let mut phrase = None;
        let mut seconds = 0.;
        let mut frames = 0;
        for id in ids {
            let (track, c) = song.audio_clip(id).ok_or("未找到音频片段")?;
            if self.label.as_ref().is_some_and(|q|!c.label.contains(q)) { continue; }
            if let Some(offset)=self.curve_offset {
                let curve = &c.tuning.curve;
                ensure(offset<=curve.len(), "曲线分页起点超过点数")?;
                let end = curve.len().min(offset+256);
                curve_page = Some(json!({"offset":offset,"total":curve.len(),"points":&curve[offset..end],
                    "next_offset":(end<curve.len()).then_some(end)}));
                if self.contour!=Some(true) && self.phrase.is_none() { continue; }
            }
            let sha = hash(song, &c.file)?;
            let lo = self.from_frame.unwrap_or(c.offset);
            let hi = self.to_frame.unwrap_or(c.offset + c.frames);
            ensure(
                c.offset <= lo && lo < hi && hi <= c.offset + c.frames,
                "查询超出片段源帧区间",
            )?;
            seconds += (hi - lo) as f64 / c.sample_rate as f64;
            frames += hi - lo;
            ensure(
                seconds <= 180.001 && frames <= 180 * 96000,
                "请按片段或源帧区间分批检索，每次最多 180 秒、1728 万帧",
            )?;
            let path = dir.join(&c.file);
            if verified.insert(&c.file) {
                ensure(file_digest(&path)?.0 == sha, "音频素材已变化，请重新校验")?;
            }
            if self.contour == Some(true) || self.phrase.is_some() {
                ensure(!cached_only && single && seconds <= 30.001, "音高曲线限单个片段的 30 秒源区间，脚本缓存查询不生成曲线")?;
                let (mono,peak) = read(&path, c.sample_rate,lo,hi)?;
                let guide = pitch_track(&mono,c.sample_rate,lo,peak)?;
                if let Some(notes) = &phrase_notes {
                    ensure(c.warp.is_empty() && c.loop_ticks.is_none(), "请先渲染回轨再对齐歌词")?;
                    phrase = Some(phrase_plan(notes,&mono,&guide,id,sha,&song.timing(),self.fit_notes==Some(true))?);
                }
                if self.contour == Some(true) { contour = Some(guide); }
            }
            let digest = Sha256::digest(format!("{VERSION}-{sha}-{lo}-{hi}-{}", c.sample_rate));
            let key = format!("index-{}.json", super::project_assets::hex(&digest));
            let file = dir.join(key);
            let parts = if let Some(saved) = fs::symlink_metadata(&file)
                .ok()
                .filter(|meta| meta.is_file() && meta.len() <= 1024 * 1024)
                .and_then(|_| fs::read(&file).ok())
                .and_then(|v| serde_json::from_slice::<Vec<Segment>>(&v).ok())
                .filter(|v| {
                    v.first().is_some_and(|s| s.from_frame == lo)
                        && v.last().is_some_and(|s| s.to_frame == hi)
                        && v.windows(2).all(|w| w[0].to_frame == w[1].from_frame)
                        && v.iter().all(|s| {
                            s.from_frame < s.to_frame
                                && s.f0_hz.is_none_or(|hz| (55.0..=1600.0).contains(&hz))
                        })
                }) {
                cache_hits += 1;
                saved
            } else {
                ensure(
                    !cached_only,
                    "请先用 search_audio 对相同片段和源帧区间建立索引",
                )?;
                let parts = analyze(&path, c.sample_rate, lo, hi)?;
                write_file(&file, |f| Ok(serde_json::to_writer(f, &parts)?))?;
                parts
            };
            if single {
                cuts.extend(parts.iter().skip(1).map(|p| p.from_frame));
            }
            for part in parts {
                let pitch = part.f0_hz.map(|f| 69. + 12. * (f64::from(f) / 440.).log2());
                let shift = self.target_pitch.zip(pitch).map(|(target, p)| target - p);
                if self.voiced.is_some_and(|v| v != pitch.is_some())
                    || self.feature.as_ref().is_some_and(|f| f != &part.feature)
                    || self.target_pitch.is_some()
                        && shift.is_none_or(|d| d.abs() > self.max_semitones.unwrap_or(24.))
                {
                    continue;
                }
                let duration = (part.to_frame - part.from_frame) as f64 / c.sample_rate as f64;
                let ratio = self.target_seconds.map(|s| s / duration);
                if ratio.is_some_and(|r| !(0.25..=4.).contains(&r)) {
                    continue;
                }
                let score = shift.unwrap_or_default().abs() + ratio.unwrap_or(1.).log2().abs() * 4.;
                let note = pitch.map(|p| {
                    let m = p.round() as usize;
                    note_name(m)
                });
                let mut row = serde_json::to_value(&part)?;
                row.as_object_mut().unwrap().extend(json!({"clip":id,"label":c.label,"track":track.id,"sha256":sha,"sample_rate":c.sample_rate,"duration_s":duration,
                    "start_s":(part.from_frame-c.offset) as f64/c.sample_rate as f64,"end_s":(part.to_frame-c.offset) as f64/c.sample_rate as f64,
                    "voiced":pitch.is_some(),"note":note,"pitch":pitch,"semitones":shift.map(|s|s.round() as i32),
                    "tuning":shift.map(|s| json!({"cents":((s-s.round())*100.).round() as i32})),"stretch_ratio":ratio,
                    "nominal_delta":pitch.zip(self.nominal_pitch).map(|(p,key)|p-f64::from(key)),"locked":song.clip_agent_locked(id) || track.frozen.is_some()}).as_object().unwrap().clone());
                matches.push((score, row));
            }
        }
        matches.sort_by(|a, b| a.0.total_cmp(&b.0));
        let total = matches.len();
        let offset = self.offset.unwrap_or(0);
        let rows: Vec<_> = matches
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|m| m.1)
            .collect();
        let next = offset.saturating_add(rows.len());
        let summary = contour.as_mut().map(|data| {
            let points = data["points"].take();
            let summary = json!({"root":data["root"],"confidence":data["confidence"],"zero_range":data["zero_range"]});
            (points,summary)
        });
        Ok(json!({"algorithm":VERSION,"curve_page":curve_page,"phrase":phrase,"contour":summary.as_ref().map(|pair|&pair.0),
            "region":summary.as_ref().map(|pair|&pair.1), "cuts":cuts,"cache_hits":cache_hits,
            "total":total,"next_offset":(next<total).then_some(next),"matches":rows}))
    }
}
pub struct VoiceSource {
    clip: Option<u32>,
    timing: super::song::TimeMap,
    verify: Option<(std::path::PathBuf,String)>,
    skip: u64,
    path: std::path::PathBuf,
    rate: u32,
    start: u64,
    end: u64,
}

impl VoiceSource {
    pub fn analyze(self, phrase: Option<Vec<PhraseNote>>) -> Result<Value> {
        if let Some((path,sha)) = &self.verify {
            ensure(file_digest(path)?.0 == *sha, "音频素材已变化，请重新校验")?;
        }
        let (mono,peak) = read(&self.path, self.rate, self.skip+self.start, self.skip+self.end)?;
        let mut guide = pitch_track(&mono, self.rate, self.start,peak)?;
        if let Some(notes)=phrase {
            let (_,sha)=self.verify.ok_or("请选择原声片段")?;
            guide["phrase"]=phrase_plan(&notes,&mono,&guide,self.clip.ok_or("请选择原声片段")?,&sha,&self.timing,false)?;
        }
        Ok(guide)
    }
}

impl super::session::StudioSession {
    pub fn voice_guides(&self, clip:Option<u32>, offset:usize) -> Result<Value> {
        let song=&self.workbench.project;
        if let Some(id)=clip {
            let notes=guide_notes(song,id,offset)?;
            return Ok(json!([{"clip":id,"name":song.clip(id).unwrap().0.name,"notes":notes}]));
        }
        let mut guides=Vec::new();
        for track in &song.tracks {
            for c in &track.clips {
                if !song.pattern(c).notes.is_empty() {
                    guides.push(json!({"clip":c.id,"name":track.name,"notes":[]}));
                }
            }
        }
        Ok(Value::Array(guides))
    }

    pub fn voice_source(&self, clip: Option<u32>, pad: Option<(u32,u8)>, from: u64, to: u64, rendered: bool) -> Result<VoiceSource> {
        let wb = &self.workbench;
        let source = match (clip,pad) {
            (Some(id),None) => wb.project.audio_clip(id).ok_or("未找到音频片段")?.1.clone(),
            (None,Some((track,key))) if !rendered => wb.pad_audio(track,key)?,
            _ => return Err("请选择单个音频片段或已载入的采样".into()),
        };
        let path = wb.path.with_extension("barstride-audio").join(&source.file);
        let verify = if clip.is_some() { Some((path.clone(),hash(&wb.project,&source.file)?.to_owned())) } else { None };
        let cached = if rendered { wb.engine.prepared_audio(&wb.project,&source)? } else { None };
        let (start,limit,skip,path) = if let Some((frames,skip,path,_)) = cached { (0,frames,skip,path) }
            else if pad.is_some() { (0,source.source_frames,0,path) }
            else { (source.offset,source.offset+source.frames,0,path) };
        ensure(from >= start && from < to && to <= limit && to-from <= u64::from(source.sample_rate)*30, "请在素材内选择不超过 30 秒的区间")?;
        Ok(VoiceSource { clip:clip.filter(|_|!rendered && source.warp.is_empty() && source.loop_ticks.is_none()), timing:wb.project.timing(), path, verify, skip, rate:source.sample_rate, start:from, end:to })
    }

    pub fn search_audio(&self, query: Query) -> Result<Value> {
        query.search(&self.workbench, &self.workbench.project, false)
    }
}
