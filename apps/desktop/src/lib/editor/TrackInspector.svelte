<script lang="ts">
  import { onDestroy } from 'svelte';
  import InstrumentBrowser from './InstrumentBrowser.svelte';
  import InstrumentMacroControl from './InstrumentMacroControl.svelte';
  import DrumPads from './DrumPads.svelte';
  import UserSfz from './UserSfz.svelte';
  import PluginAutomation from './PluginAutomation.svelte';
  import TrackMix from './TrackMix.svelte';
  import TrackRouting from './TrackRouting.svelte';
  import Sidechain from './Sidechain.svelte';
  import { trackAccent, createThrottledPreview, studio } from '../studio';
  import { builtinEffects, type BuiltinEffect, type EffectSource, type InstrumentProfile, type Mix, type Snapshot, type StudioAction, type Track, type Timeline, type Transport } from '../studio';
  import Icon from '../ui/Icon.svelte';
  import { hint } from '../ui/hint.svelte';

  let { track, tracks, trackNumber, plugins, pluginInfo, scanFailures, instrumentProfiles = [], parameters, tick, timeline, masterDb, peaks, busy, transport, onAct, onMixPreview, onInstrumentPreview, onResources, showMix = true }: {
    track: Track | null;
    tracks: Track[];
    trackNumber: number;
    plugins: Snapshot['plugins'];
    pluginInfo: Snapshot['pluginInfo'];
    scanFailures: string[];
    instrumentProfiles?: InstrumentProfile[];
    parameters: Snapshot['pluginParameters'];
    tick: number;
    timeline: Timeline;
    masterDb: number;
    peaks?: Record<number, number>;
    showMix?: boolean;
    onResources: () => void;
    busy: boolean;
    transport: Transport;
    onAct: (action: StudioAction) => Promise<boolean>;
    onMixPreview: (track: number, mix: Mix) => void;
    onInstrumentPreview: (profileId: string | null, vst3Path: string | null) => Promise<void>;
  } = $props();

  let pluginPath = $state('');
  let effectChoice = $state('');
  let pickError = $state('');
  let masterPreview = $state<number | null>(null);
  let masterCancelled = false;
  let dragFx = $state<{ effectId: number; index: number } | null>(null);
  let dropFx = $state<{ index: number; after: boolean } | null>(null);
  const masterPreviewer = createThrottledPreview<number | null>(
    db => studio.previewMaster(db),
    32,
  );
  const trackPeak = $derived(track ? (peaks ? (peaks[track.id] ?? 0) : track.peak) : 0);

  function previewMasterDb(db: number) {
    masterCancelled = false;
    masterPreview = db;
    if (transport.deviceReady) masterPreviewer.preview(db);
  }

  function cancelMasterDb() {
    if (masterPreview === null) return;
    masterCancelled = true;
    masterPreview = null;
    if (transport.deviceReady) masterPreviewer.immediate(null);
    else masterPreviewer.clear();
  }

  async function commitMasterDb(db: number) {
    if (masterCancelled) {
      masterCancelled = false;
      return;
    }
    masterPreviewer.clear();
    masterPreview = null;
    if (db === masterDb) {
      if (transport.deviceReady) masterPreviewer.immediate(null);
      return;
    }
    if (!await onAct({ kind: 'set_master', db }) && transport.deviceReady) {
      masterPreviewer.immediate(null);
    }
  }

  async function resetMasterDb() {
    if (busy) return;
    masterCancelled = false;
    masterPreviewer.clear();
    masterPreview = null;
    if (masterDb === 0) {
      if (transport.deviceReady) masterPreviewer.immediate(null);
      return;
    }
    if (transport.deviceReady) masterPreviewer.immediate(0);
    if (!await onAct({ kind: 'set_master', db: 0 }) && transport.deviceReady) {
      masterPreviewer.immediate(null);
    }
  }

  function isEffectBypassed(currentTrack: Track, effectId: number): boolean {
    const lane = currentTrack.mixAutomation.find(item => item.target.kind === 'bypass' && item.target.effect_id === effectId);
    return Boolean(lane?.points.length && lane.points[0].value >= 0.5);
  }

  function toggleBypass(currentTrack: Track, effectId: number) {
    const bypassed = isEffectBypassed(currentTrack, effectId);
    void onAct({
      kind: 'set_mix_automation',
      track: currentTrack.id,
      target: { kind: 'bypass', effect_id: effectId },
      points: bypassed ? [] : [{ tick: 0, value: 1, curve: 'step' }],
    });
  }

  function dropInspectorFx(currentTrack: Track, slotIndex: number, after: boolean) {
    const source = dragFx;
    dragFx = null;
    dropFx = null;
    if (!source || busy) return;
    const rawInsert = after ? slotIndex + 1 : slotIndex;
    const targetIndex = source.index < rawInsert ? rawInsert - 1 : rawInsert;
    if (targetIndex === source.index) return;
    void onAct({ kind: 'move_effect', track: currentTrack.id, effectId: source.effectId, index: targetIndex });
  }

  onDestroy(() => {
    if (masterPreview !== null && transport.deviceReady) masterPreviewer.immediate(null);
    else masterPreviewer.clear();
  });
  let showBrowser = $state(false);
  let showInstruments = $state(false);
  let search = $state('');
  let category = $state<'all' | 'instrument' | 'effect'>('all');
  let scanned = $state(false);
  let scanning = $state(false);
  let browserError = $state('');
  let relinking = $state<{ track: number; slot: number }>();
  let presenceRefresh = $state(0);
  let presence = $state.raw<Record<string, 'present' | 'missing' | 'unreadable'>>({});
  const builtinProfile = $derived(track?.instrumentProfile);
  const instrumentPlugins = $derived(plugins.filter(plugin => plugin.instrument));
  const cleanPath = (path: string) => path.trim().replace(/^"(.*)"$/, '$1');
  const basename = (path: string) => path.split(/[\\/]/).at(-1) ?? path;
  const vst3Paths = $derived(JSON.stringify(track ? [...new Set([
    ...(track.instrument ? [track.instrument] : []),
    ...track.effects.flatMap(effect => effect.type === 'vst3' ? [effect.path] : []),
  ])] : []));
  const matches = $derived.by(() => {
    const term = search.trim().toLocaleLowerCase();
    const type = track?.kind === 'midi' ? category : 'effect';
    return plugins.filter(plugin =>
      (type === 'all' || plugin.instrument === (type === 'instrument'))
      && (!term || plugin.name.toLocaleLowerCase().includes(term) || basename(plugin.path).toLocaleLowerCase().includes(term)))
      .sort((left, right) => left.name.localeCompare(right.name));
  });

  $effect(() => {
    const paths: string[] = JSON.parse(vst3Paths);
    // 重新扫描也检查不在默认扫描目录内的已用插件。
    void presenceRefresh;
    let stale = false;
    if (paths.length) void studio.vst3Presence(paths).then(result => {
      if (!stale) presence = Object.fromEntries(paths.map((path, index) => [path, result[index]]));
    }, () => {
      if (!stale) presence = {};
    });
    else presence = {};
    return () => { stale = true; };
  });

  async function relink(slot: number, uid?: string | null) {
    if (!track) return;
    pickError = '';
    try {
      const match = plugins.find(item => item.class_uid === uid);
      const path = match?.path ?? await studio.chooseVst3();
      if (!path) return;
      if (!uid) {
        await scan(false, path);
        relinking = { track: track.id, slot };
      } else if (await onAct({kind: 'relink_plugin', track: track.id, slot, path, class_uid: uid})) presenceRefresh++;
    } catch (cause) {
      pickError = String(cause);
    }
  }

  async function scan(retry = false, path?: string) {
    relinking = undefined;
    if (path) {
      showBrowser = true;
      search = '';
      category = 'all';
    }
    effectChoice = '';
    scanning = true;
    browserError = '';
    const ok = await onAct({ kind: 'scan_plugins', retry, path });
    scanning = false;
    if (ok) {
      scanned = true;
      presenceRefresh++;
    } else browserError = 'VST3 扫描失败，可以重试或手动选择插件。';
  }

  async function usePlugin(plugin: Snapshot['plugins'][number]) {
    if (!track) return;
    browserError = '';
    if (relinking?.track === track.id) {
      if (await onAct({ kind: 'relink_plugin', track: track.id, slot: relinking.slot, path: plugin.path, class_uid: plugin.class_uid })) {
        relinking = undefined;
        presenceRefresh++;
      }
      return;
    }
    const action: StudioAction = plugin.instrument
      ? { kind: 'plugin', track: track.id, instrument: true, path: plugin.path, class_uid: plugin.class_uid }
      : { kind: 'add_effect', track: track.id, type: 'vst3', path: plugin.path, class_uid: plugin.class_uid };
    if (!await onAct(action)) browserError = `无法加载 ${plugin.name}。`;
  }

  function load(instrument: boolean, path: string | null) {
    if (track) onAct({ kind: 'plugin', track: track.id, instrument, path });
  }
  function chooseInstrument(value: string) {
    if (!track) return;
    const profile = instrumentProfiles.find(item => item.id === value);
    if (profile) void onAct({ kind: 'set_track_instrument', track: track.id, builtin: profile.builtinInstrument, preset: profile.preset });
    else {
      const plugin = instrumentPlugins.find(item => item.class_uid === value);
      if (plugin) void usePlugin(plugin);
      else load(true, value || null);
    }
  }

  async function choosePlugin() {
    pickError = '';
    try {
      const path = await studio.chooseVst3();
      if (path) pluginPath = path;
    } catch (cause) {
      pickError = String(cause);
    }
  }
</script>

<section class="inspector" aria-label="轨道检查器" data-track-color={Math.max(0, trackNumber - 1) % 6} style:--track-accent={track && trackAccent(track.color)}>
  {#if showMix}
    {@const shownMaster = masterPreview ?? masterDb}
    <label class="gain-line">主输出
      <input type="range" class="fill-range" min="-60" max="6" value={shownMaster} disabled={busy}
        style:--fill={`${Math.min(100, Math.max(0, ((shownMaster + 60) / 66) * 100)).toFixed(1)}%`}
        aria-label="主输出" aria-valuetext={`${shownMaster} dB`}
        use:hint={{ title: '主输出', detail: `主输出电平 ${shownMaster} dB（双击归零 0 dB）` }}
        oninput={(event) => previewMasterDb(event.currentTarget.valueAsNumber)}
        onpointercancel={cancelMasterDb}
        onkeydown={(event) => {
          if (event.key === 'Escape' && masterPreview !== null) {
            event.preventDefault();
            event.stopPropagation();
            cancelMasterDb();
            event.currentTarget.blur();
          }
        }}
        ondblclick={() => void resetMasterDb()}
        onchange={(event) => void commitMasterDb(event.currentTarget.valueAsNumber)} />
      <output class="mono">{shownMaster} dB</output>
    </label>
  {/if}
  {#if track}
    <div class="inspection-group">
      <div class="section-heading">
        <h2><i></i><span class="number mono">{String(trackNumber).padStart(2,'0')}</span>{track.name || `${track.kind === 'bus' ? 'Bus' : track.kind === 'audio' ? '音频轨' : 'MIDI 轨'} ${trackNumber}`}</h2>
        {#if track.kind !== 'bus' && (track.frozen || track.clips.length)}
          <button type="button" class="compact-tool" disabled={busy}
            aria-label={track.frozen ? '解冻轨道' : '冻结轨道'} aria-pressed={track.frozen}
            use:hint={{ title: track.frozen ? '解冻轨道' : '冻结轨道', detail: '将当前轨道预渲染为音频缓存以节省 CPU；编辑内容时会自动解冻' }}
            onkeydown={event => { if (event.key === ' ') event.stopPropagation(); }}
            onclick={() => onAct({ kind: 'set_track_frozen', track: track.id, frozen: !track.frozen })}>
            <Icon name="snowflake" size={14} />
          </button>
        {/if}
      </div>
      {#if track.frozen}<p class="browser-status" role="status">轨道已冻结。编辑轨道内容会自动解冻。</p>{/if}
      {#if showMix && track.kind === 'midi'}
        <TrackRouting {track} {tracks} {busy} {onAct}>
          {#snippet companion()}
            <label class="role-field">
              <span class="field-caption">轨道用途</span>
              <select aria-label="轨道用途" value={track.role ?? ''} disabled={busy}
                onchange={event => onAct({kind: 'set_track', track: track.id, name: track.name, color: track.color, role: event.currentTarget.value || null})}>
                <option value="">未设置</option><option value="lead">主旋律</option><option value="chords">和弦</option><option value="bass">贝斯</option><option value="drums">鼓组</option><option value="pad">铺底</option><option value="fx">效果</option><option value="other">其他</option>
              </select>
            </label>
          {/snippet}
        </TrackRouting>
      {:else}
        <TrackRouting {track} {tracks} {busy} {onAct} />
      {/if}
      {#if showMix}
        <TrackMix {track} peak={trackPeak} {busy} {onAct} {onMixPreview} />
      {/if}
    </div>
    <div class="inspection-group">
      <div class="section-heading">
        <h3>音色与插件</h3>
        <button type="button" class="compact-tool" aria-label="插件浏览器" aria-expanded={showBrowser} aria-controls="vst3-browser"
          use:hint={{ title: 'VST3 插件浏览器', detail: '扫描并加载本机已安装的第三方 VST3 乐器与效果器插件' }}
          onkeydown={event => { if (event.key === ' ') event.stopPropagation(); }}
          onclick={() => { showBrowser = !showBrowser; }}>
          <Icon name="plug" size={14} />
        </button>
      </div>
      <section class="plugin-browser" id="vst3-browser" aria-label="VST3 插件浏览器" hidden={!showBrowser}>
        <div class="browser-tools">
          <input type="search" aria-label="搜索插件" placeholder="搜索插件" spellcheck="false" bind:value={search} />
          <button type="button" disabled={busy} onkeydown={event => { if (event.key === ' ') event.stopPropagation(); }}
            onclick={() => void scan()}>{scanning ? '扫描中…' : '扫描 VST3'}</button>
          {#if scanFailures.length}
            <button disabled={busy} title={scanFailures.join('\n')} onclick={() => void scan(true)}>重试失败项 ({scanFailures.length})</button>
          {/if}
          {#if track.kind === 'midi'}
            <select aria-label="插件分类" bind:value={category}>
              <option value="all">全部类型</option>
              <option value="instrument">乐器</option>
              <option value="effect">效果器</option>
            </select>
          {/if}
        </div>
        {#if relinking?.track === track.id}
          <button onclick={() => relinking = undefined}>取消重定位</button>
        {/if}
        {#if browserError}<p class="plugin-warning" role="alert">{browserError}</p>{/if}
        <p class="browser-status" role="status">
          {scanning ? '正在读取系统 VST3 目录' : matches.length
            ? `${matches.length} 个插件`
            : plugins.length ? '没有匹配的插件' : scanned ? '系统目录未找到 VST3 插件' : '扫描系统目录以查找已安装插件'}
        </p>
        {#if matches.length}
          <ul class="plugin-results" aria-label="扫描结果">
            {#each matches as plugin (plugin.class_uid)}
              <li>
                <div class="plugin-result-name" title={[plugin.vendor, plugin.version, plugin.path, plugin.class_uid].join(' · ')}>{plugin.name}<small>{plugin.instrument ? '乐器' : '效果器'}</small></div>
                <button type="button" disabled={busy || (relinking?.track === track.id ? plugin.instrument !== (relinking.slot === 0) : plugin.instrument && track.instrumentUid === plugin.class_uid)}
                  onkeydown={event => { if (event.key === ' ') event.stopPropagation(); }}
                  aria-label={(relinking?.track === track.id ? '重定位 ' : plugin.instrument ? '加载 ' : '添加 ') + plugin.name} onclick={() => void usePlugin(plugin)}>
                  {relinking?.track === track.id ? '重定位' : plugin.instrument ? (track.instrumentUid === plugin.class_uid ? '已使用' : '加载') : '添加'}
                </button>
              </li>
            {/each}
          </ul>
        {/if}
      </section>
      {#if track.kind === 'midi'}<div class="plugin-slot">
        <div class="instrument-row">
          <span class="instrument-ico" aria-hidden="true"><Icon name="instrument" size={14} /></span>
          <select aria-label="乐器插件" value={track.userSfz ? 'user-sfz' : track.instrumentUid ?? track.instrument ?? builtinProfile?.id ?? ''} title={track.instrument ?? undefined} disabled={busy}
            onchange={(event) => chooseInstrument(event.currentTarget.value)}>
            {#if track.userSfz}<option value="user-sfz" disabled>{track.userSfz}</option>{/if}
            {#if track.instrumentFallback && builtinProfile}
              <option value={builtinProfile.id} disabled>{builtinProfile.name}</option>
            {/if}
            {#if instrumentProfiles.length}
              <optgroup label="内置乐器与预设">
                {#each instrumentProfiles.filter(profile => profile.source === 'builtin') as profile (profile.id)}<option value={profile.id}>{profile.name}</option>{/each}
              </optgroup>
              <optgroup label="SFZ 采样音色">
                {#each instrumentProfiles.filter(profile => profile.source === 'sfz') as profile (profile.id)}<option value={profile.id}>{profile.name}</option>{/each}
              </optgroup>
            {:else}
              <option value="">{track.builtinInstrument === 'drum_kit' ? '内置鼓组' : '内置合成器'}</option>
            {/if}
            {#if track.instrument || instrumentPlugins.length}
              <optgroup label="VST3 乐器">
                {#if track.instrument && !instrumentPlugins.some(plugin => plugin.class_uid === track.instrumentUid)}
                  <option value={track.instrumentUid ?? track.instrument}>{basename(track.instrument)}</option>
                {/if}
                {#each instrumentPlugins as plugin (plugin.class_uid)}<option value={plugin.class_uid}>{plugin.name}</option>{/each}
              </optgroup>
            {/if}
          </select>
          <button type="button" class="compact-tool" aria-label={showInstruments ? '收起音色浏览器' : '浏览音色'} aria-expanded={showInstruments}
            aria-controls={showInstruments ? 'instrument-browser' : undefined}
            use:hint={{ title: '音色库浏览器', detail: '按类别预览与试听内置采样、SFZ 音色与 VST3 乐器' }}
            onkeydown={event => { if (event.key === ' ') event.stopPropagation(); }}
            onclick={() => { showInstruments = !showInstruments; }}>
            <Icon name="library" size={14} />
          </button>
          <UserSfz {track} {busy} {onAct} compact />
        </div>
        {#if track.instrumentFallback && builtinProfile}
          <p class="browser-status" role="status">缺少{builtinProfile.name}的采样，正在使用{track.instrumentFallback.name}。</p>
        {/if}
        {#if showInstruments}
          <InstrumentBrowser {track} {onResources} {presence} profiles={instrumentProfiles} plugins={instrumentPlugins} {busy} {transport} {onAct} onPreview={onInstrumentPreview} />
        {/if}
        {#if !track.instrument && !track.userSfz && track.builtinInstrument === 'custom_drums'}
          <DrumPads {track} {busy} {onAct} />
        {/if}
        {#if !track.instrument && builtinProfile?.macros?.length}
          {#key builtinProfile.id}
            <fieldset class="instrument-macros">
              <legend>音色宏</legend>
              <div class="macro-grid">
                {#each builtinProfile.macros as macro (macro.id)}
                  <InstrumentMacroControl track={track.id} {macro} value={track.instrumentMacros[macro.id] ?? macro.default} size={34} disabled={busy || track.frozen} {onAct} />
                {/each}
              </div>
            </fieldset>
          {/key}
        {/if}
        {#if track.instrument}
          {@const info = pluginInfo.find(item => item.track === track.id && item.slot === 0)}
          {#if info?.missing || presence[track.instrument] === 'missing'}
            <button disabled={busy || track.frozen} onclick={() => void relink(0, track.instrumentUid)}>重定位乐器</button>
            <p class="plugin-warning" role="status" title={track.instrument}>乐器插件缺失 · {basename(track.instrument)}</p>
          {:else if presence[track.instrument] === 'unreadable'}
            <p class="plugin-warning" role="status" title={track.instrument}>无法读取乐器插件 · {basename(track.instrument)}</p>
          {/if}
          <div class="button-row">
            <button disabled={busy || track.frozen || info?.missing || presence[track.instrument] === 'missing'} onclick={() => onAct({kind: 'plugin_ui', track: track.id, instrument: true})}>打开乐器</button>
            <button disabled={busy || track.frozen || info?.missing || presence[track.instrument] === 'missing'} onclick={() => onAct({kind: 'get_plugin_parameters', track: track.id, instrument: true})}>查看乐器参数</button>
            <button disabled={busy} onclick={() => load(true, null)}>移除乐器</button>
          </div>
        {/if}
      </div>{/if}
      <div class="plugin-slot">
        <div class="chain-title"><h3>效果链</h3><span>{track.effects.length} FX</span></div>
        {#if track.effects.length}
          <ol class="effect-chain">
            {#each track.effects as effect, index (effect.id)}
              {@const info = pluginInfo.find(item => item.track === track.id && item.slot === effect.id)}
              {@const label = effect.type === 'vst3' ? info?.name ?? basename(effect.path) : builtinEffects[effect.effect]}
              {@const missing = effect.type === 'vst3' && (info?.missing || presence[effect.path] === 'missing')}
              {@const bypassed = isEffectBypassed(track, effect.id)}
              <li class="fx-slot" class:bypassed
                class:dragging={dragFx?.effectId === effect.id}
                class:drop-before={dropFx?.index === index && !dropFx.after && dragFx?.effectId !== effect.id}
                class:drop-after={dropFx?.index === index && dropFx.after && dragFx?.effectId !== effect.id}
                draggable={!busy}
                ondragstart={(event) => {
                  if ((event.target as HTMLElement | null)?.closest('button, input, select')) {
                    event.preventDefault();
                    return;
                  }
                  dragFx = { effectId: effect.id, index };
                  event.dataTransfer?.setData('text/plain', String(effect.id));
                }}
                ondragend={() => { dragFx = null; dropFx = null; }}
                ondragover={(event) => {
                  if (!dragFx || busy) return;
                  event.preventDefault();
                  const rect = event.currentTarget.getBoundingClientRect();
                  const after = event.clientY >= rect.top + rect.height / 2;
                  if (dropFx?.index !== index || dropFx.after !== after) {
                    dropFx = { index, after };
                  }
                }}
                ondragleave={(event) => {
                  if (!event.currentTarget.contains(event.relatedTarget as Node | null) && dropFx?.index === index) {
                    dropFx = null;
                  }
                }}
                ondrop={(event) => {
                  if (!dragFx) return;
                  event.preventDefault();
                  const rect = event.currentTarget.getBoundingClientRect();
                  dropInspectorFx(track, index, event.clientY >= rect.top + rect.height / 2);
                }}>
                <div class="fx-head">
                  <span class="fx-order mono">{String(index+1).padStart(2,'0')}</span>
                  <button type="button" class="fx-power" disabled={busy || missing} aria-label={bypassed ? '启用效果' : '旁路效果'} aria-pressed={!bypassed}
                    use:hint={{ title: bypassed ? '已旁路（点击启用）' : '点击旁路效果', detail: '就地开关当前效果器处理' }}
                    onclick={() => toggleBypass(track, effect.id)}>
                    <i class="fx-led" class:warn={missing} class:off={bypassed} aria-hidden="true"></i>
                  </button>
                  <span class="effect-name" title={`${label}（可拖拽排序）`}>{label}</span>
                  <div class="fx-btns">
                    {#if effect.type === 'vst3'}
                      <button type="button" class="fx-icon-btn" disabled={busy || track.frozen || missing} aria-label={'打开 ' + label}
                        use:hint={{ title: `打开 ${label} 界面`, detail: '弹出原生 VST3 插件窗口调节参数' }}
                        onclick={() => onAct({kind:'plugin_ui', track:track.id, instrument:false, effectId:effect.id})}>
                        <Icon name="plug" size={12} />
                      </button>
                    {/if}
                    <button type="button" class="fx-icon-btn" disabled={busy || track.frozen || missing}
                      aria-pressed={parameters?.track === track.id && parameters.effectId === effect.id}
                      aria-label={'查看 ' + label + ' 参数'}
                      use:hint={{ title: `${label} 参数`, detail: '展开或收起效果器参数列表与自动化绑定' }}
                      onclick={() => onAct({kind:'get_plugin_parameters', track:track.id, instrument:false, effectId:effect.id})}>
                      <Icon name="sliders" size={12} />
                    </button>
                    <button type="button" class="fx-icon-btn" disabled={busy || index === 0} aria-label={'上移 ' + label}
                      use:hint={{ title: '前移效果器', detail: '调整信号链处理顺序（更早处理信号）' }}
                      onclick={() => onAct({kind:'move_effect', track:track.id, effectId:effect.id, index:index - 1})}>
                      <Icon name="chevron-up" size={12} />
                    </button>
                    <button type="button" class="fx-icon-btn" disabled={busy || index === track.effects.length - 1} aria-label={'下移 ' + label}
                      use:hint={{ title: '后移效果器', detail: '调整信号链处理顺序（更晚处理信号）' }}
                      onclick={() => onAct({kind:'move_effect', track:track.id, effectId:effect.id, index:index + 1})}>
                      <Icon name="chevron-down" size={12} />
                    </button>
                    <button type="button" class="fx-icon-btn fx-del" disabled={busy} aria-label={'移除 ' + label}
                      use:hint={{ title: `移除 ${label}`, detail: '从当前轨道效果链中删除该效果器' }}
                      onclick={() => onAct({kind:'remove_effect', track:track.id, effectId:effect.id})}>
                      <Icon name="close" size={12} />
                    </button>
                  </div>
                </div>
                {#if effect.type === 'vst3' && missing}
                  <button disabled={busy || track.frozen} onclick={() => void relink(effect.id, effect.class_uid)}>重定位效果器</button>
                {:else if info}
                  <small class="fx-meta">延迟 {info.latencySamples} 帧 · 尾音 {info.tailSeconds < 0 ? '∞' : info.tailSeconds.toFixed(2) + ' 秒'}</small>
                {/if}
                <Sidechain track={track.id} {effect} {tracks} {pluginInfo} {busy} {onAct} />
                {#if effect.type === 'vst3' && (missing || presence[effect.path] === 'unreadable')}
                  <p class="plugin-warning" role="status" title={effect.path}>{missing ? '效果插件缺失' : '无法读取效果插件'}</p>
                {/if}
              </li>
            {/each}
          </ol>
        {/if}
        <div class="fx-add-row">
          <select aria-label="添加效果" bind:value={effectChoice} disabled={busy}>
            <option value="">添加效果器…</option>
            {#each Object.entries(builtinEffects) as [effect, label] (effect)}<option value={effect}>{label}</option>{/each}
            {#each plugins.filter(plugin => !plugin.instrument) as plugin (plugin.class_uid)}<option value={plugin.class_uid}>{plugin.name}</option>{/each}
          </select>
          <button type="button" class="compact-tool" aria-label="添加" disabled={busy || !effectChoice}
            use:hint={{ title: '添加效果器到轨道', detail: '将所选内置效果或 VST3 插件插入当前轨道效果链末端' }}
            onclick={async () => {
              const choice = effectChoice;
              const plugin = plugins.find(item => item.class_uid === choice);
              const source: EffectSource = Object.hasOwn(builtinEffects, choice)
                ? { type: 'builtin', effect: choice as BuiltinEffect } : { type: 'vst3', path: plugin!.path, class_uid: choice };
              if (await onAct({ kind: 'add_effect', track: track.id, ...source })) effectChoice = '';
            }}>
            <Icon name="plus" size={14} />
          </button>
        </div>
      </div>
      {#each pluginInfo.filter(entry => entry.track === track.id && !entry.missing && entry.unavailableParameters.length) as entry (entry.slot)}
        <p role="status" class="plugin-warning">{entry.name} 未绑定的参数 ID · {entry.unavailableParameters.join('、')}</p>
      {/each}
      <details>
        <summary>手动加载插件</summary>
        <input aria-label="插件路径" bind:value={pluginPath} spellcheck="false" placeholder="输入 .vst3 完整路径" />
        <div class="button-row">
          <button disabled={busy} onclick={() => void choosePlugin()}>选择插件文件</button>
          <button disabled={busy || !cleanPath(pluginPath)} onclick={() => void scan(false, cleanPath(pluginPath))}>列出文件中的插件</button>
          {#if track.kind === 'midi'}<button disabled={busy || !cleanPath(pluginPath)} onclick={() => load(true, cleanPath(pluginPath))}>加载乐器</button>{/if}
          <button disabled={busy || !cleanPath(pluginPath)} onclick={() => onAct({kind: 'add_effect', track: track.id, type: 'vst3', path: cleanPath(pluginPath)})}>添加 VST3 效果</button>
        </div>
        {#if pickError}<p class="error-text" role="alert">{pickError}</p>{/if}
      </details>
      {#if !track.frozen && parameters?.track === track.id}
        {#key parameters.effectId}
          <PluginAutomation {track} {parameters} {tick} {timeline} {busy} {onAct} />
        {/key}
      {/if}
    </div>
  {:else}
    <p class="empty-inspector">请选择轨道查看混音和插件。</p>
  {/if}
</section>

<style>
  .inspector { display: grid; grid-template-columns: minmax(0, 1fr); gap: 8px; padding: 12px; }
  .inspection-group, .plugin-slot { display: grid; grid-template-columns: minmax(0, 1fr); gap: 8px; min-width: 0; margin: 0; padding-block: 8px; border-top: 1px solid var(--line); }
  h2 { display: flex; gap: 6px; align-items: center; }
  h2 i { height: 15px; width: 4px; border-radius: 2px; background: var(--track-accent, var(--focus)); }
  label, .empty-inspector { color: var(--subtle); }
  .gain-line, .button-row, .plugin-slot label { display: flex; align-items: center; gap: 6px; min-width: 0; }
  .button-row { flex-wrap: wrap; }
  .compact-tool { display: inline-flex; align-items: center; justify-content: center; min-width: 28px; min-height: 26px; padding-inline: 6px; }
  .role-field { display: grid; gap: 3px; min-width: 0; }
  .role-field .field-caption { font-size: 11px; color: var(--subtle); }
  .role-field select { width: 100%; min-width: 0; }
  .fx-add-row { display: flex; align-items: center; gap: 6px; min-width: 0; }
  .fx-add-row select { flex: 1 1 0; min-width: 0; }
  .instrument-row { display: flex; align-items: center; gap: 5px; min-width: 0; }
  .instrument-ico { display: inline-flex; color: var(--subtle); flex: 0 0 auto; }
  .instrument-row select { min-width: 0; flex: 1; }
  .instrument-macros { display: grid; min-width: 0; gap: 8px; margin: 2px 0 0; padding: 8px; border: 1px solid var(--line-soft); border-radius: 8px; background: var(--canvas); }
  .instrument-macros legend { padding-inline: 4px; color: var(--subtle); font-size: 11px; font-weight: 600; }
  .macro-grid { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 8px 4px; }
  .inspector .section-heading h2 { font-size:15px; overflow-wrap:anywhere; }
  .number { color:var(--track-accent); font-size:12px; }
  .chain-title { display:flex; align-items:center; justify-content:space-between; }
  .chain-title span,.fx-order { color:var(--subtle); font-size:11.5px; }
  .chain-title h3,.inspection-group h3 { font-size:13.5px; font-weight:600; }
  .effect-chain { display: grid; gap: 1px; margin: 0; padding: 0; list-style: none; }
  .fx-slot { display: grid; gap: 4px; padding:7px 4px; border-block-end:1px solid var(--line); background:var(--canvas); }
  .fx-slot.bypassed { opacity: 0.62; border-style: dashed; }
  .fx-slot.bypassed .effect-name { text-decoration: line-through; color: var(--subtle); }
  .fx-slot.dragging { opacity: 0.45; }
  .fx-slot.drop-before { box-shadow: 0 -2px 0 var(--focus); }
  .fx-slot.drop-after { box-shadow: 0 2px 0 var(--focus); }
  .fx-head { display: flex; align-items: center; gap: 5px; min-width: 0; cursor: grab; }
  .fx-slot:focus-within,.fx-slot:hover { background:var(--surface-hover); }
  .fx-head:active { cursor: grabbing; }
  .fx-power { flex: 0 0 auto; width: 24px; height: 24px; min-height: 0; padding: 0; border: 0; background: transparent; display: grid; place-items: center; }
  .fx-power:hover:enabled { background: var(--surface-hover); border-color: transparent; }
  .fx-led { width: 8px; height: 8px; border-radius: 50%; flex: 0 0 auto; background: var(--success);  }
  .fx-led.warn { background: var(--danger); box-shadow: none; }
  .fx-led.off { background: transparent; border: 1.5px solid var(--subtle); box-shadow: none; opacity: 0.65; }
  .effect-name { flex: 1 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 12.5px; font-weight: 500; }
  .fx-btns { display: inline-flex; align-items: center; gap: 2px; flex: 0 0 auto; }
  .fx-icon-btn { display: inline-flex; align-items: center; justify-content: center; min-width: 22px; min-height: 22px; padding: 2px; border-color: transparent; background: transparent; color: var(--subtle); border-radius: 4px; }
  .fx-icon-btn:hover:enabled { color: var(--ink); background: var(--surface-hover); border-color: transparent; }
  .fx-icon-btn[aria-pressed="true"] { color: var(--brand-text); background: var(--selection); border-color: var(--selection-line); }
  .fx-icon-btn.fx-del:hover:enabled { color: var(--danger); background: color-mix(in srgb, var(--danger) 12%, transparent); }
  .fx-meta { color: var(--subtle); font-size: 11px; }
  .gain-line output { min-width: 43px; text-align: right; }
  select, input { min-width: 0; flex: 1; }
  details > input { width: 100%; margin-block: 5px; }
  summary { cursor: pointer; }
  .plugin-browser:not([hidden]) { display: grid; gap: 7px; }
  .browser-tools { display: grid; grid-template-columns: minmax(0, 1fr) auto; gap: 6px; }
  .browser-tools select { grid-column: 1 / -1; }
  .browser-status { color: var(--subtle); }
  .browser-status, .plugin-warning { margin: 0; font-size: 12px; }
  .plugin-warning { color: var(--danger); overflow-wrap: anywhere; }
  .plugin-results { display: grid; max-height: 188px; overflow-y: auto; margin: 0; padding: 0; list-style: none; border-block: 1px solid var(--line); }
  .plugin-results li { display: flex; align-items: center; justify-content: space-between; gap: 8px; padding: 5px 3px; }
  .plugin-results li + li { border-top: 1px solid var(--line-soft); }
  .plugin-result-name { min-width: 0; overflow-wrap: anywhere; }
  .plugin-result-name small { display: block; color: var(--subtle); }
  .plugin-results button { flex-shrink: 0; }
</style>
