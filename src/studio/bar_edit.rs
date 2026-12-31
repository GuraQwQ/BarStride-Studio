//! 全轨时间编辑按原工程的半开区间投影，所有对象共用同一份切分表。
use super::super::song::{
    AudioClip, AutomationCurve, AutomationPoint, MidiControlEvent, MidiController, ParamTarget, Song, TimeMap,
    TimingPoint,
};
use crate::project::{Result, ensure};
use std::{collections::{BTreeMap, HashSet}, ops::Range, sync::Arc};

#[derive(schemars::JsonSchema, serde::Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Insert,
    Delete,
    Copy,
    Move,
    Replace,
}

struct Span {
    source: Range<u32>,
    at: u32,
    copy: bool,
}

impl Span {
    fn map(&self, tick: u32) -> u32 {
        self.at + (tick - self.source.start)
    }
    fn overlap(&self, start: u32, end: u32) -> Option<Range<u32>> {
        let r = start.max(self.source.start)..end.min(self.source.end);
        (!r.is_empty()).then_some(r)
    }

    fn audio_tick(&self, tick: u32, map: &TimeMap, shift: i128) -> u32 {
        if self.at == self.source.start || shift == 0 {
            self.map(tick)
        } else {
            let clock = map.clock_units(i128::from(tick) * 600, 1) + shift;
            let (units, divisor) = map.tick_units(clock, 1);
            ((units + 300 * divisor) / (600 * divisor)) as u32
        }
    }

    fn move_audio(&self, clip: &mut AudioClip, map: &TimeMap, shift: i128) -> Result<()> {
        if self.at == self.source.start || shift == 0 {
            clip.start = self.map(clip.start);
            return Ok(());
        }
        ensure(clip.stretch_ticks.is_none() && clip.loop_ticks.is_none(),
            "跨变速移动循环或拉伸音频请使用全轨小节重排")?;
        let rate = clip.sample_rate;
        let clock = clip.clock_start(map) + shift * i128::from(rate);
        let (units, divisor) = map.tick_units(clock.max(0), rate);
        clip.start = self.audio_tick(clip.start, map, shift);
        let remainder = (units + divisor / 2) / divisor - i128::from(clip.start) * 600 * i128::from(rate);
        ensure(remainder.abs() < 3000 * i128::from(crate::project::TICKS_PER_BEAT), "移动后无法无损表示录音起点，请调整区间")?;
        clip.start_remainder = remainder as i32;
        Ok(())
    }
}

fn meter(map: &TimeMap, tick: u32) -> TimingPoint {
    map.points
        .iter()
        .rev()
        .find(|p| p.tick <= tick)
        .copied()
        .unwrap_or(TimingPoint {
            tick: 0,
            micros_per_quarter: map.micros_per_quarter,
            time_sig_num: map.numerator,
            time_sig_den: map.denominator,
        })
}

fn curve(
    map: &TimeMap,
    spans: &[Span],
    lane: &mut Vec<AutomationPoint>,
    switched: bool,
) -> Result<()> {
    if lane.is_empty() {
        return Ok(());
    }
    let old = std::mem::take(lane);
    for s in spans {
        let start = s.source.start;
        let end = s.source.end;
        let edge = |tick| {
            if switched {
                let i = old.partition_point(|p| p.tick <= tick).saturating_sub(1);
                return Ok(AutomationPoint {
                    tick,
                    curve: AutomationCurve::Step,
                    ..old[i]
                });
            }
            super::super::automation_write::boundary(map, &old, old[0].value, tick)
        };
        if (s.at > 0 || start > 0) && !old.iter().any(|p| p.tick == start) {
            lane.push(AutomationPoint {
                tick: s.at,
                ..edge(start)?
            });
        }
        lane.extend(
            old.iter()
                .filter(|p| s.source.contains(&p.tick) || (end == map.end_tick() && p.tick == end))
                .map(|p| AutomationPoint {
                    tick: s.map(p.tick),
                    ..*p
                }),
        );
        if end < map.end_tick() {
            let tick = s.map(end - 1);
            if lane.last().is_none_or(|p| p.tick != tick) {
                lane.push(AutomationPoint {
                    tick,
                    ..edge(end - 1)?
                });
            }
            lane.last_mut().unwrap().curve = AutomationCurve::Step;
        }
    }
    Ok(())
}

pub(super) fn edit(
    song: &mut Song,
    action: Action,
    first: u32,
    last: u32,
    before: Option<u32>,
) -> Result<BTreeMap<u32, u32>> {
    use Action::*;
    let map = song.timing();
    ensure(
        first > 0 && first <= last && last <= map.last_bar(),
        "无效的小节范围",
    )?;
    let range = map.bars(first, last);
    let (a, b, end) = (range.start, range.end, map.end_tick());
    ensure(a < b && b < end, "请选择完整小节")?;
    let mut spans = Vec::new();
    let mut at = 0;
    let mut push = |start: u32, stop: u32, copy, gap| {
        at += gap;
        if start < stop {
            spans.push(Span {
                source: start..stop,
                at,
                copy,
            });
            at += stop - start;
        }
    };
    if matches!(action, Insert | Delete) {
        ensure(before.is_none(), "插入或删除不需要目标小节")?;
        push(0, a, false, 0);
        if matches!(action, Insert) {
            let m = meter(&map, a);
            let gap = (last - first + 1)
                .checked_mul(crate::project::TICKS_PER_BEAT * 4 * m.time_sig_num / m.time_sig_den)
                .filter(|n| *n < end)
                .ok_or("插入长度超出时间轴")?;
            push(a, end, false, gap);
        } else {
            push(b, end, false, 0);
        }
    } else {
        let bar = before
            .filter(|t| *t > 0 && *t <= map.last_bar())
            .ok_or("请选择目标小节")?;
        let dest = map.before_bar(bar);
        match action {
            Copy | Replace => {
                let after = if matches!(action, Replace) {
                    ensure(
                        bar.saturating_add(last - first) < map.last_bar(),
                        "替换范围超出时间轴",
                    )?;
                    map.before_bar(bar + last - first + 1)
                } else {
                    dest
                };
                push(0, dest, false, 0);
                push(a, b, true, 0);
                push(after, end, false, 0);
            }
            Move if dest < a => {
                push(0, dest, false, 0);
                push(a, b, false, 0);
                push(dest, a, false, 0);
                push(b, end, false, 0);
            }
            Move => {
                ensure(dest > b, "移入位置不能在原范围内或紧邻原段尾")?;
                push(0, a, false, 0);
                push(b, dest, false, 0);
                push(a, b, false, 0);
                push(dest, end, false, 0);
            }
            _ => unreachable!(),
        }
    }
    // 段首恢复源小节的速度与拍号，避免移动一个变速段改变其后所有内容。
    let mut clock = Vec::new();
    if matches!(action, Insert) {
        clock.push(TimingPoint {
            tick: a,
            ..meter(&map, a)
        });
    }
    let mut explicit = HashSet::new();
    for span in &spans {
        if map.points.iter().any(|p| p.tick == span.source.start) {
            explicit.insert(span.at);
        }
        clock.push(TimingPoint {
            tick: span.at,
            ..meter(&map, span.source.start)
        });
        for p in map
            .points
            .iter()
            .filter(|p| p.tick > span.source.start && p.tick < span.source.end)
        {
            explicit.insert(span.map(p.tick));
            clock.push(TimingPoint {
                tick: span.map(p.tick),
                ..*p
            });
        }
    }
    clock.sort_by_key(|p| p.tick);
    clock.dedup_by(|b, a| {
        !explicit.contains(&b.tick)
            && b.time_sig_num == a.time_sig_num
            && b.time_sig_den == a.time_sig_den
            && b.micros_per_quarter == a.micros_per_quarter
    });
    let base = clock.remove(0);
    song.import_timing(base, clock)?;
    let timing = song.timing();
    for s in &spans {
        ensure(
            timing.before_bar(timing.bar_at(s.at)) == s.at,
            "切分会造成不完整小节，请先调整变拍位置",
        )?;
    }
    for item in &mut song.automation_clips {
        item.remap(|_,start, end| {
            let mut positions = Vec::new();
            for span in &spans {
                if span.overlap(start, end + 1).is_none() {
                    continue;
                }
                ensure(
                    span.source.start <= start
                        && (span.source.end == map.end_tick() || span.source.end > end + 1),
                    "切点穿过联动自动化片段，请先解除关联",
                )?;
                positions.push(span.map(start));
            }
            Ok(positions)
        })?;
    }
    let mut seen = HashSet::new();
    for section in std::mem::take(&mut song.sections) {
        let (from, to) = section.bar_range();
        let r = map.bars(from, to);
        for s in &spans {
            if let Some(part) = s.overlap(r.start, r.end) {
                let mut out = section.clone();
                out.id = id(song, &mut seen, s, section.id)?;
                out.start_bar = timing.bar_at(s.map(part.start));
                out.bars = map.bar_at(part.end - 1) - map.bar_at(part.start) + 1;
                if part.start > r.start
                    && let Some(text) = &section.chords
                {
                    let text = text.trim().trim_matches('|').trim();
                    let mut bars: Vec<_> = if text.contains('|') {
                        text.split('|').map(str::trim).collect()
                    } else {
                        text.split_whitespace().collect()
                    };
                    let offset = (map.bar_at(part.start) - section.start_bar) as usize % bars.len();
                    bars.rotate_left(offset);
                    out.chords = Some(bars.join("|"));
                }
                song.sections.push(out);
            }
        }
    }
    song.sections.sort_by_key(|s| s.start_bar);
    for m in std::mem::take(&mut song.layout.markers) {
        for s in &spans {
            if let Some(part) = s.overlap(m.start, m.end.unwrap_or(m.start + 1)) {
                let mut out = m.clone();
                out.id = id(song, &mut seen, s, m.id)?;
                out.start = s.map(part.start);
                out.end = m.end.map(|_| s.map(part.end));
                song.layout.markers.push(out);
            }
        }
    }
    project_tracks(song, map, spans, seen, None)
}

fn id(song: &mut Song, seen: &mut HashSet<u32>, span: &Span, old: u32)->Result<u32> {
        if span.copy || !seen.insert(old) {
            song.allocate()
        } else {
            Ok(old)
        }
    }

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all="snake_case")]
pub enum RangeMode { Split, Erase, Insert, RippleDelete, Duplicate }

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RangeEdit {
    pub tracks: Vec<u32>,
    pub start:u32,
    pub end:u32,
    pub mode:RangeMode,
}

impl RangeEdit {
    pub(crate) fn apply(&self,song:&mut Song)->Result<()> {
        use RangeMode::*;
        let map=song.timing();
        let (a,b,limit)=(self.start,self.end,map.end_tick());
        ensure(a<b && b<=limit && (1..=128).contains(&self.tracks.len()),"请选择 1–128 轨和有效的区间")?;
        let tracks: HashSet<_>=self.tracks.iter().copied().collect();
        ensure(tracks.len()==self.tracks.len(),"区间编辑轨道重复")?;
        let before=song.clone();
        for id in &tracks {
            let t=song.tracks.iter().find(|t|t.id==*id).ok_or("区间编辑缺少轨道")?;
            ensure(t.frozen.is_none() && !t.clips.iter().any(|c|song.clip_agent_locked(c.id))
                && !t.audio_clips.iter().any(|c|song.clip_agent_locked(c.id)),"请排除冻结或受保护的轨道")?;
            if matches!(self.mode,Insert|RippleDelete|Duplicate)
                && map.points.iter().any(|p|p.tick>a) && !t.audio_clips.is_empty()
                && (!t.automation.is_empty() || !t.mix_automation.is_empty() || !t.detached_automation.is_empty()) {
                return Err("带自动化的录音跨变速移动请使用全轨小节重排".into());
            }
        }
        let mut spans=Vec::new();
        let mut add=|source:Range<u32>,at:u32,copy:bool| {
            if !source.is_empty(){spans.push(Span{source,at,copy});}
        };
        add(0..a,0,false);
        if matches!(self.mode,Split|Duplicate){add(a..b,a,false);}
        if self.mode==Duplicate {add(a..b,b,true);}
        match self.mode {
            Insert=>add(a..limit,b,false),
            RippleDelete=>add(b..limit,a,false),
            Duplicate=>add(b..limit,b.checked_add(b-a).ok_or("复制超出时间轴")?,false),
            _=>add(b..limit,b,false),
        }
        if self.mode!=Split {
            for item in &mut song.automation_clips {
                item.remap(|track,start,end|{
                    if !tracks.contains(&track){return Ok(vec![start]);}
                    let mut moved=Vec::new();
                    for span in &spans {
                        if span.overlap(start,end+1).is_none(){continue;}
                        ensure(span.source.start<=start && end<span.source.end,"区间切过联动自动化，请先解除关联")?;
                        moved.push(span.map(start));
                    }
                    Ok(moved)
                })?;
            }
        }
        project_tracks(song,map,spans,HashSet::new(),Some((&tracks,&before,self.mode)))?;
        song.validate()
    }
}

fn project_tracks(song:&mut Song,map:TimeMap,spans:Vec<Span>,mut seen:HashSet<u32>,
    scope:Option<(&HashSet<u32>,&Song,RangeMode)>)->Result<BTreeMap<u32,u32>> {
    // 复制的副本和其后的原录音必须平移同一段实际时长，不能分别套用目的地的速度。
    let shift = spans.iter().find(|s| scope.is_some() && s.at != s.source.start
        && map.points.iter().any(|p| p.tick > s.at.min(s.source.start)))
        .map_or(0, |s| map.clock_units(i128::from(s.at) * 600, 1)
            - map.clock_units(i128::from(s.source.start) * 600, 1));
    let mut pieces=BTreeMap::new();
    let mut locks = Vec::new();
    let mut copies = BTreeMap::new();
    for index in 0..song.tracks.len() {
        if scope.is_some_and(|(ids,_,_)|!ids.contains(&song.tracks[index].id)){continue;}
        let mut track = song.tracks[index].clone();
        let mut controls: Vec<_> = track
            .clips
            .iter()
            .flat_map(|c| {
                song.pattern(c)
                    .midi_controls
                    .iter()
                    .map(move |e| MidiControlEvent {
                        tick: c.start + e.tick,
                        ..*e
                    })
            })
            .collect();
        controls.sort_by_key(|e| e.tick);
        for clip in std::mem::take(&mut track.clips) {
            let pattern = song.pattern(&clip).clone();
            let locked = song.clip_agent_locked(clip.id);
            if locked {
                song.set_clip_agent_lock(clip.id, false)?;
            }
            for s in &spans {
                let Some(part) = s.overlap(clip.start, clip.start + pattern.length) else {
                    continue;
                };
                let mut out = clip;
                out.id = id(song, &mut seen, s, clip.id)?;
                out.start = s.map(part.start);
                if locked {
                    locks.push(out.id);
                }
                let r = part.start - clip.start..part.end - clip.start;
                if r.len() != pattern.length as usize {
                    let mut p = pattern.clone();
                    p.id = song.allocate()?;
                    let mut remap=BTreeMap::new();
                    p.length = r.len() as u32;
                    p.notes
                        .retain(|n| n.start < r.end && n.start + n.length > r.start);
                    let original=std::mem::take(&mut p.expression);
                    for n in &mut p.notes {
                        let old=n.id;
                        n.id = song.allocate()?;
                        let start = n.start.max(r.start);
                        n.length = (n.start + n.length).min(r.end) - start;
                        if p.step_grid.is_some() {remap.insert(old,n.id);}
                        if let Some(curve)=original.get(&old){
                            p.expression.insert(n.id,curve.slice(start-n.start,n.length));
                        }
                        n.start = start - r.start;
                    }
                    if let Some(binding)=&mut p.step_grid {
                        binding.slice(r.clone(),&remap,&pattern)?;
                    }
                    crate::studio::midi_chain::preserve_slice(&pattern, &mut p, r.clone())?;
                    p.midi_controls.retain(|e| r.contains(&e.tick));
                    for e in &mut p.midi_controls {
                        e.tick -= r.start;
                    }
                    out.pattern = p.id;
                    song.patterns.push(Arc::new(p));
                }
                track.clips.push(out);
            }
        }
        for clip in std::mem::take(&mut track.audio_clips) {
            let finish = clip.start + clip.length(&map) as u32;
            let locked = song.clip_agent_locked(clip.id);
            if locked {
                song.set_clip_agent_lock(clip.id, false)?;
            }
            let linked =
                song.layout.takes.iter().any(|l| l.clip == clip.id)
                    || song.layout.comps.iter().any(|c| {
                        c.track == track.id || c.segments.iter().any(|p| p.clip == clip.id)
                    });
            let mut kept = false;
            for s in &spans {
                let Some(part) = s.overlap(clip.start, finish) else {
                    continue;
                };
                if linked && scope.is_none() {
                    ensure(part.start == clip.start && part.end == finish && clip.start_tick() >= f64::from(s.source.start),
                        "小节切点穿过联动录音或选遍，请保留完整片段")?;
                    kept |= !s.copy;
                }
                let mut out = clip.clone();
                if part.start > clip.start {
                    out.fade_in_ms = Default::default();
                }
                if part.end < finish {
                    out.fade_out_ms = Default::default();
                }
                out.trim(part.start, part.end, &map)?;
                out.id = id(song, &mut seen, s, clip.id)?;
                s.move_audio(&mut out, &map, shift)?;
                if linked && scope.is_some(){
                    pieces.insert((clip.id,s.at),out.id);
                }
                if linked && s.copy {
                    copies.insert(clip.id, out.id);
                }
                if locked {
                    locks.push(out.id);
                }
                track.audio_clips.push(out);
            }
            ensure(scope.is_some() || !linked || kept, "小节编辑会移除联动录音或选遍来源，请先调整范围")?;
        }
        if !scope.is_some_and(|(_,_,mode)|mode==RangeMode::Split) {
        for l in &mut track.automation {
            curve(&map, &spans, &mut l.points, false)?;
        }
        for l in track
            .mix_automation
            .iter_mut()
            .chain(&mut track.detached_automation)
        {
            curve(
                &map,
                &spans,
                &mut l.points,
                matches!(l.target, ParamTarget::Mute | ParamTarget::Bypass { .. }),
            )?;
        }
        }
        song.tracks[index] = track;
        // 控制器按通道延续。即使整片段移动，也要追查上一个片段的末值。
        if !controls.is_empty() && !scope.is_some_and(|(_,_,mode)|mode==RangeMode::Split) {
            let track_id = song.tracks[index].id;
            let mut active = std::collections::HashMap::new();
            let mut prior_end = 0;
            for span in &spans {
                if prior_end < span.at {
                    let mut release = Vec::new();
                    for cc in [64, 66] {
                        let controller = MidiController::Cc(cc);
                        if active.get(&controller).is_some_and(|v| *v >= 64) {
                            release.push(MidiControlEvent {
                                tick: 0,
                                controller,
                                value: 0,
                            });
                            active.insert(controller, 0);
                        }
                    }
                    if !release.is_empty() {
                        song.add_midi_take(track_id, prior_end, 1, Vec::new(), release)?;
                    }
                }
                prior_end = span.map(span.source.end);
                let mut original = std::collections::HashMap::new();
                for e in controls.iter().take_while(|e| e.tick < span.source.start) {
                    original.insert(e.controller, e.value);
                }
                let first = song.tracks[index]
                    .clips
                    .iter()
                    .find(|c| c.start == span.at)
                    .copied();
                let mut add = Vec::new();
                for key in active.keys().chain(original.keys()).copied() {
                    if original.get(&key) == active.get(&key)
                        || add.iter().any(|e: &MidiControlEvent| e.controller == key)
                    {
                        continue;
                    }
                    ensure(!key.ordered(), "拼接涉及有序乐器消息，请先按换音位置分段")?;
                    if controls
                        .iter()
                        .any(|e| e.tick == span.source.start && e.controller == key)
                    {
                        continue;
                    }
                    let value = match original.get(&key) {
                        Some(v) => *v,
                        None => match key {
                            MidiController::PitchBend => 8192,
                            MidiController::Cc(7) => 100,
                            MidiController::Cc(10) => 64,
                            MidiController::Cc(11) => 127,
                            MidiController::Cc(1 | 64 | 66 | 67) => 0,
                            _ => {
                                return Err(
                                    "无法推断接缝处的控制器初值，请在原段开头写入控制点".into()
                                );
                            }
                        },
                    };
                    add.push(MidiControlEvent {
                        tick: 0,
                        controller: key,
                        value,
                    });
                }
                if !add.is_empty() {
                    add.sort_by_key(|e| String::from(e.controller));
                    if let Some(c) = first {
                        let p = song.editable_pattern(c.id)?;
                        p.midi_controls.extend(add);
                        p.midi_controls.sort_by_key(|e| e.tick);
                    } else {
                        // 后一段可能以休止开头。踏板松开必须发生在接缝，而非下一次起音。
                        song.add_midi_take(track_id, span.at, 1, Vec::new(), add)?;
                    }
                }
                active = original;
                for e in controls.iter().filter(|e| span.source.contains(&e.tick)) {
                    active.insert(e.controller, e.value);
                }
            }
            song.tracks[index].clips.sort_by_key(|c| c.start);
        }
    }
    if let Some((tracks,before,_))=scope {
        remap_ranges(before,song,tracks,&spans,&pieces,shift)?;
    } else {
    for l in &mut song.master_automation {
        curve(&map, &spans, &mut l.points, false)?;
    }
    for l in song
        .master_mix_automation
        .iter_mut()
        .chain(&mut song.master_detached_automation)
    {
        curve(
            &map,
            &spans,
            &mut l.points,
            matches!(l.target, ParamTarget::Bypass { .. }),
        )?;
    }
    }
    song.collect_patterns();
    for clip in locks {
        song.set_clip_agent_lock(clip, true)?;
    }
    Ok(copies)
}

// 来源和合成轨采用同一张切分表。跨越切点的录音分层按原批次和目标区段重新关联。
fn remap_ranges(before:&Song,song:&mut Song,tracks:&HashSet<u32>,spans:&[Span],
    pieces:&BTreeMap<(u32,u32),u32>,shift:i128)->Result<()> {
    use super::{check_comp,comp_stamp,TakeSegment};
    use sha2::{Sha256,Digest};
    let selected=|clip|before.audio_clip(clip).is_some_and(|(t,_)|tracks.contains(&t.id));
    let mut batches=BTreeMap::new();
    let mut layers=Vec::new();
    let mut first_spans=BTreeMap::new();
    for layer in &before.layout.takes {
        let hit=selected(layer.clip);
        ensure(*batches.entry(&layer.batch).or_insert(hit)==hit,"请一起选择同批录音的所有输入与遍次")?;
        if !hit{layers.push(layer.clone());continue;}

        for span in spans {
            let Some(&clip)=pieces.get(&(layer.clip,span.at)) else {continue};
            let mut part=layer.clone();
            part.clip=clip;
            if *first_spans.entry(&layer.batch).or_insert(span.at)!=span.at {
                part.batch=super::super::project_assets::hex(&Sha256::digest(format!("{}:{}:{}",part.batch,span.at,before.next_id))[..16]);
            }

            layers.push(part);
        }
    }
    song.layout.takes=layers;
    let mut groups=BTreeMap::new();
    let map=before.timing();
    for (i,plan) in before.layout.comps.iter().enumerate() {
        let hit=tracks.contains(&plan.track);
        ensure(*groups.entry(plan.group).or_insert(hit)==hit && plan.segments.iter().all(|seg|selected(seg.clip)==hit),
            "请一起选择联动选遍的来源轨与合成轨")?;
        if !hit{continue;}
        ensure(comp_stamp(before,plan.track,&plan.segments)?==plan.stamp,"原选遍已经手改，请先核对来源")?;
        check_comp(before,plan)?;
        let mut sections=Vec::new();
        for span in spans {
            for seg in &plan.segments {
                if let Some(r)=span.overlap(seg.start,seg.end) {
                    let clip=*pieces.get(&(seg.clip,span.at)).ok_or("选遍分段缺少录音来源")?;
                    sections.push(TakeSegment{clip,start:span.audio_tick(r.start,&map,shift),end:span.audio_tick(r.end,&map,shift)});
                }
            }
        }
        let mut next=plan.clone();
        next.segments=sections;
        song.track_mut(plan.track)?.audio_clips.sort_by_key(|c|c.start);
        check_comp(song,&next)?;
        next.stamp=comp_stamp(song,plan.track,&next.segments)?;
        song.layout.comps[i]=next;
    }
    Ok(())
}
