<script lang="ts">
  import DialogClose from './lib/ui/DialogClose.svelte';
  import { invoke } from '@tauri-apps/api/core';
  import { listen } from '@tauri-apps/api/event';
  import { playbackDisplay } from './lib/playback.svelte';
  import { Follow, type Take } from './lib/agent/follow.svelte';
  import { agentEvent } from './lib/notifications';
  import { chord, commandIds, toolbarCommands, type ToolbarId } from './lib/shortcuts';
  import { setLanguage, t } from './lib/i18n.svelte';
  import RecordingPanel from './lib/editor/RecordingPanel.svelte';
  import AudioEditor from './lib/editor/AudioEditor.svelte';
  import { onMount, tick } from 'svelte';
  import { cubicOut } from 'svelte/easing';
  import { fade, fly, scale } from 'svelte/transition';
  import AudioDevices from './lib/AudioDevices.svelte';
  import PersonalPresets from './lib/PersonalPresets.svelte';
  import AppSettings from './lib/AppSettings.svelte';
  import MemorySettings from './lib/MemorySettings.svelte';
  import type { SettingsTab } from './lib/AppSettings.svelte';
  import ExportControl from './lib/ExportControl.svelte';
  import ProjectPicker from './lib/ProjectPicker.svelte';
  import VideoReference from './lib/editor/VideoReference.svelte';
  import ProjectSettings from './lib/ProjectSettings.svelte';
  import SplitHandle from './lib/SplitHandle.svelte';
  import Icon from './lib/ui/Icon.svelte';
  import BrandMark from './lib/ui/BrandMark.svelte';
  import LevelMeter from './lib/ui/LevelMeter.svelte';
  import HintOverlay from './lib/ui/HintOverlay.svelte';
  import ToastStack, { clearToasts, pushToast } from './lib/ui/ToastStack.svelte';
  import { hint, hintStore } from './lib/ui/hint.svelte';
  import { applyAppearance, loadPreferences, motionDuration, savePreferences } from './lib/preferences';
  import type { AppPreferences, ThemePreference } from './lib/preferences';
  import AgentChat from './lib/agent/AgentChat.svelte';
  import ThreadDrawer from './lib/agent/ThreadDrawer.svelte';
  import AgentSettings from './lib/agent/AgentSettings.svelte';
  import AgentUsage from './lib/agent/AgentUsage.svelte';
  import CommandPalette from './lib/agent/CommandPalette.svelte';
  import { slashQuery } from './lib/agent/commands';
  import type { PaletteCommand } from './lib/agent/commands';
  import type { AgentConnections, AgentControl, AgentSelection } from './lib/agent/controls';
  import CandidateDiff from './lib/agent/CandidateDiff.svelte';
  import CandidateReview from './lib/agent/CandidateReview.svelte';
  import ReviewBar from './lib/agent/ReviewBar.svelte';
  import Arrangement from './lib/editor/Arrangement.svelte';
  import type { RollMemory } from './lib/editor/piano-roll';
  import PianoRoll from './lib/editor/PianoRoll.svelte';
  import SectionHarmonyPanel from './lib/editor/SectionHarmonyPanel.svelte';
  import TrackInspector from './lib/editor/TrackInspector.svelte';
  import Mixer from './lib/editor/Mixer.svelte';
  import QuickMixer from './lib/editor/QuickMixer.svelte';
  import { auditionNames, auditionSource, barNumber, barSpan, barStart, beatPosition, defaultTimeline, meterAt, timingAt, TICKS_PER_BEAT, studio } from './lib/studio';
  import type { CandidateEdit, CandidateGroup, CopiedNote, Entry, Mix, Note, Section, Snapshot, StudioAction, Track, Transport } from './lib/studio';

  type View = 'agent' | 'editor' | 'mixer' | 'diff';
  type EditorPanel = 'inspector' | 'agent';
  type Selection = { track: number | null; clip: number | null; notes: number[] };
  const initialPreferences = loadPreferences();
  let preferences = $state<AppPreferences>(initialPreferences);
  const keys = $derived(preferences.shortcuts);
  const dockLeft = $derived(preferences.dockSide === 'left');
  let mode = $state<{ view: View; editorPanel: EditorPanel }>({ view: initialPreferences.defaultView, editorPanel: 'inspector' });
  let personalPresets = $state<PersonalPresets>();
  let appSettings = $state<AppSettings>();
  let projectSettings = $state<ProjectSettings>();
  let appMenuOpen = $state(false);
  let recordMenuOpen = $state(false);
  let bpmDrag = $state<{ tick: number; startY: number; startTenths: number; currentTenths: number; moved: boolean } | null>(null);

  function clampBpmTenths(tenths: number) {
    return Math.max(200, Math.min(3000, Math.round(tenths)));
  }

  function applyBpmTenths(tick: number, tenths: number) {
    if (!snapshot || busy || recording) return;
    const next = clampBpmTenths(tenths);
    const { bpmTenths, timeSigNum, timeSigDen, timingPoints } = snapshot.project;
    if (!tick) {
      if (next !== bpmTenths) void act({ kind: 'set_timing', bpmTenths: next, timeSigNum, timeSigDen });
      return;
    }
    if (!timingPoints.some(point => point.tick === tick && point.bpmTenths !== next)) return;
    const points = timingPoints.map(({ startBar, milliseconds, ...point }) =>
      point.tick === tick ? { ...point, bpmTenths: next, microsPerQuarter: undefined } : point);
    void act({ kind: 'set_timing_points', points });
  }

  function onBpmWheel(event: WheelEvent) {
    if (!activeTiming || !snapshot || busy || recording) return;
    event.preventDefault();
    const step = event.shiftKey ? 1 : 10;
    applyBpmTenths(activeTimingTick, activeTiming.bpmTenths + (event.deltaY < 0 ? step : -step));
  }

  function onBpmPointerDown(event: PointerEvent) {
    if (!snapshot || busy || recording || event.button !== 0) return;
    (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
    bpmDrag = { tick: activeTimingTick, startY: event.clientY, startTenths: activeTiming.bpmTenths, currentTenths: activeTiming.bpmTenths, moved: false };
  }

  function onBpmPointerMove(event: PointerEvent) {
    if (!bpmDrag) return;
    const dy = bpmDrag.startY - event.clientY;
    if (!bpmDrag.moved && Math.abs(dy) < 4) return;
    const step = event.shiftKey ? 1 : 10;
    const next = clampBpmTenths(bpmDrag.startTenths + Math.round(dy / 4) * step);
    bpmDrag = { ...bpmDrag, currentTenths: next, moved: true };
  }

  function onBpmPointerUp() {
    if (!bpmDrag) return;
    const drag = bpmDrag;
    bpmDrag = null;
    if (drag.moved) applyBpmTenths(drag.tick, drag.currentTenths);
    else projectSettings?.show();
  }
  let picked = $state<number[]>([]);
  let channelBank = $state<{density:'compact'|'normal'|'expanded'; first:number|null; offset:number; track:number|null}>({density:initialPreferences.mixerDensity,first:null,offset:0,track:null});
  let arrangementCamera = $state({width:66, fit:false, left:0, top:0});
  let arrangement = $state<Arrangement>();
  let videoReference = $state<VideoReference>();
  let rollEditor = $state<PianoRoll>();
  let exportControl = $state<ExportControl>();
  let snapshot = $state.raw<Snapshot | null>(null);
  const savedGroups = $derived(snapshot?.recoverableCandidate?.groups ?? 0);
  const limitReached = $derived(Boolean(snapshot && savedGroups > snapshot.groupLimits.candidate));
  async function showGroupLimits() {
    openAppSettings('general');
    await tick();
    const field = document.getElementById('candidate-limit-select');
    field?.focus({preventScroll:true});
    field?.scrollIntoView({block:'center'});
  }
  let openingName = $state('');
  let openingStage = $state('正在打开工程…');
  let rollViews = $state.raw(new Map<number, RollMemory>());
  let rollRange = $state.raw<{start:number;end:number} | null>(null);
  let selection = $state<Selection>({ track: null, clip: null, notes: [] });
  let sectionId = $state<number | null>(null);
  let isolatedSlots=$state<string[]>([]);
  function slotKey(p: Snapshot['skippedPlugins'][number]) {
    return JSON.stringify([snapshot?.project.path,snapshot?.project.revision,p.track,p.slot,p.path]);
  }
  let liveSlots=$state.raw<{track:number;slot:number;status:string;automation_lanes?:number;automation_writes?:number}[]>([]);
  let checkingSlots=false;
  const slotFault=$derived(liveSlots.some(p=>!['active','starting'].includes(p.status)));
  async function refreshSlots(){
    if(checkingSlots || projectSwitching || !snapshot?.isolatedSlots.length){
      if(!snapshot?.isolatedSlots.length)liveSlots=[];
      return;
    }
    const stamp=mutation;
    checkingSlots=true;
    try{
      const rows=await invoke<typeof liveSlots>('studio_isolated_status');
      if(stamp===mutation)liveSlots=rows;
    }catch(cause){error=String(cause);}
    finally{checkingSlots=false;}
  }
  const selectedSlots=$derived(snapshot?.skippedPlugins.filter(p=>isolatedSlots.includes(slotKey(p))) ?? []);
  function probeSelected() {
    if(!snapshot || selectedSlots.length<2 || selectedSlots.length>4) return;
    const revision=snapshot.project.revision;
    const [authorize,...additional]=selectedSlots.map(p=>({...p,revision}));
    void act({kind:'probe_playback',start:0,bridge:true,isolate:true,authorize,additional});
  }
  let transport = $state.raw<Transport>({ tick: 0, playing: false, deviceReady: false, countingIn: false, instrumentPreviewPlaying: false, instrumentPreviewPeak: 0, peakLeft: 0, peakRight: 0, masterLufs: null, peakHoldLeft: 0, peakHoldRight: 0, trackPeaks: [] });
  let focus = $state.raw<CandidateEdit | null>(null);
  let busy = $state(false);
  let projectSwitching = $state(false);
  let error = $state('');
  let discarded = $state(false);
  let draft = $state('');
  const threadDrafts = new Map<string, string>();
  let threadDrawer = $state<ThreadDrawer>();
  let drawerWideOpen = $state(true);
  let drawerNarrowOpen = $state(false);
  let useSelection = $state(true);
  let agentSelection = $state<AgentSelection>({ mode: 'edit', connection: '', model: '', thinking: '' });
  let agentConnections = $state.raw<AgentConnections>({ connections: [], providers: [] });
  let agentSettings = $state<AgentSettings>();
  let agentUsage = $state<AgentUsage>();
  let commandPalette = $state<CommandPalette>();
  let exportPath = $state('');
  let midiDevice = $state('');
  let recordMPE = $state(false);
  const computerMidiId = 'computer-keyboard';
  const pianoKeys = [
    'KeyZ', 'KeyS', 'KeyX', 'KeyD', 'KeyC', 'KeyV', 'KeyG', 'KeyB', 'KeyH', 'KeyN', 'KeyJ', 'KeyM',
    'KeyQ', 'Digit2', 'KeyW', 'Digit3', 'KeyE', 'KeyR', 'Digit5', 'KeyT', 'Digit6', 'KeyY', 'Digit7', 'KeyU',
    'KeyI', 'Digit9', 'KeyO', 'Digit0', 'KeyP',
  ];
  let computerPlaying = $state(false);
  let keyboardOctave = $state(initialPreferences.keyboardOctave);
  let keyboardVelocity = $state(initialPreferences.keyboardVelocity);
  const heldComputerKeys = new Map<string, { track: number; pitch: number }>();
  let computerNoteQueue = Promise.resolve();
  let noteClipboard = $state.raw<CopiedNote[]>([]);
  let stretchBeats = $state<number | undefined>();
  let stretchSemitones = $state<number | undefined>(0);
  let fadeInMs = $state<number | undefined>();
  let fadeOutMs = $state<number | undefined>();
  let crossfadeChoice = $state<number | undefined>();
  let sidebarOpen = $state(true);
  let compactInspector = $state(false);
  let agentSidebarOpen = $state(false);
  let mixerInspectorOpen = $state(false);
  let windowWidth = $state(typeof window !== 'undefined' ? window.innerWidth : 1280);
  let editorBounds = $state<DOMRectReadOnly>();
  const editorHeight = $derived(Math.round(editorBounds?.height ?? 600));
  const taskHeight = $derived(preferences.musicTask === 'arrange' ? 'arrangeHeight' : 'performHeight');
  let resizingRatio = $state<number | null>(null);
  const arrangementRatio = $derived(resizingRatio ?? preferences[taskHeight] / 100);
  function chooseTask(task: AppPreferences['musicTask']) {
    if (arrangementDragStart !== null) return;
    editorLayout = 'split';
    updatePreferences({ ...preferences, musicTask: task });
  }
  function saveSplit() {
    if (resizingRatio !== null) {
      updatePreferences({ ...preferences, [taskHeight]: Math.round(resizingRatio * 100) });
      resizingRatio = null;
    }
  }
  let editorLayout = $state<'split' | 'arrangement' | 'roll'>('split');
  const DEFAULT_SIDEBAR_WIDTHS: Readonly<Record<View, number>> = { agent: 280, editor: 312, mixer: 312, diff: 296 };
  const DEFAULT_LOWER_MIXER_HEIGHT = 176;
  const MIN_LOWER_MIXER_HEIGHT = 140;
  const MAX_LOWER_MIXER_HEIGHT = 280;
  let lowerMixerOpen = $state(false);
  let lowerMixerSize = $state(DEFAULT_LOWER_MIXER_HEIGHT);
  let sidebarDragStart: number | null = null;
  let arrangementDragStart: number | null = null;
  let lowerMixerDragStart: number | null = null;
  let diffClip = $state<number | null>(null);
  let sidebarWidths = $state({ ...DEFAULT_SIDEBAR_WIDTHS });
  const visibleSidebar = $derived(mode.view === 'mixer' ? mixerInspectorOpen : mode.view === 'agent' ? agentSidebarOpen : mode.view === 'editor' && windowWidth < 1000 ? compactInspector : sidebarOpen);
  // 首次进入时先让片段和卷帘接收输入，轨道检查器在下一帧挂载。
  let inspectorReady = $state(false);
  $effect(() => {
    if (inspectorReady || mode.view !== 'editor' || !visibleSidebar || mode.editorPanel !== 'inspector') return;
    const frame = requestAnimationFrame(() => { inspectorReady = true; });
    return () => cancelAnimationFrame(frame);
  });
  const maxSidebar = $derived(Math.max(232, Math.min(560, windowWidth * 0.42)));
  const sidebarWidth = $derived(Math.min(sidebarWidths[mode.view], maxSidebar, windowWidth < 980 ? 268 : 560));
  const arrangementMinimum = $derived(editorHeight < 500 ? 98 : 124);
  const lowerMixerHeight = $derived(lowerMixerOpen ? lowerMixerSize + 8 : 0);
  const arrangementLimit = $derived(Math.max(arrangementMinimum, editorHeight - lowerMixerHeight - (snapshot?.candidate ? 290 : 254)));
  const arrangementHeight = $derived(Math.max(arrangementMinimum, Math.min(arrangementLimit, Math.round((editorHeight - lowerMixerHeight) * arrangementRatio))));

  function cycleEditorLayout() {
    editorLayout = editorLayout === 'split' ? 'roll' : editorLayout === 'roll' ? 'arrangement' : 'split';
  }

  function setTheme(theme: ThemePreference) {
    updatePreferences({ ...preferences, theme });
  }

  $effect(() => {
    const data = snapshot?.conversation.settings?.data;
    if (data && Array.isArray(data.connections)) {
      agentConnections = { connections: data.connections, providers: data.providers ?? [], defaultConnection: data.defaultConnection };
      if (agentSelection.connection && !data.connections.some(connection => connection.id === agentSelection.connection)) {
        agentSelection.connection = '';
        agentSelection.model = '';
        agentSelection.thinking = '';
      }
    }
  });

  const projectTracks = $derived(snapshot?.project.tracks ?? []);
  const trackPeaks = $derived.by((): Record<number, number> => {
    const map: Record<number, number> = {};
    for (const item of transport.trackPeaks ?? []) map[item.id] = item.peak;
    return map;
  });
  const activeTrack = $derived(projectTracks.find((track) => track.id === selection.track) ?? null);
  const activeClip = $derived(activeTrack?.clips.find((clip) => clip.id === selection.clip) ?? null);
  const stretchClipId = $derived(activeClip?.audio ? activeClip.id : null);
  const currentStretchBeats = $derived(activeClip?.audio?.stretchBeats ?? undefined);
  const currentStretchSemitones = $derived(activeClip?.audio?.semitones ?? 0);
  $effect(() => {
    if (stretchClipId == null) return;
    stretchBeats = currentStretchBeats;
    stretchSemitones = currentStretchSemitones;
  });
  const fadeClip = $derived(activeClip?.audio
    ? { id: activeClip.id, fadeIn: activeClip.audio.fadeInMs, fadeOut: activeClip.audio.fadeOutMs,
      limit: Math.floor(activeClip.audio.frames * 1e9 / activeClip.audio.sampleRate) / 1e6 }
    : null);
  const fadeIn = $derived(fadeClip?.fadeIn);
  const fadeOut = $derived(fadeClip?.fadeOut);
  const fadeClipId = $derived(fadeClip?.id);
  $effect(() => {
    if (fadeClipId !== undefined) {
      fadeInMs = fadeIn;
      fadeOutMs = fadeOut;
    }
  });
  const fadesTooLong = $derived(fadeClip && fadeInMs !== undefined && fadeOutMs !== undefined
    && Math.round(fadeInMs * 1e6) + Math.round(fadeOutMs * 1e6) > Math.round(fadeClip.limit * 1e6));
  const crossfadeOptions = $derived.by(() => {
    if (!snapshot || !activeTrack || !activeClip?.audio) return [];
    // 交叉相乘保留采样时钟精度，和后端一样要求至少重叠 1 纳秒。
    const { clockStart, clockEnd, clockHz } = activeClip.audio;
    const hz = BigInt(clockHz);
    return activeTrack.clips.flatMap(other => {
      if (!other.audio || other.id === activeClip.id) return [];
      const otherHz = BigInt(other.audio.clockHz);
      const start = BigInt(clockStart) * otherHz, end = BigInt(clockEnd) * otherHz;
      const otherStart = BigInt(other.audio.clockStart) * hz, otherEnd = BigInt(other.audio.clockEnd) * hz;
      const overlaps = (delta: bigint) => delta * BigInt(1e9) >= hz * otherHz;
      if (start < otherStart && end < otherEnd && overlaps(end - otherStart))
        return [{ other, left: activeClip.id, right: other.id }];
      if (otherStart < start && otherEnd < end && overlaps(otherEnd - start))
        return [{ other, left: other.id, right: activeClip.id }];
      return [];
    });
  });
  const crossfadePair = $derived(crossfadeOptions.length === 1 ? crossfadeOptions[0]
    : crossfadeOptions.find(option => option.other.id === crossfadeChoice));
  $effect(() => {
    if (fadeClipId !== undefined) crossfadeChoice = undefined;
  });
  const midiClip = $derived(activeClip?.audio ? null : activeClip);
  const recording = $derived(Boolean(snapshot?.recordingKind));
  const recordingLabel = $derived(snapshot?.recordingKind === 'humming' ? '停止哼唱' : snapshot?.recordingKind === 'midi' ? '停止录弹' : '停止录音');
  const currentMidiDevice = $derived(snapshot?.midiInputs.find(device => device.id === midiDevice)?.id ?? snapshot?.midiInputs[0]?.id);
  const computerTrack = $derived(computerPlaying && mode.view === 'editor' && currentMidiDevice === computerMidiId && transport.deviceReady && !snapshot?.audition
    ? recording ? snapshot?.recordingKind === 'midi' ? snapshot.recording : null
      : activeTrack?.kind === 'midi' && !activeTrack.frozen ? activeTrack.id : null
    : null);
  $effect(() => {
    if (computerTrack !== null && (!recording || snapshot?.recordingKind === 'midi')) return releaseComputerKeys;
  });
  const metronome = $derived(snapshot?.metronome);
  const sections = $derived(snapshot?.project.sections ?? []);
  const activeSection = $derived(sections.find(section => section.id === sectionId) ?? null);
  const trackNumber = $derived((snapshot?.project.tracks.findIndex((track) => track.id === selection.track) ?? -1) + 1);
  const candidate = $derived(snapshot?.candidate ?? null);
  const auditionMode = $derived(auditionSource(snapshot?.audition ?? null));
  const candidateMix = $derived(auditionMode === 'candidate');
  const fileAudition = $derived(auditionMode === 'difference' || auditionMode === 'reference');
  const mixLocked = $derived(candidateMix || fileAudition);
  const displayCandidate = $derived(candidateMix || (!auditionMode && !transport.playing));
  const arrangementPreview = $derived(candidate?.fresh && displayCandidate
    ? new Map(candidate.previewTracks.flatMap(track => track.clips.map(clip => [clip.id, clip] as const))) : null);
  const mixTracks = $derived(fileAudition ? [] : candidateMix ? candidate?.previewTracks ?? [] : projectTracks);
  const mixMaster = $derived(candidateMix ? candidate?.previewMaster : snapshot?.project);
  let previewChannel = $state<number | null>(null);
  const mixSelection = $derived(candidateMix ? previewChannel ?? selection.track : selection.track);
  const mixTrack = $derived(mixTracks.find(track => track.id === mixSelection) ?? mixTracks[0] ?? null);
  const mixSource = $derived(fileAudition ? auditionNames[auditionMode!] : candidateMix ? 'B 候选' : 'A 正式工程');
  const originalGains = $derived(candidateMix ? new Map(projectTracks.map(track => [track.id, track.mix.db])) : null);
  const allowCompare = $derived(!!candidate?.fresh && candidate.groups.some(g => g.enabled) && transport.deviceReady && !recording && !busy);
  $effect(() => {
    if (!candidateMix || !mixTracks.some(t => t.id === previewChannel)) previewChannel = null;
  });
  function mixAction(action: StudioAction) {
    return mixLocked ? Promise.resolve(false) : act(action);
  }
  let markPulse = $state<'ready' | 'accepted' | null>(null);
  let markTimer: ReturnType<typeof setTimeout>;
  const conversations = $derived(snapshot?.conversations);
  const activeThread = $derived(conversations?.items.find(item => item.id === conversations?.activeId));
  const otherRunning = $derived(conversations?.items.find(item => item.running && item.id !== conversations?.activeId));
  const canRecord = $derived(!busy && !snapshot?.conversation.running && !otherRunning && !snapshot?.exportJob?.running && transport.deviceReady);
  const hummingAvailable = $derived(!busy && !recording && !candidate && !snapshot?.hummingProcessing && !snapshot?.recordingPending
    && !snapshot?.conversation.running && !activeThread?.running && !otherRunning);
  const candidateThread = $derived(conversations?.items.find(item => item.id === candidate?.threadId));
  const foreignCandidate = $derived(candidateThread && candidateThread.id !== activeThread?.id ? candidateThread : undefined);
  const narrowThreads = $derived(windowWidth < 980);
  const drawerOpen = $derived(mode.view === 'agent' && Boolean(conversations) && (narrowThreads ? drawerNarrowOpen : drawerWideOpen));
  $effect(() => { if (!narrowThreads || mode.view !== 'agent') drawerNarrowOpen = false; });
  const auditionConfig = $derived(snapshot?.auditionConfig ?? null);
  const activeLoop = $derived(Boolean(snapshot?.loop?.enabled));
  const loopRange = $derived(candidate && auditionConfig ? auditionConfig : activeLoop ? snapshot?.loop ?? null : null);
  const timeline = $derived(snapshot?.project ?? defaultTimeline);
  const display = playbackDisplay(() => ({
    transport, timeline, visible: mode.view !== 'mixer',
    end: (snapshot?.audition?.end ?? (activeLoop ? snapshot?.loop?.end : undefined))
      ?? snapshot?.project.end ?? 0,
  }));
  display.follow = initialPreferences.followPlayback;
  hintStore.delay = initialPreferences.hintDelay;
  // 工具栏和设置页共用偏好，手动滚动引起的临时暂停不落盘。
  $effect(() => {
    const mixerDensity = channelBank.density, followPlayback = display.follow;
    if (preferences.mixerDensity !== mixerDensity || preferences.followPlayback !== followPlayback) {
      updatePreferences({ ...preferences, mixerDensity, followPlayback });
    }
  });
  // 音频按整帧定位，换回 tick 后可能略早于目标小节线。读数和速度点选择与录音起点对齐。
  const readoutTick = $derived(Math.max(0, Math.round(transport.tick)));
  const activeTiming = $derived(timingAt(readoutTick, timeline));
  const activeTimingTick = $derived('tick' in activeTiming ? activeTiming.tick : 0);
  const displayedPosition = $derived.by(() => {
    const { start, beat } = meterAt(readoutTick, timeline);
    const sixteenth = Math.floor((readoutTick - start) % beat / (TICKS_PER_BEAT / 4)) + 1;
    return `${beatPosition(readoutTick, timeline)}.${sixteenth}`;
  });
  const knownClips = $derived(new Set(snapshot?.project.tracks.flatMap((track) => track.clips.map((clip) => clip.id)) ?? []));
  const editorEdits = $derived(candidate?.groups
    .filter(group => group.clip === activeClip?.id && group.fresh && group.enabled).flatMap(group => group.edits) ?? []);

  const follow = new Follow();
  const rollClip = $derived(follow.current?.clip ?? midiClip);
  const rollTrack = $derived(follow.current
    ? (candidate?.previewTracks ?? []).find(t => t.id === follow.current?.track)
        ?? snapshot?.project.tracks.find(t => t.id === follow.current?.track)
    : activeTrack);

  function takeName(take: Take) {
    const track = candidate?.previewTracks.find(t => t.id === take.track) ?? projectTracks.find(t => t.id === take.track);
    return [track?.name || take.title, barSpan(take.clip.start, take.clip.start + take.clip.length, timeline)].join(' · ');
  }

  function openTake(take: Take) {
    if (mode.view === 'agent') dock();
    else showEditor();
    if (knownClips.has(take.clip.id)) select(take.track, take.clip.id);
  }

  function resumeFollow() {
    if (snapshot) follow.sync(null, snapshot, true, openTake, true);
  }

  function takeControl(event: Event) {
    const target = event.target;
    if (!(target instanceof Element)) return;
    if (target.closest('.piano-roll') && (follow.current || snapshot?.conversation.running)) follow.interact();
    else if (target.closest('.arrangement-dock, .topbar .switcher') && (follow.current || snapshot?.conversation.running)) follow.stop(true);
  }

  function editRoll(action: StudioAction) {
    const take = follow.current;
    if (!take || action.kind === 'preview_note' || action.kind === 'seek') return act(action);
    const operations = action.kind === 'edit_notes' ? action.operations
      : action.kind === 'insert_note' ? [{ kind: 'insert' as const, note: action.note }]
      : action.kind === 'delete_note' ? [{ kind: 'delete' as const, note: action.note }] : [];
    if (!operations.length || !('clip' in action) || action.clip !== take.clip.id) return;
    follow.interact();
    return act({ kind: 'edit_candidate_notes', clip: take.clip.id, group: take.group, preview: take.token, operations });
  }

  let mutation = 0;
  let readingSnapshot = false;
  let readingTransport = false;
  let actionQueue = Promise.resolve(true);
  let instrumentPreviewQueue = Promise.resolve();
  let queuedActions = 0;
  let pendingMix: { track: number; mix: Mix } | null = null;
  let mixTimer: ReturnType<typeof setTimeout> | undefined;
  let mixInFlight: Promise<void> | undefined;

  function select(track: number | null, clip: number | null) {
    if (selection.clip !== clip) {
      selection.notes = [];
      focus = null;
    }
    selection.track = track;
    selection.clip = clip;
  }

  function showEditor(panel = mode.editorPanel) {
    // 移除仍含输入焦点的对话区会触发新旧工作区同时排版。
    const active = document.activeElement;
    if (mode.view === 'agent' && active instanceof HTMLElement && active.closest('.agent-main')) active.blur();
    mode = { view: 'editor', editorPanel: panel };
  }

  function selectMixTrack(trackId: number) {
    if (candidateMix) previewChannel = trackId;
    const track = projectTracks.find((item) => item.id === trackId);
    if (!track) return;
    sectionId = null;
    if (selection.track !== track.id) select(track.id, track.clips[0]?.id ?? null);
  }

  async function inspectMixTrack(track: Track, target?: 'routing' | 'effects') {
    selectMixTrack(track.id);
    mixerInspectorOpen = true;
    if (!target) return;
    await tick();
    const control = document.querySelector<HTMLElement>(target === 'routing'
      ? '.inspector .routing .output select'
      : '.inspector .effect-chain button:enabled, .inspector .fx-add-row select');
    control?.scrollIntoView({block:'center'});
    control?.focus({preventScroll:true});
  }

  async function focusPhrase(id: number, at: number) {
    await tick();
    if (rollClip?.id === id) rollEditor?.focusPhrase(at);
  }

  function selectSection(section: Section) {
    if (!snapshot) return;
    sectionId = section.id;
    useSelection = true;
    const at = barStart(section.startBar, timeline);
    if (rollClip && at >= rollClip.start && at < rollClip.start + rollClip.length) void focusPhrase(rollClip.id, at);
    void act({ kind: 'seek', tick: at });
  }

  function dock() {
    showEditor('agent');
    sidebarOpen = true;
    if (windowWidth < 1000) compactInspector = true;
  }

  function showDiff() {
    if (!candidate) return;
    if (mode.view !== 'diff') {
      diffClip = candidate.groups.some(g => g.clip && g.clip === selection.clip) ? selection.clip : candidate.groups.find(g => g.clip)?.clip ?? null;
      mode.view = 'diff';
      sidebarOpen = true;
    }
  }

  function locate(group: CandidateGroup, edit = group.edits[0]) {
    if (group.mixBefore) {
      const track = snapshot?.project.tracks.find((item) => item.id === group.track);
      if (track) {
        mode.view = 'mixer';
        inspectMixTrack(track);
        void act({ kind: 'seek', tick: group.start });
        return;
      }
    }
    const track = snapshot?.project.tracks.find((item) => item.clips.some((clip) => clip.id === group.clip));
    if (!track || mode.view === 'diff') {
      showDiff();
      diffClip = group.clip || null;
      focus = edit ? { ...edit } : null;
      return;
    }
    select(track.id, group.clip);
    selection.notes = edit?.before ? [edit.before.id] : [];
    focus = edit ? { ...edit } : null;
    if (mode.view === 'agent') dock();
  }

  function locateFirst() {
    const group = candidate?.groups[0];
    if (group) locate(group);
  }

  function locateAnchor(anchor: NonNullable<Entry['target']>) {
    if (anchor.section) {
      const section = sections.find(section => section.id === anchor.section);
      if (section) { dock(); selectSection(section); }
      return;
    }
    if (!anchor.clip) {
      if (snapshot?.project.end) void act({kind: 'seek', tick: Math.min(anchor.start, snapshot.project.end)});
      return;
    }
    sectionId = null;
    const track = snapshot?.project.tracks.find(item => item.clips.some(clip => clip.id === anchor.clip));
    const clip = track?.clips.find(clip => clip.id === anchor.clip);
    if (!track || !clip) { pushToast('该片段已不在当前工程中。', { tone: 'warning', dedupeKey: 'anchor-missing' }); return; }
    select(track.id, clip.id);
    const start = Math.max(0, Math.min(clip.length - 1, anchor.start - clip.start));
    const anchored = clip.notes.filter(note => anchor.noteIds?.includes(note.id));
    const note = anchored[0] ?? clip.notes.find(note => note.start >= start && note.start < start + anchor.length);
    selection.notes = anchored.length ? anchored.map(note => note.id) : note ? [note.id] : [];
    focus = { before: note ?? null, after: note ?? { id: 0, pitch: 60, start, length: 1, velocity: 1 } };
    dock();
  }

  function regenerate() {
    void act({ kind: 'regenerate_candidate' });
  }

  function toggleLoop() {
    if (!snapshot) return;
    const sectionRange = activeSection && { start: barStart(activeSection.startBar, timeline), end: barStart(activeSection.startBar + activeSection.bars, timeline) };
    const target = sectionRange ?? snapshot.loop ?? (activeClip ? {start: activeClip.start, end: activeClip.start + activeClip.length} : {start: 0, end: snapshot.project.end});
    if (target.end <= target.start) return;
    void act({kind: 'set_loop', enabled: !activeLoop, start: target.start, end: target.end});
  }

  function changeLoopRange(start: number, end: number) {
    if (busy || end <= start) return;
    if (candidate) void act({kind: 'set_audition_range', start, end});
    else void act({kind: 'set_loop', enabled: true, start, end});
  }

  function showSnapshot(next: Snapshot, action?: StudioAction, created?: number | null) {
    const first = snapshot === null;
    if (!snapshot || next.project.path !== snapshot.project.path) {
      arrangementCamera = { width:66, fit:next.project.end >= 16 * next.project.barTicks, left:0, top:0 };
    }
    const previous = snapshot;
    const oldThread = snapshot?.conversations?.activeId;
    const nextThread = next.conversations?.activeId;
    if (oldThread !== nextThread) {
      if (oldThread && slashQuery(draft) === null) threadDrafts.set(oldThread, draft);
      draft = nextThread ? threadDrafts.get(nextThread) ?? '' : '';
      drawerNarrowOpen = false;
    }
    if (action?.kind === 'agent_control' && action.operation.op === 'thread_delete') {
      threadDrafts.delete(action.operation.id);
    }
    if (mode.view === 'diff' && diffClip && snapshot?.candidate && next.candidate) {
      const group = snapshot.candidate.groups.find(item => item.clip === diffClip);
      if (group) diffClip = next.candidate.groups.find(item => item.id === group.id)?.clip || null;
    }
    const tracks = next.project.tracks;
    const finishedHumming = next.candidate?.humming && !snapshot?.candidate?.humming && (snapshot?.hummingProcessing
      || action?.kind === 'stop_recording' || action?.kind === 'transcribe_humming');
    // 只在本工程产生新候选或成功采纳时提示一次。轮询、重开、变体切换都不重播。
    if (first || action?.kind === 'discard') {
      clearTimeout(markTimer);
      markPulse = null;
    } else if ((next.candidate && !snapshot?.candidate && action?.kind !== 'restore_candidate')
      || ((action?.kind === 'accept' || action?.kind==='deliver_goal') && snapshot?.candidate && !next.candidate)) {
      clearTimeout(markTimer);
      markPulse = next.candidate ? 'ready' : 'accepted';
      markTimer = setTimeout(() => { markPulse = null; }, 540);
    }
    const notification = preferences.notifications && agentEvent(snapshot, next, action);
    if (notification) {
      void invoke('studio_notify', {event: notification, english: preferences.language === 'en'})
        .catch(cause => { pushToast('系统通知未发送', { tone: 'warning', detail: String(cause), dedupeKey: 'notify-fail' }); });
    }
    if (action?.kind === 'pause_render_queue') {
      pushToast('队列已暂停，可继续未完成项', { tone: 'info', dedupeKey: 'export' });
    } else if (action?.kind === 'resume_render_queue' && previous?.renderQueueRecovery && !next.renderQueueRecovery && !next.exportJob?.running) {
      pushToast(`已核验全部导出文件 · ${previous.renderQueueRecovery.entries.length}`, { tone: 'success', dedupeKey: 'export' });
    } else if (previous?.exportJob?.running && next.exportJob && !next.exportJob.running) {
      if (next.exportJob.error) {
        pushToast('导出失败', { tone: 'error', detail: next.exportJob.error, dedupeKey: 'export' });
      } else if (next.exportJob.progress >= 1) {
        pushToast(`已导出 ${next.exportJob.path}`, { tone: 'success', dedupeKey: 'export' });
      }
    }
    snapshot = next;
    transport = next.transport;
    if (first) {
      const cleanPath = next.project.path.startsWith('\\\\?\\UNC\\')
        ? `\\\\${next.project.path.slice(8)}`
        : next.project.path.startsWith('\\\\?\\') ? next.project.path.slice(4) : next.project.path;
      exportPath = cleanPath.replace(/(?:\.[^\\/.]+)?$/, '.wav');
      const remembered = next.conversation.lastClip;
      const track = tracks.find((item) => item.clips.some((clip) => clip.id === remembered));
      if (track) select(track.id, remembered);
    }
    if (created != null) {
      if (action?.kind === 'add_track' || action?.kind === 'add_instrument_track' || action?.kind === 'add_bus' || action?.kind === 'add_audio_track' || action?.kind === 'clone_track' || action?.kind === 'apply_template') select(created, tracks.find(item => item.id === created)?.clips[0]?.id ?? null);
      if (action?.kind === 'add_clip' || action?.kind === 'create_first_clip' || action?.kind === 'stop_recording'
        || action?.kind === 'import_wav' || action?.kind === 'import_audio' || action?.kind === 'import_midi' || action?.kind === 'split_audio_clip') {
        const track = tracks.find((item) => item.clips.some((clip) => clip.id === created));
        if (track) select(track.id, created);
      }
      if (action?.kind === 'insert_note') selection.notes = [created];
    }
    const track = tracks.find(item => item.clips.some(clip => clip.id === selection.clip))
      ?? tracks.find(item => item.id === selection.track) ?? tracks[0];
    const clip = track?.clips.find((item) => item.id === selection.clip) ?? track?.clips[0];
    select(track?.id ?? null, clip?.id ?? null);
    if (selection.notes.length) {
      const ids = new Set(clip?.notes.map(note => note.id));
      const surviving = selection.notes.filter(id => ids.has(id));
      if (surviving.length !== selection.notes.length) selection.notes = surviving;
    }
    if (first || finishedHumming || recording || mode.view === 'diff') follow.stop();
    else {
      follow.sync(previous, next, preferences.followAgent, openTake);
      if (preferences.followAgent && !follow.paused && !follow.current) {
        const latest = next.candidate?.groups.at(-1);
        const live = next.agentPreview;
        if (live && live.token !== previous?.agentPreview?.token) {
          pushToast(live.title, { tone: 'info', dedupeKey: 'follow-live' });
        } else if (latest && latest.enabled && latest.fresh && next.candidate?.reviewId !== previous?.candidate?.reviewId) {
          const message = latest.mixBefore && latest.mixAfter
            ? `${latest.title} · ${latest.mixBefore.db} → ${latest.mixAfter.db} dB` : latest.title;
          pushToast(message, { tone: 'info', dedupeKey: 'follow-candidate' });
        }
      }
    }
    if (finishedHumming && mode.view === 'editor') showDiff();
    if (mode.view === 'diff' && !next.candidate) showEditor();
    if (action?.kind === 'select_variant' || action?.kind === 'discard' || action?.kind === 'accept'||action?.kind==='deliver_goal') focus = null;
  }

  const missingPacks = $derived(new Set(snapshot?.project.tracks.filter(t => t.resourcePack &&
    (t.instrumentFallback || snapshot?.pluginInfo.some(p => p.track === t.id && p.slot === 0 && p.missing)))
    .map(t => t.resourcePack)).size);

  async function resourcesChanged(retry: boolean) {
    await refresh();
    if (retry && !recording && !busy) await act({kind: 'retry_projection'});
  }

  async function refresh() {
    if (busy || projectSwitching || readingSnapshot) return;
    readingSnapshot = true;
    const stamp = mutation;
    try {
      if (!snapshot) {
        let progress = await studio.startup(true);
        openingName = progress.name;
        openingStage = '正在读取工程与音频设备…';
        await new Promise(resolve => setTimeout(resolve, 35));
        while (!progress.ready) {
          progress = await studio.startup(false);
          if (progress.ready) break;
          openingStage = '正在准备内置采样…';
          await new Promise(resolve => setTimeout(resolve, 75));
        }
        openingStage = '正在恢复会话与工作区…';
      }
      const next = await studio.snapshot(snapshot);
      if (stamp === mutation && !busy) {
        if (!recording) error = '';
        showSnapshot(next);
      }
    } catch (cause) {
      if (stamp === mutation) error = String(cause);
    } finally {
      readingSnapshot = false;
    }
  }

  async function refreshProgress() {
    if (!snapshot || busy || projectSwitching || readingSnapshot) return;
    readingSnapshot = true;
    const stamp = mutation;
    let reload = false;
    try {
      const next = await studio.activity();
      if (stamp !== mutation || busy) return;
      if (next.revision !== snapshot.project.revision || next.active_thread !== snapshot.conversations?.activeId) reload = true;
      else if (snapshot.autosaving && !next.saving && !next.save_error && next.revision===next.saved_revision
          && next.team?.status!=='running' && snapshot.conversation.team?.status===next.team?.status) {
        snapshot = {...snapshot, saving:false, autosaving:false, saveError:null, playbackRevision:next.playback_revision,
          syncError:next.sync_error, history:{...snapshot.history,saved_revision:next.saved_revision}, project:{...snapshot.project,dirty:false}};
      } else if (next.saving !== snapshot.saving) reload = true;
      else if (next.team?.status === 'running' && next.team.id === snapshot.conversation.team?.id) {
        snapshot = {...snapshot, conversation:{...snapshot.conversation, team:next.team}};
      } else if (!snapshot.saving || next.team?.status !== snapshot.conversation.team?.status) reload = true;
    } catch { reload = true; }
    finally { readingSnapshot = false; }
    if (reload) await refresh();
  }

  async function refreshTransport() {
    if (!snapshot || busy || projectSwitching || readingTransport || readingSnapshot) return;
    readingTransport = true;
    const stamp = mutation;
    try {
      const next = await studio.transport();
      if (stamp === mutation && !busy) transport = next;
    } catch (cause) {
      if (stamp === mutation) error = String(cause);
    } finally {
      readingTransport = false;
    }
  }

  async function toggleThreadDrawer() {
    if (narrowThreads) drawerNarrowOpen = !drawerNarrowOpen;
    else drawerWideOpen = !drawerWideOpen;
    if (drawerOpen) {
      await tick();
      threadDrawer?.focusSearch();
    }
  }

  function controlThread(operation: AgentControl) {
    return act({ kind: 'agent_control', operation });
  }

  function revealConversation() {
    if (mode.view !== 'agent' && (mode.view !== 'editor' || mode.editorPanel !== 'agent' || !sidebarOpen)) mode.view = 'agent';
  }

  async function createThread() {
    if (!busy && !recording && conversations && await controlThread({ op: 'thread_create' })) revealConversation();
  }

  async function selectThread(id: string) {
    if (!busy && !recording && conversations?.activeId !== id && await controlThread({ op: 'thread_select', id })) revealConversation();
  }

  async function closeNarrowThreads() {
    drawerNarrowOpen = false;
    await tick();
    document.querySelector<HTMLButtonElement>('.agent-main .thread-toggle')?.focus();
  }

  const threadCommands = $derived.by((): PaletteCommand[] => {
    if (!conversations) return [];
    return [
      { id: 'thread-create', group: '制作会话', label: '新建制作对话', slash: '/new', shortcut: keys.newThread, keywords: 'new 新建 对话', disabled: busy || recording, run: createThread },
      ...conversations.items.filter(item => item.id !== conversations?.activeId).map(item => ({
        id: `thread-select-${item.id}`, group: '制作会话', label: `切换到 ${item.title}`,
        keywords: `切换 会话 thread ${item.title}`, disabled: busy || recording, run: () => selectThread(item.id),
      })),
    ];
  });

  async function reviewAction(action: StudioAction) {
    const owner = foreignCandidate;
    if (action.kind === 'review_candidate' && owner) {
      if (!await controlThread({ op: 'thread_select', id: owner.id })) return false;
    }
    return act(action);
  }

  async function switchProject(path: string, create: boolean, saveChanges?: boolean) {
    projectSwitching = true;
    mutation += 1;
    pendingMix = null;
    clearTimeout(mixTimer);
    mixTimer = undefined;
    releaseComputerKeys();
    try {
      await Promise.all([computerNoteQueue, actionQueue, mixInFlight, instrumentPreviewQueue]);
      const next = await studio.switchProject(path, create, saveChanges);
      if (snapshot?.project.path !== next.project.path) {
        picked=[];
        channelBank = {density:preferences.mixerDensity,first:null,offset:0,track:null};
        display.paused = false;
        rollViews = new Map();
        rollRange = null;
        selection = { track: null, clip: null, notes: [] };
        sectionId = diffClip = null;
        focus = null;
        threadDrafts.clear();
        draft = '';
        discarded = false;
        noteClipboard = [];
        computerPlaying = false;
        useSelection = true;
        mode = { view: preferences.defaultView, editorPanel: 'inspector' };
        drawerNarrowOpen = false;
        agentSidebarOpen = false;
        mixerInspectorOpen = false;
        clearToasts();
        snapshot = null;
      }
      error = '';
      showSnapshot(next);
      await tick();
    } catch (cause) {
      // 录音收尾或捕获插件设置可能已改变原工程的未保存状态。
      if (snapshot) showSnapshot(await studio.snapshot());
      throw cause;
    } finally {
      projectSwitching = false;
    }
  }

  function act(action: StudioAction): Promise<boolean> {
    if (action.kind === 'add_track') {
      try {
        const profile = localStorage.getItem('barstride.instrument.default');
        if (profile) return act({kind:'add_instrument_track',profile});
      } catch { /* 未启用本地存储时使用默认空轨。 */ }
    }
    if (!snapshot || projectSwitching) return Promise.resolve(false);
    if (mixLocked && (action.kind === 'mix' || action.kind === 'set_master' || action.kind === 'write_automation')) return Promise.resolve(false);
    if (action.kind === 'send') {
      action = { ...action, asyncQuestions: preferences.asyncQuestions, predictInput: preferences.predictInput, language: preferences.language };
    }
    if (action.kind === 'write_automation' && !action.release) {
      actionQueue = actionQueue.then(() => studio.automationSample(action))
        .then(() => true, cause => { error = String(cause); return false; });
      return actionQueue;
    }
    if (action.kind === 'preview_note') {
      actionQueue = actionQueue.then(() => studio.previewNote(action.track, action.pitch, action.velocity))
        .then(() => true, cause => {
          if (action.velocity > 0) error = String(cause);
          return false;
        });
      return actionQueue;
    }
    busy = true;
    mutation += 1;
    // 记录点击时看到的候选，排队期间收到的新快照不能替用户更换操作对象。
    const reviewId = snapshot.candidate?.reviewId;
    queuedActions += 1;
    pendingMix = null;
    clearTimeout(mixTimer);
    mixTimer = undefined;
    actionQueue = actionQueue.then(async () => {
      await mixInFlight;
      return dispatch(action, reviewId);
    });
    return actionQueue;
  }

  function controlInstrumentPreview(profileId: string | null, vst3Path: string | null) {
    if (projectSwitching) return Promise.resolve();
    const result = instrumentPreviewQueue.then(async () => {
      if (profileId || vst3Path) await studio.instrumentPreview(profileId, vst3Path);
      else await studio.stopInstrumentPreview();
      await refreshTransport();
    });
    instrumentPreviewQueue = result.catch(() => {});
    return result;
  }

  function previewMix(track: number, mix: Mix) {
    if (!transport.deviceReady || busy || projectSwitching || mixLocked) return;
    pendingMix = { track, mix };
    scheduleMix();
  }

  function scheduleMix() {
    if (mixTimer !== undefined || mixInFlight || !pendingMix) return;
    mixTimer = setTimeout(() => {
      mixTimer = undefined;
      const next = pendingMix;
      pendingMix = null;
      if (!next || mixLocked) return;
      mixInFlight = studio.previewMix(next.track, next.mix)
        .catch((cause) => { if (!busy) error = String(cause); })
        .finally(() => { mixInFlight = undefined; scheduleMix(); });
    }, 32);
  }

  async function dispatch(action: StudioAction, reviewId?: string | null): Promise<boolean> {
    error = '';
    const prevUndoLabel = snapshot?.undoLabel;
    const prevRedoLabel = snapshot?.redoLabel;
    try {
      const midi = action.kind === 'import_midi' ? await studio.importMidi(action.path, action.start) : null;
      const next = midi ? { snapshot: await studio.snapshot(), created: midi.first_clip }
        : action.kind === 'drop_drum_pad' ? { snapshot: await studio.dropDrumPad(action.track, action.key, action.file), created: null }
        : await studio.dispatch(action, reviewId, snapshot);
      const hadCandidate = !!snapshot?.candidate;
      showSnapshot(next.snapshot, action, next.created);
      if (action.kind === 'save' || (action.kind==='start_save' && !next.snapshot.saving && !next.snapshot.saveError && !next.snapshot.project.dirty)) pushToast(`已保存 ${next.snapshot.project.name}`, { tone: 'success', dedupeKey: 'save' });
      if (action.kind === 'export_wav' || action.kind === 'export_midi') pushToast(`已导出 ${action.path}`, { tone: 'success', dedupeKey: 'export' });
      if (action.kind === 'import_wav' || action.kind === 'import_audio') pushToast('已导入音频', { tone: 'success', dedupeKey: 'import' });
      if (midi) pushToast(`已导入 MIDI · ${midi.tracks.length} 条轨道${midi.ignored_events ? ` · 跳过 ${midi.ignored_events} 个事件` : ''}`, { tone: 'success', dedupeKey: 'import-midi' });
      if (action.kind === 'undo') pushToast(prevUndoLabel ? `已撤销 · ${t(prevUndoLabel)}` : '已撤销上一步操作', { tone: 'info', dedupeKey: 'history' });
      if (action.kind === 'redo') pushToast(prevRedoLabel ? `已重做 · ${t(prevRedoLabel)}` : '已重做操作', { tone: 'info', dedupeKey: 'history' });
      if (action.kind === 'accept' || action.kind === 'deliver_goal') pushToast('已应用候选修改', { tone: 'success', dedupeKey: 'candidate-decision' });
      if (action.kind === 'discard' && hadCandidate) pushToast('已放弃当前候选', { tone: 'info', dedupeKey: 'candidate-decision' });
      if (action.kind === 'restore_candidate') pushToast('已恢复候选', { tone: 'info', dedupeKey: 'candidate-decision' });
      if (action.kind === 'add_effect') pushToast('已添加效果器', { tone: 'success', dedupeKey: 'effect-edit' });
      if (action.kind === 'remove_effect') pushToast('已移除效果器', { tone: 'info', dedupeKey: 'effect-edit' });
      if (action.kind === 'discard') discarded = hadCandidate;
      if (next.snapshot.candidate || action.kind==='deliver_goal' || action.kind === 'accept' || action.kind === 'restore_candidate') discarded = false;
      return true;
    } catch (cause) {
      if (reviewId || ['start_render_queue','resume_render_queue','discard_render_queue','pause_render_queue',
        'preflight_export','verify_package','restore_folder','deliver_goal','measure_loopback','write_automation','finish_automation','set_track_inputs','record_armed','configure_audio','reopen_device','stop_recording','cancel_recording','stop'].includes(action.kind)) {
        try { showSnapshot(await studio.snapshot()); } catch { /* 保留原操作的错误信息 */ }
      }
      const message = String(cause);
      error = message;
      pushToast(message, { tone: 'error', dedupeKey: action.kind === 'restore_candidate' ? 'candidate-decision' : 'action-error' });
      return false;
    } finally {
      queuedActions -= 1;
      busy = queuedActions > 0;
    }
  }

  async function importMedia(format: 'midi' | 'audio', start: number, track?: number) {
    if (busy || recording) return;
    busy = true;
    error = '';
    let path: string | null;
    try {
      path = await (format === 'midi' ? studio.chooseMidi() : studio.chooseAudio());
    } catch (cause) {
      const message = String(cause);
      error = message;
      pushToast(message, { tone: 'error', dedupeKey: 'import-error' });
      return;
    } finally {
      busy = false;
    }
    if (path) await act(format === 'midi' ? { kind: 'import_midi', start, path } : { kind: 'import_audio', track, start, path });
  }

  function computerNote(track: number, pitch: number, velocity: number) {
    computerNoteQueue = computerNoteQueue.then(() => studio.computerMidiNote(track, pitch, velocity)).catch(cause => {
      if (velocity > 0) error = String(cause);
    });
  }

  function releaseComputerKeys() {
    for (const { track, pitch } of heldComputerKeys.values()) computerNote(track, pitch, 0);
    heldComputerKeys.clear();
  }

  function handlesKeys(target: EventTarget | null) {
    // 卷帘用 listbox 表示可多选音符，画布聚焦时仍需接收走带和演奏键。
    return target instanceof Element && Boolean(target.closest(
      'input, textarea, select, [contenteditable]:not([contenteditable="false"]), dialog, [role="textbox"], [role="combobox"], ' +
      '[role="menu"], [role="listbox"]:not(.canvas-frame), .app-menu, .record-popover, .picker-popover'
    ));
  }

  function computerKeyDown(event: KeyboardEvent) {
    const track = computerTrack;
    if (track == null || busy || projectSwitching || event.isComposing || event.ctrlKey || event.altKey || event.metaKey || handlesKeys(event.target)) return;
    const offset = pianoKeys.indexOf(event.code);
    const octaveStep = event.code === 'BracketLeft' ? -1 : event.code === 'BracketRight' ? 1 : 0;
    const velocityStep = event.code === 'Minus' ? -8 : event.code === 'Equal' ? 8 : 0;
    if (offset < 0 && !octaveStep && !velocityStep) return;
    event.preventDefault();
    event.stopPropagation();
    if (event.repeat || heldComputerKeys.has(event.code)) return;
    if (octaveStep) keyboardOctave = Math.min(6, Math.max(0, keyboardOctave + octaveStep));
    else if (velocityStep) keyboardVelocity = Math.min(127, Math.max(1, keyboardVelocity + velocityStep));
    else {
      const pitch = (1 + keyboardOctave) * 12 + offset;
      if (!computerPitchHeld(track, pitch)) computerNote(track, pitch, keyboardVelocity);
      heldComputerKeys.set(event.code, { track, pitch });
    }
  }

  function computerPitchHeld(track: number, pitch: number) {
    return [...heldComputerKeys.values()].some(held => held.track === track && held.pitch === pitch);
  }

  function computerKeyUp(event: KeyboardEvent) {
    const held = heldComputerKeys.get(event.code);
    if (!held) return;
    heldComputerKeys.delete(event.code);
    if (!computerPitchHeld(held.track, held.pitch)) computerNote(held.track, held.pitch, 0);
  }

  function pauseComputerTyping(event: FocusEvent) {
    if (handlesKeys(event.target)) releaseComputerKeys();
  }

  function toggleComputerPlaying() {
    midiDevice = computerMidiId;
    computerPlaying = !computerPlaying;
  }

  function selectMidiInput(event: Event & { currentTarget: HTMLSelectElement }) {
    midiDevice = event.currentTarget.value;
    computerPlaying = midiDevice === computerMidiId;
  }

  async function recordTrack() {
    if (recording || snapshot?.recordingPending) { void act({ kind: 'stop_recording' }); return; }
    releaseComputerKeys();
    await computerNoteQueue;
    if (activeTrack && canRecord) {
      if (activeTrack.kind === 'audio' && snapshot?.trackInputs.some(r=>r.armed)) {
        void act({kind:'record_armed',start:Math.round(transport.tick)});
        return;
      }
      const midiSource = activeTrack.kind === 'midi' ? currentMidiDevice : undefined;
      if (midiSource === computerMidiId) computerPlaying = true;
      void act({ kind: 'start_recording', track: activeTrack.id, start: Math.round(transport.tick), midiDevice: midiSource, mpe:!!midiSource && midiSource!==computerMidiId && recordMPE });
    }
  }

  function locateGhost(track: number, clip: number, note: Note) {
    sectionId = null;
    select(track, clip);
    selection.notes = [note.id];
    focus = { before: null, after: { ...note } };
  }

  onMount(() => {
    let pending = false;
    const unlisten = listen('studio-changed', () => { pending = true; }).catch(cause => {
      error = String(cause);
    });
    window.addEventListener('pointerdown', takeControl, true);
    window.addEventListener('wheel', takeControl, true);
    window.addEventListener('keydown', takeControl, true);
    void refresh().then(() => {
      if (snapshot?.conversation.settings && !snapshot.conversation.settings.running) {
        void act({ kind: 'agent_control', operation: { op: 'connection', request: { op: 'list' } } });
      }
    });
    const playing = setInterval(() => { if (transport.playing || transport.countingIn || transport.instrumentPreviewPlaying) void refreshTransport(); }, 33);
    const conversation = setInterval(() => {
      // WebView2 在逻辑尺寸不变时可能漏发缩放事件。
      display.ratio = window.devicePixelRatio;
      if (pending && !busy && !projectSwitching && !readingSnapshot) {
        pending = false;
        void refresh();
        return;
      }
      if (snapshot && (snapshot.conversation.team?.status==='running' || (snapshot.autosaving && !snapshot.conversation.running && !snapshot.conversation.script_replay?.running && snapshot.conversation.goal?.status!=='running'
          && !snapshot.conversations?.items.some(item=>item.running) && (!transport.playing || snapshot.playbackRevision===snapshot.project.revision))) && !snapshot.exportJob?.running && !snapshot.automationWrite && !recording
          && !snapshot.stretchProcessing && !snapshot.hummingProcessing && !snapshot.conversation.settings?.running
          && !['running','cancelling'].includes(snapshot.longAnalysis?.state??'') && snapshot.separation?.state!=='running' && snapshot.probe?.state!=='running' && !snapshot.differenceJob.running) {
        void refreshProgress();
        return;
      }
      if (snapshot?.saving || (snapshot && transport.playing && !auditionMode && !snapshot.syncError && snapshot.playbackRevision !== snapshot.project.revision) || snapshot?.automationWrite || snapshot?.conversation.script_replay?.running || snapshot?.differenceJob.running || snapshot?.conversation.running || snapshot?.conversation.settings?.running || snapshot?.conversation.goal?.status === 'running'
        || snapshot?.conversations?.items.some(item => item.running)
        || ['running','cancelling'].includes(snapshot?.longAnalysis?.state??'') || snapshot?.probe?.state==='running'
        || snapshot?.separation?.state === 'running' || snapshot?.exportJob?.running || snapshot?.hummingProcessing || snapshot?.stretchProcessing || recording) void refresh();
    }, 150);
    const slotTimer=setInterval(()=>{if(snapshot?.isolatedSlots.length || liveSlots.length)void refreshSlots()},750);
    const idle = setInterval(() => { if (snapshot && !transport.playing && !transport.countingIn && !transport.instrumentPreviewPlaying) void refreshTransport(); }, 600);
    window.addEventListener('keydown', computerKeyDown, true);
    window.addEventListener('keyup', computerKeyUp, true);
    window.addEventListener('blur', releaseComputerKeys);
    document.addEventListener('focusin', pauseComputerTyping);
    return () => {
      void unlisten.then(stop => stop?.());
      follow.stop();
      window.removeEventListener('pointerdown', takeControl, true);
      window.removeEventListener('wheel', takeControl, true);
      window.removeEventListener('keydown', takeControl, true);
      window.removeEventListener('keydown', computerKeyDown, true);
      window.removeEventListener('keyup', computerKeyUp, true);
      window.removeEventListener('blur', releaseComputerKeys);
      document.removeEventListener('focusin', pauseComputerTyping);
      releaseComputerKeys();
      clearInterval(playing);
      clearInterval(conversation);
      clearInterval(idle);
      clearInterval(slotTimer);
      clearTimeout(markTimer);
      pendingMix = null;
      clearTimeout(mixTimer);
    };
  });

  function toggleSidebar() {
    if (mode.view === 'mixer') mixerInspectorOpen = !mixerInspectorOpen;
    else if (mode.view === 'agent') agentSidebarOpen = !agentSidebarOpen;
    else if (mode.view === 'editor' && windowWidth < 1000) compactInspector = !compactInspector;
    else sidebarOpen = !sidebarOpen;
  }

  function shortcut(event: KeyboardEvent) {
    if (event.defaultPrevented || event.isComposing || event.repeat) return;
    const target = event.target instanceof Element ? event.target : null;
    if (projectSwitching || target?.closest('dialog[open]')) return;
    const key = event.key.toLowerCase();
    if (key === 'escape' && (appMenuOpen || recordMenuOpen)) {
      event.preventDefault();
      appMenuOpen = false;
      recordMenuOpen = false;
      return;
    }
    if (key === 'escape' && drawerNarrowOpen) {
      event.preventDefault();
      void closeNarrowThreads();
      return;
    }
    if (handlesKeys(event.target)) return;
    if (key === 'escape' && mode.view === 'diff') { showEditor(); return; }
    if (!snapshot) {
      if (keys.settings && chord(event) === keys.settings) { event.preventDefault(); openAppSettings(); }
      return;
    }
    const inAuditionZone = !target || target === document.body || target === document.documentElement
      || Boolean(target.closest('.review-bar, .piano-roll, .roll-panel, .arrangement-dock, .diff-main, canvas'));
    if (key === 'tab' && !event.shiftKey && !event.ctrlKey && !event.altKey && !event.metaKey
      && candidate && snapshot.audition && !recording && !target?.closest('[role="listbox"]') && inAuditionZone) {
      event.preventDefault();
      if (!busy) void act({ kind: 'audition', candidate: auditionMode === 'original' });
      return;
    }
    const value = chord(event);
    if (!value) return;
    if (!recording && candidate && (value === 'Alt+A' || value === 'Alt+B')) {
      event.preventDefault();
      const canAudition = candidate.fresh && candidate.groups.some(group => group.enabled) && transport.deviceReady;
      if (!busy && canAudition) void act({ kind: 'audition', candidate: value === 'Alt+B' });
      return;
    }
    const id = commandIds.find(k => keys[k] === value);
    if (!id) return;
    if (key === ' ' && (target?.closest('button, summary, [role=option], .thread-drawer, .dock-thread-bar'))) return;
    if (recording && id !== 'settings') {
      if ((id === 'play' || id === 'record') && !busy) { event.preventDefault(); void act({ kind: 'stop_recording' }); }
      return;
    }
    event.preventDefault();
    let action: StudioAction | null = null;
    switch (id) {
      case 'settings': openAppSettings(); return;
      case 'palette': commandPalette?.show(); return;
      case 'newThread': if (conversations && !busy) createThread(); return;
      case 'sidebar': toggleSidebar(); return;
      case 'agent': mode.view = 'agent'; return;
      case 'editor': showEditor(); return;
      case 'mixer': mode.view = 'mixer'; return;
      case 'search':
        mode.view = 'agent';
        if (!drawerOpen) void toggleThreadDrawer();
        else void tick().then(() => threadDrawer?.focusSearch());
        return;
      case 'save': if(snapshot?.saving)return; action = {kind:'start_save'}; break;
      case 'undo': if (snapshot.canUndo) action = {kind:'undo'}; break;
      case 'redo': case 'redoAlt': if (snapshot.canRedo) action = {kind:'redo'}; break;
      case 'rewind': action = {kind:'rewind'}; break;
      case 'record':
        if (!busy && mode.view === 'editor' && (snapshot.recordingPending || canRecord && (activeTrack?.kind === 'audio' || activeTrack?.kind === 'midi' && currentMidiDevice))) void recordTrack();
        return;
      case 'loop': if (!busy && (snapshot.project.end || candidate)) toggleLoop(); return;
      case 'play': case 'resume':
        if (snapshot.audition) action = { kind: 'toggle_audition_playback' };
        else if (transport.playing) action = { kind: 'stop' };
        else if (canPlay()) action = { kind: 'play', resume: id === 'resume' };
        break;
      case 'solo': case 'mute':
        if (id === 'solo' && snapshot.audition) action = {kind:'set_audition_solo', enabled: !auditionConfig?.solo};
        else if (!mixLocked && activeTrack && mode.view === 'editor') {
          const flag = id === 'solo' ? 'solo' : 'muted';
          action = { kind: 'mix', track: activeTrack.id, mix: { ...activeTrack.mix, [flag]: !activeTrack.mix[flag] } };
        }
        break;
      default: {
        const command = paletteCommands.find(item => item.id === id);
        if (!busy && !command?.disabled) command?.run();
        return;
      }
    }
    if (action && !busy) {
      event.preventDefault();
      void act(action);
    }
  }

  function bindAgentScope(target: { kind: 'section'; sectionId: number } | { kind: 'clip'; trackId: number; clipId: number } | { kind: 'project' }) {
    if (target.kind === 'project') {
      useSelection = false;
      return;
    }
    if (target.kind === 'section') {
      sectionId = target.sectionId;
      useSelection = true;
      return;
    }
    sectionId = null;
    select(target.trackId, target.clipId);
    useSelection = true;
  }

  function updatePreferences(next: AppPreferences) {
    const octaveChanged = next.keyboardOctave !== preferences.keyboardOctave;
    const velocityChanged = next.keyboardVelocity !== preferences.keyboardVelocity;
    if (next.followAgent !== preferences.followAgent) {
      if (next.followAgent) resumeFollow();
      else follow.stop();
    }
    if (display.follow !== next.followPlayback) {
      display.follow = next.followPlayback;
      display.paused = false;
    }
    channelBank.density = next.mixerDensity;
    hintStore.delay = next.hintDelay;
    // 切换工作区或调整分栏时，避免重设整页的语言和外观属性。
    const languageChanged = next.language !== preferences.language;
    const appearanceChanged = next.theme !== preferences.theme || next.motion !== preferences.motion || next.density !== preferences.density;
    preferences = next;
    if (languageChanged) setLanguage(next.language);
    if (appearanceChanged) applyAppearance(next);
    savePreferences(next);
    if (octaveChanged) keyboardOctave = next.keyboardOctave;
    if (velocityChanged) keyboardVelocity = next.keyboardVelocity;
  }

  function openAppSettings(tab?: SettingsTab) {
    appMenuOpen = false;
    appSettings?.show(tab);
  }

  async function openDataDirectory() {
    appMenuOpen = false;
    error = '';
    try {
      const path = await studio.openDataDirectory();
      pushToast(`已打开数据目录 ${path}`, { tone: 'info', dedupeKey: 'data-dir' });
    } catch (cause) {
      const message = String(cause);
      error = message;
      pushToast(message, { tone: 'error', dedupeKey: 'data-dir-error' });
      throw cause;
    }
  }

  function closeMenusOnOutsidePointer(event: PointerEvent) {
    if (!appMenuOpen && !recordMenuOpen) return;
    const target = event.target instanceof Element ? event.target : null;
    if (appMenuOpen && !target?.closest('.app-menu-anchor')) appMenuOpen = false;
    if (recordMenuOpen && !target?.closest('.record-menu-anchor')) recordMenuOpen = false;
  }

  function canPlay() {
    return transport.deviceReady && Boolean(snapshot?.project.end);
  }

  const agentProjectSummary = $derived(snapshot ? {
    name: snapshot.project.name,
    source: auditionMode ? auditionNames[auditionMode] : '工程',
    end: Math.max(snapshot.project.end, snapshot.audition?.end ?? (activeLoop ? snapshot.loop?.end ?? 0 : 0), auditionMode === 'candidate' ? candidate?.end ?? 0 : 0),
    preview: auditionMode === 'candidate' ? candidate?.previewTracks : undefined,
    audioOnly: auditionMode === 'difference' || auditionMode === 'reference',
    audition: snapshot.audition,
    bpm: (activeTiming?.bpmTenths ?? snapshot.project.bpmTenths) / 10,
    meter: `${activeTiming?.timeSigNum ?? snapshot.project.timeSigNum}/${activeTiming?.timeSigDen ?? snapshot.project.timeSigDen}`,
    playing: transport.playing || Boolean(snapshot.audition),
    canPlay: canPlay(),
  } : undefined);

  function resize(value: number) {
    sidebarWidths[mode.view] = Math.min(maxSidebar, Math.max(232, value));
  }

  function resizeLowerMixer(value: number) {
    lowerMixerSize = Math.max(MIN_LOWER_MIXER_HEIGHT, Math.min(MAX_LOWER_MIXER_HEIGHT, Math.round(value)));
  }

  const paletteCommands = $derived.by((): PaletteCommand[] => {
    const current = snapshot;
    if (!current) return [];
    const agentBusy = current.conversation.running || current.conversation.goal?.status === 'running' || Boolean(otherRunning);
    const hasHistory = Boolean(current.conversation.context?.has_history || current.conversation.entries.some(entry => entry.role === 'user'));
    const canApplyCandidate = Boolean(candidate && !busy && candidate.fresh && candidate.groups.some(group => group.enabled));
    const playingAudition = Boolean(current.audition);
    const items: PaletteCommand[] = [];
    if (mode.view !== 'agent') {
      items.push(
        {id:'edit-undo',group:'工程编辑',label:'撤销',shortcut:keys.undo,keywords:'undo',disabled:busy||!current.canUndo,run:()=>{void act({kind:'undo'});}},
        {id:'edit-redo',group:'工程编辑',label:'重做',shortcut:keys.redo,keywords:'redo',disabled:busy||!current.canRedo,run:()=>{void act({kind:'redo'});}},
        {id:'export-dialog',group:'工程编辑',label:'导出',keywords:'export WAV FLAC MIDI 分轨',disabled:busy||recording||(!current.project.end&&!candidate&&!current.exportJob&&!current.renderQueueRecovery),run:()=>exportControl?.show()},
        {id:'toggle-metronome',group:'工程编辑',label:'节拍器',keywords:'metronome',active:metronome?.enabled,disabled:busy||recording||!metronome,run:()=>{if(metronome)void act({kind:'set_metronome',enabled:!metronome.enabled});}},
      );
      if (arrangement) items.push(
        {id:'fit-song',group:'工程编辑',label:'适配全曲',keywords:'缩放 zoom fit 时间线',run:()=>arrangement?.fitTimeline()},
        {id:'split-audio',group:'工程编辑',label:'拆分音频片段',keywords:'剪切 split cut',disabled:!arrangement.canSplitHere(),run:()=>arrangement?.splitHere()},
      );
      if (rollEditor) items.push({id:'quantize-notes',group:'工程编辑',label:'量化到吸附网格',keywords:'quantize 音符 对齐',disabled:!rollEditor.canQuantize(),run:()=>rollEditor?.quantize()});
    }
    items.push(
      ...threadCommands,
      { id: 'mode-edit', group: 'Agent 模式', label: '切换到编辑模式', slash: '/edit', keywords: 'edit 编辑', active: agentSelection.mode === 'edit', disabled: agentBusy, run: () => { agentSelection.mode = 'edit'; } },
      { id: 'mode-plan', group: 'Agent 模式', label: '切换到计划模式', slash: '/plan', keywords: 'plan 计划', active: agentSelection.mode === 'plan', disabled: agentBusy, run: () => { agentSelection.mode = 'plan'; } },
      { id: 'mode-ask', group: 'Agent 模式', label: '切换到问答模式', slash: '/ask', keywords: 'ask 问答', active: agentSelection.mode === 'ask', disabled: agentBusy, run: () => { agentSelection.mode = 'ask'; } },
      { id: 'think-fast', group: 'Agent 模式', label: '快速响应（低思考）', slash: '/fast', keywords: 'fast 思考', active: agentSelection.thinking === 'low', disabled: agentBusy, run: () => { agentSelection.thinking = 'low'; } },
      { id: 'think-high', group: 'Agent 模式', label: '深度思考（高思考）', slash: '/think', keywords: 'think high 深度思考', active: agentSelection.thinking === 'high', disabled: agentBusy, run: () => { agentSelection.thinking = 'high'; } },
      { id: 'compact', group: '会话与模型', label: '压缩会话上下文', slash: '/compact', description: '整理上下文并释放 token 预算', keywords: 'compact 压缩 上下文', disabled: busy || agentBusy || !hasHistory, run: () => { void act({ kind: 'agent_control', operation: { op: 'compact' } }); } },
      { id: 'usage', group: '会话与模型', label: '查看用量与上下文', slash: '/stats', description: '缓存命中率、请求诊断与轨迹', keywords: 'stats usage 用量 缓存', run: () => { agentUsage?.show(); } },
      { id: 'settings', group: '会话与模型', label: '模型与连接设置', slash: '/settings', description: '配置模型提供方与音频听音', keywords: 'settings model 模型 连接', run: () => { agentSettings?.show(); } },
      { id: 'toggle-scope', group: '会话与模型', label: useSelection ? '上下文切到整个工程' : '上下文绑定当前选区', slash: '/scope', keywords: 'scope 选区 工程', run: () => { useSelection = !useSelection; } },
    );
    if (candidate) {
      items.push(
        { id: 'diff', group: '候选审查', label: mode.view === 'diff' ? '返回编辑器' : '打开候选对比视图', keywords: 'diff 对比 差异', run: () => { if (mode.view === 'diff') showEditor(); else showDiff(); } },
        { id: 'audition-orig', group: '候选审查', label: '试听原版', keywords: 'audition original 试听 原版', disabled: !canApplyCandidate || !transport.deviceReady, run: () => { void act({ kind: 'audition', candidate: false }); } },
        { id: 'audition-cand', group: '候选审查', label: '试听候选', keywords: 'audition candidate 试听 候选', disabled: !canApplyCandidate || !transport.deviceReady, run: () => { void act({ kind: 'audition', candidate: true }); } },
        { id: 'audition-diff', group: '候选审查', label: '试听差分', keywords: 'audition difference delta 试听 差分 候选减原版', disabled: !canApplyCandidate || !transport.deviceReady, run: () => { void act({ kind: 'audition_difference' }); } },
        { id: 'accept', group: '候选审查', label: '应用候选修改', keywords: 'accept apply 应用 采纳', disabled: !canApplyCandidate, run: () => { void act({ kind: 'accept' }); } },
        { id: 'discard', group: '候选审查', label: '放弃当前候选', keywords: 'discard 放弃 取消', disabled: busy, run: () => { void act({ kind: 'discard' }); } },
      );
    }
    items.push(
      { id: 'dock-agent', group: '工作区与走带', label: mode.view === 'editor' && mode.editorPanel === 'agent' && sidebarOpen ? '展开 Agent 主工作区' : '侧栏停靠对话', keywords: 'dock agent 停靠 展开', run: () => { if (mode.view === 'editor' && mode.editorPanel === 'agent' && sidebarOpen) mode.view = 'agent'; else dock(); } },
      { id: 'view-editor', group: '工作区与走带', label: '切到编辑器视图', shortcut: keys.editor, keywords: 'editor 钢琴卷帘 编排', active: mode.view === 'editor', run: () => { showEditor(); } },
      { id: 'view-mixer', group: '工作区与走带', label: '切到调音台视图', shortcut: keys.mixer, keywords: 'mixer 调音台 混音', active: mode.view === 'mixer', run: () => { mode.view = 'mixer'; } },
      { id: 'layout-split', group: '工作区与走带', label: '编辑器：双栏视图', keywords: 'split 双栏 编排 卷帘', active: mode.view === 'editor' && editorLayout === 'split', run: () => { showEditor(); editorLayout = 'split'; } },
      { id: 'layout-arrangement', group: '工作区与走带', label: '编辑器：编排专注', keywords: 'arrangement 编排 全高 专注', active: mode.view === 'editor' && editorLayout === 'arrangement', run: () => { showEditor(); editorLayout = 'arrangement'; } },
      { id: 'layout-roll', group: '工作区与走带', label: '编辑器：卷帘专注', keywords: 'piano roll 卷帘 全高 专注', active: mode.view === 'editor' && editorLayout === 'roll', run: () => { showEditor(); editorLayout = 'roll'; } },
      { id: 'lower-mixer', group: '工作区与走带', label: lowerMixerOpen ? '收起底部混音与设备链' : '展开底部混音与设备链', keywords: 'quick mixer device chain lower zone 快捷混音 设备链 推子', active: lowerMixerOpen, run: () => { showEditor(); lowerMixerOpen = !lowerMixerOpen; } },
      { id: 'cycle-theme', group: '应用', label: '切换明暗主题', keywords: 'theme dark light 主题 深色 浅色', run: () => { setTheme(preferences.theme === 'dark' ? 'light' : preferences.theme === 'light' ? 'system' : 'dark'); } },
      { id: 'play-toggle', group: '工作区与走带', label: transport.playing || playingAudition ? '停止播放' : '开始播放', shortcut: keys.play, keywords: 'play stop 播放 停止', disabled: busy || (!transport.playing && !playingAudition && !canPlay()), run: () => { void act({ kind: transport.playing || playingAudition ? 'stop' : 'play' }); } },
      { id: 'loop-toggle', group: '工作区与走带', label: activeLoop ? '关闭循环' : '开启循环', shortcut: keys.loop, keywords: 'loop 循环', disabled: busy || (!current.project.end && !candidate), run: () => { toggleLoop(); } },
      { id: 'save', group: '工作区与走带', label: '保存工程', shortcut: keys.save, keywords: 'save 保存', disabled: busy || !!snapshot?.saving, run: () => { void act({ kind: 'start_save' }); } },
      { id:'reference-video', group:'工作区与走带', label:'打开参考视频', keywords:'video 视频 帧 对齐', run:()=>videoReference?.choose() },
      { id: 'project-settings', group: '工作区与走带', label: '打开工程设置（速度 / 拍号 / 段落 / 素材）', keywords: 'project settings bpm tempo 速度 拍号 工程设置 历史 素材', run: () => { projectSettings?.show(); } },
      { id: 'presets', group: '应用', label: '个人音色库', keywords: '音色 预设 收藏 presets', run: () => personalPresets?.show() },
      { id: 'resources', group: '应用', label: '资源下载', keywords: '音色库 扩展包 Surge XT 采样 下载 安装', run: () => openAppSettings('resources') },
      { id: 'app-settings', group: '应用', label: '打开应用设置', shortcut: keys.settings, keywords: 'settings preferences 通用 外观 关于 动效 密度 设置', run: () => openAppSettings() },
      { id: 'memory', group: '会话与模型', label: '管理工程记忆', slash: '/memory', description: '查看、编辑或遗忘当前工程的创作偏好', keywords: 'memory 记忆 偏好', run: () => openAppSettings('memory') },
      { id: 'app-data-dir', group: '应用', label: '打开数据目录', keywords: 'data dir folder 数据目录 缓存 文件夹', run: () => { void openDataDirectory().catch(() => {}); } },
    );
    for (const item of items) if (Object.hasOwn(toolbarCommands, item.id)) item.shortcut = keys[item.id as ToolbarId];
    return items;
  });
</script>

<svelte:window bind:innerWidth={windowWidth} onkeydown={shortcut} onpointerdown={closeMenusOnOutsidePointer} />

{#snippet mixSwitch()}
  {#if candidate && !fileAudition}
    <div class="mix-source" role="group" aria-label="混音试听来源">
      <button aria-pressed={!candidateMix} disabled={!allowCompare} use:hint={{title:'试听原版 (A)',shortcut:'Alt+A'}}
        onclick={() => void act({kind:'audition',candidate:false})}>A 正式工程</button>
      <button aria-pressed={candidateMix} disabled={!allowCompare} use:hint={{title:'试听候选 (B)',shortcut:'Alt+B'}}
        onclick={() => void act({kind:'audition',candidate:true})}>B 候选</button>
      {#if candidateMix}<strong>只读</strong>{/if}
    </div>
    {#if candidateMix && mixTrack}
      {@const base = originalGains?.get(mixTrack.id)}
      <span class="gain-pair" title={mixTrack.name}><b>{mixTrack.name}</b> <span class="mono">A {base ?? '—'}　B {mixTrack.mix.db} dB</span></span>
    {/if}
  {/if}
{/snippet}

{#snippet audioMonitor()}
  <div class="file-monitor panel">
    <strong>{mixSource} · 独立音频</strong>
    <span>试听期间不使用工程通道推子</span>
    <div class="monitor-pair">
      <LevelMeter value={transport.peakLeft} orientation="horizontal" segments={32} label="左声道" />
      <LevelMeter value={transport.peakRight} orientation="horizontal" segments={32} label="右声道" />
    </div>
    <button onclick={() => void act({kind:'stop'})} disabled={busy}>停止试听</button>
  </div>
{/snippet}

{#snippet review(inline: boolean)}
  {#if candidate && snapshot}
    {@const multiClipCandidate = new Set(candidate.groups.map(g => g.clip).filter(Boolean)).size > 1}
    <CandidateReview {agentSelection} {agentConnections} onSettings={() => agentSettings?.show()} {candidate} tracks={snapshot.project.tracks} audition={snapshot.audition} {auditionConfig} {transport} {busy} {timeline}
      scriptThread={foreignCandidate ? undefined : snapshot.conversation}
      modelReview={!foreignCandidate ? snapshot.conversation.candidate_review : null} agentRunning={snapshot.conversation.running || snapshot.conversation.goal?.status === 'running' || Boolean(otherRunning)}
      {inline} comparing={mode.view === 'diff'}
      activeClip={mode.view === 'diff' && multiClipCandidate ? (diffClip ?? candidate.groups.find(g => g.clip)?.clip ?? null) : null}
      onAct={reviewAction} onLocate={locate} onCompare={clip => { showDiff(); if (clip) { diffClip=clip; focus=null; } }}
      onScope={group => bindAgentScope({kind:'clip', trackId:group.track, clipId:group.clip})} onRegenerate={foreignCandidate || snapshot.conversation.pendingTask == null ? undefined : regenerate} />
  {/if}
{/snippet}
{#snippet pendingReview()}{@render review(true)}{/snippet}

{#if snapshot}
  {#key snapshot.project.path}
    <VideoReference bind:this={videoReference} project={snapshot.project.path} {timeline} tracks={candidateMix ? candidate?.previewTracks ?? [] : projectTracks} active={activeClip?.audio?activeClip.id:undefined}
      tick={transport.tick} playing={transport.playing} busy={busy||recording}
      seek={tick=>{if(snapshot && tick<=snapshot.project.timelineEnd)void act({kind:'seek',tick})}}/>
  {/key}
{/if}
<div class="desktop-shell" class:previewing={candidateMix}>
  <header class="topbar">
    <div class="wordmark">
      <BrandMark size={20} />
      <span>BarStride Studio</span>
    </div>
    <ProjectPicker onVideo={snapshot ? ()=>videoReference?.choose() : undefined} project={snapshot?.project} busy={busy || projectSwitching || !!snapshot?.saving} onSwitch={switchProject}
      onOpenSettings={snapshot ? () => projectSettings?.show() : undefined} />
    <nav class="switcher" aria-label="工作区">
      <button aria-pressed={mode.view === 'agent'} onclick={() => { mode.view = 'agent'; }}>
        <BrandMark size={18} agent audition={snapshot?.audition} {transport} pulse={markPulse} pending={Boolean(candidate)}
          thinking={snapshot?.conversation.running} listening={snapshot?.conversation.listening} />Agent
      </button>
      <button aria-pressed={mode.view === 'editor'} onclick={() => showEditor()}>
        <Icon name="midi" size={12} />编辑器
      </button>
      <button aria-pressed={mode.view === 'mixer'} onclick={() => { mode.view = 'mixer'; }}>
        <Icon name="sliders" size={12} />调音台
      </button>
      {#if candidate}<button aria-pressed={mode.view === 'diff'} transition:fade={{ duration: motionDuration(150) }} onclick={showDiff}><Icon name="diff" size={12} />候选对比</button>{/if}
    </nav>
    <div class="transport" aria-label="播放控制">
      {#if auditionMode}<span class="audition-source" aria-live="polite">{mixSource}</span>{/if}
      <div class="transport-deck">
        <button class="icon-btn compact-icon" disabled={busy || !snapshot || recording} aria-label="回到开头"
          use:hint={{ title: '回到开头', detail: '将播放头定位到第 1 小节起点', shortcut: keys.rewind }}
          onclick={() => void act({ kind: 'rewind' })}>
          <Icon name="rewind" size={14} />
        </button>
        <button class="icon-btn compact-icon play-btn" class:playing={transport.playing || Boolean(snapshot?.audition)}
          disabled={busy || recording || (!transport.playing && !snapshot?.audition && !canPlay())}
          aria-label={transport.playing || snapshot?.audition ? '停止' : '播放'}
          use:hint={{ title: transport.playing || snapshot?.audition ? '停止播放' : '开始播放', detail: '播放或暂停当前工程与候选试听', shortcut: keys.play }}
          onclick={() => void act({ kind: transport.playing || snapshot?.audition ? 'stop' : 'play' })}>
          <Icon name={transport.playing || snapshot?.audition ? 'stop' : 'play'} size={13} />
        </button>
        {#if mode.view === 'editor' && (activeTrack?.kind === 'midi' || activeTrack?.kind === 'audio') || recording || snapshot?.recordingPending}
          <div class="record-cluster">
            <button class="icon-btn record-btn" class:compact-icon={!recording && !snapshot?.recordingPending} class:recording
              disabled={busy || (!recording && !snapshot?.recordingPending && (!canRecord || (activeTrack?.kind === 'midi' && !currentMidiDevice)))}
              aria-label={snapshot?.recordingPending ? '重试保存录音' : recording ? recordingLabel : activeTrack?.kind === 'midi' ? '录弹' : '录音'}
              use:hint={{
                title: activeTrack?.kind === 'midi' ? 'MIDI 录弹' : '音频录音',
                detail: activeTrack?.kind === 'midi' && !currentMidiDevice && !recording ? '连接 MIDI 输入设备或开启电脑键盘试奏后开始录弹' : '在当前选中轨道上实时录制演奏或人声',
                shortcut: keys.record,
              }}
              onclick={recordTrack}>
              {#if snapshot?.recordingPending}
                重试保存录音
              {:else if recording}
                {recordingLabel}
              {:else}
                <Icon name="record" size={13} />
              {/if}
            </button>
            {#if mode.view === 'editor' && !recording}
              <div class="record-menu-anchor">
                <button type="button" class="icon-btn compact-icon record-options-btn"
                  class:has-active={Boolean(metronome?.countIn || (computerPlaying && currentMidiDevice === computerMidiId))}
                  aria-label="录制选项" aria-haspopup="dialog" aria-expanded={recordMenuOpen}
                  use:hint={{ title: '录制与输入选项', detail: '设置预备拍倒数、切换 MIDI 录弹设备或启用电脑键盘试奏' }}
                  onclick={() => { recordMenuOpen = !recordMenuOpen; }}>
                  <Icon name="chevron-down" size={11} />
                </button>
                {#if recordMenuOpen}
                  <div class="record-popover popover-down-right" role="group" aria-label="录制与输入选项">
                    {#if metronome}
                      <label class="record-check">
                        <input type="checkbox" checked={metronome.countIn} disabled={busy}
                          onchange={() => void act({ kind: 'set_metronome', enabled: metronome.enabled, countIn: !metronome.countIn })} />
                        <span>预备拍（录制前倒数一小节）</span>
                      </label>
                    {/if}
                    {#if activeTrack?.kind === 'midi' && snapshot}
                      <label class="record-field">
                        <span>MIDI 录弹输入</span>
                        {#if snapshot.midiInputs.length}
                          <select aria-label="MIDI 录弹输入" value={currentMidiDevice} disabled={busy} onchange={selectMidiInput}>
                            {#each snapshot.midiInputs as device (device.id)}<option value={device.id}>{device.id === computerMidiId ? '电脑键盘' : device.name}</option>{/each}
                          </select>
                        {:else}
                          <small>未连接 MIDI 输入设备</small>
                        {/if}
                      </label>
                      {#if currentMidiDevice && currentMidiDevice!==computerMidiId}
                        <label><input type="checkbox" bind:checked={recordMPE} disabled={busy || recording} />MPE 录弹 · 自动通道</label>
                      {/if}
                      {#if snapshot.midiInputs.some(device => device.id === computerMidiId) || computerTrack != null}
                        <button type="button" class="record-keyboard-btn"
                          aria-pressed={computerPlaying && currentMidiDevice === computerMidiId}
                          use:hint={{ title: '电脑键盘试奏', detail: 'Z–M、Q–P 弹奏音符 · [ ] 切八度 · − = 调力度' }}
                          disabled={busy || !transport.deviceReady}
                          onclick={toggleComputerPlaying}>
                          <span>电脑键盘试奏</span>
                          <small class="mono">{computerPlaying && currentMidiDevice === computerMidiId ? '已开启' : 'Z–M / Q–P'}</small>
                        </button>
                      {/if}
                    {/if}
                  </div>
                {/if}
              </div>
            {/if}
          </div>
        {/if}
        {#if metronome && (mode.view !== 'agent' || recording)}
          <span class="tool-sep" aria-hidden="true"></span>
          <button type="button" class="icon-btn compact-icon" disabled={busy || recording} aria-label="节拍器" aria-pressed={metronome.enabled}
            use:hint={{ title: '节拍器', detail: '播放与录制时按小节拍号提供节拍敲击参考' }}
            onclick={() => void act({ kind: 'set_metronome', enabled: !metronome.enabled })}>
            <Icon name="metronome" size={14} />
          </button>
        {/if}
        {#if mode.view !== 'agent' || activeLoop}
          <button class="icon-btn compact-icon" disabled={busy || recording || (!snapshot?.project.end && !candidate)}
            aria-label="循环" aria-pressed={activeLoop}
            use:hint={{ title: '循环播放', detail: '在编排尺拖选的循环区间内往复播放', shortcut: keys.loop }}
            onclick={toggleLoop}>
            <Icon name="loop" size={14} />
          </button>
        {/if}
      </div>
      {#if transport.countingIn}<span class="meter counting-in" role="status">预备拍…</span>{/if}
      <div class="transport-lcd" role="group" aria-label="走带读数">
        <span class="lcd-cell lcd-pos" aria-label="播放位置" use:hint={{ title: '播放位置', detail: '当前播放头所在的小节 · 拍 · 细分位置' }}>
          <small>BAR</small>
          <strong class="mono">{displayedPosition}</strong>
        </span>
        {#if activeTiming}
          {@const shownBpmTenths = bpmDrag?.moved ? bpmDrag.currentTenths : activeTiming.bpmTenths}
          <span class="lcd-div" aria-hidden="true"></span>
          <button type="button" class="lcd-cell timing-btn" class:dragging={bpmDrag?.moved} disabled={!projectSettings || busy || recording}
            aria-label={`速度 ${shownBpmTenths / 10} BPM，拍号 ${activeTiming.timeSigNum}/${activeTiming.timeSigDen}`}
            use:hint={{ title: '速度与拍号', detail: '滚轮或上下拖拽调整光标处生效的速度（Shift 精调 0.1 BPM），单击打开工程设置' }}
            onwheel={onBpmWheel}
            onpointerdown={onBpmPointerDown}
            onpointermove={onBpmPointerMove}
            onpointerup={onBpmPointerUp}
            onpointercancel={() => { bpmDrag = null; }}
            onclick={event => { if (event.detail === 0) projectSettings?.show(); }}>
            <small>BPM</small>
            <strong class="mono">{shownBpmTenths / 10}{#if mode.view !== 'agent'}<em>{activeTiming.timeSigNum}/{activeTiming.timeSigDen}</em>{/if}</strong>
          </button>
        {/if}
      </div>
    </div>
    <div class="file-controls">
      <button class="icon-btn compact-icon" disabled={busy || !snapshot?.canUndo} aria-label="撤销"
        use:hint={{ title: snapshot?.undoLabel ? `撤销${snapshot.undoLabel}` : '撤销', detail: '回退上一步工程编辑操作', shortcut: keys.undo }}
        onclick={() => void act({ kind: 'undo' })}>
        <Icon name="undo" size={14} />
      </button>
      <button class="icon-btn compact-icon" disabled={busy || !snapshot?.canRedo} aria-label="重做"
        use:hint={{ title: snapshot?.redoLabel ? `重做${snapshot.redoLabel}` : '重做', detail: '恢复刚才撤销的编辑操作', shortcut: keys.redo }}
        onclick={() => void act({ kind: 'redo' })}>
        <Icon name="redo" size={14} />
      </button>
      <span class="tool-sep" aria-hidden="true"></span>
      <button class="icon-btn compact-icon save-btn" disabled={busy || !snapshot || snapshot.saving} aria-label="保存"
        use:hint={{ title: '保存工程', detail: snapshot?.project.dirty ? '当前有未保存修改，点击立即落盘' : '当前修订已保存', shortcut: keys.save }}
        onclick={() => void act({ kind: 'start_save' })}>
        <Icon name="save" size={14} />
        {#if snapshot?.project.dirty}<i class="dirty-dot" transition:scale={{ duration: motionDuration(150), start: 0.35 }} aria-hidden="true"></i>{/if}
      </button>
      {#if snapshot}
        {#key snapshot.project.path}
        <ExportControl bind:this={exportControl} exportSolo={!!auditionConfig?.exportSolo} {projectTracks} {candidate} {candidateMix} preflight={snapshot.preflight} review={snapshot.candidate?.reviewId} goalReview={!!snapshot.conversation.goal?.review_open}
          revision={snapshot.project.revision} bounceTrack={activeTrack?.id} exportJob={snapshot.exportJob} recovery={snapshot.renderQueueRecovery} projectName={snapshot.project.name} {timeline}
          projectEnd={snapshot.project.end} loopRange={activeLoop ? snapshot.loop : null}
          bind:exportPath busy={busy || recording} canExport={snapshot.project.end > 0}
          canExportMidi={snapshot.project.tracks.some(track => track.kind === 'midi' && track.clips.length > 0)} onAct={act} {error} />
        {/key}
      {/if}
      <span class="tool-sep" aria-hidden="true"></span>
      <button class="icon-btn compact-icon" aria-expanded={visibleSidebar} aria-label={visibleSidebar ? '收起侧栏' : '展开侧栏'}
        use:hint={{ title: visibleSidebar ? '收起侧栏' : '展开侧栏', detail: '切换轨道检查器、插件链与停靠对话的显示', shortcut: keys.sidebar }}
        onclick={toggleSidebar}>
        <Icon name="sidebar" size={14} />
      </button>
      <div class="app-menu-anchor">
        <button type="button" class="icon-btn compact-icon" aria-label="应用菜单" aria-haspopup="menu" aria-expanded={appMenuOpen}
          use:hint={{ title: '应用菜单', detail: '打开偏好设置、外观主题、音频设备与本地数据目录' }}
          onclick={() => { appMenuOpen = !appMenuOpen; }}>
          <Icon name="menu" size={14} />
        </button>
        {#if appMenuOpen}
          <div class="app-menu popover-down-right" role="menu" aria-label="应用菜单">
            <div class="app-menu-theme" role="group" aria-label="外观主题">
              <span>主题</span>
              <div class="seg-group">
                <button type="button" aria-pressed={preferences.theme === 'dark'} onclick={() => setTheme('dark')}>深色</button>
                <button type="button" aria-pressed={preferences.theme === 'light'} onclick={() => setTheme('light')}>浅色</button>
                <button type="button" aria-pressed={preferences.theme === 'system'} onclick={() => setTheme('system')}>系统</button>
              </div>
            </div>
            <span class="app-menu-sep" aria-hidden="true"></span>
            <button type="button" role="menuitem" disabled={!snapshot || projectSwitching} onclick={() => { appMenuOpen = false; personalPresets?.show(); }}>个人音色库</button>
            <button type="button" role="menuitem" onclick={() => openAppSettings('resources')}>
              <span>资源下载</span>{#if missingPacks}<small>缺少 {missingPacks} 个包</small>{/if}
            </button>
            <button type="button" role="menuitem" onclick={() => openAppSettings()}>
              <span>设置…</span>{#if keys.settings}<kbd class="mono">{keys.settings}</kbd>{/if}
            </button>
            <button type="button" role="menuitem" onclick={() => { void openDataDirectory().catch(() => {}); }}>
              <span>打开数据目录</span>
            </button>
          </div>
        {/if}
      </div>
    </div>
    {#if snapshot && preferences.toolbar.length}
      <div class="quick-tools" role="group" aria-label="常用工具栏">
        {#each preferences.toolbar as id (id)}
          {@const command = paletteCommands.find(item => item.id === id)}
          <button type="button" disabled={!command || command.disabled || busy || recording || projectSwitching}
            aria-pressed={command?.active}
            use:hint={{title:command?.label ?? toolbarCommands[id][0],shortcut:keys[id]}}
            onclick={()=>command?.run()}>{toolbarCommands[id][0]}</button>
        {/each}
        <button class="plain" type="button" onclick={()=>openAppSettings('workspace')}>自定义…</button>
      </div>
    {/if}
  </header>

  {#if snapshot}<PersonalPresets {snapshot} track={activeTrack?.id} {busy} {error} onAct={act} bind:this={personalPresets} />{/if}
  <AppSettings {snapshot} onModels={() => agentSettings?.show()} onInstalled={resourcesChanged} bind:this={appSettings} limits={snapshot?.groupLimits} onLimits={limits => act({ kind: 'set_group_limits', limits })} {busy} {preferences} onChange={updatePreferences} onOpenDataDir={openDataDirectory}>
    {#snippet memory()}
      {#if snapshot}
        {#key snapshot.project.path}
          <MemorySettings {snapshot} onAct={act} {error} busy={busy || recording || projectSwitching} />
        {/key}
      {:else}
        <p>打开工程后，即可管理该工程的创作记忆。</p>
      {/if}
    {/snippet}
    {#if snapshot}
      <AudioDevices report={snapshot.audioDevices} disabled={busy || recording || snapshot.stretchProcessing || Boolean(snapshot.exportJob?.running)} {act} {error} />
    {/if}
  </AppSettings>

  {#if snapshot}
    <ProjectSettings probe={snapshot.probe} packageCheck={snapshot.packageCheck} bind:this={projectSettings} hideTrigger collection={snapshot.collection} assets={snapshot.assets} project={snapshot.project} history={snapshot.history} {busy}
      onMemory={() => openAppSettings('memory')}
      cacheBusy={recording || snapshot.separation?.state === 'running' || snapshot.stretchProcessing || Boolean(snapshot.exportJob?.running)} onAct={act} {error} />
    {#key snapshot.project.path}
    <AgentSettings bind:this={agentSettings} connections={agentConnections} status={snapshot.conversation.settings} {busy} error={error} onAct={act} />
    <AgentUsage bind:this={agentUsage} conversation={snapshot.conversation} revision={snapshot.project.revision} {busy} onAct={act} />
    <CommandPalette bind:this={commandPalette} commands={paletteCommands} />
    <div class:with-sidebar={visibleSidebar} class:dock-left={dockLeft} class:with-threads={drawerOpen && !narrowThreads} class:agent-canvas={mode.view === 'agent'} class="workspace" style:--sidebar={`${sidebarWidth}px`}>
      {#if drawerOpen && conversations}
        {#if narrowThreads}
          <button class="thread-scrim" type="button" aria-label="收起制作会话列表" tabindex={-1} transition:fade={{ duration: motionDuration(150) }} onclick={closeNarrowThreads}></button>
          <div class="thread-drawer-overlay" transition:fly={{ x: -24, duration: motionDuration(180), easing: cubicOut }}>
            <ThreadDrawer teamPasses={snapshot.conversation.team?.pass_usage.length ?? 0} newThreadShortcut={keys.newThread} bind:this={threadDrawer} {conversations} busy={busy || recording} onControl={controlThread} />
          </div>
        {:else}
          <ThreadDrawer teamPasses={snapshot.conversation.team?.pass_usage.length ?? 0} newThreadShortcut={keys.newThread} bind:this={threadDrawer} {conversations} busy={busy || recording} onControl={controlThread} />
        {/if}
      {/if}
      {#if mode.view === 'diff' && candidate}
        <main class="editor-main diff-main">
          <CandidateDiff {candidate} tracks={snapshot.project.tracks} selectedClip={diffClip} {focus} tick={transport.tick} {loopRange} onLoopRange={changeLoopRange}
            audition={snapshot.audition} auditionSolo={Boolean(auditionConfig?.solo)} {transport} {busy}
            compact={windowWidth < 980} {timeline} onAct={act}
            onCompare={() => showEditor()}
            onSelectClip={(clip) => { diffClip = clip; focus = null; }} />
        </main>
      {:else if mode.view === 'agent'}
        <main class="agent-main panel">
          {#key activeThread?.id}
            <AgentChat profiles={snapshot.instrumentProfiles} language={preferences.language} predictInput={preferences.predictInput} showStarterPrompts={preferences.showStarterPrompts} paletteShortcut={keys.palette}
                recoverable={Boolean(discarded || snapshot.recoverableCandidate) && !candidate} {limitReached} onLimits={showGroupLimits} conversation={snapshot.conversation} clip={midiClip} protectedTarget={activeClip?.id} {trackNumber} tracks={snapshot.project.tracks} canCreate={snapshot.project.end === 0}
              section={activeSection} {sections} {activeThread} {threadCommands} {otherRunning} {foreignCandidate} projectSummary={agentProjectSummary}
              pending={candidate !== null && !foreignCandidate} busy={busy || recording} bind:draft bind:useSelection review={pendingReview} {timeline}
              selectedIds={selection.notes} {knownClips} {agentSelection} {agentConnections} onSettings={() => agentSettings?.show()} onUsage={() => agentUsage?.show()}
              onPalette={() => commandPalette?.show()} onSelectThread={selectThread} onToggleThreads={conversations ? toggleThreadDrawer : undefined} threadsOpen={drawerOpen}
              onTogglePlay={() => void act({ kind: transport.playing || snapshot?.audition ? 'stop' : 'play' })}
              onBindScope={bindAgentScope} onAct={act} onReview={showDiff} onAnchor={locateAnchor} onEditor={() => showEditor()} />
          {/key}
        </main>
      {:else if mode.view === 'mixer'}
        {#if fileAudition}
          {@render audioMonitor()}
        {:else if mixMaster}
          {#key auditionMode}
            <Mixer source={mixSwitch} faderLinks={snapshot.project.faderLinks} {originalGains} bind:bank={channelBank} plugins={snapshot.plugins} pluginInfo={snapshot.pluginInfo} tracks={mixTracks} peaks={trackPeaks} trackId={mixTrack?.id ?? null} {transport} masterEffects={mixMaster.masterEffects}
          masterMixAutomation={mixMaster.masterMixAutomation} masterDb={mixMaster.masterDb} parameters={candidateMix ? null : snapshot.pluginParameters} busy={busy || recording || mixLocked} onAct={mixAction} onMixPreview={previewMix} onSelect={selectMixTrack} onInspect={inspectMixTrack} />
          {/key}
        {:else}
          <p role="status">候选已变化，请停止试听后重新选择</p>
        {/if}
      {:else}
        <main class="editor-main" class:layout-arrangement={editorLayout === 'arrangement'} class:layout-roll={editorLayout === 'roll'} class:with-lower-mixer={lowerMixerOpen}
          bind:contentRect={editorBounds} style:--arrangement-height={`${arrangementHeight}px`} style:--lower-mixer-height={`${lowerMixerSize}px`}>
          {#if editorLayout !== 'roll'}
            <div class="panel arrangement-dock">
              <Arrangement task={preferences.musicTask} onTask={chooseTask} onPhrase={focusPhrase} previewClips={arrangementPreview} {mixLocked} {mixTracks} bind:this={arrangement} bind:camera={arrangementCamera} {rollRange} bind:picked playing={transport.playing} loopback={snapshot.loopback} assets={snapshot.assets} project={snapshot.project} tracks={projectTracks} peaks={trackPeaks} end={snapshot.project.end} timelineLimit={snapshot.project.timelineEnd} tick={transport.tick} trackId={selection.track} {loopRange} onLoopRange={changeLoopRange}
                {sections} {sectionId} onSection={selectSection} clipId={selection.clip} busy={busy || recording} pluginParameters={snapshot.pluginParameters}
                {timeline}
                onSelect={(track, clip) => { sectionId = null; select(track, clip); }} onAct={act} onMixPreview={previewMix} onImport={importMedia}
                canHum={canRecord && hummingAvailable && !snapshot.trackInputs.length} canTranscribe={hummingAvailable} />
            </div>
          {/if}
          {#if editorLayout === 'split'}
            <SplitHandle axis="y" label="调整编排区高度（双击切换专注布局）"
              onDragStart={() => { arrangementDragStart = arrangementRatio; }}
              onCancel={() => { resizingRatio = null; }}
              onDragEnd={cancelled => { if (!cancelled) saveSplit(); arrangementDragStart = null; }}
              onReset={cycleEditorLayout}
              onDelta={(delta) => {
                const usable = Math.max(1, editorHeight - lowerMixerHeight);
                const next = Math.max(arrangementMinimum, Math.min(arrangementLimit, arrangementHeight + delta));
                resizingRatio = next / usable;
                if (arrangementDragStart === null) saveSplit();
              }} />
          {/if}
          {#if editorLayout !== 'arrangement'}
          <div class="roll-panel panel">
            {#if candidate}
              <ReviewBar {candidate} audition={snapshot.audition} auditionSolo={Boolean(auditionConfig?.solo)} {transport} busy={busy || recording}
                {timeline} onAct={act} onCompare={showDiff}>
                {#snippet controls()}
                  {#if follow.current}
                    <span class="follow-inline" data-clip={follow.current.clip.id} data-notes={follow.current.clip.notes.length}>
                      <span class="follow-tag">{follow.current.token ? '制作预览' : '编辑候选'}</span>
                      {#if follow.choices.length > 1}
                        <select aria-label="候选片段" value={follow.current.clip.id} onchange={event => follow.choose(Number(event.currentTarget.value), openTake)}>
                          {#each follow.choices as take}
                            <option value={take.clip.id}>{takeName(take)}</option>
                          {/each}
                        </select>
                      {/if}
                      {#if follow.choices.length < 2}<span class="follow-title" title={follow.current.title}>{takeName(follow.current)}</span>{/if}
                      {#if follow.total}<span class="mono">{follow.count}/{follow.total}</span>{/if}
                      {#if follow.paused}<button type="button" class="plain" onclick={resumeFollow}>继续跟随</button>{/if}
                      <button type="button" class="plain" aria-label="返回工程" use:hint={{title:'返回工程',detail:'停止跟随并回到之前的编辑位置'}} onclick={() => follow.stop(true)}><Icon name="back" /></button>
                    </span>
                  {/if}
                {/snippet}
              </ReviewBar>
            {:else if follow.current}
              <div class="follow-strip" data-clip={follow.current.clip.id} data-notes={follow.current.clip.notes.length}>
                <strong>{follow.current.token ? '制作预览' : '编辑候选'}</strong>
                {#if follow.choices.length > 1}
                  <select aria-label="候选片段" value={follow.current.clip.id} onchange={event => follow.choose(Number(event.currentTarget.value), openTake)}>
                    {#each follow.choices as take}
                      <option value={take.clip.id}>{takeName(take)}</option>
                    {/each}
                  </select>
                {/if}
                <span>{follow.current.title}</span>
                {#if follow.total}<span class="mono">{follow.count} / {follow.total}</span>{/if}
                {#if follow.paused}<button class="plain" onclick={resumeFollow}>继续跟随</button>{/if}
                <button class="plain" aria-label="返回工程" use:hint={{title:'返回工程',detail:'停止跟随并回到之前的编辑位置'}} onclick={() => follow.stop(true)}><Icon name="back" /></button>
              </div>
            {/if}
            {#if !follow.current && activeTrack?.kind === 'audio'}
              <div class="audio-detail">
                <h2>{activeTrack.name || `音频轨 ${trackNumber}`}</h2>
                {#key snapshot.project.path}
                  <RecordingPanel {snapshot} track={activeTrack.id} tick={transport.tick} busy={busy || !!activeTrack.frozen || snapshot.conversation.running} onAct={act}/>
                {/key}
                {#if recording && (snapshot.recording === activeTrack.id || snapshot.bankActive && snapshot.trackInputs.some(r => r.track === activeTrack?.id && r.armed))}
                  <p>正在录音</p>
                {:else if activeClip?.audio}
                  {@const clipId = activeClip.id}
                  {@const transformed = activeClip.audio.loopEnd != null || !!currentStretchBeats || activeClip.audio.processed}
                  <div class="stem-actions">
                    {#if !snapshot.stemSeparationAvailable}
                      <button onclick={() => openAppSettings('resources')}>下载音源分离模型</button>
                      <small>HTDemucs 6s</small>
                    {:else}
                      <button disabled={busy || recording || transformed || !!candidate || snapshot.conversation.running || snapshot.hummingProcessing || snapshot.stretchProcessing || snapshot.exportJob?.running || snapshot.separation?.state === 'running'}
                        onclick={() => void act({kind:'separate_audio',clip:clipId})}>音频分轨</button>
                      {#if transformed}
                        <small>请先关闭拉伸、移调和循环</small>
                      {:else if snapshot.separation?.clip === clipId && snapshot.separation.state === 'ready' && snapshot.separation.revision === snapshot.project.revision}
                        <small role="status">已生成六条分轨。试听前请静音原轨，再打开分离总线。</small>
                      {:else if snapshot.separation?.clip === clipId && snapshot.separation.state === 'failed'}
                        <small class="fade-error" role="alert">{snapshot.separation.error}</small>
                      {:else}
                        <small>本地生成六条分轨与重建差值，分离总线默认静音。</small>
                        <small>≤ {Math.ceil(activeClip.audio.frames * 56 / 1048576)} MiB</small>
                      {/if}
                    {/if}
                  </div>
                  <AudioEditor picked={picked.filter(id=>projectTracks.some(track=>track.clips.some(c=>c.id===id)))} revision={snapshot.project.revision} reviewing={!!candidate} analysis={snapshot.longAnalysis} clip={activeClip} {timeline} tick={transport.tick} bind:fadeInMs bind:fadeOutMs busy={busy || recording || !!activeTrack.frozen} onAct={act} />
                  {#if fadeClip}
                    <form class="clip-fades" onsubmit={event => {
                      event.preventDefault();
                      if (fadeInMs !== undefined && fadeOutMs !== undefined && !fadesTooLong)
                        void act({ kind: 'set_audio_clip_fades', clip: fadeClip.id, fade_in_ms: fadeInMs, fade_out_ms: fadeOutMs });
                    }}>
                      <label>淡入（毫秒）<input type="number" min="0" max={fadeClip.limit} step="any" required disabled={busy || recording} bind:value={fadeInMs} /></label>
                      <label>淡出（毫秒）<input type="number" min="0" max={fadeClip.limit} step="any" required disabled={busy || recording} bind:value={fadeOutMs} /></label>
                      <button type="submit" disabled={busy || recording || !!fadesTooLong || fadeInMs === undefined || fadeOutMs === undefined ||
                        (fadeInMs === fadeClip.fadeIn && fadeOutMs === fadeClip.fadeOut)}>应用淡化</button>
                    </form>
                    {#if fadesTooLong}<p class="fade-error" role="status">淡入和淡出合计最多 {fadeClip.limit} 毫秒。</p>{/if}
                  {/if}
                  <form class="clip-fades" onsubmit={event => {
                    event.preventDefault();
                    if (activeClip && stretchSemitones !== undefined)
                      void act({ kind: 'set_audio_stretch', clip: activeClip.id, beats: stretchBeats, semitones: stretchSemitones });
                  }}>
                    <label>拉伸到四分音符拍数<input type="number" min={1 / TICKS_PER_BEAT} max={(snapshot.project.timelineEnd - activeClip.start) / TICKS_PER_BEAT} step="any" placeholder="原长" disabled={busy || recording} bind:value={stretchBeats} /></label>
                    <label>移调（半音）<input type="number" min="-24" max="24" step="1" required disabled={busy || recording} bind:value={stretchSemitones} /></label>
                    <button type="submit" disabled={busy || recording || stretchSemitones === undefined || (stretchBeats === currentStretchBeats && stretchSemitones === currentStretchSemitones)}>应用拉伸与移调</button>
                    {#if activeClip.audio.sourceBpm}<small>源速度 {activeClip.audio.sourceBpm} BPM</small>{/if}
                  </form>
                  {#if crossfadeOptions.length}
                    <div class="clip-fades">
                      {#if crossfadeOptions.length > 1}
                        <label>重叠片段
                          <select bind:value={crossfadeChoice} disabled={busy || recording}>
                            <option value={undefined}>选择片段</option>
                            {#each crossfadeOptions as { other } (other.id)}
                              <option value={other.id}>{beatPosition(other.start, timeline)} · #{other.id}</option>
                            {/each}
                          </select>
                        </label>
                      {/if}
                      <button type="button" disabled={busy || recording || !crossfadePair}
                        onkeydown={event => { if (event.key === ' ') event.stopPropagation(); }} onclick={() => {
                        if (crossfadePair) void act({ kind: 'crossfade_audio_clips', left: crossfadePair.left, right: crossfadePair.right });
                      }}>交叉淡化</button>
                    </div>
                  {/if}
                {:else}
                  <p>在编排区定位起点后，点击「录音」或从「导入」菜单选择音频。</p>
                {/if}
              </div>
            {:else}
            {#if snapshot.recordingKind === 'midi' && snapshot.recording === activeTrack?.id}<p class="recording-note" role="status">{transport.countingIn ? '预备拍…' : '正在录弹'}</p>{/if}
            {#key follow.current ? 'candidate' : 'project'}
            <PianoRoll revision={snapshot.project.revision} bind:this={rollEditor} phraseBars={preferences.phraseBars} previewEdits={preferences.previewEdits} clip={rollClip} rememberedViews={follow.current ? undefined : rollViews} onRange={(range) => {rollRange = range;}} drumKeys={rollTrack?.instrumentFallback?.drumMap ?? rollTrack?.instrumentProfile?.drumMap} clipLabel={rollClip ? `${rollTrack?.name || 'MIDI'} · 全曲${barSpan(rollClip.start, rollClip.start + rollClip.length, timeline)}` : ''}
              tick={transport.tick} edits={follow.current ? [] : editorEdits} focus={follow.current ? follow.focus : focus} selectedIds={follow.current ? follow.selected : selection.notes} {loopRange} onLoopRange={changeLoopRange}
              trackId={follow.current && !knownClips.has(follow.current.clip.id) ? null : selection.track} tracks={snapshot.project.tracks} {sections} {timeline}
              canEditControls={!follow.current && !busy && !recording && !activeTrack?.frozen} canEditNotes={!busy && !recording && !rollTrack?.frozen && !rollClip?.agentLocked}
              clipboard={noteClipboard} onCopy={notes => { noteClipboard = notes.map(note => ({ ...note })); }} onGhost={locateGhost}
              onDock={!visibleSidebar || mode.editorPanel !== 'agent' ? dock : undefined}
              canVary={Boolean(!follow.current && midiClip && !midiClip.agentLocked && !busy && !candidate && !recording)}
              onSelect={(ids) => { if (follow.current) follow.selected = ids; else selection.notes = ids; if (ids.length) sectionId = null; }} onEdit={editRoll} />
            {/key}
            {/if}
          </div>
          {/if}
          {#if lowerMixerOpen}
            <SplitHandle axis="y" label="调整底部混音与设备链高度"
              onDragStart={() => { lowerMixerDragStart = lowerMixerSize; }}
              onCancel={() => { if (lowerMixerDragStart !== null) { lowerMixerSize = lowerMixerDragStart; lowerMixerDragStart = null; } }}
              onDragEnd={() => { lowerMixerDragStart = null; }}
              onReset={() => { lowerMixerSize = DEFAULT_LOWER_MIXER_HEIGHT; }}
              onDelta={(delta) => resizeLowerMixer(lowerMixerSize - delta)} />
            {#if fileAudition}
          {@render audioMonitor()}
        {:else if mixMaster}
          {#key auditionMode}
            <QuickMixer source={mixSwitch} {originalGains} tracks={mixTracks} peaks={trackPeaks} trackId={mixTrack?.id ?? null} {transport} masterDb={mixMaster.masterDb} closeShortcut={keys['lower-mixer']}
              revision={snapshot.project.revision} plugins={snapshot.plugins} pluginInfo={snapshot.pluginInfo} parameters={candidateMix ? null : snapshot.pluginParameters}
              busy={busy || recording || mixLocked}
              onSelect={(track) => selectMixTrack(track.id)}
              onInspect={(track) => { selectMixTrack(track.id); showEditor('inspector'); sidebarOpen = true; }}
              onAct={mixAction} onMixPreview={previewMix}
              onOpenMixer={() => { mode.view = 'mixer'; }}
              onClose={() => { lowerMixerOpen = false; }} />
          {/key}
        {:else}
          <p role="status">候选已变化，请停止试听后重新选择</p>
        {/if}
          {/if}
        </main>
      {/if}

      {#if visibleSidebar}
        <SplitHandle axis="x" label="调整侧栏宽度"
          onDragStart={() => { sidebarDragStart = sidebarWidths[mode.view]; }}
          onCancel={() => { if (sidebarDragStart !== null) { sidebarWidths[mode.view] = sidebarDragStart; sidebarDragStart = null; } }}
          onDragEnd={() => { sidebarDragStart = null; }}
          onReset={() => { sidebarWidths[mode.view] = DEFAULT_SIDEBAR_WIDTHS[mode.view]; }}
          onDelta={(delta) => resize(sidebarWidth + (dockLeft ? delta : -delta))} />
        <aside class="sidebar panel" aria-label="工作区侧栏">
          {#if mode.view === 'agent'}
            <div class="project-context">
              <div class="section-heading context-head">
                <h2>当前工程</h2>
                <span class="status-chip" class:success={!snapshot.syncError && transport.deviceReady} class:warning={Boolean(snapshot.syncError) || !transport.deviceReady}>
                  {!transport.deviceReady ? '设备未就绪' : snapshot.syncError ? '同步异常' : '已同步'}
                </span>
              </div>
              <strong title={snapshot.project.path}>{snapshot.project.name}</strong>
              <span class="context-meta">{snapshot.project.tracks.length} 条轨道 · {snapshot.project.bpmTenths / 10} BPM · {snapshot.project.timeSigNum}/{snapshot.project.timeSigDen}{#if snapshot.project.timingPoints.length} · {snapshot.project.timingPoints.length} 个变点{/if}</span>
              {#if activeTrack || activeClip || snapshot.project.keySignature}
                <div class="context-tags">
                  {#if activeTrack}<span class="tag-pill active">{activeTrack.name || `MIDI 轨 ${trackNumber}`}</span>{/if}
                  {#if activeClip}<span class="tag-pill">{barSpan(activeClip.start, activeClip.start + activeClip.length, timeline)}</span>{/if}
                  {#if snapshot.project.keySignature}<span class="tag-pill">{snapshot.project.keySignature}</span>{/if}
                </div>
              {/if}
              <div class="context-actions">
                {#if candidate}<button onclick={showDiff}><Icon name="diff"/>查看候选差异</button>{/if}
                <button onclick={dock} use:hint={{title:'侧栏停靠对话', detail:'回到编辑器，在侧栏继续当前对话'}}><Icon name="chat-dock"/>侧栏停靠对话</button>
              </div>
            </div>
          {:else if mode.view === 'editor'}
            <div class="pane-tabs">
              <nav class="switcher" aria-label="侧栏视图">
                <button aria-pressed={mode.editorPanel === 'inspector'} onclick={() => showEditor('inspector')}>{activeSection ? '段落和声' : '轨道检查'}</button>
                <button aria-pressed={mode.editorPanel === 'agent'} onclick={() => showEditor('agent')}>Agent 对话</button>
              </nav>
              {#if mode.editorPanel === 'agent'}
                <button type="button" class="workspace-icon" aria-label="展开 Agent 主工作区"
                  use:hint={{title:'展开 Agent 主工作区',detail:'在主工作区继续当前对话，查看制作记录与候选作品'}}
                  onclick={() => { mode.view = 'agent'; }}><Icon name="expand" size={15}/></button>
              {/if}
            </div>
          {/if}
          {#if mode.view === 'diff'}
            <div class="inspector-scroll">{@render review(false)}</div>
          {:else if mode.view === 'mixer'}
            <div class="inspector-scroll">
              {#key (mixTrack?.id ?? 0) + ':' + auditionMode}
                {#if fileAudition}<p class="file-note">{mixSource} · 独立音频</p>
                {:else if mixMaster}
                  {#if candidateMix}<div class="preview-note">B 候选 · 只读</div>{/if}
                  <TrackInspector onResources={() => openAppSettings('resources')} track={mixTrack} tracks={mixTracks} peaks={trackPeaks} trackNumber={mixTrack ? mixTracks.indexOf(mixTrack) + 1 : 0} plugins={snapshot.plugins} pluginInfo={snapshot.pluginInfo} scanFailures={snapshot.scanFailures} instrumentProfiles={snapshot.instrumentProfiles} parameters={candidateMix ? null : snapshot.pluginParameters}
                  tick={transport.tick} {timeline} masterDb={mixMaster.masterDb}
                  showMix={false} busy={busy || recording || mixLocked} {transport} onAct={mixAction} onMixPreview={previewMix} onInstrumentPreview={controlInstrumentPreview} />
                {/if}
              {/key}
            </div>
          {:else if mode.view === 'editor'}
            {#if mode.editorPanel === 'agent'}
              {#if conversations}
                <div class="dock-thread-bar">
                  <select aria-label="当前制作对话" value={conversations.activeId} disabled={busy || recording}
                    onchange={event => selectThread(event.currentTarget.value)}>
                    {#each conversations.items as item (item.id)}
                      <option value={item.id}>{item.title}{item.questionId ? '（待回复）' : item.running ? '（运行中）' : item.hasPendingCandidate ? '（待审查）' : ''}</option>
                    {/each}
                  </select>
                  <button type="button" aria-label="新建制作对话" aria-keyshortcuts={keys.newThread.replace("Ctrl","Control") || undefined} title={keys.newThread || undefined} disabled={busy || recording} onclick={createThread}>
                    <svg aria-hidden="true" width="14" height="14" viewBox="0 0 16 16" fill="none"><path d="M8 3v10M3 8h10" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" /></svg>
                  </button>
                </div>
              {/if}
              <div class="docked-chat">
                {#key activeThread?.id}
                  <AgentChat profiles={snapshot.instrumentProfiles} language={preferences.language} predictInput={preferences.predictInput} showStarterPrompts={preferences.showStarterPrompts} paletteShortcut={keys.palette}
                recoverable={Boolean(discarded || snapshot.recoverableCandidate) && !candidate} {limitReached} onLimits={showGroupLimits} conversation={snapshot.conversation} clip={midiClip} protectedTarget={activeClip?.id} {trackNumber} tracks={snapshot.project.tracks} canCreate={snapshot.project.end === 0}
                    section={activeSection} {sections} {activeThread} {threadCommands} {otherRunning} {foreignCandidate}
                    pending={candidate !== null && !foreignCandidate} busy={busy || recording} docked bind:draft bind:useSelection {timeline}
                    selectedIds={selection.notes} {knownClips} {agentSelection} {agentConnections} onSettings={() => agentSettings?.show()} onUsage={() => agentUsage?.show()}
                    onPalette={() => commandPalette?.show()} onSelectThread={selectThread}
                    onBindScope={bindAgentScope} onAct={act} onReview={locateFirst} onAnchor={locateAnchor} onEditor={() => showEditor()} />
                {/key}
              </div>
            {:else if inspectorReady}
              <div class="inspector-scroll">
                {#if activeSection}
                  {#key activeSection.id}
                    <SectionHarmonyPanel section={activeSection} {sections} revision={snapshot.project.revision}
                      {busy} pending={candidate !== null} onAct={act} />
                  {/key}
                {:else}
                  {#key (mixTrack?.id ?? 0) + ':' + auditionMode}
                    {#if fileAudition}<p class="file-note">{mixSource} · 独立音频</p>
                {:else if mixMaster}
                  {#if candidateMix}<div class="preview-note">B 候选 · 只读</div>{/if}
                  <TrackInspector onResources={() => openAppSettings('resources')} track={mixTrack} tracks={mixTracks} peaks={trackPeaks} trackNumber={mixTrack ? mixTracks.indexOf(mixTrack) + 1 : 0} plugins={snapshot.plugins} pluginInfo={snapshot.pluginInfo} scanFailures={snapshot.scanFailures} instrumentProfiles={snapshot.instrumentProfiles} parameters={candidateMix ? null : snapshot.pluginParameters}
                      tick={transport.tick} {timeline} masterDb={mixMaster.masterDb} busy={busy || recording || mixLocked} {transport}
                      onAct={mixAction} onMixPreview={previewMix} onInstrumentPreview={controlInstrumentPreview} />
                {/if}
                  {/key}
                {/if}
              </div>
            {/if}
          {/if}
        </aside>
      {/if}
    </div>
    {/key}
  {:else}
    <main class="startup panel">
      {#if error}
        <h1>工程未打开</h1>
        <p role="alert">{error}</p>
        <button onclick={() => { error = ''; void refresh(); }}>重新连接</button>
      {:else}
        <div class="startup-progress" role="status">
          <Icon name="midi" size={24}/>
          <div><strong>{openingName || 'BarStride Studio'}</strong><p>{t(openingStage)}</p></div>
          <span aria-hidden="true" class="waiting"></span>
        </div>
      {/if}
    </main>
  {/if}

  <dialog id="safe-plugins" class="studio-dialog" aria-label="恢复插件">
    <DialogClose/>
    <h2>安全模式 · 已跳过的 VST3</h2>
    <p>普通恢复在宿主内加载插件。隔离恢复仅本次有效，支持单声道或立体声效果器与 MIDI 乐器，每槽最多 64 条已有参数曲线。侧链和旁通自动化需普通恢复。隔离断开时效果器回退干声，乐器静音。</p>
    {#each snapshot?.isolatedSlots ?? [] as plugin}
      {@const live=liveSlots.find(p=>p.track===plugin.track && p.slot===plugin.slot)}
      {@const report=live ?? snapshot?.pluginInfo.find(p=>p.track===plugin.track && p.slot===plugin.slot)?.isolation}
      <p>#{plugin.track} · {plugin.slot} · {report?.status ?? '—'}
        {#if live?.automation_lanes} · {t('参数曲线')} {live.automation_lanes} · {t('自动化写入次数')} {live.automation_writes ?? 0}{/if}
        <button disabled={busy || recording || transport.playing} onclick={()=>void act({kind:'skip_isolated_plugin',track:plugin.track,slot:plugin.slot})}>停止隔离并跳过</button>
        <button disabled={busy || recording || transport.playing} onclick={()=>void act({kind:'restore_plugin',track:plugin.track,slot:plugin.slot,isolate:true})}>重启隔离进程</button>
        <button disabled={busy || recording || transport.playing} onclick={()=>void act({kind:'restore_plugin',track:plugin.track,slot:plugin.slot})}>切回宿主加载</button>
      </p>
    {/each}
    {#if snapshot?.interruptedLoad}
      <p>上次插件加载中断。可逐槽确认恢复，或排除故障后再允许下次启动尝试全部插件。</p>
      <button disabled={busy || recording} onclick={()=>void act({kind:'retry_plugin_startup'})}>下次重开尝试正常加载</button>
    {/if}
    {#if (snapshot?.skippedPlugins.length ?? 0)>1}
      <button disabled={busy || recording || snapshot?.probe?.state==='running' || selectedSlots.length<2 || selectedSlots.length>4}
        onclick={probeSelected}>{t('连续隔离所选插件')} · {selectedSlots.length} / 4</button>
    {/if}
    {#each snapshot?.skippedPlugins ?? [] as plugin}
      {@const probeId=snapshot?.probe?.probe_id}
      {@const slotState=snapshot?.probe?.isolations?.find(p=>p.track===plugin.track && p.slot===plugin.slot)}
      {#if (snapshot?.skippedPlugins.length??0)>1}
        <label><input type="checkbox" bind:group={isolatedSlots} value={slotKey(plugin)} disabled={busy || snapshot?.probe?.state==='running'}/>
          {t('授权虚拟诊断')} · #{plugin.track} / {plugin.slot} · {plugin.path}</label>
      {/if}
      {#if slotState}
        <p>#{plugin.track} / {plugin.slot} · {slotState.status} · {t('处理块')} {slotState.processed} · {t('累计干声回退')} {slotState.dry_frames}{#if slotState.midi_lost} · {t('丢失 MIDI')} {slotState.midi_lost}{/if}
          {#if slotState.output_channels} · {t('输入与输出通道数')} {slotState.input_channels} → {slotState.output_channels}{/if}
          {#if slotState.automation_lanes} · {t('参数曲线')} {slotState.automation_lanes} · {t('自动化写入次数')} {slotState.automation_writes ?? 0}{/if}
          · {t('最长干声段')} {slotState.longest_dry ?? 0} · {t('湿声重入')} {slotState.wet_returns ?? 0}
          {#if slotState.dry_ratio!=null} · {t('干声占比')} {(slotState.dry_ratio*100).toFixed(3)}%{/if}
          · {t('回湿淡化帧')} {slotState.fade_frames??0}
          · {t('非有限采样')} {slotState.invalid_frames ?? 0} {slotState.load_error??''}</p>
        {#if probeId && snapshot?.probe?.bridge && snapshot.probe.state==='running' && ['active','latency_exceeded'].includes(slotState.status) && slotState.restart_ack!=null && slotState.parameter_ack!=null}
          <details>
            <summary>{t('临时调整诊断实例')} · #{plugin.track} / {plugin.slot}</summary>
            {#key probeId+'-'+slotKey(plugin)+'-'+slotState.restart_ack}
              <form onsubmit={event=>{
                event.preventDefault();
                const data=new FormData(event.currentTarget);
                if(snapshot)void act({kind:'adjust_probe_slot',probe_id:probeId,authorize:{...plugin,revision:snapshot.project.revision},
                  generation:slotState.restart_ack!,parameter:Number(data.get('parameter')),value:Math.round(Number(data.get('value'))*1000000)});
              }}>
                <label>{t('参数 ID')} <input name="parameter" type="number" required min="0" max="4294967295"/></label>
                <label>{t('归一化值')} <input name="value" type="number" required min="0" max="1" step="0.000001"/></label>
                <button type="submit" disabled={busy || (slotState.parameter_sequence??0)>slotState.parameter_ack}>{t('仅本次诊断')}</button>
              </form>
            {/key}
            {slotState.parameter_error ?? (slotState.parameter_ack>0 && slotState.parameter_rejected===slotState.parameter_ack?t('参数拒绝'):t('参数回执'))} · {slotState.parameter_ack}
          </details>
        {/if}
      {/if}
      {#if snapshot?.portablePlugins}
        <button disabled={busy || recording} onclick={async()=>{
          try{const path=await studio.chooseVst3();
            if(path) await act({kind:'relink_plugin',track:plugin.track,slot:plugin.slot,path});
          }catch(e){error=String(e);}
        }}>选择本机插件并授权此槽 #{plugin.track} / {plugin.slot}</button>
      {/if}
      <p><button disabled={busy || recording || snapshot?.probe?.state==='running'}
        onclick={() => snapshot && void act({kind:'probe_playback',start:0,audible:true,bridge:true,authorize:{...plugin,revision:snapshot.project.revision}})}>仅本次隔离试听</button>
        <button disabled={busy || recording || snapshot?.probe?.state==='running'}
          onclick={() => snapshot && void act({kind:'probe_playback',start:0,isolate:true,authorize:{...plugin,revision:snapshot.project.revision}})}>单槽隔离诊断</button>
        {#if snapshot?.probe?.state==='running' && snapshot.probe.bridge && slotState && ['exited','stalled','latency_exceeded','restart_failed'].includes(slotState.status) && (slotState.restarts??0)===(slotState.restart_ack??0)}
          <button disabled={busy || recording} onclick={()=>snapshot && probeId && slotState?.restart_ack!=null && void act({kind:'restart_probe_slot',probe_id:probeId,generation:slotState.restart_ack,authorize:{...plugin,revision:snapshot.project.revision}})}>只重启故障插件</button>
        {:else}
          <button disabled={busy || recording || snapshot?.probe?.state==='running'} onclick={()=>snapshot && void act({kind:'probe_playback',start:0,isolate:true,bridge:true,authorize:{...plugin,revision:snapshot.project.revision}})}>持续单槽诊断</button>
        {/if}
      {#if plugin.slot!==0}
        <button disabled={busy || recording || snapshot?.probe?.state==='running'}
          onclick={() => snapshot && void act({kind:'probe_playback',start:0,audible:true,bridge:true,bypass:{...plugin,revision:snapshot.project.revision}})}>仅本次旁通此效果</button>
      {/if}
      <button disabled={busy || recording || transport.playing} onclick={()=>void act({kind:'restore_plugin',track:plugin.track,slot:plugin.slot,isolate:true})}>隔离恢复</button>
      <button disabled={busy || recording || transport.playing} onclick={() => void act({kind:'restore_plugin', track:plugin.track, slot:plugin.slot})}>恢复轨道 #{plugin.track} · 槽 #{plugin.slot}</button> {plugin.path}</p>
    {:else}<p>本工程没有跳过的插件。</p>{/each}
    {#if snapshot?.probe?.state==='running' && (snapshot.probe.audible || snapshot.probe.bridge)}
      <button onclick={()=>void act({kind:'cancel_probe'})}>停止隔离试听</button>
    {:else if snapshot?.probe?.error}<p role="alert">{snapshot.probe.error}</p>{/if}
    {#if error}<p role="alert">{error}</p>{/if}
  </dialog>
  <footer class="statusbar" role="status" title={snapshot?.saveError || snapshot?.hummingError || snapshot?.syncError || undefined}>
    {#if snapshot}
      {#if snapshot.automationWrite}
        <span title={snapshot.automationWrite.targets.map(g=>'#'+g.track+' '+g.target.kind+' '+g.mode).join(' / ')}>写入 · {snapshot.automationWrite.targets.length} 个参数</span>
        <button disabled={busy} onclick={() => void act({kind:'finish_automation',cancel:false})}>结束写入</button>
        <button disabled={busy} onclick={() => void act({kind:'finish_automation',cancel:true})}>取消写入</button>
      {/if}
      {#if snapshot.probe?.audible && snapshot.probe.state==='running'}
        <button onclick={()=>void act({kind:'cancel_probe'})}>停止隔离试听</button>
      {/if}
      {#if snapshot.safePlugins}
        <button class:limit-link={snapshot.skippedPlugins.length>0} use:hint={{title:'安全模式',detail:'查看跳过的外部插件和恢复选项'}} onclick={() => {void refreshSlots();document.querySelector<HTMLDialogElement>('#safe-plugins')?.showModal()}}>安全模式{#if snapshot.skippedPlugins.length} · 已跳过 {snapshot.skippedPlugins.length} {t('个插件',snapshot.skippedPlugins.length)} · 查看{/if}{slotFault?' · 隔离异常，请检查干声回退':''}</button>
      {/if}
      <button class="plain follow-switch" aria-pressed={preferences.followAgent} use:hint={{title:'跟随 Agent',detail:'制作时自动定位到 Agent 正在编辑的片段'}}
        onclick={() => updatePreferences({ ...preferences, followAgent: !preferences.followAgent })}><Icon name="follow" size={13}/>跟随 Agent</button>
      {#if follow.paused && !follow.current && preferences.followAgent}
        <button class="plain" onclick={resumeFollow}>继续跟随</button>
      {/if}
      <span class="tool-sep" aria-hidden="true"></span>
      <span>工程修订 {snapshot.project.revision} · {snapshot.project.autosave ? '自动保存' : '手动保存'}</span>
      {#if snapshot.autosaving}<span>正在自动保存</span>{:else if snapshot.saving}<button disabled={busy} onclick={()=>void act({kind:'cancel_save'})}>正在保存 · 取消</button>{:else if snapshot.project.dirty}<span class="unsaved">* 未保存</span>{/if}
      <span class:sync-warning={Boolean(snapshot.syncError) || !transport.deviceReady} class="sync-state">
        <i></i>{!transport.deviceReady ? '音频设备未就绪' : auditionMode ? `${transport.playing ? '正在试听' : '已暂停试听'}${auditionNames[auditionMode]}` : snapshot.syncError ? '播放同步失败' : snapshot.playbackRevision === snapshot.project.revision ? '播放已同步' : '播放待同步'}
      </span>
      {#if !transport.deviceReady}<button class="plain reconnect" disabled={busy} onclick={() => void act({kind: 'reopen_device'})}>重连设备</button>{/if}
      {#if (discarded || snapshot?.recoverableCandidate) && !candidate}
        <span class="tool-sep" aria-hidden="true"></span>
        <span>{discarded ? '已放弃候选' : `待审候选 · ${snapshot?.recoverableCandidate?.groups} 组`}</span>
        {#if limitReached}
          <button class="plain limit-link" disabled={busy} onclick={showGroupLimits}
            use:hint={{title:'查看候选上限',detail:'在通用设置中调整单候选累计上限，然后返回恢复候选'}}>
            超出上限 {snapshot?.groupLimits.candidate} · 查看上限
          </button>
        {:else}
          <button class="plain reconnect" disabled={busy} onclick={() => void act({kind: 'restore_candidate'})}>恢复候选</button>
        {/if}
        {#if snapshot?.recoverableCandidate}<button class="plain" disabled={busy} onclick={() => void act({kind: 'discard'})}>放弃存档</button>{/if}
      {/if}
      {#if mode.view !== 'mixer'}<div class="stereo" aria-label="主输出电平" use:hint={{ title: '主输出立体声电平', detail: '实时显示主输出左右声道电平' }}>
        <LevelMeter value={transport.peakLeft} orientation="horizontal" segments={10} label="左声道" />
        <LevelMeter value={transport.peakRight} orientation="horizontal" segments={10} label="右声道" />
      </div>{/if}
      {#if computerTrack != null}<span class="status-message" title="[ ] 调八度 · − = 调力度">Z–M / Q–P · C{keyboardOctave} · 力度 {keyboardVelocity}</span>{/if}
      {#if recording || snapshot.recordingPending}
        <button class="plain" disabled={busy} onclick={() => {
          if (window.confirm('放弃这次录音？')) void act({kind: 'cancel_recording'});
        }}>放弃录音</button>
      {/if}
      {#if snapshot.differenceJob.running}
        <span class="status-message live-status" role="status">{snapshot.differenceJob.autoplay ? '正在生成差分，完成后试听…' : '正在后台缓存差分…'}</span>
        <button class="plain" disabled={busy} onclick={() => void act({kind: 'cancel_difference'})}>取消差分</button>
      {:else if snapshot.audition?.difference && snapshot.differenceJob.levels}
        {@const levels = snapshot.differenceJob.levels}
        <span class="status-message mono" role="status">
          {snapshot.differenceJob.mode === 'raw' ? '原始' : '增强'}差分 · 峰值 {levels.peak_dbfs.toFixed(1)} / RMS {levels.rms_dbfs.toFixed(1)} dBFS · 试听 {levels.audition_gain_db.toFixed(1)} dB
        </span>
      {:else if snapshot.differenceJob.error}
        <span class="status-message error-text" role="alert" title={snapshot.differenceJob.error}>{snapshot.differenceJob.error}</span>
      {/if}
      {#if snapshot.hummingProcessing}
        <span class="status-message live-status">正在分析哼唱音高…</span>
        <button class="plain" disabled={busy} onclick={() => void act({kind: 'cancel_humming'})}>取消分析</button>
      {/if}
      {#if snapshot.separation?.state === 'running'}
        <span class="status-message live-status" role="status">正在分轨… {Math.floor(snapshot.separation.completed * 100 / snapshot.separation.frames)}%</span>
        <button class="plain" disabled={busy} onclick={() => void act({kind:'cancel_separation'})}>取消分离</button>
      {/if}
      {#if snapshot.stretchProcessing}
        <span class="status-message live-status">正在处理音频拉伸…</span>
        <button class="plain" disabled={busy} onclick={() => void act({kind: 'cancel_stretch'})}>取消拉伸</button>
      {/if}
      {#if snapshot.syncError && !recording && transport.deviceReady && snapshot.playbackRevision !== snapshot.project.revision}
        <button class="plain" disabled={busy} onclick={() => void act({kind: 'retry_projection'})}>重试同步</button>
      {/if}
      {#if snapshot.stretchError}<span class="status-message error-text status-enter" role="alert">{snapshot.stretchError}</span>{/if}
      {#if hintStore.active}
        <span class="hint-corner" aria-live="polite">
          <strong>{hintStore.active.title}</strong>
          {#if hintStore.active.detail}<span>{hintStore.active.detail}</span>{/if}
          {#if hintStore.active.shortcut}<kbd class="mono">{hintStore.active.shortcut}</kbd>{/if}
        </span>
      {:else if snapshot.saveError || snapshot.hummingError || snapshot.syncError}
        {@const msg = snapshot.saveError || snapshot.hummingError || snapshot.syncError}
        {#key msg}
          <span class="status-message error-text status-enter" role="alert">{msg}</span>
        {/key}
      {/if}
      {#if mode.view === 'editor'}
        <div class="status-editor-controls" role="group" aria-label="编辑器布局">
          <span class="tool-sep" aria-hidden="true"></span>
          {#if editorLayout==='roll'}
            <button onclick={() => chooseTask('arrange')}>编曲</button>
            <button onclick={() => chooseTask('perform')}>奏法</button>
          {/if}
          <div class="seg-group status-layout-seg">
            <button type="button" aria-pressed={editorLayout === 'split'}
              use:hint={{ title: '双栏视图', detail: '同时显示编排区与钢琴卷帘', shortcut: keys['layout-split'] }}
              onclick={() => { editorLayout = 'split'; }}>双栏</button>
            <button type="button" aria-pressed={editorLayout === 'arrangement'}
              use:hint={{ title: '编排专注', detail: '全高显示多轨编排区', shortcut: keys['layout-arrangement'] }}
              onclick={() => { editorLayout = 'arrangement'; }}>编排</button>
            <button type="button" aria-pressed={editorLayout === 'roll'}
              use:hint={{ title: '卷帘专注', detail: '全高显示钢琴卷帘或音频编辑器', shortcut: keys['layout-roll'] }}
              onclick={() => { editorLayout = 'roll'; }}>卷帘</button>
          </div>
          <button type="button" class="status-mixer-btn" aria-pressed={lowerMixerOpen}
            use:hint={{ title: lowerMixerOpen ? '收起底部面板' : '展开底部混音与设备链', detail: '在编辑器下方切换快捷混音推子与当前轨横向设备链', shortcut: keys['lower-mixer'] }}
            onclick={() => { lowerMixerOpen = !lowerMixerOpen; }}>
            <Icon name="sliders" size={12} /><span>混音 / 设备</span>
          </button>
          <span class="tool-sep" aria-hidden="true"></span>
        </div>
      {/if}
      <span class="status-right mono">
        {#if activeClip}选区：全曲{barSpan(activeClip.start, activeClip.start + activeClip.length, timeline)}
        {:else if activeSection}段落：{activeSection.name}
        {:else}{snapshot.project.tracks.length} 条轨道{/if}
      </span>
    {/if}
  </footer>
</div>

<HintOverlay />
<ToastStack />

<style>
  .mix-source,.gain-pair,.file-monitor { display:flex; align-items:center; gap:7px; min-width:0; }
  .mix-source { flex:none; gap:2px; }
  .mix-source button { padding:2px 8px; min-height:26px; font-size:12px; }
  .mix-source strong,.preview-note,.audition-source { font-size:12px; color:var(--brand-text); padding:4px 7px; white-space:nowrap; }
  .gain-pair { overflow:hidden; font-size:12px; }
  .gain-pair b { max-width:145px; white-space:nowrap; text-overflow:ellipsis; overflow:hidden; }
  .gain-pair .mono { flex:none; color:var(--brand-text); }
  .desktop-shell.previewing :global(:is(.channel,.master,.qm-body,.inspector) :is(input:disabled,select:disabled,.knob-cell.disabled)) { opacity:.9; cursor:default; }
  .preview-note { margin:8px 12px 0; background:var(--selection); }
  .file-monitor { justify-content:center; flex-wrap:wrap; gap:12px; color:var(--subtle); }
  .file-monitor strong { color:var(--ink); }
  .monitor-pair { display:grid; flex:0 1 270px; gap:3px; }
  @media (min-width:1121px) and (max-width:1350px) {
    :global(html[lang=en]) .topbar .switcher button { padding-inline:5px; gap:3px; }
    :global(html[lang=en]) .topbar .switcher button :global(svg) { display:none; }
    .topbar .file-controls { flex:none; }
  }
  .desktop-shell { height: 100dvh; display: grid; grid-template-columns: minmax(0,1fr); grid-template-rows: auto minmax(0, 1fr) auto; }
  .topbar { position: relative; z-index: 20; display: flex; align-items: center; flex-wrap: wrap; gap: 6px 10px; min-height: 44px; padding: 5px 12px; background: var(--glass); backdrop-filter: blur(12px); border-bottom: 1px solid var(--line-soft); }
  .topbar > :global(button),
  .record-cluster > button:not(.recording),
  .record-options-btn,
  .file-controls > button,
  .file-controls > :global(button),
  .app-menu-anchor > button {
    border-color: transparent;
    background: transparent;
    color: var(--subtle);
  }
  .topbar > :global(button:hover:enabled),
  .record-cluster > button:not(.recording):hover:enabled,
  .record-options-btn:hover:enabled,
  .file-controls > button:hover:enabled,
  .file-controls > :global(button:hover:enabled),
  .app-menu-anchor > button:hover:enabled {
    background: var(--surface-hover);
    border-color: transparent;
    color: var(--ink);
  }
  .topbar > :global(button:disabled),
  .record-cluster > button:not(.recording):disabled,
  .record-options-btn:disabled,
  .file-controls > button:disabled,
  .file-controls > :global(button:disabled) {
    background: transparent;
    border-color: transparent;
    color: var(--subtle);
    opacity: 0.42;
  }
  .transport-deck > button[aria-pressed="true"],
  .record-options-btn[aria-expanded="true"],
  .app-menu-anchor > button[aria-expanded="true"] {
    background: var(--selection);
    border-color: var(--selection-line);
    color: var(--brand-text);
  }
  .wordmark { display: inline-flex; align-items: center; gap: 7px; font-weight: 650; color: var(--ink); letter-spacing: -0.02em; white-space: nowrap; }
  .switcher { display: inline-flex; align-items: center; gap: 2px; padding: 2px; background: var(--canvas); border: 1px solid var(--line-soft); border-radius: 7px; }
  .switcher button { display: inline-flex; align-items: center; gap: 5px; min-height: 24px; padding: 2px 10px; border-color: transparent; background: transparent; color: var(--subtle); white-space: nowrap; border-radius: 5px; }
  .switcher button:hover:enabled { color: var(--ink); background: color-mix(in srgb, var(--paper) 65%, transparent); border-color: transparent; }
  .switcher button { position:relative; }
  .switcher button::after { content:''; pointer-events:none; position:absolute; height:2px; inset:auto 16% -1px; border-radius:2px; background:var(--brand); transform:scaleX(.35); opacity:0; transition:transform 145ms var(--ease-out), opacity 100ms var(--ease); }
  .switcher button[aria-pressed="true"]::after { opacity:1; transform:scaleX(1); }
  .switcher button[aria-pressed="true"] { border-color: transparent; background: var(--paper); color: var(--ink); box-shadow: 0 1px 2px rgb(32 31 30 / 8%); }
  .transport, .file-controls { display: flex; align-items: center; gap: 6px; }
  .quick-tools {display:flex;flex:0 0 100%;min-width:0;align-items:center;gap:5px;overflow-x:auto}
  .quick-tools button {flex:none;min-height:24px;font-size:12px;padding:2px 8px}
  .transport { flex: 1 0 max-content; min-width: max-content; padding-left: 8px; border-left: 1px solid var(--line-soft); }
  .transport-deck {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 2px;
    border-radius: 8px;
    border: 1px solid var(--line-soft);
    background: var(--canvas);
  }
  .transport-deck button { min-height: 25px; border-radius: 6px; border-color: transparent; background: transparent; color: var(--ink); }
  .transport-deck button:hover:enabled { background: var(--surface-hover); border-color: transparent; }
  .transport-deck button:disabled { background: transparent; border-color: transparent; color: var(--subtle); opacity: 0.42; }
  .transport-deck .play-btn { background: var(--brand); color: var(--on-brand); border-color: var(--brand); min-width: 30px; }
  .transport-deck .play-btn:hover:enabled { background: var(--brand-hover); border-color: var(--brand-hover); box-shadow: 0 1px 6px color-mix(in srgb, var(--brand) 32%, transparent); }
  .transport-deck .play-btn.playing { background: color-mix(in srgb, var(--brand) 88%, var(--ink)); }
  .transport-deck .record-btn:not(.recording) { color: color-mix(in srgb, var(--danger) 82%, var(--ink)); }
  .transport-deck .record-btn:not(.recording):hover:enabled { background: color-mix(in srgb, var(--danger) 14%, transparent); color: var(--danger); }
  .transport-lcd {
    display: inline-flex;
    align-items: stretch;
    border-radius: 7px;
    border: 1px solid var(--line);
    background: var(--canvas);
    box-shadow: inset 0 1px 3px rgb(0 0 0 / 16%);
    overflow: hidden;
  }
  .lcd-cell {
    display: inline-flex;
    align-items: baseline;
    gap: 5px;
    padding: 3px 9px;
    min-height: 28px;
    border: 0;
    border-radius: 0;
    background: transparent;
    color: var(--ink);
    white-space: nowrap;
  }
  .lcd-cell small {
    font-size: 11px;
    font-weight: 700;
    letter-spacing: 0.08em;
    color: var(--subtle);
  }
  .lcd-cell strong {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--ink);
  }
  .lcd-cell em {
    font-style: normal;
    margin-left: 6px;
    padding-left: 6px;
    border-left: 1px solid var(--line-soft);
    color: var(--subtle);
    font-weight: 500;
  }
  .lcd-div { width: 1px; background: var(--line-soft); align-self: stretch; }
  .timing-btn { cursor: ns-resize; touch-action: none; }
  .timing-btn:hover:enabled { background: var(--surface-hover); border-color: transparent; }
  .timing-btn.dragging strong { color: var(--brand-text); }
  .record-cluster { display: inline-flex; align-items: center; gap: 0; }
  .record-menu-anchor { position: relative; }
  .record-options-btn { position: relative; min-width: 20px; padding-inline: 3px; }
  .record-options-btn.has-active { background: var(--selection); color: var(--brand-text); }
  .record-options-btn.has-active:hover:enabled { background: color-mix(in srgb, var(--selection) 84%, var(--brand) 16%); color: var(--brand-text); }
  .record-popover { position: absolute; top: calc(100% + 6px); left: 0; z-index: 40; display: grid; gap: 10px; width: 248px; padding: 12px; background: var(--glass); backdrop-filter: blur(16px); border: 1px solid var(--line); border-radius: 9px; box-shadow: var(--shadow-popover); font-size: 12.5px; }
  .record-check { display: flex; align-items: center; gap: 7px; cursor: pointer; color: var(--ink); }
  .record-field { display: grid; gap: 4px; color: var(--subtle); font-size: 12px; }
  .record-field select { width: 100%; min-width: 0; }
  .record-field small { color: var(--subtle); }
  .record-keyboard-btn { display: flex; align-items: center; justify-content: space-between; gap: 8px; width: 100%; text-align: left; }
  .record-keyboard-btn small { color: var(--subtle); font-size: 11px; }
  .record-keyboard-btn[aria-pressed="true"] small { color: var(--brand-text); }
  @media (min-width:1121px) and (max-width:1430px) {
    .topbar .switcher button { padding-inline:7px; }
    .topbar .transport,.topbar .file-controls { gap:3px; padding-left:4px; }
    .topbar .audition-source { font-size:11px; padding-inline:2px; }
    .topbar .lcd-cell { padding-inline:6px; }
  }
  @media (max-width: 1310px) {
    .wordmark span { display: none; }
    .topbar { gap: 5px; padding-inline: 8px; }
    .topbar :global(.project-trigger) { max-width: 122px; }
  }
  @media (max-width: 1120px) {
    .transport { order: 1; flex-basis: 100%; padding-left: 0; border-left: 0; justify-content: center; }
    .switcher button { padding-inline: 6px; }
  }
  @media (max-width: 930px) {
    .switcher button :global(svg) { display:none; }
    .topbar :global(.project-trigger) { max-width: 112px; }
    .file-controls { gap: 2px; padding-left: 3px; }
  }
  .icon-btn { display: inline-flex; align-items: center; justify-content: center; gap: 5px; }
  .compact-icon { min-width: 28px; padding-inline: 6px; }
  .save-btn { position: relative; }
  .dirty-dot { position: absolute; top: 4px; right: 4px; width: 6px; height: 6px; border-radius: 50%; background: var(--warning); }
  .recording-note { display: flex; align-items: center; gap: 6px; margin: 0; padding: 5px 12px; color: var(--danger); font-size: 12px; }
  .recording-note::before, .record-btn.recording::before { content: ''; width: 7px; height: 7px; border-radius: 50%; color: var(--danger); background: var(--danger); flex-shrink: 0; animation: studio-pulse 1.3s ease-in-out infinite, studio-ring 1.3s ease-out infinite; }
  .record-btn.recording { color: var(--danger); border-color: currentColor; background: rgb(164 38 44 / 6%); padding-inline: 8px; }
  .counting-in { color: var(--brand-text); background: var(--selection); animation: studio-pulse 900ms ease-in-out infinite; }
  .audio-detail { padding: 12px 16px; overflow: auto; min-height: 0; flex: 1; }
  .stem-actions { display:flex; gap:8px; align-items:center; flex-wrap:wrap; margin: 8px 0; color:var(--subtle); }
  .audio-detail p { margin-block: 8px 0; color: var(--subtle); }
  .clip-fades { display: flex; flex-wrap: wrap; align-items: end; gap: 8px; margin-top: 12px; }
  .clip-fades label { display: grid; gap: 4px; }
  .clip-fades input { width: 108px; }
  .audio-detail .fade-error { color: var(--danger); animation: studio-nudge 260ms var(--ease); }
  .meter { color: var(--subtle); font-size: 12px; white-space: nowrap; padding: 3px 6px; border-radius: 5px; background: transparent; }
  .file-controls { margin-left: auto; padding-left: 8px; border-left: 1px solid var(--line-soft); }
  .file-controls button { font-size: 12.5px; }
  .app-menu-anchor { position: relative; }
  .app-menu {
    position: absolute;
    top: calc(100% + 6px);
    right: 0;
    z-index: 40;
    display: grid;
    gap: 2px;
    min-width: 216px;
    padding: 5px;
    background: var(--glass);
    backdrop-filter: blur(16px);
    border: 1px solid var(--line);
    border-radius: 8px;
    box-shadow: var(--shadow-popover);
  }
  .app-menu button {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    width: 100%;
    min-height: 30px;
    padding: 4px 9px;
    border-color: transparent;
    background: transparent;
    text-align: left;
    white-space: nowrap;
  }
  .app-menu button:hover:enabled {
    background: var(--selection);
    border-color: transparent;
    color: var(--brand-text);
  }
  .app-menu kbd {
    font-size: 11px;
    color: var(--subtle);
    background: var(--canvas);
    border: 1px solid var(--line);
    border-radius: 3px;
    padding: 0 4px;
  }
  .app-menu-theme { display: flex; align-items: center; justify-content: space-between; gap: 10px; padding: 4px 7px; font-size: 12px; color: var(--subtle); }
  .app-menu-theme > span { white-space: nowrap; flex-shrink: 0; }
  .app-menu-theme .seg-group { flex: none; }
  .app-menu-theme .seg-group button { width: auto; min-height: 22px; padding: 1px 7px; font-size: 11.5px; }
  .app-menu-sep { height: 1px; margin: 3px 4px; background: var(--line-soft); }
  .workspace { position: relative; min-height: 0; display: grid; grid-template-columns: minmax(0, 1fr); padding: 8px; }
  .workspace.with-sidebar { grid-template-columns: minmax(0, 1fr) 8px var(--sidebar); }
  .workspace.with-threads { grid-template-columns: 232px minmax(0, 1fr); }
  .workspace.with-threads.with-sidebar { grid-template-columns: 232px minmax(0, 1fr) 8px var(--sidebar); }
  .workspace.with-threads > .agent-main { margin-inline-start: 8px; }
  .workspace.agent-canvas { padding: 0; background: var(--paper); }
  .workspace.agent-canvas.with-threads { grid-template-columns: 240px minmax(0, 1fr); }
  .workspace.agent-canvas.with-threads.with-sidebar { grid-template-columns: 240px minmax(0, 1fr) 6px var(--sidebar); }
  .workspace.agent-canvas.with-sidebar { grid-template-columns: minmax(0, 1fr) 6px var(--sidebar); }
  .workspace.agent-canvas.with-threads > .agent-main { margin-inline-start: 0; }
  .workspace.agent-canvas > .agent-main { border: 0; border-radius: 0; }
  .workspace.agent-canvas > :global(.thread-drawer) { border: 0; border-right: 1px solid var(--line-soft); border-radius: 0; }
  .workspace.agent-canvas > .sidebar { border: 0; border-left: 1px solid var(--line-soft); border-radius: 0; background: var(--panel); }
  .workspace.dock-left.with-sidebar {grid-template-columns: var(--sidebar) 8px minmax(0,1fr)}
  .workspace.dock-left.with-sidebar.with-threads {grid-template-columns: 232px var(--sidebar) 8px minmax(0,1fr)}
  .workspace.dock-left.agent-canvas.with-sidebar.with-threads {grid-template-columns: 240px var(--sidebar) 6px minmax(0,1fr)}
  .workspace.dock-left.agent-canvas > .sidebar {border-left:0;border-right:1px solid var(--line-soft)}
  .workspace.dock-left > :global(.thread-drawer) {order:-3}
  .workspace.dock-left > .sidebar {order:-2}
  .workspace.dock-left > :global(.split-handle) {order:-1}
  .thread-scrim { position: absolute; inset: 0; z-index: 5; border: 0; border-radius: 0; background: rgb(32 31 30 / 18%); }
  .thread-scrim:hover:enabled, .thread-scrim:active:enabled { background: rgb(32 31 30 / 18%); }
  .thread-drawer-overlay { position: absolute; z-index: 6; inset: 8px auto 8px 8px; width: min(232px, calc(100% - 16px)); display: grid; }
  .thread-drawer-overlay > :global(.thread-drawer) { box-shadow: var(--shadow-popover); }
  .agent-main, .editor-main, .sidebar, .roll-panel { min-width: 0; min-height: 0; }
  .editor-main { display: grid; grid-template-rows: var(--arrangement-height) 8px minmax(0,1fr); overflow: hidden; }
  .editor-main.with-lower-mixer { grid-template-rows: var(--arrangement-height) 8px minmax(0,1fr) 8px var(--lower-mixer-height, 176px); }
  .editor-main.layout-arrangement, .editor-main.layout-roll { grid-template-rows: minmax(0, 1fr); }
  .editor-main.layout-arrangement.with-lower-mixer, .editor-main.layout-roll.with-lower-mixer { grid-template-rows: minmax(0, 1fr) 8px var(--lower-mixer-height, 176px); }
  .follow-inline { display: inline-flex; align-items: center; flex-wrap: wrap; gap: 5px; padding-left: 8px; border-left: 1px solid var(--selection-line); font-size: 11.5px; min-width: 0; }
  .follow-tag { padding: 1px 6px; border-radius: 4px; background: var(--selection); color: var(--brand-text); font-weight: 600; white-space: nowrap; }
  .follow-inline select { max-width: 150px; min-height: 22px; padding: 1px 22px 1px 6px; font-size: 11.5px; }
  .follow-title { max-width: 160px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--subtle); }
  .follow-inline button { min-height: 22px; padding: 1px 5px; font-size: 11.5px; }
  .diff-main { display: flex; flex-direction: column; gap: 8px; overflow: auto; }
  .arrangement-dock { min-height: 0; overflow: auto; }
  .follow-switch[aria-pressed="true"], .follow-strip strong { color: var(--brand-text); }
  .follow-strip select { max-width: 32%; font-size: inherit; }
  .follow-switch { display:inline-flex; align-items:center; gap:5px; }
  .follow-strip { display: flex; gap: 10px; padding: 3px 10px; align-items: center; background: var(--paper); font-size: 12px; }
  .follow-strip span:first-of-type { flex: 1; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
  .roll-panel { flex: 1; display: flex; flex-direction: column; min-height: 0; overflow: hidden; }
  .sidebar { display:flex; flex-direction:column; overflow:hidden; animation:studio-reveal 135ms var(--ease-out) both; }
  .inspector-scroll > :global(section) { animation:studio-reveal 120ms var(--ease-out) backwards; }
  .project-context { display: grid; gap: 8px; padding: 14px; min-width: 0; border-bottom: 1px solid var(--line-soft); }
  .context-head { width: 100%; }
  .project-context > strong { max-width: 100%; font-size: 14px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .context-meta { color: var(--subtle); font-size: 12px; }
  .context-tags { display: flex; flex-wrap: wrap; gap: 5px; }
  .tag-pill { display: inline-flex; align-items: center; padding: 2px 7px; border-radius: 5px; font-size: 11.5px; background: var(--canvas); color: var(--subtle); }
  .tag-pill.active { background: var(--selection); color: var(--brand-text); font-weight: 600; }
  .context-actions { display: grid; gap: 6px; margin-top: 4px; }
  .context-actions button { display:flex; align-items:center; gap:6px; width:100%; justify-content:center; }
  .pane-tabs { display: flex; align-items: center; justify-content: space-between; gap: 4px; padding: 8px; min-width: 0; border-bottom: 1px solid var(--line-soft); }
  .pane-tabs .switcher { min-width: 0; }
  .pane-tabs .switcher button { padding-inline: 8px; }
  .pane-tabs > button { flex-shrink: 0; white-space: nowrap; }
  .dock-thread-bar { flex: 0 0 38px; display: grid; grid-template-columns: minmax(0, 1fr) 28px; gap: 6px; align-items: center; min-width: 0; padding-inline: 8px; border-bottom: 1px solid var(--line-soft); }
  .dock-thread-bar select { width: 100%; min-width: 0; min-height: 28px; text-overflow: ellipsis; }
  .dock-thread-bar button { display: grid; place-items: center; padding: 0; }
  .docked-chat { flex: 1; min-height: 0; }
  .inspector-scroll { overflow: auto; }
  .startup { align-self: center; justify-self: center; max-width: min(490px, 90%); padding: 24px; }
  .startup-progress { display:grid; grid-template-columns: auto minmax(210px,1fr); gap: 15px; align-items:center; color:var(--brand-text); }
  .startup-progress strong { color: var(--ink); font-size: 16px; overflow-wrap:anywhere; }
  .startup-progress p { margin:4px 0 0; color:var(--subtle); }
  .waiting { grid-column:1/-1; height:3px; background:var(--line); border-radius:3px; overflow:hidden; }
  .waiting::before { content:''; display:block; width:40%; height:100%; border-radius:inherit; background:var(--brand); animation:prepare 1.4s ease-in-out infinite alternate; }
  @keyframes prepare { from {transform:translateX(0)} to {transform:translateX(150%)} }
  .statusbar .limit-link { color:var(--warning); font-weight:600; }
  .statusbar { min-width: 0; display: flex; overflow-x: auto; align-items: center; gap: 12px; min-height: 28px; padding: 4px 12px; color: var(--subtle); background: var(--paper); border-top: 1px solid var(--line); font-size: 12px; }
  .statusbar > span, .statusbar > button { white-space: nowrap; }
  .statusbar > button { flex-shrink: 0; }
  @media (max-width: 1080px) {
    .statusbar { gap: 7px; padding-inline: 8px; }
    .statusbar > .status-right { min-width: 0; overflow: hidden; text-overflow: ellipsis; }
    .statusbar > .hint-corner { display: none; }
  }
  .status-right { margin-left: auto; color: var(--subtle); font-size: 11.5px; }
  .status-editor-controls { margin-left: auto; display: inline-flex; align-items: center; gap: 6px; flex-shrink: 0; }
  .status-editor-controls + .status-right { margin-left: 6px; }
  .status-layout-seg > button { min-height: 20px; padding: 0 7px; font-size: 11px; }
  .status-mixer-btn { display: inline-flex; align-items: center; gap: 4px; min-height: 22px; padding: 1px 8px; font-size: 11px; }
  .unsaved { color: var(--warning-ink, var(--warning)); font-weight: 600; }
  .sync-state { display: flex; align-items: center; gap: 6px; }
  .sync-state i { width: 7px; height: 7px; border-radius: 50%; background: var(--success); }
  .sync-warning i { background: var(--warning); }
  .status-message { min-width: 0; overflow: hidden; text-overflow: ellipsis; }
  .hint-corner {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
    padding: 1px 8px;
    border-radius: 5px;
    background: var(--canvas);
    border: 1px solid var(--line-soft);
    font-size: 11.5px;
    animation: studio-fade-up 110ms var(--ease-out) both;
  }
  .hint-corner strong { color: var(--brand-text); font-weight: 600; flex: 0 0 auto; }
  .hint-corner span { color: var(--subtle); overflow: hidden; text-overflow: ellipsis; }
  .hint-corner kbd { font-size: 10px; padding: 0 4px; border-radius: 3px; border: 1px solid var(--line); color: var(--subtle); flex: 0 0 auto; }
  .status-enter { animation: studio-fade-up 150ms var(--ease-out) both; }
  .live-status { display: inline-flex; align-items: center; gap: 6px; color: var(--brand-text); }
  .live-status::before { content: ''; width: 6px; height: 6px; border-radius: 50%; background: var(--focus); flex-shrink: 0; animation: studio-pulse 1.3s ease-in-out infinite; }
  .reconnect { min-height: 20px; padding: 0 4px; }
  .stereo { display: grid; gap: 2px; width: 54px; flex-shrink: 0; }
  .stereo :global(.led-meter.horizontal) { height: 6px; padding: 1px; gap: 1px; }
  @media (max-width: 880px) {
    .topbar { gap: 6px; }
    .topbar button { padding-inline: 6px; }
    .transport { order: 1; flex: 0 0 100%; }
    .workspace { padding: 6px; }
  }
</style>
