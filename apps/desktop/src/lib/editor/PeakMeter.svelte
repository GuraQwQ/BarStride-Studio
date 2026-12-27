<script lang="ts">
  import { meterDb as db, meterEnvelope } from '../playback.svelte';
  let { peak, held, label, scale = true }: {
    peak: number; held: number; label: string; scale?: boolean;
  } = $props();

  // 表头与推子均按 -60 至 +6 dB 线性排布；输入来自引擎的线性幅度。
  const envelope = meterEnvelope(() => peak);
  const percent = (value: number) => (value + 60) * 100 / 66 + '%';
  const current = $derived(db(peak));
</script>

<div class="meter" role="meter" aria-label={label} aria-valuemin={-60} aria-valuemax={6}
  aria-valuenow={Number(current.toFixed(1))} aria-valuetext={current === -60 ? '≤ −60 dBFS' : current.toFixed(1) + ' dBFS'}>
  {#if scale}
    <div class="scale mono" aria-hidden="true">
      {#each [6, 0, -6, -12, -18, -24, -36, -48, -60] as mark}
        <span class:minor={mark === 6 || mark === -6 || mark === -18} style:bottom={percent(mark)}>{mark > 0 ? '+' : ''}{mark}</span>
      {/each}
    </div>
  {/if}
  <div class="bar">
    <i style:clip-path={'inset(' + (100 - (envelope() + 60) * 100 / 66) + '% 0 0)'}></i>
    {#if db(held) > -60}<b class:warning={held >= 1} style:bottom={percent(db(held))}></b>{/if}
  </div>
</div>

<style>
  .meter { display: flex; gap: 5px; height: var(--fader-length); align-items: center; }
  .bar, .scale { position: relative; height: calc(100% - 14px); }
  .scale { width: 21px; color: var(--subtle); font-size: 11px; line-height: 1; }
  span { position: absolute; right: 0; transform: translateY(50%); }
  .bar { width: 9px; border-radius: 2px; overflow: hidden; background: var(--line-soft); }
  i { position: absolute; inset: 0; background: linear-gradient(to top, var(--meter-ok) 0 81.82%, var(--meter-warn) 81.82% 90.91%, var(--meter-clip) 90.91%); }
  b { position: absolute; left: 0; right: 0; height: 2px; transform: translateY(1px); background: var(--ink); }
  b.warning { background: var(--meter-clip); }
  @media(max-height: 710px) { .minor { display: none; } }
</style>
