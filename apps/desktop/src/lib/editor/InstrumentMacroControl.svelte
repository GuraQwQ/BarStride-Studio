<script lang="ts">
  import { t } from '../i18n.svelte';
  import { onDestroy } from 'svelte';
  import { studio } from '../studio';
  import type { InstrumentMacro, StudioAction } from '../studio';
  import Knob from '../ui/Knob.svelte';

  let { track, macro, value, disabled, size = 40, onAct }: {
    track: number;
    macro: InstrumentMacro;
    value: number;
    disabled: boolean;
    size?: number;
    onAct: (action: StudioAction) => Promise<boolean>;
  } = $props();

  let draft = $state<number | null>(null);
  let committing = $state(false);
  let error = $state('');
  let pending: number | null | undefined;
  let inFlight: Promise<void> | undefined;
  let destroyed = false;

  function sendPreview(next: number | null) {
    pending = next;
    flushPreview();
  }

  function flushPreview() {
    if (inFlight || pending === undefined) return;
    const next = pending;
    pending = undefined;
    inFlight = studio.previewInstrumentMacro(track, macro.id, next)
      .catch(cause => { if (!destroyed && draft !== null && !committing) error = String(cause); })
      .finally(() => { inFlight = undefined; flushPreview(); });
  }

  function preview(next: number) {
    draft = next;
    error = '';
    sendPreview(next);
  }

  function cancel() {
    if (draft === null || committing) return;
    draft = null;
    error = '';
    sendPreview(null);
  }

  async function commit(next: number) {
    if (committing) return;
    if (next === value) {
      cancel();
      return;
    }
    draft = next;
    committing = true;
    pending = undefined;
    await inFlight;
    if (destroyed || !await onAct({ kind: 'set_instrument_macro', track, macro: macro.id, value: next })) sendPreview(null);
    if (!destroyed) {
      draft = null;
      committing = false;
      error = '';
    }
  }

  onDestroy(() => {
    destroyed = true;
    cancel();
  });
</script>

<div class="macro-knob">
  <Knob
    label={macro.label}
    value={draft ?? value}
    min={macro.min}
    max={macro.max}
    step={1}
    defaultValue={macro.default}
    {size}
    disabled={disabled || committing}
    tip={{ title: `${t('音色宏 ·')} ${t(macro.label)}`, detail: `${t('上下拖拽调节（Shift 微调 · 双击恢复默认）')} · ${macro.default}` }}
    onPreview={preview}
    onCommit={next => void commit(next)}
    onCancel={cancel}
  />
  {#if error}<p class="error-text" role="status">{error}</p>{/if}
</div>

<style>
  .macro-knob { display: grid; justify-items: center; gap: 2px; min-width: 0; }
  p { margin: 0; font-size: 11px; text-align: center; }
</style>
