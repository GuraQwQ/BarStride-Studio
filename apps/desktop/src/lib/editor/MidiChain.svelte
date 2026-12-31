<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import type { Clip, MidiStage, StudioAction } from '../studio';
  let {clip,revision,disabled,onEdit,onClose}:{
    clip:Clip; revision:number; disabled:boolean;
    onEdit:(action:StudioAction)=>Promise<boolean>|void; onClose:()=>void
  }=$props();
  let dialog:HTMLDialogElement;
  const source=untrack(()=>({clip:clip.id,revision}));
  let chain=$state<MidiStage[]>(untrack(()=>$state.snapshot(clip.midiChain ?? [])));
  const stale=$derived(clip.id!==source.clip || revision!==source.revision);
  const names={chord:'和弦印章',arpeggio:'实时琶音',groove:'律动模板',transpose:'移调'};
  const chords:[string,number[]][]=[
    ['大三和弦',[4,7]],['小三和弦',[3,7]],['属七和弦',[4,7,10]],['大七和弦',[4,7,11]],
    ['小七和弦',[3,7,10]],['挂四和弦',[5,7]],['八度',[12]]
  ];
  const grooves:[string,number[]][]=[['八分摇摆',[0,160]],['十六分摇摆',[0,80]],['切分推进',[0,-32,0,24]],['后拍拖延',[0,0,58,0]]];
  onMount(()=>dialog.showModal());
  function add(kind: MidiStage['kind']) {
    if (chain.length>=8) return;
    if(kind==='chord')chain.push({kind,bypass:false,intervals:[4,7]});
    if(kind==='arpeggio')chain.push({kind,bypass:false,step:240,gate:80,order:'up'});
    if(kind==='groove')chain.push({kind,bypass:false,step:480,offsets:[0,160],strength:75});
    if(kind==='transpose')chain.push({kind,bypass:false,semitones:0});
  }
  function move(i:number,by:number){
    const [stage]=chain.splice(i,1);
    chain.splice(i+by,0,stage);
  }
  async function apply(e:SubmitEvent) {
    e.preventDefault();
    if(disabled || stale) return;
    if(await onEdit({kind:'set_midi_chain',...source,chain:$state.snapshot(chain)})!==false)dialog.close();
  }
</script>

<dialog bind:this={dialog} onclose={onClose} aria-label="MIDI 处理链">
  <form onsubmit={apply}>
    <header><strong>MIDI 处理链</strong><span>{chain.length} / 8</span></header>
    <p>按顺序处理当前片段的全部音符，播放和导出时生效。原谱可继续编辑。</p>
    <div class="add">
      {#each Object.entries(names) as [key,name]}
        <button type="button" disabled={chain.length>=8} onclick={()=>add(key as MidiStage['kind'])}>+ <span>{name}</span></button>
      {/each}
    </div>
    {#each chain as stage,i (stage)}
      <fieldset disabled={disabled || stale}>
        <legend>{i+1} · <span>{names[stage.kind]}</span></legend>
        <div>
          {#if stage.kind==='chord'}
            <label>和弦<select aria-label="和弦类型" value={stage.intervals.join(',')} onchange={e=>stage.kind==='chord' && (stage.intervals=e.currentTarget.value.split(',').map(Number))}>
              {#if !chords.some(([,v])=>v.join(',')===stage.intervals.join(','))}<option value={stage.intervals.join(',')}>{stage.intervals.join(',')}</option>{/if}
              {#each chords as [name,intervals]}<option value={intervals.join(',')}>{name}</option>{/each}
            </select></label>
          {:else if stage.kind==='arpeggio'}
            <label>音序<select bind:value={stage.order}><option value="up">上行</option><option value="down">下行</option><option value="up_down">往返</option></select></label>
            <label>步长 · tick<input type="number" min="1" max="15360" required bind:value={stage.step}/></label>
            <label>门长 %<input type="number" min="1" max="100" required bind:value={stage.gate}/></label>
          {:else if stage.kind==='groove'}
            <select aria-label="律动模板" value={stage.offsets.join(',')} onchange={e=>{
              if(stage.kind!=='groove')return;
              stage.offsets=e.currentTarget.value.split(',').map(Number);
              stage.step=stage.offsets[1]===160?480:240;
            }}>
              {#if !grooves.some(([,v])=>v.join(',')===stage.offsets.join(','))}<option value={stage.offsets.join(',')}>{stage.offsets.join(',')}</option>{/if}
              {#each grooves as [name,offsets]}<option value={offsets.join(',')}>{name}</option>{/each}
            </select>
            <label>强度 %<input type="number" min="0" max="100" required bind:value={stage.strength}/></label>
          {:else}
            <label>半音<input type="number" min="-127" max="127" required bind:value={stage.semitones}/></label>
          {/if}
        </div>
        <div>
          <label><input type="checkbox" bind:checked={stage.bypass}/>旁路</label>
          <button type="button" disabled={i===0} aria-label="向前移动" onclick={()=>move(i,-1)}>↑</button>
          <button type="button" disabled={i===chain.length-1} aria-label="向后移动" onclick={()=>move(i,1)}>↓</button>
          <button type="button" onclick={()=>chain.splice(i,1)}>移除</button>
        </div>
      </fieldset>
    {/each}
    {#if stale}<p role="alert">工程已修改，请重新打开 MIDI 处理链。</p>{/if}
    <footer><button type="button" onclick={()=>dialog.close()}>取消</button><button class="primary" disabled={disabled||stale}>应用处理链</button></footer>
  </form>
</dialog>

<style>
  dialog{width:min(740px,94vw);max-height:86vh;background:var(--panel);color:var(--ink);border:1px solid var(--line);border-radius:10px;padding:20px}
  header,div,fieldset,footer,label{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
  fieldset,header{justify-content:space-between}
  fieldset{min-width:0;border:1px solid var(--line);border-radius:7px;margin:12px 0;padding:10px}
  legend{color:var(--brand-text);padding:0 4px}p,header span{color:var(--subtle)}
  input[type=number]{width:74px}
  footer{justify-content:flex-end;margin-top:16px}
</style>
