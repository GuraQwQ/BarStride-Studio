<script lang="ts">
  import DialogClose from './ui/DialogClose.svelte';
  import { t } from './i18n.svelte';
  import { barNumber, barStart, studio } from './studio';
  import type { RenderSpec, Snapshot, StudioAction, Timeline } from './studio';
  import Icon from './ui/Icon.svelte';
  import { hint } from './ui/hint.svelte';

  let { recovery, exportSolo, projectTracks, candidate, candidateMix, preflight, review, goalReview, revision, bounceTrack, exportJob, exportPath = $bindable(), projectName, timeline, projectEnd = 0, loopRange = null, busy, canExport, canExportMidi, onAct, error }: {
    recovery:Snapshot['renderQueueRecovery']; exportSolo:boolean; projectTracks: Snapshot['project']['tracks']; candidate: Snapshot['candidate']; candidateMix: boolean;
    preflight:Snapshot['preflight'];review?:string|null;goalReview:boolean;revision:number;
    bounceTrack?: number; exportJob: Snapshot['exportJob']; exportPath: string; projectName: string; timeline: Timeline;
    projectEnd?: number; loopRange?: { start: number; end: number } | null;
    busy: boolean; canExport: boolean; canExportMidi: boolean; error: string;
    onAct: (action: StudioAction) => Promise<boolean>;
  } = $props();
  let dialog: HTMLDialogElement;
  let openedReview=$state<string|null>();
  let openedRevision=$state(0);
  let overwrite = $state(false);
  let preview = $state(false);
  let previewFile = $state('');
  let previewFolder = $state('');
  const expired = $derived(preview && (!openedReview || !candidate?.fresh || !candidate.groups.some(group => group.enabled)
    || openedReview !== review || revision !== openedRevision));
  const receipt = $derived(preview ? !!openedReview && exportJob?.preview_review_id === openedReview : !exportJob?.preview_review_id);
  const content = $derived.by(() => {
    const tracks = preview ? candidate?.previewTracks ?? [] : projectTracks;
    let notes = 0, audio = 0, end = 0;
    for (const track of tracks) for (const clip of track.clips) {
      if (clip.audio) audio++;
      notes += clip.notes.length;
      end = Math.max(end, clip.start + clip.length);
    }
    return { notes, audio, end };
  });
  const sourceEnd = $derived(preview ? content.end : projectEnd);
  function setSource(candidateFile: boolean) {
    if (candidateFile === preview || choosing || exportJob?.running) return;
    trackList=[];
    preview = candidateFile;
    overwrite = selection = false;
    exactLoop = null;
    checked = pickerError = '';
    if (preview && format === 'midi') format = 'wav';
    firstBar = 1;
    lastBar = finalBar;
  }

  let format = $state<'wav' | 'midi' | 'stems'>('wav');
  let stemsDirectory = $state('');
  let pickerError = $state('');
  let choosing = $state(false);
  let midiPath = $state('');
  let midiExported = $state('');
  let rate = $state(48000);
  let codec = $state<'wav' | 'flac'>('wav');
  function setCodec(next: 'wav' | 'flac') {
    codec = next;
    overwrite = false;
    if (next === 'flac' && depth === 32) depth = 24;
    if (previewFile) previewFile = previewFile.replace(/\.(?:wav|flac)$/i, '') + '.' + next;
    if (exportPath) exportPath = exportPath.replace(/\.(?:wav|flac)$/i, '') + '.' + next;
  }
  let depth = $state(24);
  let dither = $state(false);
  let includeMaster = $state(true);
  let selection = $state(false);
  let firstBar = $state(1);
  let lastBar = $state(4);
  let tail = $state<'none' | 'auto' | 'fixed'>('none');
  let duration = $state(1500);
  let taps = $state<NonNullable<RenderSpec['stems']>>(['isolated']);
  const kinds = [
    ['dry', '干声 · 乐器与剪辑'],
    ['isolated', '独奏 · 保留总线与发送'],
    ['pre_fader', '轨道效果后 · 推子前'],
    ['post_fader', '轨道效果后 · 推子后'],
    ['bus', '总线与返回 · 推子后'],
  ] as const;
  const exportingMidi = $derived(format === 'midi');
  const exportingStems = $derived(format === 'stems');
  const path = $derived(exportingMidi ? midiPath : exportingStems
    ? (preview ? previewFolder : stemsDirectory) : (preview ? previewFile : exportPath));
  function changePath(next: string) {
    if (exportingMidi) midiPath = next;
    else if (exportingStems) {
      if (preview) previewFolder = next;
      else stemsDirectory = next;
    } else if (preview) previewFile = next;
    else exportPath = next;
  }
  let exactLoop = $state<{ start: number; end: number } | null>(null);
  const finalBar = $derived(barNumber(Math.max(0, sourceEnd - 1), timeline));
  const startTick = $derived(exactLoop?.start ?? barStart(firstBar, timeline));
  const endTick = $derived(exactLoop?.end ?? Math.min(sourceEnd, barStart(lastBar + 1, timeline)));
  const invalidRange = $derived(selection && !exportingMidi && !(
    Number.isInteger(firstBar) && Number.isInteger(lastBar) && firstBar >= 1 && lastBar >= firstBar &&
    lastBar <= finalBar && startTick >= 0 && startTick < endTick && endTick <= sourceEnd));

  function displayPath(raw: string) {
    if (raw.startsWith('\\\\?\\UNC\\')) return `\\\\${raw.slice(8)}`;
    return raw.startsWith('\\\\?\\') ? raw.slice(4) : raw;
  }

  export function show() {
    trackList=[];
    openedReview=review;
    openedRevision=revision;
    preview = !!review && (exportJob?.running ? exportJob.preview_review_id === review : candidateMix);
    selection = false;
    format = 'wav';
    codec = /\.flac$/i.test(exportPath) ? 'flac' : 'wav';
    if (codec === 'flac' && depth === 32) depth = 24;
    overwrite = false;
    exportPath = displayPath(exportPath);
    const base = exportPath.replace(/\.(?:wav|flac)$/i, '');
    previewFile = base ? base + '-' + t('候选试听') + '.' + codec : '';
    previewFolder = base ? base + '-' + t('候选分轨') : '';
    midiPath = exportPath.replace(/(?:\.[^\\/.]+)?$/, '.mid');
    midiExported = pickerError = '';
    if (!preview && loopRange && loopRange.end > loopRange.start) {
      applyLoopRange();
    } else {
      firstBar = 1;
      lastBar = finalBar;
      exactLoop = null;
    }
    checked = '';
    dialog.showModal();
  }

  function applyLoopRange() {
    if (!loopRange || loopRange.end <= loopRange.start) return;
    exactLoop = { ...loopRange };
    firstBar = barNumber(loopRange.start, timeline);
    lastBar = Math.max(firstBar, barNumber(loopRange.end - 1, timeline));
  }

  async function chooseDirectory() {
    choosing = true;
    pickerError = '';
    try {
      const folder = await studio.chooseStemsDirectory();
      if (!folder) return;
      const base = displayPath(folder).replace(/[\\/]+$/, '');
      const name = projectName + (preview ? '-' + t('候选试听') : '');
      changePath(base + '\\' + name + (exportingStems ? '-' + t('分轨') : exportingMidi ? '.mid' : '.' + codec));
    } catch (cause) {
      pickerError = String(cause);
    } finally {
      choosing = false;
    }
  }

  function settings(): RenderSpec {
    return {
      format: codec, sample_rate: rate, bits: depth, include_master: includeMaster, dither: depth < 32 && dither,
      tail_ms: tail === 'auto' ? 'auto' : tail === 'fixed' ? duration : 0,
      ...(selection && { start_tick: startTick, end_tick: endTick }),
    };
  }
  type Entry=Extract<StudioAction,{kind:'start_render_queue'}>['entries'][number];
  let queue=$state<Entry[]>([]);
  let queueSource=$state('');
  let trackList=$state<number[]>([]);
  let naming=$state('{n}-{name}-{range}');
  const sourceKey=$derived(JSON.stringify([projectName,revision,preview?openedReview:null,preview&&exportSolo]));
  function addJob(){
    pickerError='';
    const output=path.trim().replace(/^"(.*)"$/, '$1');
    const base=output.slice(0,Math.max(output.lastIndexOf('/'),output.lastIndexOf(String.fromCharCode(92)))+1);
    if(!base){pickerError='请先选择输出位置';return;}
    const n=String(queue.length+1).padStart(2,'0');
    const suffix=exportingStems?'':'.'+codec;
    const name=naming.replaceAll('{name}',()=>projectName).replaceAll('{n}',n)
      .replaceAll('{range}',selection?firstBar+'-'+lastBar:'全曲').replaceAll('{type}',exportingStems?'分轨':codec);
    if(!name.trim()||/[<>:"/\\|?*]/.test(name)){pickerError='队列文件名无效';return;}
    const dest=base+name+suffix;
    if(queue.some(q=>q.path.toLowerCase()===dest.toLowerCase())){pickerError='队列已有同名目标，请修改命名模板';return;}
    queueSource=sourceKey;
    queue.push({path:dest,stems:exportingStems,spec:{...settings(),stems:exportingStems?[...taps]:[],
      stem_tracks:exportingStems?[...trackList]:[]}});
  }
  async function launchQueue(){
    if(!queue.length || queueSource!==sourceKey || (preview && expired))return;
    if(await onAct({kind:'start_render_queue',revision,review_id:preview?openedReview??undefined:undefined,entries:$state.snapshot(queue)})){
      queue=[];pickerError='';
    }
  }
  const fingerprint = $derived(JSON.stringify([revision,format,settings(),taps]));
  let checked = $state('');
  async function check() {
    checked = '';
    const key = fingerprint;
    if (await onAct({kind:'preflight_export',spec:{...settings(),stems:exportingStems?taps:[]},stems:exportingStems})) checked = key;
  }
  const remedies: Record<string,string> = { retry_read:'关闭占用程序后重试', restore_folder:'恢复素材', refresh_assets:'刷新素材', restore_plugin:'授权插件槽', relink_plugin:'重定位插件', install:'安装音色包' };
  async function start(deliver=false) {
    const target = path.trim().replace(/^"(.*)"$/, '$1');
    if (!target || invalidRange || busy || choosing || exportJob?.running || (exportingStems && !taps.length)) return;
    if (preview) {
      if (expired || !openedReview || deliver || exportingMidi) return;
      await onAct({kind:'start_candidate_preview', path:target, review_id:openedReview, revision:openedRevision,
        stems:exportingStems, spec:{...settings(),stems:exportingStems?taps:[]}});
      return;
    }
    if (!deliver && (exportingMidi ? !canExportMidi : !canExport)) return;
    if (format === 'midi') {
      midiExported = '';
      if (await onAct({ kind: 'export_midi', path: target, overwrite })) midiExported = target;
    } else {
      const spec = settings();
      if(deliver) {
        if(!exportingStems || !openedReview || openedReview!==review || openedRevision!==revision)return;
        await onAct({kind:'deliver_goal',directory:target,review_id:openedReview,revision:openedRevision,spec:{...spec,include_master:true,stems:taps}});
        return;
      }
      if (exportingStems) void onAct({ kind: 'start_stems', directory: target, spec: { ...spec, stems: taps } });
      else void onAct({ kind: 'start_export', path: target, overwrite, spec });
    }
  }
</script>

<button type="button" class="icon-btn export-trigger" class:compact-icon={!exportJob?.running} disabled={!canExport && !exportJob && !review && !recovery}
  aria-label={exportJob?.running ? '正在导出' : '导出'}
  use:hint={{ title: exportJob?.running ? '正在导出工程' : '导出文件', detail: '导出 WAV、FLAC、标准 MIDI 或分轨' }}
  onclick={show}>
  <Icon name="export" size={14} />
  {#if exportJob?.running}<span>导出中</span>{/if}
</button>
<dialog bind:this={dialog} class="studio-dialog" aria-labelledby="export-title">
  <header class="section-heading"><h2 id="export-title">导出文件</h2><DialogClose/></header>
  <form class="export-form" onsubmit={event => { event.preventDefault(); void start(); }}>
    {#if openedReview}
      <div class="source-select seg-group" role="group" aria-label="导出来源">
        <button type="button" disabled={busy || choosing || exportJob?.running} aria-pressed={!preview} onclick={() => setSource(false)}>A 正式工程</button>
        <button type="button" disabled={busy || choosing || exportJob?.running} aria-pressed={preview} onclick={() => setSource(true)}>B 候选试听</button>
      </div>
      <div class="source-info" role="status" class:empty={expired || !content.notes && !content.audio}>
        {#if expired}
          候选或工程已变化，请重新打开导出窗口
        {:else}
          <strong>{preview ? t('候选试听') : t('正式工程')} · {content.notes} {t('音符')} · {content.audio} {t('音频片段')}</strong>
          {#if preview}
            <span>{exportingStems ? t('生成待审总混和分轨，不采纳改动。请另选新目录。') : t('生成独立试听文件，不采纳候选，不覆盖原文件')}</span>
          {:else if !content.notes && !content.audio}
            <span>工程没有音符或音频片段。要听见待审改动，请选择候选试听。</span>
          {:else}
            <span>仅导出已写入工程的内容，不含待审改动</span>
          {/if}
        {/if}
      </div>
    {/if}
    <div class="format-bar" role="group" aria-label="导出格式">
      <div class="seg-group">
        <button type="button" aria-pressed={format === 'wav'} disabled={busy || choosing || exportJob?.running}
          onclick={() => { format = 'wav'; overwrite = false; }}>
          <Icon name="audio" size={13} /> 立体声
        </button>
        <button type="button" aria-pressed={format === 'midi'} disabled={preview || busy || choosing || exportJob?.running || !canExportMidi}
          onclick={() => { format = 'midi'; overwrite = false; }}>
          <Icon name="midi" size={13} /> 标准 MIDI
        </button>
        <button type="button" aria-pressed={format === 'stems'} disabled={busy || choosing || exportJob?.running}
          onclick={() => { format = 'stems'; overwrite = false; }}>
          <Icon name="bus" size={13} /> 分轨
        </button>
      </div>
    </div>
    {#if exportingMidi}
      <div class="path-row">
        <label>MIDI 路径 <input bind:value={midiPath} spellcheck="false" placeholder="输入 .mid 完整路径" disabled={busy} required /></label>
        <button type="button" class="dir-icon-btn" aria-label="选择目录" disabled={busy || choosing}
          use:hint={{ title: '选择导出目录', detail: '打开系统目录选择器并自动填入 MIDI 文件路径' }}
          onclick={() => void chooseDirectory()}><Icon name="folder" size={14} /></button>
      </div>
    {:else if exportingStems}
      <div class="path-row">
        <label>分轨文件夹 <input value={path} oninput={event => changePath(event.currentTarget.value)} spellcheck="false" placeholder="输入新建文件夹的完整路径" disabled={busy || choosing || exportJob?.running} required /></label>
        <button type="button" class="dir-icon-btn" aria-label="选择目录" disabled={busy || choosing || exportJob?.running}
          use:hint={{ title: '选择导出目录', detail: '选择存放多轨分轨音频 的父文件夹' }}
          onclick={() => void chooseDirectory()}><Icon name="folder" size={14} /></button>
      </div>
    {:else}
      <div class="path-row">
        <label>{codec.toUpperCase()} 路径 <input value={path} oninput={event => changePath(event.currentTarget.value)} spellcheck="false" placeholder={`输入 .${codec} 完整路径`} disabled={exportJob?.running} required /></label>
        <button type="button" class="dir-icon-btn" aria-label="选择目录" disabled={busy || choosing || exportJob?.running}
          use:hint={{ title: '选择导出目录', detail: '打开系统目录选择器并自动填入音频文件路径' }}
          onclick={() => void chooseDirectory()}><Icon name="folder" size={14} /></button>
      </div>
    {/if}
    {#if path}
      <small class="output-name mono" title={path}>{path.split(/[\\/]/).filter(Boolean).at(-1)}</small>
    {/if}
    {#if !exportingMidi}
      <fieldset disabled={busy || choosing || exportJob?.running}>
        <legend>音频质量</legend>
        <div>
          <label>格式 <select value={codec} onchange={e => setCodec(e.currentTarget.value === 'flac' ? 'flac' : 'wav')}>
            <option value="wav">WAV · 未压缩</option><option value="flac">FLAC · 无损压缩</option>
          </select></label>
          <small>{codec === 'flac' ? '保留所选位深的 PCM 数据，体积随音乐内容变化。' : '需要保留浮点余量时选择 32 位浮点。'}</small>
        </div>
        <div>
          <label>采样率 <select bind:value={rate}>
            {#each [44100, 48000, 88200, 96000, 176400, 192000] as hz}
              <option value={hz}>{hz / 1000} kHz</option>
            {/each}
          </select></label>
          <label>位深 <select bind:value={depth}>
            <option value={16}>16 位</option><option value={24}>24 位</option>{#if codec === 'wav'}<option value={32}>32 位浮点</option>{/if}
          </select></label>
          {#if depth < 32}<label><input type="checkbox" bind:checked={dither} /> 抖动</label>{/if}
        </div>
        <div>
          <label><input type="checkbox" bind:checked={includeMaster} /> 总混经过主输出链</label>
          <label><input type="checkbox" bind:checked={selection} /> 自定范围</label>
        </div>
        {#if selection}
          <div class="range-row">
            <label>起始小节 <input type="number" min="1" max={finalBar} step="1" oninput={() => exactLoop = null} bind:value={firstBar} required /></label>
            <label>结束小节 <input type="number" min={Math.max(1, firstBar || 1)} max={finalBar} step="1" oninput={() => exactLoop = null} bind:value={lastBar} required /></label>
            {#if loopRange && loopRange.end > loopRange.start}
              <button type="button" onclick={applyLoopRange}>填入循环区间</button>
            {/if}
            <small class="range-hint mono" title={invalidRange ? undefined : `tick [${startTick}, ${endTick})`}>{#if invalidRange}范围无效{:else}{exactLoop ? '精确循环区间' : '按小节范围'} · {`第 ${firstBar}–${lastBar} 小节`}{/if}</small>
          </div>
        {/if}
        <div>
          <label>效果尾音 <select bind:value={tail}>
            <option value="none">截止到范围末端</option>
            <option value="auto">自动估算，最长 60 秒</option>
            <option value="fixed">定长</option>
          </select></label>
          {#if tail === 'fixed'}<label><input type="number" min="1" max="60000" bind:value={duration} required /> 毫秒</label>{/if}
        </div>
        {#if exportingStems}
          <div>
            {#each kinds as [key, title]}
              <label><input type="checkbox" value={key} bind:group={taps} /> {title}</label>
            {/each}
          </div>
          <p>同时导出总混。各分轨不经过主输出效果链，含共享处理时分轨相加可能与总混不同。</p>
        {/if}
      </fieldset>
    {/if}
    {#if preview && exportSolo}<p role="status">仅导出复刻声部。导出分轨前请退出独听。</p>{/if}
    {#if !preview && !exportingStems}<label class="check"><input type="checkbox" bind:checked={overwrite} disabled={exportJob?.running} /> 允许覆盖同名文件{exportingMidi ? '' : '与清单'}</label>{/if}
    {#if !preview && !exportingMidi && !exportJob?.running}
      <button type="button" disabled={busy || invalidRange || (exportingStems && !taps.length)} onclick={check}>检查正式工程依赖</button>
      {#if preflight && (preflight.review_id ? preflight.review_id===review && goalReview : checked===fingerprint)}
        <div role="status">
          {#if preflight.review_id}<p>本次候选交付预检 · 未采纳</p>{/if}
          <strong>{preflight.ready?'未发现阻断项':'请先处理导出依赖'}</strong>
          · {preflight.stem_count} 分轨 · {preflight.runtime_slots.length} 个插件槽需运行时确认
          {#if preflight.frozen_tracks.length}
            <p>{preflight.rebuild_frozen?'本次将重算冻结轨':'不含尾音（干声分轨需保留原素材）'} · {preflight.frozen_tracks.join(', ')}</p>
          {/if}
          {#each preflight.issues as item}
            <p>{item.history?'仅历史':item.blocking?'阻断':'本次未用'} · {item.unfreeze?'先解冻再操作':''} {remedies[item.action]} {item.pack??''} {item.name} {item.track==null?'':'#'+item.track}{item.slot==null?'':' / '+item.slot}</p>
          {/each}
        </div>
      {/if}
    {/if}
    {#if recovery && !exportJob?.running}
      {@const pending=recovery}
      {@const candidateQueue=!!pending.candidate_version}
      <section class="queue-panel" aria-label="中断的导出队列">
        <strong>中断的导出队列 · {candidateQueue?(pending.transcription_solo?'复刻独听':'候选试听'):'正式工程'} · r{pending.revision}</strong>
        {#if pending.error}<p role="alert">{pending.error}</p>
        {:else}
          <p>已登记 {pending.receipts.length} / {pending.entries.length} 项。继续前会复核工程、素材和已写入文件。</p>
          <details><summary>核对输出位置</summary>
            {#each pending.entries as entry,i}
              <p>{i+1} · {entry.path} · {entry.stems?'分轨':entry.spec.format?.toUpperCase()} · {entry.spec.start_tick}–{entry.spec.end_tick??'结尾'} tick</p>
            {/each}
          </details>
          {#if candidateQueue && !review}<p>请先恢复原来的待审候选。</p>{/if}
        {/if}
        <div class="queue-actions">
          <button type="button" class="primary" disabled={busy||choosing||!!pending.error||revision!==pending.revision||candidateQueue&&(!review||exportSolo!==pending.transcription_solo)}
            onclick={()=>{
              format='wav';
              setSource(candidateQueue);
              openedReview=review;
              openedRevision=revision;
              return onAct({kind:'resume_render_queue',id:pending.id,review_id:candidateQueue?review??undefined:undefined});
            }}>继续队列</button>
          <button type="button" disabled={busy} onclick={()=>onAct({kind:'discard_render_queue',id:pending.id})}>放弃队列并保留文件</button>
        </div>
      </section>
    {:else if !exportingMidi && !exportJob?.running}
      <details class="queue-panel">
        <summary>批量交付 · 已排 {queue.length} / 32</summary>
        <p>先选择输出位置、格式与范围，再逐项加入。命名可用 {'{name} {n} {range} {type}'}。</p>
        <label>命名模板<input bind:value={naming} maxlength="110"/></label>
        {#if exportingStems}
          <p>按所选分轨类型筛选，未勾选时包含全部适用轨。</p>
          <div class="queue-tracks">
            {#each (preview?candidate?.previewTracks??[]:projectTracks) as tr (tr.id)}
              <label><input type="checkbox" bind:group={trackList} value={tr.id}/>{tr.name||'#'+tr.id}</label>
            {/each}
          </div>
        {/if}
        {#if queue.length && queueSource!==sourceKey}<p role="alert">工程、试听版本或复刻独听已改变，请清空队列后重新选择。</p>{/if}
        <div class="queue-actions">
          <button type="button" disabled={busy||choosing||invalidRange||queue.length>=32||!path.trim()||!!queue.length&&queueSource!==sourceKey||(preview?expired:!canExport)||exportingStems&&!taps.length} onclick={addJob}>加入当前设置</button>
          <button type="button" disabled={!queue.length||busy} onclick={()=>queue=[]}>清空队列</button>
          <button type="button" class="primary" disabled={busy||choosing||!queue.length||queueSource!==sourceKey||(preview?expired:!canExport)} onclick={()=>void launchQueue()}>开始队列</button>
        </div>
        {#each queue as item,i}
          <div class="queue-entry"><span>{item.path} · {item.spec.sample_rate} Hz · {item.spec.stem_tracks?.length||'全部'} 轨</span>
            <button type="button" onclick={()=>queue.splice(i,1)}>移除</button></div>
        {/each}
      </details>
    {/if}
    {#if receipt && exportJob?.queue}
      <p role="status">队列已完成 {exportJob.queue.completed.length} / {exportJob.queue.total}
        {#if exportJob.queue.failed} · 停止于 {exportJob.queue.failed}{/if}</p>
      {#if exportJob.queue.completed.length}<details><summary>已写入文件</summary>
        {#each exportJob.queue.completed as output}<p>{output}</p>{/each}</details>{/if}
    {/if}
    {#if exportJob?.running}
      <label>导出进度 <progress value={exportJob.progress} max="1"></progress></label>
      {#if exportJob.queue}<button type="button" disabled={busy} onclick={()=>onAct({kind:'pause_render_queue'})}>暂停队列</button>{/if}
      <button type="button" disabled={busy} onclick={() => void onAct({kind: 'cancel_export'})}>取消导出</button>
    {:else}
      {#if pickerError || error}<p class="error-text" role="alert">{pickerError || error}</p>
      {:else if exportingMidi}
        {#if midiExported}<p class="success-text" role="status">已导出 {midiExported}</p>{/if}
      {:else if receipt && exportJob?.queue?.paused}<p role="status">队列已暂停，可继续未完成项</p>
      {:else if receipt && exportJob?.error}<p class="error-text" role="alert">{exportJob.error}</p>
      {:else if receipt && exportJob && exportJob.progress >= 1}
        <p class="success-text" role="status">{exportJob.bounce_clip ? `已并轨到静音新轨 · 片段 #${exportJob.bounce_clip}` : '已导出 ' + exportJob.path}</p>
        {#if exportJob.reused_files}<p>实际渲染 {exportJob.rendered_files} · 同批复用 {exportJob.reused_files}</p>{/if}
        {#if exportJob.manifest}<p>清单 {exportJob.manifest}</p>{/if}
        {#each exportJob.warnings ?? [] as warning}<p>{warning}</p>{/each}
      {/if}
      {#if !preview && format === 'wav' && codec === 'wav' && bounceTrack}
        <div>
          <button type="button" disabled={busy || !canExport || invalidRange || (tail === 'fixed' && (!Number.isInteger(duration) || duration < 1 || duration > 60000))}
            onclick={() => bounceTrack && void onAct({kind:'bounce_track',track:bounceTrack,spec:{
              format:'wav', bits:depth, sample_rate:rate, dither:depth < 32 && dither, include_master:false,
              tail_ms:tail === 'auto' ? 'auto' : tail === 'fixed' ? duration : 0,
              ...(selection && {start_tick:startTick,end_tick:endTick})
            }})}>将轨道 #{bounceTrack} 渲染为音频轨</button>
          <small>按当前范围和尾音生成静音新轨。含轨道效果与推子，不经过发送与主输出效果链，保留原轨。</small>
        </div>
      {/if}
      {#if !preview && exportingStems && openedReview && goalReview}
        <p>采纳后会保存正式工程并导出带主链的总混及分轨。若导出失败，已采纳的修订仍保留。</p>
        <button type="button" disabled={busy || choosing || invalidRange || !path.trim() || !taps.length || review!==openedReview || revision!==openedRevision}
          onclick={()=>void start(true)}>确认采纳当前 Goal 并交付</button>
      {/if}
      <button class="primary" type="submit" disabled={busy || choosing || (preview ? expired : !(exportingMidi ? canExportMidi : canExport)) || invalidRange || !path.trim() || (exportingStems && !taps.length)}>
        {preview ? t('导出候选试听') : exportingMidi ? t('导出正式 MIDI') : t('导出正式工程')}
      </button>
    {/if}
  </form>
</dialog>

<style>
  .queue-panel {border:1px solid var(--line);border-radius:6px;padding:8px 10px;min-width:0}
  .queue-panel summary {cursor:pointer}
  .queue-panel p {color:var(--subtle);font-size:12px;padding-block:5px}
  .queue-actions,.queue-entry {display:flex;align-items:center;gap:6px;margin-top:6px}
  .queue-entry span {flex:1;overflow-wrap:anywhere;font-size:12px}
  .queue-tracks {display:grid;grid-template-columns:repeat(auto-fit,minmax(116px,1fr));max-height:124px;overflow:auto}

  .export-trigger { display: inline-flex; align-items: center; justify-content: center; gap: 5px; }
  .source-select button { flex:1; min-height:30px; }
  .source-info { display:grid; gap:4px; font-size:12px; background:var(--canvas); padding:9px 12px; border-radius:5px; color:var(--subtle); }
  .source-info strong { font-size:13px; color:var(--ink); }
  .source-info.empty { color:var(--warning); }
  .export-form > .primary { justify-self:end; min-width:148px; min-height:32px; }
  .format-bar { display: flex; align-items: center; }
  .format-bar .seg-group { width: 100%; }
  .format-bar .seg-group > button { flex: 1 1 0; min-height: 28px; }
  .dir-icon-btn { display: inline-flex; align-items: center; justify-content: center; min-width: 30px; padding-inline: 7px; }
  .export-form { display: grid; gap: 10px; margin-top: 12px; }
  .export-form label { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; }
  .output-name { display: block; overflow-wrap: anywhere; color:var(--brand-text); }
  .path-row { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .path-row label { flex: 1; min-width: 240px; }
  .export-form input:not([type='checkbox']) { flex: 1; min-width: 180px; }
  .export-form fieldset { display: grid; gap: 10px; min-width: 0; margin: 0; padding: 12px; border: 1px solid var(--line); border-radius: 8px; }
  .export-form legend { padding-inline: 5px; color: var(--subtle); font-size: 12px; font-weight: 600; }
  .export-form fieldset > div { display: flex; align-items: center; flex-wrap: wrap; gap: 10px 14px; }
  .export-form fieldset input[type='number'] { width: 84px; min-width: 0; }
  .range-hint { color: var(--subtle); font-size: 11.5px; }
  .export-form button { justify-self: start; }
  .export-form p { margin: 0; overflow-wrap: anywhere; }
  .export-form fieldset p { color: var(--subtle); font-size: 12px; }
  progress { flex: 1; accent-color: var(--focus); }
</style>
