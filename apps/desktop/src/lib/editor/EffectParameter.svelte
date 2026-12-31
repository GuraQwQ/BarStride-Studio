<script lang="ts">
  import { onDestroy } from 'svelte';
  import { createThrottledPreview, pluginPhysical, pluginValue, studio, type PluginParameter, type Snapshot, type StudioAction } from '../studio';

  let { item, parameters, busy, onAct }: {
    item: PluginParameter; parameters: NonNullable<Snapshot['pluginParameters']>;
    busy: boolean; onAct: (action: StudioAction) => void | Promise<boolean>;
  } = $props();
  const semantics: Record<string, string> = {
    low_freq:'低段分频', high_freq:'高段分频', low_threshold:'低频阈值', mid_threshold:'中频阈值', high_threshold:'高频阈值',
    low_ratio:'低段压缩比', mid_ratio:'中段压缩比', high_ratio:'高段压缩比', makeup:'补偿', listen:'单听', reduction:'最大衰减',
    sustain:'延音', speed:'速度', output:'输出', space:'空间', pre_delay:'预延迟', mid_gain:'中置增益', side_gain:'侧向增益',
    balance:'平衡', bass_mono:'低频单声道', left_delay:'左延迟', right_delay:'右延迟', invert_left:'左反相', invert_right:'右反相',
    input:'输入', output_release:'限峰释放',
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
  const label = $derived.by(() => {
    const fx = parameters.profile.builtin;
    if (!fx || !item.role) return item.name;
    if (fx === 'transient_shaper' && item.role === 'attack') return '瞬态增益';
    if (fx === 'de_esser') {
      if (item.role === 'threshold') return '齿音阈值';
      if (item.role === 'frequency') return '齿音频率';
    }
    return semantics[item.role] ?? item.name;
  });
  let preview = $state<number>();
  let cancelled = false;
  const ratio = $derived(preview ?? item.value);
  const physical = $derived(pluginPhysical(item, ratio));
  const disabled = $derived(busy || !item.writable);

  const paramPreview = createThrottledPreview<number | null>(
    value => studio.previewPluginParameter(parameters.track, parameters.instrument, parameters.effectId ?? null, item.index, value),
    32,
  );

  function startPreview(next: number) {
    cancelled = false;
    preview = next;
    paramPreview.preview(next);
  }

  function cancelPreview() {
    if (preview === undefined) return;
    cancelled = true;
    preview = undefined;
    paramPreview.immediate(null);
  }

  function set(value: number, unit?: string) {
    paramPreview.clear();
    preview = undefined;
    if (unit === undefined && Math.abs(value - item.value) < 0.0005) {
      paramPreview.immediate(null);
      return;
    }
    const result = onAct({ kind: 'set_plugin_parameter', track: parameters.track, instrument: parameters.instrument,
      effectId: parameters.effectId ?? undefined, parameter: item.index, value, unit });
    if (result && typeof (result as Promise<boolean>).then === 'function') {
      void (result as Promise<boolean>).then(ok => {
        if (ok === false) paramPreview.immediate(null);
      });
    }
  }

  onDestroy(() => {
    if (preview !== undefined) paramPreview.immediate(null);
    else paramPreview.clear();
  });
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
    oninput={event => startPreview(event.currentTarget.valueAsNumber)}
    onpointercancel={cancelPreview}
    onkeydown={event => {
      if (event.key === 'Escape' && preview !== undefined) {
        event.preventDefault();
        event.stopPropagation();
        cancelPreview();
        event.currentTarget.blur();
      }
    }}
    onchange={event => {
      if (cancelled) {
        cancelled = false;
        event.currentTarget.value = String(item.value);
        return;
      }
      set(event.currentTarget.valueAsNumber);
    }} />
</div>

<style>
  .parameter { display: grid; grid-template-columns: minmax(0, 1fr) auto auto; align-items: center; gap: 4px; font-size: 12px; }
  span, output { overflow-wrap: anywhere; }
  output { grid-column: 2 / -1; max-width: 100px; }
  input[type=number] { width: 82px; min-width: 0; padding: 2px 4px; font-variant-numeric: tabular-nums; }
  input[type=range] { grid-column: 1 / -1; width: 100%; min-width: 0; margin-inline: 0; }
</style>
