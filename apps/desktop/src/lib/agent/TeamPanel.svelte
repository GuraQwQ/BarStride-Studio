<script lang="ts">
  import type { Conversation, StudioAction, Track } from '../studio';
  import type { TeamPart, AgentControl } from './controls';
  import { t } from '../i18n.svelte';

  let { conversation, tracks, selection, blocked, onAct }: {
    conversation:Conversation; tracks:Track[]; blocked:boolean;
    selection:{connection:string; model:string; thinking?:string};
    onAct:(action:StudioAction)=>Promise<boolean>;
  } = $props();
  const roles = {melody:'主旋律', chords:'和弦', bass:'贝斯', drums:'鼓组', mix:'混音（整轨增益）'};
  const states = {running:'协作中', ready:'复核完成', paused:'已暂停', staged:'已暂存', cancelled:'已取消'};
  const team = $derived(conversation.team);
  const active = $derived(team && team.status !== 'staged' && team.status !== 'cancelled');
  const options = $derived(tracks.filter(track => !track.frozen).flatMap(track => track.clips
    .filter(clip => !clip.audio && !clip.agentLocked).map(c => ({track:track.id, title:track.name, clip:c.id}))));
  let switchConnection = $state(false);
  let clearLimit = $state(false);
  let prompt = $state('');
  let first = $state(1);
  let last = $state(4);
  let budget = $state(24000);
  let parts = $state<TeamPart[]>([{role:'melody',clip:0},{role:'chords',clip:0}]);
  const ids = $derived(parts.map(p => options.find(o=>o.clip===p.clip)?.track));
  const invalid = $derived(ids.includes(undefined) || new Set(ids).size !== ids.length);
  const control = (operation:AgentControl) => onAct({kind:'agent_control',operation});
  const resume = (id:string,redo?:number) => control({op:'team_resume',id,redo,
    selection:switchConnection ? selection : undefined, token_budget:budget, clear_cost_budget:clearLimit});
  $effect(()=>{ if(team?.token_budget) budget=team.token_budget; });
  $effect(()=>{ if(team?.id) {switchConnection=false; clearLimit=false;} });
</script>

{#if options.length || active}
  <details>
    <summary>多 Agent 协作 {#if team}· {t(states[team.status])}{/if}</summary>
    {#if active && team}
      <p>{team.prompt} · {team.first_bar}–{team.last_bar} · {team.selection.connection ?? '—'} / {team.selection.model ?? '—'}</p>
      {#if team.status!=='running'}
        <label><input type="checkbox" bind:checked={switchConnection}/>续跑改用当前连接与模型</label>
        {#if team.cost_budget_usd != null}
          <label><input type="checkbox" bind:checked={clearLimit}/>解除费用上限 ${team.cost_budget_usd}</label>
        {/if}
      {/if}
      {#each team.parts as part, i}
        <div>
          <span>{t(roles[part.role])} #{part.clip} · {part.summary ?? '…'} {part.notes ?? ''} {part.db == null ? '' : part.db+' dB'}</span>
          <button disabled={blocked || team.status!=='ready'} onclick={()=>resume(team.id,i)}>重做此声部</button>
        </div>
      {/each}
      <p>{team.tokens_used} / {team.token_budget} tokens · ${team.known_cost_usd.toFixed(4)} · {team.cost_unknown} {t('未报价请求')}</p>
      {#if team.meter}
        {@const m = team.meter}
        {#each m.track_gains ?? [] as gain}
          <p>#{gain.track} · {gain.before_db} → {gain.after_db} dB (Δ {gain.delta_db} dB)</p>
        {/each}
        <p>{t('合奏测量')} {m.first_bar}–{m.last_bar} · {m.true_peak_dbtp?.toFixed(1) ?? '—'} dBTP · {m.integrated_lufs?.toFixed(1) ?? '—'} LUFS</p>
      {/if}
      {#if team.review}
        <p><strong>{team.review.revise ? t('复核建议重做') : t('独立复核')}</strong> · {team.review.summary}</p>
      {/if}
      {#if team.error}<p role="alert">{team.error}</p>{/if}
    {:else}
      <p>选不同轨道的空白 MIDI 范围。混音仅改已有声部的整轨增益。完成后独立复核。</p>
      <textarea aria-label="共同制作目标" placeholder="共同制作目标" bind:value={prompt} maxlength="2400"></textarea>
      <div>
        <label>起始小节 <input type="number" min="1" bind:value={first}/></label>
        <label>结束小节 <input type="number" min={first} max={first+15} bind:value={last}/></label>
      </div>
      {#each parts as part,i}
        <div>
          <select aria-label="成员角色" bind:value={part.role}>
            {#each Object.entries(roles) as [key,label]}<option value={key}>{t(label)}</option>{/each}
          </select>
          <select aria-label="目标片段" bind:value={part.clip}>
            <option value={0}>选择片段</option>
            {#each options as o}<option value={o.clip}>{o.title || '#'+o.track} · #{o.clip}</option>{/each}
          </select>
          <button disabled={parts.length===1} aria-label="移除成员" onclick={()=>parts.splice(i,1)}>−</button>
        </div>
      {/each}
    {/if}
    {#if team?.status !== 'running'}
      <label>累计令牌预算 <input type="number" min="256" bind:value={budget}/></label>
    {/if}
    <div>
      {#if active && team}
        {#if team.status==='paused'}
          <button disabled={blocked} onclick={()=>resume(team.id)}>继续未完成任务</button>
        {:else if team.status==='ready'}
          <button disabled={blocked} onclick={()=>resume(team.id)}>素材变化后重新复核</button>
          <button disabled={blocked} onclick={()=>control({op:'team_stage',id:team.id})}>合并到待审候选</button>
        {/if}
        {#if team.can_restore && team.status!=='running'}
          <button disabled={blocked} onclick={()=>control({op:'team_restore',id:team.id})}>恢复上次复核版</button>
        {/if}
        <button onclick={()=>control({op:'team_cancel',id:team.id})}>放弃协作</button>
      {:else}
        <button disabled={parts.length>=4} onclick={()=>parts.push({role:'bass',clip:0})}>添加成员</button>
        <button disabled={blocked || invalid || !prompt.trim() || !budget || !first || !last || !selection.model}
          onclick={()=>control({op:'team_start',plan:{revision:conversation.script_limits.revision,prompt,first_bar:first,last_bar:last,parts,selection,token_budget:budget}})}>开始协作</button>
      {/if}
    </div>
  </details>
{/if}

<style>
  details { margin-block:10px; padding:9px; border:1px solid var(--line); border-radius:8px; overflow-wrap:anywhere; background:var(--panel); }
  summary { cursor:pointer; font-weight:600; }
  div { display:flex; align-items:center; gap:6px; flex-wrap:wrap; margin-block:6px; }
  span, select { flex:1 1 80px; min-width:0; }
  input, select, textarea, button { max-width:100%; padding:5px; border-radius:5px; border:1px solid var(--line); color:inherit; background:var(--panel); font:inherit; }
  input[type=number] { width:6em; }
  textarea { width:100%; resize:vertical; }
  button:disabled { opacity:.48; }
  button:enabled { cursor:pointer; }
</style>
