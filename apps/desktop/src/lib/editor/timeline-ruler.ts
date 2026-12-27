import { clamp } from './editor-grid';

// 每隔 2 的幂个小节编号，切换倍率时保持第 1、65 等锚点。
export function rulerStep(barPixels: number) {
  return barPixels >= 32 ? 1 : 2 ** Math.ceil(Math.log2(40 / Math.max(0.001, barPixels)));
}

export type LoopRange = { start: number; end: number };

const seekIntervalMs = 80;

export function loopHandle(range: LoopRange | null, tick: number, tickPerPixel: number, visible: LoopRange): 'left' | 'right' | null {
  if (!range) return null;
  const tolerance = 7 * tickPerPixel;
  const left = range.start >= visible.start && range.start <= visible.end ? Math.abs(range.start - tick) : Infinity;
  const right = range.end >= visible.start && range.end <= visible.end ? Math.abs(range.end - tick) : Infinity;
  if (Math.min(left, right) > tolerance) return null;
  return left <= right ? 'left' : 'right';
}

export class RulerDrag {
  private lastSeekTick: number | null = null;
  private lastSeekTime = -Infinity;

  constructor(
    readonly pointerId: number,
    readonly mode: 'seek' | 'range' | 'left' | 'right',
    private origin: number,
    private range: LoopRange | null,
    private bounds: LoopRange,
  ) {}

  update(tick: number, time: number, seek: (tick: number) => void, finish = false): LoopRange | null {
    const next = Math.round(clamp(tick, this.bounds.start, this.bounds.end));
    if (this.mode === 'seek') {
      if (next !== this.lastSeekTick && (finish || time - this.lastSeekTime >= seekIntervalMs)) {
        this.lastSeekTick = next;
        this.lastSeekTime = time;
        seek(next);
      }
      return null;
    }
    if (this.mode === 'range') {
      const origin = Math.round(clamp(this.origin, this.bounds.start, this.bounds.end));
      return next === origin ? null : { start: Math.min(origin, next), end: Math.max(origin, next) };
    }
    if (!this.range) return null;
    const { start, end } = this.range;
    // 抓在柄的任意位置时，以按下点为锚，避免边界在按下时跳动。
    const delta = Math.round(tick - this.origin);
    const result = this.mode === 'left'
      ? { start: clamp(start + delta, this.bounds.start, Math.min(end - 1, this.bounds.end)), end }
      : { start, end: clamp(end + delta, Math.max(start + 1, this.bounds.start), this.bounds.end) };
    return result.start === start && result.end === end ? null : result;
  }
}
