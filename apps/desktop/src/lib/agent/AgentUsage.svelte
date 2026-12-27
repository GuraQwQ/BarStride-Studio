<script lang="ts">
  import DialogClose from '../ui/DialogClose.svelte';
  import type { Conversation, StudioAction } from '../studio';
  import type { AgentUsage } from './controls';

  let { conversation, revision, busy, onAct }: {
    conversation: Conversation; revision: number; busy: boolean;
    onAct: (action: StudioAction) => Promise<boolean>;
  } = $props();
  let dialog: HTMLDialogElement;
  let tasks=$state<number>(), tokens=$state<number>();
  const quota=$derived(conversation.project_quota);
  $effect(()=>{ tasks=quota?.tasks ?? undefined; tokens=quota?.tokens ?? undefined; });
  function setQuota(reset:boolean) {
    void onAct({kind:'agent_control',operation:{op:'project_quota',tasks:tasks??null,tokens:tokens??null,reset}});
  }
  const numbers = new Intl.NumberFormat('zh-CN');
  const dollars = new Intl.NumberFormat('zh-CN', { style: 'currency', currency: 'USD', maximumFractionDigits: 6 });
  const records = $derived(conversation.usage ?? []);
  const hasContext = $derived(conversation.context?.has_history || conversation.entries.some(entry => entry.role === 'user'));
  const requestRows = $derived([...records].reverse());
  const last = $derived(requestRows.find(record => record.context_tokens != null && record.context_window != null));
  const remaining = $derived(last?.context_tokens != null && last.context_window != null
    ? Math.max(0, last.context_window - last.context_tokens) : null);
  type Measure = 'input' | 'output' | 'cache_read' | 'cache_write' | 'cost_usd';

  function recorded(value: number | null | undefined): value is number {
    return typeof value === 'number' && Number.isFinite(value);
  }
  function sum(rows: AgentUsage[], field: Measure) {
    const values = rows.map(row => row[field]).filter(recorded);
    return { value: values.length ? values.reduce((total, value) => total + value, 0) : null, count: values.length };
  }
  const totals = $derived({
    input: sum(records, 'input'), output: sum(records, 'output'), read: sum(records, 'cache_read'),
    write: sum(records, 'cache_write'), cost: sum(records, 'cost_usd'),
  });
  function inputBreakdown({ input, cache_read, cache_write }: AgentUsage) {
    if (!recorded(input) || !recorded(cache_read) || !recorded(cache_write)) return null;
    return { read: cache_read, tokens: input + cache_read + cache_write };
  }
  function hitRate(breakdown: ReturnType<typeof inputBreakdown>) {
    return breakdown && breakdown.tokens > 0 ? breakdown.read / breakdown.tokens : null;
  }
  const cache = $derived.by(() => {
    const comparable = records.map(inputBreakdown).filter(row => row != null);
    const read = comparable.reduce((total, row) => total + row.read, 0);
    const tokens = comparable.reduce((total, row) => total + row.tokens, 0);
    return { value: hitRate({ read, tokens }), count: comparable.length };
  });
  const format = (value: number | null | undefined, missing = '—') => recorded(value) ? numbers.format(value) : missing;
  const money = (value: number | null | undefined, missing = '—') => recorded(value) ? dollars.format(value) : missing;
  const percentage = new Intl.NumberFormat('zh-CN', { style: 'percent', maximumFractionDigits: 1 });
  const rate = (value: number | null) => value == null ? '未知' : percentage.format(value);
  const bytes = (value?: number) => recorded(value) ? `${format(value)} 字节` : '未知';
  const comparisons: Record<string, string> = {
    first: '首次观测', stable_prefix: '前缀一致', different: '前缀有变化',
  };
  const reasons: Record<string, string> = {
    request_profile_changed: '请求配置变化', tools_changed: '工具定义变化', history_changed: '历史消息变化',
    prefix_changed: '请求前缀变化', compaction: '上下文压缩', reasoning_boundary: '推理消息边界变化',
    cache_key_changed: '缓存键变化',
  };
  const overviews = { full: '完整概览', summary: '精简概览' };
  const purposes: Record<string, string> = { compact: '上下文压缩', compaction: '上下文压缩', turn: '对话', goal: '里程碑', plan: '计划', edit: '编辑', ask: '问答', review: '候选复核' };
  import { stopLabels as stops } from './controls';
  const toolStates: Record<string, string> = { ok: '成功', error: '失败', waiting: '等待回复', interrupted: '已中断' };
  const traces = $derived([...(conversation.trace ?? [])].reverse());

  export function show() { dialog.showModal(); }
</script>

{#snippet measurement(total: {value: number | null; count: number}, currency = false)}
  {currency ? money(total.value, '未知') : format(total.value, '未知')}
  {#if total.count < records.length}<small class="coverage">{total.count}/{records.length} 次已记录</small>{/if}
{/snippet}

<dialog bind:this={dialog} class="studio-dialog usage-dialog" aria-labelledby="agent-usage-title">
  <header class="section-heading"><h2 id="agent-usage-title">用量与上下文</h2><DialogClose/></header>
  <section>
    <h3>上下文</h3>
    <dl class="metrics">
      <div><dt>工程修订</dt><dd>{revision}</dd></div>
      <div><dt>最近请求占用</dt><dd>{format(last?.context_tokens)} / {format(last?.context_window)}</dd></div>
      <div><dt>最近请求剩余</dt><dd>{format(remaining)}</dd></div>
      <div><dt>已压缩</dt><dd>{conversation.context?.compactions ?? 0} 次</dd></div>
    </dl>
    {#if last?.estimated}<p class="subtle">最近请求的上下文用量为估算值。</p>{/if}
    {#if conversation.context?.summary}
      <details><summary>会话摘要</summary><p class="context-text">{conversation.context.summary}</p></details>
    {/if}
    {#if conversation.context?.sources != null}
      <details><summary>上下文来源</summary><pre>{JSON.stringify(conversation.context.sources, null, 2)}</pre></details>
    {/if}
    <button type="button" disabled={busy || conversation.running || conversation.goal?.status === 'running' || !hasContext}
      onclick={() => onAct({ kind: 'agent_control', operation: { op: 'compact' } })}>压缩会话上下文</button>
    {#if conversation.error && hasContext}<p class="error-text" role="alert">{conversation.error}</p>{/if}
  </section>
  <section>
    <h3>工程共享配额</h3>
    <p class="subtle">本工程各对话共用。启动前检查，已启动任务可超出 Token 阈值。留空不限。</p>
    <label>任务 · 已用 {format(quota?.tasks_used)} <input type="number" min="1" bind:value={tasks}/></label>
    <label>Token · 已报 {format(quota?.tokens_used)} <input type="number" min="1" bind:value={tokens}/></label>
    <button disabled={busy} onclick={()=>setQuota(false)}>更新配额</button>
    <button disabled={busy} onclick={()=>setQuota(true)}>重置计数并应用</button>
  </section>
  <section>
    <h3>会话用量</h3>
    {#if records.length}
      <dl class="metrics">
        <div><dt>未缓存输入</dt><dd>{@render measurement(totals.input)}</dd></div>
        <div><dt>输出</dt><dd>{@render measurement(totals.output)}</dd></div>
        <div><dt>缓存读取</dt><dd>{@render measurement(totals.read)}</dd></div>
        <div><dt>缓存写入</dt><dd>{@render measurement(totals.write)}</dd></div>
        <div><dt>缓存命中率</dt><dd>{rate(cache.value)} <small class="coverage">{cache.count}/{records.length} 次含完整输入统计</small></dd></div>
        <div><dt>费用估算</dt><dd>{@render measurement(totals.cost, true)}</dd></div>
      </dl>
      <details>
        <summary>{records.length} 次模型请求</summary>
        <ol class="requests request-records">
          {#each requestRows as request}
            {@const diagnostics = request.cache_diagnostics}
            <li>
              <strong>{request.model || '模型'}{#if request.provider}<small>{` · ${request.provider}`}</small>{/if}</strong>
              {#if request.request_id != null || request.purpose || request.estimated}
                <div class="request-meta">
                  {#if request.request_id != null}<span>请求 {request.request_id}</span>{/if}
                  {#if request.purpose}<span>{purposes[request.purpose] ?? request.purpose}</span>{/if}
                  {#if request.estimated}<span>含估算值</span>{/if}
                </div>
              {/if}
              <dl class="metrics request-metrics" aria-label="请求用量">
                <div><dt>未缓存输入</dt><dd>{format(request.input, '未知')}</dd></div>
                <div><dt>输出</dt><dd>{format(request.output, '未知')}</dd></div>
                <div><dt>缓存读取</dt><dd>{format(request.cache_read, '未知')}</dd></div>
                <div><dt>缓存写入</dt><dd>{format(request.cache_write, '未知')}</dd></div>
                <div><dt>缓存命中率</dt><dd>{rate(hitRate(inputBreakdown(request)))}</dd></div>
                <div><dt>费用估算</dt><dd>{money(request.cost_usd, '未知')}</dd></div>
              </dl>
              <div class="request-diagnostics">
                <p><b>本地前缀</b> · {diagnostics?.observation === 'payload' && diagnostics.comparison
                  ? comparisons[diagnostics.comparison] ?? '变化未知' : '未观测'}{#if diagnostics?.reason}{` · ${reasons[diagnostics.reason] ?? '原因未知'}`}{/if}</p>
                {#if diagnostics?.observation === 'payload'}
                  <p>条目数 · 本次 {format(diagnostics.current_items, '未知')}{#if diagnostics.previous_items != null}{` · 上次 ${format(diagnostics.previous_items)} · 共同 ${format(diagnostics.matching_items, '未知')}`}{/if}</p>
                {/if}
                {#if diagnostics && (diagnostics.instructions_bytes != null || diagnostics.tools_bytes != null || diagnostics.history_bytes != null || diagnostics.project_bytes != null)}
                  <dl class="metrics request-metrics" aria-label="本地分段大小">
                    <div><dt>固定说明</dt><dd>{bytes(diagnostics.instructions_bytes)}</dd></div>
                    <div><dt>工具定义</dt><dd>{bytes(diagnostics.tools_bytes)}</dd></div>
                    <div><dt>历史前缀</dt><dd>{bytes(diagnostics.history_bytes)}</dd></div>
                    <div><dt>工程与选区</dt><dd>{bytes(diagnostics.project_bytes)}{#if diagnostics.project_overview}<small class="coverage">{overviews[diagnostics.project_overview]}</small>{/if}</dd></div>
                  </dl>
                {/if}
              </div>
            </li>
          {/each}
        </ol>
      </details>
    {:else}<p class="subtle">发送一轮制作指令后，可在这里查看模型返回的用量。</p>{/if}
  </section>
  {#if traces.length}
    <section>
      <h3>制作追踪</h3>
      {#each traces as task (task.task_id)}
        {@const requests = records.filter(request => request.task_id === task.task_id)}
        <details class="trace">
          <summary>{purposes[task.mode] ?? task.mode} #{task.task_id} · {task.stop_reason ? stops[task.stop_reason] ?? task.stop_reason : '执行中'}</summary>
          <p>修订 {format(task.start_revision)} → {format(task.end_revision)} · {format(task.elapsed_ms)} 毫秒</p>
          <p>{requests.length} 次模型请求 · {task.tool_calls.length} 次工具调用 · {task.candidate_groups.length} 组候选</p>
          <p>输入 {format(sum(requests, 'input').value)} · 输出 {format(sum(requests, 'output').value)} · 费用 {money(sum(requests, 'cost_usd').value)}</p>
          {#if task.tool_calls.length}
            <ol class="requests">
              {#each task.tool_calls as tool}
                <li><strong>{tool.name}</strong>
                  <span>{toolStates[tool.state] ?? tool.state} · 修订 {tool.revision} · {format(tool.elapsed_ms)} 毫秒{tool.request_id != null ? ` · 请求 ${tool.request_id}` : ''}</span>
                  {#if tool.renders}<span>渲染 {tool.renders} 次 · {format(tool.render_ms)} 毫秒</span>{/if}
                </li>
              {/each}
            </ol>
          {/if}
          {#if task.candidate_groups.length}
            <ul class="requests" aria-label="候选改动组">
              {#each task.candidate_groups as group}
                <li><span>组 #{group.id} · {group.track ? `轨 #${group.track}` : '新轨道'}{group.clip ? ` · 片段 #${group.clip}` : ''} · {group.start}–{group.end} tick</span></li>
              {/each}
            </ul>
          {/if}
        </details>
      {/each}
    </section>
  {/if}
</dialog>

<style>
  section { display: grid; gap: 9px; padding-top: 12px; margin-top: 12px; border-top: 1px solid var(--line); }
  section > button { justify-self: start; }
  dl, dd, p { margin: 0; }
  .subtle, small, dt { color: var(--subtle); }
  .metrics { display: grid; grid-template-columns: repeat(auto-fit, minmax(138px, 1fr)); gap: 8px 14px; }
  .metrics dt { font-size: 12px; }
  dd { font-variant-numeric: tabular-nums; overflow-wrap: anywhere; }
  .coverage { display: block; }
  summary { cursor: pointer; }
  pre, .context-text { white-space: pre-wrap; overflow-wrap: anywhere; max-height: 200px; overflow: auto; }
  .requests { list-style: none; margin: 6px 0 0; padding: 0; max-height: 220px; overflow: auto; }
  li { display: grid; gap: 2px; padding-block: 6px; border-top: 1px solid var(--line); overflow-wrap: anywhere; }
  li span { font-size: 12px; }
  .request-records { max-height: min(360px, 55dvh); }
  .request-records li { gap: 6px; padding-block: 10px; }
  .request-meta { display: flex; flex-wrap: wrap; gap: 2px 10px; color: var(--subtle); }
  .request-metrics { grid-template-columns: repeat(auto-fit, minmax(76px, 1fr)); gap: 4px 10px; }
  .request-diagnostics { display: grid; gap: 3px; color: var(--subtle); font-size: 12px; }
  .request-diagnostics b { color: var(--ink); font-weight: 600; }
  .trace { min-width: 0; overflow-wrap: anywhere; }
  .trace > p { margin-top: 4px; color: var(--subtle); font-size: 12px; }
</style>
