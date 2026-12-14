<script lang="ts">
  import type { PluginInfo, StudioAction, Track, TrackEffect } from '../studio';

  let { track, effect, tracks, busy, onAct, pluginInfo = [] }: {
    track: number;
    effect: TrackEffect;
    tracks: Track[];
    busy: boolean;
    onAct: (action: StudioAction) => Promise<boolean>;
    pluginInfo?: PluginInfo[];
  } = $props();

  const inputs = $derived(pluginInfo.find(info => info.track === track && info.slot === effect.id)?.inputs ?? []);
  const ports = $derived(effect.type === 'builtin'
    ? effect.effect === 'compressor' ? [{ port: 1, name: '检测输入' }] : []
    : inputs.some(bus => bus.port === 0 && bus.channels === 2)
      ? inputs.filter(bus => bus.port > 0 && [1, 2].includes(bus.channels)) : []);
  const sources = $derived(tracks.filter(item => item.id !== track));
  const current = $derived(effect.sidechain);
  const selected = $derived(current ? current.port + '/' + current.source : '');

  async function change(select: HTMLSelectElement) {
    const [port, source] = select.value.split('/').map(Number);
    if (!await onAct({ kind: 'set_sidechain', track, effectId: effect.id, sidechain: source ? { source, port } : null })) {
      select.value = selected;
    }
  }
</script>

{#if current || (ports.length && sources.length)}
  <label>侧链
    <select value={selected} disabled={busy} aria-label={'效果器 #' + effect.id + ' 侧链来源'} onchange={event => change(event.currentTarget)}>
      <option value="">断开</option>
      {#if current && !ports.some(bus => bus.port === current?.port)}
        <option value={selected} disabled>#{current.source} → 端口 {current.port}（离线）</option>
      {/if}
      {#each ports as bus (bus.port)}
        <optgroup label={bus.name || '输入 ' + bus.port}>
          {#each sources as item (item.id)}
            <option value={bus.port + '/' + item.id}>{item.name || '轨道 #' + item.id}{ports.length > 1 ? ' → ' + bus.port : ''}</option>
          {/each}
        </optgroup>
      {/each}
    </select>
  </label>
{/if}

<style>
  label { display: flex; min-width: 0; align-items: center; gap: 6px; margin-block: 4px; color: var(--subtle); }
  select { flex: 1; min-width: 0; }
</style>
