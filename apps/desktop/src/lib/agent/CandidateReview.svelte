<script lang="ts">
  import { notePath } from '../editor/piano-roll';
  import { trackAccent } from '../studio';
  import { invoke } from '@tauri-apps/api/core';
  import { barNumber, auditionNames, auditionSource, barSpan, beatPosition } from '../studio';
  import type { Candidate, CandidateEdit, CandidateGroup, Conversation, Snapshot, StudioAction, Track, Transport, Timeline } from '../studio';
  import BrandMark from '../ui/BrandMark.svelte';
  import Icon from '../ui/Icon.svelte';
  import { hint } from '../ui/hint.svelte';
  import CandidateInstruments from './CandidateInstruments.svelte';
  import ScriptReview from './ScriptReview.svelte';
  import CandidateThumbnail from './CandidateThumbnail.svelte';
  import { connectionModels, type AgentConnections, type AgentSelection } from './controls';
  import { compareInstruments, noteChange } from './candidate';

  let { agentConnections, agentSelection, onSettings, candidate, tracks, audition, auditionConfig, transport, busy, onAct, onLocate, onCompare, onScope, onRegenerate, timeline, modelReview, scriptThread, agentRunning, inline = false, comparing = false, activeClip = null }: {
    agentSelection: AgentSelection;
    agentConnections: AgentConnections;
    onSettings: () => void;
    candidate: Candidate;
    tracks: Track[];
    audition: Snapshot['audition'];
    auditionConfig: NonNullable<Snapshot['auditionConfig']> | null;
    transport: Transport;
    busy: boolean;
    agentRunning: boolean;
    modelReview: Conversation['candidate_review'];
    scriptThread?: Conversation;
    inline?: boolean;
    comparing?: boolean;
    activeClip?: number | null;
    timeline: Timeline;
    onAct: (action: StudioAction) => void;
    onLocate: (group: CandidateGroup, edit?: CandidateEdit) => void;
    onCompare: (clip?: number) => void;
    onScope: (group: CandidateGroup) => void;
    onRegenerate?: () => void;
  } = $props();

  let listen = $state(true);
  let levelMode = $state<'raw' | 'loudness_matched'>('raw');
  const verdicts = { not_received: '未收到完整音频', insufficient_evidence: '听辨证据不足', indistinguishable: '未听出差异', distinguishable: '报告了差异' };
  const connection = $derived(agentConnections.connections.find(c => c.id === (agentSelection.connection || agentConnections.defaultConnection)));
  const model = $derived(connectionModels(connection).find(m => m.id === (agentSelection.model || connection?.model)));
  const input = $derived(model?.input ?? connection?.input);
  const ready = $derived(!!connection && !!model && connection.configured !== false);
  const canListen = $derived(ready && connection?.audioListening === true && input?.includes('audio') !== false);
  const levels = { note: '音符', clip: '片段', time_range: '时间范围', track: '整轨', bus: '总线', master: '主输出', project: '全工程' };
  const trackName = (id: number) => id === 0 ? '主输出' : (tracks.find(t => t.id === id)?.name || candidate.previewTracks.find(t=>t.id===id)?.name || `轨道 ${id}`);
  const meter = (value: number | null) => value?.toFixed(2) ?? '—';
  let redoGroup = $state<number>();
  let redoFirst = $state<number>();
  let redoLast = $state<number>();
  let redoStyle = $state<import('./controls').ArrangementStyle>('arpeggiated');
  let groupList = $state<HTMLDivElement>();
  $effect(() => {
    const current = activeClip;
    void candidate.variant;
    const list = groupList;
    if (!list || !current || !comparing) return;
    const item = list.querySelector<HTMLElement>('[data-clip="' + current + '"]');
    if (item) list.scrollTop += item.getBoundingClientRect().top - list.getBoundingClientRect().top - 1;
  });
  const enabled = $derived(candidate.groups.filter((group) => group.enabled));
  const canApply = $derived(!busy && candidate.fresh && enabled.length > 0);
  let matched=$state<AudioContext>();
  let matchError=$state('');
  let matchBar=$state<number>();
  const startBar=$derived(barNumber(auditionConfig?.start ?? enabled[0]?.start ?? 0,timeline));
  function stopMatched(){
    void matched?.close();
    matched=undefined;
  }
  $effect(()=>{
    void candidate.reviewId;
    void candidate.variant;
    void transport.playing;
    return stopMatched;
  });
  async function listenMatched(){
    if(matched){stopMatched();return;}
    if(!candidate.reviewId)return;
    matchError='';
    const ctx=matched=new AudioContext();
    try{
      const wav=await invoke<ArrayBuffer>('studio_matched_variants',{review:candidate.reviewId,firstBar:matchBar??startBar});
      if(ctx!==matched)return;
      const header=new DataView(wav);
      const split=12+header.getUint32(0,true), offset=header.getFloat64(4,true);
      const clips=await Promise.all([wav.slice(12,split),wav.slice(split)].map(w=>ctx.decodeAudioData(w)));
      if(ctx!==matched)return;
      let at=ctx.currentTime;
      for (const [i,buffer] of clips.entries()){
        const node=ctx.createBufferSource();
        node.buffer=buffer;
        node.connect(ctx.destination);
        if(i===1)node.onended=()=>{if(ctx===matched)stopMatched()};
        node.start(at,offset);
        at+=buffer.duration-offset+0.25;
      }
    }catch(e){if(ctx===matched){matchError=String(e);stopMatched()}}
  }
  const canAudition = $derived(canApply && transport.deviceReady);
  const source = $derived(auditionSource(audition));
  const auditionSolo = $derived(Boolean(auditionConfig?.solo));
  const instrumentChanges = $derived(compareInstruments(tracks, candidate.previewTracks));
  let filterTrack = $state<number | null>(null);
  const affectedIds = $derived(new Set(candidate.groups.map(g => g.track)));
  const overview = $derived.by(() => {
    if (!inline) return [];
    const all = new Map(tracks.map(t => [t.id,t]));
    for (const track of candidate.previewTracks) all.set(track.id,track);
    return [...all.values()].filter(t => affectedIds.has(t.id));
  });
  const lastTick = $derived(overview.reduce((end,t) => t.clips.reduce((last,c) => Math.max(c.start+c.length,last),end),Math.max(1,candidate.end)));
  const workMap = $derived(overview.length > 1);
  $effect(() => {
    void candidate.variant;
    filterTrack = null;
  });
  function filterVoice(next: number | null) {
    filterTrack = next;
    if (groupList?.parentElement) groupList.parentElement.scrollTop = 0;
  }
  const filter = $derived(workMap && filterTrack !== null && affectedIds.has(filterTrack) ? filterTrack : null);
  const shown = $derived(filter === null ? candidate.groups : candidate.groups.filter(g => g.track === filter));
  const sections = $derived([...new Set(shown.map(group => group.section))]);
  const groupedBySection = $derived(sections.filter(section => section !== undefined).length > 1);
</script>

<section class:inline class="candidate" aria-label="候选审查">
  <div class="review-top">
  <header class="section-heading">
    <h2>候选审查</h2>
    <span class:warning={!candidate.fresh} class="status-chip">{candidate.fresh ? '待确认' : '依赖已变化'}</span>
  </header>
  <div class="summary">
    <span>{barSpan(candidate.start, candidate.end, timeline)}</span>
    <span>已选 {enabled.length} / {candidate.groups.length} 组</span>
  </div>
  {#if candidate.variants.length > 1}
    <label class="variant">候选方案
      <select value={candidate.variant} disabled={busy} onchange={(event) => onAct({ kind: 'select_variant', variant: Number(event.currentTarget.value) })}>
        {#each candidate.variants as variant (variant.id)}<option value={variant.id}>{variant.title}</option>{/each}
      </select>
    </label>
  {/if}
  </div>
  <div class="review-main" class:with-map={workMap}>
    {#if workMap}
      <section class="work-map" aria-label="候选声部总览">
        <div class="map-head">
          <strong>{overview.length} 轨 · {candidate.groups.length} 组</strong>
          <button type="button" aria-pressed={filter===null} onclick={() => filterVoice(null)}>全部声部</button>
        </div>
        <div class="map-rows">
          {#each overview as channel, i (channel.id)}
            {@const total = candidate.groups.filter(g=>g.track===channel.id)}
            <button type="button" class="map-track" data-track-color={i%6} style:--track-accent={trackAccent(channel.color)}
              aria-pressed={channel.id===filter} aria-label={trackName(channel.id)}
              use:hint={{title:trackName(channel.id),detail:'只筛选显示，不改变应用范围'}}
              onclick={() => filterVoice(filter===channel.id ? null : channel.id)}>
              <span class="map-no mono">{String(i+1).padStart(2,'0')}</span>
              <span class="map-name">{trackName(channel.id)}</span>
              <svg aria-hidden="true" viewBox={'0 0 '+lastTick+' 18'} preserveAspectRatio="none">
                {#each channel.clips as clip (clip.id)}
                  {#if clip.audio}<rect x={clip.start} y="5" width={clip.length} height="8" fill="currentColor" opacity=".55"/>
                  {:else}<path d={notePath(clip.notes)} transform={'translate('+clip.start+' 0)'} vector-effect="non-scaling-stroke" stroke="currentColor" stroke-linecap="round" stroke-width="1.3" fill="none"/>{/if}
                {/each}
              </svg>
              <span class="mono">{total.filter(g=>g.enabled).length}/{total.length}</span>
            </button>
          {/each}
        </div>
      </section>
    {/if}
    <div class="review-browser">
    {#if filter !== null}
      {@const clipGroup = shown.find(g => g.clip && tracks.some(t => t.id === g.track && t.clips.some(c=>c.id===g.clip)))}
      <div class="filter-name"><strong>{trackName(filter)}</strong><span>{shown.length} 组</span>
        {#if clipGroup && new Set(shown.map(g=>g.clip).filter(Boolean)).size===1}
          <button type="button" class="plain" disabled={busy || agentRunning} onclick={() => onScope(clipGroup)}
            use:hint={{title:'设为改稿范围',detail:'将此片段设为下一条制作请求的范围，不变更勾选组'}}>设为改稿范围</button>
        {/if}
        <button class="plain" onclick={() => filterVoice(null)}>显示全部</button></div>
    {/if}
  {#if scriptThread?.scripts?.length}
    <ScriptReview conversation={scriptThread} {tracks} {timeline} busy={busy || agentRunning} {onAct} />
  {/if}
  {#if candidate.variants.length===2}
    <label class="variant">对比小节
      <input type="number" min="1" max="65536" style="width:5em" placeholder={String(startBar)} bind:value={matchBar} disabled={!!matched}/>
      <button type="button" disabled={!matched && (!canApply || transport.playing || agentRunning || !candidate.reviewId)}
        onclick={listenMatched}>{matched?'停止对比':'等响试听 A → B'}</button>
    </label>
    {#if matchError}<p role="alert">{matchError}</p>{/if}
  {/if}
  {#if inline && !workMap}<CandidateThumbnail {candidate} {tracks} {timeline} loopRange={auditionConfig} />{/if}
  {#if instrumentChanges.length && !comparing}<CandidateInstruments changes={instrumentChanges} />{/if}
  <div class="groups" aria-label="改动分组" bind:this={groupList}>
    {#if groupedBySection && filter === null}
      {#each sections as section (section)}
        {@const groups = candidate.groups.filter(group => group.section === section)}
        {@const all = groups.every(group => group.enabled)}
        {@const some = groups.some(group => group.enabled)}
        {#if section !== undefined}
          <label class="section-toggle">
            <input type="checkbox" checked={all} indeterminate={some && !all} disabled={busy}
              aria-label={`纳入${groups[0].sectionName}的全部改动`}
              onchange={(event) => {
                event.currentTarget.checked = all;
                event.currentTarget.indeterminate = some && !all;
                onAct({ kind: 'toggle_candidate_section', section, enabled: !all });
              }} />
            <span>{groups[0].sectionName}</span>
            <small>{barSpan(Math.min(...groups.map(group => group.start)), Math.max(...groups.map(group => group.end)), timeline)}</small>
          </label>
        {/if}
        {#each groups as group (group.id)}{@render reviewGroup(group)}{/each}
      {/each}
    {:else}
      {#each shown as group (group.id)}{@render reviewGroup(group)}{/each}
    {/if}
  </div>
  {#snippet reviewGroup(group: CandidateGroup)}
      {@const impact = group.impact}
      <div class="group" data-clip={group.clip} class:stale={!group.fresh} class:focused={comparing && group.clip > 0 && group.clip === activeClip}>
        <input class="group-toggle" type="checkbox" aria-label={`纳入${groupedBySection && group.sectionName ? `${group.sectionName} · ` : ''}${group.title}`} checked={group.enabled} disabled={busy || candidate.variant===1 && candidate.variants[1]?.title==='首稿'} onchange={(event) => {
          let groupList = $state<HTMLDivElement>();
  $effect(() => {
    const current = activeClip;
    void candidate.variant;
    const list = groupList;
    if (!list || !current || !comparing) return;
    const item = list.querySelector<HTMLElement>('[data-clip="' + current + '"]');
    if (item) list.scrollTop += item.getBoundingClientRect().top - list.getBoundingClientRect().top - 1;
  });
  const enabled = event.currentTarget.checked;
          event.currentTarget.checked = group.enabled;
          onAct({ kind: 'toggle_candidate_group', group: group.id, enabled });
        }} />
        <details open={candidate.groups.length === 1}>
        <summary class="group-head" title={group.title} onclick={() => { if (comparing && group.clip) onLocate(group); }}>
          <Icon name="chevron-down" size={12}/>
          <span class="part-name">
            {#if group.track && group.clip}
              <strong>{trackName(group.track)}</strong>
              <small>{barSpan(group.start,group.end,timeline)} · {levels[group.impact.level]}</small>
            {:else}{group.title} · {levels[group.impact.level]}{/if}
          </span>
          <span class="group-count">{!group.enabled ? '已排除' : !group.fresh ? '需复核' : group.edits.length ? `${group.edits.length} 音符` : '编排或混音'}</span>
        </summary>
        <div class="group-content">
          {#if group.track && group.clip}<p>{group.title}</p>{/if}
          {#if impact.tracks.length || impact.range}
            <p>影响 {impact.tracks.map(trackName).join('、')}{#if impact.range}{impact.tracks.length ? ' · ' : ''}{barSpan(impact.range.start, impact.range.end, timeline)}{/if}</p>
          {/if}
          {#if impact.downstream.length}<p>下游 {impact.downstream.map(trackName).join('、')}</p>{/if}
          {#if group.issue && group.enabled}<p class="group-issue" role="status">{group.issue}</p>{/if}
          {#if group.transcriptionEvidence}
            {@const e = group.transcriptionEvidence}
            {#if e.instrument}<p>{e.instrument}{e.performance?.pedal?' · 踏板':''}{e.performance?.bend?' · 弯音':''}{e.performance?.dynamics?' · 表情':''}</p>{/if}
            {#if candidate.variant===0 && candidate.variants[1]?.title==='首稿' && group.enabled}
              {@const start=Math.max(group.start,auditionConfig?.start ?? group.start)}
              {@const end=Math.min(group.end,auditionConfig?.end ?? group.end)}
              <button class="plain" disabled={busy || !candidate.fresh || start>=end}
                onclick={()=>onAct({kind:'revert_transcription_region',group:group.id,start,end})}>{start===group.start && end===group.end?'按首稿恢复此声部':'按首稿恢复试听区间'}</button>
            {/if}
            <p>原素材 {((e.start_frame+(e.region_frames?.[0]??0))/e.sample_rate).toFixed(2)}–{((e.region_frames?e.start_frame+e.region_frames[1]:e.end_frame)/e.sample_rate).toFixed(2)} 秒{#if e.low_confidence && e.algorithm !== 'yin-v1'} · {e.low_confidence} 个低置信检测{/if}</p>
          {/if}
          {#if !candidate.groups.some(g=>g.transcriptionEvidence && g.clip===group.clip) && group.clip && group.edits.length && group.enabled && candidate.variant===0 && candidate.variants[1]?.title==='首稿'}
            {@const start=Math.max(group.start,auditionConfig?.start ?? group.start)}
            {@const end=Math.min(group.end,auditionConfig?.end ?? group.end)}
            <button class="plain" disabled={busy || !candidate.fresh || start>=end}
              onclick={()=>onAct({kind:'revert_candidate_region',clip:group.clip,start,end})}>按首稿恢复区间音符</button>
          {/if}
          {#if group.rationale}<p>{group.rationale}</p>{/if}
          {#if group.details?.length}<ul class="changes">
            {#each group.details as detail}<li>{detail}</li>{/each}
          </ul>{/if}
          {#if group.dependsOn?.length}
            <p>依赖 {group.dependsOn.map(id => candidate.groups.find(item => item.id === id)?.title ?? `第 ${id} 组`).join('、')}</p>
          {/if}
          {#if group.mixBefore && group.mixAfter}
            <button class="plain" onclick={() => onLocate(group)}>定位轨道</button>
            <p>音量 {group.mixBefore.db} → {group.mixAfter.db} dB{group.mixBefore.pan !== group.mixAfter.pan ? ` · 声像 ${group.mixBefore.pan} → ${group.mixAfter.pan}` : ''}</p>
            {#if group.mixBefore.muted !== group.mixAfter.muted || group.mixBefore.solo !== group.mixAfter.solo}
              <p>{group.mixBefore.muted !== group.mixAfter.muted ? (group.mixAfter.muted ? '开启静音' : '解除静音') : ''}
                {group.mixBefore.solo !== group.mixAfter.solo ? (group.mixAfter.solo ? '开启独奏' : '关闭独奏') : ''}</p>
            {/if}
          {/if}
          {#if group.canRedoArrangement && candidate.fresh}
            {#if redoGroup === group.id}
              <div class="redo-form">
                <label>新律动 <select bind:value={redoStyle}>
                  <option value="sustained">长音</option>
                  <option value="syncopated">切分</option>
                  <option value="arpeggiated">琶音</option>
                </select></label>
                <div class="redo-bars">
                  <label>起始小节 <input type="number" min="1" placeholder="整段" bind:value={redoFirst} /></label>
                  <label>结束小节 <input type="number" min={redoFirst ?? 1} placeholder="整段" bind:value={redoLast} /></label>
                </div>
                <div class="redo-actions">
                  <button type="button" class="primary" disabled={busy || agentRunning} onclick={() => {
                    onAct({ kind: 'redo_candidate_arrangement', group: group.id, style: redoStyle, firstBar: redoFirst, lastBar: redoLast });
                    redoGroup = undefined;
                  }}>重做声部</button>
                  <button type="button" class="plain" disabled={busy} onclick={() => { redoGroup = undefined; }}>取消</button>
                </div>
              </div>
            {:else}
              <button class="plain" disabled={busy || agentRunning} onclick={() => { redoGroup = group.id; redoFirst = redoLast = undefined; }}>重做这段声部</button>
            {/if}
          {/if}
          {#if group.edits.length}
            <ul class="changes" aria-label="改动音符">
              {#each group.edits as edit}
                <li>
                  <button class="change-row" title={`定位到钢琴卷帘 · 时值 ${edit.after.length} ticks · 力度 ${edit.after.velocity}`} onclick={() => onLocate(group, edit)}>
                    <span class="mono">{beatPosition(group.clipStart + edit.after.start, timeline)} 拍</span>
                    <span>{noteChange(edit)}</span>
                  </button>
                </li>
              {/each}
            </ul>
          {/if}
        </div>
        </details>
      </div>
  {/snippet}
  {#if !candidate.fresh && onRegenerate}<button class="plain" disabled={busy} onclick={onRegenerate}>按当前工程重新生成</button>{/if}
  <div class="model-review">
    {#if !ready}
      <button type="button" class="plain" onclick={onSettings}>设置复核模型</button>
    {:else}
      <small>{model?.name} · {canListen && listen ? (input ? '盲听与本地证据' : '发送前确认听音能力') : '仅使用本地分析证据'}</small>
      {#if canListen}
        <label>试听电平
          <select bind:value={levelMode} disabled={busy || agentRunning || !listen}>
            <option value="raw">保留原始电平差</option>
            <option value="loudness_matched">匹配响度后比较音色</option>
          </select>
        </label>
        <label><input type="checkbox" bind:checked={listen} disabled={busy || agentRunning} /> 盲听 A/B（最多 3 个窗口）</label>
      {:else}
        <button type="button" class="plain" onclick={onSettings}>{connection?.audioListening ? '模型不支持音频输入' : '直接听音未开启'}</button>
      {/if}
      <button type="button" disabled={busy || agentRunning || !enabled.length || !candidate.fresh}
        onclick={() => onAct({ kind: 'review_candidate', listen: canListen && listen, level_mode: canListen && listen ? levelMode : 'raw', connection: connection?.id, model: model?.id, thinking: agentSelection.thinking || undefined })}>运行模型复核</button>
    {/if}
    {#if modelReview}
      {@const evidence = modelReview.evidence}
      <details open={modelReview.fresh}>
        <summary>{modelReview.fresh ? '模型复核结果' : '早期候选复核'} · 修订 {modelReview.target.revision}</summary>
        {#if evidence}
          <p>{evidence.judgment_status ? verdicts[evidence.judgment_status] : evidence.listening_status === 'judged' ? '已返回盲听判断' : evidence.audio_delivered ? '音频已发送，未确认听到' : '仅依据本地证据'}{#if evidence.window}{' · '}第 {evidence.window.first_bar}{#if evidence.window.first_bar !== evidence.window.last_bar}–{evidence.window.last_bar}{/if} 小节{/if}</p>
          {#if evidence.windows?.length}<small>复核仅覆盖所列窗口</small>{/if}
          {#each evidence.windows ?? [evidence] as item}
            {@const measurement = item.measurements}
            {#if measurement?.playback}
              <p>{#if item.window && (evidence.windows?.length ?? 0) > 1}第 {item.window.first_bar}–{item.window.last_bar} 小节 · {/if}
                {measurement.level_mode === 'loudness_matched' ? '已匹配响度' : '保留原始电平差'}
                {#if measurement.loudness_match?.status === 'available'} · Δ {meter(measurement.loudness_match.delta_lu ?? null)} LU{/if}
                {#if measurement.loudness_match?.status === 'unavailable'} · 响度不可匹配{/if}
                · {measurement.playback.evaluation_start_s.toFixed(3)}–{measurement.playback.evaluation_end_s.toFixed(3)} s
                {#if item.event} · tick {item.event.project_tick}{/if}
              </p>
            {/if}
          {/each}
          {#if evidence.enabled_groups && evidence.enabled_groups > 16}
            <p>已提供 {evidence.detailed_groups?.length ?? 0} / {evidence.enabled_groups} 组详情，其余仅提供概要</p>
          {/if}
          {#if evidence.issue}<p>{evidence.issue}</p>{/if}
          {#if evidence.mapping}<p>盲听 · {evidence.mapping.A === 'original' ? 'A 原版 / B 候选' : 'A 候选 / B 原版'}</p>{/if}
          {#if evidence.judgment}<p>{evidence.judgment}</p>{/if}
          {#each evidence.windows?.slice(1) ?? [] as extra}
            {#if extra.window}
              <p>第 {extra.window.first_bar}–{extra.window.last_bar} 小节 · {#if extra.judgment_status}{verdicts[extra.judgment_status]} · {/if}{extra.judgment ?? extra.issue ?? '仅本地测量'}
                {#if extra.mapping}（{extra.mapping.A === 'original' ? 'A 原版 / B 候选' : 'A 候选 / B 原版'}）{/if}
                {#if extra.measurements?.candidate} · 候选 {meter(extra.measurements.candidate.audio.integrated_lufs)} LUFS{/if}
              </p>
            {/if}
          {/each}
          {#each evidence.windows ?? [] as item}
            {@const diff = item.measurements?.difference}
            {#if diff && diff.status !== 'not_requested'}
              <p>第 {item.window?.first_bar}–{item.window?.last_bar} 小节 ·
                {#if diff.status === 'available'}差分 RMS {meter(diff.rms_dbfs ?? null)} dBFS · 峰值 {meter(diff.peak_dbfs ?? null)} dBFS · 增强 {meter(diff.audition_gain_db ?? null)} dB
                {:else if diff.status === 'identical'}两版采样相同
                {:else}重复渲染不一致或失败，无法判断差分{/if}
              </p>
            {/if}
          {/each}
          {#if evidence.measurements}
            {#each [evidence.measurements.original.audio, evidence.measurements.candidate.audio] as audio, i}
              <p>{i ? '候选' : '原版'} · {meter(audio.integrated_lufs)} LUFS · {meter(audio.true_peak_dbtp)} dBTP · 超满幅 {audio.clipped_samples} 样本</p>
            {/each}
          {/if}
        {/if}
        <p>{modelReview.text}</p>
      </details>
    {/if}
  </div>
    </div>
  </div>
  {#if !comparing}
    <div class="actions" role="group" aria-label="候选试听与操作">
      <div class="audition-row">
        <div class="seg-group ab-group" role="group" aria-label="A/B 与差分试听">
          {#if candidate.humming}
            <button type="button" disabled={busy || !transport.deviceReady} aria-pressed={source === 'reference'}
              use:hint={{ title: '试听原录音', detail: '播放转录前的原始录音以对照音高与节奏' }}
              onclick={() => onAct({ kind: 'audition_humming' })}>试听原录音</button>
          {/if}
          <button type="button" disabled={!canAudition} aria-pressed={source === 'original'}
            use:hint={{ title: '试听原版 (A)', detail: '播放应用修改前的当前工程片段以做对照', shortcut: 'Alt+A / Tab' }}
            onclick={() => onAct({ kind: 'audition', candidate: false })}>
            <span class="ab-tag mono">A</span>原版
          </button>
          <button type="button" disabled={!canAudition} aria-pressed={source === 'candidate'}
            use:hint={{ title: '试听候选 (B)', detail: '无缝试听 Agent 生成的候选修改效果', shortcut: 'Alt+B / Tab' }}
            onclick={() => onAct({ kind: 'audition', candidate: true })}>
            <span class="ab-tag mono">B</span>候选
          </button>
          <button type="button" disabled={!canAudition} aria-pressed={source === 'difference' && audition?.differenceMode === 'raw'}
            use:hint={{ title: '原始差分', detail: '以实际幅度播放 B − A，注意超满幅峰值' }}
            onclick={() => onAct({ kind: 'audition_difference', mode: 'raw' })}>原始差分</button>
          <button type="button" disabled={!canAudition} aria-pressed={source === 'difference' && audition?.differenceMode === 'enhanced'}
            use:hint={{ title: '增强差分', detail: '将差分峰值调到 −1.94 dBFS，便于辨认细节' }}
            onclick={() => onAct({ kind: 'audition_difference', mode: 'enhanced' })}>增强差分</button>
        </div>
        <button type="button" class="act-btn solo-btn" disabled={!canApply} aria-pressed={auditionSolo} aria-label="仅听改动轨"
          use:hint={{ title: '仅听改动轨', detail: '试听时独奏有改动的轨道，隔离其余背景轨', shortcut: 'S' }}
          onclick={() => onAct({ kind: 'set_audition_solo', enabled: !auditionSolo })}>
          <span class="ab-tag mono">S</span>仅听改动轨
        </button>
      </div>
      <div class="decision-row">
        <button type="button" class="act-btn"
          use:hint={{ title: '查看音符差异', detail: '进入双栏原版/候选对比视图逐条检查改动' }}
          onclick={() => onCompare(filter !== null ? shown.find(g=>g.clip)?.clip : undefined)}>
          <Icon name="diff" size={13} />查看差异
        </button>
        <div class="decision-primary">
          <button type="button" class="act-btn discard-btn" disabled={busy}
            use:hint={{ title: '放弃候选', detail: '放弃当前待审候选，工程保持原状' }}
            onclick={() => onAct({ kind: 'discard' })}>
            <Icon name="close" size={13} />放弃
          </button>
          <button type="button" class="primary act-btn" disabled={!canApply}
            use:hint={{ title: '应用修改', detail: '将勾选的候选改动整体提交到正式工程（可一键撤销）' }}
            onclick={() => onAct({ kind: 'accept' })}>
            <Icon name="check" size={13} />应用 {enabled.length} 组
          </button>
        </div>
      </div>
    </div>
  {/if}
  {#if audition && source}
    <div class="review-status" aria-live="polite">
      <BrandMark agent size={20} {audition} {transport} />
      {transport.playing ? '正在试听' : '已暂停试听'}{auditionNames[source]}
      <span class="mono">{beatPosition(audition.start, timeline)}–{beatPosition(audition.end, timeline)}</span>
    </div>
  {/if}
</section>

<style>
  .candidate { display: grid; min-width: 0; gap: 9px; padding: 12px; animation: studio-fade-up 160ms var(--ease-out) both; }
  .review-top,.review-main,.review-browser { display:grid; min-width:0; gap:8px; align-content:start; }
  .inline { height:100%; min-height:300px; grid-template-rows:auto minmax(0,1fr) auto auto; padding:10px 16px; }
  .inline .review-top { display:flex; align-items:center; flex-wrap:wrap; gap:6px 14px; }
  .inline .review-top h2 { font-size:15px; }
  .inline .review-top header,.inline .summary { gap:9px; }
  .inline .variant { margin-left:auto; max-width:50%; }
  .inline .review-main { min-height:0; align-content:stretch; grid-template-rows:minmax(0,1fr); }
  .inline .review-main.with-map { grid-template-columns:minmax(260px,1.45fr) minmax(300px,1fr); }
  .inline .review-browser { grid-auto-rows:max-content; overflow:auto; overscroll-behavior:contain; padding-right:3px; }
  .filter-name,.map-head { display:flex; align-items:center; gap:10px; background:var(--panel); padding:4px 8px; }
  .filter-name { flex-wrap:wrap; gap:4px; position:sticky; top:0; z-index:1; }
  .filter-name button,.map-head button { margin-left:auto; font-size:12px; }
  .work-map { min-height:0; min-width:0; display:flex; flex-direction:column; }
  .map-rows { overflow:auto; background:var(--canvas); flex:1; container-type:size; }
  .map-track { width:100%; display:grid; grid-template-columns:20px minmax(62px,1fr) 3fr 34px; gap:6px; align-items:center; border:0; border-block-end:1px solid var(--line-soft); border-left:3px solid var(--track-accent); padding:2px 6px; min-height:clamp(21px,6.25cqh,28px); height:clamp(21px,6.25cqh,28px); border-radius:0; font-size:12px; }
  .map-track[aria-pressed=true] { background:var(--selection); color:var(--brand-text); }
  .map-track svg { width:100%; min-width:0; height:100%; color:var(--track-accent); }
  .map-track .mono { color:var(--subtle); font-size:11.5px; }
  .map-track .map-no { color:var(--track-accent); }
  .map-name { text-align:left; overflow:hidden; text-overflow:ellipsis; white-space:nowrap; }
  .inline .actions { display:flex; align-items:center; justify-content:space-between; gap:6px; flex-wrap:wrap; }
  .inline .decision-row { border:none; padding:0; flex:1; }
  @media(max-width:1320px){.inline .review-main.with-map {grid-template-columns:minmax(210px,1fr) minmax(256px,1fr)}}

  .summary { display: flex; flex-wrap: wrap; justify-content: space-between; gap: 4px 10px; color: var(--subtle); font-size: 12px; }
  .variant { display: flex; align-items: center; gap: 8px; font-size: 12.5px; color: var(--subtle); }
  .variant select { flex: 1; min-width: 0; }
  .groups { max-height:min(62dvh,calc(100dvh - 275px)); overflow:auto; overscroll-behavior:contain; scrollbar-gutter:stable; border-block:1px solid var(--line); }
  .inline .groups { max-height:none; overflow:visible; scrollbar-gutter:auto; }
  .group-head { display:grid; grid-template-columns:14px minmax(0,1fr) auto; align-items:center; gap:5px; list-style:none; }
  .group-head :global(svg) { color:var(--subtle); transform:rotate(-90deg); transition:transform 135ms var(--ease-out); }
  details[open] > .group-head :global(svg) { transform:rotate(0); }
  .part-name { min-width:0; overflow-wrap:anywhere; }
  .part-name strong { display:block; font-weight:600; }
  .part-name small { font-size:11.5px; color:var(--subtle); }
  .group-head .group-count { white-space:nowrap; font-variant-numeric:tabular-nums; }
  .group-toggle { margin-top:10px; }
  .section-toggle { display: flex; align-items: center; gap: 7px; padding: 6px 6px 6px 4px; background: var(--panel); border-block: 1px solid var(--line-soft); font-weight: 600; }
  .section-toggle input { flex: 0 0 auto; }
  .section-toggle small { margin-left: auto; color: var(--subtle); font-weight: 400; white-space: nowrap; }
  .group { display: grid; grid-template-columns: 24px minmax(0,1fr); align-items: start; border-left: 2px solid transparent; transition: background-color 120ms var(--ease), border-color 120ms var(--ease); }
  .group:hover { background: var(--panel); }
  .group.focused { border-left-color: var(--focus); background: var(--selection); }
  .group + .group { border-top: 1px solid var(--line-soft); }
  summary { padding: 7px 4px 7px 0; cursor: pointer; font-weight: 500; }
  .stale summary { color: var(--warning); }
  .group-count { float: right; color: var(--subtle); font-size: 11.5px; font-weight: 400; }
  .group-content { padding: 2px 4px 8px 0; color: var(--subtle); font-size: 12.5px; }
  .group-content p { margin:4px 0; overflow-wrap:anywhere; }
  .group-issue { padding: 5px 8px; border-radius: 5px; border-left: 3px solid var(--warning); background: var(--chip-warning-bg); color: var(--chip-warning-ink); font-size: 12px; }
  .redo-form { display: grid; gap: 6px; margin-top: 6px; padding: 8px; border: 1px solid var(--line); border-radius: 6px; background: var(--panel); }
  .redo-form label { display: flex; align-items: center; gap: 6px; font-size: 12px; color: var(--subtle); }
  .redo-form select { flex: 1; min-width: 0; }
  .redo-bars { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 6px; }
  .redo-bars input { width: 100%; min-width: 0; }
  .redo-actions { display: flex; align-items: center; gap: 6px; }
  .redo-actions button { min-height: 25px; padding: 2px 9px; font-size: 12px; }
  .group-toggle { margin: 9px 4px 0; accent-color: var(--focus); cursor: pointer; }
  .changes { list-style: none; margin: 4px 0 0; padding: 0; max-height: 116px; overflow: auto; border: 1px solid var(--line-soft); border-radius: 6px; background: var(--paper); }
  .change-row { width: 100%; display: flex; justify-content: space-between; gap: 8px; border: 0; border-radius: 0; padding: 5px 8px; min-height: 26px; font-size: 12px; text-align: left; background: transparent; }
  .change-row:hover:enabled { background: var(--selection); color: var(--brand-text); }
  .changes li + li { border-top: 1px solid var(--line-soft); }
  .actions { display: grid; gap: 8px; padding-top: 4px; }
  .audition-row { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; }
  .ab-group { flex-wrap: wrap; }
  .ab-group > button { min-height: 24px; padding: 2px 8px; }
  .ab-tag { font-size: 10.5px; font-weight: 700; opacity: 0.78; }
  .act-btn { display: inline-flex; align-items: center; justify-content: center; gap: 4px; min-height: 26px; padding: 2px 9px; font-size: 12px; white-space: nowrap; }
  .decision-row { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 6px; padding-top: 8px; border-top: 1px solid var(--line-soft); }
  .decision-primary { display: inline-flex; align-items: center; gap: 6px; margin-left: auto; }
  .discard-btn { color: var(--subtle); }
  .discard-btn:hover:enabled { color: var(--danger); border-color: color-mix(in srgb, var(--danger) 42%, transparent); background: color-mix(in srgb, var(--danger) 8%, transparent); }
  .review-status { display: flex; flex-wrap: wrap; align-items: center; gap: 4px 8px; min-height: 24px; color: var(--subtle); font-size: 12px; }
  .model-review { display: grid; gap: 6px; justify-items: start; }
  .model-review small { color: var(--subtle); overflow-wrap: anywhere; }
  .model-review label { font-size: 12px; color: var(--subtle); }
  .model-review p { white-space: pre-wrap; overflow-wrap: anywhere; max-height: 160px; overflow: auto; }
</style>
