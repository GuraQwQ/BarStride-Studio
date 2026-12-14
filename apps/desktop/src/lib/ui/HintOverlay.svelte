<script lang="ts">
  import { hintStore } from './hint.svelte';

  const pop = $derived(hintStore.popover);
  const pos = $derived.by(() => {
    if (!pop || typeof window === 'undefined') return null;
    const width = 236;
    const estHeight = pop.detail ? 66 : 36;
    const margin = 10;
    const gap = 8;
    const preferBelow = pop.rect.bottom + gap + estHeight < window.innerHeight - margin;
    const top = preferBelow
      ? pop.rect.bottom + gap
      : Math.max(margin, pop.rect.top - gap - estHeight);
    const center = pop.rect.left + pop.rect.width / 2;
    const left = Math.max(margin, Math.min(window.innerWidth - width - margin, center - width / 2));
    return { left, top };
  });
</script>

<svelte:window
  onscroll={() => hintStore.dismissPopover()}
  onkeydown={(event) => { if (event.key === 'Escape') hintStore.dismissPopover(); }}
  onblur={() => hintStore.leave()}
/>

{#if pop && pos}
  <aside
    class="hint-card"
    role="tooltip"
    style:left={`${Math.round(pos.left)}px`}
    style:top={`${Math.round(pos.top)}px`}
  >
    <div class="hint-head">
      {#if pop.badge}<span class="hint-badge mono">{pop.badge}</span>{/if}
      <strong>{pop.title}</strong>
      {#if pop.shortcut}<kbd class="mono">{pop.shortcut}</kbd>{/if}
    </div>
    {#if pop.detail}
      <p>{pop.detail}</p>
    {/if}
  </aside>
{/if}

<style>
  .hint-card {
    position: fixed;
    z-index: 9999;
    width: max-content;
    max-width: 248px;
    padding: 7px 10px;
    border-radius: 8px;
    border: 1px solid var(--line);
    background: var(--glass);
    backdrop-filter: blur(16px) saturate(145%);
    box-shadow: var(--shadow-popover);
    pointer-events: none;
    color: var(--ink);
    animation: hint-fade 130ms var(--ease-out) both;
  }
  .hint-head {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    line-height: 1.3;
  }
  .hint-head strong {
    font-weight: 600;
    color: var(--ink);
  }
  .hint-badge {
    font-size: 10px;
    font-weight: 600;
    padding: 1px 5px;
    border-radius: 4px;
    background: var(--selection);
    color: var(--brand-text);
  }
  .hint-head kbd {
    margin-left: auto;
    font-size: 10.5px;
    padding: 1px 5px;
    border-radius: 4px;
    border: 1px solid var(--line);
    background: var(--canvas);
    color: var(--subtle);
  }
  .hint-card p {
    margin: 4px 0 0;
    font-size: 11.5px;
    line-height: 1.45;
    color: var(--subtle);
  }
  @keyframes hint-fade {
    from { opacity: 0; transform: translateY(3px) scale(0.98); }
    to { opacity: 1; transform: translateY(0) scale(1); }
  }
</style>
