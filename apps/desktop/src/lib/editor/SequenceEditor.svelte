<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { pitchName, type Clip, type Note, type StepCell, type StepGrid, type StudioAction, type Track } from '../studio';

  let { clip, revision, mode, notes, drumKeys, track, disabled, onEdit, onPreview, onClose }: {
    clip:Clip; revision:number; mode:'steps'|'transform'; notes:Note[]; drumKeys?:[number,string][]; track?:Track;
    disabled:boolean; onEdit:(action:StudioAction)=>Promise<boolean>|void; onPreview:(pitch:number,velocity:number)=>void; onClose:()=>void;
  } = $props();

  let dialog: HTMLDialogElement;
  onMount(() => dialog.showModal());
  const signature = $derived([revision,clip.id,mode==='transform' ? notes.map(n=>n.id).join(',') : ''].join('/'));
  const initial = untrack(()=>signature);
  const stale = $derived(signature!==initial);
  const transforms = [
    ['arpeggio','琶音','步距 · tick',240,'同时起音的和弦按音高轮奏，负值从高到低。'],
    ['strum','扫弦','间隔 · tick',28,'逐音推迟起音，保留松键位置。负值从高到低。'],
    ['chop','切音','等份数',4,'切为 2–32 份，沿原时间分割弯音、压力与滑动。'],
    ['retrigger','切音并重触发表情','等份数',4,'切为 2–32 份，每份从头重放完整表情。'],
    ['grace','装饰音','音程 · 半音',-2,'在音头加入弱奏辅助音，音程为 ±1–12 半音。'],
    ['flam','倚击','间隔 · tick',42,'同键提前轻击，间隔为 1–240 tick。'],
    ['groove','律动模板','网格 · tick',240,'对齐最近格点，再按循环偏移调整起音。每格偏移最多半格。'],
    ['reverse','逆行','',0,'在选音首尾范围内镜像节奏，保留每音时值。'],
    ['crescendo','渐强与渐弱','力度增量',24,'按起音时间线性变化，负值渐弱。'],
  ] as const;
  let transform = $state(0);
  const current = $derived(transforms[transform]);
  let amount = $state<number>(240);
  let groove = $state('0, 32, -8, 38');
  const offsets = $derived(groove.trim().split(/[,，\s]+/).map(Number));
  const names = $derived(new Map(drumKeys));
  const rowName = (pitch:number) => track?.drumPads?.[pitch]?.name ?? names.get(pitch) ?? pitchName(pitch);
  function startGrid():StepGrid {
    if (clip.stepGrid) return $state.snapshot(clip.stepGrid);
    const keys = drumKeys?.length ? drumKeys.map(([p])=>p) : [36,38,42,46,41,43,49,51];
    return { step:240, swing:0, seed:1, rows:keys.slice(0,16).map(pitch=>({pitch,cycle:16,cells:[]})) };
  }
  let grid = $state<StepGrid>(untrack(startGrid));
  let index = $state(0);
  let at = $state(0);
  let extra = $state(37);
  let hits = $state(4);
  const row = $derived(grid.rows[index]);
  const cell = $derived(row?.cells.find(c=>c.at===at));
  const columns = $derived(Math.max(16,...grid.rows.map(r=>r.cycle)));
  const newCell = (at:number):StepCell => ({at,velocity:100,probability:100,repeat:1,shift:0,gate:90});
  let variant = $state<StepGrid>();
  let append = $state(false);
  const next = $derived(clip.start+clip.length);
  const occupied = $derived(!track || track.clips.some(c=>c.start<next+clip.length && c.start+c.length>next));
  function hit(i:number,step:number) {
    const selected = index===i && at===step;
    index=i;
    at=step;
    const r=grid.rows[i];
    const old=r.cells.findIndex(c=>c.at===step);
    if (old>=0 && selected) {r.cells.splice(old,1);return;}
    if (old<0) r.cells.push(newCell(step));
    onPreview(r.pitch,old<0 ? 100 : r.cells[old].velocity);
  }
  function shift(delta:number) {
    if (!row) return;
    for (const c of row.cells) c.at=(c.at+delta+row.cycle)%row.cycle;
    at=(at+delta+row.cycle)%row.cycle;
  }
  function fill() {
    if (!row || !Number.isInteger(hits) || hits<1 || hits>row.cycle) return;
    row.cells=Array.from({length:hits},(_,i)=>newCell(Math.floor(i*row.cycle/hits)));
    at=0;
  }
  function add() {
    grid.rows.push({pitch:extra,cycle:16,cells:[]});
    index=grid.rows.length-1;
    at=0;
  }
  let submitting=$state(false);
  const divisions=$derived(current[0]==='chop'||current[0]==='retrigger');
  const expanded=$derived.by(()=>{
    if(mode!=='transform')return 0;
    if(divisions)return notes.length*amount;
    if(current[0]==='flam'||current[0]==='grace')return notes.length*2;
    if(current[0]!=='arpeggio'||!amount)return notes.length;
    const chords=new Map<number,Note[]>();
    for(const note of notes){
      const chord=chords.get(note.start)??[];
      chord.push(note);
      chords.set(note.start,chord);
    }
    let count=0;
    for(const chord of chords.values())if(chord.length>1){
      const step=Math.abs(amount);
      const rounds=Math.ceil(Math.max(...chord.map(n=>n.length))/step);
      const first=chord.reduce((a,b)=>(a.pitch-b.pitch||a.id-b.id)*Math.sign(amount)<0?a:b);
      count+=rounds-Number(first.length===step);
    }
    return count;
  });
  const invalid = $derived(mode==='steps'
    ? (append && occupied) || grid.rows.some(r=>r.cells.some(c=>Math.abs(c.shift)>grid.step/2 || c.at>=r.cycle ||
        ![c.shift,c.velocity,c.repeat,c.probability,c.gate].every(Number.isInteger) || c.velocity<1 || c.velocity>127
        || c.probability<0 || c.probability>100 || c.repeat<1 || c.repeat>8 || c.gate<1 || c.gate>100))
      || (!clip.stepGrid && !grid.rows.some(r=>r.cells.length))
    : !notes.length || notes.length>2048 || expanded>2048 || (divisions && (!Number.isInteger(amount)||amount<2||amount>32||notes.some(n=>n.length<amount))) || (current[0]==='groove' && (!groove.trim() || offsets.length>64
       || offsets.some(v=>!Number.isInteger(v) || Math.abs(v)>amount/2))));
  async function submit(e:SubmitEvent) {
    e.preventDefault();
    if (disabled || stale || invalid || submitting) return;
    const groups:Extract<StudioAction,{kind:'propose_batch'}>['groups']=[];
    if (mode==='steps') {
      if (append) groups.push({tool:'propose_track_and_clip',args:{operation:'duplicate_clip',title:'保留原版并复制片段',clip:clip.id}});
      groups.push({tool:'propose_step_grid',args:{clip:append?{$ref:'1.clip'}:clip.id,
        title:'步进网格 · '+grid.rows.filter(r=>r.cells.length).length+' 行',grid:$state.snapshot(grid)}});
    } else groups.push({tool:'propose_midi_transform',args:{clip:clip.id,title:current[1],kind:current[0],amount,
      ids:notes.map(n=>n.id),groove:current[0]==='groove'?offsets:undefined}});
    submitting=true;
    try {
      if(await onEdit({kind:'propose_batch',expected_revision:revision,expected_candidate:null,groups})) dialog.close();
    } finally { submitting=false; }
  }
</script>

<dialog class="studio-dialog" class:wide={mode==='steps'} bind:this={dialog} aria-label={mode==='steps'?'步进网格与变体':'高级 MIDI 变换'} onclose={onClose}>
  <form onsubmit={submit}>
    {#if mode==='steps'}
      <header>
        <h3>步进网格</h3><span>{track?.name} · {clip.length} tick</span>
        <button type="button" onclick={()=>variant=$state.snapshot(grid)}>记住此版</button>
        <button type="button" disabled={!variant} onclick={()=>{
          if (variant) [grid,variant]=[$state.snapshot(variant),$state.snapshot(grid)];
        }}>交换两版</button>
        <button type="button" onclick={()=>{grid=startGrid();index=0;at=0;}}>还原</button>
      </header>
      <div class="strip">
        <label>步长 <select bind:value={grid.step}>
          {#each [[960,'1/4'],[480,'1/8'],[320,'1/8T'],[240,'1/16'],[160,'1/16T'],[120,'1/32'],[60,'1/64']] as entry}
            <option value={entry[0]}>{entry[1]}</option>
          {/each}
          {#if ![960,480,320,240,160,120,60].includes(grid.step)}<option value={grid.step}>{grid.step} tick</option>{/if}
        </select></label>
        <label>Swing · tick <input type="number" required min="0" max={Math.floor(grid.step/2)} bind:value={grid.swing}/></label>
        <label>种子 <input type="number" required min="0" max="4294967295" bind:value={grid.seed}/></label>
        <button type="button" onclick={()=>grid.seed=(grid.seed+1)>>>0}>概率变体</button>
        <label>添加 MIDI 键 <input type="number" min="0" max="127" bind:value={extra}/></label>
        <button type="button" disabled={!Number.isInteger(extra)||extra<0||extra>127||grid.rows.length>=32||grid.rows.some(r=>r.pitch===extra)} onclick={add}>加行</button>
      </div>
      <div class="matrix" style:--steps={columns}>
        <div class="lane ruler"><span>鼓件 / 切片</span><span>循环</span>
          {#each Array(columns) as _,i}<span>{i+1}</span>{/each}
        </div>
        {#each grid.rows as r,i (r.pitch)}
          <div class="lane" class:active={i===index}>
            <button type="button" class="name" aria-pressed={i===index} title={rowName(r.pitch)}
              onclick={()=>{index=i;at=0;onPreview(r.pitch,100);}}>{r.pitch} · {rowName(r.pitch)}</button>
            <input type="number" aria-label={'MIDI '+r.pitch+' 循环步数'} min={Math.max(1,...r.cells.map(c=>c.at+1))} max="64" required
              value={r.cycle} onchange={e=>{
                if (e.currentTarget.validity.valid) {r.cycle=e.currentTarget.valueAsNumber;index=i;at=0;}
                else e.currentTarget.value=String(r.cycle);
              }}/>
            {#each Array(r.cycle) as _,j}
              {@const c=r.cells.find(c=>c.at===j)}
              <button type="button" class="step" class:beat={j%4===0} class:selected={index===i && at===j}
                aria-pressed={!!c} aria-label={'MIDI '+r.pitch+' 第 '+(j+1)+' 步'}
                style:--level={(c?.velocity??0)/127*100+'%'} title={c?'力度 '+c.velocity+' · '+c.probability+'% · '+c.repeat+' 击 · '+c.shift+' tick':'添加鼓点'}
                onclick={()=>hit(i,j)}>{c?.repeat && c.repeat>1 ? '×'+c.repeat : c && c.probability<100 ? c.probability+'%' : ''}</button>
            {/each}
          </div>
        {/each}
      </div>
      {#if row}
        <div class="strip">
          <strong>MIDI {row.pitch} · 第 {at+1} 步</strong>
          <button type="button" onclick={()=>shift(-1)}>左移</button>
          <button type="button" onclick={()=>shift(1)}>右移</button>
          <label>均分击数 <input type="number" min="1" max="64" bind:value={hits}/></label>
          <button type="button" disabled={hits<1 || hits>row.cycle || !Number.isInteger(hits)} onclick={fill}>填满本行</button>
          <button type="button" onclick={()=>{row.cells=[];at=0;}}>清空本行</button>
          <button type="button" onclick={()=>{grid.rows.splice(index,1);index=0;at=0;}}>移除行</button>
        </div>
        {#if cell}
          <div class="strip">
            <label>力度 <input required type="number" min="1" max="127" bind:value={cell.velocity}/></label>
            <label>概率 % <input required type="number" min="0" max="100" bind:value={cell.probability}/></label>
            <label>重复 <input required type="number" min="1" max="8" bind:value={cell.repeat}/></label>
            <label>微移 · tick <input required type="number" min={-Math.floor(grid.step/2)} max={Math.floor(grid.step/2)} bind:value={cell.shift}/></label>
            <label>门长 % <input required type="number" min="1" max="100" bind:value={cell.gate}/></label>
          </div>
        {/if}
      {/if}
      <label><input type="checkbox" bind:checked={append} disabled={occupied && !append}/> 保留原版，紧接片段复制变体
        <span>{occupied?'后方已有片段，无法追加。':'起点 '+next+' tick'}</span>
      </label>
      <p>点亮或选中一步，再点一次删除。各行循环铺满片段，原有手工音符保留并叠加。记住的版本仅在本窗口内交换。</p>
    {:else}
      <header><h3>高级 MIDI 变换</h3><span>已选 {notes.length} 音</span></header>
      <div class="strip">
        <label>变换 <select bind:value={transform} onchange={e=>amount=transforms[e.currentTarget.selectedIndex][3]}>
          {#each transforms as t,i}<option value={i}>{t[1]}</option>{/each}
        </select></label>
        {#if current[2]}<label>{current[2]} <input type="number" required bind:value={amount}/></label>{/if}
        {#if current[0]==='groove'}<label>偏移 · tick <input required bind:value={groove}/></label>{/if}
      </div>
      <p>{current[4]}</p>
      <div class="pitches">{#each notes.slice(0,12) as n}<span>{pitchName(n.pitch)} · {n.start}</span>{/each}</div>
    {/if}
    {#if stale}<p role="alert">工程或选音已变化，请重新打开。</p>
    {:else if expanded>2048}<p role="alert">将产生 {expanded} 项改动，超过 2048 项上限。请减少选音或调整参数。</p>
    {:else if invalid && mode==='transform' && divisions}<p role="alert">请选择音符并切为 2–32 份，每份至少 1 tick。</p>
    {:else if invalid}<p role="status">{mode==='steps'?'请添加鼓点并检查微移范围。':'检查选音数量（1–2048）和律动偏移。'}</p>{/if}
    <footer>
      <span>在候选中试听，采纳后可整体撤销。</span>
      <button type="button" onclick={()=>dialog.close()}>取消</button>
      <button class="primary" type="submit" disabled={disabled||stale||invalid||submitting}>生成试听候选</button>
    </footer>
  </form>
</dialog>

<style>
  dialog.wide { width:min(970px, calc(100vw - 56px)); }
  form { display:grid; grid-template-columns:minmax(0,1fr); gap:12px; font-size:12px; }
  header, footer, .strip, .pitches { display:flex; flex-wrap:wrap; align-items:center; gap:8px; }
  header span,footer span { margin-right:auto; }
  h3,p { margin:0; }
  p,span { color:var(--subtle); }
  input[type="number"] { width:8ch; }
  .matrix { max-height:44vh; overflow:auto; border:1px solid var(--line); border-radius:7px; background:var(--paper); }
  .lane { display:grid; width:max-content; min-width:100%; grid-template-columns:130px 54px repeat(var(--steps), minmax(32px,1fr)); align-items:center; gap:4px; padding:3px 5px; box-sizing:border-box; }
  .lane.active { background:var(--selection); }
  .lane input { width:100%; min-width:0; box-sizing:border-box; }
  .ruler { text-align:center; background:var(--panel); position:sticky; top:0; z-index:2; }
  .name { text-align:left; overflow:hidden; text-overflow:ellipsis; white-space:nowrap; position:sticky; left:0; z-index:1; background:var(--panel); }
  .step { padding:0; min-width:0; height:26px; font-size:10px; border:1px solid var(--line); background:var(--panel); border-radius:4px; }
  .step.beat { border-left:3px solid var(--subtle); }
  .step[aria-pressed="true"] { background:linear-gradient(to top,var(--brand) var(--level),var(--selection) var(--level)); color:var(--ink); }
  .step.selected { outline:2px solid var(--brand-text); outline-offset:1px; }
  .pitches span { padding:5px; border-radius:4px; background:var(--paper); }
</style>
