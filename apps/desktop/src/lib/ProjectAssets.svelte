<script lang="ts">
  import DialogClose from './ui/DialogClose.svelte';
  import { studio, type AssetRef, type StudioAction } from './studio';

  let { assets, onAct, busy, error }: {
    assets: AssetRef[];
    onAct: (action: StudioAction) => Promise<boolean>;
    busy: boolean;
    error: string;
  } = $props();

  const kinds = { audio: '音频', recording: '录音', freeze: '冻结音频', drum_pad: '鼓垫', sfz: 'SFZ 音色包' };
  const states = { ready: '可用', missing: '缺失', mismatch: '内容不符', unreadable: '无法读取' };
  let dialog: HTMLDialogElement;
  let unavailable = $derived(assets.filter(asset => asset.status !== 'ready'));
  let onlyProblems = $state(false);
  let displayed = $derived(onlyProblems && unavailable.length ? unavailable : assets);
  let message = $state('');
  let working = $state(false);

  function show() {
    onlyProblems = unavailable.length > 0;
    message = '';
    dialog.showModal();
  }

  async function update(asset?: AssetRef) {
    working = true;
    message = '';
    try {
      if (!asset) {
        if (await onAct({ kind: 'refresh_assets' })) message = '已重新校验工程素材';
        return;
      }
      const path = await (asset.kind === 'sfz' ? studio.chooseSfz() : studio.chooseAudio());
      if (path && await onAct({ kind: 'relink_asset', asset_id: asset.id, path })) {
        message = '已恢复 ' + (asset.entry ?? asset.path);
      }
    } catch (cause) {
      message = String(cause);
    } finally {
      working = false;
    }
  }
</script>

<button type="button" onclick={show}>工程素材{#if unavailable.length} · {unavailable.length} 项待恢复{/if}</button>
<dialog bind:this={dialog} class="studio-dialog" aria-labelledby="assets-title">
  <header class="section-heading">
    <h2 id="assets-title">工程素材</h2>
    <DialogClose/>
  </header>
  <div class="section-heading assets-toolbar">
    <span class="assets-summary">共 {assets.length} 项 · 缺失 {assets.filter(asset => asset.status === 'missing').length} 项</span>
    {#if unavailable.length}
      <label class="check"><input type="checkbox" bind:checked={onlyProblems} /> 只看待恢复</label>
    {/if}
    <button type="button" disabled={busy || working} onclick={() => update()}>重新校验</button>
  </div>
  {#if error}<p class="error-text" role="alert">{error}</p>{/if}
  {#if working || message}<p class="assets-status" role="status">{working ? '正在检查素材…' : message}</p>{/if}
  {#if !assets.length}
    <p class="assets-empty">导入音频、录制或添加采样后，素材会出现在这里。</p>
  {:else}
    <ul>
      {#each displayed as asset (asset.id)}
        <li>
          <div class="section-heading">
            <strong>{asset.entry ?? asset.path}</strong>
            <span class="status-chip" class:success={asset.status === 'ready'} class:warning={asset.status !== 'ready'}>{states[asset.status]}</span>
            {#if asset.status !== 'ready'}
              <button type="button" disabled={busy || working} onclick={() => update(asset)}>
                {asset.kind === 'sfz' ? '选择 SFZ 入口' : '重新链接'}
              </button>
            {/if}
          </div>
          <small>
            {kinds[asset.kind]}
            {#if asset.sample_rate && asset.source_frames}
              · {asset.sample_rate} Hz · {(asset.source_frames / asset.sample_rate).toFixed(2)} 秒
            {/if}
            {#if asset.channels} · {asset.channels} 声道{/if}
            {#if asset.bytes != null} · {(asset.bytes / 1048576).toFixed(2)} MiB{/if}
          </small>
          <details>
            <summary>位置与校验信息</summary>
            <div>工程素材目录 / {asset.path}{asset.entry ? '/' + asset.entry : ''}</div>
            <div>轨道 #{asset.track_ids.join('、#')}{#if asset.clip_ids.length} · 片段 #{asset.clip_ids.join('、#')}{/if}</div>
            <div>ID <code>{asset.id}</code></div>
            {#if asset.sha256}<div>SHA-256 <code>{asset.sha256}</code></div>
            {:else}<div>首次找回时将按现有媒体信息校验。</div>{/if}
          </details>
        </li>
      {/each}
    </ul>
  {/if}
</dialog>

<style>
  dialog { width: min(620px, 90vw); }
  .assets-toolbar { margin-top: 12px; padding-bottom: 10px; flex-wrap: wrap; }
  .assets-summary, .assets-status, .assets-empty, small { color: var(--subtle); font-size: 12px; }
  .assets-status, .assets-empty { margin: 0 0 8px; }
  ul { list-style: none; padding: 0; margin: 0; max-height: 55vh; overflow: auto; }
  li { padding: 10px 4px; border-top: 1px solid var(--line); overflow-wrap: anywhere; }
  strong { flex: 1; min-width: 0; }
  details { font-size: 12px; margin-top: 6px; line-height: 1.6; color: var(--subtle); }
  summary { cursor: pointer; color: var(--ink); }
  code { font-family: var(--mono); font-size: 11px; padding: 1px 5px; border-radius: 4px; background: var(--panel); color: var(--ink); user-select: text; }
</style>
