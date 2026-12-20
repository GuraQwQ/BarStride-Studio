<script lang="ts">
  import { untrack } from 'svelte';
  import type { Snapshot, StudioAction, TakeSegment, TrackInput } from '../studio';

  let {snapshot, track, tick, busy, onAct}: {
    snapshot:Snapshot; track:number; tick:number; busy:boolean; onAct:(action:StudioAction)=>Promise<boolean>;
  } = $props();
  let channel = $state(1);
  let stereo = $state(false);
  let monitor = $state<TrackInput['monitor']>('off');
  let armed = $state(true);
  const inputs = $derived(snapshot.trackInputs);
  const route = $derived(inputs.find(r => r.track === track));
  const key = $derived(JSON.stringify([track, route]));
  $effect(() => {
    void key;
    untrack(() => {
      channel = (route?.channel ?? 0) + 1;
      stereo = route?.stereo ?? false;
      monitor = route?.monitor ?? 'off';
      armed = route?.armed ?? true;
    });
  });
  const armedCount = $derived(inputs.filter(r=>r.armed).length);
  const loop = $derived(snapshot.loop);
  const blocked = $derived(busy || snapshot.recordingPending || snapshot.recording != null || !!snapshot.exportJob?.running);
  const clips = $derived(snapshot.project.tracks.filter(t=>t.kind==='audio' && !t.frozen).flatMap(t=>
    t.clips.filter(c=>c.audio && !c.audio.stretchBeats && !c.audio.loopEnd && !c.audio.semitones)
      .map(c=>({id:c.id,start:c.start,end:c.start+c.length,label:(t.name || '音频轨')+' · #'+c.id}))));
  let sections = $state<TakeSegment[]>([]);
  let source = $state<number>();
  function apply(remove=false) {
    const plan = inputs.filter(r=>r.track!==track);
    if (!remove) plan.push({track, channel:channel-1, stereo, armed, monitor});
    void onAct({kind:'set_track_inputs', inputs:plan});
  }
  function capture(looping:boolean) {
    if (loop) void onAct({kind:'record_armed',start:loop.start,end:loop.end,looping});
  }
</script>

<details class="record-panel">
  <summary>录音输入与选段 · {armedCount} 轨待命</summary>
  <fieldset disabled={blocked}>
    <label>输入序号<input type="number" min="1" max="32" step={stereo ? 2 : 1} bind:value={channel}/></label>
    <label><input type="checkbox" bind:checked={stereo}/>立体声对</label>
    <label><input type="checkbox" bind:checked={armed}/>待命</label>
    <label>软件监听<select bind:value={monitor}>
      <option value="off">关闭</option><option value="auto">待命时</option><option value="in">常开</option>
    </select></label>
    <button disabled={!Number.isInteger(channel)||channel<1||channel>32||(stereo&&channel%2===0)} onclick={()=>apply()}>应用到当前轨</button>
    {#if route}<button onclick={()=>apply(true)}>断开当前轨</button>{/if}
    {#if inputs.length}<button onclick={()=>void onAct({kind:'set_track_inputs',inputs:[]})}>全部断开</button>{/if}
    <small>按设备设置中已启用通道的顺序编号。耳机监听可避免扬声器回授。切换音频设备或重开后请重新绑定。</small>
    {#each inputs as r}
      <span>#{r.track} · 输入 {r.channel+1}{r.stereo ? ' + '+(r.channel+2) : ''} · {r.armed ? '待命' : '未待命'} · {r.monitor}</span>
    {/each}
  </fieldset>
  <fieldset disabled={blocked || !armedCount}>
    <button onclick={()=>void onAct({kind:'record_armed',start:Math.round(tick)})}>从播放头录制</button>
    <button disabled={!loop} onclick={()=>capture(false)}>录制循环选区一次</button>
    <button disabled={!loop} onclick={()=>capture(true)}>循环多遍录音</button>
    <small>循环范围至少两秒。第二遍起保留在独立静音轨。</small>
  </fieldset>
  <fieldset disabled={blocked}>
    <legend>选段合成</legend>
    <select aria-label="选择录音来源" bind:value={source}>
      <option value={undefined}>选择来源片段</option>
      {#each clips as c}<option value={c.id}>{c.label} · {c.start}–{c.end}</option>{/each}
    </select>
    <button disabled={!clips.some(c=>c.id===source) || sections.length>=128} onclick={()=>{
      const c=clips.find(item=>item.id===source);
      if (!c) return;
      const start = Math.max(c.start,loop?.start??c.start);
      const end = Math.min(c.end,loop?.end??c.end);
      sections.push({clip:c.id,start:start<end?start:c.start,end:start<end?end:c.end});
    }}>添加选段</button>
    <small>起止点使用工程 tick。相邻段可相接或交叠，交叠处自动淡化。新轨默认静音。</small>
    {#each sections as part,i}
      <div>#{part.clip}
        <input type="number" aria-label="选段起点" min="0" bind:value={part.start}/>
        <input type="number" aria-label="选段终点" min={part.start+1} bind:value={part.end}/>
        <button onclick={()=>sections.splice(i,1)}>移除</button>
      </div>
    {/each}
    <button disabled={sections.length<2} onclick={async()=>{if(await onAct({kind:'comp_takes',segments:sections})) sections=[];}}>合成为新轨</button>
  </fieldset>
</details>

<style>
  .record-panel { padding: 6px 10px; margin-bottom: 8px; border: 1px solid var(--line); border-radius: 7px; }
  summary { cursor: pointer; font-weight: 600; }
  fieldset, label, div { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; }
  fieldset { border: 0; margin: 6px 0; padding: 5px 0; }
  small, div { flex-basis: 100%; color: var(--subtle); }
  input[type=number] { width: 90px; }
  select { max-width: 100%; }
</style>
