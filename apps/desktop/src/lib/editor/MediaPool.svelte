<script lang="ts">
  import Icon from '../ui/Icon.svelte';
  import type {Snapshot,StudioAction} from '../studio';
  import { hint } from '../ui/hint.svelte';
  let {project,assets,trackId,tick,busy,onAct,dragging=$bindable(),open=$bindable(false)}:{
    project:Snapshot['project']; assets:Snapshot['assets']; trackId:number|null; tick:number; busy:boolean;
    onAct:(action:StudioAction)=>void; dragging?:number; open?:boolean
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
</script>

<button type="button" class="toolbar-ghost action-icon" aria-label="媒体池" aria-expanded={open}
  use:hint={{ title: '工程媒体池', detail: '浏览、检索与拖拽本工程中的音频素材片段' }}
  onclick={()=>open=!open}><Icon name="media" size={15}/></button>
{#if open}
  <aside aria-label="工程媒体池" class:dragging={dragging!=null}>
    <header><strong>媒体池 · {items.length}</strong><button type="button" class="plain" onclick={()=>open=false}>关闭</button></header>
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
  </aside>
{/if}

<style>
  .toolbar-ghost { min-height:25px; padding:2px 7px; font-size:12px; border-color:transparent; background:transparent; color:var(--subtle); border-radius:5px; }
  .toolbar-ghost:hover:enabled { color:var(--ink); background:var(--recessed); border-color:transparent; }
  .toolbar-ghost[aria-expanded="true"] { background:var(--selection); border-color:var(--selection-line); color:var(--brand-text); }
  aside {position:fixed;z-index:22;inset:18% auto auto 16px;width:min(340px,85vw);max-height:66vh;overflow:auto;display:grid;gap:8px;white-space:normal;padding:14px;background:var(--paper);border:1px solid var(--line);border-radius:12px;box-shadow:0 10px 30px #0002}
  aside.dragging {pointer-events:none;opacity:.35}
  header {display:flex;align-items:center;justify-content:space-between}
  article {display:grid;grid-template-columns:minmax(0,1fr) auto;gap:5px;border-top:1px solid var(--line-soft);padding-top:6px}
  input, .label {min-width:0}
  .label {grid-column:1/-1;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;text-align:left;cursor:grab}
</style>
