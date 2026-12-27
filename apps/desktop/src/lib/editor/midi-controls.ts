import type { Clip, MidiControlEvent, MidiControlPoint, MidiController } from '../studio';

export const midiControllers: Record<MidiController, { label: string; max: number; initial: number; pedal: boolean }> = {
  ...Object.fromEntries(Array.from({length:120}, (_,n) => ['cc' + n, {
    label: 'CC' + n, max:127, initial:0, pedal:n >= 64 && n <= 69
  }])) as Record<`cc${number}`, {label:string; max:number; initial:number; pedal:boolean}>,
  cc64: { label: '延音踏板 · CC64', max: 127, initial: 0, pedal: true },
  cc67: { label: '弱音踏板 · CC67', max: 127, initial: 0, pedal: true },
  cc1: { label: '调制 · CC1', max: 127, initial: 0, pedal: false },
  cc11: { label: '表情 · CC11', max: 127, initial: 127, pedal: false },
  program: {label:'音色切换 · Program',max:127,initial:0,pedal:false},
  pitch_bend: { label: '弯音', max: 16383, initial: 8192, pedal: false },
};

export const midiControllerIds = Object.keys(midiControllers) as MidiController[];

export const curveShapes = [['linear', '线性'], ['in', '先慢后快'], ['out', '先快后慢']] as const;
export type CurveShape = typeof curveShapes[number][0];
export type Brush = CurveShape | 'free';

export function curveRatio(shape: CurveShape, t: number) {
  return shape === 'in' ? t * t : shape === 'out' ? t * (2 - t) : t;
}

// MIDI 播放保持上次取值，拖动时按可见时长采样，保留笔划两端和范围外的事件。
export function drawSegment(points: MidiControlPoint[], from: MidiControlPoint, to: MidiControlPoint, brush: Brush, span: number) {
  const distance = to.tick - from.tick;
  const samples = Math.ceil(Math.abs(distance) / Math.max(1, Math.round(span / 192)));
  const count = Math.min(Math.abs(distance), 128, brush === 'free' ? samples : Math.max(16, samples));
  const low = Math.min(from.tick, to.tick);
  const high = Math.max(from.tick, to.tick);
  const result = points.filter(p => p.tick < low || p.tick > high);
  for (let i = 0; i < count; i++) {
    const ratio = curveRatio(brush === 'free' ? 'linear' : brush, i / count);
    result.push({ tick: from.tick + Math.round(distance * i / count), value: Math.round(from.value + (to.value - from.value) * ratio) });
  }
  result.push(to);
  return result.sort((a, b) => a.tick - b.tick);
}

export const dimensions = [['pressure', '压力', 0, 127], ['slide', '滑动', 0, 127], ['bend_cents', '弯音分', -4800, 4800]] as const;
export type Dimension = typeof dimensions[number][0];
type Expression = NonNullable<Clip['expression']>[number];
export const neutral: Expression = { lift: 64, points: [{ tick: 0, pressure: 0, slide: 64, bend_cents: 0 }] };

export function dimensionPoints(expression: Expression, axis: Dimension) {
  return expression.points.filter((p, i, points) => !i || p[axis] !== points[i - 1][axis])
    .map(p => ({ tick: p.tick, value: p[axis] }));
}

// 每个维度单独编辑，写回时按事件时间合并。短音上同刻的值以后一个为准，起点保持不变。
export function mergeExpression(base: Expression, changes: Partial<Record<Dimension, MidiControlPoint[]>>, sourceLength: number, length: number) {
  if (!Object.keys(changes).length) return base.points;
  const events = new Map<number, Partial<Expression['points'][number]>>();
  for (const [axis] of dimensions) {
    const source = changes[axis];
    const points = source ?? dimensionPoints(base, axis);
    for (const p of points) {
      const tick = source && p.tick ? Math.max(1, Math.round(p.tick * (length - 1) / (sourceLength - 1))) : p.tick;
      if (tick >= length) continue;
      const event = events.get(tick) ?? {};
      event[axis] = p.value;
      events.set(tick, event);
    }
  }
  let held = base.points[0];
  return [...events.keys()].sort((a, b) => a - b).map(tick => held = { ...held, ...events.get(tick), tick });
}

export const describeControlValue = (controller: MidiController, value: number) =>
  midiControllers[controller].pedal ? `${value >= 64 ? '踩下' : '抬起'}（${value}）` : String(value);

export function takeControlPoints(events: MidiControlEvent[] | undefined, controller: MidiController): MidiControlPoint[] {
  return (events ?? []).filter(event => event.controller === controller);
}

export function replaceControlPoint(points: MidiControlPoint[], previous: number | null, next?: MidiControlPoint) {
  const after = points.filter(point => point.tick !== previous && point.tick !== next?.tick);
  if (next) after.push(next);
  return after.sort((a, b) => a.tick - b.tick);
}

export function compareControlPoints(before: MidiControlPoint[], after: MidiControlPoint[]) {
  const old = new Map(before.map(point => [point.tick, point.value]));
  const next = new Map(after.map(point => [point.tick, point.value]));
  return [...new Set([...old.keys(), ...next.keys()])].sort((a, b) => a - b)
    .flatMap(tick => old.get(tick) === next.get(tick) ? [] : [{ tick, before: old.get(tick), after: next.get(tick) }]);
}
