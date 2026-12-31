<script lang="ts">
  import { assistText, t } from '../i18n.svelte';
  import { assistLabels, type PerceptionAssist, type PerceptionState } from './controls';
  import type { StudioAction } from '../studio';

  let { state: perception, assist, running, busy, threadId, audioAllowed, onAct }: {
    state: PerceptionState;
    assist: PerceptionAssist;
    running: boolean;
    busy: boolean;
    threadId: string;
    audioAllowed: boolean;
    onAct: (action: StudioAction) => Promise<boolean>;
  } = $props();

  const levels = Object.keys(assistLabels) as PerceptionAssist[];
  const hints = {
    off: '不自动取证，停用听音分析专属工具。原声输入仍需连接授权。',
    auto: '按子任务选档，冲突片段单独复查，结束后恢复。',
    light: '用本地时间、电平辅助试听，扒谱时先查逐音证据。',
    standard: '结合主旋律、低音和和弦估计，按需查拍点。',
    enhanced: '细查声部、备选音高和节奏变化，定位需要复听的区间。',
  };
  const reasons: Record<string, string> = {
    disabled: '连接未开启听音', no_clip: '尚无可听片段', isolated: '独立任务仅用本地证据',
    unsupported: '连接不支持音频', permission_changed: '听音授权已变更', audio_rejected: '服务拒收音频',
    music_input: '支持音乐输入', audio_input: '支持音频输入',
  };
  const issues: Record<string, string> = {
    voice: '主副声部', octave: '八度', inversion: '转位低音', harmony: '和弦',
    pitch: '音高', timing: '起音', weak: '弱信号', uncertain: '证据不足', none: '保留原判',
  };
  const tasks: Record<string, string> = {
    structure: '整曲结构', guide: '逐音参考', listening: '听感', rhythm: '节奏', harmony: '旋律与和声', transcription: '精细转录',
    check: '音高校验', verify: '局部复核', full: '综合分析', notes: '音符', spectrum: '频谱', measurement: '混音测量', general: '常规任务',
  };
  const sources: Record<string, string> = {
    time_map: '时间图', inspect_song_overview: '工程概览', inspect_routing: '路由',
    read_clip_notes: 'MIDI 音符', read_clip_notes_batch: 'MIDI 音符', analyze_harmony_and_scale: '和声与音阶',
    analyze_section_harmony: '段落和声', find_motif: '旋律动机', analyze_excerpt: '片段分析',
    analyze_rendered_audio: '渲染测量', analyze_mix: '混音测量', analyze_audio_clip: '音频分析',
    check_audio_hypotheses: '听辨核对', analyze_transcription: '音频转录分析', verify_transcription: '转录核对',
    compare_transcription: '参考与 MIDI 复核', match_timbre: '音色匹配与标定',
    compare_reference: '参考曲对比', inspect_plugin_parameters: '插件参数',
  };
  const task = $derived(perception.last_task ?? perception);
  const evidence = $derived([...new Set(task.sources?.map(key => sources[key]).filter(Boolean))]);

  let warning = $state(false);
  $effect(() => {
    if (!warning) return;
    const timer = setTimeout(() => warning = false, 6500);
    return () => clearTimeout(timer);
  });

  async function choose(value: PerceptionAssist) {
    if (busy || value === assist) return;
    const target = threadId;
    if (await onAct({ kind: 'agent_control', operation: { op: 'set_perception_assist', thread_id: target, value } })) {
      warning = target === threadId && value === 'off';
    }
  }
</script>

<section aria-label="音频辅助感知">
  <header>音频辅助感知<span>{running ? '下次任务生效' : '仅此会话'} · {audioAllowed ? '已授权听音' : '仅本地分析'}</span></header>
  <div class="levels" role="group" aria-label="音频辅助感知程度">
    {#each levels as level}
      <button type="button" aria-pressed={assist === level} aria-disabled={busy} title={hints[level]}
        onclick={() => choose(level)}>{assistText(assistLabels[level])}</button>
    {/each}
  </div>
  {#if warning && assist === 'off'}
    <p class="assist-tip" role="status">关闭后将停用针对 Agent 优化的音频分析与专属扒谱工具，可能明显降低听辨与修改准确度。</p>
  {/if}
  <p>{hints[assist]}</p>
  {#if task.effective}
    <div class="evidence" aria-live="polite">
      <strong>{perception.last_task ? '上次' : '本次'} · {assistText(assistLabels[task.effective])}</strong>
      <span>{task.model}</span>
      <p>{reasons[task.reason ?? ''] ?? '本地分析'}{#if task.audio_delivered} · 音频请求完成，听辨结果另验{#each task.delivered ?? [] as { excerpt }}
          {@const target = excerpt.mix ? (excerpt.track == null ? '主混音' : `轨道 ${excerpt.track} 独听`) : `片段 ${excerpt.clip}`}
          <span title={`${target} · ${excerpt.start}–${excerpt.end} tick`}>{excerpt.source === 'reference'
            ? (excerpt.stem || excerpt.role ? `分离试听 · ${excerpt.stem ?? excerpt.role}` : '原素材')
            : `${excerpt.source === 'original' ? '原版' : '候选'} · ${target}`}</span>{/each}
        {:else if task.can_listen} · 尚未发送音频{/if}</p>
      {#if task.tuning_review}
        {@const review = task.tuning_review}
        <details class="tuning-comparison">
          <summary>{t('调音复核')} · {t('推荐版本')} {t(review.selected === 'first' ? '首稿' : '修订稿')}</summary>
          <p>#{review.request.clip} · {t('小节')} {review.window.first_bar}–{review.window.last_bar} · +{review.request.at_s.toFixed(3)} s</p>
          <p>{review.request.reason}</p>
          {#each (['solo', 'mix'] as const) as key}
            {@const before = review.first[key]}
            {@const after = review.revision[key]}
            {#if before && after}
              <p>{t(key === 'solo' ? '独轨真峰值' : '总混真峰值')} {before.true_peak_dbtp.toFixed(2)} → {after.true_peak_dbtp.toFixed(2)} dBTP</p>
            {/if}
          {/each}
          {#if review.vote}<p>{t('模型复听')} · {review.vote.reason}</p>{/if}
          <p>{t(review.reason)}</p>
        </details>
      {/if}
      {#if task.precision && tasks[task.precision.kind]}
        <p>任务 · {tasks[task.precision.kind]}{task.precision.measure && task.precision.kind !== 'measurement' ? ' · 混音测量' : ''}{task.precision.uncertain ? ' · 证据较弱' : ''}</p>
      {/if}
      {#if task.precision?.steps?.length}
        <details>
          <summary>分段取证 · 最近 {task.precision.steps.length} 项</summary>
          {#each task.precision.steps as step}
            <p>{tasks[step.task] ?? step.task} · {assistText(assistLabels[step.level])}
              {#if issues[step.why]} · {issues[step.why]}{/if}
              {#if step.start_s != null && step.end_s != null} · {step.start_s.toFixed(2)}–{step.end_s.toFixed(2)} 秒{/if}
            </p>
          {/each}
        </details>
      {/if}
      {#if task.profile}
        <p>{({ builtin: '内置档案', connection: '连接档案', default: '默认策略' })[task.profile.source]} · 建议{assistText(assistLabels[task.profile.recommended])}
          {#if task.profile.benchmark} · {task.profile.benchmark.suite} {task.profile.benchmark.correct}/{task.profile.benchmark.total}{/if}
        </p>
      {/if}
      {#if evidence.length}<p>已查阅{evidence.map(label=>t(label)).join('、')}</p>{/if}
    </div>
  {/if}
</section>

<style>
  section { display: grid; gap: 6px; min-width: 0; font-size: 11px; color: var(--subtle); }
  header { display: flex; justify-content: space-between; padding-inline: 4px; font-weight: 600; }
  header span { font-weight: 400; }
  .levels { display: grid; grid-template-columns: repeat(5, minmax(0, 1fr)); gap: 2px; padding: 2px; background: var(--canvas); border-radius: 8px; }
  .assist-tip { padding: 8px 10px; background: var(--surface-hover); color: var(--ink); border-radius: 6px; border-inline-start: 3px solid var(--brand-text); box-shadow: 0 3px 9px #0002; }
  @media (prefers-reduced-motion: no-preference) {
    .assist-tip { animation: show-tip .16s ease-out; }
    @keyframes show-tip { from { opacity: 0; transform: translateY(4px); } }
  }
  button { border: 1px solid transparent; background: transparent; color: var(--subtle); min-height: 26px; padding: 2px; font-size: 12px; border-radius: 6px; }
  button:hover:enabled:not([aria-pressed="true"]):not([aria-disabled="true"]) { background: var(--surface-hover); color: var(--ink); }
  button[aria-disabled="true"] { opacity: 0.48; cursor: default; }
  .levels button[aria-pressed="true"] { border-color: var(--selection-line); color: var(--brand-text); background: var(--selection); font-weight: 600; }
  p { margin: 0 4px; line-height: 1.5; }
  .evidence { display: grid; grid-template-columns: auto minmax(0, 1fr); gap: 3px 8px; padding: 4px; }
  .evidence strong { color: var(--ink); font-weight: 600; }
  .evidence > span { text-align: right; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
  .evidence details { grid-column: 1 / -1; max-height: 112px; overflow: auto; }
  .tuning-comparison { overflow-wrap: anywhere; }
  .evidence summary { cursor: pointer; }
  .evidence p { grid-column: 1 / -1; margin: 0; }
  .evidence p span { margin-left: 4px; color: var(--brand-text); }
</style>
