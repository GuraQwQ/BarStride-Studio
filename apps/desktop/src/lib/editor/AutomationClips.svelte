<script lang="ts">
  import { beatPosition, type AutomationClip, type AutomationClipEdit, type AutomationPoint,
    type ParamRef, type StudioAction, type Timeline, type Track } from '../studio';

  let { clips, reference, points, tracks, timeline, start, describe, onAct, disabled }: {
    clips: AutomationClip[]; reference: ParamRef; points: AutomationPoint[]; tracks: Track[]; timeline: Timeline;
    start: number; describe: (value: number) => string; onAct: (action: StudioAction) => void; disabled: boolean;
  } = $props();
  let name = $state('');
  let selected = $state<number>();
  let low = $state(0);
  let high = $state(100);
  const clip = $derived(clips.find(c => c.id === selected) ?? clips.at(-1));
  const valid = $derived([low, high].every(v => Number.isFinite(v) && v >= 0 && v <= 100));
  function send(edit: AutomationClipEdit) {
    onAct({ kind: 'automation_clip', edit });
  }
  function place(linked: boolean) {
    if (clip && valid) send({ op: 'place', id: clip.id, reference, start, linked,
      low: Math.round(low * 10000), high: Math.round(high * 10000) });
  }
  function label({ track, target }: ParamRef) {
    const owner = track ? tracks.find(t => t.id === track)?.name || `轨道 #${track}` : '主输出';
    const parameter = target.kind === 'plugin' ? `${target.effect_id ? '效果 #' + target.effect_id : '乐器'} · 参数 ${target.parameter}`
      : target.kind === 'macro' ? `宏 ${target.id}` : target.kind === 'bypass' ? `旁路 #${target.effect_id}`
      : target.kind === 'send' ? `发送 #${target.bus}` : ({ volume: '音量', pan: '声像', mute: '静音' })[target.kind];
    return owner + ' · ' + parameter;
  }
</script>

<details>
  <summary>包络片段 · {clips.length}</summary>
  <div class="controls">
    <small>选点或整条曲线 · {points.length} 点</small>
    <div>
      <input aria-label="新包络片段名称" placeholder="片段名" maxlength="64" bind:value={name} />
      <button disabled={disabled || points.length < 2 || !name.trim()} onclick={() => {
        send({ op: 'save', name, points }); selected = undefined;
      }}>保存</button>
    </div>
    {#if clip}
      <select aria-label="已保存的包络片段" value={clip.id} onchange={e => selected = Number(e.currentTarget.value)}>
        {#each clips as c (c.id)}<option value={c.id}>{c.name} · #{c.id}</option>{/each}
      </select>
      <small>{clip.points.length} 点 · {clip.points.at(-1)?.tick} tick</small>
      <label>0% → <input type="number" min="0" max="100" step="any" bind:value={low} />%</label>
      <label>100% → <input type="number" min="0" max="100" step="any" bind:value={high} />%</label>
      {#if valid}<small>{describe(low * 10000)} → {describe(high * 10000)}</small>{/if}
      <small>放至 {beatPosition(start, timeline)}</small>
      <div>
        <button disabled={disabled || !valid} onclick={() => place(false)}>独立副本</button>
        <button disabled={disabled || !valid} onclick={() => place(true)}>关联</button>
      </div>
      <button disabled={disabled || points.length < 2} onclick={() => send({ op: 'update', id: clip!.id, points })}>
        更新包络及 {clip.links.length} 处关联
      </button>
      {#each clip.links as link}
        <small>{label(link.reference)} · {beatPosition(link.start, timeline)}</small>
        <button {disabled} onclick={() => send({ op: 'unlink', id: clip!.id, reference: link.reference, start: link.start })}>
          解除关联并保留点
        </button>
      {/each}
      <button {disabled} onclick={() => send({ op: 'remove', id: clip!.id })}>删除片段并保留点</button>
    {/if}
  </div>
</details>

<style>
  details { font-size: 11px; min-width: 0; }
  summary { cursor: pointer; }
  .controls { display: grid; grid-template-columns: minmax(0, 1fr); gap: 4px; padding-block: 4px; }
  .controls div, label { display: flex; gap: 3px; align-items: center; }
  input, select, button { min-height: 20px; min-width: 0; padding: 1px 4px; font: inherit; }
  input { width: 0; flex: 1; }
  small { font-size: inherit; color: var(--subtle); overflow-wrap: anywhere; }
</style>
