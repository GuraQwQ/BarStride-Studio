<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import type { InstrumentProfile, Snapshot, StudioAction, Track, Transport } from '../studio';

  type Source = InstrumentProfile['source'] | 'vst3' | 'surge';
  type Instrument = { id: string; name: string; source: Source; path?: string; profile?: InstrumentProfile };
  const sourceLabels: Record<Source, string> = { builtin: '内置乐器与预设', sfz: 'SFZ 采样音色', vst3: 'VST3 乐器', surge: 'Surge XT 预设' };
  const categoryLabels: Record<string, string> = { bass: '贝斯', drums: '鼓组', fx: '转场音效', guitar: '吉他', keyboard: '键盘', lead: '主奏', pad: '铺底', pluck: '拨弦', strings: '弦乐', synth: '合成器', texture: '纹理', winds: '木管', brass: '铜管', percussion: '打击乐' };

  let { track, profiles, plugins, busy, transport, onAct, onPreview }: {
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
  let query = $state('');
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
    if (!hasSurge) return;
    const timer = setTimeout(() => void loadPatches(search, 0, token), 140);
    return () => clearTimeout(timer);
  });
  const matches = $derived(instruments.filter(item => {
    const category = categoryLabels[item.profile?.category ?? ''] ?? '';
    const tags = item.profile?.timbreTags.join(' ') ?? '';
    return `${item.name} ${category} ${sourceLabels[item.source]} ${item.profile?.sourceBank ?? ''} ${item.id} ${tags}`.toLowerCase().includes(query.trim().toLowerCase());
  }).concat(patches));
  const selected = $derived(matches.find(item => item.id === (selection ?? fallbackId ?? currentId)) ?? matches[0]);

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
  }

  $effect(() => {
    void currentId;
    return () => { void stop(); };
  });

</script>

<section class="instrument-browser" id="instrument-browser" aria-label="音色浏览器">
  <input type="search" aria-label="搜索音色" placeholder="搜索音色、类别或标签" spellcheck="false" value={query}
    oninput={event => { error = ''; void stop(); query = event.currentTarget.value; }} />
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
      <div class="browser-actions">
        <button type="button" disabled={!(playing || pending) && (busy || !transport.deviceReady || selected.profile?.builtinInstrument === 'custom_drums')} onkeydown={event => { if (event.key === ' ') event.stopPropagation(); }}
          onclick={() => { if (playing || pending) void stop(); else void preview(selected); }}>{playing || pending ? '停止试听' : '试听音色'}</button>
        <button type="button" class="primary" disabled={busy || selected.id === currentId} onkeydown={event => { if (event.key === ' ') event.stopPropagation(); }}
          onclick={() => void apply(selected)}>应用到轨道</button>
      </div>
    {/if}
  {:else}
    <p class="status" role="status">{query.trim() ? '没有匹配的音色' : '没有可用音色'}</p>
  {/if}
  {#if error}<p class="error-text" role="alert">{error}</p>
  {:else if playing || pending}<p class="status previewing" role="status"><span class="live-bars" class:playing class:pending={!playing && pending} aria-hidden="true"><i></i><i></i><i></i></span>{playing ? `正在试听 ${previewName}` : '正在准备试听…'}</p>{/if}
</section>

<style>
  .instrument-browser { display: grid; gap: 6px; min-width: 0; }
  .instrument-browser > input { width: 100%; min-width: 0; }
  .instrument-list { min-width: 0; max-height: 220px; overflow: auto; border: 1px solid var(--line); border-radius: 4px; }
  .instrument-section + .instrument-section { border-top: 1px solid var(--line); }
  h3 { margin: 0; padding: 5px 8px 3px; color: var(--subtle); font-size: 11px; }
  label { display: grid; grid-template-columns: auto minmax(0, 1fr) auto; align-items: center; gap: 6px; padding: 4px 8px; cursor: pointer; transition: background-color 110ms var(--ease), color 110ms var(--ease); }
  label.chosen { background: var(--selection); color: var(--brand-text); }
  label input { margin: 0; accent-color: var(--focus); }
  .instrument-name { overflow-wrap: anywhere; }
  small, .status { color: var(--subtle); font-size: 11.5px; }
  .status.previewing { display: flex; align-items: center; gap: 6px; color: var(--brand-text); }
  .browser-actions { display: flex; flex-wrap: wrap; gap: 5px; }
  p { margin: 0; overflow-wrap: anywhere; }
</style>
