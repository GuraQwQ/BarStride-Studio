<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { TICKS_PER_BEAT, millisecondsAt, studio, type Timeline, type Track } from '../studio';
  import Icon from '../ui/Icon.svelte';
  import { hint } from '../ui/hint.svelte';

  let { project, timeline, tracks, active, tick, playing, busy, seek }: {
    project:string; timeline:Timeline; tracks:Track[]; active?:number; tick:number; playing:boolean;
    busy:boolean; seek:(tick:number)=>void;
  } = $props();
  type Cut = Awaited<ReturnType<typeof studio.videoTimeline>>['cuts'][number];
  type Source = Awaited<ReturnType<typeof studio.videoIndex>> & {path:string;url:string};
  let picker: HTMLInputElement;
  let player = $state<HTMLVideoElement>();
  let playingCut: Cut | undefined;
  let ready = $state(0);
  let duration = $state(0);
  let preview = $state.raw<{file:File;url:string}>();
  let linked = $state.raw<Record<string,Source>>({});
  let cuts = $state<Cut[]>([]);
  let fps = $state(30);
  let selected = $state(0);
  let dest = $state(0);
  let anchor = $state<number>();
  let working = $state(false);
  let notice = $state('');
  let warning = $state('');
  let collapsed = $state(false);
  let left = $state(false);
  let visible = $state(false);
  let loaded = $state(false);
  let saving = $state(false);
  let saveError = $state('');
  let disposed=false;
  let saved='';
  let queue=Promise.resolve();
  const cut = $derived(cuts[selected]);
  const selectedSource = $derived(cut && linked[cut.fingerprint]);
  const count = $derived(cuts.reduce((sum,c)=>sum+c.to_frame-c.from_frame,0));
  const pending = $derived(cuts.find(c=>!linked[c.fingerprint]));
  const edit = $derived.by(()=>{
    const times:number[]=[], frames:number[]=[], offsets:number[]=[], owners:number[]=[];
    let us=0;
    if (!pending) cuts.forEach(({from_frame:a,to_frame:b,fingerprint},index)=>{
      const {timestamps_us:pts,duration_us:end}=linked[fingerprint];
      offsets.push(times.length);
      for (let i=a;i<b;i++) {
        times.push(us+pts[i]-pts[a]);
        frames.push(i);
        owners.push(index);
      }
      us+=(pts[b]??end)-pts[a];
    });
    return {times,frames,offsets,owners,us};
  });
  const timestamps=$derived(edit.times);
  const edited=$derived(cuts.length>1 || !!selectedSource && (cut.from_frame!==0 || cut.to_frame!==selectedSource.timestamps_us.length));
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
  const current=$derived(cuts[edit.owners[frame]??0]);
  const source=$derived(!pending && current ? linked[current.fingerprint] : undefined);
  const url=$derived(source?.url??preview?.url);
  const name=$derived(source?.file??preview?.file.name??'视频时间轴');
  const inRange = $derived(target>=0 && target<(timestamps.length ? edit.us/1e6 : duration));
  const canStep=(f:number)=>f>=0&&(timestamps.length?f<timestamps.length:f/fps<duration);
  const missing = $derived(anchor!=null && !clip);
  const valid = $derived(!pending && (timestamps.length>0 || Number.isFinite(fps) && fps>=1 && fps<=240));
  const locked = $derived(busy||working||playing);
  const serialized = $derived(JSON.stringify({cuts,anchor:cuts.length ? anchor : undefined}));

  onMount(()=>{
    void studio.videoTimeline(project).then(data=>{
      if(disposed) return;
      cuts=data.cuts;
      anchor=data.anchor;
      saved=JSON.stringify({cuts:data.cuts,anchor:data.anchor});
      loaded=true;
      if (cuts.length) visible=true;
    }).catch(e=>{saveError=String(e);visible=true});
  });
  function save(text:string) {
    saved=text;
    saving=true;
    queue=queue.then(async()=>{
      try {
        await studio.videoTimeline(project,JSON.parse(text));
        saveError='';
      } catch(e) {
        saveError=String(e);
        visible=true;
        collapsed=false;
      }
      finally {if (text===saved) saving=false;}
    });
  }
  $effect(()=>{if (loaded && serialized!==saved) save(serialized)});

  export function choose() {
    if(working) return;
    if(cuts.length && !visible) {visible=true; collapsed=false; return;}
    picker.click();
  }
  function release() {
    if (preview) URL.revokeObjectURL(preview.url);
    for (const item of Object.values(linked)) URL.revokeObjectURL(item.url);
    linked={}; preview=undefined;
  }
  onDestroy(()=>{disposed=true;release()});
  function close() {
    release();
    visible=false; notice=''; warning='';
    if(!cuts.length) anchor=undefined;
  }
  function clear() {
    close();
    cuts=[]; anchor=undefined; selected=0; dest=0;
  }
  function load() {
    const file=picker.files?.[0];
    picker.value='';
    if (!file || disposed) return;
    visible=true; collapsed=false; notice=''; warning='';
    if (cuts.length) {
      void attach(file);
    } else {
      release();
      preview={file,url:URL.createObjectURL(file)};
    }
  }
  function follow(video:HTMLVideoElement) {
    if (Number.isNaN(video.duration)) return;
    if (missing || !valid) {video.pause(); return;}
    const run = playing && inRange;
    if (!run && !video.paused) video.pause();
    let local=run ? target : frame/fps;
    if (source) {
      // 部分容器保留前置空白，另一些播放器将首个媒体流归零。
      const raw=source.first_pts_us;
      const relative=raw-source.container_start_us;
      const available=video.duration*1e6-source.duration_us+2000;
      const origin=raw>=0 && raw<=available ? raw : relative>=0 && relative<=available ? relative : 0;
      local=(origin+source.timestamps_us[sourceFrame]+(run?target*1e6-timestamps[frame]:0))/1e6;
    }
    const time = Math.max(0, Math.min(video.duration,local));
    // 同源跳剪可能只删去一帧，不能用连续播放的漂移容差吞掉切点。
    const continuous = playingCut===current || (playingCut && current
      && playingCut===cuts[edit.owners[frame]-1]
      && playingCut.fingerprint===current.fingerprint && playingCut.to_frame===current.from_frame);
    playingCut=run ? current : undefined;
    if (Math.abs(time-video.currentTime) > (run && continuous ? .03 : .0005))
      video.currentTime=time;
    if (run && video.paused && !warning) void video.play().catch(e=>{
      if (e.name!=='AbortError' && video===player) warning='视频播放失败，请检查格式';
    });
  }
  $effect(()=>{if (player && url && ready>=2) follow(player)});
  async function go(f:number) {
    if (!valid || !player || !Number.isSafeInteger(f) || !canStep(f)) return;
    const opened=url, initial=tick, mapping=timestamps, origin=clip?.start??0;
    try {
      const pos = await studio.videoTime(f,fps,origin,timestamps[f]);
      if (url===opened && tick===initial && mapping===timestamps && origin===(clip?.start??0) && !locked) seek(pos.tick);
    } catch (e) { if (url===opened) warning=String(e); }
  }
  function trim(a:number,b:number) {
    if (!selectedSource||!Number.isSafeInteger(a)||!Number.isSafeInteger(b)||a<0||a>=b||b>selectedSource.timestamps_us.length
      ||count+b-a-(cut.to_frame-cut.from_frame)>200000) {
      notice='入点须早于出点，成片最多 20 万帧';
      return;
    }
    notice='';cuts[selected]={...cut,from_frame:a,to_frame:b};
  }
  function split() {
    const i=edit.owners[frame], c=cuts[i];
    if (!c||sourceFrame===c.from_frame||cuts.length===64) return;
    cuts.splice(i,1,{...c,to_frame:sourceFrame},{...c,from_frame:sourceFrame});
    selected=i+1;
  }
  function shift(delta:number) {
    const index=selected+delta;
    cuts.splice(index,0,...cuts.splice(selected,1));
    selected=index;
  }
  function remove() {
    const [item]=cuts.splice(selected,1);
    selected=Math.max(0,selected-1);
    if(!cuts.some(c=>c.fingerprint===item.fingerprint)) {
      const {[item.fingerprint]:orphan,...rest}=linked;
      URL.revokeObjectURL(orphan.url);
      linked=rest;
    }
  }
  async function fingerprint(file:File) {
    const size=4*1024*1024;
    const hashes=new Uint8Array(Math.ceil(file.size/size)*32);
    for (let start=0;start<file.size;start+=size) {
      if (disposed) return;
      const chunk=await file.slice(start,start+size).arrayBuffer();
      const hash=await crypto.subtle.digest('SHA-256',chunk);
      hashes.set(new Uint8Array(hash),start/size*32);
    }
    const digest=await crypto.subtle.digest('SHA-256',hashes);
    return Array.from(new Uint8Array(digest),b=>b.toString(16).padStart(2,'0')).join('');
  }
  async function attach(file:File) {
    working=true;notice='';
    try {
      const path=await studio.chooseVideo();
      if (!path || disposed) return;
      const data=await studio.videoIndex(path);
      if (data.bytes!==file.size || data.fingerprint!==await fingerprint(file)) throw new Error('请在两次选择中使用同一视频原件');
      if (disposed) return;
      const id=data.fingerprint, length=data.timestamps_us.length;
      if (linked[id]) throw new Error('已关联该视频，可复制镜头后调整出入点');
      if (pending) {
        const matching=cuts.filter(c=>c.fingerprint===id);
        if (!matching.length || matching.some(c=>c.to_frame>length)) throw new Error('原件与已存镜头不匹配，请重新选择');
      } else {
        if (cuts.length>=64 || count+length>200000) throw new Error('最多 64 个镜头、20 万帧，请先缩短时间轴');
        cuts.push({from_frame:0,to_frame:length,fingerprint:id,file:data.file});
        selected=cuts.length-1;
      }
      linked={...linked,[id]:{...data,path,url:preview?.url??URL.createObjectURL(file)}};
      preview=undefined;
    } catch(e) {notice=String(e)}
    finally {working=false;}
  }
  let check=$state.raw<Awaited<ReturnType<typeof studio.videoAudio>>>();
  let confirmAudio:HTMLDialogElement;
  const sources={current:'与当前工程修订一致',different:'与当前工程版本不同',unknown:'无法核实版本',partial:'分轨、选段或未经过主链',changed:'文件与清单不符',candidate:'待审候选试听'};
  async function exportVideo() {
    const version=serialized, at=clip?.start??0;
    const main=linked[cuts[0].fingerprint];
    const unchanged=()=>!disposed && !missing && (clip?.start??0)===at && version===serialized;
    working=true; notice='';
    try {
      const audio=await studio.chooseWav();
      if (!audio || !unchanged()) return;
      check=await studio.videoAudio(audio,at,edit.us);
      if(!unchanged()) return;
      const approved=await new Promise<boolean>(resolve=>{
        confirmAudio.returnValue='';
        confirmAudio.onclose=()=>resolve(confirmAudio.returnValue==='export');
        confirmAudio.showModal();
      });
      if(!approved || !unchanged()) return;
      const scenes=cuts.map(({from_frame,to_frame,fingerprint})=>fingerprint===main.fingerprint
        ? {from_frame,to_frame} : {from_frame,to_frame,fingerprint,video:linked[fingerprint].path});
      const result=await studio.muxVideo(main.path,audio,at,main.fingerprint,check,edited?scenes:undefined);
      if (unchanged()) notice=result.path;
    } catch(e) { if (!disposed) notice=String(e); }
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
{#if visible}
  <aside class:left class:collapsed aria-label="视频参考">
    <header>
      <button use:hint={{title:'切换停靠侧'}} aria-label="切换停靠侧" onclick={()=>left=!left}>⇄</button>
      <button class="name" title={name} aria-expanded={!collapsed} onclick={()=>collapsed=!collapsed}>{name}</button>
      <output>{missing||!valid||!inRange?'—':frame} f{edited?' · 源 '+sourceFrame:''}</output>
      <button aria-label="关闭视频参考" disabled={working} use:hint={{title:'关闭视频参考'}} onclick={close}><Icon name="close"/></button>
    </header>
    {#if url}
      {#key url}
        <video hidden={collapsed} muted playsinline preload="auto" src={url} bind:this={player}
          bind:readyState={ready} bind:duration={duration} onerror={()=>warning='视频播放失败，请检查格式'}></video>
      {/key}
    {/if}
    {#if !collapsed}
      {#if pending}
        <small>已恢复 {cuts.length} 个镜头。选择原件预览，再选择同一文件校验指纹。</small>
        <button disabled={locked} onclick={choose}>关联原件 · {pending.file}</button>
      {:else if url}
        <footer>
          <button aria-label="上一帧" disabled={!valid||missing||locked||!canStep(frame-1)} onclick={()=>go(frame-1)}>−1</button>
          <button aria-label="下一帧" disabled={!valid||missing||locked||!canStep(frame+1)} onclick={()=>go(frame+1)}>+1</button>
          {#if timestamps.length}<span>{timestamps.length} 帧 · {(edit.us/1e6).toFixed(3)} 秒</span>
          {:else}<label>fps <input type="number" min="1" max="240" step="any" bind:value={fps}/></label>{/if}
          <button disabled={locked||(!anchor&&!active)} onclick={()=>anchor=anchor?undefined:active} use:hint={{title:'视频首帧跟随音频片段起点'}}>
            {anchor?'解除关联':'关联选中音频'}
          </button>
          {#if preview}
            <button disabled={locked} onclick={()=>preview&&attach(preview.file)} use:hint={{title:'选择同一原件，读取逐帧时码并保存镜头'}}>读取逐帧时码</button>
          {:else}
            <button disabled={locked||cuts.length>=64} onclick={choose} use:hint={{title:'先选预览文件，再选择同一原件核对指纹'}}>追加视频</button>
            <button disabled={!source||locked||missing} onclick={exportVideo}
              use:hint={{title:'选择全曲 WAV，在音频目录生成同名 MP4，按镜头顺序配上总混'}}>合成 MP4</button>
          {/if}
        </footer>
      {/if}
      {#if cut && selectedSource && !pending}
        <fieldset disabled={locked}>
          <legend>镜头 {selected+1} / {cuts.length} · {Object.keys(linked).length} 个来源</legend>
          <div class="strip">
            {#each cuts as c,i}
              <button class:chosen={selected===i} title={c.file+' · 源帧 '+c.from_frame+' – '+(c.to_frame-1)}
                onclick={()=>{selected=i;void go(edit.offsets[i])}}>{i+1} · {c.to_frame-c.from_frame}f</button>
            {/each}
          </div>
          <small>{cut.file} · 首帧 PTS {(selectedSource.first_pts_us/1e6).toFixed(6)} 秒</small>
          <footer>
            <label>源入点<input type="number" min="0" max={cut.to_frame-1} value={cut.from_frame}
              onchange={e=>{trim(e.currentTarget.valueAsNumber,cut.to_frame);e.currentTarget.value=String(cut.from_frame)}}/></label>
            <label>出点（不含）<input type="number" min={cut.from_frame+1} max={selectedSource.timestamps_us.length} value={cut.to_frame}
              onchange={e=>{trim(cut.from_frame,e.currentTarget.valueAsNumber);e.currentTarget.value=String(cut.to_frame)}}/></label>
            <button disabled={!inRange||cuts.length>=64||edit.offsets.includes(frame)} onclick={split}>当前帧拆分</button>
            <button disabled={!selected} onclick={()=>shift(-1)}>前移</button>
            <button disabled={selected===cuts.length-1} onclick={()=>shift(1)}>后移</button>
            <button disabled={cuts.length>=64||count+cut.to_frame-cut.from_frame>200000}
              onclick={()=>{cuts.splice(selected+1,0,{...cut});selected++}}>复制</button>
            <button disabled={cuts.length<2} onclick={remove}>移除</button>
            <label>成片帧<input type="number" min="0" max={count-1} bind:value={dest}/></label>
            <button disabled={!canStep(dest)||missing} onclick={()=>go(dest)}>定位</button>
            <button disabled={cut.from_frame===0&&cut.to_frame===selectedSource.timestamps_us.length}
              onclick={()=>selectedSource&&trim(0,selectedSource.timestamps_us.length)}>还原该镜头</button>
          </footer>
        </fieldset>
      {/if}
      {#if cuts.length}
        <footer>
          <small>{saving?'正在保存镜头…':saveError?'时间轴未保存':'时间轴已保存至本工程'}</small>
          <button disabled={locked||saving} onclick={clear}>清空时间轴</button>
        </footer>
      {/if}
      {#if saveError}<small role="alert">{saveError}</small>{#if loaded}<button disabled={saving} onclick={()=>save(serialized)}>重试保存</button>{/if}{/if}
      {#if notice || working}<small role="status">{working?'正在处理视频…':notice}</small>{/if}
      {#if !pending}<small>{missing?'关联片段不存在':warning||(timestamps.length?'静音画面 · 跟随工程总混':'临时预览 · 读取逐帧时码后保存镜头')}</small>{/if}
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
  button {padding-inline:7px;max-width:100%;overflow:hidden;text-overflow:ellipsis}
  video {width:100%;max-height:215px;background:#000;margin-block:5px}
  output {color:var(--brand-text);font-variant-numeric:tabular-nums}
  input[type=number] {width:67px}
  small {overflow-wrap:anywhere;display:block;color:var(--subtle);margin-top:5px}
</style>
