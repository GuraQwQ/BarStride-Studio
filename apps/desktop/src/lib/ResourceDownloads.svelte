<script lang="ts">
  import { Channel, invoke } from '@tauri-apps/api/core';
  import type { Snapshot } from './studio';

  type Pack = {
    id: string; name: string; detail: string; version: string; localVersion: string | null;
    installed: boolean; partial: boolean; newer: boolean; update: boolean; missing: number;
    used: number; size: number; reserve: number; download: number;
  };
  type Update = { progress: number; label: string };
  let { visible, snapshot, onInstalled, directory }: {
    directory: string;
    visible: boolean; snapshot?: Snapshot | null; onInstalled: (retry: boolean) => Promise<void>;
  } = $props();
  const rates = [0, 256, 512, 1024, 2048, 5120, 10240];
  const key = 'barstride.resourceLimit';
  const saved = Number(localStorage.getItem(key));
  let limit = $state(rates.includes(saved) ? saved : 0);
  let packs = $state<Pack[]>([]);
  let free = $state(0);
  let active = $state(false);
  let confirm = $state('');
  let status = $state('');
  let error = $state('');
  let loading = $state(false);
  let cancelling = $state(false);
  let progress = $state(0);
  const tracks = $derived(snapshot?.project.tracks ?? []);
  const required = $derived(new Set(tracks.map(t => t.resourcePack)));
  const used = $derived(new Set([...required, ...(snapshot?.candidate?.previewTracks ?? []).map(t => t.resourcePack)]));
  const missing = $derived(packs.filter(p => required.has(p.id) && !p.installed));
  const reserve = $derived(missing.reduce((sum, p) => sum + p.reserve, 0));
  const external = $derived((snapshot?.assets.filter(a => a.status !== 'ready').length ?? 0)
    + (snapshot?.pluginInfo.filter(p => p.missing && (p.slot !== 0 || !tracks.find(t => t.id === p.track)?.resourcePack)).length ?? 0));
  const size = (n: number) => n >= 1e9 ? (n / 1e9).toFixed(2) + ' GB' : Math.ceil(n / 1e5) / 10 + ' MB';

  async function list() {
    loading = true;
    try {
      const data = await invoke<{items: Pack[]; free: number}>('studio_resources',
        { pack: null, remove: false, limit: 0, progress: new Channel<Update>() });
      packs = data.items;
      free = data.free;
    } catch (e) { error = String(e); }
    finally { loading = false; }
  }
  $effect(() => {
    if (visible) {
      confirm = '';
      void list();
    }
  });

  async function change(items: Pack[], remove = false) {
    if (active || !items.length) return;
    active = true;
    confirm = error = '';
    status = '正在核对资源';
    progress = 0;
    const events = new Channel<Update>();
    events.onmessage = data => { progress = data.progress; status = data.label; };
    try {
      const result = await invoke<{ preserved: number; label: string }>('studio_resources', {
        pack: items.map(p => p.id).join(','), remove, limit, progress: events
      });
      status = result.label + (result.preserved ? '，保留了 ' + result.preserved + ' 个本地修改文件' : '');
    } catch (e) { error = String(e); status = ''; }
    finally {
      await list();
      active = cancelling = false;
      await onInstalled(!remove && items.some(p => required.has(p.id) && packs.find(q => q.id === p.id)?.installed));
    }
  }

  async function cancel() {
    cancelling = true;
    try { await invoke('studio_cancel_download'); }
    catch (e) { error = String(e); cancelling = false; }
  }
</script>

<div hidden={!visible} id="settings-panel-resources" role="tabpanel" aria-labelledby="settings-tab-resources">
  <div class="line">
    <h3>资源下载</h3>
    <label>下载限速
      <select disabled={active} bind:value={limit} onchange={e => localStorage.setItem(key, e.currentTarget.value)}>
        {#each rates as rate}
          <option value={rate}>{rate ? rate < 1024 ? rate + ' KiB/s' : rate / 1024 + ' MiB/s' : '不限速'}</option>
        {/each}
      </select>
    </label>
  </div>
  {#if loading}<p role="status">读取资源清单…</p>
  {:else if packs.length}
    <p class="destination" title={directory}>安装位置 · {directory}</p>
    <p>可用空间 {size(free)} · 已用 {size(packs.reduce((sum, p) => sum + p.used, 0))} · 基础音色随应用安装</p>
    {#if missing.length}
      <div class="line notice">
        <div class="info">
          <strong>工程缺少 {missing.length} 个资源包</strong>
          <small>{missing.map(p => p.name).join('、')} · 预计需 {size(reserve)}</small>
        </div>
        <button class="primary" disabled={active || free < reserve || missing.some(p => p.newer)}
          onclick={() => change(missing)}>一键补齐</button>
      </div>
    {:else if required.size && tracks.some(t => t.resourcePack)}
      <small>当前工程所需的选装包均已安装</small>
    {/if}
    {#if external}<p>另有 {external} 项工程素材或外部插件异常，请在工程中重新定位。</p>{/if}
  {/if}
  {#if active}
    <div class="line notice">
      <div class="info">
        <small role="status">{status} · {Math.floor(progress * 100)}%</small>
        <progress aria-label="资源任务进度" max="1" value={progress}></progress>
      </div>
      <button disabled={cancelling} onclick={cancel}>{cancelling ? '取消中…' : '取消'}</button>
    </div>
  {:else if status}<p role="status">{status}</p>{/if}
  {#if error}<p role="alert" class="error-text">{error}</p>{/if}
  {#each packs as pack (pack.id)}
    <div class="pack line">
      <div class="info">
        <strong>{pack.name} <small>v{pack.localVersion ?? pack.version}
          {pack.update ? ' → v' + pack.version : pack.newer ? ' · 请升级应用' : pack.installed ? ' · 已安装' : pack.partial ? ' · 缺 ' + pack.missing + ' 个文件' : ''}
          {used.has(pack.id) ? ' · 使用中' : ''}</small></strong>
        <small>{pack.detail}</small>
        <small>{pack.installed ? '已用 ' + size(pack.used) : '下载约 ' + size(pack.download) + ' · 安装后 ' + size(pack.size) + ' · 需 ' + size(pack.reserve)}
          {pack.reserve > free ? ' · 空间不足' : ''}</small>
      </div>
      {#if confirm === pack.id}
        <button onclick={() => confirm = ''}>取消</button>
        <button onclick={() => change([pack], true)}>确认卸载</button>
      {:else}
        {#if pack.installed || pack.partial}
          <button disabled={active || loading || used.has(pack.id) || pack.newer} onclick={() => confirm = pack.id}>卸载</button>
        {/if}
        <button disabled={active || loading || pack.newer || pack.reserve > free} class:primary={!pack.installed || pack.update}
          onclick={() => change([pack])}>
          {pack.update ? '更新' : pack.installed ? '校验并修复' : pack.partial ? '修复' : '下载并安装'}
        </button>
      {/if}
    </div>
  {/each}
  <p>版本随应用清单更新。卸载仅移除未改动的出厂文件，保留用户预设和共享许可。其他工程可能需要重新下载。</p>
</div>

<style>
  .destination { overflow-wrap: anywhere; margin-bottom: 0; }
  h3 { margin: 0; }
  p, small, label { color: var(--subtle); line-height: 1.5; font-size: 12px; }
  .line { display: flex; gap: 8px; justify-content: space-between; align-items: center; }
  .pack { padding: 12px 0; border-bottom: 1px solid var(--line); }
  .notice { margin: 8px 0; padding: 10px; border: 1px solid var(--line); border-radius: 6px; }
  .info { display: grid; gap: 3px; flex: 1; min-width: 0; }
  strong { font-size: 13px; }
  progress { width: 100%; height: 6px; }
  button { white-space: nowrap; }
</style>
