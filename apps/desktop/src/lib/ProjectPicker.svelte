<script lang="ts">
  import { studio } from './studio';
  import type { Snapshot } from './studio';
  import ProjectMark from './ui/ProjectMark.svelte';

  type Target = { path: string; create: boolean };
  let { project, busy, onSwitch, onOpenSettings, onVideo }: {
    project?: Snapshot['project']; busy: boolean;
    onSwitch: (path: string, create: boolean, saveChanges?: boolean) => Promise<void>;
    onVideo?: () => void;
    onOpenSettings?: () => void;
  } = $props();
  let dialog: HTMLDialogElement;
  let recent = $state<string[]>([]);
  let pending = $state<Target>();
  let working = $state(false);
  let error = $state('');

  function displayPath(path: string) {
    if (path.startsWith('\\\\?\\UNC\\')) return `\\\\${path.slice(8)}`;
    return path.startsWith('\\\\?\\') ? path.slice(4) : path;
  }

  function isCurrent(path: string) {
    return Boolean(project && displayPath(project.path).toLowerCase() === displayPath(path).toLowerCase());
  }

  function name(path: string) {
    return path.split(/[\\/]/).at(-1)?.replace(/\.(bar|json)$/i, '') ?? path;
  }

  async function show() {
    error = '';
    recent = [];
    pending = undefined;
    dialog.showModal();
    working = true;
    try { recent = await studio.listRecentProjects(); }
    catch (cause) { error = String(cause); }
    finally { working = false; }
  }

  async function choose(create: boolean) {
    error = '';
    working = true;
    try {
      const path = await studio.chooseProject(create);
      if (path) await select(path, create);
    } catch (cause) {
      error = String(cause);
    } finally {
      working = false;
    }
  }

  async function select(path: string, create: boolean) {
    error = '';
    if (project?.dirty && (create || !isCurrent(path))) {
      pending = { path, create };
      return;
    }
    await open({ path, create });
  }

  async function open(target: Target, saveChanges?: boolean) {
    error = '';
    working = true;
    try {
      await onSwitch(target.path, target.create, saveChanges);
      dialog.close();
    } catch (cause) {
      error = String(cause);
    } finally {
      working = false;
    }
  }
</script>

<button type="button" class="project-trigger" disabled={busy} title={project ? `切换工程 · ${displayPath(project.path)}` : '打开或新建工程'} onclick={() => void show()}>
  <ProjectMark size={20} />
  <span class="project-name">{project?.name || '工程'}</span>
  <svg width="10" height="10" viewBox="0 0 12 12" fill="none" aria-hidden="true">
    <path d="M3 4.5L6 7.5l3-3" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round" />
  </svg>
</button>
<dialog bind:this={dialog} class="studio-dialog" aria-labelledby="project-picker-title" oncancel={(event) => { if (working) event.preventDefault(); }}>
  <header class="section-heading">
    <h2 id="project-picker-title">工程</h2>
    <form method="dialog"><button disabled={working}>关闭</button></form>
  </header>
  {#if pending}
    <p>“{project?.name}”有未保存的修改。切换到“{name(pending.path)}”前要保存吗？</p>
    {@const target = pending}
    <div class="project-actions">
      <button class="primary" disabled={working} onclick={() => void open(target, true)}>保存并切换</button>
      <button disabled={working} onclick={() => void open(target, false)}>放弃并切换</button>
      <button disabled={working} onclick={() => { pending = undefined; error = ''; }}>取消</button>
    </div>
  {:else}
    {#if project}<p class="current-path" title={displayPath(project.path)}>{displayPath(project.path)}</p>{/if}
    <div class="project-actions">
      <button disabled={working} onclick={() => void choose(true)}>新建工程</button>
      <button disabled={working} onclick={() => void choose(false)}>打开工程</button>
      {#if onVideo}
        <button type="button" disabled={working} onclick={() => { dialog.close(); onVideo(); }}>打开参考视频</button>
      {/if}
      {#if onOpenSettings}
        <button type="button" class="settings-entry" disabled={working} onclick={() => { dialog.close(); onOpenSettings(); }}>
          工程设置…
        </button>
      {/if}
    </div>
    <section class="recent-projects" aria-labelledby="recent-projects-title">
      <h3 id="recent-projects-title">最近工程</h3>
      {#if recent.length}
        <ul>
          {#each recent as path (path)}
            <li>
              <button class="recent-project" type="button" aria-current={isCurrent(path) ? 'true' : undefined}
                title={displayPath(path)} disabled={working || isCurrent(path)} onclick={() => void select(path, false)}>
                <ProjectMark size={20} />
                <strong>{name(path)}</strong>
                <span>{displayPath(path)}</span>
              </button>
            </li>
          {/each}
        </ul>
      {:else if !working}
        <p>暂无最近工程。</p>
      {/if}
    </section>
  {/if}
  {#if error}<p class="project-error" role="alert">{error}</p>{/if}
</dialog>

<style>
  .project-trigger { display: inline-flex; align-items: center; gap: 5px; max-width: 176px; font-weight: 550; }
  .project-name { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .project-trigger :global(svg) { flex-shrink: 0; }
  .project-trigger svg { opacity: 0.65; }
  .current-path { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .current-path, .recent-project span { color: var(--subtle); font-size: 12px; }
  .project-actions { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; margin-block: 12px; }
  .settings-entry { margin-left: auto; }
  .recent-projects { border-top: 1px solid var(--line); padding-top: 10px; }
  .recent-projects ul { display: grid; gap: 4px; list-style: none; padding: 0; margin-block: 6px 0; }
  .recent-project { display: grid; grid-template-columns: 20px minmax(0, 1fr); gap: 2px 9px; width: 100%; padding: 6px 9px; text-align: left; }
  .recent-project :global(svg) { grid-row: span 2; align-self: center; }
  .recent-project > * { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .project-error { color: var(--danger); overflow-wrap: anywhere; }
</style>
