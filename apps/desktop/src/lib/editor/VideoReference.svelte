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
  let anchor = $state<number>();
  let warning = $state('');
  let collapsed = $state(false);
  let left = $state(false);
  const clip = $derived(anchor==null ? undefined : tracks.flatMap(t=>t.clips).find(c=>c.id===anchor && c.audio));
  const start = $derived(millisecondsAt(clip?.start??0,timeline));
  const unit = TICKS_PER_BEAT*1000;
  const elapsed = $derived(Math.round(millisecondsAt(tick,timeline)*unit)-Math.round(start*unit));
  const target = $derived(elapsed/(unit*1000));
  const frame = $derived(Math.round(elapsed*fps/(unit*1000)));
  const inRange = $derived(target>=0 && frame/fps<duration);
  const missing = $derived(anchor!=null && !clip);
  const valid = $derived(Number.isFinite(fps) && fps>=1 && fps<=240);

  export function choose() { picker.click(); }
  function close() {
    if (url) URL.revokeObjectURL(url);
    url=''; warning=''; anchor=undefined;
  }
  onDestroy(close);
  function load() {
    const file = picker.files?.[0];
    if (!file) return;
    close();
    picker.value='';
    name=file.name;
    url=URL.createObjectURL(file);
    collapsed=false;
  }
  function follow(video:HTMLVideoElement) {
    if (Number.isNaN(video.duration)) return;
    if (missing || !valid) {video.pause(); return;}
    const run = playing && target>=0 && target<video.duration;
    if (!run && !video.paused) video.pause();
    const time = Math.max(0, Math.min(video.duration, run ? target : Math.max(0,frame)/fps));
    if (Math.abs(time-video.currentTime) > (run ? Math.max(.045,1/fps) : .1/fps))
      video.currentTime=time;
    if (run && video.paused && !warning) void video.play().catch(e=>{
      if (e.name!=='AbortError' && video===player) warning='视频播放失败，请检查格式';
    });
  }
  $effect(()=>{if (player && url && ready>=2) follow(player)});
  async function step(n:number) {
    const f=Math.max(0,frame+n);
    if (!valid || !player || f/fps>=duration) return;
    const source = url, initial=tick;
    try {
      const pos = await studio.videoTime(f,fps,clip?.start??0);
      if (url===source && tick===initial && !busy && !playing) seek(pos.tick);
    } catch (e) { if (url===source) warning=String(e); }
  }
</script>

<input hidden type="file" accept="video/*" bind:this={picker} onchange={load} aria-label="选择参考视频"/>
{#if url}
  <aside class:left class:collapsed aria-label="视频参考">
    <header>
      <button use:hint={{title:'切换停靠侧'}} aria-label="切换停靠侧" onclick={()=>left=!left}>⇄</button>
      <button class="name" title={name} aria-expanded={!collapsed} onclick={()=>collapsed=!collapsed}>{name}</button>
      <output>{missing||!valid||!inRange?'—':frame} f</output>
      <button aria-label="关闭视频参考" use:hint={{title:'关闭视频参考'}} onclick={close}><Icon name="close"/></button>
    </header>
    {#key url}
      <video hidden={collapsed} muted playsinline preload="auto" src={url} bind:this={player}
        bind:readyState={ready} bind:duration={duration} onerror={()=>warning='视频播放失败，请检查格式'}></video>
    {/key}
    {#if !collapsed}
      <footer>
        <button aria-label="上一帧" disabled={!valid||missing||playing||busy||frame<=0||frame-1>=duration*fps} onclick={()=>step(-1)}>−1</button>
        <button aria-label="下一帧" disabled={!valid||missing||playing||busy||frame+1>=duration*fps} onclick={()=>step(1)}>+1</button>
        <label>fps <input type="number" min="1" max="240" step="any" bind:value={fps}/></label>
        <button disabled={!anchor&&!active} onclick={()=>anchor=anchor?undefined:active} use:hint={{title:'视频首帧跟随音频片段起点'}}>
          {anchor?'解除关联':'关联选中音频'}
        </button>
      </footer>
      <small>{missing?'关联片段不存在':warning||'仅本次会话 · 静音参考 · 请核对帧率'}</small>
    {/if}
  </aside>
{/if}

<style>
  aside {position:fixed;right:12px;bottom:38px;z-index:14;width:320px;padding:6px;background:var(--panel);
    border:1px solid var(--line);border-radius:8px;box-shadow:0 5px 20px #0004;font-size:12px}
  aside.left {right:auto;left:12px}
  aside.collapsed {width:210px}
  header,footer,label {display:flex;align-items:center;gap:5px}
  footer {flex-wrap:wrap}
  .name {flex:1;overflow:hidden;white-space:nowrap;text-overflow:ellipsis;text-align:left}
  button {padding-inline:7px}
  video {width:100%;max-height:215px;background:#000;margin-block:5px}
  output {color:var(--brand-text);font-variant-numeric:tabular-nums}
  input[type=number] {width:67px}
  small {display:block;color:var(--subtle);margin-top:5px}
</style>
