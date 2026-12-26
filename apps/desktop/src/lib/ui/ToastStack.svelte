<script module lang="ts">
  export type ToastTone = 'info' | 'success' | 'warning' | 'error';

  export interface ToastItem {
    id: string;
    message: string;
    detail?: string;
    tone: ToastTone;
    /** 自动淡出时长（毫秒），0 表示不自动消失 */
    duration: number;
    dismissible: boolean;
  }

  export interface ToastOptions {
    tone?: ToastTone;
    detail?: string;
    duration?: number;
    dismissible?: boolean;
    /** 同类快速连续触发时原地刷新倒计时，避免重复堆叠 */
    dedupeKey?: string;
  }

  interface ToastRecord extends ToastItem {
    dedupeKey?: string;
    remainingMs: number;
    startedAt: number | null;
    paused: boolean;
    timer?: ReturnType<typeof setTimeout>;
  }

  const DEFAULT_DURATION_MS = 2200;
  const MAX_STACK_SIZE = 2;
  const RESUME_MIN_MS = 360;

  class ToastStore {
    private records = $state<ToastRecord[]>([]);
    private nextSeq = 1;

    get items(): ToastItem[] {
      return this.records;
    }

    push(message: string, options: ToastOptions = {}): string {
      const text = message.trim();
      if (!text) return '';
      const tone: ToastTone = options.tone ?? 'info';
      const detail = options.detail?.trim() || undefined;
      const duration = options.duration ?? (tone === 'error' ? 0 : DEFAULT_DURATION_MS);
      const dismissible = options.dismissible ?? (tone === 'error');
      const dedupeKey = options.dedupeKey;

      const existing = this.records.find((item) =>
        dedupeKey
          ? item.dedupeKey === dedupeKey
          : item.tone === tone && item.message === text && item.detail === detail
      );
      if (existing) {
        this.clearTimer(existing);
        existing.message = text;
        existing.detail = detail;
        existing.tone = tone;
        existing.duration = duration;
        existing.dismissible = dismissible;
        existing.remainingMs = duration;
        if (!existing.paused && duration > 0) {
          this.armTimer(existing);
        }
        return existing.id;
      }

      const record: ToastRecord = {
        id: `toast-${this.nextSeq++}`,
        message: text,
        detail,
        tone,
        duration,
        dismissible,
        dedupeKey,
        remainingMs: duration,
        startedAt: null,
        paused: false,
      };

      while (this.records.length >= MAX_STACK_SIZE) {
        const dropIndex = this.records.findIndex((item) => item.tone !== 'error');
        const index = dropIndex >= 0 ? dropIndex : 0;
        const [removed] = this.records.splice(index, 1);
        if (removed) this.clearTimer(removed);
      }

      this.records.push(record);
      if (duration > 0) this.armTimer(record);
      return record.id;
    }

    info(message: string, options?: Omit<ToastOptions, 'tone'>) {
      return this.push(message, { ...options, tone: 'info' });
    }

    success(message: string, options?: Omit<ToastOptions, 'tone'>) {
      return this.push(message, { ...options, tone: 'success' });
    }

    warning(message: string, options?: Omit<ToastOptions, 'tone'>) {
      return this.push(message, { ...options, tone: 'warning' });
    }

    error(message: string, options?: Omit<ToastOptions, 'tone'>) {
      return this.push(message, { ...options, tone: 'error', duration: options?.duration ?? 0, dismissible: true });
    }

    pause(id: string) {
      const record = this.records.find((item) => item.id === id);
      if (!record || record.paused || record.duration <= 0) return;
      if (record.startedAt !== null) {
        record.remainingMs = Math.max(0, record.remainingMs - (Date.now() - record.startedAt));
      }
      this.clearTimer(record);
      record.paused = true;
    }

    resume(id: string) {
      const record = this.records.find((item) => item.id === id);
      if (!record || !record.paused || record.duration <= 0) return;
      record.paused = false;
      record.remainingMs = Math.max(RESUME_MIN_MS, record.remainingMs);
      this.armTimer(record);
    }

    dismiss(id: string) {
      const index = this.records.findIndex((item) => item.id === id);
      if (index < 0) return;
      const [removed] = this.records.splice(index, 1);
      if (removed) this.clearTimer(removed);
    }

    clear() {
      for (const record of this.records) this.clearTimer(record);
      this.records.length = 0;
    }

    private armTimer(record: ToastRecord) {
      this.clearTimer(record);
      record.startedAt = Date.now();
      record.timer = setTimeout(() => {
        record.timer = undefined;
        record.startedAt = null;
        this.dismiss(record.id);
      }, record.remainingMs);
    }

    private clearTimer(record: ToastRecord) {
      if (record.timer !== undefined) {
        clearTimeout(record.timer);
        record.timer = undefined;
      }
      record.startedAt = null;
    }
  }

  export const toastStore = new ToastStore();

  export function pushToast(message: string, options?: ToastOptions): string {
    return toastStore.push(message, options);
  }

  export function dismissToast(id: string): void {
    toastStore.dismiss(id);
  }

  export function clearToasts(): void {
    toastStore.clear();
  }
</script>

<script lang="ts">
  import { cubicOut } from 'svelte/easing';
  import { fade, fly } from 'svelte/transition';
  import { motionDuration } from '../preferences';
  import Icon from './Icon.svelte';

  let {
    items,
    maxVisible = 2,
    bottomOffset = 36,
    onDismiss,
  }: {
    items?: ToastItem[];
    maxVisible?: number;
    bottomOffset?: number;
    onDismiss?: (id: string) => void;
  } = $props();

  const managed = $derived(items === undefined);
  const visibleItems = $derived((items ?? toastStore.items).slice(-Math.max(1, maxVisible)));

  const hoveredIds = new Set<string>();
  const focusedIds = new Set<string>();

  function hold(id: string, source: 'hover' | 'focus') {
    if (!managed) return;
    if (source === 'hover') hoveredIds.add(id);
    else focusedIds.add(id);
    toastStore.pause(id);
  }

  function release(id: string, source: 'hover' | 'focus') {
    if (!managed) return;
    if (source === 'hover') hoveredIds.delete(id);
    else focusedIds.delete(id);
    if (!hoveredIds.has(id) && !focusedIds.has(id)) {
      toastStore.resume(id);
    }
  }

  function closeItem(id: string) {
    hoveredIds.delete(id);
    focusedIds.delete(id);
    if (onDismiss) onDismiss(id);
    else toastStore.dismiss(id);
  }

  $effect(() => {
    return () => {
      for (const id of new Set([...hoveredIds, ...focusedIds])) {
        toastStore.resume(id);
      }
      hoveredIds.clear();
      focusedIds.clear();
    };
  });
</script>

{#if visibleItems.length > 0}
  <section class="toast-stack" aria-label="状态提示" style:bottom={`${bottomOffset}px`}>
    {#each visibleItems as item (item.id)}
      <div
        class={`toast-card tone-${item.tone}`}
        role={item.tone === 'error' ? 'alert' : 'status'}
        aria-live={item.tone === 'error' ? 'assertive' : 'polite'}
        in:fly={{ y: 8, duration: motionDuration(160), easing: cubicOut }}
        out:fade={{ duration: motionDuration(130) }}
        onpointerenter={() => hold(item.id, 'hover')}
        onpointerleave={() => release(item.id, 'hover')}
        onfocusin={() => hold(item.id, 'focus')}
        onfocusout={(event) => {
          const next = event.relatedTarget as Node | null;
          if (!next || !event.currentTarget.contains(next)) release(item.id, 'focus');
        }}
      >
        <i class="toast-dot" aria-hidden="true"></i>
        <div class="toast-body">
          <span class="toast-msg">{item.message}</span>
          {#if item.detail}
            <small class="toast-detail">{item.detail}</small>
          {/if}
        </div>
        {#if item.dismissible}
          <button
            type="button"
            class="toast-close"
            aria-label="关闭提示"
            onclick={() => closeItem(item.id)}
          >
            <Icon name="close" size={12} />
          </button>
        {/if}
      </div>
    {/each}
  </section>
{/if}

<style>
  .toast-stack {
    position: fixed;
    right: 12px;
    z-index: 9500;
    display: grid;
    gap: 6px;
    justify-items: end;
    max-width: min(360px, calc(100vw - 24px));
    pointer-events: none;
  }
  .toast-card {
    pointer-events: auto;
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 140px;
    max-width: 100%;
    padding: 7px 11px;
    border-radius: 8px;
    border: 1px solid var(--line);
    background: var(--glass);
    backdrop-filter: blur(16px) saturate(145%);
    box-shadow: var(--shadow-popover);
    color: var(--ink);
    font-size: 12.5px;
    line-height: 1.35;
  }
  :global(:root[data-theme="dark"]) .toast-card {
    box-shadow: var(--shadow-popover), inset 0 1px 0 rgb(255 255 255 / 7%);
  }
  .toast-card.tone-error {
    border-color: color-mix(in srgb, var(--danger) 42%, var(--line));
  }
  .toast-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    flex: 0 0 auto;
    background: var(--focus);
  }
  .tone-success .toast-dot { background: var(--success); }
  .tone-warning .toast-dot { background: var(--warning); }
  .tone-error .toast-dot { background: var(--danger); }
  .toast-body {
    display: grid;
    gap: 2px;
    min-width: 0;
  }
  .toast-msg {
    font-weight: 500;
    color: var(--ink);
    overflow-wrap: anywhere;
  }
  .toast-detail {
    font-size: 11.5px;
    color: var(--subtle);
    overflow-wrap: anywhere;
  }
  .toast-close {
    flex: 0 0 auto;
    display: grid;
    place-items: center;
    width: 22px;
    height: 22px;
    min-height: 0;
    padding: 0;
    margin-left: 2px;
    border-color: transparent;
    border-radius: 5px;
    background: transparent;
    color: var(--subtle);
  }
  .toast-close:hover:enabled {
    background: var(--surface-hover);
    border-color: transparent;
    color: var(--ink);
  }
</style>
