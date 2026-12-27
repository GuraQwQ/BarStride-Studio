<script lang="ts">
  import type { Mix, StudioAction, Track } from '../studio';
  import PeakMeter from './PeakMeter.svelte';
  import Knob from '../ui/Knob.svelte';
  import LevelMeter from '../ui/LevelMeter.svelte';
  import { hint } from '../ui/hint.svelte';

  let { track, referenceDb, peak, busy, onAct, onMixPreview, compact = false, strip = false }: {
    track: Track;
    peak?: number;
    referenceDb?: number;
    busy: boolean;
    onAct: (action: StudioAction) => Promise<boolean>;
    onMixPreview: (track: number, mix: Mix) => void;
    strip?: boolean;
    compact?: boolean;
  } = $props();

  let write = $state<'read'|'touch'|'latch'>('read');
  let writing = $state<'volume'|'pan'>();
  let held = $state(0);
  const currentPeak = $derived(peak ?? track.peak);
  $effect(() => {
    if (strip && currentPeak > held) held = currentPeak;
  });
  let dbPreview = $state<number | null>(null);
  let panPreview = $state<number | null>(null);
  let dbCancelled = false;

  const shownDb = $derived(dbPreview ?? track.mix.db);
  const shownPan = $derived(panPreview ?? track.mix.pan);
  const dbFill = $derived(`${Math.min(100, Math.max(0, ((shownDb + 60) / 66) * 100)).toFixed(1)}%`);

  function formatPan(v: number) {
    const rounded = Math.round(v);
    if (rounded === 0) return 'C';
    return rounded < 0 ? `L${Math.abs(rounded)}` : `R${rounded}`;
  }

  function mix(changes: Partial<Mix>) {
    return onAct({ kind: 'mix', track: track.id, mix: { ...track.mix, ...changes } });
  }

  function preview(parameter: 'db' | 'pan', value: number) {
    if (parameter === 'db') {
      dbCancelled = false;
      dbPreview = value;
    } else panPreview = value;
    if (write === 'read') onMixPreview(track.id, { ...track.mix, [parameter]: value });
    else {
      writing=parameter==='db'?'volume':'pan';
      void onAct({kind:'write_automation',track:track.id,target:{kind:writing},mode:write,value,release:false});
    }
  }

  async function commit(parameter: 'db' | 'pan', value: number) {
    if (parameter === 'db' && dbCancelled) {
      dbCancelled = false;
      return;
    }
    if (write !== 'read') await onAct({kind:'write_automation',track:track.id,target:{kind:parameter==='db'?'volume':'pan'},mode:write,value,release:true});
    else if (value === track.mix[parameter]) onMixPreview(track.id, track.mix);
    else if (!await mix({ [parameter]: value })) onMixPreview(track.id, track.mix);
    writing=undefined;
    if (parameter === 'db') dbPreview = null;
    else panPreview = null;
  }

  function cancelPreview() {
    if (dbPreview !== null) dbCancelled = true;
    dbPreview = panPreview = null;
    if (write === 'read') onMixPreview(track.id, track.mix);
    else if (writing) void onAct({kind:'finish_automation',cancel:true,track:track.id,target:{kind:writing}});
    writing=undefined;
  }

  async function resetDb() {
    if (busy) return;
    dbCancelled = false;
    dbPreview = null;
    if (write !== 'read') {
      await commit('db', 0);
      return;
    }
    if (track.mix.db === 0) {
      onMixPreview(track.id, track.mix);
      return;
    }
    onMixPreview(track.id, { ...track.mix, db: 0 });
    if (!await mix({ db: 0 })) onMixPreview(track.id, track.mix);
  }
</script>

<div class="track-mix" class:strip class:compact>
  {#if strip}
    <select class="write-mode" class:reading={write==='read'} aria-label="自动化录制模式" use:hint={{ title: '自动化录制模式', detail: 'Read 读取 · Touch 触控写入 · Latch 保持写入' }} bind:value={write} disabled={busy}>
      <option value="read">Read</option><option value="touch">Touch</option><option value="latch">Latch</option>
    </select>
    <div class="strip-pan">
      <Knob
        label="声像"
        value={shownPan}
        min={-100}
        max={100}
        step={1}
        defaultValue={0}
        bipolar
        size={34}
        disabled={busy}
        format={formatPan}
        tip={{ title: '声像定位 (Pan)', detail: '控制轨道在左右立体声声场中的位置（双击居中）' }}
        onPreview={v => preview('pan', v)}
        onCommit={v => void commit('pan', v)}
        onCancel={cancelPreview}
      />
    </div>
    <div class="strip-fader-area">
      {#if compact}
        <div class="references" aria-hidden="true">
          {#each [0,-6,-12,-18,-24,-36,-48] as mark}
            <i class:unity={mark===0} style:bottom={(mark+60)*100/66+'%'}></i>
          {/each}
        </div>
      {/if}
      <div class="fader-col">
        <div class="fader-slot">
          <input type="range" class="fader-range" min="-60" max="6" value={shownDb} disabled={busy}
            style:--fill={dbFill}
            aria-label="音量" aria-valuetext={`${shownDb} dB`} aria-orientation="vertical"
            use:hint={{ title: '轨道推子', detail: `当前音量 ${shownDb} dB（范围 -60 至 +6 dB · 双击归零）` }}
            oninput={(event) => preview('db', event.currentTarget.valueAsNumber)}
            onpointercancel={cancelPreview}
            onkeydown={(event) => {
              if (event.key === 'Escape' && dbPreview !== null) {
                event.preventDefault();
                event.stopPropagation();
                cancelPreview();
                event.currentTarget.blur();
              }
            }}
            ondblclick={() => void resetDb()}
            onchange={(event) => void commit('db', event.currentTarget.valueAsNumber)} />
        </div>
      </div>
      <PeakMeter peak={currentPeak} {held} scale={!compact} label="轨道电平" />
    </div>
    <div class="readings mono">
      <output class:changed={referenceDb != null && referenceDb !== shownDb} title={referenceDb == null ? undefined : 'A ' + referenceDb + ' dB · B ' + shownDb + ' dB'}>{shownDb} dB</output>
      <button type="button" class="peak plain" class:limit={held >= 1} onclick={() => held = currentPeak}
        use:hint={{ title: held >= 1 ? '峰值达到满幅' : '峰值保持', detail: '自打开调音台以来的最高读数（dBFS），点击重置' }}
        aria-label="重置轨道峰值保持">{held >= 1 ? '≥0' : held > 0.0000316 ? (20 * Math.log10(held)).toFixed(1) : '−∞'}</button>
    </div>
    <div class="ms-row">
      <button type="button" class="ms-btn mute" disabled={busy} aria-label="静音" aria-pressed={track.mix.muted}
        use:hint={{ title: '静音 (Mute)', detail: '暂时关闭该通道的声音输出' }}
        onclick={() => mix({ muted: !track.mix.muted })}>M</button>
      <button type="button" class="ms-btn solo" disabled={busy} aria-label="独奏" aria-pressed={track.mix.solo}
        use:hint={{ title: '独奏 (Solo)', detail: '仅聆听当前独奏通道，隔离其他未独奏轨道' }}
        onclick={() => mix({ solo: !track.mix.solo })}>S</button>
    </div>
  {:else}
    <div class="inspector-mix-top">
      <label class="gain-line fader">
        <span>音量</span>
        <span class="fader-slot">
          <input type="range" class="fill-range" min="-60" max="6" value={shownDb} disabled={busy}
            style:--fill={dbFill}
            aria-label="音量" aria-valuetext={`${shownDb} dB`}
            use:hint={{ title: '轨道音量', detail: `当前音量 ${shownDb} dB（双击归零 0 dB）` }}
            oninput={(event) => preview('db', event.currentTarget.valueAsNumber)}
            onpointercancel={cancelPreview}
            onkeydown={(event) => {
              if (event.key === 'Escape' && dbPreview !== null) {
                event.preventDefault();
                event.stopPropagation();
                cancelPreview();
                event.currentTarget.blur();
              }
            }}
            ondblclick={() => void resetDb()}
            onchange={(event) => void commit('db', event.currentTarget.valueAsNumber)} />
        </span>
        <output class="mono">{shownDb} dB</output>
      </label>
      <div class="inspector-pan-ms">
        <Knob
          label="声像"
          value={shownPan}
          min={-100}
          max={100}
          step={1}
          defaultValue={0}
          bipolar
          size={30}
          disabled={busy}
          format={formatPan}
          tip={{ title: '声像定位 (Pan)', detail: '调节轨道在左右声场中的位置（双击居中）' }}
          onPreview={v => preview('pan', v)}
          onCommit={v => void commit('pan', v)}
          onCancel={cancelPreview}
        />
        <div class="ms-stack">
          <div class="ms-row">
            <button type="button" class="ms-btn mute" disabled={busy} aria-label="静音" aria-pressed={track.mix.muted}
              use:hint={{ title: '静音 (Mute)', detail: '暂时关闭当前轨道的声音输出' }}
              onclick={() => mix({ muted: !track.mix.muted })}>M</button>
            <button type="button" class="ms-btn solo" disabled={busy} aria-label="独奏" aria-pressed={track.mix.solo}
              use:hint={{ title: '独奏 (Solo)', detail: '仅聆听当前独奏轨道' }}
              onclick={() => mix({ solo: !track.mix.solo })}>S</button>
          </div>
          <div class="inspector-meter" use:hint={{ title: '轨道实时电平', detail: '分段 LED 实时显示轨道输出峰值（绿正常 · 黄预警 · 红达满幅）' }}>
            <LevelMeter value={currentPeak} orientation="horizontal" segments={16} label="轨道电平" />
          </div>
        </div>
      </div>
    </div>
  {/if}
</div>

<style>
  .write-mode { width: 100%; min-height: 22px; font-size: 11px; padding: 1px 22px 1px 6px; background-position: right 10px center, right 6px center; }
  .track-mix { display: grid; gap: 8px; min-width: 0; }
  .inspector-mix-top { display: grid; gap: 10px; min-width: 0; }
  .gain-line { display: flex; align-items: center; gap: 8px; min-width: 0; color: var(--subtle); font-size: 12px; }
  .gain-line output { min-width: 44px; text-align: right; color: var(--ink); font-size: 11.5px; }
  .fader-slot { min-width: 0; flex: 1; display: flex; align-items: center; }
  .fader-slot input { width: 100%; min-width: 0; }
  .inspector-pan-ms {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr);
    align-items: center;
    gap: 12px;
    padding: 6px 8px;
    border-radius: 7px;
    background: var(--canvas);
    border: 1px solid var(--line-soft);
  }
  .ms-stack { display: grid; align-content: center; gap: 7px; min-width: 0; }
  .ms-row { display: grid; grid-template-columns: 1fr 1fr; gap: 5px; }
  .ms-btn {
    min-height: 24px;
    padding: 0 6px;
    font: 700 11px var(--mono);
    border-radius: 5px;
    color: var(--subtle);
    background: var(--paper);
    border: 1px solid var(--line);
  }
  .ms-btn.mute[aria-pressed="true"] {
    background: var(--chip-warning-bg);
    border-color: color-mix(in srgb, var(--warning) 52%, transparent);
    color: var(--chip-warning-ink);
  }
  .ms-btn.solo[aria-pressed="true"] {
    background: var(--selection);
    border-color: var(--focus);
    color: var(--brand-text);
  }
  .inspector-meter { width: 100%; }

  /* 调音台垂直通道条 */
  .strip {
    display: grid;
    justify-items: center;
    gap: 8px;
  }
  .strip-pan { display: grid; place-items: center; }
  .strip-fader-area {
    position:relative;
    display: grid;
    grid-template-columns: 28px auto;
    align-items: center;
    gap: 6px;
    height: var(--fader-length);
  }
  .fader-col { position: relative; width: 28px; height: var(--fader-length); }
  .strip .fader-slot { position: relative; width: 100%; height: 100%; }
  .strip .fader-slot input {
    position: absolute;
    inset: 50% auto auto 50%;
    width: var(--fader-length);
    margin: 0;
    transform: translate(-50%, -50%) rotate(-90deg);
  }
  .readings { display: flex; justify-content: center; align-items: center; gap: 4px; font-size: 11px; }
  .readings .peak { background: var(--canvas); border-radius: 4px; min-height: 20px; padding: 2px 4px; color: var(--subtle); font: inherit; }
  .readings .limit { color: var(--danger); font-weight: 700; }
  .strip .ms-row { width: 100%; }
  .strip.compact { gap: 6px; grid-template-columns:minmax(0,1fr); }
  .compact .strip-pan :global(.knob-label) { display:none; }
  .compact .strip-pan :global(.knob-val) { font-size:12px; color:var(--ink); }
  .compact .strip-fader-area { width:100%; justify-content:center; }
  .references { position:absolute; inset:7px -4px; pointer-events:none; }
  .references i { position:absolute; width:100%; border-top:1px solid var(--line); }
  .references .unity { border-color:var(--line-strong); }
  .compact .write-mode.reading:not(:hover) { color:var(--subtle); background-color:transparent; border-color:transparent; }
  .strip .readings output { font-size:12px; font-weight:600; }
  .strip .readings .changed { color:var(--brand-text); text-decoration:underline; text-underline-offset:3px; }
  .compact .readings .peak { background:transparent; border-color:transparent; font-size:11.5px; }
  .compact .write-mode { padding-inline:3px; background-image:none; text-align:center; font-size:11px; cursor:pointer; }
  .compact .strip-fader-area { gap:4px; }
  .compact .readings { flex-direction:column; gap:2px; font-size:11px; }
  .compact .readings output { white-space:nowrap; }
  .compact .readings .peak { min-width:42px; }
  .compact .ms-row { gap:3px; }
  .compact .ms-btn { padding:0; min-width:24px; min-height:26px; font-size:11px; }
</style>
