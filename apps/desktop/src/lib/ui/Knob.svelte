<script lang="ts">
  import { t } from '../i18n.svelte';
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

  const uid = $props.id();
  const WHEEL_COMMIT_DELAY_MS = 200;

  let dialEl: HTMLDivElement | undefined;
  let dragging = $state(false);
  let wheelActive = $state(false);
  let fineMode = $state(false);
  let draft = $state<number | null>(null);
  let readoutPos = $state<{ left: number; top: number; below: boolean } | null>(null);

  // 拖拽增量累计状态，避免中途按放 Shift 触发跳变
  let lastY = 0;
  let rawValue = 0;
  let dragStartValue = 0;

  // 滚轮防抖合并提交状态
  let wheelTimer: ReturnType<typeof setTimeout> | undefined;
  let wheelStartValue: number | null = null;

  const shown = $derived(draft ?? value);
  const clamped = $derived(Math.min(max, Math.max(min, shown)));
  const ratio = $derived(max === min ? 0 : (clamped - min) / (max - min));
  const zeroRatio = $derived(max === min ? 0.5 : Math.min(1, Math.max(0, (0 - min) / (max - min))));

  const START_DEG = -135;
  const SWEEP_DEG = 270;
  const angleDeg = $derived(START_DEG + ratio * SWEEP_DEG);

  // SVG 弧线计算（半径 15.2，圆心 20,20）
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
  const showReadout = $derived((dragging || wheelActive) && readoutPos !== null);

  function quantize(raw: number) {
    const q = Math.round((raw - min) / step) * step + min;
    return Math.min(max, Math.max(min, Number(q.toFixed(4))));
  }

  function updateReadoutPosition() {
    if (!dialEl || typeof window === 'undefined') {
      readoutPos = null;
      return;
    }
    const rect = dialEl.getBoundingClientRect();
    const margin = 12;
    const gap = 8;
    const cx = Math.max(margin + 28, Math.min(window.innerWidth - margin - 28, rect.left + rect.width / 2));
    const below = rect.top < 38;
    readoutPos = {
      left: cx,
      top: below ? rect.bottom + gap : rect.top - gap,
      below,
    };
  }

  function clearWheelTimer() {
    if (wheelTimer !== undefined) {
      clearTimeout(wheelTimer);
      wheelTimer = undefined;
    }
  }

  function cancelPendingWheel() {
    clearWheelTimer();
    wheelActive = false;
    wheelStartValue = null;
  }

  function down(event: PointerEvent) {
    if (disabled || event.button !== 0) return;
    event.preventDefault();
    (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
    // 若滚轮防抖尚未提交，继承其起始基准以便与本次拖拽合并为单次撤销
    const origin = wheelStartValue ?? clamped;
    clearWheelTimer();
    wheelActive = false;
    wheelStartValue = null;
    dragging = true;
    fineMode = event.shiftKey;
    lastY = event.clientY;
    dragStartValue = origin;
    rawValue = clamped;
    draft = clamped;
    updateReadoutPosition();
  }

  function move(event: PointerEvent) {
    if (!dragging) return;
    const dy = lastY - event.clientY;
    lastY = event.clientY;
    fineMode = event.shiftKey;
    const span = max - min;
    if (span === 0 || dy === 0) return;
    const pixels = event.shiftKey ? 360 : 120;
    rawValue = Math.min(max, Math.max(min, rawValue + (dy / pixels) * span));
    const next = quantize(rawValue);
    if (next !== draft) {
      draft = next;
      onPreview?.(next);
    }
  }

  function finish(commitValue: boolean) {
    if (!dragging) return;
    const final = draft;
    const changed = final !== null && final !== dragStartValue;
    dragging = false;
    fineMode = false;
    draft = null;
    readoutPos = null;
    if (commitValue) {
      if (changed) onCommit(final);
    } else {
      onCancel?.();
    }
  }

  function dblclick() {
    if (disabled) return;
    const origin = wheelStartValue ?? clamped;
    cancelPendingWheel();
    fineMode = false;
    readoutPos = null;
    const reset = quantize(defaultValue);
    draft = null;
    if (reset !== origin || reset !== clamped) {
      onPreview?.(reset);
      onCommit(reset);
    }
  }

  function wheel(event: WheelEvent) {
    if (disabled || dragging) return;
    event.preventDefault();
    const current = draft ?? clamped;
    if (wheelStartValue === null) wheelStartValue = clamped;
    fineMode = event.shiftKey;
    wheelActive = true;
    updateReadoutPosition();
    const delta = (event.deltaY < 0 ? 1 : -1) * (event.shiftKey ? step : Math.max(step, (max - min) / 40));
    const next = quantize(current + delta);
    if (next !== current) {
      draft = next;
      onPreview?.(next);
    }
    clearWheelTimer();
    wheelTimer = setTimeout(() => {
      wheelTimer = undefined;
      const final = draft;
      const origin = wheelStartValue;
      wheelActive = false;
      wheelStartValue = null;
      fineMode = false;
      draft = null;
      readoutPos = null;
      if (final !== null && origin !== null && final !== origin) {
        onCommit(final);
      }
    }, WHEEL_COMMIT_DELAY_MS);
  }

  function keydown(event: KeyboardEvent) {
    if (disabled) return;
    if (event.key === 'Escape' && dragging) {
      event.preventDefault();
      event.stopPropagation();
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
    const origin = wheelStartValue ?? clamped;
    cancelPendingWheel();
    fineMode = false;
    readoutPos = null;
    draft = null;
    if (next !== origin || next !== clamped) {
      onPreview?.(next);
      onCommit(next);
    }
  }

  // 拖拽期间实时响应 Shift 精调状态切换与全局 Escape 取消
  $effect(() => {
    if (!dragging || typeof window === 'undefined') return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Shift') {
        fineMode = true;
      } else if (event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        finish(false);
      }
    };
    const onKeyUp = (event: KeyboardEvent) => {
      if (event.key === 'Shift') fineMode = false;
    };
    const onBlur = () => {
      fineMode = false;
    };
    window.addEventListener('keydown', onKeyDown, true);
    window.addEventListener('keyup', onKeyUp, true);
    window.addEventListener('blur', onBlur);
    return () => {
      window.removeEventListener('keydown', onKeyDown, true);
      window.removeEventListener('keyup', onKeyUp, true);
      window.removeEventListener('blur', onBlur);
    };
  });

  // 组件卸载时清理滚轮防抖定时器
  $effect(() => {
    return () => {
      clearWheelTimer();
    };
  });
</script>

<div class="knob-cell" class:disabled class:dragging class:active={dragging || wheelActive}>
  <div
    bind:this={dialEl}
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
    use:hint={tip ?? { title: label, detail: `${t('上下拖拽调节（Shift 微调 · 双击恢复默认） · 当前')} ${valueText}` }}
    onpointerdown={down}
    onpointermove={move}
    onpointerup={() => finish(true)}
    onpointercancel={() => finish(false)}
    ondblclick={dblclick}
    onwheel={wheel}
    onkeydown={keydown}
  >
    <svg viewBox="0 0 40 40" width={size} height={size} aria-hidden="true">
      <defs>
        <linearGradient id={`${uid}-cap`} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stop-color="var(--knob-cap-top)" />
          <stop offset="100%" stop-color="var(--knob-cap-bottom)" />
        </linearGradient>
      </defs>
      <path d={trackPath} class="arc-bg" />
      {#if bipolar}
        <circle cx="20" cy="2.1" r="1" class="zero-dot" />
      {/if}
      {#if activePath}
        <path d={activePath} class="arc-val" />
      {/if}
      <circle cx="20" cy="20" r="10.8" fill={`url(#${uid}-cap)`} class="cap-outer" />
      <path d="M 12.6 15.6 A 9.3 9.3 0 0 1 27.4 15.6" class="cap-highlight" />
      <g transform={`rotate(${angleDeg.toFixed(1)} 20 20)`}>
        <line x1="20" y1="12" x2="20" y2="17.2" class="pointer" />
      </g>
    </svg>
  </div>
  {#if showReadout && readoutPos}
    <div
      class="knob-readout"
      class:below={readoutPos.below}
      style:left={`${Math.round(readoutPos.left)}px`}
      style:top={`${Math.round(readoutPos.top)}px`}
      aria-hidden="true"
    >
      <span class="mono">{valueText}</span>
      {#if fineMode}
        <span class="knob-fine-badge">精调</span>
      {/if}
    </div>
  {/if}
  <span class="knob-label">{label}</span>
  <output class="knob-val mono">{valueText}</output>
</div>

<style>
  .knob-cell {
    position: relative;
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
    stroke: var(--knob-track, var(--line));
    stroke-width: 2.6;
    stroke-linecap: round;
  }
  .zero-dot {
    fill: var(--knob-ring, var(--line-strong));
  }
  .arc-val {
    fill: none;
    stroke: var(--slider-accent, var(--track-accent, var(--focus)));
    stroke-width: 2.8;
    stroke-linecap: round;
    filter: drop-shadow(0 0 2px color-mix(in srgb, var(--slider-accent, var(--focus)) 40%, transparent));
  }
  .cap-outer {
    stroke: var(--knob-ring, var(--line-strong));
    stroke-width: 1.15;
    filter: drop-shadow(0 1px 1.5px rgb(0 0 0 / 16%));
  }
  .knob-dial:hover .cap-outer,
  .knob-cell.active .cap-outer {
    stroke: color-mix(in srgb, var(--knob-ring, var(--line-strong)) 65%, var(--focus));
  }
  .cap-highlight {
    fill: none;
    stroke: var(--knob-highlight);
    stroke-width: 1;
    stroke-linecap: round;
  }
  .pointer {
    stroke: var(--ink);
    stroke-width: 2.1;
    stroke-linecap: round;
  }
  .knob-cell.active .pointer {
    stroke: var(--brand-text);
  }
  .knob-readout {
    position: fixed;
    z-index: 9998;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 3px 8px;
    border-radius: 999px;
    border: 1px solid var(--line);
    background: var(--glass);
    backdrop-filter: blur(14px) saturate(140%);
    box-shadow: var(--shadow-popover);
    color: var(--ink);
    font-size: 11px;
    font-weight: 600;
    line-height: 1.25;
    white-space: nowrap;
    pointer-events: none;
    transform: translate(-50%, -100%);
    animation: knob-readout-in 110ms var(--ease-out) both;
  }
  :global(:root[data-theme="dark"]) .knob-readout {
    box-shadow: var(--shadow-popover), inset 0 1px 0 rgb(255 255 255 / 7%);
  }
  .knob-readout.below {
    transform: translate(-50%, 0);
    animation-name: knob-readout-in-below;
  }
  .knob-fine-badge {
    padding: 0 4px;
    border-radius: 4px;
    background: var(--selection);
    border: 1px solid var(--selection-line);
    color: var(--brand-text);
    font-size: 9.5px;
    font-weight: 600;
    line-height: 1.4;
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
  @keyframes knob-readout-in {
    from { opacity: 0; transform: translate(-50%, calc(-100% + 4px)) scale(0.96); }
    to { opacity: 1; transform: translate(-50%, -100%) scale(1); }
  }
  @keyframes knob-readout-in-below {
    from { opacity: 0; transform: translate(-50%, -4px) scale(0.96); }
    to { opacity: 1; transform: translate(-50%, 0) scale(1); }
  }
</style>
