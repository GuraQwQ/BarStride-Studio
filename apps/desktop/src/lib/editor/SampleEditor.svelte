<script lang="ts">
  import { studio, type Track, type StudioAction, type SampleSettings } from '../studio';
  import { onDestroy } from 'svelte';

  let { track, pitch, pad, disabled, onAct }: {
    track: number; pitch: number; pad: Track['drumPads'][string]; disabled: boolean;
    onAct: (action: StudioAction) => Promise<boolean>;
  } = $props();

  // 父组件按采样内容重建表单，轮询时保留未应用的调整。
  function initial() { return { round_robin:0, random_cents:0, random_centidb:0, loop_crossfade_frames:0, ...pad.settings }; }
  let draft = $state<SampleSettings>(initial());
  let end = $derived(draft.end_frame ?? (pad.frames || undefined));
  let count = $state(2);
  let transient = $state(true);
  let cuts = $state<number[]>([]);
  let segment = $state(0);
  let waveform = $state('');
  let message = $state('');
  let loading = $state(false);
  let disposed = false;
  let midi = $state(false);
  let start = $state(0);
  let min = $derived(cuts[segment] + 2);
  let max = $derived(cuts[segment + 2] - 2);
  let span = $derived(cuts[cuts.length - 1] - cuts[0]);
  onDestroy(() => { disposed = true; });

  async function findRoot() {
    if (end == null || end <= draft.start_frame) return;
    const [from,to] = [draft.start_frame,end];
    loading = true;
    message = '';
    try {
      const result = await studio.voiceGuide({pad:[track,pitch],from,to,rendered:false});
      if (disposed || draft.start_frame !== from || end !== to) return;
      if (result.root == null) { message = '未找到稳定根音，请手动设置'; return; }
      draft.root = Math.round(result.root);
      draft.tune_cents = Math.round((draft.root-result.root)*100);
      message = result.root.toFixed(2)+' MIDI · '+Math.round(result.confidence*100)+'%';
    } catch (error) { message=String(error); }
    finally { loading=false; }
  }

  async function detect() {
    loading = true;
    cuts = [];
    message = '';
    try {
      for (let i = 0; !disposed && i < 40; i++) {
        const result = await studio.sampleSlices(track, pitch, count, transient);
        if (!result) { await new Promise(resolve => setTimeout(resolve, 180)); continue; }
        cuts = result.cuts;
        segment = 0;
        const {peaks, framesPerPeak} = result.wave;
        waveform = Array.from({length: 300}, (_, x) => {
          const first = Math.floor((cuts[0] + span * x / 300) / framesPerPeak);
          const last = Math.ceil((cuts[0] + span * (x + 1) / 300) / framesPerPeak);
          const height = Math.max(0.01, ...peaks.slice(first * 2, last * 2).map(Math.abs)) * 23;
          return 'M' + x + ' ' + (24 - height) + 'v' + 2 * height;
        }).join(' ');
        return;
      }
      message = '波形读取超时，请重试';
    } catch (error) { message = String(error); }
    finally { loading = false; }
  }

  const fields = [
    ['low_velocity', '最低力度', 1, 127], ['high_velocity', '最高力度', 1, 127],
    ['tune_cents', '移调 · 音分', -3600, 3600], ['pan', '声像', -100, 100],
    ['attack_ms', '起音 · ms', 0, 10000], ['decay_ms', '衰减 · ms', 0, 10000],
    ['sustain', '保持 · %', 0, 100], ['release_ms', '释放 · ms', 0, 10000],
    ['random_cents', '随机音高 · 音分', 0, 100], ['random_centidb', '随机电平 · 0.01 dB', 0, 600],
    ['polyphony', '复音数', 1, 64], ['choke', '互斥组 · 0 关', 0, 16],
  ] as const;

  function submit(event: SubmitEvent) {
    event.preventDefault();
    if (disabled) return;
    void onAct({ kind: 'configure_sample', track, key: pitch, settings: {
      ...draft, round_robin:draft.chromatic ? draft.round_robin : 0, loop_crossfade_frames:draft.mode==='loop' ? draft.loop_crossfade_frames : 0, end_frame: draft.end_frame ?? null, root: draft.root ?? null,
    } });
  }
</script>

<form onsubmit={submit} aria-label="采样参数">
  <fieldset disabled={disabled}>
    <legend>采样参数 · MIDI {pitch}</legend>
    <button type="button" title="按住触发，松手即止，组 1 互斥" onclick={()=>{
      draft.mode='gate';draft.choke=1;draft.polyphony=1;draft.release_ms=8;
    }}>短切互斥</button>
    <button type="button" title="从当前根音映射上下一个八度" onclick={()=>{
      const root = draft.root ?? pitch;
      draft.root=root;draft.chromatic=true;draft.low_key=Math.max(0,root-12);draft.high_key=Math.min(127,root+12);
    }}>跨键变调</button>
    <label>播放模式
      <select bind:value={draft.mode}>
        <option value="one_shot">单次触发</option><option value="gate">按键保持</option><option value="loop">区间循环</option>
      </select>
    </label>
    <label>增益 · dB<input type="number" required min="-60" max="12" step="0.01" value={draft.gain_centidb / 100}
      onchange={e => { if (e.currentTarget.validity.valid) draft.gain_centidb = Math.round(e.currentTarget.valueAsNumber * 100); }} /></label>
    <label>起始帧<input type="number" required min="0" max={end ? end - 2 : undefined} bind:value={draft.start_frame} /></label>
    <label>结束帧 · 不含<input type="number" min={draft.start_frame + 2} max={pad.frames || undefined}
      placeholder={pad.frames ? String(pad.frames) : '文件末尾'} bind:value={draft.end_frame} /></label>
    <button type="button" disabled={loading||!end} onclick={findRoot}>检测根音并微调</button>
    <label>根音 · MIDI<input type="number" min="0" max="127" placeholder={String(pitch)} bind:value={draft.root} /></label>
    <div>
      <label><input type="checkbox" bind:checked={draft.reverse} />反向</label>
      <label title="覆盖全部音高，可与其他鼓垫叠加"><input type="checkbox" bind:checked={draft.chromatic} />跨键演奏</label>
    </div>
    {#if draft.chromatic}
      <label title="相同键区与力度区间按鼓垫顺序轮流发声">轮替组 · 0 关<input type="number" min="0" max="16" bind:value={draft.round_robin} required /></label>
      <label>最低键<input type="number" min="0" max={draft.high_key} bind:value={draft.low_key} required /></label>
      <label>最高键<input type="number" min={draft.low_key} max="127" bind:value={draft.high_key} required /></label>
    {/if}
    {#if draft.mode==='loop'}
      <label>循环交叉淡化 · 帧<input type="number" min="0" max={end ? Math.floor((end-draft.start_frame-1)/2) : undefined} bind:value={draft.loop_crossfade_frames} required /></label>
    {/if}
    {#each fields as [key, label, min, max]}
      <label>{label}<input type="number" required {min} {max} bind:value={draft[key]} /></label>
    {/each}
    <button type="button" onclick={() => { draft = initial(); }}>恢复默认</button>
    <button class="primary" type="submit">应用参数</button>
  </fieldset>
</form>
{#if message}<small role="alert">{message}</small>{/if}
{#if pitch < 51}
  <fieldset disabled={disabled || loading}>
    <legend>按已应用区间切片</legend>
    <label>最多片数<input type="number" min="2" max={52 - pitch} bind:value={count} oninput={() => { cuts = []; message = ''; }} /></label>
    <label><input type="checkbox" bind:checked={transient} onchange={() => { cuts = []; message = ''; }}/>瞬态切片，关闭则等分</label>
    <button disabled={!Number.isInteger(count) || count < 2 || count > 52 - pitch}
      onclick={detect}>{cuts.length ? '重算切点' : '预览切点'}</button>
    {#if cuts.length}
      <div class="wave">
        <svg viewBox="0 0 300 48" preserveAspectRatio="none" aria-hidden="true">
          <rect x={300 * (cuts[segment] - cuts[0]) / span} width={300 * (cuts[segment+1] - cuts[segment]) / span} height="48" fill="currentColor" opacity=".18"/>
          <path d={waveform} stroke="currentColor"/>
          {#each cuts.slice(1,-1) as cut}
            {@const x = 300 * (cut - cuts[0]) / span}
            <line x1={x} x2={x} y2="48" stroke="var(--text, currentColor)" stroke-width="2"/>
          {/each}
        </svg>
        {#if segment < cuts.length - 2}
          <input type="range" aria-label="拖动右切点" {min} {max} bind:value={cuts[segment+1]} />
        {/if}
      </div>
      <div class="slices">
        {#each cuts.slice(1) as to, i}
          <button type="button" aria-pressed={segment===i} title={cuts[i]+'–'+to+' 帧'} onclick={()=>{
            segment=i;void onAct({kind:'preview_slice',track,key:pitch,from:cuts[i],to});
          }}>{pitch+i}</button>
        {/each}
      </div>
      <span>切片 · MIDI {pitch+segment}</span>
      <button onclick={() => void onAct({kind:'preview_slice',track,key:pitch,from:cuts[segment],to:cuts[segment+1]})}>试听原声</button>
      {#if segment < cuts.length - 2}
        <label>右切点 · 帧<input type="number" {min} {max} value={cuts[segment+1]} onchange={e => {
          if (Number.isInteger(e.currentTarget.valueAsNumber) && e.currentTarget.validity.valid) cuts[segment+1] = e.currentTarget.valueAsNumber;
          else e.currentTarget.value = String(cuts[segment+1]);
        }}/></label>
        <button disabled={cuts.length <= 3} onclick={() => cuts.splice(segment+1,1)}>删除右切点</button>
      {/if}
      <button disabled={cuts.length > 52-pitch || cuts[segment+1]-cuts[segment] < 4}
        onclick={() => cuts.splice(segment+1,0,Math.floor((cuts[segment]+cuts[segment+1])/2))}>对半切开</button>
    {/if}
    <label><input type="checkbox" bind:checked={midi}/>生成 MIDI</label>
    {#if midi}<label>起点 · tick<input type="number" min="0" bind:value={start}/></label>{/if}
    <button class="primary" disabled={(!cuts.length && (!Number.isInteger(count) || count < 2 || count > 52-pitch)) || (midi && (!Number.isInteger(start) || start < 0))}
      onclick={() => void onAct({kind:'slice_sample', track, key:pitch, count:cuts.length ? cuts.length-1 : count,
        transient:!cuts.length && transient, boundaries:cuts.length ? cuts : undefined, midi_start:midi ? start : undefined})}>分配到连续鼓垫</button>
    <small>从 MIDI {pitch} 开始，保留原文件，不覆盖相邻采样。跨键音色可能叠加，重算会替换手动切点。</small>
  </fieldset>
{/if}

<style>
  fieldset { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 7px; min-width: 0; border: 0; padding: 4px 0 0; margin: 0; }
  legend { font-weight: 600; font-size: 12px; }
  label { display: grid; gap: 3px; font-size: 12px; min-width: 0; color: var(--subtle); }
  input[type="number"], select { width: 100%; min-width: 0; box-sizing: border-box; font-variant-numeric: tabular-nums; }
  .wave { grid-column: 1/-1; color: var(--accent); }
  .slices { grid-column:1/-1;grid-template-columns:repeat(4,minmax(0,1fr));gap:3px; }
  .slices button[aria-pressed="true"] { background:var(--selection);border-color:var(--brand); }
  svg { width: 100%; height: 56px; }
  input[type="range"] { width: 100%; margin: 0; }
  div { display: grid; align-content: end; }
  div label { display: flex; align-items: center; }
  button { min-width: 0; padding-inline: 3px; }
</style>
