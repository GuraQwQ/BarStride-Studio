<script lang="ts">
  import { beatPosition, pluginValue } from '../studio';
  import EffectParameter from './EffectParameter.svelte';
  import type { Snapshot, StudioAction, Track, Timeline } from '../studio';

  let { track, parameters, tick, timeline, busy, onAct }: {
    track: Track; parameters: NonNullable<Snapshot['pluginParameters']>;
    tick: number; timeline: Timeline; busy: boolean; onAct: (action: StudioAction) => void;
  } = $props();
  let selected = $state<number | null>(null);
  const item = $derived(parameters.items.find(parameter => parameter.index === selected) ?? parameters.items[0]);
  const points = $derived(track.automation?.find(lane => (lane.effect_id ?? null) === parameters.effectId && lane.parameter === item?.index)?.points ?? []);
  const step = $derived(item?.steps && item.steps > 1 ? 1 / (item.steps - 1) : 0.001);
  let automationValue = $state<number | null>(null);

  function displayValue(value: number) {
    return pluginValue(item, value);
  }

  function setPoint() {
    if (!item) return;
    const at = Math.max(0, Math.round(tick));
    const point = { ...points.find(existing => existing.tick === at), tick: at, value: Math.round((automationValue ?? item.value) * 1_000_000) };
    save([...points.filter(existing => existing.tick !== point.tick), point].sort((a, b) => a.tick - b.tick));
  }
  function save(next: { tick: number; value: number }[]) {
    if (item) onAct({ kind: 'set_param_automation', reference: { track: track.id,
      target: { kind: 'plugin', effect_id: parameters.effectId ?? undefined, parameter: item.index } }, points: next });
  }
</script>

<section class="parameter-editor" aria-label="插件参数与自动化">
  <h3>{parameters.instrument ? '乐器参数' : '效果参数'}</h3>
  <small title={parameters.profile.profile_id}>{({builtin:'内置档案',user:'用户档案',host:'宿主参数',unavailable:'参数不可用'})[parameters.profile.source]}{item?.role ? ` · ${item.role}` : ''}</small>
  {#if parameters.profile.warning}<small>{parameters.profile.warning}</small>{/if}
  {#if item}
    <label>参数 <select value={item.index} onchange={(event) => { selected = Number(event.currentTarget.value); automationValue = null; }}>
      {#each parameters.items as parameter (parameter.index)}<option value={parameter.index}>{parameter.name || `参数 ${parameter.index + 1}`}</option>{/each}
    </select></label>
    {#key item.index}<EffectParameter {item} {parameters} {busy} {onAct} />{/key}
    {#if item.start_display && item.end_display}
      <small>宿主显示范围 {item.start_display} → {item.end_display}{item.parameter_id ? ` · 参数 ID ${item.parameter_id}` : ''}</small>
    {/if}
    <details>
      <summary>自动化 · {points.length} 个点</summary>
      {#if item.automatable}
        <label>目标值 <input type="range" min="0" max="1" {step} value={automationValue ?? item.value} oninput={(event) => { automationValue = event.currentTarget.valueAsNumber; }} />
          <output class="mono">{displayValue(automationValue ?? item.value)}</output></label>
        <button disabled={busy} onclick={setPoint}>在 {beatPosition(tick, timeline)} 写入点</button>
      {:else}<small>宿主将此参数标为不可自动化。</small>{/if}
      <ul>
        {#each points as point (point.tick)}
          <li><span class="mono">{beatPosition(point.tick, timeline)} · {displayValue(point.value / 1_000_000)}</span>
            <button disabled={busy} onclick={() => save(points.filter(item => item.tick !== point.tick))}>移除</button></li>
        {/each}
      </ul>
    </details>
  {:else}
    <p>该插件没有公开参数。</p>
  {/if}
</section>

<style>
  .parameter-editor { display: grid; gap: 6px; min-width: 0; margin-top: 6px; }
  label { display: flex; align-items: center; gap: 6px; }
  select, input { flex: 1; min-width: 0; }
  summary { cursor: pointer; margin-bottom: 6px; }
  output { flex-shrink: 0; }
  ul { list-style: none; padding: 0; margin: 4px 0; max-height: 120px; overflow: auto; }
  li { display: flex; align-items: center; justify-content: space-between; gap: 4px; margin-top: 4px; }
  small { color: var(--subtle); overflow-wrap: anywhere; }
</style>
