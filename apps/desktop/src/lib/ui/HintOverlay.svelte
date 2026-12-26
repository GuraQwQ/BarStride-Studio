<script lang="ts">
  import { hintStore } from './hint.svelte';

  let cardWidth = $state(0);
  let cardHeight = $state(0);

  const pop = $derived(hintStore.popover);
  const pos = $derived.by(() => {
    if (!pop || typeof window === 'undefined') return null;
    const width = cardWidth > 0 ? cardWidth : 236;
    const height = cardHeight > 0 ? cardHeight : (pop.detail ? 66 : 36);
    const margin = 10;
    const gap = 8;
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    const spaceBelow = vh - margin - (pop.rect.bottom + gap);
    const spaceAbove = pop.rect.top - gap - margin;
    const preferBelow = spaceBelow >= height || spaceBelow >= spaceAbove;
    const rawTop = preferBelow
      ? pop.rect.bottom + gap
      : pop.rect.top - gap - height;
    const top = Math.max(margin, Math.min(Math.max(margin, vh - height - margin), rawTop));
    const center = pop.rect.left + pop.rect.width / 2;
    const left = Math.max(margin, Math.min(Math.max(margin, vw - width - margin), center - width / 2));
    return { left, top };
  });

  // 在 capture 阶段监听所有内层滚动容器，滚动即刻关闭悬浮提示卡
  $effect(() => {
    if (typeof window === 'undefined') return;
    const onScroll = () => {
      if (hintStore.popover) hintStore.dismissPopover();
    };
    window.addEventListener('scroll', onScroll, true);
    return () => {
      window.removeEventListener('scroll', onScroll, true);
    };
  });
</script>

<svelte:window
  onresize={() => hintStore.dismissPopover()}
  onkeydown={(event) => { if (event.key === 'Escape') hintStore.dismissPopover(); }}
  onblur={() => hintStore.leave()}
/>

{#if pop && pos}
  <aside
    class="hint-card"
    role="tooltip"
    bind:clientWidth={cardWidth}
    bind:clientHeight={cardHeight}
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
    max-width: min(264px, calc(100vw - 20px));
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
  :global(:root[data-theme="dark"]) .hint-card {
    box-shadow: var(--shadow-popover), inset 0 1px 0 rgb(255 255 255 / 7%);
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
