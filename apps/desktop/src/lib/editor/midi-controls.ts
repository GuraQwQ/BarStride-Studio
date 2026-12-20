import type { MidiControlEvent, MidiControlPoint, MidiController } from '../studio';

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
