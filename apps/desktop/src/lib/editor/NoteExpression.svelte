<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { pitchName, type Clip, type MidiControlPoint, type Note, type StudioAction } from '../studio';
  import { clamp } from './editor-grid';
  import { curveShapes, dimensionPoints, dimensions, drawSegment, mergeExpression, neutral, type Brush, type Dimension } from './midi-controls';

  let { clip, notes, disabled, onEdit, onClose }: {
    clip: Clip | null; notes: Note[]; disabled: boolean;
    onEdit: (action: StudioAction) => void; onClose: () => void;
  } = $props();
  let dialog: HTMLDialogElement;
  let graph: SVGSVGElement;
  onMount(() => dialog.showModal());

  const signature = $derived(JSON.stringify([clip?.id, notes.map(n => [n, clip?.expression?.[n.id]])]));
  const initial = untrack(() => signature);
  const stale = $derived(signature !== initial);
  const source = untrack(() => notes.reduce((a, b) => a.length >= b.length ? a : b));
  const original = untrack(() => $state.snapshot(clip?.expression?.[source.id] ?? neutral));
  const mixedLift = untrack(() => notes.some(n => (clip?.expression?.[n.id]?.lift ?? neutral.lift) !== original.lift));
  let lift = $state<number | undefined>(mixedLift ? undefined : original.lift);
  let axis = $state<Dimension>('pressure');
  let brush = $state<Brush>('free');
  let changes = $state<Partial<Record<Dimension, MidiControlPoint[]>>>({});
  let index = $state(0);
  let stroke = $state<{ pointer: number; start: MidiControlPoint; last: MidiControlPoint; points: MidiControlPoint[]; moved: boolean }>();
  let overflow = $state(false);
  const range = $derived(dimensions.find(item => item[0] === axis)!);
  const points = $derived(changes[axis] ?? dimensionPoints(original, axis));
  const current = $derived(points[index]);
  const nextTick = $derived(points[index + 1]?.tick ?? source.length);
  const preview = $derived(stroke?.points ?? points);
  const marker = $derived(stroke?.last ?? current);
  const x = (p: MidiControlPoint) => p.tick / Math.max(1, source.length - 1) * 512;
  const y = (p: MidiControlPoint) => (range[3] - p.value) / (range[3] - range[2]) * 160;
  const path = $derived('M0 ' + y(preview[0]) + preview.slice(1).map(p => 'H' + x(p) + 'V' + y(p)).join('') + 'H512');

  function replace(next: MidiControlPoint[], selected: number) {
    overflow = next.length > 4096;
    if (overflow) return;
    changes[axis] = next;
    index = selected;
  }

  function changePoint(input: HTMLInputElement, key: 'tick' | 'value') {
    if (!input.checkValidity()) {
      input.value = String(current[key]);
      return;
    }
    const next = points.slice();
    next[index] = { ...current, [key]: input.valueAsNumber };
    replace(next, index);
  }

  function position(event: PointerEvent) {
    const rect = graph.getBoundingClientRect();
    const time = clamp((event.clientX - rect.left) / rect.width, 0, 1);
    const ratio = clamp((rect.bottom - event.clientY) / rect.height, 0, 1);
    return { tick: Math.round(time * (source.length - 1)), value: Math.round(range[2] + ratio * (range[3] - range[2])) };
  }

  function startStroke(event: PointerEvent) {
    if (disabled || stale || stroke || event.button !== 0) return;
    graph.setPointerCapture(event.pointerId);
    const start = position(event);
    const hit = points.findIndex(p => Math.hypot(x(p) - x(start), y(p) - y(start)) < 6);
    const first = hit < 0 ? start : points[hit];
    if (hit >= 0) index = hit;
    stroke = { pointer: event.pointerId, start: first, last: first, moved: hit < 0,
      points: hit < 0 ? drawSegment(points, first, first, brush, source.length) : points };
  }

  function draw(event: PointerEvent) {
    if (!stroke || stroke.pointer !== event.pointerId) return;
    const next = position(event);
    if (!stroke.moved && Math.hypot(x(next) - x(stroke.start), y(next) - y(stroke.start)) < 6) return;
    stroke.moved = true;
    const free = brush === 'free';
    stroke.points = drawSegment(free ? stroke.points : points, free ? stroke.last : stroke.start, next, brush, source.length);
    stroke.last = next;
  }

  function finish(event: PointerEvent) {
    if (!stroke || stroke.pointer !== event.pointerId) return;
    draw(event);
    const { points: result, last, moved } = stroke;
    stroke = undefined;
    if (moved) replace(result, result.findIndex(p => p.tick === last.tick));
  }

  function cancelStroke() {
    if (stroke && graph.hasPointerCapture(stroke.pointer)) graph.releasePointerCapture(stroke.pointer);
    stroke = undefined;
  }

  function apply(clear = false) {
    if (!clip || disabled || stale || stroke || !notes.length || notes.length > 512) return;
    const edits: Extract<StudioAction, {kind: 'set_note_expressions'}>['edits'] = [];
    for (const note of notes) {
      const before = clip.expression?.[note.id] ?? null;
      const base = before ?? neutral;
      const expression = clear ? null : {
        ...base, lift: lift ?? base.lift, points: mergeExpression(base, changes, source.length, note.length),
      };
      if (!before && expression && expression.lift===neutral.lift &&
          expression.points.every(p=>dimensions.every(([key])=>p[key]===neutral.points[0][key]))) continue;
      if (expression && expression.points.length > 4096) {
        overflow = true;
        return;
      }
      if (clear ? before !== null : JSON.stringify(expression) !== JSON.stringify(base)) edits.push({ note: note.id, expression });
    }
    if (edits.length === 1) onEdit({ kind: 'set_note_expression', clip: clip.id, ...edits[0] });
    else if (edits.length) onEdit({ kind: 'set_note_expressions', clip: clip.id, edits });
    dialog.close();
  }
</script>

<svelte:window onblur={cancelStroke} />
<dialog class="studio-dialog" bind:this={dialog} aria-label="逐音表情" onclose={onClose}
  oncancel={event => { if (stroke) { event.preventDefault(); cancelStroke(); } }}>
  <form onsubmit={event => { event.preventDefault(); apply(); }}>
    <header>
      <h3>逐音表情 · MPE</h3>
      <span>{pitchName(source.pitch)} · {source.length} tick</span>
      {#if notes.length > 1}<strong>{notes.length} 个音符</strong>{/if}
    </header>
    {#if notes.length > 1}<p>曲线以最长音符为准，只将改动的维度按时值缩放到各音。</p>{/if}
    <div>
      <select aria-label="表情维度" value={axis} disabled={!!stroke} onchange={event => {
        axis = event.currentTarget.value as Dimension;
        index = 0;
      }}>
        {#each dimensions as [name, label]}<option value={name}>{label}</option>{/each}
      </select>
      <select aria-label="泳道画笔" bind:value={brush} disabled={!!stroke}>
        <option value="free">自由绘制</option>
        {#each curveShapes as [shape, label]}<option value={shape}>{label}</option>{/each}
      </select>
      <button type="button" disabled={!!stroke || !changes[axis]} onclick={() => {
        delete changes[axis]; index = 0; overflow = false;
      }}>还原当前维度</button>
      <label>释放速度 <input type="number" min="0" max="127" placeholder="—" required={!mixedLift} bind:value={lift} /></label>
    </div>
    <section>
      <span>{range[3]}</span><span>{range[2]}</span>
      <svg bind:this={graph} viewBox="0 0 512 160" preserveAspectRatio="none" aria-hidden="true"
        onpointerdown={startStroke} onpointermove={draw} onpointerup={finish} onpointercancel={cancelStroke} onlostpointercapture={cancelStroke}>
        <path d="M0 80H512 M128 0V160 M256 0V160 M384 0V160" stroke="var(--line)" />
        <path d={path} fill="none" stroke="var(--brand)" stroke-width="1.8" />
        {#if preview.length <= 160}
          {#each preview as p}<circle cx={x(p)} cy={y(p)} r="2.8" fill="var(--brand)" />{/each}
        {/if}
        <circle cx={x(marker)} cy={y(marker)} r="4.5" fill="var(--paper)" stroke="var(--brand-text)" stroke-width="2" />
      </svg>
    </section>
    <p>拖动绘制曲线，点击选点或加点。 <output class="mono">{marker.tick} tick · {marker.value}</output></p>
    <fieldset disabled={!!stroke}>
      <select aria-label="选择控制点" bind:value={index}>
        {#each points as p, i}<option value={i}>{p.tick} · {p.value}</option>{/each}
      </select>
      <label>音内 tick <input type="number" required readonly={index === 0} min={index ? points[index - 1].tick + 1 : 0}
        max={nextTick - 1} value={current.tick} onchange={event => changePoint(event.currentTarget, 'tick')} /></label>
      <label>{range[1]} <input type="number" required min={range[2]} max={range[3]} value={current.value}
        onchange={event => changePoint(event.currentTarget, 'value')} /></label>
      <button type="button" disabled={nextTick <= current.tick + 1 || points.length >= 4096} onclick={() => {
        const next = points.slice();
        next.splice(index + 1, 0, { tick: Math.min(current.tick + 120, nextTick - 1), value: current.value });
        replace(next, index + 1);
      }}>添加控制点</button>
      <button type="button" disabled={index === 0} onclick={() => replace(points.filter((_, i) => i !== index), index - 1)}>移除</button>
    </fieldset>
    {#if stale}<p role="alert">选区或表情已变化，请重新打开。</p>
    {:else if overflow}<p role="alert">每个音符最多 4096 个表情点。</p>{/if}
    <footer>
      <button type="button" class="plain" disabled={stale || disabled || !!stroke || !notes.some(n => clip?.expression?.[n.id])}
        onclick={() => apply(true)}>{notes.length > 1 ? '清除选区表情' : '清除逐音表情'}</button>
      <button type="button" onclick={() => dialog.close()}>取消</button>
      <button type="submit" class="primary" disabled={stale || disabled || !!stroke}>应用</button>
    </footer>
  </form>
</dialog>

<style>
  form { display: grid; gap: 12px; font-size: 12px; }
  div, header, fieldset, footer { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; }
  header span, div label, footer .plain { margin-right: auto; }
  h3, p, fieldset { margin: 0; }
  fieldset { border: none; padding: 0; }
  input { width: 9ch; }
  span, p { color: var(--subtle); }
  output { float: right; color: var(--brand-text); }
  section { display: grid; grid-template-columns: 6ch minmax(0, 1fr); gap: 8px; text-align: right; padding: 10px; background: var(--paper); border: 1px solid var(--line); border-radius: 6px; }
  section span + span { align-self: end; }
  svg { grid-area: 1 / 2 / 3 / 3; width: 100%; height: 160px; overflow: visible; cursor: crosshair; touch-action: none; user-select: none; }
</style>
