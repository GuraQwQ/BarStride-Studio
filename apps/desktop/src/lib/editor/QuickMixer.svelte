<script lang="ts">
  import type { Mix, StudioAction, Track, Transport } from '../studio';
  import Icon from '../ui/Icon.svelte';
  import LevelMeter from '../ui/LevelMeter.svelte';
  import { hint } from '../ui/hint.svelte';

  let { tracks, trackId, transport, masterDb, busy, onSelect, onAct, onMixPreview, onOpenMixer, onClose }: {
    tracks: Track[];
    trackId: number | null;
    transport: Transport;
    masterDb: number;
    busy: boolean;
    onSelect: (track: Track) => void;
    onAct: (action: StudioAction) => Promise<boolean>;
    onMixPreview: (track: number, mix: Mix) => void;
    onOpenMixer: () => void;
    onClose: () => void;
  } = $props();

  let previewDb = $state<Record<number, number>>({});
  let masterPreview = $state<number | null>(null);
  const shownMaster = $derived(masterPreview ?? masterDb);
  const fillOf = (db: number) => `${Math.min(100, Math.max(0, ((db + 60) / 66) * 100)).toFixed(1)}%`;
  const formatLufs = (lufs: number | null) => lufs != null && Number.isFinite(lufs) && lufs > -70 ? lufs.toFixed(1) : '−∞';

  function shownDb(track: Track) {
    return previewDb[track.id] ?? track.mix.db;
  }

  function updateTrackDb(track: Track, db: number) {
    previewDb = { ...previewDb, [track.id]: db };
    onMixPreview(track.id, { ...track.mix, db });
  }

  async function commitTrackDb(track: Track, db: number) {
    const next = { ...previewDb };
    delete next[track.id];
    previewDb = next;
    if (!await onAct({ kind: 'mix', track: track.id, mix: { ...track.mix, db } })) {
      onMixPreview(track.id, track.mix);
    }
  }

  function cancelTrackDb(track: Track) {
    if (!(track.id in previewDb)) return;
    const next = { ...previewDb };
    delete next[track.id];
    previewDb = next;
    onMixPreview(track.id, track.mix);
  }
</script>

<section class="quick-mixer panel" aria-label="底部快捷混音">
  <header class="qm-head">
    <span class="qm-title"><Icon name="sliders" size={13} />快捷混音</span>
    <span class="qm-count">{tracks.length} 条轨道</span>
    <div class="qm-actions">
      <button type="button" class="plain" onclick={onOpenMixer}>完整调音台</button>
      <button type="button" class="icon-btn qm-close" aria-label="收起快捷混音" onclick={onClose}>
        <Icon name="close" size={12} />
      </button>
    </div>
  </header>
  <div class="qm-body">
    <div class="qm-strips">
      {#each tracks as track, index (track.id)}
        {@const db = shownDb(track)}
        {@const label = track.name || (track.kind === 'bus' ? 'Bus ' : track.kind === 'audio' ? '音频轨 ' : 'MIDI 轨 ') + (index + 1)}
        <div class="qm-strip" class:selected={track.id === trackId} class:bus={track.kind === 'bus'} data-track-color={index % 6}
          style:--track-accent={track.color ? '#' + track.color.toString(16).padStart(6, '0') : undefined}>
          <div class="qm-accent" aria-hidden="true"></div>
          <button type="button" class="qm-name" title={label} onclick={() => onSelect(track)}>
            <span>{label}</span>
            <small class="mono">{track.kind === 'bus' ? 'BUS' : track.kind === 'audio' ? 'AUD' : 'MID'}</small>
          </button>
          <div class="qm-fader-row">
            <input type="range" class="fill-range" min="-60" max="6" value={db} disabled={busy}
              style:--fill={fillOf(db)} aria-label={`${label} 音量`} aria-valuetext={`${db} dB`}
              oninput={(event) => updateTrackDb(track, event.currentTarget.valueAsNumber)}
              onpointercancel={() => cancelTrackDb(track)}
              onchange={(event) => void commitTrackDb(track, event.currentTarget.valueAsNumber)} />
            <output class="mono">{db} dB</output>
          </div>
          <LevelMeter value={track.peak} orientation="horizontal" segments={12} label={`${label} 电平`} />
          <div class="qm-controls">
            <button type="button" class="qm-ms mute" disabled={busy} aria-label={`${label} 静音`} aria-pressed={track.mix.muted}
              onclick={() => void onAct({ kind: 'mix', track: track.id, mix: { ...track.mix, muted: !track.mix.muted } })}>M</button>
            <button type="button" class="qm-ms solo" disabled={busy} aria-label={`${label} 独奏`} aria-pressed={track.mix.solo}
              onclick={() => void onAct({ kind: 'mix', track: track.id, mix: { ...track.mix, solo: !track.mix.solo } })}>S</button>
            <button type="button" class="qm-fx" aria-label={`${label} 效果链`}
              use:hint={{ title: `${label} · 效果链`, detail: '在右侧检查器查看并编辑该轨效果链' }}
              onclick={() => onSelect(track)}>FX{track.effects.length ? ' ' + track.effects.length : ''}</button>
          </div>
        </div>
      {/each}
    </div>
    <div class="qm-master" aria-label="主输出快捷控制">
      <div class="qm-master-head">
        <strong>主输出</strong>
        <span class="mono">{formatLufs(transport.masterLufs)} LUFS</span>
      </div>
      <div class="qm-fader-row">
        <input type="range" class="fill-range" min="-60" max="6" value={shownMaster} disabled={busy}
          style:--fill={fillOf(shownMaster)} aria-label="主输出音量" aria-valuetext={`${shownMaster} dB`}
          oninput={(event) => { masterPreview = event.currentTarget.valueAsNumber; }}
          onchange={(event) => { masterPreview = null; void onAct({ kind: 'set_master', db: event.currentTarget.valueAsNumber }); }} />
        <output class="mono">{shownMaster} dB</output>
      </div>
      <div class="qm-stereo">
        <LevelMeter value={transport.peakLeft} orientation="horizontal" segments={12} label="左声道" />
        <LevelMeter value={transport.peakRight} orientation="horizontal" segments={12} label="右声道" />
      </div>
    </div>
  </div>
</section>

<style>
  .quick-mixer { display: grid; grid-template-rows: auto minmax(0, 1fr); min-height: 0; overflow: hidden; margin-top: 6px; }
  .qm-head { display: flex; align-items: center; gap: 8px; padding: 3px 10px; border-bottom: 1px solid var(--line-soft); background: var(--panel); font-size: 12px; }
  .qm-title { display: inline-flex; align-items: center; gap: 5px; font-weight: 600; color: var(--ink); }
  .qm-count { color: var(--subtle); font-size: 11.5px; }
  .qm-actions { margin-left: auto; display: inline-flex; align-items: center; gap: 4px; }
  .qm-actions button { min-height: 22px; padding: 1px 7px; font-size: 11.5px; }
  .qm-close { min-width: 22px; padding-inline: 4px; border-color: transparent; background: transparent; color: var(--subtle); }
  .qm-body { display: grid; grid-template-columns: minmax(0, 1fr) 172px; min-height: 0; }
  .qm-strips { display: flex; align-items: stretch; gap: 6px; padding: 6px 8px; overflow-x: auto; overflow-y: hidden; }
  .qm-strip { position: relative; flex: 0 0 144px; display: grid; gap: 5px; padding: 7px 8px 6px; border: 1px solid var(--line-soft); border-radius: 6px; background: var(--panel); align-content: start; }
  .qm-strip.bus { background: var(--canvas); }
  .qm-strip.selected { border-color: var(--selection-line); background: var(--selection); }
  .qm-accent { position: absolute; inset: 0 0 auto 0; height: 2.5px; border-radius: 6px 6px 0 0; background: var(--track-accent, var(--brand)); opacity: 0.82; }
  .qm-name { display: flex; align-items: center; justify-content: space-between; gap: 4px; min-height: 22px; padding: 0; border: 0; background: transparent; font-size: 12px; font-weight: 600; text-align: left; }
  .qm-name:hover:enabled { background: transparent; border-color: transparent; color: var(--brand-text); }
  .qm-name span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .qm-name small { flex: none; font-size: 9.5px; color: var(--subtle); padding: 0 3px; border-radius: 3px; background: var(--canvas); border: 1px solid var(--line-soft); }
  .qm-fader-row { display: grid; grid-template-columns: minmax(0, 1fr) 42px; align-items: center; gap: 5px; }
  .qm-fader-row output { font-size: 11px; color: var(--subtle); text-align: right; white-space: nowrap; }
  .qm-controls { display: flex; align-items: center; gap: 4px; }
  .qm-ms { min-width: 24px; min-height: 21px; padding: 0 5px; font-size: 11px; font-weight: 600; }
  .qm-ms.mute[aria-pressed="true"] { background: color-mix(in srgb, var(--warning) 20%, transparent); border-color: var(--warning); color: var(--warning); }
  .qm-ms.solo[aria-pressed="true"] { background: var(--selection); border-color: var(--focus); color: var(--brand-text); }
  .qm-fx { margin-left: auto; min-height: 21px; padding: 0 6px; font-size: 11px; color: var(--subtle); }
  .qm-master { display: grid; align-content: center; gap: 6px; padding: 6px 10px; border-left: 1px solid var(--line); background: var(--panel); }
  .qm-master-head { display: flex; align-items: baseline; justify-content: space-between; gap: 6px; font-size: 12px; }
  .qm-master-head span { font-size: 10.5px; color: var(--subtle); }
  .qm-stereo { display: grid; gap: 3px; }
  .qm-strip :global(.led-meter.horizontal), .qm-stereo :global(.led-meter.horizontal) { height: 5px; padding: 1px; gap: 1px; }
</style>
