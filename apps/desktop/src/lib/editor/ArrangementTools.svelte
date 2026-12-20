<script lang="ts">
  import type {Snapshot, StudioAction} from '../studio';
  let {project, tick, trackId, clipId, loop, busy, onAct}: {
    project:Snapshot['project']; tick:number; trackId:number|null; clipId:number|null;
    loop:{start:number;end:number}|null; busy:boolean; onAct:(action:StudioAction)=>void
  }=$props();
  let dialog:HTMLDialogElement;
  let tracks=$state<number[]>([]);
  let clips=$state<number[]>([]);
  let name=$state('');
  let ticks=$state(960);
  let before=$state<number|null>(null);
  function apply(edit:Extract<StudioAction,{kind:'arrange'}>['edit']) {
    onAct({kind:'arrange',edit});
    dialog.close();
  }
  function open() {
    tracks=trackId==null?[]:[trackId];
    clips=clipId==null?[]:[clipId];
    before=null;
    dialog.showModal();
  }
</script>

<button type="button" class="plain" onclick={open}>整理</button>
{#each project.layout.folders as f (f.id)}
  <button type="button" class="plain folder" disabled={busy} aria-expanded={!f.collapsed}
    onclick={()=>onAct({kind:'arrange',edit:{op:'fold',id:f.id,collapsed:!f.collapsed}})}>
    {f.collapsed?'▸':'▾'} {f.name} · {f.tracks.length}
  </button>
{/each}

<dialog bind:this={dialog} aria-label="工程整理" onkeydown={e=>e.stopPropagation()}>
  <header><strong>工程整理</strong><button type="button" class="plain" onclick={()=>dialog.close()}>关闭</button></header>
  <fieldset disabled={busy}>
    <div class="choices">
      {#each project.tracks as t (t.id)}
        {@const folder=project.layout.folders.find(f=>f.tracks.includes(t.id))}
        <div class="row">
          <label><input type="checkbox" bind:group={tracks} value={t.id}/> {t.name || '#'+t.id} {folder?' · '+folder.name:''}</label>
          {#each t.clips as c (c.id)}
            <label><input type="checkbox" bind:group={clips} value={c.id}/> #{c.id} · {c.start}</label>
          {/each}
        </div>
      {/each}
    </div>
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
          <option value={t.id}>移到 {t.name || '#'+t.id} 前</option>
        {/each}
      </select>
      <button disabled={!tracks.length || (before!=null && tracks.includes(before))} onclick={()=>apply({op:'reorder',tracks,before})}>移动所选轨道</button>
    </div>
    <div class="row">
      <strong>片段 · {clips.length}</strong>
      <label>偏移 tick <input type="number" step="1" bind:value={ticks}/></label>
      <button disabled={!clips.length || !ticks || !Number.isInteger(ticks)} onclick={()=>apply({op:'shift',clips,ticks})}>移动所选片段</button>
    </div>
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
  dialog { width: min(680px,92vw); padding: 18px; border: 1px solid var(--line); border-radius: 12px; color: var(--ink); background:var(--paper); }
  header,.row,label {display:flex;flex-wrap:wrap;align-items:center;gap:8px}
  header {justify-content:space-between;margin-bottom:10px}
  fieldset {border:0;padding:0;min-width:0}
  .row {padding:7px 0;border-bottom:1px solid var(--line)}
  .choices {max-height:38vh;overflow:auto;background:var(--panel);padding-inline:9px}
  .choices label:first-child {min-width:160px;font-weight:600}
  input[type=number]{width:90px}
  .folder {max-width:135px;overflow:hidden;text-overflow:ellipsis}
</style>
