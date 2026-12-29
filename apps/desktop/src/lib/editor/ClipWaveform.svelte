<script lang="ts">
  import { useDisplay } from '../playback.svelte';
  const display = useDisplay();
  import { onMount } from 'svelte';
  import { millisecondsAt, studio } from '../studio';
  import type { AudioWaveform, Clip, Timeline } from '../studio';

  let { clipId, audio, width, sourceStart, start, length, timeline, displayHeight = 18, onLoaded }: {
    displayHeight?: number;
    onLoaded?: (data: AudioWaveform) => void;
    clipId: number;
    audio: NonNullable<Clip['audio']>;
    width: number;
    sourceStart: number;
    start: number;
    length: number;
    timeline: Timeline;
  } = $props();

  let waveform = $state.raw<AudioWaveform | null>(null);
  let failed = $state(false);
  let canvas = $state<HTMLCanvasElement>();
  let themeTick = $state(0);

  $effect(() => {
    const onTheme = () => { themeTick += 1; };
    window.addEventListener('barstride-theme', onTheme);
    return () => window.removeEventListener('barstride-theme', onTheme);
  });

  onMount(() => {
    const id = clipId;
    let cancelled = false;
    let timer: ReturnType<typeof setTimeout>;
    const deadline = performance.now() + 60_000;

    async function load() {
      try {
        const result = await studio.audioWaveform(id);
        if (cancelled) return;
        if (result) { waveform = result; onLoaded?.(result); }
        else if (performance.now() < deadline) timer = setTimeout(load, 180);
        else failed = true;
      } catch {
        if (!cancelled) failed = true;
      }
    }

    void load();
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  });

  $effect(() => {
    void themeTick;
    if (!canvas || !waveform) return;
    const pixelRatio = display.ratio;
    const columns = Math.max(1, Math.min(4096, Math.round(width * pixelRatio)));
    const height = Math.max(1, Math.round(displayHeight * pixelRatio));
    canvas.width = columns;
    canvas.height = height;
    const context = canvas.getContext('2d');
    if (!context) return;

    const sourceMs = millisecondsAt(Math.max(0, sourceStart + audio.startShiftTicks), timeline);
    const frameAt = (tick: number) => (waveform?.spanOffset??0) + audio.offset + Math.max(0, Math.min(audio.frames,
      (millisecondsAt(tick, timeline) - sourceMs) * audio.sampleRate / 1000));
    const { framesPerPeak, peaks } = waveform;
    const bins = peaks.length / 2;
    const ticksPerColumn = length / columns;
    const center = height / 2;
    context.fillStyle = getComputedStyle(canvas).color;
    for (let x = 0; x < columns; x++) {
      const from = frameAt(start + x * ticksPerColumn);
      const to = frameAt(start + (x + 1) * ticksPerColumn);
      if (from >= to) continue;
      const first = Math.floor(from / framesPerPeak);
      const last = Math.min(bins, Math.ceil(to / framesPerPeak));
      let low = 0;
      let high = 0;
      for (let bin = first; bin < last; bin++) {
        low = Math.min(low, peaks[bin * 2]);
        high = Math.max(high, peaks[bin * 2 + 1]);
      }
      context.fillRect(x, Math.floor(center * (1 - high)), 1, Math.max(1, Math.ceil(center * (high - low))));
    }
  });
</script>

{#if failed}
  <small>波形不可用</small>
{:else if waveform}
  <canvas style:height={displayHeight + 'px'} bind:this={canvas} aria-hidden="true"></canvas>
{/if}

<style>
  canvas, small { position: absolute; inset: auto 0 1px; pointer-events: none; }
  canvas { width: 100%; height: 18px; color: color-mix(in srgb, var(--accent), black 15%); }
  :global(:root[data-theme="dark"]) canvas { color: color-mix(in srgb, var(--accent), var(--ink) 28%); }
  small { inset-inline: 5px; font-size: 10px; white-space: nowrap; color: var(--subtle); }
</style>
