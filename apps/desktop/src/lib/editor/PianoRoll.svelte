<script lang="ts">
  import { useDisplay, followOffset } from '../playback.svelte';
  import RollHead from './RollHead.svelte';
  import { onDestroy, untrack } from 'svelte';
  import { barNumber, barStart, beatPosition, defaultTimeline, pitchName, TICKS_PER_BEAT } from '../studio';
  import type { CandidateEdit, Clip, CopiedNote, MidiControlPoint, MidiController, Note, NoteOperation, Section, StudioAction, Timeline, Track } from '../studio';
  import { clamp, DragSnap, roundDelta } from './editor-grid';
  import {
    DEFAULT_LOW_PITCH, VISIBLE_PITCHES, changeVelocity, containsPitch, controlPointAt, dragVelocity, drumRowCapacity, focusPitch, focusTime, hitControlPoint, hitNote, hitVelocity, initialRoll,
    insertAt, layoutRoll, marqueeNotes, moveNotes, paintRoll, parseChordPitches, pitchAt, referenceNotes, resizeNote, rollZone, tickAt,
    velocityAt, xAt, zoomTime,
  } from './piano-roll';
  import type { ChordSpan, NoteEdge, Point, RollHover, RollMemory, RollWindow } from './piano-roll';
  import { loopHandle, RulerDrag } from './timeline-ruler';
  import type { LoopRange } from './timeline-ruler';
  import { compareControlPoints, curveRatio, curveShapes, describeControlValue, drawSegment, midiControllerIds, midiControllers, replaceControlPoint, takeControlPoints, type Brush } from './midi-controls';
  import NoteExpression from './NoteExpression.svelte';
  import MidiChain from './MidiChain.svelte';
  import SequenceEditor from './SequenceEditor.svelte';
  import Icon from '../ui/Icon.svelte';
  import { hint } from '../ui/hint.svelte';

  interface Props {
    clip: Clip | null;
    revision?: number;
    clipLabel?: string;
    rememberedViews?: Map<number, RollMemory>;
    phraseBars?: number;
    previewEdits?: boolean;
    onRange?: (range: { start: number; end: number } | null) => void;
    tick: number;
    edits: CandidateEdit[];
    focus: CandidateEdit | null;
    selectedIds: number[];
    onSelect: (ids: number[]) => void;
    onEdit: (action: StudioAction) => Promise<boolean> | void;
    trackId?: number | null;
    tracks?: Track[];
    sections?: Section[];
    timeline?: Timeline;
    readOnly?: boolean;
    comparison?: { start: number; end: number; pitchBottom: number; rows?: number };
    comparisonRole?: 'original' | 'candidate';
    loopRange?: LoopRange | null;
    onLoopRange?: (start: number, end: number) => void;
    onDock?: () => void;
    canVary?: boolean;
    canEditControls?: boolean;
    canEditNotes?: boolean;
    clipboard?: CopiedNote[];
    onCopy?: (notes: CopiedNote[]) => void;
    onGhost?: (track: number, clip: number, note: Note) => void;
    drumKeys?: [number, string][];
    comparisonController?: MidiController | null;
    comparisonOriginal?: MidiControlPoint[];
    comparisonPoints?: MidiControlPoint[];
    onCreateClip?: () => void;
  }

  type Gesture = {
    pointerId: number;
    clipId: number;
    origin: Point;
    client: Point;
    point: Point;
    alt: boolean;
  } & (
    | { kind: 'draw'; note: Note; snap: DragSnap; delta: number; startStep: number }
    | { kind: 'velocity'; notes: Note[]; mode: 'relative' | 'set' | 'sweep' | 'ramp'; values: Record<number, number> }
    | { kind: 'note'; notes: Note[]; edge: NoteEdge; snap: DragSnap; delta: number; startStep: number }
    | { kind: 'marquee'; extend: boolean }
    | { kind: 'pan'; startView: RollWindow; startDrumScroll: number }
    | { kind: 'keys' }
  );
  const grids = [['1/4', 960], ['1/8', 480], ['1/16', 240], ['1/32', 120], ['1/8T', 320], ['1/16T', 160], ['自由', 1]] as const;

  type ControlDrag = {
    pointerId: number; clipId: number; controller: MidiController; previous: number | null;
    origin: Point; point: Point; next: MidiControlPoint; original: MidiControlPoint[];
    stroke?: { start: MidiControlPoint; points: MidiControlPoint[] };
  };

  let {
    clip, revision, clipLabel = '', phraseBars = 8, previewEdits = true, rememberedViews = new Map<number, RollMemory>(), onRange, tick, edits, focus, selectedIds, onSelect, onEdit, trackId = null, tracks = [], sections = [],
    timeline = defaultTimeline, readOnly = false, comparison, comparisonRole, loopRange = null, onLoopRange, onDock, canVary = false,
    canEditControls = true, canEditNotes = true, clipboard = [], onCopy, onGhost, drumKeys, comparisonController = null, comparisonOriginal, comparisonPoints, onCreateClip,
  }: Props = $props();
  let canvas = $state<HTMLCanvasElement>();
  let size = $state({ width: 0, height: 0 });
  const display = useDisplay();
  const ratio = $derived(display.ratio);
  let pitchZoom = $state(false);
  let view = $state<RollWindow>({ start: 0, span: 1, bottom: DEFAULT_LOW_PITCH, rows: VISIBLE_PITCHES });
  let gesture = $state<Gesture | null>(null);
  let rulerDrag: RulerDrag | null = null;
  let loopPreview = $state<LoopRange | null>(null);
  let cursor = $state('default');
  let snap = $state(240);
  let tool = $state<'draw' | 'select'>('draw');
  let lastLength = $state(TICKS_PER_BEAT / 2);
  let showGhosts = $state(false);
  let showChords = $state(true);
  const follow = $derived(display.follow && !display.paused);
  let scale = $state('');
  let viewMenuOpen = $state(false);
  let noteMenuOpen = $state(false);
  let switchPitch = $state(24);
  let destination = $state(74);
  let expressionOpen = $state(false);
  let chainOpen = $state(false);
  let sequence = $state<'steps' | 'transform'>();
  function perform(style: Extract<StudioAction, {kind:'perform_notes'}>['style']) {
    if (!clip || !selectedNotes.length || !canEditNotes) return;
    onEdit({kind:'perform_notes', clip:clip.id, ids:selectedNotes.map(note => note.id), style});
    noteMenuOpen = false;
  }
  let brush = $state<Brush | ''>('');
  const ramp = $derived(brush && brush !== 'free' ? brush : null);
  let noteStatus = $state('');
  let menu = $state<{ x: number; y: number } | null>(null);
  let hover = $state<RollHover | null>(null);
  let sounding: { track: number; pitch: number } | null = null;
  let previewTimer: ReturnType<typeof setTimeout> | undefined;
  let paintFrame = 0;
  let previousClip: number | null = null;
  let previousFocus: CandidateEdit | null = null;
  let lane = $state<'velocity' | MidiController>('velocity');
  let controlDrag = $state<ControlDrag | null>(null);
  let controlTick = $state<number | null>(null);
  let editTick = $state<number | undefined>();
  let editValue = $state<number | undefined>();
  const drumMap = $derived(drumKeys?.length ? new Map(drumKeys) : undefined);
  const chordSpans = $derived.by((): ChordSpan[] => {
    if (!clip || drumMap || !sections.length) return [];
    const spans: ChordSpan[] = [];
    for (const section of sections) {
      if (!section.chords?.trim()) continue;
      const tokens = section.chords.split(/[\s|,;—–-]+/).map(item => item.trim()).filter(Boolean);
      if (!tokens.length) continue;
      const secStart = barStart(section.startBar, timeline);
      const secEnd = barStart(section.startBar + section.bars, timeline);
      if (secEnd <= clip.start || secStart >= clip.start + clip.length) continue;
      const step = (secEnd - secStart) / tokens.length;
      tokens.forEach((label, idx) => {
        const pitches = parseChordPitches(label);
        if (!pitches) return;
        const start = Math.max(0, secStart + idx * step - clip.start);
        const end = Math.min(clip.length, secStart + (idx + 1) * step - clip.start);
        if (end > start) spans.push({ start, end, label, pitches });
      });
    }
    return spans;
  });
  const viewOptionCount = $derived((scale && !drumMap ? 1 : 0) + (follow ? 1 : 0));
  let drumScroll = $state(0);
  const drumPitches = $derived.by(() => {
    if (!drumMap) return undefined;
    const named = Array.from(drumMap.keys()).sort((a, b) => b - a);
    const unmapped = new Set<number>();
    for (const note of clip?.notes ?? []) {
      if (!drumMap.has(note.pitch)) unmapped.add(note.pitch);
    }
    for (const edit of edits) {
      for (const note of [edit.before, edit.after]) {
        if (note && !drumMap.has(note.pitch)) unmapped.add(note.pitch);
      }
    }
    return [...named, ...Array.from(unmapped).sort((a, b) => b - a)];
  });
  const drumCapacity = $derived(drumRowCapacity(size.height, drumMap?.size ?? 0));
  const drumScrollLimit = $derived(readOnly ? 0 : Math.max(0, (drumPitches?.length ?? 0) - drumCapacity));
  const drumOffset = $derived(Math.min(drumScroll, drumScrollLimit));
  const drumRows = $derived(readOnly ? drumPitches : drumPitches?.slice(drumOffset, drumOffset + drumCapacity));
  const controller = $derived(readOnly ? comparisonController : lane === 'velocity' ? null : lane);
  const soundingTrack = $derived(tracks.find(track => track.id === trackId));
  const mappedControllers = $derived(soundingTrack?.instrument ? undefined :
    (soundingTrack?.instrumentFallback ?? soundingTrack?.instrumentProfile)?.supportsCc);
  const controllerLabel = (id: MidiController) => midiControllers[id].label + (mappedControllers && !mappedControllers.includes(id) ? ' · 当前音色未映射' : '');
  const config = $derived(controller && midiControllers[controller]);
  const controlPoints = $derived(controller ? takeControlPoints(clip?.midiControls, controller) : []);
  const orderedCC = $derived(controlPoints.some((point,i) => point.tick === controlPoints[i-1]?.tick) ||
    controller && /^cc(6|38|9[6-9]|10[01])$/.test(controller) && clip?.midiControls?.some(event => /^cc(9[89]|10[01])$/.test(event.controller)));
  const continuous = $derived(!controller || !config?.pedal && !/^(program|cc(0|32|6|38|9[6-9]|10[01]))$/.test(controller));
  const selectedPoint = $derived(controlPoints.find(point => point.tick === controlTick));
  const paintedPoints = $derived(controlDrag ? controlDrag.stroke?.points ?? replaceControlPoint(controlPoints, controlDrag.previous, controlDrag.next) : comparisonPoints ?? controlPoints);
  const editablePoint = $derived(Boolean(clip && config && Number.isInteger(editTick) && editTick! >= 0 && editTick! < clip.length
    && Number.isInteger(editValue) && editValue! >= 0 && editValue! <= config.max
    && (selectedPoint?.tick !== editTick || selectedPoint?.value !== editValue)
    && !controlPoints.some(point => point.tick === editTick && point.tick !== controlTick)));
  const describePitch = (pitch: number) => drumMap?.get(pitch) ? `${drumMap.get(pitch)} ${pitch}` : pitchName(pitch);
  function remember() {
    if (previousClip !== null && !readOnly) {
      rememberedViews.set(previousClip, { view: { ...view }, tool, lane, snap, drumScroll, showGhosts, showChords, pitchZoom });
    }
  }
  onDestroy(() => { remember(); onRange?.(null); });

  $effect(() => {
    onRange?.(clip ? { start: clip.start + view.start, end: clip.start + Math.min(clip.length, view.start + view.span) } : null);
  });

  const activeChords = $derived(!drumMap && showChords && chordSpans.length ? chordSpans : undefined);
  const selectedMidiTrack = $derived(tracks.find(track => track.id === trackId && track.kind === 'midi'));
  const canQuickCreate = $derived(!readOnly && canEditNotes && (
    Boolean(onCreateClip)
    || (selectedMidiTrack ? !selectedMidiTrack.frozen : tracks.every(track => track.clips.length === 0))
  ));
  const layout = $derived(clip && size.width > (drumMap ? 90 : 53) && size.height > (activeChords?.length ? 105 : 89)
    ? layoutRoll(size.width, size.height, comparison
      ? { start: comparison.start, span: comparison.end - comparison.start, bottom: comparison.pitchBottom, rows: comparison.rows ?? VISIBLE_PITCHES }
      : view, clip.length, timeline, clip.start, drumRows, {
        hasChords: Boolean(activeChords?.length),
        rightPadding: comparison ? 8 : 0,
      })
    : null);
  // 短卷帘保留可命中的行高，只在切换片段或实际改变高度时重新取景。
  $effect(() => {
    const height = size.height;
    const id = clip?.id;
    if (!id || readOnly || !height || drumMap || pitchZoom) return;
    untrack(() => {
      const rows = height < 230 ? clamp(Math.floor((height - 80) / 6), 10, 24) : VISIBLE_PITCHES;
      if (rows === view.rows) return;
      const center = view.bottom + view.rows / 2;
      view.bottom = clamp(Math.round(center - rows / 2), 0, 128 - rows);
      view.rows = rows;
      if (focus) view.bottom = focusPitch(view.bottom, focus, rows);
    });
  });
  const selected = $derived(new Set(selectedIds));
  const selectedNotes = $derived(clip?.notes.filter(note => selected.has(note.id)) ?? []);
  const canVaryPitch = $derived.by(() => {
    const track = tracks.find(item => item.id === trackId);
    return canVary && track?.role !== 'drums' && (Boolean(track?.instrument) || !track?.instrumentProfile?.drumMap);
  });
  const selectedNote = $derived(clip?.notes.find(note => note.id === selectedIds.at(-1)));
  const ghosts = $derived(showGhosts ? referenceNotes(tracks, trackId, clip) : []);
  const scaleTones = $derived.by(() => {
    if (!scale) return null;
    const [tonic, mode] = scale.split(':');
    const intervals = mode === 'minor' ? [0, 2, 3, 5, 7, 8, 10] : [0, 2, 4, 5, 7, 9, 11];
    return new Set(intervals.map(interval => (interval + Number(tonic)) % 12));
  });
  const preview = $derived(gesture ? gestureNotes(gesture) : []);
  const guide = $derived.by(() => {
    if (!layout) return null;
    let at = controlDrag?.next.tick;
    if (gesture && preview.length && (gesture.kind === 'note' || gesture.kind === 'draw')) {
      if (Math.hypot(gesture.point.x - gesture.origin.x, gesture.point.y - gesture.origin.y) < 2) return null;
      const note = preview[0];
      at = note.start + (gesture.kind === 'draw' || gesture.edge === 'right' ? note.length : 0);
    }
    return at !== undefined && at >= layout.start && at <= layout.end ? xAt(layout, at) : null;
  });

  $effect(() => {
    const active = clip;
    const clipId = active?.id ?? null;
    const requested = focus;
    if (clipId === previousClip && requested === previousFocus) return;
    untrack(() => {
      if (previousClip !== clipId) {
        remember();
        const saved = active && rememberedViews.get(active.id);
        if (active) {
          if (saved) {
            const span = Math.min(saved.view.span, active.length);
            view = { ...saved.view, span, start: clamp(saved.view.start, 0, active.length - span) };
            ({ tool, lane, snap, showGhosts, showChords } = saved);
          } else {
            view = initialRoll(active);
            if (!readOnly && active.length > timeline.barTicks * phraseBars) {
              const here = tick >= active.start && tick < active.start + active.length ? tick : active.start;
              Object.assign(view, phrase(active, here));
            }
          }
        }
        pitchZoom = saved?.pitchZoom ?? false;
        drumScroll = saved?.drumScroll ?? 0;
      }
      const target = requested?.after ?? requested?.before;
      if (active && requested && target) {
        revealDrumRow(target.pitch);
        view = {
          ...focusTime(view, target.start, active.length),
          bottom: focusPitch(view.bottom, requested, view.rows),
        };
      }
      cancelGesture();
      if (previousClip !== clipId) {
        noteStatus = '';
        if (controller) resetControlPoint(controller);
      }
      previousClip = clipId;
      previousFocus = requested;
    });
  });

  $effect(() => {
    const active = clip;
    const playTick = tick;
    if (!follow || !display.playing || !active || readOnly) return;
    untrack(() => {
      if (gesture || controlDrag || rulerDrag || view.span >= active.length) return;
      const local = playTick - active.start;
      if (local >= 0 && local < active.length) view.start = followOffset(view.start, view.span, local, active.length);
    });
  });

  $effect(() => {
    const surface = canvas;
    if (!surface) return;
    // 画布无内边距和边框，直接使用本轮布局结果，挂载时不再强制同步排版。
    const observer = new ResizeObserver(([entry]) => {
      const { width, height } = entry.contentRect;
      if (size.width === width && size.height === height) return;
      // 窗口或停靠区改变了行高时，旧手势不再对应同一组音符。
      cancelGesture();
      size = { width, height };
    });
    observer.observe(surface);
    surface.addEventListener('wheel', wheel, { passive: false });
    return () => {
      observer.disconnect();
      surface.removeEventListener('wheel', wheel);
      if (paintFrame) {
        cancelAnimationFrame(paintFrame);
        paintFrame = 0;
      }
      cancelRuler();
      releasePreview();
    };
  });

  $effect(() => {
    void ratio;
    untrack(cancelGesture);
  });

  let themeTick = $state(0);

  $effect(() => {
    const onTheme = () => { themeTick += 1; };
    window.addEventListener('barstride-theme', onTheme);
    return () => window.removeEventListener('barstride-theme', onTheme);
  });

  function renderCanvas() {
    if (!canvas || !clip || !layout) return;
    const width = Math.round(layout.width * ratio);
    const height = Math.round(layout.height * ratio);
    if (canvas.width !== width) canvas.width = width;
    if (canvas.height !== height) canvas.height = height;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.setTransform(width / layout.width, 0, 0, height / layout.height, 0, 0);
    paintRoll(ctx, layout, {
      clip, edits, focus, selected, preview, ghosts, scale: scaleTones, chords: activeChords, step: snap,
      marquee: gesture?.kind === 'marquee' ? gesture : null,
      ramp: gesture?.kind === 'velocity' && gesture.mode === 'ramp' && ramp ? { ...gesture, shape: ramp } : undefined,
      comparisonRole, loopRange: loopPreview ?? loopRange, drumMap, hover: readOnly ? null : hover,
      controlLane: controller ? { controller, points: paintedPoints, selected: controlDrag?.next.tick ?? controlTick, original: comparisonOriginal } : undefined,
    });
  }

  function schedulePaint() {
    if (paintFrame) return;
    paintFrame = requestAnimationFrame(() => {
      paintFrame = 0;
      renderCanvas();
    });
  }

  // 只合批乐谱和手势绘制，播放头在独立图层上移动。
  $effect(() => {
    void themeTick;
    void size.width;
    void size.height;
    void ratio;
    void canvas;
    void clip;
    void layout;
    void edits;
    void focus;
    void selected;
    void preview;
    void ghosts;
    void scaleTones;
    void activeChords;
    void snap;
    void gesture?.kind;
    void gesture?.point.x;
    void gesture?.point.y;
    void comparisonRole;
    void loopPreview;
    void loopRange;
    void drumMap;
    void hover?.pitch;
    void hover?.zone;
    void hover?.noteId;
    void hover?.edge;
    void controller;
    void paintedPoints;
    void controlDrag?.next.tick;
    void controlDrag?.next.value;
    void controlTick;
    void comparisonOriginal;
    if (!canvas || !clip || !layout) return;
    schedulePaint();
  });

  $effect(() => {
    return () => {
      if (paintFrame) {
        cancelAnimationFrame(paintFrame);
        paintFrame = 0;
      }
      if (previewTimer) {
        clearTimeout(previewTimer);
        previewTimer = undefined;
      }
    };
  });

  function revealDrumRow(pitch: number) {
    const row = drumPitches?.indexOf(pitch) ?? -1;
    if (row >= 0 && drumScrollLimit) drumScroll = clamp(drumOffset, Math.max(0, row - drumCapacity + 1), Math.min(row, drumScrollLimit));
  }

  function shiftPitch(amount: number) {
    view.bottom = clamp(view.bottom + amount, 0, 128 - view.rows);
  }

  function eventPoint(event: PointerEvent | WheelEvent): Point {
    // 始终以按下点为原点，布局移动不应产生音乐编辑。
    if (gesture && 'pointerId' in event && gesture.pointerId === event.pointerId) {
      return {
        x: gesture.origin.x + (event.clientX - gesture.client.x),
        y: gesture.origin.y + (event.clientY - gesture.client.y),
      };
    }
    const bounds = canvas?.getBoundingClientRect();
    return { x: event.clientX - (bounds?.left ?? 0), y: event.clientY - (bounds?.top ?? 0) };
  }

  function phrase(active: Clip, at: number) {
    const first = Math.max(active.start, Math.min(active.start + active.length - 1, at));
    const bar = barNumber(first, timeline);
    const startBar = Math.max(1, Math.min(bar, barNumber(active.start + active.length - 1, timeline) - phraseBars + 1));
    const start = Math.max(active.start, barStart(startBar, timeline));
    const end = Math.min(active.start + active.length, barStart(startBar + phraseBars, timeline));
    const span = Math.min(active.length, Math.max(1, end - start));
    return { start: Math.min(start - active.start, active.length - span), span };
  }

  export function focusPhrase(at: number) {
    if (!clip || readOnly || gesture || controlDrag || rulerDrag) return;
    const block = phrase(clip, at);
    view.span = block.span;
    navigate(block.start);
  }

  function navigate(start: number) {
    if (start === view.start) return;
    if (display.playing && display.follow) display.paused = true;
    view.start = start;
  }

  function wheel(event: WheelEvent) {
    if (!clip || !layout || readOnly || gesture || controlDrag || rulerDrag) return;
    const point = eventPoint(event);
    const multiplier = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? layout.height : 1;
    const vertical = event.deltaY * multiplier;
    const horizontal = event.deltaX * multiplier;
    event.preventDefault();
    if (event.altKey && event.shiftKey && canEditNotes) {
      const hit = hitNote(layout, clip.notes, point);
      const targets = hit ? (selected.has(hit.note.id) ? selectedNotes : [hit.note]) : selectedNotes;
      if (targets.length) {
        const delta = vertical < 0 ? 6 : -6;
        submitEdits(targets, targets.map(note => changeVelocity(note, delta)));
        return;
      }
    }
    if (event.ctrlKey || event.metaKey) {
      view = { ...view, ...zoomTime(layout, point.x, Math.exp(vertical / 360), clip.length) };
    } else if (event.altKey && !drumMap) {
      pitchZoom = true;
      const rows = clamp(view.rows + Math.sign(vertical) * 3, 10, 72);
      const ratio = clamp((layout.top - pitchAt(layout, point.y)) / view.rows, 0, 1);
      const pitch = pitchAt(layout, point.y);
      view = { ...view, rows, bottom: clamp(roundDelta(pitch - (1 - ratio) * rows + 1), 0, 128 - rows) };
    } else if (event.shiftKey || Math.abs(horizontal) > Math.abs(vertical)) {
      navigate(clamp(layout.start + (horizontal || vertical) / layout.tickWidth, 0, Math.max(0, clip.length - view.span)));
    } else if (drumMap) {
      drumScroll = clamp(drumOffset + Math.sign(vertical), 0, drumScrollLimit);
    } else {
      shiftPitch(-clamp(roundDelta(vertical / 36) || Math.sign(vertical), -12, 12));
    }
  }

  function previewPitch(pitch: number, velocity = 90, autoReleaseMs?: number) {
    if (trackId === null || readOnly) return;
    if (previewTimer) {
      clearTimeout(previewTimer);
      previewTimer = undefined;
    }
    if (!(sounding?.track === trackId && sounding.pitch === pitch)) {
      releasePreview();
      sounding = { track: trackId, pitch };
      onEdit({ kind: 'preview_note', track: trackId, pitch, velocity });
    }
    if (autoReleaseMs) {
      previewTimer = setTimeout(() => {
        previewTimer = undefined;
        releasePreview();
      }, autoReleaseMs);
    }
  }

  function releasePreview() {
    if (previewTimer) {
      clearTimeout(previewTimer);
      previewTimer = undefined;
    }
    const held = sounding;
    sounding = null;
    if (held) onEdit({ kind: 'preview_note', ...held, velocity: 0 });
  }

  function pointerDown(event: PointerEvent) {
    if (!canvas || !clip || !layout || gesture || controlDrag || rulerDrag) return;
    menu = null;
    const origin = eventPoint(event);
    const client = { x: event.clientX, y: event.clientY };
    // 中键拖动画布平移
    if (event.button === 1 && !readOnly) {
      event.preventDefault();
      canvas.parentElement?.focus({ preventScroll: true });
      canvas.setPointerCapture(event.pointerId);
      hover = null;
      gesture = {
        pointerId: event.pointerId,
        clipId: clip.id,
        client,
        origin,
        point: origin,
        alt: event.altKey,
        kind: 'pan',
        startView: { ...view },
        startDrumScroll: drumOffset,
      };
      return;
    }
    if (event.button !== 0) return;
    const zone = rollZone(layout, origin);
    if (!zone || (readOnly && (zone !== 'ruler' || !onLoopRange))) return;
    if (!readOnly) canvas.parentElement?.focus({ preventScroll: true });
    if (zone === 'velocity' && controller) {
      if (canEditControls && !orderedCC) {
        hover = null;
        startControlDrag(event, origin, controller);
      }
      return;
    }
    if (zone === 'ruler') {
      const position = clip.start + tickAt(layout, origin.x);
      const handle = onLoopRange ? hitLoop(position) : null;
      const mode = onLoopRange && event.shiftKey ? 'range' : handle ?? 'seek';
      rulerDrag = new RulerDrag(event.pointerId, mode, position, loopRange, { start: clip.start, end: clip.start + clip.length });
      canvas.setPointerCapture(event.pointerId);
      hover = null;
      cursor = handle && mode !== 'range' ? 'ew-resize' : mode === 'range' ? 'crosshair' : 'pointer';
      loopPreview = rulerDrag.update(position, event.timeStamp, seek);
      return;
    }
    const base = { pointerId: event.pointerId, clipId: clip.id, client, origin, point: origin, alt: event.altKey };
    if (zone === 'keys') {
      canvas.setPointerCapture(event.pointerId);
      hover = null;
      gesture = { ...base, kind: 'keys' };
      previewPitch(pitchAt(layout, origin.y));
      return;
    }
    if (!canEditNotes) return;
    if (zone === 'velocity' && brush) {
      canvas.setPointerCapture(event.pointerId);
      hover = null;
      gesture = { ...base, kind: 'velocity', notes: selectedNotes.length ? selectedNotes : clip.notes, mode: ramp ? 'ramp' : 'sweep', values: {} };
      return;
    }
    const velocity = zone === 'velocity' ? hitVelocity(layout, clip.notes, origin) : null;
    const hit = zone === 'grid' ? hitNote(layout, clip.notes, origin) : null;
    const note = velocity ?? hit?.note;
    const extend = event.shiftKey || event.ctrlKey || event.metaKey;
    if (note && extend) {
      onSelect(selected.has(note.id) ? selectedIds.filter(id => id !== note.id) : [...selectedIds, note.id]);
      return;
    }
    if (!note && zone === 'velocity' && !selectedNotes.length) return;
    if (!note && zone === 'grid' && !extend && tool === 'draw' && hitNote(layout, ghosts, origin)) return;
    canvas.setPointerCapture(event.pointerId);
    hover = null;
    const retained = note && selected.has(note.id);
    if (note && !retained) onSelect([note.id]);
    const notes = retained || !note ? selectedNotes : [note];
    if (zone === 'velocity') {
      const mode = !velocity ? 'set' : retained ? 'relative' : 'sweep';
      gesture = { ...base, kind: 'velocity', notes, mode, values: {} };
    } else if (hit) {
      const startStep = event.altKey ? 1 : snap;
      gesture = { ...base, kind: 'note', edge: hit.edge, notes: hit.edge === 'body' ? [hit.note, ...notes.filter(n => n.id !== hit.note.id)] : [hit.note],
        snap: new DragSnap(startStep), delta: 0, startStep };
    } else if (tool === 'select' || extend) {
      gesture = { ...base, kind: 'marquee', extend };
    } else {
      onSelect([]);
      const step = event.altKey ? 1 : snap;
      const note = insertAt(layout, origin, clip, lastLength, step);
      gesture = { ...base, kind: 'draw', note, snap: new DragSnap(step), delta: 0, startStep: step };
      if (previewEdits) previewPitch(note.pitch, note.velocity);
    }
  }

  function resetControlPoint(next: MidiController) {
    controlTick = null;
    editTick = 0;
    editValue = midiControllers[next].pedal ? 127 : midiControllers[next].initial;
  }

  function chooseLane(event: Event) {
    const next = (event.currentTarget as HTMLSelectElement).value as typeof lane;
    cancelGesture();
    brush = '';
    lane = next;
    if (next !== 'velocity') resetControlPoint(next);
  }

  function selectControlPoint(point?: MidiControlPoint) {
    controlTick = point?.tick ?? null;
    editTick = point?.tick ?? editTick;
    editValue = point?.value ?? editValue;
  }

  function submitControl(change: MidiController, points: MidiControlPoint[]) {
    if (!clip || readOnly || !canEditControls || orderedCC) return;
    if (!compareControlPoints(controlPoints, points).length) return;
    onEdit({ kind: 'set_midi_controls', clip: clip.id, controller: change, points: points.map(({tick, value}) => ({tick, value})) });
  }

  function saveControlPoint(event: SubmitEvent) {
    event.preventDefault();
    if (!controller || !editablePoint) return;
    const next = { tick: editTick!, value: editValue! };
    submitControl(controller, replaceControlPoint(controlPoints, controlTick, next));
    selectControlPoint(next);
  }

  function deleteControlPoint() {
    if (!controller || !selectedPoint || !canEditControls) return;
    submitControl(controller, replaceControlPoint(controlPoints, selectedPoint.tick));
    resetControlPoint(controller);
  }

  function startControlDrag(event: PointerEvent, origin: Point, change: MidiController) {
    if (!clip || !layout || !canvas) return;
    const drawing = continuous && brush;
    const hit = !drawing && hitControlPoint(layout, origin, change, controlPoints);
    const next = hit || controlPointAt(layout, origin, change, clip, drawing === 'free' || event.altKey ? 1 : snap);
    const atTick = hit || controlPoints.find(point => point.tick === next.tick);
    controlDrag = { pointerId: event.pointerId, clipId: clip.id, controller: change, previous: atTick?.tick ?? null, origin, point: origin, next,
      original: controlPoints, stroke: drawing ? { start: next, points: replaceControlPoint(controlPoints, null, next) } : undefined };
    if (!drawing) selectControlPoint(atTick);
    canvas.setPointerCapture(event.pointerId);
  }

  function updateControlDrag(event: PointerEvent, point: Point) {
    if (!controlDrag || !clip || !layout || controlDrag.pointerId !== event.pointerId) return;
    controlDrag.point = point;
    const stroke = controlDrag.stroke;
    if (stroke && brush) {
      const free = brush === 'free';
      const next = controlPointAt(layout, point, controlDrag.controller, clip, free || event.altKey ? 1 : snap);
      stroke.points = drawSegment(free ? stroke.points : controlDrag.original, free ? controlDrag.next : stroke.start, next, brush, layout.end - layout.start);
      controlDrag.next = next;
      return;
    }
    if (Math.hypot(point.x - controlDrag.origin.x, point.y - controlDrag.origin.y) < 3 && controlDrag.previous === controlDrag.next.tick) return;
    const next = controlPointAt(layout, point, controlDrag.controller, clip, event.altKey ? 1 : snap);
    if (controlPoints.some(item => item.tick === next.tick && item.tick !== controlDrag?.previous)) return;
    controlDrag.next = next;
    editTick = next.tick;
    editValue = next.value;
  }

  function cancelControlDrag(event?: PointerEvent) {
    if (event && controlDrag?.pointerId !== event.pointerId) return;
    const drag = controlDrag;
    controlDrag = null;
    if (drag && canvas?.hasPointerCapture(drag.pointerId)) canvas.releasePointerCapture(drag.pointerId);
  }

  function seek(tick: number) {
    onEdit({ kind: 'seek', tick });
  }

  function hitLoop(position: number) {
    if (!clip || !layout) return null;
    return loopHandle(loopRange, position, 1 / layout.tickWidth, { start: clip.start + layout.start, end: clip.start + layout.end });
  }

  function cancelRuler(event?: PointerEvent) {
    if (!rulerDrag || (event && rulerDrag.pointerId !== event.pointerId)) return;
    const { pointerId } = rulerDrag;
    rulerDrag = null;
    loopPreview = null;
    cursor = 'pointer';
    if (canvas?.hasPointerCapture(pointerId)) canvas.releasePointerCapture(pointerId);
  }

  function updateGesture(current: Gesture, point: Point, alt: boolean) {
    if (!layout) return;
    const prior = current.point;
    current.point = point;
    current.alt = alt;
    if (current.kind === 'pan' && clip) {
      navigate(clamp(current.startView.start + (current.origin.x - point.x) / layout.tickWidth, 0, Math.max(0, clip.length - current.startView.span)));
      if (drumMap) {
        drumScroll = clamp(current.startDrumScroll + roundDelta((current.origin.y - point.y) / layout.row), 0, drumScrollLimit);
      } else {
        view.bottom = clamp(current.startView.bottom + roundDelta((point.y - current.origin.y) / layout.row), 0, 128 - current.startView.rows);
      }
      return;
    }
    if (current.kind === 'keys') {
      if (rollZone(layout, point) === 'keys') previewPitch(pitchAt(layout, point.y));
      else releasePreview();
    }
    if (current.kind === 'draw' || current.kind === 'note') {
      current.delta = current.snap.update((point.x - current.origin.x) / layout.tickWidth, alt ? 1 : snap);
    }
    if (current.kind === 'velocity' && current.mode === 'sweep' && clip) {
      const a = tickAt(layout, prior.x);
      const b = tickAt(layout, point.x);
      const slop = 4 / layout.tickWidth;
      for (const note of brush === 'free' ? current.notes : clip.notes) {
        if (!containsPitch(layout, note.pitch) || note.start < layout.start || note.start >= layout.end
          || note.start + slop < Math.min(a, b) || note.start - slop > Math.max(a, b)) continue;
        if (brush !== 'free' && !Object.hasOwn(current.values, note.id) && !current.notes.some(item => item.id === note.id)) current.notes.push(note);
        const ratio = a === b ? 1 : clamp((note.start - a) / (b - a), 0, 1);
        current.values[note.id] = velocityAt(layout, prior.y + (point.y - prior.y) * ratio);
      }
    }
    if (current.kind === 'note' && current.edge === 'body') {
      const moved = gestureNotes(current)[0];
      if (previewEdits && moved && (moved.pitch !== current.notes[0].pitch || sounding)) previewPitch(moved.pitch, moved.velocity);
    }
  }

  function updateHover(next: RollHover | null) {
    if (
      hover?.pitch === next?.pitch
      && hover?.zone === next?.zone
      && hover?.noteId === next?.noteId
      && hover?.edge === next?.edge
    ) return;
    hover = next;
  }

  function pointerMove(event: PointerEvent) {
    if (!clip || !layout) return;
    const point = eventPoint(event);
    if (rulerDrag) {
      if (rulerDrag.pointerId === event.pointerId) loopPreview = rulerDrag.update(clip.start + tickAt(layout, point.x), event.timeStamp, seek);
      return;
    }
    if (controlDrag) {
      updateControlDrag(event, point);
      return;
    }
    if (gesture) {
      if (gesture.pointerId === event.pointerId) updateGesture(gesture, point, event.altKey);
      return;
    }
    const zone = rollZone(layout, point);
    if (zone === 'ruler' && (!readOnly || onLoopRange)) {
      updateHover(null);
      cursor = onLoopRange && event.shiftKey ? 'crosshair'
        : onLoopRange && hitLoop(clip.start + tickAt(layout, point.x)) ? 'ew-resize' : 'pointer';
      return;
    }
    if (readOnly) {
      updateHover(null);
      cursor = 'default';
      return;
    }
    if (zone === 'velocity' && controller) {
      updateHover(null);
      cursor = !canEditControls || orderedCC ? 'default' : !brush && hitControlPoint(layout, point, controller, controlPoints) ? 'grab' : 'crosshair';
      return;
    }
    const hit = zone === 'grid' ? hitNote(layout, clip.notes, point) : null;
    const velHit = zone === 'velocity' ? hitVelocity(layout, clip.notes, point) : null;
    const hoverPitch = zone === 'keys' || zone === 'grid' ? pitchAt(layout, point.y) : null;
    updateHover(zone ? {
      zone,
      pitch: hoverPitch,
      noteId: hit?.note.id ?? velHit?.id ?? null,
      edge: hit?.edge ?? null,
    } : null);
    if (!hit && zone === 'grid' && hitNote(layout, ghosts, point)) { cursor = 'pointer'; return; }
    if (zone === 'velocity' && brush) { cursor = 'crosshair'; return; }
    cursor = hit ? (hit.edge === 'body' ? 'grab' : 'ew-resize')
      : velHit ? 'ns-resize'
        : zone === 'keys' ? 'pointer' : zone === 'grid' ? 'crosshair' : 'default';
  }

  function formatNoteLength(ticks: number): string {
    const beats = ticks / TICKS_PER_BEAT;
    if (Math.abs(beats - 0.25) < 0.01) return '1/16';
    if (Math.abs(beats - 0.5) < 0.01) return '1/8';
    if (Math.abs(beats - 1) < 0.01) return '1 拍';
    const rounded = Math.round(beats * 100) / 100;
    return `${Number.isInteger(rounded) ? rounded : rounded} 拍`;
  }

  const hud = $derived.by(() => {
    if (readOnly || !clip || !layout) return null;
    if (controlDrag) {
      return {
        x: controlDrag.point.x,
        y: Math.max(layout.gridBottom, Math.min(layout.height - 24, controlDrag.point.y)),
        text: `${beatPosition(clip.start + controlDrag.next.tick, timeline)} · ${describeControlValue(controlDrag.controller, controlDrag.next.value)}`,
      };
    }
    if (!gesture || gesture.kind === 'pan' || gesture.kind === 'marquee') return null;
    if (gesture.kind === 'keys') {
      if (rollZone(layout, gesture.point) !== 'keys') return null;
      return { x: gesture.point.x, y: gesture.point.y, text: describePitch(pitchAt(layout, gesture.point.y)) };
    }
    if (gesture.kind === 'velocity') {
      const text = gesture.mode === 'ramp'
        ? `Vel ${velocityAt(layout, gesture.origin.y)} → ${velocityAt(layout, gesture.point.y)}`
        : (() => {
          const val = preview[0]?.velocity ?? velocityAt(layout, gesture.point.y);
          return preview.length > 1 ? `${preview.length} 音 · Vel ${val}` : `Vel ${val}`;
        })();
      return { x: gesture.point.x, y: gesture.point.y, text };
    }
    const primary = preview[0];
    if (!primary) return null;
    const pos = beatPosition(clip.start + primary.start, timeline);
    const text = gesture.kind === 'note' && gesture.edge === 'body'
      ? `${describePitch(primary.pitch)} · ${pos} · Vel ${primary.velocity}`
      : `${describePitch(primary.pitch)} · ${pos} · ${formatNoteLength(primary.length)} · Vel ${primary.velocity}`;
    return { x: gesture.point.x, y: gesture.point.y, text };
  });

  function gestureNotes(current: Gesture): Note[] {
    const canvasLayout = layout;
    if (!clip || !canvasLayout || current.clipId !== clip.id || current.kind === 'keys' || current.kind === 'marquee' || current.kind === 'pan') return [];
    if (current.kind === 'velocity') {
      if (current.mode === 'ramp') {
        const from = tickAt(canvasLayout, current.origin.x);
        const to = tickAt(canvasLayout, current.point.x);
        const startValue = velocityAt(canvasLayout, current.origin.y);
        const endValue = velocityAt(canvasLayout, current.point.y);
        const slop = 2 / canvasLayout.tickWidth;
        return current.notes.map(note => {
          if (note.start < canvasLayout.start || note.start >= canvasLayout.end || note.start < Math.min(from, to) - slop || note.start > Math.max(from, to) + slop) return note;
          const fraction = from === to ? 1 : clamp((note.start - from) / (to - from), 0, 1);
          return { ...note, velocity: Math.round(startValue + (endValue - startValue) * curveRatio(ramp ?? 'linear', fraction)) };
        });
      }
      if (current.mode === 'sweep') return current.notes.map(note => ({ ...note, velocity: current.values[note.id] ?? note.velocity }));
      if (current.mode === 'set') return current.notes.map(note => ({ ...note, velocity: velocityAt(canvasLayout, current.point.y) }));
      return dragVelocity(canvasLayout, current.notes, current.origin, current.point);
    }
    if (current.kind === 'draw') {
      const note = current.note;
      const length = Math.hypot(current.point.x - current.origin.x, current.point.y - current.origin.y) <= 4
        ? note.length : clamp(current.delta, Math.min(Math.max(15, current.startStep), clip.length - note.start), clip.length - note.start);
      return [{ ...note, length }];
    }
    if (current.edge !== 'body') {
      return [resizeNote(current.notes[0], current.edge, current.delta, clip.length, current.startStep)];
    }
    const rows = canvasLayout.drumRows;
    const pitchDelta = rows
      ? rows.indexOf(pitchAt(canvasLayout, current.origin.y)) - rows.indexOf(pitchAt(canvasLayout, current.point.y))
      : roundDelta((current.origin.y - current.point.y) / canvasLayout.row);
    return moveNotes(current.notes, current.delta, pitchDelta, clip.length, drumPitches);
  }

  function pointerUp(event: PointerEvent) {
    if (ratio !== window.devicePixelRatio) { cancelGesture(event); return; }
    if (rulerDrag?.pointerId === event.pointerId) {
      const range = clip && layout ? rulerDrag.update(clip.start + tickAt(layout, eventPoint(event).x), event.timeStamp, seek, true) : null;
      cancelRuler();
      if (range) onLoopRange?.(range.start, range.end);
      return;
    }
    if (controlDrag?.pointerId === event.pointerId) {
      updateControlDrag(event, eventPoint(event));
      const { next, original, clipId, controller: change } = controlDrag;
      const points = paintedPoints;
      cancelControlDrag();
      if (clip?.id === clipId && controller === change && !compareControlPoints(original, controlPoints).length) {
        submitControl(change, points);
        selectControlPoint(next);
      }
      return;
    }
    if (!gesture || gesture.pointerId !== event.pointerId) return;
    const current = gesture;
    const point = eventPoint(event);
    const rect = canvas?.getBoundingClientRect();
    if (!rect || rect.width !== size.width || rect.height !== size.height
        || (current.kind === 'note' && Math.hypot(point.x-current.origin.x, point.y-current.origin.y) < 2)) {
      cancelGesture(event);
      return;
    }
    updateGesture(current, point, event.altKey);
    const notes = gestureNotes(current);
    gesture = null;
    releasePreview();
    if (!clip || !layout || !canEditNotes || current.clipId !== clip.id) return;
    if (current.kind === 'draw') {
      const note = notes[0];
      lastLength = note.length;
      onEdit({ kind: 'insert_note', clip: clip.id, note });
    } else if (current.kind === 'marquee') {
      const hit = marqueeNotes(layout, clip.notes, current.origin, point);
      onSelect(current.extend ? [...new Set([...selectedIds, ...hit])] : hit);
    } else if (current.kind === 'note' || current.kind === 'velocity') {
      if (current.kind === 'note' && current.edge !== 'body' && notes[0]) lastLength = notes[0].length;
      submitEdits(current.notes, notes);
    }
  }

  function cancelGesture(event?: PointerEvent) {
    cancelRuler(event);
    cancelControlDrag(event);
    if (event && gesture?.pointerId !== event.pointerId) return;
    const pointerId = gesture?.pointerId;
    gesture = null;
    if (pointerId !== undefined && canvas?.hasPointerCapture(pointerId)) canvas.releasePointerCapture(pointerId);
    releasePreview();
  }

  function deleteSelected() {
    submit(selectedNotes.map(note => ({ kind: 'delete', note })));
    menu = null;
  }

  function adjustVelocity(delta: number) {
    submitEdits(selectedNotes, selectedNotes.map(note => changeVelocity(note, delta)));
  }

  function transposeSelected(semitones: number) {
    if (!clip || !selectedNotes.length || !canEditNotes) return;
    const moved = moveNotes(selectedNotes, 0, semitones, clip.length, drumPitches);
    submitEdits(selectedNotes, moved);
    const primary = moved[0];
    if (primary && primary.pitch !== selectedNotes[0]?.pitch) {
      revealDrumRow(primary.pitch);
      view = { ...view, bottom: focusPitch(view.bottom, { before: selectedNotes[0], after: primary }, view.rows) };
      if (previewEdits) previewPitch(primary.pitch, primary.velocity, 180);
    }
  }

  function createQuickClip() {
    if (onCreateClip) {
      onCreateClip();
      return;
    }
    if (selectedMidiTrack && !selectedMidiTrack.frozen) {
      let startBar = Math.max(1, barNumber(Math.max(0, tick), timeline));
      let start = barStart(startBar, timeline);
      let length = barStart(startBar + 4, timeline) - start;
      const overlapsExisting = selectedMidiTrack.clips.some(item => start < item.start + item.length && start + length > item.start);
      if (overlapsExisting) {
        const latestEnd = selectedMidiTrack.clips.reduce((acc, item) => Math.max(acc, item.start + item.length), 0);
        startBar = barNumber(Math.max(0, latestEnd - 1), timeline) + 1;
        start = barStart(startBar, timeline);
        length = barStart(startBar + 4, timeline) - start;
      }
      if (length > 0) onEdit({ kind: 'add_clip', track: selectedMidiTrack.id, start, length });
      return;
    }
    if (tracks.every(track => track.clips.length === 0)) {
      onEdit({ kind: 'create_first_clip' });
    }
  }

  function submitEdits(beforeNotes: Note[], afterNotes: Note[]) {
    const operations: NoteOperation[] = [];
    for (const [index, after] of afterNotes.entries()) {
      const before = beforeNotes[index];
      if (before.start !== after.start || before.pitch !== after.pitch || before.length !== after.length || before.velocity !== after.velocity) {
        operations.push({ kind: 'edit', before, after });
      }
    }
    submit(operations);
  }

  function submit(operations: NoteOperation[]) {
    if (clip && canEditNotes && operations.length) onEdit({ kind: 'edit_notes', clip: clip.id, operations });
  }

  function copyNotes():CopiedNote[]{
    return selectedNotes.map(note=>({...note,expression:$state.snapshot(clip?.expression?.[note.id])}));
  }
  function paste(notes: CopiedNote[], start: number) {
    noteStatus = '';
    if (!clip || !notes.length || !canEditNotes) return;
    const first = Math.min(...notes.map(note => note.start));
    const offset = start - first;
    if (start < 0 || notes.some(note => note.start + offset + note.length > clip!.length)) {
      noteStatus = '目标位置在片段外，或片段剩余时长不足。';
      return;
    }
    submit(notes.map(({expression,...note}) => ({ kind: 'insert', expression, note: { ...note, id: 0, start: note.start + offset } })));
  }

  function duplicate() {
    if (!clip || !selectedNotes.length) return;
    const end = Math.max(...selectedNotes.map(note => note.start + note.length));
    paste(copyNotes(), Math.ceil((clip.start + end) / snap) * snap - clip.start);
  }

  export function canQuantize() {
    return !!clip && !readOnly && canEditNotes && selectedNotes.length > 0 && snap !== 1;
  }
  export function quantize() {
    if (!canQuantize()) return;
    const active = clip;
    if (!active) return;
    submitEdits(selectedNotes, selectedNotes.map(note => ({ ...note,
      start: clamp(Math.round((active.start + note.start) / snap) * snap - active.start, 0, active.length - note.length),
    })));
  }

  function humanize() {
    const active = clip;
    if (!active) return;
    const offset = Math.min(60, Math.max(1, Math.round(snap / 8)));
    const random = (limit: number) => Math.floor(Math.random() * (limit * 2 + 1)) - limit;
    submitEdits(selectedNotes, selectedNotes.map(note => ({ ...note,
      start: clamp(note.start + random(offset), 0, active.length - note.length),
      velocity: clamp(note.velocity + random(6), 1, 127),
    })));
  }

  function locateGhost(event: MouseEvent) {
    if (readOnly || !layout || !clip || !canvas || !onGhost) return;
    const box = canvas.getBoundingClientRect();
    const point = { x: event.clientX - box.left, y: event.clientY - box.top };
    if (hitNote(layout, clip.notes, point)) return;
    const ghost = hitNote(layout, ghosts, point)?.note;
    if (ghost) onGhost(ghost.sourceTrack, ghost.sourceClip, ghost.sourceNote);
  }

  function modifier(event: KeyboardEvent) {
    if (event.key === 'Escape' && (rulerDrag || viewMenuOpen || noteMenuOpen)) {
      cancelRuler();
      viewMenuOpen = noteMenuOpen = false;
      event.preventDefault();
      event.stopPropagation();
    }
    if (event.key !== 'Alt' || !gesture) return;
    event.preventDefault();
    updateGesture(gesture, gesture.point, event.altKey);
  }

  function chooseSnap(event: Event) {
    snap = Number((event.currentTarget as HTMLSelectElement).value);
    if (gesture) updateGesture(gesture, gesture.point, gesture.alt);
  }

  function keyDown(event: KeyboardEvent) {
    if (readOnly) return;
    const key = event.key.toLowerCase();
    if ((event.ctrlKey || event.metaKey) && key === 'c' && selectedNotes.length && onCopy) {
      onCopy(copyNotes());
    } else if ((event.ctrlKey || event.metaKey) && key === 'v' && clipboard.length && clip) {
      paste(clipboard, Math.round(tick) - clip.start);
    } else if ((event.ctrlKey || event.metaKey) && key === 'd' && selectedNotes.length) {
      duplicate();
    } else if (event.key === 'Escape' && (gesture || controlDrag || menu)) {
      cancelGesture();
      menu = null;
    } else if ((event.key === 'Delete' || event.key === 'Backspace') && selectedPoint) {
      deleteControlPoint();
    } else if ((event.key === 'Delete' || event.key === 'Backspace') && selectedNotes.length) {
      deleteSelected();
    } else if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'a' && clip) {
      onSelect(clip.notes.map(note => note.id));
    } else if (!event.ctrlKey && !event.metaKey && !event.altKey && (event.key === 'b' || event.key === 'v')) {
      tool = event.key === 'b' ? 'draw' : 'select';
    } else if ((event.key === 'ArrowUp' || event.key === 'ArrowDown') && selectedNotes.length) {
      const direction = event.key === 'ArrowUp' ? 1 : -1;
      if (event.shiftKey) {
        const step = event.ctrlKey || event.metaKey ? (drumMap ? 3 : 12) : 1;
        transposeSelected(direction * step);
      } else if (!event.ctrlKey && !event.metaKey) {
        adjustVelocity(direction * 5);
      } else {
        return;
      }
    } else if (clip?.notes.length && (event.key === 'ArrowLeft' || event.key === 'ArrowRight')) {
      const notes = [...clip.notes].sort((a, b) => a.start - b.start || a.pitch - b.pitch);
      const index = notes.findIndex(note => note.id === selectedNote?.id);
      const next = index < 0 ? (event.key === 'ArrowLeft' ? notes.length - 1 : 0)
        : clamp(index + (event.key === 'ArrowLeft' ? -1 : 1), 0, notes.length - 1);
      const note = notes[next];
      revealDrumRow(note.pitch);
      navigate(focusTime(view, note.start, clip.length).start);
      view.bottom = focusPitch(view.bottom, { before: null, after: note }, view.rows);
      onSelect(event.shiftKey ? [...new Set([...selectedIds, note.id])] : [note.id]);
    } else {
      return;
    }
    event.preventDefault();
    event.stopPropagation();
  }

  function contextMenu(event: MouseEvent) {
    if (readOnly || !canEditNotes || !clip || !layout || !canvas) return;
    const bounds = canvas.getBoundingClientRect();
    const point = { x: event.clientX - bounds.left, y: event.clientY - bounds.top };
    const hit = hitNote(layout, clip.notes, point);
    if (!hit) return;
    event.preventDefault();
    event.stopPropagation();
    canvas.parentElement?.focus({ preventScroll: true });
    if (!selected.has(hit.note.id)) onSelect([hit.note.id]);
    menu = { x: Math.min(event.clientX, window.innerWidth - 172), y: Math.min(event.clientY, window.innerHeight - 130) };
  }

  function closeMenu(event: PointerEvent) {
    const target = event.target as Element | null;
    if (menu && !target?.closest('.roll-menu')) menu = null;
    if (viewMenuOpen && !target?.closest('.view-anchor')) viewMenuOpen = false;
    if (noteMenuOpen && !target?.closest('.note-actions-anchor')) noteMenuOpen = false;
  }
</script>

<svelte:window onblur={() => { cancelGesture(); menu = null; viewMenuOpen = noteMenuOpen = false; }} onkeydown={modifier} onkeyup={modifier} onpointerdown={closeMenu} />

{#snippet rollCanvas()}
  <canvas bind:this={canvas} aria-hidden="true"
    style:cursor={controlDrag || gesture?.kind === 'pan' ? 'grabbing' : gesture?.kind === 'velocity' ? 'ns-resize' : gesture?.kind === 'note' ? (gesture.edge === 'body' ? 'grabbing' : 'ew-resize') : cursor}
    onmousedown={event => { if (event.button === 1) event.preventDefault(); }}
    onpointerdown={pointerDown} onpointermove={pointerMove} onpointerup={pointerUp}
    onpointercancel={cancelGesture} onlostpointercapture={cancelGesture}
    onpointerleave={() => { cursor = 'default'; hover = null; }} ondblclick={locateGhost} oncontextmenu={contextMenu}>
    MIDI 音符与力度
  </canvas>
  {#if layout && clip}
    <RollHead {layout} origin={clip.start} />
    {#if guide !== null}
      <i class="note-guide" aria-hidden="true" style:left={guide + 'px'}></i>
    {/if}
  {/if}
{/snippet}

<section class="piano-roll" class:readonly={readOnly} class:drum-roll={Boolean(drumMap)} aria-label={drumMap ? '鼓组卷帘' : '钢琴卷帘'}>
  {#if !readOnly}
    <div class="roll-tools">
      <div class="roll-title">
        <h2>{drumMap ? '鼓组卷帘' : '钢琴卷帘'}</h2>
        {#if clipLabel}<span class="clip-meta">{clipLabel}</span>{/if}
        {#if clip?.sharedPattern}<span class="shared">共享乐句</span>{/if}
        {#if edits.length || showGhosts}
          <span class="roll-legend" aria-hidden="true">
            {#if edits.length}
              <span class="legend-item"><i class="swatch original"></i>原音符</span>
              <span class="legend-item"><i class="swatch candidate"></i>建议音符</span>
            {/if}
            {#if showGhosts}
              <span class="legend-item"><i class="swatch ghost"></i>和声参考</span>
            {/if}
          </span>
        {/if}
      </div>
      <div class="roll-actions" role="group" aria-label="卷帘编辑">
        {#if clip}
          <div class="tool-seg">
            <button type="button" class="roll-icon-btn" aria-label="绘制" aria-pressed={tool === 'draw'}
              use:hint={{ title: '绘制工具', detail: '点击空白写入音符，左右拖长设置时值', shortcut: 'B' }}
              onclick={() => tool = 'draw'}>
              <Icon name="pencil" size={13} />
            </button>
            <button type="button" class="roll-icon-btn" aria-label="选择" aria-pressed={tool === 'select'}
              use:hint={{ title: '框选工具', detail: '拖拽框选多个音符（Shift 可加选）', shortcut: 'V' }}
              onclick={() => tool = 'select'}>
              <Icon name="cursor" size={13} />
            </button>
          </div>
          <label class="icon-select" use:hint={{ title: '音符网格吸附', detail: '写入、移动与裁切音符时的节拍细分（按住 Alt 临时自由）' }}>
            <Icon name="magnet" size={13} />
            <select value={snap} onchange={chooseSnap} aria-label="卷帘吸附">
              {#each grids as [label, step]}<option value={step}>{label}</option>{/each}
            </select>
          </label>
          <label class="icon-select" use:hint={{ title: '底部控制泳道', detail: '在音符力度与延音踏板、表情、弯音等 MIDI CC 曲线间切换' }}>
            <Icon name="sliders" size={13} />
            <select value={lane} onchange={chooseLane} aria-label="卷帘泳道">
              <option value="velocity">力度</option>
              {#each midiControllerIds as id}<option value={id}>{controllerLabel(id)}</option>{/each}
            </select>
          </label>
          {#if continuous && !orderedCC}
            <select aria-label="泳道画笔" bind:value={brush} disabled={!!gesture || !!controlDrag || !(controller ? canEditControls : canEditNotes)}>
              <option value="">常规编辑</option>
              <option value="free">自由绘制</option>
              {#each curveShapes as [shape, label]}<option value={shape}>{label}</option>{/each}
            </select>
          {/if}
          <span class="tool-sep" aria-hidden="true"></span>
          {#if revision != null && (drumMap || clip.stepGrid)}
            <button type="button" disabled={!canVary || !canEditNotes} onclick={() => sequence = 'steps'}
              use:hint={{title:'步进网格',detail:'按行编排鼓组或采样切片，调整每步重复、力度、概率和微移。已有候选时请先完成审查。'}}>步进</button>
          {/if}
          <div class="view-anchor note-actions-anchor">
            <button type="button" class="roll-icon-btn" aria-label="音符" aria-expanded={noteMenuOpen}
              use:hint={{ title: '音符批处理', detail: '复制粘贴、量化对齐网格、人性化微偏移与直线力度渐强渐弱' }}
              onclick={() => { noteMenuOpen = !noteMenuOpen; viewMenuOpen = false; }}>
              <Icon name="music-note" size={13} />
              <Icon name="chevron-down" size={10} />
            </button>
            {#if noteMenuOpen}
              <div class="view-popover note-actions" role="group" aria-label="音符编辑操作">
                {#if revision != null}
                  <button type="button" disabled={!canVary || !canEditNotes} onclick={() => {chainOpen=true;noteMenuOpen=false;}}>MIDI 处理链{#if clip?.midiChain?.length} · {clip.midiChain.length}{/if}</button>
                  <button type="button" disabled={!canVary || !canEditNotes} onclick={() => {sequence='steps';noteMenuOpen=false;}}>步进网格与变体</button>
                  <button type="button" disabled={!canVary || !canEditNotes || !selectedNotes.length}
                    onclick={() => {sequence='transform';noteMenuOpen=false;}}>高级 MIDI 变换</button>
                {/if}
                <button type="button" disabled={!selectedNotes.length || !onCopy} title="Ctrl+C" onclick={() => { onCopy?.(copyNotes()); noteMenuOpen = false; }}>复制音符</button>
                <button type="button" disabled={!clipboard.length || !canEditNotes} title="Ctrl+V" onclick={() => { paste(clipboard, Math.round(tick) - clip!.start); noteMenuOpen = false; }}>粘贴到播放头</button>
                <button type="button" disabled={!selectedNotes.length || !canEditNotes} title="Ctrl+D" onclick={() => { duplicate(); noteMenuOpen = false; }}>复制到选区后</button>
                <button type="button" disabled={!selectedNotes.length || snap === 1 || !canEditNotes} onclick={() => { quantize(); noteMenuOpen = false; }}>量化到吸附网格</button>
                <button type="button" disabled={!selectedNotes.length || !canEditNotes} onclick={() => { humanize(); noteMenuOpen = false; }}>人性化时序与力度</button>
                {#if trackId != null && selectedNotes.length && canEditNotes && canEditControls}
                  <button type="button" disabled={selectedNotes.length > 512} title={selectedNotes.length > 512 ? '一次最多编辑 512 个音符' : undefined}
                    onclick={() => { expressionOpen = true; noteMenuOpen = false; }}>逐音表情 · MPE</button>
                  <button type="button" onclick={() => perform({kind:'legato'})}>连奏至下一音</button>
                  <button type="button" onclick={() => perform({kind:'staccato'})}>断奏 · 时值减半</button>
                  <button type="button" onclick={() => perform({kind:'swing',ticks:160})}>八分摇摆 · +160 tick</button>
                  <label>切换键 <input type="number" min="0" max="127" bind:value={switchPitch} /></label>
                  <button type="button" disabled={!(switchPitch >= 0 && switchPitch <= 127)} onclick={() => perform({kind:'keyswitch',pitch:switchPitch})}>在选区前插入切换音</button>
                {/if}
                <button type="button" disabled={!canEditNotes} aria-pressed={!controller && ramp === 'linear'}
                  onclick={() => { cancelGesture(); brush = !controller && ramp === 'linear' ? '' : 'linear'; lane = 'velocity'; noteMenuOpen = false; }}>直线力度</button>
              </div>
            {/if}
          </div>
          <div class="tool-seg">
            {#if !drumMap}
              <button type="button" class="roll-icon-btn" aria-label="低八度" disabled={view.bottom === 0}
                use:hint={{ title: '下移八度', detail: '音域下移一个八度（−12 半音）' }}
                onclick={() => shiftPitch(-12)}>
                <Icon name="octave-down" size={13} />
              </button>
              <button type="button" class="roll-icon-btn" aria-label="高八度" disabled={view.bottom + view.rows >= 128}
                use:hint={{ title: '上移八度', detail: '音域上移一个八度（+12 半音）' }}
                onclick={() => shiftPitch(12)}>
                <Icon name="octave-up" size={13} />
              </button>
            {:else if drumScrollLimit}
              <button type="button" class="roll-icon-btn" aria-label="上移鼓件行" disabled={!drumOffset}
                use:hint={{ title: '上移鼓件行', detail: '向上滚动查看其余鼓件音高行' }}
                onclick={() => { drumScroll = Math.max(0, drumOffset - 3); }}>
                <Icon name="octave-up" size={13} />
              </button>
              <button type="button" class="roll-icon-btn" aria-label="下移鼓件行" disabled={drumOffset === drumScrollLimit}
                use:hint={{ title: '下移鼓件行', detail: '向下滚动查看其余鼓件音高行' }}
                onclick={() => { drumScroll = Math.min(drumOffset + 3, drumScrollLimit); }}>
                <Icon name="octave-down" size={13} />
              </button>
            {/if}
            <button type="button" class="roll-icon-btn" aria-label="全片段"
              use:hint={{ title: '适配全片段', detail: '横向缩放以完整显示当前片段的全部小节' }}
              onclick={() => view = { ...view, start: 0, span: clip!.length }}>
              <Icon name="fit" size={13} />
            </button>
          </div>
          <button type="button" class="roll-icon-btn" aria-label="他轨" aria-pressed={showGhosts}
            use:hint={{ title: '他轨幽灵音符', detail: '在卷帘背景叠显其他轨道的音符，方便对齐和声与节奏' }}
            onclick={() => { showGhosts = !showGhosts; }}><Icon name="layers"/></button>
          {#if chordSpans.length}
            <button type="button" class="roll-icon-btn" aria-label="和弦" aria-pressed={showChords}
              use:hint={{ title: '和弦内音高亮', detail: '按当前段落和弦标记在卷帘网格高亮对应和弦内音' }}
              onclick={() => { showChords = !showChords; }}><Icon name="chords"/></button>
          {/if}
          <div class="view-anchor">
            <button type="button" class="roll-icon-btn" aria-label="视图" aria-expanded={viewMenuOpen} class:has-active={viewOptionCount > 0}
              use:hint={{ title: '卷帘视图参考', detail: '开启大/小调音阶高亮、他轨和声幽灵音符与播放头自动跟随' }}
              onclick={() => { viewMenuOpen = !viewMenuOpen; noteMenuOpen = false; }}>
              <Icon name="eye" size={13} />
              {#if viewOptionCount > 0}<span class="view-badge">{viewOptionCount}</span>{/if}
            </button>
            {#if viewMenuOpen}
              <div class="view-popover" role="group" aria-label="卷帘视图选项">
                {#if !drumMap}<label>音阶参考
                  <select bind:value={scale} aria-label="卷帘音阶">
                    <option value="">全部音阶</option>
                    {#each Array.from({ length: 12 }, (_, index) => index) as root}
                      <option value={root + ':major'}>{pitchName(root + 60).slice(0, -1)} 大调</option>
                      <option value={root + ':minor'}>{pitchName(root + 60).slice(0, -1)} 小调</option>
                    {/each}
                  </select>
                </label>{/if}
                <label class="view-check"><input type="checkbox" checked={follow} onchange={event => { display.follow = event.currentTarget.checked; display.paused = false; }} /> 播放跟随</label>
              </div>
            {/if}
          </div>
          <div class="selection-actions" class:empty={!selectedNotes.length} inert={!selectedNotes.length}>
            <span class="tool-sep" aria-hidden="true"></span>
            <span class="selection-count mono" aria-live="polite" title={String(selectedNotes.length)}>×{selectedNotes.length}</span>
            <button type="button" class="roll-icon-btn" aria-label="向上变奏" disabled={!canVaryPitch}
              use:hint={{ title: '向上旋律变奏', detail: '基于所选音符生成向上一步的旋律候选变奏' }}
              onclick={() => onEdit({ kind: 'propose_melody_variation', clip: clip!.id, noteIds: selectedIds, steps: 1 })}>
              <Icon name="sparkle" size={13} />
            </button>
            <button type="button" class="roll-icon-btn" aria-label="反拍" disabled={!canVary}
              use:hint={{ title: '移到反拍', detail: '将所选音符切分到反拍生成节奏变奏候选' }}
              onclick={() => onEdit({ kind: 'propose_rhythm_variation', clip: clip!.id, noteIds: selectedIds })}><Icon name="offbeat"/></button>
            <button type="button" class="roll-icon-btn danger-icon" aria-label="删除音符"
              use:hint={{ title: '删除所选音符', detail: '移除当前选中的所有音符', shortcut: 'Delete' }}
              onclick={deleteSelected}>
              <Icon name="trash" size={13} />
            </button>
          </div>
        {/if}
        {#if onDock}
          <span class="tool-sep" aria-hidden="true"></span>
          <button type="button" class="roll-icon-btn dock-inline" aria-label="右侧停靠对话"
            use:hint={{ title: '停靠制作对话', detail: '在右侧边栏打开 Agent 制作对话，边看钢琴卷帘边协作编曲' }}
            onclick={onDock}>
            <Icon name="chat-dock" size={13} />
          </button>
        {/if}
      </div>
    </div>
  {/if}
  {#if clip}
    {#if readOnly}
      <div class="canvas-frame" role="img" aria-label={drumMap ? '鼓件音符对照' : 'MIDI 音符对照'}
        style:min-height={drumRows ? Math.max(108, 82 + drumRows.length * 4) + 'px' : undefined}>{@render rollCanvas()}</div>
    {:else}
      {#if brush && continuous && !orderedCC}
        <p class="roll-status" role="status">
          {controller ? '拖动替换范围内的控制点。' : selectedNotes.length ? '拖动调整选中音符的力度。' : '拖动调整范围内的力度。'}
          <button class="plain" type="button" onclick={() => { cancelGesture(); brush = ''; }}>退出绘制</button>
        </p>
      {/if}
      {#if noteStatus}<p class="roll-status" role="status">{noteStatus}</p>{/if}
      <p id="piano-roll-instructions" class="sr-only">点击空白处写入音符，拖动调整时值。框选或按住 Shift 点击可多选。按 Shift+↑/↓ 移调半音，按 Ctrl+Shift+↑/↓ 移调八度（鼓图移 3 行）。按 Delete 删除。</p>
      {#if drumRows}<p id="piano-roll-drum-rows" class="sr-only">鼓件行 {drumRows.map(describePitch).join('、')}</p>{/if}
      <div class="canvas-frame" role="listbox" tabindex="0" aria-orientation="horizontal" aria-multiselectable="true"
        aria-label="MIDI 音符编辑" aria-describedby={drumRows ? 'piano-roll-instructions piano-roll-drum-rows' : 'piano-roll-instructions'}
        aria-activedescendant={selectedNote ? 'piano-roll-selected-note' : undefined} onkeydown={keyDown}>
        {#if selectedNote}
          <span id="piano-roll-selected-note" role="option" aria-selected="true" class="sr-only">
            {describePitch(selectedNote.pitch)}，{beatPosition(clip.start + selectedNote.start, timeline)}，力度 {selectedNote.velocity}
          </span>
        {/if}
        {@render rollCanvas()}
        {#if hud}
          <div class="roll-hud mono" aria-hidden="true"
            style:left={`${clamp(hud.x + 14, 8, Math.max(8, size.width - 184))}px`}
            style:top={`${clamp(hud.y - 30, 6, Math.max(6, size.height - 28))}px`}>
            {hud.text}
          </div>
        {/if}
      </div>
    {/if}
    {#if !readOnly && orderedCC}
      <small>有序参数消息 · 保留发送顺序，仅供查看</small>
    {:else if !readOnly && controller && config}
      <form class="control-editor" aria-label="控制点编辑" onsubmit={saveControlPoint}>
        <select aria-label="选择控制点" value={selectedPoint?.tick ?? ''} disabled={!canEditControls} onchange={event => {
          const value = event.currentTarget.value;
          if (value === '') resetControlPoint(controller!);
          else {
            const point = controlPoints.find(item => item.tick === Number(value));
            selectControlPoint(point);
            if (point && clip) navigate(focusTime(view, point.tick, clip.length).start);
          }
        }}>
          <option value="">新控制点</option>
          {#each controlPoints as point (point.tick)}
            <option value={point.tick}>{point.tick} · {describeControlValue(controller, point.value)}</option>
          {/each}
        </select>
        <label>片段 tick <input type="number" aria-label="控制点位置" min="0" max={clip.length - 1} step="1" required bind:value={editTick} disabled={!canEditControls} /></label>
        <label>值 <input type="number" aria-label="控制点值" min="0" max={config.max} step="1" required bind:value={editValue} disabled={!canEditControls} /></label>
        <button type="submit" title={controlPoints.some(point => point.tick === editTick && point.tick !== controlTick) ? '此位置已有控制点，请选择现有点或改用其它位置' : undefined}
          disabled={!canEditControls || !editablePoint}>{selectedPoint ? '更新控制点' : '添加控制点'}</button>
        {#if trackId != null && controller?.startsWith('cc') && controlPoints.length && canEditControls}
          <label>映射至 CC <input type="number" min="0" max="119" bind:value={destination} /></label>
          <button type="button" disabled={!(destination >= 0 && destination < 120) || controller === 'cc'+destination}
            onclick={() => onEdit({kind:'remap_cc', clip:clip!.id, from:controller!, to:`cc${destination}`})}>迁移整条曲线</button>
        {/if}
        {#if selectedPoint}<button type="button" class="plain" disabled={!canEditControls} onclick={deleteControlPoint}>删除控制点</button>{/if}
      </form>
    {/if}
    {#if menu}
      <div class="roll-menu" role="group" aria-label="音符操作" style:left={menu.x + 'px'} style:top={menu.y + 'px'}>
        <button type="button" onclick={() => { adjustVelocity(5); menu = null; }}>增加力度</button>
        <button type="button" onclick={() => { adjustVelocity(-5); menu = null; }}>降低力度</button>
        <button type="button" onclick={deleteSelected}>删除音符</button>
      </div>
    {/if}
  {:else}
    <div class="empty-roll-state">
      <div class="empty-roll-card">
        <p class="empty-roll">
          {selectedMidiTrack?.frozen ? '当前 MIDI 轨道已冻结，解冻后可新建或编辑音符片段。' : '选择 MIDI 片段以编辑音符，或在当前位置快速新建一段空白乐句。'}
        </p>
        {#if canQuickCreate}
          <button type="button" class="primary quick-clip-btn" onclick={createQuickClip}>
            <Icon name="clip-add" size={14} /> 新建 4 小节 MIDI 片段
          </button>
        {/if}
      </div>
    </div>
  {/if}
</section>

{#if expressionOpen}
  <NoteExpression {clip} notes={selectedNotes} disabled={readOnly || !canEditNotes || !canEditControls || trackId == null}
    {onEdit} onClose={() => expressionOpen = false} />
{/if}
{#if chainOpen && clip && revision != null}
  <MidiChain {clip} {revision} disabled={readOnly || !canVary || !canEditNotes} {onEdit} onClose={() => chainOpen=false}/>
{/if}
{#if sequence && clip && revision != null}
  <SequenceEditor {clip} {revision} mode={sequence} notes={selectedNotes} {drumKeys} track={tracks.find(t => t.id === trackId)}
    disabled={readOnly || !canVary || !canEditNotes} {onEdit}
    onPreview={(pitch,velocity)=>{releasePreview(); previewPitch(pitch,velocity,300);}}
    onClose={()=>{releasePreview();sequence=undefined;}} />
{/if}

<style>
  .piano-roll { display: flex; flex: 1 1 auto; flex-direction: column; min-width: 0; min-height: 0; background: var(--paper); }
  .roll-tools, .roll-actions, .roll-title { display: flex; align-items: center; flex-wrap: wrap; gap: 6px; }
  .roll-tools { position: relative; z-index: 10; justify-content: space-between; padding: 5px 12px; border-bottom: 1px solid var(--line); background: var(--panel); }
  .roll-title { gap:8px; min-width:0; }
  .roll-title h2 { font-size:14px; }
  .roll-title .clip-meta { max-width:min(36vw,450px); overflow:hidden; white-space:nowrap; text-overflow:ellipsis; }
  .roll-actions { margin-left: auto; column-gap:5px; }
  h2 { margin: 0; font-size: 13px; font-weight: 650; }
  .clip-meta { color: var(--subtle); font-size: 12px; }
  .shared { font-weight: 600; color: var(--brand-text); background: var(--selection); border: 1px solid var(--selection-line); border-radius: 4px; padding: 1px 6px; font-size: 11px; }
  .roll-legend { display: inline-flex; align-items: center; gap: 10px; margin-left: 4px; font-size: 11.5px; color: var(--subtle); }
  .legend-item { display: inline-flex; align-items: center; gap: 4px; }
  .swatch { display: inline-block; width: 12px; height: 8px; border-radius: 2px; }
  .swatch.original { background: var(--roll-original-fill); border: 1px dashed var(--roll-original-stroke); }
  .swatch.candidate { background: var(--roll-candidate); }
  .swatch.ghost { background: var(--roll-ghost); }
  .tool-seg { display: inline-flex; padding: 2px; gap: 2px; background: var(--canvas); border: 1px solid var(--line-soft); border-radius: 6px; }
  .tool-seg button { min-height: 22px; min-width: 24px; padding: 1px 6px; border-color: transparent; background: transparent; border-radius: 4px; color: var(--subtle); }
  .tool-seg button:hover:enabled:not([aria-pressed="true"]) { color: var(--ink); background: var(--surface-hover); }
  .tool-seg button[aria-pressed="true"] { background: var(--paper); border-color: var(--line); color: var(--brand-text); font-weight: 600; }
  .roll-icon-btn { display: inline-flex; align-items: center; justify-content: center; gap: 3px; min-width: 26px; padding-inline: 6px; }
  .icon-select { gap: 4px; color: var(--subtle); }
  .danger-icon:hover:enabled { color: var(--danger); border-color: color-mix(in srgb, var(--danger) 45%, transparent); }
  .roll-actions label { font-size: 12px; color: var(--subtle); white-space: nowrap; display: inline-flex; align-items: center; gap: 4px; }
  .roll-actions button { min-height: 25px; padding: 2px 7px; font-size: 12px; }
  .roll-actions select { min-height: 25px; padding: 2px 22px 2px 7px; font-size: 12px; background-position: right 10px center, right 6px center; }
  .roll-actions > button,
  .roll-actions > .view-anchor > button { border-color: transparent; background: transparent; color: var(--ink); }
  .roll-actions > button:hover:enabled,
  .roll-actions > .view-anchor > button:hover:enabled { background: var(--recessed); border-color: transparent; }
  .roll-actions button[aria-pressed="true"], .roll-actions button.has-active, .roll-actions button[aria-expanded="true"] { color: var(--brand-text); background: var(--selection); border-color: var(--selection-line); }
  .view-anchor { position: relative; }
  .view-anchor > button { display: inline-flex; align-items: center; gap: 4px; }
  .view-badge { position:absolute; top:-3px; right:-3px; pointer-events:none; width:13px; height:13px; border-radius: 999px; background: var(--brand); color: var(--on-brand); font-size: 10px; font-weight: 600; line-height: 13px; text-align: center; }
  .view-popover { position: absolute; top: calc(100% + 4px); right: 0; z-index: 25; display: grid; gap: 8px; min-width: 192px; padding: 10px; background: var(--glass); backdrop-filter: blur(14px); border: 1px solid var(--line); border-radius: 8px; box-shadow: var(--shadow-popover); animation: studio-pop-down 140ms var(--ease-out) both; transform-origin: top right; }
  .view-popover label { justify-content: space-between; }
  .note-actions { max-height:min(44vh,360px); overflow-y:auto; }
  .note-actions button { text-align: left; }
  .roll-status { display: flex; align-items: center; gap: 6px; margin: 0; padding: 3px 8px; color: var(--subtle); font-size: 12px; animation: studio-fade-up 140ms var(--ease-out) both; }
  .view-check { justify-content: flex-start !important; gap: 7px !important; cursor: pointer; }
  .dock-inline { border-style: dashed; }
  .selection-actions { display: flex; align-items: center; gap: 3px; }
  .selection-actions.empty { visibility: hidden; }
  .selection-count { width: 5ch; overflow: hidden; text-overflow: ellipsis; color: var(--brand-text); font-size: 11.5px; font-weight: 600; text-align: right; }
  .roll-actions select[aria-label] { max-width: 148px; text-overflow: ellipsis; }
  .note-guide { position:absolute; inset-block:0; border-left:1px dashed var(--ink); opacity:.78; pointer-events:none; }
  .note-guide::before { content:''; position:absolute; top:0; left:-3px; width:5px; height:5px; background:var(--ink); }
  .canvas-frame { position: relative; overflow:clip; flex: 1 1 0; min-height: 120px; }
  .piano-roll { overflow: auto; }
  .roll-tools, .control-editor { flex-shrink: 0; }
  @media (max-height: 680px) {
    .roll-tools { gap: 3px 6px; padding: 3px 6px; }
    .roll-title .roll-legend { display: none; }
    .roll-actions { gap: 3px; }
    .roll-actions button { padding-inline: 4px; }
    .roll-actions select { padding-left: 5px; padding-right: 22px; }
  }
  canvas { display: block; position: absolute; inset: 0; width: 100%; height: 100%; touch-action: none; }
  .canvas-frame:focus-visible { outline: 2px solid var(--focus); outline-offset: -2px; }
  .control-editor { display: flex; align-items: center; flex: none; flex-wrap: wrap; gap: 4px 8px; padding: 4px 8px; border-top: 1px solid var(--line-soft); background: var(--panel); font-size: 11.5px; }
  .control-editor label { display: inline-flex; align-items: center; gap: 4px; white-space: nowrap; color: var(--subtle); }
  .control-editor select { min-width: 70px; max-width: min(180px, 100%); min-height: 24px; padding: 1px 22px 1px 6px; font-size: 11.5px; background-position: right 10px center, right 6px center; }
  .control-editor button, .control-editor input { min-height: 24px; padding: 1px 5px; font-size: 11.5px; }
  .control-editor input { width: 10ch; }
  .control-editor input[aria-label="控制点位置"] { width: 12ch; }
  .piano-roll:not(.drum-roll):has(.control-editor) .canvas-frame { min-height: 100px; }
  .roll-menu { position: fixed; z-index: 30; display: grid; width: 164px; padding: 4px; background: var(--glass); backdrop-filter: blur(14px); border: 1px solid var(--line); border-radius: 8px; box-shadow: var(--shadow-popover); animation: studio-pop-down 120ms var(--ease-out) both; transform-origin: top left; }
  .roll-menu button { text-align: left; border-color: transparent; background: transparent; }
  .roll-menu button:hover:enabled { background: var(--selection); color: var(--brand-text); }
  .roll-hud { position: absolute; z-index: 12; pointer-events: none; padding: 3px 8px; border-radius: 6px; font-size: 11px; font-weight: 600;
    color: var(--ink); background: var(--glass); backdrop-filter: blur(12px);
    border: 1px solid var(--selection-line); box-shadow: var(--shadow-popover); white-space: nowrap; }
  .empty-roll-state { flex: 1 1 auto; display: grid; place-items: center; padding: 18px 14px; }
  .empty-roll-card { display: grid; justify-items: center; gap: 10px; max-width: 380px; padding: 16px 20px; border: 1px solid var(--line); border-radius: 10px; background: var(--panel); text-align: center; }
  .empty-roll { margin: 0; font-size: 12.5px; color: var(--subtle); }
  .quick-clip-btn { display: inline-flex; align-items: center; gap: 6px; min-height: 28px; padding: 3px 12px; font-size: 12.5px; }
  .sr-only { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
</style>
