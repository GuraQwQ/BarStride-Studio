<script lang="ts">
  import { pluginPhysical, pluginValue, type PluginParameter, type Snapshot, type StudioAction } from '../studio';

  let { item, parameters, busy, onAct }: {
    item: PluginParameter; parameters: NonNullable<Snapshot['pluginParameters']>;
    busy: boolean; onAct: (action: StudioAction) => void;
  } = $props();
  const semantics: Record<string, string> = {
    frequency: '截止频率', threshold: '压缩阈值', ratio: '压缩比', attack: '启动时间', release: '释放时间',
    'output gain': '输出增益', 'input gain': '输入增益', ceiling: '峰值上限', time: '延迟时间',
    feedback: '回授量', 'mix proportion': '干湿比例', 'room size': '房间大小', damping: '高频阻尼',
    'wet level': '湿声电平', 'dry level': '干声电平', width: '立体声宽度', rate: '调制速率',
    depth: '调制深度', mix: '干湿比例', drive: '驱动增益',
    'Low-pass freq': '低频 · 频率', 'Low-pass gain': '低频 · 增益', 'Low-pass Q': '低频 · Q',
    'Mid freq 1': '中频 1 · 频率', 'Mid gain 1': '中频 1 · 增益', 'Mid Q 1': '中频 1 · Q',
    'Mid freq 2': '中频 2 · 频率', 'Mid gain 2': '中频 2 · 增益', 'Mid Q 2': '中频 2 · Q',
    'High-pass freq': '高频 · 频率', 'High-pass gain': '高频 · 增益', 'High-pass Q': '高频 · Q',
  };
  const label = $derived(parameters.profile.source === 'builtin' && item.role ? semantics[item.role] ?? item.name : item.name);
  let preview = $state<number>();
  const ratio = $derived(preview ?? item.value);
  const physical = $derived(pluginPhysical(item, ratio));
  const disabled = $derived(busy || !item.writable);
  function set(value: number, unit?: string) {
    preview = undefined;
    onAct({ kind: 'set_plugin_parameter', track: parameters.track, instrument: parameters.instrument,
      effectId: parameters.effectId ?? undefined, parameter: item.index, value, unit });
  }
</script>

<div class="parameter">
  <span title={item.name}>{label}</span>
  {#if physical != null && item.unit}
    <input type="number" aria-label={label + ' ' + item.unit} min={item.physical_min} max={item.physical_max} step="any"
      value={Math.min(item.physical_max!, Math.max(item.physical_min!, Number(physical.toFixed(4))))} {disabled}
      onchange={event => {
        const input = event.currentTarget;
        if (input.value && input.reportValidity()) set(input.valueAsNumber, item.unit);
        else input.value = String(physical);
      }} />
    <span>{item.unit}</span>
  {:else}
    <output>{preview == null && item.display || pluginValue(item, ratio)}</output>
  {/if}
  <input type="range" aria-label={label} aria-valuetext={pluginValue(item, ratio)} class="fill-range"
    min="0" max="1" step={item.steps && item.steps > 1 ? 1 / (item.steps - 1) : 0.001}
    style:--fill={ratio * 100 + '%'} value={ratio} {disabled}
    oninput={event => preview = event.currentTarget.valueAsNumber} onpointercancel={() => preview = undefined}
    onchange={event => set(event.currentTarget.valueAsNumber)} />
</div>

<style>
  .parameter { display: grid; grid-template-columns: minmax(0, 1fr) auto auto; align-items: center; gap: 4px; font-size: 12px; }
  span, output { overflow-wrap: anywhere; }
  output { grid-column: 2 / -1; max-width: 100px; }
  input[type=number] { width: 82px; min-width: 0; padding: 2px 4px; font-variant-numeric: tabular-nums; }
  input[type=range] { grid-column: 1 / -1; width: 100%; min-width: 0; margin-inline: 0; }
</style>
