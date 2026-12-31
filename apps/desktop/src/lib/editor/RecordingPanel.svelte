<script lang="ts">
  import ClipWaveform from './ClipWaveform.svelte';
  import { untrack } from 'svelte';
  import type { Snapshot, StudioAction, TakeSegment, TrackInput } from '../studio';

  let {snapshot, track, tick, busy, onAct}: {
    snapshot:Snapshot; track:number; tick:number; busy:boolean; onAct:(action:StudioAction)=>Promise<boolean>;
  } = $props();
  let expanded = $state(false);
  let channel = $state(1);
  let stereo = $state(false);
  let monitor = $state<TrackInput['monitor']>('off');
  let armed = $state(true);
  let cue = $state(0);
  let cueDb = $state(0);
  let cuePan = $state(0);
  let ears = $state<NonNullable<TrackInput['cues']>>([]);
  let playback = $state<NonNullable<TrackInput['playback']>>([]);
  const outs=$derived(snapshot.audioDevices?.active?.output_channels ?? []);
  const pairs=$derived(Array.from({length:Math.max(0,Math.floor(outs.length/2)-1)},(_,i)=>2+i*2));
  const cueOutput = $derived(monitor !== 'off' && cue ? cue : null);
  const invalidCue = $derived(monitor !== 'off' && ((cueOutput !== null && (!pairs.includes(cueOutput)
    || !Number.isFinite(cueDb) || cueDb < -96 || cueDb > 6 || !Number.isInteger(cuePan) || Math.abs(cuePan) > 100))
    || ears.some(e=>e.output === cueOutput || !pairs.includes(e.output) || !Number.isFinite(e.db) || e.db < -96 || e.db > 6
      || !Number.isInteger(e.pan) || Math.abs(e.pan)>100)));
  const freePair=$derived(pairs.find(out=>out!==cue && !ears.some(e=>e.output===out)));
  const inputs = $derived(snapshot.trackInputs);
  const route = $derived(inputs.find(r => r.track === track));
  const sources = $derived(snapshot.project.tracks);
  const otherPlayback = $derived(inputs.filter(r=>r.track!==track).flatMap(r=>r.playback ?? []));
  const liveSources = $derived.by(()=>{
    const live=new Set(inputs.filter(r=>r.track!==track && !r.cue_output
      && (r.monitor==='in' || (r.monitor==='auto' && r.armed))).map(r=>r.track));
    if (!cueOutput && (monitor==='in' || (monitor==='auto' && armed))) live.add(track);
    for (const id of live) {
      const t=sources.find(t=>t.id===id);
      if (t?.outputBus) live.add(t.outputBus);
      for (const send of t?.sends??[]) live.add(send.bus);
    }
    return live;
  });
  function assigned(source:number,output:number,index=-1) {
    return liveSources.has(source) || otherPlayback.some(e=>e.track===source && e.output===output)
      || playback.some((e,i)=>i!==index && e.track===source && e.output===output);
  }
  const freePlayback = $derived.by(()=>{
    for (const output of pairs) {
      const source=sources.find(t=>t.id!==track && !assigned(t.id,output))
        ?? sources.find(t=>!assigned(t.id,output));
      if (source) return {track:source.id,output,db:-12,pan:0};
    }
  });
  const invalidPlayback = $derived(playback.some((e,i)=>!pairs.includes(e.output)
    || !sources.some(t=>t.id===e.track) || assigned(e.track,e.output,i)
    || !Number.isFinite(e.db) || e.db < -96 || e.db > 6 || !Number.isInteger(e.pan) || Math.abs(e.pan)>100));
  const recording = $derived(snapshot.recording != null);
  const key = $derived(JSON.stringify([track, route, recording]));
  $effect(() => {
    void key;
    untrack(() => {
      channel = (route?.channel ?? 0) + 1;
      stereo = route?.stereo ?? false;
      monitor = route?.monitor ?? 'off';
      armed = route?.armed ?? true;
      cue=route?.cue_output ?? 0;
      cueDb=(route?.cue_db ?? 0)/10;
      cuePan=route?.cue_pan ?? 0;
      ears=(route?.cues ?? []).map(e=>({...e,db:e.db/10}));
      playback=(route?.playback ?? []).map(e=>({...e,db:e.db/10}));
    });
  });
  const armedCount = $derived(inputs.filter(r=>r.armed).length);
  const loop = $derived(snapshot.loop);
  const unavailable = $derived(busy || snapshot.recordingPending || !!snapshot.exportJob?.running);
  const blocked = $derived(unavailable || recording);
  const clips = $derived(snapshot.project.tracks.filter(t=>t.kind==='audio' && !t.frozen).flatMap(t=>
    t.clips.filter(c=>c.audio && !c.audio.stretchBeats && !c.audio.loopEnd && !c.audio.processed)
      .map(c=>({id:c.id,start:c.start,end:c.start+c.length,label:(t.name || '音频轨')+' · #'+c.id}))));
  let sections = $state<TakeSegment[]>([]);
  let source = $state<number>();
  let linked = $state(false);
  let replacing = $state<number>();
  let loadedStamp=$state<string>();
  const layout = $derived(snapshot.project.layout);
  const groups = $derived(layout.comps.filter(c=>c.track===c.group));
  const layers = $derived.by(()=>{
    const list=snapshot.project.tracks.flatMap(t=>t.clips);
    if(!expanded)return [];
    const owned=new Set(snapshot.project.tracks.find(r=>r.id===track)?.clips.map(c=>c.id));
    const batch=layout.takes.find(t=>owned.has(t.clip));
    const byId=new Map(list.map(c=>[c.id,c]));
    const available=new Set(clips.map(c=>c.id));
    return layout.takes.filter(t=>t.source===track || (batch && t.batch===batch.batch && t.source===batch.source))
      .flatMap(t=>{const c=byId.get(t.clip);return c?.audio && available.has(c.id)?[{...t,c}]:[];});
  });
  let drag = $state<{clip:number;start:number;end:number}|null>(null);
  function at(event:PointerEvent,start:number,length:number) {
    const r=(event.currentTarget as HTMLElement).getBoundingClientRect();
    return start+Math.round(Math.min(1,Math.max(0,(event.clientX-r.left)/r.width))*length);
  }
  function loadComp(id?:number) {
    replacing=id;
    const saved=groups.find(g=>g.track===id);
    loadedStamp=saved?.stamp;
    sections=saved?.segments.map(s=>({...s}))??[];
    linked=!!saved && layout.comps.filter(c=>c.group===id).length>1;
  }
  function audition(part:TakeSegment) {
    void onAct({kind:'preview_take',...part});
  }
  function apply(remove=false) {
    const plan = inputs.slice();
    const index = inputs.findIndex(r=>r.track===track);
    if (remove) plan.splice(index,1);
    else plan[index<0 ? plan.length : index] = {track, channel:channel-1, stereo, armed, monitor, cue_output:cueOutput,
      cue_db:cueOutput ? Math.round(cueDb*10) : 0, cue_pan:cueOutput ? cuePan : 0,
      cues:monitor==='off'?[]:ears.map(e=>({...e,db:Math.round(e.db*10)})),
      playback:playback.map(e=>({...e,db:Math.round(e.db*10)}))};
    void onAct({kind:'set_track_inputs', inputs:plan});
  }
  function capture(looping:boolean) {
    if (loop) void onAct({kind:'record_armed',start:loop.start,end:loop.end,looping});
  }
</script>

<details class="record-panel" bind:open={expanded}>
  <summary>录音输入与选段 · {armedCount} 轨待命</summary>
  <fieldset disabled={unavailable || (recording && !route)}>
    <label>输入序号<input disabled={recording} type="number" min="1" max="64" step={stereo ? 2 : 1} bind:value={channel}/></label>
    <label><input disabled={recording} type="checkbox" bind:checked={stereo}/>立体声对</label>
    <label><input disabled={recording} type="checkbox" bind:checked={armed}/>待命</label>
    <label>软件监听<select disabled={recording} bind:value={monitor}>
      <option value="off">关闭</option><option value="auto">待命时</option><option value="in">常开</option>
    </select></label>
    {#if monitor!=='off'}
      <label>输入直监听输出<select disabled={recording} bind:value={cue}>
        <option value={0}>跟随主混音</option>
        {#each pairs as out}<option value={out} disabled={ears.some(e=>e.output===out)}>独立返听 · {outs[out]+1} + {outs[out+1]+1}</option>{/each}
      </select></label>
      {#if cue}<label>返听增益 dB<input type="number" step="0.1" min="-96" max="6" bind:value={cueDb}/></label>
        <label>返听声像<input type="number" step="1" min="-100" max="100" bind:value={cuePan}/></label>
      {:else if !pairs.length}<small>在音频设置中启用至少两对输出，可独立监听输入。</small>{/if}
      {#each ears as ear,i}
        <div>
          <label>另送耳返<select disabled={recording} bind:value={ear.output}>
            {#each pairs as out}<option value={out} disabled={cue===out || ears.some((e,j)=>j!==i && e.output===out)}>{outs[out]+1} + {outs[out+1]+1}</option>{/each}
          </select></label>
          <label>增益 dB<input type="number" step="0.1" min="-96" max="6" bind:value={ear.db}/></label>
          <label>声像<input type="number" step="1" min="-100" max="100" bind:value={ear.pan}/></label>
          <button type="button" disabled={recording} onclick={()=>ears.splice(i,1)}>移除耳返</button>
        </div>
      {/each}
      {#if !recording && freePair!==undefined}
        <button type="button" onclick={()=>{if(freePair!==undefined) ears.push({output:freePair,db:-12,pan:0});}}>＋ 另送耳返</button>
      {/if}
      {#if invalidCue}<small role="alert">请检查输出对、耳返增益与声像。</small>{/if}
    {/if}
    {#if pairs.length || playback.length}
      <fieldset class="backing">
        <legend>耳返伴奏</legend>
        {#each playback as part,i}
          <div>
            <label>伴奏源轨<select disabled={recording} bind:value={part.track}>
              {#each sources as item (item.id)}
                <option value={item.id} disabled={assigned(item.id,part.output,i)}>#{item.id} {item.name}</option>
              {/each}
            </select></label>
            <label>耳返输出<select disabled={recording} bind:value={part.output}>
              {#each pairs as out}
                <option value={out} disabled={assigned(part.track,out,i)}>{outs[out]+1} + {outs[out+1]+1}</option>
              {/each}
            </select></label>
            <label>增益 dB<input type="number" step="0.1" min="-96" max="6" bind:value={part.db}/></label>
            <label>声像<input type="number" step="1" min="-100" max="100" bind:value={part.pan}/></label>
            <button type="button" disabled={recording} onclick={()=>playback.splice(i,1)}>移除伴奏</button>
          </div>
        {/each}
        {#if !recording && freePlayback}
          <button type="button" onclick={()=>{if(freePlayback) playback.push({...freePlayback});}}>＋ 伴奏送耳返</button>
        {/if}
        <small>从效果后、推子前取声。每对耳机单独调节，不写入录音。关闭输入监听仍可听伴奏。</small>
        {#if invalidPlayback}<small role="alert">请检查伴奏源轨、输出对、增益和声像。每个源轨只能送到同一对耳机一次。</small>{/if}
      </fieldset>
    {/if}
    <button disabled={!Number.isInteger(channel)||channel<1||channel>64||invalidCue||invalidPlayback||(stereo&&channel%2===0)} onclick={()=>apply()}>{recording?'应用耳返增益和声像':'应用到当前轨'}</button>
    {#if !recording && route}<button onclick={()=>apply(true)}>断开当前轨</button>{/if}
    {#if !recording && inputs.length}<button onclick={()=>void onAct({kind:'set_track_inputs',inputs:[]})}>全部断开</button>{/if}
    <small>按设备设置中已启用通道的顺序编号。耳机监听可避免扬声器回授。切换设备前请断开录音路由。</small>
    {#each inputs as r}
      <span>#{r.track} · 输入 {r.channel+1}{r.stereo ? ' + '+(r.channel+2) : ''} · {r.armed ? '待命' : '未待命'} · {r.monitor} {r.cue_output ? ' · '+((outs[r.cue_output]??r.cue_output)+1)+' + '+((outs[r.cue_output+1]??(r.cue_output+1))+1)+' · '+(r.cue_db??0)/10+' dB':''}</span>
      {#each r.cues ?? [] as ear}<span>另送 {(outs[ear.output]??ear.output)+1} + {(outs[ear.output+1]??(ear.output+1))+1} · {ear.db/10} dB · 声像 {ear.pan}</span>{/each}
      {#each r.playback ?? [] as e}<span>伴奏 #{e.track} → {(outs[e.output]??e.output)+1} + {(outs[e.output+1]??(e.output+1))+1} · {e.db/10} dB · 声像 {e.pan}</span>{/each}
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
    {#if groups.length}
      <button onclick={()=>loadComp()}>新建选段</button>
      {#each groups as g (g.track)}
        <button aria-pressed={replacing===g.track} onclick={()=>loadComp(g.track)}>重选 #{g.track}</button>
      {/each}
    {/if}
    <label><input type="checkbox" disabled={replacing!=null} bind:checked={linked}/>同批多麦联动</label>
    {#if expanded && layers.length}
      <small>拖动波形划选，或选中一遍录音后添加选段。同次录制的素材可联动切换。</small>
      {#each layers as l (l.clip)}
        {@const c=l.c}
        <div class="take-row">
          <span>{l.batch.slice(0,5)} · Take {l.pass}</span>
          <button class="wave" aria-label={'划选录音 '+l.pass}
            onpointerdown={e=>{e.currentTarget.setPointerCapture(e.pointerId); const start=at(e,c.start,c.length); drag={clip:c.id,start,end:start};}}
            onpointermove={e=>{if(drag?.clip===c.id)drag.end=at(e,c.start,c.length);}}
            onpointercancel={()=>drag=null}
            onpointerup={e=>{
              if(!drag || drag.clip!==c.id)return;
              const a=drag.start,b=at(e,c.start,c.length);
              if(sections.length<128 && a!==b) sections.push({clip:c.id,start:Math.min(a,b),end:Math.max(a,b)});
              else source=c.id;
              drag=null;
            }}
            onclick={e=>{if(e.detail===0)source=c.id;}}>
            <ClipWaveform clipId={c.id} audio={c.audio!} width={520} sourceStart={c.start} start={c.start} length={c.length} timeline={snapshot.project} displayHeight={32}/>
            {#if drag?.clip===c.id}
              <i style:left={100*(Math.min(drag.start,drag.end)-c.start)/c.length+'%'} style:width={100*Math.abs(drag.end-drag.start)/c.length+'%'}></i>
            {/if}
          </button>
          <button onclick={()=>audition({clip:c.id,start:c.start,end:c.start+c.length})}>独听</button>
        </div>
      {/each}
    {/if}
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
    <small>起止位置按工程时间对齐。相邻片段可无缝衔接或交叠淡化，新轨默认静音。</small>
    {#each sections as part,i}
      <div>
        <select aria-label="更换录音来源" bind:value={part.clip}>
          {#each clips.filter(c=>c.start<=part.start && c.end>=part.end || c.id===part.clip) as c (c.id)}
            <option value={c.id}>{c.label}</option>
          {/each}
        </select>
        <button onclick={()=>audition(part)}>试听选段</button>
        <input type="number" aria-label="选段起点" min="0" bind:value={part.start}/>
        <input type="number" aria-label="选段终点" min={part.start+1} bind:value={part.end}/>
        <button onclick={()=>sections.splice(i,1)}>移除</button>
      </div>
    {/each}
    {#if replacing && !groups.some(g=>g.track===replacing && g.stamp===loadedStamp)}
      <small role="alert">原计划已变化，请重新加载选段</small>
    {/if}
    <button disabled={sections.length<2 || (!!replacing && !groups.some(g=>g.track===replacing && g.stamp===loadedStamp))} onclick={async()=>{if(await onAct({kind:'comp_takes',segments:sections,track:replacing,stamp:loadedStamp,linked})) loadComp();}}>{replacing?'更新选段':'合成为新轨'}</button>
  </fieldset>
</details>

<style>
  .wave {position:relative;flex:1;min-width:130px;height:36px;overflow:hidden;touch-action:none;cursor:crosshair}
  .wave i {position:absolute;inset-block:0;background:var(--accent);opacity:.28}
  .take-row {font-size:11px}
  .record-panel { padding: 6px 10px; margin-bottom: 8px; border: 1px solid var(--line); border-radius: 7px; }
  summary { cursor: pointer; font-weight: 600; }
  fieldset, label, div { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; }
  fieldset { border: 0; margin: 6px 0; padding: 5px 0; }
  .backing { flex-basis: 100%; min-width: 0; border-top: 1px solid var(--line); }
  small, div { flex-basis: 100%; color: var(--subtle); }
  input[type=number] { width: 90px; }
  select { max-width: 100%; }
</style>
