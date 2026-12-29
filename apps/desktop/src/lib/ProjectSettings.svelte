<script lang="ts">
  import DialogClose from './ui/DialogClose.svelte';
  import { settingsTabs } from './settingsTabs';
  import ProjectAssets from './ProjectAssets.svelte';
  import { tick } from 'svelte';
  import { barNumber, barStart, studio } from './studio';
  import type { Snapshot, StudioAction, TimingPoint } from './studio';

  type ProjectTab = 'timing' | 'history' | 'assets';
  const tabs: { id: ProjectTab; label: string }[] = [
    { id: 'timing', label: '节拍与曲式' },
    { id: 'history', label: '约束与历史' },
    { id: 'assets', label: '素材与缓存' },
  ];

  let seekTick=$state(0);
  let { assets, collection, packageCheck, probe, project, history, busy, cacheBusy, onAct, onMemory, error, hideTrigger = false }: {
    packageCheck:Snapshot['packageCheck']; probe:Snapshot['probe'];
    onMemory: () => void;
    collection: Snapshot['collection']; assets: Snapshot['assets']; project: Snapshot['project']; history: Snapshot['history'];
    busy: boolean; cacheBusy: boolean; onAct: (action: StudioAction) => Promise<boolean>; error: string;
    hideTrigger?: boolean;
  } = $props();
  let checked=$state(false);
  async function choosePackage(kind:'verify_package'|'restore_folder'){
    try{
      const directory=await studio.chooseStemsDirectory();
      if(directory){checked=false;checked=await onAct(kind==='restore_folder'?{kind,directory,preview:true}:{kind,directory});}
    } catch(e){assetStatus=String(e);}
  }
  let panel: HTMLDivElement;
  let dialog: HTMLDialogElement;
  let tab = $state<ProjectTab>('timing');
  let bpm = $state(120);
  let numerator = $state(4);
  let denominator = $state(4);
  type TimingDraft = TimingPoint & { key: number; bar: number | undefined };
  let points = $state<TimingDraft[]>([]);
  let pointKey = 0;
  let keySignature = $state('');
  let rules = $state<Snapshot['project']['creativeRules']>([]);
  const available = $derived(project.tracks.filter(t => !rules.some(r => r.track === t.id)));
  let sections = $state<Snapshot['project']['sections']>([]);
  let sectionId = -1;
  let restoreRevision = $state<number | null>(null);
  let cacheCleared = $state(false);
  let assetStatus = $state('');
  let includeSession = $state(false);
  let collected = $state(false);
  let collectDirectory = $state('');

  export function show(initialTab: ProjectTab = 'timing') {
    tab = initialTab;
    bpm = project.bpmTenths / 10;
    numerator = project.timeSigNum;
    denominator = project.timeSigDen;
    readPoints();
    keySignature = project.keySignature ?? '';
    rules = structuredClone($state.snapshot(project.creativeRules ?? []));
    sections = project.sections.map(section => ({ ...section }));
    sectionId = -1;
    restoreRevision = null;
    cacheCleared = false;
    assetStatus = collectDirectory = '';
    collected = includeSession = false;
    dialog.showModal();
  }

  function saveTiming() {
    return onAct({ kind: 'set_timing', bpmTenths: Math.round(bpm * 10), timeSigNum: numerator, timeSigDen: denominator });
  }

  function readPoints() {
    points = project.timingPoints.map(({ startBar, milliseconds, ...point }) => ({ ...point, key: pointKey++, bar: barNumber(point.tick, project) }));
  }

  function timingPointTick(point: TimingDraft) {
    const originalBar = barNumber(point.tick, project);
    return point.bar === undefined || point.bar === originalBar ? point.tick : barStart(point.bar, project);
  }

  function addTimingPoint() {
    const last = points.map(point => ({ ...point, tick: timingPointTick(point) })).sort((a, b) => a.tick - b.tick).at(-1)
      ?? { tick: 0, bpmTenths: project.bpmTenths, timeSigNum: project.timeSigNum, timeSigDen: project.timeSigDen, microsPerQuarter: project.microsPerQuarter };
    const bar = barNumber(last.tick, project) + 1;
    const position = barStart(bar, project);
    if (position < project.timelineEnd) points = [...points, { ...last, tick: position, key: pointKey++, bar }];
  }

  async function saveTimingPoints() {
    const changes = points.map(point => {
      const { key, bar, ...timing } = point;
      return { ...timing, tick: timingPointTick(point) };
    }).sort((a, b) => a.tick - b.tick);
    if (await onAct({ kind: 'set_timing_points', points: changes })) {
      await tick();
      readPoints();
    }
  }

  async function saveContext() {
    const saved = await onAct({
      kind: 'set_context',
      keySignature: keySignature.trim(),
      sections: sections.map(section => ({ ...section, id: Math.max(0, section.id), name: section.name.trim() })),
      memory: project.memory,
    });
    if (saved) {
      await tick();
      sections = project.sections.map(section => ({ ...section }));
    }
  }
</script>

{#if !hideTrigger}<button onclick={() => show()}>工程设置</button>{/if}
<dialog bind:this={dialog} class="studio-dialog project-settings" aria-labelledby="settings-title"
  onclick={event => { if (event.target === dialog) dialog.close(); }}>
  <header class="section-heading settings-header">
    <h2 id="settings-title">工程设置</h2>
    <DialogClose/>
  </header>

  <div class="settings-layout">
    <div class="settings-nav" use:settingsTabs role="tablist" aria-orientation="vertical" aria-label="工程设置分类">
      {#each tabs as item (item.id)}
        <button type="button" role="tab" id={`proj-tab-${item.id}`}
          aria-selected={tab === item.id} tabindex={tab === item.id ? 0 : -1} aria-controls={`proj-panel-${item.id}`}
          class:active={tab === item.id} onclick={() => { tab = item.id; panel.scrollTop = 0; }}>
          {item.label}
        </button>
      {/each}
    </div>

    <div class="settings-body" bind:this={panel}>
      {#if tab === 'timing'}
        <div id="proj-panel-timing" role="tabpanel" aria-labelledby="proj-tab-timing" class="settings-panel">
          <form class="card-block" onsubmit={event => { event.preventDefault(); void saveTiming(); }}>
            <h3>基础速度与拍号</h3>
            <div class="field-row">
              <label>速度（BPM） <input type="number" min="20" max="300" step="0.1" required bind:value={bpm} /></label>
              <label>每小节拍数 <input type="number" min="1" max="32" required bind:value={numerator} /></label>
              <label>拍值 <select bind:value={denominator}>{#each [1, 2, 4, 8, 16, 32, 64] as value}<option value={value}>{value}</option>{/each}</select></label>
            </div>
            <button disabled={busy} type="submit">保存速度与拍号</button>
          </form>

          <form class="card-block" onsubmit={event => { event.preventDefault(); void saveTimingPoints(); }}>
            <div class="section-heading">
              <h3>速度与拍号变点</h3>
              <button type="button" disabled={busy} onclick={addTimingPoint}>添加变点</button>
            </div>
            {#each points as point, index (point.key)}
              <div class="field-row timing-row" role="group" aria-label={`变点 ${index + 1}`}>
                <label>小节 <input type="number" min={barNumber(point.tick, project) === 1 ? 1 : 2}
                  max={barNumber(project.timelineEnd - 1, project)} required bind:value={point.bar} /></label>
                {#if point.bar === barNumber(point.tick, project) && point.tick !== barStart(point.bar, project)}
                  <span class="subtle-tag">小节内</span>
                {/if}
                <label>BPM <input type="number" min="20" max="300" step="0.1" required value={point.bpmTenths / 10}
                  oninput={event => { point.bpmTenths = Math.round(event.currentTarget.valueAsNumber * 10); point.microsPerQuarter = undefined; }} /></label>
                <label>拍数 <input type="number" min="1" max="32" required bind:value={point.timeSigNum} /></label>
                <label>拍值 <select bind:value={point.timeSigDen}>{#each [1, 2, 4, 8, 16, 32, 64] as value}<option value={value}>{value}</option>{/each}</select></label>
                <button type="button" disabled={busy} onclick={() => { points = points.filter(item => item.key !== point.key); }}>移除</button>
              </div>
            {:else}
              <p class="empty-hint">暂无变速或变拍点。</p>
            {/each}
            {#if points.length || project.timingPoints.length}<button disabled={busy} type="submit">保存变点</button>{/if}
          </form>

          <form class="card-block" onsubmit={(event) => { event.preventDefault(); void saveContext(); }}>
            <h3>调号与曲式段落</h3>
            <label class="inline-field">调号 <input bind:value={keySignature} maxlength="64" placeholder="例如 D 小调" /></label>
            <div class="section-heading">
              <span class="sub-label">曲式段落</span>
              <button type="button" onclick={() => { sections = [...sections, { id: sectionId--, name: '', startBar: 1, bars: 4 }]; }}>添加段落</button>
            </div>
            {#each sections as section (section.id)}
              <div class="section-row">
                <input aria-label="段落名称" bind:value={section.name} maxlength="64" placeholder="段落名称" required />
                <label>起始小节 <input type="number" min="1" bind:value={section.startBar} required /></label>
                <label>小节数 <input type="number" min="1" bind:value={section.bars} required /></label>
                <button type="button" onclick={() => { sections = sections.filter(item => item.id !== section.id); }}>移除</button>
              </div>
            {/each}
            <button disabled={busy} type="submit">保存调号与曲式</button>
          </form>
        </div>

      {:else if tab === 'history'}
        <div id="proj-panel-history" role="tabpanel" aria-labelledby="proj-tab-history" class="settings-panel">
          <button type="button" onclick={onMemory}>管理工程记忆（{project.memory.length}）</button>

          <form class="card-block" onsubmit={e => { e.preventDefault(); void onAct({ kind: 'set_creative_rules', rules }); }}>
            <h3>Agent 创作约束</h3>
            <p>仅限制候选。保留旋律允许调整力度，风格提示供创作和复核参考。</p>
            {#each rules as rule, i (rule.track)}
              <fieldset>
                <legend>{project.tracks.find(t => t.id === rule.track)?.name || '轨道 ' + rule.track}</legend>
                <label class="check"><input type="checkbox" bind:checked={rule.preserve_melody} /> 保留旋律音高与节奏</label>
                <label class="check"><input type="checkbox" bind:checked={rule.hold_mix} /> 固定推子、声像及混音自动化</label>
                <label class="check"><input type="checkbox" checked={!!rule.pitch} onchange={e => rule.pitch = e.currentTarget.checked ? [0,127] : null}/> 限制 MIDI 音域</label>
                {#if rule.pitch}
                  <label>最低音 <input type="number" required min="0" max={rule.pitch[1]} bind:value={rule.pitch[0]} /></label>
                  <label>最高音 <input type="number" required min={rule.pitch[0]} max="127" bind:value={rule.pitch[1]} /></label>
                {/if}
                <label>力度上限 <input type="number" min="1" max="127" placeholder="不限" value={rule.max_velocity ?? ''} oninput={e => rule.max_velocity = e.currentTarget.value ? e.currentTarget.valueAsNumber : null} /></label>
                <label class="stack-field">风格提示<input maxlength="160" bind:value={rule.style} placeholder="例如，鼓点稍靠后，避免过密" /></label>
                <button type="button" onclick={() => rules.splice(i, 1)}>移除这条约束</button>
              </fieldset>
            {/each}
            <select aria-label="添加轨道约束" disabled={!available.length || rules.length >= 64} onchange={e => {
              const track = Number(e.currentTarget.value);
              if (track) rules.push({track, preserve_melody:false, hold_mix:false, pitch:null, max_velocity:null, style:''});
              e.currentTarget.value = '';
            }}>
              <option value="">添加轨道约束…</option>
              {#each available as t}<option value={t.id}>{t.name || '轨道 ' + t.id}</option>{/each}
            </select>
            <button disabled={busy} type="submit">保存创作约束</button>
          </form>
          <div class="card-block">
            <h3>保存与修订历史</h3>
            <label class="check">
              <input type="checkbox" checked={project.autosave} disabled={busy}
                onchange={async (event) => {
                  const input=event.currentTarget;
                  const enabled=input.checked;
                  if (!await onAct({kind:'set_autosave',enabled})) input.checked=!enabled;
                }} />
              自动保存工程修订
            </label>
            {#if history?.undo.length || history?.redo.length}
              <form class="history-form" onsubmit={async (event) => {
                event.preventDefault();
                if (restoreRevision !== null && await onAct({ kind: 'restore_revision', revision: restoreRevision })) {
                  dialog.close();
                }
              }}>
                <label class="inline-field">恢复修订
                  <select bind:value={restoreRevision} disabled={busy}>
                    <option value={null}>当前修订 {history.revision}</option>
                    {#each history.undo as entry (entry.revision)}
                      <option value={entry.revision}>{entry.revision} · 撤销{entry.label}</option>
                    {/each}
                    {#each history.redo as entry (entry.revision)}
                      <option value={entry.revision}>{entry.revision} · 重做{entry.label}</option>
                    {/each}
                  </select>
                </label>
                <button type="submit" disabled={busy || restoreRevision === null}>恢复所选修订</button>
              </form>
            {:else}
              <p class="empty-hint">当前修订为 {project.revision}，暂无可恢复的历史快照。</p>
            {/if}
          </div>
        </div>

      {:else}
        <div id="proj-panel-assets" role="tabpanel" aria-labelledby="proj-tab-assets" class="settings-panel">
          <div class="card-block">
            <h3>工程素材检查</h3>
            <div class="row-actions">
              <ProjectAssets {assets} {onAct} busy={busy || cacheBusy} {error} />
              <button type="button" disabled={busy || cacheBusy} onclick={async () => {
                assetStatus = '';
                if (await onAct({ kind: 'clean_project_assets' })) assetStatus = '已清理未引用的工程音频';
              }}>清理未引用的音频</button>
            </div>
            {#if assetStatus}<p class="status-note" role="status">{assetStatus}</p>{/if}
          </div>

          <form class="card-block" onsubmit={async event => {
            event.preventDefault();
            assetStatus = '';
            collected = false;
            collected = await onAct({ kind: 'collect_project', directory: collectDirectory.trim(), include_session: includeSession });
          }}>
            <h3>归集工程副本</h3>
            <div class="field-row">
              <label class="grow">归集目录 <input required bind:value={collectDirectory} placeholder="选择或输入目标目录" /></label>
              <button type="button" disabled={busy || cacheBusy} onclick={async () => {
                try {
                  const parent = await studio.chooseStemsDirectory();
                  if (parent) collectDirectory = `${parent.replace(/[\\/]+$/, '')}\\工程归集`;
                } catch (cause) { assetStatus = String(cause); }
              }}>选择上级目录</button>
            </div>
            <label><input type="checkbox" bind:checked={includeSession} /> 包含 Agent 会话和候选记录（可能含私人对话）</label>
            <button type="submit" disabled={busy || cacheBusy || !collectDirectory.trim()}>归集并保存副本</button>
            {#if collected && collection}
              <p role="status">{collection.complete ? '工程素材归集完成' : '副本缺少素材，请修复后重新归集'} · 已校验 {collection.copied} 项 · {collection.session_included ? '含会话' : '不含会话'}</p>
              <p>外部插件槽 {collection.plugins?.length??0} · 音色包 {collection.resource_packs?.join(', ')||'—'}</p>
              {#each collection.plugins??[] as p}<small>#{p.track} / {p.slot} · {p.name}</small>{/each}
              {#each collection.skipped as item}
                <p>{{missing:'缺失',mismatch:'内容不匹配',unreadable:'无法读取'}[item.status]} · {item.path}</p>
              {/each}
            {/if}
          </form>

          <div class="card-block">
            <h3>跨机交付与恢复</h3>
            <div class="row-actions">
              <button disabled={busy || cacheBusy} onclick={()=>choosePackage('verify_package')}>核验归集或分轨目录</button>
              <button disabled={busy || cacheBusy} onclick={()=>choosePackage('restore_folder')}>预演备份恢复</button>
              <button disabled={busy || cacheBusy} onclick={()=>onAct({kind:'retry_capture'})}>重试采集恢复</button>
            </div>
            <small>只恢复原名和摘要一致的素材。核验文件完整性不代表本机已有插件或音色包。</small>
            {#if checked && packageCheck}
              <p>{packageCheck.directory}</p>
              {#if packageCheck.preview && packageCheck.directory}
                {@const directory=packageCheck.directory}
                <p role="status">可恢复 {packageCheck.planned?.length ?? 0} · 未写入工程</p>
                <button disabled={busy || cacheBusy || !packageCheck.planned?.length} onclick={()=>onAct({kind:'restore_folder',directory})}>重新核对并恢复</button>
              {:else}
              <p role="status">{packageCheck.complete?'核验通过':'仍有缺件或不一致'} · {packageCheck.checked ?? packageCheck.restored?.length ?? 0}</p>
              {/if}
              {#if packageCheck.reopen}
                <p>复读通过 · {packageCheck.reopen.tracks} 轨 · {packageCheck.reopen.threads} 个对话 · {packageCheck.reopen.undo} 条撤销</p>
              {/if}
              {#if packageCheck.preview_review_id}<p>待审试听分轨，尚未采纳</p>{/if}
              {#each packageCheck.warnings ?? [] as warning}<p>{warning}</p>{/each}
              {#each packageCheck.matched_by_content??[] as item}<p>内容匹配 · {item.file}</p>{/each}
              {#each packageCheck.issues??[] as issue}<p>{issue.path} · {issue.status}</p>{/each}
              {#each packageCheck.unresolved??[] as issue}
                <p>{issue.asset} · {issue.reason}</p>
                {#each issue.alternatives??[] as group}<p>{group.folder} · {group.entries.join(' / ')}</p>{/each}
              {/each}
              {#if packageCheck.rights_check_required}<p>外发前请核对采样和录音的分发许可。</p>{/if}
              {#if packageCheck.requires_plugin_authorization}<p>外部插件需在本机逐槽确认。</p>{/if}
              {#each packageCheck.instruments??[] as item}
                {#if item.status && item.status!=='available'}<p>{item.id} · {item.version??'—'} · {item.status==='version_unverified'?'采样可加载，版本未核实':item.status==='version_changed'?'音色版本不一致':item.status==='content_changed'?'采样内容不一致':item.status==='unreadable'?'无法校验音色目录':'本机缺少音色或采样'}</p>{/if}
                {#if item.substitutes?.length}<p>可在音色浏览器同谱试听替代音色 · {item.substitutes.join(' / ')}</p>{/if}
              {/each}
              {#each packageCheck.plugins??[] as item}<p>VST3 #{item.track} / {item.slot} · {item.name} · {item.catalog_match?item.catalog_version:'本机扫描记录未匹配'}</p>{/each}
              {#if packageCheck.resource_packs?.length}<p>音色包 {packageCheck.resource_packs.join(', ')}</p>{/if}
            {/if}
            <h3>隔离播放诊断</h3>
            <small>独立进程以虚拟声卡运行工程开头两秒，检查回调耗时和插件延迟。不会接管当前播放。</small>
            {#if probe?.state==='running'}
              {#if probe.audible}
                <label>定位 (tick)<input type="number" min="0" max={project.end-1} bind:value={seekTick}/></label>
                <button disabled={busy || !Number.isInteger(seekTick) || seekTick<0 || seekTick>=project.end}
                  onclick={()=>onAct({kind:'seek_probe',tick:seekTick})}>定位隔离播放头</button>
              {/if}
              <button onclick={()=>onAct({kind:'cancel_probe'})}>{probe.audible?'停止隔离试听':'取消诊断'}</button>
            {:else}
              <button disabled={busy || cacheBusy || !project.end} onclick={()=>onAct({kind:'probe_playback',start:0})}>运行播放诊断</button>
              <button disabled={busy || cacheBusy || !project.end} onclick={()=>onAct({kind:'probe_playback',start:0,audible:true,bridge:true})}>隔离走带试听</button>
            {/if}
            {#if probe?.state==='ready' && probe.audible}<p role="status">隔离试听已结束</p>
            {:else if probe?.state==='ready' || probe?.state==='degraded'}<p role="status">#{probe.revision} · 最慢 {probe.max_callback_us} μs · 超时 {probe.overruns} · 延迟变化 {probe.changes?.length}</p>
            {#if probe.silent}<small>该窗口没有检测到输出</small>{/if}
              {#if probe.fallback?.length}<small>部分音色不可用，已使用替代音色</small>{/if}
            {:else if probe?.error}<p role="alert">{probe.error}</p>{/if}
            {#if probe?.isolation}
              {#each probe.isolations?.length ? probe.isolations : [probe.isolation] as slot,i}
              <p>#{i+1} · 插件申报 {slot.slot_latency} 帧 · 含桥接 {slot.total_latency} 帧
                {#if slot.sample_rate}（{(1000*slot.total_latency/slot.sample_rate).toFixed(2)} ms）{/if}
                {#if slot.note_to_wet_frames!=null}
                  · 首个 MIDI 起音到首个湿声 {slot.note_to_wet_frames} 帧
                  {#if slot.sample_rate}（{(1000*slot.note_to_wet_frames/slot.sample_rate).toFixed(2)} ms）{/if}
                {/if}
                · 不含声卡往返</p>
              {#if slot.status!=='active'}
                <p role="alert">{slot.instrument?'隔离乐器可能静音':'效果回退到干声'} · {slot.status}</p>
              {/if}
              {/each}
              {#if probe.last_failure}<p>上次故障 {probe.last_failure.status} · 之前回退 {probe.prior_dry_frames} 帧</p>{/if}
              <p>插件最慢 {probe.isolation.max_process_us} μs · 调度超时 {probe.isolation.pacing_misses} · 重启 {probe.restarts??0}</p>
              <p>处理块 {probe.isolation.processed} · 累计干声回退 {probe.isolation.dry_frames} 帧 · 本轮 {Math.max(0,probe.isolation.dry_frames-(probe.prior_dry_frames??0))} 帧 · 槽延迟变化 {probe.isolation.latency_changes} · 队列满 {probe.isolation.queue_full}</p>
            {/if}
          </div>
          <div class="card-block">
            <h3>音频缓存维护</h3>
            <div class="row-actions">
              <button type="button" disabled={busy || cacheBusy} onclick={async () => {
                cacheCleared = false;
                cacheCleared = await onAct({ kind: 'clean_stretch_cache' });
              }}>清理音频拉伸缓存</button>
              {#if cacheCleared}<span class="status-note" role="status">已清理音频拉伸缓存</span>{/if}
            </div>
          </div>
        </div>
      {/if}
      {#if error}<p class="error-text" role="alert">{error}</p>{/if}
    </div>
  </div>
</dialog>

<style>
  fieldset { display: grid; min-width: 0; gap: 7px; border-radius: 6px; border: 1px solid var(--line); }
  fieldset input[type=number] { width: 85px; }
  .project-settings { width: min(740px, calc(100vw - 40px)); padding: 0; overflow: hidden; }
  .settings-header { padding: 14px 18px; border-bottom: 1px solid var(--line-soft); }
  .settings-layout { display: grid; grid-template-columns: 148px minmax(0, 1fr); min-height: 360px; max-height: calc(100dvh - 120px); }
  .settings-body { padding: 14px 18px; overflow-y: auto; display: grid; align-content: start; gap: 12px; }
  .settings-panel { display: grid; gap: 12px; }
  .card-block { display: grid; gap: 9px; padding: 12px; border: 1px solid var(--line-soft); border-radius: 8px; background: var(--canvas); }
  .card-block > button { justify-self: start; }
  h3 { margin: 0; font-size: 12.5px; font-weight: 650; color: var(--ink); }
  .sub-label, .empty-hint, .subtle-tag { font-size: 12px; color: var(--subtle); margin: 0; }
  .field-row, .section-row, .row-actions { display: flex; align-items: center; flex-wrap: wrap; gap: 8px 10px; }
  .field-row label, .section-row label, .inline-field { display: flex; align-items: center; gap: 6px; font-size: 12.5px; color: var(--subtle); }
  .inline-field input, .inline-field select, .grow { flex: 1; min-width: 160px; }
  .grow input { flex: 1; min-width: 140px; }
  .stack-field { display: grid; gap: 6px; font-size: 12px; color: var(--subtle); }
  .timing-row + .timing-row, .section-row + .section-row { border-top: 1px solid var(--line-soft); padding-top: 8px; }
  .history-form { display: grid; gap: 8px; }
  .history-form > button { justify-self: start; }
  .check { display: inline-flex; align-items: center; gap: 7px; font-size: 12.5px; cursor: pointer; }
  .status-note { margin: 0; font-size: 12px; color: var(--success); }
  input[type='number'] { width: 70px; }
  @media (max-width: 600px) {
    .settings-layout { grid-template-columns: 1fr; }
    .settings-nav { flex-direction: row; border-right: 0; border-bottom: 1px solid var(--line-soft); overflow-x: auto; }
  }
</style>
