<script lang="ts">
  import {effectBypass, switchEffect} from '../studio';
  import { onDestroy } from 'svelte';
  import { trackAccent, builtinEffects, createThrottledPreview, pluginValue, studio, type BuiltinEffect, type EffectSource, type Mix, type PluginParameter, type Snapshot, type StudioAction, type Track, type TrackEffect, type Transport } from '../studio';
  import { t } from '../i18n.svelte';
  import Icon from '../ui/Icon.svelte';
  import Knob from '../ui/Knob.svelte';
  import LevelMeter from '../ui/LevelMeter.svelte';
  import InstrumentMacroControl from './InstrumentMacroControl.svelte';
  import { hint } from '../ui/hint.svelte';

  let { source, originalGains, tracks, trackId, transport, masterDb, revision = 0, plugins = [], pluginInfo = [], parameters = null, peaks, busy, onSelect, onInspect, onAct, onMixPreview, onOpenMixer, onClose, closeShortcut }: {
    closeShortcut: string;
    source: import('svelte').Snippet;
    originalGains: Map<number,number> | null;
    tracks: Track[];
    trackId: number | null;
    transport: Transport;
    masterDb: number;
    revision?: number;
    plugins?: Snapshot['plugins'];
    pluginInfo?: Snapshot['pluginInfo'];
    parameters?: Snapshot['pluginParameters'];
    peaks?: Record<number, number>;
    busy: boolean;
    onSelect: (track: Track) => void;
    onInspect?: (track: Track) => void;
    onAct: (action: StudioAction) => Promise<boolean>;
    onMixPreview: (track: number, mix: Mix) => void;
    onOpenMixer: () => void;
    onClose: () => void;
  } = $props();

  const QUICK_EFFECTS: readonly { effect: BuiltinEffect; label: string }[] = [
    { effect: 'equaliser', label: 'EQ' },
    { effect: 'compressor', label: '压缩器' },
    { effect: 'reverb', label: '混响' },
    { effect: 'delay', label: '延迟' },
  ];

  const CORE_EFFECT_PARAMS: Record<BuiltinEffect, readonly string[]> = {
    low_pass: ['frequency'],
    high_pass: ['frequency'],
    compressor: ['threshold', 'ratio', 'attack', 'output gain'],
    equaliser: ['Low-pass gain', 'Mid gain 1', 'Mid gain 2', 'High-pass gain'],
    reverb: ['room size', 'damping', 'wet level', 'width'],
    delay: ['time', 'feedback', 'mix proportion'],
    chorus: ['rate', 'depth', 'mix'],
    limiter: ['ceiling', 'release'],
    saturation: ['drive', 'mix'],
    dynamic_eq: ['center', 'threshold', 'reduction', 'transient', 'width'],
    multiband_compressor: ['low_threshold', 'mid_threshold', 'high_threshold', 'makeup', 'mix'],
    de_esser: ['frequency', 'threshold', 'reduction', 'listen'],
    transient_shaper: ['attack', 'sustain', 'speed', 'output'],
    convolution: ['space', 'pre_delay', 'damping', 'mix'],
    stereo_imager: ['width', 'mid_gain', 'side_gain', 'balance', 'bass_mono'],
    phase_align: ['left_delay', 'right_delay', 'invert_left', 'invert_right'],
    mastering: ['input', 'threshold', 'ratio', 'ceiling', 'output_release'],
  };

  const SHORT_PARAM_LABELS: Record<string, string> = {
    center: '中心频率',
    low_threshold:'低频阈值', mid_threshold:'中频阈值', high_threshold:'高频阈值', makeup:'补偿', listen:'单听',
    sustain:'延音', speed:'速度', output:'输出', space:'空间', pre_delay:'预延迟', mid_gain:'中置增益', side_gain:'侧向增益',
    balance:'平衡', bass_mono:'低频单声道', left_delay:'左延迟', right_delay:'右延迟', invert_left:'左反相', invert_right:'右反相',
    input:'输入', output_release:'限峰释放', reduction: '衰减量', transient: '瞬态', frequency: '截止频', threshold: '阈值', ratio: '压缩比', attack: '启动', release: '释放',
    'output gain': '输出', 'input gain': '输入', ceiling: '上限', time: '延迟', feedback: '回授',
    'mix proportion': '干湿', 'room size': '空间', damping: '阻尼', 'wet level': '湿声',
    'dry level': '干声', width: '宽度', rate: '速率', depth: '深度', mix: '干湿', drive: '驱动',
    'Low-pass gain': '低频', 'Mid gain 1': '中低', 'Mid gain 2': '中高', 'High-pass gain': '高频',
  };

  let tab = $state<'mixer' | 'devices'>('mixer');
  let effectChoice = $state('equaliser');
  let effectParams = $state.raw<Record<string, NonNullable<Snapshot['pluginParameters']>>>({});
  let previewDb = $state<Record<number, number>>({});
  const trackCancelled = new Set<number>();
  let masterPreview = $state<number | null>(null);
  let masterCancelled = false;
  let dragDevice = $state<{ effectId: number; index: number } | null>(null);
  let dropDevice = $state<{ index: number; after: boolean } | null>(null);
  let activeFxPreview: { track: number; effectId: number; parameter: number } | null = null;
  const shownMaster = $derived(masterPreview ?? masterDb);
  const trackPeak = (track: Track) => peaks ? (peaks[track.id] ?? 0) : track.peak;

  const masterPreviewer = createThrottledPreview<number | null>(
    db => studio.previewMaster(db),
    32,
  );
  const fxPreviewer = createThrottledPreview<{ track: number; effectId: number; parameter: number; value: number | null }>(
    next => studio.previewPluginParameter(next.track, false, next.effectId, next.parameter, next.value),
    32,
  );
  const activeTrack = $derived(tracks.find(item => item.id === trackId) ?? tracks[0] ?? null);
  const activeTrackIndex = $derived(activeTrack ? tracks.findIndex(item => item.id === activeTrack.id) : -1);
  const activeTrackLabel = $derived(activeTrack
    ? activeTrack.name || `${activeTrack.kind === 'bus' ? 'Bus ' : activeTrack.kind === 'audio' ? '音频轨 ' : 'MIDI 轨 '}${activeTrackIndex + 1}`
    : '');
  const effectsKey = $derived(activeTrack ? `${activeTrack.id}:${revision}:${activeTrack.effects.map(fx => fx.id).join(',')}` : '');
  const fillOf = (db: number) => `${Math.min(100, Math.max(0, ((db + 60) / 66) * 100)).toFixed(1)}%`;
  const formatLufs = (lufs: number | null) => lufs != null && Number.isFinite(lufs) && lufs > -70 ? lufs.toFixed(1) : '−∞';
  const basename = (path: string) => path.split(/[\\/]/).at(-1) ?? path;

  $effect(() => {
    const track = activeTrack;
    void effectsKey;
    if (tab !== 'devices' || !track || !track.effects.length) {
      effectParams = {};
      return;
    }
    let stale = false;
    void studio.effectParameters(track.id).then(result => {
      if (!stale) effectParams = result;
    }, () => {
      if (!stale) effectParams = {};
    });
    return () => { stale = true; };
  });

  function coreParams(effect: TrackEffect): PluginParameter[] {
    const view = effectParams[String(effect.id)];
    if (!view?.items?.length) return [];
    const writable = view.items.filter(item => item.writable && item.parameter_id !== 'barstride_bypass');
    if (effect.type === 'builtin') {
      const wanted = CORE_EFFECT_PARAMS[effect.effect];
      const matched = wanted
        .map(role => writable.find(item => item.role === role || item.parameter_id === role))
        .filter((item): item is PluginParameter => Boolean(item));
      if (matched.length) return matched;
    }
    return writable.slice(0, 3);
  }

  function paramShortLabel(item: PluginParameter, effect:TrackEffect): string {
    const key = item.role || item.parameter_id || '';
    if (effect.type==='builtin' && effect.effect==='transient_shaper' && key==='attack') return t('瞬态增益');
    if (effect.type==='builtin' && effect.effect==='de_esser' && key==='frequency') return t('齿音频率');
    if (key && SHORT_PARAM_LABELS[key]) return t(SHORT_PARAM_LABELS[key]);
    return item.name.length > 7 ? item.name.slice(0, 7) : item.name;
  }

  function isLinearBipolar(item: PluginParameter): boolean {
    return item.curve === 'linear'
      && item.physical_min != null && item.physical_max != null
      && item.physical_min < 0 && item.physical_max > 0;
  }

  function formatParamShort(item: PluginParameter, ratio: number): string {
    const text = pluginValue(item, ratio).trim();
    if (text.endsWith(' Hz')) {
      const hz = Number.parseFloat(text);
      if (Number.isFinite(hz) && hz >= 1000) return `${(hz / 1000).toFixed(hz >= 10000 ? 0 : 1)}k`;
      if (Number.isFinite(hz)) return `${Math.round(hz)}Hz`;
    }
    if (text.endsWith(' dB')) {
      const db = Number.parseFloat(text);
      if (Number.isFinite(db)) return `${db > 0 && isLinearBipolar(item) ? '+' : ''}${Math.abs(db) >= 10 ? db.toFixed(0) : db.toFixed(1)}dB`;
    }
    if (text.endsWith(' ms')) {
      const ms = Number.parseFloat(text);
      if (Number.isFinite(ms)) return `${ms >= 100 ? Math.round(ms) : ms.toFixed(0)}ms`;
    }
    if (text.endsWith(' ratio')) {
      const ratioVal = Number.parseFloat(text);
      if (Number.isFinite(ratioVal)) return `${ratioVal >= 10 ? Math.round(ratioVal) : Number(ratioVal.toFixed(1))}:1`;
    }
    return text.replace(/\s+/g, '');
  }

  function previewEffectParam(track: Track, effectId: number, item: PluginParameter, nextRatio: number) {
    const clamped = Math.min(1, Math.max(0, nextRatio));
    activeFxPreview = { track: track.id, effectId, parameter: item.index };
    if (transport.deviceReady) {
      fxPreviewer.preview({ track: track.id, effectId, parameter: item.index, value: clamped });
    }
  }

  function cancelEffectParam(track: Track, effectId: number, item: PluginParameter) {
    activeFxPreview = null;
    if (transport.deviceReady) {
      fxPreviewer.immediate({ track: track.id, effectId, parameter: item.index, value: null });
    } else {
      fxPreviewer.clear();
    }
  }

  async function commitEffectParam(track: Track, effectId: number, item: PluginParameter, nextRatio: number) {
    fxPreviewer.clear();
    activeFxPreview = null;
    const clamped = Math.min(1, Math.max(0, nextRatio));
    if (Math.abs(clamped - item.value) < 0.0005) {
      if (transport.deviceReady) {
        fxPreviewer.immediate({ track: track.id, effectId, parameter: item.index, value: null });
      }
      return;
    }
    const ok = await onAct({
      kind: 'set_plugin_parameter',
      track: track.id,
      instrument: false,
      effectId,
      parameter: item.index,
      value: clamped,
    });
    if (ok) {
      const key = String(effectId);
      const view = effectParams[key];
      if (view) {
        effectParams = {
          ...effectParams,
          [key]: {
            ...view,
            items: view.items.map(entry => entry.index === item.index ? { ...entry, value: clamped } : entry),
          },
        };
      }
    } else if (transport.deviceReady) {
      fxPreviewer.immediate({ track: track.id, effectId, parameter: item.index, value: null });
    }
  }

  function effectLabel(track: Track, effect: TrackEffect): string {
    if (effect.type === 'builtin') return builtinEffects[effect.effect];
    return pluginInfo.find(item => item.track === track.id && item.slot === effect.id)?.name ?? basename(effect.path);
  }

  async function addDeviceEffect(track: Track) {
    const choice = effectChoice;
    if (!choice) return;
    const plugin = plugins.find(item => !item.instrument && item.class_uid === choice);
    const source: EffectSource | null = Object.hasOwn(builtinEffects, choice)
      ? { type: 'builtin', effect: choice as BuiltinEffect }
      : plugin ? { type: 'vst3', path: plugin.path, class_uid: choice } : null;
    if (source) await onAct({ kind: 'add_effect', track: track.id, ...source });
  }

  function openEffectParameters(track: Track, effectId: number) {
    void onAct({ kind: 'get_plugin_parameters', track: track.id, instrument: false, effectId });
    onInspect?.(track);
  }

  function dropDeviceEffect(track: Track, slotIndex: number, after: boolean) {
    const source = dragDevice;
    dragDevice = null;
    dropDevice = null;
    if (!source || busy) return;
    const rawInsert = after ? slotIndex + 1 : slotIndex;
    const targetIndex = source.index < rawInsert ? rawInsert - 1 : rawInsert;
    if (targetIndex === source.index) return;
    void onAct({ kind: 'move_effect', track: track.id, effectId: source.effectId, index: targetIndex });
  }

  function shownDb(track: Track) {
    return previewDb[track.id] ?? track.mix.db;
  }

  function updateTrackDb(track: Track, db: number) {
    trackCancelled.delete(track.id);
    previewDb = { ...previewDb, [track.id]: db };
    onMixPreview(track.id, { ...track.mix, db });
  }

  async function commitTrackDb(track: Track, db: number) {
    if (trackCancelled.delete(track.id)) return;
    const next = { ...previewDb };
    delete next[track.id];
    previewDb = next;
    if (db === track.mix.db) {
      onMixPreview(track.id, track.mix);
      return;
    }
    if (!await onAct({ kind: 'mix', track: track.id, mix: { ...track.mix, db } })) {
      onMixPreview(track.id, track.mix);
    }
  }

  function cancelTrackDb(track: Track) {
    if (!(track.id in previewDb)) return;
    trackCancelled.add(track.id);
    const next = { ...previewDb };
    delete next[track.id];
    previewDb = next;
    onMixPreview(track.id, track.mix);
  }

  async function resetTrackDb(track: Track) {
    if (busy) return;
    trackCancelled.delete(track.id);
    const next = { ...previewDb };
    delete next[track.id];
    previewDb = next;
    if (track.mix.db === 0) {
      onMixPreview(track.id, track.mix);
      return;
    }
    onMixPreview(track.id, { ...track.mix, db: 0 });
    if (!await onAct({ kind: 'mix', track: track.id, mix: { ...track.mix, db: 0 } })) {
      onMixPreview(track.id, track.mix);
    }
  }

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
    if (activeFxPreview && transport.deviceReady) {
      fxPreviewer.immediate({ ...activeFxPreview, value: null });
    } else {
      fxPreviewer.clear();
    }
  });
</script>

<section class="quick-mixer panel" aria-label="底部快捷面板">
  <header class="qm-head">
    <div class="seg-group qm-tabs" role="group" aria-label="底部面板视图">
      <button type="button" aria-pressed={tab === 'mixer'} onclick={() => { tab = 'mixer'; }}>
        <Icon name="sliders" size={12} />快捷混音
      </button>
      <button type="button" aria-pressed={tab === 'devices'} onclick={() => { tab = 'devices'; }}>
        <Icon name="plug" size={12} />设备链
      </button>
    </div>
    {@render source()}
    {#if tab === 'mixer' && !originalGains}
      <span class="qm-count">{tracks.length} 条轨道</span>
    {:else if tab==='devices' && activeTrack}
      <span class="qm-count">{activeTrackLabel} · {activeTrack.effects.length} 效果</span>
    {/if}
    <div class="qm-actions">
      {#if tab === 'mixer'}
        <button type="button" class="workspace-icon" aria-label="完整调音台" use:hint={{title:'完整调音台'}} onclick={onOpenMixer}><Icon name="expand" size={15}/></button>
      {:else if activeTrack && onInspect}
        <button type="button" class="workspace-icon" aria-label="在检查器打开" use:hint={{title:'在检查器打开'}} onclick={() => onInspect(activeTrack)}><Icon name="sidebar" size={15}/></button>
      {/if}
      <button type="button" class="workspace-icon" aria-label="收起底部面板" use:hint={{title:'收起底部面板',shortcut:closeShortcut}} onclick={onClose}>
        <Icon name="close" size={12} />
      </button>
    </div>
  </header>

  {#if tab === 'mixer'}
    <div class="qm-body">
      <div class="qm-strips">
        {#each tracks as track, index (track.id)}
          {@const db = shownDb(track)}
          {@const label = track.name || (track.kind === 'bus' ? 'Bus ' : track.kind === 'audio' ? '音频轨 ' : 'MIDI 轨 ') + (index + 1)}
          <div class="qm-strip" class:selected={track.id === trackId} class:bus={track.kind === 'bus'} data-track-color={index % 6}
            style:--track-accent={trackAccent(track.color)}>
            <div class="qm-accent" aria-hidden="true"></div>
            <button type="button" class="qm-name" title={originalGains ? label + ' · A ' + (originalGains.get(track.id) ?? '—') + ' · B ' + db + ' dB' : label} onclick={() => onSelect(track)}>
              <span>{label}</span>
              <small class="mono">{track.kind === 'bus' ? 'BUS' : track.kind === 'audio' ? 'AUD' : 'MID'}</small>
            </button>
            <div class="qm-fader-row">
              <input type="range" class="fill-range" min="-60" max="6" value={db} disabled={busy}
                style:--fill={fillOf(db)} aria-label={`${label} 音量`} aria-valuetext={`${db} dB`}
                use:hint={{ title: `${label} 音量`, detail: `当前音量 ${db} dB（双击归零 0 dB）` }}
                oninput={(event) => updateTrackDb(track, event.currentTarget.valueAsNumber)}
                onpointercancel={() => cancelTrackDb(track)}
                onkeydown={(event) => {
                  if (event.key === 'Escape' && track.id in previewDb) {
                    event.preventDefault();
                    event.stopPropagation();
                    cancelTrackDb(track);
                    event.currentTarget.blur();
                  }
                }}
                ondblclick={() => void resetTrackDb(track)}
                onchange={(event) => void commitTrackDb(track, event.currentTarget.valueAsNumber)} />
              <output class="mono">{db} dB</output>
            </div>
            <LevelMeter value={trackPeak(track)} orientation="horizontal" segments={12} label={`${label} 电平`} />
            <div class="qm-controls">
              <button type="button" class="qm-ms mute" disabled={busy} aria-label={`${label} 静音`} aria-pressed={track.mix.muted}
                onclick={() => void onAct({ kind: 'mix', track: track.id, mix: { ...track.mix, muted: !track.mix.muted } })}>M</button>
              <button type="button" class="qm-ms solo" disabled={busy} aria-label={`${label} 独奏`} aria-pressed={track.mix.solo}
                onclick={() => void onAct({ kind: 'mix', track: track.id, mix: { ...track.mix, solo: !track.mix.solo } })}>S</button>
              <button type="button" class="qm-fx" aria-label={`${label} 设备链`}
                use:hint={{ title: `${label} · 设备链`, detail: '选中轨道并在底部展开该轨乐器与效果设备链' }}
                onclick={() => { onSelect(track); tab = 'devices'; }}>FX{track.effects.length ? ' ' + track.effects.length : ''}</button>
            </div>
          </div>
        {/each}
      </div>
      <div class="qm-master-wrap">
        <div class="qm-master" aria-label="主输出快捷控制">
          <div class="qm-master-accent" aria-hidden="true"></div>
          <div class="qm-master-head">
            <strong>主输出</strong>
            <span class="mono">{formatLufs(transport.masterLufs)} LUFS</span>
          </div>
          <div class="qm-fader-row">
            <input type="range" class="fill-range" min="-60" max="6" value={shownMaster} disabled={busy}
              style:--fill={fillOf(shownMaster)} aria-label="主输出音量" aria-valuetext={`${shownMaster} dB`}
              use:hint={{ title: '主输出音量', detail: `${t('主输出电平')} ${shownMaster} dB · ${t('双击恢复至 0 dB')}` }}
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
          </div>
          <div class="qm-stereo">
            <LevelMeter value={transport.peakLeft} orientation="horizontal" segments={12} label="左声道" />
            <LevelMeter value={transport.peakRight} orientation="horizontal" segments={12} label="右声道" />
          </div>
        </div>
      </div>
    </div>
  {:else}
    <div class="device-chain-wrap" aria-label="当前轨道设备链">
      {#if activeTrack}
        <div class="device-chain" data-track-color={Math.max(0, activeTrackIndex) % 6}
          style:--track-accent={trackAccent(activeTrack.color)}>
          {#if activeTrack.kind === 'midi'}
            {@const instrumentName = activeTrack.userSfz
              ? activeTrack.userSfz
              : activeTrack.instrument
                ? pluginInfo.find(item => item.track === activeTrack.id && item.slot === 0)?.name ?? basename(activeTrack.instrument)
                : activeTrack.instrumentProfile?.name ?? (activeTrack.builtinInstrument === 'drum_kit' ? '内置鼓组' : '内置合成器')}
            {@const macros = !activeTrack.instrument ? activeTrack.instrumentProfile?.macros ?? [] : []}
            <article class="device-card device-instrument" aria-label="乐器设备">
              <header class="device-head">
                <Icon name="instrument" size={12} />
                <strong title={instrumentName}>{instrumentName}</strong>
                {#if activeTrack.instrument}
                  <button type="button" class="dev-mini" disabled={busy || activeTrack.frozen} aria-label="打开乐器界面"
                    onclick={() => void onAct({ kind: 'plugin_ui', track: activeTrack.id, instrument: true })}>界面</button>
                {/if}
                {#if onInspect}
                  <button type="button" class="dev-mini" aria-label="更换音色"
                    onclick={() => onInspect(activeTrack)}>音色</button>
                {/if}
              </header>
              <div class="device-body">
                {#if macros.length}
                  <div class="device-macros">
                    {#each macros as macro (macro.id)}
                      <InstrumentMacroControl track={activeTrack.id} {macro} value={activeTrack.instrumentMacros[macro.id] ?? macro.default} size={34} disabled={busy || activeTrack.frozen} {onAct} />
                    {/each}
                  </div>
                {:else if activeTrack.instrument}
                  <div class="device-meta">
                    <span>VST3 乐器插件</span>
                    <button type="button" class="dev-btn" disabled={busy || activeTrack.frozen}
                      onclick={() => { void onAct({ kind: 'get_plugin_parameters', track: activeTrack.id, instrument: true }); onInspect?.(activeTrack); }}>参数</button>
                  </div>
                {:else}
                  <div class="device-meta">
                    <span>{activeTrack.userSfz ? '自定义 SFZ 采样' : '内置软音源'}</span>
                    {#if onInspect}<button type="button" class="dev-btn" onclick={() => onInspect(activeTrack)}>音色库</button>{/if}
                  </div>
                {/if}
              </div>
            </article>
            <span class="chain-arrow" aria-hidden="true">→</span>
          {/if}

          {#each activeTrack.effects as effect, index (effect.id)}
            {@const info = pluginInfo.find(item => item.track === activeTrack.id && item.slot === effect.id)}
            {@const label = effectLabel(activeTrack, effect)}
            {@const missing = effect.type === 'vst3' && !!info?.missing}
            {@const {bypassed, automated} = effectBypass(activeTrack.mixAutomation, effect.id, transport.tick)}
            {@const knobs = missing ? [] : coreParams(effect)}
            <article class="device-card device-fx" class:bypassed
              class:dragging={dragDevice?.effectId === effect.id}
              class:drop-before={dropDevice?.index === index && !dropDevice.after && dragDevice?.effectId !== effect.id}
              class:drop-after={dropDevice?.index === index && dropDevice.after && dragDevice?.effectId !== effect.id}
              aria-label={`效果器 ${label}`}
              draggable={!busy}
              ondragstart={(event) => {
                if ((event.target as HTMLElement | null)?.closest('button, input, select, [role="slider"]')) {
                  event.preventDefault();
                  return;
                }
                dragDevice = { effectId: effect.id, index };
                event.dataTransfer?.setData('text/plain', String(effect.id));
              }}
              ondragend={() => { dragDevice = null; dropDevice = null; }}
              ondragover={(event) => {
                if (!dragDevice || busy) return;
                event.preventDefault();
                const rect = event.currentTarget.getBoundingClientRect();
                const after = event.clientX >= rect.left + rect.width / 2;
                if (dropDevice?.index !== index || dropDevice.after !== after) {
                  dropDevice = { index, after };
                }
              }}
              ondragleave={(event) => {
                if (!event.currentTarget.contains(event.relatedTarget as Node | null) && dropDevice?.index === index) {
                  dropDevice = null;
                }
              }}
              ondrop={(event) => {
                if (!dragDevice) return;
                event.preventDefault();
                const rect = event.currentTarget.getBoundingClientRect();
                dropDeviceEffect(activeTrack, index, event.clientX >= rect.left + rect.width / 2);
              }}>
              <header class="device-head">
                <button type="button" class="dev-power" disabled={automated || busy || missing} aria-label={automated ? '旁路由自动化控制' : bypassed ? '启用效果' : '旁路效果'} aria-pressed={!bypassed}
                  use:hint={{ title: automated ? '旁路由自动化控制' : bypassed ? '已旁路（点击启用）' : '点击旁路效果', detail: '就地开关当前效果器处理' }}
                  onclick={() => void onAct(switchEffect(activeTrack.id, effect.id, bypassed))}>
                  <i class="dev-led" class:warn={missing} class:off={bypassed} aria-hidden="true"></i>
                </button>
                <strong title={`${label}（拖拽标题可调整顺序）`}>{label}</strong>
                <div class="device-head-tools">
                  {#if effect.type === 'vst3'}
                    <button type="button" class="dev-mini" disabled={busy || activeTrack.frozen || missing} aria-label={`打开 ${label} 界面`}
                      onclick={() => void onAct({ kind: 'plugin_ui', track: activeTrack.id, instrument: false, effectId: effect.id })}>
                      <Icon name="plug" size={11} />
                    </button>
                  {/if}
                  <button type="button" class="dev-mini" disabled={busy || activeTrack.frozen || missing}
                    aria-label="展开全部参数与自动化"
                    aria-pressed={parameters?.track === activeTrack.id && parameters.effectId === effect.id}
                    use:hint={{ title: `${label} · 全部参数`, detail: '点击展开完整参数与自动化曲线' }}
                    onclick={() => openEffectParameters(activeTrack, effect.id)}>
                    <Icon name="sliders" size={11} />
                  </button>
                  <button type="button" class="dev-mini" disabled={busy || index === 0} aria-label={`向左移动 ${label}`}
                    onclick={() => void onAct({ kind: 'move_effect', track: activeTrack.id, effectId: effect.id, index: index - 1 })}>◀</button>
                  <button type="button" class="dev-mini" disabled={busy || index === activeTrack.effects.length - 1} aria-label={`向右移动 ${label}`}
                    onclick={() => void onAct({ kind: 'move_effect', track: activeTrack.id, effectId: effect.id, index: index + 1 })}>▶</button>
                  <button type="button" class="dev-mini dev-del" disabled={busy} aria-label={`移除 ${label}`}
                    onclick={() => void onAct({ kind: 'remove_effect', track: activeTrack.id, effectId: effect.id })}>
                    <Icon name="close" size={11} />
                  </button>
                </div>
              </header>
              <div class="device-body">
                {#if knobs.length}
                  <div class="device-knobs">
                    {#each knobs as item (item.index)}
                      {@const bipolar = isLinearBipolar(item)}
                      {@const minVal = bipolar ? item.physical_min! : 0}
                      {@const maxVal = bipolar ? item.physical_max! : 1}
                      {@const curVal = bipolar ? minVal + item.value * (maxVal - minVal) : item.value}
                      {@const stepVal = item.steps && item.steps > 1 ? (maxVal - minVal) / (item.steps - 1) : bipolar ? 0.1 : 0.005}
                      {@const shortName = paramShortLabel(item, effect)}
                      <div class="fx-knob-wrap">
                        <Knob
                          label={shortName}
                          value={curVal}
                          min={minVal}
                          max={maxVal}
                          step={stepVal}
                          defaultValue={item.default_value==null ? (bipolar ? 0 : 0.5) : minVal+item.default_value*(maxVal-minVal)}
                          {bipolar}
                          size={34}
                          disabled={busy || activeTrack.frozen}
                          format={val => formatParamShort(item, bipolar ? (val - minVal) / (maxVal - minVal) : val)}
                          tip={{ title: `${label} · ${shortName}`, detail: `${pluginValue(item, item.value)} · ${t('上下拖拽调节（Shift 微调 · 双击恢复默认）')}` }}
                          onPreview={val => previewEffectParam(activeTrack, effect.id, item, bipolar ? (val - minVal) / (maxVal - minVal) : val)}
                          onCommit={val => void commitEffectParam(activeTrack, effect.id, item, bipolar ? (val - minVal) / (maxVal - minVal) : val)}
                          onCancel={() => cancelEffectParam(activeTrack, effect.id, item)}
                        />
                      </div>
                    {/each}
                  </div>
                {:else}
                  <div class="device-fx-fallback">
                    <div class="device-status">
                      <span class="mono">FX {index + 1}</span>
                      <span>{missing ? '缺失' : bypassed ? '已旁路' : '无公开参数'}</span>
                    </div>
                    <button type="button" class="dev-btn" disabled={busy || activeTrack.frozen || missing}
                      onclick={() => openEffectParameters(activeTrack, effect.id)}>参数</button>
                  </div>
                {/if}
              </div>
            </article>
            <span class="chain-arrow" aria-hidden="true">→</span>
          {/each}

          <div class="device-add-card">
            <span class="device-add-title">插入效果</span>
            <div class="quick-fx-chips" role="group" aria-label="常用内置效果快选">
              {#each QUICK_EFFECTS as chip (chip.effect)}
                <button type="button" class="quick-fx-chip" disabled={busy}
                  use:hint={{ title: `快速插入 ${builtinEffects[chip.effect]}`, detail: '一键添加到当前轨道设备链末端' }}
                  onclick={() => void onAct({ kind: 'add_effect', track: activeTrack.id, type: 'builtin', effect: chip.effect })}>
                  {'+' + chip.label}
                </button>
              {/each}
            </div>
            <div class="device-add-more">
              <select aria-label="选择更多效果" bind:value={effectChoice} disabled={busy}>
                {#each Object.entries(builtinEffects) as [effect, label] (effect)}<option value={effect}>{label}</option>{/each}
                {#each plugins.filter(plugin => !plugin.instrument) as plugin (plugin.class_uid)}<option value={plugin.class_uid}>{plugin.name}</option>{/each}
              </select>
              <button type="button" class="dev-add-btn" disabled={busy || !effectChoice} aria-label="添加所选效果"
                use:hint={{ title: '添加所选效果', detail: '将下拉框中选中的内置效果或 VST3 插入设备链末端' }}
                onclick={() => void addDeviceEffect(activeTrack)}>
                <Icon name="plus" size={12} />
              </button>
            </div>
          </div>
        </div>
      {:else}
        <p class="device-empty">请先在编排区选择一条轨道以查看设备链。</p>
      {/if}
    </div>
  {/if}
</section>

<style>
  .quick-mixer { display: grid; grid-template-rows: auto minmax(0, 1fr); min-height: 0; overflow: hidden; }
  .qm-head { display: flex; align-items: center; gap: 8px; padding: 3px 10px; border-bottom: 1px solid var(--line-soft); background: var(--panel); font-size: 12px; }
  .qm-tabs > button { display: inline-flex; align-items: center; gap: 4px; min-height: 22px; padding: 1px 8px; font-size: 11.5px; }
  .qm-count { color: var(--subtle); font-size: 11.5px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .qm-actions { margin-left: auto; display: inline-flex; align-items: center; gap: 4px; flex-shrink: 0; }
  .qm-actions button { width:24px; min-height:24px; height:24px; }
  .qm-body { display: grid; grid-template-columns: minmax(0, 1fr) 184px; min-height: 0; }
  .qm-strips { display: flex; align-items: stretch; gap: 6px; padding: 6px 8px; overflow-x: auto; overflow-y: hidden; }
  .qm-strip { position: relative; flex: 0 0 144px; display: grid; gap: 5px; padding: 7px 8px 6px; border: 1px solid var(--line-soft); border-radius: 6px; background: var(--panel); align-content: start; }
  .qm-strip.bus { background: var(--canvas); }
  .qm-strip.selected { border-color: var(--selection-line); background: var(--selection); }
  .qm-body .qm-strip.selected { box-shadow:inset 2px 0 var(--track-accent); background:color-mix(in srgb,var(--track-accent) 10%,var(--panel)); }
  .qm-accent { position: absolute; inset: 0 0 auto 0; height: 2.5px; border-radius: 6px 6px 0 0; background: var(--track-accent, var(--brand)); opacity: 0.82; }
  .qm-name { display: flex; align-items: center; justify-content: space-between; gap: 4px; min-height: 22px; padding: 0; border: 0; background: transparent; font-size: 12px; font-weight: 600; text-align: left; }
  .qm-name:hover:enabled { background: transparent; border-color: transparent; color: var(--brand-text); }
  .qm-name span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .qm-name small { flex: none; font-size: 11px; color: var(--subtle); padding: 0 3px; border-radius: 3px; background: var(--canvas); border: 1px solid var(--line-soft); }
  .qm-fader-row { display: grid; grid-template-columns: minmax(0, 1fr) 42px; align-items: center; gap: 5px; }
  .qm-fader-row output { font-size: 11px; color: var(--subtle); text-align: right; white-space: nowrap; }
  .qm-controls { display: flex; align-items: center; gap: 4px; }
  .qm-ms { min-width: 24px; min-height: 21px; padding: 0 5px; font-size: 11px; font-weight: 600; }
  .qm-ms.mute[aria-pressed="true"] { background: color-mix(in srgb, var(--warning) 20%, transparent); border-color: var(--warning); color: var(--warning); }
  .qm-ms.solo[aria-pressed="true"] { background: var(--selection); border-color: var(--focus); color: var(--brand-text); }
  .qm-fx { margin-left: auto; min-height: 21px; padding: 0 6px; font-size: 11px; color: var(--subtle); }
  .qm-master-wrap { display: flex; align-items: stretch; padding: 6px 8px; border-left: 1px solid var(--line); background: var(--canvas); }
  .qm-master { position: relative; flex: 1; display: grid; align-content: center; gap: 6px; padding: 7px 9px 6px; border: 1px solid var(--line-soft); border-radius: 6px; background: var(--panel); }
  .qm-master-accent { position: absolute; inset: 0 0 auto 0; height: 2.5px; border-radius: 6px 6px 0 0; background: linear-gradient(90deg, color-mix(in srgb, var(--brand) 78%, #9cb6d4), color-mix(in srgb, var(--subtle) 58%, #9cb6d4)); opacity: 0.9; }
  .qm-master-head { display: flex; align-items: baseline; justify-content: space-between; gap: 6px; font-size: 12px; }
  .qm-master-head span { font-size: 11.5px; color: var(--subtle); }
  .qm-stereo { display: grid; gap: 3px; }
  .qm-strip :global(.led-meter.horizontal), .qm-stereo :global(.led-meter.horizontal) { height: 5px; padding: 1px; gap: 1px; }

  .device-chain-wrap { min-height: 0; overflow-x: auto; overflow-y: hidden; display: flex; align-items: stretch; padding: 7px 10px 10px; background: var(--canvas); }
  .device-chain { display: flex; align-items: stretch; gap: 6px; min-height: 0; }
  .chain-arrow { align-self: center; color: var(--subtle); font-size: 12px; opacity: 0.65; user-select: none; }
  .device-card { flex: 0 0 auto; min-width: 172px; display: grid; grid-template-rows: auto minmax(0, 1fr); border: 1px solid var(--line); border-radius: 6px; background: var(--panel); overflow: hidden; }
  .device-card.device-instrument { min-width: 178px; border-top: 2px solid var(--track-accent, var(--brand)); }
  .device-card.device-fx .device-head { cursor: grab; }
  .device-card.device-fx .device-head:active { cursor: grabbing; }
  .device-card.dragging { opacity: 0.45; }
  .device-card.drop-before { box-shadow: -3px 0 0 var(--focus); }
  .device-card.drop-after { box-shadow: 3px 0 0 var(--focus); }
  .device-card.bypassed { opacity: 0.62; border-style: dashed; }
  .device-card.bypassed .device-head strong { text-decoration: line-through; color: var(--subtle); }
  .device-head { display: flex; align-items: center; gap: 4px; padding: 3px 6px; border-bottom: 1px solid var(--line-soft); background: var(--surface-subtle, var(--canvas)); font-size: 11.5px; }
  .device-head strong { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 11.5px; }
  .device-head-tools { display: inline-flex; align-items: center; gap: 2px; flex: none; }
  .dev-power { flex: none; width: 17px; height: 17px; min-height: 0; padding: 0; border: 0; background: transparent; display: grid; place-items: center; }
  .dev-led { width: 7px; height: 7px; border-radius: 50%; background: var(--success); }
  .dev-led.warn { background: var(--warning); }
  .dev-led.off { background: transparent; border: 1.5px solid var(--subtle); opacity: 0.65; }
  .dev-mini { flex: none; min-height: 18px; padding: 0 4px; font-size: 11px; color: var(--subtle); display: inline-flex; align-items: center; justify-content: center; }
  .dev-del { border-color: transparent; background: transparent; padding: 0 2px; }
  .dev-del:hover:enabled { color: var(--danger); }
  .device-body { padding: 5px 8px; display: flex; align-items: center; min-height: 0; }
  .device-macros { display: flex; align-items: center; gap: 7px; }
  .device-macros > :global(*) { width: 52px; min-width: 52px; }
  .device-knobs { display: flex; align-items: center; gap: 7px; }
  .fx-knob-wrap { width: 52px; min-width: 52px; }
  .device-meta { display: flex; flex-direction: column; gap: 6px; width: 100%; font-size: 11.5px; color: var(--subtle); }
  .device-fx-fallback { display: flex; flex-direction: column; justify-content: space-between; gap: 6px; width: 100%; height: 100%; }
  .device-status { display: flex; align-items: center; justify-content: space-between; font-size: 11.5px; color: var(--subtle); }
  .dev-btn { min-height: 22px; padding: 1px 7px; font-size: 11px; align-self: flex-start; }
  .device-add-card { flex: 0 0 176px; display: grid; align-content: center; gap: 5px; padding: 6px 8px; border: 1px dashed var(--line); border-radius: 6px; background: color-mix(in srgb, var(--panel) 65%, transparent); }
  .device-add-title { font-size: 11px; color: var(--subtle); font-weight: 600; }
  .quick-fx-chips { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 4px; }
  .quick-fx-chip { min-height: 22px; padding: 1px 5px; font-size: 11px; color: var(--ink); background: var(--canvas); border-color: var(--line-soft); }
  .quick-fx-chip:hover:enabled { color: var(--brand-text); border-color: var(--selection-line); background: var(--selection); }
  .device-add-more { display: flex; align-items: center; gap: 4px; min-width: 0; }
  .device-add-card select { flex: 1; min-width: 0; min-height: 24px; font-size: 11px; padding: 1px 22px 1px 6px; background-position: right 10px center, right 6px center; }
  .dev-add-btn { flex: none; display: inline-flex; align-items: center; justify-content: center; min-width: 24px; min-height: 24px; padding: 0 5px; font-size: 11px; }
  .device-empty { margin: auto; color: var(--subtle); font-size: 12px; }
</style>
