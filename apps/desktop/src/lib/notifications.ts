import type { Snapshot, StudioAction } from './studio';

// 按线程比较，切换会话、恢复旧工程或轮询同一状态都不应触发提醒。
export function agentEvent(previous: Snapshot | null, next: Snapshot, action?: StudioAction) {
  if (!previous || previous.project.path !== next.project.path || action?.kind === 'cancel_agent'
    || action?.kind === 'restore_candidate' || (action?.kind === 'agent_control' && ['goal_pause','goal_cancel'].includes(action.operation.op))) return;
  const before = new Map(previous.conversations?.items.map(item => [item.id, item]));
  let finished = false;
  for (const item of next.conversations?.items ?? []) {
    const prior = before.get(item.id);
    if (!prior) continue;
    if (item.questionId && item.questionId !== prior.questionId) return 'question';
    if (item.hasPendingCandidate && !prior.hasPendingCandidate) return 'review';
    if (prior.running && !item.running && !item.questionId && !item.hasPendingCandidate) {
      if (item.id !== next.conversations?.activeId || (!next.conversation.error && !next.conversation.interrupted)) finished = true;
    }
  }
  if (next.candidate && !previous.candidate) return 'review';
  if (finished) return 'done';
}
