<script lang="ts">
  import { notePath } from './piano-roll';
  import { useDisplay, followOffset } from '../playback.svelte';
  const display = useDisplay();
  import { SvelteSet } from 'svelte/reactivity';
  import MediaPool from './MediaPool.svelte';
  import ArrangementTools from './ArrangementTools.svelte';
  import { tick as rendered, untrack } from 'svelte';
  import ClipWaveform from './ClipWaveform.svelte';
  import AutomationLane from './AutomationLane.svelte';
  import { trackAccent, barNumber, barStart, beatPosition, defaultTimeline, meterAt, meterSegments, millisecondsAt, tickAtMilliseconds } from '../studio';
  import type { Clip, LibraryImport, Mix, Section, Snapshot, StudioAction, StudioTemplate, Timeline, Track } from '../studio';
  import { clamp, DragSnap, gridPosition, gridTick, roundDelta } from './editor-grid';
  import type { GridUnit } from './editor-grid';
  import { loopHandle, RulerDrag, rulerStep } from './timeline-ruler';
  import type { LoopRange } from './timeline-ruler';
  import Icon from '../ui/Icon.svelte';
  import LevelMeter from '../ui/LevelMeter.svelte';
  import { hint } from '../ui/hint.svelte';

  type QuickAction = 'add_midi' | 'add_audio' | 'open_media_pool' | 'import_midi' | 'import_audio' | 'apply_template';

  let {
    task, onTask, onPhrase, previewClips, mixLocked, mixTracks, camera = $bindable({width:66, fit:false, left:0, top:0}), rollRange, picked = $bindable([]), project, playing, loopback, assets, tracks, peaks, end, timelineLimit, tick, trackId, clipId, busy, onSelect, onAct, onMixPreview, timeline = defaultTimeline,
    loopRange = null, onLoopRange, sections, sectionId, onSection, onImport, onQuickAction, canHum, canTranscribe, pluginParameters,
  }: {
    task: 'arrange' | 'perform';
    onTask: (task: 'arrange' | 'perform') => void;
    onPhrase: (clip: number, at: number) => void;
    previewClips: Map<number, Clip> | null;
    mixLocked: boolean;
    mixTracks: Track[];
    camera?: {width:number; fit:boolean; left:number; top:number};
    rollRange?: LoopRange | null;
    picked?:number[];
    project: Snapshot['project'];
    playing:boolean;
    loopback:Snapshot['loopback'];
    assets: Snapshot['assets'];
    tracks: (Track & { peak?: number })[];
    peaks?: Record<number, number>;
    end: number;
    timelineLimit: number;
    tick: number;
    trackId: number | null;
    clipId: number | null;
    busy: boolean;
    onSelect: (track: number, clip: number | null) => void;
    onAct: (action: StudioAction) => Promise<boolean>;
    onImport: (format: 'midi' | 'audio', start: number, track?: number) => void;
    onQuickAction?: (action: QuickAction, template?: StudioTemplate) => void;
    canHum: boolean;
    canTranscribe: boolean;
    pluginParameters: Snapshot['pluginParameters'];
    onMixPreview: (track: number, mix: Mix) => void;
    timeline?: Timeline;
    loopRange?: LoopRange | null;
    onLoopRange?: (start: number, end: number) => void;
    sections: Section[];
    sectionId: number | null;
    onSection: (section: Section) => void;
  } = $props();

  type FadeEdge = 'in' | 'out';
  type Drag = {
    clip: Clip; pointer: number; source: number; target: number;
    capture: HTMLElement;
    originX: number; scrollX: number; x: number; y: number; alt: boolean;
    kind: 'move' | 'resize' | 'trim-start' | 'loop'; start: number; length: number; snap: DragSnap<1 | GridUnit>;
    fade?: { edge: FadeEdge; origin: number; value: number; max: number };
  };
  type Menu = { x: number; y: number; track: Track; clip?: Clip };
  const palette = [0x327ab6, 0x24806a, 0xb65a31, 0x7456a1, 0x926f26, 0x526e87];
  let addTrackOpen = $state(false);
  let poolClip = $state<number|LibraryImport>();
  let mediaPoolOpen = $state(false);
  let layers = $state<number>();
  type TakeSwap = Extract<StudioAction,{kind:'switch_take'}>;
  type TakeDrag = {action:TakeSwap; pointer:number; x:number; left:number; width:number; a:number; b:number; from:number; to:number};
  let takeDrag = $state<TakeDrag>();
  const takes = $derived(new Map(project.layout.takes.map(t=>[t.clip,t])));
  const takeRows = $derived.by(()=>{
    if(layers==null) return [];
    return project.layout.comps.map(comp=>({
      comp,
      voices:project.layout.comps.filter(c=>c.group===comp.group).length,
      parts:comp.segments.map((s,index)=>({s,index,take:takes.get(s.clip)}))
        .filter(item=>item.take?.source===layers)
    })).filter(row=>row.parts.length);
  });
  function takeTick(d:TakeDrag, x:number) {
    return d.a+Math.round(clamp((x-d.left)/d.width,0,1)*(d.b-d.a));
  }
  function startSwap(event:PointerEvent, action:TakeSwap, a:number, b:number) {
    if (busy || mixLocked || !event.isPrimary || event.button!==0 || display.ratio!==window.devicePixelRatio) return;
    const button=event.currentTarget as HTMLButtonElement;
    const {left,width}=button.getBoundingClientRect();
    if(!width) return;
    button.setPointerCapture(event.pointerId);
    const d={action,pointer:event.pointerId,x:event.clientX,left,width,a,b,from:a,to:a};
    d.from=d.to=takeTick(d,event.clientX);
    takeDrag=d;
  }
  function finishSwap(event:PointerEvent) {
    const d=takeDrag;
    if(!d || d.pointer!==event.pointerId) return;
    takeDrag=undefined;
    const rect=(event.currentTarget as HTMLButtonElement).getBoundingClientRect();
    if (busy || mixLocked || display.ratio!==window.devicePixelRatio || rect.left!==d.left || rect.width!==d.width) return;
    const to=takeTick(d,event.clientX);
    if (Math.abs(d.x-event.clientX)<3) void onAct(d.action);
    else if (d.from!==to) void onAct({...d.action, start:Math.min(d.from,to), end:Math.max(d.from,to)});
  }
  let volumePreview = $state<Record<number, number>>({});
  const byClip = $derived(new Map(tracks.flatMap(t=>t.clips.map(c=>[c.id,c] as const))));
  const projectPath = $derived(project.path);
  $effect(()=>{ void projectPath; picked=[]; layers=undefined; takeDrag=undefined; poolClip=undefined; volumePreview={}; });
  function dropMedia(event:DragEvent, track:Track) {
    if (display.ratio !== window.devicePixelRatio || !poolClip || track.kind!=='audio'||track.frozen||busy || event.dataTransfer?.getData('text/x-barstride-clip')!==(typeof poolClip==='number'?String(poolClip):poolClip.library.media_id)) return;
    event.preventDefault();
    const x=event.clientX-(event.currentTarget as HTMLElement).getBoundingClientRect().left;
    const pos=clamp(x/tickWidth,0,timelineLimit-1), step=effectiveSnap(event.altKey);
    const start=step===1 ? Math.round(pos) : gridTick(Math.round(gridPosition(pos,step,timeline)),step,timeline);
    if (typeof poolClip==='object') onAct({kind:'import_audio',...poolClip,track:track.id,start});
    else onAct({kind:'arrange',edit:{op:'place_media',clip:poolClip,track:track.id,start}});
    poolClip=undefined;
  }
  let mediaOpen = $state(false);
  let templateOpen = $state(false);
  let popoverPos = $state<{ left: number; top: number }>({ left: 12, top: 84 });

  function anchorPopover(event: MouseEvent, width = 200) {
    const rect = (event.currentTarget as HTMLElement).getBoundingClientRect();
    const left = Math.max(8, Math.min(window.innerWidth - width - 8, rect.left));
    popoverPos = { left: Math.round(left), top: Math.round(rect.bottom + 5) };
  }
  const templates: [StudioTemplate, string][] = [['acoustic', '原声钢琴四件套'], ['synth_pop', '合成器流行'], ['band', '乐队'], ['cinematic', '影视弦乐'], ['lo_fi', 'Lo-Fi']];
  let firstBar = $state(1);
  let lengthBars = $state(4);
  let automationTrack = $state<number>();
  let automationEditor = $state<AutomationLane>();
  let viewportTicksWidth = $state(0);
  let snap = $state<'bar' | 'beat' | 'off'>('bar');
  let drag = $state<Drag | null>(null);
  let addClipOpen = $state(false);
  let rename = $state<{ id: number; value: string } | null>(null);
  let menu = $state<Menu | null>(null);
  let menuElement = $state<HTMLDivElement>();
  let menuTrigger: HTMLElement | undefined;
  let viewport = $state<HTMLDivElement>();
  let trackTitle = $state<HTMLDivElement>();
  let ruler = $state<HTMLDivElement>();
  let rulerDrag: { gesture: RulerDrag; target: HTMLButtonElement; x:number; label?:number } | null = null;
  let loopPreview = $state<LoopRange | null>(null);
  let rulerCursor = $state('pointer');
  let scrollFrame = 0;
  let scrollLeft = $state(0);
  const tempoKey = $derived(JSON.stringify([timeline.microsPerQuarter ?? timeline.bpmTenths, timeline.timingPoints]));
  const maxBars = $derived(barNumber(timelineLimit - 1, timeline));
  const sectionEnd = $derived(sections.reduce((last, section) => Math.max(last, section.startBar + section.bars - 1), 0));
  const sectionPositions = $derived.by(() => {
    const ends: number[] = [];
    return [...sections].sort((a, b) => a.startBar - b.startBar).map(section => {
      const free = ends.findIndex(end => end <= section.startBar);
      const lane = free < 0 ? ends.length : free;
      ends[lane] = section.startBar + section.bars;
      return { section, lane };
    });
  });
  const master = $derived({
    id: 0, effects: project.masterEffects, mix: { db: project.masterDb, pan: 0, muted: false, solo: false },
    automation: project.masterAutomation, mixAutomation: project.masterMixAutomation,
    detachedAutomation: project.masterDetachedAutomation, sends: [],
  });
  const automationEnd = $derived([...tracks, master].reduce((latest, track) => [...track.automation, ...track.mixAutomation]
    .reduce((end, lane) => Math.max(end, lane.points.at(-1)?.tick ?? 0), latest), 0));
  const lastContentTick = $derived(Math.min(timelineLimit, Math.max(
    end, sectionEnd ? barStart(sectionEnd + 1, timeline) : 0, automationEnd, loopRange?.end ?? 0,
    project.layout.markers.reduce((v,m) => Math.max(v, m.end ?? m.start), 0))));
  const fitEnd = $derived(Math.min(timelineLimit, barStart(Math.max(8, barNumber(Math.max(0,lastContentTick - 1),timeline)) + 1, timeline)));
  const fitWidth = $derived(Math.min(500, Math.max(120, viewportTicksWidth - 4) * timeline.barTicks / fitEnd));
  const barWidth = $derived(camera.fit ? fitWidth : camera.width);
  const zoom = $derived(barWidth / timeline.barTicks);
  const minimumBars = $derived(Math.max(8, barNumber(Math.max(0, viewportTicksWidth / zoom - 1), timeline)));
  const bars = $derived(Math.min(maxBars, Math.max(minimumBars, sectionEnd,
    barNumber(Math.max(project.layout.markers.reduce((v,m)=>Math.max(v,m.end??m.start),0), end - 1, automationEnd, tick - 1, (loopRange?.end ?? 0) - 1, (drag?.start ?? 0) + (drag?.length ?? 0) - 1), timeline) + 4)));
  const ticks = $derived(camera.fit && !drag ? fitEnd : Math.min(timelineLimit, barStart(bars + 1, timeline)));
  // 留出 WebView2 的布局宽度余量，只生成可见的标尺按钮。
  const tickWidth = $derived(Math.min(zoom, 16_777_216 / ticks));
  const labels = $derived.by(() => {
    const first = Math.max(1, barNumber(scrollLeft / tickWidth, timeline) - 1);
    const last = Math.min(bars, barNumber((scrollLeft + viewportTicksWidth) / tickWidth, timeline) + 1);
    const step = rulerStep(barWidth);
    const labels = [];
    for (let bar = 1 + Math.floor((first - 1) / step) * step; bar <= last;) {
      const start = barStart(bar, timeline);
      if (start >= ticks) break;
      const minBar = barNumber(start + 23 / tickWidth, timeline);
      const stride = Math.max(step, Math.ceil((minBar - bar) / step) * step);
      const next = Math.min(bars + 1, bar + stride);
      labels.push({ bar, start, end: Math.min(ticks, barStart(next, timeline)) });
      bar = next;
    }
    return labels;
  });
  const keyboardBar = $derived(labels.find(l=>l.start >= scrollLeft / tickWidth)?.bar ?? labels[0]?.bar);
  function moveRuler(event: KeyboardEvent) {
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    const delta = event.key === 'ArrowRight' ? 1 : event.key === 'ArrowLeft' ? -1 : 0;
    if (!delta) return;
    event.preventDefault();
    event.stopPropagation();
    const target = clamp(barNumber(tick,timeline) + delta, 1, barNumber(ticks - 1,timeline));
    const start = barStart(target,timeline);
    if (viewport && (start*tickWidth < scrollLeft || start*tickWidth > scrollLeft + viewportTicksWidth - 20)) {
      scrollToTickOffset(Math.max(0, start*tickWidth - viewportTicksWidth / 2));
    }
    seek(start);
  }
  const gridSpans = $derived.by(() => {
    const segments = meterSegments(timeline);
    return segments.flatMap((segment, index) => {
      const count = Math.min(bars + 1, segments[index + 1]?.firstBar ?? Infinity) - segment.firstBar;
      if (count <= 0) return [];
      const full = Math.min(count, Math.floor((segment.end - segment.start) / segment.bar));
      const spans = full ? [{ count: full, left: segment.start * tickWidth, width: segment.bar * tickWidth }] : [];
      if (full < count) spans.push({ count: 1, left: (segment.start + full * segment.bar) * tickWidth,
        width: (segment.end - segment.start - full * segment.bar) * tickWidth });
      return spans;
    });
  });
  const laneGrid = $derived(gridSpans.map(({count, left, width}) =>
    `repeating-linear-gradient(90deg, transparent 0 calc(${width}px - 1px), var(--line-soft) calc(${width}px - 1px) ${width}px) ${left}px top / ${count * width}px 100% no-repeat`).join(', '));
  const changesByBar = $derived.by(() => {
    const changes = new Map<number, string[]>();
    for (const point of timeline.timingPoints) {
      const list = changes.get(point.startBar) ?? [];
      list.push(`${beatPosition(point.tick, timeline)} · ${point.bpmTenths / 10} BPM · ${point.timeSigNum}/${point.timeSigDen}`);
      changes.set(point.startBar, list);
    }
    return changes;
  });
  const shownLoop = $derived(loopPreview ?? loopRange);
  const selectedMidi = $derived(tracks.some(track => track.id === trackId && track.kind === 'midi'));
  const hidden = $derived(new Set(project.layout.folders.filter(f=>f.collapsed).flatMap(f=>f.tracks)));
  const folderByTrack = $derived.by(() => {
    const map = new Map<number, { id: number; name: string; colorIndex: number }>();
    project.layout.folders.forEach((folder, idx) => {
      for (const id of folder.tracks) map.set(id, { id: folder.id, name: folder.name, colorIndex: idx % 6 });
    });
    return map;
  });
  let trackDensity = $state<'map' | 'compact' | 'normal' | 'tall' | null>(null);
  let viewportHeight = $state(0);
  const overview = $derived(trackDensity === 'map' || (!trackDensity && task === 'arrange' && camera.fit && tracks.length >= 8));
  const visibleTracks = $derived(tracks.filter(t=>!hidden.has(t.id)));
  const trackRowHeight = $derived(overview
    ? Math.max(18, Math.min(30, Math.floor((viewportHeight - (sections.length ? 58 : 27)) / Math.max(1, visibleTracks.length))))
    : trackDensity === 'compact' ? 48 : trackDensity === 'tall' ? 84 : 62);
  const mixById = $derived(new Map(mixTracks.map(t => [t.id, t.mix])));
  // 密集轨道分帧进入视口，选中轨和正在操作的轨道始终同步挂载。
  const overscan = 360;
  const pendingLanes = new Map<number, number>();
  const pendingPaths = new Map<SVGPathElement, Clip['notes']>();
  let paintFrame = 0;
  function schedulePaint() {
    if (pendingLanes.size || pendingPaths.size) {
      if (!paintFrame) paintFrame = requestAnimationFrame(paintVisible);
    } else if (paintFrame) {
      cancelAnimationFrame(paintFrame);
      paintFrame = 0;
    }
  }
  function paintVisible() {
    paintFrame = 0;
    let buttons = 0;
    for (const [lane, count] of pendingLanes) {
      if (buttons && buttons + count > 512) break;
      pendingLanes.delete(lane);
      nearby.add(lane);
      buttons += count;
    }
    const deadline = performance.now() + 4;
    for (const [node, notes] of pendingPaths) {
      pendingPaths.delete(node);
      node.setAttribute('d', notePath(notes));
      if (performance.now() >= deadline) break;
    }
    schedulePaint();
  }
  function thumbnail(node: SVGPathElement, notes: Clip['notes']) {
    function update(next: Clip['notes']) {
      const dense = next.length >= 1024;
      // 方形端点保留不足一像素的短音，密集总览避免逐个端点做抗锯齿。
      node.style.strokeLinecap = dense ? 'square' : '';
      node.style.shapeRendering = dense ? 'crispEdges' : '';
      if (!dense || node.hasAttribute('d')) {
        pendingPaths.delete(node);
        node.setAttribute('d', notePath(next));
      } else {
        pendingPaths.set(node, next);
        schedulePaint();
      }
    }
    update(notes);
    return { update, destroy() {
      pendingPaths.delete(node);
      schedulePaint();
    } };
  }
  // 保留各行的网格位置和拖放目标。只在视口附近挂载密集控件、波形和乐谱缩略图。
  const nearby = new SvelteSet<number>();
  let observer: IntersectionObserver | undefined;
  function observeLane(node:HTMLElement,id:number) {
    const root=node.closest('.timeline-scroll');
    if (observer && observer.root!==root) {
      observer.disconnect();
      observer=undefined;
      nearby.clear();
      pendingLanes.clear();
      schedulePaint();
    }
    observer ??= new IntersectionObserver(entries=>{
      // 跳转时先挂载可见行，再处理上下方的预取行。
      const outside = ({boundingClientRect: rect, rootBounds: box}: IntersectionObserverEntry) =>
        box && (rect.bottom <= box.top + overscan || rect.top >= box.bottom - overscan) ? 1 : 0;
      for (const {target, isIntersecting} of entries.sort((a, b) => outside(a) - outside(b))) {
        if (!target.isConnected) continue;
        const {track, clips} = (target as HTMLElement).dataset;
        const key = Number(track);
        if (!isIntersecting) {
          pendingLanes.delete(key);
          if (!target.matches(':focus-within') && !target.previousElementSibling?.matches(':focus-within')) nearby.delete(key);
        } else if (Number(clips) > 64 && !target.querySelector('.lane-target')) {
          pendingLanes.set(key, Number(clips));
        } else nearby.add(key);
      }
      schedulePaint();
    },{root, rootMargin:`${overscan}px 0px`});
    observer.observe(node);
    return {destroy(){observer?.unobserve(node); nearby.delete(id); pendingLanes.delete(id); schedulePaint();}};
  }
  const templateAvailable = $derived(!tracks.length && !sections.length);
  const selectedAudio = $derived(tracks.some(track => track.id === trackId && track.kind === 'audio'));
  const selectedClip = $derived(tracks.find(track => track.id === trackId)?.clips.find(clip => clip.id === clipId));
  const splitTick = $derived(Math.round(tick));
  const canSplit = $derived(selectedClip?.audio && splitTick > selectedClip.start && splitTick < selectedClip.start + selectedClip.length);
  const canAdd = $derived(selectedMidi && Number.isInteger(firstBar) && Number.isInteger(lengthBars)
    && firstBar > 0 && lengthBars > 0 && barStart(firstBar + lengthBars, timeline) <= timelineLimit);

  // 每个 tick 保持相同像素宽度，变点后的小节按拍号改变宽度。
  $effect(() => {
    const element = viewport;
    const title = trackTitle;
    if (!element || !title) return;
    let restore = true;
    let width = 0, header = 0;
    const size = new ResizeObserver(entries => {
      for (const entry of entries) {
        if (entry.target === title) header = entry.borderBoxSize[0].inlineSize;
        else {
          width = Math.round(entry.contentRect.width);
          viewportHeight = Math.round(entry.contentRect.height);
        }
      }
      viewportTicksWidth = Math.max(0, width - header);
      if (!restore) return;
      restore = false;
      if (!camera.left && !camera.top) return;
      // 等时间线按本次布局得到的宽度展开再恢复上次位置。
      void rendered().then(() => {
        if (element !== viewport) return;
        if (!playing || !display.follow || display.paused) scrollToTickOffset(camera.left);
        element.scrollTop = camera.top;
      });
    });
    size.observe(element);
    size.observe(title, { box: 'border-box' });
    element.addEventListener('wheel', wheel, { passive: false });
    return () => {
      size.disconnect();
      element.removeEventListener('wheel', wheel);
      cancelDrag();
      cancelRuler();
    };
  });

  $effect(() => {
    void display.ratio;
    untrack(() => { cancelDrag(); cancelRuler(); poolClip = undefined; });
  });

  let expectedLeft = 0;
  function scrollToTickOffset(left: number) {
    if (!viewport) return;
    viewport.scrollLeft = left;
    expectedLeft = viewport.scrollLeft;
  }
  function rememberScroll(event: Event) {
    const node = event.currentTarget as HTMLElement;
    const left = node.scrollLeft;
    if (playing && display.follow && !camera.fit && !drag && left !== scrollLeft && Math.abs(left - expectedLeft) > 1) {
      display.paused = true;
    }
    if (left !== scrollLeft) expectedLeft = left;
    camera.left = scrollLeft = left;
    camera.top = node.scrollTop;
  }

  $effect(() => {
    if (!viewport || !playing || !display.follow || display.paused || camera.fit || drag || rulerDrag || poolClip || automationEditor?.editing() || !viewportTicksWidth) return;
    const left = viewport.scrollLeft;
    const next = followOffset(left, viewportTicksWidth, tick * tickWidth, ticks * tickWidth);
    if (Math.abs(next - left) > 1) {
      scrollToTickOffset(next);
    }
  });

  function headWidth(): number {
    return viewport?.querySelector('.track-title')?.getBoundingClientRect().width ?? 152;
  }

  function zoomAround(factor: number, anchorOffset?: number) {
    if (automationEditor?.editing() || poolClip || rulerDrag || drag) return;
    const scroll = viewport;
    const next = clamp(barWidth * factor, Math.min(fitWidth, 24), 500);
    if (next === barWidth) return;
    if (!scroll) {
      camera.fit = false;
      camera.width = next;
      return;
    }
    const visibleWidth = Math.max(1, viewportTicksWidth || scroll.clientWidth - headWidth());
    const offset = anchorOffset !== undefined ? clamp(anchorOffset, 0, visibleWidth) : visibleWidth / 2;
    const anchor = (scroll.scrollLeft + offset) / tickWidth;
    camera.fit = false;
    camera.width = next;
    void rendered().then(() => {
      scrollToTickOffset(Math.max(0, anchor * tickWidth - offset));
    });
  }

  export function fitTimeline() {
    if (automationEditor?.editing() || poolClip || rulerDrag || drag) return;
    camera.fit = true;
    camera.left = 0;
    scrollToTickOffset(0);
  }

  function wheel(event: WheelEvent) {
    if (!viewport || rulerDrag) return;
    if (automationEditor?.editing()) { event.preventDefault(); return; }
    const scroll = viewport;
    const multiplier = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? scroll.clientWidth : 1;
    const step = (event.deltaX || event.deltaY) * multiplier;
    if ((event.ctrlKey || event.metaKey) && !drag) {
      event.preventDefault();
      const offset = clamp(event.clientX - scroll.getBoundingClientRect().left - headWidth(), 0, scroll.clientWidth);
      zoomAround(Math.exp(-step / 350), offset);
      return;
    }
    if (event.shiftKey || (drag && step !== 0)) {
      event.preventDefault();
      scroll.scrollLeft += step;
      if (drag) updateDrag(drag, drag.x, drag.y, event.altKey);
    }
  }

  async function toggleAutomation(track: number) {
    automationTrack = automationTrack === track ? undefined : track;
    if (automationTrack === undefined) return;
    await rendered();
    const heading = viewport?.querySelector('.automation-heading');
    if (!viewport || !heading) return;
    const bottom = heading.getBoundingClientRect().bottom - viewport.getBoundingClientRect().top;
    if (bottom > viewport.clientHeight) viewport.scrollTop += bottom - viewport.clientHeight;
  }

  export function canSplitHere() { return !busy && !!canSplit; }
  export function splitHere() {
    if (selectedClip && canSplitHere()) void onAct({ kind:'split_audio_clip',clip:selectedClip.id,at:splitTick });
  }

  function selectedTrack(track: Track) {
    onSelect(track.id, track.clips.some(clip => clip.id === clipId) ? clipId : null);
  }

  function trackName(track: Track, index: number): string {
    return track.name || (track.kind === 'bus' ? 'Bus ' : track.kind === 'audio' ? '音频轨 ' : 'MIDI 轨 ') + (index + 1);
  }

  function rgb(color: number): string {
    return '#' + color.toString(16).padStart(6, '0');
  }

  function effectiveSnap(alt: boolean): 1 | GridUnit {
    return alt || snap === 'off' ? 1 : snap;
  }

  function createClip(track: number, start: number, length: number) {
    if (length > 0) onAct({ kind: 'add_clip', track, start, length });
  }

  function addAt(event: MouseEvent, track: Track) {
    if (busy || track.kind !== 'midi') return;
    const lane = event.currentTarget as HTMLElement;
    const offset = event.clientX - lane.getBoundingClientRect().left;
    const clicked = clamp(offset / tickWidth, 0, timelineLimit - 1);
    const step = effectiveSnap(event.altKey);
    const start = step === 1 ? Math.floor(clicked) : gridTick(Math.floor(gridPosition(clicked, step, timeline)), step, timeline);
    const length = Math.min(gridTick(gridPosition(start, 'bar', timeline) + 4, 'bar', timeline), timelineLimit) - start;
    onSelect(track.id, null);
    createClip(track.id, start, length);
  }

  function seek(tick: number) {
    onAct({ kind: 'seek', tick });
  }

  function rulerTick(event: PointerEvent): number {
    const rect = ruler!.getBoundingClientRect();
    return (event.clientX - rect.left) / tickWidth;
  }

  function rulerDown(event: PointerEvent, label: number) {
    if (event.button !== 0 || rulerDrag || drag || !ruler) return;
    const origin = rulerTick(event);
    const bounds = { start: 0, end: Math.min(ticks, timelineLimit) };
    const handle = onLoopRange && !busy ? loopHandle(loopRange, origin, 1 / tickWidth, bounds) : null;
    const mode = onLoopRange && !busy && event.shiftKey ? 'range' : handle ?? 'seek';
    const target = event.currentTarget as HTMLButtonElement;
    const gesture = new RulerDrag(event.pointerId, mode, origin, loopRange, bounds);
    const onNumber = (event.target as Element).closest('.bar-number');
    rulerDrag = { gesture, target, x:event.clientX, label: onNumber && mode === 'seek' ? label : undefined };
    target.setPointerCapture(event.pointerId);
    rulerCursor = mode === 'left' || mode === 'right' ? 'ew-resize' : mode === 'range' ? 'crosshair' : 'pointer';
    loopPreview = gesture.update(rulerDrag.label ?? origin, event.timeStamp, seek);
  }

  function rulerMove(event: PointerEvent) {
    if (!ruler) return;
    const position = rulerTick(event);
    if (rulerDrag) {
      if (rulerDrag.gesture.pointerId === event.pointerId) loopPreview = rulerDrag.gesture.update(position, event.timeStamp, seek);
    } else {
      const handle = onLoopRange && !busy && loopHandle(loopRange, position, 1 / tickWidth, { start: 0, end: Math.min(ticks, timelineLimit) });
      rulerCursor = onLoopRange && !busy && event.shiftKey ? 'crosshair' : handle ? 'ew-resize' : 'pointer';
    }
  }

  function rulerUp(event: PointerEvent) {
    if (!ruler || rulerDrag?.gesture.pointerId !== event.pointerId) return;
    if (display.ratio !== window.devicePixelRatio) { cancelRuler(); return; }
    const at = Math.abs(event.clientX - rulerDrag.x) <= 2 ? rulerDrag.label : undefined;
    const range = rulerDrag.gesture.update(at ?? rulerTick(event), event.timeStamp, seek, true);
    cancelRuler();
    if (range) onLoopRange?.(range.start, range.end);
  }

  function cancelRuler(event?: PointerEvent) {
    if (!rulerDrag || (event && rulerDrag.gesture.pointerId !== event.pointerId)) return;
    const { target, gesture: { pointerId } } = rulerDrag;
    rulerDrag = null;
    loopPreview = null;
    rulerCursor = 'pointer';
    if (target.hasPointerCapture(pointerId)) target.releasePointerCapture(pointerId);
  }

  function fadeLimit(audio: NonNullable<Clip['audio']>, edge: FadeEdge) {
    const durationNs = Number(BigInt(audio.frames) * 1_000_000_000n / BigInt(audio.sampleRate));
    const opposite = edge === 'in' ? audio.fadeOutMs : audio.fadeInMs;
    return Math.max(0, durationNs - Math.round(opposite * 1_000_000)) / 1_000_000;
  }

  function saveFade(clip: Clip, edge: FadeEdge, value: number) {
    if (!clip.audio) return;
    onAct({ kind: 'set_audio_clip_fades', clip: clip.id,
      fade_in_ms: edge === 'in' ? value : clip.audio.fadeInMs,
      fade_out_ms: edge === 'out' ? value : clip.audio.fadeOutMs });
  }

  function fadeGeometry(audio: NonNullable<Clip['audio']>, origin: number, startTick: number, length: number, preview?: Drag['fade']) {
    const sourceStart = millisecondsAt(Math.max(0, origin + audio.startShiftTicks), timeline);
    const sourceEnd = sourceStart + audio.frames * 1000 / audio.sampleRate;
    const start = Math.max(sourceStart, millisecondsAt(startTick, timeline));
    const end = Math.min(sourceEnd, millisecondsAt(startTick + length, timeline));
    const fadeIn = preview?.edge === 'in' ? preview.value : audio.fadeInMs;
    const fadeOut = preview?.edge === 'out' ? preview.value : audio.fadeOutMs;
    const scale = Math.min(1, Math.max(0, end - start) / (fadeIn + fadeOut || 1));
    const percent = (ms: number) => clamp((tickAtMilliseconds(ms, timeline) - startTick) / length * 100, 0, 100);
    return { start: percent(start), end: percent(end), in: percent(start + fadeIn * scale), out: percent(end - fadeOut * scale) };
  }

  function fadeKey(event: KeyboardEvent, clip: Clip, edge: FadeEdge) {
    if (!clip.audio || event.ctrlKey || event.metaKey || event.altKey) return;
    const direction = event.key === 'ArrowRight' || event.key === 'ArrowUp' ? 1
      : event.key === 'ArrowLeft' || event.key === 'ArrowDown' ? -1 : 0;
    if (!direction && event.key !== 'Home' && event.key !== 'End' && event.key !== ' ') return;
    event.preventDefault();
    event.stopPropagation();
    if (busy || drag || event.key === ' ') return;
    const origin = edge === 'in' ? clip.audio.fadeInMs : clip.audio.fadeOutMs;
    const max = fadeLimit(clip.audio, edge);
    const value = event.key === 'Home' ? 0 : event.key === 'End' ? max
      : clamp(Math.round((origin + direction * (event.shiftKey ? 100 : 10)) * 1_000_000) / 1_000_000, 0, max);
    if (value !== origin) saveFade(clip, edge, value);
  }

  function startDrag(event: PointerEvent, track: Track, clip: Clip, edge?: FadeEdge) {
    if (event.button !== 0 || busy || drag) return;
    menu = null;
    if (!edge && (event.ctrlKey || event.metaKey)) {
      picked=picked.includes(clip.id) ? picked.filter(id=>id!==clip.id) : [...picked,clip.id];
      return;
    }
    const target = event.currentTarget as HTMLElement;
    const kind = edge ? 'move' : clipEdge(event, target, clip.audio !== undefined);
    onSelect(track.id, clip.id);
    target.setPointerCapture(event.pointerId);
    drag = {
      clip, pointer: event.pointerId, source: track.id, target: track.id,
      capture: target,
      originX: event.clientX, scrollX: viewport?.scrollLeft ?? 0, x: event.clientX, y: event.clientY, alt: event.altKey,
      kind, start: clip.start, length: clip.length, snap: new DragSnap(effectiveSnap(event.altKey)),
    };
    if (edge && clip.audio) {
      const origin = edge === 'in' ? clip.audio.fadeInMs : clip.audio.fadeOutMs;
      drag.fade = { edge, origin, value: origin, max: fadeLimit(clip.audio, edge) };
    }
  }

  function clipEdge(event: PointerEvent, target: HTMLElement, audio: boolean): Drag['kind'] {
    const rect = target.getBoundingClientRect();
    const edge = rect.width >= 12 ? Math.min(8, rect.width / 4) : 2;
    if (rect.right - event.clientX <= edge) return audio && event.clientY >= rect.top + rect.height / 2 ? 'loop' : 'resize';
    return audio && event.clientX - rect.left <= edge ? 'trim-start' : 'move';
  }

  function updateDrag(motion: Drag, x: number, y: number, alt: boolean) {
    motion.x = x;
    motion.y = y;
    motion.alt = alt;
    const raw = (x - motion.originX + (viewport?.scrollLeft ?? 0) - motion.scrollX) / tickWidth;
    if (motion.fade) {
      const sign = motion.fade.edge === 'in' ? 1 : -1;
      const clip = motion.clip;
      const from = millisecondsAt(Math.max(0, clip.start + clip.audio!.startShiftTicks), timeline);
      const edgeMs = motion.fade.edge === 'in' ? from + motion.fade.origin : from + clip.audio!.frames * 1000 / clip.audio!.sampleRate - motion.fade.origin;
      const change = sign * (millisecondsAt(tickAtMilliseconds(edgeMs, timeline) + raw, timeline) - edgeMs);
      motion.fade.value = clamp(Math.round((motion.fade.origin + change) * 1_000_000) / 1_000_000, 0, motion.fade.max);
      return;
    }
    const step = effectiveSnap(alt);
    const edge = motion.clip.start + (motion.kind === 'resize' || motion.kind === 'loop' ? motion.clip.length : 0);
    const delta = motion.snap.update(raw, step, step === 1 ? undefined : (base, distance) => {
      const origin = edge + base;
      const position = gridPosition(origin, step, timeline);
      const change = gridPosition(origin + distance, step, timeline) - position;
      return gridTick(position + roundDelta(change), step, timeline) - origin;
    });
    if (motion.kind === 'trim-start') {
      const removed = clamp(delta, 0, motion.clip.length - 1);
      motion.start = motion.clip.start + removed;
      motion.length = motion.clip.length - removed;
      return;
    }
    if (motion.kind === 'resize' || motion.kind === 'loop') {
      motion.length = clamp(motion.clip.length + delta, 1, motion.clip.audio && motion.kind !== 'loop' ? motion.clip.length : timelineLimit - motion.clip.start);
      return;
    }
    motion.start = clamp(motion.clip.start + delta, 0, lastClipStart(motion.clip));
    if (motion.clip.audio) {
      if (motion.clip.audio.stretchBeats != null || motion.clip.audio.loopEnd != null) return;
      const { sampleRate, frames, startShiftTicks } = motion.clip.audio;
      const from = millisecondsAt(Math.max(0, motion.start + startShiftTicks), timeline);
      motion.length = Math.max(1, Math.ceil(tickAtMilliseconds(from + frames * 1000 / sampleRate, timeline) - 1e-7) - motion.start);
      return;
    }
    for (const lane of viewport?.querySelectorAll<HTMLElement>('.lane') ?? []) {
      const box = lane.getBoundingClientRect();
      if (y >= box.top && y < box.bottom) {
        motion.target = lane.hasAttribute('data-midi') ? Number(lane.dataset.track) : motion.source;
        break;
      }
    }
  }

  function edgeScrollDelta(x: number, y: number): { dx: number; dy: number } {
    if (!viewport) return { dx: 0, dy: 0 };
    const rect = viewport.getBoundingClientRect();
    const left = rect.left + headWidth();
    const dx = x < left + 24 ? -10 : x > rect.right - 24 ? 10 : 0;
    const dy = y < rect.top + 30 ? -5 : y > rect.bottom - 22 ? 5 : 0;
    return { dx, dy };
  }

  function scrollEdge() {
    scrollFrame = 0;
    if (!viewport || !drag) return;
    const { dx, dy } = edgeScrollDelta(drag.x, drag.y);
    if (!dx && !dy) return;
    viewport.scrollLeft += dx;
    viewport.scrollTop += dy;
    updateDrag(drag, drag.x, drag.y, drag.alt);
    scrollFrame = window.requestAnimationFrame(scrollEdge);
  }

  function moveDrag(event: PointerEvent) {
    const target = event.currentTarget as HTMLElement;
    if (!target.classList.contains('fade-handle')) {
      const kind = drag?.kind ?? clipEdge(event, target, target.hasAttribute('data-audio'));
      target.style.cursor = kind !== 'move' ? 'ew-resize' : drag ? 'grabbing' : '';
    }
    if (!drag || drag.pointer !== event.pointerId) return;
    updateDrag(drag, event.clientX, event.clientY, event.altKey);
    const { dx, dy } = edgeScrollDelta(drag.x, drag.y);
    if (dx || dy) {
      if (!scrollFrame) scrollFrame = requestAnimationFrame(scrollEdge);
    } else if (scrollFrame) {
      cancelAnimationFrame(scrollFrame);
      scrollFrame = 0;
    }
  }

  function formatDuration(startTick: number, lengthTicks: number): string {
    const { bar, beat } = meterAt(startTick, timeline);
    if (lengthTicks >= bar && lengthTicks % bar === 0) return `${lengthTicks / bar} 小节`;
    const beats = lengthTicks / beat;
    const rounded = Math.round(beats * 10) / 10;
    return `${Number.isInteger(rounded) ? rounded : rounded.toFixed(1)} 拍`;
  }

  const dragGuideTick = $derived.by(() => {
    if (!drag || drag.fade) return null;
    return drag.kind === 'resize' || drag.kind === 'loop' ? drag.start + drag.length : drag.start;
  });

  const destination = $derived(drag && tracks.find(track => track.id === drag?.target));
  const collision = $derived(!!(drag && destination && overlaps(destination, drag.clip, drag.start, drag.length)));
  const dragHud = $derived.by(() => {
    if (!drag) return null;
    if (drag.fade) {
      const label = drag.fade.edge === 'in' ? '淡入' : '淡出';
      return {
        x: drag.x,
        y: drag.y,
        text: `${label} ${Math.round(drag.fade.value)} ms`,
      };
    }
    const pos = beatPosition(drag.start, timeline);
    const dur = formatDuration(drag.start, drag.length);
    const text = drag.kind === 'move'
      ? `${pos} · ${dur}`
      : `${pos}–${beatPosition(drag.start + drag.length, timeline)} · ${dur}`;
    const name = destination ? trackName(destination, tracks.indexOf(destination)) : '';
    return { x: drag.x, y: drag.y, name, text };
  });

  function triggerQuickAction(action: QuickAction, template?: StudioTemplate) {
    if (onQuickAction) {
      onQuickAction(action, template);
      return;
    }
    if (action === 'add_midi') void onAct({ kind: 'add_track' });
    else if (action === 'add_audio') void onAct({ kind: 'add_audio_track' });
    else if (action === 'open_media_pool') mediaPoolOpen = true;
    else if (action === 'import_midi') onImport('midi', Math.round(tick));
    else if (action === 'import_audio') onImport('audio', Math.round(tick));
    else if (action === 'apply_template' && template) void onAct({ kind: 'apply_template', template });
  }

  function finishDrag(event: PointerEvent) {
    if (!drag || drag.pointer !== event.pointerId) return;
    if (display.ratio !== window.devicePixelRatio) { cancelDrag(); return; }
    const active = drag;
    updateDrag(active, event.clientX, event.clientY, event.altKey);
    cancelDrag();
    if (active.fade) {
      if (active.fade.value !== active.fade.origin) saveFade(active.clip, active.fade.edge, active.fade.value);
    } else if (active.kind === 'loop' && active.length !== active.clip.length) {
      onAct({ kind: 'set_audio_clip_loop', clip: active.clip.id, end: active.start + active.length });
    } else if (active.clip.audio && active.kind !== 'move' && active.length !== active.clip.length) {
      onAct({ kind: 'trim_audio_clip', clip: active.clip.id, start: active.start, end: active.start + active.length });
    } else if (active.kind === 'resize' && active.length !== active.clip.length) {
      onAct({ kind: 'resize_clip', clip: active.clip.id, length: active.length });
    } else if (active.kind === 'move' && active.target !== active.source) {
      onAct({ kind: 'move_clip_to_track', clip: active.clip.id, track: active.target, start: active.start });
    } else if (active.kind === 'move' && !active.clip.audio && active.start === active.clip.start && Math.abs(event.clientX - active.originX) < 3 && ruler) {
      onPhrase(active.clip.id, rulerTick(event));
    } else if (active.kind === 'move' && active.start !== active.clip.start) {
      onAct({ kind: 'move_clip', clip: active.clip.id, start: active.start });
    }
  }

  function cancelDrag() {
    const active = drag;
    drag = null;
    if (scrollFrame) cancelAnimationFrame(scrollFrame);
    scrollFrame = 0;
    if (active?.capture.hasPointerCapture(active.pointer)) active.capture.releasePointerCapture(active.pointer);
  }



  // 只需标出发生重叠的片段，按起点扫描时保留结束最晚的一段即可。
  function conflicts(clips: Clip[]) {
    const result = new Set<number>();
    let longest: Clip | undefined;
    for (const clip of [...clips].sort((a,b)=>a.start-b.start)) {
      if (longest && clip.start < longest.start + longest.length) {
        result.add(longest.id);
        result.add(clip.id);
      }
      if (!longest || clip.start+clip.length > longest.start+longest.length) longest=clip;
    }
    return result;
  }

  function overlaps(track: Track, clip: Clip, start: number, length: number) {
    return track.clips.some(other => other.id !== clip.id && start < other.start + other.length && start + length > other.start);
  }

  function adjustMix(track: Track, mix: Partial<Mix>) {
    onAct({ kind: 'mix', track: track.id, mix: { ...track.mix, ...mix } });
  }

  function clearVolumePreview(trackId: number) {
    if (!(trackId in volumePreview)) return;
    const { [trackId]: _, ...rest } = volumePreview;
    volumePreview = rest;
  }

  function previewVolume(track: Track, slider: HTMLInputElement) {
    const value = slider.valueAsNumber;
    volumePreview = { ...volumePreview, [track.id]: value };
    onMixPreview(track.id, { ...track.mix, db: value });
  }

  function commitVolume(track: Track, slider: HTMLInputElement) {
    const value = slider.valueAsNumber;
    clearVolumePreview(track.id);
    if (value !== track.mix.db) adjustMix(track, { db: value });
  }

  function cancelVolumePreview(track: Track) {
    if (!(track.id in volumePreview)) return;
    clearVolumePreview(track.id);
    onMixPreview(track.id, track.mix);
  }

  function resetVolume(track: Track) {
    if (busy) return;
    clearVolumePreview(track.id);
    if (track.mix.db !== 0) {
      onMixPreview(track.id, { ...track.mix, db: 0 });
      adjustMix(track, { db: 0 });
    }
  }

  function updateTrack(track: Track, name: string, color: number) {
    onAct({ kind: 'set_track', track: track.id, name, color, role: track.role });
  }

  function startRename(track: Track, index: number) {
    menu = null;
    rename = { id: track.id, value: trackName(track, index) };
    void rendered().then(() => viewport?.querySelector<HTMLInputElement>('.track-rename input')?.select());
  }

  function finishRename(track: Track) {
    if (!rename || rename.id !== track.id) return;
    const name = rename.value.trim();
    rename = null;
    if (name !== track.name) updateTrack(track, name, track.color);
  }

  function openMenu(event: MouseEvent | KeyboardEvent, track: Track, clip?: Clip) {
    if (busy) return;
    event.preventDefault();
    event.stopPropagation();
    if (clip) onSelect(track.id, clip.id);
    else selectedTrack(track);
    const trigger = event.currentTarget as HTMLElement;
    const keyboard = event instanceof KeyboardEvent;
    const anchor = keyboard ? trigger.getBoundingClientRect() : event;
    menu = { x: clamp(anchor.x, 0, window.innerWidth - 178), y: clamp(anchor.y, 0, window.innerHeight - 125), track, clip };
    menuTrigger = trigger;
    if (keyboard) void rendered().then(() => menuElement?.querySelector<HTMLButtonElement>('button:enabled')?.focus());
  }

  function clipCommand(kind: 'delete_clip' | 'duplicate_clip', clip: Clip, shared = false) {
    menu = null;
    onAct(kind === 'duplicate_clip' && shared ? { kind, clip: clip.id, shared } : { kind, clip: clip.id });
  }

  function lastClipStart(clip: Clip): number {
    if (!clip.audio || clip.audio.stretchBeats != null || clip.audio.loopEnd != null || !timeline.timingPoints.length) return timelineLimit - clip.length;
    const { sampleRate, frames, startShiftTicks } = clip.audio;
    const latestMs = millisecondsAt(timelineLimit, timeline) - frames * 1000 / sampleRate;
    return Math.max(0, Math.min(timelineLimit - 1, Math.floor(tickAtMilliseconds(latestMs, timeline) - startShiftTicks + 1e-7)));
  }

  function opensContextMenu(event: KeyboardEvent): boolean {
    return event.key === 'ContextMenu' || (event.shiftKey && event.key === 'F10');
  }

  function clipKey(event: KeyboardEvent, track: Track, clip: Clip) {
    if (busy) return;
    if (opensContextMenu(event)) { openMenu(event, track, clip); return; }
    if (event.key === 'Delete' || event.key === 'Backspace') {
      clipCommand('delete_clip', clip);
    } else if (!clip.audio && (event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'd') {
      clipCommand('duplicate_clip', clip);
    } else if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
      const direction = event.key === 'ArrowLeft' ? -1 : 1;
      if (clip.audio && event.ctrlKey && event.shiftKey) {
        event.preventDefault();
        event.stopPropagation();
        const end = clamp(clip.start + clip.length + direction * clip.audio.loopTicks, clip.start + 1, timelineLimit);
        if (end !== clip.start + clip.length) onAct({ kind: 'set_audio_clip_loop', clip: clip.id, end });
        return;
      }
      const step = effectiveSnap(event.altKey);
      const edge = clip.start + (event.shiftKey && (!clip.audio || direction < 0) ? clip.length : 0);
      const delta = step === 1 ? direction : gridTick(gridPosition(edge, step, timeline) + direction, step, timeline) - edge;
      const start = clamp(clip.start + delta, 0, lastClipStart(clip));
      if (event.shiftKey) {
        if (clip.audio) {
          const removed = clamp(Math.abs(delta), 1, clip.length);
          if (removed < clip.length) onAct({ kind: 'trim_audio_clip', clip: clip.id,
            start: clip.start + (delta > 0 ? removed : 0), end: clip.start + clip.length - (delta < 0 ? removed : 0) });
        } else {
          const length = clamp(clip.length + delta, 1, timelineLimit - clip.start);
          if (length !== clip.length) onAct({ kind: 'resize_clip', clip: clip.id, length });
        }
      } else if (start !== clip.start) {
        onAct({ kind: 'move_clip', clip: clip.id, start });
      }
    } else if (!clip.audio && (event.key === 'ArrowUp' || event.key === 'ArrowDown')) {
      const index = visibleTracks.findIndex(item => item.id === track.id);
      const target = visibleTracks[index + (event.key === 'ArrowUp' ? -1 : 1)];
      if (target) onAct({ kind: 'move_clip_to_track', clip: clip.id, track: target.id, start: clip.start });
    } else {
      return;
    }
    event.preventDefault();
    event.stopPropagation();
  }

  function globalKey(event: KeyboardEvent) {
    if (event.key === 'Escape' && rulerDrag) {
      cancelRuler();
      event.preventDefault();
      event.stopPropagation();
    }
    if (event.key === 'Escape' && (drag || menu || addClipOpen || addTrackOpen || mediaOpen || templateOpen)) {
      cancelDrag();
      if (menu) menuTrigger?.focus();
      menu = null;
      addClipOpen = addTrackOpen = mediaOpen = templateOpen = false;
      event.preventDefault();
    }
    if (event.key === 'Alt' && drag) {
      event.preventDefault();
      updateDrag(drag, drag.x, drag.y, event.altKey);
    }
  }
</script>

<svelte:window onkeydown={globalKey} onkeyup={globalKey}
  onblur={() => { cancelDrag(); cancelRuler(); menu = null; addClipOpen = addTrackOpen = mediaOpen = templateOpen = false; }}
  onpointerdown={event => {
    const target = event.target as Element | null;
    if (menu && !target?.closest('.arrangement-menu')) menu = null;
    if (addTrackOpen && !target?.closest('.add-track-anchor')) addTrackOpen = false;
    if (mediaOpen && !target?.closest('.media-anchor')) mediaOpen = false;
    if (templateOpen && !target?.closest('.template-anchor')) templateOpen = false;
    if (addClipOpen && !target?.closest('.add-clip-anchor')) addClipOpen = false;
  }} />

<section class="arrangement" class:overview aria-label="编排">
  <header class="arrangement-tools">
    <div class="seg-group task-picker" role="group" aria-label="制作布局">
      <button aria-pressed={task === 'arrange'} use:hint={{title:'编曲布局',detail:'总览全曲，单击片段在卷帘中查看附近乐句'}} onclick={() => { trackDensity=null; onTask('arrange'); }}>编曲</button>
      <button aria-pressed={task === 'perform'} use:hint={{title:'奏法布局',detail:'扩大卷帘，记住这套布局的分隔位置'}} onclick={() => { trackDensity=null; onTask('perform'); }}>奏法</button>
    </div>
    {#key project.path}<MediaPool {project} {assets} {trackId} {tick} {playing} {busy} {onAct} bind:dragging={poolClip} bind:open={mediaPoolOpen}/>
    <ArrangementTools {loopback} bind:picked {project} {tick} {trackId} {clipId} loop={loopRange} {busy} {onAct}/>{/key}
    <div class="add-clip-anchor add-track-anchor">
      <button type="button" class="tool-icon-btn accent-add" disabled={busy} aria-label="添加轨道" aria-expanded={addTrackOpen}
        use:hint={{ title: '添加轨道', detail: '新建 MIDI 乐器轨、音频录音轨或 Bus 总线' }}
        onclick={event => { anchorPopover(event, 210); addTrackOpen = !addTrackOpen; mediaOpen = templateOpen = addClipOpen = false; }}>
        <Icon name="plus" size={14} />
        <Icon name="chevron-down" size={10} />
      </button>
      {#if addTrackOpen}
        <div class="add-clip-popover track-menu" role="menu" aria-label="添加轨道类型"
          style:left={`${popoverPos.left}px`} style:top={`${popoverPos.top}px`}>
          <button type="button" role="menuitem" disabled={busy}
            use:hint={{ title: 'MIDI 轨道', detail: '使用内置采样音色或 VST3 软音源编写旋律、和弦与鼓组' }}
            onclick={() => { addTrackOpen = false; onAct({ kind: 'add_track' }); }}>
            <Icon name="midi" size={15} />
            <span class="menu-copy"><strong>MIDI 轨</strong><small>钢琴卷帘与软音源</small></span>
          </button>
          <button type="button" role="menuitem" disabled={busy}
            use:hint={{ title: '音频轨道', detail: '录制麦克风/乐器或导入 WAV 波形进行剪辑与混音' }}
            onclick={() => { addTrackOpen = false; onAct({ kind: 'add_audio_track' }); }}>
            <Icon name="audio" size={15} />
            <span class="menu-copy"><strong>音频轨</strong><small>录音与波形剪辑</small></span>
          </button>
          <button type="button" role="menuitem" disabled={busy}
            use:hint={{ title: 'Bus 总线', detail: '汇聚多条轨道做编组音量控制与公共效果器处理' }}
            onclick={() => { addTrackOpen = false; onAct({ kind: 'add_bus' }); }}>
            <Icon name="bus" size={15} />
            <span class="menu-copy"><strong>Bus 总线</strong><small>编组混音与公共效果</small></span>
          </button>
        </div>
      {/if}
    </div>
    <div class="add-clip-anchor media-anchor">
      <button type="button" class="tool-icon-btn" disabled={busy} aria-label="导入" aria-expanded={mediaOpen}
        use:hint={{ title: '导入素材', detail: '向当前播放头位置导入外部 MIDI 或 WAV 音频文件' }}
        onclick={event => { anchorPopover(event, 136); mediaOpen = !mediaOpen; addTrackOpen = templateOpen = addClipOpen = false; }}>
        <Icon name="import" size={14} />
      </button>
      {#if mediaOpen}
        <div class="add-clip-popover media-list" role="group" aria-label="导入素材"
          style:left={`${popoverPos.left}px`} style:top={`${popoverPos.top}px`}>
          <button type="button" disabled={busy || tick >= timelineLimit} onclick={() => { mediaOpen = false; onImport('midi', Math.round(tick)); }}>
            <Icon name="midi" size={13} /> 导入 MIDI
          </button>
          <button type="button" disabled={busy || tick >= timelineLimit} onclick={() => { mediaOpen = false; onImport('audio', Math.round(tick), selectedAudio ? trackId ?? undefined : undefined); }}>
            <Icon name="audio" size={13} /> 导入音频
          </button>
        </div>
      {/if}
    </div>
    <div class="add-clip-anchor template-anchor">
      <button type="button" class="tool-icon-btn" disabled={busy || !templateAvailable} aria-label="工程模板" aria-expanded={templateOpen}
        use:hint={{ title: '工程曲风模板', detail: templateAvailable ? '一键创建常见编曲套轨（原声四件套 / 合成器流行 / Lo-Fi）' : '曲风模板仅适用于空工程' }}
        onclick={event => { anchorPopover(event, 150); templateOpen = !templateOpen; addTrackOpen = mediaOpen = addClipOpen = false; }}>
        <Icon name="template" size={14} />
      </button>
      {#if templateOpen}
        <div class="add-clip-popover media-list" role="group" aria-label="工程模板"
          style:left={`${popoverPos.left}px`} style:top={`${popoverPos.top}px`}>
          {#each templates as [template, label] (template)}
            <button type="button" disabled={busy} onclick={() => { templateOpen = false; onAct({ kind: 'apply_template', template }); }}>{label}</button>
          {/each}
        </div>
      {/if}
    </div>
    <button type="button" class="tool-icon-btn" disabled={!canHum || tick >= timelineLimit} aria-label="哼唱转旋律"
      use:hint={{ title: '哼唱转旋律', detail: '录制单声部清唱并自动转录为可编辑 MIDI 旋律候选' }}
      onclick={() => onAct({ kind: 'start_humming', start: Math.round(tick), track: selectedMidi ? trackId ?? undefined : undefined })}>
      <Icon name="mic" size={14} />
    </button>

    <span class="tool-sep" aria-hidden="true"></span>

    {#if selectedAudio}
      {#if selectedClip?.audio}
        {#key selectedClip.id}
          <label class="clip-gain" use:hint={{ title: '片段增益', detail: '单独调整当前选中音频片段的电平增益（dB）' }}>增益 <input aria-label="片段增益（dB）" type="number" min="-100" max="24" step="0.01"
            disabled={busy} value={selectedClip.audio.gainDb} onchange={event => {
              const input = event.currentTarget;
              const clip = selectedClip;
              if (!clip?.audio) return;
              if (input.validity.valid && Number.isFinite(input.valueAsNumber)) {
                onAct({ kind: 'set_audio_clip_gain', clip: clip.id, gain_db: input.valueAsNumber });
              } else {
                input.value = String(clip.audio.gainDb);
              }
            }} onkeydown={event => { if (event.key === 'Enter') event.currentTarget.blur(); event.stopPropagation(); }} /> dB</label>
        {/key}
      {/if}
      <button type="button" class="tool-icon-btn" disabled={busy || !canSplit} aria-label="拆分片段"
        use:hint={{ title: '拆分音频片段', detail: '在当前播放头位置将选中的音频片段一分为二' }}
        onkeydown={event => { if (event.key === ' ') event.stopPropagation(); }}
        onclick={splitHere}>
        <Icon name="scissors" size={14} />
      </button>
    {:else}
    <div class="add-clip-anchor">
      <button type="button" class="tool-icon-btn" disabled={busy || !selectedMidi} aria-label="新建片段" aria-expanded={addClipOpen}
        use:hint={{ title: '新建 MIDI 片段', detail: '在当前选中 MIDI 轨指定小节与长度插入空白片段（也可直接双击轨道空白处）' }}
        onclick={event => { anchorPopover(event, 276); addClipOpen = !addClipOpen; addTrackOpen = mediaOpen = templateOpen = false; }}>
        <Icon name="clip-add" size={14} />
      </button>
      {#if addClipOpen}
        <form class="add-clip-popover" style:left={`${popoverPos.left}px`} style:top={`${popoverPos.top}px`} onsubmit={event => {
          event.preventDefault();
          if (trackId !== null && canAdd) {
            const start = barStart(firstBar, timeline);
            createClip(trackId, start, barStart(firstBar + lengthBars, timeline) - start);
            addClipOpen = false;
          }
        }}>
          <label>起始小节 <input type="number" bind:value={firstBar} min="1" max={maxBars} /></label>
          <label>长度 <input type="number" bind:value={lengthBars} min="1" max={maxBars} aria-label="片段长度（小节）" /></label>
          <button class="primary" type="submit" disabled={busy || !canAdd}>创建</button>
        </form>
      {/if}
    </div>
    {/if}
    <button type="button" class="tool-icon-btn" disabled={busy || !selectedClip}
      aria-label="锁定 Agent 编辑" aria-pressed={selectedClip?.agentLocked ?? false}
      use:hint={{ title: selectedClip?.agentLocked ? '已锁定 Agent 编辑' : '锁定 Agent 编辑', detail: '保护选中片段的内容与位置不被 Agent 改动，手动编辑仍可照常进行' }}
      onkeydown={event => { if (event.key === ' ') event.stopPropagation(); }}
      onclick={() => { if (selectedClip) onAct({ kind: 'set_clip_agent_lock', clip: selectedClip.id, locked: !selectedClip.agentLocked }); }}>
      <Icon name={selectedClip?.agentLocked ? 'lock' : 'unlock'} size={14} />
    </button>

    <span class="tool-sep" aria-hidden="true"></span>

    <button type="button" class="tool-icon-btn" disabled={busy || !tracks.length}
      aria-label="主输出自动化" aria-expanded={automationTrack === 0}
      use:hint={{ title: '主输出自动化', detail: '展开或收起主输出音量与主效果器参数的时间线包络' }}
      onclick={() => void toggleAutomation(0)}>
      <Icon name="automation" size={14} />
    </button>
    <label class="snap-select" use:hint={{ title: '编排网格吸附', detail: '拖动与裁切片段时对齐到小节、拍或自由定位（按住 Alt 临时自由）' }}>
      <Icon name="magnet" size={13} />
      <select aria-label="吸附" bind:value={snap} onchange={() => { if (drag) updateDrag(drag, drag.x, drag.y, drag.alt); }}>
        <option value="bar">小节</option><option value="beat">拍</option><option value="off">自由</option>
      </select>
    </label>
    <button type="button" class="tool-icon-btn" aria-label="播放跟随" aria-pressed={display.follow && !display.paused}
      class:suspended={display.paused}
      use:hint={{title:display.paused ? '恢复播放跟随' : '播放跟随', detail:'编排和卷帘随播放头翻页，手动横滚时暂停跟随'}}
      onclick={() => { display.follow = display.paused || !display.follow; display.paused = false; }}>
      <Icon name="follow" size={15}/>
    </button>
    <div class="zoom-seg" role="group" aria-label="时间线缩放">
      <button type="button" class="zoom-btn" aria-label="缩小时间线" disabled={barWidth <= Math.min(fitWidth,24)}
        use:hint={{ title: '缩小时间线', detail: '以视口中心为锚点缩小每小节宽度，纵览更多曲式段落' }}
        onclick={() => zoomAround(1 / 1.25)}>
        <Icon name="minus" size={12} />
      </button>
      <button type="button" class="zoom-btn" aria-label="适配全曲" aria-pressed={camera.fit} disabled={!tracks.length && !sections.length}
        use:hint={{ title: '适配全曲', detail: '一键缩放时间线以完整呈现当前全曲内容' }}
        onclick={fitTimeline}>
        <Icon name="fit" size={12} />
      </button>
      <button type="button" class="zoom-btn" aria-label="放大时间线" disabled={barWidth >= 499.9}
        use:hint={{ title: '放大时间线', detail: '以视口中心为锚点增大每小节宽度，更精细地移动与裁切片段' }}
        onclick={() => zoomAround(1.25)}>
        <Icon name="plus" size={12} />
      </button>
    </div>
    <div class="zoom-seg" role="group" aria-label="轨道行高">
      <button type="button" class="zoom-btn" aria-label="减小轨道高度" disabled={overview}
        use:hint={{ title: '收窄轨道高度', detail: '切换更紧凑的轨道行高以同屏浏览更多轨道' }}
        onclick={() => { trackDensity = trackDensity === 'tall' ? 'normal' : trackDensity === 'compact' ? 'map' : 'compact'; }}><Icon name="shorter"/></button>
      <button type="button" class="zoom-btn" aria-label="增大轨道高度" disabled={trackDensity === 'tall'}
        use:hint={{ title: '加高轨道高度', detail: '切换更高轨道行以更清晰地查看波形与音符预览' }}
        onclick={() => { trackDensity = overview ? 'compact' : trackDensity === 'compact' ? 'normal' : 'tall'; }}><Icon name="taller"/></button>
    </div>
    {#if selectedMidi}<span class="arrangement-hint">双击轨道空白处快速新建</span>{/if}
  </header>

  {#if tracks.length > 0 || sections.length > 0}
    <div class="timeline-scroll" bind:this={viewport} onscroll={rememberScroll}>
      <div class="timeline" style:--timeline-width={ticks * tickWidth + 'px'} style:--lane-grid={laneGrid} style:--track-row-h={trackRowHeight + 'px'}>
        {#if sections.length}
          <div class="track-title section-label">曲式</div>
          <div class="section-ruler" aria-label="曲式段落">
            {#each sectionPositions as {section, lane} (section.id)}
              <button type="button" aria-pressed={sectionId === section.id} disabled={busy}
                title={`${section.name} · 第 ${section.startBar}–${section.startBar + section.bars - 1} 小节`}
                style:margin-left={barStart(section.startBar, timeline) * tickWidth + 'px'}
                style:width={(barStart(section.startBar + section.bars, timeline) - barStart(section.startBar, timeline)) * tickWidth + 'px'}
                style:grid-row={lane + 1} onclick={() => onSection(section)}>{section.name}</button>
            {/each}
          </div>
        {/if}
        <div class="track-title" bind:this={trackTitle}>轨道 <span>{tracks.length}</span>{#if previewClips}<span class="preview-label">B 候选轮廓</span>{/if}</div>
        <div class="ruler" aria-label="全曲小节" bind:this={ruler} style:--ruler-cursor={rulerCursor}
          title={onLoopRange ? '拖动定位，Shift 拖动设置循环区间' : '拖动定位'}>
          {#each labels as { bar, start, end } (bar)}
            {@const changes = changesByBar.get(bar)}
            <button tabindex={bar===keyboardBar?0:-1} onkeydown={moveRuler} class:timing-change={changes} title={changes?.join('；')} type="button" aria-label={'定位第 ' + bar + ' 小节'}
              style:left={start * tickWidth + 'px'} style:width={(end - start) * tickWidth + 'px'}
              onclick={event => { if (event.detail === 0) seek(start); }}
              onpointerdown={event=>rulerDown(event,start)} onpointermove={rulerMove} onpointerup={rulerUp}
              onpointercancel={cancelRuler} onlostpointercapture={cancelRuler}><span class="bar-number">{bar}</span></button>
          {/each}
          {#if rollRange && rollRange.end > rollRange.start && rollRange.end-rollRange.start < lastContentTick}
            <div class="roll-range" aria-hidden="true" style:left={rollRange.start*tickWidth+'px'} style:width={(rollRange.end-rollRange.start)*tickWidth+'px'}></div>
          {/if}
          {#if lastContentTick > 0}<div class="end-mark" aria-hidden="true" style:left={Math.max(0,lastContentTick*tickWidth-2)+'px'}></div>{/if}
          {#each project.layout.markers as m (m.id)}
            <button type="button" class="named-mark" title={m.name} style:left={m.start*tickWidth+'px'}
              style:width={m.end ? (m.end-m.start)*tickWidth+'px' : 'auto'} onclick={()=>{if(m.end) onLoopRange?.(m.start,m.end); seek(m.start);}}>⚑ {m.name}</button>
          {/each}
          {#if shownLoop}
            <div class="loop-bracket" aria-hidden="true" style:left={shownLoop.start / ticks * 100 + '%'}
              style:width={(shownLoop.end - shownLoop.start) / ticks * 100 + '%'}></div>
          {/if}
          {#if display.tick >= 0 && display.tick <= ticks}
            <div class="ruler-playhead" aria-hidden="true" style:transform={'translateX(' + display.tick * tickWidth + 'px)'}></div>
          {/if}
        </div>
        {#each visibleTracks as track, index (track.id)}
          {@const show = (visibleTracks.length<=32 && track.clips.length<=64) || trackId===track.id || rename?.id===track.id || drag?.source===track.id || drag?.target===track.id || track.id in volumePreview || nearby.has(track.id)}
          {@const tint = trackAccent(track.color)}
          {@const dim = !track.routed}
          {@const folder = folderByTrack.get(track.id)}
          {@const shownMix = mixById.get(track.id)}
          {@const volDb = mixLocked ? shownMix?.db ?? -60 : volumePreview[track.id] ?? track.mix.db}
          {@const trackPeak = peaks !== undefined ? (peaks[track.id] ?? 0) : track.peak}
          <div class="track-head" role="group" class:chosen={trackId === track.id} class:in-folder={Boolean(folder)} data-track-color={index % 6} style:--track-tint={tint}
            ondragover={e => { if (poolClip && track.kind === 'audio' && !track.frozen) e.preventDefault(); }}
            ondrop={e => { if (poolClip && track.kind === 'audio' && !track.frozen) dropMedia(e, track); }}>
            {#if show}
            {#if folder}<span class="folder-rail" title={`文件夹：${folder.name}`} aria-hidden="true"></span>{/if}
            <div class="track-head-line">
              {#if overview}
                <span class="track-index mono">{String(index + 1).padStart(2,'0')}</span>
              {:else}
              <input type="color" class="track-color" aria-label={trackName(track, index) + ' 颜色'}
                value={rgb(track.color || palette[index % palette.length])}
                onchange={event => updateTrack(track, track.name, parseInt(event.currentTarget.value.slice(1), 16))} disabled={busy} />
              <span class="track-kind-ico" aria-hidden="true"
                use:hint={{ title: track.kind === 'bus' ? 'Bus 总线' : track.kind === 'audio' ? '音频轨道' : 'MIDI 轨道' }}>
                <Icon name={track.kind === 'bus' ? 'bus' : track.kind === 'audio' ? 'audio' : 'midi'} size={11} />
              </span>
              {/if}
              {#if rename?.id === track.id}
                <form class="track-rename" onsubmit={event => { event.preventDefault(); finishRename(track); }}>
                  <input aria-label="轨道名称" maxlength="80" bind:value={rename.value} onblur={() => finishRename(track)}
                    onkeydown={event => { if (event.key === 'Escape') { event.preventDefault(); rename = null; } }} />
                </form>
              {:else}
                <button type="button" class="track-label" aria-pressed={trackId === track.id}
                  onclick={() => selectedTrack(track)} ondblclick={() => startRename(track, index)}
                  onkeydown={event => {
                    if (opensContextMenu(event)) openMenu(event, track);
                    else if (event.key === 'F2') { event.preventDefault(); startRename(track, index); }
                  }}
                  oncontextmenu={event => openMenu(event, track)} title={trackName(track, index) + ' · F2 重命名'}>{trackName(track, index)}</button>
              {/if}
              {#if project.layout.takes.some(l=>l.source===track.id)}
                <button class="track-toggle" aria-label="展开录音分层" aria-expanded={layers===track.id}
                  onclick={()=>layers=layers===track.id?undefined:track.id}>T</button>
              {/if}
              <button type="button" class="track-toggle automation-toggle" aria-label={trackName(track, index) + ' 自动化'}
                use:hint={{ title: '轨道自动化', detail: '显示或隐藏该轨道音量、声像与效果参数自动化曲线' }}
                aria-expanded={automationTrack === track.id} onclick={() => void toggleAutomation(track.id)}>
                <Icon name="automation" size={12} />
              </button>
              <button type="button" class="track-toggle mute" disabled={busy || mixLocked} aria-label={trackName(track, index) + ' 静音'}
                use:hint={{ title: '静音 (M)', detail: '暂时关闭该轨道的声音输出' }}
                aria-pressed={shownMix?.muted} onclick={() => adjustMix(track, { muted: !track.mix.muted })}>M</button>
              <button type="button" class="track-toggle solo" disabled={busy || mixLocked} aria-label={trackName(track, index) + ' 独奏'}
                use:hint={{ title: '独奏 (S)', detail: '仅聆听当前独奏轨道（其余非独奏轨自动静音）' }}
                aria-pressed={shownMix?.solo} onclick={() => adjustMix(track, { solo: !track.mix.solo })}>S</button>
            </div>
            {#if !overview}
            <div class="track-sliders" style:--slider-accent={tint || 'var(--track-accent, var(--brand))'}>
              <span class="slider-pair">
                <input type="range" class="fill-range" min="-60" max="6" step="1" value={volDb} aria-label={trackName(track, index) + ' 音量'}
                  style:--fill={`${Math.min(100, Math.max(0, ((volDb + 60) / 66) * 100)).toFixed(1)}%`}
                  use:hint={{ title: '轨道音量', detail: '拖动实时试听电平，双击归零至 0 dB' }}
                  title={`${volDb} dB · 双击归零`} disabled={busy || mixLocked}
                  oninput={event => previewVolume(track, event.currentTarget)}
                  onchange={event => commitVolume(track, event.currentTarget)}
                  onpointercancel={() => cancelVolumePreview(track)}
                  onkeydown={event => { if (event.key === 'Escape') { event.preventDefault(); cancelVolumePreview(track); event.currentTarget.blur(); } }}
                  ondblclick={() => !mixLocked && resetVolume(track)} />
                <span class="slider-val mono" aria-hidden="true">{shownMix ? volDb + ' dB' : '—'}</span>
              </span>
              {#if trackPeak !== undefined}
                <div class="mini-track-meter">
                  <LevelMeter value={trackPeak} orientation="horizontal" segments={8} label={trackName(track, index) + ' 电平'} />
                </div>
              {/if}
            </div>
            {/if}
            {/if}
          </div>
          <div class="lane" class:landing={drag?.target === track.id && drag.source !== track.id} role="group" use:observeLane={track.id} aria-label={trackName(track,index)}
            ondragover={e=>{if(poolClip && track.kind==='audio' && !track.frozen)e.preventDefault()}} ondrop={e=>dropMedia(e,track)}
            class:dim data-track={track.id} data-clips={track.clips.length} data-midi={track.kind === 'midi' ? '' : undefined} data-track-color={index % 6} style:--track-tint={tint}>
            {#if show}
            <button type="button" class="lane-target" aria-label={trackName(track, index) + ' 编排空白'}
              title={track.kind === 'midi' ? '双击新建四小节片段' : undefined} onclick={() => onSelect(track.id, null)} ondblclick={event => addAt(event, track)}></button>
            {@const colliding = conflicts(track.clips)}
            {#each track.clips as clip (clip.id)}
              {@const projected = previewClips?.get(clip.id)}
              {@const contour = projected && projected.start === clip.start && projected.length === clip.length ? projected.notes : null}
              {@const moving = drag?.clip.id === clip.id ? drag : null}
              {@const start = moving?.target === track.id ? moving.start : clip.start}
              {@const length = moving?.length ?? clip.length}
              {@const trimming = moving && moving.kind !== 'move'}
              {@const width = length * tickWidth}
              {@const detailed = width>=14}
              {@const fades = clip.audio && (detailed || clip.id===clipId) && fadeGeometry(clip.audio, trimming ? clip.start : start, start, length, moving?.fade)}
              <button type="button" class="clip" class:chosen={clip.id === clipId || picked.includes(clip.id)}
                class:drag-out={!!moving && moving.target !== track.id}
                class:narrow={!detailed} class:conflict={moving ? overlaps(track, clip, start, length) : colliding.has(clip.id)}
                aria-label={trackName(track, index) + ' · ' + beatPosition(start, timeline) + (clip.agentLocked ? ' · 已锁定 Agent 编辑' : '')}
                aria-pressed={clip.id === clipId || picked.includes(clip.id)} data-audio={clip.audio ? '' : undefined}
                class:looping={clip.audio?.loopEnd != null || moving?.kind === 'loop'}
                title={clip.audio ? '拖动移动。边缘上半部剪裁，右缘下半部循环。Ctrl+Shift+方向键调整循环长度。' : '拖动移动，拖右缘裁切，右键查看片段操作'}
                style:left={start / ticks * 100 + '%'} style:width={length / ticks * 100 + '%'}
                onclick={event => { if (!event.detail) onSelect(track.id, clip.id); }}
                onkeydown={event => clipKey(event, track, clip)} oncontextmenu={event => openMenu(event, track, clip)}
                onpointerdown={event => startDrag(event, track, clip)} onpointermove={moveDrag}
                onpointerup={finishDrag} onpointercancel={cancelDrag} onlostpointercapture={cancelDrag}>
                {#if detailed}
                  <span>{clip.audio ? clip.audio.label || '音频' : 'MIDI'}{clip.sharedPattern ? ' · 共享' : ''}{clip.agentLocked ? ' · 已锁定' : ''}{clip.audio?.gainDb ? ` · ${clip.audio.gainDb > 0 ? '+' : ''}${clip.audio.gainDb} dB` : ''}</span>
                  {#if clip.audio}
                    {#if moving || clip.id===clipId || ((start+length)*tickWidth>=scrollLeft-128 && start*tickWidth<scrollLeft+viewportTicksWidth+128)}
                      {#key `${clip.audio.file}:${clip.audio.offset}:${clip.audio.frames}:${clip.audio.stretchBeats}:${clip.audio.semitones}:${JSON.stringify(clip.audio.tuning)}:${clip.audio.loopEnd}:${clip.audio.warpPhase}:${JSON.stringify(clip.audio.warp)}:${clip.audio.stretchBeats == null ? '' : clip.start+':'+tempoKey+':'+clip.audio.sourceOffset+':'+clip.audio.sourceLength}`}
                        <ClipWaveform clipId={clip.id} audio={clip.audio} {timeline} width={width - 2}
                          sourceStart={trimming ? clip.start : start} {start} {length} />
                      {/key}
                    {/if}
                    {#if (clip.audio.loopEnd != null || moving?.kind === 'loop') && length > clip.audio.loopTicks}
                      <i class="loop-marks" aria-hidden="true" style:--period={clip.audio.loopTicks * tickWidth + 'px'}></i>
                    {/if}
                    {#if fades && fades.in > fades.start}
                      <i class="fade-range" aria-hidden="true" style:left={fades.start + '%'} style:width={fades.in - fades.start + '%'}></i>
                    {/if}
                    {#if fades && fades.out < fades.end}
                      <i class="fade-range fade-out" aria-hidden="true" style:left={fades.out + '%'} style:width={fades.end - fades.out + '%'}></i>
                    {/if}
                  {:else}
                    <svg class="mini-notes" aria-hidden="true" viewBox={`0 0 ${length} 18`} preserveAspectRatio="none">
                      {#if contour && !moving}
                        <path class="candidate-contour" use:thumbnail={contour} vector-effect="non-scaling-stroke" />
                      {:else}
                        <path use:thumbnail={clip.notes} vector-effect="non-scaling-stroke" />
                      {/if}
                    </svg>
                  {/if}
                {/if}
              </button>
              {#if clip.id === clipId && clip.audio && fades && (!moving || moving.fade)}
                {@const touching = (fades.out - fades.in) / 100 * width < 18}
                <div class="fade-handles" style:left={start / ticks * 100 + '%'} style:width={length / ticks * 100 + '%'}>
                  {#each ['in', 'out'] as edge}
                    {@const side = edge as FadeEdge}
                    {@const label = side === 'in' ? '淡入时长' : '淡出时长'}
                    {@const value = moving?.fade?.edge === side ? moving.fade.value : side === 'in' ? clip.audio.fadeInMs : clip.audio.fadeOutMs}
                    <div role="slider" class="fade-handle" aria-label={label} aria-disabled={busy}
                      aria-valuemin={0} aria-valuemax={fadeLimit(clip.audio, side)} aria-valuenow={value}
                      aria-valuetext={value.toLocaleString('zh-CN', { maximumFractionDigits: 3 }) + ' 毫秒'}
                      tabindex={busy ? -1 : 0} title={label + ' · 方向键调整，Shift 加快'}
                      style:left={fades[side] + '%'} style:top={touching ? (side === 'in' ? '2px' : '15px') : '7px'}
                      onkeydown={event => fadeKey(event, clip, side)}
                      onpointerdown={event => startDrag(event, track, clip, side)} onpointermove={moveDrag}
                      onpointerup={finishDrag} onpointercancel={cancelDrag} onlostpointercapture={cancelDrag}></div>
                  {/each}
                </div>
              {/if}
            {/each}
            {#if drag?.target === track.id && drag.source !== track.id}
              <div class="clip drag-ghost" class:conflict={collision}
                style:left={drag.start / ticks * 100 + '%'} style:width={drag.length / ticks * 100 + '%'}><span>MIDI</span></div>
            {/if}
            {/if}
          </div>
          {#if layers===track.id}
            {#each project.layout.takes.filter(l=>l.source===track.id) as layer (layer.clip)}
              {@const c=byClip.get(layer.clip)}
              {#if c?.audio}
                <div class="track-head">
                  <span>第 {layer.pass} 遍 · #{c.id}</span>
                  {#if takeRows.length}<small>波形独听 · 下方点按换遍，拖动局部换遍</small>{/if}
                  {#each takeRows as {comp,parts} (comp.track)}
                    {#each parts as {s,index,take} (index)}
                      {#if tick>=s.start && tick<s.end && s.clip!==c.id && take?.batch===layer.batch}
                        <button disabled={busy||mixLocked||c.start>s.start||c.start+c.length<s.end}
                          onclick={()=>onAct({kind:'switch_take',group:comp.group,output:comp.track,stamp:comp.stamp,index,clip:c.id,fork:true})}
                          title="从原录音重新合成，保留现有轨道和手改">另建换遍轨 · #{comp.track} · {index+1}</button>
                      {/if}
                    {/each}
                  {/each}
                </div>
                <div class="take-row">
                  <button class="clip take-preview" aria-label={'试听录音 #'+c.id} disabled={busy}
                    style:left={c.start/ticks*100+'%'} style:width={c.length/ticks*100+'%'}
                    onclick={()=>onAct({kind:'preview_take',clip:c.id,start:c.start,end:c.start+c.length})}>
                    {#key JSON.stringify([c.start,c.audio,tempoKey])}
                      <ClipWaveform clipId={c.id} audio={c.audio} {timeline} width={c.length*tickWidth} sourceStart={c.start} start={c.start} length={c.length}/>
                    {/key}
                  </button>
                  {#each takeRows as {comp,parts,voices} (comp.track)}
                    {#if parts.some(p=>p.take?.batch===layer.batch)}
                      <div class="take-strip">
                        {#each parts as {s,index,take} (index)}
                          {#if take?.batch===layer.batch}
                            {@const selected=s.clip===c.id}
                            {@const action={kind:'switch_take' as const,group:comp.group,output:comp.track,stamp:comp.stamp,index,clip:c.id}}
                            {@const label=(selected?'已用':'切换至')+'第 '+layer.pass+' 遍 · 合成轨 #'+comp.track+' 第 '+(index+1)+' 段'+(voices>1?' · '+voices+' 麦联动':'')}
                            <button class:used={selected} disabled={busy||mixLocked||selected||c.start>s.start||c.start+c.length<s.end}
                              style:left={s.start/ticks*100+'%'} style:width={(s.end-s.start)/ticks*100+'%'}
                              title={label+' · 拖选局部替换，按住 Alt 另建轨'} aria-label={label}
                              onpointerdown={e=>startSwap(e,{...action,fork:e.altKey},s.start,s.end)}
                              onpointermove={e=>{if(takeDrag?.pointer===e.pointerId)takeDrag.to=takeTick(takeDrag,e.clientX)}}
                              onpointercancel={()=>takeDrag=undefined} onlostpointercapture={()=>takeDrag=undefined}
                              onpointerup={finishSwap} onkeydown={e=>{if(e.key==='Escape')takeDrag=undefined}}
                              onclick={e=>{if(e.detail===0)void onAct({...action,fork:e.altKey})}}>
                              {selected?'已用':'换遍'} #{comp.track} · {index+1}{voices>1?' · '+voices+' 麦':''}
                              {#if takeDrag && takeDrag.action.output===comp.track && takeDrag.action.index===index && takeDrag.action.clip===c.id}
                                <i style:left={(Math.min(takeDrag.from,takeDrag.to)-s.start)/(s.end-s.start)*100+'%'}
                                  style:width={Math.abs(takeDrag.to-takeDrag.from)/(s.end-s.start)*100+'%'}></i>
                              {/if}
                            </button>
                          {/if}
                        {/each}
                      </div>
                    {/if}
                  {/each}
                </div>
              {/if}
            {/each}
          {/if}
          {#if automationTrack === track.id}
            <AutomationLane bind:this={automationEditor} {playing} projectPath={project.path} {track} {tracks} clips={project.automationClips} name={trackName(track, index)} parameters={pluginParameters} {timeline} {ticks} {tick} {snap} busy={busy || mixLocked} {onAct} />
          {/if}
        {/each}
        {#if automationTrack === 0}
          <AutomationLane bind:this={automationEditor} {playing} projectPath={project.path} track={master} {tracks} clips={project.automationClips} name="主输出" parameters={pluginParameters} {timeline} {ticks} {tick} {snap} busy={busy || mixLocked} {onAct} />
        {/if}
        {#if display.tick >= 0 && display.tick <= ticks}
          <div class="playhead" aria-hidden="true" style:transform={'translateX(' + display.tick * tickWidth + 'px)'}></div>
        {/if}
        {#if dragGuideTick !== null}
          <div class="snap-guide" class:collision aria-hidden="true" style:left={`calc(var(--track-head) + ${dragGuideTick * tickWidth}px)`}></div>
        {/if}
      </div>
    </div>
  {:else}
    <div class="empty-arrangement" role="region" aria-label="空白编排引导">
      <div class="empty-card">
        <div class="empty-head">
          <h3>开始编排你的乐曲</h3>
          <p>新建乐器或音频轨道、打开工程媒体池，或直接套用一套曲风模板快速起稿。</p>
        </div>
        <div class="empty-actions">
          <button type="button" class="primary" disabled={busy} onclick={() => triggerQuickAction('add_midi')}>
            <Icon name="midi" size={14} /> 新建 MIDI 轨
          </button>
          <button type="button" disabled={busy} onclick={() => triggerQuickAction('add_audio')}>
            <Icon name="audio" size={14} /> 新建音频轨
          </button>
          <button type="button" disabled={busy} onclick={() => triggerQuickAction('open_media_pool')}>
            <Icon name="library" size={14} /> 打开媒体池
          </button>
          <button type="button" disabled={busy || tick >= timelineLimit} onclick={() => triggerQuickAction('import_midi')}>
            <Icon name="import" size={14} /> 导入 MIDI
          </button>
        </div>
        {#if templateAvailable}
          <div class="empty-templates">
            <span class="empty-tpl-label"><Icon name="template" size={12} /> 曲风模板</span>
            {#each templates as [template, label] (template)}
              <button type="button" class="tpl-chip" disabled={busy} onclick={() => triggerQuickAction('apply_template', template)}>{label}</button>
            {/each}
          </div>
        {/if}
      </div>
    </div>
  {/if}

  {#if dragHud}
    <div class="drag-hud mono" class:collision aria-hidden="true"
      style:left={`${clamp(dragHud.x + 14, 12, (typeof window !== 'undefined' ? window.innerWidth : 1280) - 392)}px`}
      style:top={`${clamp(dragHud.y - 34, 8, (typeof window !== 'undefined' ? window.innerHeight : 720) - 34)}px`}>
      {#if dragHud.name}<span>{dragHud.name}</span>{/if}
      {dragHud.text}{#if collision} · 片段重叠{/if}
    </div>
  {/if}

  {#if menu}
    <div class="arrangement-menu" bind:this={menuElement} role="group" aria-label={menu.clip ? '片段操作' : '轨道操作'}
      style:left={menu.x + 'px'} style:top={menu.y + 'px'}>
      {#if menu.clip}
        {#if !menu.clip.audio}
        <button type="button" onclick={() => { if (menu?.clip) clipCommand('duplicate_clip', menu.clip); }}>复制片段 <span>Ctrl+D</span></button>
        <button type="button" onclick={() => { if (menu?.clip) clipCommand('duplicate_clip', menu.clip, true); }}>复制为共享乐句</button>
        {:else}
          <button type="button" disabled={!canTranscribe || menu.clip.audio.stretchBeats != null || menu.clip.audio.processed}
            title="从原始单声部哼唱生成可编辑的旋律候选" onclick={() => {
              if (menu?.clip) onAct({ kind: 'transcribe_humming', clip: menu.clip.id });
              menu = null;
            }}>哼唱转 MIDI</button>
        {/if}
        <button type="button" onclick={() => { if (menu?.clip) clipCommand('delete_clip', menu.clip); }}>删除片段 <span>Delete</span></button>
      {:else}
        <button type="button" onclick={() => { if (menu) onAct({ kind: 'clone_track', track: menu.track.id }); menu = null; }}>克隆轨道</button>
        <button type="button" onclick={() => { if (menu) startRename(menu.track, tracks.findIndex(item => item.id === menu?.track.id)); }}>重命名轨道</button>
        {#if menu.track.color}
          <button type="button" onclick={() => { if (menu) updateTrack(menu.track, menu.track.name, 0); menu = null; }}>恢复默认色</button>
        {/if}
        <button type="button" onclick={() => { if (menu) onAct({ kind: 'delete_track', track: menu.track.id }); menu = null; }}>删除轨道</button>
      {/if}
    </div>
  {/if}
</section>

<style>
  .take-row {position:relative;padding:44px 0 3px;background:var(--panel)}
  .take-row .take-preview {height:36px;bottom:auto;cursor:pointer}
  .take-strip {position:relative;height:22px}
  .take-strip button {position:absolute;overflow:hidden;white-space:nowrap;min-height:20px;min-width:1px;height:20px;padding:0;border-inline:0;cursor:crosshair;touch-action:none;font-size:11px}
  .take-strip button.used {color:var(--brand-text);background:var(--selection);opacity:1;cursor:default}
  .take-strip i {position:absolute;inset-block:0;background:var(--brand);opacity:.35;pointer-events:none}
  .ruler button.named-mark { z-index: 3; max-width: 160px; overflow:hidden; white-space: nowrap; color:var(--brand-text); background:var(--panel); }
  .arrangement { display: flex; flex-direction: column; height: 100%; min-width: 0; min-height: 0; overflow: hidden; }
  .arrangement-tools, .add-clip-popover, label { display: flex; align-items: center; gap: 6px; }
  .arrangement-tools { position: relative; z-index: 12; flex: 0 0 auto; flex-wrap: wrap; gap: 4px 6px; padding: 5px 12px; background: var(--panel); }
  .arrangement-tools button, .arrangement-tools input { min-height: 25px; padding: 2px 7px; font-size: 12px; }
  .arrangement-tools select { min-height: 25px; padding: 2px 22px 2px 7px; font-size: 12px; background-position: right 10px center, right 6px center; }
  .tool-icon-btn { display: inline-flex; align-items: center; justify-content: center; gap: 3px; min-width: 27px; padding-inline: 6px; }
  .tool-icon-btn.accent-add { background: var(--selection); color: var(--brand-text); border-color: var(--selection-line); }
  .tool-icon-btn.accent-add:hover:enabled { background: color-mix(in srgb, var(--brand) 22%, var(--paper)); border-color: var(--focus); }
  .arrangement-tools > button,
  .arrangement-tools > .add-clip-anchor > button:not(.accent-add) {
    border-color: transparent;
    background: transparent;
    color: var(--ink);
    border-radius: 5px;
  }
  .arrangement-tools > button:hover:enabled,
  .arrangement-tools > .add-clip-anchor > button:not(.accent-add):hover:enabled {
    background: var(--recessed);
    border-color: transparent;
  }
  .arrangement-tools > button:disabled,
  .arrangement-tools > .add-clip-anchor > button:disabled {
    background: transparent;
    border-color: transparent;
    color: var(--subtle);
    opacity: 0.45;
  }
  .arrangement-tools > button[aria-pressed="true"],
  .arrangement-tools > button[aria-expanded="true"],
  .arrangement-tools > .add-clip-anchor > button[aria-expanded="true"] {
    background: var(--selection);
    border-color: var(--selection-line);
    color: var(--brand-text);
  }
  .arrangement-tools select { border-color: var(--line); background-color: var(--paper); }
  .media-list { display: grid; gap: 3px; min-width: 124px; }
  .media-list button { display: inline-flex; align-items: center; gap: 7px; text-align: left; border-color: transparent; background: transparent; }
  .media-list button:hover:enabled { background: var(--selection); color: var(--brand-text); }
  .track-menu { display: grid; gap: 3px; min-width: 204px; padding: 6px; }
  .track-menu button { display: flex; align-items: center; gap: 10px; padding: 6px 8px; text-align: left; border-color: transparent; background: transparent; border-radius: 6px; }
  .track-menu button:hover:enabled { background: var(--selection); color: var(--brand-text); }
  .menu-copy { display: grid; gap: 1px; line-height: 1.25; }
  .menu-copy strong { font-size: 12.5px; font-weight: 600; color: var(--ink); }
  .menu-copy small { font-size: 11px; color: var(--subtle); }
  .track-menu button:hover:enabled .menu-copy strong { color: var(--brand-text); }
  .snap-select { gap: 4px; padding-left: 2px; }
  .add-clip-anchor { position: relative; }
  .add-clip-popover { position: fixed; z-index: 60; flex-wrap: nowrap; padding: 7px 9px; background: var(--glass); backdrop-filter: blur(14px); border: 1px solid var(--line); border-radius: 8px; box-shadow: var(--shadow-popover); animation: studio-pop-down 140ms var(--ease-out) both; transform-origin: top left; }
  .zoom-seg { display: inline-flex; align-items: center; gap: 1px; padding: 1px; border-radius: 6px; border: 1px solid var(--line-soft); background: var(--canvas); }
  .zoom-btn { display: inline-flex; align-items: center; justify-content: center; min-width: 22px; min-height: 22px; padding: 0; border-color: transparent; background: transparent; color: var(--subtle); border-radius: 4px; }
  .zoom-btn:hover:enabled { color: var(--ink); background: var(--surface-hover); border-color: transparent; }
  .arrangement-hint { margin-left: auto; font-size: 11.5px; color: var(--subtle); white-space: nowrap; }
  @media (max-width: 1360px) { .arrangement-hint { display: none; } }
  label { font-size: 12px; color: var(--subtle); white-space: nowrap; }
  label input { width: 46px; text-align: center; }
  /* WebView2 中继承的 scrollbar-color 会覆盖滑块样式，透明边框保留拖动区域。 */
  /* 切换轨道密度时保持标尺宽度，避免纵向滚动条让横向滚动条反复出现。 */
  .timeline-scroll { flex: 1 1 auto; min-height: 0; overflow: auto; scrollbar-gutter: stable; border-top: 1px solid var(--line); background: var(--paper); scrollbar-color: auto; }
  .timeline-scroll::-webkit-scrollbar:horizontal { height: 12px; }
  .timeline-scroll::-webkit-scrollbar-button:horizontal { display: none; }
  .timeline-scroll::-webkit-scrollbar-track:horizontal { background: var(--panel); margin-inline: 5px; }
  .timeline-scroll::-webkit-scrollbar-thumb:horizontal { min-width: 32px; border-width: 4px 0; background-color: color-mix(in srgb, var(--scroll-thumb) 80%, var(--subtle)); }
  .timeline-scroll::-webkit-scrollbar-corner { background:var(--paper); }
  .timeline-scroll::-webkit-scrollbar-thumb:horizontal:hover { border-width: 3px 0; background-color: var(--scroll-thumb-hover); }
  .timeline-scroll::-webkit-scrollbar-thumb:horizontal:active { background-color: var(--brand); }
  .task-picker { flex:none; }
  .task-picker button { min-height:26px; font-size:12px; padding:2px 8px; }
  .track-title .preview-label { color:var(--brand-text); margin-left:10px; }
  .track-index { color:var(--track-accent); font-size:11px; padding-inline:3px; }
  .overview .track-head { padding-block:0; height:var(--track-row-h); background:var(--panel); border-inline-start:3px solid var(--track-accent); }
  .overview .track-head.chosen { background:color-mix(in srgb,var(--track-accent) 17%,var(--panel)); }
  .overview .clip span { display:none; }
  .overview .track-head button { height:calc(var(--track-row-h) - 1px); min-height:0; font-size:11.5px; padding-block:0; }
  .overview .track-head .track-toggle { border-color:transparent; }
  .overview .clip:not(.conflict) { inset-block:0; border-radius:2px; border-color:transparent; background:color-mix(in srgb, var(--accent) 7%, var(--paper)); }
  .overview .clip.chosen:not(.conflict) { border-color:var(--accent); background:color-mix(in srgb,var(--accent) 17%,var(--paper)); }
  .overview .clip.conflict { inset-block:0; }
  .overview .clip .mini-notes { inset-block:1px; height:calc(100% - 2px); stroke-width:1.4; }
  .timeline { position: relative; --track-head: clamp(160px, 17vw, 188px); display: grid; align-content: start; grid-template-columns: var(--track-head) var(--timeline-width); width: calc(var(--track-head) + var(--timeline-width)); min-height: 100%; }
  .track-head, .track-title { position: sticky; left: 0; z-index: 3; text-align: left; background: var(--paper); border-right: 1px solid var(--line); border-bottom: 1px solid var(--line-soft); }
  .track-title { z-index: 6; top: 0; padding: 4px 10px; color: var(--subtle); font-size: 11.5px; font-weight: 600; background: var(--panel); }
  .track-title span { margin-inline-start: 4px; font-weight: 400; }
  .track-head { position: relative; display: grid; align-content: center; row-gap: 2px; min-height: var(--track-row-h, 62px); padding: 3px 6px; transition: background-color 120ms var(--ease); }
  .track-head.in-folder { padding-left: 14px; }
  .folder-rail { position: absolute; inset: 3px auto 3px 5px; width: 3px; border-radius: 999px; background: var(--focus); opacity: 0.65; }
  .track-head.chosen { background: var(--selection); }
  .track-head-line, .track-sliders { display: flex; align-items: center; gap: 4px; min-width: 0; }
  .track-label { flex: 1 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; text-align: left; font-size: 12.5px; font-weight: 600; }
  .track-head button { min-height: 20px; padding: 0 4px; }
  .automation-toggle { display: grid; place-items: center; flex: 0 0 auto; }
  .automation-toggle[aria-expanded="true"] { color: var(--brand-text); background: var(--selection); border-color: var(--selection-line); }
  .track-head .track-label, .track-head .track-color { border-color: transparent; background: transparent; }
  .track-color { width: 5px; height: 18px; flex: 0 0 5px; padding: 0; border-radius: 999px; cursor: pointer; }
  .track-kind-ico { display: inline-flex; align-items: center; color: var(--subtle); flex: 0 0 auto; opacity: 0.8; }
  .track-color::-webkit-color-swatch-wrapper { padding: 0; }
  .track-color::-webkit-color-swatch { border: 0; border-radius: 999px; }
  .track-rename { flex: 1; min-width: 0; }
  .track-rename input { width: 100%; min-width: 0; height: 20px; padding: 1px 4px; font-size: 12px; }
  .track-toggle { flex: 0 0 24px; height: 24px; font: 600 11px var(--mono); border-radius: 4px; border-color: var(--line); color: var(--subtle); }
  .track-toggle.mute[aria-pressed="true"] { background: var(--chip-warning-bg); border-color: color-mix(in srgb, var(--warning) 48%, transparent); color: var(--chip-warning-ink); }
  .track-toggle.solo[aria-pressed="true"] { background: var(--selection); border-color: var(--focus); color: var(--brand-text); }
  .track-sliders { padding-inline: 8px 0; gap: 5px; }
  .slider-pair { flex: 1 1 0; min-width: 0; display: flex; align-items: center; gap: 6px; }
  .slider-pair input[type="range"] { flex: 1 1 0; min-width: 0; height: 12px; }
  .slider-pair input[type="range"]::-webkit-slider-runnable-track { height: 3px; }
  .slider-pair input[type="range"]::-webkit-slider-thumb { width: 9px; height: 9px; margin-top: -3px; border-width: 1.5px; }
  .slider-val { flex: 0 0 auto; font-size: 11px; color: var(--subtle); min-width: 34px; text-align: right; }
  .mini-track-meter { flex: 0 0 36px; width: 36px; }
  .mini-track-meter :global(.led-meter.horizontal) { height: 7px; padding: 1px; gap: 1px; }
  .section-ruler { display: grid; grid-template-columns: 100%; gap: 2px 0; padding: 3px 0; background: var(--panel); }
  .section-ruler button { grid-column: 1; min-width: 0; min-height: 22px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; text-align: left; background: var(--selection); color: var(--brand-text); }
  .section-ruler button[aria-pressed='true'] { background: var(--brand); color: var(--on-brand); }
  .ruler { position: sticky; top: 0; z-index: 5; min-height: 25px; overflow: hidden; background: var(--panel); border-bottom: 1px solid var(--line); color: var(--subtle); }
  .ruler button { position: absolute; inset-block: 0; min-width: 0; overflow: hidden; min-height: 24px; border: 0; border-right: 1px solid var(--line-soft); border-radius: 0; text-align: left; padding: 0 5px; background: transparent; font: 11px var(--mono); touch-action: none; cursor: var(--ruler-cursor); }
  .roll-range { position:absolute; pointer-events:none; bottom:0; height:4px; min-width:2px; background:var(--brand); border-radius:2px 2px 0 0; }
  .end-mark { position:absolute; pointer-events:none; inset-block:3px; width:2px; background:var(--subtle); }
  .bar-number { display:inline-flex; align-items:center; height:100%; padding-inline:3px; margin-left:-3px; }
  .ruler button.timing-change { border-left: 2px solid var(--focus); font-weight: 600; color: var(--brand-text); }
  .loop-bracket { position: absolute; bottom: 1px; height: 5px; color: var(--brand); border-bottom: 2px solid currentColor; pointer-events: none; }
  .loop-bracket::before, .loop-bracket::after { content: ''; position: absolute; bottom: -2px; width: 5px; height: 7px; border-radius: 2px; background: currentColor; }
  .loop-bracket::before { left: -2px; }
  .loop-bracket::after { right: -2px; }
  .tool-icon-btn.suspended { color:var(--warning); }
  .ruler-playhead { position: absolute; left:0; top: 0; bottom: 0; width: 1.5px; background: var(--focus); pointer-events: none; z-index: 2; }
  .ruler-playhead::before {
    content: '';
    position: absolute;
    top: 0;
    left: 50%;
    transform: translateX(-50%);
    width: 0;
    height: 0;
    border-left: 5px solid transparent;
    border-right: 5px solid transparent;
    border-top: 6px solid var(--focus);
  }
  .lane { position: relative; min-height: var(--track-row-h, 62px); height: 100%; background: var(--lane-grid); border-bottom: 1px solid var(--line-soft); }
  .lane-target { position: absolute; inset: 0; min-height: 0; border: 0; background: transparent; border-radius: 0; }
  .lane-target:hover:enabled { background: transparent; }
  .clip { position: absolute; inset-block: 4px; min-height: 0; min-width: 1px; overflow: hidden; padding: 2px 5px; border-radius: 5px;
    --accent: var(--track-tint, var(--track-accent, var(--brand)));
    border: 1px solid color-mix(in srgb, var(--accent), var(--paper) 46%);
    background: color-mix(in srgb, var(--accent), var(--paper) 82%); color: var(--ink);
    font: 600 10.5px/13px var(--mono); text-align: left; touch-action: none; cursor: grab;
    transition: background-color 120ms var(--ease), border-color 120ms var(--ease), box-shadow 120ms var(--ease), opacity 130ms var(--ease), filter 150ms var(--ease); }
  .clip span { position: absolute; left: 5px; top: 2px; z-index: 1; white-space: nowrap; color: color-mix(in srgb, var(--accent), var(--ink) 28%); }
  :global(:root[data-theme="dark"]) .clip span { color: color-mix(in srgb, var(--accent) 32%, var(--ink)); }
  .clip.narrow { padding:0; border-inline:0; border-radius:1px; transition:none; contain:strict; }
  .clip.chosen { border-color: var(--accent); box-shadow: inset 0 0 0 1px var(--accent); background: color-mix(in srgb, var(--accent), var(--paper) 74%); }
  .clip:hover:enabled { border-color: var(--accent); background: color-mix(in srgb, var(--accent), var(--paper) 72%); }
  .lane.dim .clip { filter: saturate(.2); opacity: .7; }
  .clip.conflict { border-color: var(--warning); box-shadow: inset 0 -2px color-mix(in srgb, var(--warning) 82%, transparent); }
  .clip.drag-out { opacity: .35; }
  .clip.drag-ghost { border-style: dashed; pointer-events: none; opacity: .85; box-shadow: 0 4px 12px rgb(0 0 0 / 24%); }
  .clip:active { cursor: grabbing; box-shadow: 0 3px 10px rgb(0 0 0 / 26%); }
  .clip-gain { display: inline-flex; align-items: center; gap: 4px; white-space: nowrap; }
  .clip-gain input { width: 5.2em; min-width: 0; font-variant-numeric: tabular-nums; }
  .clip[data-audio].chosen { z-index: 1; }
  .clip[data-audio]:is(.chosen, :hover, .looping)::after { content: ''; position: absolute; right: 1px; bottom: 2px;
    width: 4px; height: 10px; border: 1px solid var(--brand-text); border-radius: 2px; background: var(--paper); pointer-events: none; }
  .loop-marks { position: absolute; inset: 1px 0; pointer-events: none; background: repeating-linear-gradient(to right,
    transparent 0 calc(max(1px, var(--period)) - 1px), color-mix(in srgb, var(--accent) 52%, transparent) calc(max(1px, var(--period)) - 1px) max(1px, var(--period))); }
  .fade-range { position: absolute; inset-block: auto 1px; height: 18px; pointer-events: none;
    background: color-mix(in srgb, var(--accent) 26%, transparent);
    clip-path: polygon(0 0, 100% 0, 0 100%); }
  .fade-out { clip-path: polygon(0 0, 100% 0, 100% 100%); }
  .fade-handles { position: absolute; z-index: 2; bottom: 5px; height: 18px; pointer-events: none; }
  .fade-handle { position: absolute; transform: translate(-50%, -50%); width: 18px; height: 13px;
    display: grid; place-items: center; border-radius: 3px; pointer-events: auto; touch-action: none; cursor: ew-resize; }
  .fade-handle::after { content: ''; width: 5px; height: 8px; border: 1px solid var(--brand-text);
    border-radius: 2px; background: var(--paper); }
  .fade-handle:is(:hover, :focus-visible)::after { background: var(--focus); }
  .fade-handle:focus-visible { outline: 2px solid var(--focus); outline-offset: -1px; }
  .fade-handle[aria-disabled="true"] { opacity: .6; cursor: default; }
  .mini-notes { position: absolute; pointer-events: none; left: 0; top: 16px; bottom: 4px; width:100%; height:calc(100% - 20px);
    stroke:var(--accent); fill: none; stroke-width: 2; stroke-linecap: round; }
  .playhead { position: absolute; left:var(--track-head); z-index:2; inset-block:0; width: 1.5px; background: var(--focus); pointer-events: none; }
  .snap-guide { position: absolute; z-index: 2; top: 0; bottom: 0; width: 1px; pointer-events: none;
    background: color-mix(in srgb, var(--focus) 68%, transparent);
    box-shadow: 0 0 0 1px color-mix(in srgb, var(--focus) 14%, transparent); }
  .lane.landing { background-color:var(--selection); box-shadow:inset 0 0 0 1px var(--selection-line); }
  .snap-guide.collision { background:var(--warning); }
  .drag-hud.collision { color:var(--warning); border-color:currentColor; }
  .drag-hud span { min-width:0; overflow:hidden; text-overflow:ellipsis; }
  .drag-hud { display:flex; gap:7px; position: fixed; max-width:min(380px,calc(100% - 16px)); overflow:hidden; text-overflow:ellipsis; z-index: 65; pointer-events: none; padding: 3px 8px; border-radius: 6px; font-size: 11px; font-weight: 600;
    color: var(--ink); background: var(--glass); backdrop-filter: blur(12px);
    border: 1px solid var(--selection-line); box-shadow: var(--shadow-popover); white-space: nowrap; }
  .arrangement-menu { position: fixed; z-index: 31; display: grid; width: 172px; padding: 4px; background: var(--glass); backdrop-filter: blur(14px); border: 1px solid var(--line); border-radius: 8px; box-shadow: var(--shadow-popover); animation: studio-pop-down 120ms var(--ease-out) both; transform-origin: top left; }
  .arrangement-menu button { display: flex; justify-content: space-between; gap: 6px; text-align: left; border-color: transparent; background: transparent; }
  .arrangement-menu button:hover:enabled { background: var(--selection); color: var(--brand-text); }
  .arrangement-menu span { font: 11px var(--mono); color: var(--subtle); }
  .empty-arrangement { flex: 1 1 auto; min-height: 0; overflow: auto; display: grid; place-items: center; padding: 14px 16px; border-top: 1px solid var(--line); background: var(--paper); }
  .empty-card { width: min(560px, 100%); display: grid; gap: 11px; padding: 14px 18px; border: 1px solid var(--line); border-radius: 10px; background: var(--panel); }
  .empty-head { display: grid; gap: 3px; }
  .empty-head h3 { font-size: 13.5px; color: var(--ink); }
  .empty-head p { margin: 0; font-size: 12px; color: var(--subtle); }
  .empty-actions { display: flex; flex-wrap: wrap; align-items: center; gap: 7px; }
  .empty-actions button { display: inline-flex; align-items: center; gap: 6px; min-height: 28px; padding: 3px 10px; font-size: 12.5px; }
  .empty-templates { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; padding-top: 9px; border-top: 1px solid var(--line-soft); }
  .empty-tpl-label { display: inline-flex; align-items: center; gap: 4px; font-size: 11.5px; color: var(--subtle); margin-right: 2px; }
  .tpl-chip { min-height: 23px; padding: 1px 9px; font-size: 11.5px; border-radius: 999px; background: var(--paper); border-color: var(--line); color: var(--ink); }
  .tpl-chip:hover:enabled { background: var(--selection); border-color: var(--selection-line); color: var(--brand-text); }
</style>
