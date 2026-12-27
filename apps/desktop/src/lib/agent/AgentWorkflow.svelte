<script lang="ts">
  import { t } from '../i18n.svelte';
  import type { Conversation, StudioAction } from '../studio';
  import { stopLabels, type AgentControl, type ArrangementStyle } from './controls';

  let { plan, selection, goal, pastGoals = [], question, selectedClip, pending, busy, running, onAct, onReview }: {
    selection: {connection: string; model: string; thinking?: string};
    plan: Conversation['plan']; goal: Conversation['goal']; pastGoals?: Conversation['past_goals']; question: Conversation['question'];
    selectedClip?: number;
    pending: boolean; busy: boolean; running: boolean;
    onAct: (action: StudioAction) => Promise<boolean>; onReview: () => void;
  } = $props();

  let answer = $state('');
  const questionId = $derived(question?.id);
  $effect(() => { if (questionId) answer = ''; });
  let feedback = $state('');
  let budget = $state<number>();
  let renderBudget = $state<number>();
  let seconds = $state<number>();
  let cost = $state<number>();
  let oneStep = $state(false);
  let switchModel = $state(false);
  const limits = $derived({one_step: oneStep, token_budget: budget, render_budget: renderBudget,
    time_budget_ms: seconds == null ? undefined : Math.round(seconds * 1000), cost_budget_usd: cost});
  const money = (usd: number, unknown: boolean) => unknown ? (usd ? '已知 $' + usd.toFixed(6) + '，部分未知' : '费用未知') : '$' + usd.toFixed(6);
  let checkpoint = $state('');
  const resumeAnchor = $derived(`${goal?.id}/${goal?.active_checkpoint}/${goal?.attempts.length}`);
  $effect(() => {
    if (resumeAnchor) {
      checkpoint = '';
      switchModel = false;
    }
  });
  let branchPoint = $state<number>();
  let arrangementStyle = $state<ArrangementStyle>('syncopated');
  let redoCheckpoint = $state<number>();
  let redoTarget = $state('');
  let redoStyle = $state<ArrangementStyle>('syncopated');
  let guidance = $state('');
  let protect = $state(false);
  const goalStatuses = {
    running: '执行中', paused: '已暂停', budget_limited: '已达预算', await_review: '待审查',
    accepted: '已采纳', cancelled: '已取消', conflict: '需要复核工程变更',
  };
  const planStatuses = { draft: '待批准', approved: '已批准', running: '执行中', done: '已执行' };
  const canResume = $derived(!goal?.from_team && (goal?.status === 'paused' || goal?.status === 'budget_limited' || goal?.status === 'conflict'));
  const goalActive = $derived(goal && !['accepted', 'cancelled'].includes(goal.status));
  const canProtect = $derived(selectedClip != null && !goal?.protected_clips?.includes(selectedClip));
  const branchPoints = $derived(goal?.checkpoints.filter(entry => entry.can_branch) ?? []);
  const redoPoints = $derived(goal?.checkpoints.filter(entry => entry.redo_targets.length) ?? []);
  const redoSource = $derived(redoPoints.find(entry => entry.id === redoCheckpoint) ?? redoPoints.find(entry => entry.id === goal?.active_checkpoint) ?? redoPoints.at(-1));
  const partNames = { chords: '和弦', bass: '贝斯', drums: '鼓组' };
  const styleNames: Record<ArrangementStyle, string> = { sustained: '长音铺底', syncopated: '切分伴奏', arpeggiated: '琶音伴奏' };

  const control = (operation: AgentControl) => onAct({ kind: 'agent_control', operation });
  async function respond(id: NonNullable<Conversation['question']>['id'], text: string) {
    if (text.trim() && await control({ op: 'answer', id, answer: text.trim() })) answer = '';
  }
  async function revise(version: number) {
    if (feedback.trim() && await control({ op: 'plan_revise', version, feedback: feedback.trim() })) feedback = '';
  }
  async function steer() {
    const protectClip = protect && canProtect ? selectedClip : undefined;
    if ((guidance.trim() || protectClip != null) && await control({
      op: 'goal_steer', guidance: guidance.trim() || undefined, protect_clip: protectClip,
    })) {
      protect = false;
      guidance = '';
    }
  }
</script>

{#snippet budgets(placeholder: string)}
  <label><input type="checkbox" bind:checked={oneStep} />完成下一步后暂停</label>
  <label>用量预算 <input type="number" min="1" step="1" {placeholder} bind:value={budget} /></label>
  <label>渲染预算 <input type="number" min="1" step="1" {placeholder} bind:value={renderBudget} /></label>
  <label>活跃秒数 <input type="number" min="0.001" step="0.001" {placeholder} bind:value={seconds} /></label>
  <label>美元预算 <input type="number" min="0.000001" step="any" {placeholder} bind:value={cost} /></label>
  {#if cost}<span class="state">按请求结算，单次可能超限。费用未知时停止续跑。</span>{/if}
{/snippet}

{#snippet timeline(item: NonNullable<Conversation['goal']>)}
  <ol class="checkpoints">
    {#each item.checkpoints as entry (entry.id)}
      {@const attempt = item.attempts.find(a => a.task_id === entry.task_id)}
      <li><strong>{entry.label}</strong><span>修订 {entry.base_revision} · {entry.groups} 组候选{entry.parent != null ? ` · 来自存档 #${entry.parent}` : ''}{entry.id === item.active_checkpoint ? ' · 制作位置' : ''}</span>
        {#if attempt}
          <span>任务 #{attempt.task_id} · {attempt.tokens} tokens · {(attempt.elapsed_ms / 1000).toFixed(2)} 秒 · {money(attempt.known_cost_usd, attempt.cost_unknown)}</span>
        {:else if entry.redo}
          <span>本地重做 · 段落 #{entry.redo.section} · {partNames[entry.redo.part]} · 未调用模型</span>
        {/if}
        {#if entry.evidence}<span>{entry.evidence}</span>{/if}
      </li>
    {/each}
  </ol>
{/snippet}

{#if plan}
  <section class="workflow" aria-label="制作计划">
    <header class="section-heading"><h2>{plan.title}</h2><span class="state">{planStatuses[plan.status] ?? plan.status} · 计划 V{plan.version}</span></header>
    <ol class="milestones">
      {#each plan.milestones as item}
        <li><strong>{item.title}{item.arrangement_style ? ` · ${styleNames[item.arrangement_style]}` : ''}</strong>
          {#if item.track_instrument}<span>轨道 #{item.track_instrument.track} · 音色 {item.track_instrument.instrument}</span>{/if}
          {#if item.track_mix}<span>轨道 #{item.track_mix.track}{item.track_mix.db == null ? '' : ` · ${item.track_mix.db} dB`}{item.track_mix.pan == null ? '' : ` · 声像 ${item.track_mix.pan}`}</span>{/if}
          {#each item.audio_plan?.lanes ?? [] as lane}
            <details><summary>音频 · {lane.title} · {lane.new_track ?? (lane.track ? '#' + lane.track : '原始轨道')} · {lane.operations.length} 项</summary>
              <code style="overflow-wrap:anywhere">{JSON.stringify(lane.operations)}</code>
            </details>
          {/each}
          {#if item.midi_expression}<span>段落 #{item.section} · 片段 #{item.midi_expression.clip} · 力度 {item.midi_expression.velocity_delta > 0 ? '+' : ''}{item.midi_expression.velocity_delta}</span>{/if}
          {#if item.criterion}<span>{item.criterion}</span>{/if}
        </li>
      {/each}
    </ol>
    {#if plan.constraints.length}
      <details><summary>制作约束</summary><ul>{#each plan.constraints as constraint}<li>{constraint}</li>{/each}</ul></details>
    {/if}
    {#if (plan.status === 'draft' || plan.status === 'approved') && !goalActive}
      <div class="actions">
        {#if plan.status === 'draft'}
          <button class="primary" type="button" disabled={busy || running} onclick={() => control({ op: 'plan_approve', version: plan.version })}>批准计划</button>
        {:else}
          <button class="primary" type="button" disabled={busy || running || pending} onclick={() => control({ op: 'plan_execute', version: plan.version })}>按计划生成候选</button>
        {/if}
      </div>
      {#if plan.status === 'approved'}
        <form class="actions" onsubmit={event => {
          event.preventDefault();
          if (plan) void control({ op: 'goal_start', version: plan.version, ...limits });
        }}>
          {@render budgets("可选")}
          <button type="submit" disabled={busy || running || pending}>按阶段执行</button>
        </form>
      {/if}
      <form class="actions feedback" onsubmit={event => { event.preventDefault(); if (plan) void revise(plan.version); }}>
        <input aria-label="计划修改意见" placeholder="输入计划修改意见" maxlength="4000" bind:value={feedback} />
        <button type="submit" disabled={busy || running || !feedback.trim()}>修订计划</button>
      </form>
    {/if}
  </section>
{/if}

{#if goal}
  <section class="workflow" aria-label="制作目标">
    <header class="section-heading"><h2>{goal.title}</h2><span class="state" class:is-running={goal.status === 'running'}>{goalStatuses[goal.status] ?? goal.status}</span></header>
    <p class="state">里程碑 {goal.completed} / {goal.total} · {goal.tokens_used.toLocaleString('zh-CN')} tokens{goal.token_budget ? ' / ' + goal.token_budget.toLocaleString('zh-CN') : ''}</p>
    {#if goal.unpriced_attempts}<p class="state">未报价任务 {goal.unpriced_attempts} · 待结算 {goal.pending_attempts}</p>{/if}
    <p class="state">活跃 {(goal.elapsed_ms / 1000).toFixed(2)}{goal.time_budget_ms ? ' / ' + goal.time_budget_ms / 1000 : ''} 秒 · {money(goal.known_cost_usd, goal.cost_unknown)}{goal.cost_budget_usd ? ' / $' + goal.cost_budget_usd : ''}</p>
    {#if goal.status === 'accepted' && goal.delivery}
      <p class="state">已确认交付 · 修订 #{goal.delivery.revision}（存档 #{goal.delivery.checkpoint}，共 {goal.delivery.requests} 次请求）</p>
    {/if}
    {#if goal.attempts.length}
      <details>
        <summary>执行与重试记录（{goal.attempts.length}）</summary>
        <ol class="checkpoints">
          {#each goal.attempts as a (a.task_id)}
            <li><strong>任务 #{a.task_id} · 里程碑 {a.milestone} · {a.stop_reason ? stopLabels[a.stop_reason] ?? a.stop_reason : '执行中'}</strong>
              {#if a.peak_window}<span>{a.peak_window[0]}–{a.peak_window[1]} tick · {a.peak_window[2].toFixed(2)} dBTP</span>{/if}
              {#if a.selection?.model}<span>{a.selection.connection} · {a.selection.model}</span>{/if}
              <span>{a.parent ? '来自存档 #' + a.parent : '起点'} · {a.requests} 次请求 · {a.tokens} tokens · 渲染 {a.renders} 次 · {(a.elapsed_ms / 1000).toFixed(2)} 秒 · {money(a.known_cost_usd, a.cost_unknown)}</span>
            </li>
          {/each}
        </ol>
      </details>
    {/if}
    {#if goal.render_budget != null || goal.renders_used}
      <p class="state">渲染 {goal.renders_used ?? 0}{goal.render_budget ? ` / ${goal.render_budget}` : ''} 次</p>
    {/if}
    {#if goal.error}<p class="error-text" role="alert">{goal.error}</p>{/if}
    {#if goal.steering}<p class="state" role="status">将在下一工具边界应用制作调整。</p>{/if}
    {#if goal.guidance}<p>制作要求 · {goal.guidance}</p>{/if}
    {#if goal.protected_clips?.length}<p class="state">受保护的片段 {goal.protected_clips.map(id => `#${id}`).join('、')}</p>{/if}
    {#if goal.excluded_groups?.length}
      <details><summary>因保护范围排除的改动组</summary><ul>{#each goal.excluded_groups as group}<li>{group}</li>{/each}</ul></details>
    {/if}
    {#if goal.checkpoints.length}
      <details open={canResume}>
        <summary>里程碑存档</summary>
        {@render timeline(goal)}
      </details>
    {/if}
    {#if goal.status === 'running'}
      <div class="actions"><button type="button" disabled={busy} onclick={() => control({ op: 'goal_pause' })}>暂停目标</button></div>
    {:else if canResume}
      {#if goal.status === 'conflict'}<p class="state">{goal.resume_milestone ? '确认后从第 ' + goal.resume_milestone + ' 步重新校验。' : '继续将重新校验存档。'}</p>{/if}
      <form class="actions" onsubmit={event => {
        event.preventDefault();
        const from = goal?.checkpoints.find(item => String(item.id) === checkpoint);
        void control({ op: 'goal_resume', checkpoint: from?.id, ...limits, selection: switchModel && selection.connection && selection.model ? selection : undefined });
      }}>
        {#if goal.checkpoints.length}
          <label>恢复位置 <select aria-label="恢复位置" bind:value={checkpoint}>
            <option value="">最近有效存档</option>
            {#each goal.checkpoints as item (item.id)}<option value={String(item.id)}>{item.label}</option>{/each}
          </select></label>
        {/if}
        {#if goal.selection?.model && !switchModel}
          <span>{goal.selection.connection} · {goal.selection.model}</span>
        {/if}
        {#if selection.connection && selection.model}
          <label><input type="checkbox" bind:checked={switchModel} />改用当前连接和模型继续 · {selection.connection} / {selection.model}</label>
        {/if}
        {@render budgets("沿用原预算")}
        <button class="primary" type="submit" disabled={busy || running}>{goal.status === 'conflict' ? '确认并继续' : '继续目标'}</button>
      </form>
    {:else if goal.status === 'await_review'}
      <div class="actions">
        {#if goal.review_open && pending}
          <button class="primary" type="button" disabled={busy} onclick={onReview}>审查这组候选</button>
        {:else}
          <button class="primary" type="button" disabled={busy || running} onclick={() => control({ op: 'goal_review' })}>生成审查候选</button>
        {/if}
      </div>
    {/if}
    {#if goal.status === 'await_review' && redoSource}
      <details>
        <summary>局部重做声部</summary>
        <form class="actions branch" onsubmit={async event => {
          event.preventDefault();
          const target = redoSource?.redo_targets.find(item => `${item.section}:${item.part}` === redoTarget);
          if (redoSource && target && await control({ op: 'goal_redo_part', checkpoint: redoSource.id,
            section: target.section, part: target.part, arrangement_style: redoStyle })) {
            redoCheckpoint = undefined;
            redoTarget = '';
            onReview();
          }
        }}>
          <label>重做起点 <select value={redoSource.id} onchange={event => {
            redoCheckpoint = Number(event.currentTarget.value);
            redoTarget = '';
          }}>
            {#each redoPoints as entry (entry.id)}<option value={entry.id}>{entry.label}</option>{/each}
          </select></label>
          <label>段落与声部 <select bind:value={redoTarget}>
            <option value="">选择声部</option>
            {#each redoSource.redo_targets as target}
              <option value={`${target.section}:${target.part}`}>{target.name} · {partNames[target.part]}</option>
            {/each}
          </select></label>
          <label>重做律动 <select bind:value={redoStyle}>
            <option value="sustained">长音铺底</option><option value="syncopated">切分伴奏</option><option value="arpeggiated">琶音伴奏</option>
          </select></label>
          <button type="submit" disabled={busy || running || !redoTarget}>局部重做选中项</button>
        </form>
      </details>
    {/if}
    {#if goal.from_team && goal.status==='conflict'}
      <p>请结束当前目标并回到协作，检查手改影响后再接续。</p>
    {:else if goal.status === 'conflict'}
      <div class="actions">
        {#each goal.checkpoints.filter(entry => entry.milestone === goal?.total) as entry (entry.id)}
          <button type="button" disabled={busy || running} onclick={() => control({op: 'goal_review', checkpoint: entry.id})}>复核 {entry.label}</button>
        {/each}
      </div>
    {/if}
    {#if goalActive && goal.status !== 'running' && branchPoints.length}
      <details>
        <summary>从存档创建编曲分支</summary>
        <form class="actions branch" onsubmit={event => {
          event.preventDefault();
          const from = branchPoints.find(entry => entry.id === branchPoint) ?? branchPoints.at(-1);
          if (from) void control({op: 'goal_resume', checkpoint: from.id, arrangement_style: arrangementStyle, ...limits});
        }}>
          <label>分支起点 <select bind:value={branchPoint}>
            <option value={undefined}>最近可分支的存档</option>
            {#each branchPoints as entry (entry.id)}<option value={entry.id}>{entry.label}</option>{/each}
          </select></label>
          <label>下一步律动 <select bind:value={arrangementStyle}>
            <option value="sustained">长音铺底</option><option value="syncopated">切分伴奏</option><option value="arpeggiated">琶音伴奏</option>
          </select></label>
          {@render budgets("沿用原预算")}
          <button type="submit" disabled={busy || running}>创建分支</button>
        </form>
      </details>
    {/if}
    {#if goal.status === 'running' || canResume}
      <details class="feedback">
        <summary>调整制作要求</summary>
        <form class="actions feedback" onsubmit={event => { event.preventDefault(); void steer(); }}>
          <input aria-label="更新制作要求" placeholder="例如保留原有鼓组" maxlength="400" bind:value={guidance} />
          {#if canProtect}<label><input type="checkbox" bind:checked={protect} />保护所选片段 #{selectedClip}</label>{/if}
          <button type="submit" disabled={busy || !!goal.steering || !(guidance.trim() || (protect && canProtect))}>应用调整</button>
        </form>
      </details>
    {/if}
    {#if goalActive}
      <button type="button" class="plain" disabled={busy} onclick={() => control({ op: 'goal_cancel' })}>{goal.from_team?t('结束当前目标并回到协作'):t('取消目标')}</button>
    {/if}
  </section>
{/if}

{#if pastGoals.length}
  <details class="workflow">
    <summary>目标历史 · {pastGoals.length}</summary>
    {#each [...pastGoals].reverse() as item (item.id)}
      <details class="archived">
        <summary>{item.title} · {goalStatuses[item.status] ?? item.status}</summary>
        {#if item.checkpoints.length}{@render timeline(item)}{/if}
      </details>
    {/each}
  </details>
{/if}

{#if question}
  {#key question.id}
    <section class="workflow question" aria-label="Agent 提问">
      <div class="question-meta" role="status">
        <strong>{question.async ? '异步提问' : '等待回答'}</strong>
        <small>{question.async ? '可继续独立分析' : '回答后继续'}</small>
      </div>
      <h2>{question.question}</h2>
      {#if question.options?.length}
        <div class="actions">
          {#each question.options as option}
            <button type="button" disabled={busy} aria-pressed={answer === option} onclick={() => answer = option}>{option}</button>
          {/each}
        </div>
      {/if}
      <form class="actions feedback" onsubmit={event => { event.preventDefault(); if (question) void respond(question.id, answer); }}>
        <input aria-label="回答 Agent" placeholder="输入回答" maxlength="4000" bind:value={answer} />
        <button class="primary" type="submit" disabled={busy || !answer.trim()}>发送回答</button>
      </form>
    </section>
  {/key}
{/if}

<style>
  .workflow { display: grid; justify-items: start; gap: 9px; margin-top: 16px; padding: 11px 12px; background: var(--panel); border: 1px solid var(--line); border-radius: 8px; min-width: 0; overflow-wrap: anywhere; animation: studio-fade-up 160ms var(--ease-out) both; }
  header { align-items: baseline; flex-wrap: wrap; width: 100%; }
  .state, li span { color: var(--subtle); font-size: 12px; }
  .state.is-running { display: inline-flex; align-items: center; gap: 6px; color: var(--brand-text); font-weight: 600; }
  .state.is-running::before { content: ''; width: 6px; height: 6px; border-radius: 50%; background: var(--focus); color: var(--focus); animation: studio-pulse 1.5s ease-in-out infinite, studio-ring 1.5s ease-out infinite; }
  p { margin: 0; }
  ol, ul { margin: 0; padding-inline-start: 20px; }
  li + li { margin-top: 5px; }
  li span { display: block; }
  summary { cursor: pointer; }
  .archived { margin-top: 5px; }
  .actions { display: flex; gap: 6px; flex-wrap: wrap; align-items: center; min-width: 0; }
  .actions label { display: flex; align-items: center; flex-wrap: wrap; gap: 4px; font-size: 12px; min-width: 0; }
  .actions input[type='number'] { width: 95px; }
  .actions select { min-width: 0; max-width: 100%; }
  .feedback { width: 100%; }
  .feedback input { min-width: 95px; flex: 1; }
  .feedback input[type='checkbox'] { min-width: auto; flex: none; }
  details.feedback > form { margin-top: 6px; }
  .branch { margin-top: 6px; }
  .question { border-color: var(--selection-line); animation: studio-fade-up 170ms var(--ease-out) both, studio-highlight 800ms var(--ease-out); }
  .question-meta { display: flex; flex-wrap: wrap; align-items: baseline; gap: 8px; color: var(--brand-text); font-size: 12px; }
  .question-meta small { color: var(--subtle); }
  .question button[aria-pressed="true"] { background: var(--selection); color: var(--brand-text); border-color: var(--selection-line); }
  .question button { height: auto; overflow-wrap: anywhere; white-space: normal; text-align: left; }
</style>
