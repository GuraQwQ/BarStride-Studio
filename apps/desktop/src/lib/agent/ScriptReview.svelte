<script lang="ts">
  import { barSpan, pitchName } from '../studio';
  import type { Conversation, StudioAction, Timeline, Track } from '../studio';
  import { noteChange } from './candidate';

  let { conversation, tracks, timeline, busy, onAct }: {
    conversation: Conversation;
    tracks: Track[];
    timeline: Timeline;
    busy: boolean;
    onAct: (action: StudioAction) => void;
  } = $props();

  const names = { select: '筛选音符', transform: '变换音符', generate: '生成音符', delete: '删除音符',
    phrase: '生成乐句', cc: '编辑 MIDI 控制器', mix: '调整混音', ramp: '替换自动化泳道', asset: '检查素材' };
  const history = $derived([...(conversation.scripts ?? [])].reverse());
  let selected = $state('');
  const record = $derived(history.find(s => s.change_set_id === selected) ?? history[0]);
  const replay = $derived(conversation.script_replay?.change_set_id === record?.change_set_id ? conversation.script_replay : null);
  const groups = $derived(record?.groups ?? []);
  const limits = $derived(conversation.script_limits);
  const stale = $derived(record?.revision !== limits.revision);
  const trackIds = $derived([...new Set(groups.flatMap(g => g.impact.tracks))]);
  const ranges = $derived(groups.flatMap(g => g.impact.range ? [g.impact.range] : []));
  const source = $derived(JSON.stringify(record?.program, (_, value) => value ?? undefined, 2));
</script>

{#if record}
  <details class="scripts">
    <summary>音乐脚本 <span>{history.length} 份记录</span></summary>
    <div class="body">
      {#if history.length > 1}
        <select aria-label="脚本记录" value={record.change_set_id} disabled={conversation.script_replay?.running}
          onchange={e => selected = e.currentTarget.value}>
          {#each history as item, i}
            <option value={item.change_set_id}>{i ? '历史' : '最近'} · 修订 {item.revision} · 种子 {item.seed} · {item.change_set_id.slice(-6)}</option>
          {/each}
        </select>
      {/if}
      <div class="line"><strong>种子 {record.seed}</strong><span>修订 {record.revision} · v{record.program.version}</span></div>
      <div>{trackIds.map(id => tracks.find(t => t.id === id)?.name.trim() || '轨道 ' + id).join('、')}
        {#if ranges.length} · {barSpan(Math.min(...ranges.map(r => r.start)), Math.max(...ranges.map(r => r.end)), timeline)}{/if}
      </div>
      <div class="muted">编辑 {record.cost.edits} / {limits.edits} 项 · 分组 {groups.length} / {limits.batch} · {record.read_set.length} 项依赖</div>
      <ol>
        {#each record.program.steps as step, i}
          {@const related = groups.filter(g => g.step === i + 1)}
          <li><strong>{names[step.op]}</strong>
            {#if step.op === 'cc'} · {step.controller === 'pitch_bend' ? '弯音' : step.controller?.toUpperCase()} · tick [{step.start}, {step.end}) · {step.points} 点{/if}
            {#if step.source || step.clip} · 片段 {step.source?.clip ?? step.clip}{:else if step.track} · 轨道 {step.track}{/if}
            {#if related.length}
              <span>第 {related[0].id}{related.length > 1 ? '–' + related.at(-1)?.id : ''} 组 · {related.reduce((n, g) => n + g.operations, 0)} 项</span>
            {:else}<span>无改动</span>{/if}
          </li>
        {/each}
      </ol>
      <details>
        <summary>查看脚本与变更摘要</summary>
        <code>{record.change_set_id}</code>
        <pre>{source}</pre>
      </details>
      {#if stale}
        <span>工程已更新至修订 {limits.revision}，请按当前工程重新预演。</span>
      {:else if replay?.running}
        <div class="line">
          <span role="status">正在重放 {replay.completed_groups} / {replay.total_groups} 组</span>
          <button disabled={busy} onclick={() => onAct({ kind: 'cancel_script_replay', change_set_id: record.change_set_id })}>取消重放</button>
        </div>
      {:else}
        {#if replay?.error}
          <span role="alert">{replay.error}</span>
        {:else if replay}
          <strong role="status">{replay.preview_id ? '与原记录一致，尚未暂存' : '与当前候选一致，未重复添加'}</strong>
          {#if replay.sample?.length}
            <details>
              <summary>首组变更样本</summary>
              {#each replay.sample as change}
                {#if change.after}
                  <div>{noteChange({before: change.before ?? null, after: change.after})} · tick {change.after.start}</div>
                {:else if change.note}
                  <div>{change.kind === 'delete_note' ? '删除' : '新增'} {pitchName(change.note.pitch)} · tick {change.note.start} · 力度 {change.note.velocity}</div>
                {:else if change.mix}
                  <div>音量 {change.mix.db} dB · 声像 {change.mix.pan}</div>
                {:else if change.kind === 'replace_midi_control_range'}
                  <div>替换片段内的 MIDI 控制点</div>
                {:else}<div>替换自动化泳道</div>{/if}
              {/each}
            </details>
          {/if}
        {/if}
        <div class="line">
          <button disabled={busy || conversation.script_replay?.running}
            onclick={() => onAct({ kind: 'replay_music_script', change_set_id: record.change_set_id })}>同种子重放</button>
          {#if replay?.preview_id}
            {@const preview_id = replay.preview_id}
            <button class="primary" disabled={busy} onclick={() => onAct({ kind: 'stage_script_replay', preview_id })}>重新暂存</button>
          {:else}<span>仅核对，不写入工程</span>{/if}
        </div>
      {/if}
    </div>
  </details>
{/if}

<style>
  .scripts { min-width: 0; padding: 3px 8px; border-block: 1px solid var(--line-soft); font-size: 12px; overflow-wrap: anywhere; }
  summary { cursor: pointer; padding: 6px 0; font-weight: 600; }
  summary span, li span { margin-left: 6px; }
  span, .muted, code { color: var(--subtle); font-weight: 400; }
  .body { display: grid; grid-template-columns: minmax(0,1fr); gap: 7px; padding: 4px 0 10px; }
  .line { display: flex; align-items: center; justify-content: space-between; gap: 6px; flex-wrap: wrap; }
  select { min-width: 0; width: 100%; }
  ol, pre { margin: 0; max-height: 150px; overflow: auto; padding: 6px 8px; background: var(--panel); border-radius: 6px; }
  ol { padding-left: 26px; line-height: 1.8; }
  pre { white-space: pre-wrap; margin-top: 6px; }
  [role="alert"] { color: var(--danger); }
</style>
