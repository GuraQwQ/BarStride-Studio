export type AgentMode = 'ask' | 'plan' | 'edit';

export type AgentSelection = { mode: AgentMode; connection: string; model: string; thinking: string };

export type AgentModel = {
  id: string; name: string; input?: ('text' | 'image' | 'audio')[]; reasoning?: boolean;
  thinkingLevels?: string[];
  contextWindow?: number; maxTokens?: number;
};

export type PerceptionProfile = {
  protocol: string; recommended: Exclude<PerceptionAssist, 'auto' | 'off'>;
  benchmark?: { suite: string; correct: number; total: number };
};
export type AgentConnection = {
  audioTransport?: 'wav' | 'typed-wav' | 'pcm16' | 'nested';
  perceptionProfiles?: Record<string, PerceptionProfile>;
  id: string; name: string; provider: string; model: string; thinking?: string; audioListening?: boolean;
  baseUrl?: string; protocol?: string; keyEnv?: string; keyFile?: string; providerModule?: string;
  input?: ('text' | 'image' | 'audio')[]; auth?: 'api-key' | 'oauth'; configured?: boolean;
  audioModels?: string[]; models?: (AgentModel | string)[]; storedKey?: boolean;
  contextWindow?: number | null; maxTokens?: number | null; reasoning?: boolean | null;
  providerOptions?: { project?: string; location?: string };
};

type ConnectionDraft = Omit<AgentConnection, 'id' | 'input'> & {
  id?: string; apiKey?: string; clearKey?: boolean; input?: AgentConnection['input'] | null;
};

export type AgentConnections = {
  connections: AgentConnection[]; defaultConnection?: string | null;
  providers: { id: string; name: string; oauth: boolean }[];
};

export type AgentConnectionRequest =
  | { op: 'list' }
  | { op: 'save'; connection: ConnectionDraft; makeDefault?: boolean }
  | { op: 'discover'; connection: ConnectionDraft }
  | { op: 'delete' | 'login' | 'logout' | 'set_default'; id: string }
  | { op: 'test' | 'test_audio'; id: string; model?: string; models?: string[] };

export type AgentUsage = {
  task_id?: number | null; request_id?: string | number | null;
  input?: number | null; output?: number | null; cache_read?: number | null; cache_write?: number | null;
  context_tokens?: number | null; context_window?: number | null; cost_usd?: number | null;
  provider: string; model: string; estimated?: boolean; purpose?: string;
  cache_diagnostics?: {
    observation: 'payload' | 'unobserved'; comparison?: 'first' | 'stable_prefix' | 'different';
    reason?: 'request_profile_changed' | 'tools_changed' | 'history_changed' | 'prefix_changed' | 'compaction'
      | 'reasoning_boundary' | 'cache_key_changed';
    matching_items?: number; previous_items?: number; current_items?: number;
    project_overview?: 'full' | 'summary';
    instructions_bytes?: number; tools_bytes?: number; history_bytes?: number; project_bytes?: number;
  } | null;
};

export type AgentTrace = {
  task_id: number; mode: string; goal_id?: number | null; start_revision?: number | null; end_revision?: number | null;
  elapsed_ms?: number | null; stop_reason?: string | null;
  tool_calls: { call_id: string; request_id?: string | number | null; name: string; state: string; revision: number;
    elapsed_ms?: number | null; renders: number; render_ms: number }[];
  candidate_groups: { id: number; clip?: number | null; track?: number | null; start: number; end: number }[];
};

export type AuthPrompt = {
  id: string;
  url?: string | null;
  prompt: { type: 'auth_url' | 'device_code' | 'clear' | 'text' | 'secret' | 'select' | 'manual_code';
    message?: string; code?: string; options?: ({ value: string; label?: string } | string)[]; placeholder?: string };
};

export type AgentPlan = {
  version: number; title: string;
  milestones: { title: string; action: string; section?: number; sections?: number[]; parts?: string[];
    arrangement_style?: ArrangementStyle; criterion: string;
    track_instrument?: { track: number; instrument: string };
    track_mix?: { track: number; db?: number | null; pan?: number | null };
    audio_plan?: { lanes: { title:string; track?:number; new_track?:string; operations:unknown[] }[] };
    midi_expression?: { clip: number; velocity_delta: number } }[];
  constraints: string[]; status: 'draft' | 'approved' | 'running' | 'done'; base_revision: number;
};

export type ArrangementStyle = 'sustained' | 'syncopated' | 'arpeggiated';
export type ArrangementPart = 'chords' | 'bass' | 'drums';
type RedoTarget = {section: number; name: string; part: ArrangementPart};

export const stopLabels: Record<string, string> = {
  completed: '已完成', cancelled: '已取消', error: '失败', timeout: '请求超时', token_budget: '用量预算已达',
  render_budget: '渲染预算已达', repeated_tool_failure: '工具连续失败', steered: '已应用制作调整', interrupted: '已中断',
  time_budget: '时长预算已达', cost_budget: '费用受限', no_progress: '无新进展',
};

type GoalBudgets = { one_step?: boolean; token_budget?: number; render_budget?: number; time_budget_ms?: number; cost_budget_usd?: number };
export type AgentGoal = {
  time_budget_ms?: number | null; cost_budget_usd?: number | null; elapsed_ms: number; cost_usd: number | null; known_cost_usd:number; cost_unknown: boolean;
  from_team?:boolean; unpriced_attempts:number; pending_attempts:number;
  delivery?: {revision:number;checkpoint:number;requests:number;attempts:number} | null;
  selection?: {connection?: string; model?: string}; one_step?: boolean;
  attempts: {peak_window?: [number,number,number]; selection?: {connection?: string; model?: string}; task_id: number; parent: number | null; milestone: number; elapsed_ms: number; tokens: number; renders: number;
    requests: number; cost_usd: number | null; known_cost_usd:number; cost_unknown: boolean; stop_reason: string | null}[];
  id: number; plan_version: number; title: string;
  status: 'running' | 'paused' | 'budget_limited' | 'await_review' | 'accepted' | 'cancelled' | 'conflict';
  resume_milestone?: number | null;
  checkpoints: {id: number; task_id: number | null; redo: {section: number; part: ArrangementPart} | null; parent?: number | null; milestone: number; label: string; title: string; base_revision: number; groups: number; evidence?: string; can_branch: boolean; redo_targets: RedoTarget[]}[];
  active_checkpoint?: number | null;
  completed: number; total: number; token_budget?: number | null; tokens_used: number; error?: string | null; review_open?: boolean;
  render_budget?: number | null; renders_used?: number; guidance?: string | null; protected_clips?: number[];
  steering?: { guidance?: string | null; protect_clip?: number | null } | null; excluded_groups?: string[];
};

export type AgentSettingsState = {
  running: boolean; operation?: string | null; error?: string | null;
  data?: (Partial<AgentConnections> & {id?: string | null; models?: AgentModel[]; ok?: boolean; model?: string; usage?: AgentUsage; status?: string; attached?: boolean; accepted?: boolean; control?: boolean | null; correct?: boolean | null; reported_received?: boolean | null; requests?: AgentUsage[]; comparison?: {model:string;correct?:number;elapsed_ms:number;input?:number|null;output?:number|null;cache_read?:number|null;cost_usd?:number|null;trials:{status:string}[]}[]}) | null;
  auth_prompt?: AuthPrompt | null;
};

export const assistLabels = { auto: '自动', off: '关闭', light: '轻度', standard: '标准', enhanced: '增强' };
export type PerceptionAssist = keyof typeof assistLabels;
type TuningPass = Record<'solo' | 'mix', { true_peak_dbtp: number; clipped_samples: number } | null>;

export type PerceptionTask = {
  tuning_review?: {
    request: { clip: number; at_s: number; reason: string };
    window: { first_bar: number; last_bar: number };
    first: TuningPass;
    revision: TuningPass;
    selected: 'first' | 'revision';
    reason: string;
    vote?: { reason: string } | null;
  };
  requested: PerceptionAssist;
  effective?: Exclude<PerceptionAssist, 'auto'> | null;
  model?: string | null;
  reason?: string | null;
  can_listen?: boolean | null;
  precision?: {
    kind: string; minimum: string; measure: boolean; uncertain?: boolean;
    parts?: { kind: string; level: Exclude<PerceptionAssist, 'auto'> }[];
    steps?: { task: string; level: Exclude<PerceptionAssist, 'auto'>; start_s?: number; end_s?: number; why: string }[];
  } | null;
  profile?: Pick<PerceptionProfile, 'recommended' | 'benchmark'> & { source: 'builtin' | 'connection' | 'default' };
  delivered_calls?: string[];
  audio_delivered?: boolean;
  delivered?: { call_id: string; excerpt: {
    source: 'original' | 'candidate' | 'reference'; role?: string | null; stem?: string;
    mix?: boolean; track?: number | null; clip?: number; start: number; end: number;
  } }[];
  sources?: string[];
};
export type PerceptionState = PerceptionTask & { next_requested?: PerceptionAssist; last_task?: PerceptionTask };

export type TeamMotif = {task:number; direction?:string};
export type TeamPart = {clip: number; motif?:TeamMotif|null; notes_per_bar?:number|null; vocals?:{track:number; source:number; labels:string[]; note_offset?:number; boundaries?:number[]}[]; first_bar?:number; last_bar?:number; replace?:boolean; allow_pan?:boolean; instruction?:string; depends_on?:number[]; controller?:string; choices?:string[]; role: 'melody' | 'chords' | 'bass' | 'drums' | 'mix' | 'expression' | 'instrument'};
type TeamSelection = {connection: string; model: string; thinking?: string};
export type MergePick = {version:string;task:number;window?:[number,number]};
type TeamLimits = {review_selection?:TeamSelection;batch_size?:number;render_budget?:number};
export type AgentControl =
  | {op:'team_start'; plan:TeamLimits & {revision:number; prompt:string; palette?:string; distinct_instruments?:boolean; review_audio?:boolean; auto_rework?:boolean; first_bar:number; last_bar:number; parts:TeamPart[]; selection:TeamSelection; token_budget:number}}
  | TeamLimits & {op:'team_resume'; id:string; title?:string; window?:[number,number]; append?:TeamPart[]; selection?:TeamSelection; redo?:number; motif?:TeamMotif; detach_motif?:boolean; guidance?:string; token_budget:number; clear_cost_budget?:boolean}
  | TeamLimits & {op:'team_rebase'; preview?:boolean; id:string; revision:number; refresh:number[]; preserve?:number[]; manual_priority?:number[]; selection?:TeamSelection; token_budget:number; clear_cost_budget?:boolean}
  | {op:'team_goal'; id:string}
  | {op:'team_cancel'; id:string; pause?:boolean}
  | {op:'team_stage';id:string;balance?:{tracks:number[];lead?:number;max_boost_db?:number;windows:[number,number][];restore_backing:boolean;render_budget:number}}
  | {op:'team_pin';id:string;version:string;pinned:boolean}
  | TeamLimits & MergePick & {op:'team_merge';id:string;additional:MergePick[];preview:boolean;title?:string;selection?:TeamSelection;token_budget:number;clear_cost_budget?:boolean}
  | {op:'team_restore'; id:string;version?:string}
  | {op:'team_lock';id:string;track:number;locked:boolean}
  | {op:'project_quota';tasks:number|null;tokens:number|null;reset:boolean}
  | { op: 'set_perception_assist'; thread_id: string; value: PerceptionAssist }
  | { op: 'thread_create'; title?: string }
  | { op: 'thread_select' | 'thread_delete'; id: string }
  | { op: 'thread_rename'; id: string; title: string }
  | { op: 'thread_pin'; id: string; pinned: boolean }
  | { op: 'plan_approve' | 'plan_execute'; version: number }
  | { op: 'plan_revise'; version: number; feedback: string }
  | ({ op: 'goal_start'; version: number } & GoalBudgets)
  | ({ op: 'goal_resume'; selection?: {connection: string; model: string; thinking?: string}; checkpoint?: number; arrangement_style?: ArrangementStyle } & GoalBudgets)
  | { op: 'goal_redo_part'; checkpoint: number; section: number; part: ArrangementPart; arrangement_style: ArrangementStyle }
  | { op: 'goal_steer'; guidance?: string; protect_clip?: number }
  | { op: 'goal_review'; checkpoint?: number }
  | { op: 'goal_pause' | 'goal_cancel' | 'compact' | 'connection_cancel' }
  | { op: 'answer' | 'auth_reply'; id: string; answer: string }
  | { op: 'auth_open'; id: string }
  | { op: 'connection'; request: AgentConnectionRequest };

export const agentModeNames: Record<AgentMode, string> = { ask: '问答', plan: '计划', edit: '编辑' };
export const thinkingLevels = [
  { value: '', label: '随连接', short: '默认', hint: '使用当前模型连接配置的默认思考级别' },
  { value: 'off', label: '关闭', short: '关闭', hint: '不启用扩展思考，直接生成回复' },
  { value: 'minimal', label: '极低', short: '极低', hint: '极轻推理开销，响应最快' },
  { value: 'low', label: '较低', short: '较低', hint: '轻量推理，适合局部微调与快速问答' },
  { value: 'medium', label: '中等', short: '中等', hint: '速度与音乐推理深度均衡' },
  { value: 'high', label: '较高', short: '较高', hint: '深度思考，适合多轨编排与和声设计' },
  { value: 'xhigh', label: '极高', short: '极高', hint: '最大推理预算，适合复杂全曲规划' },
] as const;

export type ThinkingStop = { value: string; label: string; short: string; hint: string; isConnectionDefault?: boolean };

export function availableThinkingLevels(model?: AgentModel, connection?: AgentConnection): ThinkingStop[] {
  const reasoningEnabled = model?.reasoning ?? connection?.reasoning;
  if (reasoningEnabled === false) {
    return [{ value: 'off', label: '关闭', short: '关闭', hint: '当前模型未启用推理能力' }];
  }
  const allowed = model?.thinkingLevels?.length ? new Set(model.thinkingLevels) : null;
  const connDefault = connection?.thinking || '';
  const defaultLabel = thinkingLevels.find(item => item.value === connDefault)?.label;
  return thinkingLevels
    .filter(item => item.value === '' || !allowed || allowed.has(item.value))
    .map(item => ({
      ...item,
      hint: item.value === '' && connDefault && defaultLabel
        ? `跟随连接默认（当前为「${defaultLabel}」）`
        : item.hint,
      isConnectionDefault: Boolean(connDefault && item.value === connDefault),
    }));
}

export function connectionModels(connection?: AgentConnection) {
  if (!connection) return [];
  const models = (connection.models ?? []).map(model => typeof model === 'string' ? { id: model, name: model } : model);
  if (connection.model && !models.some(model => model.id === connection.model)) {
    models.unshift({ id: connection.model, name: connection.model });
  }
  return models;
}
