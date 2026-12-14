import type { AgentUsage } from './controls';

export interface TelemetrySummary {
  contextTokens: number | null;
  contextWindow: number | null;
  remaining: number | null;
  contextRatio: number | null;
  totalTokens: number | null;
  cacheHitRate: number | null;
  cacheCount: number;
  estimated: boolean;
}

function recorded(value: number | null | undefined): value is number {
  return typeof value === 'number' && Number.isFinite(value);
}

export function summarizeTelemetry(records: AgentUsage[]): TelemetrySummary {
  let last: AgentUsage | undefined;
  for (let index = records.length - 1; index >= 0; index -= 1) {
    const row = records[index];
    if (recorded(row.context_tokens) && recorded(row.context_window) && row.context_window > 0) {
      last = row;
      break;
    }
  }
  const contextTokens = last?.context_tokens ?? null;
  const contextWindow = last?.context_window ?? null;
  const remaining = contextTokens != null && contextWindow != null ? Math.max(0, contextWindow - contextTokens) : null;
  const contextRatio = contextTokens != null && contextWindow != null && contextWindow > 0
    ? Math.max(0, Math.min(1, contextTokens / contextWindow))
    : null;

  let total = 0;
  let hasAnyToken = false;
  let cacheRead = 0;
  let cacheTotal = 0;
  let cacheCount = 0;
  for (const row of records) {
    const parts = [row.input, row.output, row.cache_read, row.cache_write].filter(recorded);
    if (parts.length) {
      hasAnyToken = true;
      total += parts.reduce((sum, item) => sum + item, 0);
    }
    if (recorded(row.input) && recorded(row.cache_read) && recorded(row.cache_write)) {
      cacheCount += 1;
      cacheRead += row.cache_read;
      cacheTotal += row.input + row.cache_read + row.cache_write;
    }
  }

  return {
    contextTokens,
    contextWindow,
    remaining,
    contextRatio,
    totalTokens: hasAnyToken ? total : null,
    cacheHitRate: cacheTotal > 0 ? cacheRead / cacheTotal : null,
    cacheCount,
    estimated: Boolean(last?.estimated),
  };
}

export function formatCompactCount(value: number | null | undefined): string {
  if (!recorded(value)) return '—';
  if (value >= 1_000_000) return `${(value / 1_000_000).toFixed(1).replace(/\.0$/, '')}M`;
  if (value >= 10_000) return `${Math.round(value / 1000)}k`;
  if (value >= 1000) return `${(value / 1000).toFixed(1).replace(/\.0$/, '')}k`;
  return String(Math.round(value));
}

export function formatPercent(value: number | null | undefined): string {
  if (!recorded(value)) return '—';
  return `${Math.round(value * 100)}%`;
}
