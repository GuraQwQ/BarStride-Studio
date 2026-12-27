<script lang="ts">
  import { meterDb, meterEnvelope } from '../playback.svelte';
  let {
    value = 0,
    peakHold = 0,
    orientation = 'vertical',
    segments = 16,
    label = '电平',
  }: {
    value: number;
    peakHold?: number;
    orientation?: 'vertical' | 'horizontal';
    segments?: number;
    label?: string;
  } = $props();

  const clamped = $derived(Math.min(1, Math.max(0, Number.isFinite(value) ? value : 0)));
  const holdClamped = $derived(Math.min(1, Math.max(0, Number.isFinite(peakHold) ? peakHold : 0)));
  const envelope = meterEnvelope(() => clamped);
  // 最后一格专用于达到满刻度，弱信号按分贝点亮。
  const count = (db: number) => db >= 0 ? segments : Math.ceil((db + 60) / 60 * (segments - 1));
  const litCount = $derived(count(envelope()));
  const holdIndex = $derived(count(meterDb(holdClamped)) - 1);
  const idle = $derived(litCount === 0 && holdIndex < 0);
  const items = $derived(Array.from({ length: segments }, (_, i) => i));

  function zone(index: number): 'ok' | 'warn' | 'clip' {
    const pos = (index + 1) / segments;
    if (index === segments - 1) return 'clip';
    if (pos >= 0.76) return 'warn';
    return 'ok';
  }
</script>

<div
  class="led-meter"
  class:vertical={orientation === 'vertical'}
  class:horizontal={orientation === 'horizontal'}
  class:idle
  role="meter"
  aria-label={label}
  aria-valuemin={0}
  aria-valuemax={1}
  aria-valuenow={clamped}
  aria-valuetext={clamped >= 1 ? '0 dBFS' : clamped <= .001 ? '≤ −60 dBFS' : Math.min(-.01, meterDb(clamped)).toFixed(2) + ' dBFS'}
>
  {#each items as idx (idx)}
    {@const active = idx < litCount}
    {@const isHold = idx === holdIndex && !active}
    <i
      class={`seg ${zone(idx)}`}
      class:lit={active}
      class:hold={isHold}
      aria-hidden="true"
    ></i>
  {/each}
</div>

<style>
  .led-meter {
    display: flex;
    gap: 2px;
    padding: 2px;
    border-radius: 4px;
    background: var(--canvas);
    border: 1px solid var(--line-soft);
    box-sizing: border-box;
  }
  .led-meter.vertical {
    flex-direction: column-reverse;
    width: 10px;
    height: var(--fader-length, 128px);
  }
  .led-meter.horizontal {
    flex-direction: row;
    width: 100%;
    height: 10px;
  }
  .seg {
    flex: 1 1 0;
    border-radius: 1.5px;
    background: color-mix(in srgb, var(--line) 55%, transparent);
    transition: background-color 70ms linear;
  }
  .led-meter.idle .seg {
    opacity: 0.35;
  }
  .seg.lit { transition-duration: 0ms; }
  .seg.ok.lit {
    background: var(--meter-ok);
    box-shadow: 0 0 4px color-mix(in srgb, var(--meter-ok) 45%, transparent);
  }
  .seg.warn.lit {
    background: var(--meter-warn);
    box-shadow: 0 0 4px color-mix(in srgb, var(--meter-warn) 50%, transparent);
  }
  .seg.clip.lit {
    background: var(--meter-clip);
    box-shadow: 0 0 5px color-mix(in srgb, var(--meter-clip) 65%, transparent);
  }
  .seg.ok.hold { background: color-mix(in srgb, var(--meter-ok) 75%, var(--ink)); }
  .seg.warn.hold { background: color-mix(in srgb, var(--meter-warn) 80%, var(--ink)); }
  .seg.clip.hold { background: var(--meter-clip); }
</style>
