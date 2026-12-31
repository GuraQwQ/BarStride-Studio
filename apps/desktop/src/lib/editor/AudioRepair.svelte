<script lang="ts">
  import { onDestroy } from 'svelte';
  import { studio, type Clip, type RepairSpec, type RepairView, type StudioAction } from '../studio';

  let { clip, audio, revision, first, last, busy, onAct }: {
    clip:number; audio:NonNullable<Clip['audio']>; revision:number; first:number; last:number;
    busy:boolean; onAct:(action:StudioAction)=>Promise<boolean>
  } = $props();

  const modes = {declick:'去爆音', dehum50:'去嗡声 50 Hz', dehum60:'去嗡声 60 Hz',
    denoise:'降噪', declip:'削波修复', spectral:'局部频谱修补'};
  const rate = $derived(audio.sampleRate);
  const limit = $derived(audio.sourceLength);
  const maxSpan = $derived(Math.min(rate*10,960000,limit));
  const seconds = (frame:number) => Number((frame/rate).toFixed(6));
  const frames = (time:number) => Math.round(time*rate);
  let dialog:HTMLDialogElement;
  let canvas = $state<HTMLCanvasElement>();
  let origin = $state(0), duration = $state(0);
  let from = $state(0), to = $state(0), low = $state(0), high = $state(0);
  let mode = $state<RepairSpec['mode']>('declick');
  let strength = $state(80);
  let loading = $state(false), error = $state('');
  let original = $state.raw<RepairView>();
  let repaired = $state.raw<{view:RepairView;spec:RepairSpec}>();
  let showingRepair = $state(false);
  let readRevision = $state(0);
  const begin = $derived(frames(origin));
  const span = $derived(frames(duration));
  const end = $derived(Math.min(limit,begin+span));
  const validWindow = $derived(begin>=0 && begin<limit && span>0 && span<=maxSpan);
  const stale = $derived(!!original && readRevision!==revision);
  const maxHz = $derived(original?.maxHz ?? rate/2);
  const spec = $derived<RepairSpec>({mode, start_frame:frames(from), end_frame:frames(to),
    low_hz:low, high_hz:high, strength:strength/100});
  const valid = $derived(spec.start_frame>=begin && spec.end_frame<=end && spec.start_frame<spec.end_frame
    && spec.low_hz>=0 && spec.low_hz<spec.high_hz && spec.high_hz<=maxHz && strength>0 && strength<=100);
  const preview = $derived(!stale && repaired?.spec===spec ? repaired.view : undefined);
  const view = $derived(showingRepair && preview ? preview : original);
  let player = $state.raw<HTMLAudioElement>();
  let position = $state(0);
  let request = 0;

  function stop() {
    if (!player) return;
    player.pause();
    URL.revokeObjectURL(player.src);
    player = undefined;
  }
  function clear() {
    ++request;
    stop();
    original = repaired = undefined;
    loading = showingRepair = false;
    error = '';
  }
  onDestroy(clear);
  $effect(() => { void spec; void stale; error=''; return stop; });

  function selectAll() {
    from=seconds(begin); to=seconds(end);
    low=0; high=maxHz;
  }
  function open() {
    origin=seconds(first<last ? first : 0);
    duration=seconds(first<last ? Math.min(last-first,maxSpan) : maxSpan);
    dialog.showModal();
    void read();
  }
  async function read(offset=begin) {
    clear();
    origin=seconds(offset);
    if (!validWindow || busy) return;
    const id=request;
    readRevision=revision;
    loading=true;
    try {
      const data=await studio.repairAudio({clip, revision, start_frame:begin, end_frame:end});
      if (id!==request) return;
      original=data;
      selectAll();
    } catch(e) { if (id===request) error=String(e); }
    finally { if (id===request) loading=false; }
  }
  async function listen(after:boolean) {
    if (!original || busy || loading || stale || (after && !valid)) return;
    const id=request;
    stop();
    error='';
    try {
      if (after && !preview) {
        loading=true;
        const selected=spec;
        const data=await studio.repairAudio({clip,revision,start_frame:begin,end_frame:end,
          spec:selected,expected_source:original.source});
        if (id!==request || selected!==spec || stale) return;
        repaired={view:data,spec:selected};
      }
      showingRepair=after;
      const raw=atob(view!.wav);
      const bytes=new Uint8Array(raw.length);
      for (let i=0;i<raw.length;i++) bytes[i]=raw.charCodeAt(i);
      const sound=new Audio(URL.createObjectURL(new Blob([bytes],{type:'audio/wav'})));
      player=sound;
      sound.volume=.65;
      position=0;
      sound.ontimeupdate=()=>{if (player===sound) position=sound.currentTime*rate/(end-begin);};
      sound.onended=()=>{if (player===sound) stop();};
      await sound.play();
    } catch(e) {
      if (id===request) {error=String(e); stop();}
    } finally { if (id===request) loading=false; }
  }
  async function apply() {
    if (!original || !preview?.changed || loading || busy || !valid) return;
    stop();
    loading=true;
    try {
      if (await onAct({kind:'repair_audio',clip,revision,expected_source:original.source,spec})) dialog.close();
      else error='应用失败，请重新读取原声。';
    } catch(e) {error=String(e);}
    finally {loading=false;}
  }

  // 低频展开，高频按每个像素覆盖的频带保留峰值。选框与刻度共用同一映射。
  const scale = $derived(Math.log1p(maxHz/200));
  const y = (hz:number) => 1-Math.log1p(hz/200)/scale;
  const hz = (v:number) => Math.min(maxHz,Math.round(200*Math.expm1((1-v)*scale)));
  const x = (f:number) => (f-begin)/(end-begin);
  const ticks = $derived([0,100,500,2000,8000].filter(f=>y(f)>.08).concat(maxHz));
  $effect(() => {
    if (!canvas || !view) return;
    const {columns,rows,levels}=view;
    const ctx=canvas.getContext('2d')!;
    const height=canvas.height;
    const image=ctx.createImageData(columns,height);
    for (let j=0;j<height;j++) {
      const lo=Math.min(rows-1,Math.floor(hz((j+1)/height)*rows/maxHz));
      const hi=Math.min(rows-1,Math.floor(hz(j/height)*rows/maxHz));
      for (let i=0;i<columns;i++) {
        let power=0;
        for (let k=lo;k<=hi;k++) power=Math.max(power,levels[k*columns+i]);
        const p=power/255, at=(j*columns+i)*4;
        image.data[at]=8+250*p*p;
        image.data[at+1]=19+230*p;
        image.data[at+2]=38+345*p-295*p*p;
        image.data[at+3]=255;
      }
    }
    ctx.putImageData(image,0,0);
  });
  let anchor:[number,number];
  function select(event:PointerEvent) {
    if (!canvas || busy || loading || stale || !event.isPrimary) return;
    const box=canvas.getBoundingClientRect();
    const clamp=(v:number)=>Math.max(0,Math.min(1,v));
    const frame=begin+Math.round((end-begin)*clamp((event.clientX-box.left)/box.width));
    const frequency=hz(clamp((event.clientY-box.top)/box.height));
    if (event.type==='pointerdown' && event.button===0) {
      canvas.setPointerCapture(event.pointerId);
      anchor=[frame,frequency];
    } else if (canvas.hasPointerCapture(event.pointerId)) {
      from=seconds(Math.min(frame,anchor[0])); to=seconds(Math.max(frame,anchor[0]));
      low=Math.min(frequency,anchor[1]); high=Math.max(frequency,anchor[1]);
    }
  }
</script>

<button type="button" disabled={busy} onclick={open}>音频修复</button>
<dialog class="studio-dialog repair" bind:this={dialog} aria-label="音频修复" onclose={clear} onkeydown={e=>e.stopPropagation()}>
  <header>
    <h2>音频修复</h2>
    <span class="mono">#{clip} · {seconds(limit)} s · {rate/1000} kHz</span>
    <button class="plain" onclick={()=>dialog.close()}>关闭</button>
  </header>
  <p>按片段原声计时，修复在拉伸、倒放和循环之前生效。</p>
  <fieldset disabled={busy || loading}>
    <button disabled={!validWindow || begin===0} onclick={()=>read(Math.max(0,begin-span))}>上一窗</button>
    <button disabled={!validWindow || end===limit} onclick={()=>read(end)}>下一窗</button>
    <label>窗口起点（秒）<input type="number" min="0" max={seconds(limit-1)} step="any" bind:value={origin} oninput={clear}/></label>
    <label>窗口长度（秒）<input type="number" min={seconds(1)} max={seconds(maxSpan)} step="any" bind:value={duration} oninput={clear}/></label>
    <button disabled={!validWindow} onclick={()=>read()}>读取原声</button>
  </fieldset>
  {#if view}
    <fieldset disabled={busy || loading || stale}>
      {#each Object.entries(modes) as [id,name]}
        <button aria-pressed={mode===id} onclick={()=>mode=id as RepairSpec['mode']}>{name}</button>
      {/each}
      <label class="strength">强度<input type="range" min="1" max="100" bind:value={strength}/><output>{strength}%</output></label>
    </fieldset>
    <div class="description">
      <strong>{view===original?'原声频谱':'修复后频谱'}</strong>
      <span>拖动框选时间和频率，或用下方数值微调。</span>
      <span class="legend">−96 <i></i> 0 dB</span>
    </div>
    <div class="plot mono">
      <canvas bind:this={canvas} width={view.columns} height="384" aria-label={view===original?'原声频谱':'修复后频谱'}
        onpointerdown={select} onpointermove={select}></canvas>
      {#each ticks as f}
        <div class="frequency" style:top={100*y(f)+'%'}><span>{f>=1000?f/1000+'k':f} Hz</span></div>
      {/each}
      {#each [0,.25,.5,.75,1] as t}
        <span class="time" style:left={t*100+'%'}>{seconds(begin+t*(end-begin))} s</span>
      {/each}
      {#if valid}
        <i class="box" style:left={x(spec.start_frame)*100+'%'} style:width={(x(spec.end_frame)-x(spec.start_frame))*100+'%'}
          style:top={y(spec.high_hz)*100+'%'} style:height={(y(spec.low_hz)-y(spec.high_hz))*100+'%'}></i>
      {/if}
      {#if player}<i class="head" style:left={position*100+'%'}></i>{/if}
    </div>
    <fieldset disabled={busy || loading || stale}>
      <label>起点（秒）<input type="number" min={origin} max={seconds(end-1)} step="any" bind:value={from}/></label>
      <label>终点（秒）<input type="number" min={seconds(begin+1)} max={seconds(end)} step="any" bind:value={to}/></label>
      <label>低频（Hz）<input type="number" min="0" max={maxHz} bind:value={low}/></label>
      <label>高频（Hz）<input type="number" min="0" max={maxHz} bind:value={high}/></label>
      <button onclick={selectAll}>选中整窗</button>
    </fieldset>
    <footer>
      <button disabled={busy || loading || stale} aria-pressed={!!player && view===original} onclick={()=>listen(false)}>试听原声</button>
      <button disabled={busy || loading || stale || !valid} aria-pressed={!!player && view===preview} onclick={()=>listen(true)}>试听修复</button>
      <button disabled={!player} onclick={stop}>停止试听</button>
      <span role="status">
        {#if preview?.changed}已调整 {preview.changed} 帧
        {:else if preview}未检测到需要修复的采样
        {/if}
      </span>
      <button class="primary" disabled={busy || loading || !valid || !preview?.changed} onclick={apply}>确认修复</button>
    </footer>
    <p>当前片段将引用修复副本，可撤销。</p>
  {/if}
  {#if loading}<p role="status">处理中…</p>
  {:else if error}<p role="alert">{error}</p>
  {:else if !validWindow}<p role="alert">请检查窗口范围。</p>
  {:else if stale}<p role="alert">工程已修改，请重新读取原声。</p>
  {:else if view && !valid}<p role="alert">请检查时间、频率和强度。</p>{/if}
</dialog>

<style>
  button {min-height:25px; font-size:12px}
  .repair {width:min(1080px,calc(100vw - 48px)); font-size:12px}
  header,footer,fieldset,label,.description,.legend {display:flex; align-items:center; gap:8px}
  header,footer,fieldset,.description {flex-wrap:wrap}
  header button,footer .primary,.strength,.legend {margin-left:auto}
  fieldset {border:0; padding:0; margin:14px 0; min-width:0}
  h2 {margin:0}
  p {margin:6px 0 0; color:var(--subtle)}
  [role="alert"] {color:var(--danger)}
  label {gap:4px}
  input[type="number"] {width:104px; font-variant-numeric:tabular-nums}
  input[type="range"] {width:120px}
  output {width:36px}
  footer {padding-top:12px; border-top:1px solid var(--line)}
  .legend i {width:96px; height:7px; background:linear-gradient(90deg,#081326,#4776ca,#fff958)}
  .plot {position:relative; height:clamp(180px,33vh,360px); margin:16px 52px 36px 76px; color:var(--subtle); font-size:11px}
  canvas {width:100%; height:100%; cursor:crosshair; touch-action:none; display:block}
  .plot :is(i,span,div) {position:absolute; pointer-events:none}
  .frequency {width:100%; border-top:1px solid #ffffff21}
  .frequency span {right:calc(100% + 8px); transform:translateY(-50%); white-space:nowrap}
  .time {top:calc(100% + 6px); transform:translateX(-50%); white-space:nowrap}
  .box {border:1px solid white; box-shadow:0 0 0 1px #00122fc9, inset 0 0 0 1px #00122fc9; background:#ffffff12}
  .head {inset-block:0; width:2px; background:#ffbf45}
</style>
