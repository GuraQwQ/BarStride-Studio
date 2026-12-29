<script lang="ts">
  import { onDestroy } from 'svelte';
  import { TICKS_PER_BEAT, millisecondsAt, studio, type Timeline, type Track } from '../studio';
  import Icon from '../ui/Icon.svelte';
  import { hint } from '../ui/hint.svelte';

  let { timeline, tracks, active, tick, playing, busy, seek }: {
    timeline:Timeline; tracks:Track[]; active?:number; tick:number; playing:boolean;
    busy:boolean; seek:(tick:number)=>void;
  } = $props();
  let picker: HTMLInputElement;
  let player = $state<HTMLVideoElement>();
  let ready = $state(0);
  let duration = $state(0);
  let url = $state('');
  let name = $state('');
  let fps = $state(30);
  let preview: File | undefined;
  type Cut={from_frame:number;to_frame:number};
  let original=$state.raw<number[]>([]);
  let endUs=$state(0);
  let cuts=$state<Cut[]>([]);
  let selected=$state(0);
  let dest=$state(0);
  const cut=$derived(cuts[selected]);
  const count=$derived(cuts.reduce((sum,c)=>sum+c.to_frame-c.from_frame,0));
  const edit=$derived.by(()=>{
    const times:number[]=[],frames:number[]=[],offsets:number[]=[];
    let us=0;
    for(const {from_frame:a,to_frame:b} of cuts) {
      offsets.push(times.length);
      for(let i=a;i<b;i++) {
        times.push(us+original[i]-original[a]);
        frames.push(i);
      }
      us+=(original[b]??endUs)-original[a];
    }
    return {times,frames,offsets,us};
  });
  const timestamps=$derived(edit.times);
  const edited=$derived(cuts.length>1 || cut && (cut.from_frame!==0 || cut.to_frame!==original.length));
  let source = $state<{path:string; fingerprint:string}>();
  let working = $state(false);
  let notice = $state('');
  let anchor = $state<number>();
  let warning = $state('');
  let collapsed = $state(false);
  let left = $state(false);
  const clip = $derived(anchor==null ? undefined : tracks.flatMap(t=>t.clips).find(c=>c.id===anchor && c.audio));
  const start = $derived(millisecondsAt(clip?.start??0,timeline));
  const unit = TICKS_PER_BEAT*1000;
  const elapsed = $derived(Math.round(millisecondsAt(tick,timeline)*unit)-Math.round(start*unit));
  const target = $derived(elapsed/(unit*1000));
  const frame = $derived.by(()=>{
    if (!timestamps.length) return Math.round(elapsed*fps/(unit*1000));
    const time=target*1e6;
    let lo=0, hi=timestamps.length;
    while (lo<hi) {
      const mid=(lo+hi)>>1;
      if (timestamps[mid]<time) lo=mid+1; else hi=mid;
    }
    return lo>0 && (lo===timestamps.length || (playing ? time<timestamps[lo] : time-timestamps[lo-1]<timestamps[lo]-time)) ? lo-1 : lo;
  });
  const sourceFrame=$derived(edit.frames[frame]??frame);
  const inRange = $derived(target>=0 && target<(timestamps.length ? edit.us/1e6 : duration));
  const canStep=(f:number)=>f>=0&&(timestamps.length?f<timestamps.length:f/fps<duration);
  const missing = $derived(anchor!=null && !clip);
  const valid = $derived(timestamps.length>0 || Number.isFinite(fps) && fps>=1 && fps<=240);

  export function choose() { picker.click(); }
  function close() {
    if (url) URL.revokeObjectURL(url);
    url=''; warning=''; notice=''; anchor=undefined; preview=undefined; source=undefined; original=[]; cuts=[]; selected=0; dest=0;
  }
  onDestroy(close);
  function load() {
    const file = picker.files?.[0];
    if (!file) return;
    close();
    picker.value='';
    name=file.name; preview=file;
    url=URL.createObjectURL(file);
    collapsed=false;
  }
  function follow(video:HTMLVideoElement) {
    if (Number.isNaN(video.duration)) return;
    if (missing || !valid) {video.pause(); return;}
    const run = playing && inRange;
    if (!run && !video.paused) video.pause();
    const local=timestamps.length
      ? (original[sourceFrame]+(run?target*1e6-timestamps[frame]:0))/1e6
      : run ? target : frame/fps;
    const time = Math.max(0, Math.min(video.duration,local));
    if (Math.abs(time-video.currentTime) > (run ? .045 : .0005))
      video.currentTime=time;
    if (run && video.paused && !warning) void video.play().catch(e=>{
      if (e.name!=='AbortError' && video===player) warning='视频播放失败，请检查格式';
    });
  }
  $effect(()=>{if (player && url && ready>=2) follow(player)});
  async function go(f:number) {
    if (!valid || !player || !Number.isSafeInteger(f) || !canStep(f)) return;
    const source = url, initial=tick, mapping=timestamps, origin=clip?.start??0;
    try {
      const pos = await studio.videoTime(f,fps,origin,timestamps[f]);
      if (url===source && tick===initial && mapping===timestamps && origin===(clip?.start??0) && !busy && !playing) seek(pos.tick);
    } catch (e) { if (url===source) warning=String(e); }
  }
  function resetCuts() {
    selected=0;
    cuts=original.length ? [{from_frame:0,to_frame:original.length}] : [];
  }
  function trim(a:number,b:number) {
    if (!Number.isSafeInteger(a)||!Number.isSafeInteger(b)||a<0||a>=b||b>original.length
      ||count+b-a-(cut.to_frame-cut.from_frame)>200000) {
      notice='入点须早于出点，成片最多 20 万帧';
      return;
    }
    notice='';cuts[selected]={from_frame:a,to_frame:b};
  }
  function split() {
    const i=edit.offsets.filter(at=>at<=frame).length-1, c=cuts[i];
    if (!c||sourceFrame===c.from_frame||cuts.length===64) return;
    cuts.splice(i,1,{from_frame:c.from_frame,to_frame:sourceFrame},{from_frame:sourceFrame,to_frame:c.to_frame});
    selected=i+1;
  }
  function shift(delta:number) {
    const index=selected+delta;
    cuts.splice(index,0,...cuts.splice(selected,1));
    selected=index;
  }
  async function fingerprint(file:File) {
    const size=4*1024*1024;
    const hashes=new Uint8Array(Math.ceil(file.size/size)*32);
    for (let start=0;start<file.size;start+=size) {
      if (preview!==file) return;
      const chunk=await file.slice(start,start+size).arrayBuffer();
      const hash=await crypto.subtle.digest('SHA-256',chunk);
      hashes.set(new Uint8Array(hash),start/size*32);
    }
    const digest=await crypto.subtle.digest('SHA-256',hashes);
    return Array.from(new Uint8Array(digest),b=>b.toString(16).padStart(2,'0')).join('');
  }
  let check=$state.raw<Awaited<ReturnType<typeof studio.videoAudio>>>();
  let confirmAudio:HTMLDialogElement;
  const sources={current:'与当前工程修订一致',different:'与当前工程版本不同',unknown:'无法核实版本',partial:'分轨、选段或未经过主链',changed:'文件与清单不符',candidate:'待审候选试听'};
  async function videoAction(exporting:boolean) {
    const opened=url, at=clip?.start??0;
    working=true; notice='';
    try {
      if (!exporting) {
        const path=await studio.chooseVideo();
        if (!path || !preview || url!==opened) return;
        const data=await studio.videoIndex(path);
        if (url!==opened) return;
        if (data.bytes!==preview.size || data.fingerprint!==await fingerprint(preview))
          throw new Error('请选择当前参考视频的原文件');
        if (url!==opened) return;
        original=data.timestamps_us; endUs=data.duration_us; resetCuts();
        source={path,fingerprint:data.fingerprint};
      } else {
        const audio=await studio.chooseWav();
        if (!audio || !source || url!==opened || missing || (clip?.start??0)!==at) return;
        const version=JSON.stringify(cuts);
        check=await studio.videoAudio(audio,at,edit.us);
        if(url!==opened || !source || missing || (clip?.start??0)!==at) return;
        const approved=await new Promise<boolean>(resolve=>{
          confirmAudio.returnValue='';
          confirmAudio.onclose=()=>resolve(confirmAudio.returnValue==='export');
          confirmAudio.showModal();
        });
        if(!approved || url!==opened || !source || missing || (clip?.start??0)!==at || version!==JSON.stringify(cuts)) return;
        const result=await studio.muxVideo(source.path,audio,at,source.fingerprint,check,edited?$state.snapshot(cuts):undefined);
        if (url===opened) notice=result.path;
      }
    } catch(e) { if (url===opened) notice=String(e); }
    finally {working=false;}
  }
</script>

<dialog class="studio-dialog" bind:this={confirmAudio} aria-label="核对视频配音">
  {#if check}
    <form method="dialog">
      <h3>核对视频配音</h3>
      <p style="overflow-wrap:anywhere">{check.audio}</p>
      <p>{sources[check.source_status]} · 工程修订 {check.project_revision} · 音频修订 {check.mix_revision??'未知'}</p>
      <p>WAV {check.seconds.toFixed(3)} 秒 · 从 {check.audio_offset_seconds.toFixed(3)} 秒开始 · 预计补静音 {check.padding_seconds.toFixed(3)} 秒</p>
      <footer><button value="cancel">取消</button><button class="primary" value="export">确认合成 MP4</button></footer>
    </form>
  {/if}
</dialog>
<input hidden type="file" accept="video/*" bind:this={picker} onchange={load} aria-label="选择参考视频"/>
{#if url}
  <aside class:left class:collapsed aria-label="视频参考">
    <header>
      <button use:hint={{title:'切换停靠侧'}} aria-label="切换停靠侧" onclick={()=>left=!left}>⇄</button>
      <button class="name" title={name} aria-expanded={!collapsed} onclick={()=>collapsed=!collapsed}>{name}</button>
      <output>{missing||!valid||!inRange?'—':frame} f{edited?' · 源 '+sourceFrame:''}</output>
      <button aria-label="关闭视频参考" use:hint={{title:'关闭视频参考'}} onclick={close}><Icon name="close"/></button>
    </header>
    {#key url}
      <video hidden={collapsed} muted playsinline preload="auto" src={url} bind:this={player}
        bind:readyState={ready} bind:duration={duration} onerror={()=>warning='视频播放失败，请检查格式'}></video>
    {/key}
    {#if !collapsed}
      <footer>
        <button aria-label="上一帧" disabled={!valid||missing||playing||busy||!canStep(frame-1)} onclick={()=>go(frame-1)}>−1</button>
        <button aria-label="下一帧" disabled={!valid||missing||playing||busy||!canStep(frame+1)} onclick={()=>go(frame+1)}>+1</button>
        {#if timestamps.length}<span>VFR · {timestamps.length} 帧</span>{:else}<label>fps <input type="number" min="1" max="240" step="any" bind:value={fps}/></label>{/if}
        <button disabled={!anchor&&!active} onclick={()=>anchor=anchor?undefined:active} use:hint={{title:'视频首帧跟随音频片段起点'}}>
          {anchor?'解除关联':'关联选中音频'}
        </button>
        <button disabled={!!source||busy||working||playing} onclick={()=>void videoAction(false)} use:hint={{title:'选择同一原文件并读取显示时间戳'}}>读取逐帧时码</button>
        <button disabled={!source||busy||missing||working||playing} onclick={()=>void videoAction(true)}
          use:hint={{title:'选择全曲 WAV，在音频目录生成同名 MP4，按镜头顺序配上总混'}}>合成 MP4</button>
      </footer>
      {#if cut}
        <fieldset disabled={working||playing||busy||missing}>
          <legend>镜头 · {(edit.us/1e6).toFixed(3)} 秒</legend>
          <div class="strip">
            {#each cuts as c,i}
              <button class:chosen={selected===i} title={'源帧 '+c.from_frame+' – '+(c.to_frame-1)}
                onclick={()=>{selected=i;void go(edit.offsets[i])}}>{i+1} · {c.to_frame-c.from_frame}f</button>
            {/each}
          </div>
          <footer>
            <label>源入点<input type="number" min="0" max={cut.to_frame-1} value={cut.from_frame}
              onchange={e=>{trim(e.currentTarget.valueAsNumber,cut.to_frame);e.currentTarget.value=String(cut.from_frame)}}/></label>
            <label>出点（不含）<input type="number" min={cut.from_frame+1} max={original.length} value={cut.to_frame}
              onchange={e=>{trim(cut.from_frame,e.currentTarget.valueAsNumber);e.currentTarget.value=String(cut.to_frame)}}/></label>
            <button disabled={!inRange||cuts.length>=64||edit.offsets.includes(frame)} onclick={split}>当前帧拆分</button>
            <button disabled={!selected} onclick={()=>shift(-1)}>前移</button>
            <button disabled={selected===cuts.length-1} onclick={()=>shift(1)}>后移</button>
            <button disabled={cuts.length>=64||count+cut.to_frame-cut.from_frame>200000}
              onclick={()=>{cuts.splice(selected+1,0,{...cut});selected++}}>复制</button>
            <button disabled={cuts.length<2} onclick={()=>{cuts.splice(selected,1);selected=Math.max(0,selected-1)}}>移除</button>
            <label>成片帧<input type="number" min="0" max={count-1} bind:value={dest}/></label>
            <button disabled={!canStep(dest)} onclick={()=>go(dest)}>定位</button>
            <button disabled={!edited} onclick={resetCuts}>还原整段</button>
          </footer>
        </fieldset>
      {/if}
      {#if notice || working}<small role="status">{working?'正在处理视频…':notice}</small>{/if}
      <small>{missing?'关联片段不存在':warning||(timestamps.length?'镜头仅本次会话 · 跟随工程总混 · 关闭即清空':'仅本次会话 · 静音参考 · 请核对帧率')}</small>
    {/if}
  </aside>
{/if}

<style>
  aside {position:fixed;right:12px;bottom:38px;z-index:14;width:320px;padding:6px;background:var(--panel);
    border:1px solid var(--line);border-radius:8px;box-shadow:0 5px 20px #0004;font-size:12px;max-height:calc(100vh - 90px);overflow:auto}
  aside.left {right:auto;left:12px}
  aside.collapsed {width:210px}
  header,footer,label {display:flex;align-items:center;gap:5px}
  footer {flex-wrap:wrap}
  fieldset {min-width:0;border:1px solid var(--line);margin:6px 0;padding:6px}
  .strip {display:flex;gap:4px;overflow-x:auto;margin-bottom:5px}
  .strip button {flex:none}
  .chosen {color:var(--brand-text);background:var(--selection)}
  .name {flex:1;overflow:hidden;white-space:nowrap;text-overflow:ellipsis;text-align:left}
  button {padding-inline:7px}
  video {width:100%;max-height:215px;background:#000;margin-block:5px}
  output {color:var(--brand-text);font-variant-numeric:tabular-nums}
  input[type=number] {width:67px}
  small {overflow-wrap:anywhere;display:block;color:var(--subtle);margin-top:5px}
</style>
