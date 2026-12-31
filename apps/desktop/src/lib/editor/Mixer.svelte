<script lang="ts">
  import {effectBypass, switchEffect} from '../studio';
  import { onDestroy, tick } from 'svelte';
  import { slide } from 'svelte/transition';
  import { motionDuration } from '../preferences';
  import TrackMix from './TrackMix.svelte';
  import EffectParameter from './EffectParameter.svelte';
  import TrackRouting from './TrackRouting.svelte';
  import Sidechain from './Sidechain.svelte';
  import { trackAccent, createThrottledPreview, studio, builtinEffects, type BuiltinEffect, type Mix, type Snapshot, type StudioAction, type Track, type TrackEffect, type Transport } from '../studio';
  import Icon from '../ui/Icon.svelte';
  import PeakMeter from './PeakMeter.svelte';
  import { hint } from '../ui/hint.svelte';
  import type { SendTap, ReturnChain } from '../studio';

  let { source, originalGains, faderLinks, bank = $bindable({density:'normal',first:null,offset:0,track:null}), tracks, trackId, transport, masterEffects, masterMixAutomation = [], masterDb, parameters, plugins, pluginInfo, peaks, busy, onAct, onMixPreview, onInspect, onSelect }: {
    faderLinks:number[][];
    bank?: {density:'compact'|'normal'|'expanded'; first:number|null; offset:number; track:number|null};
    source: import('svelte').Snippet;
    originalGains: Map<number,number> | null;
    tracks: Track[];
    trackId: number | null;
    transport: Transport;
    masterEffects: TrackEffect[];
    masterMixAutomation?: Track['mixAutomation'];
    masterDb: number;
    parameters: Snapshot['pluginParameters'];
    plugins: Snapshot['plugins'];
    pluginInfo: Snapshot['pluginInfo'];
    peaks?: Record<number, number>;
    busy: boolean;
    onAct: (action: StudioAction) => Promise<boolean>;
    onMixPreview: (track: number, mix: Mix) => void;
    onInspect: (track: Track, target?: 'routing' | 'effects') => void;
    onSelect?: (trackId: number) => void;
  } = $props();

  let dragFx = $state<{ trackId: number; effect: TrackEffect; index: number } | null>(null);
  let dropTrackId = $state<number | null>(null);
  let dropSlot = $state<{ trackId: number; index: number; after: boolean } | null>(null);
  const trackPeak = (track: Track) => peaks ? (peaks[track.id] ?? 0) : track.peak;

  function dropFxOnTrack(targetTrackId: number, slotIndex?: number, after = false) {
    const source = dragFx;
    dragFx = null;
    dropTrackId = null;
    dropSlot = null;
    if (!source || busy) return;
    if (source.trackId === targetTrackId) {
      if (slotIndex !== undefined) {
        const rawInsert = after ? slotIndex + 1 : slotIndex;
        const targetIndex = source.index < rawInsert ? rawInsert - 1 : rawInsert;
        if (targetIndex !== source.index) {
          void onAct({ kind: 'move_effect', track: targetTrackId, effectId: source.effect.id, index: targetIndex });
        }
      }
      return;
    }
    const { effect } = source;
    if (effect.type === 'builtin') {
      void onAct({ kind: 'add_effect', track: targetTrackId, type: 'builtin', effect: effect.effect });
    } else {
      void onAct({ kind: 'add_effect', track: targetTrackId, type: 'vst3', path: effect.path, class_uid: effect.class_uid });
    }
  }

  let channels = $state<HTMLDivElement>();
  const density = $derived(bank.density);
  let viewportWidth = $state(0);
  // 首条通道负责对齐主推子。保留全部轨头和宽度，下一帧补齐远处的推子与路由。
  const firstChannel = $derived.by(() => {
    const anchor = bank.track === trackId ? tracks.findIndex(t => t.id === bank.first) : -1;
    return anchor >= 0 ? anchor : tracks.findIndex(t => t.id === trackId);
  });
  let allStrips = $state(false);
  $effect(() => {
    if (allStrips || tracks.length <= 32) return;
    const frame = requestAnimationFrame(() => { allStrips = true; });
    return () => cancelAnimationFrame(frame);
  });
  const column = $derived(density === 'compact'
    ? Math.min(92, Math.max(62, Math.floor(viewportWidth / Math.min(16, Math.max(1, tracks.length)))))
    : density === 'normal' ? viewportWidth >= 308 && tracks.length * 154 > viewportWidth
      ? viewportWidth / Math.floor(viewportWidth / 154) : 154 : 204);
  let expanded = $state<number[]>([]);
  const active = $derived(tracks.find(item => item.id === trackId) ?? tracks[0]);
  let tools: HTMLDialogElement;
  let linked = $state<number[]>([]);
  let trim = $state(-1);
  let serial = $state<BuiltinEffect[]>([]);
  let returns = $state<ReturnChain[]>([]);
  const occupied = $derived(new Set(faderLinks.flat()));
  const existing = $derived(faderLinks.find(g => g.length === linked.length && g.every(id=>linked.includes(id))));
  async function link(enabled:boolean){
    if(await onAct({kind:'link_faders',tracks:[...linked],enabled})) tools.close();
  }
  let busName = $state('并行效果');
  let tap = $state<SendTap>('post_fader');
  let sendDb = $state(-12);
  let chain = $state<BuiltinEffect[]>(['compressor']);
  let ccOpen = $state(false);
  let ccSource = $state('');
  let ccTarget = $state<'volume'|'pan'|'mute'|number>('pan');
  let low = $state(0), high = $state(100);
  const ccSources = $derived(!ccOpen ? [] : tracks.flatMap(t => t.clips.flatMap(c =>
    [...new Set(c.midiControls?.map(e => e.controller))].filter(id => id.startsWith('cc')).map(id => ({
      key:c.id + '-' + id, clip:c.id, cc:Number(id.slice(2)), name:(t.name || '#' + t.id) + ' · #' + c.id + ' · ' + id.toUpperCase(),
    })))));
  const selectedCc = $derived(ccSources.find(item => item.key === ccSource));
  const trimBlocked = $derived(tracks.some(t => linked.includes(t.id) && (t.mix.db + trim < -60 || t.mix.db + trim > 6
    || t.mixAutomation.some(l => l.target.kind === 'volume'))));
  async function applyMixer(edit: Extract<StudioAction,{kind:'mixer_edit'}>['edit']) {
    if (await onAct({kind:'mixer_edit',edit})) tools.close();
  }
  const roomForDetails = $derived(viewportWidth - tracks.length * column >= 364);
  const buses = $derived(new Map(tracks.filter(t => t.kind === 'bus').map(t => [t.id, t.name || 'Bus ' + t.id])));
  const sendFill = (db: number) => `${Math.min(100, Math.max(0, ((db + 60) / 66) * 100)).toFixed(0)}%`;
  const formatPan = (pan: number) => {
    const rounded = Math.round(pan);
    return rounded === 0 ? 'C' : rounded < 0 ? `L${Math.abs(rounded)}` : `R${rounded}`;
  };
  function effectLabel(track: Track, effect: TrackEffect) {
    return effect.type === 'builtin' ? builtinEffects[effect.effect]
      : pluginInfo.find(item => item.track === track.id && item.slot === effect.id)?.name ?? effect.path.split(/[\\/]/).at(-1);
  }
  let showMasterChain = $state(false);
  let effectChoice = $state('limiter');
  let relinking = $state<number | null>(null);
  let scanMessage = $state('');
  let search = $state('');
  const vstEffects = $derived(plugins.filter(plugin => !plugin.instrument));
  const chosen = $derived(vstEffects.find(plugin => plugin.class_uid === effectChoice));
  const searchText = $derived(search.trim().toLocaleLowerCase());

  async function addEffect() {
    if (chosen) {
      const source = { path: chosen.path, class_uid: chosen.class_uid };
      const ok = await onAct(relinking == null
        ? { kind: 'add_effect', track: 0, type: 'vst3', ...source }
        : { kind: 'relink_plugin', track: 0, slot: relinking, ...source });
      if (ok) {
        relinking = null;
        scanMessage = '';
      }
    } else if (relinking == null && Object.hasOwn(builtinEffects, effectChoice)) {
      await onAct({ kind: 'add_effect', track: 0, type: 'builtin', effect: effectChoice as BuiltinEffect });
    }
  }

  async function chooseEffect(slot: number | null = null, uid?: string) {
    scanMessage = '';
    try {
      const path = await studio.chooseVst3();
      if (!path) return;
      if (slot != null && uid) {
        await onAct({ kind: 'relink_plugin', track: 0, slot, path, class_uid: uid });
        return;
      }
      if (!await onAct({ kind: 'scan_plugins', path })) return;
      await tick();
      if (!vstEffects.length) {
        scanMessage = '所选文件未提供可用的 VST3 效果器';
        return;
      }
      relinking = slot;
      effectChoice = vstEffects[0].class_uid;
      if (vstEffects.length === 1) await addEffect();
      else scanMessage = '请选择要使用的插件类';
    } catch (error) {
      scanMessage = String(error);
    }
  }
  let masterPreview = $state<number | null>(null);
  let masterCancelled = false;
  const masterPreviewer = createThrottledPreview<number | null>(
    db => studio.previewMaster(db),
    32,
  );
  const shownMaster = $derived(masterPreview ?? masterDb);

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

  onDestroy(() => {
    if (masterPreview !== null && transport.deviceReady) masterPreviewer.immediate(null);
    else masterPreviewer.clear();
  });
  const masterFill = $derived(`${Math.min(100, Math.max(0, ((shownMaster + 60) / 66) * 100)).toFixed(1)}%`);
  const masterParameters = $derived(parameters?.track === 0 ? parameters : null);
  const visibleParameters = $derived(masterParameters?.items.filter(item => !searchText || item.name.toLocaleLowerCase().includes(searchText) || String(item.index).includes(searchText)) ?? []);
  // 静音门限：低于 -90 dBFS 或 -70 LUFS 统一显示 −∞，避免显示极小底噪浮点值
  const level = (peak: number) => peak > 0.0000316 ? (20 * Math.log10(peak)).toFixed(1) : '−∞';
  const formatLufs = (lufs: number | null) => lufs != null && Number.isFinite(lufs) && lufs > -70 ? lufs.toFixed(1) : '−∞';
  function rememberBank() {
    if (!channels || !viewportWidth) return;
    const index = Math.floor(channels.scrollLeft / column);
    bank.first = tracks[index]?.id ?? null;
    bank.offset = (channels.scrollLeft % column) / column;
    bank.track = trackId;
  }
  let lastTrack: number | null | undefined;
  $effect(() => {
    const row = channels, width = column, selected = trackId;
    if (!row || !viewportWidth) return;
    // 通道宽度写入样式之前恢复位置，会被旧的滚动范围截断。
    void tick().then(() => {
      if (row !== channels || width !== column || selected !== trackId) return;
      const anchor = tracks.findIndex(t => t.id === bank.first);
      if (anchor >= 0 && (lastTrack ?? bank.track) === selected) {
        row.scrollLeft = Math.round((anchor + bank.offset) * width);
      } else {
        row.querySelector(`[data-mixer-track="${selected}"]`)?.scrollIntoView({ block:'nearest', inline:'nearest' });
      }
      lastTrack = selected;
    });
  });

  // 由首条通道的实际推子位置对齐主输出，避免按标题和效果行数猜高度。
  function alignMaster(body: HTMLElement) {
    const observer = new ResizeObserver(() => {
      const rack = body.querySelector<HTMLElement>('.master-fader-rack');
      const fader = body.querySelector('.strip-fader-area');
      const master = body.querySelector('.master-fader-col');
      if (!rack || !master) return;
      const gap = fader ? fader.getBoundingClientRect().top - master.getBoundingClientRect().top
        + parseFloat(getComputedStyle(rack).marginTop) : 0;
      rack.style.marginTop = Math.max(0, Math.round(gap)) + 'px';
    });
    observer.observe(body);
    const refresh = () => {
      observer.disconnect();
      observer.observe(body);
      body.querySelectorAll('.channel:first-child > div,.master-head,.master-meters > div').forEach(el=>observer.observe(el));
    };
    const changes = new MutationObserver(events => {
      if (events.some(e=>e.target instanceof HTMLElement && e.target.matches('.channels,.master-layout,.master-meters'))) refresh();
    });
    changes.observe(body,{childList:true,subtree:true});
    refresh();
    return {destroy(){ observer.disconnect(); changes.disconnect(); }};
  }
</script>

<main class="mixer panel" data-density={density} style:--channel-width={column + 'px'} aria-labelledby="mixer-heading">
  <header class="section-heading">
    <h1 id="mixer-heading">调音台</h1>
    {@render source()}
    <div class="track-actions">
      <button type="button" disabled={!active || busy} aria-haspopup="dialog"
        use:hint={{title:'调音台联动',detail:'多轨增益、并行效果链与 MIDI 控制器映射'}}
        onclick={() => {linked = active ? [...(faderLinks.find(g => g.includes(active.id)) ?? [active.id])] : []; ccTarget = 'pan'; ccSource = ''; ccOpen = false; tools.showModal();}}>联动</button>
      <div class="seg-group" role="group" aria-label="通道宽度">
        <button type="button" aria-pressed={density === 'compact'} onclick={() => bank.density = 'compact'}>紧凑</button>
        <button type="button" aria-pressed={density === 'normal'} onclick={() => bank.density = 'normal'}>标准</button>
        <button type="button" aria-pressed={density === 'expanded'} onclick={() => bank.density = 'expanded'}>扩展</button>
      </div>
      <button type="button" class="mixer-add-btn" disabled={busy} aria-label="添加 MIDI 轨"
        use:hint={{ title: '添加 MIDI 轨道', detail: '新建 MIDI 乐器轨并加入调音台' }}
        onclick={() => onAct({ kind: 'add_track' })}>
        <Icon name="midi" size={14} /><Icon name="plus" size={11} />
      </button>
      <button type="button" class="mixer-add-btn" disabled={busy} aria-label="添加音频轨"
        use:hint={{title:'新建音频轨',detail:'添加用于录音或波形素材的音频通道'}} onclick={() => onAct({kind:'add_audio_track'})}>
        <Icon name="audio" size={14}/><Icon name="plus" size={11}/>
      </button>
      <button type="button" class="mixer-add-btn" disabled={busy} aria-label="添加 Bus"
        use:hint={{ title: '添加 Bus 总线', detail: '新建编组总线轨，汇聚多条通道做统一混音与公共效果' }}
        onclick={() => onAct({ kind: 'add_bus' })}>
        <Icon name="bus" size={14} /><Icon name="plus" size={11} />
      </button>
    </div>
  </header>
  <div class="mixer-body" use:alignMaster class:editing-master={showMasterChain}>
    <div class="channels" onscroll={rememberBank} aria-label="混音通道" bind:this={channels} bind:clientWidth={viewportWidth}>
      {#each tracks as track, index (track.id)}
        {@const name = track.name || (track.kind === 'bus' ? 'Bus ' : track.kind === 'audio' ? '音频轨 ' : 'MIDI 轨 ') + (index + 1)}
        {@const rackOpen = density === 'expanded' || (density === 'normal' && expanded.includes(track.id))}
        <section class="channel" class:bus={track.kind === 'bus'} class:selected={track.id === trackId}
          class:drop-target={dropTrackId === track.id && dragFx?.trackId !== track.id}
          aria-label={name} data-mixer-track={track.id} data-track-color={index % 6}
          style:--track-accent={trackAccent(track.color)}
          onpointerdown={(event) => {
            if (event.button === 0 && !(event.target as HTMLElement | null)?.closest('button, input, select, a, [role="slider"]')) {
              onSelect?.(track.id);
            }
          }}
          ondragover={(event) => { if (dragFx && !busy) { event.preventDefault(); dropTrackId = track.id; } }}
          ondragleave={(event) => {
            if (!event.currentTarget.contains(event.relatedTarget as Node | null)) {
              if (dropTrackId === track.id) dropTrackId = null;
              if (dropSlot?.trackId === track.id) dropSlot = null;
            }
          }}
          ondrop={(event) => { if (dragFx) { event.preventDefault(); dropFxOnTrack(track.id); } }}>
          <div class="channel-accent-bar" aria-hidden="true"></div>
          <div class="channel-heading">
            <button type="button" class="channel-select-btn" aria-label={name} use:hint={{title:name, detail:'选择通道并查看混音状态'}} aria-pressed={track.id === trackId}
              onclick={() => onSelect?.(track.id)}>
              <span class="channel-no mono">{String(index+1).padStart(2,'0')}</span>
              <span class="channel-name">{#if occupied.has(track.id)}<span title="推子已联动">↔ </span>{/if}{name}</span>
              <span class="kind-tag mono">{track.kind === 'bus' ? 'BUS' : track.kind === 'audio' ? 'AUD' : 'MID'}</span>
            </button>
          </div>
          <div class="rack">
            <div class="rack-head">
              <button type="button" class="effects" class:unassigned={!track.effects.length} aria-label={name + ' 效果链'}
                use:hint={{ title: name + ' · 效果链', detail: '在右侧检查器打开该通道的音色与插入效果链' }}
                onclick={() => onInspect(track, 'effects')}>
                <Icon name="sliders" size={12} />
                <span>FX{track.effects.length ? ' · ' + track.effects.length : ''}</span>
              </button>
              {#if density === 'normal'}
                <button type="button" class="rack-toggle" aria-expanded={rackOpen} aria-label={name + ' 效果与发送'}
                  onclick={() => expanded = rackOpen ? expanded.filter(id => id !== track.id) : [...expanded, track.id]}>
                  <Icon name={rackOpen ? 'chevron-up' : 'chevron-down'} size={12} />
                </button>
              {/if}
            </div>
            {#if rackOpen || density === 'normal'}
              <div class="rack-list" class:compact-rack={!rackOpen}>
                {#each track.effects as effect, slotIndex (effect.id)}
                  {@const info = pluginInfo.find(item => item.track === track.id && item.slot === effect.id)}
                  {@const missing = effect.type === 'vst3' && !!info?.missing}
                  {@const {bypassed, automated} = effectBypass(track.mixAutomation, effect.id, transport.tick)}
                  <div class="slot-wrap" role="group" class:bypassed
                    class:drop-before={dropSlot?.trackId === track.id && dropSlot.index === slotIndex && !dropSlot.after && dragFx?.trackId === track.id && dragFx.effect.id !== effect.id}
                    class:drop-after={dropSlot?.trackId === track.id && dropSlot.index === slotIndex && dropSlot.after && dragFx?.trackId === track.id && dragFx.effect.id !== effect.id}
                    draggable={!busy}
                    ondragstart={(event) => { dragFx = { trackId: track.id, effect, index: slotIndex }; event.dataTransfer?.setData('text/plain', String(effect.id)); }}
                    ondragend={() => { dragFx = null; dropTrackId = null; dropSlot = null; }}
                    ondragover={(event) => {
                      if (!dragFx || busy) return;
                      event.preventDefault();
                      dropTrackId = track.id;
                      if (dragFx.trackId === track.id) {
                        const rect = event.currentTarget.getBoundingClientRect();
                        const after = event.clientY >= rect.top + rect.height / 2;
                        if (dropSlot?.trackId !== track.id || dropSlot.index !== slotIndex || dropSlot.after !== after) {
                          dropSlot = { trackId: track.id, index: slotIndex, after };
                        }
                      } else if (dropSlot) {
                        dropSlot = null;
                      }
                    }}
                    ondrop={(event) => {
                      if (!dragFx) return;
                      event.preventDefault();
                      event.stopPropagation();
                      const rect = event.currentTarget.getBoundingClientRect();
                      dropFxOnTrack(track.id, slotIndex, event.clientY >= rect.top + rect.height / 2);
                    }}>
                    <button type="button" class="slot-power" disabled={automated || busy || missing} aria-label={automated ? '旁路由自动化控制' : bypassed ? '启用效果' : '旁路效果'}
                      aria-pressed={!bypassed}
                      use:hint={{ title: automated ? '旁路由自动化控制' : bypassed ? '已旁路（点击启用）' : '点击旁路效果', detail: '就地开关效果器处理，支持拖拽排序或拖到其他轨道复制' }}
                      onclick={() => void onAct(switchEffect(track.id, effect.id, bypassed))}>
                      <i class="slot-led" class:warn={missing} class:off={bypassed} aria-hidden="true"></i>
                    </button>
                    <button class="slot" type="button" title={`${effectLabel(track, effect)}（可拖拽排序或跨轨复制）`} onclick={() => onInspect(track, 'effects')}>
                      <span>{effectLabel(track, effect)}</span>
                    </button>
                  </div>
                {:else}
                  <button type="button" class="slot slot-empty" onclick={() => onInspect(track, 'effects')}>+ 添加效果</button>
                {/each}
                {#each track.sends as send (send.bus)}
                  <button type="button" class="send-pill" style:--send-fill={sendFill(send.db)}
                    title={`${buses.get(send.bus) ?? 'Bus'} · ${send.db} dB`} onclick={() => onInspect(track, 'routing')}>
                    <span class="send-target">↗ {buses.get(send.bus)}</span>
                    <span class="mono">{send.db} dB</span>
                  </button>
                {/each}
              </div>
            {/if}
          </div>
          {#if tracks.length <= 32 || allStrips || !index || track.id === trackId || Math.abs(index - firstChannel) <= 24}
            <TrackMix referenceDb={originalGains?.get(track.id)} {track} compact={density === 'compact'} peak={trackPeak(track)} {busy} {onAct} {onMixPreview} strip />
            {#if density==='compact'}
              <button type="button" class="mini-route" aria-label={name + ' 输出与发送'} use:hint={{title:name,detail:'在检查器查看输出与发送'}}
                onclick={()=>onInspect(track, 'routing')}><Icon name="bus" size={13}/>{#if track.sends.length}{track.sends.length}{/if}</button>
            {:else}
              <TrackRouting {track} {tracks} {busy} {onAct} strip showSends={rackOpen} />
            {/if}
          {/if}
        </section>
      {:else}
        <p class="empty">添加 MIDI 轨或 Bus 后即可开始混音。</p>
      {/each}
      {#if density!=='compact' && roomForDetails}
      <div class="channel-add-slot" aria-label="快速新建通道">
        <span class="add-slot-title">新建通道</span>
        <button type="button" disabled={busy} aria-label="快速添加 MIDI 轨"
          use:hint={{ title: '新建 MIDI 轨', detail: '添加带软音源的 MIDI 乐器通道' }}
          onclick={() => onAct({ kind: 'add_track' })}>
          <Icon name="midi" size={14} /><span>MIDI</span>
        </button>
        <button type="button" disabled={busy} aria-label="快速添加音频轨"
          use:hint={{ title: '新建音频轨', detail: '添加用于录音或波形素材的音频通道' }}
          onclick={() => onAct({ kind: 'add_audio_track' })}>
          <Icon name="audio" size={14} /><span>音频</span>
        </button>
        <button type="button" disabled={busy} aria-label="快速添加 Bus"
          use:hint={{ title: '新建 Bus 总线', detail: '添加多轨编组混音与公共效果总线' }}
          onclick={() => onAct({ kind: 'add_bus' })}>
          <Icon name="bus" size={14} /><span>Bus</span>
        </button>
      </div>
      {/if}
      {#if active && roomForDetails}
        {@const activeIndex = tracks.findIndex(item => item.id === active.id)}
        <aside class="signal" aria-label="选中通道信号链" data-track-color={Math.max(0, activeIndex) % 6}
          style:--track-accent={trackAccent(active.color)}>
          <div class="signal-head">
            <div class="signal-title">
              <i class="signal-dot" aria-hidden="true"></i>
              <h2 title={active.name || '轨道 ' + active.id}>{active.name || '轨道 ' + active.id}</h2>
              <span class="kind-tag mono">{active.kind === 'bus' ? 'BUS' : active.kind === 'audio' ? 'AUD' : 'MID'}</span>
            </div>
            <button type="button" class="plain signal-open" onclick={() => onInspect(active)}>检查器</button>
          </div>
          <div class="signal-metrics mono">
            <span>{active.mix.db} dB</span>
            <span>声像 {formatPan(active.mix.pan)}</span>
            {#if active.mix.muted}<span class="pill-warn">M</span>{/if}
            {#if active.mix.solo}<span class="pill-active">S</span>{/if}
            {#if active.frozen}<span class="pill-active">已冻结</span>{/if}
          </div>
          <div class="chain">
            <div class="chain-row">
              <small>输入音源</small>
              <strong>{active.instrumentProfile?.name ?? active.instrument?.split(/[\\/]/).at(-1) ?? (active.kind === 'bus' ? 'Bus 编组' : active.kind === 'midi' ? 'MIDI' : '音频输入')}</strong>
            </div>
            <div class="chain-block">
              <div class="chain-block-head">
                <small>插入效果</small>
                <span class="mono">{active.effects.length}</span>
              </div>
              {#each active.effects as fx, slotIndex (fx.id)}
                {@const {bypassed, automated} = effectBypass(active.mixAutomation, fx.id, transport.tick)}
                <div class="slot-wrap" role="group" class:bypassed>
                  <button type="button" class="slot-power" disabled={automated || busy} aria-label={automated ? '旁路由自动化控制' : bypassed ? '启用效果' : '旁路效果'}
                    aria-pressed={!bypassed} onclick={() => void onAct(switchEffect(active.id, fx.id, bypassed))}>
                    <i class="slot-led" class:off={bypassed} aria-hidden="true"></i>
                  </button>
                  <button class="slot" type="button" onclick={() => onInspect(active, 'effects')}>
                    <span class="mono slot-idx">{slotIndex + 1}</span>
                    <span>{effectLabel(active, fx)}</span>
                  </button>
                </div>
              {:else}
                <button type="button" class="slot slot-empty" onclick={() => onInspect(active, 'effects')}>+ 添加效果</button>
              {/each}
            </div>
          </div>
          <TrackRouting track={active} {tracks} {busy} {onAct} />
        </aside>
      {/if}
    </div>
    <section class="master" class:expanded={showMasterChain} aria-labelledby="master-heading">
      <div class="master-head">
        <h2 id="master-heading">主输出</h2>
        <button type="button" class="effects" aria-label={`效果链${masterEffects.length ? ' · ' + masterEffects.length : ''}`}
          aria-expanded={showMasterChain}
          use:hint={{ title: '主输出效果链', detail: '展开或收起主输出限制器、均衡与母带效果链' }}
          onclick={() => showMasterChain = !showMasterChain}>
          <Icon name="sliders" size={12} />
          <span>效果链{masterEffects.length ? ' · ' + masterEffects.length : ''}</span>
        </button>
      </div>
      <div class="master-layout">
        {#if showMasterChain}
          <div class="master-effects" aria-label="主输出效果链" transition:slide={{ duration: motionDuration(160) }}>
          <ol>
            {#each masterEffects as effect, index (effect.id)}
              {@const info = pluginInfo.find(item => item.track === 0 && item.slot === effect.id)}
              {@const missing = effect.type === 'vst3' && !!info?.missing}
              {@const name = effect.type === 'builtin' ? builtinEffects[effect.effect] : info?.name ?? effect.path.split(/[\\/]/).at(-1)}
              <li class="master-fx-slot">
                <div class="master-fx-head">
                  <i class="fx-led" class:warn={missing} aria-hidden="true"></i>
                  <span class="fx-title" title={effect.type === 'vst3' ? effect.path : name}>{name}</span>
                  <div class="fx-btns">
                    {#if effect.type === 'vst3'}
                      <button type="button" class="fx-icon-btn" disabled={busy || missing} aria-label={'打开 ' + name}
                        use:hint={{ title: `打开 ${name} 界面`, detail: '打开原生 VST3 效果器窗口' }}
                        onclick={() => onAct({ kind: 'plugin_ui', track: 0, instrument: false, effectId: effect.id })}>
                        <Icon name="plug" size={12} />
                      </button>
                    {/if}
                    <button type="button" class="fx-icon-btn" disabled={busy || missing} aria-label={'查看 ' + name + ' 参数'}
                      aria-pressed={masterParameters?.effectId === effect.id}
                      use:hint={{ title: `${name} 参数`, detail: '在主链下方展开或收起效果参数滑块' }}
                      onclick={() => { search = ''; void onAct({ kind: 'get_plugin_parameters', track: 0, instrument: false, effectId: effect.id }); }}>
                      <Icon name="sliders" size={12} />
                    </button>
                    <button type="button" class="fx-icon-btn" disabled={busy || index === 0} aria-label={'上移 ' + name}
                      use:hint={{ title: '前移效果器', detail: '调整主输出信号链顺序' }}
                      onclick={() => onAct({ kind: 'move_effect', track: 0, effectId: effect.id, index: index - 1 })}>
                      <Icon name="chevron-up" size={12} />
                    </button>
                    <button type="button" class="fx-icon-btn" disabled={busy || index === masterEffects.length - 1} aria-label={'下移 ' + name}
                      use:hint={{ title: '后移效果器', detail: '调整主输出信号链顺序' }}
                      onclick={() => onAct({ kind: 'move_effect', track: 0, effectId: effect.id, index: index + 1 })}>
                      <Icon name="chevron-down" size={12} />
                    </button>
                    <button type="button" class="fx-icon-btn fx-del" disabled={busy} aria-label={'移除 ' + name}
                      use:hint={{ title: `移除 ${name}`, detail: '从主输出效果链中移除该效果器' }}
                      onclick={() => onAct({ kind: 'remove_effect', track: 0, effectId: effect.id })}>
                      <Icon name="close" size={12} />
                    </button>
                  </div>
                </div>
                {#if effect.type === 'vst3'}
                  {#if missing}
                    <span class="error-text" role="status">插件缺失</span>
                    <button disabled={busy} onclick={() => chooseEffect(effect.id, effect.class_uid)}>重定位效果器</button>
                  {:else if info}
                    <small class="fx-meta">延迟 {info.latencySamples} 帧 · 尾音 {info.tailSeconds < 0 ? '∞' : info.tailSeconds.toFixed(2) + ' 秒'}</small>
                    {#if info.unavailableParameters.length}
                      <small class="error-text">未绑定的参数 ID · {info.unavailableParameters.join('、')}</small>
                    {/if}
                  {/if}
                {/if}
                <Sidechain track={0} {effect} {tracks} {pluginInfo} {busy} {onAct} />
                {#if !missing && masterParameters?.effectId === effect.id}
                  {#if masterParameters.items.length > 12}
                    <input type="search" bind:value={search} aria-label="筛选主输出参数" placeholder="参数名或 ID" />
                  {/if}
                  <div class="master-parameters">
                    {#each visibleParameters as item (item.index)}
                      <EffectParameter {item} parameters={masterParameters} {busy} {onAct} />
                    {/each}
                  </div>
                {/if}
              </li>
            {/each}
          </ol>
          <div class="effect-controls">
            <select aria-label="添加主输出效果" bind:value={effectChoice} disabled={busy}>
              {#if relinking == null}
                {#each Object.entries(builtinEffects) as [effect, label] (effect)}
                  <option value={effect}>{label}</option>
                {/each}
              {/if}
              {#each vstEffects as plugin (plugin.class_uid)}
                <option value={plugin.class_uid}>{plugin.name}</option>
              {/each}
            </select>
            <button disabled={busy || (!chosen && !Object.hasOwn(builtinEffects, effectChoice))} onclick={addEffect}>{relinking == null ? '添加' : '重定位'}</button>
          </div>
          {#if relinking != null}
            <button disabled={busy} onclick={() => { relinking = null; scanMessage = ''; }}>取消重定位</button>
          {:else}
            <button disabled={busy} onclick={() => chooseEffect()}>选择 VST3 效果器…</button>
          {/if}
            {#if scanMessage}<small role="status">{scanMessage}</small>{/if}
          </div>
        {/if}
        <div class="master-meters">
          <div class="master-loudness mono" use:hint={{ title: '瞬时响度（LUFS）', detail: '主输出实时响度（低于 −70 LUFS 显示 −∞）' }}>
            {formatLufs(transport.masterLufs)} LUFS<span>瞬时</span>
          </div>
          {#if !showMasterChain && masterEffects.length}
            <div class="master-fx-preview" aria-label="主输出效果摘要">
              {#each masterEffects.slice(0, 3) as fx (fx.id)}
                {@const info = pluginInfo.find(item => item.track === 0 && item.slot === fx.id)}
                {@const fxName = fx.type === 'builtin' ? builtinEffects[fx.effect] : info?.name ?? fx.path.split(/[\\/]/).at(-1)}
                {@const {bypassed, automated} = effectBypass(masterMixAutomation, fx.id, transport.tick)}
                <div class="slot-wrap" class:bypassed>
                  <button type="button" class="slot-power" disabled={automated || busy || (fx.type === 'vst3' && !!info?.missing)}
                    aria-label={automated ? '旁路由自动化控制' : bypassed ? '启用主输出效果' : '旁路主输出效果'} aria-pressed={!bypassed}
                    onclick={() => void onAct(switchEffect(0, fx.id, bypassed))}>
                    <i class="slot-led" class:warn={fx.type === 'vst3' && !!info?.missing} class:off={bypassed} aria-hidden="true"></i>
                  </button>
                  <button type="button" class="slot" title={fxName} onclick={() => showMasterChain = true}>
                    <span>{fxName}</span>
                  </button>
                </div>
              {/each}
              {#if masterEffects.length > 3}
                <button type="button" class="plain master-fx-more" onclick={() => showMasterChain = true}>+{masterEffects.length - 3} 个效果</button>
              {/if}
            </div>
          {/if}
          <div class="master-fader-rack">
            <div class="master-fader-col">
              <div class="master-fader-slot">
                <input type="range" class="fader-range" min="-60" max="6" value={shownMaster} disabled={busy}
                  style:--fill={masterFill}
                  aria-label="主推子" aria-valuetext={`${shownMaster} dB`} aria-orientation="vertical"
                  use:hint={{ title: '主输出推子', detail: `主输出电平 ${shownMaster} dB（双击归零 0 dB）` }}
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
              </div>
            </div>
            <div class="stereo" aria-label="主输出峰值">
              {#each [[transport.peakLeft, transport.peakHoldLeft], [transport.peakRight, transport.peakHoldRight]] as [peak, hold], channel}
                {@const side = channel === 0 ? '左声道' : '右声道'}
                <div class="master-channel">
                  <span aria-hidden="true">{channel === 0 ? 'L' : 'R'}</span>
                  <PeakMeter {peak} held={hold} scale={channel === 0} label={side} />
                  <output class="mono" class:over={hold >= 1} aria-label={`${side}峰值保持`} use:hint={{ title: `${side}峰值保持`, detail: '显示播放期间主输出该声道达到的最高 dBFS 峰值' }}>{level(hold)}</output>
                </div>
              {/each}
            </div>
          </div>
          <output class="master-db-readout mono">{shownMaster} dB</output>
          {#if Math.max(transport.peakHoldLeft, transport.peakHoldRight) > 1}
            <strong class="over" role="status">超过 0 dBFS</strong>
          {/if}
        </div>
      </div>
    </section>
  </div>
</main>

<dialog class="studio-dialog link-tools" bind:this={tools} aria-label="调音台联动" onkeydown={e=>e.stopPropagation()} onclose={()=>ccOpen=false}>
  <header class="section-heading"><h2>调音台联动</h2><button type="button" class="plain" onclick={()=>tools.close()}>关闭</button></header>
  <fieldset disabled={busy}>
    <legend>来源通道 · {linked.length} / 64</legend>
    <div class="link-tracks">
      {#each tracks as t (t.id)}
        <label><input type="checkbox" value={t.id} bind:group={linked} disabled={linked.length>=64 && !linked.includes(t.id)}/>
          {#if occupied.has(t.id)}↔ {/if}{t.name || '#'+t.id} · {t.mix.db} dB{t.mixAutomation.some(l=>l.target.kind==='volume')?' · 自动化':''}</label>
      {/each}
    </div>
    <div class="link-row">
      {#if existing}
        <button type="button" onclick={()=>link(false)}>解除推子联动</button>
      {:else}
        <button type="button" disabled={linked.length<2 || linked.some(id=>occupied.has(id))} onclick={()=>link(true)}>建立推子联动组</button>
      {/if}
      <small>手动推子按相同分贝量联动，写入自动化前请解除联动。</small>
    </div>
    <div class="link-row">
      <label>相对增益 <input type="number" min="-66" max="66" step="1" bind:value={trim}/> dB</label>
      <button type="button" disabled={!linked.length || !Number.isInteger(trim) || !trim || trimBlocked}
        onclick={()=>applyMixer({kind:'trim',tracks:linked,db:trim})}>联动推子</button>
      {#if trimBlocked}<small>请排除音量自动化通道，调整后须在 −60 至 +6 dB 内。</small>{/if}
    </div>
  </fieldset>
  <fieldset disabled={busy}>
    <legend>串并联效果组合</legend>
    <div class="link-row">
      <label>总线名称 <input maxlength="64" bind:value={busName}/></label>
      <select aria-label="并行发送位置" bind:value={tap}>
        <option value="pre_fx">效果前</option><option value="pre_fader">效果后 · 推子前</option><option value="post_fader">推子后</option>
      </select>
      <label>发送 <input type="number" min="-60" max="6" step="1" bind:value={sendDb}/> dB</label>
    </div>
    <div class="link-row">
      {#each chain as fx, i}
        <label>{i+1}<select aria-label={'第 '+(i+1)+' 个效果器'} bind:value={chain[i]}>
          {#each Object.entries(builtinEffects) as [key,label]}<option value={key}>{label}</option>{/each}
        </select>
        <button type="button" class="plain" aria-label={'移除 '+builtinEffects[fx]} disabled={chain.length===1} onclick={()=>chain.splice(i,1)}>×</button></label>
      {/each}
      <button type="button" disabled={chain.length>=8} onclick={()=>chain.push('equaliser')}>＋ 效果</button>
    </div>
    <div class="link-row">
      <button type="button" onclick={()=>serial=[...chain]}>设为串联插入</button>
      <button type="button" disabled={returns.length>=4 || !busName.trim() || !Number.isInteger(sendDb) || sendDb < -60 || sendDb > 6}
        onclick={()=>returns.push({name:busName,db:sendDb,tap,effects:[...chain]})}>加入并联返回</button>
    </div>
    {#if serial.length || returns.length}
      {#if serial.length}
        <div class="link-row"><b>串联</b>{serial.map(k=>builtinEffects[k]).join(' → ')}
          <button type="button" onclick={()=>serial=[]}>移除串联</button>
        </div>
      {/if}
      {#each returns as branch,i}
        <div class="link-row"><b>{branch.name}</b>{branch.db} dB · {branch.effects.map(k=>builtinEffects[k]).join(' → ')}
          <button type="button" onclick={()=>returns.splice(i,1)}>移除返回</button>
        </div>
      {/each}
      <button type="button" disabled={!linked.length} onclick={async()=>{
        if(await onAct({kind:'mixer_edit',edit:{kind:'rack',tracks:[...linked],serial:[...serial],parallel:$state.snapshot(returns)}})){
          serial=[];returns=[];tools.close();
        }
      }}>应用串并联组合</button>
    {:else}
    <div class="link-row">
      <small>保留每轨原输出，按顺序处理发送信号。可在新总线上调整返回电平。</small>
      <button type="button" disabled={!linked.length || !busName.trim() || !Number.isInteger(sendDb) || sendDb < -60 || sendDb > 6}
        onclick={()=>applyMixer({kind:'parallel',tracks:linked,effects:chain,name:busName,db:sendDb,tap})}>创建并行总线</button>
    </div>
    {/if}
  </fieldset>
  {#if active}
    <details bind:open={ccOpen}>
      <summary>映射 MIDI CC 到当前通道 · {active.name || '#'+active.id}</summary>
      {#if ccSources.length}
        <div class="link-row">
          <select aria-label="控制器片段" bind:value={ccSource}><option value="">选择源片段与 CC</option>
            {#each ccSources as c (c.key)}<option value={c.key}>{c.name}</option>{/each}
          </select>
          <select aria-label="目标泳道" bind:value={ccTarget}>
            <option value="volume">音量</option><option value="pan">声像</option><option value="mute">静音</option>
            {#each active.sends as s (s.bus)}<option value={s.bus}>发送 · {buses.get(s.bus)}</option>{/each}
          </select>
        </div>
        <div class="link-row">
          <label>CC 0 <input type="number" min="0" max="100" bind:value={low}/>%</label>
          <label>CC 127 <input type="number" min="0" max="100" bind:value={high}/>%</label>
          <button type="button" disabled={busy || !selectedCc || low===high || ![low,high].every(v=>Number.isInteger(v) && v>=0 && v<=100)}
            onclick={()=>selectedCc && active && applyMixer({kind:'map_cc',clip:selectedCc.clip,cc:selectedCc.cc,track:active.id,
              target:typeof ccTarget==='number'?{kind:'send',bus:ccTarget}:{kind:ccTarget},min:low*10000,max:high*10000})}>写入空泳道</button>
        </div>
        <small>复制控制器事件到对应时间，片段结束时恢复原值。交换端点可反向控制。</small>
      {:else}<p>请先录制或导入带 CC 事件的 MIDI 片段。</p>{/if}
    </details>
  {/if}
</dialog>

<style>
  .link-tools fieldset {min-width:0;margin:12px 0;padding:10px;border-radius:7px;border:1px solid var(--line)}
  .link-tools legend,.link-tools summary {font-weight:600}
  .link-tools summary {cursor:pointer}
  .link-row,.link-tools label {display:flex;align-items:center;gap:6px;flex-wrap:wrap;min-width:0;overflow-wrap:anywhere}
  .link-row {margin:8px 0}
  .link-tracks {display:grid;grid-template-columns:repeat(auto-fit,minmax(160px,1fr));max-height:24vh;overflow:auto;gap:6px}
  .link-tools input[type=number] {width:70px}
  .link-tools select {max-width:100%}
  .link-tools small {color:var(--subtle)}
  .mixer {
    --fader-length: clamp(120px, calc(100vh - 488px), 620px);
    display: grid;
    grid-template-rows: auto minmax(0, 1fr);
    min-width: 0;
    min-height: 0;
    overflow: hidden;
  }
  header { padding: 8px 12px; border-bottom: 1px solid var(--line); }
  .track-actions { display: flex; gap: 6px; }
  .mixer-add-btn { display: inline-flex; align-items: center; justify-content: center; gap: 3px; min-width: 34px; padding-inline: 8px; }
  .mixer-body { display: grid; grid-template-columns: minmax(0, 1fr) 176px; min-height: 0; }
  .mixer-body.editing-master { grid-template-columns: minmax(0, 1fr) min(432px, 68%); }
  .channels { scroll-snap-type:x proximity; display: flex; align-items: stretch; overflow: auto; }
  .channel-add-slot {
    flex: 0 0 96px;
    display: grid;
    align-content: center;
    gap: 6px;
    margin: 10px;
    padding: 10px 8px;
    border: 1px dashed var(--line);
    border-radius: 8px;
    background: color-mix(in srgb, var(--canvas) 55%, transparent);
    color: var(--subtle);
  }
  .add-slot-title { text-align: center; font-size: 11.5px; color: var(--subtle); opacity: 0.8; margin-bottom: 2px; }
  .channel-add-slot button {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 5px;
    min-height: 28px;
    font-size: 11.5px;
    color: var(--subtle);
    background: transparent;
    border-color: var(--line-soft);
  }
  .channel-add-slot button:hover:enabled { color: var(--brand-text); border-color: var(--selection-line); background: var(--selection); }
  /* 第一条通道始终参与主推子对齐。其余通道固定宽度，离屏时交给浏览器跳过绘制。 */
  .channel:not(:first-child) { content-visibility:auto; }
  .channel {
    scroll-snap-align:start;
    position: relative;
    display: grid;
    align-content: start;
    gap: 10px;
    flex: 0 0 var(--channel-width);
    grid-template-columns: minmax(0,1fr);
    padding: 12px 10px;
    min-width: 0;
    border-right: 1px solid var(--line);
  }
  .mixer[data-density="compact"] .channel { padding:7px 4px; gap:7px; }
  .mixer[data-density="compact"] .channel-select-btn { flex-direction:column; gap:1px; padding:2px 0; text-align:center; }
  .mixer[data-density="compact"] .channel-name { display:block; width:100%; flex:none; font-size:12px; }
  .channel-no { font-size:11.5px; color:var(--track-accent); }
  .channel.selected { box-shadow:inset 2px 0 var(--track-accent),inset -1px 0 var(--track-accent); background:color-mix(in srgb,var(--track-accent) 10%,var(--panel)); }
  .mixer[data-density="compact"] .channel.selected { background:color-mix(in srgb,var(--track-accent) 12%,var(--panel)); }
  .channel .effects.unassigned:not(:hover),.mini-route:not(:hover) { border-color:transparent; background:transparent; color:var(--subtle); }
  .channel .effects:not(.unassigned) { color:var(--brand-text); background:var(--selection); border-color:var(--selection-line); }
  .mixer .channel .channel-select-btn[aria-pressed=true] { background:transparent; }
  .mixer .channel .channel-name { font-weight:550; }
  .mixer .channel.selected .channel-name { color:var(--ink); font-weight:650; }
  .mini-route { display:flex; align-items:center; justify-content:center; gap:4px; padding-inline:2px; color:var(--subtle); }
  .mixer[data-density="compact"] .effects { gap:2px; padding:0; font-size:11px; }
  .mixer[data-density="compact"] .effects :global(svg) { display:none; }
  .mixer[data-density="compact"] .kind-tag { display: none; }
  .mixer[data-density="expanded"], .mixer:has(.rack-list) { --fader-length: clamp(104px, calc(100vh - 592px), 540px); }
  #mixer-heading { font-size:15px; white-space:nowrap; }
  .track-actions .seg-group button { padding-inline: 8px; font-size: 12px; }
  .rack { display: grid; grid-template-rows: auto minmax(0, 1fr); min-width: 0; overflow: hidden; }
  .mixer[data-density="compact"] .rack { height: 30px; }
  .mixer[data-density="normal"] .rack { height: 108px; }
  .mixer[data-density="expanded"] .rack { height: 132px; }
  .rack-head { display: flex; gap: 3px; }
  .rack-head .effects { flex: 1; min-width: 0; padding-inline: 2px; }
  .rack-toggle { padding-inline: 5px; }
  .rack-list { display: grid; align-content: start; min-width: 0; min-height: 0; gap: 3px; margin-top: 5px; overflow-y: auto; }
  .channel.drop-target { outline: 2px dashed var(--focus); outline-offset: -3px; background: var(--selection); }
  .slot-wrap { position: relative; display: flex; align-items: stretch; min-width: 0; border: 1px solid var(--line-strong); border-radius: 5px; background: var(--paper); overflow: hidden; }
  .slot-wrap:hover { border-color: var(--hover-border); }
  .slot-wrap.drop-before { box-shadow: 0 -2px 0 var(--focus); }
  .slot-wrap.drop-after { box-shadow: 0 2px 0 var(--focus); }
  .slot-wrap.bypassed { opacity: 0.56; }
  .slot-wrap.bypassed .slot > span:last-child { text-decoration: line-through; }
  .slot-power { display: inline-flex; align-items: center; justify-content: center; flex: none; width: 18px; min-height: 20px; padding: 0; border: 0; border-right: 1px solid var(--line-soft); border-radius: 0; background: transparent; }
  .slot-power:hover:enabled { background: var(--surface-hover); }
  .slot-wrap .slot { flex: 1; border: 0; border-radius: 0; min-height: 20px; padding: 1px 5px; }
  .slot { display: flex; align-items: center; gap: 5px; min-width: 0; min-height: 22px; max-width: 100%; padding: 2px 6px; font-size: 11.5px; text-align: left; }
  .slot > span:last-child { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .slot-led { width: 5px; height: 5px; border-radius: 50%; flex: none; background: var(--success); }
  .slot-led.warn { background: var(--danger); }
  .slot-led.off { background: var(--line-strong); }
  .slot-idx { font-size: 11.5px; color: var(--subtle); flex: none; }
  .slot-empty { justify-content: center; border-style: dashed; border-color: var(--line); background: transparent; color: var(--subtle); }
  .slot-empty:hover:enabled { color: var(--brand-text); border-color: var(--selection-line); background: var(--selection); }
  .send-pill { position: relative; display: flex; align-items: center; justify-content: space-between; gap: 4px; min-height: 20px; padding: 1px 6px; font-size: 11.5px; color: var(--subtle); background: linear-gradient(to right, var(--selection) 0%, var(--selection) var(--send-fill, 50%), var(--canvas) var(--send-fill, 50%), var(--canvas) 100%); border-color: var(--line-soft); overflow: hidden; }
  .send-target { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .signal { align-self: start; max-height: calc(100% - 24px); margin: 12px 16px 12px auto; display: grid; grid-template-columns: minmax(0,1fr); gap: 10px; flex: 0 0 clamp(236px, 24%, 312px); min-width: 0; padding: 12px 14px; border: 1px solid var(--line); border-radius: 8px; background: var(--panel); align-content: start; overflow: auto; overflow-wrap: anywhere; }
  .signal-head { display: flex; align-items: center; justify-content: space-between; gap: 8px; padding-bottom: 8px; border-bottom: 1px solid var(--line-soft); }
  .signal-title { display: flex; align-items: center; gap: 6px; min-width: 0; }
  .signal-title h2 { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .signal-dot { width: 8px; height: 8px; border-radius: 50%; flex: none; background: var(--track-accent, var(--brand)); }
  .signal-open { flex: none; min-height: 24px; padding: 1px 6px; font-size: 11.5px; }
  .signal-metrics { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; font-size: 11.5px; color: var(--subtle); padding: 5px 8px; border-radius: 6px; background: var(--canvas); border: 1px solid var(--line-soft); }
  .signal-metrics .pill-warn { padding: 0 5px; border-radius: 4px; background: var(--chip-warning-bg); color: var(--chip-warning-ink); font-weight: 600; }
  .signal-metrics .pill-active { padding: 0 5px; border-radius: 4px; background: var(--selection); color: var(--brand-text); font-weight: 600; }
  .chain { display: grid; gap: 8px; font-size: 12px; }
  .chain-row { display: flex; align-items: center; justify-content: space-between; gap: 8px; padding: 4px 0; border-bottom: 1px solid var(--line-soft); }
  .chain-row strong { font-size: 12px; font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .chain-block { display: grid; gap: 4px; }
  .chain-block-head { display: flex; align-items: center; justify-content: space-between; color: var(--subtle); }
  .chain small { color: var(--subtle); }
  .master-fx-preview { display: grid; gap: 3px; }
  .master-fx-more { min-height: 20px; padding: 0 4px; font-size: 11px; justify-self: center; }
  .channel-accent-bar {
    position: absolute;
    inset: 0 0 auto 0;
    height: 3px;
    background: var(--track-accent, var(--brand));
    opacity: 0.78;
  }
  .channel.selected .channel-accent-bar { opacity: 1; height: 3px; box-shadow: 0 1px 6px color-mix(in srgb, var(--track-accent, var(--brand)) 55%, transparent); }
  .channel.bus, .master { background: var(--panel); }
  .channel.selected .channel-heading { background: var(--selection); }
  .channel-heading { display: flex; align-items: center; border-radius: 5px; transition: background-color 120ms var(--ease); }
  .channel-select-btn { display: flex; align-items: center; gap: 6px; width: 100%; min-width: 0; min-height: 26px; padding: 4px 5px; border: 0; border-radius: 5px; background: transparent; color: var(--ink); font-size: 12.5px; font-weight: 600; text-align: left; }
  .channel-select-btn:hover:enabled { background: var(--surface-hover); border-color: transparent; }
  .channel.selected .channel-select-btn:hover:enabled { background: transparent; }
  .channel-name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .kind-tag { color: var(--subtle); font-size: 11px; padding: 1px 2px; }
  .effects { display: inline-flex; align-items: center; justify-content: center; gap: 5px; font-size: 12px; }
  .master { --track-accent: var(--brand); display: grid; grid-template-rows: auto minmax(0, 1fr); gap: 8px; padding: 12px; border-left: 1px solid var(--line); min-height: 0; overflow: hidden; }
  .master-head { display: grid; gap: 6px; }
  .master.expanded .master-head { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
  .master-head > button { width: 100%; }
  .master.expanded .master-head > button { width: auto; }
  .master-layout { display: grid; min-height: 0; overflow: hidden; }
  .master.expanded .master-layout { grid-template-columns: minmax(0, 1fr) 134px; gap: 12px; }
  .master-effects { display: grid; align-content: start; gap: 7px; min-height: 0; overflow: auto; padding-right: 4px; }
  .master-effects li, .master-parameters { display: grid; gap: 6px; }
  .master-effects, .master-effects li, .master-effects input { min-width: 0; overflow-wrap: anywhere; }
  .master-meters { display: grid; align-content: start; gap: 6px; min-height: 0; overflow: auto; }
  .master.expanded .master-meters { border-left: 1px solid var(--line-soft); padding-left: 10px; }
  .master-parameters { max-height: min(38vh, 360px); overflow: auto; padding-top: 4px; border-top: 1px solid var(--line-soft); }
  .master-effects ol { display: grid; gap: 5px; list-style: none; margin: 0; padding: 0; }
  .master-fx-slot { border: 1px solid var(--line-soft); border-radius: 7px; padding: 6px 8px; background: var(--canvas); }
  .master-fx-head { display: flex; align-items: center; gap: 6px; min-width: 0; }
  .fx-led { width: 6px; height: 6px; border-radius: 50%; flex: 0 0 auto; background: var(--success); box-shadow: 0 0 4px color-mix(in srgb, var(--success) 55%, transparent); }
  .fx-led.warn { background: var(--danger); box-shadow: none; }
  .fx-title { flex: 1 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 12.5px; font-weight: 500; }
  .fx-btns { display: inline-flex; align-items: center; gap: 2px; flex: 0 0 auto; }
  .fx-icon-btn { display: inline-flex; align-items: center; justify-content: center; min-width: 22px; min-height: 22px; padding: 2px; border-color: transparent; background: transparent; color: var(--subtle); border-radius: 4px; }
  .fx-icon-btn:hover:enabled { color: var(--ink); background: var(--surface-hover); border-color: transparent; }
  .fx-icon-btn[aria-pressed="true"] { color: var(--brand-text); background: var(--selection); border-color: var(--selection-line); }
  .fx-icon-btn.fx-del:hover:enabled { color: var(--danger); background: color-mix(in srgb, var(--danger) 12%, transparent); }
  .fx-meta { color: var(--subtle); font-size: 11px; }
  .effect-controls { display: flex; flex-wrap: wrap; gap: 4px; }
  .effect-controls select { min-width: 0; flex: 1; }
  .master-loudness { font-size: 11.5px; padding: 5px 6px; border-radius: 6px; background: var(--canvas); border: 1px solid var(--line-soft); text-align: center; }
  .master-loudness span { display: block; color: var(--subtle); font-size: 11.5px; }
  .master-fader-rack {
    display: grid;
    grid-template-columns: 28px auto;
    align-items: center;
    justify-content: center;
    gap: 5px;
  }
  .master-fader-col { position: relative; width: 28px; height: var(--fader-length); }
  .master-fader-slot { position: relative; width: 100%; height: 100%; }
  .master-fader-slot input {
    position: absolute;
    inset: 50% auto auto 50%;
    width: var(--fader-length);
    margin: 0;
    transform: translate(-50%, -50%) rotate(-90deg);
  }
  .over { color: var(--danger); font-size: 12px; text-align: center; }
  .master-db-readout { text-align: center; font-size: 11px; color: var(--subtle); }
  .stereo { display: flex; justify-content: center; gap: 6px; }
  .master-channel { display: grid; justify-items: center; gap: 4px; color: var(--subtle); font-size: 11.5px; }
  .master-channel output { font-size: 11.5px; font-variant-numeric: tabular-nums; }
  .empty { padding: 4px 12px; color: var(--subtle); }
  @media (max-width: 680px) {
    .master.expanded .master-layout { grid-template-columns: minmax(0, 1fr); overflow: auto; }
    .master.expanded .master-meters { border-left: 0; border-top: 1px solid var(--line-soft); padding-left: 0; padding-top: 8px; }
  }
  @media (max-height: 620px) {
    .mixer { --fader-length: 112px; }
    .channel { gap: 8px; padding-block: 8px; }
    .master { padding-top: 12px; }
  }
</style>
