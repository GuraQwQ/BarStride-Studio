<script lang="ts">
  import { beatPosition, millisecondsAt, tickAtMilliseconds, type AudioWaveform, type Clip, type StudioAction, type Timeline } from '../studio';
  import ClipWaveform from './ClipWaveform.svelte';

  let { clip, timeline, tick, busy, fadeInMs = $bindable(), fadeOutMs = $bindable(), onAct }: {
    clip: Clip;
    timeline: Timeline;
    tick: number;
    busy: boolean;
    fadeInMs?: number;
    fadeOutMs?: number;
    onAct: (action: StudioAction) => Promise<boolean>;
  } = $props();

  let width = $state(0);
  let height = $state(0);
  let wave = $state.raw<AudioWaveform>();
  let first = $state(0);
  let last = $state(0);
  let markAttacks = $state(true);
  const audio = $derived(clip.audio!);
  const duration = $derived(audio.frames * 1000 / audio.sampleRate);
  const limit = $derived(Math.floor(duration));
  const origin = $derived(millisecondsAt(Math.max(0, clip.start + audio.startShiftTicks), timeline));
  const key = $derived([clip.id, clip.start, clip.length, audio.file, audio.offset, audio.frames,
    audio.stretchBeats, audio.semitones, audio.loopEnd].join(':'));
  const leftFade = $derived(Math.min(duration, Math.max(0, fadeInMs ?? 0)));
  const rightFade = $derived(Math.min(duration, Math.max(0, fadeOutMs ?? 0)));
  const changed = $derived(first > 0 || last < clip.length);
  const pos = (t: number) => 100 * t / clip.length;
  const at = (ms: number) => Math.min(100, Math.max(0, pos(tickAtMilliseconds(origin + ms, timeline) - clip.start)));
  const start = $derived(clip.start + first);
  const end = $derived(clip.start + last);

  function reset() {
    first = 0;
    last = clip.length;
  }
  $effect(() => { void key; wave = undefined; reset(); });

  // 使用已缓存的峰值概览标注可能的起音，仅作目视定位，不自动切片。
  const attacks = $derived.by(() => {
    if (!wave || !markAttacks) return [];
    const { peaks, framesPerPeak: step } = wave;
    const positions: number[] = [];
    let envelope = 0;
    let previous = -100;
    const decay = Math.exp(-step / (audio.sampleRate * 0.045));
    for (let bin = Math.floor(audio.offset / step); bin < Math.min(peaks.length / 2, (audio.offset + audio.frames) / step); bin++) {
      const level = Math.max(Math.abs(peaks[bin * 2]), Math.abs(peaks[bin * 2 + 1]));
      const frame = bin * step - audio.offset;
      const ms = frame * 1000 / audio.sampleRate;
      if (ms > 0 && ms - previous > Math.max(65, duration / 90) && level > 0.055 && level > envelope * 1.8) {
        positions.push(at(ms));
        previous = ms;
      }
      envelope = Math.max(level, envelope * decay);
    }
    return positions;
  });

  function seek(event: MouseEvent) {
    const bounds = (event.currentTarget as HTMLElement).getBoundingClientRect();
    const ratio = event.detail ? (event.clientX - bounds.left) / bounds.width : first / clip.length;
    void onAct({kind:'seek', tick:clip.start + Math.min(clip.length - 1, Math.max(0, Math.round(clip.length * ratio)))});
  }
</script>

<div class="summary">
  <span class="mono">{(duration / 1000).toFixed(2)} 秒 · {audio.sampleRate / 1000} kHz</span>
  <label><input type="checkbox" bind:checked={markAttacks}/>瞬态提示</label>
  <span class="mono">{beatPosition(start, timeline)} – {beatPosition(end, timeline)}</span>
  <button type="button" disabled={!changed || busy} onclick={reset}>全选</button>
  <button type="button" disabled={!changed || busy} onclick={() => onAct({kind:'trim_audio_clip', clip:clip.id, start, end})}>保留选区</button>
</div>
<div class="wave" bind:clientWidth={width} bind:clientHeight={height}>
  <button type="button" class="surface" disabled={busy} aria-label="定位音频播放头" onclick={seek}>
    {#key key}
      <ClipWaveform clipId={clip.id} {audio} {timeline} {width} displayHeight={height} sourceStart={clip.start}
        start={clip.start} length={clip.length} onLoaded={data => wave = data} />
    {/key}
    {#each attacks as x}<i class="attack" style:left={x + '%'}></i>{/each}
    <svg viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true">
      <polyline points={`0,100 ${at(leftFade)},0 ${at(duration-rightFade)},0 100,100`} vector-effect="non-scaling-stroke" />
    </svg>
    <i class="shade" style:width={pos(first) + '%'}></i>
    <i class="shade tail" style:width={100 - pos(last) + '%'}></i>
    {#if tick >= clip.start && tick < clip.start + clip.length}
      <i class="cursor" style:left={pos(tick - clip.start) + '%'}></i>
    {/if}
  </button>
  <input class="handle fade" type="range" aria-label="波形淡入" min="0" max={limit} disabled={busy} value={leftFade}
    oninput={e => fadeInMs = Math.max(0, Math.min(e.currentTarget.valueAsNumber, Math.floor(duration - rightFade)))} />
  <input class="handle fade out" type="range" aria-label="波形淡出" min="0" max={limit} disabled={busy} value={rightFade}
    oninput={e => fadeOutMs = Math.max(0, Math.min(e.currentTarget.valueAsNumber, Math.floor(duration - leftFade)))} />
  <input class="handle trim" type="range" aria-label="裁切起点" min="0" max={clip.length} disabled={busy} value={first}
    oninput={e => { first = Math.min(last - 1, e.currentTarget.valueAsNumber); e.currentTarget.valueAsNumber = first; }} />
  <input class="handle trim" type="range" aria-label="裁切终点" min="0" max={clip.length} disabled={busy} value={last}
    oninput={e => { last = Math.max(first + 1, e.currentTarget.valueAsNumber); e.currentTarget.valueAsNumber = last; }} />
</div>
<small>上方手柄调节淡入淡出，下方手柄选择保留范围。点击波形定位播放头。</small>

<style>
  .summary, label { display: flex; align-items: center; gap: 6px; }
  .summary { margin: 8px 0; flex-wrap: wrap; gap: 6px 10px; font-size: 12px; }
  .summary label { margin-right: auto; }
  .summary button { min-height: 24px; font-size: 12px; }
  .wave { --accent: var(--brand); position: relative; height: clamp(108px, 32vh, 420px); }
  .wave :global(canvas) { opacity: .75; }
  .surface { display: block; position: absolute; inset: 0; width: 100%; height: 100%; padding: 0; cursor: crosshair; overflow: hidden;
    border: 1px solid var(--line); background: linear-gradient(to bottom,transparent 49.8%,var(--line) 50%,transparent 50.2%),var(--canvas); }
  svg, .shade, .cursor { position: absolute; top: 0; left: 0; height: 100%; }
  svg { width: 100%; fill: none; filter: drop-shadow(0 0 1px var(--paper)); stroke: var(--brand-text); stroke-width: 1.5; }
  .shade { background: color-mix(in srgb, var(--paper) 78%, transparent); border-right: 1px solid var(--focus); }
  .tail { left: auto; right: 0; border-left: 1px solid var(--focus); border-right: none; }
  .cursor { width: 1px; background: var(--danger); }
  .attack { position: absolute; top: 0; height: 20%; border-left: 1px dashed var(--subtle); }
  .wave input.handle { position: absolute; left: 0; width: 100%; height: 16px; margin: 0; pointer-events: none;
    appearance: none; background: none; border: 0; padding: 0; min-height: 0; }
  .handle.fade { top: 0; }
  .handle.out { direction: rtl; }
  .handle.trim { bottom: 0; }
  .wave input.handle::-webkit-slider-runnable-track { background: none; height: 16px; }
  .wave input.handle::-webkit-slider-thumb { appearance: none; width: 14px; height: 16px; margin: 0; pointer-events: auto;
    cursor: ew-resize; border: 1px solid var(--paper); border-radius: 3px; background: var(--brand); }
  .wave input.trim::-webkit-slider-thumb { background: var(--ink); }
  small { display: block; margin-top: 5px; color: var(--subtle); }
</style>
