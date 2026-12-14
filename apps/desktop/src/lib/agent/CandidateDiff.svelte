<script lang="ts">
  import CandidateInstruments from './CandidateInstruments.svelte';
  import PianoRoll from '../editor/PianoRoll.svelte';
  import type { Candidate, CandidateEdit, MidiController, Snapshot, StudioAction, Track, Transport, Timeline } from '../studio';
  import { auditionSource, barNumber, barSpan, barStart, beatPosition } from '../studio';
  import { alignClips, compareInstruments, compareNotes } from './candidate';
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
  const clips = $derived(collect(tracks));
  const preview = $derived(collect(candidate.previewTracks));
  const instrumentChanges = $derived(compareInstruments(tracks, candidate.previewTracks));
  const hadProjection = $derived(candidate.fresh || preview.size > 0);
  const affected = $derived.by(() => {
    const ids = new Set(candidate.groups.filter(group => group.clip).map(group => group.clip));
    for (const [id, next] of preview) {
      const previous = clips.get(id);
      if (!previous || previous.track !== next.track || previous.clip.start !== next.clip.start || previous.clip.length !== next.clip.length
        || midiControllerIds.some(controller => compareControlPoints(takeControlPoints(previous.clip.midiControls, controller), takeControlPoints(next.clip.midiControls, controller)).length)) ids.add(id);
    }
    if (hadProjection) for (const id of clips.keys()) if (!preview.has(id)) ids.add(id);
    return [...ids].flatMap(id => {
      const item = preview.get(id) ?? clips.get(id);
      return item ? [item] : [];
    });
  });
  const clipId = $derived(affected.find(item => item.clip.id === selectedClip)?.clip.id ?? affected[0]?.clip.id);
  const group = $derived(candidate.groups.find(item => item.clip === clipId));
  const base = $derived(clipId == null ? null : clips.get(clipId)?.clip ?? null);
  const edits = $derived(group ? candidate.groups.filter((item) => item.clip === group.clip && item.enabled && item.fresh).flatMap((item) => item.edits) : []);
  const projected = $derived(clipId == null ? null : preview.get(clipId)?.clip ?? (hadProjection ? null : base));
  const pair = $derived(alignClips(base, projected));
  const original = $derived(pair?.[0] ?? null);
  const alternate = $derived(pair?.[1] ?? null);
  let whole = $state(false);
  let requestedLane = $state<MidiController | 'velocity' | null>(null);
  let selectedComparison = $state<number>();
  const drumKeys = $derived(clipId == null ? undefined : (preview.get(clipId)?.drumKeys ?? clips.get(clipId)?.drumKeys));
  const controllerDiffs = $derived.by(() => original && alternate ? midiControllerIds.flatMap(controller => {
    const before = takeControlPoints(original.midiControls, controller);
    const after = takeControlPoints(alternate.midiControls, controller);
    const changes = compareControlPoints(before, after);
    return changes.length ? [{controller, before, after, changes}] : [];
  }) : []);
  const activeLane = $derived(selectedComparison === clipId && requestedLane === 'velocity' ? undefined
    : controllerDiffs.find(item => selectedComparison === clipId && requestedLane === item.controller) ?? controllerDiffs[0]);
  const controllerCount = $derived(controllerDiffs.reduce((sum, item) => sum + item.changes.length, 0));
  let octaveOffset = $state(0);
  const comparison = $derived.by(() => {
    if (!original) return undefined;
    const focal = focus ?? edits[0];
    const length = original.length;
    const focalTick = activeLane?.changes[0]?.tick ?? focal?.after.start;
    const first = barNumber(original.start + (focalTick ?? 0), timeline);
    const last = barNumber(original.start + length - 1, timeline);
    const windowBar = Math.min(first, last - 3);
    const start = whole || focalTick == null ? 0 : Math.max(0, barStart(windowBar, timeline) - original.start);
    const pitch = focal?.after.pitch ?? original.notes[0]?.pitch ?? alternate?.notes[0]?.pitch ?? drumKeys?.[0]?.[0] ?? 60;
    const related = focal?.before?.pitch ?? pitch;
    const pitchBottom = Math.max(0, Math.min(98, Math.floor((pitch + related - 29) / 2) + octaveOffset));
    return { start, end: whole || focalTick == null ? length : Math.min(length, barStart(windowBar + 4, timeline) - original.start), pitchBottom };
  });

  const layeredEdits = $derived(original && alternate ? compareNotes(original, alternate) : []);
  const changedCount = $derived(layeredEdits.filter(edit => edit.before !== null).length);
  const proposedCount = $derived(layeredEdits.filter(edit => !edit.deleted).length);
  const activeMeta = $derived(affected.find(item => item.clip.id === clipId));
  const hummingGroup = $derived(candidate.humming && projected && candidate.groups.find(item => item.transcription && item.clip === projected.id));
  let editHumming = $state(false);
  let selectedHummingNotes = $state<number[]>([]);
  const hummingEditor = $derived(editHumming && projected && hummingGroup && candidate.fresh && hummingGroup.enabled);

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
          <button type="button" disabled={busy || !transport.deviceReady} aria-pressed={auditionSource(audition) === 'reference'} onclick={() => onAct({ kind: 'audition_humming' })}>试听原录音</button>
          <button type="button" disabled={busy || !hummingGroup || !candidate.fresh || !hummingGroup.enabled} aria-pressed={Boolean(hummingEditor)}
            onclick={() => { editHumming = !editHumming; selectedHummingNotes = []; }}>{hummingEditor ? '返回对比' : '编辑转录音符'}</button>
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
            }}>
              <option value="velocity">力度</option>
              {#each controllerDiffs as item (item.controller)}<option value={item.controller}>{midiControllers[item.controller].label}</option>{/each}
            </select>
          {/if}
          {#if focus || edits.length || controllerDiffs.length}<button type="button" aria-pressed={whole} onclick={() => { whole = !whole; }}>{whole ? '定位区域' : '全片段'}</button>{/if}
          {#if !drumKeys}
            <button type="button" disabled={comparison?.pitchBottom === 0} onclick={() => { octaveOffset -= 12; }}>低八度</button>
            <button type="button" disabled={comparison?.pitchBottom === 98} onclick={() => { octaveOffset += 12; }}>高八度</button>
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
  <div class="panel comparison compact" aria-label="编辑哼唱候选">
    <PianoRoll clip={projected} clipLabel="哼唱旋律候选" {tick} edits={[]} focus={null} selectedIds={selectedHummingNotes}
      onSelect={ids => { selectedHummingNotes = ids; }} onEdit={editHummingNotes} {timeline} {drumKeys} canEditNotes={!busy} canEditControls={false} />
  </div>
{:else if original && alternate}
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
  <div class="comparison" class:compact aria-label="原版与候选对比">
    {#if compact}
      <section class="panel diff-pane">
        <header class="diff-pane-head">
          <h2>差异叠加</h2>
          <span class="status-chip">{controllerCount ? `${controllerCount} 处控制器改动` : `${proposedCount} 处建议音符`}</span>
        </header>
        {#if activeLane}<div class="control-legend"><span class="original">原版</span><span class="proposed">候选版</span></div>{/if}
        <PianoRoll clip={original} {tick} edits={layeredEdits} {focus} selectedIds={[]} onSelect={ignore} onEdit={onAct} readOnly {comparison} {timeline} {loopRange} {onLoopRange}
          {drumKeys} comparisonController={activeLane?.controller} comparisonOriginal={activeLane?.before} comparisonPoints={activeLane?.after} />
      </section>
    {:else}
      <section class="panel diff-pane">
        <header class="diff-pane-head">
          <h2>原版</h2>
          <span class="status-chip warning">{activeLane ? `${activeLane.before.length} 个控制点` : changedCount ? `${changedCount} 处将被替换` : '保持原样'}</span>
        </header>
        <PianoRoll clip={original} {tick} edits={layeredEdits} {focus} selectedIds={[]} onSelect={ignore} onEdit={onAct}
          readOnly comparisonRole="original" {comparison} {timeline} {loopRange} {onLoopRange} {drumKeys} comparisonController={activeLane?.controller} />
      </section>
      <section class="panel diff-pane">
        <header class="diff-pane-head">
          <h2>候选版</h2>
          <span class="status-chip">{activeLane ? `${activeLane.after.length} 个控制点` : `${proposedCount} 处建议音符`}</span>
        </header>
        <PianoRoll clip={alternate} {tick} edits={layeredEdits} {focus} selectedIds={[]} onSelect={ignore} onEdit={onAct}
          readOnly comparisonRole="candidate" {comparison} {timeline} {loopRange} {onLoopRange} {drumKeys} comparisonController={activeLane?.controller} />
      </section>
    {/if}
  </div>
{:else if !instrumentChanges.length}
  <section class="panel blank-diff"><h2>编排与混音改动</h2><p>在审查栏查看各组修改。</p></section>
{/if}

<style>
  .diff-bar { flex: 0 0 auto; overflow: hidden; }
  .diff-viewport-controls { display: inline-flex; align-items: center; flex-wrap: wrap; min-width: 0; gap: 5px; padding-left: 8px; border-left: 1px solid var(--selection-line); }
  .diff-viewport-controls select, .diff-viewport-controls button { max-width: 100%; min-height: 24px; padding: 1px 7px; font-size: 12px; }
  .diff-target { font-size: 12px; color: var(--brand-text); opacity: 0.85; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .comparison { display: grid; flex: 1; grid-template-columns: repeat(2, minmax(0,1fr)); gap: 8px; min-width: 0; min-height: 250px; }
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
