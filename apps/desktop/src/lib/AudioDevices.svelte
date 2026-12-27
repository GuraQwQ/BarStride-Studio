<script module lang="ts">
  export interface DeviceConfig {
    driver: string;
    input: string;
    output: string;
    input_channels: number[];
    output_channels: number[];
    sample_rate: number;
    buffer_size: number;
  }
  export interface DeviceReport {
    active: DeviceConfig | null;
    saved: DeviceConfig | null;
    hosted: boolean;
    drivers: { name: string; inputs: string[]; outputs: string[]; separate: boolean }[];
    capabilities: { input_names: string[]; output_names: string[]; sample_rates: number[]; buffer_sizes: number[] };
    xruns:number;
    last_xruns:number;
    last_overloads:number;
    calibration_error:string|null;
    residual_frames:number;
    input_latency: number;
    output_latency: number;
    error: string;
  }

  function defaults(): DeviceConfig {
    return { driver: '', input: '', output: '', input_channels: [], output_channels: [], sample_rate: 0, buffer_size: 0 };
  }

  function channels(names: string[], selected: number[]) {
    names=names.slice(0,64);
    const options = names.map((name, index) => ({ value: String(index), label: (index + 1) + ' · ' + name }));
    const pairs = names.flatMap((_, i) => i % 2 === 0 && i + 1 < names.length ? [[i, i + 1]] : []);
    if (selected.length === 2 && !pairs.some(pair => pair.join() === selected.join())) pairs.push(selected);
    return [...pairs.map(([left, right]) => ({
      value: [left, right].join(),
      label: (left + 1) + ' + ' + (right + 1) + ' · ' + names[left] + ' / ' + names[right],
    })), ...options];
  }
</script>

<script lang="ts">
  import DialogClose from './ui/DialogClose.svelte';
  import { tick } from 'svelte';
  import type { StudioAction } from './studio';

  let { report, disabled, act, error = '' }: {
    report?: DeviceReport | null;
    disabled: boolean;
    act: (action: StudioAction) => Promise<boolean>;
    error?: string;
  } = $props();
  let dialog: HTMLDialogElement;
  let draft = $state(defaults());
  let pending = $state(false);
  let message = $state('');
  let failure = $state('');
  let correction = $state(0);
  $effect(() => {correction=report?.residual_frames ?? 0;});
  const active = $derived(report?.active);
  const driver = $derived(report?.drivers.find(item => item.name === draft.driver));
  const caps = $derived(report?.capabilities);
  const inputs = $derived(driver?.inputs.filter(name => driver.separate || name === draft.output) ?? []);
  const ready = $derived(draft.output && draft.output_channels.length && (!draft.input || draft.input_channels.length));
  const locked = $derived(disabled || pending || report?.hosted);

  async function issue(action: StudioAction) {
    message = failure = '';
    pending = true;
    const success = await act(action);
    await tick();
    pending = false;
    if (!success) failure = error || '音频设备操作失败，请刷新后重试。';
    return success;
  }

  async function refresh() {
    if (!await issue({ kind: 'audio_devices' }) || !report) return;
    if (report.active) {
      draft = { ...report.active };
    } else {
      const first = report.drivers.find(item => item.outputs.length);
      draft = defaults();
      if (first) await chooseDriver(first.name);
    }
  }

  function show() {
    dialog.showModal();
    void refresh();
  }

  async function chooseDriver(name: string) {
    const next = report?.drivers.find(item => item.name === name);
    draft = { ...defaults(), driver: name, output: next?.outputs[0] ?? '' };
    await probe();
  }

  async function probe(changingInput = false) {
    const previous = $state.snapshot(draft);
    draft.sample_rate = draft.buffer_size = 0;
    draft.input_channels = [];
    draft.output_channels = [];
    if (!draft.output || !await issue({ kind: 'audio_devices', probe: $state.snapshot(draft) })
        || !caps || report?.error) return;
    draft.output_channels = changingInput && previous.output_channels.length
      ? previous.output_channels : caps.output_names.slice(0, 2).map((_, i) => i);
    if (draft.input && caps.input_names.length) {
      draft.input_channels = !changingInput && previous.input_channels.length
        && previous.input_channels.every(channel => channel < (caps?.input_names.length ?? 0))
        ? previous.input_channels : [0];
    }
    if (caps.sample_rates.includes(previous.sample_rate)) draft.sample_rate = previous.sample_rate;
    if (caps.buffer_sizes.includes(previous.buffer_size)) draft.buffer_size = previous.buffer_size;
  }

  async function apply() {
    if (await issue({ kind: 'configure_audio', config: $state.snapshot(draft) })) {
      if (report?.active) draft = { ...report.active };
      message = '已应用并保存到本机。';
    } else {
      const reason = failure;
      await refresh();
      failure = reason;
    }
  }

  function latency(samples: number, rate: number) {
    return samples + ' 帧 · ' + (samples * 1000 / rate).toFixed(2) + ' ms';
  }
</script>

<button type="button" class="plain device-button" onclick={show} {disabled} aria-haspopup="dialog">音频设备</button>
<dialog bind:this={dialog} class="studio-dialog" aria-label="音频设备">
  <header>
    <h2>音频设备</h2>
    <button type="button" class="plain" onclick={refresh} disabled={pending || disabled}>刷新设备</button>
    <DialogClose/>
  </header>
  <section aria-label="当前设备读数">
    {#if active && report}
      <strong>{active.output} · 输出 {active.output_channels.map(i => i + 1).join(' + ')}</strong>
      {#if active.input}<span>{active.input} · 输入 {active.input_channels.map(i => i + 1).join(' + ')}</span>{/if}
      <span>{active.driver} · {active.sample_rate} Hz · {active.buffer_size} 帧</span>
      <div class="readings">
        <span>上次录音 · 硬件掉帧事件 {report.last_xruns<0?'不可用':report.last_xruns} · 设备管理器计数 {report.last_overloads<0?'不可用':report.last_overloads}</span>
        {#if report.calibration_error}<small class="failed">{report.calibration_error}</small>{/if}
        <span>缓冲欠载 / 溢出　{report.xruns < 0 ? '不可用' : report.xruns}</span>
        <span>输出延迟　{latency(report.output_latency, active.sample_rate)}</span>
        {#if active.input}<span>输入延迟　{latency(report.input_latency, active.sample_rate)}</span>{/if}
      </div>
      {#if active.input}
        <label>回环残差（帧）<input type="number" step="1" bind:value={correction} disabled={locked} /></label>
        <small>输入录下脉冲相对原声的偏差，录音偏晚填正值。校正按设备、通道、采样率和缓冲保存。</small>
        <button type="button" disabled={locked || !Number.isInteger(correction) || Math.abs(correction)>active.sample_rate/2}
          onclick={()=>active && issue({kind:'calibrate_input',config:active,residual_frames:correction})}>应用校正</button>
      {/if}
    {:else}
      <strong>{pending ? '正在读取设备…' : '音频设备未就绪'}</strong>
    {/if}
    {#if report?.saved && JSON.stringify(report.saved) !== JSON.stringify(active)}
      <span class="failed">已保存的配置未生效 · {report.saved.driver} / {report.saved.output}</span>
    {/if}
  </section>
  <fieldset disabled={locked}>
    <label class="full">驱动类型
      <select value={draft.driver} onchange={event => chooseDriver(event.currentTarget.value)}>
        {#each report?.drivers ?? [] as item}
          <option value={item.name} disabled={!item.outputs.length}>{item.name}</option>
        {/each}
      </select>
    </label>
    <label>输出设备
      <select value={draft.output} onchange={event => {
        draft.output = event.currentTarget.value;
        if (!driver?.separate) draft.input = '';
        void probe();
      }}>
        {#each driver?.outputs ?? [] as name}<option value={name}>{name}</option>{/each}
      </select>
    </label>
    <label>输出通道
      <select value={draft.output_channels.join()} onchange={event => draft.output_channels = event.currentTarget.value.split(',').map(Number)}>
        {#each Array.from({length:Math.max(0,Math.min(32,Math.floor((caps?.output_names.length??0)/2))-1)},(_,i)=>4+i*2) as count}
          <option value={Array.from({length:count},(_,i)=>i).join()}>主输出 1 + 2 · 返听 3–{count}</option>
        {/each}
        {#each channels(caps?.output_names ?? [], draft.output_channels) as item}
          <option value={item.value}>{item.label}</option>
        {/each}
      </select>
    </label>
    <label>录音输入
      <select value={draft.input} onchange={event => { draft.input = event.currentTarget.value; void probe(true); }}>
        <option value="">关闭输入</option>
        {#each inputs as name}<option value={name}>{name}</option>{/each}
      </select>
    </label>
    <label>输入通道
      <select disabled={!draft.input} value={draft.input_channels.join()}
        onchange={event => draft.input_channels = event.currentTarget.value.split(',').map(Number)}>
        {#if !draft.input}<option value="">未启用</option>
        {:else}
          {#if (caps?.input_names.length ?? 0)>2}
            {@const all = caps!.input_names.slice(0,64).map((_,i)=>i)}
            <option value={all.join()}>启用全部输入 · {all.length}</option>
          {/if}
          {#each channels(caps?.input_names ?? [], draft.input_channels) as item}
            <option value={item.value}>{item.label}</option>
          {/each}
        {/if}
      </select>
    </label>
    <label>采样率
      <select bind:value={draft.sample_rate} onchange={() => message = ''}>
        <option value={0}>驱动默认</option>
        {#each caps?.sample_rates ?? [] as rate}<option value={rate}>{rate} Hz</option>{/each}
      </select>
    </label>
    <label>缓冲大小
      <select bind:value={draft.buffer_size} onchange={() => message = ''}>
        <option value={0}>驱动默认</option>
        {#each caps?.buffer_sizes ?? [] as size}<option value={size}>{size} 帧</option>{/each}
      </select>
    </label>
  </fieldset>
  {#if caps}
    <div class="ports">
      <span>{draft.output} · {draft.output_channels.map(i => caps?.output_names[i]).join(' + ')}</span>
      {#if draft.input}<span>{draft.input} · {draft.input_channels.map(i => caps?.input_names[i]).join(' + ')}</span>{/if}
    </div>
  {/if}
  <footer>
    <div aria-live="polite" class:failed={!!(failure || report?.error)}>
      {pending ? '正在读取设备…' : failure || report?.error || message || '切换设备将停止播放。'}
    </div>
    <button type="button" class="primary" onclick={apply} disabled={locked || !ready}>应用</button>
  </footer>
</dialog>

<style>
  .device-button { min-height: 20px; padding: 0 5px; font-size: inherit; white-space: nowrap; }
  dialog {
    width: min(700px, calc(100vw - 40px));
    font-size: 13px;
    font-weight: 400;
    line-height: 1.5;
    white-space: normal;
    text-align: left;
  }
  header, footer, .readings { display: flex; align-items: center; gap: 8px; }
  h2 { flex: 1; font-size: 16px; }
  section {
    display: grid; gap: 2px; margin: 14px 0 16px; border-radius: 7px; background: var(--panel);
    padding: 12px; color: var(--subtle); font-size: 12px; overflow-wrap: anywhere;
  }
  strong { font-size: 13px; color: var(--ink); font-weight: 600; }
  .readings { flex-wrap: wrap; margin-top: 4px; font-variant-numeric: tabular-nums; gap: 4px 18px; }
  fieldset { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px; margin: 0; padding: 0; border: 0; min-width: 0; }
  label { display: grid; gap: 4px; min-width: 0; }
  .full { grid-column: 1 / -1; }
  select { width: 100%; min-width: 0; min-height: 31px; }
  .ports { display:grid; gap:3px; margin-top:10px; overflow-wrap:anywhere; color:var(--subtle); font-size:12px; }
  footer { margin-top: 12px; padding-top: 14px; border-top: 1px solid var(--line); color: var(--subtle); }
  footer div { flex: 1; min-width: 0; overflow-wrap: anywhere; font-size: 12px; }
  .failed { color: var(--danger); }
  footer button { min-width: 66px; }
  @media (max-width: 470px) { fieldset { grid-template-columns: minmax(0, 1fr); } }
</style>
