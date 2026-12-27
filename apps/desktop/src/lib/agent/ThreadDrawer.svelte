<script lang="ts">
  import { tick } from 'svelte';
  import { slide } from 'svelte/transition';
  import { motionDuration } from '../preferences';
  import type { ConversationSummary, Conversations } from '../studio';
  import type { AgentControl } from './controls';

  let { conversations, busy, onControl, newThreadShortcut, teamPasses }: {
    teamPasses: number;
    newThreadShortcut: string;
    conversations: Conversations;
    busy: boolean;
    onControl: (operation: AgentControl) => Promise<boolean>;
  } = $props();

  let query = $state('');
  let searchOpen = $state(false);
  let search = $state<HTMLInputElement>();
  let inlineRenameId = $state('');
  let inlineRenameInput = $state<HTMLInputElement>();

  const showSearch = $derived(searchOpen || query.length > 0 || conversations.items.length >= 4);

  export function focusSearch() {
    searchOpen = true;
    void tick().then(() => search?.focus());
  }
  let menu = $state('');
  let editing = $state<'rename' | 'delete' | null>(null);
  let title = $state('');
  let titleInput = $state<HTMLInputElement>();
  const matches = $derived(conversations.items.filter(item => item.title.toLocaleLowerCase().includes(query.trim().toLocaleLowerCase())));
  const pinned = $derived(matches.filter(item => item.pinned));
  const recent = $derived(matches.filter(item => !item.pinned));

  function close() {
    menu = '';
    editing = null;
    inlineRenameId = '';
  }

  function toggle(item: ConversationSummary) {
    inlineRenameId = '';
    if (menu === item.id) close();
    else { menu = item.id; editing = null; }
  }

  async function rename(item: ConversationSummary) {
    title = item.title;
    editing = 'rename';
    await tick();
    titleInput?.select();
  }

  async function startInlineRename(item: ConversationSummary) {
    if (busy) return;
    menu = '';
    editing = null;
    title = item.title;
    inlineRenameId = item.id;
    await tick();
    inlineRenameInput?.select();
  }

  async function submitInlineRename(item: ConversationSummary) {
    const trimmed = title.trim();
    if (!trimmed || trimmed === item.title || [...trimmed].length > 64) {
      inlineRenameId = '';
      return;
    }
    if (await onControl({ op: 'thread_rename', id: item.id, title: trimmed })) {
      inlineRenameId = '';
    }
  }

  async function control(operation: AgentControl) {
    if (await onControl(operation)) close();
  }
</script>

{#snippet thread(item: ConversationSummary)}
  <li class="thread" class:current={conversations.activeId === item.id} class:has-pending={item.hasPendingCandidate}>
    {#if inlineRenameId === item.id}
      <form class="inline-rename" onsubmit={event => { event.preventDefault(); void submitInlineRename(item); }}>
        <input bind:this={inlineRenameInput} bind:value={title} aria-label="重命名会话" maxlength="64" required
          onkeydown={event => { if (event.key === 'Escape') { event.preventDefault(); inlineRenameId = ''; } }}
          onblur={() => { void submitInlineRename(item); }} />
      </form>
    {:else}
    <div class="thread-row">
      <button type="button" class="thread-select" title={`${item.title}（双击重命名）`} aria-current={conversations.activeId === item.id ? 'true' : undefined} disabled={busy}
        onclick={() => { if (conversations.activeId !== item.id) void control({ op: 'thread_select', id: item.id }); }}
        ondblclick={event => { event.stopPropagation(); void startInlineRename(item); }}>
        <span class="thread-title-line">
          {#if item.hasPendingCandidate && !item.running}<i class="pending-dot" aria-hidden="true"></i>{/if}
          <strong>{item.title}</strong>
        </span>
        <span class="thread-meta">
          {#if item.questionId}<span class="thread-state pending">待回复</span>{:else if item.running}<span class="thread-state running">运行中</span>{/if}
          {#if item.hasPendingCandidate}<span class="thread-state pending">待审查{item.pendingCandidateGroups == null ? '' : ` · ${item.pendingCandidateGroups} 组`}</span>{/if}
          <span class="thread-scope">
            {#if conversations.activeId === item.id && !item.scopeHint && !item.turnCount && teamPasses}
              协作轮次 {teamPasses}
            {:else}{item.scopeHint || `${item.turnCount} 轮`}{/if}
          </span>
        </span>
      </button>
      <button type="button" class="plain thread-menu" aria-label={`管理会话 ${item.title}`} title="管理会话" aria-expanded={menu === item.id}
        onclick={() => toggle(item)}>
        <svg aria-hidden="true" width="15" height="15" viewBox="0 0 16 16" fill="currentColor"><circle cx="4" cy="8" r="1" /><circle cx="8" cy="8" r="1" /><circle cx="12" cy="8" r="1" /></svg>
      </button>
    </div>
    {/if}
    {#if menu === item.id}
      <div transition:slide={{ duration: motionDuration(150) }}>
      {#if editing === 'rename'}
        <form class="thread-actions" onsubmit={event => { event.preventDefault(); void control({ op: 'thread_rename', id: item.id, title }); }}>
          <input bind:this={titleInput} bind:value={title} aria-label="会话名称" required />
          <button type="submit" disabled={busy || !title.trim() || [...title.trim()].length > 64}>保存</button>
          <button type="button" class="plain" disabled={busy} onclick={() => { editing = null; }}>取消</button>
        </form>
      {:else if editing === 'delete'}
        <div class="thread-actions">
          <p>{item.hasPendingCandidate ? '删除这条制作对话并放弃待审候选？' : '删除这条制作对话？'}</p>
          <button type="button" class="delete" disabled={busy || item.running} onclick={() => void control({ op: 'thread_delete', id: item.id })}>删除</button>
          <button type="button" class="plain" disabled={busy} onclick={() => { editing = null; }}>取消</button>
        </div>
      {:else}
        <div class="thread-actions">
          <button type="button" class="plain" disabled={busy} onclick={() => void control({ op: 'thread_pin', id: item.id, pinned: !item.pinned })}>{item.pinned ? '取消置顶' : '置顶'}</button>
          <button type="button" class="plain" disabled={busy} onclick={() => void rename(item)}>重命名</button>
          <button type="button" class="plain delete" disabled={busy || item.running} title={item.running ? '请先停止任务' : undefined} onclick={() => { editing = 'delete'; }}>删除</button>
        </div>
      {/if}
      </div>
    {/if}
  </li>
{/snippet}

<aside class="thread-drawer panel" id="thread-drawer" aria-label="制作会话">
  <div class="drawer-controls">
    <div class="drawer-top">
      <button type="button" class="thread-create" aria-keyshortcuts={newThreadShortcut.replace("Ctrl","Control") || undefined} disabled={busy} onclick={() => void control({ op: 'thread_create' })}>
        <svg aria-hidden="true" width="14" height="14" viewBox="0 0 16 16" fill="none"><path d="M8 3v10M3 8h10" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" /></svg>
        新建制作对话 {#if newThreadShortcut}<kbd class="mono">{newThreadShortcut}</kbd>{/if}
      </button>
      {#if conversations.items.length < 4}
        <button type="button" class="search-toggle" aria-label="搜索本工程对话" aria-expanded={showSearch} title="搜索对话"
          onclick={() => { searchOpen = !searchOpen; if (searchOpen) void tick().then(() => search?.focus()); else query = ''; }}>
          <svg width="13" height="13" viewBox="0 0 16 16" fill="none" aria-hidden="true">
            <circle cx="7.2" cy="7.2" r="4.6" stroke="currentColor" stroke-width="1.4" />
            <path d="M10.8 10.8L13.8 13.8" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
          </svg>
        </button>
      {/if}
    </div>
    {#if showSearch}
      <div transition:slide={{ duration: motionDuration(140) }}>
        <input type="search" bind:this={search} bind:value={query} aria-label="搜索本工程对话" placeholder="搜索本工程对话…"
          onkeydown={event => { if (event.key === 'Escape') { query = ''; searchOpen = false; } }} />
      </div>
    {/if}
  </div>
  <div class="thread-list">
    {#if pinned.length}
      <h2>置顶</h2>
      <ul>{#each pinned as item (item.id)}{@render thread(item)}{/each}</ul>
    {/if}
    {#if recent.length}
      <h2>本工程会话</h2>
      <ul>{#each recent as item (item.id)}{@render thread(item)}{/each}</ul>
    {/if}
    {#if !matches.length}<p class="no-match">没有匹配的制作对话</p>{/if}
  </div>
  <footer><span>共享同一份工程修订</span><span>{conversations.items.length} 个会话</span></footer>
</aside>

<style>
  .thread-drawer { display: grid; grid-template-rows: auto minmax(0, 1fr) auto; min-width: 0; min-height: 0; background: var(--panel); overflow: hidden; }
  .drawer-controls { display: grid; gap: 7px; padding: 10px 10px 9px; border-bottom: 1px solid var(--line-soft); }
  .drawer-top { display: flex; align-items: center; gap: 5px; min-width: 0; }
  .drawer-controls input { width: 100%; min-height: 29px; border-color: var(--line); background: var(--paper); border-radius: 7px; font-size: 12.5px; }
  .drawer-controls input:focus { border-color: var(--focus); }
  .thread-create { flex: 1; min-width: 0; display: flex; align-items: center; gap: 6px; min-height: 32px; padding-inline: 10px; border-radius: 7px; border-color: var(--line); color: var(--ink); background: var(--paper); font-weight: 600; box-shadow: 0 1px 2px rgb(32 31 30 / 4%); }
  .thread-create:hover:enabled { border-color: var(--selection-line); background: var(--selection); color: var(--brand-text); }
  .thread-create kbd { margin-left: auto; font-size: 10px; font-weight: 400; color: var(--subtle); }
  .search-toggle { flex: 0 0 30px; min-height: 32px; padding: 0; display: grid; place-items: center; border-radius: 7px; border-color: transparent; background: transparent; color: var(--subtle); }
  .search-toggle:hover:enabled, .search-toggle[aria-expanded="true"] { background: var(--recessed); color: var(--ink); border-color: transparent; }
  .thread-list { overflow: auto; scrollbar-gutter: stable; padding: 8px 6px; }
  h2 { margin: 8px 8px 4px; color: var(--subtle); font-size: 11.5px; font-weight: 600; }
  ul { display: grid; gap: 2px; list-style: none; margin: 0; padding: 0; }
  .thread { border: 1px solid transparent; border-radius: 7px; min-width: 0; transition: background-color 120ms var(--ease), border-color 120ms var(--ease); }
  .thread:hover { background: color-mix(in srgb, var(--ink) 5%, transparent); }
  .thread.current { border-color: transparent; background: var(--selection); }
  .inline-rename { padding: 5px 6px; }
  .inline-rename input { width: 100%; min-height: 28px; font-size: 12.5px; border-color: var(--focus); }
  .thread-row { display: grid; grid-template-columns: minmax(0, 1fr) auto; align-items: center; }
  .thread-select { display: grid; gap: 3px; min-width: 0; padding: 6px 7px; border: 0; text-align: left; background: transparent; }
  .thread-select:hover:enabled, .thread-select:active:enabled { background: transparent; }
  .thread-select[aria-current] { color: var(--brand-text); }
  .thread-title-line { display: flex; align-items: center; gap: 6px; min-width: 0; }
  .pending-dot { width: 6px; height: 6px; border-radius: 50%; flex-shrink: 0; background: var(--warning); }
  .thread-select strong, .thread-scope { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .thread-meta { display: flex; align-items: center; flex-wrap: wrap; gap: 2px 5px; color: var(--subtle); font-size: 11px; }
  .thread-state { display: inline-flex; align-items: center; gap: 4px; border-radius: 4px; padding: 0 5px; }
  .thread-state.pending { color: var(--chip-warning-ink); background: var(--chip-warning-bg); }
  .thread-state.running { color: var(--brand-text); background: var(--selection); }
  .thread-state.running::before { content: ''; width: 5px; height: 5px; border-radius: 50%; background: var(--focus); animation: studio-pulse 1.4s ease-in-out infinite; }
  .thread-menu { display: grid; place-items: center; width: 26px; min-height: 26px; padding: 0; margin-right: 2px; color: var(--subtle); opacity: 0; transition: opacity 120ms var(--ease), background-color 120ms var(--ease), color 120ms var(--ease); }
  .thread:hover .thread-menu, .thread:focus-within .thread-menu, .thread-menu[aria-expanded="true"] { opacity: 1; }
  .thread-actions { display: flex; flex-wrap: wrap; gap: 4px; padding: 4px 6px 6px; }
  .thread-actions button { min-height: 26px; font-size: 12px; padding-inline: 5px; }
  .thread-actions input, .thread-actions p { flex: 1 0 100%; min-width: 0; margin: 0; }
  .delete { color: var(--danger); }
  .no-match { margin: 12px 6px; color: var(--subtle); }
  footer { display: flex; justify-content: space-between; gap: 8px; border-top: 1px solid var(--line-soft); padding: 8px 10px; color: var(--subtle); font-size: 11.5px; }
  @media (hover: none) { .thread-menu { opacity: 1; } }
</style>
