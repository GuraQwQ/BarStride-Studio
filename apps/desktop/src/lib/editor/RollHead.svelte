<script lang="ts">
  import { useDisplay } from '../playback.svelte';
  import { RULER_HEIGHT, xAt, type RollLayout } from './piano-roll';
  let { layout, origin }: { layout: RollLayout; origin: number } = $props();
  const display = useDisplay();
  const local = $derived(display.tick - origin);
</script>

{#if local >= layout.start && local <= layout.end}
  <i class="roll-playhead" aria-hidden="true" style:top={RULER_HEIGHT + 'px'}
    style:transform={'translateX(' + xAt(layout, local) + 'px)'}></i>
{/if}

<style>
  .roll-playhead { position:absolute; left:0; bottom:2px; width:1.5px; background:var(--focus); pointer-events:none; }
  .roll-playhead::before { content:''; position:absolute; top:-7px; left:-4px; border:5px solid transparent; border-top:7px solid var(--focus); }
</style>
