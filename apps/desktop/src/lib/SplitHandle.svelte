<script lang="ts">
  import { hint, type HintSpec } from './ui/hint.svelte';

  let {
    axis,
    label,
    tip,
    onDelta,
    onReset,
    onDragStart,
    onDragEnd,
    onCancel,
  }: {
    axis: 'x' | 'y';
    label: string;
    tip?: HintSpec;
    onDelta: (delta: number) => void;
    onReset?: () => void;
    onDragStart?: () => void;
    onDragEnd?: (cancelled: boolean) => void;
    onCancel?: () => void;
  } = $props();

  let buttonEl: HTMLButtonElement | undefined;
  let dragging = $state(false);
  let activePointerId: number | null = null;
  let last = 0;
  let totalDelta = 0;
  let savedCursor: string | null = null;
  let savedUserSelect: string | null = null;

  const coordinate = (event: PointerEvent) => (axis === 'x' ? event.clientX : event.clientY);

  const hintSpec = $derived<HintSpec>(
    tip ?? {
      title: label,
      detail: onReset ? '拖拽调整尺寸 · 双击恢复默认 · Esc 取消' : '拖拽调整尺寸 · Esc 取消',
    }
  );

  function lockBody() {
    if (typeof document === 'undefined' || savedCursor !== null) return;
    savedCursor = document.body.style.cursor;
    savedUserSelect = document.body.style.userSelect;
    document.body.style.cursor = axis === 'x' ? 'col-resize' : 'row-resize';
    document.body.style.userSelect = 'none';
  }

  function unlockBody() {
    if (typeof document === 'undefined' || savedCursor === null) return;
    document.body.style.cursor = savedCursor;
    document.body.style.userSelect = savedUserSelect ?? '';
    savedCursor = null;
    savedUserSelect = null;
  }

  function finish(cancelled: boolean) {
    if (!dragging) return;
    const pointerId = activePointerId;
    const deltaToRevert = totalDelta;
    dragging = false;
    activePointerId = null;
    totalDelta = 0;
    unlockBody();
    if (pointerId !== null && buttonEl?.hasPointerCapture(pointerId)) {
      try {
        buttonEl.releasePointerCapture(pointerId);
      } catch {
        // 忽略释放指针捕获时的边界异常
      }
    }
    if (cancelled) {
      if (onCancel) onCancel();
      else if (deltaToRevert !== 0) onDelta(-deltaToRevert);
    }
    onDragEnd?.(cancelled);
  }

  function onPointerDown(event: PointerEvent & { currentTarget: HTMLButtonElement }) {
    if (event.button !== 0) return;
    event.preventDefault();
    last = coordinate(event);
    totalDelta = 0;
    dragging = true;
    activePointerId = event.pointerId;
    event.currentTarget.setPointerCapture(event.pointerId);
    lockBody();
    onDragStart?.();
  }

  function onPointerMove(event: PointerEvent & { currentTarget: HTMLButtonElement }) {
    if (!dragging || activePointerId !== event.pointerId) return;
    if (!event.currentTarget.hasPointerCapture(event.pointerId)) return;
    event.preventDefault();
    const current = coordinate(event);
    const step = current - last;
    if (step === 0) return;
    last = current;
    totalDelta += step;
    onDelta(step);
  }

  function onKeyDown(event: KeyboardEvent) {
    if (event.key === 'Escape' && dragging) {
      event.preventDefault();
      event.stopPropagation();
      finish(true);
      return;
    }
    const negative = axis === 'x' ? 'ArrowLeft' : 'ArrowUp';
    const positive = axis === 'x' ? 'ArrowRight' : 'ArrowDown';
    if (event.key !== negative && event.key !== positive) return;
    event.preventDefault();
    const step = event.shiftKey ? 4 : 12;
    onDelta(event.key === negative ? -step : step);
  }

  // 拖拽期间在 capture 阶段监听 Escape，确保焦点移出也能即时取消并还原
  $effect(() => {
    if (!dragging || typeof window === 'undefined') return;
    const onWindowKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return;
      event.preventDefault();
      event.stopPropagation();
      finish(true);
    };
    window.addEventListener('keydown', onWindowKeyDown, true);
    return () => {
      window.removeEventListener('keydown', onWindowKeyDown, true);
    };
  });

  // 组件卸载时确保恢复 body 光标与可选中状态
  $effect(() => {
    return () => {
      if (dragging) {
        dragging = false;
        activePointerId = null;
        totalDelta = 0;
      }
      unlockBody();
    };
  });
</script>

<button
  bind:this={buttonEl}
  type="button"
  class="split-handle"
  class:vertical={axis === 'y'}
  class:dragging
  aria-label={label}
  use:hint={hintSpec}
  ondblclick={() => onReset?.()}
  onpointerdown={onPointerDown}
  onpointermove={onPointerMove}
  onpointerup={() => finish(false)}
  onpointercancel={() => finish(true)}
  onlostpointercapture={() => finish(false)}
  onkeydown={onKeyDown}
></button>

<style>
  .split-handle {
    position: relative;
    padding: 0;
    border: 0;
    min-width: 0;
    min-height: 0;
    touch-action: none;
    background: transparent;
    cursor: col-resize;
  }
  .split-handle.vertical {
    cursor: row-resize;
  }
  .split-handle::after {
    content: '';
    position: absolute;
    inset: 50% auto auto 50%;
    width: 3px;
    height: 28px;
    border-radius: 999px;
    background: var(--focus);
    opacity: 0;
    transform: translate(-50%, -50%) scaleY(0.65);
    transition: opacity 120ms var(--ease), transform 140ms var(--ease-out), background-color 120ms var(--ease);
  }
  .split-handle.vertical::after {
    width: 28px;
    height: 3px;
    transform: translate(-50%, -50%) scaleX(0.65);
  }
  .split-handle:hover,
  .split-handle:active,
  .split-handle.dragging {
    background: color-mix(in srgb, var(--selection-line) 55%, transparent);
  }
  .split-handle.dragging {
    background: color-mix(in srgb, var(--selection-line) 72%, transparent);
  }
  .split-handle:hover::after,
  .split-handle:active::after,
  .split-handle.dragging::after,
  .split-handle:focus-visible::after {
    opacity: 0.72;
    transform: translate(-50%, -50%) scale(1);
  }
  .split-handle:active::after,
  .split-handle.dragging::after {
    opacity: 1;
  }
  .split-handle.dragging::after {
    transform: translate(-50%, -50%) scaleY(1.18);
  }
  .split-handle.vertical.dragging::after {
    transform: translate(-50%, -50%) scaleX(1.18);
  }
</style>
