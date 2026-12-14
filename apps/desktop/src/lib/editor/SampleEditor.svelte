<script lang="ts">
  import type { Track, StudioAction, SampleSettings } from '../studio';

  let { track, pitch, pad, disabled, onAct }: {
    track: number; pitch: number; pad: Track['drumPads'][string]; disabled: boolean;
    onAct: (action: StudioAction) => Promise<boolean>;
  } = $props();

  // 父组件按采样内容重建表单，轮询时保留未应用的调整。
  function initial() { return { ...pad.settings }; }
  let draft = $state<SampleSettings>(initial());
  let end = $derived(draft.end_frame ?? (pad.frames || undefined));
  let count = $state(2);
  let transient = $state(true);
  const fields = [
    ['low_velocity', '最低力度', 1, 127], ['high_velocity', '最高力度', 1, 127],
    ['tune_cents', '移调 · 音分', -3600, 3600], ['pan', '声像', -100, 100],
    ['attack_ms', '起音 · ms', 0, 10000], ['decay_ms', '衰减 · ms', 0, 10000],
    ['sustain', '保持 · %', 0, 100], ['release_ms', '释放 · ms', 0, 10000],
    ['polyphony', '复音数', 1, 64], ['choke', '互斥组 · 0 关', 0, 16],
  ] as const;

  function submit(event: SubmitEvent) {
    event.preventDefault();
    if (disabled) return;
    void onAct({ kind: 'configure_sample', track, key: pitch, settings: {
      ...draft, end_frame: draft.end_frame ?? null, root: draft.root ?? null,
    } });
  }
</script>

<form onsubmit={submit} aria-label="采样参数">
  <fieldset disabled={disabled}>
    <legend>采样参数 · MIDI {pitch}</legend>
    <label>播放模式
      <select bind:value={draft.mode}>
        <option value="one_shot">单次触发</option><option value="gate">按键保持</option><option value="loop">区间循环</option>
      </select>
    </label>
    <label>增益 · dB<input type="number" required min="-60" max="12" step="0.01" value={draft.gain_centidb / 100}
      onchange={e => { if (e.currentTarget.validity.valid) draft.gain_centidb = Math.round(e.currentTarget.valueAsNumber * 100); }} /></label>
    <label>起始帧<input type="number" required min="0" max={end ? end - 2 : undefined} bind:value={draft.start_frame} /></label>
    <label>结束帧 · 不含<input type="number" min={draft.start_frame + 2} max={pad.frames || undefined}
      placeholder={pad.frames ? String(pad.frames) : '文件末尾'} bind:value={draft.end_frame} /></label>
    <label>根音 · MIDI<input type="number" min="0" max="127" placeholder={String(pitch)} bind:value={draft.root} /></label>
    <div>
      <label><input type="checkbox" bind:checked={draft.reverse} />反向</label>
      <label title="覆盖全部音高，可与其他鼓垫叠加"><input type="checkbox" bind:checked={draft.chromatic} />跨键演奏</label>
    </div>
    {#if draft.chromatic}
      <label>最低键<input type="number" min="0" max={draft.high_key} bind:value={draft.low_key} required /></label>
      <label>最高键<input type="number" min={draft.low_key} max="127" bind:value={draft.high_key} required /></label>
    {/if}
    {#each fields as [key, label, min, max]}
      <label>{label}<input type="number" required {min} {max} bind:value={draft[key]} /></label>
    {/each}
    <button type="button" onclick={() => { draft = initial(); }}>还原</button>
    <button class="primary" type="submit">应用参数</button>
  </fieldset>
</form>
{#if pitch < 51}
  <fieldset disabled={disabled}>
    <legend>按已应用区间切片</legend>
    <label>最多片数<input type="number" min="2" max={52 - pitch} bind:value={count} /></label>
    <label><input type="checkbox" bind:checked={transient} />瞬态切片，关闭则等分</label>
    <button class="primary" disabled={!Number.isInteger(count) || count < 2 || count > 52 - pitch}
      onclick={() => void onAct({kind:'slice_sample', track, key:pitch, count, transient})}>分配到连续鼓垫</button>
    <small>从 MIDI {pitch} 开始，保留原文件，不覆盖相邻采样。</small>
  </fieldset>
{/if}

<style>
  fieldset { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 7px; min-width: 0; border: 0; padding: 4px 0 0; margin: 0; }
  legend { font-weight: 600; font-size: 12px; }
  label { display: grid; gap: 3px; font-size: 12px; min-width: 0; color: var(--subtle); }
  input[type="number"], select { width: 100%; min-width: 0; box-sizing: border-box; font-variant-numeric: tabular-nums; }
  div { display: grid; align-content: end; }
  div label { display: flex; align-items: center; }
  button { min-width: 0; padding-inline: 3px; }
</style>
