<script lang="ts">
  import DialogClose from '../ui/DialogClose.svelte';
  import { t } from '../i18n.svelte';
  import type { StudioAction } from '../studio';
  import { connectionModels, thinkingLevels } from './controls';
  import type { AgentConnection, AgentConnections, AgentConnectionRequest, AgentControl, AgentModel, AgentSettingsState } from './controls';

  let { connections, status, busy, error, onAct }: {
    connections: AgentConnections; status?: AgentSettingsState; busy: boolean; error: string;
    onAct: (action: StudioAction) => Promise<boolean>;
  } = $props();
  let dialog: HTMLDialogElement;
  const initial = (): AgentConnection => ({ id: '', name: '', provider: 'openai-compatible', model: '', protocol: 'chat-completions', auth: 'api-key', input: [], audioListening: false });
  let form = $state<AgentConnection>(initial());
  let modelIds = $state('');
  let secret = $state('');
  let clearKey = $state(false);
  let code = $state('');
  let confirmDelete = $state(false);
  let notice = $state('');
  let discoveryModel = $state('');
  let modelQuery = $state('');
  let open = $state(false);
  const supported = [
    { id: 'openai-compatible', name: 'OpenAI 兼容接口', oauth: false },
    { id: 'openai', name: 'OpenAI', oauth: false },
    { id: 'openai-codex', name: 'OpenAI Codex', oauth: true },
    { id: 'google', name: 'Google AI Studio', oauth: false },
    { id: 'google-vertex', name: 'Google Vertex AI', oauth: false },
    { id: 'anthropic', name: 'Anthropic', oauth: false },
  ];
  const providers = $derived(connections.providers.length
    ? [...connections.providers, ...supported.filter(item => !connections.providers.some(provider => provider.id === item.id))] : supported);
  const selected = $derived(connections.connections.find(item => item.id === form.id));
  const provider = $derived(providers.find(item => item.id === form.provider));
  const disabled = $derived(busy || Boolean(status?.running));
  const inputTypes = [
    { id: 'text', label: '文本' }, { id: 'image', label: '图片' }, { id: 'audio', label: '音频' },
  ] as const;
  const discovered = $derived(status?.operation === 'discover' && (status.data?.id ?? '') === form.id ? status.data?.models ?? [] : []);
  const result = $derived(discovered.filter(model => `${model.name} ${model.id}`.toLocaleLowerCase().includes(modelQuery.trim().toLocaleLowerCase())));
  const authPrompt = $derived(status?.auth_prompt);
  const modelList = $derived([...new Set([...modelIds.split(/[,\n]/).map(item => item.trim()).filter(Boolean), ...(form.model.trim() ? [form.model.trim()] : [])])]);
  const canDiscover = $derived(Boolean((form.provider.trim() || form.providerModule?.trim()) && (form.provider !== 'openai-compatible' || form.baseUrl?.trim())));
  const canSave = $derived(Boolean(form.name.trim() && canDiscover && form.model.trim()));
  const requiresAnswer = $derived(Boolean(authPrompt?.id));
  const operationLabels: Record<string, string> = { list: '正在读取模型连接', save: '正在保存连接', delete: '正在删除连接', test: '正在测试连接', test_audio: '正在校验无附件对照与随机提示音', discover: '正在读取模型目录', login: '等待授权', logout: '正在退出授权', set_default: '正在修改默认连接' };
  const audioResult: Record<string, string> = {
    verified: '本次四音顺序正确', disabled: '请先保存听音授权', unsupported: '当前连接不支持此校验',
    invalid_control: '无附件时模型仍作答，无法验证', control_failed: '无附件请求失败',
    audio_failed: '音频请求未正常完成', not_received: '模型报告未收到音频',
    permission_changed: '听音授权已变更', unverified: '未正确识别音序',
  };
  const perform = (operation: AgentControl) => onAct({ kind: 'agent_control', operation });
  const request = (value: AgentConnectionRequest) => perform({ op: 'connection', request: value });

  function choose(id: string) {
    const item = connections.connections.find(item => item.id === id);
    form = item ? { ...item, thinking: item.thinking ?? '', input: [...(item.input ?? [])] } : { ...initial(), thinking: '' };
    modelIds = connectionModels(item).map(model => model.id).join('\n');
    secret = '';
    clearKey = false;
    code = '';
    confirmDelete = false;
    notice = '';
    discoveryModel = item?.model ?? '';
    modelQuery = '';
  }

  export function show() {
    if (dialog.open) return;
    choose(form.id || connections.defaultConnection || connections.connections[0]?.id || '');
    open = true;
    dialog.showModal();
    if (!status?.running) void request({ op: 'list' });
  }

  $effect(() => {
    if (!open || form.id || status?.running) return;
    if (status?.operation === 'list' && !form.name && connections.connections.length) {
      choose(connections.defaultConnection || connections.connections[0].id);
    } else if (status?.operation === 'save' && status.data?.id && !status.error
      && connections.connections.some(item => item.id === status.data?.id)) {
      choose(status.data.id);
    }
  });

  function connectionRequest() {
    return {
      id: form.id || undefined, name: form.name.trim(), provider: form.provider.trim(), model: form.model.trim(), models: modelList,
      baseUrl: form.baseUrl?.trim() || '', thinking: form.thinking || '',
      keyEnv: form.auth === 'oauth' ? '' : form.keyEnv?.trim() || '', keyFile: form.auth === 'oauth' ? '' : form.keyFile?.trim() || '',
      providerModule: form.providerModule?.trim() || '', input: form.input?.length ? [...form.input] : null,
      providerOptions: form.provider === 'google-vertex' ? form.providerOptions : undefined,
      contextWindow: form.contextWindow ?? null, maxTokens: form.maxTokens ?? null, reasoning: form.reasoning ?? null,
      protocol: form.provider === 'openai-compatible' ? form.protocol || 'chat-completions' : '',
      auth: form.auth, audioListening: form.audioListening,
      audioTransport: form.audioTransport ?? 'wav',
      apiKey: form.auth !== 'oauth' && !clearKey ? secret.trim() || undefined : undefined, clearKey,
    };
  }

  async function save() {
    if (!canSave || disabled) return;
    notice = '';
    if (await request({ op: 'save', connection: connectionRequest() })) {
      secret = '';
      clearKey = false;
    }
  }

  function fillModel(model: AgentModel) {
    if (!modelList.includes(model.id)) modelIds = [...modelList, model.id].join('\n');
    form.model = model.id;
    discoveryModel = model.id;
    if (!form.input?.length && model.input?.length) form.input = [...model.input];
  }

  function changeInput(id: 'text' | 'image' | 'audio', enabled: boolean) {
    form.input = enabled ? [...(form.input ?? []), id] : (form.input ?? []).filter(item => item !== id);
  }

  async function sendAuth(id: string, answer: string) {
    if (answer.trim() && await perform({ op: 'auth_reply', id, answer: answer.trim() })) code = '';
  }
</script>

<dialog bind:this={dialog} class="studio-dialog agent-settings" aria-labelledby="agent-settings-title"
  onclose={() => { open = false; secret = ''; code = ''; clearKey = false; }}>
  <header class="section-heading">
    <h2 id="agent-settings-title">模型设置</h2>
    <DialogClose/>
  </header>
  <div class="connection-bar">
    <label>连接 <select aria-label="连接" value={form.id} disabled={disabled} onchange={event => choose(event.currentTarget.value)}>
      <option value="">新连接</option>
      {#each connections.connections as item (item.id)}
        <option value={item.id}>{item.name || item.id}{item.id === connections.defaultConnection ? '（默认）' : ''}</option>
      {/each}
    </select></label>
    <button type="button" disabled={disabled} onclick={() => choose('')}>新建连接</button>
    {#if selected && selected.id !== connections.defaultConnection}
      <button type="button" disabled={disabled} onclick={() => request({ op: 'set_default', id: selected.id })}>设为默认</button>
    {/if}
  </div>

  <form class="settings-body" onsubmit={event => { event.preventDefault(); void save(); }}>
    <div class="fields">
      <label>连接名称 <input required maxlength="80" disabled={disabled} bind:value={form.name} /></label>
      <label>提供商 <input aria-label="提供商" required maxlength="80" list="barstride-providers" disabled={disabled} bind:value={form.provider}
        onchange={() => { if (!provider?.oauth) form.auth = 'api-key'; }} /></label>
      <datalist id="barstride-providers">
        {#each providers as item (item.id)}<option value={item.id}>{item.name}</option>{/each}
      </datalist>
      {#if form.provider === 'openai-compatible'}
        <label class="wide">服务地址 <input type="url" required placeholder="https://api.example.com/v1" maxlength="2048" disabled={disabled} bind:value={form.baseUrl} /></label>
        <label>接口 <select aria-label="接口" disabled={disabled} bind:value={form.protocol}>
          <option value="chat-completions">Chat Completions</option>
          <option value="responses">Responses</option>
        </select></label>
      {/if}
      <label>默认模型 <input required maxlength="200" disabled={disabled} bind:value={form.model} /></label>
      <label>默认思考级别 <select aria-label="默认思考级别" disabled={disabled} bind:value={form.thinking}>
        {#each thinkingLevels as {value, label}}<option {value}>{value ? label : '按模型能力'}</option>{/each}
      </select></label>
      <label>认证 <select aria-label="认证" disabled={disabled} bind:value={form.auth}>
        <option value="api-key">API 密钥 / 环境凭据</option>
        {#if provider?.oauth || form.auth === 'oauth'}<option value="oauth">OAuth 登录</option>{/if}
      </select></label>
      {#if form.auth !== 'oauth'}
        <label class="wide">API 密钥 <input type="password" autocomplete="off" disabled={disabled || clearKey}
          placeholder={selected?.storedKey ? '已配置，留空保留' : '可选，也可引用环境变量或文件'} bind:value={secret} /></label>
        {#if selected?.storedKey}
          <label class="check wide"><input type="checkbox" disabled={disabled} bind:checked={clearKey} />保存时清除已保存的密钥</label>
        {/if}
      {/if}
    </div>
    <details>
      <summary>高级模型设置</summary>
      <div class="fields advanced">
        <label class="wide">可切换模型 <textarea rows="2" maxlength="4000" disabled={disabled} placeholder="每行一个模型 ID" bind:value={modelIds}></textarea></label>
        {#if form.auth !== 'oauth'}
          <label>凭据环境变量 <input disabled={disabled} maxlength="128" bind:value={form.keyEnv} /></label>
          <label>凭据文件路径 <input disabled={disabled} maxlength="2048" bind:value={form.keyFile} /></label>
        {/if}
        <label class="wide">自定义提供商模块 <input disabled={disabled} maxlength="2048" bind:value={form.providerModule} /></label>
        {#if form.provider !== 'openai-compatible'}
          <label class="wide">服务地址 <input type="url" disabled={disabled} maxlength="2048" bind:value={form.baseUrl} /></label>
        {/if}
        {#if form.provider === 'google-vertex'}
          <label>Vertex 项目 ID <input disabled={disabled} maxlength="100" value={form.providerOptions?.project ?? ''}
            onchange={event => { form.providerOptions = { ...form.providerOptions, project: event.currentTarget.value.trim() }; }} /></label>
          <label>Vertex 位置 <select aria-label="Vertex 位置" disabled={disabled} value={form.providerOptions?.location ?? 'global'}
            onchange={event => { form.providerOptions = { ...form.providerOptions, location: event.currentTarget.value }; }}>
            <option value="global">Global</option><option value="us">US</option>
          </select></label>
        {/if}
        <label>上下文容量 <input type="number" min="1" step="1" disabled={disabled} bind:value={form.contextWindow} /></label>
        <label>输出上限 <input type="number" min="1" step="1" disabled={disabled} bind:value={form.maxTokens} /></label>
        <label>推理能力 <select aria-label="推理能力" disabled={disabled} value={form.reasoning == null ? '' : String(form.reasoning)}
          onchange={event => { const value = event.currentTarget.value; form.reasoning = value === '' ? null : value === 'true'; }}>
          <option value="">随模型</option><option value="true">支持</option><option value="false">关闭</option>
        </select></label>
        <fieldset class="wide checks"><legend>输入能力</legend>
          {#each inputTypes as {id, label}}
            <label class="check"><input type="checkbox" checked={form.input?.includes(id)} disabled={disabled} onchange={event => changeInput(id, event.currentTarget.checked)} />{label}</label>
          {/each}
          <label class="check"><input type="checkbox" disabled={disabled} bind:checked={form.audioListening} />允许发送选区试听音频</label>
          {#if form.audioListening && (form.provider === 'openai' || (form.provider === 'openai-compatible' && form.protocol === 'responses'))}
            <label>音频附件格式
              <select disabled={disabled} value={form.audioTransport ?? 'wav'}
                onchange={event => form.audioTransport = event.currentTarget.value as AgentConnection['audioTransport']}>
                <option value="wav">WAV · 保留原声道</option>
                <option value="typed-wav">WAV · 显式声明类型</option>
                <option value="pcm16">PCM16 · 单声道</option>
                {#if form.provider === 'openai-compatible'}<option value="nested">兼容网关 · 嵌套 WAV</option>{/if}
              </select>
            </label>
          {/if}
          <small class="tuning-review">
            {#if !form.audioListening}
              调音后仅做本地静态分析，不发送音频。
            {:else if form.input?.length && !form.input.includes('audio')}
              当前输入能力不含音频，调音后使用本地静态分析。
            {:else}
              调音后默认听评候选人声，有伴奏时加听同一段总混。模型不可用时改做静态分析。
            {/if}
          </small>
        </fieldset>
      </div>
    </details>
    <div class="actions">
      <button class="primary" type="submit" disabled={disabled || !canSave}>保存连接</button>
      <button type="button" disabled={disabled || !canDiscover} onclick={() => {
        modelQuery = ''; void request({ op: 'discover', connection: connectionRequest() });
      }}>发现模型</button>
      {#if selected}
        <button type="button" disabled={disabled} onclick={() => request({ op: 'test', id: selected.id, model: form.model.trim() || undefined })}>测试已保存连接</button>
        {#if selected.audioListening}
          {@const saved = selected.audioModels ?? []}
          {#if saved.length >= 2}
            <button type="button" disabled={disabled || !form.audioListening}
              title={`${saved.slice(0,4).join('、')} · ${t('两轮同题合成音，每模型最多 4 次请求，可能计费')}`}
              onclick={() => request({ op:'test_audio', id:selected.id, models:saved.slice(0,4) })}>对比前 {Math.min(4,saved.length)} 个模型（最多 {Math.min(4,saved.length)*4} 次请求）</button>
          {/if}
          <button type="button" disabled={disabled || !form.audioListening || !saved.includes(form.model.trim() || selected.model)}
            title="最多两次模型请求，只使用合成提示音，不发送工程"
            onclick={() => request({ op: 'test_audio', id: selected.id, model: form.model.trim() || undefined })}>校验音频输入</button>
        {/if}
      {/if}
    </div>
  </form>

  {#if selected?.auth === 'oauth' || authPrompt}
    <section class="settings-body" aria-label="OAuth 授权">
      {#if selected?.auth === 'oauth'}
        <div class="section-heading"><strong>{selected.configured ? '已登录' : '待登录'}</strong>
          <button type="button" disabled={disabled} onclick={() => request({ op: selected.configured ? 'logout' : 'login', id: selected.id })}>{selected.configured ? '退出登录' : 'OAuth 登录'}</button>
        </div>
      {/if}
      {#if authPrompt && authPrompt.prompt.type !== 'clear'}
        {#if authPrompt.prompt.message}<p>{authPrompt.prompt.message}</p>{/if}
        {#if authPrompt.prompt.code}<p class="mono"><strong>{authPrompt.prompt.code}</strong></p>{/if}
        {#if authPrompt.url}<button type="button" disabled={busy} onclick={() => perform({ op: 'auth_open', id: authPrompt.id })}>打开授权页面</button>{/if}
        {#if requiresAnswer && authPrompt.prompt.type === 'select'}
          <div class="actions">
            {#each authPrompt.prompt.options ?? [] as option}
              {@const value = typeof option === 'string' ? option : option.value}
              <button type="button" disabled={busy} onclick={() => sendAuth(authPrompt.id, value)}>
                {typeof option === 'string' ? option : option.label || option.value}
              </button>
            {/each}
          </div>
        {:else if requiresAnswer}
          <form class="actions" onsubmit={event => { event.preventDefault(); void sendAuth(authPrompt.id, code); }}>
            <input aria-label="授权回执" type={authPrompt.prompt.type === 'secret' || authPrompt.prompt.type === 'manual_code' ? 'password' : 'text'}
              placeholder={authPrompt.prompt.placeholder} maxlength="8000" autocomplete="off" bind:value={code} />
            <button type="submit" disabled={busy || !code.trim()}>提交授权回执</button>
          </form>
        {/if}
      {/if}
      {#if status?.running}<button type="button" disabled={busy} onclick={() => perform({ op: 'connection_cancel' })}>取消授权</button>{/if}
    </section>
  {/if}

  {#if discovered.length}
    <section class="settings-body" aria-label="发现的模型">
      <div class="section-heading"><h3>发现的模型</h3><input type="search" aria-label="搜索模型" placeholder="搜索模型" bind:value={modelQuery} /></div>
      <ul class="discovered">
        {#each result as model (model.id)}
          <li>
            <div><strong>{model.name || model.id}</strong>{#if model.name && model.name !== model.id}<small>{model.id}</small>{/if}</div>
            <button type="button" disabled={disabled} aria-pressed={discoveryModel === model.id} onclick={() => fillModel(model)}>使用此模型</button>
          </li>
        {:else}<li>没有匹配的模型。</li>
        {/each}
      </ul>
    </section>
  {:else if status?.operation === 'discover' && status.data && (status.data.id ?? '') === form.id && !status.running && !status.error}
    <p class="message" role="status">模型目录为空，可手填模型 ID。</p>
  {/if}

  {#if status?.running}<p class="message" role="status">{operationLabels[status.operation ?? ''] ?? '正在处理连接'}</p>
  {:else if status?.error || (error && open)}<p class="message error-text" role="alert">{status?.error || error}</p>
  {:else if status?.operation === 'test_audio' && status.data?.id === form.id && status.data.comparison}
    <div class="message" role="status">
      {#if status.data.status !== 'compared'}听音授权已变更，对比中止。{/if}
      {#each status.data.comparison as row}
        <p>{row.model} · 音序验证 {row.correct ?? '—'}/2 · {(row.elapsed_ms/1000).toFixed(1)} 秒
          <small>输入 {row.input ?? '未知'} · 输出 {row.output ?? '未知'} · 缓存读取 {row.cache_read ?? '未知'} · 实际费用 {row.cost_usd==null?'未知':row.cost_usd+' USD'}</small>
          <small>{row.trials.map(trial=>t(audioResult[trial.status] ?? '未验证')).join(' / ')}</small>
        </p>
      {/each}
    </div>
  {:else if status?.operation === 'test_audio' && status.data?.id === form.id}
    <p class="message" role="status">{status.data.model} · {audioResult[status.data.status ?? ''] ?? '未验证'}
      <small>本地轻度辅助 · {status.data.ok ? '音频听辨可用' : status.data.attached ? '已附带音频' : '未附带音频'}{status.data.ok ? '' : '。请使用本地分析'}</small>
    </p>
  {:else if status?.operation === 'test' && status.data?.ok && status.data.id === form.id}
    <p class="message" role="status">连接测试通过 · {status.data.model || form.model}
      {#if status.data.usage?.input != null && status.data.usage.output != null}
        <small> · 输入 {status.data.usage.input} · 输出 {status.data.usage.output}</small>
      {/if}
    </p>
  {:else if status?.operation === 'save' && status.data?.connections}<p class="message" role="status">已保存连接。</p>
  {:else if notice}<p class="message" role="status">{notice}</p>{/if}

  {#if selected}
    <div class="actions remove">
      {#if confirmDelete}
        <span>删除 {selected.name}？</span>
        <button type="button" disabled={disabled} onclick={async () => {
          if (await request({ op: 'delete', id: selected.id })) { choose(''); notice = '已删除连接。'; }
        }}>确认删除</button>
        <button type="button" onclick={() => { confirmDelete = false; }}>取消</button>
      {:else}<button type="button" class="plain" disabled={disabled} onclick={() => { confirmDelete = true; }}>删除连接</button>{/if}
    </div>
  {/if}
</dialog>

<style>
  .agent-settings { background: var(--paper); }
  .connection-bar, .actions { display: flex; flex-wrap: wrap; align-items: end; gap: 7px; }
  .connection-bar { margin-block: 12px; }
  .connection-bar label { flex: 1; min-width: 140px; }
  .connection-bar select { max-width: 100%; }
  .settings-body { display: grid; justify-items: start; gap: 10px; width: 100%; border-top: 1px solid var(--line); padding-top: 12px; margin-top: 12px; }
  .settings-body > .section-heading, details { width: 100%; }
  .fields { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 8px 12px; width: 100%; }
  .fields .wide { grid-column: 1 / -1; }
  .advanced { margin-block: 7px 4px; }
  label { display: grid; gap: 4px; color: var(--subtle); min-width: 0; }
  input, textarea, select { min-width: 0; color: var(--ink); }
  summary { cursor: pointer; }
  .checks { display: flex; gap: 5px 12px; flex-wrap: wrap; border: 1px solid var(--line); border-radius: 5px; }
  .checks label { color: var(--ink); }
  .tuning-review { flex-basis: 100%; color: var(--subtle); line-height: 1.5; }
  .discovered { list-style: none; margin: 0; padding: 0; max-height: 180px; width: 100%; overflow-y: auto; }
  .discovered li { display: flex; align-items: center; justify-content: space-between; gap: 8px; border-top: 1px solid var(--line); padding: 5px 2px; }
  .discovered li div, p, .remove span { overflow-wrap: anywhere; }
  .discovered button { flex-shrink: 0; }
  .discovered small { display: block; color: var(--subtle); }
  .section-heading input[type='search'] { max-width: 60%; }
  .message, .remove { margin: 10px 0 0; }
  p { margin: 0; }
  @media (max-width: 450px) { .fields { grid-template-columns: minmax(0, 1fr); } }
</style>
