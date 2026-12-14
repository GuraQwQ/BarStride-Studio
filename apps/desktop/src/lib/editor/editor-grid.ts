import { lastAt, meterAt, meterSegments } from '../studio';
import type { Timeline } from '../studio';

export const clamp = (value: number, low: number, high: number) => Math.min(high, Math.max(low, value));
export const roundDelta = (value: number) => Math.sign(value) * Math.round(Math.abs(value));

export type GridUnit = 'bar' | 'beat';

const gridOffset = (meter: ReturnType<typeof meterAt>, unit: GridUnit) => unit === 'bar' ? meter.firstBar - 1 : meter.firstBeat;

export function gridPosition(tick: number, unit: GridUnit, timeline: Timeline): number {
  const meter = meterAt(tick, timeline);
  const index = Math.floor((tick - meter.start) / meter[unit]);
  const start = meter.start + index * meter[unit];
  const width = Math.min(meter[unit], meter.end - start);
  return gridOffset(meter, unit) + index + (tick - start) / width;
}

export function gridTick(position: number, unit: GridUnit, timeline: Timeline): number {
  const meters = meterSegments(timeline);
  const meter = lastAt(meters, position, segment => gridOffset(segment, unit)) ?? meters[0];
  const local = position - gridOffset(meter, unit);
  const index = Math.floor(local);
  const start = meter.start + index * meter[unit];
  const width = Math.min(meter[unit], meter.end - start);
  return Math.round(start + (local - index) * width);
}

// 参考 Sawdust（MIT）的 GridRebase（37710b6/src/model.zig）；切换时用已显示结果重新设定锚点。
export class DragSnap<Step extends number | GridUnit = number> {
  private anchor = 0;
  private base = 0;
  private lastPointer = 0;
  private lastValue = 0;

  constructor(private step: Step) {}

  update(pointer: number, step: Step, snapDelta?: (base: number, raw: number) => number): number {
    if (step !== this.step) {
      this.anchor = this.lastPointer;
      this.base = this.lastValue;
      this.step = step;
    }
    this.lastPointer = pointer;
    const raw = pointer - this.anchor;
    const width = typeof step === 'number' ? step : 1;
    this.lastValue = this.base + (snapDelta ? snapDelta(this.base, raw) : roundDelta(raw / width) * width);
    return this.lastValue;
  }
}
