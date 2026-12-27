<script lang="ts">
  import { useDisplay } from '../playback.svelte';
  const display = useDisplay();
  import RollHead from '../editor/RollHead.svelte';
  import { layoutRoll, paintRoll } from '../editor/piano-roll';
  import { barNumber, barSpan, barStart } from '../studio';
  import type { Candidate, Track, Timeline } from '../studio';
  import { alignClips, compareNotes } from './candidate';

  let { candidate, tracks, timeline, loopRange }: {
    candidate: Candidate;
    tracks: Track[];
    timeline: Timeline;
    loopRange: { start: number; end: number } | null;
  } = $props();

  let canvas = $state<HTMLCanvasElement>();
  let width = $state(0);
  let themeTick = $state(0);
  const height = 144;
  const selected = new Set<number>();
  const excerpt = $derived.by(() => {
    if (!candidate.fresh || !candidate.groups.some(group => group.enabled)) return null;
    const base = tracks.flatMap(track => track.clips);
    const preview = candidate.previewTracks.flatMap(track => track.clips);
    const baseById = new Map(base.map(clip => [clip.id, clip]));
    const previewById = new Map(preview.map(clip => [clip.id, clip]));
    const ids = new Set(candidate.groups.filter(group => group.enabled && group.fresh && group.clip).map(group => group.clip));
    for (const [id, clip] of previewById) {
      const previous = baseById.get(id);
      if (!previous || previous.start !== clip.start || previous.length !== clip.length) ids.add(id);
    }
    for (const id of baseById.keys()) if (!previewById.has(id)) ids.add(id);
    for (const id of ids) {
      const pair = alignClips(baseById.get(id) ?? null, previewById.get(id) ?? null);
      if (!pair) continue;
      const [original, alternate] = pair;
      const edits = compareNotes(original, alternate);
      const first = edits[0]?.after ?? original.notes[0] ?? alternate.notes[0];
      if (!first) continue;
      const last = barNumber(original.start + original.length - 1, timeline);
      const windowBar = Math.min(barNumber(original.start + first.start, timeline), last - 3);
      const start = Math.max(0, barStart(windowBar, timeline) - original.start);
      const end = Math.min(original.length, barStart(windowBar + 4, timeline) - original.start);
      const span = end - start;
      const view = { start, span, bottom: Math.max(0, Math.min(112, first.pitch - 8)), rows: 16 };
      return { original, edits, view };
    }
    return null;
  });

  $effect(() => {
    const onTheme = () => { themeTick += 1; };
    window.addEventListener('barstride-theme', onTheme);
    return () => window.removeEventListener('barstride-theme', onTheme);
  });

  const layout = $derived(excerpt && width >= 96
    ? layoutRoll(width, height, excerpt.view, excerpt.original.length, timeline, excerpt.original.start) : null);

  $effect(() => {
    void themeTick;
    if (!canvas || !layout || !excerpt) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    const ratio = display.ratio;
    if (canvas.width !== Math.round(width * ratio)) canvas.width = Math.round(width * ratio);
    if (canvas.height !== Math.round(height * ratio)) canvas.height = Math.round(height * ratio);
    ctx.setTransform(canvas.width / width, 0, 0, canvas.height / height, 0, 0);
    const { original, edits } = excerpt;
    paintRoll(ctx, layout, {
      clip: original, edits, focus: null, selected, preview: [], ghosts: [], scale: null, step: layout.beat, marquee: null, loopRange,
    });
  });
</script>

{#if excerpt}
  <div class="thumbnail" bind:clientWidth={width} role="img" aria-label={`原版和候选的部分音符 · ${barSpan(excerpt.original.start + excerpt.view.start, excerpt.original.start + excerpt.view.start + excerpt.view.span, timeline)}`}>
    <canvas bind:this={canvas} aria-hidden="true"></canvas>
    {#if layout}<RollHead {layout} origin={excerpt.original.start} />{/if}
  </div>
{/if}

<style>
  .thumbnail { position:relative; min-width: 0; overflow: hidden; border: 1px solid var(--line); border-radius: 6px; }
  canvas { display: block; width: 100%; height: 144px; }
</style>
