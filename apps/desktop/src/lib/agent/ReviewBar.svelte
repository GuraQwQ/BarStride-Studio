<script lang="ts">
  import type { Snippet } from 'svelte';
  import { auditionSource, barSpan } from '../studio';
  import type { Candidate, Snapshot, StudioAction, Timeline, Transport } from '../studio';
  import BrandMark from '../ui/BrandMark.svelte';
  import Icon from '../ui/Icon.svelte';
  import { hint } from '../ui/hint.svelte';

  let { candidate, audition, auditionSolo, transport, busy, timeline, onAct, onCompare, comparing = false, controls }: {
    candidate: Candidate;
    audition: Snapshot['audition'];
    auditionSolo: boolean;
    transport: Transport;
    busy: boolean;
    timeline: Timeline;
    comparing?: boolean;
    controls?: Snippet;
    onAct: (action: StudioAction) => void;
    onCompare: () => void;
  } = $props();

  const included = $derived(candidate.groups.filter(g => g.enabled).length);
  const canApply = $derived(!busy && candidate.fresh && included > 0);
  const canAudition = $derived(canApply && transport.deviceReady);
  const source = $derived(auditionSource(audition));
</script>

<section class="review-bar" aria-label="卷帘候选操作">
  <div class="review-meta">
    {#if audition}
      <BrandMark agent size={20} {audition} {transport} />
      {#if source === 'difference'}<span class="status-chip" role="status">{transport.playing ? '正在试听差分' : '差分已暂停'}</span>{/if}
    {/if}
    <strong>{barSpan(candidate.start, candidate.end, timeline)} · 已选 {included}/{candidate.groups.length} 组</strong>
    {#if !candidate.fresh}<span class="status-chip warning">需复核</span>{/if}
    {#if controls}{@render controls()}{/if}
  </div>
  <div class="review-actions">
    <div class="seg-group ab-group" role="group" aria-label="A/B 与差分试听">
      <button type="button" disabled={!canAudition} aria-pressed={source === 'original'}
        use:hint={{ title: '试听原版 (A)', detail: '播放应用修改前的当前工程片段以做对照', shortcut: 'Alt+A / Tab' }}
        onclick={() => onAct({ kind: 'audition', candidate: false })}>
        <span class="ab-tag mono">A</span>原版
      </button>
      <button type="button" disabled={!canAudition} aria-pressed={source === 'candidate'}
        use:hint={{ title: '试听候选 (B)', detail: '无缝试听 Agent 生成的候选修改效果', shortcut: 'Alt+B / Tab' }}
        onclick={() => onAct({ kind: 'audition', candidate: true })}>
        <span class="ab-tag mono">B</span>候选
      </button>
      <button type="button" disabled={!canAudition} aria-pressed={source === 'difference' && audition?.differenceMode === 'raw'}
        use:hint={{ title: '原始差分', detail: '以实际幅度播放 B − A，注意超满幅峰值' }}
        onclick={() => onAct({ kind: 'audition_difference', mode: 'raw' })}>原始差分</button>
      <button type="button" disabled={!canAudition} aria-pressed={source === 'difference' && audition?.differenceMode === 'enhanced'}
        use:hint={{ title: '增强差分', detail: '将差分峰值调到 −1.94 dBFS，便于辨认细节' }}
        onclick={() => onAct({ kind: 'audition_difference', mode: 'enhanced' })}>增强差分</button>
    </div>
    <button type="button" class="solo-btn mono" disabled={!canApply} aria-pressed={auditionSolo} aria-label="仅听改动轨"
      use:hint={{ title: '仅听改动轨', detail: '试听时独奏有改动的轨道，隔离其余背景轨', shortcut: 'S' }}
      onclick={() => onAct({ kind: 'set_audition_solo', enabled: !auditionSolo })}>S</button>
    {#if !comparing}
      <button type="button" class="act-btn"
        use:hint={{ title: '查看音符差异', detail: '进入双栏原版/候选对比视图逐条检查改动' }}
        onclick={onCompare}>
        <Icon name="diff" size={13} />差异
      </button>
    {/if}
    <span class="tool-sep" aria-hidden="true"></span>
    <button type="button" class="act-btn discard-btn" disabled={busy}
      use:hint={{ title: '放弃候选', detail: '放弃当前待审候选，工程保持原状' }}
      onclick={() => onAct({ kind: 'discard' })}>
      <Icon name="close" size={13} />放弃
    </button>
    <button type="button" class="primary act-btn" disabled={!canApply}
      use:hint={{ title: '应用修改', detail: '将勾选的候选改动整体提交到正式工程（可一键撤销）' }}
      onclick={() => onAct({ kind: 'accept' })}>
      <Icon name="check" size={13} />应用 {included} 组
    </button>
  </div>
</section>

<style>
  .review-actions .discard-btn { margin-left: 6px; }
  .review-actions .primary { margin-left: 5px; }
  .review-bar { flex: none; display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 4px 8px; min-height: 34px; padding: 4px 10px; border-bottom: 1px solid var(--selection-line); background: var(--glass-tint); backdrop-filter: blur(10px); color: var(--brand-text); animation: studio-pop-down 140ms var(--ease-out) backwards; transform-origin: top center; }
  .review-meta { display: flex; align-items: center; flex-wrap: wrap; gap: 5px 8px; min-width: 0; }
  .review-meta strong { font-size: 12px; white-space: nowrap; }
  .review-actions { display: flex; align-items: center; flex-wrap: wrap; min-width: 0; gap: 4px; margin-left: auto; }
  .review-actions button { min-height: 24px; font-size: 12px; white-space: nowrap; }
  .ab-group { flex-wrap: wrap; }
  .ab-group > button { min-height: 22px; padding: 1px 8px; }
  .ab-tag { font-size: 10.5px; font-weight: 700; opacity: 0.78; }
  .solo-btn { min-width: 26px; padding-inline: 6px; font-weight: 700; }
  .act-btn { display: inline-flex; align-items: center; gap: 4px; padding-inline: 8px; }
  @media (max-width: 1100px), (max-height: 640px) {
    .review-bar { padding: 4px 6px; gap: 4px; }
    .review-actions { gap: 3px; }
    .review-actions button { padding-inline: 5px; }
    .review-actions .tool-sep { display: none; }
  }
  .discard-btn:hover:enabled { color: var(--danger); border-color: color-mix(in srgb, var(--danger) 42%, transparent); background: color-mix(in srgb, var(--danger) 8%, transparent); }
</style>
