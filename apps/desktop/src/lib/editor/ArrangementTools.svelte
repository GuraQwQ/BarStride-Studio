<script lang="ts">
  import Icon from '../ui/Icon.svelte';
  import type {Snapshot, StudioAction, RangeEdit} from '../studio';
  import { hint } from '../ui/hint.svelte';
  let {project, loopback, tick, trackId, clipId, loop, busy, onAct, picked=$bindable([])}: {
    loopback:Snapshot['loopback'];picked?:number[];
    project:Snapshot['project']; tick:number; trackId:number|null; clipId:number|null;
    loop:{start:number;end:number}|null; busy:boolean; onAct:(action:StudioAction)=>void
  }=$props();
  let dialog:HTMLDialogElement;
  let listing=$state(false);
  let pages=$state<Record<number,number>>({});
  function selectClip(id:number,checked:boolean){
    clips=checked?[...new Set([...clips,id])]:clips.filter(current=>current!==id);
  }
  let transferPanel:HTMLDetailsElement;
  let transferText:HTMLTextAreaElement;
  let tracks=$state<number[]>([]);
  const linkedTracks=$derived.by(()=>{
    if (!listing || !tracks.length) return tracks;
    const owners=new Map(project.tracks.flatMap(t=>t.clips.map(c=>[c.id,t.id] as const)));
    const groups=new Map<string|number,Set<number>>();
    function add(group:string|number, track?:number) {
      if (track==null) return;
      if (!groups.has(group)) groups.set(group,new Set());
      groups.get(group)!.add(track);
    }
    for (const layer of project.layout.takes) add(layer.batch,owners.get(layer.clip));
    for (const comp of project.layout.comps) {
      add(comp.group,comp.track);
      for (const part of comp.segments) add(comp.group,owners.get(part.clip));
    }
    const ids=new Set(tracks);
    let count;
    do {
      count=ids.size;
      for (const group of groups.values()) {
        if ([...group].some(id=>ids.has(id))) for (const id of group) ids.add(id);
      }
    } while (count!==ids.size);
    return [...ids];
  });
  let clips=$state<number[]>([]);
  let regionDb=$state(0);
  let transfer=$state('');
  let invalid=$state(false);
  function pasteTemplate() {
    try {
      const data=JSON.parse(transfer);
      if(data.version!==1) throw new Error();
      if(data.template && typeof data.name==='string')apply({op:'load_template',name:data.name,template:data.template});
      else if(data.entries && active?.kind==='midi')apply({op:'import_articulations',track:active.id,entries:data.entries});
      else throw new Error();
    } catch {invalid=true;}
  }
  let name=$state('');
  let ticks=$state(960);
  let startTick=$state(0), endTick=$state(3840);
  let rangeMode=$state<RangeEdit['mode']>('split');
  let barAction=$state<'insert'|'delete'|'copy'|'move'|'replace'>('copy');
  let first=$state(1),last=$state(4),destination=$state(5);
  const needsTarget=$derived(!['insert','delete'].includes(barAction));
  let before=$state<number|null>(null);
  let semitones=$state(2), cents=$state(0);
  let msb=$state(0), lsb=$state(0), program=$state(0);
  const active=$derived(project.tracks.find(t=>t.id===trackId));
  const current=$derived(active?.clips.find(c=>c.id===clipId));
  const at=$derived(current ? Math.round(tick)-current.start : -1);
  function apply(edit:Extract<StudioAction,{kind:'arrange'}>['edit']) {
    onAct({kind:'arrange',edit});
    dialog.close();
  }
  function open() {
    tracks=trackId==null?[]:[trackId];
    clips=picked.length?[...picked]:clipId==null?[]:[clipId];
    startTick=loop?.start??Math.max(0,Math.round(tick));
    endTick=loop?.end??startTick+3840;
    before=null;
    listing=true;
    pages={};
    dialog.showModal();
  }
</script>

<button type="button" class="toolbar-ghost action-icon" aria-label="整理" use:hint={{ title: '工程整理', detail: '管理文件夹分组、轨道重排、批量命名、轨道模板与时间线标记' }} onclick={open}><Icon name="organize" size={15}/>{picked.length ? ` · ${picked.length}` : ''}</button>
{#if picked.length}<button type="button" class="toolbar-ghost" onclick={()=>picked=[]}>清除多选</button>{/if}
{#each project.layout.folders as f (f.id)}
  <button type="button" class="folder-pill" disabled={busy} aria-expanded={!f.collapsed}
    use:hint={{ title: `文件夹：${f.name}`, detail: f.collapsed ? '点击展开该文件夹内的轨道' : '点击折叠该文件夹内的轨道' }}
    onclick={()=>onAct({kind:'arrange',edit:{op:'fold',id:f.id,collapsed:!f.collapsed}})}>
    {f.collapsed?'▸':'▾'} {f.name} · {f.tracks.length}
  </button>
{/each}

<dialog bind:this={dialog} onclose={()=>listing=false} aria-label="工程整理" onkeydown={e=>e.stopPropagation()}>
  <header><strong>工程整理</strong><button type="button" class="plain" onclick={()=>dialog.close()}>关闭</button></header>
  <fieldset disabled={busy}>
    <legend>全轨小节编辑</legend>
    <div class="row">
      <select aria-label="小节操作" bind:value={barAction}>
        <option value="insert">插入空小节</option><option value="delete">删除并合拢</option>
        <option value="copy">复制并插入</option><option value="move">移动</option><option value="replace">复制并替换</option>
      </select>
      <label>起始小节 <input type="number" min="1" bind:value={first}/></label>
      <label>结束小节 <input type="number" min={first} bind:value={last}/></label>
      {#if needsTarget}<label>目标小节 <input type="number" min="1" bind:value={destination}/></label>{/if}
      <button type="button" disabled={!first || last<first || !last || needsTarget && !destination}
        onclick={()=>apply({op:'bars',action:barAction,first_bar:first,last_bar:last,before_bar:needsTarget?destination:undefined})}>应用到全轨</button>
    </div>
    <small>按编辑前的小节编号定位。跨界音符和片段会切开，移动和复制插在目标小节前。</small>
  </fieldset>
  <fieldset disabled={busy}>
    <legend>跨轨区间 · {tracks.length} 轨</legend>
    <div class="row">
      <select aria-label="区间操作" bind:value={rangeMode}>
        <option value="split">在两端切开</option><option value="erase">清空并留白</option>
        <option value="ripple_delete">删除并合拢</option><option value="insert">插入等长空白</option>
        <option value="duplicate">紧接着复制</option>
      </select>
      <label>起点 tick <input min="0" type="number" bind:value={startTick}/></label>
      <label>终点 tick <input min={startTick+1} type="number" bind:value={endTick}/></label>
      {#if linkedTracks.length>tracks.length}
        <button type="button" onclick={()=>tracks=linkedTracks}>补选联动录音及合成轨（+{linkedTracks.length-tracks.length}）</button>
      {/if}
      <button disabled={!tracks.length || !Number.isInteger(startTick)||!Number.isInteger(endTick)||startTick<0||endTick<=startTick}
        onclick={()=>apply({op:'range',mode:rangeMode,tracks,start:startTick,end:endTick})}>应用到勾选轨</button>
    </div>
    <small>默认使用循环范围，终点不含在内。跨变速点移动时，原始录音按实际时长平移，MIDI 按节拍移动。</small>
    {#if listing}
    <div class="choices">
      {#each project.tracks as t (t.id)}
        {@const folder=project.layout.folders.find(f=>f.tracks.includes(t.id))}
        <div class="row">
          <label><input type="checkbox" bind:group={tracks} value={t.id}/> {t.name || '#'+t.id} {folder?' · '+folder.name:''}</label>
          {#if t.clips.length>16}
            <button type="button" disabled={!pages[t.id]} onclick={()=>pages[t.id]--}>上一页</button>
            <span>{(pages[t.id]??0)+1} / {Math.ceil(t.clips.length/16)} · 已选 {t.clips.filter(c=>clips.includes(c.id)).length}</span>
            <button type="button" disabled={((pages[t.id]??0)+1)*16>=t.clips.length}
              onclick={()=>pages[t.id]=(pages[t.id]??0)+1}>下一页</button>
          {/if}
          {#each t.clips.slice((pages[t.id]??0)*16,((pages[t.id]??0)+1)*16) as c (c.id)}
            <label><input type="checkbox" checked={clips.includes(c.id)} onchange={e=>selectClip(c.id,e.currentTarget.checked)}/> #{c.id} · {c.start}</label>
          {/each}
        </div>
      {/each}
    </div>
    {/if}
    <div class="row">
      <strong>轨道 · {tracks.length}</strong>
      <input aria-label="名称或前缀" placeholder="名称或前缀" maxlength="64" bind:value={name}/>
      <button disabled={!tracks.length || !name.trim()} onclick={()=>apply({op:'folder',tracks,name})}>归入文件夹</button>
      <button disabled={!tracks.length} onclick={()=>apply({op:'folder',tracks,name:''})}>移出文件夹</button>
      <button disabled={!tracks.length || !name.trim()} onclick={()=>apply({op:'rename',tracks,prefix:name})}>按序命名</button>
    </div>
    <div class="row">
      <select aria-label="轨道插入位置" bind:value={before}>
        <option value={null}>移至末尾</option>
        {#each project.tracks.filter(t=>!tracks.includes(t.id)) as t (t.id)}
          <option value={t.id}>移至此轨之前 · {t.name || '#'+t.id}</option>
        {/each}
      </select>
      <button disabled={!tracks.length || (before!=null && tracks.includes(before))} onclick={()=>apply({op:'reorder',tracks,before})}>移动所选轨道</button>
    </div>
    <div class="row">
      <strong>片段 · {clips.length}</strong>
      <label>偏移 tick <input type="number" step="1" bind:value={ticks}/></label>
      <button disabled={!clips.length || !ticks || !Number.isInteger(ticks)} onclick={()=>apply({op:'shift',clips,ticks})}>移动所选片段</button>
    </div>
    {#if clips.length>1}
      <div class="row">
        <button disabled={busy} onclick={()=>apply({op:'crossfade_selection',clips})}>按轨交叉淡化</button>
        {#if loop}
          <button disabled={busy} onclick={()=>loop && apply({op:'loop_selection',clips,end:loop.end})}>同步循环至选区末尾</button>
        {/if}
        <button disabled={busy || !name.trim()} onclick={()=>apply({op:'map_articulation',clips,at:Math.round(tick),name})}>按轨映射演奏法</button>
      </div>
    {/if}
    {#if loop && clips.length}
      <div class="row">
        <label>循环区增益 (dB)<input type="number" min="-100" max="24" step="0.1" bind:value={regionDb}/></label>
        <button disabled={busy || !Number.isFinite(regionDb)}
          onclick={()=>loop && apply({op:'region_gain',clip:clips[0],linked_clips:clips.slice(1),start:loop.start,end:loop.end,gain_db:regionDb})}>应用到所选录音</button>
      </div>
    {/if}
    <details>
      <summary>回环脉冲测量</summary>
      <p>勾选同采样率的原始录音，将播放头放在预期脉冲处。检测前后半秒内首次超过 0.25 的采样，正值表示偏晚。</p>
      <button disabled={!clips.length} onclick={()=>onAct({kind:'measure_loopback',clips,tick:Math.round(tick)})}>测量所选录音</button>
      {#if loopback}
        <p>{loopback.tick} tick · 通道差 {loopback.spread_frames??'—'} 帧</p>
        {#each loopback.inputs as i}<div>#{i.track} · Ch {i.channel+1} · {i.delta_frames??'未检出'} 帧</div>{/each}
      {/if}
    </details>
    <div class="row">
      <strong>工程轨道模板</strong>
      <button disabled={!active || !name.trim()} title="保留内置音源、效果、通道、演奏法和推子。忽略片段、自动化、路由与独奏静音"
        onclick={()=>active && apply({op:'save_template',track:active.id,name})}>保存当前轨</button>
      {#each Object.keys(project.layout.templates ?? {}) as key}
        <button onclick={()=>apply({op:'load_template',name:key})}>＋ {key}</button>
        <button class="plain" onclick={()=>{transfer=JSON.stringify({version:1,name:key,template:project.layout.templates?.[key]});transferPanel.open=true;invalid=false;requestAnimationFrame(()=>transferText.select());}}>导出文本</button>
        <button class="plain" aria-label={'移除模板 '+key} onclick={()=>apply({op:'delete_template',name:key})}>×</button>
      {/each}
    </div>
    <details bind:this={transferPanel}>
      <summary>跨工程模板与演奏法</summary>
      <textarea bind:this={transferText} rows="3" aria-label="模板或演奏法 JSON" bind:value={transfer} onfocus={e=>e.currentTarget.select()} oninput={()=>invalid=false}></textarea>
      <button disabled={!transfer.trim()} onclick={pasteTemplate}>导入并应用</button>
      {#if active?.kind==='midi'}
        <button disabled={!Object.keys(active.articulations).length} onclick={()=>transfer=JSON.stringify({version:1,entries:active?.articulations})}>导出演奏法文本</button>
      {/if}
      {#if invalid}<small role="alert">请检查文本版本，导入演奏法前选中 MIDI 轨</small>{/if}
    </details>
    {#if active?.kind==='midi'}
      <div class="row">
        <label>MIDI 通道<select value={active.midiChannel ?? 0} disabled={active.frozen}
          onchange={e=>active && apply({op:'midi_channel',track:active.id,channel:Number(e.currentTarget.value)||null})}>
          <option value={0}>自动</option>{#each Array(16) as _,i}<option value={i+1}>{i+1}</option>{/each}
        </select></label>
        {#if current}
          <button disabled={at<0 || at>=current.length || active.frozen}
            onclick={()=>current && apply({op:'finish_expression',clip:current.id,tick:at})}>在播放头松开踏板并复位弯音</button>
          <label>弯音半音数<input type="number" min="0" max="127" bind:value={semitones}/></label>
          <label>音分<input type="number" min="0" max="99" bind:value={cents}/></label>
          <button disabled={busy || active.frozen || at<0 || at>=current.length || !Number.isInteger(semitones) || !Number.isInteger(cents) || semitones<0 || semitones>127 || cents<0 || cents>=100}
            onclick={()=>current && apply({op:'bend_range',clip:current.id,tick:at,semitones,cents})}>在播放头设置弯音范围</button>
          <small>写入 MIDI RPN 0，音源响应需试听确认。</small>
          <label>Bank MSB<input type="number" min="0" max="127" bind:value={msb}/></label>
          <label>LSB<input type="number" min="0" max="127" bind:value={lsb}/></label>
          <label>Program<input type="number" min="0" max="127" bind:value={program}/></label>
          <button disabled={!name.trim() || at<0 || at>=current.length || active.frozen}
            onclick={()=>current && apply({op:'articulation',clip:current.id,tick:at,name,bank:[msb,lsb,program]})}>保存并插入演奏法</button>
          {#each Object.entries(active.articulations) as [key,bank]}
            <button disabled={at<0 || at>=current.length || active.frozen}
              onclick={()=>current && apply({op:'articulation',clip:current.id,tick:at,name:key,bank})}>{key} · {bank.join('/')}</button>
          {/each}
        {/if}
      </div>
    {/if}
    <div class="row">
      <strong>标记</strong>
      <button disabled={!name.trim()} onclick={()=>apply({op:'marker',name,start:Math.round(tick),end:null})}>标记播放头</button>
      <button disabled={!name.trim()||!loop} onclick={()=>loop && apply({op:'marker',name,start:loop.start,end:loop.end})}>标记循环范围</button>
      {#each project.layout.markers as m (m.id)}
        <button class="plain" onclick={()=>apply({op:'remove_marker',id:m.id})}>移除 {m.name}</button>
      {/each}
    </div>
  </fieldset>
</dialog>

<style>
  textarea { width:100%;resize:vertical; }
  dialog { width: min(680px,92vw); padding: 18px; border: 1px solid var(--line); border-radius: 12px; color: var(--ink); background:var(--paper); }
  header,.row,label {display:flex;flex-wrap:wrap;align-items:center;gap:8px}
  header {justify-content:space-between;margin-bottom:10px}
  fieldset {border:0;padding:0;min-width:0}
  .row {padding:7px 0;border-bottom:1px solid var(--line)}
  .choices {max-height:38vh;overflow:auto;background:var(--panel);padding-inline:9px}
  .choices label:first-child {min-width:160px;font-weight:600}
  input[type=number]{width:90px}
  .toolbar-ghost { min-height:25px; padding:2px 7px; font-size:12px; border-color:transparent; background:transparent; color:var(--subtle); border-radius:5px; }
  .toolbar-ghost:hover:enabled { color:var(--ink); background:var(--recessed); border-color:transparent; }
  .folder-pill { min-height:23px; max-width:152px; padding:1px 9px; font-size:11.5px; border-radius:999px; background:var(--selection); border-color:var(--selection-line); color:var(--brand-text); overflow:hidden; text-overflow:ellipsis; white-space:nowrap; }
  .folder-pill:hover:enabled { background:color-mix(in srgb, var(--brand) 16%, var(--paper)); border-color:var(--focus); color:var(--brand-text); }
  .folder-pill[aria-expanded="false"] { opacity:.82; }
</style>
