<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { pitchName, type InstrumentProfile, type Snapshot, type StudioAction, type Track, type Transport } from '../studio';
  import { t } from '../i18n.svelte';

  type Source = InstrumentProfile['source'] | 'vst3' | 'surge';
  type Instrument = { id: string; name: string; source: Source; path?: string; profile?: InstrumentProfile };
  const sourceLabels: Record<Source, string> = { builtin: '内置乐器与预设', sfz: 'SFZ 采样音色', vst3: 'VST3 乐器', surge: 'Surge XT 预设' };
  const categoryLabels: Record<string, string> = { bass: '贝斯', drums: '鼓组', fx: '转场音效', guitar: '吉他', keyboard: '键盘', lead: '主奏', pad: '铺底', pluck: '拨弦', strings: '弦乐', synth: '合成器', texture: '纹理', winds: '木管', brass: '铜管', percussion: '打击乐' };

  let { track, profiles, plugins, busy, transport, onAct, onPreview, onResources, presence }: {
    onResources: () => void;
    presence: Record<string, 'present' | 'missing' | 'unreadable'>;
    track: Track;
    profiles: InstrumentProfile[];
    plugins: Snapshot['plugins'];
    busy: boolean;
    transport: Transport;
    onAct: (action: StudioAction) => Promise<boolean>;
    onPreview: (profileId: string | null, vst3Path: string | null) => Promise<void>;
  } = $props();

  const currentId = $derived(track.instrumentUid ?? track.instrument ?? track.instrumentProfile?.id);
  const fallbackId = $derived(track.instrumentFallback?.id);
  const instruments = $derived.by(() => {
    const entries: Instrument[] = profiles.map(profile => ({ id: profile.id, name: profile.name, source: profile.source, profile }));
    for (const plugin of plugins) entries.push({ id: plugin.class_uid, path: plugin.path, name: plugin.name, source: 'vst3' });
    if (track.instrument && !plugins.some(plugin => plugin.class_uid === track.instrumentUid)) {
      entries.push({ id: track.instrumentUid ?? track.instrument, path: track.instrument, name: track.instrument.split(/[\\/]/).at(-1)!, source: 'vst3' });
    }
    return entries;
  });
  const storageKey = 'barstride.instrument.favorites';
  const recentKey = 'barstride.instrument.recent';
  const defaultKey = 'barstride.instrument.default';
  function readFavorites(key=storageKey): string[] {
    try {
      const raw = JSON.parse(localStorage.getItem(key) ?? '[]');
      if (Array.isArray(raw)) return raw.filter(id => typeof id === 'string');
    } catch { /* 不可访问本机存储时仅在当前面板内收藏。 */ }
    return [];
  }
  let favorites = $state(readFavorites());
  let recent = $state(readFavorites(recentKey));
  let recentOnly = $state(false);
  let first = $state<Instrument>();
  let preferred = $state('');
  function remember(id:string) {
    recent=[id,...recent.filter(key=>key!==id)].slice(0,12);
    try { localStorage.setItem(recentKey,JSON.stringify(recent)); } catch { /* 面板内仍可使用。 */ }
  }
  function setDefault(id:string) {
    try { localStorage.setItem(defaultKey,id); preferred=id; }
    catch { error='无法保存新轨音色偏好'; }
  }
  $effect(()=>{
    void track.id;
    void expanded;
    first=undefined;
    try { preferred=localStorage.getItem(defaultKey) ?? ''; } catch { preferred=''; }
  });
  async function compare(a:Instrument,b:Instrument){
    if (!await stop()) return;
    const directions=[a,b].map((item,i)=>({title:(i?'B · ':'A · ')+item.name.slice(0,48),
      parts:[{track:track.id,role:track.name?.slice(0,48).trim()||'当前轨道',instrument:item.id}]}));
    if(await onAct({kind:'propose_orchestration',style:'同谱试听',directions})){
      remember(a.id);remember(b.id);first=undefined;dialog.close();
    }else error='无法暂存配器，请检查轨道锁定、资源或已有候选';
  }
  let expanded = $state(false);
  let dialog: HTMLDialogElement;
  let source = $state<Source | ''>('');
  let category = $state('');
  let onlyFavorites = $state(false);
  let query = $state('');
  const categories = $derived([...new Set(profiles.map(item => item.category))]);
  function toggleFavorite(id: string) {
    favorites = favorites.includes(id) ? favorites.filter(item => item !== id) : [...favorites, id];
    try { localStorage.setItem(storageKey, JSON.stringify(favorites)); }
    catch { error = '无法在本机保存收藏'; }
  }
  function clearFilters() {
    source = '';
    category = '';
    query = '';
    onlyFavorites = false;
    recentOnly = false;
    void stop();
  }
  let selection = $state<string | null>(null);
  let patches = $state<Instrument[]>([]);
  let next = $state<number | null>(null);
  let generation = 0;
  async function loadPatches(search: string, offset: number, token: number) {
    try {
      const page = await invoke<{patches: string[]; next_offset: number | null}>('studio_surge_patches', {search, offset});
      if (token !== generation) return;
      patches = [...patches, ...page.patches.map(id => ({id, name: id.slice(6), source: 'surge' as const}))];
      next = page.next_offset;
    } catch (e) {
      if (token === generation) error = String(e);
    }
  }
  const hasSurge = $derived(plugins.some(item => item.class_uid === 'ABCDEF019182FAEB566D624153675854'));
  $effect(() => {
    const search = query.trim();
    const token = ++generation;
    patches = [];
    next = null;
    if (!hasSurge || onlyFavorites || category || (source && source !== 'surge')) return;
    const timer = setTimeout(() => void loadPatches(search, 0, token), 140);
    return () => clearTimeout(timer);
  });
  const filtered = $derived.by(() => {
    const terms = query.trim().toLowerCase().split(/\s+/);
    const local = instruments.filter(item => {
      if ((source && item.source !== source) || (category && item.profile?.category !== category)) return false;
      if (onlyFavorites && !favorites.includes(item.id)) return false;
      const fields = [item.name, item.profile?.category ?? '', categoryLabels[item.profile?.category ?? ''] ?? '',
        sourceLabels[item.source], item.profile?.sourceBank ?? '', item.id, ...item.profile?.timbreTags ?? []];
      const haystack = fields.flatMap(part => [part, t(part)]).join(' ').toLowerCase();
      return terms.every(term => haystack.includes(term));
    });
    if (!hasSurge || category || (source && source !== 'surge')) return local;
    if (!onlyFavorites) return local.concat(patches);
    return local.concat(favorites.filter(id => id.startsWith('surge:') && terms.every(term => id.toLowerCase().includes(term)))
      .map(id => ({ id, name: id.slice(6), source: 'surge' as const })));
  });
  const matches = $derived(recentOnly ? recent.flatMap(id=>filtered.filter(item=>item.id===id)) : filtered);
  const selected = $derived(matches.find(item => item.id === (selection ?? fallbackId ?? currentId)) ?? matches[0]);

  const unavailable = $derived(selected?.path && ['missing', 'unreadable'].includes(presence[selected.path]));
  let previewName = $state('');
  let pending = $state(false);
  let error = $state('');
  let request = 0;
  const playing = $derived(Boolean(previewName && transport.instrumentPreviewPlaying));

  async function stop() {
    if (!previewName) return true;
    const id = ++request;
    previewName = '';
    pending = false;
    try {
      await onPreview(null, null);
      return true;
    } catch (cause) {
      if (id === request) error = `无法停止试听 · ${String(cause)}`;
      return false;
    }
  }

  function choose(id: string) {
    if (selection === id) return;
    error = '';
    void stop();
    selection = id;
  }

  async function preview(item: Instrument) {
    selection = item.id;
    error = '';
    const id = ++request;
    previewName = item.name;
    pending = true;
    try {
      await onPreview(item.source === 'surge' ? item.id : item.profile?.id ?? null, item.source === 'vst3' ? item.id : null);
      if(id===request) remember(item.id);
    } catch (cause) {
      if (id === request) {
        previewName = '';
        error = `试听失败 · ${String(cause)}`;
      }
    } finally {
      if (id === request) pending = false;
    }
  }

  async function apply(item: Instrument) {
    error = '';
    if (!await stop()) return;
    const action: StudioAction = item.source === 'surge'
      ? { kind: 'set_surge_patch', track: track.id, patch: item.id }
      : item.profile
      ? { kind: 'set_track_instrument', track: track.id, builtin: item.profile.builtinInstrument, preset: item.profile.preset }
      : { kind: 'plugin', track: track.id, instrument: true, path: item.path!, class_uid: item.id };
    if (!await onAct(action)) error = `无法将 ${item.name} 应用到轨道。`;
    else remember(item.id);
  }

  $effect(() => {
    void currentId;
    return () => { void stop(); };
  });

</script>

<section id="instrument-browser" aria-label="音色浏览器">
  {#if !expanded}{@render browser()}{/if}
</section>
<dialog class="studio-dialog library" bind:this={dialog} aria-label="音色浏览器" onclose={() => { expanded = false; void stop(); }}>
  {#if expanded}{@render browser()}{/if}
</dialog>

{#snippet browser()}
<div class="instrument-browser" class:expanded>
  <header>
    <strong>音色浏览器</strong>
    <button type="button" class="plain" onclick={() => { dialog.close(); onResources(); }}>资源下载</button>
    <button type="button" aria-pressed={recentOnly} onclick={()=>{recentOnly=!recentOnly;void stop()}}>最近</button>
    {#if expanded}
      <button type="button" onclick={() => dialog.close()}>关闭</button>
    {:else}
      <button type="button" aria-haspopup="dialog" onclick={() => { expanded = true; dialog.showModal(); }}>展开</button>
    {/if}
  </header>
  <input type="search" aria-label="搜索音色" placeholder="搜索音色、类别或标签" spellcheck="false" value={query}
    oninput={event => { error = ''; void stop(); query = event.currentTarget.value; }} />
  <div class="filters">
    <select aria-label="音色来源" bind:value={source} onchange={() => { category = ''; void stop(); }}>
      <option value="">全部来源</option>
      {#each Object.entries(sourceLabels) as [id, name]}
        <option value={id}>{name}</option>
      {/each}
    </select>
    <select aria-label="音色类别" bind:value={category} disabled={source === 'vst3' || source === 'surge'} onchange={() => void stop()}>
      <option value="">全部类别</option>
      {#each categories as id}<option value={id}>{categoryLabels[id] ?? id}</option>{/each}
    </select>
    <button type="button" aria-label="仅显示收藏" aria-pressed={onlyFavorites} onclick={() => { onlyFavorites = !onlyFavorites; void stop(); }}>★</button>
  </div>
  {#if matches.length}
    <div class="instrument-list">
      {#each Object.entries(sourceLabels) as [group, label] (group)}
        {@const entries = matches.filter(item => item.source === group)}
        {#if entries.length}
          <div class="instrument-section">
            <h3>{label}</h3>
            {#each entries as item (item.id)}
              <label class:chosen={item.id === selected?.id}>
                <input type="radio" name="sound-preview" value={item.id} checked={item.id === selected?.id}
                  onclick={() => choose(item.id)} onchange={() => choose(item.id)} />
                <span class="instrument-name" title={item.profile?.sourceBank}>{item.name}</span>
                {#if favorites.includes(item.id)}<span class="star" aria-label="已收藏">★</span>{/if}
                {#if item.id === currentId}<small>当前</small>
                {:else if item.id === fallbackId}<small>替代</small>
                {:else if item.profile && categoryLabels[item.profile.category]}<small>{categoryLabels[item.profile.category]}</small>{/if}
              </label>
            {/each}
          </div>
        {/if}
      {/each}
      {#if next !== null}
        <button type="button" onclick={() => { const offset = next; next = null; if (offset !== null) void loadPatches(query.trim(), offset, generation); }}>更多预设</button>
      {/if}
    </div>
    {#if selected}
      <div class="description">
        <strong>{selected.name}</strong>
        <small>{selected.profile?.sourceBank ?? sourceLabels[selected.source]} · {unavailable ? '不可用' : selected.source === 'vst3' ? '本地插件' : '已安装'}</small>
        {#if expanded && selected.profile}
          {#if selected.profile.playableRange}
            <span>音域 · {pitchName(selected.profile.playableRange[0])} – {pitchName(selected.profile.playableRange[1])}</span>
          {/if}
          <div class="tags">
            {#each selected.profile.timbreTags as tag}<button type="button" onclick={() => { query = t(tag); void stop(); }}>{tag}</button>{/each}
          </div>
          {#each selected.profile.macros as macro}
            <span>{macro.label}</span>
          {/each}
        {:else if expanded && selected.path}
          <small>{selected.path}</small>
        {/if}
        {#if expanded}
          <div class="browser-actions">
            <button type="button" disabled={!selected.profile || !!unavailable} aria-pressed={preferred===selected.id} onclick={()=>setDefault(selected.id)}>新轨默认</button>
            <button type="button" onclick={()=>setDefault('')}>恢复默认</button>
            <button type="button" disabled={busy||!!unavailable} onclick={()=>first=selected}>设为 A</button>
            {#if first}<button type="button" title={first.name} disabled={busy||!!unavailable||first.id===selected.id} onclick={()=>first && compare(first,selected)}>与 A 同谱对比</button>{/if}
          </div>
        {/if}
        <div class="browser-actions">
        <button type="button" aria-label="收藏音色" aria-pressed={favorites.includes(selected.id)}
          onclick={() => toggleFavorite(selected.id)}>{favorites.includes(selected.id) ? '★' : '☆'}</button>
        <button type="button" disabled={!(playing || pending) && (busy || !!unavailable || !transport.deviceReady || selected.profile?.builtinInstrument === 'custom_drums')} onkeydown={event => { if (event.key === ' ') event.stopPropagation(); }}
          onclick={() => { if (playing || pending) void stop(); else void preview(selected); }}>{playing || pending ? '停止试听' : '试听音色'}</button>
        <button type="button" class="primary" disabled={busy || !!unavailable || selected.id === currentId} onkeydown={event => { if (event.key === ' ') event.stopPropagation(); }}
          onclick={() => void apply(selected)}>应用到轨道</button>
        </div>
      </div>
    {/if}
  {:else}
    <div class="empty">
      <p class="status" role="status">{source === 'surge' && !hasSurge ? '未发现 Surge XT' : '没有匹配的音色'}</p>
      <button type="button" onclick={clearFilters}>清除筛选</button>
    </div>
  {/if}
  {#if error}<p class="error-text" role="alert">{error}</p>
  {:else if playing || pending}<p class="status previewing" role="status"><span class="live-bars" class:playing class:pending={!playing && pending} aria-hidden="true"><i></i><i></i><i></i></span>{playing ? `正在试听 ${previewName}` : '正在准备试听…'}</p>{/if}
</div>
{/snippet}

<style>
  .library { width: min(820px, 94vw); padding: 16px; }
  #instrument-browser { min-width: 0; }
  header, .filters, .tags { display: flex; align-items: center; gap: 4px; min-width: 0; }
  header { flex-wrap: wrap; }
  header strong { flex: 1 1 74px; overflow-wrap: anywhere; }
  header strong { font-size: 12px; }
  header button, .filters button, .filters select, .tags button, .browser-actions button { padding: 3px 6px; min-height: 26px; font-size: 12px; }
  .filters select { min-width: 0; flex: 1; padding-right: 18px; }
  .filters button, .browser-actions button[aria-label] { min-width: 28px; }
  button[aria-pressed="true"], .star { color: var(--brand-text); background: var(--selection); }
  .description { min-width: 0; grid-template-columns: minmax(0, 1fr); font-size: 12px; overflow-wrap: anywhere; display: grid; align-content: start; gap: 5px; }
  .tags { flex-wrap: wrap; }
  .instrument-browser.expanded { grid-template-columns: minmax(0, 1fr) minmax(230px, 34%); gap: 12px; }
  .expanded header, .expanded > input, .expanded .filters, .expanded > p, .expanded .empty { grid-column: 1/-1; }
  .expanded header strong { font-size: 16px; }
  .expanded .description { padding: 12px; border-radius: 6px; background: var(--canvas); gap: 12px; overflow: auto; }
  .expanded .description strong { font-size: 15px; }
  .expanded .description, .expanded .instrument-list { height: min(50vh, 480px); max-height: none; }
  .expanded .instrument-list label { padding: 7px 10px; }
  .empty { padding-block: 14px; text-align: center; }
  .instrument-browser { display: grid; grid-template-columns: minmax(0, 1fr); gap: 6px; min-width: 0; }
  .instrument-browser > input { width: 100%; min-width: 0; }
  .instrument-list { min-width: 0; max-height: 220px; overflow: auto; border: 1px solid var(--line); border-radius: 4px; }
  .instrument-section + .instrument-section { border-top: 1px solid var(--line); }
  h3 { margin: 0; padding: 5px 8px 3px; color: var(--subtle); font-size: 11px; }
  label { display: grid; grid-template-columns: auto minmax(0, 1fr) auto auto; align-items: center; gap: 6px; padding: 4px 8px; cursor: pointer; transition: background-color 110ms var(--ease), color 110ms var(--ease); }
  label.chosen { background: var(--selection); color: var(--brand-text); }
  label input { margin: 0; accent-color: var(--focus); }
  .instrument-name { overflow-wrap: anywhere; }
  small, .status { color: var(--subtle); font-size: 11.5px; }
  .status.previewing { display: flex; align-items: center; gap: 6px; color: var(--brand-text); }
  .browser-actions { display: flex; flex-wrap: wrap; gap: 5px; }
  p { margin: 0; overflow-wrap: anywhere; }
</style>
