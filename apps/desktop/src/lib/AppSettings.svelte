<script lang="ts">
  import DialogClose from './ui/DialogClose.svelte';
  import { settingsTabs } from './settingsTabs';
  import { invoke } from '@tauri-apps/api/core';
  import { chord, commandIds, commands, defaults, reserved, toolbarIds, type ToolbarId, type CommandId } from './shortcuts';
  import { DEFAULT_PREFERENCES } from './preferences';
  import type { AppPreferences, DefaultView, DensityPreference, MotionPreference, ThemePreference } from './preferences';
  import { studio } from './studio';
  import type { AppInfo, Snapshot } from './studio';
  import ResourceDownloads from './ResourceDownloads.svelte';
  import BrandMark from './ui/BrandMark.svelte';

  export type SettingsTab = 'general' | 'workspace' | 'appearance' | 'agent' | 'shortcuts' | 'memory' | 'resources' | 'about';

  let { snapshot, onModels, onInstalled, preferences, onChange, onOpenDataDir, children, memory, limits, onLimits, busy }: {
    onModels: () => void;
    snapshot?: Snapshot | null;
    onInstalled: (retry: boolean) => Promise<void>;
    memory: import('svelte').Snippet;
    children: import('svelte').Snippet;
    preferences: AppPreferences;
    limits?: Snapshot['groupLimits'];
    onLimits: (limits: Snapshot['groupLimits']) => Promise<boolean>;
    busy: boolean;
    onChange: (next: AppPreferences) => void;
    onOpenDataDir: () => Promise<void>;
  } = $props();

  let limitError = $state(false);
  async function setLimits(next: Snapshot['groupLimits']) {
    limitError = !(await onLimits(next));
  }
  let dialog: HTMLDialogElement;
  let tab = $state<SettingsTab>('general');
  let info = $state<AppInfo | null>(null);
  let openingDir = $state(false);
  let dirError = $state('');

  const tabs: { id: SettingsTab; label: string }[] = [
    { id: 'general', label: '通用' },
    { id: 'workspace', label: '工作区' },
    { id: 'appearance', label: '外观' },
    { id: 'agent', label: 'Agent' },
    { id: 'shortcuts', label: '快捷键' },
    { id: 'memory', label: '记忆' },
    { id: 'resources', label: '资源下载' },
    { id: 'about', label: '关于' },
  ];

  const phraseLengths = [4, 8, 16] as const;
  const hintDelays = [200, 520, 900] as const;
  const mixerWidths = [
    { value: 'compact', label: '紧凑' },
    { value: 'normal', label: '标准' },
    { value: 'expanded', label: '扩展' },
  ] as const;

  const viewOptions: { value: DefaultView; label: string }[] = [
    { value: 'agent', label: 'Agent 对话' },
    { value: 'editor', label: '编辑器' },
    { value: 'mixer', label: '调音台' },
  ];

  const themeOptions: { value: ThemePreference; label: string; hint: string }[] = [
    { value: 'dark', label: '深色', hint: '低眩光暗色工作室外观，适合长时间编曲与混音' },
    { value: 'light', label: '浅色', hint: '明亮通透浅色工作区，适合日间编曲与谱面查看' },
    { value: 'system', label: '跟随系统', hint: '随 Windows 主题设置，自动切换深色或浅色外观' },
  ];

  const motionOptions: { value: MotionPreference; label: string; hint: string }[] = [
    { value: 'system', label: '跟随系统', hint: '随 Windows「动画效果」设置自动切换' },
    { value: 'full', label: '正常', hint: '启用轻量响应过渡与进行中状态指示' },
    { value: 'reduced', label: '减少动效', hint: '关闭界面动画与过渡，改为瞬时切换' },
  ];

  const densityOptions: { value: DensityPreference; label: string; hint: string }[] = [
    { value: 'comfortable', label: '舒适', hint: '默认字号与控件高度' },
    { value: 'compact', label: '紧凑', hint: '缩小字号与按钮高度，适合高信息密度编曲' },
  ];

  let keyError = $state('');
  let panel: HTMLDivElement;
  function capture(event: KeyboardEvent, id: CommandId) {
    if (event.key === 'Tab' || event.key === 'Escape') return;
    event.stopPropagation();
    event.preventDefault();
    if (event.isComposing || event.repeat || ['Control','Alt','Meta','Shift'].includes(event.key)) return;
    const clear = event.key === 'Backspace' || event.key === 'Delete';
    const next = clear ? '' : chord(event);
    const other = commandIds.find(item => item !== id && next && preferences.shortcuts[item] === next);
    if (!clear && (!next || reserved(next))) { keyError = '此按键不可用，请换一个组合键。'; return; }
    if (other) { keyError = next + ' · ' + '已用于' + ' ' + commands[other][0]; return; }
    keyError = '';
    update({ shortcuts: { ...preferences.shortcuts, [id]: next } });
  }

  function selectTab(next: SettingsTab) {
    tab = next;
    keyError = dirError = '';
    panel.scrollTop = 0;
  }
  const isDefault = $derived(
    (!limits || limits.batch === 24 && limits.candidate === 128)
    && commandIds.every(id => preferences.shortcuts[id] === defaults[id])
    && (Object.keys(DEFAULT_PREFERENCES) as (keyof AppPreferences)[])
      .every(key => key === 'toolbar' ? !preferences.toolbar.length : key === 'shortcuts' || preferences[key] === DEFAULT_PREFERENCES[key])
  );

  function displayPath(path: string) {
    if (path.startsWith('\\\\?\\UNC\\')) return `\\\\${path.slice(8)}`;
    return path.startsWith('\\\\?\\') ? path.slice(4) : path;
  }

  function update(patch: Partial<AppPreferences>) {
    onChange({ ...preferences, ...patch });
  }

  function moveTool(index: number, delta: number) {
    const toolbar = [...preferences.toolbar];
    toolbar.splice(index + delta, 0, toolbar.splice(index, 1)[0]);
    update({toolbar});
  }

  export function show(initialTab: SettingsTab = 'general') {
    selectTab(initialTab);
    dirError = '';
    if (!dialog.open) dialog.showModal();
    if (!info) {
      void studio.appInfo().then(result => { info = result; }).catch(() => {});
    }
  }

  async function openReference(page: 'source' | 'licenses' | 'releases') {
    dirError = '';
    try { await invoke('studio_open_reference', { page }); } catch (cause) { dirError = String(cause); }
  }

  async function openDirectory() {
    openingDir = true;
    dirError = '';
    try {
      await onOpenDataDir();
    } catch (cause) {
      dirError = String(cause);
    } finally {
      openingDir = false;
    }
  }
</script>

<dialog bind:this={dialog} class="studio-dialog app-settings" aria-labelledby="app-settings-title"
  onclose={() => { tab = 'general'; }}
  onclick={event => { if (event.target === dialog) dialog.close(); }}>
  <header class="section-heading settings-header">
    <h2 id="app-settings-title">设置</h2>
    <DialogClose/>
  </header>

  <div class="settings-layout">
    <div class="settings-nav" use:settingsTabs role="tablist" aria-orientation="vertical" aria-label="设置分类">
      {#each tabs as item (item.id)}
        <button type="button" role="tab" id={`settings-tab-${item.id}`}
          aria-selected={tab === item.id} tabindex={tab === item.id ? 0 : -1} aria-controls={`settings-panel-${item.id}`}
          class:active={tab === item.id} onclick={() => selectTab(item.id)}>
          {item.label}
        </button>
      {/each}
    </div>

    <div class="settings-body" bind:this={panel}>
      <ResourceDownloads directory={info ? displayPath(info.dataDirectory) : ''} visible={tab === 'resources'} {snapshot} {onInstalled} />
      {#if tab === 'general'}
        <div id="settings-panel-general" role="tabpanel" aria-labelledby="settings-tab-general" class="settings-panel">
          <h3>通用</h3>
          <div class="field-group">
            <label class="field-row">
              <strong>界面语言</strong>
              <select value={preferences.language} onchange={e => update({language: e.currentTarget.value === 'en' ? 'en' : 'zh-CN'})}>
                <option value="zh-CN">简体中文</option><option value="en">English</option>
              </select>
            </label>
          </div>
          <div class="field-group">
            <div class="field-row">
              <span class="field-label"><strong>音频输入与输出</strong><small>设备、通道、采样率、缓冲与实际延迟</small></span>
              {@render children()}
            </div>
          </div>
          <div class="field-group">
            <label class="field-row" for="pref-default-view">
              <span class="field-label">
                <strong>启动默认工作区</strong>
                <small>下次启动 BarStride Studio 时默认打开的视图</small>
              </span>
              <select id="pref-default-view" value={preferences.defaultView}
                onchange={event => update({ defaultView: event.currentTarget.value as DefaultView })}>
                {#each viewOptions as option (option.value)}
                  <option value={option.value}>{option.label}</option>
                {/each}
              </select>
            </label>
          </div>

          {#if limits}
            <div class="field-group">
              {#each ['batch', 'candidate'] as key}
                {@const single = key === 'batch'}
                <label class="field-row">
                  <span class="field-label">
                    <strong>{single ? '单批操作上限' : '单候选累计上限'}</strong>
                    <small>{single ? '单次候选可包含的改动组数。组数越少，越容易定位问题。' : '同一方案可累计的组数，含停用组。复杂编曲可调高，审查耗时也会增加。'}</small>
                  </span>
                  <select id={single ? 'batch-limit-select' : 'candidate-limit-select'} disabled={busy} value={single ? limits.batch : limits.candidate}
                    onchange={e => limits && setLimits({ ...limits, [key]: Number(e.currentTarget.value) })}>
                    {#each single ? [24,32,40,48] : [128,152,176,200] as n}
                      <option value={n}>{n} 组</option>
                    {/each}
                  </select>
                </label>
              {/each}
              {#if limitError}<small role="alert">上限未保存，请结束当前任务后重试。</small>{/if}
            </div>
          {/if}
          <div class="field-group">
            <label class="field-row" for="pref-octave">
              <span class="field-label">
                <strong>键盘试奏默认八度</strong>
                <small>电脑键盘弹奏 MIDI 时的起始八度（编辑器内仍可用 [ / ] 实时调整）</small>
              </span>
              <select id="pref-octave" value={String(preferences.keyboardOctave)}
                onchange={event => update({ keyboardOctave: Number(event.currentTarget.value) })}>
                {#each [0, 1, 2, 3, 4, 5, 6] as octave}
                  <option value={String(octave)}>C{octave}</option>
                {/each}
              </select>
            </label>
            <label class="field-row" for="pref-velocity">
              <span class="field-label">
                <strong>键盘试奏默认力度</strong>
                <small>电脑键盘发声的默认 MIDI 力度（1–127）</small>
              </span>
              <span class="range-pair">
                <input id="pref-velocity" type="range" min="1" max="127" step="1" value={preferences.keyboardVelocity}
                  oninput={event => update({ keyboardVelocity: event.currentTarget.valueAsNumber })} />
                <output class="mono">{preferences.keyboardVelocity}</output>
              </span>
            </label>
          </div>

          <div class="field-group">
            <div class="field-row">
              <span class="field-label">
                <strong>本地数据目录</strong>
                <small class="mono path-line" title={info ? displayPath(info.dataDirectory) : undefined}>
                  {info ? displayPath(info.dataDirectory) : '存放工程、会话与本地缓存'}
                </small>
              </span>
              <button type="button" disabled={openingDir} onclick={() => void openDirectory()}>打开目录</button>
            </div>
            {#if dirError}<p class="error-text" role="alert">{dirError}</p>{/if}
          </div>

          <div class="panel-footer">
            <button type="button" class="plain" disabled={isDefault || busy} onclick={() => { onChange({ ...DEFAULT_PREFERENCES }); if (limits) void setLimits({ batch:24, candidate:128 }); }}>恢复默认设置</button>
          </div>
        </div>
      {:else if tab === 'workspace'}
        <div id="settings-panel-workspace" role="tabpanel" aria-labelledby="settings-tab-workspace" class="settings-panel">
          <h3>停靠与常用操作</h3>
          <div class="field-group workspace-options">
            <div class="field-row">
              <span class="field-label"><strong id="dock-side-label">工作区侧栏</strong><small>轨道检查、工程信息和停靠对话共用此位置</small></span>
              <div class="seg-group" role="group" aria-labelledby="dock-side-label">
                <button type="button" aria-pressed={preferences.dockSide==='left'} onclick={()=>update({dockSide:'left'})}>靠左</button>
                <button type="button" aria-pressed={preferences.dockSide==='right'} onclick={()=>update({dockSide:'right'})}>靠右</button>
              </div>
            </div>
            <label class="field-row">
              <span class="field-label"><strong>常用工具栏</strong><small>添加后显示在走带下方，在快捷键页设置对应按键</small></span>
              <select value="" disabled={toolbarIds.length===preferences.toolbar.length} onchange={e=>{
                const id=e.currentTarget.value as ToolbarId;
                if(id) update({toolbar:[...preferences.toolbar,id]});
                e.currentTarget.value='';
              }}>
                <option value="">添加操作…</option>
                {#each toolbarIds.filter(id=>!preferences.toolbar.includes(id)) as id}<option value={id}>{commands[id][0]}</option>{/each}
              </select>
            </label>
            {#each preferences.toolbar as id,i (id)}
              {@const label = commands[id][0]}
              <div class="field-row tool-row">
                <span>{i+1} · {label}</span>
                <button class="plain" aria-label={'上移 '+label} disabled={i===0} onclick={()=>moveTool(i,-1)}>↑</button>
                <button class="plain" aria-label={'下移 '+label} disabled={i===preferences.toolbar.length-1} onclick={()=>moveTool(i,1)}>↓</button>
                <button class="plain" aria-label={'移除 '+label} onclick={()=>update({toolbar:preferences.toolbar.filter(tool=>tool!==id)})}>移除</button>
              </div>
            {/each}
          </div>
          <h3>编曲与混音</h3>
          <div class="field-group workspace-options">
            <div class="field-row">
              <span class="field-label"><strong id="phrase-bars-label">卷帘乐句长度</strong><small>单击编排片段或段落时，在卷帘中显示多少小节</small></span>
              <div class="seg-group" role="group" aria-labelledby="phrase-bars-label">
                {#each phraseLengths as bars}
                  <button type="button" aria-pressed={preferences.phraseBars === bars} onclick={() => update({phraseBars: bars})}>{bars} 小节</button>
                {/each}
              </div>
            </div>
            <label class="field-row">
              <span class="field-label"><strong>编辑音符时试听</strong><small>画音符或改变音高时发声，关闭后仍可点击琴键试奏</small></span>
              <input type="checkbox" role="switch" checked={preferences.previewEdits} onchange={e => update({previewEdits: e.currentTarget.checked})}/>
            </label>
            <label class="field-row">
              <span class="field-label"><strong>播放跟随</strong><small>编排和卷帘随播放头翻页，手动横滚时暂停跟随</small></span>
              <input type="checkbox" role="switch" checked={preferences.followPlayback} onchange={e => update({followPlayback: e.currentTarget.checked})}/>
            </label>
            <div class="field-row">
              <span class="field-label"><strong id="mixer-density-label">调音台通道宽度</strong><small>在调音台切换宽度时也会记住选择</small></span>
              <div class="seg-group" role="group" aria-labelledby="mixer-density-label">
                {#each mixerWidths as option}
                  <button type="button" aria-pressed={preferences.mixerDensity === option.value} onclick={() => update({mixerDensity: option.value})}>{option.label}</button>
                {/each}
              </div>
            </div>
          </div>
          <h3>操作提示</h3>
          <div class="field-group">
            <div class="field-row">
              <span class="field-label"><strong id="hint-delay-label">悬停提示延时</strong><small>仅调整浮窗出现时间，状态栏仍会即时显示说明</small></span>
              <div class="seg-group" role="group" aria-labelledby="hint-delay-label">
                {#each hintDelays as delay}
                  <button type="button" aria-pressed={preferences.hintDelay === delay} onclick={() => update({hintDelay: delay})}>{delay} ms</button>
                {/each}
              </div>
            </div>
          </div>
        </div>
      {:else if tab === 'agent'}
        <div id="settings-panel-agent" class="settings-panel" role="tabpanel" aria-labelledby="settings-tab-agent">
          <h3>Agent</h3>
          <div class="field-group">
            <label class="field-row">
              <span class="field-label"><strong>异步提问</strong><small>等待你回答时，Agent 可继续处理不依赖答案的工作。关闭后会暂停等待。</small></span>
              <input type="checkbox" role="switch" checked={preferences.asyncQuestions} onchange={e => update({asyncQuestions: e.currentTarget.checked})} />
            </label>
            <label class="field-row">
              <span class="field-label"><strong>系统通知</strong><small>提问、任务完成或候选待审时发送 Windows 通知，不显示对话内容。</small></span>
              <input type="checkbox" role="switch" checked={preferences.notifications} onchange={e => update({notifications: e.currentTarget.checked})} />
            </label>
            <label class="field-row">
              <span class="field-label"><strong>跟随 Agent</strong><small>在卷帘中逐步显示制作改动。手动编辑时暂停定位。</small></span>
              <input type="checkbox" role="switch" checked={preferences.followAgent} onchange={e => update({followAgent: e.currentTarget.checked})} />
            </label>
            <label class="field-row">
              <span class="field-label"><strong>预测输入</strong><small>由当前模型根据对话和可用的工程记忆建议下一条指令。仅在采纳后填入，不自动发送。</small></span>
              <input type="checkbox" role="switch" checked={preferences.predictInput} onchange={e => update({predictInput: e.currentTarget.checked})} />
            </label>
            <label class="field-row">
              <span class="field-label"><strong>新对话展示推荐需求候选</strong><small>在空白制作对话首屏显示起稿、变奏、混音诊断等快捷起手卡片。</small></span>
              <input type="checkbox" role="switch" checked={preferences.showStarterPrompts} onchange={e => update({showStarterPrompts: e.currentTarget.checked})} />
            </label>
          </div>
          <button class="plain" onclick={() => {dialog.close(); onModels()}}>模型与连接设置</button>
        </div>
      {:else if tab === 'shortcuts'}
        <div id="settings-panel-shortcuts" role="tabpanel" aria-labelledby="settings-tab-shortcuts" class="settings-panel">
          <h3>快捷键</h3>
          <div class="keys-header">
            <small>点击输入框后按组合键。按退格键或 Delete 清空，留空即停用。</small>
            {#if keyError}<small role="alert">{keyError}</small>{/if}
            <button class="plain" onclick={() => { keyError = ''; update({ shortcuts: { ...defaults } }); }}>恢复默认快捷键</button>
          </div>
          <div class="field-group">
            {#each commandIds as id}
              <label class="field-row">
                <span>{commands[id][0]}</span>
                <input class="key-input mono" readonly placeholder="未设置" value={preferences.shortcuts[id]}
                  onkeydown={e => capture(e,id)} onfocus={() => keyError = ''} />
              </label>
            {/each}
          </div>
        </div>
      {:else if tab === 'appearance'}
        <div id="settings-panel-appearance" role="tabpanel" aria-labelledby="settings-tab-appearance" class="settings-panel">
          <h3>外观</h3>
          <fieldset class="choice-group">
            <legend>主题</legend>
            <div class="theme-row">
              {#each themeOptions as option (option.value)}
                <label class="choice-card theme-card" class:selected={preferences.theme === option.value}>
                  <span class="theme-card-head">
                    <input type="radio" name="pref-theme" value={option.value} checked={preferences.theme === option.value}
                      onchange={() => update({ theme: option.value })} />
                    <strong>{option.label}</strong>
                  </span>
                  <small>{option.hint}</small>
                </label>
              {/each}
            </div>
          </fieldset>

          <fieldset class="choice-group">
            <legend>界面动效</legend>
            {#each motionOptions as option (option.value)}
              <label class="choice-card" class:selected={preferences.motion === option.value}>
                <input type="radio" name="pref-motion" value={option.value} checked={preferences.motion === option.value}
                  onchange={() => update({ motion: option.value })} />
                <span class="field-label">
                  <strong>{option.label}</strong>
                  <small>{option.hint}</small>
                </span>
              </label>
            {/each}
          </fieldset>

          <fieldset class="choice-group">
            <legend>界面密度</legend>
            {#each densityOptions as option (option.value)}
              <label class="choice-card" class:selected={preferences.density === option.value}>
                <input type="radio" name="pref-density" value={option.value} checked={preferences.density === option.value}
                  onchange={() => update({ density: option.value })} />
                <span class="field-label">
                  <strong>{option.label}</strong>
                  <small>{option.hint}</small>
                </span>
              </label>
            {/each}
          </fieldset>
        </div>
      {:else if tab === 'memory'}
        <div id="settings-panel-memory" role="tabpanel" aria-labelledby="settings-tab-memory" class="settings-panel">
          {@render memory()}
        </div>
      {:else if tab === 'about'}
        <div id="settings-panel-about" role="tabpanel" aria-labelledby="settings-tab-about" class="settings-panel">
          <div class="about-hero">
            <div class="about-mark" aria-hidden="true">
              <BrandMark size={40} />
            </div>
            <div>
              <h3>BarStride Studio</h3>
              <p class="about-version mono">版本 {info?.version ?? '—'}</p>
              <p class="about-desc">Agent-first 独立桌面音乐制作工作台。</p>
            </div>
          </div>

          <div class="field-group">
            <div class="field-row">
              <span class="field-label">
                <strong>数据目录</strong>
                <small class="mono path-line" title={info ? displayPath(info.dataDirectory) : undefined}>
                  {info ? displayPath(info.dataDirectory) : '正在读取…'}
                </small>
              </span>
              <button type="button" disabled={openingDir} onclick={() => void openDirectory()}>打开目录</button>
            </div>
            {#if dirError}<p class="error-text" role="alert">{dirError}</p>{/if}
          </div>

          <div class="field-group licenses">
            <strong>内置音色与开源许可</strong>
            <div class="about-actions">
              <button onclick={() => openReference('licenses')}>打开许可目录</button>
              <button class="plain" onclick={() => openReference('source')}>查看源码</button>
              <button class="plain" onclick={() => openReference('releases')}>版本更新</button>
            </div>
            <ul>
              <li>立式钢琴 Upright Piano KW · Gonzalo、Roberto（FreePats）</li>
              <li>指弹电贝斯 Finger Bass YR · Andrea Biasior、Roberto（FreePats）</li>
              <li>西班牙古典吉他 · Roberto（FreePats）</li>
              <li>Virtuosity Drums · Versilian Studios、Karoryfer Lecolds、Austin McMahon</li>
              <li>VSCO 2 CE 独奏小提琴 · Sam Gossner、Simon Dalzell、Elan Hickler</li>
            </ul>
            <p class="license-note">BarStride Studio 自有代码采用 AGPL-3.0-only。基础采样采用 CC0 1.0，选装 Wurlitzer EP200 采用 CC BY 3.0。SFZ 引擎 sfizz 采用 BSD 2-Clause。安装包的 licenses 目录附完整许可及来源。</p>
          </div>
        </div>
      {/if}
    </div>
  </div>
</dialog>

<style>
  .app-settings {
    width: min(740px, calc(100vw - 40px));
    padding: 0;
    overflow: hidden;
  }
  .settings-header {
    padding: 14px 18px;
    border-bottom: 1px solid var(--line);
    background: var(--panel);
  }
  .settings-layout {
    display: grid;
    grid-template-columns: 148px minmax(0, 1fr);
    min-height: 360px;
    max-height: calc(100dvh - 120px);
  }
  .settings-body {
    overflow: auto;
    padding: 16px 18px;
    background: var(--paper);
  }
  .settings-panel {
    display: grid;
    gap: 14px;
    align-content: start;
    animation: studio-fade-up 140ms var(--ease-out) backwards;
  }
  .settings-panel h3 {
    font-size: 14.5px;
  }
  .field-group {
    display: grid;
    gap: 10px;
    padding: 11px 12px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--panel);
  }
  .field-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    min-width: 0;
  }
  .workspace-options .field-row + .field-row { border-top: 1px solid var(--line-soft); padding-top: 10px; }
  .field-row.tool-row {display:flex;align-items:center;gap:6px}
  .tool-row span {flex:1}
  .field-row .seg-group { flex: none; }
  .field-row .seg-group button { min-width: 56px; font-variant-numeric: tabular-nums; }
  .field-label {
    display: grid;
    gap: 2px;
    min-width: 0;
  }
  .field-label strong {
    font-size: 13px;
    font-weight: 600;
    color: var(--ink);
  }
  .field-label small {
    font-size: 11.5px;
    color: var(--subtle);
    line-height: 1.4;
  }
  .path-line {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .range-pair {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    flex-shrink: 0;
  }
  .range-pair input[type='range'] {
    width: 116px;
  }
  .range-pair output {
    min-width: 28px;
    text-align: right;
    font-size: 12px;
    color: var(--subtle);
  }
  .choice-group {
    display: grid;
    gap: 6px;
    margin: 0;
    padding: 0;
    border: 0;
  }
  .choice-group legend {
    margin-bottom: 6px;
    font-size: 12.5px;
    font-weight: 600;
    color: var(--subtle);
  }
  .choice-card {
    display: flex;
    align-items: flex-start;
    gap: 9px;
    padding: 9px 11px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--panel);
    cursor: pointer;
    transition: background-color 120ms var(--ease), border-color 120ms var(--ease);
  }
  .choice-card:hover {
    background: var(--paper);
    border-color: var(--line-strong);
  }
  .choice-card.selected {
    background: var(--selection);
    border-color: var(--selection-line);
  }
  .choice-card input {
    margin-top: 3px;
    accent-color: var(--focus);
  }
  .theme-row {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 8px;
  }
  .choice-card.theme-card {
    display: grid;
    grid-template-rows: auto 1fr;
    align-content: start;
    gap: 6px;
    height: 100%;
  }
  .theme-card-head {
    display: flex;
    align-items: center;
    gap: 7px;
  }
  .choice-card.theme-card .theme-card-head input {
    margin: 0;
    flex-shrink: 0;
  }
  .theme-card-head strong {
    font-size: 13px;
    font-weight: 600;
    color: var(--ink);
    line-height: 1.3;
    white-space: nowrap;
  }
  .theme-card small {
    font-size: 11.5px;
    color: var(--subtle);
    line-height: 1.45;
    text-wrap: balance;
  }
  .panel-footer {
    display: flex;
    justify-content: flex-start;
  }
  .about-hero {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 12px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--panel);
  }
  .about-mark {
    display: grid;
    place-items: center;
    flex-shrink: 0;
  }
  .about-version {
    margin: 2px 0 0;
    font-size: 12px;
    color: var(--brand-text);
  }
  .about-desc {
    margin: 3px 0 0;
    font-size: 12px;
    color: var(--subtle);
  }
  .licenses ul {
    margin: 0;
    padding-inline-start: 18px;
    display: grid;
    gap: 3px;
    font-size: 12px;
    color: var(--subtle);
  }
  .license-note {
    margin: 0;
    font-size: 11.5px;
    color: var(--subtle);
  }
  .key-input { width: 164px; text-align: center; cursor: pointer; scroll-margin: 100px 0 18px; }
  .keys-header { position: sticky; top: -16px; z-index: 1; display: grid; gap: 4px; background: var(--paper); padding: 8px 0; justify-items: start; }
  .keys-header small { color: var(--subtle); }
  .keys-header [role=alert] { color: var(--danger); }
  .about-actions { display: flex; align-items: center; gap: 14px; flex-wrap: wrap; }
  input[role=switch] { appearance: none; flex: 0 0 34px; width: 34px; min-height: 0; height: 19px; padding: 2px; background: var(--panel); border: 1px solid var(--subtle); border-radius: 12px; cursor: pointer; }
  input[role=switch]::after { content: ''; display: block; width: 13px; height: 13px; border-radius: 50%; background: var(--subtle); }
  input[role=switch]:checked { background: var(--focus); border-color: var(--focus); }
  input[role=switch]:checked::after { background: white; transform: translateX(15px); }
  @media (max-width: 600px) {
    .settings-layout {
      grid-template-columns: 1fr;
    }
    .settings-nav {
      flex-direction: row;
      border-right: 0;
      border-bottom: 1px solid var(--line);
    }
    .settings-nav button.active::before {
      display: none;
    }
    .field-row {
      flex-wrap: wrap;
    }
    .theme-row {
      grid-template-columns: 1fr;
    }
  }
</style>
