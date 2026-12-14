<script lang="ts">
  import { hint, type HintSpec } from './hint.svelte';

  let {
    label,
    value,
    min = 0,
    max = 100,
    step = 1,
    defaultValue = 0,
    bipolar = false,
    size = 38,
    disabled = false,
    format,
    tip,
    onPreview,
    onCommit,
    onCancel,
  }: {
    label: string;
    value: number;
    min?: number;
    max?: number;
    step?: number;
    defaultValue?: number;
    bipolar?: boolean;
    size?: number;
    disabled?: boolean;
    format?: (v: number) => string;
    tip?: HintSpec;
    onPreview?: (v: number) => void;
    onCommit: (v: number) => void;
    onCancel?: () => void;
  } = $props();

  let dragging = $state(false);
  let dragStartY = 0;
  let dragStartValue = 0;
  let draft = $state<number | null>(null);

  const shown = $derived(draft ?? value);
  const clamped = $derived(Math.min(max, Math.max(min, shown)));
  const ratio = $derived(max === min ? 0 : (clamped - min) / (max - min));
  const zeroRatio = $derived(max === min ? 0.5 : Math.min(1, Math.max(0, (0 - min) / (max - min))));

  const START_DEG = -135;
  const SWEEP_DEG = 270;
  const angleDeg = $derived(START_DEG + ratio * SWEEP_DEG);

  // SVG 弧线计算（半径 15，圆心 20,20）
  const CX = 20;
  const CY = 20;
  const R = 15.2;

  function polar(deg: number) {
    const rad = ((deg - 90) * Math.PI) / 180;
    return { x: CX + R * Math.cos(rad), y: CY + R * Math.sin(rad) };
  }

  function arcPath(fromRatio: number, toRatio: number) {
    const a = Math.min(fromRatio, toRatio);
    const b = Math.max(fromRatio, toRatio);
    if (b - a < 0.002) return '';
    const d0 = START_DEG + a * SWEEP_DEG;
    const d1 = START_DEG + b * SWEEP_DEG;
    const p0 = polar(d0);
    const p1 = polar(d1);
    const largeArc = d1 - d0 > 180 ? 1 : 0;
    return `M ${p0.x.toFixed(2)} ${p0.y.toFixed(2)} A ${R} ${R} 0 ${largeArc} 1 ${p1.x.toFixed(2)} ${p1.y.toFixed(2)}`;
  }

  const trackPath = $derived(arcPath(0, 1));
  const activePath = $derived(bipolar ? arcPath(zeroRatio, ratio) : arcPath(0, ratio));
  const valueText = $derived(format ? format(clamped) : String(Math.round(clamped)));

  function quantize(raw: number) {
    const q = Math.round((raw - min) / step) * step + min;
    return Math.min(max, Math.max(min, Number(q.toFixed(4))));
  }

  function down(event: PointerEvent) {
    if (disabled || event.button !== 0) return;
    event.preventDefault();
    (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
    dragging = true;
    dragStartY = event.clientY;
    dragStartValue = clamped;
    draft = clamped;
  }

  function move(event: PointerEvent) {
    if (!dragging) return;
    const span = max - min;
    const pixels = event.shiftKey ? 360 : 120;
    const next = quantize(dragStartValue + ((dragStartY - event.clientY) / pixels) * span);
    if (next !== draft) {
      draft = next;
      onPreview?.(next);
    }
  }

  function finish(commitValue: boolean) {
    if (!dragging) return;
    const final = draft;
    dragging = false;
    draft = null;
    if (commitValue && final !== null) onCommit(final);
    else onCancel?.();
  }

  function dblclick() {
    if (disabled) return;
    const reset = quantize(defaultValue);
    draft = null;
    onPreview?.(reset);
    onCommit(reset);
  }

  function wheel(event: WheelEvent) {
    if (disabled) return;
    event.preventDefault();
    const delta = (event.deltaY < 0 ? 1 : -1) * (event.shiftKey ? step : Math.max(step, (max - min) / 40));
    const next = quantize(clamped + delta);
    if (next !== clamped) {
      onPreview?.(next);
      onCommit(next);
    }
  }

  function keydown(event: KeyboardEvent) {
    if (disabled) return;
    if (event.key === 'Escape' && dragging) {
      event.preventDefault();
      finish(false);
      return;
    }
    const big = Math.max(step, (max - min) / 10);
    let next: number | null = null;
    if (event.key === 'ArrowUp' || event.key === 'ArrowRight') next = quantize(clamped + (event.shiftKey ? step : Math.max(step, (max - min) / 50)));
    else if (event.key === 'ArrowDown' || event.key === 'ArrowLeft') next = quantize(clamped - (event.shiftKey ? step : Math.max(step, (max - min) / 50)));
    else if (event.key === 'PageUp') next = quantize(clamped + big);
    else if (event.key === 'PageDown') next = quantize(clamped - big);
    else if (event.key === 'Home') next = min;
    else if (event.key === 'End') next = max;
    else if (event.key === 'Backspace' || event.key === 'Delete') next = quantize(defaultValue);
    if (next === null) return;
    event.preventDefault();
    event.stopPropagation();
    if (next !== clamped) {
      onPreview?.(next);
      onCommit(next);
    }
  }
</script>

<div class="knob-cell" class:disabled class:dragging>
  <div
    class="knob-dial"
    role="slider"
    tabindex={disabled ? -1 : 0}
    aria-label={label}
    aria-valuemin={min}
    aria-valuemax={max}
    aria-valuenow={clamped}
    aria-valuetext={valueText}
    aria-disabled={disabled}
    style:width={`${size}px`}
    style:height={`${size}px`}
    use:hint={tip ?? { title: label, detail: `上下拖拽调节（Shift 微调 · 双击恢复默认） · 当前 ${valueText}` }}
    onpointerdown={down}
    onpointermove={move}
    onpointerup={() => finish(true)}
    onpointercancel={() => finish(false)}
    ondblclick={dblclick}
    onwheel={wheel}
    onkeydown={keydown}
  >
    <svg viewBox="0 0 40 40" width={size} height={size} aria-hidden="true">
      <path d={trackPath} class="arc-bg" />
      {#if activePath}
        <path d={activePath} class="arc-val" />
      {/if}
      <circle cx="20" cy="20" r="10.8" class="cap-outer" />
      <circle cx="20" cy="20" r="9.4" class="cap-inner" />
      <g transform={`rotate(${angleDeg.toFixed(1)} 20 20)`}>
        <line x1="20" y1="12.2" x2="20" y2="17" class="pointer" />
      </g>
    </svg>
  </div>
  <span class="knob-label">{label}</span>
  <output class="knob-val mono">{valueText}</output>
</div>

<style>
  .knob-cell {
    display: grid;
    justify-items: center;
    gap: 2px;
    min-width: 0;
    user-select: none;
  }
  .knob-dial {
    display: grid;
    place-items: center;
    border-radius: 50%;
    cursor: ns-resize;
    touch-action: none;
    transition: transform 110ms var(--ease);
  }
  .knob-dial:hover { transform: scale(1.04); }
  .knob-cell.dragging .knob-dial { transform: scale(1.06); }
  .knob-cell.disabled { opacity: 0.45; }
  .knob-cell.disabled .knob-dial { cursor: default; transform: none; }
  .arc-bg {
    fill: none;
    stroke: var(--line);
    stroke-width: 2.6;
    stroke-linecap: round;
  }
  .arc-val {
    fill: none;
    stroke: var(--slider-accent, var(--track-accent, var(--focus)));
    stroke-width: 2.8;
    stroke-linecap: round;
    filter: drop-shadow(0 0 2px color-mix(in srgb, var(--slider-accent, var(--focus)) 40%, transparent));
  }
  .cap-outer {
    fill: var(--panel);
    stroke: var(--line);
    stroke-width: 1.1;
  }
  .cap-inner {
    fill: var(--surface-raised, var(--paper));
  }
  .pointer {
    stroke: var(--ink);
    stroke-width: 2;
    stroke-linecap: round;
  }
  .knob-cell.dragging .pointer {
    stroke: var(--brand-text);
  }
  .knob-label {
    font-size: 11px;
    color: var(--subtle);
    line-height: 1.2;
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .knob-val {
    font-size: 10.5px;
    color: var(--ink);
    line-height: 1.1;
  }
</style>
