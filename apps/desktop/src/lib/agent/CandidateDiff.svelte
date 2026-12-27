<script lang="ts">
  import Icon from '../ui/Icon.svelte';
  import { hint } from '../ui/hint.svelte';
  import { t } from '../i18n.svelte';
  import { untrack } from 'svelte';
  import CandidateInstruments from './CandidateInstruments.svelte';
  import PianoRoll from '../editor/PianoRoll.svelte';
  import type { Clip, Candidate, CandidateEdit, MidiController, Snapshot, StudioAction, Track, Transport, Timeline } from '../studio';
  import { auditionSource, barNumber, barSpan, barStart, beatPosition } from '../studio';
  import { alignClips, compareInstruments, compareNotes, noteChange } from './candidate';
  import { compareControlPoints, describeControlValue, midiControllerIds, midiControllers, takeControlPoints } from '../editor/midi-controls';
  import ReviewBar from './ReviewBar.svelte';

  let { candidate, tracks, selectedClip, focus, tick, compact, timeline, loopRange, audition, auditionSolo, transport, busy, onLoopRange, onAct, onSelectClip, onCompare }: {
    candidate: Candidate;
    tracks: Track[];
    selectedClip: number | null;
    focus: CandidateEdit | null;
    tick: number;
    compact: boolean;
    timeline: Timeline;
    loopRange: {start: number; end: number} | null;
    audition: Snapshot['audition'];
    auditionSolo: boolean;
    transport: Transport;
    busy: boolean;
    onLoopRange: (start: number, end: number) => void;
    onAct: (action: StudioAction) => void;
    onSelectClip: (clip: number) => void;
    onCompare: () => void;
  } = $props();

  const sourceTracks = $derived(new Map(tracks.map(track => [track.id, track])));
  const collect = (values: Track[]) => new Map(values.flatMap((track, index) => {
    const source = sourceTracks.get(track.id);
    const profile = track.instrumentProfile;
    const fallback = track.instrumentFallback ?? (profile && source?.instrumentProfile?.id === profile.id ? source.instrumentFallback : null);
    const drumKeys = fallback?.drumMap ?? profile?.drumMap;
    return track.clips.filter(clip => !clip.audio).map(clip => [clip.id, {
      clip, track: track.id, drumKeys, label: track.name || `MIDI 轨 ${index + 1}`,
    }] as const);
  }));
  function lanes(a: Clip, b: Clip) {
    const used = new Set([...(a.midiControls ?? []), ...(b.midiControls ?? [])].map(point => point.controller));
    return midiControllerIds.filter(id => used.has(id));
  }
  const clips = $derived(collect(tracks));
  const preview = $derived(collect(candidate.previewTracks));
  const instrumentChanges = $derived(compareInstruments(tracks, candidate.previewTracks));
  const hadProjection = $derived(candidate.fresh || preview.size > 0);
  const affected = $derived.by(() => {
    const ids = new Set(candidate.groups.filter(group => group.clip).map(group => group.clip));
    for (const [id, next] of preview) {
      const previous = clips.get(id);
      if (!previous || previous.track !== next.track || previous.clip.start !== next.clip.start || previous.clip.length !== next.clip.length
        || lanes(previous.clip, next.clip).some(controller => compareControlPoints(takeControlPoints(previous.clip.midiControls, controller), takeControlPoints(next.clip.midiControls, controller)).length)) ids.add(id);
    }
    if (hadProjection) for (const id of clips.keys()) if (!preview.has(id)) ids.add(id);
    return [...ids].flatMap(id => {
      const item = preview.get(id) ?? clips.get(id);
      return item ? [item] : [];
    });
  });
  const clipId = $derived(affected.find(item => item.clip.id === selectedClip)?.clip.id ?? affected[0]?.clip.id);
  const base = $derived(clipId == null ? null : clips.get(clipId)?.clip ?? null);
  const projected = $derived(clipId == null ? null : preview.get(clipId)?.clip ?? (hadProjection ? null : base));
  const pair = $derived(alignClips(base, projected));
  const original = $derived(pair?.[0] ?? null);
  const alternate = $derived(pair?.[1] ?? null);
  let whole = $state(false);
  let requestedLane = $state<MidiController | 'velocity' | null>(null);
  let selectedComparison = $state<number>();
  const drumKeys = $derived(clipId == null ? undefined : (preview.get(clipId)?.drumKeys ?? clips.get(clipId)?.drumKeys));
  const controllerDiffs = $derived.by(() => original && alternate ? lanes(original, alternate).flatMap(controller => {
    const before = takeControlPoints(original.midiControls, controller);
    const after = takeControlPoints(alternate.midiControls, controller);
    const changes = compareControlPoints(before, after);
    return changes.length ? [{controller, before, after, changes}] : [];
  }) : []);
  const activeLane = $derived(selectedComparison === clipId && requestedLane === 'velocity' ? undefined
    : controllerDiffs.find(item => selectedComparison === clipId && requestedLane === item.controller) ?? controllerDiffs[0]);
  const controllerCount = $derived(controllerDiffs.reduce((sum, item) => sum + item.changes.length, 0));
  const layeredEdits = $derived(original && alternate
    ? compareNotes(original, alternate).sort((a, b) => a.after.start - b.after.start || a.after.pitch - b.after.pitch) : []);
  let expandEmpty = $state(false);
  const foldEmpty = $derived(original && !original.notes.length && !original.midiControls?.length && alternate?.notes.length && !activeLane);
  const changeCount = $derived(activeLane?.changes.length ?? layeredEdits.length);
  let octaveOffset = $state(0);
  let cursor = $state(0);
  const index = $derived(Math.min(cursor, Math.max(0, changeCount - 1)));
  const focal = $derived(activeLane ? null : layeredEdits[index] ?? null);
  const point = $derived(activeLane?.changes[index]);
  const focalTick = $derived(point?.tick ?? focal?.after.start);

  const variant = $derived(candidate.variant);
  $effect(() => {
    const requested = focus;
    const id = clipId;
    void variant;
    cursor = 0;
    octaveOffset = 0;
    whole = false;
    if (!requested) return;
    const note = requested.before?.id || requested.after.id;
    const match = untrack(() => layeredEdits.findIndex(edit => note ? (edit.before?.id ?? edit.after.id) === note
      : edit.after.pitch === requested.after.pitch && edit.after.start === requested.after.start));
    if (match >= 0) {
      selectedComparison = id;
      requestedLane = 'velocity';
      cursor = match;
    }
  });

  function navigate(step: number) {
    cursor = (index + step + changeCount) % changeCount;
    whole = false;
    octaveOffset = 0;
  }

  const comparison = $derived.by(() => {
    if (!original) return undefined;
    const length = original.length;
    const first = barNumber(original.start + Math.min(focalTick ?? 0, focal?.before?.start ?? Infinity), timeline);
    const last = barNumber(original.start + length - 1, timeline);
    const windowBar = Math.max(1, Math.min(first - 1, last - 3));
    const start = whole || focalTick == null ? 0 : Math.max(0, barStart(windowBar, timeline) - original.start);
    const lastTick = Math.max(focalTick ?? 0, focal?.before?.start ?? 0);
    const end = whole || focalTick == null ? length : Math.min(length, Math.max(barStart(windowBar + 4, timeline) - original.start, lastTick + 240));
    const pitch = focal?.after.pitch ?? original.notes[0]?.pitch ?? alternate?.notes[0]?.pitch ?? drumKeys?.[0]?.[0] ?? 60;
    const related = focal?.before?.pitch ?? pitch;
    const rows = Math.min(128, Math.max(30, Math.abs(pitch - related) + 5));
    const pitchBottom = Math.max(0, Math.min(128 - rows, Math.floor((pitch + related - rows + 1) / 2) + octaveOffset));
    return { start, end, pitchBottom, rows };
  });

  const changedCount = $derived(layeredEdits.filter(edit => edit.before !== null).length);
  const proposedCount = $derived(layeredEdits.filter(edit => !edit.deleted).length);
  const activeMeta = $derived(affected.find(item => item.clip.id === clipId));
  const hummingGroup = $derived(candidate.humming && projected && candidate.groups.find(item => item.transcription && item.clip === projected.id));
  let editHumming = $state(false);
  let selectedHummingNotes = $state<number[]>([]);
  const hummingEditor = $derived(editHumming && projected && hummingGroup && candidate.fresh && hummingGroup.enabled);

  const notes = $derived([...(projected?.notes ?? [])].sort((a,b) => a.start - b.start || a.pitch - b.pitch));
  const activeNote = $derived(notes.find(n => n.id === selectedHummingNotes[0]) ?? notes[0]);
  const doubts = $derived.by(() => {
    const flags = new Set(hummingGroup && hummingGroup.doubtfulNotes ? hummingGroup.doubtfulNotes.map(([t,p]) => t+':'+p) : []);
    return notes.filter(n => flags.has(n.start+':'+n.pitch));
  });
  const evidence = $derived(hummingGroup && candidate.noteReview?.group === hummingGroup.id
    && candidate.noteReview.note === activeNote?.id ? candidate.noteReview : null);

  let noteFocus = $state<CandidateEdit | null>(null);
  function nextNote(list: Clip['notes'], step: number) {
    if (!list.length) return;
    const current = list.indexOf(activeNote);
    const index = current < 0 ? list.findIndex(n => n.start >= activeNote.start) : current + step;
    const after = list[index < 0 && current < 0 ? 0 : (index + list.length) % list.length];
    selectedHummingNotes = [after.id];
    noteFocus = {before:null, after};
  }
  function inspect(listen: boolean) {
    if (activeNote && hummingGroup) onAct({kind:'inspect_transcription_note', group:hummingGroup.id, note:activeNote.id, listen});
  }

  function editHummingNotes(action: StudioAction) {
    if (!hummingGroup) return;
    if (action.kind === 'edit_notes') onAct({ kind: 'edit_humming_candidate', group: hummingGroup.id, operations: action.operations });
    else if (action.kind === 'insert_note') onAct({ kind: 'edit_humming_candidate', group: hummingGroup.id, operations: [{ kind: 'insert', note: action.note }] });
    else if (action.kind === 'seek') onAct(action);
  }

  const ignore = () => {};
</script>

<div class="panel diff-bar">
  <ReviewBar {candidate} {audition} {auditionSolo} {transport} {busy} comparing {timeline} {onAct} {onCompare}>
    {#snippet controls()}
      {#if candidate.humming}
        <div class="diff-viewport-controls">
          <button type="button" disabled={busy || !transport.deviceReady} aria-pressed={auditionSource(audition) === 'reference'} onclick={() => onAct({ kind: 'audition_humming', group:hummingGroup ? hummingGroup.id : undefined })}>试听原录音</button>
          <button type="button" disabled={busy || !hummingGroup || !candidate.fresh || !hummingGroup.enabled} aria-pressed={Boolean(hummingEditor)}
            onclick={() => { editHumming = !editHumming; selectedHummingNotes = []; noteFocus = null; }}>{hummingEditor ? '返回对比' : '编辑转录音符'}</button>
        </div>
      {/if}
      {#if original && alternate && !hummingEditor}
        <div class="diff-viewport-controls">
          {#if affected.length > 1}
            <select aria-label="对比片段" value={clipId} onchange={(event) => onSelectClip(Number(event.currentTarget.value))}>
              {#each affected as item (item.clip.id)}<option value={item.clip.id}>{item.label} · {barSpan(item.clip.start, item.clip.start + item.clip.length, timeline)}</option>{/each}
            </select>
          {:else if activeMeta}
            <span class="diff-target">{activeMeta.label} · {barSpan(activeMeta.clip.start, activeMeta.clip.start + activeMeta.clip.length, timeline)}</span>
          {/if}
          {#if controllerDiffs.length}
            <select aria-label="候选对比泳道" value={activeLane?.controller ?? 'velocity'} onchange={event => {
              selectedComparison = clipId;
              requestedLane = event.currentTarget.value as typeof requestedLane;
              cursor = 0;
              whole = false;
            }}>
              <option value="velocity">力度</option>
              {#each controllerDiffs as item (item.controller)}<option value={item.controller}>{midiControllers[item.controller].label}</option>{/each}
            </select>
          {/if}
          {#if changeCount || controllerDiffs.length}<button type="button" aria-label={whole ? '定位区域' : '全片段'} class="action-icon" aria-pressed={whole}
            use:hint={{title:whole?'定位区域':'全片段',detail:'在当前改动附近与完整片段之间切换'}} onclick={() => { whole = !whole; }}><Icon name="fit"/></button>{/if}
          {#if !drumKeys}
            <button type="button" class="action-icon" aria-label="低八度" use:hint={{title:'低八度',detail:'向下查看一个八度，音符保持原音高'}} disabled={comparison?.pitchBottom === 0} onclick={() => { octaveOffset -= 12; }}><Icon name="octave-down"/></button>
            <button type="button" class="action-icon" aria-label="高八度" use:hint={{title:'高八度',detail:'向上查看一个八度，音符保持原音高'}} disabled={comparison && comparison.pitchBottom + comparison.rows === 128} onclick={() => { octaveOffset += 12; }}><Icon name="octave-up"/></button>
          {/if}
        </div>
      {/if}
    {/snippet}
  </ReviewBar>
</div>

{#if instrumentChanges.length}
  <CandidateInstruments changes={instrumentChanges} panel />
{/if}

{#if hummingEditor}
  {#if activeNote && hummingGroup}
    <nav class="diff-viewport-controls note-review" aria-label="逐音核对">
      <button type="button" onclick={() => nextNote(notes,-1)}>上一音</button>
      <span>{notes.indexOf(activeNote)+1}/{notes.length} · MIDI {activeNote.pitch}</span>
      <button type="button" onclick={() => nextNote(notes,1)}>下一音</button>
      {#if doubts.length}<button type="button" onclick={() => nextNote(doubts,1)}>下一疑点 · {doubts.length}</button>{/if}
      <button type="button" disabled={busy || !transport.deviceReady} onclick={() => inspect(true)}>复听该音原声</button>
      <button type="button" disabled={busy} onclick={() => inspect(false)}>局部重算</button>
      {#if evidence}
        <svg width="172" height="42" role="img" aria-label="原声频谱峰值，横轴按音高排列">
          {#each evidence.peaks as peak}
            {@const height = Math.max(2,40 + peak.relative_db * 0.7)}
            <rect x={(69+12*Math.log2(peak.hz/440))*1.32} y={41-height} width="3" {height} fill="currentColor">
              <title>{peak.hz.toFixed(1)} Hz · {peak.relative_db.toFixed(1)} dB</title>
            </rect>
          {/each}
          <path d={`M${activeNote.pitch*1.32+1} 0v42`} stroke="var(--brand-text)" stroke-dasharray="3,2" />
        </svg>
        <span title={`${t('源帧')} ${evidence.startFrame}–${evidence.endFrame} · ${t('最多取前两秒')}`}>单音估计 {evidence.pitch ?? '不确定'}</span>
        {#if evidence.pitch != null && evidence.pitch !== activeNote.pitch}
          <button type="button" disabled={busy} onclick={() => editHummingNotes({kind:'edit_notes',clip:clipId!,operations:[
            {kind:'edit',before:activeNote,after:{...activeNote,pitch:evidence!.pitch!}}]})}>仅修正此候选音</button>
        {/if}
      {/if}
    </nav>
  {/if}
  <div class="panel comparison compact" aria-label="编辑转录候选">
    <PianoRoll clip={projected} clipLabel="哼唱旋律候选" {tick} edits={[]} focus={noteFocus} selectedIds={selectedHummingNotes}
      onSelect={ids => { selectedHummingNotes = ids; }} onEdit={editHummingNotes} {timeline} {drumKeys} canEditNotes={!busy} canEditControls={false} />
  </div>
{:else if original && alternate}
  {#if changeCount && focalTick != null}
    <nav class="change-nav" aria-label="定位改动">
      <button type="button" aria-label="上一处改动" use:hint={'上一处改动'} disabled={changeCount < 2} onclick={() => navigate(-1)}>‹</button>
      <span class="mono">本片段第 {index + 1} / {changeCount} 处</span>
      <button type="button" aria-label="下一处改动" use:hint={'下一处改动'} disabled={changeCount < 2} onclick={() => navigate(1)}>›</button>
      <span class="mono">{beatPosition(original.start + focalTick, timeline)}</span>
      <span class="change-label" aria-live="polite" class:deletion={focal?.deleted || (point && point.after == null)}>
        {#if focal}
          {noteChange(focal)}
        {:else if activeLane && point}
          {midiControllers[activeLane.controller].label} · {point.before == null ? '新增' : describeControlValue(activeLane.controller, point.before)}
          → {point.after == null ? '删除' : describeControlValue(activeLane.controller, point.after)}
        {/if}
      </span>
    </nav>
  {/if}
  {#if activeLane}
    <details class="panel controller-diff">
      <summary>{midiControllers[activeLane.controller].label} · {activeLane.changes.length} 处控制点改动</summary>
      <ul aria-label="控制点改动">
        {#each activeLane.changes as change (change.tick)}
          <li>
            <strong>{beatPosition(original.start + change.tick, timeline)} · tick {change.tick}</strong>
            <span>{change.before == null ? `新增 ${describeControlValue(activeLane.controller, change.after!)}`
              : change.after == null ? `删除 ${describeControlValue(activeLane.controller, change.before)}`
              : `${describeControlValue(activeLane.controller, change.before)} → ${describeControlValue(activeLane.controller, change.after)}`}</span>
          </li>
        {/each}
      </ul>
    </details>
  {/if}
  {#if foldEmpty && !compact}
    <button class="empty-original" aria-expanded={expandEmpty} onclick={() => expandEmpty = !expandEmpty}>
      <Icon name="chevron-down" size={12}/> 原版片段为空 · {expandEmpty ? '收起空白卷帘' : '展开双栏对比'}
    </button>
  {/if}
  <div class="comparison" class:compact class:single={!!foldEmpty && !expandEmpty} aria-label="原版与候选对比">
    {#if compact}
      <section class="panel diff-pane">
        <header class="diff-pane-head">
          <h2>差异叠加</h2>
          <span class="status-chip">{controllerCount ? `${controllerCount} 处控制器改动` : `${proposedCount} 处建议音符`}</span>
        </header>
        {#if activeLane}<div class="control-legend"><span class="original">原版</span><span class="proposed">候选版</span></div>{/if}
        <PianoRoll clip={original} {tick} edits={layeredEdits} focus={focal} selectedIds={[]} onSelect={ignore} onEdit={onAct} readOnly {comparison} {timeline} {loopRange} {onLoopRange}
          {drumKeys} comparisonController={activeLane?.controller} comparisonOriginal={activeLane?.before} comparisonPoints={activeLane?.after} />
      </section>
    {:else}
      {#if !foldEmpty || expandEmpty}
      <section class="panel diff-pane">
        <header class="diff-pane-head">
          <h2>原版</h2>
          <span class="status-chip warning">{activeLane ? `${activeLane.before.length} 个控制点` : changedCount ? `${changedCount} 处将被替换` : '保持原样'}</span>
        </header>
        <PianoRoll clip={original} {tick} edits={layeredEdits} focus={focal} selectedIds={[]} onSelect={ignore} onEdit={onAct}
          readOnly comparisonRole="original" {comparison} {timeline} {loopRange} {onLoopRange} {drumKeys} comparisonController={activeLane?.controller} />
      </section>
      {/if}
      <section class="panel diff-pane">
        <header class="diff-pane-head">
          <h2>候选版</h2>
          <span class="status-chip">{activeLane ? `${activeLane.after.length} 个控制点` : `${proposedCount} 处建议音符`}</span>
        </header>
        <PianoRoll clip={alternate} {tick} edits={layeredEdits} focus={focal} selectedIds={[]} onSelect={ignore} onEdit={onAct}
          readOnly comparisonRole="candidate" {comparison} {timeline} {loopRange} {onLoopRange} {drumKeys} comparisonController={activeLane?.controller} />
      </section>
    {/if}
  </div>
{:else if !instrumentChanges.length}
  <section class="panel blank-diff"><h2>编排与混音改动</h2><p>在审查栏查看各组修改。</p></section>
{/if}

<style>
  .note-review { font-size: 12px; max-height: 100px; overflow: auto; flex: none; }
  .diff-bar { flex: none; max-height: 40%; overflow: auto; }
  .change-nav { display: flex; align-items: center; gap: 8px; color: var(--subtle); font-size: 12px; padding-inline: 6px; }
  .change-nav button { min-height: 24px; min-width: 26px; font-size: 18px; line-height: 1; padding: 0 4px; }
  .change-label { color: var(--brand-text); font-weight: 600; }
  .change-label.deletion { color: var(--danger); }
  .diff-viewport-controls { display: inline-flex; align-items: center; flex-wrap: wrap; min-width: 0; gap: 5px; padding-left: 8px; border-left: 1px solid var(--selection-line); }
  .diff-viewport-controls select, .diff-viewport-controls button { max-width: 100%; min-height: 24px; padding: 1px 7px; font-size: 12px; }
  .diff-target { font-size: 12px; color: var(--brand-text); opacity: 0.85; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .empty-original { display:flex; align-items:center; gap:6px; color:var(--subtle); font-size:12px; border-color:var(--line); }
  .empty-original:not([aria-expanded=true]) :global(svg) { transform:rotate(-90deg); }
  .comparison.single { grid-template-columns:minmax(0,1fr); }
  .comparison { display: grid; flex: 1; grid-template-columns: repeat(2, minmax(0,1fr)); gap: 8px; min-width: 0; min-height: 160px; }
  .comparison.compact { grid-template-columns: minmax(0, 1fr); min-height: 166px; }
  .comparison.compact :global(.piano-roll.readonly .canvas-frame) { min-height: 108px; }
  .diff-pane { display: flex; flex-direction: column; min-width: 0; min-height: 0; overflow: hidden; }
  .diff-pane-head { display: flex; align-items: center; justify-content: space-between; gap: 8px; padding: 6px 10px; border-bottom: 1px solid var(--line); background: var(--panel); }
  .controller-diff { flex: none; min-width: 0; }
  .controller-diff summary { padding: 3px 10px; cursor: pointer; font-size: 12px; font-weight: 600; }
  .controller-diff ul { margin: 0 8px 5px; padding: 0 4px; max-height: 68px; overflow: auto; list-style: none; }
  .controller-diff li { display: flex; flex-wrap: wrap; gap: 4px 10px; padding: 2px 4px; border-top: 1px solid var(--line-soft); font-size: 12px; }
  .control-legend { display: flex; gap: 12px; padding: 3px 10px; font-size: 11.5px; }
  .control-legend span::before { display: inline-block; width: 14px; margin-right: 4px; content: ''; border-top: 2px solid currentColor; vertical-align: middle; }
  .control-legend .original { color: var(--subtle); }
  .control-legend .original::before { border-top-style: dashed; }
  .control-legend .proposed { color: var(--brand-text); }
  .blank-diff { padding: 16px; }
</style>
