<script lang="ts">
  import { tick } from 'svelte';
  import { filterCommands } from './commands';
  import type { PaletteCommand } from './commands';

  let { commands }: { commands: PaletteCommand[] } = $props();
  let dialog: HTMLDialogElement;
  let searchInput = $state<HTMLInputElement>();
  let listEl = $state<HTMLDivElement>();
  let query = $state('');
  let activeIndex = $state(0);

  const visible = $derived(filterCommands(commands, query));

  function firstEnabledIndex(items: PaletteCommand[]): number {
    return items.findIndex((item) => !item.disabled);
  }

  function nextEnabledIndex(items: PaletteCommand[], current: number, delta: 1 | -1): number {
    if (!items.length) return -1;
    const total = items.length;
    const start = current >= 0 && current < total ? current : (delta === 1 ? -1 : 0);
    for (let step = 1; step <= total; step++) {
      const idx = (start + delta * step + total * 2) % total;
      if (!items[idx]?.disabled) return idx;
    }
    return -1;
  }

  function scrollActiveIntoView(index: number) {
    if (index < 0 || !listEl) return;
    void tick().then(() => {
      const options = listEl?.querySelectorAll<HTMLElement>('[role="option"]');
      options?.[index]?.scrollIntoView({ block: 'nearest' });
    });
  }

  $effect(() => {
    if (!visible.length) {
      activeIndex = -1;
    } else if (activeIndex < 0 || activeIndex >= visible.length || visible[activeIndex]?.disabled) {
      activeIndex = firstEnabledIndex(visible);
    }
  });

  export function show() {
    if (dialog.open) {
      dialog.close();
      return;
    }
    query = '';
    activeIndex = firstEnabledIndex(commands);
    dialog.showModal();
    void tick().then(() => {
      searchInput?.focus();
      if (listEl) listEl.scrollTop = 0;
      scrollActiveIntoView(activeIndex);
    });
  }

  function run(command: PaletteCommand) {
    if (command.disabled) return;
    dialog.close();
    command.run();
  }

  function handleKey(event: KeyboardEvent) {
    if (event.isComposing) return;
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      const next = nextEnabledIndex(visible, activeIndex, 1);
      if (next >= 0) {
        activeIndex = next;
        scrollActiveIntoView(next);
      }
    } else if (event.key === 'ArrowUp') {
      event.preventDefault();
      const next = nextEnabledIndex(visible, activeIndex, -1);
      if (next >= 0) {
        activeIndex = next;
        scrollActiveIntoView(next);
      }
    } else if (event.key === 'Enter') {
      const picked = activeIndex >= 0 ? visible[activeIndex] : undefined;
      if (picked && !picked.disabled) {
        event.preventDefault();
        run(picked);
      }
    }
  }
</script>

<dialog bind:this={dialog} class="studio-dialog palette-dialog" aria-label="全局命令面板"
  onclick={(event) => { if (event.target === dialog) dialog.close(); }}>
  <div class="palette-head">
    <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
      <circle cx="7.2" cy="7.2" r="4.8" stroke="currentColor" stroke-width="1.5" />
      <path d="M11 11l3 3" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
    </svg>
    <input bind:this={searchInput} bind:value={query} placeholder="搜索 Agent、候选审查或工作区命令…" aria-label="搜索命令" onkeydown={handleKey} />
    <kbd class="mono">Esc</kbd>
  </div>
  <div class="palette-list" bind:this={listEl} role="listbox" aria-label="可用命令">
    {#if visible.length}
      {#each visible as command, index (command.id)}
        {#if index === 0 || visible[index - 1].group !== command.group}
          <div class="palette-group">{command.group}</div>
        {/if}
        <button type="button" role="option" aria-selected={index === activeIndex} class="palette-item"
          class:active={index === activeIndex} class:current={command.active} disabled={command.disabled}
          onmouseenter={() => { if (!command.disabled) activeIndex = index; }} onclick={() => run(command)}>
          <div class="palette-row">
            <span class="palette-label">{command.label}</span>
            {#if command.slash}<span class="palette-slash mono">{command.slash}</span>{/if}
            {#if command.shortcut}<kbd class="palette-kbd mono">{command.shortcut}</kbd>{/if}
          </div>
          {#if command.description}<span class="palette-desc">{command.description}</span>{/if}
        </button>
      {/each}
    {:else}
      <p class="palette-empty">未找到匹配的命令。</p>
    {/if}
  </div>
</dialog>

<style>
  .palette-dialog { width: min(520px, calc(100vw - 32px)); padding: 0; overflow: hidden; margin-top: 12vh; }
  .palette-head { display: flex; align-items: center; gap: 8px; padding: 10px 14px; border-bottom: 1px solid var(--line); color: var(--subtle); }
  .palette-head input { flex: 1; min-width: 0; border: 0; padding: 2px 0; background: transparent; font-size: 14px; color: var(--ink); }
  .palette-head input:focus-visible { outline: none; }
  .palette-head kbd { font-size: 11px; padding: 1px 5px; border-radius: 4px; background: var(--canvas); border: 1px solid var(--line); }
  .palette-list { display: grid; gap: 2px; max-height: min(56vh, 380px); overflow: auto; padding: 6px; }
  .palette-group { padding: 6px 8px 2px; font-size: 11px; font-weight: 600; color: var(--subtle); }
  .palette-item { display: grid; gap: 2px; width: 100%; text-align: left; padding: 7px 9px; min-height: 34px; border: 0; border-radius: 6px; background: transparent; }
  .palette-item.active, .palette-item:hover:enabled { background: var(--selection); color: var(--brand-text); }
  .palette-item.current .palette-label::after { content: ' · 当前'; font-weight: 400; font-size: 11px; color: var(--brand-text); }
  .palette-row { display: flex; align-items: center; gap: 8px; }
  .palette-label { font-size: 13px; font-weight: 550; }
  .palette-slash, .palette-kbd { margin-left: auto; font-size: 11px; color: var(--subtle); }
  .palette-kbd { background: var(--canvas); border: 1px solid var(--line); border-radius: 3px; padding: 0 5px; }
  .palette-desc { font-size: 11.5px; color: var(--subtle); }
  .palette-empty { margin: 14px 10px; text-align: center; font-size: 12.5px; color: var(--subtle); }
</style>
