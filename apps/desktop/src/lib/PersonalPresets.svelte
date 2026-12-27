<script lang="ts">
  import DialogClose from './ui/DialogClose.svelte';
  import { onDestroy } from 'svelte';
  import { studio, type Snapshot, type StudioAction } from './studio';

  type Item = { id:string; name:string; instrument:string; style:string; range:[number,number]; favorite:boolean;
    profile:string; pack:string|null; version:string; pads:number; parameters:number; track?:number|null; replaces?:string|null };
  type Page = { presets:Item[]; pending:Item[]; candidate_version:string|null; next_offset:number|null; total:number };
  let {snapshot,track,busy,error,onAct}: {snapshot:Snapshot;track?:number;busy:boolean;error:string;onAct:(action:StudioAction)=>Promise<boolean>}=$props();
  let dialog:HTMLDialogElement;
  let page=$state.raw<Page>();
  let selected=$state<number>();
  let pitch=$state<number>();
  let query=$state(''), favorites=$state(false), name=$state(''), style=$state(''), instrument=$state(''), message=$state('');
  let editing=$state.raw<Item>(), working=$state(false), audio:AudioContext|undefined;
  const tracks=$derived((snapshot.candidate?.previewTracks ?? snapshot.project.tracks).filter(t=>t.kind==='midi'&&!t.frozen));
  const disabled=$derived(working||busy||snapshot.conversation.running||snapshot.recording!=null);
  function stop(){
    if(audio)void audio.close();
    audio=undefined;
  }
  onDestroy(stop);
  async function run(fn:()=>Promise<void>){
    if (working) return;
    working=true;message='';
    try {await fn()} catch(e){message=String(e)} finally {working=false}
  }
  async function refresh(offset=0){
    const data=await studio.presets<Page>('list',{search:query,pitch,favorite:favorites||undefined,offset,limit:16});
    page=offset&&page?{...data,presets:[...page.presets,...data.presets]}:data;
  }
  export function show(){
    selected=tracks.find(t=>t.id===track)?.id??tracks[0]?.id;
    query=''; pitch=undefined; favorites=false; page=undefined; edit();
    dialog.showModal();void run(()=>refresh());
  }
  function edit(item?:Item){
    editing=item;name=item?.name??'';style=item?.style??'';instrument=item?.instrument??'';
  }
  function request(input:object){
    void run(async()=>{await studio.presets('propose',input);edit();await refresh()});
  }
  function save(replace:boolean){
    request({name,style,instrument:instrument||undefined,preset_id:editing?.id,
      track:replace?selected:undefined,expected_candidate:replace?page?.candidate_version:undefined});
  }
  function decide(item:Item,approve:boolean){
    void run(async()=>{
      stop();
      await studio.presets('review',{preset_id:item.id,approve});
      if(approve && item.replaces){
        const key='barstride.instrument.default';
        try { if(localStorage.getItem(key)===item.replaces)localStorage.setItem(key,item.id); }
        catch { message='无法保存新轨音色偏好'; }
      }
      edit();
      await refresh();
    });
  }
  function listen(item:Item){
    void run(async()=>{
      stop();
      const wav=await studio.presetAudio(item.id);
      if(!dialog.open)return;
      const ctx=audio=new AudioContext();
      const source=ctx.createBufferSource();
      source.buffer=await ctx.decodeAudioData(wav);
      if(ctx!==audio)return;
      source.connect(ctx.destination);
      source.onended=()=>{if(audio===ctx)stop()};
      await ctx.resume();
      if(audio===ctx)source.start();
    });
  }
  function apply(item:Item){
    if(selected==null||!page)return;
    const target=selected,version=page.candidate_version;
    void run(async()=>{
      stop();
      const ok=await onAct({kind:'propose_batch',expected_revision:snapshot.project.revision,expected_candidate:version,
        groups:[{tool:'propose_track_instrument',args:{track:target,instrument:item.id}}]});
      if(ok)dialog.close();else message=error||'请检查当前轨道和待审候选';
    });
  }
</script>

<dialog class="studio-dialog" bind:this={dialog} aria-labelledby="preset-title" onclose={stop}>
  <header class="section-heading"><h2 id="preset-title">个人音色库</h2><button type="button" onclick={()=>{try{localStorage.removeItem('barstride.instrument.default');message='已恢复新轨默认音色'}catch{message='无法保存新轨音色偏好'}}}>恢复新轨默认音色</button><DialogClose/></header>
  <p>确认保存后可跨工程使用。载入音色只生成整轨候选。</p>
  {#if message}<p role="alert">{message}</p>{/if}
  {#if page}
    {#if page.pending.length}
      <section><h3>待确认的音色</h3>
        {#each page.pending as item (item.id)}
          <div class="row review">
            {@render details(item)}
            {#if item.replaces}<small>{item.track?'替换音色与标签':'更新标签或收藏'}</small>{/if}
            <button disabled={disabled} onclick={()=>listen(item)}>试听</button>
            <button disabled={disabled} onclick={()=>decide(item,false)}>放弃</button>
            <button class="primary" disabled={disabled} onclick={()=>decide(item,true)}>{item.replaces?'确认更新':'确认保存'}</button>
          </div>
        {/each}
      </section>
    {/if}
    <section>
      <label>来源与目标轨道
        <select bind:value={selected} disabled={disabled||!tracks.length}>
          {#each tracks as t (t.id)}<option value={t.id}>{t.name||'MIDI'} · {t.id}</option>{/each}
        </select>
      </label>
      {#if !tracks.length}<p>请先添加未冻结的 MIDI 轨。</p>{:else if page.candidate_version}<p>使用当前候选中的音色。</p>{/if}
      <div class="row">
        <input placeholder="音色名称" aria-label="音色名称" maxlength="64" bind:value={name} />
        <input placeholder="乐器" aria-label="乐器" maxlength="64" bind:value={instrument} />
        <input placeholder="风格" aria-label="风格" maxlength="64" bind:value={style} />
        {#if editing}
          <button disabled={disabled||!name.trim()} onclick={()=>save(false)}>修改标签</button>
          <button onclick={()=>edit()}>取消</button>
        {/if}
        <button disabled={disabled||selected==null||!name.trim()} onclick={()=>save(true)}>{editing?'用轨道音色替换':'提交保存'}</button>
      </div>
    </section>
    <form class="row" onsubmit={e=>{e.preventDefault();void run(()=>refresh())}}>
      <input type="search" bind:value={query} placeholder="搜索名称、乐器或风格" aria-label="搜索个人音色"/>
      <input type="number" min="0" max="127" bind:value={pitch} placeholder="MIDI 音高" aria-label="MIDI 音高"/>
      <label><input type="checkbox" bind:checked={favorites} disabled={disabled} onchange={e=>{favorites=e.currentTarget.checked;void run(()=>refresh())}}/>仅收藏</label>
      <button disabled={disabled}>搜索</button>
    </form>
    {#each page.presets as item (item.id)}
      <div class="row">
        {@render details(item)}
        <button disabled={disabled} onclick={()=>listen(item)}>试听</button>
        <button disabled={disabled} aria-pressed={item.favorite} onclick={()=>request({preset_id:item.id,favorite:!item.favorite})}>{item.favorite?'取消收藏':'收藏'}</button>
        <button disabled={disabled} onclick={()=>{
          try { localStorage.setItem('barstride.instrument.default',item.id);message='已设为新轨默认音色'; }
          catch { message='无法保存新轨音色偏好'; }
        }}>新轨默认</button>
        <button disabled={disabled} onclick={()=>edit(item)}>编辑</button>
        <button disabled={disabled||selected==null} onclick={()=>apply(item)}>载入候选</button>
      </div>
    {:else}<p>暂无匹配的个人音色。</p>{/each}
    {#if page.next_offset!=null}<button disabled={disabled} onclick={()=>void run(()=>refresh(page?.next_offset??0))}>加载更多</button>{/if}
  {/if}
</dialog>
{#snippet details(item:Item)}
  <div class="meta"><strong>{item.favorite?'★ ':''}{item.name}</strong>
    <small>{item.instrument} · {item.style||'—'} · MIDI {item.range.join('–')}</small>
    <small>{item.pads?'采样器':item.profile==='surge'?'Surge XT':item.profile} · {item.pack||'BarStride'} {item.version}
      {#if item.pads} · {item.pads} 个采样键区{/if}
      {#if item.parameters} · {item.parameters} 个参数{/if}
    </small>
  </div>
{/snippet}
<style>
  .studio-dialog { width:min(720px,calc(100vw - 42px)); }
  section { margin:12px 0; padding:12px; border:1px solid var(--line); border-radius:8px; background:var(--panel); }
  .row,label { display:flex; align-items:center; gap:7px; flex-wrap:wrap; }
  .row { margin-top:10px; }
  select,input:not([type=checkbox]) { min-width:96px; flex:1; }
  input[type=number] { max-width:112px; }
  .meta { flex:1 1 200px; overflow-wrap:anywhere; }
  small,p { display:block; color:var(--subtle); line-height:1.55; font-size:12px; }
  p[role=alert]{color:var(--danger,var(--ink))}
  h3 { font-size:13px; margin:0; }
</style>
