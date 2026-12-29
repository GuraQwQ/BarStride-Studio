<script lang="ts">
  import Icon from '../ui/Icon.svelte';
  import {onDestroy} from 'svelte';
  import {studio,timingAt,TICKS_PER_BEAT,type LibraryImport,type Snapshot,type StudioAction} from '../studio';
  import {previewAudio,type Library} from './mediaLibrary';
  import { hint } from '../ui/hint.svelte';
  let {project,assets,trackId,tick,playing,busy,onAct,dragging=$bindable(),open=$bindable(false)}:{
    project:Snapshot['project']; assets:Snapshot['assets']; trackId:number|null; tick:number; playing:boolean; busy:boolean;
    onAct:(action:StudioAction)=>void; dragging?:number|LibraryImport; open?:boolean
  }=$props();
  let query=$state('');
  const target=$derived(project.tracks.find(t=>t.id===trackId && t.kind==='audio' && !t.frozen));
  const status=$derived(new Map(assets.map(a=>[a.path,a.status])));
  const items=$derived(project.tracks.flatMap(t=>t.clips.flatMap(c=>{
    if(!c.audio) return [];
    const file=c.audio.file;
    const tags=project.layout.tags?.[file]?.join(' ') ?? '';
    return (file+' '+tags+' '+t.name+' #'+c.id).toLowerCase().includes(query.trim().toLowerCase())
      ? [{c,file,tags,name:t.name || '#'+t.id,ready:status.get(file)==='ready'}] : [];
  })));
  let global=$state(false);
  let library=$state.raw<Library>();
  let bank=$state('');
  let filter=$state('');
  let first=$state(0);
  let active=$state('');
  let loading=$state(false);
  let notice=$state('');
  let sync=$state(true);
  let bpm=$state<number>();
  let tonic=$state('');
  let detail=$state.raw<Library['analysis']>(null);
  let player=$state.raw<ReturnType<typeof previewAudio>>();
  let request=0;
  function stop() {
    if (!player) return;
    player.audio.pause();
    URL.revokeObjectURL(player.url);
    player=undefined;
  }
  function cancel() {request++;loading=false;stop();}
  onDestroy(cancel);
  $effect(()=>{if (!open||!global) cancel()});
  async function browse(offset=0,change?:'add'|'remove') {
    cancel();
    const seq=request;
    loading=true;notice='';active='';detail=null;
    try {
      if (change) {
        const id=await studio.chooseLibrary(change==='remove'?bank:undefined);
        if (seq!==request || !id&&change==='add') return;
        bank=id??'';
      }
      if (!bank) {
        const all=await studio.mediaLibrary({});
        if(seq!==request) return;
        library=all;
        bank=all.banks[0]?.id??'';
      }
      if (!bank) return;
      const page=await studio.mediaLibrary({bank,query:filter,offset,limit:40});
      if(seq===request) {library=page;first=offset;}
    } catch(e) {
      if(seq===request) {
        notice=String(e);
        if(library) library={...library,items:[],total:0,next_offset:null};
      }
    } finally {if(seq===request) loading=false;}
  }
  const targetBpm=$derived(60_000_000/(timingAt(tick,project).microsPerQuarter??600_000_000/timingAt(tick,project).bpmTenths));
  const origin=$state({tick:0,playing:false});
  function follow(p:NonNullable<typeof player>) {
    const ratio=(p.bpm?targetBpm/p.bpm:1)/p.factor;
    if (ratio<.25||ratio>4) {notice='同步倍率超出试听范围，请核对原速';stop();return;}
    if (p.audio.playbackRate!==ratio) p.audio.playbackRate=ratio;
    if (!p.bpm || !origin.playing) return;
    const elapsed=(tick-origin.tick)*60/(TICKS_PER_BEAT*p.bpm*p.factor);
    if (!playing || elapsed<0 || elapsed>=p.audio.duration) {stop();return;}
    if (Math.abs(p.audio.currentTime-elapsed)>.1) p.audio.currentTime=elapsed;
  }
  $effect(()=>{if(player) follow(player)});
  async function listen(id:string) {
    cancel();
    const seq=request;
    active=id;loading=true;notice='';detail=null;
    try {
      const {analysis}=await studio.mediaLibrary({bank,media_id:id,tick:Math.round(tick),source_bpm:bpm,source_key:tonic.trim()||undefined});
      if (seq!==request || !analysis) return;
      detail=analysis;
      const p=previewAudio(analysis,sync);
      origin.playing=playing;origin.tick=Math.floor(tick/TICKS_PER_BEAT)*TICKS_PER_BEAT;
      player=p;
      p.audio.onended=()=>{if(player===p) stop()};
      follow(p);
      if (player===p) await p.audio.play();
    } catch(e) {if(seq===request){notice=String(e);stop();}}
    finally {if(seq===request) loading=false;}
  }
</script>

<button type="button" class="toolbar-ghost action-icon" aria-label="媒体池" aria-expanded={open}
  use:hint={{ title: '媒体池', detail: '浏览工程片段与全局素材库，按工程速度和调性试听' }}
  onclick={()=>open=!open}><Icon name="media" size={15}/></button>
{#if open}
  <aside aria-label="媒体池" class:dragging={dragging!=null}>
    <header>
      <button aria-pressed={!global} onclick={()=>global=false}>工程 · {items.length}</button>
      <button aria-pressed={global} onclick={()=>{global=true;void browse()}}>全局素材库</button>
      <button type="button" class="plain" onclick={()=>open=false}>关闭</button>
    </header>
    {#if global}
      <div class="row">
        <select aria-label="素材目录" value={bank} disabled={loading} onchange={e=>{bank=e.currentTarget.value;void browse()}}>
          {#each library?.banks??[] as item}<option value={item.id}>{item.name} · {item.id.slice(0,5)}</option>{/each}
        </select>
        <button disabled={loading} onclick={()=>browse(0,'add')}>添加目录</button>
        <button disabled={loading||!bank} title="仅取消登记，保留源文件" onclick={()=>browse(0,'remove')}>移出库</button>
      </div>
      <div class="row">
        <input type="search" aria-label="搜索全局素材" placeholder="名称或子目录" bind:value={filter} onkeydown={e=>{if(e.key==='Enter'&&!e.isComposing) void browse()}}/>
        <button disabled={!bank||loading} onclick={()=>browse()}>搜索</button>
      </div>
      <div class="row">
        <label><input type="checkbox" bind:checked={sync} onchange={stop}/>同步试听</label>
        <small>{targetBpm.toFixed(1)} BPM · {project.keySignature||'未设调号'}</small>
        <button disabled={!player} onclick={stop}>停止</button>
      </div>
      <div class="row">
        <label>原速<input class="value" type="number" min="20" max="300" placeholder="自动" step="any" bind:value={bpm}/></label>
        <label>原调<input class="value" placeholder="如 Dm" bind:value={tonic}/></label>
        <button disabled={!active||loading} onclick={()=>listen(active)}>重听</button>
      </div>
      <small>试听前 12 秒。原速来自标签、文件名或起音估算，原调来自文件名。可手填覆盖。拖入轨道使用原文件。</small>
      {#if detail}
        <output>{detail.source_bpm?.toFixed(1)??'未知'} BPM · {detail.source_key??'未知调号'}
          {#if detail.source_key_origin==='filename'}（文件名推断，未分析调性）{:else if detail.source_key_origin==='input'}（手动指定）{/if}
          {#if sync} → {detail.tempo_ratio?.toFixed(2)??'1'}× · {detail.semitones??0} 半音{/if}</output>
      {/if}
      {#if loading}<small role="status">正在读取素材…</small>{/if}
      {#if notice}<small role="alert">{notice}</small>{/if}
      {#each library?.items??[] as item (item.id)}
        {@const source={path:item.path,library:{bank,media_id:item.id}}}
        <div class="row">
          <button class="label" class:selected={active===item.id} disabled={busy||loading} title={item.name}
            draggable="true" ondragstart={e=>{dragging=source;e.dataTransfer?.setData('text/x-barstride-clip',item.id)}}
            ondragend={()=>dragging=undefined} onclick={()=>listen(item.id)}>▶ {item.name}</button>
          <button disabled={busy||loading} onclick={()=>{stop();onAct({kind:'import_audio',...source,track:target?.id,start:Math.round(tick)})}}>导入</button>
        </div>
      {:else}
        {#if !loading&&!notice}<small>{bank?'没有符合条件的素材':'添加本地文件夹，可跨工程使用。'}</small>{/if}
      {/each}
      {#if library?.total}
        <header>
          <button disabled={!first||loading} onclick={()=>browse(first-40)}>上一页</button>
          <small>{first+1}–{first+library.items.length} / {library.total}</small>
          <button disabled={library.next_offset==null||loading} onclick={()=>browse(library?.next_offset??0)}>下一页</button>
        </header>
      {/if}
    {:else}
    <input type="search" aria-label="搜索素材" placeholder="文件、标签、轨道或片段编号" bind:value={query}/>
    <small>拖到音频轨，或选中音频轨后在播放头放置。标签按空格分隔。</small>
    {#each items as {c,file,tags,name,ready} (c.id)}
      <article>
        <button type="button" class="label" title={file} disabled={busy || !ready} draggable={ready}
          ondragstart={e=>{ dragging=c.id; e.dataTransfer?.setData('text/x-barstride-clip',String(c.id)); }}
          ondragend={()=>dragging=undefined}
          onclick={()=>onAct({kind:'preview_take',clip:c.id,start:c.start,end:c.start+c.length})}>
          {ready?'▶':'离线'} #{c.id} · {name} · {file}
        </button>
        <input aria-label={'标签 #'+c.id} placeholder="素材标签" disabled={busy} value={tags}
          onchange={e=>onAct({kind:'arrange',edit:{op:'tag_media',clip:c.id,tags:e.currentTarget.value.split(/\s+/)}})}/>
        <button type="button" disabled={busy || !ready || !target} onclick={()=>target && onAct({kind:'arrange',edit:{op:'place_media',clip:c.id,track:target.id,start:Math.round(tick)}})}>放置</button>
      </article>
    {:else}<p>没有符合条件的音频片段</p>{/each}
    {/if}
  </aside>
{/if}

<style>
  .toolbar-ghost { min-height:25px; padding:2px 7px; font-size:12px; border-color:transparent; background:transparent; color:var(--subtle); border-radius:5px; }
  .toolbar-ghost:hover:enabled { color:var(--ink); background:var(--recessed); border-color:transparent; }
  .toolbar-ghost[aria-expanded="true"] { background:var(--selection); border-color:var(--selection-line); color:var(--brand-text); }
  aside {position:fixed;z-index:22;inset:18% auto auto 16px;width:min(340px,85vw);max-height:66vh;overflow:auto;display:grid;gap:8px;white-space:normal;padding:14px;background:var(--paper);border:1px solid var(--line);border-radius:12px;box-shadow:0 10px 30px #0002}
  aside.dragging {pointer-events:none;opacity:.35}
  header {display:flex;align-items:center;justify-content:space-between}
  .row,label {display:flex;align-items:center;gap:5px;min-width:0}
  .row :is(select,.label,input[type=search]) {flex:1;min-width:0}
  .row .value {width:66px}
  button[aria-pressed=true],.selected {background:var(--selection);color:var(--brand-text)}
  output {color:var(--brand-text);font-variant-numeric:tabular-nums}
  small {color:var(--subtle)}
  article {display:grid;grid-template-columns:minmax(0,1fr) auto;gap:5px;border-top:1px solid var(--line-soft);padding-top:6px}
  input, .label {min-width:0}
  .label {grid-column:1/-1;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;text-align:left;cursor:grab}
</style>
