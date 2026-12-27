import { t } from '../i18n.svelte';

export interface HintSpec {
  title: string;
  detail?: string;
  shortcut?: string;
  badge?: string;
}

export interface HintPopover extends HintSpec {
  rect: { left: number; top: number; right: number; bottom: number; width: number; height: number };
}

class HintStore {
  delay = 520;
  /** 状态栏边角即时提示：鼠标移入或键盘聚焦立刻生效，零遮挡 */
  active = $state<HintSpec | null>(null);
  /** Photoshop 风格延时浮窗：同一控件悬停超过阈值后弹出 */
  popover = $state<HintPopover | null>(null);

  private owner: HTMLElement | null = null;
  private timer: ReturnType<typeof setTimeout> | undefined;

  enter(node: HTMLElement, spec: HintSpec, showPopover = true) {
    this.clearTimer();
    this.owner = node;
    this.active = spec;
    this.popover = null;
    if (!showPopover) return;
    this.timer = setTimeout(() => {
      if (this.owner !== node || !node.isConnected) return;
      const box = node.getBoundingClientRect();
      if (box.width === 0 && box.height === 0) return;
      this.popover = {
        ...spec,
        rect: { left: box.left, top: box.top, right: box.right, bottom: box.bottom, width: box.width, height: box.height },
      };
    }, this.delay);
  }

  update(node: HTMLElement, spec: HintSpec | null) {
    if (this.owner !== node) return;
    if (!spec) {
      this.leave(node);
      return;
    }
    this.active = spec;
    if (this.popover) {
      this.popover = { ...this.popover, ...spec };
    }
  }

  leave(node?: HTMLElement) {
    if (node && this.owner !== node) return;
    this.clearTimer();
    this.owner = null;
    this.active = null;
    this.popover = null;
  }

  dismissPopover() {
    this.clearTimer();
    this.popover = null;
  }

  private clearTimer() {
    if (this.timer !== undefined) {
      clearTimeout(this.timer);
      this.timer = undefined;
    }
  }
}

export const hintStore = new HintStore();

function normalize(input: string | HintSpec | null | undefined): HintSpec | null {
  if (!input) return null;
  return typeof input === 'string' ? { title: input } : input;
}

/**
 * Svelte Action：为任意图标按钮或专业控件赋予
 * 1) 底部边角即时说明（不遮挡画布）
 * 2) 悬停 520ms 后的 Photoshop 风格友好提示卡
 */
export function hint(node: HTMLElement, input: string | HintSpec | null | undefined) {
  let spec = normalize(input);
  const describe = () => {
    const text = spec && [spec.detail ? t(spec.detail) : '', spec.shortcut].filter(Boolean).join(' · ');
    if (text) node.setAttribute('aria-description',text);
    else node.removeAttribute('aria-description');
  };
  $effect(describe);

  const onEnter = () => { if (spec) hintStore.enter(node, spec, true); };
  const onLeave = () => { hintStore.leave(node); };
  const onFocus = () => { if (spec) hintStore.enter(node, spec, node.matches(':focus-visible')); };
  const onDown = () => { hintStore.dismissPopover(); };

  node.addEventListener('pointerenter', onEnter);
  node.addEventListener('pointerleave', onLeave);
  node.addEventListener('pointerdown', onDown);
  node.addEventListener('focus', onFocus);
  node.addEventListener('blur', onLeave);

  return {
    update(next: string | HintSpec | null | undefined) {
      spec = normalize(next);
      describe();
      hintStore.update(node, spec);
    },
    destroy() {
      hintStore.leave(node);
      node.removeAttribute('aria-description');
      node.removeEventListener('pointerenter', onEnter);
      node.removeEventListener('pointerleave', onLeave);
      node.removeEventListener('pointerdown', onDown);
      node.removeEventListener('focus', onFocus);
      node.removeEventListener('blur', onLeave);
    },
  };
}
