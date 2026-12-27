import { t } from '../i18n.svelte';
import { barNumber, beatPosition, meterAt, meterSegments, pitchName } from '../studio';
import type { CandidateEdit, Clip, MidiControlPoint, MidiController, Note, Timeline } from '../studio';
import { clamp, roundDelta } from './editor-grid';
import { rulerStep } from './timeline-ruler';
import type { LoopRange } from './timeline-ruler';
import { curveRatio, midiControllers, type CurveShape } from './midi-controls';

export const VISIBLE_PITCHES = 30;
export const DEFAULT_LOW_PITCH = 48;
const PIANO_KEYS_WIDTH = 51;
const DRUM_KEYS_WIDTH = 88;
export const RULER_HEIGHT = 24;
const CHORD_BAND_HEIGHT = 16;
const VELOCITY_HEIGHT = 58;

const lightColors = {
  paper: '#ffffff', blackRow: '#f5f4f2', whiteKey: '#ffffff', blackKey: '#252423',
  keyBorder: '#dbd9d6', inScale: '#edf5fc', chordTone: 'rgb(0 120 212 / 10%)',
  chordBandBg: '#f3f7fc', chordBandFill: 'rgb(0 120 212 / 7%)', chordBandLine: '#d6e2ee',
  hoverRow: 'rgb(0 120 212 / 7%)', hoverKey: '#dceeff', hoverKeyBlack: '#18548d',
  hoverNoteBorder: '#005299', resizeHandle: 'rgb(255 255 255 / 80%)',
  ink: '#201f1e', subtle: '#605e5c', barLine: '#bfbdb9', beat: '#dedcd8', subdivision: '#efeeec',
  rowLine: '#eae8e5', note: '#5b9fe3', noteRgb: '82 154 226', noteBorder: '#3b7fc4',
  blue: '#0078d4', blueDeep: '#005fa8', noteText: '#142334', selectedText: '#ffffff', candidateText: '#ffffff',
  focus: '#005299', original: '#605e5c', originalFill: '#f3f2f1',
  ghost: '#c8c6c4', selection: 'rgb(0 120 212 / 14%)', removed: '#c42b1c', removedFill: '#fde7e9',
  pillBg: '#ffffff', pillBorder: '#0078d4',
};

const darkColors = {
  paper: '#1b1f26', blackRow: '#14171d', whiteKey: '#2b303b', blackKey: '#0e1014',
  keyBorder: '#353b47', inScale: '#1c2d42', chordTone: 'rgb(82 169 245 / 13%)',
  chordBandBg: '#171f2b', chordBandFill: 'rgb(82 169 245 / 11%)', chordBandLine: '#313d50',
  hoverRow: 'rgb(82 169 245 / 10%)', hoverKey: '#243a54', hoverKeyBlack: '#3a7fc4',
  hoverNoteBorder: '#a8d7ff', resizeHandle: 'rgb(255 255 255 / 82%)',
  ink: '#eef0f4', subtle: '#a1a8b6', barLine: '#4a5364', beat: '#2f3542', subdivision: '#222732',
  rowLine: '#252a35', note: '#4b9cf0', noteRgb: '75 156 240', noteBorder: '#82c0ff',
  blue: '#52a9f5', blueDeep: '#2072c6', noteText: '#071424', selectedText: '#ffffff', candidateText: '#0b1623',
  focus: '#86c8ff', original: '#a8b0be', originalFill: '#282d37',
  ghost: '#566074', selection: 'rgb(82 169 245 / 24%)', removed: '#f37680', removedFill: 'rgb(243 118 128 / 22%)',
  pillBg: '#242934', pillBorder: '#52a9f5',
};

type Palette = typeof lightColors;

function resolvePalette(): Palette {
  const dark = typeof document !== 'undefined' && document.documentElement.getAttribute('data-theme') === 'dark';
  return dark ? darkColors : lightColors;
}

export type Point = { x: number; y: number };
type Bounds = Point & { width: number; height: number };
export type NoteEdge = 'left' | 'right' | 'body';
export type RollZone = 'ruler' | 'keys' | 'grid' | 'velocity';
export type RollHover = { pitch: number | null; zone: RollZone | null; noteId: number | null; edge: NoteEdge | null };
export type RollWindow = { start: number; span: number; bottom: number; rows: number };
export interface RollMemory {
  view: RollWindow;
  tool: 'draw' | 'select';
  lane: 'velocity' | MidiController;
  snap: number;
  drumScroll: number;
  showGhosts: boolean;
  showChords: boolean;
  pitchZoom: boolean;
}
export type RollLayout = {
  width: number; height: number; bottom: number; top: number; start: number; end: number;
  row: number; tickWidth: number; gridTop: number; gridBottom: number; keyboardWidth: number; rightPadding: number; beat: number; timeline: Timeline;
  drumRows?: readonly number[];
};

export function focusPitch(bottom: number, edit: CandidateEdit, rows = VISIBLE_PITCHES): number {
  const before = edit.before ?? edit.after;
  const after = edit.after ?? edit.before;
  if (!before || !after) return bottom;
  const low = Math.min(before.pitch, after.pitch);
  const high = Math.max(before.pitch, after.pitch);
  return clamp(Math.max(Math.min(bottom, low), high - rows + 1), 0, 128 - rows);
}

export function initialRoll(clip: Clip): RollWindow {
  const pitches = clip.notes.map(note => note.pitch).sort((a, b) => a - b);
  const mid = pitches[Math.floor(pitches.length / 2)];
  return {
    start: 0, span: clip.length,
    bottom: clamp(mid === undefined ? DEFAULT_LOW_PITCH : mid - 14, 0, 128 - VISIBLE_PITCHES),
    rows: VISIBLE_PITCHES,
  };
}

export function layoutRoll(
  width: number,
  height: number,
  view: RollWindow,
  length: number,
  timeline: Timeline,
  clipStart: number,
  drumRows?: readonly number[],
  options?: { hasChords?: boolean; rightPadding?: number },
): RollLayout {
  const span = clamp(view.span, 1, length);
  const start = clamp(view.start, 0, length - span);
  const bottom = clamp(view.bottom, 0, 128 - view.rows);
  const gridTop = RULER_HEIGHT + (options?.hasChords && !drumRows ? CHORD_BAND_HEIGHT : 0);
  const gridBottom = height - (height < 230 ? 40 : VELOCITY_HEIGHT);
  const keyboardWidth = drumRows ? DRUM_KEYS_WIDTH : PIANO_KEYS_WIDTH;
  const rightPadding = Math.max(0, options?.rightPadding ?? 0);
  return {
    width, height, bottom, top: bottom + view.rows - 1, start, end: start + span, gridTop, gridBottom, keyboardWidth, rightPadding, timeline, drumRows,
    beat: meterAt(clipStart + start + span / 2, timeline).beat,
    row: Math.max(1, gridBottom - gridTop) / (drumRows?.length ?? view.rows),
    tickWidth: Math.max(0.0001, width - keyboardWidth - rightPadding) / span,
  };
}

export const xAt = (layout: RollLayout, tick: number) => layout.keyboardWidth + (tick - layout.start) * layout.tickWidth;
const pitchRow = (layout: RollLayout, pitch: number) => layout.drumRows ? layout.drumRows.indexOf(pitch) : layout.top - pitch;
const yAt = (layout: RollLayout, pitch: number) => layout.gridTop + pitchRow(layout, pitch) * layout.row;
const velocityBottom = (layout: RollLayout) => layout.height - 5;
const velocitySpan = (layout: RollLayout) => Math.max(10, velocityBottom(layout) - layout.gridBottom - 9);
const velocityY = (layout: RollLayout, velocity: number) => velocityBottom(layout) - velocitySpan(layout) * velocity / 127;

export const tickAt = (layout: RollLayout, x: number) => layout.start + (x - layout.keyboardWidth) / layout.tickWidth;
export function pitchAt(layout: RollLayout, y: number): number {
  const row = Math.floor((y - layout.gridTop) / layout.row);
  return layout.drumRows ? layout.drumRows[clamp(row, 0, layout.drumRows.length - 1)]
    : clamp(layout.top - row, layout.bottom, layout.top);
}

export function containsPitch(layout: RollLayout, pitch: number): boolean {
  return layout.drumRows ? layout.drumRows.includes(pitch) : pitch >= layout.bottom && pitch <= layout.top;
}

export function drumRowCapacity(height: number, namedCount: number): number {
  return Math.max(2, Math.min(Math.max(namedCount, Math.floor((height - VELOCITY_HEIGHT - RULER_HEIGHT) / 12)), Math.floor((height - (height < 230 ? 40 : VELOCITY_HEIGHT) - RULER_HEIGHT) / 10)));
}

export function zoomTime(layout: RollLayout, x: number, factor: number, length: number): { start: number; span: number } {
  const current = layout.end - layout.start;
  const span = clamp(current * factor, Math.min(layout.beat, length), length);
  const usableWidth = Math.max(1, layout.width - layout.keyboardWidth - layout.rightPadding);
  const ratio = clamp((x - layout.keyboardWidth) / usableWidth, 0, 1);
  return { start: clamp(layout.start + (current - span) * ratio, 0, length - span), span };
}

export function focusTime(view: RollWindow, tick: number, length: number): RollWindow {
  if (tick >= view.start && tick < view.start + view.span) return view;
  return { ...view, start: clamp(tick - view.span / 3, 0, Math.max(0, length - view.span)) };
}

export function rollZone(layout: RollLayout, point: Point): RollZone | null {
  if (point.x < 0 || point.x >= layout.width || point.y < 0 || point.y >= layout.height) return null;
  if (point.y < RULER_HEIGHT) return point.x >= layout.keyboardWidth ? 'ruler' : null;
  if (point.y < layout.gridTop) return null;
  if (point.y < layout.gridBottom) return point.x >= layout.keyboardWidth ? 'grid' : 'keys';
  return point.x >= layout.keyboardWidth ? 'velocity' : null;
}

function noteBounds(layout: RollLayout, note: Note): Bounds {
  return {
    x: xAt(layout, note.start), y: yAt(layout, note.pitch) + 1,
    width: Math.max(note.length * layout.tickWidth - 1, 3), height: Math.max(layout.row - 2, 2),
  };
}

function visible(layout: RollLayout, note: Note): boolean {
  return containsPitch(layout, note.pitch) && note.start < layout.end && note.start + note.length > layout.start;
}

export function hitNote<T extends Note>(layout: RollLayout, notes: T[], point: Point): { note: T; edge: NoteEdge } | null {
  if (rollZone(layout, point) !== 'grid') return null;
  let exterior: { note: T; edge: NoteEdge } | null = null;
  for (let index = notes.length - 1; index >= 0; index--) {
    const note = notes[index];
    if (!visible(layout, note)) continue;
    const bounds = noteBounds(layout, note);
    if (point.y < bounds.y || point.y >= bounds.y + bounds.height) continue;
    const right = bounds.x + bounds.width;
    if (point.x >= bounds.x && point.x <= right) {
      const edge = bounds.width >= 12 ? Math.min(7, (bounds.width - 6) / 2) : 0;
      return { note, edge: edge && point.x < bounds.x + edge ? 'left' : edge && point.x > right - edge ? 'right' : 'body' };
    }
    // 短音符的主体优先于相邻音符的外缘。
    if (!exterior && bounds.width < 12 && point.x >= bounds.x - 3 && point.x <= right + 3) {
      exterior = { note, edge: point.x < bounds.x ? 'left' : 'right' };
    }
  }
  return exterior;
}

function area(from: Point, to: Point): Bounds {
  return { x: Math.min(from.x, to.x), y: Math.min(from.y, to.y), width: Math.abs(to.x - from.x), height: Math.abs(to.y - from.y) };
}

export function marqueeNotes(layout: RollLayout, notes: Note[], origin: Point, point: Point): number[] {
  const box = area(origin, point);
  return notes.filter(note => {
    if (!visible(layout, note)) return false;
    const bounds = noteBounds(layout, note);
    return bounds.x < box.x + box.width && bounds.x + bounds.width > box.x
      && bounds.y < box.y + box.height && bounds.y + bounds.height > box.y;
  }).map(note => note.id);
}

export function hitVelocity(layout: RollLayout, notes: Note[], point: Point): Note | null {
  if (rollZone(layout, point) !== 'velocity' || point.y > velocityBottom(layout)) return null;
  let nearest: Note | null = null;
  let best = Infinity;
  for (const note of notes) {
    if (!visible(layout, note)) continue;
    const dx = Math.abs(point.x - xAt(layout, note.start) - 2);
    if (dx > 7) continue;
    const score = dx * 8 + Math.abs(point.y - velocityY(layout, note.velocity));
    if (score >= best) continue;
    nearest = note;
    best = score;
  }
  return nearest;
}

export const velocityAt = (layout: RollLayout, y: number) => clamp(roundDelta((velocityBottom(layout) - y) * 127 / velocitySpan(layout)), 1, 127);
export const changeVelocity = (note: Note, delta: number): Note => ({ ...note, velocity: clamp(note.velocity + delta, 1, 127) });
export const dragVelocity = (layout: RollLayout, notes: Note[], origin: Point, point: Point): Note[] =>
  notes.map(note => changeVelocity(note, roundDelta((origin.y - point.y) * 127 / velocitySpan(layout))));

export function insertAt(layout: RollLayout, point: Point, clip: Clip, lastLength: number, step: number): Note {
  const anchor = Math.floor((clip.start + tickAt(layout, point.x)) / step) * step;
  const start = clamp(anchor - clip.start, 0, clip.length - 1);
  return { id: 0, pitch: pitchAt(layout, point.y), start, length: Math.min(lastLength, clip.length - start), velocity: 90 };
}

export function resizeNote(note: Note, edge: 'left' | 'right', delta: number, length: number, step: number): Note {
  const min = Math.min(note.length, Math.max(15, step));
  if (edge === 'right') return { ...note, length: clamp(note.length + delta, min, length - note.start) };
  const end = note.start + note.length;
  const start = clamp(note.start + delta, 0, end - min);
  return { ...note, start, length: end - start };
}

export function moveNotes(notes: Note[], timeDelta: number, pitchDelta: number, length: number, drumRows?: readonly number[]): Note[] {
  const bounds = notes.reduce((range, note) => ({
    start: Math.min(range.start, note.start), end: Math.max(range.end, note.start + note.length),
    low: Math.min(range.low, note.pitch), high: Math.max(range.high, note.pitch),
  }), { start: length, end: 0, low: 127, high: 0 });
  const time = clamp(timeDelta, -bounds.start, length - bounds.end);
  if (drumRows) {
    const rows = notes.map(note => drumRows.indexOf(note.pitch));
    const range = rows.reduce((result, row) => ({ low: Math.min(result.low, row), high: Math.max(result.high, row) }),
      { low: drumRows.length - 1, high: 0 });
    const shift = clamp(-pitchDelta, -range.low, drumRows.length - 1 - range.high);
    return notes.map((note, index) => ({ ...note, start: note.start + time, pitch: drumRows[rows[index] + shift] }));
  }
  const pitch = clamp(pitchDelta, -bounds.low, 127 - bounds.high);
  return notes.map(note => ({ ...note, start: note.start + time, pitch: note.pitch + pitch }));
}

export type ChordSpan = { start: number; end: number; label: string; pitches: Set<number> };

const ROOT_OFFSETS: Record<string, number> = { C: 0, D: 2, E: 4, F: 5, G: 7, A: 9, B: 11 };

export function parseChordPitches(symbol: string): Set<number> | null {
  const match = /^([A-G])([#b]?)(.*?)(?:\/([A-G])([#b]?))?$/.exec(symbol.trim());
  if (!match) return null;
  const [, letter, acc, rawQuality, bassLetter, bassAcc] = match;
  const root = (ROOT_OFFSETS[letter] + (acc === '#' ? 1 : acc === 'b' ? 11 : 0)) % 12;
  const quality = rawQuality.toLowerCase();
  const intervals = quality.startsWith('dim') ? [0, 3, 6]
    : quality.startsWith('aug') || quality.startsWith('+') ? [0, 4, 8]
    : quality.includes('sus2') ? [0, 2, 7]
    : quality.includes('sus4') || quality.includes('sus') ? [0, 5, 7]
    : quality === '5' ? [0, 7]
    : /^m(?!aj)/.test(quality) || quality.startsWith('-') ? [0, 3, 7]
    : [0, 4, 7];
  if (quality.includes('maj7') || quality.includes('△')) intervals.push(11);
  else if (quality.includes('dim7')) intervals.push(9);
  else if (quality.includes('7')) intervals.push(10);
  if (quality.includes('9')) intervals.push(2);
  if (quality.includes('6') && !quality.includes('16')) intervals.push(9);
  const pitches = new Set(intervals.map(step => (root + step) % 12));
  if (bassLetter) pitches.add((ROOT_OFFSETS[bassLetter] + (bassAcc === '#' ? 1 : bassAcc === 'b' ? 11 : 0)) % 12);
  return pitches;
}

export type GhostNote = Note & { sourceTrack: number; sourceClip: number; sourceNote: Note };

export function referenceNotes(tracks: { id: number; clips: Clip[] }[], trackId: number | null, target: Clip | null): GhostNote[] {
  if (!target || trackId === null) return [];
  const end = target.start + target.length;
  const notes: GhostNote[] = [];
  for (const track of tracks) {
    if (track.id === trackId) continue;
    for (const clip of track.clips) {
      if (clip.start >= end || clip.start + clip.length <= target.start) continue;
      for (const note of clip.notes) {
        const start = clip.start + note.start;
        const inside = Math.max(start, target.start);
        const length = Math.min(start + note.length, end) - inside;
        if (length > 0) notes.push({ ...note, start: inside - target.start, length, sourceTrack: track.id, sourceClip: clip.id, sourceNote: note });
      }
    }
  }
  return notes;
}

function line(ctx: CanvasRenderingContext2D, color: string, x1: number, y1: number, x2: number, y2: number, width = 1) {
  ctx.strokeStyle = color;
  ctx.lineWidth = width;
  ctx.beginPath();
  ctx.moveTo(x1, y1);
  ctx.lineTo(x2, y2);
  ctx.stroke();
}

function drawLoop(ctx: CanvasRenderingContext2D, palette: Palette, layout: RollLayout, range: LoopRange, clipStart: number) {
  const start = xAt(layout, range.start - clipStart);
  const end = xAt(layout, range.end - clipStart);
  if (end < layout.keyboardWidth || start > layout.width) return;
  const bottom = RULER_HEIGHT - 2;
  ctx.save();
  ctx.beginPath();
  ctx.rect(layout.keyboardWidth, 0, layout.width - layout.keyboardWidth, RULER_HEIGHT);
  ctx.clip();
  line(ctx, palette.blue, Math.max(start, layout.keyboardWidth), bottom, Math.min(end, layout.width), bottom, 2);
  for (const edge of [start, end]) {
    if (edge >= layout.keyboardWidth && edge <= layout.width) line(ctx, palette.blue, edge, bottom - 5, edge, bottom + 1, 4);
  }
  ctx.restore();
}

function drawNote(
  ctx: CanvasRenderingContext2D,
  palette: Palette,
  layout: RollLayout,
  note: Note,
  kind: 'normal' | 'selected' | 'original' | 'candidate' | 'ghost' | 'removed',
  showVelocity: boolean,
  drumMap?: Map<number, string>,
  hoverEdge: NoteEdge | null = null,
) {
  if (!visible(layout, note)) return;
  const { x, y, width, height } = noteBounds(layout, note);
  const filled = kind === 'candidate' || kind === 'selected';
  const hovered = hoverEdge !== null && (kind === 'normal' || filled);
  const velRatio = clamp(note.velocity / 127, 0.25, 1);
  if (filled) {
    ctx.fillStyle = kind === 'candidate' ? palette.blue : palette.blueDeep;
  } else if (kind === 'original') {
    ctx.fillStyle = palette.originalFill;
  } else if (kind === 'removed') {
    ctx.fillStyle = palette.removedFill;
  } else if (kind === 'ghost') {
    ctx.fillStyle = palette.ghost;
  } else {
    ctx.fillStyle = `rgb(${palette.noteRgb} / ${(0.48 + velRatio * 0.44).toFixed(2)})`;
  }
  ctx.beginPath();
  ctx.roundRect(x, y, width, height, 3);
  ctx.fill();
  if (kind === 'ghost') return;
  if (kind === 'original' || kind === 'removed') {
    ctx.setLineDash([3, 2]);
    ctx.lineWidth = 1.1;
    ctx.strokeStyle = kind === 'removed' ? palette.removed : palette.original;
    ctx.stroke();
    ctx.setLineDash([]);
  } else if (kind === 'normal' || filled) {
    ctx.lineWidth = hovered ? 1.4 : 0.8;
    ctx.strokeStyle = hovered ? palette.hoverNoteBorder : filled ? palette.blueDeep : palette.noteBorder;
    ctx.stroke();
    // 顶部细高光边与左侧起音锚点竖条，增强 DAW 音符块立体层次
    if (width >= 6 && height >= 6) {
      ctx.fillStyle = hovered ? 'rgb(255 255 255 / 32%)' : 'rgb(255 255 255 / 22%)';
      ctx.fillRect(x + 2, y + 1, Math.max(2, width - 4), 1);
      ctx.fillStyle = filled ? 'rgb(255 255 255 / 55%)' : 'rgb(255 255 255 / 32%)';
      ctx.fillRect(x + 1, y + 2, 2, Math.max(2, height - 4));
    }
    // 悬停音符时显示左右边缘拉伸抓手，悬停在边缘上时进一步强调
    if (hovered && width >= 10 && height >= 6) {
      const handleH = Math.max(3, height - 4);
      const handleY = y + (height - handleH) / 2;
      const leftActive = hoverEdge === 'left';
      const rightActive = hoverEdge === 'right';
      ctx.fillStyle = leftActive ? palette.selectedText : palette.resizeHandle;
      ctx.fillRect(x + 1.5, handleY, leftActive ? 2.5 : 1.5, handleH);
      ctx.fillStyle = rightActive ? palette.selectedText : palette.resizeHandle;
      ctx.fillRect(x + width - (rightActive ? 4 : 3), handleY, rightActive ? 2.5 : 1.5, handleH);
    }
  }
  if (width >= 16 && height >= 8) {
    ctx.save();
    ctx.font = drumMap ? '500 9.5px "Microsoft YaHei UI", sans-serif' : '600 9.5px Consolas, monospace';
    ctx.fillStyle = kind === 'candidate'
      ? palette.candidateText
      : kind === 'selected'
        ? palette.selectedText
        : kind === 'original'
          ? palette.subtle
          : palette.noteText;
    ctx.fillText(t(drumMap?.get(note.pitch) ?? pitchName(note.pitch)), x + 4, y + height / 2 + 0.5, width - 6);
    ctx.restore();
  }
  if (showVelocity && x >= layout.keyboardWidth) {
    const barX = x + 2.5;
    const barTop = velocityY(layout, note.velocity);
    const barBottom = velocityBottom(layout);
    const barColor = kind === 'removed' ? palette.removed : kind === 'original' ? palette.original : filled ? palette.blue : palette.note;
    ctx.strokeStyle = barColor;
    ctx.lineWidth = filled || hovered ? 2.6 : 2;
    ctx.lineCap = 'round';
    ctx.beginPath();
    ctx.moveTo(barX, barTop);
    ctx.lineTo(barX, barBottom);
    ctx.stroke();
    ctx.lineCap = 'butt';
    // 棒棒糖顶端圆点柄（Velocity Stalk），清晰标示力度顶点与抓手
    ctx.fillStyle = barColor;
    ctx.beginPath();
    ctx.arc(barX, barTop, filled || hovered ? 3.8 : 3, 0, Math.PI * 2);
    ctx.fill();
    if (filled || hovered) {
      ctx.strokeStyle = 'rgb(255 255 255 / 75%)';
      ctx.lineWidth = 1;
      ctx.stroke();
    }
  }
}

function drawDiffBadge(
  ctx: CanvasRenderingContext2D,
  palette: Palette,
  text: string,
  cx: number,
  cy: number,
  minX: number,
  maxX: number,
  minY: number,
) {
  ctx.save();
  ctx.font = '600 9.5px Consolas, monospace';
  const tw = ctx.measureText(text).width;
  const bw = tw + 8;
  const bh = 14;
  const bx = clamp(cx - bw / 2, minX + 2, maxX - bw - 2);
  const by = Math.max(minY + 2, cy - bh / 2);
  ctx.fillStyle = palette.pillBg;
  ctx.strokeStyle = palette.pillBorder;
  ctx.lineWidth = 1;
  ctx.beginPath();
  ctx.roundRect(bx, by, bw, bh, 3);
  ctx.fill();
  ctx.stroke();
  ctx.fillStyle = palette.blueDeep;
  ctx.textBaseline = 'middle';
  ctx.textAlign = 'left';
  ctx.fillText(text, bx + 4, by + bh / 2 + 0.5);
  ctx.restore();
}

export function controlPointAt(layout: RollLayout, point: Point, controller: MidiController, clip: Clip, step: number): MidiControlPoint {
  const x = tickAt(layout, point.x);
  const tick = clamp(Math.round((clip.start + x) / step) * step - clip.start,
    Math.max(0, Math.ceil(layout.start)), Math.min(clip.length - 1, Math.ceil(layout.end) - 1));
  const config = midiControllers[controller];
  const ratio = clamp((velocityBottom(layout) - point.y) / velocitySpan(layout), 0, 1);
  return { tick, value: config.pedal ? (ratio >= 0.5 ? 127 : 0) : Math.round(ratio * config.max) };
}

function controlY(layout: RollLayout, controller: MidiController, value: number) {
  const config = midiControllers[controller];
  const ratio = config.pedal ? Number(value >= 64) : value / config.max;
  return velocityBottom(layout) - velocitySpan(layout) * ratio;
}

export function hitControlPoint(layout: RollLayout, point: Point, controller: MidiController, values: MidiControlPoint[]) {
  let nearest: MidiControlPoint | undefined;
  let distance = 9;
  for (const value of values) {
    if (value.tick < layout.start || value.tick >= layout.end) continue;
    const nextDistance = Math.hypot(point.x - xAt(layout, value.tick), point.y - controlY(layout, controller, value.value));
    if (nextDistance < distance) {
      distance = nextDistance;
      nearest = value;
    }
  }
  return nearest;
}

function drawControlLane(ctx: CanvasRenderingContext2D, palette: Palette, layout: RollLayout, lane: NonNullable<PaintState['controlLane']>, clipStart: number) {
  const { controller, points, selected, original } = lane;
  const { max, initial, pedal } = midiControllers[controller];
  const { width, height, gridBottom, keyboardWidth, start, end, timeline, tickWidth } = layout;
  const ticks = pedal ? [[127, '踩下'], [0, '抬起']] as const : [[max, String(max)], [controller === 'pitch_bend' ? 8192 : 64, controller === 'pitch_bend' ? '8192' : '64'], [0, '0']] as const;
  ctx.font = '9.5px "Microsoft YaHei UI", sans-serif';
  ctx.textAlign = 'right';
  for (const [value, label] of ticks) {
    const y = controlY(layout, controller, value);
    line(ctx, palette.beat, keyboardWidth, y, width, y, 0.8);
    ctx.fillStyle = palette.subtle;
    ctx.fillText(t(label), keyboardWidth - 4, y, keyboardWidth - 8);
  }
  ctx.textAlign = 'left';
  const grid = (from: number, to: number) => {
    if (from >= to) return;
    const { start: origin, beat, bar } = meterAt(from, timeline);
    const step = tickWidth * beat >= 8 ? beat : bar;
    if (tickWidth * step < 4) return;
    for (let tick = origin + Math.ceil((from - origin) / step) * step; tick < to; tick += step) {
      const x = xAt(layout, tick - clipStart);
      line(ctx, (tick - origin) % bar === 0 ? palette.barLine : palette.beat, x, gridBottom + 1, x, height - 1);
    }
  };
  const segments = meterSegments(timeline);
  segments.forEach((segment, index) => grid(Math.max(clipStart + start, segment.start), Math.min(clipStart + end, segments[index + 1]?.start ?? Infinity)));
  ctx.save();
  ctx.beginPath();
  ctx.rect(keyboardWidth, gridBottom + 1, width - keyboardWidth, height - gridBottom - 1);
  ctx.clip();
  function draw(values: MidiControlPoint[], color: string, dashed: boolean) {
    let y = controlY(layout, controller, values.filter(point => point.tick < start).at(-1)?.value ?? initial);
    const visible = values.filter(point => point.tick >= start && point.tick < end);
    ctx.beginPath();
    ctx.moveTo(keyboardWidth, y);
    for (const point of visible) {
      const x = xAt(layout, point.tick);
      ctx.lineTo(x, y);
      y = controlY(layout, controller, point.value);
      ctx.lineTo(x, y);
    }
    ctx.lineTo(width, y);
    ctx.strokeStyle = color;
    ctx.lineWidth = 1.7;
    if (dashed) ctx.setLineDash([4, 3]);
    ctx.stroke();
    ctx.setLineDash([]);
    for (const point of visible) {
      ctx.beginPath();
      ctx.arc(xAt(layout, point.tick), controlY(layout, controller, point.value), !dashed && point.tick === selected ? 4.3 : 3, 0, Math.PI * 2);
      ctx.fillStyle = dashed ? palette.paper : color;
      ctx.fill();
      ctx.stroke();
    }
  }
  if (original) draw(original, palette.original, true);
  draw(points, palette.blueDeep, false);
  ctx.restore();
}

type PaintState = {
  clip: Clip; edits: CandidateEdit[]; focus: CandidateEdit | null; selected: ReadonlySet<number>;
  preview: Note[]; ghosts: Note[]; scale: ReadonlySet<number> | null; chords?: ChordSpan[]; step: number;
  marquee: { origin: Point; point: Point } | null;
  ramp?: { origin: Point; point: Point; shape: CurveShape };
  comparisonRole?: 'original' | 'candidate';
  drumMap?: Map<number, string>;
  controlLane?: { controller: MidiController; points: MidiControlPoint[]; selected: number | null; original?: MidiControlPoint[] };
  loopRange?: LoopRange | null;
  hover?: RollHover | null;
};

export function paintRoll(ctx: CanvasRenderingContext2D, layout: RollLayout, state: PaintState) {
  const palette = resolvePalette();
  const { width, height, gridTop, gridBottom, bottom, top, row, start, end, tickWidth, timeline, drumRows, rightPadding } = layout;
  const { clip, edits, focus, selected, preview, ghosts, scale, chords, step, marquee, ramp, comparisonRole, loopRange, drumMap, controlLane, hover } = state;
  const overview = timeline.barTicks * tickWidth < 20;
  const hasChordBand = gridTop > RULER_HEIGHT;
  const hoverPitch = hover && (hover.zone === 'keys' || hover.zone === 'grid') ? hover.pitch : null;
  ctx.fillStyle = palette.paper;
  ctx.fillRect(0, 0, width, height);
  // 标尺底色
  ctx.fillStyle = palette.blackRow;
  ctx.fillRect(0, 0, width, RULER_HEIGHT);
  // 独立 16px 浅色和弦带（完全隔离音符网格，防止和弦标签遮挡高音区音符）
  if (hasChordBand) {
    const bandHeight = gridTop - RULER_HEIGHT;
    ctx.fillStyle = palette.chordBandBg;
    ctx.fillRect(0, RULER_HEIGHT, width, bandHeight);
    ctx.font = '600 9.5px "Microsoft YaHei UI", sans-serif';
    ctx.textBaseline = 'middle';
    ctx.textAlign = 'right';
    ctx.fillStyle = palette.subtle;
    ctx.fillText(t('和弦'), layout.keyboardWidth - 5, RULER_HEIGHT + bandHeight / 2 + 0.5, layout.keyboardWidth - 8);
    ctx.textAlign = 'left';
    if (chords?.length) {
      ctx.save();
      ctx.beginPath();
      ctx.rect(layout.keyboardWidth, RULER_HEIGHT, width - layout.keyboardWidth, bandHeight);
      ctx.clip();
      for (const span of chords) {
        if (span.end <= start || span.start >= end) continue;
        const sx = Math.max(layout.keyboardWidth, xAt(layout, span.start));
        const ex = Math.min(width - rightPadding, xAt(layout, span.end));
        if (ex <= sx) continue;
        ctx.fillStyle = palette.chordBandFill;
        ctx.fillRect(sx, RULER_HEIGHT, ex - sx, bandHeight);
        line(ctx, palette.chordBandLine, sx, RULER_HEIGHT, sx, gridTop, 0.9);
        if (ex - sx >= 22) {
          ctx.fillStyle = palette.blue;
          ctx.font = '600 10px Consolas, monospace';
          ctx.fillText(span.label, sx + 4, RULER_HEIGHT + bandHeight / 2 + 0.5, ex - sx - 6);
        }
      }
      ctx.restore();
    }
    line(ctx, palette.chordBandLine, 0, gridTop, width, gridTop, 1);
  }
  // 琴键底色与右分割线
  ctx.fillStyle = palette.whiteKey;
  ctx.fillRect(0, gridTop, layout.keyboardWidth, gridBottom - gridTop);
  ctx.font = '10.5px Consolas, monospace';
  ctx.textBaseline = 'middle';
  ctx.textAlign = 'left';
  const rowCount = drumRows?.length ?? top - bottom + 1;
  for (let index = 0; index < rowCount; index++) {
    const pitch = drumRows?.[index] ?? top - index;
    const y = gridTop + index * row;
    const mod = pitch % 12;
    const black = [1, 3, 6, 8, 10].includes(mod);
    const drum = drumMap?.get(pitch);
    const isHoverRow = hoverPitch === pitch;
    ctx.fillStyle = drumRows ? (index % 2 ? palette.blackRow : palette.paper) : scale?.has(mod) ? palette.inScale : black ? palette.blackRow : palette.paper;
    if (!overview || scale?.has(mod)) {
      ctx.globalAlpha = drumRows || scale?.has(mod) ? 1 : .5;
      ctx.fillRect(layout.keyboardWidth, y, width - layout.keyboardWidth, row);
      ctx.globalAlpha = 1;
    }
    if (isHoverRow) {
      ctx.fillStyle = palette.hoverRow;
      ctx.fillRect(layout.keyboardWidth, y, width - layout.keyboardWidth, row);
    }
    if (drumRows) {
      ctx.fillStyle = isHoverRow ? palette.hoverKey : (index % 2 ? palette.blackRow : palette.paper);
      ctx.fillRect(0, y, layout.keyboardWidth, row);
      line(ctx, palette.rowLine, 0, y, width, y, 0.7);
      if (row >= 7) {
        const font = Math.min(12, row - 1);
        ctx.fillStyle = isHoverRow ? palette.blue : palette.subtle;
        ctx.font = `${font}px Consolas, monospace`;
        ctx.fillText(String(pitch), 6, y + row / 2);
        ctx.fillStyle = isHoverRow ? palette.blue : palette.ink;
        ctx.font = `${isHoverRow ? '600 ' : ''}${font}px "Microsoft YaHei UI", sans-serif`;
        ctx.fillText(t(drum ?? pitchName(pitch)), 30, y + row / 2, layout.keyboardWidth - 34);
      }
      continue;
    }
    if (isHoverRow) {
      ctx.fillStyle = palette.hoverKey;
      ctx.fillRect(0, y, layout.keyboardWidth, row);
    }
    if (black) {
      ctx.fillStyle = isHoverRow ? palette.hoverKeyBlack : palette.blackKey;
      ctx.beginPath();
      ctx.roundRect(0, y + 1, 24, Math.max(2, row - 2), [0, 2, 2, 0]);
      ctx.fill();
    } else if (mod === 0 || mod === 5) {
      line(ctx, palette.keyBorder, 0, y + row, layout.keyboardWidth, y + row, 0.8);
    }
    if (!overview || mod === 11) line(ctx, mod === 11 ? palette.beat : palette.rowLine, layout.keyboardWidth, y, width, y, mod === 11 ? 1 : 0.7);
    if ((row >= 5 ? [0, 5, 9].includes(mod) : mod === 0) || isHoverRow || pitch === focus?.before?.pitch || pitch === focus?.after?.pitch) {
      ctx.fillStyle = isHoverRow ? palette.blue : mod === 0 ? palette.ink : palette.subtle;
      ctx.font = mod === 0 || isHoverRow ? '600 10px Consolas, monospace' : '10px Consolas, monospace';
      ctx.fillText(pitchName(pitch), 27, y + row / 2, layout.keyboardWidth - 29);
    }
  }
  if (!drumRows && chords?.length) {
    ctx.save();
    ctx.beginPath();
    ctx.rect(layout.keyboardWidth, gridTop, width - layout.keyboardWidth, gridBottom - gridTop);
    ctx.clip();
    for (const span of chords) {
      if (span.end <= start || span.start >= end) continue;
      const sx = Math.max(layout.keyboardWidth, xAt(layout, span.start));
      const ex = Math.min(width - rightPadding, xAt(layout, span.end));
      if (ex <= sx) continue;
      ctx.fillStyle = palette.chordTone;
      for (let index = 0; index < rowCount; index++) {
        const pitch = top - index;
        if (span.pitches.has(pitch % 12)) {
          ctx.fillRect(sx, gridTop + index * row, ex - sx, row);
        }
      }
    }
    ctx.restore();
  }
  line(ctx, palette.barLine, layout.keyboardWidth, 0, layout.keyboardWidth, height, 1);

  ctx.font = '10.5px Consolas, monospace';
  const first = clip.start + start;
  const last = clip.start + end;
  function gridLines(from: number, to: number, origin: number, unit: number, color: string, label: boolean, bar: number, strokeWidth = 1) {
    for (let time = origin + Math.ceil((from - origin) / unit) * unit; time < to; time += unit) {
      const x = xAt(layout, time - clip.start);
      line(ctx, color, x, gridTop, x, height, strokeWidth);
      if (label && x + 24 < width - rightPadding) {
        const isBar = (time - origin) % bar === 0;
        ctx.fillStyle = isBar ? palette.ink : palette.subtle;
        ctx.font = isBar ? '600 11px Consolas, monospace' : '11px Consolas, monospace';
        ctx.fillText(beatPosition(time, timeline), x + 4, RULER_HEIGHT / 2);
      }
    }
  }
  if (!overview && step > 1 && tickWidth * step >= 8) gridLines(first, last, 0, step, palette.subdivision, false, 1, 0.8);
  function meterLines(from: number, to: number) {
    if (from >= to) return;
    const { start: origin, beat, bar } = meterAt(from, timeline);
    if (tickWidth * beat >= 5) gridLines(from, to, origin, beat, palette.beat, tickWidth * beat >= 40, bar, 0.9);
    const stride = rulerStep(tickWidth * bar);
    if (stride > 1 && tickWidth * bar >= 20) gridLines(from, to, origin, bar, palette.beat, false, bar, 0.75);
    const offset = (stride - (barNumber(origin,timeline)-1) % stride) % stride;
    gridLines(from, to, origin + offset * bar, bar * stride, palette.barLine, tickWidth * beat < 40, bar, 1.2);
  }
  const segments = meterSegments(timeline);
  segments.forEach((segment, index) => meterLines(Math.max(first, segment.start), Math.min(last, segments[index + 1]?.start ?? Infinity)));
  line(ctx, palette.barLine, 0, RULER_HEIGHT, width, RULER_HEIGHT, 1);
  if (loopRange) drawLoop(ctx, palette, layout, loopRange, clip.start);

  // 力度区背景与清晰三档刻度（顶部留白 9px，刻度右对齐琴键右缘留 4px）
  ctx.fillStyle = palette.blackRow;
  ctx.fillRect(0, gridBottom, width, height - gridBottom);
  line(ctx, palette.barLine, 0, gridBottom, width, gridBottom, 1);
  line(ctx, palette.barLine, layout.keyboardWidth, gridBottom, layout.keyboardWidth, height, 1);
  if (controlLane) {
    drawControlLane(ctx, palette, layout, controlLane, clip.start);
  } else {
    ctx.fillStyle = palette.subtle;
    ctx.font = '600 10px "Microsoft YaHei UI", sans-serif';
    ctx.textAlign = 'left';
    const velocityLabel = t('力度');
    ctx.fillText(velocityLabel === 'Velocity' ? 'Vel' : velocityLabel, 4, gridBottom + (height - gridBottom) / 2, 24);
    ctx.font = '11px Consolas, monospace';
    ctx.textAlign = 'right';
    for (const velocity of [127, 64, 0]) {
      const y = velocityY(layout, velocity);
      line(ctx, palette.beat, layout.keyboardWidth, y, width, y, 0.8);
      ctx.fillStyle = palette.subtle;
      ctx.fillText(String(velocity), layout.keyboardWidth - 4, y);
    }
    ctx.textAlign = 'left';
  }

  ctx.save();
  ctx.beginPath();
  ctx.rect(layout.keyboardWidth, gridTop, width - layout.keyboardWidth, height - gridTop);
  ctx.clip();
  ctx.font = '10px Consolas, monospace';
  const changes = comparisonRole === 'candidate'
    ? new Map(edits.flatMap(edit => edit.deleted ? [] : [[edit.after.id, 'candidate'] as const]))
    : new Map(edits.flatMap(edit => edit.before ? [[edit.before.id, edit.deleted ? 'removed' : 'original'] as const] : []));
  const previewById = new Map(preview.map(note => [note.id, note]));
  // 远景每两像素保留力度的最大和最小值，命中与写入仍按原始音符计算。
  const columns = overview && !controlLane ? new Map<number, [number, number]>() : null;
  function velocityDetail(note: Note) {
    if (!columns) return !controlLane;
    if (note.start < start || note.start >= end) return false;
    const x = Math.floor(xAt(layout, note.start) / 2) * 2 + 1;
    const range = columns.get(x);
    if (range) {
      range[0] = Math.min(range[0], note.velocity);
      range[1] = Math.max(range[1], note.velocity);
    } else columns.set(x, [note.velocity, note.velocity]);
    return false;
  }
  const hoveredNoteId = hover?.noteId ?? null;
  const hoveredEdge = hover?.edge ?? null;
  for (const note of ghosts) drawNote(ctx, palette, layout, note, 'ghost', !controlLane, drumMap);
  for (const note of clip.notes) {
    drawNote(
      ctx,
      palette,
      layout,
      previewById.get(note.id) ?? note,
      changes.get(note.id) ?? (selected.has(note.id) ? 'selected' : 'normal'),
      velocityDetail(previewById.get(note.id) ?? note),
      drumMap,
      hoveredNoteId === note.id ? hoveredEdge : null,
    );
  }
  for (const note of preview) {
    if (note.id === 0) drawNote(ctx, palette, layout, note, 'selected', velocityDetail(note), drumMap);
  }
  const badgeMaxX = width - Math.max(2, rightPadding);
  for (const edit of comparisonRole ? [] : edits) {
    if (edit.deleted) continue;
    drawNote(ctx, palette, layout, edit.after, 'candidate', velocityDetail(edit.after), drumMap);
    if (!edit.before || edit.before.pitch === edit.after.pitch) continue;
    if (!visible(layout, edit.before) || !visible(layout, edit.after)) continue;
    const from = noteBounds(layout, edit.before);
    const to = noteBounds(layout, edit.after);
    const x = Math.min(badgeMaxX - 2, to.x + to.width + 4);
    const y = to.y + to.height / 2;
    const direction = Math.sign(y - (from.y + from.height / 2));
    line(ctx, palette.blue, x, from.y + from.height / 2, x, y, 1.3);
    line(ctx, palette.blue, x, y, x - 3, y - 3 * direction, 1.3);
    line(ctx, palette.blue, x, y, x + 3, y - 3 * direction, 1.3);
    drawDiffBadge(ctx, palette, `${pitchName(edit.before.pitch)}→${pitchName(edit.after.pitch)}`, to.x + to.width / 2, to.y - 8, layout.keyboardWidth, badgeMaxX, gridTop);
  }
  if (columns) {
    ctx.fillStyle = palette.blue;
    for (const [x, [low, high]] of columns) {
      const y = velocityY(layout, high);
      ctx.fillRect(x, y, 1.5, Math.max(2, velocityY(layout, low) - y));
    }
  }
  const focusedNote = comparisonRole === 'original' ? focus?.before
    : focus?.deleted ? (comparisonRole ? null : focus.before) : focus?.after;
  if (focusedNote && visible(layout, focusedNote)) {
    const { x, y, width: noteWidth, height: noteHeight } = noteBounds(layout, focusedNote);
    ctx.lineWidth = 2;
    ctx.strokeStyle = focus?.deleted ? palette.removed : palette.focus;
    ctx.beginPath();
    ctx.roundRect(x - 2, y - 2, noteWidth + 4, noteHeight + 4, 4);
    ctx.stroke();
    if (focus && (comparisonRole || focus.deleted || !focus.before || focus.before.pitch === focus.after.pitch)) {
      const before = focus.before;
      const after = focus.after;
      const badge = focus.deleted ? '−' : !before ? '+' : [
        before.pitch !== after.pitch && pitchName(before.pitch) + '→' + pitchName(after.pitch),
        before.start !== after.start && '↔ ' + (after.start - before.start),
        before.length !== after.length && 'Δt ' + (after.length - before.length),
        before.velocity !== after.velocity && 'V ' + before.velocity + '→' + after.velocity,
      ].filter(Boolean).join('  ');
      if (badge) drawDiffBadge(ctx, palette, badge, x + noteWidth / 2, y - 10, layout.keyboardWidth, badgeMaxX, gridTop);
    }
  }
  if (ramp) {
    const { origin, point, shape } = ramp;
    const y = velocityY(layout, velocityAt(layout, origin.y));
    const dy = velocityY(layout, velocityAt(layout, point.y)) - y;
    ctx.beginPath();
    ctx.moveTo(origin.x, y);
    for (let i = 1; i <= 32; i++) {
      ctx.lineTo(origin.x + (point.x - origin.x) * i / 32, y + dy * curveRatio(shape, i / 32));
    }
    ctx.strokeStyle = palette.blue;
    ctx.lineWidth = 1.5;
    ctx.stroke();
  }
  if (marquee) {
    const box = area(marquee.origin, marquee.point);
    const topY = Math.max(layout.gridTop, box.y);
    const bottom = Math.min(layout.gridBottom, box.y + box.height);
    if (bottom > topY) {
      ctx.fillStyle = palette.selection;
      ctx.fillRect(box.x, topY, box.width, bottom - topY);
      ctx.strokeStyle = palette.blue;
      ctx.lineWidth = 1;
      ctx.strokeRect(box.x, topY, box.width, bottom - topY);
    }
  }
  ctx.restore();
}

const thumbnails = new WeakMap<Clip['notes'], string>();
export function notePath(notes: Clip['notes']) {
  const saved = thumbnails.get(notes);
  if (saved !== undefined) return saved;
  let low = 127;
  let high = 0;
  for (const note of notes) {
    low = Math.min(low, note.pitch);
    high = Math.max(high, note.pitch);
  }
  const span = Math.max(12, high - low);
  const path = notes.map(n => `M${n.start} ${17 - Math.round((n.pitch - low) * 16 / span)}h${n.length}`).join('');
  thumbnails.set(notes, path);
  return path;
}
