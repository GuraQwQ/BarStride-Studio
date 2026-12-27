import { createContext, onDestroy, untrack } from 'svelte';
import { millisecondsAt, tickAtMilliseconds, type Timeline, type Transport } from './studio';

interface Display {
  tick: number;
  follow: boolean;
  paused: boolean;
  playing: boolean;
  ratio: number;
}

const [getDisplay, setDisplay] = createContext<Display>();
export { getDisplay as useDisplay };

// 只供绘制。定位、编辑和录音始终使用引擎回执的 tick。
export function playbackDisplay(read: () => { transport: Transport; timeline: Timeline; end: number; visible: boolean }) {
  const display = $state<Display>({ tick: 0, follow: true, paused: false, playing: false, ratio: window.devicePixelRatio });
  setDisplay(display);
  let previous = -1;
  let sampled = 0, source = 0, offset = 0;
  function projected(now: number) {
    const elapsed = Math.max(0, now - sampled);
    return source + Math.min(75, elapsed) + offset * Math.max(0, 1 - elapsed / 45);
  }
  $effect(() => {
    const { transport, timeline, end, visible } = read();
    const { tick, playing, countingIn } = transport;
    display.playing = playing;
    if (!playing) display.paused = false;
    if (!visible || !playing || countingIn) {
      previous = -1;
      display.tick = tick;
      return;
    }
    if (tick !== previous) {
      const now = performance.now();
      const next = millisecondsAt(tick, timeline);
      // 同一时刻比较两次采样，避免把上一帧到回执之间的正常推进当作偏差。
      const error = projected(now) - next;
      const jump = previous < 0 || tick < previous || Math.abs(error) > 32;
      offset = jump ? 0 : error;
      sampled = now;
      source = next;
      previous = tick;
      if (jump) display.tick = tick;
    }
    let frame = 0;
    function advance() {
      const now = performance.now();
      const next = tickAtMilliseconds(projected(now), timeline);
      display.tick = Math.max(display.tick, Math.min(next, Math.max(tick, end)));
      if (now - sampled < 75) frame = requestAnimationFrame(advance);
    }
    frame = requestAnimationFrame(advance);
    return () => cancelAnimationFrame(frame);
  });
  return display;
}

export function followOffset(left: number, span: number, position: number, length: number) {
  if (position >= left && position < left + span * .9) return left;
  return Math.max(0, Math.min(length - span, position - span * .18));
}

export function meterDb(gain: number) {
  return gain > 0 ? Math.max(-60, Math.min(6, 20 * Math.log10(gain))) : -60;
}

// 上升直接取样，回落按经过的时间计算。峰值保持和过载读数独立于回落。
export function meterEnvelope(input: () => number) {
  let level = $state(-60);
  let target = -60, last = 0, frame = 0;
  function release(time: number) {
    frame = 0;
    if (time - last >= 15) {
      level = Math.max(target, level - (time - last) * .036);
      last = time;
    }
    if (level > target) frame = requestAnimationFrame(release);
  }
  $effect(() => {
    target = meterDb(input());
    if (target >= untrack(() => level)) {
      level = target;
      if (frame) cancelAnimationFrame(frame);
      frame = 0;
    } else if (!frame) {
      last = performance.now();
      frame = requestAnimationFrame(release);
    }
  });
  onDestroy(() => cancelAnimationFrame(frame));
  return () => level;
}
