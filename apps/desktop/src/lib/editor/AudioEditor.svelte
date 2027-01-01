<script lang="ts">
  import { useDisplay } from '../playback.svelte';
  const display = useDisplay();
  import { beatPosition, millisecondsAt, tickAtMilliseconds, type AudioWaveform, type NoteCorrection, type Snapshot, type Clip, type StudioAction, type Timeline } from '../studio';
  import { untrack } from 'svelte';
  import ClipWaveform from './ClipWaveform.svelte';
  import AudioRepair from './AudioRepair.svelte';
  import VoiceEditor from './VoiceEditor.svelte';

  let { picked, clip, analysis, revision, reviewing, timeline, tick, busy, fadeInMs = $bindable(), fadeOutMs = $bindable(), onAct }: {
    analysis:Snapshot['longAnalysis'];
    picked:number[];
    revision:number;
    reviewing:boolean;
    clip: Clip;
    timeline: Timeline;
    tick: number;
    busy: boolean;
    fadeInMs?: number;
    fadeOutMs?: number;
    onAct: (action: StudioAction) => Promise<boolean>;
  } = $props();

  let width = $state(0);
  let height = $state(0);
  let wave = $state.raw<AudioWaveform>();
  let first = $state(0);
  let last = $state(0);
  let gain = $state(0);
  const analyzing=$derived(analysis?.state==='running'||analysis?.state==='cancelling');
  const analyzedPiano = $derived(analysis?.clip === clip.id && analysis.piano);
  let piano = $state(false);
  $effect(() => { void key; piano = analyzedPiano; });
  const frame = (atTick: number) => atTick <= clip.start ? 0 : atTick >= clip.start+clip.length ? audio.sourceLength : Math.max(0, Math.min(audio.sourceLength,
    Math.round((millisecondsAt(atTick, timeline) - origin) * audio.sampleRate / 1000)));
  function longAnalysis(local: boolean) {
    void onAct({kind:'analyze_long',clip:clip.id,piano,redo:local ? region : undefined});
  }
  type Segment = NonNullable<NonNullable<Snapshot['longAnalysis']>['segments']>[number];
  const roles = {lead:'主奏',accompaniment:'伴奏声部',bass:'低音声部',drums:'鼓组'};
  let parts = $state<string[]>(Object.keys(roles));
  let expression = $state(false);
  let pedal = $state(false);
  let selectedSegment = $state<Segment>();
  function chooseSegment(row:Segment) {
    const local = (s:number) => Math.round(tickAtMilliseconds(origin+1000*s,timeline))-clip.start;
    first = Math.max(0,Math.min(clip.length-1,local(row.start_s)));
    last = Math.max(first+1,Math.min(clip.length,local(row.end_s)));
    selectedSegment = row;
    chosen = undefined;
  }
  function reconstruct() {
    if (!sourceKey || reviewing || corrections.length || !parts.length) return;
    void onAct({kind:'propose_batch',expected_revision:revision,expected_candidate:null,groups:[{
      tool:'propose_reconstruction',args:{clip:clip.id,expected_source:sourceKey,
        region_frames:region,
        parts:parts.map(role=>{
          const sustain=pedal && (role==='lead'||role==='accompaniment');
          return {role,performance:role!=='drums' && (expression||sustain)?{dynamics:expression,pedal:sustain}:undefined};
        })}
    }]});
  }
  type Risk = NonNullable<NonNullable<Snapshot['longAnalysis']>['risks']>[number];
  let corrections = $state<{change:NoteCorrection; original?:Risk}[]>([]);
  let chosen = $state<Risk>();
  let drums = $state(false);
  let pitch = $state(60);
  let velocity = $state(90);
  let from = $state(0);
  let to = $state(0.25);
  let initialEnd = $state(0);
  const sourceKey = $derived(analysis?.clip === clip.id && analysis.state === 'ready' && analysis.piano === piano ? analysis.source_id : undefined);
  $effect(() => {
    void sourceKey; void key;
    selectedSegment = undefined;
    chosen = undefined;
    drums = false;
    pitch = 60;
    velocity = 90;
    from = 0;
    to = untrack(() => Math.min(0.25, audio.sourceLength / audio.sampleRate));
    corrections = [];
  });
  function listen(r: Risk) {
    if (!corrections.length) drums = r.drums;
    chosen = r;
    const prior = corrections.find(c => c.change.index === r.index)?.change;
    pitch = prior?.pitch ?? r.pitch;
    velocity = prior?.velocity ?? r.velocity;
    from = prior?.start_s ?? r.start_s;
    const keyEnd = analyzedPiano && r.release_s != null && r.release_s > r.start_s && r.release_s <= r.end_s
      ? r.release_s : r.end_s;
    initialEnd = Math.min(keyEnd, region[1] / audio.sampleRate);
    to = prior?.end_s ?? initialEnd;
    void onAct({kind:'preview_take',clip:clip.id,source_id:sourceKey,
      start:Math.max(clip.start,Math.floor(tickAtMilliseconds(origin+1000*r.start_s-200,timeline))),
      end:Math.min(clip.start+clip.length,Math.ceil(tickAtMilliseconds(origin+1000*r.end_s+200,timeline)))});
  }
  function addNote() {
    chosen = undefined;
    from = Math.max(region[0],frame(Math.max(start,Math.min(end-1,Math.round(tick))))) / audio.sampleRate;
    to = Math.min(from+0.25,region[1]/audio.sampleRate);
  }
  // 只传手改字段，避免把选区截断或估计松键当成手动改时值。
  const edits = $derived.by(() => {
    const change: NoteCorrection = {};
    if (pitch !== chosen?.pitch) change.pitch = pitch;
    if (velocity !== chosen?.velocity) change.velocity = velocity;
    if (from !== chosen?.start_s) change.start_s = from;
    if (!chosen || to !== initialEnd) change.end_s = to;
    return change;
  });
  function queue(remove: boolean) {
    const index = chosen?.index;
    const change = remove ? {index,delete:true} : {index,...edits};
    corrections = [...corrections.filter(c => index == null || c.change.index !== index),{change,original:chosen}];
    addNote();
  }
  async function stage() {
    if (!sourceKey || reviewing) return;
    if (await onAct({kind:'propose_batch',expected_revision:revision,expected_candidate:null,
      groups:[{tool:'propose_audio_transcription',args:{clip:clip.id,
        expected_source:sourceKey,region_frames:region,min_confidence:0,
        corrections:$state.snapshot(corrections.map(c => c.change)),...(analyzedPiano
          ? {backend:'piano_long',performance:{pedal:true},align_to_beats:false}
          : {backend:'dsp_long',role:drums?'drums':undefined})}}]})) corrections = [];
  }
  function showRisks(offset: number | null | undefined) {
    if (offset == null || analysis?.clip !== clip.id || !analysis.source_id) return;
    void onAct({kind:'page_long_risks', clip:clip.id, source_id:analysis.source_id, offset});
  }
  const reasons = {voice:'声部歧义', drum_overlap:'鼓声重叠', confidence:'低置信度', octave:'八度待核对', release:'松键待核对'};
  let markAttacks = $state(true);
  let pitchOpen = $state(false);
  const audio = $derived(clip.audio!);
  const raw=$derived(audio.stretchBeats==null && !audio.loopEnd && !audio.processed);
  const duration = $derived(audio.frames * 1000 / audio.sampleRate);
  const limit = $derived(Math.floor(duration));
  const origin = $derived(millisecondsAt(Math.max(0, clip.start + audio.startShiftTicks), timeline));
  const key = $derived([clip.id, clip.start, clip.length, audio.file, audio.offset, audio.frames,
    audio.stretchBeats, audio.semitones, JSON.stringify(audio.tuning), audio.loopEnd, audio.warpPhase, JSON.stringify(audio.warp), audio.sourceOffset, audio.sourceLength,
    audio.stretchBeats == null ? '' : JSON.stringify([timeline.microsPerQuarter ?? timeline.bpmTenths, timeline.timingPoints])].join(':'));
  const leftFade = $derived(Math.min(duration, Math.max(0, fadeInMs ?? 0)));
  const rightFade = $derived(Math.min(duration, Math.max(0, fadeOutMs ?? 0)));
  const changed = $derived(first > 0 || last < clip.length);
  const pos = (t: number) => 100 * t / clip.length;
  const at = (ms: number) => Math.min(100, Math.max(0, pos(tickAtMilliseconds(origin + ms, timeline) - clip.start)));
  const start = $derived(clip.start + first);
  const end = $derived(clip.start + last);
  // 乐段边界可能落在两个 tick 之间，直接使用检测时的源帧。
  const region = $derived<[number,number]>(selectedSegment?.region_frames ?? [frame(start),frame(end)]);

  const inside = (seconds:number) => {
    const onset = Math.round(seconds*audio.sampleRate);
    return onset>=region[0] && onset<region[1];
  };
  const selectedInRange = $derived(!chosen || (chosen.drums===drums && inside(chosen.start_s)));
  const outside = $derived(corrections.some(({change,original}) => (original && !inside(original.start_s))
    || (change.start_s!=null && !inside(change.start_s))
    || (change.end_s!=null && Math.round(change.end_s*audio.sampleRate)>region[1])));
  const valid = $derived(selectedInRange && Object.keys(edits).length>0 && Number.isInteger(pitch) && pitch>=0 && pitch<=127 && inside(from)
    && Number.isInteger(velocity) && velocity>=1 && velocity<=127
    && to>from && Math.round(to*audio.sampleRate)<=region[1]);
  function reset() {
    selectedSegment = undefined;
    first = 0;
    last = clip.length;
  }
  $effect(() => { void key; wave = undefined; reset(); });

  // 使用已缓存的峰值概览标注可能的起音，仅作目视定位，不自动切片。
  const attacks = $derived.by(() => {
    if (!wave || !markAttacks) return [];
    const offset = audio.offset + (wave.spanOffset??0);
    const { peaks, framesPerPeak: step } = wave;
    const positions: number[] = [];
    let envelope = 0;
    let previous = -100;
    const decay = Math.exp(-step / (audio.sampleRate * 0.045));
    for (let bin = Math.floor(offset / step); bin < Math.min(peaks.length / 2, (offset + audio.frames) / step); bin++) {
      const level = Math.max(Math.abs(peaks[bin * 2]), Math.abs(peaks[bin * 2 + 1]));
      const frame = bin * step - offset;
      const ms = frame * 1000 / audio.sampleRate;
      if (ms > 0 && ms - previous > Math.max(65, duration / 90) && level > 0.055 && level > envelope * 1.8) {
        positions.push(at(ms));
        previous = ms;
      }
      envelope = Math.max(level, envelope * decay);
    }
    return positions;
  });

  let anchors = $state<[number,number][]>([]);
  let selected = $state(0);
  const visibleMarkers = $derived.by(() => {
    if (audio.loopEnd==null) return anchors;
    const result:[number,number][]=[];
    if (!anchors.length) return result;
    for (let base=-audio.warpPhase; base<clip.length; base+=audio.loopTicks) {
      for (const [frame,at] of anchors) {
        if (base+at>=0 && base+at<clip.length) result.push([frame,base+at]);
        if (result.length>=512) return result;
      }
    }
    return result;
  });
  const dirty = $derived(JSON.stringify(anchors) !== JSON.stringify(audio.warp));
  const cursor = $derived(Math.round(tick) - clip.start);
  const limitFrame = $derived(audio.sourceOffset + audio.sourceLength);
  $effect(() => {
    void key;
    anchors = untrack(() => audio.warp.map(([frame, at]) => [frame, at] as [number,number]));
    selected = 0;
  });

  function placeAnchor() {
    const next = anchors.findIndex(([,at]) => at >= cursor);
    const index = next < 0 ? anchors.length : next;
    selected = index;
    if (anchors[index]?.[1] === cursor) return;
    // 波形对应已提交映射。未应用的草稿不改变鼠标指向的原始采样。
    const right = audio.warp.findIndex(([,at]) => at >= cursor);
    const sourceIndex = right < 0 ? audio.warp.length : right;
    const [lo, begin] = audio.warp[sourceIndex-1] ?? [audio.sourceOffset, 0];
    const [hi, finish] = audio.warp[sourceIndex] ?? [limitFrame, clip.length];
    const frame = audio.stretchBeats == null
      ? audio.sourceOffset + Math.round((millisecondsAt(clip.start + cursor,timeline) - origin) * audio.sampleRate / 1000)
      : lo + Math.round((hi-lo) * (cursor-begin) / (finish-begin));
    anchors.splice(index, 0, [frame, cursor]);
  }

  function seek(event: MouseEvent) {
    const bounds = (event.currentTarget as HTMLElement).getBoundingClientRect();
    const ratio = event.detail ? (event.clientX - bounds.left) / bounds.width : first / clip.length;
    void onAct({kind:'seek', tick:clip.start + Math.min(clip.length - 1, Math.max(0, Math.round(clip.length * ratio)))});
  }
</script>

<div class="summary">
  <span class="mono">{(duration / 1000).toFixed(2)} 秒 · {audio.sampleRate / 1000} kHz</span>
  <label><input type="checkbox" bind:checked={markAttacks}/>瞬态提示</label>
  <span class="mono">{beatPosition(start, timeline)} – {beatPosition(end, timeline)}</span>
  <button type="button" disabled={!changed || busy} onclick={reset}>全选</button>
  <button type="button" disabled={!changed || busy || dirty} onclick={() => onAct({kind:'trim_audio_clip', clip:clip.id, start, end})}>保留选区</button>
  <label>选区 dB<input type="number" min="-100" max="24" step="0.1" bind:value={gain}/></label>
  <button disabled={busy || dirty || !Number.isFinite(gain)} onclick={() => onAct({kind:'arrange',edit:{op:'region_gain',clip:clip.id,start,end,gain_db:gain}})}>应用增益</button>
  <button disabled={busy || dirty} onclick={() => onAct({kind:'arrange',edit:{op:'region_gain', clip:clip.id,start,end,gain_db:-100}})}>选区静音</button>
  <button disabled={busy || dirty || Math.max(3,audio.fadeInMs)+Math.max(3,audio.fadeOutMs)>duration} onclick={()=>onAct({kind:'set_audio_clip_fades',clip:clip.id,fade_in_ms:Math.max(3,audio.fadeInMs),fade_out_ms:Math.max(3,audio.fadeOutMs)})}>边缘去爆音</button>
  {#key key}
    <AudioRepair clip={clip.id} {audio} {revision} busy={busy || dirty} {onAct}
      first={raw ? frame(start) : 0} last={raw ? frame(end) : audio.sourceLength}/>
  {/key}
  <button disabled={busy || dirty || !attacks.length} onclick={() => {
    const offsets = attacks.map(x => Math.round(x * clip.length / 100)).filter(x => x > 0 && x < clip.length);
    const cut = offsets.reduce((a,b) => Math.abs(b-cursor)<Math.abs(a-cursor) ? b : a, offsets[0]);
    if (cut) void onAct({kind:'split_audio_clip',clip:clip.id,at:clip.start+cut});
  }}>就近瞬态拆分</button>
</div>
<div class="wave" bind:clientWidth={width} bind:clientHeight={height}>
  <button type="button" class="surface" disabled={busy} aria-label="定位音频播放头" onclick={seek}>
    {#key key}
      <ClipWaveform clipId={clip.id} {audio} {timeline} {width} displayHeight={height} sourceStart={clip.start}
        start={clip.start} length={clip.length} onLoaded={data => wave = data} />
    {/key}
    {#each visibleMarkers as marker, i}<i class="marker" class:chosen={i===selected} style:left={pos(marker[1])+'%'}></i>{/each}
    {#each attacks as x}<i class="attack" style:left={x + '%'}></i>{/each}
    <svg viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
      <polyline points={`0,100 ${at(leftFade)},0 ${at(duration-rightFade)},0 100,100`} vector-effect="non-scaling-stroke" />
    </svg>
    <i class="shade" style:width={pos(first) + '%'}></i>
    <i class="shade tail" style:width={100 - pos(last) + '%'}></i>
    {#if display.tick >= clip.start && display.tick < clip.start + clip.length}
      <i class="cursor" style:left={pos(display.tick - clip.start) + '%'}></i>
    {/if}
  </button>
  <input class="handle fade" type="range" aria-label="波形淡入" min="0" max={limit} disabled={busy} value={leftFade}
    oninput={e => fadeInMs = Math.max(0, Math.min(e.currentTarget.valueAsNumber, Math.floor(duration - rightFade)))} />
  <input class="handle fade out" type="range" aria-label="波形淡出" min="0" max={limit} disabled={busy} value={rightFade}
    oninput={e => fadeOutMs = Math.max(0, Math.min(e.currentTarget.valueAsNumber, Math.floor(duration - leftFade)))} />
  <input class="handle trim" type="range" aria-label="裁切起点" min="0" max={clip.length} disabled={busy} value={first}
    oninput={e => { selectedSegment = undefined; first = Math.min(last - 1, e.currentTarget.valueAsNumber); e.currentTarget.valueAsNumber = first; }} />
  <input class="handle trim" type="range" aria-label="裁切终点" min="0" max={clip.length} disabled={busy} value={last}
    oninput={e => { selectedSegment = undefined; last = Math.max(first + 1, e.currentTarget.valueAsNumber); e.currentTarget.valueAsNumber = last; }} />
</div>
{#key key}
  <VoiceEditor bind:open={pitchOpen} {clip} {audio} {busy} {onAct} {start} {end} {timeline}/>
{/key}
{#if raw}
  <details>
    <summary>长曲分析与音符核对</summary>
    <div class="summary">
      <label><input type="checkbox" bind:checked={piano} disabled={busy || analyzing || !!corrections.length}/>钢琴模型（含延音踏板，不量化）</label>
      {#if piano}<span>踏板冲突的声部会分到独立琴轨。</span>{/if}
      <button disabled={busy || analyzing || !!corrections.length || duration>1800000} onclick={()=>longAnalysis(false)}>分析整曲或继续</button>
      <button disabled={busy || analyzing || !!corrections.length || !changed || duration>1800000} onclick={()=>longAnalysis(true)}>重新分析选区</button>
      {#if corrections.length}<span>请先处理单轨修正</span>{/if}
      {#if analyzing}
        <span role="status">#{analysis?.clip} · {analysis?.done}/{analysis?.blocks}</span>
        <button disabled={analysis?.state==='cancelling'} onclick={()=>onAct({kind:'cancel_long'})}>取消分析</button>
      {/if}
    </div>
    {#if analysis?.clip===clip.id && !analyzing && analysis.piano===piano}
      {#if analysis.state==='ready'}
        {@const offset = analysis.risk_offset ?? 0}
        {@const count = analysis.risks?.length ?? 0}
        <div class="summary">
          <span>检测到 {analysis.total} 个音符 · 复用 {analysis.reused}/{analysis.blocks} 个分段</span>
          <span role="status">待核对 {count ? offset+1 : 0}–{offset+count} / {analysis.risk_count}</span>
          {#if analysis.previous_offset != null || analysis.next_offset != null}
            <button disabled={busy || analysis.previous_offset == null} onclick={()=>showRisks(analysis?.previous_offset)}>上一页</button>
            <button disabled={busy || analysis.next_offset == null} onclick={()=>showRisks(analysis?.next_offset)}>下一页</button>
          {/if}
        </div>
        {#if analysis.segments?.length}
          <div class="risks" aria-label="乐段推测">
            {#each analysis.segments as row}
              <button disabled={busy} aria-pressed={selectedSegment?.segment===row.segment} onclick={()=>chooseSegment(row)}>
                {row.segment+1} · {row.start_s.toFixed(1)}–{row.end_s.toFixed(1)} s · {row.key ?? '调性待定'}
                {#if row.tempo.bpm} · ≈ {Math.round(row.tempo.bpm)} BPM{/if}
                {#if row.repeat_of!=null} · 类似乐段 {row.repeat_of+1}{/if}
                {#each Object.entries(roles) as [role,name]}{#if row.roles[role]} · {name} {row.roles[role]}{/if}{/each}
                · 待核对 {row.risks}
              </button>
            {/each}
          </div>
        {/if}
        {#if analysis.segments?.length && !analysis.piano}
          <div class="summary">
            {#each Object.entries(roles) as [role,name]}
              <label><input type="checkbox" value={role} bind:group={parts} />{name}</label>
            {/each}
            <label><input type="checkbox" bind:checked={expression}/>推测表情</label>
              <label><input type="checkbox" bind:checked={pedal} disabled={!parts.includes('lead') && !parts.includes('accompaniment')}/>钢琴踏板</label>
            <button disabled={busy || reviewing || !parts.length || !!corrections.length || region[1]<=region[0]} onclick={reconstruct}>{changed?'复刻选区多轨':'复刻整曲多轨'}</button>
          </div>
        {/if}
        {#key offset}
        <div class="risks">
          {#each analysis.risks??[] as r}
            <button disabled={busy} title={'#'+r.index} aria-pressed={chosen?.index===r.index} onclick={()=>listen(r)}>
              ▶ {r.start_s.toFixed(2)} s · MIDI {r.pitch} · {reasons[r.reason]}
              {#if r.confidence_kind !== 'decoded_event'} · {Math.round(100*r.confidence)}%{/if}
            </button>
          {/each}
        </div>
        {/key}
        <details open={analysis.piano}>
          <summary>修订选区并生成 MIDI 候选</summary>
          <p>拖动波形两端的手柄选择范围。点击待核对的音符可修改或删除。补音位置从片段开头计时，候选仅包含选区内起音的音符。</p>
          <div class="summary">
            {#if !analysis.piano}
              <label><input type="checkbox" bind:checked={drums} onchange={addNote} disabled={!!corrections.length} />仅鼓组</label>
            {/if}
            <button disabled={busy} onclick={addNote}>在播放头处补音</button>
            {#if chosen}<span>#{chosen.index}</span>{/if}
            <label>MIDI <input type="number" min="0" max="127" bind:value={pitch} /></label>
            <label>力度<input type="number" min="1" max="127" bind:value={velocity} /></label>
            {#if chosen && !chosen.drums}
              {#each chosen.alternatives.filter(p=>Math.abs(chosen!.pitch-p)===12) as alternative}
                <button disabled={busy || pitch===alternative} onclick={()=>pitch=alternative}>
                  {alternative<chosen.pitch?'低八度':'高八度'} · {alternative}
                </button>
              {/each}
            {/if}
            <label>起点（秒）<input type="number" step="0.01" min="0" bind:value={from} /></label>
            <label>终点（秒）<input type="number" step="0.01" min="0" bind:value={to} /></label>
            {#if chosen?.release_s!=null && chosen.release_s>from && chosen.release_s<=region[1]/audio.sampleRate}
              {@const release=chosen.release_s}
              <button disabled={busy || to===release} onclick={()=>to=release}>采用松键时间 · {release.toFixed(3)} s</button>
            {/if}
            <button disabled={busy || !valid || corrections.length>=128} onclick={()=>queue(false)}>{chosen?'记录改音':'记录补音'}</button>
            {#if chosen}<button disabled={busy || !selectedInRange || corrections.length>=128} onclick={()=>queue(true)}>记录删音</button>{/if}
          </div>
          <div class="risks">
            {#each corrections as {change,original},i}
              <button title="撤销这条修订" onclick={()=>corrections=corrections.filter((_,j)=>i!==j)}>
                {change.index==null?'补音':'#'+change.index}
                {#if change.delete}删除{:else}
                  MIDI {change.pitch ?? original?.pitch} · {(change.start_s ?? original?.start_s)?.toFixed(3)} s
                  {#if change.end_s!=null}– {change.end_s.toFixed(3)} s{/if}
                  {#if change.velocity!=null} · 力度 {change.velocity}{/if}
                {/if} ×
              </button>
            {/each}
          </div>
          {#if outside || !selectedInRange}<small role="alert">请核对选区范围和声部，或移除越界修订。</small>{/if}
          <button disabled={busy || reviewing || outside || region[1]<=region[0]} onclick={stage}>
            {analysis.piano ? (changed ? '生成选区钢琴候选' : '生成整曲钢琴候选') : '生成选区转录候选'}
          </button>
        </details>
      {:else}<small>{analysis.error??(analysis.state==='stale'?'片段已修改，请重新分析':'转录已取消，已保留完成的分段')}</small>{/if}
    {/if}
  </details>
{/if}
<small>上方手柄调节淡入淡出，下方手柄选择保留范围。点击波形定位播放头。</small>

{#if audio.loopEnd == null}
  <div class="summary">
    <button disabled={busy || cursor <= 0 || cursor >= clip.length || anchors.length >= 128} onclick={placeAnchor}>播放头加锚点</button>
    {#if anchors[selected]}
      <select aria-label="局部对拍锚点" bind:value={selected}>
        {#each anchors as _, i}<option value={i}>锚点 {i+1}</option>{/each}
      </select>
      <label>源帧<input type="number" min={(anchors[selected-1]?.[0] ?? audio.sourceOffset)+1}
        max={(anchors[selected+1]?.[0] ?? limitFrame)-1} bind:value={anchors[selected][0]}/></label>
      <label>目标 tick<input type="number" min="1" max={clip.length-1} bind:value={anchors[selected][1]}/></label>
      <button onclick={() => { anchors.splice(selected,1); selected = Math.max(0,selected-1); }}>移除锚点</button>
      <input class="warp" type="range" aria-label="拖动锚点到目标拍位" min={(anchors[selected-1]?.[1] ?? 0)+1}
        max={(anchors[selected+1]?.[1] ?? clip.length)-1} bind:value={anchors[selected][1]}/>
    {/if}
    {#if dirty || anchors.length}
      <button disabled={busy || !dirty} onclick={() => void onAct({kind:'set_audio_warp', clip:clip.id, markers:anchors})}>应用局部对拍</button>
      {#if picked.some(id=>id!==clip.id)}
        <button disabled={busy || !dirty} onclick={()=>void onAct({kind:'arrange',edit:{op:'warp_selection',clips:[...new Set([clip.id,...picked])],markers:anchors}})}>同步对拍所选录音</button>
      {/if}
      <button onclick={() => { anchors = []; selected = 0; }}>清空锚点</button>
      <small>目标相对片段开头。应用后锁定拍长，剪裁和拆分保留内部锚点，循环按单周期重复。</small>
    {/if}
  </div>
{/if}

<style>
  .risks {max-height:96px;overflow:auto;display:flex;gap:4px;flex-wrap:wrap}
  .marker { position: absolute; inset-block: 0; border-left: 2px solid var(--brand); pointer-events: none; z-index: 2; }
  .marker.chosen { border-width: 3px; border-color: var(--text); }
  .summary input[type="number"] { width: 108px; }
  .warp { width: 100%; }
  .summary, label { display: flex; align-items: center; gap: 6px; }
  .summary { margin: 8px 0; flex-wrap: wrap; gap: 6px 10px; font-size: 12px; }
  .summary label { margin-right: auto; }
  .summary button { min-height: 24px; font-size: 12px; }
  .wave { --accent: var(--brand); position: relative; height: clamp(108px, 32vh, 420px); }
  .wave :global(canvas) { opacity: .75; }
  .surface { display: block; position: absolute; inset: 0; width: 100%; height: 100%; padding: 0; cursor: crosshair; overflow: hidden;
    border: 1px solid var(--line); background: linear-gradient(to bottom,transparent 49.8%,var(--line) 50%,transparent 50.2%),var(--canvas); }
  svg, .shade, .cursor { position: absolute; top: 0; left: 0; height: 100%; }
  svg { width: 100%; fill: none; filter: drop-shadow(0 0 1px var(--paper)); stroke: var(--brand-text); stroke-width: 1.5; }
  .shade { background: color-mix(in srgb, var(--paper) 78%, transparent); border-right: 1px solid var(--focus); }
  .tail { left: auto; right: 0; border-left: 1px solid var(--focus); border-right: none; }
  .cursor { width: 1px; background: var(--danger); }
  .attack { position: absolute; top: 0; height: 20%; border-left: 1px dashed var(--subtle); }
  .wave input.handle { position: absolute; left: 0; width: 100%; height: 16px; margin: 0; pointer-events: none;
    appearance: none; background: none; border: 0; padding: 0; min-height: 0; }
  .handle.fade { top: 0; }
  .handle.out { direction: rtl; }
  .handle.trim { bottom: 0; }
  .wave input.handle::-webkit-slider-runnable-track { background: none; height: 16px; }
  .wave input.handle::-webkit-slider-thumb { appearance: none; width: 14px; height: 16px; margin: 0; pointer-events: auto;
    cursor: ew-resize; border: 1px solid var(--paper); border-radius: 3px; background: var(--brand); }
  .wave input.trim::-webkit-slider-thumb { background: var(--ink); }
  small { display: block; margin-top: 5px; color: var(--subtle); }
</style>
