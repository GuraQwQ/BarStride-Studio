<script lang="ts">
  import { useDisplay } from '../playback.svelte';
  import { t, assistText } from '../i18n.svelte';
  import { onDestroy, tick as afterUpdate } from 'svelte';
  import { cubicOut } from 'svelte/easing';
  import { fly } from 'svelte/transition';
  import type { Snippet } from 'svelte';
  import { isMotionReduced, motionDuration } from '../preferences';
  import { barNumber, barSpan, barStart, clipBarCount } from '../studio';
  import type { Clip, Conversation, ConversationSummary, Entry, Section, StudioAction, Timeline, Track } from '../studio';
  import ScriptReview from './ScriptReview.svelte';
  import TeamPanel from './TeamPanel.svelte';
  import AgentWorkflow from './AgentWorkflow.svelte';
  import PerceptionPicker from './PerceptionPicker.svelte';
  import { filterCommands, slashQuery } from './commands';
  import type { PaletteCommand } from './commands';
  import { agentModeNames, assistLabels, availableThinkingLevels, connectionModels, thinkingLevels } from './controls';
  import type { AgentConnections, AgentSelection } from './controls';
  import { parseMarkdown } from './markdown';
  import type { InlineNode } from './markdown';
  import { formatCompactCount, formatPercent, summarizeTelemetry } from './telemetry';
  import BrandMark from '../ui/BrandMark.svelte';
  import Icon from '../ui/Icon.svelte';
  import { hint } from '../ui/hint.svelte';

  type Anchor = NonNullable<Entry['target']>;
  type ScopeTarget = { kind: 'section'; sectionId: number } | { kind: 'clip'; trackId: number; clipId: number } | { kind: 'project' };
  type ProjectSummary = { name: string; source: string; end: number; preview?: Track[]; audioOnly: boolean; audition: { start:number; end:number } | null; bpm: number; meter: string; playing: boolean; canPlay: boolean };
  let { language = 'zh-CN', predictInput = false, showStarterPrompts = false, paletteShortcut = 'Ctrl+K', recoverable = false,
    conversation, clip, protectedTarget, trackNumber, tracks = [], profiles=[], section, sections, canCreate, pending, busy, timeline, selectedIds, docked = false,
    draft = $bindable(), useSelection = $bindable(), knownClips, agentSelection, agentConnections, review,
    limitReached = false, onLimits, activeThread, threadCommands = [], otherRunning, foreignCandidate, threadsOpen = false, projectSummary,
    onBindScope, onAct, onReview, onEditor, onAnchor, onSettings, onUsage, onPalette, onToggleThreads, onSelectThread, onTogglePlay }: {
    conversation: Conversation;
    clip: Clip | null;
    protectedTarget?: number;
    section: Section | null;
    sections: Section[];
    language?: 'zh-CN' | 'en';
    predictInput?: boolean;
    showStarterPrompts?: boolean;
    paletteShortcut?: string;
    recoverable?: boolean;
    trackNumber: number;
    tracks?: Track[];
    profiles?: import('../studio').InstrumentProfile[];
    canCreate: boolean;
    pending: boolean;
    busy: boolean;
    timeline: Timeline;
    selectedIds: number[];
    docked?: boolean;
    draft: string;
    useSelection: boolean;
    knownClips: ReadonlySet<number>;
    agentSelection: AgentSelection;
    agentConnections: AgentConnections;
    review?: Snippet;
    activeThread?: ConversationSummary;
    threadCommands?: PaletteCommand[];
    limitReached?: boolean;
    onLimits?: () => void;
    otherRunning?: ConversationSummary;
    foreignCandidate?: ConversationSummary;
    threadsOpen?: boolean;
    projectSummary?: ProjectSummary;
    onBindScope?: (target: ScopeTarget) => void;
    onToggleThreads?: () => void;
    onSelectThread?: (id: string) => void;
    onTogglePlay?: () => void;
    onAct: (action: StudioAction) => Promise<boolean>;
    onReview: () => void;
    onEditor: () => void;
    onAnchor: (anchor: Anchor) => void;
    onSettings: () => void;
    onUsage: () => void;
    onPalette?: () => void;
  } = $props();

  type StarterCard = { tag: string; title: string; prompt: string; mode?: AgentSelection['mode'] };
  const existingStarterCards = $derived<StarterCard[]>(language === 'en'
    ? [
        { tag: 'Draft', title: 'Write an 8-bar sketch', prompt: 'Write an 8-bar verse groove with drums, bass, chords, and a simple lead hook with clear dynamics.' },
        { tag: 'Variation', title: 'Develop bars 5–8', prompt: 'Keep the core motif and harmony, and write a brighter second-half variation with a clean turnaround.' },
        { tag: 'Mix', title: 'Diagnose balance & masking', prompt: 'Measure track loudness and mid-band masking, then propose a balanced fader and EQ calibration candidate.' },
        { tag: 'Polish', title: 'Refine rhythm & velocity', prompt: 'Refine the rhythm, note lengths, and velocity contour in the active scope so the lead stays clear.' },
      ]
    : [
        { tag: '起稿', title: '生成 8 小节编曲骨架', prompt: '写一段 8 小节编曲骨架，包含鼓组、贝斯、和弦与简洁主旋律，前后四小节有层次递进。' },
        { tag: '变奏', title: '保留动机写后半段变奏', prompt: '保留当前动机与和声骨架，改写后半段旋律与节奏细节，结尾留出自然收束。' },
        { tag: '混音诊断', title: '实测响度与频段平衡', prompt: '测量当前工程各轨响度与中频掩蔽情况，给出均衡的推子与基础效果校准候选。' },
        { tag: '选区修补', title: '细化律动与力度层次', prompt: '优化当前选区的音符时值、重音与力度层次，让律动更自然且不盖过主奏。' },
      ]);
  const emptyStarterCards = $derived<StarterCard[]>(language === 'en'
    ? [
        { tag: 'Draft', title: 'Write an 8-bar sketch', prompt: 'Write an 8-bar verse groove with drums, bass, chords, and a simple lead hook with clear dynamics.' },
        { tag: 'Chords', title: 'Lay down an 8-bar chord progression', prompt: 'Create a piano or electric piano track with an 8-bar warm chord progression with smooth voice leading and space for a melody.' },
        { tag: 'Groove', title: 'Build a drum & bass groove', prompt: 'Create drum and bass tracks with a tight 4-bar groove leaving clean rhythmic space between kick and bass.' },
        { tag: 'Plan', title: 'Plan song structure & arrangement', prompt: 'Plan the song sections, tempo, key, and core instrumentation for this new track, mapping the energy arc across sections.', mode: 'plan' },
      ]
    : [
        { tag: '起稿', title: '生成 8 小节编曲骨架', prompt: '写一段 8 小节编曲骨架，包含鼓组、贝斯、和弦与简洁主旋律，前后四小节有层次递进。' },
        { tag: '和声', title: '铺设 8 小节和弦进行', prompt: '新建钢琴或电钢轨，写一段 8 小节温暖流畅的和弦进行，声部连接自然并留出旋律空间。' },
        { tag: '律动', title: '搭建鼓组与贝斯律动', prompt: '新建鼓组与贝斯轨，写一段 4 小节扎实有律动的节奏骨架，底鼓与贝斯互相留白。' },
        { tag: '规划', title: '规划整曲结构与配器', prompt: '先为这首新歌规划段落结构、速度调性与主要配器分配，标出每段的能量变化。', mode: 'plan' },
      ]);
  const isEmptyProject = $derived(tracks.length === 0);
  const starterCards = $derived(isEmptyProject ? emptyStarterCards : existingStarterCards);

  const display = useDisplay();
  const overviewTracks = $derived(projectSummary?.audioOnly ? null : projectSummary?.preview ?? tracks);
  const duration = $derived(projectSummary?.end ?? 0);
  // 每格统计实际起音与音频片段覆盖，避免把音符密度误作输出电平。
  const overview = $derived.by(() => {
    if (docked || !duration || !overviewTracks) return '';
    const bins = new Uint32Array(80);
    const index = (at: number) => Math.min(bins.length - 1, Math.floor(at * bins.length / duration));
    for (const track of overviewTracks) for (const part of track.clips) {
      if (part.audio) {
        for (let i = index(part.start); i <= index(part.start + part.length - 1); i++) bins[i]++;
      } else for (const note of part.notes) bins[index(part.start + note.start)]++;
    }
    const max = Math.max(1, ...bins);
    return Array.from(bins, (value, i) => value ? `M${i * 2 + 1} 20v-${Math.ceil(19 * Math.sqrt(value/max))}` : '').join('');
  });

  type Turn = { id: number; pass?: number; request: Entry | null; entries: Entry[] };
  const turns = $derived.by(() => {
    const grouped: Turn[] = [];
    const byTask = new Map<number, Turn>();
    let latest: Turn | null = null;
    const passes = new Map<number,number>();
    const team = conversation.team;
    if (team) {
      let offset = 0;
      team.pass_usage.forEach((pass,index) => {
        for (const attempt of team.attempts.slice(offset, offset + pass.attempts)) passes.set(attempt.task,index+1);
        offset += pass.attempts;
      });
    }
    conversation.entries.forEach((entry, index) => {
      if (entry.role === 'user') {
        latest = { id: index, request: entry, entries: [] };
        byTask.set(index, latest);
        grouped.push(latest);
        return;
      }
      const pass = entry.task == null ? undefined : passes.get(entry.task);
      const turn = pass ? null : (entry.task == null ? null : byTask.get(entry.task)) ?? latest;
      if (turn) turn.entries.push(entry);
      else {
        const tail = grouped.at(-1);
        if (tail && !tail.request && tail.pass === pass && entry.role === 'activity'
            && tail.entries.at(-1)?.role === 'activity') tail.entries.push(entry);
        else grouped.push({ id: index, pass, request: null, entries: [entry] });
      }
    });
    return grouped;
  });
  let historyMode = $state(false);
  const showWork = $derived(!docked && pending && !!review && !historyMode && !conversation.question && !conversation.recovery);
  $effect(() => { if (!pending) historyMode = false; });
  const reviewTurn = $derived(pending ? turns.find(turn => turn.id === conversation.pendingTask)?.id ?? null : null);
  const selectedConnection = $derived(agentConnections.connections.find(connection => connection.id === agentSelection.connection)
    ?? agentConnections.connections.find(connection => connection.id === agentConnections.defaultConnection));
  const models = $derived(connectionModels(selectedConnection));
  const selectedModel = $derived(models.find(model => model.id === agentSelection.model));
  const running = $derived(conversation.running || conversation.goal?.status === 'running');
  const hasContext = $derived(Boolean(conversation.context?.has_history || conversation.entries.some(entry => entry.role === 'user')));
  const goalActive = $derived(Boolean(conversation.goal && !['accepted', 'cancelled'].includes(conversation.goal.status)));
  const telemetry = $derived(summarizeTelemetry(conversation.usage ?? []));
  const hasUsage = $derived(telemetry.totalTokens != null || telemetry.contextTokens != null);
  const assist = $derived(conversation.perception.next_requested ?? conversation.perception.requested);
  const assistLabel = $derived(assist === 'auto' && conversation.perception.effective && conversation.perception.requested === 'auto'
    ? `${t("自动")} · ${assistText(assistLabels[conversation.perception.effective])}` : assistText(assistLabels[assist]));
  const queuedAssist = $derived(running && assist !== conversation.perception.requested);
  const thinkingLabel = $derived(thinkingLevels.find(item => item.value === agentSelection.thinking)?.label ?? '随连接');
  const tips = [
    ['帮我写一段 J-pop 风格的 demo，副歌要有记忆点。', 'Write a J-pop demo with a memorable chorus.'],
    ['用八小节写一段温暖的 Neo Soul 和弦进行。', 'Write eight bars of warm neo-soul chords.'],
    ['写一段 120 BPM 的 House 律动，让底鼓和贝斯互相留白。', 'Build a 120 BPM house groove with space between the kick and bass.'],
    ['写一个两小节动机，在第四遍重复时换个结尾。', 'Write a two-bar motif and vary the ending on its fourth repeat.'],
    ['帮我创作一个从安静钢琴逐渐展开的电影配乐片段。', 'Score a short cinematic cue that grows out of quiet piano.'],
    ['给我一段轻快的 City Pop 贝斯，带一点切分。', 'Write a breezy city pop bass line with a touch of syncopation.'],
    ['写一段 D 小调的独奏旋律，句尾多留一点呼吸。', 'Compose a D minor solo melody with space at the end of each phrase.'],
    ['写一个六八拍的钢琴前奏，右手像水流一样起伏。', 'Write a piano intro in 6/8 with a flowing right hand.'],
    ['用干净的电吉他和弦写一段独立流行乐的主歌。', 'Draft an indie pop verse with clean electric guitar chords.'],
    ['先帮我规划一首两分钟的电子乐，标出每段的能量变化。', 'Plan a two-minute electronic track and map each section’s energy.'],
    ['做一个 Lo-fi 鼓点，让军鼓略微靠后。', 'Make a lo-fi drum pattern with a slightly late snare.'],
    ['写一段三拍子的弦乐，最后落在一个开放的和弦上。', 'Write a string passage in triple meter and land on an open chord.'],
    ['试试用五声音阶写一段问答式旋律。', 'Try a call-and-response melody using a pentatonic scale.'],
    ['设计一个从低通滤波逐渐打开的合成器铺底。', 'Design a synth pad with a slowly opening low-pass filter.'],
    ['帮我写一段适合循环的游戏场景音乐，首尾自然衔接。', 'Write a seamless loop for a game scene.'],
    ['用切分和弦和滑动贝斯做一段 UK Garage 风格的短曲。', 'Sketch a UK garage track with syncopated chords and gliding bass.'],
  ];
  let tipIndex = $state(Math.floor(Math.random() * tips.length));
  let insertedTip = $state('');
  const tip = $derived(tips[tipIndex][language === 'en' ? 1 : 0]);
  let dismissedPrediction = $state('');
  const suggestion = $derived(predictInput && !draft && !conversation.running && conversation.prediction !== dismissedPrediction
    ? conversation.prediction : null);

  function insertTip() {
    insertedTip = tip;
    fill(tip);
    tipIndex = (tipIndex + 1 + Math.floor(Math.random() * (tips.length - 1))) % tips.length;
  }

  const latestActivity = $derived.by(() => {
    for (let i = conversation.entries.length - 1; i >= 0; i--) {
      const entry = conversation.entries[i];
      if (entry.role === 'activity' && entry.text.trim()) return entry.text.trim();
      if (entry.role === 'user') break;
    }
    return '';
  });

  let history: HTMLDivElement;
  let composer: HTMLTextAreaElement;
  let menuSearchInput = $state<HTMLInputElement>();
  let slashList = $state<HTMLDivElement>();
  let mentionList = $state<HTMLDivElement>();
  let modeTrigger = $state<HTMLButtonElement>();
  let modelTrigger = $state<HTMLButtonElement>();
  let modeList = $state<HTMLDivElement>();
  let modelList = $state<HTMLDivElement>();
  let atBottom = $state(true);
  let menuOpen = $state(false);
  let menuSearch = $state('');
  let slashDismissed = $state(false);
  let activeMenuIndex = $state(0);
  let modeMenuOpen = $state(false);
  let modelMenuOpen = $state(false);
  let thinkingPulse = $state(false);
  let thinkingPulseTimer: ReturnType<typeof setTimeout> | undefined;
  let copiedKey = $state('');
  let copiedTimer: ReturnType<typeof setTimeout> | undefined;
  let caretPos = $state(0);
  let mentionDismissed = $state(false);
  let activeMentionIndex = $state(0);
  let smoothScrollingToBottom = false;
  let lastScrollTop = 0;

  const isEmptyLaunchpad = $derived(
    !docked
    && turns.length === 0
    && !pending
    && !running
    && !recoverable
    && !conversation.question
    && !conversation.goal
    && !conversation.plan
    && !conversation.recovery
    && !(conversation.scripts?.length),
  );

  function firstEnabledIndex<T extends { disabled?: boolean }>(items: T[]): number {
    return items.findIndex(item => !item.disabled);
  }

  function nextEnabledIndex<T extends { disabled?: boolean }>(items: T[], current: number, delta: 1 | -1): number {
    if (!items.length) return -1;
    const total = items.length;
    const start = current >= 0 && current < total ? current : (delta === 1 ? -1 : 0);
    for (let step = 1; step <= total; step++) {
      const idx = (start + delta * step + total * 2) % total;
      if (!items[idx]?.disabled) return idx;
    }
    return -1;
  }

  function scrollActiveOption(container: HTMLElement | undefined, index: number) {
    if (!container || index < 0) return;
    void afterUpdate().then(() => {
      const options = container.querySelectorAll<HTMLElement>('[role="option"]');
      options[index]?.scrollIntoView({ block: 'nearest' });
    });
  }

  onDestroy(() => {
    clearTimeout(thinkingPulseTimer);
    clearTimeout(copiedTimer);
  });

  const activeModelObj = $derived(selectedModel ?? models.find(item => item.id === selectedConnection?.model));
  const thinkingStops = $derived(availableThinkingLevels(activeModelObj, selectedConnection));
  const thinkingIndex = $derived.by(() => {
    const idx = thinkingStops.findIndex(stop => stop.value === agentSelection.thinking);
    return idx >= 0 ? idx : 0;
  });
  const currentThinkingStop = $derived(thinkingStops[thinkingIndex] ?? thinkingStops[0]);
  const thinkingProgress = $derived(thinkingStops.length > 1 ? (thinkingIndex / (thinkingStops.length - 1)) * 100 : 0);
  const thinkingTone = $derived.by(() => {
    const value = currentThinkingStop?.value ?? '';
    if (value === 'off') return 'off';
    if (value === 'minimal' || value === 'low') return 'light';
    if (value === 'high' || value === 'xhigh') return 'deep';
    return 'balanced';
  });

  function setThinkingByIndex(index: number) {
    const next = thinkingStops[Math.max(0, Math.min(thinkingStops.length - 1, index))];
    if (!next || next.value === agentSelection.thinking) return;
    agentSelection.thinking = next.value;
    thinkingPulse = false;
    clearTimeout(thinkingPulseTimer);
    requestAnimationFrame(() => {
      thinkingPulse = true;
      thinkingPulseTimer = setTimeout(() => { thinkingPulse = false; }, 220);
    });
  }

  async function copyMessage(key: string, text: string) {
    try {
      await navigator.clipboard?.writeText(text);
      copiedKey = key;
      clearTimeout(copiedTimer);
      copiedTimer = setTimeout(() => { if (copiedKey === key) copiedKey = ''; }, 1400);
    } catch {}
  }

  type MentionOption = { id: string; group: string; label: string; meta: string; target: ScopeTarget; disabled?: boolean };
  const mentionMatch = $derived.by(() => {
    const head = draft.slice(0, Math.min(caretPos, draft.length));
    const match = head.match(/(?:^|\s)@([^\s@]*)$/);
    if (!match) return null;
    const token = `@${match[1]}`;
    return { query: match[1].toLocaleLowerCase(), start: head.length - token.length, end: head.length };
  });
  const mentionOptions = $derived.by((): MentionOption[] => {
    const items: MentionOption[] = [];
    for (const sec of sections) {
      const start = barStart(sec.startBar, timeline);
      const end = barStart(sec.startBar + sec.bars, timeline);
      items.push({
        id: `section-${sec.id}`,
        group: '段落',
        label: sec.name || `段落 #${sec.id}`,
        meta: barSpan(start, end, timeline),
        target: { kind: 'section', sectionId: sec.id },
      });
    }
    tracks.forEach((track, index) => {
      if (track.kind !== 'midi') return;
      const trackTitle = track.name || `MIDI 轨 ${index + 1}`;
      for (const item of track.clips) {
        if (item.audio) continue;
        items.push({
          id: `clip-${item.id}`,
          group: '片段',
          label: trackTitle,
          meta: `${barSpan(item.start, item.start + item.length, timeline)} · ${item.notes.length} 音符`,
          target: { kind: 'clip', trackId: track.id, clipId: item.id },
        });
      }
    });
    items.push({ id: 'project-all', group: '范围', label: '整个工程', meta: '面向全曲协作', target: { kind: 'project' } });
    return items;
  });
  const filteredMentions = $derived.by(() => {
    if (!mentionMatch) return [];
    if (!mentionMatch.query) return mentionOptions;
    return mentionOptions.filter(item => `${item.label} ${item.meta} ${item.group}`.toLocaleLowerCase().includes(mentionMatch.query));
  });

  $effect(() => {
    if (!mentionMatch) mentionDismissed = false;
  });

  $effect(() => {
    if (!filteredMentions.length) {
      activeMentionIndex = -1;
    } else if (activeMentionIndex < 0 || activeMentionIndex >= filteredMentions.length || filteredMentions[activeMentionIndex]?.disabled) {
      activeMentionIndex = firstEnabledIndex(filteredMentions);
    }
  });

  function selectMention(option: MentionOption) {
    if (mentionMatch) {
      const before = draft.slice(0, mentionMatch.start);
      const after = draft.slice(mentionMatch.end);
      const nextDraft = `${before}${after.startsWith(' ') ? after.slice(1) : after}`;
      draft = nextDraft;
      caretPos = before.length;
      void afterUpdate().then(() => {
        if (composer) {
          composer.focus();
          composer.selectionStart = composer.selectionEnd = before.length;
        }
      });
    }
    mentionDismissed = false;
    onBindScope?.(option.target);
  }

  const modeChoices: { value: AgentSelection['mode']; label: string; desc: string }[] = [
    { value: 'edit', label: agentModeNames.edit, desc: '生成可试听审查的音乐修改候选' },
    { value: 'plan', label: agentModeNames.plan, desc: '先制定编曲与混音里程碑计划' },
    { value: 'ask', label: agentModeNames.ask, desc: '只分析工程和乐理，不修改工程' },
  ];
  const currentModelId = $derived(selectedModel?.id ?? selectedConnection?.model ?? '');
  const currentModelLabel = $derived(selectedModel?.name || selectedModel?.id || selectedConnection?.model || '选择模型');
  const modelChoices = $derived.by(() => {
    const list: { id: string; label: string; isDefault: boolean }[] = [];
    if (selectedConnection?.model) {
      const def = models.find(item => item.id === selectedConnection.model);
      list.push({ id: '', label: def?.name || selectedConnection.model, isDefault: true });
    }
    for (const model of models) {
      if (model.id === selectedConnection?.model) continue;
      list.push({ id: model.id, label: model.name || model.id, isDefault: false });
    }
    return list;
  });

  const inlineSlash = $derived(slashQuery(draft));
  const commandMenuVisible = $derived(menuOpen || (inlineSlash !== null && !slashDismissed));
  const mentionMenuVisible = $derived(Boolean(onBindScope && mentionMatch && !mentionDismissed && !commandMenuVisible));
  const activeQuery = $derived(menuOpen ? menuSearch : (inlineSlash ?? ''));

  const canSend = $derived(Boolean(draft.trim() && !running && !busy && !otherRunning && !conversation.question));
  const modePrefix = $derived(draft.trim().match(/^\/(ask|plan|edit)\s+([\s\S]+)$/i));
  const sendMode = $derived((modePrefix?.[1].toLowerCase() as AgentSelection['mode'] | undefined) ?? agentSelection.mode);
  const replacingForeign = $derived(Boolean(foreignCandidate && sendMode === 'edit'));
  const scope = $derived.by((): Anchor | null => {
    if (!useSelection) return null;
    if (section) {
      const start = barStart(section.startBar, timeline);
      return { clip: 0, track: 0, section: section.id, start, length: barStart(section.startBar + section.bars, timeline) - start };
    }
    if (!clip) return null;
    const selected = clip.notes.filter((note) => selectedIds.includes(note.id));
    if (!selected.length) return { clip: clip.id, track: trackNumber, start: clip.start, length: clip.length };
    const first = Math.min(...selected.map((note) => note.start));
    const last = Math.max(...selected.map((note) => note.start + note.length));
    return { clip: clip.id, track: trackNumber, start: clip.start + first, length: last - first, noteIds: selected.map(note => note.id) };
  });

  const promptHint = $derived(agentSelection.mode === 'ask' ? '询问当前工程或选区' : agentSelection.mode === 'plan' ? '描述要完成的制作目标'
    : scope?.section ? '描述想为这个段落写怎样的伴奏' : scope && clip?.notes.length ? '描述想怎样修改这个片段' : '描述想写的旋律或节奏');

  const statusBadge = $derived.by(() => {
    if (conversation.question) return { label: '待回复', tone: 'warning' as const };
    if (running) return { label: '运行中', tone: 'running' as const };
    if (pending || foreignCandidate) return { label: '待审查', tone: 'warning' as const };
    return { label: '就绪', tone: 'ready' as const };
  });

  const slashCommands = $derived.by((): PaletteCommand[] => {
    const items: PaletteCommand[] = [
      ...threadCommands,
      {
        id: 'mode-edit', group: '模式', label: '编辑模式', slash: '/edit', description: '生成可审查的音乐修改候选',
        keywords: 'edit 编辑 编曲 改音符', active: agentSelection.mode === 'edit',
        run: () => { agentSelection.mode = 'edit'; },
      },
      {
        id: 'mode-plan', group: '模式', label: '计划模式', slash: '/plan', description: '先梳理编曲与混音里程碑计划',
        keywords: 'plan 计划 方案 里程碑', active: agentSelection.mode === 'plan',
        run: () => { agentSelection.mode = 'plan'; },
      },
      {
        id: 'mode-ask', group: '模式', label: '问答模式', slash: '/ask', description: '只分析工程和乐理，不改动音符',
        keywords: 'ask 问答 分析 诊断', active: agentSelection.mode === 'ask',
        run: () => { agentSelection.mode = 'ask'; },
      },
      {
        id: 'thinking-fast', group: '思考', label: '快速响应', slash: '/fast', description: '将思考级别调为较低以加快回复',
        keywords: 'fast quick 低思考 快速', active: agentSelection.thinking === 'low',
        run: () => { agentSelection.thinking = 'low'; },
      },
      {
        id: 'thinking-deep', group: '思考', label: '深度思考', slash: '/think', description: '将思考级别调为较高以处理复杂编排',
        keywords: 'think high 深度思考 推理', active: agentSelection.thinking === 'high',
        run: () => { agentSelection.thinking = 'high'; },
      },
      {
        id: 'compact', group: '会话', label: '压缩上下文', slash: '/compact', description: '保留关键决策并释放上下文窗口',
        keywords: 'compact 压缩 清理 上下文', disabled: busy || running || Boolean(otherRunning) || !hasContext,
        run: () => { void onAct({ kind: 'agent_control', operation: { op: 'compact' } }); },
      },
      {
        id: 'stats', group: '会话', label: '用量与仪表盘', slash: '/stats', description: '查看 token 用量、缓存命中与请求轨迹',
        keywords: 'stats usage 用量 缓存 仪表盘',
        run: () => { onUsage(); },
      },
      {
        id: 'settings', group: '会话', label: '模型与连接设置', slash: '/settings', description: '配置模型提供方、密钥与音频听音',
        keywords: 'settings model 模型 连接 设置',
        run: () => { onSettings(); },
      },
    ];
    if (clip || section) {
      items.push({
        id: 'toggle-scope', group: '上下文', label: scope ? '切换为整个工程' : '绑定当前选区', slash: '/scope',
        description: scope ? '解除局部锚定，面向全曲协作' : '重新绑定当前选中的片段或段落',
        keywords: 'scope context 选区 范围 工程',
        run: () => { useSelection = !useSelection; },
      });
    }
    if (conversation.plan?.status === 'approved' && !goalActive && !pending && !foreignCandidate) {
      const version = conversation.plan.version;
      items.push({
        id: 'goal-start', group: '工作流', label: '按阶段执行计划', slash: '/goal',
        description: `启动计划 V${version} 的多阶段里程碑执行`,
        keywords: 'goal 里程碑 目标 执行', disabled: busy || running || Boolean(otherRunning),
        run: () => { void onAct({ kind: 'agent_control', operation: { op: 'goal_start', version } }); },
      });
    }
    if (onPalette) {
      items.push({
        id: 'open-palette', group: '工作区', label: '打开全局命令面板', shortcut: paletteShortcut,
        description: '检索播放、审查与工作区全部快捷操作', keywords: 'palette command 命令 面板',
        run: () => { onPalette(); },
      });
    }
    return items;
  });

  const filteredCommands = $derived(filterCommands(slashCommands, activeQuery));

  $effect(() => {
    if (inlineSlash === null) slashDismissed = false;
  });

  $effect(() => {
    if (!filteredCommands.length) {
      activeMenuIndex = -1;
    } else if (activeMenuIndex < 0 || activeMenuIndex >= filteredCommands.length || filteredCommands[activeMenuIndex]?.disabled) {
      activeMenuIndex = firstEnabledIndex(filteredCommands);
    }
  });

  function describe(anchor: Anchor) {
    if (anchor.section) {
      const section = sections.find(section => section.id === anchor.section);
      return section ? `${section.name} · ${barSpan(barStart(section.startBar, timeline), barStart(section.startBar + section.bars, timeline), timeline)}` : `原段落 · ${barSpan(anchor.start, anchor.start + anchor.length, timeline)}`;
    }
    if (!anchor.clip) return anchor.length ? `全曲${barSpan(anchor.start, anchor.start + anchor.length, timeline)}` : '整个工程';
    const track = tracks.find(item => item.clips.some(c => c.id === anchor.clip));
    return `${track?.name || `MIDI 轨 ${anchor.track}`} · 全曲${barSpan(anchor.start, anchor.start + anchor.length, timeline)}`;
  }

  function anchors(entry: Entry & { anchors?: Anchor[] }): Anchor[] {
    return entry.anchors?.length ? entry.anchors : entry.target ? [entry.target] : [];
  }

  function validAnchor(anchor: Anchor) {
    if (anchor.section) return sections.some(section => section.id === anchor.section);
    return anchor.clip === 0 ? !canCreate : knownClips.has(anchor.clip);
  }

  function newest(smooth = false) {
    if (history) {
      const remaining = history.scrollHeight - history.clientHeight - history.scrollTop;
      if (smooth && !isMotionReduced() && typeof history.scrollTo === 'function' && remaining >= 48) {
        smoothScrollingToBottom = true;
        lastScrollTop = history.scrollTop;
        history.scrollTo({ top: history.scrollHeight, behavior: 'smooth' });
      } else {
        smoothScrollingToBottom = false;
        history.scrollTop = history.scrollHeight;
        lastScrollTop = history.scrollTop;
      }
    }
    atBottom = true;
  }

  function handleHistoryScroll(currentTarget: HTMLDivElement) {
    const remaining = currentTarget.scrollHeight - currentTarget.clientHeight - currentTarget.scrollTop;
    if (smoothScrollingToBottom) {
      if (remaining < 48 || currentTarget.scrollTop < lastScrollTop - 2) {
        smoothScrollingToBottom = false;
      } else {
        lastScrollTop = currentTarget.scrollTop;
        return;
      }
    }
    lastScrollTop = currentTarget.scrollTop;
    atBottom = remaining < 48;
  }

  $effect(() => {
    if ((conversation.entries.length > 0 || pending || conversation.question || conversation.goal || conversation.plan) && atBottom) {
      void afterUpdate().then(() => newest(false));
    }
  });

  function closeMenus() {
    menuOpen = false;
    menuSearch = '';
    modeMenuOpen = false;
    modelMenuOpen = false;
    if (inlineSlash !== null) slashDismissed = true;
  }

  function executeCommand(command: PaletteCommand) {
    if (command.disabled) return;
    const wasInlineSlash = inlineSlash !== null;
    menuOpen = false;
    menuSearch = '';
    modeMenuOpen = false;
    modelMenuOpen = false;
    slashDismissed = false;
    if (wasInlineSlash) draft = '';
    command.run();
    composer?.focus();
  }

  function openPlusMenu() {
    modeMenuOpen = false;
    modelMenuOpen = false;
    menuOpen = !menuOpen;
    menuSearch = '';
    activeMenuIndex = firstEnabledIndex(filteredCommands);
    if (menuOpen) {
      void afterUpdate().then(() => {
        menuSearchInput?.focus();
        scrollActiveOption(slashList, activeMenuIndex);
      });
    }
  }

  function toggleModeMenu() {
    menuOpen = false;
    modelMenuOpen = false;
    modeMenuOpen = !modeMenuOpen;
    if (modeMenuOpen) {
      void afterUpdate().then(() => {
        modeList?.querySelector<HTMLButtonElement>('[aria-selected="true"], button')?.focus();
      });
    }
  }

  function toggleModelMenu() {
    menuOpen = false;
    modeMenuOpen = false;
    modelMenuOpen = !modelMenuOpen;
    if (modelMenuOpen) {
      void afterUpdate().then(() => {
        modelList?.querySelector<HTMLButtonElement>('[aria-selected="true"], button')?.focus();
      });
    }
  }

  function fitModelMenu(menu: HTMLElement) {
    const chat = menu.closest('.agent-chat')!;
    const anchor = menu.parentElement!;
    const resize = () => {
      const bounds = chat.getBoundingClientRect();
      const button = anchor.getBoundingClientRect();
      const above = button.top - bounds.top;
      const below = bounds.bottom - button.bottom;
      menu.classList.toggle('opens-down', below > above);
      menu.style.maxHeight = `${Math.max(above, below) - 16}px`;
      menu.style.width = `${Math.min(304, bounds.width - 20)}px`;
      menu.style.left = `${Math.min(0, bounds.right - button.left - menu.offsetWidth - 10)}px`;
    };
    const observer = new ResizeObserver(resize);
    observer.observe(chat);
    observer.observe(anchor);
    observer.observe(chat.querySelector('.composer-region')!);
    resize();
    return { destroy: () => observer.disconnect() };
  }

  function handleOptionListKey(event: KeyboardEvent, container: HTMLElement | undefined, onClose: () => void) {
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      onClose();
      return;
    }
    if (event.key === 'Enter') {
      const focused = document.activeElement;
      if (focused instanceof HTMLButtonElement && container?.contains(focused) && !focused.disabled) {
        event.preventDefault();
        event.stopPropagation();
        focused.click();
      }
      return;
    }
    if (event.key === ' ') {
      event.stopPropagation();
      return;
    }
    if (event.target instanceof HTMLInputElement || (event.key !== 'ArrowDown' && event.key !== 'ArrowUp')) return;
    const items = [...(container?.querySelectorAll<HTMLButtonElement>('button:not(:disabled)') ?? [])];
    if (!items.length) return;
    event.preventDefault();
    const index = items.indexOf(document.activeElement as HTMLButtonElement);
    const next = event.key === 'ArrowDown'
      ? (index + 1) % items.length
      : (index - 1 + items.length) % items.length;
    items[next]?.focus();
  }

  async function send(replace = false) {
    const trimmed = draft.trim();
    if (!trimmed || busy) return;

    // 行首斜杠命令直达执行，不把控制词发给模型
    const exactMatch = slashCommands.find(item => item.slash && item.slash === trimmed.toLowerCase());
    if (exactMatch) {
      if (!exactMatch.disabled) {
        draft = '';
        menuOpen = false;
        slashDismissed = false;
        exactMatch.run();
      }
      return;
    }
    if (running || otherRunning || conversation.question || (replacingForeign && !replace)) return;
    const effectiveMode = sendMode;
    const effectivePrompt = modePrefix ? modePrefix[2].trim() : trimmed;
    if (modePrefix) agentSelection.mode = effectiveMode;
    if (!effectivePrompt) return;

    const original = draft;
    const range = scope?.noteIds?.length ? {
      firstBar: barNumber(scope.start, timeline),
      lastBar: barNumber(scope.start + scope.length - 1, timeline),
      noteIds: scope.noteIds,
    } : {};
    const sent = await onAct({ kind: 'send', clip: scope?.clip || undefined, section: scope?.section, prompt: effectivePrompt, replace,
      mode: effectiveMode, connection: agentSelection.connection || undefined,
      model: selectedModel?.id, thinking: agentSelection.thinking || undefined, ...range });
    if (sent && draft === original) draft = '';
    if (sent) {
      dismissedPrediction = '';
      newest();
    }
  }

  function fill(prompt: string, nextMode?: AgentSelection['mode']) {
    if (nextMode) agentSelection.mode = nextMode;
    draft = prompt;
    composer?.focus();
  }

  function example() {
    if (!clip?.notes.length) fill('请在当前 MIDI 片段写一段 D 小调旋律，节奏留些空隙。', 'edit');
    else if (clipBarCount(clip.start, clip.length, timeline) >= 3) fill('把这个 MIDI 片段第 2–3 小节的音符升高两个半音，保留节奏。', 'edit');
    else fill('把这个 MIDI 片段第 1 小节的音符升高两个半音，保留节奏。', 'edit');
  }

  function chooseConnection(id: string) {
    agentSelection.connection = id;
    agentSelection.model = '';
    agentSelection.thinking = '';
  }

  function handleMenuKey(event: KeyboardEvent) {
    if (!commandMenuVisible) return false;
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      const next = nextEnabledIndex(filteredCommands, activeMenuIndex, 1);
      if (next >= 0) {
        activeMenuIndex = next;
        scrollActiveOption(slashList, next);
      }
      return true;
    }
    if (event.key === 'ArrowUp') {
      event.preventDefault();
      const next = nextEnabledIndex(filteredCommands, activeMenuIndex, -1);
      if (next >= 0) {
        activeMenuIndex = next;
        scrollActiveOption(slashList, next);
      }
      return true;
    }
    if (event.key === 'Escape') {
      event.preventDefault();
      closeMenus();
      composer?.focus();
      return true;
    }
    if ((event.key === 'Enter' && !event.shiftKey) || event.key === 'Tab') {
      const picked = activeMenuIndex >= 0 ? filteredCommands[activeMenuIndex] : undefined;
      if (picked && !picked.disabled) {
        event.preventDefault();
        executeCommand(picked);
        return true;
      }
    }
    return false;
  }

  function syncComposerHeight() {
    if (!composer || typeof CSS !== 'undefined' && CSS.supports?.('field-sizing', 'content')) return;
    composer.style.height = 'auto';
    composer.style.height = `${Math.min(composer.scrollHeight, Math.round(window.innerHeight * 0.26))}px`;
  }

  $effect(() => {
    void draft;
    void afterUpdate().then(syncComposerHeight);
  });

  function insertNewline(textarea: HTMLTextAreaElement) {
    const start = textarea.selectionStart ?? draft.length;
    const end = textarea.selectionEnd ?? draft.length;
    draft = `${draft.slice(0, start)}\n${draft.slice(end)}`;
    void afterUpdate().then(() => {
      textarea.selectionStart = textarea.selectionEnd = start + 1;
      syncComposerHeight();
    });
  }

  function handleMentionKey(event: KeyboardEvent) {
    if (!mentionMenuVisible) return false;
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      const next = nextEnabledIndex(filteredMentions, activeMentionIndex, 1);
      if (next >= 0) {
        activeMentionIndex = next;
        scrollActiveOption(mentionList, next);
      }
      return true;
    }
    if (event.key === 'ArrowUp') {
      event.preventDefault();
      const next = nextEnabledIndex(filteredMentions, activeMentionIndex, -1);
      if (next >= 0) {
        activeMentionIndex = next;
        scrollActiveOption(mentionList, next);
      }
      return true;
    }
    if (event.key === 'Escape') {
      event.preventDefault();
      mentionDismissed = true;
      return true;
    }
    if ((event.key === 'Enter' && !event.shiftKey && !event.ctrlKey && !event.metaKey) || event.key === 'Tab') {
      const picked = activeMentionIndex >= 0 ? filteredMentions[activeMentionIndex] : undefined;
      if (picked && !picked.disabled) {
        event.preventDefault();
        selectMention(picked);
        return true;
      }
    }
    return false;
  }

  function syncCaret() {
    caretPos = composer?.selectionStart ?? draft.length;
  }

  function composerKey(event: KeyboardEvent) {
    if (event.isComposing) return;
    if (suggestion && !commandMenuVisible && !mentionMenuVisible) {
      if (event.key === 'Tab' && !event.shiftKey && !event.ctrlKey && !event.altKey && !event.metaKey) {
        event.preventDefault();
        fill(suggestion);
        return;
      }
      if (event.key === 'Escape') {
        dismissedPrediction = suggestion;
        return;
      }
    }
    if (inlineSlash !== null && !slashDismissed && handleMenuKey(event)) return;
    if (handleMentionKey(event)) return;
    if (event.key !== 'Enter') return;
    if (event.ctrlKey || event.metaKey) {
      event.preventDefault();
      insertNewline(event.currentTarget as HTMLTextAreaElement);
      return;
    }
    if (event.shiftKey || event.altKey) return;
    event.preventDefault();
    void send();
  }

  function onWindowPointerDown(event: PointerEvent) {
    const target = event.target as Element | null;
    if (menuOpen && !target?.closest('.slash-anchor')) {
      menuOpen = false;
      menuSearch = '';
    }
    if (modeMenuOpen && !target?.closest('.mode-anchor')) {
      modeMenuOpen = false;
    }
    if (modelMenuOpen && !target?.closest('.model-anchor')) {
      modelMenuOpen = false;
    }
  }
</script>

<svelte:window onpointerdown={onWindowPointerDown} />

{#snippet inlineNodes(nodes: InlineNode[])}
  {#each nodes as node}
    {#if node.kind === 'strong'}<strong>{node.text}</strong>{:else if node.kind === 'code'}<code class="mono">{node.text}</code>{:else}{node.text}{/if}
  {/each}
{/snippet}

<section class:docked class:empty-stage={isEmptyLaunchpad} class:with-starters={isEmptyLaunchpad && showStarterPrompts} class="agent-chat" aria-label="制作对话">
  {#if !docked}
    <header class="chat-heading section-heading">
      <div class="heading-left">
        {#if onToggleThreads}
          <button type="button" class="thread-toggle" aria-label="制作会话列表" aria-expanded={threadsOpen}
            aria-controls={threadsOpen ? 'thread-drawer' : undefined} title={threadsOpen ? '收起制作会话列表' : '展开制作会话列表'} onclick={onToggleThreads}>
            <svg aria-hidden="true" width="14" height="14" viewBox="0 0 14 14" fill="none">
              <rect x="1.5" y="2.2" width="11" height="9.6" rx="1.6" stroke="currentColor" stroke-width="1.25" />
              <path d={threadsOpen ? 'M5 2.5v9' : 'M4 2.5v9'} stroke="currentColor" stroke-width="1.25" />
              {#if threadsOpen}<rect x="1.9" y="2.6" width="2.8" height="8.8" rx="0.6" fill="currentColor" opacity="0.25" />{/if}
            </svg>
          </button>
        {/if}
        <h1 title={activeThread?.title}>{activeThread?.title ?? '制作对话'}</h1>
        <span class="heading-meta">{activeThread?.scopeHint || (scope ? describe(scope) : '整个工程')}</span>
      </div>
      {#if pending && review && !conversation.question && !conversation.recovery}
        <div class="seg-group review-tabs" role="group" aria-label="会话视图">
          <button aria-pressed={showWork} onclick={() => historyMode=false}>候选作品</button>
          <button aria-pressed={!showWork} onclick={() => historyMode=true}>制作记录</button>
        </div>
      {/if}
      {#if projectSummary && duration > 0 && (overview || projectSummary.audition || display.playing)}
        <button type="button" class="song-position" class:playing={display.playing} onclick={onEditor}
          aria-label={t(projectSummary.source) + ' · ' + t('从播放位置概览打开编辑器')}
          use:hint={{title:'播放位置', detail:projectSummary.audioOnly ? '显示试听范围，点击打开编辑器' : '显示起音分布与音频片段，点击打开编辑器'}}>
          <span>{t(projectSummary.source)}</span>
          <svg width="160" height="20" viewBox="0 0 160 20" aria-hidden="true">
            <path d="M0 19.5H160M40 0v20M80 0v20M120 0v20" stroke="var(--line)" />
            {#if projectSummary.audition}
              {@const range = projectSummary.audition}
              <rect x={160 * range.start / duration} width={160 * (range.end - range.start) / duration}
                height="20" fill="currentColor" opacity=".16"/>
            {/if}
            <path class="onsets" d={overview} stroke="currentColor" stroke-width="1.35"/>
            <path d="M1 0v20" transform={'translate(' + 158 * Math.min(1, Math.max(0, display.tick / duration)) + ' 0)'} stroke="var(--ink)" stroke-width="1.6"/>
          </svg>
        </button>
      {/if}
      {#if onPalette}
        <button type="button" class="palette-trigger" aria-label="打开全局命令面板"
          use:hint={{title:'打开全局命令面板',shortcut:paletteShortcut}} onclick={onPalette}>
          <Icon name="command" size={16}/>
          {#if paletteShortcut}<kbd class="mono">{paletteShortcut}</kbd>{/if}
        </button>
      {/if}
    </header>
  {/if}
  <div class="conversation-region">
    {#if showWork && review}<div class="review-work">{@render review()}</div>{/if}
    <div class="conversation-scroll" hidden={showWork} bind:this={history}
      onwheel={() => { smoothScrollingToBottom = false; }}
      onscroll={({ currentTarget }) => handleHistoryScroll(currentTarget)}>
      <div class="chat-column" class:empty-column={turns.length === 0 && !pending && !docked}>
        {#if turns.length === 0 && !pending}
          {#if docked}
            <div class="empty-chat compact-empty">
              <div class="dock-empty-head">
                <h2>{clip ? (clip.notes.length ? '微调当前 MIDI 片段' : '从空片段起草旋律') : canCreate ? '从这里开始制作' : '全曲协作制作'}</h2>
                <span class="dock-scope-meta">{scope ? describe(scope) : '整个工程'}</span>
              </div>
              <div class="starter-actions">
                {#if clip}
                  <button type="button" onclick={example}>{clip.notes.length ? '试试移调变奏' : '写 D 小调旋律'}</button>
                {:else if canCreate}
                  <button type="button" onclick={() => fill(starterCards[0].prompt, starterCards[0].mode ?? 'edit')}>起草 8 小节骨架</button>
                  <button type="button" disabled={busy} onclick={() => void onAct({ kind: 'create_first_clip' })}>新建 MIDI 片段</button>
                {/if}
                {#if !isEmptyProject}
                  <button type="button" onclick={() => fill(existingStarterCards[2].prompt, 'edit')}>混音诊断</button>
                  <button type="button" onclick={() => fill(existingStarterCards[3].prompt, 'edit')}>细化力度</button>
                {/if}
              </div>
            </div>
          {:else}
            <div class="launchpad">
              <div class="launch-mark" aria-hidden="true">
                <BrandMark size={40} agent />
              </div>
              <h2>{canCreate ? '从这里，开始下一段乐句。' : clip ? (clip.notes.length ? '继续雕琢当前乐段' : '从空片段起草旋律') : '选择片段，或从全曲出发'}</h2>
              {#if projectSummary}
                <div class="studio-context-pill" aria-label="当前工程概览">
                  <strong title={projectSummary.name}>{projectSummary.name}</strong>
                  <span class="ctx-sep" aria-hidden="true">·</span>
                  <span class="mono">{tracks.length} 条轨道</span>
                  <span class="ctx-sep" aria-hidden="true">·</span>
                  <span class="mono">{projectSummary.bpm} BPM {projectSummary.meter}</span>
                  {#if onTogglePlay && (!isEmptyProject || projectSummary.playing)}
                    <button type="button" class="pill-btn" disabled={busy || (!projectSummary.playing && !projectSummary.canPlay)} onclick={onTogglePlay}>
                      <Icon name={projectSummary.playing ? 'stop' : 'play'} size={11} />
                      <span>{projectSummary.playing ? '停止' : '试听'}</span>
                    </button>
                  {/if}
                  <button type="button" class="pill-btn" onclick={onEditor}>打开编辑器</button>
                </div>
              {/if}
              {#if showStarterPrompts}
                <div class="starter-grid" aria-label="快速起手模板">
                  {#each starterCards as card (card.tag)}
                    <button type="button" class="starter-card" disabled={busy} onclick={() => fill(card.prompt, card.mode ?? 'edit')}>
                      <span class="starter-tag">{card.tag}</span>
                      <strong>{card.title}</strong>
                    </button>
                  {/each}
                </div>
              {/if}
            </div>
          {/if}
        {/if}

        {#each turns as turn, turnIndex (turn.id)}
          {@const steps = turn.entries.filter((entry) => entry.role === 'activity' || entry.role === 'error')}
          {@const isActiveTurn = running && turnIndex === turns.length - 1}
          <article class="turn" class:team-turn={!!turn.pass}>
            {#if turn.request}
              <div class="user-block">
                <div class="user-message">
                  <div class="anchors">
                    {#each anchors(turn.request) as anchor}
                      {#if anchor.clip || anchor.length}<button class="context-chip" disabled={!validAnchor(anchor)} title={!validAnchor(anchor) ? '当前工程中已无法定位' : undefined} onclick={() => onAnchor(anchor)}>{describe(anchor)}</button>
                      {:else}<span class="context-chip">{describe(anchor)}</span>{/if}
                    {/each}
                  </div>
                  <div>{turn.request.text}</div>
                </div>
                <div class="msg-actions align-end">
                  <button type="button" class="msg-action action-icon" aria-label={copiedKey === `u-${turn.id}` ? '已复制' : '复制'}
                    use:hint={{title:copiedKey === `u-${turn.id}` ? '已复制' : '复制',detail:'复制这条消息的完整文本'}}
                    onclick={() => void copyMessage(`u-${turn.id}`, turn.request!.text)}>
                    <Icon name={copiedKey === `u-${turn.id}` ? 'check' : 'copy'} size={13}/>
                  </button>
                  <button type="button" class="msg-action action-icon" aria-label="编辑重填" use:hint={{title:'编辑重填',detail:'把这条消息放回输入框，编辑后再发送'}}
                    disabled={busy || running} onclick={() => fill(turn.request!.text)}><Icon name="pencil" size={13}/></button>
                </div>
              </div>
            {/if}
            {#if steps.length}
              <details class="step-details" open={isActiveTurn}>
                <summary>
                  {#if turn.pass}
                    {@const pass = conversation.team?.pass_usage[turn.pass - 1]}
                    <span class="pass-index mono">{String(turn.pass).padStart(2,'0')}</span>
                    <span class="pass-label" title={pass?.title ?? undefined}>{pass?.title || (pass?.kind === 'start' ? t('初次协作') : t('协作轮次'))}</span>
                  {/if}
                  {isActiveTurn ? `正在执行 · ${steps.length} 个步骤` : `已完成 ${steps.length} 个步骤`}{steps.some((step) => step.role === 'error') ? ' · 有错误' : ''}</summary>
                <ol class="step-timeline">
                  {#each steps as step, stepIndex}
                    {@const isStepActive = isActiveTurn && stepIndex === steps.length - 1 && step.role !== 'error'}
                    <li class:error-text={step.role === 'error'} class:step-error={step.role === 'error'} class:step-live={isStepActive}>
                      <span class="step-text">{step.text}</span>
                      {#each anchors(step) as anchor}
                        {#if anchor.clip || anchor.length}<button class="context-chip" disabled={!validAnchor(anchor)} onclick={() => onAnchor(anchor)}>{describe(anchor)}</button>{/if}
                      {/each}
                    </li>
                  {/each}
                </ol>
              </details>
            {/if}
            {#each turn.entries.filter((entry) => entry.role === 'assistant' || entry.role === 'result') as entry, entryIndex}
              <div class="response-block" class:with-avatar={entry.role === 'assistant'}>
                {#if entry.role === 'assistant'}<BrandMark agent size={22} />{/if}
                <div class="response" class:result={entry.role === 'result'}>
                  {#if entry.role === 'assistant'}
                    <div class="markdown">
                      {#each parseMarkdown(entry.text) as block}
                        {#if block.kind === 'paragraph'}
                          <p>{#each block.lines as line, lineIndex}{#if lineIndex > 0}<br />{/if}{@render inlineNodes(line)}{/each}</p>
                        {:else if block.ordered}
                          <ol>{#each block.items as item}<li>{@render inlineNodes(item)}</li>{/each}</ol>
                        {:else}
                          <ul>{#each block.items as item}<li>{@render inlineNodes(item)}</li>{/each}</ul>
                        {/if}
                      {/each}
                    </div>
                  {:else}
                    <span>{entry.text}</span>
                  {/if}
                  {#if anchors(entry).some((anchor) => anchor.clip || anchor.length)}
                    <div class="anchors response-anchors">
                      {#each anchors(entry) as anchor}
                        {#if anchor.clip || anchor.length}<button class="context-chip" disabled={!validAnchor(anchor)} onclick={() => onAnchor(anchor)}>{describe(anchor)}</button>{/if}
                      {/each}
                    </div>
                  {/if}
                </div>
                {#if entry.role === 'assistant'}
                  <div class="msg-actions">
                    <button type="button" class="msg-action action-icon" aria-label={copiedKey === `a-${turn.id}-${entryIndex}` ? '已复制' : '复制'}
                    use:hint={{title:copiedKey === `a-${turn.id}-${entryIndex}` ? '已复制' : '复制',detail:'复制这条消息的完整文本'}}
                    onclick={() => void copyMessage(`a-${turn.id}-${entryIndex}`, entry.text)}>
                      <Icon name={copiedKey === `a-${turn.id}-${entryIndex}` ? 'check' : 'copy'} size={13}/>
                    </button>
                  </div>
                {/if}
              </div>
            {/each}
            {#if turn.id === reviewTurn}
              {#if !docked && review && !conversation.question && !conversation.recovery}
                <button class="review-link" onclick={() => historyMode=false}>查看待审作品</button>
              {:else}<button class="review-link" onclick={onReview}>审查这组候选</button>{/if}
            {/if}
          </article>
        {/each}
        {#if !pending && !foreignCandidate && conversation.scripts?.length}
          <ScriptReview {conversation} {timeline} {tracks} busy={busy || running || !!otherRunning} {onAct} />
        {/if}
        {#if pending && reviewTurn === null}
          <div class="turn">
            {#if !docked && review && !conversation.question && !conversation.recovery}
                <button class="review-link" onclick={() => historyMode=false}>查看待审作品</button>
            {:else}<button class="review-link" onclick={onReview}>审查这组候选</button>{/if}
          </div>
        {/if}
        {#if recoverable && !running}
          {#if limitReached}
            <button class="restore-link" disabled={busy} onclick={onLimits}>查看候选上限</button>
          {:else}
            <button class="restore-link" disabled={busy} onclick={() => void onAct({kind: 'restore_candidate'})}>恢复上次待审候选</button>
          {/if}
        {/if}
        {#if running && !conversation.question}
          <div class="thinking-row" role="status" aria-live="polite">
            <BrandMark agent size={22} thinking listening={conversation.listening} />
            <span>{conversation.listening?.length ? '正在分析试听音频…' : latestActivity || '正在思考与处理制作请求…'}</span>
          </div>
        {/if}
        <TeamPanel reviewing={!!pending || !!recoverable} {conversation} {timeline} {tracks} {profiles} selection={{connection: selectedConnection?.id ?? '', model: currentModelId, thinking: agentSelection.thinking || undefined}}
          blocked={busy || running || !!otherRunning || pending || !!foreignCandidate} {onAct} />
        <AgentWorkflow selection={{connection: selectedConnection?.id ?? '', model: currentModelId, thinking: agentSelection.thinking || undefined}} plan={conversation.plan} goal={conversation.goal} pastGoals={conversation.past_goals} question={conversation.question}
          selectedClip={protectedTarget ?? clip?.id} pending={pending || Boolean(foreignCandidate)} {busy} running={running || Boolean(otherRunning)} onAct={onAct} onReview={onReview} />
        {#if conversation.recovery}
          {@const recovery = conversation.recovery}
          <div class="interrupted" role="status">
            <strong>{recovery.kind === 'interrupted' ? '任务已中断' : '上次未确认的候选已过期'}</strong>
            <span>{recovery.text}</span>
            {#if recovery.rangeChanged}<span>段落范围已变化，请重新选择后发起制作任务。</span>
            {:else if !recovery.anchorValid}<span>请先选择当前工程中的{recovery.section ? '段落' : '片段'}。</span>{/if}
            <button disabled={busy || running || Boolean(otherRunning) || recovery.rangeChanged || (!recovery.anchorValid && !(recovery.section ? section : clip))}
              onclick={() => void onAct({kind: 'resume_agent', clip: recovery.anchorValid || recovery.section ? undefined : clip?.id, section: recovery.anchorValid ? undefined : section?.id})}>
              {recovery.kind === 'interrupted' ? '继续任务' : '基于当前工程重新生成'}
            </button>
          </div>
        {/if}
      </div>
    </div>
    {#if !atBottom && !showWork}
      <button type="button" class="newest" transition:fly={{ y: 8, duration: motionDuration(150), easing: cubicOut }} aria-label="回到最新" use:hint={{title:'回到最新'}} onclick={() => newest(true)}><Icon name="chevron-down" size={16}/></button>
    {/if}
  </div>

  <div class="composer-region">
    <div class="composer-shell chat-column">
      {#if commandMenuVisible}
        <div class="slash-popover slash-anchor popover-up" role="listbox" aria-label="快捷命令">
          {#if menuOpen}
            <input class="slash-search" bind:this={menuSearchInput} bind:value={menuSearch} placeholder="搜索命令（如 /plan、/compact）"
              onkeydown={(event) => { handleMenuKey(event); }} />
          {/if}
          <div class="slash-list" bind:this={slashList}>
            {#if filteredCommands.length}
              {#each filteredCommands as command, index (command.id)}
                <button type="button" role="option" aria-selected={index === activeMenuIndex} class="slash-item"
                  class:active={index === activeMenuIndex} class:selected={command.active} disabled={command.disabled}
                  onmouseenter={() => { if (!command.disabled) activeMenuIndex = index; }}
                  onclick={() => executeCommand(command)}>
                  <span class="slash-main">
                    <span class="slash-label">{command.label}</span>
                    {#if command.slash}<span class="slash-cmd mono">{command.slash}</span>{/if}
                    {#if command.shortcut}<kbd class="slash-kbd mono">{command.shortcut}</kbd>{/if}
                  </span>
                  {#if command.description && !docked}<span class="slash-desc">{command.description}</span>{/if}
                </button>
              {/each}
            {:else}
              <p class="slash-empty">没有匹配的命令</p>
            {/if}
          </div>
        </div>
      {/if}

      {#if mentionMenuVisible}
        <div class="slash-popover mention-popover popover-up" role="listbox" aria-label="引用工程上下文">
          <div class="slash-list" bind:this={mentionList}>
            {#if filteredMentions.length}
              {#each filteredMentions as option, index (option.id)}
                <button type="button" role="option" aria-selected={index === activeMentionIndex} class="slash-item"
                  class:active={index === activeMentionIndex} disabled={option.disabled}
                  onmouseenter={() => { if (!option.disabled) activeMentionIndex = index; }}
                  onclick={() => selectMention(option)}>
                  <span class="slash-main">
                    <span class="mention-group">{option.group}</span>
                    <span class="slash-label">{option.label}</span>
                    <span class="slash-cmd mono">{option.meta}</span>
                  </span>
                </button>
              {/each}
            {:else}
              <p class="slash-empty">没有匹配的段落或轨道片段</p>
            {/if}
          </div>
        </div>
      {/if}

      <form class="composer" onsubmit={(event) => { event.preventDefault(); void send(); }}>
        {#if otherRunning || foreignCandidate}
          <div class="thread-notice" role="status">
            {#if otherRunning}<span>正在运行</span><button type="button" class="plain" title={otherRunning.title} onclick={() => onSelectThread?.(otherRunning.id)}>{otherRunning.title}</button>
            {:else if foreignCandidate}<span>候选待审查</span><button type="button" class="plain" title={foreignCandidate.title} onclick={() => onSelectThread?.(foreignCandidate.id)}>{foreignCandidate.title}</button>{/if}
          </div>
        {/if}
        {#if scope || clip || section}
          <div class="anchors composer-scope">
            {#if pending && !docked}<span class="scope-label">接下来修改</span>{/if}
            {#if scope}
              {@const label = describe(scope) + (scope.noteIds?.length ? ` · ${scope.noteIds.length} 个音符` : '')}
              <button class="context-chip" type="button" title={docked ? `定位上下文 · ${label}` : '定位上下文'} onclick={() => onAnchor(scope!)}>{label}</button>
            {:else}<span class="context-chip muted">整个工程</span>{/if}
            {#if clip || section}<button class="plain context-switch" type="button" onclick={() => { useSelection = !useSelection; }}>{scope ? '改为全部轨道' : '绑定当前选区'}</button>{/if}
          </div>
        {/if}

        <textarea id={docked ? 'dock-prompt' : 'agent-prompt'} aria-label="制作指令" bind:this={composer} bind:value={draft} rows="1" maxlength="4000"
          oninput={syncCaret} onclick={syncCaret} onkeyup={syncCaret}
          onkeydown={composerKey} placeholder={suggestion || (docked ? promptHint : `${t(promptHint)}${t('（/ 命令 · @ 引用上下文）')}`)}></textarea>

        {#if suggestion}
          <button type="button" class="suggestion" aria-label="接受预测输入" onclick={() => fill(suggestion!)}>Tab 填入</button>
        {/if}

        <div class="composer-bar">
          <div class="composer-left" aria-label="Agent 对话设置">
            <div class="slash-anchor">
              <button type="button" class="ghost-tool plus-btn" aria-label="命令与操作" aria-expanded={menuOpen} title="命令与模式菜单 (/)" disabled={busy} onclick={openPlusMenu}>
                <svg width="13" height="13" viewBox="0 0 14 14" fill="none" aria-hidden="true">
                  <path d="M7 2.5v9M2.5 7h9" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
                </svg>
              </button>
            </div>
            <div class="mode-anchor">
              <button type="button" class="ghost-tool mode-pill" bind:this={modeTrigger}
                aria-label="Agent 模式" aria-haspopup="listbox" aria-expanded={modeMenuOpen}
                title="切换问答、计划或编辑模式 (/ask /plan /edit)" disabled={running || busy}
                onclick={toggleModeMenu}>
                <span>{agentModeNames[agentSelection.mode]}</span>
                <svg class="chevron" width="10" height="10" viewBox="0 0 12 12" fill="none" aria-hidden="true">
                  <path d="M3 4.5L6 7.5l3-3" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" />
                </svg>
              </button>
              {#if modeMenuOpen}
                <div class="picker-popover mode-popover popover-up" bind:this={modeList} role="listbox" aria-label="选择 Agent 模式"
                  tabindex="-1" onkeydown={event => handleOptionListKey(event, modeList, () => { modeMenuOpen = false; modeTrigger?.focus(); })}>
                  {#each modeChoices as choice (choice.value)}
                    {@const selected = agentSelection.mode === choice.value}
                    <button type="button" role="option" aria-selected={selected} class="picker-option" class:selected
                      onclick={() => { agentSelection.mode = choice.value; modeMenuOpen = false; composer?.focus(); }}>
                      <span class="picker-main">
                        <strong>{choice.label}</strong>
                        {#if selected}
                          <svg class="check-icon" width="12" height="12" viewBox="0 0 12 12" fill="none" aria-hidden="true">
                            <path d="M2.5 6.3l2.3 2.3 4.7-5" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
                          </svg>
                        {/if}
                      </span>
                      <span class="picker-desc">{choice.desc}</span>
                    </button>
                  {/each}
                </div>
              {/if}
            </div>

            <div class="model-anchor">
              <button type="button" class="ghost-tool model-pill" bind:this={modelTrigger}
                aria-label="模型、思考与音频辅助感知" aria-haspopup="dialog" aria-expanded={modelMenuOpen}
                title={`${currentModelLabel} · 思考 ${t(thinkingLabel)} · 音频辅助感知 ${assistLabel}`}
                disabled={busy} onclick={toggleModelMenu}>
                <span class="model-name">{currentModelLabel}</span>
                {#if agentConnections.connections.length && agentSelection.thinking && !docked}
                  <span class="think-badge">{thinkingLabel}</span>
                {/if}
                <span class="pill-divider" aria-hidden="true"></span>
                <span class="assist-badge">{queuedAssist ? `${t("下次 ·")} ${assistText(assistLabels[assist])}` : docked ? assistText(assistLabels[assist]) : `音频辅助感知 · ${assistLabel}`}</span>
                <svg class="chevron" width="10" height="10" viewBox="0 0 12 12" fill="none" aria-hidden="true">
                  <path d="M3 4.5L6 7.5l3-3" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" />
                </svg>
              </button>
              {#if modelMenuOpen}
                <div class="picker-popover model-popover popover-up" bind:this={modelList} use:fitModelMenu role="dialog" aria-label="模型、思考与音频辅助感知"
                  tabindex="-1" onkeydown={event => handleOptionListKey(event, modelList, () => { modelMenuOpen = false; modelTrigger?.focus(); })}>
                  {#if !running && agentConnections.connections.length > 1}
                    <div class="picker-section">
                      <span class="picker-heading">连接</span>
                      <div class="chip-grid" role="group" aria-label="模型连接">
                        {#each agentConnections.connections as connection (connection.id)}
                          {@const active = selectedConnection?.id === connection.id}
                          <button type="button" class="picker-chip" aria-pressed={active}
                            onclick={() => chooseConnection(connection.id)}>
                            {connection.name || connection.id}
                          </button>
                        {/each}
                      </div>
                    </div>
                  {/if}

                  {#if !running && modelChoices.length}
                    <div class="picker-section">
                      <span class="picker-heading">模型{#if selectedConnection?.name && agentConnections.connections.length === 1} · {selectedConnection.name}{/if}</span>
                      <div class="picker-list" role="listbox" aria-label="对话模型">
                        {#each modelChoices as choice (choice.id || '__default__')}
                          {@const selected = (agentSelection.model === '' && choice.isDefault) || (agentSelection.model !== '' && agentSelection.model === choice.id) || (choice.isDefault && currentModelId === selectedConnection?.model && !agentSelection.model)}
                          <button type="button" role="option" aria-selected={selected} class="picker-option compact" class:selected
                            onclick={() => { agentSelection.model = choice.id; modelMenuOpen = false; composer?.focus(); }}>
                            <span class="picker-main">
                              <span class="picker-model-label">{choice.label}</span>
                              {#if selected}
                                <svg class="check-icon" width="12" height="12" viewBox="0 0 12 12" fill="none" aria-hidden="true">
                                  <path d="M2.5 6.3l2.3 2.3 4.7-5" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
                                </svg>
                              {/if}
                            </span>
                          </button>
                        {/each}
                      </div>
                    </div>
                  {/if}

                  {#if !running && selectedConnection}
                    <div class="picker-section thinking-section" data-tone={thinkingTone}>
                      <div class="thinking-head">
                        <span class="picker-heading">思考深度</span>
                        <span class="thinking-current" class:pulse={thinkingPulse}>{currentThinkingStop?.label ?? '随连接'}</span>
                      </div>
                      {#if thinkingStops.length > 1}
                        <div class="detent-slider" style:--progress={`${thinkingProgress}%`}>
                          <div class="detent-track" aria-hidden="true">
                            <div class="detent-fill"></div>
                          </div>
                          <div class="detent-dots" aria-hidden="true">
                            {#each thinkingStops as stop, index (stop.value)}
                              <span class="detent-dot" class:passed={index <= thinkingIndex} class:active={index === thinkingIndex}
                                class:conn-default={stop.isConnectionDefault}></span>
                            {/each}
                          </div>
                          <input type="range" class="detent-input" aria-label="思考深度"
                            min="0" max={thinkingStops.length - 1} step="1"
                            value={thinkingIndex}
                            aria-valuetext={`${currentThinkingStop?.label} · ${currentThinkingStop?.hint}`}
                            oninput={event => setThinkingByIndex(event.currentTarget.valueAsNumber)} />
                        </div>
                        <div class="detent-labels" style:--stops={thinkingStops.length}>
                          {#each thinkingStops as stop, index (stop.value)}
                            <button type="button" class="detent-label" class:active={index === thinkingIndex}
                              title={stop.hint} onclick={() => setThinkingByIndex(index)}>
                              {stop.short}
                            </button>
                          {/each}
                        </div>
                      {/if}
                      <p class="thinking-hint">{currentThinkingStop?.hint}</p>
                    </div>
                  {/if}
                  {#if activeThread}
                    <PerceptionPicker state={conversation.perception} {assist} {running} {busy} threadId={activeThread.id}
                      audioAllowed={selectedConnection?.audioListening === true} {onAct} />
                  {/if}
                  <div class="picker-footer">
                    <button type="button" class="picker-action" onclick={() => { modelMenuOpen = false; onSettings(); }}>
                      <svg width="13" height="13" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                        <circle cx="8" cy="8" r="2.4" stroke="currentColor" stroke-width="1.35" />
                        <path d="M8 1.8v1.6M8 12.6v1.6M1.8 8h1.6M12.6 8h1.6M3.6 3.6l1.1 1.1M11.3 11.3l1.1 1.1M12.4 3.6l-1.1 1.1M4.7 11.3l-1.1 1.1" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" />
                      </svg>
                      <span>管理模型与连接…</span>
                    </button>
                  </div>
                </div>
              {/if}
            </div>
          </div>

          <div class="submit-group">
            {#if conversation.running && conversation.goal?.status !== 'running'}
              <button type="button" class="stop-btn" disabled={busy} onclick={() => void onAct({ kind: 'cancel_agent' })}>停止任务</button>
            {:else}
              {#if (pending || foreignCandidate) && sendMode === 'edit'}
                {#if docked}<span class="command-hint">/ 命令 · @ 引用</span>{/if}
                <button type="button" class="replace-btn" disabled={!canSend} onclick={() => void send(true)}>替换候选</button>
              {/if}
              <button class="primary send-btn" type="submit" aria-label="发送" title="发送（Enter 发送 · Shift+Enter 或 Ctrl+Enter 换行）" disabled={!canSend || replacingForeign}>
                <svg width="13" height="13" viewBox="0 0 14 14" fill="none" aria-hidden="true">
                  <path d="M7 11.2V2.8M3.4 6.4L7 2.8l3.6 3.6" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" />
                </svg>
              </button>
            {/if}
          </div>
        </div>
      </form>

      {#if !docked && !running && !pending && !turns.length && (!draft || draft === insertedTip)}
        <button class="tip" type="button" aria-label="输入建议" disabled={busy} onclick={insertTip}>{tip}</button>
      {/if}
      <div class="telemetry-strip" aria-label="会话状态与上下文遥测">
        <div class="telemetry-left">
          {#if !agentConnections.connections.length && !running}
            <button type="button" class="plain setup-link" disabled={busy} onclick={onSettings}>设置模型</button>
          {:else}
          <span class="state-dot" class:running={statusBadge.tone === 'running'} class:warning={statusBadge.tone === 'warning'}>
            <i></i>{statusBadge.label}
          </span>
          {/if}
          {#if hasUsage}
            {#if !docked}
              <span class="ctx-meter" title={telemetry.contextTokens != null ? `已用 ${telemetry.contextTokens.toLocaleString('zh-CN')} / ${telemetry.contextWindow?.toLocaleString('zh-CN')}` : '尚未产生上下文记录'}>
                <span>上下文</span>
                <span class="ctx-track" aria-hidden="true"><i style:width={`${Math.round((telemetry.contextRatio ?? 0) * 100)}%`} class:high={(telemetry.contextRatio ?? 0) >= 0.75}></i></span>
                <span class="mono">剩余 {formatCompactCount(telemetry.remaining)}</span>
              </span>
            {:else if telemetry.remaining != null}
              <span class="ctx-compact mono" title="最近请求剩余上下文">剩余 {formatCompactCount(telemetry.remaining)}</span>
            {/if}
          {/if}
          {#if hasContext && !running && !busy && !docked}
            <button type="button" class="plain telemetry-compact-btn" class:urgent={(telemetry.contextRatio ?? 0) >= 0.75}
              title="压缩会话上下文（/compact）" onclick={() => void onAct({ kind: 'agent_control', operation: { op: 'compact' } })}>压缩会话</button>
          {/if}
        </div>
        <button type="button" class="telemetry-usage-btn" aria-label="用量与上下文" title="查看用量、缓存命中与请求诊断 (/stats)" onclick={onUsage}>
          {#if !hasUsage}
            <span>用量</span>
          {:else if docked}
            <span class="mono">{formatCompactCount(telemetry.totalTokens)}</span>
            <span>·</span>
            <span class="mono">{formatPercent(telemetry.cacheHitRate)}</span>
          {:else}
            <span>用量 <strong class="mono">{formatCompactCount(telemetry.totalTokens)}</strong></span>
            <span>缓存命中 <strong class="mono">{formatPercent(telemetry.cacheHitRate)}</strong></span>
          {/if}
          <svg width="10" height="10" viewBox="0 0 12 12" fill="none" aria-hidden="true">
            <path d="M3 7.5L6 4.5l3 3" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round" />
          </svg>
        </button>
      </div>

      {#if conversation.error}
        <p class="conversation-error" role="alert">{conversation.error}</p>
      {/if}
    </div>
  </div>
</section>

<style>
  .agent-chat { display: grid; grid-template-rows: auto minmax(0, 1fr) auto; height: 100%; min-height: 0; min-width: 0; background: var(--paper); }
  .docked { grid-template-rows: minmax(0, 1fr) auto; }
  .chat-heading { padding: 8px 16px; border-bottom: 1px solid var(--line-soft); background: var(--paper); }
  .heading-left { display: flex; align-items: center; gap: 8px; min-width: 0; }
  .heading-left h1 { flex: 0 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .thread-toggle { display: grid; place-items: center; flex: 0 0 26px; min-height: 26px; padding: 0; color: var(--subtle); border-color: transparent; background: transparent; }
  .thread-toggle:hover:enabled { color: var(--ink); background: var(--canvas); border-color: transparent; }
  .thread-notice { display: flex; align-items: center; gap: 4px; min-width: 0; color: var(--warning); font-size: 12px; }
  .thread-notice span { flex: none; }
  .thread-notice button { display: block; min-height: 24px; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; text-align: left; }
  .heading-meta { font-size: 12px; color: var(--subtle); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .palette-trigger { flex-shrink: 0; display: inline-flex; align-items: center; gap: 6px; min-height: 26px; padding: 2px 8px; font-size: 12px; color: var(--subtle); background: transparent; border-color: transparent; }
  .palette-trigger:hover:enabled { color: var(--ink); background: var(--canvas); border-color: transparent; }
  .palette-trigger kbd { font-size: 10.5px; color: var(--subtle); background: var(--canvas); border: 1px solid var(--line); border-radius: 4px; padding: 0 5px; }
  .review-tabs { flex:none; }
  .review-tabs button { min-height:28px; padding-inline:9px; }
  .review-work { position:absolute; inset:0; min-width:0; overflow:auto; }
  .conversation-region { position: relative; min-height: 0; }
  .conversation-scroll { height: 100%; overflow: auto; padding: 16px 18px; overscroll-behavior: contain; }
  .chat-column { width: min(100%, 720px); margin-inline: auto; }
  .empty-column :global(.team:not([open])) { justify-self:center; }
  .empty-column:has(:global(.team[open])) .launchpad { display:none; }
  .empty-stage:has(:global(.team[open])) .empty-column { align-content:start; }
  .empty-stage:has(:global(.team[open])) .composer-region { padding-bottom:12px; }
  .empty-column:has(:global(.team[open])) :global(.team > summary) { margin-inline:auto; width:fit-content; display:flex; }
  .empty-column:has(:global(.team[open])) :global(.team > .team-body) { max-width:100%; }
  .song-position { display:flex; gap:10px; align-items:center; padding:3px 9px; margin-left:auto; color:var(--subtle); background:var(--canvas); border-color:var(--line-soft); font-size:11.5px; flex:none; }
  .song-position.playing { color:var(--brand-text); }
  .song-position svg { display:block; }
  .turn.team-turn + .turn.team-turn { margin-top:2px; }
  .team-turn .step-details > summary { display:flex; padding:6px 8px; gap:10px; white-space:nowrap; }
  .pass-index { color:var(--brand-text); letter-spacing:.04em; font-size:11px; }
  .pass-label { flex:1; overflow:hidden; text-overflow:ellipsis; color:var(--ink); font-weight:550; }
  .team-turn .step-details[open] > summary { background:var(--selection); }
  .team-turn .step-timeline { margin:8px 0 14px 14px; }
  .empty-column { min-height: 100%; display: grid; align-content: center; }
  /* 空态启动台与底部输入框收紧为居中视觉整体，消除大屏纵向撕裂感 */
  .empty-stage .empty-column { align-content: end; }
  .empty-stage .conversation-scroll { padding-bottom: 14px; }
  .empty-stage .composer-region { padding-bottom: clamp(16px, 22vh, 210px); }
  .empty-stage.with-starters .composer-region { padding-bottom: clamp(14px, 14vh, 152px); }
  @media (max-height: 600px) {
    .empty-stage .composer-region,
    .empty-stage.with-starters .composer-region { padding-bottom: 12px; }
  }

  /* 居中极简启动台 */
  .launchpad { display: grid; justify-items: center; text-align: center; gap: 12px; padding: 12px 12px 6px; }
  .launch-mark { display: grid; place-items: center; }
  .launchpad h2 { font-size: 22px; font-weight: 600; letter-spacing: -0.025em; color: var(--ink); }
  .studio-context-pill { display: inline-flex; flex-wrap: wrap; align-items: center; justify-content: center; gap: 6px; padding: 5px 10px; border: 1px solid var(--line); border-radius: 999px; background: var(--panel); font-size: 12px; color: var(--subtle); max-width: 100%; }
  .studio-context-pill strong { color: var(--ink); font-weight: 600; max-width: 180px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .studio-context-pill .ctx-sep { opacity: 0.45; }
  .studio-context-pill .pill-btn { display: inline-flex; align-items: center; gap: 4px; min-height: 22px; padding: 1px 8px; border-radius: 999px; font-size: 11.5px; background: var(--paper); }
  .starter-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 8px; width: 100%; max-width: 560px; margin-top: 4px; }
  .starter-card { display: grid; justify-items: start; gap: 3px; padding: 9px 11px; border: 1px solid var(--line); border-radius: 8px; background: var(--panel); text-align: left; }
  .starter-card:hover:enabled { background: var(--selection); border-color: var(--selection-line); }
  .starter-tag { font-size: 11px; font-weight: 600; color: var(--brand-text); }
  .starter-card strong { font-size: 12.5px; font-weight: 550; color: var(--ink); }
  @media (max-width: 560px) { .starter-grid { grid-template-columns: minmax(0, 1fr); } }

  .empty-chat { display: grid; gap: 8px; justify-items: start; margin-top: 4px; padding: 11px 12px; border: 1px solid var(--line); border-radius: 9px; background: var(--panel); }
  .docked .conversation-scroll { padding: 10px; }
  .dock-empty-head { display: grid; gap: 2px; }
  .dock-scope-meta { font-size: 11.5px; color: var(--subtle); }
  .compact-empty .starter-actions button { min-height: 24px; padding: 2px 8px; font-size: 11.5px; }
  .turn + .turn { margin-top: 20px; }
  .turn { display: grid; gap: 8px; animation: turn-in 160ms var(--ease) both; }
  @keyframes turn-in { from { opacity: 0.01; transform: translateY(4px); } to { opacity: 1; transform: translateY(0); } }
  .user-block { display: grid; justify-items: end; gap: 3px; }
  .response-block { display: grid; justify-items: start; gap: 3px; }
  .response-block.with-avatar { grid-template-columns: 22px minmax(0, 1fr); column-gap: 9px; }
  .with-avatar .msg-actions { grid-column: 2; }
  .msg-actions { display: flex; align-items: center; gap: 2px; opacity: 0; transition: opacity 120ms var(--ease); }
  .msg-actions.align-end { justify-content: flex-end; }
  .user-block:hover .msg-actions, .user-block:focus-within .msg-actions,
  .response-block:hover .msg-actions, .response-block:focus-within .msg-actions { opacity: 1; }
  .msg-action { min-height: 22px; padding: 1px 7px; font-size: 11px; color: var(--subtle); border-color: transparent; background: transparent; border-radius: 5px; }
  .msg-action:hover:enabled { color: var(--ink); background: var(--canvas); border-color: transparent; }
  .user-message { justify-self: end; max-width: min(100%, 600px); border: 1px solid var(--selection-line); border-radius: 10px 10px 3px 10px; padding: 9px 12px; background: var(--selection); white-space: pre-wrap; overflow-wrap: anywhere; }
  .starter-actions, .anchors { display: flex; align-items: center; flex-wrap: wrap; gap: 4px 8px; }
  .user-message .anchors:not(:empty) { margin-bottom: 6px; }
  .context-chip { display: inline-flex; align-items: center; min-height: 21px; padding: 1px 8px; border: 1px solid var(--selection-line); border-radius: 999px; background: var(--selection); color: var(--brand-text); font-size: 11.5px; font-weight: 600; line-height: 1.4; }
  .context-chip.muted { border-color: var(--line); background: var(--panel); color: var(--subtle); font-weight: 500; }
  .context-switch { font-size: 11.5px; min-height: 21px; padding: 0 5px; }
  .response { max-width: 68ch; overflow-wrap: anywhere; line-height: 1.55; }
  .response.result { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; color: var(--brand-text); font-size: 12px; font-weight: 600; }
  .response-anchors { margin-top: 6px; }
  .response.result .response-anchors { margin-top: 0; }
  .markdown p { margin: 0; }
  .markdown p + p, .markdown p + ul, .markdown p + ol, .markdown ul + p, .markdown ol + p { margin-top: 8px; }
  .markdown ul, .markdown ol { margin: 0; padding-inline-start: 20px; display: grid; gap: 4px; }
  .markdown strong { font-weight: 650; color: var(--ink); }
  .markdown code { font-size: 12px; padding: 1px 5px; border-radius: 4px; background: var(--panel); border: 1px solid var(--line-soft); color: var(--ink); }
  details { color: var(--subtle); font-size: 12px; }
  summary { display: inline-flex; align-items: center; gap: 6px; list-style: none; cursor: pointer; padding: 2px 6px 2px 2px; border-radius: 5px; transition: color 120ms var(--ease), background-color 120ms var(--ease); }
  summary::before { margin:0 1px 0 3px; }
  summary:hover { color: var(--ink); background: var(--canvas); }
  .step-timeline { position: relative; list-style: none; margin: 6px 0 2px 6px; padding: 0 0 0 14px; display: grid; gap: 6px; border-left: 1px solid var(--line); }
  .step-timeline li { position: relative; display: flex; flex-wrap: wrap; align-items: center; gap: 4px 6px; line-height: 1.45; }
  .step-timeline li::before { content: ''; position: absolute; left: -18px; top: 6px; width: 7px; height: 7px; border-radius: 50%; background: var(--success); border: 1.5px solid var(--paper); }
  .step-timeline li.step-error::before { background: var(--danger); }
  .step-timeline li.step-live::before { background: var(--focus); color: var(--focus); animation: studio-pulse 1.4s ease-in-out infinite, studio-ring 1.4s ease-out infinite; }
  .step-text { min-width: 0; overflow-wrap: anywhere; }
  .mention-group { flex: none; padding: 0 5px; border-radius: 4px; background: var(--canvas); color: var(--subtle); font-size: 10.5px; font-weight: 600; }
  .thinking-row { display: inline-flex; align-items: center; gap: 8px; margin-top: 14px; padding: 6px 10px; border-radius: 8px; background: var(--panel); color: var(--subtle); font-size: 12.5px; animation: studio-fade-up 150ms var(--ease-out) backwards; }
  .review-link { justify-self: start; }
  .interrupted { display: grid; justify-items: start; gap: 6px; margin-top: 16px; padding: 10px 12px; border: 1px solid var(--line); border-radius: 8px; background: var(--panel); animation: studio-fade-up 160ms var(--ease-out) both, studio-highlight 750ms var(--ease-out); }
  .newest { position: absolute; inset: auto 12px 10px auto; background: var(--glass); backdrop-filter: blur(12px); border-color: var(--line); box-shadow: 0 4px 12px rgb(32 31 30 / 10%); border-radius: 50%; display:grid; place-items:center; width:30px; height:30px; padding:0; }

  /* 现代流线 Composer + 自动撑高输入 + 浮层命令菜单 + 轻遥测条 */
  .composer-region { padding: 4px 18px 10px; }
  .composer-shell { position: relative; display: grid; gap: 6px; }
  .composer { display: grid; gap: 8px; border: 1px solid var(--line); border-radius: 14px; background: var(--paper); padding: 12px 14px 9px; box-shadow: 0 2px 10px rgb(32 31 30 / 5%), 0 1px 2px rgb(32 31 30 / 4%); transition: border-color 140ms var(--ease), box-shadow 160ms var(--ease); }
  .composer:focus-within { border-color: color-mix(in srgb, var(--focus), var(--line) 32%); box-shadow: 0 6px 20px color-mix(in srgb, var(--brand) 10%, transparent), 0 0 0 2px color-mix(in srgb, var(--focus) 16%, transparent); }
  .composer-scope { padding-bottom: 1px; }
  .composer textarea { width: 100%; min-height: 44px; max-height: 26vh; resize: none; field-sizing: content; overflow-y: auto; border: 0; padding: 0; background: transparent; line-height: 1.55; caret-color: var(--focus); }
  .composer textarea:focus-visible { outline: none; }
  .composer-bar { display: flex; align-items: center; justify-content: space-between; gap: 6px; padding-top: 2px; min-width: 0; }
  .composer-left { display: flex; align-items: center; flex-wrap: wrap; gap: 2px 4px; min-width: 0; }
  .ghost-tool { display: inline-flex; align-items: center; gap: 5px; min-height: 26px; padding: 2px 8px; font-size: 12px; color: var(--subtle); border-color: transparent; background: transparent; border-radius: 6px; }
  .ghost-tool:hover:enabled { color: var(--ink); background: var(--canvas); border-color: transparent; }
  .plus-btn { padding-inline: 6px; }
  .plus-btn svg { transition: transform 150ms var(--ease-out); }
  .plus-btn[aria-expanded="true"] svg { transform: rotate(45deg); }
  .chevron { opacity: 0.72; flex-shrink: 0; transition: transform 150ms var(--ease-out), opacity 120ms var(--ease); }
  .ghost-tool[aria-expanded="true"] .chevron { transform: rotate(180deg); opacity: 1; }
  .mode-pill { font-weight: 600; color: var(--brand-text); background: var(--selection); }
  .mode-pill:hover:enabled, .mode-pill[aria-expanded="true"] { background: color-mix(in srgb, var(--selection), var(--focus) 10%); color: var(--brand-text); }
  .assist-badge { flex: none; color: var(--subtle); font-size: 11px; }
  .model-pill { max-width: min(100%, 40ch); padding: 2px 9px; color: var(--ink); background: var(--panel); border-color: var(--line-soft); }
  .model-pill:hover:enabled { background: var(--surface-hover); border-color: var(--line-strong); color: var(--ink); }
  .model-pill[aria-expanded="true"] { background: var(--surface-hover); border-color: var(--selection-line); color: var(--ink); }
  .pill-divider { flex: none; width: 1px; height: 11px; margin-inline: 1px; background: var(--line-strong); opacity: 0.72; }
  .model-name { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .think-badge { flex-shrink: 0; padding: 0 5px; border-radius: 4px; background: var(--selection); color: var(--brand-text); font-size: 11px; font-weight: 600; line-height: 1.55; }
  .slash-anchor, .mode-anchor, .model-anchor { position: relative; }

  .picker-popover { position: absolute; bottom: calc(100% + 8px); left: 0; z-index: 28; display: grid; gap: 4px; padding: 6px; background: var(--glass); backdrop-filter: blur(18px) saturate(140%); border: 1px solid var(--line); border-radius: 10px; box-shadow: var(--shadow-popover); }
  .mode-popover { width: 224px; }
  .model-popover { gap: 9px; padding: 9px; overflow: auto; grid-template-columns: minmax(0, 1fr); grid-auto-rows: max-content; }
  .picker-section { display: grid; gap: 5px; }
  .thinking-section { --think-accent: var(--focus); }
  .thinking-section[data-tone="off"] { --think-accent: var(--subtle); }
  .thinking-section[data-tone="light"] { --think-accent: color-mix(in srgb, var(--focus) 72%, var(--success)); }
  .thinking-section[data-tone="deep"] { --think-accent: var(--brand); }
  .thinking-head { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
  .thinking-current { padding: 1px 7px; border-radius: 999px; font-size: 11px; font-weight: 600; color: var(--brand-text); background: var(--selection); transition: transform 150ms var(--ease-out), background-color 140ms var(--ease); }
  .thinking-section[data-tone="off"] .thinking-current { color: var(--subtle); background: var(--canvas); }
  .thinking-current.pulse { animation: detent-pop 200ms var(--ease-out); }
  .detent-slider { position: relative; height: 22px; display: flex; align-items: center; margin-inline: 4px; }
  .detent-track { position: absolute; inset-inline: 0; height: 4px; border-radius: 999px; background: var(--line); overflow: hidden; }
  .detent-fill { height: 100%; width: var(--progress); border-radius: 999px; background: var(--think-accent); transition: width 150ms var(--ease-out), background-color 160ms var(--ease); }
  .detent-dots { position: absolute; inset-inline: 0; display: flex; justify-content: space-between; align-items: center; pointer-events: none; }
  .detent-dot { width: 7px; height: 7px; border-radius: 50%; background: var(--paper); border: 1.5px solid var(--line-strong); transition: transform 150ms var(--ease-out), border-color 150ms var(--ease), background-color 150ms var(--ease), box-shadow 180ms var(--ease); }
  .detent-dot.conn-default { border-color: var(--focus); }
  .detent-dot.passed { background: var(--think-accent); border-color: var(--think-accent); }
  .detent-dot.active { transform: scale(1.45); background: var(--paper); border: 2px solid var(--think-accent); box-shadow: 0 0 0 3px color-mix(in srgb, var(--think-accent) 24%, transparent); }
  .detent-input { position: relative; z-index: 2; width: 100%; height: 22px; margin: 0; opacity: 0; cursor: pointer; }
  .detent-slider:has(.detent-input:focus-visible) .detent-dot.active { box-shadow: 0 0 0 4px color-mix(in srgb, var(--focus) 32%, transparent); }
  .detent-labels { display: grid; grid-template-columns: repeat(var(--stops), minmax(0, 1fr)); gap: 2px; }
  .detent-label { min-height: 20px; padding: 1px 0; border: 0; border-radius: 4px; background: transparent; font-size: 10.5px; color: var(--subtle); text-align: center; }
  .detent-label:hover:enabled { color: var(--ink); background: var(--canvas); }
  .detent-label.active { color: var(--brand-text); font-weight: 650; background: var(--selection); }
  .thinking-hint { margin: 0 4px; font-size: 11px; color: var(--subtle); line-height: 1.4; }
  @keyframes detent-pop {
    0% { transform: scale(0.92); }
    50% { transform: scale(1.08); }
    100% { transform: scale(1); }
  }
  .picker-heading { padding: 0 4px; font-size: 11px; font-weight: 600; color: var(--subtle); }
  .picker-list { display: grid; gap: 2px; max-height: 184px; overflow: auto; }
  .picker-option { display: grid; gap: 2px; width: 100%; min-height: 30px; padding: 6px 8px; text-align: left; border: 0; border-radius: 7px; background: transparent; color: var(--ink); }
  .picker-option.compact { padding: 5px 8px; min-height: 28px; }
  .picker-option:hover:enabled { background: var(--canvas); border-color: transparent; }
  .picker-option.selected { background: var(--selection); color: var(--brand-text); }
  .picker-main { display: flex; align-items: center; justify-content: space-between; gap: 8px; min-width: 0; font-size: 12.5px; }
  .picker-main strong { font-weight: 600; }
  .picker-model-label { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-weight: 550; }
  .picker-desc { font-size: 11px; color: var(--subtle); line-height: 1.35; }
  .picker-option.selected .picker-desc { color: color-mix(in srgb, var(--brand-text) 78%, var(--subtle)); }
  .check-icon { flex-shrink: 0; color: var(--focus); }
  .chip-grid { display: flex; flex-wrap: wrap; gap: 4px; }
  .picker-chip { min-height: 24px; padding: 1px 8px; border-radius: 6px; border-color: var(--line); background: var(--paper); color: var(--subtle); font-size: 11.5px; }
  .picker-chip:hover:enabled { color: var(--ink); border-color: var(--line-strong); background: var(--panel); }
  .picker-chip[aria-pressed="true"] { border-color: var(--selection-line); background: var(--selection); color: var(--brand-text); font-weight: 600; }
  .picker-footer { border-top: 1px solid var(--line-soft); padding-top: 6px; }
  .picker-action { display: flex; align-items: center; gap: 7px; width: 100%; min-height: 28px; padding: 4px 8px; border: 0; border-radius: 6px; background: transparent; color: var(--subtle); font-size: 12px; text-align: left; }
  .picker-action:hover:enabled { background: var(--canvas); color: var(--ink); border-color: transparent; }

  .slash-popover { position: absolute; bottom: calc(100% + 6px); left: 0; z-index: 28; width: min(320px, 100%); display: grid; gap: 4px; padding: 6px; background: var(--glass); backdrop-filter: blur(16px); border: 1px solid var(--line); border-radius: 10px; box-shadow: var(--shadow-popover); }
  .slash-search { width: 100%; min-height: 28px; padding: 4px 8px; font-size: 12px; border-color: var(--line); background: var(--paper); border-radius: 6px; }
  .slash-list { display: grid; grid-auto-rows: max-content; gap: 2px; max-height: 236px; overflow: auto; }
  .slash-item { display: grid; height: auto; line-height: 1.4; white-space: normal; gap: 1px; width: 100%; text-align: left; padding: 6px 8px; min-height: 30px; border: 0; border-radius: 6px; background: transparent; }
  .slash-item.active, .slash-item:hover:enabled { background: var(--selection); color: var(--brand-text); }
  .slash-item.selected .slash-label::after { content: ' · 当前'; font-weight: 400; font-size: 11px; color: var(--brand-text); }
  .slash-main { display: flex; align-items: center; gap: 6px; }
  .slash-label { font-size: 12.5px; font-weight: 550; }
  .slash-cmd, .slash-kbd { margin-left: auto; font-size: 11px; color: var(--subtle); }
  .slash-kbd { background: var(--canvas); border: 1px solid var(--line); border-radius: 3px; padding: 0 4px; }
  .slash-desc { font-size: 11px; color: var(--subtle); }
  .slash-empty { margin: 6px 8px; font-size: 12px; color: var(--subtle); }

  .tip, .suggestion, .setup-link, .restore-link, .scope-label { font-size: 12px; color: var(--subtle); }
  .tip, .suggestion, .setup-link, .restore-link { min-height: 22px; border-color: transparent; background: transparent; padding: 2px 5px; }
  .tip { color: color-mix(in srgb, var(--ink) 62%, var(--paper)); height: auto; justify-self: center; max-width: 100%; white-space: normal; text-align: center; }
  .suggestion { justify-self: start; }
  .restore-link { justify-self: center; margin-inline: auto; }
  .tip:hover:enabled, .suggestion:hover:enabled, .restore-link:hover:enabled { color: var(--brand-text); background: var(--selection); }
  .setup-link, .restore-link { color: var(--brand-text); }
  .telemetry-strip { display: flex; align-items: center; justify-content: space-between; gap: 8px; min-height: 22px; padding: 0 4px; font-size: 11.5px; color: var(--subtle); }
  .telemetry-left { display: flex; align-items: center; gap: 10px; min-width: 0; }
  .state-dot { display: inline-flex; align-items: center; gap: 5px; white-space: nowrap; }
  .state-dot i { width: 6px; height: 6px; border-radius: 50%; background: var(--success); transition: background-color 140ms var(--ease); }
  .state-dot.running i { color: var(--focus); background: var(--focus); animation: studio-pulse 1.5s ease-in-out infinite, studio-ring 1.5s ease-out infinite; }
  .state-dot.warning i { background: var(--warning); }
  .ctx-meter { display: inline-flex; align-items: center; gap: 6px; white-space: nowrap; }
  .ctx-track { display: inline-block; width: 44px; height: 4px; border-radius: 999px; background: var(--line); overflow: hidden; }
  .ctx-track i { display: block; height: 100%; border-radius: 999px; background: var(--focus); transition: width 160ms var(--ease); }
  .ctx-track i.high { background: var(--warning); }
  .ctx-compact { white-space: nowrap; }
  .telemetry-compact-btn { min-height: 20px; padding: 0 5px; font-size: 11.5px; }
  .telemetry-compact-btn.urgent { color: var(--warning); font-weight: 600; }
  .telemetry-usage-btn { display: inline-flex; align-items: center; gap: 6px; min-height: 22px; padding: 1px 6px; font-size: 11.5px; color: var(--subtle); border-color: transparent; background: transparent; border-radius: 5px; white-space: nowrap; }
  .telemetry-usage-btn strong { font-weight: 550; color: var(--ink); }
  .telemetry-usage-btn:hover:enabled { background: var(--canvas); color: var(--ink); border-color: transparent; }

  .conversation-error { margin: 2px 4px 0; color: var(--danger); font-size: 12px; animation: studio-fade-up 150ms var(--ease-out) both; }
  .docked .conversation-scroll { padding: 12px; }
  .docked .composer-region { padding: 0 8px 8px; container-type: inline-size; }
  .model-popover:global(.opens-down) {
    bottom: auto;
    top: calc(100% + 8px);
    transform-origin: top left;
    animation-name: studio-pop-down;
  }
  .docked .composer { grid-template-columns: minmax(0, 1fr); padding: 10px; gap: 10px; border-radius: 10px; }
  .docked .composer-scope { justify-content: space-between; flex-wrap: nowrap; gap: 4px; padding: 0; }
  .docked .composer-scope .context-chip { display: block; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; line-height: 20px; }
  .docked .context-switch { flex: none; }
  .docked .composer-bar { border-top: 1px solid var(--line-soft); padding-top: 8px; gap: 8px; }
  .docked .composer-bar:has(.replace-btn) { display: grid; grid-template-columns: minmax(0, 1fr); }
  .docked .composer-left { flex: 1; flex-wrap: nowrap; }
  .docked .mode-anchor { flex: none; }
  .docked .model-anchor { min-width: 0; margin-left: auto; }
  .docked .model-pill { max-width: 100%; padding-inline: 5px; }
  .docked .mode-popover { width: min(224px, calc(100cqi - 64px)); }
  .docked .submit-group { display: flex; align-items: center; justify-content: flex-end; gap: 8px; }
  .docked .replace-btn { font-size: 12px; border-radius: 6px; white-space: nowrap; }
  .docked .replace-btn:disabled { background: transparent; }
  .docked .send-btn { display: grid; place-items: center; width: 30px; height: 30px; padding: 0; border-radius: 50%; }
  .command-hint { color: var(--subtle); font-size: 11.5px; margin-right: auto; white-space: nowrap; }
  @container (width < 270px) {
    .command-hint, .docked .assist-badge, .docked .pill-divider { display: none; }
  }
</style>
