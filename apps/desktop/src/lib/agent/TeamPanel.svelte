<script lang="ts">
  import { barStart, type Timeline, type Conversation, type StudioAction, type Track } from '../studio';
  import type { TeamPart, AgentControl, MergePick } from './controls';
  import { t } from '../i18n.svelte';
  import { hint } from '../ui/hint.svelte';
  import Icon from '../ui/Icon.svelte';

  let { conversation, tracks, timeline, profiles, selection, blocked, onAct, reviewing = false }: {
    reviewing?: boolean;
    profiles: import('../studio').InstrumentProfile[];
    timeline:Timeline; conversation:Conversation; tracks:Track[]; blocked:boolean;
    selection:{connection:string; model:string; thinking?:string};
    onAct:(action:StudioAction)=>Promise<boolean>;
  } = $props();
  const roles = {melody:'主旋律', chords:'和弦', bass:'贝斯', drums:'鼓组', expression:'MIDI 表情', instrument:'配器（整轨音色）', mix:'混音（整轨）'};
  const panLabel=(value:number)=>value===0?'居中':value<0?'左 '+Math.abs(value):'右 '+value;
  const states = {goal:'已转入制作目标',running:'协作中', ready:'复核完成', paused:'已暂停', staged:'已暂存', cancelled:'已取消'};
  const reworkStates = {running:'自动返工中',revised:'修订版待审',kept:'返工后沿用首稿',skipped:'已跳过自动返工'};
  const audioReasons:Record<string,string> = {
    missing_windows:'本次没有可发送的音频片段', permission_disabled:'未启用音频听评',
    permission_changed:'音频听评授权已变更', unsupported:'当前模型或连接不支持音频输入'
  };
  const team = $derived(conversation.team);
  const staged = $derived(team?.status === 'staged' && reviewing);
  const active = $derived(team && team.status !== 'goal' && team.status !== 'staged' && team.status !== 'cancelled');
  const options = $derived(tracks.filter(track => !track.frozen).flatMap(track => track.clips
    .filter(clip => !clip.audio && !clip.agentLocked).map(c => ({track:track.id, title:track.name, clip:c.id, midi:c}))));
  let appending=$state(false);
  let mixTargets=$state<number[]>([]);
  let mixWindows=$state('');
  let backing=$state(false);
  let focusLead=$state(0);
  let maxBoost=$state(3);
  const balanceSpans=$derived(mixWindows.trim()?mixWindows.trim().split(/[,，\s]+/).map(w=>{
    const [a,b]=w.split(/[-–]/).map(Number);
    return [a,b??a] as [number,number];
  }):team?.meter?.windows.map(w=>[w.first_bar,w.last_bar] as [number,number])??[]);
  const balanceBudget=$derived(1+balanceSpans.length*(mixTargets.length+1));
  const whole=(p:TeamPart)=>p.role==='instrument'||p.role==='mix';
  const isScore=(p:TeamPart)=>!whole(p)&&p.role!=='expression';
  const offset=$derived(appending?team?.parts.length??0:0);
  const sources=(parts:TeamPart[])=>parts.flatMap((p,i)=>isScore(p)?[{i,role:p.role}]:[]);
  let motifSlot=$state<number>();
  let motifTask=$state(-1);
  let motifDirection=$state('');
  function editMotif(i:number,p:TeamPart) {
    motifSlot=motifSlot===i?undefined:i;
    motifTask=p.motif?.task??-1;
    motifDirection=p.motif?.direction??'';
  }
  function beginPass(){
    if(!team) return;
    first=team.first_bar; last=team.last_bar;
    parts=[{role:'instrument',clip:0}]; explicit=true; appending=true;
  }
  let guidance=$state('');
  let versionTitle=$state('');
  let refreshSlots=$state<number[]>([]);
  let preserve=$state<number[]>([]);
  let manualPriority=$state<number[]>([]);
  let localSlot=$state<number>();
  let lo=$state(0),hi=$state(0);
  function editWindow(i:number,part:TeamPart) {
    if(localSlot===i){localSlot=undefined;return;}
    localSlot=i;
    lo=0;
    hi=barStart(part.first_bar!+1,timeline)-barStart(part.first_bar!,timeline);
  }
  const outdated=$derived(team && team.revision!==conversation.script_limits.revision);
  let switchConnection = $state(false);
  let clearLimit = $state(false);
  let prompt = $state('');
  let palette = $state('');
  let distinct = $state(false);
  let reviewAudio = $state(false);
  let autoRework = $state(false);
  let first = $state(1);
  let last = $state(4);
  let budget = $state(24000);
  let batch = $state(8);
  let renders = $state(12);
  let reviewer=$state<typeof selection>();
  const limits=$derived({batch_size:batch, render_budget:renders,review_selection:reviewer});
  let parts = $state<TeamPart[]>([{role:'melody',clip:0},{role:'chords',clip:0}]);
  let explicit=$state(false);
  const limit=$derived(conversation.script_limits.candidate);
  const slots=$derived.by(()=>{
    const span=(p:TeamPart)=>explicit?[p.first_bar??first,p.last_bar??last]:[first,last];
    const width=(p:TeamPart)=>p.role==='drums'?4:p.role==='chords'?8:16;
    const crowded=parts.reduce((n,p)=>{
      const [a,b]=span(p);
      return n+(whole(p)?1:Math.ceil((b-a+1)/width(p)));
    },offset)>256;
    return parts.reduce((n,p)=>{
      if(whole(p)) return n+1;
      const [a,b]=span(p);
      const bars=b-a+1;
      const lo=barStart(a,timeline), hi=barStart(b+1,timeline);
      const cap=isScore(p)&&p.notes_per_bar?Math.max(1,Math.floor(128/p.notes_per_bar)):16;
      if(!whole(p) && p.replace) {
        const clip=options.find(o=>o.clip===p.clip)?.midi;
        if(clip) {
          const inRange=(tick:number)=>lo<=clip.start+tick && clip.start+tick<hi;
          const count=p.role==='expression'
            ? clip.midiControls?.reduce((n,e)=>e.controller===(p.controller??'cc64') && inRange(e.tick)?n+1:n,0)
            : clip.notes.reduce((n,note)=>inRange(note.start)?n+1:n,0);
          if(count) return n+Math.max(Math.ceil(bars/cap),Math.ceil(count/128));
        }
      }
      return n+Math.ceil(bars/Math.min(cap,crowded&&p.role==='drums'?8:width(p)));
    },0);
  });
  const ids = $derived(parts.map(p => options.find(o=>o.clip===p.clip)?.track));
  const assignments=$derived(parts.map(p=>({
    role:p.role,choices:p.role==='instrument'?p.choices:undefined,controller:p.role==='expression'?p.controller??'cc64':undefined,clip:p.clip,replace:!whole(p) && !!p.replace,
    allow_pan:p.role==='mix' && p.allow_pan?true:undefined,
    instruction:p.instruction?.trim()||undefined,
    notes_per_bar:isScore(p)?p.notes_per_bar??undefined:undefined,
    motif:isScore(p)?p.motif??undefined:undefined,
    first_bar:explicit?p.first_bar??first:undefined,
    last_bar:explicit?p.last_bar??last:undefined,
    depends_on:explicit?p.depends_on?.map(n=>n+(appending?team?.parts.length??0:0)):undefined
  })));
  const invalid = $derived(ids.includes(undefined) || (explicit && slots+(appending?team?.parts.length??0:0)>256) || last<first || last-first>=128
    || new Set(ids).size>16 || assignments.some((p,i)=>{
      const lo=p.first_bar??first,hi=p.last_bar??last;
      if (explicit && (lo<first || hi>last || lo>hi)) return true;
      if (p.notes_per_bar!=null && (!Number.isInteger(p.notes_per_bar)||p.notes_per_bar<1||p.notes_per_bar>128)) return true;
      if (p.motif && !sources([...(appending?team?.parts??[]:[]),...parts.slice(0,i)]).some(q=>q.i===p.motif?.task)) return true;
      if(p.role==='instrument' && (!p.choices?.length || p.choices.length>8))return true;
      return assignments.slice(0,i).some((q,j)=>ids[i]===ids[j] &&
        (whole(p)||whole(q)?p.role===q.role||q.role==='mix'||(!whole(p)&&p.role!=='expression'):p.controller===q.controller && (q.first_bar??first)<=hi && lo<=(q.last_bar??last)));
    }));
  function removePart(index:number) {
    parts.splice(index,1);
    for (const part of parts) {
      if(part.motif?.task===index+offset) part.motif=undefined;
      else if(part.motif && part.motif.task>index+offset) part.motif.task--;
      part.depends_on=part.depends_on?.filter(n=>n!==index).map(n=>n>index?n-1:n);
    }
  }
  const control = (operation:AgentControl) => onAct({kind:'agent_control',operation});
  let picks=$state<MergePick[]>([]);
  let previewed=$state('');
  const rebase=$derived({...limits,id:team?.id??'',revision:conversation.script_limits.revision,
    selection:switchConnection?selection:undefined,token_budget:budget,clear_cost_budget:clearLimit,preserve,manual_priority:manualPriority.filter(i=>preserve.includes(i))});
  const impact=$derived(previewed===JSON.stringify(rebase) && team?.rebase_preview?.revision===rebase.revision?team?.rebase_preview:null);
  async function checkEdits(){
    const key=JSON.stringify(rebase);
    previewed='';
    if(await control({op:'team_rebase',...rebase,preview:true,refresh:[]}))previewed=key;
  }
  const merge=$derived({id:team?.id??'', title:versionTitle.trim()||undefined,...limits,
    selection:switchConnection?selection:undefined,token_budget:budget,clear_cost_budget:clearLimit,
    ...picks[0],additional:picks.slice(1)});
  const preview=$derived(!outdated && previewed===JSON.stringify(merge) && team?.merge_preview?.id===team?.id ? team?.merge_preview : null);
  async function combine(check:boolean) {
    const key=JSON.stringify(merge);
    if (!picks.length || (!check && !preview?.ready)) return;
    previewed='';
    if (await control({op:'team_merge',...merge,preview:check}) && check) previewed=key;
  }
  const resume = (id:string,redo?:number) => control({op:'team_resume',id,redo,
    motif:redo!=null&&redo===motifSlot&&motifTask>=0?{task:motifTask,direction:motifDirection.trim()}:undefined,
    detach_motif:redo!=null&&redo===motifSlot&&motifTask<0||undefined,
    title:versionTitle.trim()||undefined,window:redo!=null&&redo===localSlot?[lo,hi]:undefined,...limits,guidance:redo==null?undefined:guidance.trim()||undefined,
    selection:switchConnection ? selection : undefined, token_budget:budget, clear_cost_budget:clearLimit});
  let prior = $state('');
  $effect(()=>{ if(team?.id && prior!==team.id) {prior=team.id; motifSlot=undefined; mixTargets=[]; mixWindows=''; backing=false; focusLead=0; maxBoost=3; budget=team.token_budget; picks=[]; previewed=''; appending=false; reviewer=undefined; reviewAudio=false; autoRework=false; batch=team.batch_size??256; renders=team.render_budget??Math.max(12,team.renders+3); switchConnection=false; clearLimit=false; refreshSlots=[]; preserve=[]; manualPriority=[]; localSlot=undefined; guidance=''; versionTitle='';} });
</script>

{#if options.length || active || staged}
  <details class="team" ontoggle={(event)=>{
    const panel=event.currentTarget;
    if (panel.open) requestAnimationFrame(()=>{
      if(panel.open && panel.isConnected) panel.scrollIntoView({block:'start',inline:'nearest'});
    });
  }}>
    <summary class="team-trigger" use:hint={{title:'多 Agent 协作', detail:'为不同声部分配任务，查看进度和独立复核结果'}}>
      <Icon name="team" size={16}/>
      <strong>多 Agent 协作</strong>
      {#if team}
        <span class="team-state" data-state={team.status} role="status">{t(states[team.status])}</span>
      {/if}
      <i class="indicator"><Icon name="chevron-down" size={12}/></i>
    </summary>
    <section class="team-body">
    {#if staged && team}
      <h3>{team.title || t('已暂存的协作')}</h3>
      <p>{team.prompt}</p>
      {#if team.meter?.balance}
        {@const balance=team.meter.balance}
        <p>校准前后 {balance.before_lufs?.toFixed(1)??'—'} → {balance.after_lufs?.toFixed(1)??'—'} LUFS · 最高 {balance.max_true_peak_dbtp?.toFixed(1)??'—'} dBTP
          {#if balance.dynamic_range_lu!=null} · {t('段落动态')} {balance.dynamic_range_lu.toFixed(1)} LU{/if}
        </p>
        {#each balance.windows??[] as w}
          <p class="pass-info">{w.first_bar}–{w.last_bar} {t('小节')}
            {#if w.after_lufs!=null} · {w.after_lufs.toFixed(1)} LUFS{/if}
            {#if w.lead_margin_db!=null} · {t('主奏中频相对其他轨')} {w.lead_margin_db.toFixed(1)} dB{/if}
            {#if w.masked_percent!=null} · {t('同频遮挡风险帧')} {w.masked_percent.toFixed(1)}%{/if}
            {#if w.onset_collisions!=null} · {t('起音冲突')} {w.onset_collisions}{/if}
          </p>
        {/each}
      {/if}
      <p class="pass-info">{team.first_bar}–{team.last_bar} 小节 · {team.group_count} 组 · {team.pass_usage.length} 轮</p>
      {#if team.review}<p><strong>{t('独立复核')}</strong> · {team.review.summary}</p>{/if}
      <details>
        <summary><i class="indicator"><Icon name="chevron-down" size={12}/></i>{t('声部分工')} · {team.parts.length}</summary>
        <section class="members">
          {#each team.parts as p}
            <p>{tracks.find(track=>track.clips.some(c=>c.id===p.clip))?.name || '#'+p.clip} · {t(roles[p.role])} · {p.first_bar}–{p.last_bar}　{p.summary ?? ''}{#each p.vocals ?? [] as voice} · {t("人声")} #{voice.track} {voice.labels.join(" ")}{/each}</p>
          {/each}
        </section>
      </details>
    {:else}
    {#if active && team && !appending}
      {#if team.title}<strong>{team.title}</strong>{/if}
      {#if team.palette || team.distinct_instruments}<p>{team.palette ?? ''} {team.distinct_instruments ? t('配器声部音色不重复') : ''}</p>{/if}
      <p>{team.prompt} · {team.first_bar}–{team.last_bar} · {team.selection.connection ?? '—'} / {team.selection.model ?? '—'}</p>
      {#if team.rework}
        {@const r = team.rework}
        <p role="status">
          <strong>{r.status==='running' && team.status==='paused' ? '自动返工已暂停' : reworkStates[r.status]}</strong>
          {#if r.task!=null} · #{r.task}{/if}
          {#if r.first_bar!=null && r.last_bar!=null} · {r.first_bar}–{r.last_bar} 小节{/if}
          {#if r.reason} · {t(r.reason)}{/if}
          {#if outdated && r.status==='running'} · {t('工程已修改，接续时将放弃未复核的返工并从首稿开始')}{/if}
        </p>
        {#if r.first_review && r.first_review.summary!==team.review?.summary}
          <p><strong>首稿复核</strong> · {r.first_review.summary}</p>
        {/if}
      {:else if team.auto_rework}
        <p>已允许自动返工一次</p>
      {/if}
      {#if team.status!=='running'}
        <label><input type="checkbox" bind:checked={switchConnection}/>续跑改用当前连接与模型</label>
        {#if team.cost_budget_usd != null}
          <label><input type="checkbox" bind:checked={clearLimit}/>解除费用上限 ${team.cost_budget_usd}</label>
        {/if}
      {/if}
      {#if outdated}
        <p>工程已改动。只勾选依据发生变化、允许重新制作的任务，系统会复查其余结果。</p>
      {:else if team.status==='ready'}
        <label>{t('新版本名')}<input bind:value={versionTitle} maxlength="48" placeholder="可选"/></label>
        <input aria-label="返工说明" placeholder="返工说明" bind:value={guidance} maxlength="500"/>
      {/if}
      <section class="members">
      {#each team.parts as part, i}
        {@const track=tracks.find(tr=>tr.clips.some(c=>c.id===part.clip))}
        {@const locked=!!track && team.locked_tracks.includes(track.id)}
        {@const length=barStart(part.last_bar!+1,timeline)-barStart(part.first_bar!,timeline)}
        <div>
          {#if outdated}<input type="checkbox" aria-label={t('允许重算')+' '+i} value={i} bind:group={refreshSlots}/>{/if}
          <span><strong>G{part.group} · {team.review?.targets?.includes(i)?'⚑ ':''}{i} · {part.first_bar}–{part.last_bar}</strong> {t(roles[part.role])} #{part.clip} · {part.summary ?? '…'} {#each part.vocals ?? [] as voice} · {t("人声")} #{voice.track} {voice.labels.join(" ")}{/each} {part.instrument ?? part.controller ?? ''} {part.points ?? part.notes ?? ''} {part.db == null ? '' : part.db+' dB'}
            {#if part.allow_pan} · {part.pan == null ? '已授权声像' : '声像'+panLabel(part.pan)}{/if}</span>
          {#if part.motif}<small>{t('动机来源')} #{part.motif.task} {part.motif.direction??''}</small>{/if}
          {#if outdated && !part.replace && isScore(part)}
            <label><input type="checkbox" value={i} bind:group={preserve}/>保留插音</label>
          {/if}
          {#if track && !outdated && team.status==='ready'}
            {#each new Set(part.vocals?.map(v=>v.track)) as vocal}
              {@const held=team.locked_tracks.includes(vocal)}
              <button disabled={blocked} aria-pressed={held} onclick={()=>control({op:'team_lock',id:team.id,track:vocal,locked:!held})}>{held?t('解锁声部'):t('锁定声部')} · {t('人声')} #{vocal}</button>
            {/each}
            <button disabled={blocked} aria-pressed={locked} onclick={()=>control({op:'team_lock',id:team.id,track:track.id,locked:!locked})}>{locked?t('解锁声部'):t('锁定声部')} · {track.name || '#'+track.id}</button>
            {#if !locked && part.notes!=null}
              {@const available=sources(team.parts.slice(0,i))}
              {#if available.length}
                <button disabled={blocked} aria-pressed={motifSlot===i} onclick={()=>editMotif(i,part)}>{t('调整动机')}</button>
                {#if motifSlot===i}
                  <select aria-label={t('动机来源')} bind:value={motifTask}>
                    <option value={-1}>{t('不引用动机')}</option>
                    {#each available as source}<option value={source.i}>#{source.i} {t(roles[source.role])}</option>{/each}
                  </select>
                  {#if motifTask>=0}
                    <input aria-label={t('发展方向')} placeholder={t('发展方向')} bind:value={motifDirection} maxlength="500"/>
                  {/if}
                  <small>{t('重做时生效，随时可换来源或解除引用。')}</small>
                {/if}
              {/if}
              <button disabled={blocked} aria-pressed={localSlot===i} onclick={()=>editWindow(i,part)}>局部返工</button>
              {#if localSlot===i}
                <label>{t('按小节选择')}
                  <select value="" onchange={e=>{
                    if(!e.currentTarget.value)return;
                    const n=Number(e.currentTarget.value),offset=barStart(part.first_bar!,timeline);
                    lo=barStart(n,timeline)-offset;hi=barStart(n+1,timeline)-offset;
                  }}>
                    <option value="">{t('自定义范围')}</option>
                    {#each Array.from({length:part.last_bar!-part.first_bar!+1},(_,n)=>n+part.first_bar!) as n}
                      <option value={n}>{n}</option>
                    {/each}
                  </select>
                </label>
                <label>{t('任务内起点')} <input type="number" min="0" max={length-1} bind:value={lo}/></label>
                <label>{t('终点（不含）')} <input type="number" min={lo+1} max={length} bind:value={hi}/></label>
                <span>tick · 0–{length}</span>
                <small>只替换完全落在范围内的音符，跨界延音保留。</small>
              {/if}
            {/if}
            {#if !locked && (part.notes==null || localSlot===i)}
              {@const donors=team.versions.filter(v=>v.measured && v.id && (v.changed.includes(i) || part.notes==null))}
              {#if donors.length}
                <label>{t('加入合并清单')}
                  <select value="" disabled={blocked || picks.length>=64 || (part.notes!=null && (!Number.isInteger(lo) || !Number.isInteger(hi) || lo<0 || hi<=lo || hi>length))}
                    onchange={e=>{
                      if (e.currentTarget.value) picks.push({version:e.currentTarget.value,task:i,window:part.notes==null?undefined:[lo,hi]});
                      e.currentTarget.value='';
                    }}>
                    <option value="">{t('选择版本')}</option>
                    {#each donors as v}<option value={v.id}>{v.title || v.id}</option>{/each}
                  </select>
                </label>
              {/if}
            {/if}
            <button disabled={blocked || locked || (localSlot===i && (!Number.isInteger(lo) || !Number.isInteger(hi) || lo<0 || lo>=hi || hi>length))}
              onclick={()=>resume(team.id,i)}>{localSlot===i?t('重做此范围'):t('重做此声部')}</button>
          {/if}
        </div>
      {/each}
      </section>
      <p>{team.tokens_used} / {team.token_budget} tokens · ${team.known_cost_usd.toFixed(4)} · {team.cost_unknown} {t('未报价请求')}</p>
      {#if outdated || team.status==='paused'}
        {#each team.locked_tracks as id}
          <button disabled={blocked || team.status==='running'} onclick={()=>control({op:'team_lock',id:team.id,track:id,locked:false})}>{t('解锁声部')} · #{id}</button>
        {/each}
      {/if}
      {#if team.pass_usage.length}
        <details>
          <summary><i class="indicator"><Icon name="chevron-down" size={12}/></i>{t('各轮开销')} · {team.pass_usage.length}</summary>
          {#each team.pass_usage as pass}
            <p>{pass.title || pass.id} · {pass.kind} · {pass.requests} {t('次请求')} · {pass.tokens} tokens · {t('渲染')} {pass.renders} · {t('失败')} {pass.failed} · ${pass.known_cost_usd.toFixed(4)} {pass.cost_usd==null?t('报价不完整'):''}</p>
          {/each}
        </details>
      {/if}
      {#each team.billing as row}
        <p>{row.reviewer?t('独立复核'):t('制作')} · {row.connection ?? '—'} / {row.model ?? '—'} · {row.attempts} {t('次尝试')} · {row.requests} {t('次请求')}
          · {t('输入 / 输出 / 缓存读 / 写')} {[row.input,row.output,row.cache_read,row.cache_write].map(n=>n??'—').join(' / ')}
          · {row.cost_usd==null?t('报价不完整'):'$'+row.cost_usd.toFixed(4)}
          · {row.tokens} tokens · {t('累计耗时')} {(row.elapsed_ms/1000).toFixed(1)} s
          {#if row.failed} · {t('失败')} {row.failed}{/if}
          {#if row.missing_usage} · {t('缺少用量回执')} {row.missing_usage}{/if}
          {#if row.interrupted} · {t('中断')} {row.interrupted}{/if}</p>
      {/each}
      {#if team.meter}
        {@const m = team.meter}
        {#if m.comparison}
          {@const pair=m.comparison}
          <p>{t('同窗等响复测')} · {pair.start_tick}–{pair.end_tick} tick
            {#if pair.matched}
              · {t('首稿')} {pair.gain_db[0].toFixed(1)} dB · {t('修订稿')} {pair.gain_db[1].toFixed(1)} dB
              · {pair.delivered?t('两版均已送达'):t('仅本地测量')}
            {:else} · {pair.reason}{/if}
          </p>
        {/if}
        {#if team.review_audio}
          <p>{#if team.rework}<strong>{team.rework.status==='revised'||team.rework.status==='running'?t('修订稿'):t('首稿')}</strong> · {/if}复核音频已送达 {m.delivered_windows?.length ?? 0} 段 · 测量 {m.windows?.length ?? 1} 窗
            {#if !m.audio_delivered && m.audio_reason} · {audioReasons[m.audio_reason] ?? m.audio_reason}，仅依据谱面与测量复核{/if}</p>
          {#each m.windows ?? [] as w}
            {#if w.measured_ticks}
              <p>测量 {w.measured_ticks.join('–')} tick
                {#each w.excerpts ?? [] as part}{#if part.delivered} · 已送达 {part.start_tick}–{part.end_tick} tick（{part.seconds.toFixed(2)} 秒）{/if}{/each}
                {#if w.uncovered_ticks?.length} · 未覆盖 {w.uncovered_ticks.map(r=>r.join('–')).join(' / ')} tick{/if}</p>
            {/if}
          {/each}
          {#if team.rework && team.versions[0]?.audio}
            {@const previous=team.versions[0].audio}
            <p><strong>{team.rework.status==='kept'?t('修订稿'):t('首稿')}</strong> · {t('复核音频已送达')} {previous.delivered} 段 · 测量 {previous.windows.length} 窗
              · {previous.windows.map(([a,b])=>a+'–'+b).join(' / ')}
              {#if !previous.delivered && previous.reason} · {audioReasons[previous.reason] ?? previous.reason}{/if}</p>
          {/if}
        {/if}
        {#each m.controllers ?? [] as cc}
          {#if !cc.declared}<p>#{cc.track} · {cc.controller} · {t('当前音源尚未声明支持，请试听确认')}</p>{/if}
        {/each}
        {#each m.overlaps ?? [] as hit}
          <p>{t(hit.together && hit.interval===0?'同起同音':'同音或邻音重叠')} · {hit.bar} {hit.in_review_window===false?t('抽测窗外'):''} · #{hit.first.track} ({hit.first.pitch}) / #{hit.second.track} ({hit.second.pitch}) · {hit.overlap_ticks} ticks</p>
        {/each}
        {#each m.track_gains ?? [] as gain}
          <p>#{gain.track} · {gain.before_db} → {gain.after_db} dB (Δ {gain.delta_db} dB)
            {#if gain.before_pan!=null && gain.after_pan!=null && gain.delta_pan}
              · 声像 {panLabel(gain.before_pan)} → {panLabel(gain.after_pan)}
            {/if}</p>
        {/each}
        {#each m.windows ?? [m] as win}
          <p>{t('合奏测量')} {win.first_bar}–{win.last_bar} · {win.true_peak_dbtp?.toFixed(1) ?? '—'} dBTP · {win.integrated_lufs?.toFixed(1) ?? '—'} LUFS</p>
        {/each}
      {/if}
      {#if team.review}
        <p><strong>{team.review.revise ? t('复核建议重做') : t('独立复核')}</strong> · {team.review.summary}</p>
      {/if}
      {#if team.error}<p role="alert">{team.error}</p>{/if}
    {:else}
      <h3>{appending?t('追加制作任务'):t('共同制作目标')}</h3>
      {#if appending}
        <p>追加到当前待审作品，配器和混音影响整轨。沿用现有模型和累计预算。</p>
      {:else}
      <textarea aria-label="共同制作目标" placeholder="描述曲风、乐句与各声部的配合方式" bind:value={prompt} maxlength="2400"></textarea>
      <div class="tone-row">
      <input aria-label="共同音色方向" placeholder="共同音色方向" maxlength="500" bind:value={palette} />
      <label><input type="checkbox" bind:checked={distinct} />配器声部音色不重复</label>
      </div>
      <div class="range-row">
        <label>起始小节 <input type="number" min="1" bind:value={first}/></label>
        <label>结束小节 <input type="number" min={first} max={first+127} bind:value={last}/></label>
        <label><input type="checkbox" bind:checked={explicit}/>指定分段与依赖</label>
      </div>
      <h3>{t('复核与授权')}</h3>
      <label><input type="checkbox" bind:checked={reviewAudio} />把抽测音频发给复核模型（需启用音频听评且提供方支持音频输入）</label>
      <p><label><input type="checkbox" bind:checked={autoRework} />首轮复核明确建议时，允许自动返工一次
        <br/><small>可重做一项写谱任务及依赖它的写谱任务。涉及导入、配器、表情或混音时需手动处理。沿用原预算同窗复测两版，需额外两次渲染。启用音频听评时最多发送两段各 8 秒的等响对照。</small>
      </label></p>
      {#if !explicit}<details class="rules"><summary><i class="indicator"><Icon name="chevron-down" size={12}/></i>{t('自动分段规则')}</summary><p>鼓组默认每 4 小节一段，预计超过 256 项时放宽到 8 小节。和弦每 8 小节，其余局部任务每 16 小节。改编时按原谱密度和延音调整，每段最多 128 音。后列声部参考前段和前面声部的同段乐谱。</p></details>{/if}
      {/if}
      <h3>{t('声部分工')}</h3>
      <p class="pass-info">同轨写谱或同一控制器的范围不能重叠。改编替换选区内容，混音影响整轨。</p>
      <p>{t('预计')}{t('制作任务数')} {slots+(appending?team?.parts.length??0:0)} / 256 · {t("候选组上限")} {limit} · {t(autoRework && !appending ? '另含一至两次独立复核' : '另含一次独立复核')}</p>
      {#if slots>limit}<p>{t('相邻同授权写谱可合组，开始前会核对组数。')}</p>{/if}
      <section class="members">
      {#each parts as part,i}
        <div>
          <strong>#{i+offset}</strong>
          <select aria-label="成员角色" bind:value={part.role} onchange={e=>{
              part.replace=false;part.choices=[];part.allow_pan=false;
              if(['instrument','mix','expression'].includes(e.currentTarget.value)) {
                part.motif=undefined;part.notes_per_bar=undefined;
                for(const p of parts) if(p.motif?.task===i+offset) p.motif=undefined;
              }
            }}>
            {#each Object.entries(roles) as [key,label]}<option value={key}>{t(label)}</option>{/each}
          </select>
          {#if part.role==='expression'}
            <select aria-label={t('MIDI 表情')} value={part.controller??'cc64'} onchange={e=>part.controller=e.currentTarget.value}>
              {#each ['cc64','cc11','cc1','pitch_bend','program'] as cc}<option value={cc}>{cc}</option>{/each}
            </select>
          {/if}
          <select aria-label="目标片段" bind:value={part.clip} onchange={()=>{part.choices=[];part.allow_pan=false;}}>
            <option value={0}>选择片段</option>
            {#each options as o}<option value={o.clip}>{o.title || '#'+o.track} · #{o.clip}</option>{/each}
          </select>
          {#if part.role==='mix'}
            {@const automated=tracks.find(track=>track.id===ids[i])?.mixAutomation.some(lane=>lane.target.kind==='pan')}
            <label><input type="checkbox" disabled={!part.clip || (automated && !part.allow_pan)} bind:checked={part.allow_pan}/>
              {automated?'声像由自动化控制，仅可调整增益':'除增益外允许整轨声像移动最多 25（范围 −100 到 100）'}
            </label>
          {/if}
          {#if part.role==='instrument'}
            {@const current=tracks.find(track=>track.clips.some(c=>c.id===part.clip))?.instrumentProfile?.id}
            <label>{t('可选音色（最多 8 个）')}
              <select multiple size="4" value={part.choices??[]} onchange={e=>part.choices=Array.from(e.currentTarget.selectedOptions,o=>o.value)}>
              {#each profiles.filter(v=>v.id!==current && v.id.startsWith('builtin:') && v.id!=='builtin:drums/custom') as profile}
                <option value={profile.id}>{profile.name}</option>
              {/each}
              </select>
            </label>
          {/if}
          {#if !whole(part)}<label><input type="checkbox" bind:checked={part.replace}/>允许局部改编</label>{/if}
          {#if explicit}
            <label>从 <input type="number" min={first} max={last} value={part.first_bar??first}
              onchange={e=>part.first_bar=e.currentTarget.valueAsNumber}/></label>
            <label>到 <input type="number" min={first} max={last} value={part.last_bar??last}
              onchange={e=>part.last_bar=e.currentTarget.valueAsNumber}/></label>
            {#if i>0}
              <label>等待
                <select value={part.depends_on?.[0]??-1} onchange={e=>{const n=Number(e.currentTarget.value);part.depends_on=n<0?[]:[n]}}>
                  <option value={-1}>独立执行</option>
                  {#each parts.slice(0,i) as prior,j}<option value={j}>#{j} {t(roles[prior.role])}</option>{/each}
                </select>
              </label>
            {/if}
          {/if}
          {#if isScore(part)}
            {@const available=sources([...(appending?team?.parts??[]:[]),...parts.slice(0,i)])}
            <label>{t('每小节预计音数')} <input type="number" min="1" max="128" placeholder={t('自动')} bind:value={part.notes_per_bar}/></label>
            {#if available.length}
              <label>{t('动机来源')}
                <select value={part.motif?.task??-1} onchange={e=>{
                  const task=Number(e.currentTarget.value);
                  part.motif=task<0?undefined:{task,direction:part.motif?.direction??''};
                }}>
                  <option value={-1}>{t('不引用动机')}</option>
                  {#each available as source}<option value={source.i}>#{source.i} {t(roles[source.role])}</option>{/each}
                </select>
              </label>
              {#if part.motif}
                <input aria-label={t('发展方向')} placeholder={t('发展方向')} maxlength="500" bind:value={part.motif.direction}/>
              {/if}
            {/if}
          {/if}
          <input aria-label="声部要求" placeholder="声部要求" maxlength="500" bind:value={part.instruction}/>
          <button disabled={parts.length===1} aria-label="移除成员" onclick={()=>removePart(i)}>−</button>
        </div>
      {/each}
      </section>
    {/if}
    {#if team?.status !== 'running'}
      <div>
        <label>{t('每批制作调用')} <input type="number" min="1" max="256" bind:value={batch}/></label>
        <label>{t('累计抽测上限')} {active?team?.renders??0:0} / <input type="number" min="1" bind:value={renders}/></label>
      </div>
      <div>
        <span>{t('独立复核')} · {reviewer?.model ?? (active && team?.review_selection?.model || t('跟随制作模型'))}</span>
        <button disabled={blocked || !selection.model} onclick={()=>reviewer={...selection}}>{t('固定当前模型复核')}</button>
      </div>
      <label>累计令牌预算 <input type="number" min="256" bind:value={budget}/></label>
    {/if}
    <div>
      {#if active && team && appending}
        <button onclick={()=>appending=false}>返回复核</button>
        <button disabled={parts.length>=16} onclick={()=>parts.push({role:'mix',clip:0})}>添加成员</button>
        <button disabled={blocked || outdated || invalid || team.status!=='ready'} onclick={()=>control({op:'team_resume',id:team.id,title:versionTitle.trim()||undefined,append:assignments,...limits,selection:switchConnection?selection:undefined,token_budget:budget,clear_cost_budget:clearLimit})}>开始下一轮</button>
      {:else if active && team}
        {#if outdated}
          <button disabled={blocked} onclick={checkEdits}>{t('检查手改影响')}</button>
          {#if impact}
            {#each impact.note_conflicts as conflict}
              <label>
                <input type="checkbox" value={conflict.task} bind:group={manualPriority} onchange={()=>queueMicrotask(()=>void checkEdits())} disabled={blocked || !conflict.can_keep || !preserve.includes(conflict.task)}/>
                #{conflict.task} · {t('手工音优先')} · {t('移除重叠候选音')} {conflict.candidate_notes_removed} · {t('手工音编号')} {conflict.manual_note_ids.join(', ')}
              </label>
            {/each}
            {#each impact.conflicts as c}<p>{c.reason}</p>{/each}
            <p>{t('需授权重做')} · {impact.changed.join(', ') || '—'} · {t('含后继任务')} · {impact.refresh.join(', ') || '—'}</p>
            <p>{impact.requests} {t('次请求')} · {t('剩余预算')} {impact.remaining_tokens} tokens · {t('渲染')} {impact.remaining_renders??'—'}</p>
            <button disabled={blocked || !impact.ready} onclick={()=>refreshSlots=[...impact.changed]}>{t('选中需授权的任务')}</button>
          {/if}
          <button disabled={blocked || !impact?.ready} onclick={()=>control({op:'team_rebase',...rebase,refresh:[...refreshSlots].sort((a,b)=>a-b)})}>复查并接续</button>
        {:else if team.status==='paused'}
          <button disabled={blocked} onclick={()=>resume(team.id)}>继续未完成任务</button>
        {:else if team.status==='ready'}
          <button disabled={blocked} onclick={beginPass}>追加制作任务</button>
          <button disabled={blocked} onclick={()=>resume(team.id)}>素材变化后重新复核</button>
          <button disabled={blocked} onclick={()=>control({op:'team_goal',id:team.id})}>生成整曲制作存档</button>
          <button disabled={blocked} onclick={()=>control({op:'team_stage',id:team.id})}>合并到待审候选</button>
          <details class="balance">
            <summary>多窗混音校准 · 保留复核版</summary>
            <label>测量小节<input bind:value={mixWindows} placeholder="默认复用复核窗，如 17-18,33-34"/></label>
            <small>第一窗应有全部所选声部发声。最多 3 窗，请明确勾选要校准的轨道。</small>
            <div class="balance-tracks">
              {#each tracks.filter(tr=>tr.kind!=='bus'&&!tr.frozen&&!tr.mix.muted) as tr (tr.id)}
                <label><input type="checkbox" bind:group={mixTargets} value={tr.id} disabled={team.locked_tracks.includes(tr.id)}/>{tr.name||'#'+tr.id}</label>
              {/each}
            </div>
            <label>单轨提升上限 dB<input type="number" bind:value={maxBoost} min="0" max="18" step="1"/></label>
            <label>本次主奏<select bind:value={focusLead}><option value={0}>按工程声部</option>
              {#each tracks.filter(tr=>mixTargets.includes(tr.id)) as tr}<option value={tr.id}>{tr.name||'#'+tr.id}</option>{/each}
            </select></label>
            {#if focusLead}<small>其他未标明角色的所选轨按伴奏计算。</small>{/if}
            <label><input type="checkbox" bind:checked={backing}/>按主奏留白回升伴奏 · 写音量自动化</label>
            <button disabled={blocked||!Number.isInteger(maxBoost)||maxBoost<0||maxBoost>18||!mixTargets.length||mixTargets.length>8||!balanceSpans.length||balanceSpans.length>3||balanceSpans.some(([a,b])=>!Number.isInteger(a)||!Number.isInteger(b)||a<team.first_bar||b<a||b>team.last_bar)}
              onclick={()=>control({op:'team_stage',id:team.id,balance:{tracks:mixTargets,max_boost_db:maxBoost,lead:mixTargets.includes(focusLead)?focusLead:undefined,windows:balanceSpans,restore_backing:backing,render_budget:balanceBudget}})}>校准并暂存 · 另授权最多 {balanceBudget} 次渲染</button>
          </details>
        {/if}
        {#if !outdated && team.status==='ready' && picks.length}
          <section>
            <strong>{t('合并清单')} · {picks.length} / 64</strong>
            {#each picks as pick,i}
              <div>
                <span>#{pick.task} · {team.versions.find(v=>v.id===pick.version)?.title || pick.version} · {pick.window?.join('–') ?? t('完整任务')}</span>
                <button disabled={blocked} onclick={()=>picks.splice(i,1)}>{t('保留当前版')}</button>
                {#each preview?.conflicts.filter(c=>c.index===i)??[] as conflict}<small>{conflict.reason}</small>{/each}
              </div>
            {/each}
            <button disabled={blocked} onclick={()=>combine(true)}>{t('检查冲突和预算')}</button>
            {#if preview}
              {#each preview.conflicts.filter(c=>c.index==null) as c}<p>{c.reason}</p>{/each}
              <p>{t('重新制作')} · {preview.refresh.join(', ') || '—'} · {preview.requests} {t('次请求')} · {t('抽测小节')} {preview.windows.map(w=>w.join('–')).join(' / ')}</p>
              <p>{t('剩余预算')} · {preview.remaining_tokens} tokens · {t('渲染')} {preview.remaining_renders??'—'} · {preview.cost_unknown?t('报价不完整'):preview.remaining_usd==null?'—':'$'+preview.remaining_usd.toFixed(4)}</p>
              <button disabled={blocked || !preview.ready} onclick={()=>combine(false)}>{t('合并并复核')}</button>
            {/if}
          </section>
        {/if}
        {#if team.can_restore && team.status!=='running'}
          <details>
            <summary><i class="indicator"><Icon name="chevron-down" size={12}/></i>{t('历史版本')} · {team.versions.length}</summary>
            {#each team.versions as version,i}
              <div>
                <span>{version.title || team.versions.length-i} · {version.tasks} {t('制作任务数')} · {version.summary}</span>
                {#if version.changed.length}<small>{t('结果不同的任务')} {version.changed.join(' / ')}</small>{/if}
                <button disabled={blocked || !version.id || team.rework?.status==='running'} aria-pressed={version.pinned}
                  onclick={()=>control({op:'team_pin',id:team.id,version:version.id,pinned:!version.pinned})}>{version.pinned?t('取消固定'):t('固定此版')}</button>
                <button disabled={blocked} onclick={()=>control({op:'team_restore',id:team.id,version:version.id})}>{version.measured?t('恢复此版'):t('恢复并复核')}</button>
              </div>
            {/each}
          </details>
        {/if}
        {#if team.status==='running' && !team.review}
          <button onclick={()=>control({op:'team_cancel',id:team.id,pause:true})}>{t('暂停并保留进度')}</button>
        {/if}
        <button onclick={()=>control({op:'team_cancel',id:team.id})}>放弃协作</button>
      {:else}
        <button disabled={parts.length>=(explicit?256:16)} onclick={()=>parts.push({role:'bass',clip:0})}>添加成员</button>
        <button class="primary" disabled={blocked || invalid || !prompt.trim() || !budget || !first || !last || !selection.model}
          onclick={()=>control({op:'team_start',plan:{...limits,revision:conversation.script_limits.revision,prompt,palette:palette.trim()||undefined,distinct_instruments:distinct,review_audio:reviewAudio,auto_rework:autoRework||undefined,first_bar:first,last_bar:last,parts:assignments,selection,token_budget:budget}})}>开始协作</button>
      {/if}
    </div>
    {/if}
    </section>
  </details>
{/if}

<style>
  .balance {min-width:0;width:100%}
  .balance-tracks {display:grid;grid-template-columns:repeat(auto-fit,minmax(100px,1fr));gap:4px;max-height:136px;overflow:auto;margin-block:6px}
  .balance label {overflow-wrap:anywhere}
  .team { scroll-margin-top:16px; margin-block:8px; min-width:0; overflow-wrap:anywhere; }
  summary { display:inline-flex; align-items:center; gap:7px; max-width:100%; list-style:none; cursor:pointer; }
  .team-trigger { min-height:32px; padding:4px 8px; border-radius:6px; color:var(--subtle); line-height:1.35; transition:background-color 130ms var(--ease),color 130ms var(--ease); }
  .team-trigger strong { color:var(--ink); font-size:13px; font-weight:550; }
  .team-trigger:hover { color:var(--ink); background:var(--surface-hover); }
  .team[open] > .team-trigger { background:var(--selection); color:var(--brand-text); }
  .team[open] > .team-trigger strong { color:inherit; }
  .team-state { display:inline-flex; flex:0 0 auto; align-items:center; gap:5px; margin-inline:2px; font-size:11.5px; color:var(--subtle); }
  .team-state::before { content:''; width:6px; height:6px; border-radius:50%; background:currentColor; }
  .team-state[data-state=running] { color:var(--brand-text); }
  .team-state[data-state=paused] { color:var(--warning); }
  .team-state:is([data-state=ready],[data-state=staged]) { color:var(--success); }
  .indicator { display:inline-flex; flex:none; transform:rotate(-90deg); transition:transform 145ms var(--ease-out); }
  details[open] > summary .indicator { transform:rotate(0); }
  .team-body { text-align:start; margin-top:5px; padding:10px 12px; border-left:2px solid var(--selection-line); background:var(--panel); border-radius:0 6px 6px 0; animation:studio-fade-up 145ms var(--ease-out) both; }
  .team-body details { margin-block:8px; border-bottom:1px solid var(--line-soft); padding-block:6px; }
  .team-body summary { color:var(--brand-text); }
  .team-body summary:hover { color:var(--ink); }
  .team[open] > summary { position:sticky; top:0; z-index:2; background:var(--paper); box-shadow:0 0 0 1px var(--selection-line); }
  .team-body h3 { margin:14px 0 7px; line-height:1.45; color:var(--ink); font-size:13px; font-weight:600; }
  .team-body h3:first-child { margin-top:0; }
  .team-body p { margin:7px 0; line-height:1.55; }
  .pass-info, .team-body small, .rules p { color:var(--subtle); font-size:12px; }
  .team-body input[type=checkbox] { margin:0 6px 0 0; vertical-align:middle; }
  .team-body .tone-row input[placeholder] { flex:1 1 170px; }
  .team-body .range-row, .team-body .tone-row { gap:8px 16px; margin:8px 0; }
  .team-body textarea { width:100%; min-height:66px; display:block; }
  .team-body :is(textarea,input:not([type=checkbox]),select) { background-color:var(--canvas); padding:6px 8px; }
  .team-body :is(input,select,button,textarea) { scroll-margin-top:42px; }
  .team-body select:not([multiple]) { padding-right:24px; }
  .team-body button.primary { background:var(--brand); color:var(--on-brand); padding-inline:14px; }
  .members { max-height: 34vh; overflow:auto; }
  .members > div { border-bottom:1px solid var(--line); padding-block:5px; }
  input[placeholder] { flex:1 1 100%; }
  div { display:flex; align-items:center; gap:6px; flex-wrap:wrap; margin-block:6px; }
  span, select { flex:1 1 80px; min-width:0; }
  input, select, textarea, button { max-width:100%; border-radius:5px; color:inherit; font:inherit; }
  input[type=number] { width:6em; }
  textarea { width:100%; resize:vertical; }
  button:disabled { opacity:.48; }
  button:enabled { cursor:pointer; }
</style>
