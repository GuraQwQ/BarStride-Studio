<script lang="ts">
  import { untrack } from 'svelte';
  import { studio, millisecondsAt, type Timeline, type AudioTuning, type Clip, type StudioAction, type VoiceGuide } from '../studio';
  import { hint } from '../ui/hint.svelte';
  import Icon from '../ui/Icon.svelte';

  let { open = $bindable(false), clip, audio, busy, onAct, start, end, timeline }: {
    open?: boolean; clip: Clip; audio: NonNullable<Clip['audio']>; busy: boolean; start: number; end: number; timeline: Timeline;
    onAct: (action: StudioAction) => Promise<boolean>;
  } = $props();

  const origin = $derived(audio.sourceOffset);
  const limit = $derived(origin + audio.sourceLength);
  const maxSpan = $derived(audio.sampleRate * 30);
  const selection = $derived.by(() => {
    if (audio.loopEnd) return [origin,limit];
    const base = millisecondsAt(Math.max(0,clip.start + audio.startShiftTicks), timeline);
    const warp = [...audio.warp,[limit,clip.length]];
    function frame(t:number) {
      const local=t-clip.start;
      if (local<=0) return origin;
      if (local>=clip.length) return limit;
      if (audio.stretchBeats==null)
        return Math.min(limit, origin+Math.max(0,Math.floor((millisecondsAt(t,timeline)-base)*audio.sampleRate/1000+1e-7)));
      let f=origin, tick=0;
      for (const [next,at] of warp) {
        if (local<=at) return f+Math.round((next-f)*(local-tick)/(at-tick));
        f=next; tick=at;
      }
      return limit;
    }
    return audio.tuning.reverse ? [origin+limit-frame(end),origin+limit-frame(start)] : [frame(start),frame(end)];
  });
  const loopSelection = $derived(!!audio.loopEnd && (start!==clip.start || end!==clip.start+clip.length));

  let draft = $state<AudioTuning>(untrack(() => ({ ...audio.tuning, curve:audio.tuning.curve.slice() })));
  let coarse = $state(untrack(() => audio.semitones ?? 0));
  let from = $state(untrack(() => selection[0]));
  let to = $state(untrack(() => Math.min(selection[1],selection[0]+maxSpan)));
  let guide = $state<VoiceGuide>();
  let output = $state<VoiceGuide>();
  let target = $state(60);
  let strength = $state(85);
  let message = $state('');
  let loading = $state(false);
  let drawing = $state(false);
  let last = $state<[number,number]>();
  const valid = $derived(!loopSelection && Number.isSafeInteger(from) && Number.isSafeInteger(to) && from >= origin && from < to && to <= limit && to-from<=maxSpan);
  const current = $derived(valid && guide?.from===from && guide?.to===to ? guide : undefined);
  const shift = $derived(coarse*100+draft.cents);
  const invalid = $derived(!Number.isInteger(shift) || Math.abs(shift)>2400 || !Number.isInteger(coarse)
    || !Number.isInteger(draft.cents) || Math.abs(draft.cents)>99 || !Number.isInteger(draft.formant_cents)
    || Math.abs(draft.formant_cents)>2400 || draft.curve.length>4096 || draft.curve.some(p=>Math.abs(p[1]+shift)>2400));
  const lo = $derived(selection[0]);
  const hi = $derived(selection[1]);
  $effect(() => {
    from=lo;
    to=Math.min(hi,lo+maxSpan);
  });
  const dirty = $derived(coarse!==(audio.semitones??0) || JSON.stringify(draft)!==JSON.stringify(audio.tuning));
  const notes = $derived(current?.points.filter((p):p is [number,number,number]=>p[1]!=null)??[]);
  const yMax = $derived(Math.max(target||0, ...notes.map(p=>p[1]+Math.max(0,shift/100)), current?.root??(target||60))+8);
  const yMin = $derived(Math.min(target||0, ...notes.map(p=>p[1]+Math.min(0,shift/100)), current?.root??(target||60))-8);
  function height(p:number) {return 162-148*(p-yMin)/(yMax-yMin);}
  function x(frame:number) {return (frame-from)*1000/(to-from);}
  function offset(frame:number) {
    const points = draft.curve;
    if (!points.length) return 0;
    let lo=0, hi=points.length;
    while(lo<hi) {const m=(lo+hi)>>1; if (points[m][0]<frame) lo=m+1; else hi=m;}
    if (!lo) return points[0][1];
    const [f,c]=points[lo-1];
    return lo===points.length ? c : c+(points[lo][1]-c)*(frame-f)/(points[lo][0]-f);
  }
  function contour(edited:boolean) {
    let pen=false, path='';
    for (const [frame,mid] of current?.points??[]) {
      if (mid==null) { pen=false; continue; }
      path+=(pen?'L':'M')+x(frame).toFixed(2)+' '+height(mid+(edited?(shift+offset(frame))/100:0)).toFixed(2);
      pen=true;
    }
    return path;
  }
  const original = $derived(contour(false));
  const adjusted = $derived(contour(true));
  const peaks = $derived(current?.peaks.map(([l,h],i,arr) => 'M'+(i*1000/arr.length).toFixed(2)+' '+(86-h/520).toFixed(1)+'v'+((h-l)/520).toFixed(1)).join('')??'');

  async function analyze(rendered=false) {
    if (!rendered && !valid) return;
    const lo=rendered ? audio.offset : from;
    const hi=rendered ? lo+Math.min(maxSpan,audio.frames) : to;
    loading=true;
    message='';
    try {
      const result=await studio.voiceGuide({clip:clip.id,from:lo,to:hi,rendered});
      if (rendered) output=result;
      else if (lo===from && hi===to) {
        guide=result;
        if (result.root!=null) target=Math.round(result.root+shift/100);
      }
    } catch (e) {message=String(e);}
    finally {loading=false;}
  }
  function zoom(amount:number) {
    const center=Math.round((from+to)/2);
    const span=Math.min(maxSpan,limit-origin,Math.max(2,Math.round((to-from)*amount)));
    from=Math.max(origin,Math.min(limit-span, center-Math.floor(span/2)));to=from+span;
    void analyze();
  }
  function replaceRange(lo:number,hi:number,points:[number,number][]) {
    // 插入前取原曲线边界，避免被新增首末点向外延伸。
    if (!points.length && lo===origin && hi===limit) { draft.curve=[]; return; }
    if (!points.length) points.push([lo,0],[hi,0]);
    const kept=draft.curve.filter(([frame])=>frame<lo||frame>hi);
    for (const frame of [lo-1,hi+1]) {
      if (frame>=origin && frame<=limit && !kept.some(p=>p[0]===frame)) kept.push([frame,Math.round(offset(frame))]);
    }
    const next=kept.concat(points).sort((a,b)=>a[0]-b[0]);
    if (next.length<=4096) draft.curve=next;
    else message='调音点过多，请缩小选区';
  }
  let protectBreath=$state(true);
  function tuneVoiced(adjust:(frame:number,mid:number)=>number) {
    if (!current || !notes.length) return;
    const points:[number,number][]=[];
    for (const [frame,mid,clarity] of current.points) {
      if (protectBreath && (mid==null || clarity<.84)) points.push([frame,-shift]);
      else if (mid!=null) points.push([frame,Math.round(adjust(frame,mid))]);
    }
    replaceRange(from,to,points);
  }
  function quantize(scale:boolean) {
    tuneVoiced((_,mid)=>{
      const desired=scale ? Math.round(mid+shift/100) : target;
      return (desired*100-mid*100-shift)*strength/100;
    });
  }
  function draw(event:PointerEvent) {
    if (!current || busy || !notes.length) return;
    const el=event.currentTarget as SVGSVGElement;
    if (event.type==='pointerdown') {
      if (event.button!==0) return;
      el.setPointerCapture(event.pointerId); drawing=true; last=undefined;
    }
    if (!drawing || !el.hasPointerCapture(event.pointerId)) return;
    const box=el.getBoundingClientRect();
    const frame=Math.round(from+(to-from)*Math.min(1,Math.max(0,(event.clientX-box.left)/box.width)));
    const mid=yMin+(162-(event.clientY-box.top)*170/box.height)*(yMax-yMin)/148;
    const note=notes.reduce((best,p)=>Math.abs(p[0]-frame)<Math.abs(best[0]-frame)?p:best);
    const delta=Math.max(-2400,Math.min(2400,Math.round(100*(mid-note[1]))))-shift;
    const low=Math.min(last?.[0]??frame,frame), high=Math.max(last?.[0]??frame,frame);
    const update:[number,number][]=[[frame,delta]];
    if (last && last[0]!==frame) update.push(last);
    replaceRange(low,high,update);
    last=[frame,delta];
  }
  let depth = $state(25);
  let frequency = $state(5);
  let slide = $state(0);
  function expression() {
    tuneVoiced(frame=>{
      const t = (frame-from)/(to-from);
      const time = (frame-from)/audio.sampleRate;
      const delta = slide*(1-t)+depth*Math.sin(2*Math.PI*frequency*time)*Math.sin(Math.PI*t);
      return offset(frame)+delta;
    });
  }

  let lyrics = $state('');
  let pitches = $state('');
  let duration = $state(960);
  let manual = $state<(number|undefined)[]>([]);
  let vowels = $state<(number|undefined)[]>([]);
  let phonemes = $state<string[]>([]);
  type Expression = {consonant_ms?:number;slide_cents:number;slide_ms:number;vibrato_cents:number;vibrato_hz:number;protect_breath:boolean};
  let expressions = $state<Expression[]>([]);
  let guides = $state<Awaited<ReturnType<typeof studio.voiceGuides>>>([]);
  let midi = $state(0);
  let guideOffset = $state(0);
  type Block = {word:number;pitch?:number;start:number;length:number};
  let blocks=$state<Block[]>([]);
  let selected=$state(0);
  const block=$derived(blocks[selected]);
  let aligned = $state<VoiceGuide['phrase']>();
  let alignmentKey = $state('');
  const tokens = $derived(lyrics.trim().split(/\s+/).filter(Boolean));
  const words = $derived(tokens.map(s=>s.replace(/\++$/,'')));
  const phraseKey = $derived(JSON.stringify([clip.id,from,to,start,words,blocks,manual,vowels,phonemes,expressions,timeline]));
  const phrase = $derived(alignmentKey===phraseKey ? aligned : undefined);
  const syllable = $derived(block && aligned?.syllables[block.word]);
  const controls = $derived(block && expressions[block.word]);
  const span=$derived(Math.max(1,...blocks.map(b=>b.start+b.length-blocks[0].start)));
  const high=$derived(Math.max(0,...blocks.map(b=>b.pitch??60)));
  const low=$derived(Math.min(127,...blocks.map(b=>b.pitch??60)));
  const rowHeight=$derived(Math.min(15,132/Math.max(1,high-low)));
  const plannedPitch=$derived.by(()=>{
    if (!current || !phrase?.operations) return '';
    const pitchAt=new Map(current.points.map(([frame,mid])=>[frame,mid]));
    const points:{move:boolean;frame:number;pitch:number}[]=[];
    let top=high+2,bottom=low-2;
    for (const op of phrase.operations) {
      let previous=-Infinity;
      for (const [frame,delta] of op.tuning?.curve??[]) {
        const mid=pitchAt.get(frame);
        if (mid==null) continue;
        const pitch=mid+(op.semitones??0)+((op.tuning?.cents??0)+delta)/100;
        top=Math.max(top,pitch);
        bottom=Math.min(bottom,pitch);
        points.push({move:frame-previous>audio.sampleRate*.015,frame,pitch});
        previous=frame;
      }
    }
    return points.map(({move,frame,pitch})=>
      (move?'M':'L')+x(frame).toFixed(2)+' '+(12+146*(top-pitch)/(top-bottom)).toFixed(2)).join('');
  });
  async function readGuides() {
    try {guides=await studio.voiceGuides(); midi=guides[0]?.clip??0;}
    catch(e) {message=String(e);}
  }
  async function prepare() {
    if (loading||busy||!words.length||words.length>64) return;
    const melody=pitches.trim().split(/\s+/).filter(Boolean);
    if (!midi && melody.length && (melody.length!==words.length || melody.some(s=>s!=='-' && !(+s>=0 && +s<=127)))) {
      message='请按字填写 MIDI 音高，用横线保留原声'; return;
    }
    const key=JSON.stringify([lyrics,pitches,midi,guideOffset,start,duration]);
    loading=true;
    try {
      const notes=midi ? (await studio.voiceGuides(midi,guideOffset))[0].notes : [];
      if (key!==JSON.stringify([lyrics,pitches,midi,guideOffset,start,duration])) return;
      const next:Block[]=[];
      for (const [i,word] of words.entries()) {
        const count=midi ? tokens[i].length-word.length+1 : 1;
        if (!word || count>16) throw Error('每字限 1–16 音');
        for (let j=0;j<count;j++) {
          const n=notes[next.length], prev=next.at(-1);
          if (midi && !n) throw Error('引导音符不足');
          if (midi && prev && (n.start<prev.start+prev.length || j && n.start!==prev.start+prev.length))
            throw Error('请选择单声部 MIDI，拖腔内的音符需首尾相接');
          next.push({word:i,...(midi?n:{start:start+i*duration,length:duration,pitch:melody[i] && melody[i]!=='-' ? +melody[i] : undefined})});
        }
      }
      blocks=next; selected=0;
    } catch(e) {message=String(e);return;}
    finally {loading=false;}
    await alignVoice();
  }
  async function alignVoice() {
    if (!valid || !blocks.length || loading || busy) return;
    loading=true;
    message='';
    const key = phraseKey;
    try {
      const notes = words.map((label,i)=>{
        const [first,...rest]=blocks.filter(b=>b.word===i);
        if (rest.length && (first.pitch==null || rest.some(b=>b.pitch==null))) throw Error('拖腔中的每个音块都需要目标音高');
        const last=rest.at(-1)??first;
        return {label,start:first.start,length:last.start+last.length-first.start,pitch:first.pitch,...expressions[i],
          ...(first.pitch==null ? {slide_cents:0,vibrato_cents:0} : {}),
          from_frame:i ? manual[i] : undefined,vowel_frame:vowels[i],phoneme:phonemes[i]?.trim()||undefined,
          melisma:rest.map(b=>[b.start-first.start,b.pitch!] as [number,number])};
      });
      const data = await studio.voiceGuide({clip:clip.id,from,to,rendered:false,phrase:notes});
      if (key===phraseKey) { guide=data; aligned=data.phrase; alignmentKey=key; }
    } catch(e) {message=String(e);}
    finally {loading=false;}
  }
  function resizeTone(i:number,length:number) {
    if (!Number.isSafeInteger(length)||length<1) return;
    const delta=length-blocks[i].length;
    blocks[i].length=length;
    for (let j=i+1;j<blocks.length;j++) blocks[j].start+=delta;
  }
  function splitTone() {
    const length=Math.floor(block.length/2);
    if (!length || block.pitch==null) return;
    const next={...block,start:block.start+length,length:block.length-length};
    block.length=length;
    blocks.splice(selected+1,0,next);selected++;
  }
  function joinTone() {
    blocks[selected-1].length+=block.length;
    blocks.splice(selected,1);selected--;
  }
  type DragMode='cut'|'vowel'|'note'|'length';
  let drag:{id:number;mode:DragMode;i:number;x:number;y:number;scale:number;row:number;base:number}|undefined;
  function grab(e:PointerEvent,mode:DragMode,i:number) {
    if (busy||loading||e.button!==0) return;
    const el=e.currentTarget as HTMLElement;
    const source=mode==='cut'||mode==='vowel';
    if (mode!=='vowel') selected=source?blocks.findIndex(b=>b.word===i):i;
    const base=mode==='cut'?manual[i]??aligned!.syllables[i].from_frame:
      mode==='vowel'?vowels[i]??aligned!.syllables[i].vowel_frame:mode==='note'?block.pitch??60:block.length;
    drag={id:e.pointerId,mode,i,x:e.clientX,y:e.clientY,scale:(source?to-from:span)/el.parentElement!.clientWidth,row:rowHeight,base};
    el.setPointerCapture(e.pointerId);
  }
  function move(e:PointerEvent) {
    if (!drag||drag.id!==e.pointerId||busy||loading) return;
    const {mode,i,x,y,scale,row,base}=drag;
    const value=base+Math.round((e.clientX-x)*scale);
    if (mode==='cut') {
      const gap=Math.ceil(audio.sampleRate/25);
      const edge=(j:number)=>manual[j]??aligned?.syllables[j]?.from_frame??to;
      manual[i]=Math.max(edge(i-1)+gap,Math.min(edge(i+1)-gap,value));
    } else if (mode==='vowel') {
      const note=aligned!.syllables[i];
      vowels[i]=Math.max(manual[i]??note.from_frame,Math.min((manual[i+1]??note.to_frame)-1,value));
    } else if (mode==='note') blocks[i].pitch=Math.min(127,Math.max(0,base-Math.round((e.clientY-y)/row)));
    else resizeTone(i,Math.max(1,value));
  }
  function drop() { if (drag && !phrase) void alignVoice(); drag=undefined; }
  function placePhrase() {
    if (!phrase?.operations || dirty || busy) return;
    void onAct({kind:'arrange',edit:{op:'remix',plan:{lanes:[{title:'逐字演唱',new_track:'逐字演唱',operations:phrase.operations}]}}});
  }
  let beats = $state(4);
  let gate = $state(85);
  let division = $state(4);
  let steps = $state([1,2,3,4]);
  let backwards = $state(false);
  let speed = $state(false);
  const planned = $derived.by(()=>{
    let position=0;
    const output=[];
    for (let i=0; i<steps.length; i++) {
      const duration=Math.round(960/division/(speed? 1+i/steps.length:1));
      const length=Math.max(1,Math.round(duration*gate/100));
      if (steps[i]) output.push({slice:steps[i]-1,at:position,length,reverse:backwards && i%2===1});
      position+=duration;
    }
    return output;
  });
  let boundaries=$state<number[]>([]);
  function resetPattern(slices:number) {
    beats=slices;
    steps=Array.from({length:Math.max(4,beats)},(_,i)=>i%beats+1);
    boundaries=[];
  }
  function remix() {
    if (!valid || !planned.length || audio.loopEnd || dirty || busy) return;
    void onAct({kind:'arrange',edit:{op:'remix',plan:{lanes:[{title:'切片重排',new_track:'切片重排',operations:[{
      kind:'place',clip:clip.id,start,from_frame:from,to_frame:to,
      ...(boundaries.length ? {cuts:boundaries} : {slices:beats}),
      fade_in_ms:2,fade_out_ms:3,steps:planned,
    }]}]}}});
  }
  const cuts = $derived.by(()=>{
    if (!current) return [];
    const centers=notes.map(p=>p[0]);
    return centers.filter((f,i)=>i>0 && f-centers[i-1]>audio.sampleRate*.065)
      .map((f)=>Math.round(f-audio.sampleRate*.028)).filter(f=>f>from && f<to).slice(0,15);
  });
  $effect(()=>{void from; void to; manual=[]; vowels=[]; aligned=undefined; if(untrack(()=>boundaries.length)) resetPattern(4);});
  $effect(()=>{void lyrics; void pitches; void duration; void midi; void guideOffset; void start; blocks=[]; aligned=undefined;});
  $effect(()=>{
    manual=[]; vowels=[]; phonemes=[];
    expressions=words.map(()=>({slide_cents:0,slide_ms:100,vibrato_cents:0,vibrato_hz:5,protect_breath:true}));
  });

  function apply() {
    if (!busy && !invalid && dirty) void onAct({kind:'set_audio_stretch',clip:clip.id,beats:audio.stretchBeats??undefined,semitones:coarse,tuning:$state.snapshot(draft)});
  }
</script>

<details class="voice" bind:open>
  <summary>音高与原声</summary>
  <div class="tools">
    <label>半音<input type="number" min="-24" max="24" bind:value={coarse}/></label>
    <label>音分<input type="number" min="-99" max="99" bind:value={draft.cents}/></label>
    <label><input type="checkbox" bind:checked={draft.preserve_formants}/>保留共振峰</label>
    <label>共振峰 · 音分<input type="number" min="-2400" max="2400" bind:value={draft.formant_cents}/></label>
    <label><input type="checkbox" bind:checked={draft.reverse}/>倒放</label>
    <button class="primary" disabled={busy||invalid||!dirty} onclick={apply}>应用调音</button>
  </div>
  <div class="tools">
    <label>源帧<input class="frames" type="number" min={origin} max={to-1} bind:value={from}/></label>
    <label>至<input class="frames" type="number" min={from+1} max={limit} bind:value={to}/></label>
    <button disabled={loading||busy||loopSelection} onclick={()=>{from=selection[0];to=Math.min(selection[1],from+maxSpan);void analyze()}}>读取选区</button>
    <button disabled={loading||!valid||busy} onclick={()=>analyze()}>分析原声</button>
    <button disabled={!valid||loading||busy} aria-label="放大波形" use:hint={{title:'放大波形'}} onclick={()=>zoom(.5)}><Icon name="plus"/></button>
    <button disabled={!valid||loading||busy} aria-label="缩小波形" use:hint={{title:'缩小波形'}} onclick={()=>zoom(2)}><Icon name="minus"/></button>
    {#if current}
      {#if !audio.processed && !audio.loopEnd && !audio.stretchBeats && from===selection[0] && to===selection[1] && current.normalization_db!=null}
        <button disabled={busy||loading} onclick={()=>onAct({kind:'arrange',edit:{op:'region_gain',clip:clip.id,start,end,gain_db:current!.normalization_db!}})}>选区归一至 −1 dBFS</button>
      {/if}
      <button disabled={busy||loading} onclick={()=>{[from,to]=current!.zero_range;void analyze()}}>吸附零交叉</button>
    {/if}
    <button disabled={dirty||loading||busy} onclick={()=>analyze(true)}>复测片段</button>
  </div>
  {#if loopSelection}<small>循环局部无法映射到唯一源区间，请全选后编辑单周期</small>
  {:else if !valid}<small>请在素材内选择不超过 30 秒的区间</small>{/if}
  {#if current}
    <div class="tools key">
      <span>原始音高</span><strong>调后音高</strong>
      <span class="mono">{current.root?.toFixed(2)??'—'} MIDI · {Math.round(current.confidence*100)}%</span>
      <small>拖动绘制音高，横轴为原文件帧</small>
    </div>
    <svg viewBox="0 0 1000 170" preserveAspectRatio="none" role="img" aria-label="原声和调音曲线"
      onpointerdown={draw} onpointermove={draw} onlostpointercapture={()=>{drawing=false;last=undefined}}>
      {#each Array.from({length:Math.max(0,Math.min(80,Math.floor((yMax-yMin)/2)))},(_,i)=>yMin+2*i) as p}
        <path class="line" d={'M0 '+height(p)+'h1000'}/>
      {/each}
      <path class="wave" d={peaks}/>
      <path class="base" d={original}/><path class="changed" d={adjusted}/>
    </svg>
    <div class="tools">
      <label>目标 MIDI<input type="number" min="0" max="127" bind:value={target}/></label>
      <label>修正强度<input type="range" min="0" max="100" bind:value={strength}/>{strength}%</label>
      <label><input type="checkbox" bind:checked={protectBreath}/>气声保护</label>
      <button disabled={!notes.length||!Number.isInteger(target)||target<0||target>127||busy} onclick={()=>quantize(false)}>贴合目标音</button>
      <button disabled={!notes.length||busy} onclick={()=>quantize(true)}>吸附半音</button>
      <button disabled={!draft.curve.length||busy} onclick={()=>replaceRange(from,to,[])}>清除区间曲线</button>
      <small>{draft.curve.length} 点</small>
    </div>
    {#if protectBreath}<small>气声保护会让低置信度的发声区间保留原调。</small>{/if}
  {/if}
  {#if current && valid && notes.length}
    <div class="tools">
      <label>颤音深度 · 音分<input type="number" min="0" max="200" bind:value={depth}/></label>
      <label>速度 · Hz<input type="number" min="1" max="12" step=".5" bind:value={frequency}/></label>
      <label>滑入 · 音分<input type="number" min="-1200" max="1200" bind:value={slide}/></label>
      <button disabled={busy||!(depth>=0 && depth<=200 && frequency>=1 && frequency<=12 && Math.abs(slide)<=1200)} onclick={expression}>叠加表情</button>
    </div>
  {/if}
  {#if !audio.loopEnd && !audio.warp.length}
    <details class="slicer">
      <summary>逐字演唱</summary>
      <div class="tools">
        <label>歌词<input placeholder="你 好 啊" bind:value={lyrics} /></label>
        <button disabled={loading||busy} onclick={readGuides}>读取引导 MIDI</button>
        {#if guides.length}
          <label>旋律<select bind:value={midi}><option value={0}>手填</option>
            {#each guides as g}<option value={g.clip}>{g.name} · #{g.clip}</option>{/each}
          </select></label>
        {/if}
        {#if midi}
          <label>跳过音符<input type="number" min="0" bind:value={guideOffset}/></label>
        {:else}
          <label>目标 MIDI<input placeholder="60 64 62" bind:value={pitches} /></label>
          <label>每字 tick<input type="number" min="1" bind:value={duration}/></label>
        {/if}
        <button disabled={loading||busy||!valid||!words.length||words.length>64||(!midi&&(!Number.isSafeInteger(duration)||duration<1))} onclick={prepare}>对齐原声</button>
      </div>
      <small>按空格分字。{midi?'每个 + 多用一个相连的引导音，如「你+ 好」。使用引导音的工程位置。':'横线保留原声。可拆分音块添加拖腔。'}</small>
      {#if block && controls}
        {#if aligned && current}
          <div class="board source">
            <svg viewBox="0 0 1000 170" preserveAspectRatio="none" role="img" aria-label="字界与原声波形">
              <path class="wave" d={peaks}/>
              {#each aligned.syllables as note,i}
                {@const begin=x(manual[i]??note.from_frame)}
                <rect class="consonant" x={begin} width={Math.max(0,x(vowels[i]??note.vowel_frame)-begin)} height="170"/>
              {/each}
              <path class="changed" d={plannedPitch}/>
            </svg>
            {#each aligned.syllables as note,i}
              {#if i}
                <button class="edge" style:left={x(manual[i]??note.from_frame)/10+'%'} aria-label={'拖动字界 · '+words[i]}
                  onpointerdown={e=>grab(e,'cut',i)} onpointermove={move} onlostpointercapture={drop}
                  onclick={()=>selected=blocks.findIndex(b=>b.word===i)}>{words[i]}</button>
              {/if}
            {/each}
            {#if syllable}
              <button class="edge vowel" style:left={x(vowels[block.word]??syllable.vowel_frame)/10+'%'} aria-label="拖动元音起点"
                onpointerdown={e=>grab(e,'vowel',block.word)} onpointermove={move} onlostpointercapture={drop}>元音</button>
            {/if}
          </div>
          <small>拖动字界和元音起点。阴影表示辅音，曲线显示计划音高。</small>
        {/if}
        <small>上下拖动音块调音高，拖右端调时长。</small>
        <div class="scroll">
          <div class="board roll" style:min-width={blocks.length*48+'px'}>
            {#each blocks as b,i}
              {@const left=(b.start-blocks[0].start)*100/span}
              {@const width=b.length*100/span}
              {@const top=8+(high-(b.pitch??60))*rowHeight}
              <button class="tone" class:chosen={selected===i} style:left={left+'%'} style:width={width+'%'} style:top={top+'px'}
                onpointerdown={e=>grab(e,'note',i)} onpointermove={move} onlostpointercapture={drop}
                onclick={()=>selected=i}>{words[b.word]} {b.pitch??'–'}</button>
              <button class="grip" aria-label={'调整第 '+(i+1)+' 音时长'} style:left={left+width+'%'} style:top={top+'px'}
                onpointerdown={e=>grab(e,'length',i)} onpointermove={move} onlostpointercapture={drop} onclick={()=>selected=i}>Ⅰ</button>
            {/each}
          </div>
        </div>
        <div class="tools">
          <strong>{words[block.word]} · 第 {selected+1} 音 · {block.start} tick</strong>
          <label>音素<input class="phones" placeholder="可选" bind:value={phonemes[block.word]}/></label>
          <label>字头帧<input class="frames" type="number" min={from} max={to-1} disabled={!block.word}
            value={block.word ? manual[block.word]??aligned?.syllables[block.word]?.from_frame : from}
            onchange={e=>manual[block.word]=e.currentTarget.value?e.currentTarget.valueAsNumber:undefined}/></label>
          <label>元音帧<input class="frames" type="number" min={from} max={to-1}
            placeholder={String(syllable?.vowel_frame??'自动')} bind:value={vowels[block.word]}/></label>
          <label>辅音时长（毫秒）<input type="number" min="0.1" step=".1" bind:value={controls.consonant_ms}
            placeholder={syllable ? syllable.consonant_ms.toFixed(1) : '原比例'}/></label>
          <label>MIDI<input type="number" min="0" max="127" step=".01" bind:value={block.pitch} placeholder="原声"/></label>
          <label>时长 tick<input type="number" min="1" value={block.length} onchange={e=>resizeTone(selected,e.currentTarget.valueAsNumber)}/></label>
          <button disabled={block.pitch==null||block.length<2||blocks.filter(b=>b.word===block.word).length>=16} onclick={splitTone}>拆分拖腔</button>
          <button disabled={blocks[selected-1]?.word!==block.word} onclick={joinTone}>合并前音</button>
        </div>
        <div class="tools">
          <label><input type="checkbox" bind:checked={controls.protect_breath}/>气声保护</label>
          {#if controls.protect_breath && phrase}
            <small>原调保护 {phrase.syllables[block.word].protected_ms} ms</small>
          {/if}
          {#if block.pitch!=null}
            <label>滑入 · 音分<input type="number" min="-1200" max="1200" bind:value={controls.slide_cents}/></label>
            <label>滑入时长（毫秒）<input type="number" min="1" max="2000" bind:value={controls.slide_ms}/></label>
            <label>颤音深度 · 音分<input type="number" min="0" max="200" bind:value={controls.vibrato_cents}/></label>
            <label>速度 · Hz<input type="number" min="1" max="12" step=".5" bind:value={controls.vibrato_hz}/></label>
          {:else}
            <small>该字需要目标 MIDI 音高才能添加滑音和颤音。</small>
          {/if}
        </div>
        <div class="tools">
          <button disabled={busy||loading||!valid} onclick={alignVoice}>更新演唱</button>
          <button disabled={busy||loading||!valid||dirty||!phrase?.operations} onclick={placePhrase}>演唱到新轨</button>
          <button disabled={busy||loading} onclick={()=>{manual=[];vowels=[];void alignVoice()}}>重算字界</button>
        </div>
        {#each phrase?.syllables??[] as n,i}
          {#if n.issue||n.review_boundary}<button onclick={()=>selected=blocks.findIndex(b=>b.word===i)}>{i+1} · {n.label} · {n.issue??'核对字界'}</button>{/if}
        {/each}
      {/if}
    </details>
    <details class="slicer">
      <summary>切片重排</summary>
      <div class="tools">
        <label>等分<select value={beats} onchange={e=>resetPattern(+e.currentTarget.value)}>
          {#each [1,2,3,4,6,8,12,16] as n}<option value={n}>{n}</option>{/each}
        </select></label>
        <button disabled={!cuts.length} onclick={()=>{resetPattern(cuts.length+1);boundaries=cuts}}>按发声间隔切分</button>
        <label>步长<select bind:value={division}>
          {#each [1,2,3,4,6,8] as n}<option value={n}>1/{n*4}</option>{/each}
        </select></label>
        <label>门限时长 %<input type="number" min="25" max="100" bind:value={gate}/></label>
        <label><input type="checkbox" bind:checked={backwards}/>交替倒放</label>
        <label><input type="checkbox" bind:checked={speed}/>逐步加速</label>
      </div>
      <div class="tools steps" role="group" aria-label="节奏步进">
        {#each steps as value,i}
          <button type="button" class:rest={!value} aria-label={'第 '+(i+1)+' 步 · '+value}
            use:hint={{title:'切换切片，横线表示休止'}} onclick={()=>steps[i]=(value+1)%(beats+1)}>{value||'–'}</button>
        {/each}
        <button aria-label="追加一步" disabled={steps.length>=64} onclick={()=>steps.push(steps.at(-1)??1)}><Icon name="plus"/></button>
        <button aria-label="移除末步" disabled={steps.length<2} onclick={()=>steps.pop()}><Icon name="minus"/></button>
      </div>
      <div class="tools">
        <button onclick={()=>steps.reverse()}>逆序</button>
        <button onclick={()=>steps.fill(1)}>首片连打</button>
        <button onclick={()=>steps=steps.map((_,i)=>i%2?0:i%beats+1)}>隔步休止</button>
        <button class="primary" disabled={!valid||!planned.length||dirty||busy||!(gate>=25&&gate<=100)} onclick={remix}>重排到新轨</button>
        <small>源片段保留，按选区起点放置</small>
      </div>
    </details>
  {/if}
  {#if output && !dirty}
    <div class="tools" role="status">片段开头 · {((output.to-output.from)/output.sample_rate).toFixed(2)} s · {output.root?.toFixed(2)??'—'} MIDI · {Math.round(output.confidence*100)}%</div>
  {/if}
  {#if invalid}<small>调音叠加后不得超过 ±24 半音</small>{/if}
  {#if message}<p role="alert">{message}</p>{/if}
</details>

<style>
  .voice { background:var(--panel); border-block:1px solid var(--line-soft); padding:5px 10px; font-size:12px; }
  summary { cursor:pointer; font-weight:600; }
  .tools, label { display:flex; align-items:center; gap:6px; }
  .tools { flex-wrap:wrap; margin-block:6px; }
  button { min-height:25px; }
  input[type="number"] { width:66px; }
  input.frames { width:94px; }
  input[type="range"] { width:80px; }
  small,.key { color:var(--subtle); }
  .slicer { border-top:1px solid var(--line); padding-top:8px; }
  .steps button { min-width:30px; padding-inline:5px; font-variant-numeric:tabular-nums; }
  .steps button:not(.rest) { color:var(--brand-text); background:var(--selection); }
  .phones { width:85px; }
  .scroll { overflow-x:auto; }
  .board { position:relative; background:var(--canvas); margin-block:6px; }
  .roll { height:174px; background:repeating-linear-gradient(var(--canvas) 0 14px,var(--line-soft) 14px 15px); }
  .source svg { height:96px; cursor:default; }
  .consonant { fill:var(--brand); opacity:.14; }
  .board button { position:absolute; touch-action:none; overflow:hidden; white-space:nowrap; min-width:0; padding:0; }
  .tone { cursor:ns-resize; background:var(--panel); padding-right:9px; }
  .chosen { color:var(--brand-text); border-color:currentColor; background:var(--selection); }
  .grip { width:10px; margin-left:-10px; cursor:ew-resize; border:0; background:transparent; }
  .edge { top:0; height:100%; width:22px; color:var(--brand-text); cursor:ew-resize; border:0; border-left:2px solid currentColor; background:transparent; }
  .edge.vowel { top:auto; bottom:0; height:28px; width:42px; color:var(--success); background:var(--paper); }
  strong { color:var(--brand-text); }
  svg { display:block; width:100%; height:170px; background:var(--canvas); touch-action:none; cursor:crosshair; }
  path { fill:none; stroke:var(--line); stroke-width:1; vector-effect:non-scaling-stroke; }
  .base { stroke:var(--subtle); stroke-width:1.5; }
  .wave { stroke:var(--subtle); opacity:.21; }
  .changed { stroke:var(--brand-text); stroke-width:2; }
</style>
