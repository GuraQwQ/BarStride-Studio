<script lang="ts">
  let { axis, label, onDelta, onReset }: { axis: 'x' | 'y'; label: string; onDelta: (delta: number) => void; onReset?: () => void } = $props();
  let last = 0;
  const coordinate = (event: PointerEvent) => axis === 'x' ? event.clientX : event.clientY;
</script>

<button class="split-handle" class:vertical={axis === 'y'} aria-label={label} title={label}
  ondblclick={() => onReset?.()}
  onpointerdown={(event) => {
    if (event.button !== 0) return;
    last = coordinate(event);
    event.currentTarget.setPointerCapture(event.pointerId);
  }}
  onpointermove={(event) => {
    if (!event.currentTarget.hasPointerCapture(event.pointerId)) return;
    const current = coordinate(event);
    onDelta(current - last);
    last = current;
  }}
  onkeydown={(event) => {
    const negative = axis === 'x' ? 'ArrowLeft' : 'ArrowUp';
    const positive = axis === 'x' ? 'ArrowRight' : 'ArrowDown';
    if (event.key !== negative && event.key !== positive) return;
    event.preventDefault();
    onDelta(event.key === negative ? -12 : 12);
  }}></button>

<style>
  .split-handle { position: relative; padding: 0; border: 0; min-width: 0; min-height: 0; touch-action: none; background: transparent; cursor: col-resize; }
  .split-handle.vertical { cursor: row-resize; }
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
  .split-handle:hover, .split-handle:active { background: color-mix(in srgb, var(--selection-line) 55%, transparent); }
  .split-handle:hover::after, .split-handle:active::after, .split-handle:focus-visible::after {
    opacity: 0.72;
    transform: translate(-50%, -50%) scale(1);
  }
  .split-handle:active::after { opacity: 1; }
</style>
