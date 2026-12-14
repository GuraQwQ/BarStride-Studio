<script lang="ts">
  import type { Snapshot, StudioAction } from './studio';

  let { snapshot, busy, onAct, error }: {
    snapshot: Snapshot;
    busy: boolean;
    onAct: (action: StudioAction) => Promise<boolean>;
    error: string;
  } = $props();

  const project = $derived(snapshot.project);
  const suggestions = $derived(snapshot.candidate?.groups.filter(group => group.memorySuggestion) ?? []);
  const running = $derived(snapshot.conversation.running || snapshot.conversations?.items.some(thread => thread.running));
  const disabled = $derived(busy || running);
  let draft = $state<{ index: number; revision: number; text: string; forget: boolean }>();
  let failed = $state(false);
  const stale = $derived(draft && draft.revision !== project.revision);
  const text = $derived(draft?.text.trim() ?? '');
  const duplicate = $derived(project.memory.some((item, index) => index !== draft?.index && item.trim() === text));

  function edit(index: number, forget = false) {
    failed = false;
    draft = { index, revision: project.revision, text: project.memory[index] ?? '', forget };
  }

  async function toggle() {
    failed = !(await onAct({ kind: 'set_memory_enabled', enabled: !project.memoryEnabled }));
  }

  async function save() {
    if (!draft || stale || disabled) return;
    const memory = [...project.memory];
    if (draft.forget) memory.splice(draft.index, 1);
    else memory[draft.index] = text;
    failed = !(await onAct({ kind: 'set_project_memory', revision: draft.revision, memory }));
    if (!failed) draft = undefined;
  }
</script>

<div class="row">
  <h3>工程记忆</h3>
  <span class="name" title={project.path}>{project.name}</span>
</div>
<section>
  <label class="row">
    <strong>允许 Agent 使用工程记忆</strong>
    <input type="checkbox" role="switch" checked={project.memoryEnabled} disabled={disabled}
      onchange={event => { event.currentTarget.checked = project.memoryEnabled; void toggle(); }} />
  </label>
  <p>仅用于当前工程的所有制作对话。关闭后，Agent 不再读取记忆或提出新建议。已保存的记忆和对话历史仍保留。</p>
  {#if running}<p role="status">制作任务结束后可以修改记忆。</p>{/if}
</section>

{#if suggestions.length}
  <section>
    <strong>待审查的建议 · {suggestions.length}</strong>
    {#each suggestions as group (group.id)}
      <div>
        <div>{group.details?.[0] ?? group.title}</div>
        <p>{group.fresh ? group.enabled ? '已勾选' : '未勾选' : '已失效'} · {group.rationale}</p>
      </div>
    {/each}
    <p>请在候选审查中确认要保存的建议。现在修改记忆会使相关候选失效。</p>
  </section>
{/if}

<div class="row">
  <strong>已保存 · {project.memory.length} / 128</strong>
  <button type="button" disabled={disabled || !!draft || project.memory.length >= 128} onclick={() => edit(project.memory.length)}>添加记忆</button>
</div>
{#if failed}<p class="error-text" role="alert">{error || '未能保存，请重试。'}</p>{/if}

{#snippet editor()}
  {#if draft}
    <form onsubmit={event => { event.preventDefault(); void save(); }}>
      {#if draft.forget}
        <p>从当前工程遗忘这条记忆？已有对话和历史修订将保留。</p>
      {:else}
        <label>{draft.index === project.memory.length ? '添加记忆' : '编辑记忆'}
          <textarea rows="3" required bind:value={draft.text} placeholder="例如，副歌的鼓组保持干声"></textarea>
        </label>
        <p>{[...draft.text].length} / 512 字{duplicate ? ' · 工程中已有相同内容' : ''}</p>
      {/if}
      {#if stale}<p role="alert">工程已更新，请取消后重新编辑。</p>{/if}
      <div class="actions">
        <button type="button" disabled={busy} onclick={() => { draft = undefined; failed = false; }}>取消</button>
        <button type="submit" disabled={disabled || stale || (!draft.forget && (!text || duplicate || [...draft.text].length > 512 || text === project.memory[draft.index]))}>
          {draft.forget ? '确认遗忘' : '保存记忆'}
        </button>
      </div>
    </form>
  {/if}
{/snippet}

{#if draft && (stale || draft.index === project.memory.length)}
  <section>{@render editor()}</section>
{/if}
{#each project.memory as item, index}
  <section>
    {#if draft?.index !== index || draft.forget || stale}
      <div class="content">{item}</div>
      <p>来源 · {project.memorySources[index] ?? '工程已有记录'}</p>
    {/if}
    {#if draft?.index === index && !stale}
      {@render editor()}
    {:else}
      <div class="actions">
        <button type="button" disabled={disabled || !!draft} onclick={() => edit(index)}>编辑</button>
        <button type="button" disabled={disabled || !!draft} onclick={() => edit(index, true)}>遗忘</button>
      </div>
    {/if}
  </section>
{:else}
  {#if !draft}<p>还没有工程记忆。可手动添加创作偏好，也可以在候选审查中采纳 Agent 的建议。</p>{/if}
{/each}

<style>
  h3 { font-size: 14.5px; flex-shrink: 0; }
  section, form { display: grid; gap: 8px; min-width: 0; overflow-wrap: anywhere; }
  section { padding: 12px; background: var(--panel); border: 1px solid var(--line); border-radius: 8px; }
  .row, .actions { display: flex; align-items: center; gap: 8px; min-width: 0; }
  .row { justify-content: space-between; }
  .actions { justify-content: flex-end; }
  p, .name { margin: 0; font-size: 12px; line-height: 1.5; color: var(--subtle); }
  .name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .content { white-space: pre-wrap; }
  textarea { display: block; width: 100%; resize: vertical; margin-top: 6px; }
</style>
