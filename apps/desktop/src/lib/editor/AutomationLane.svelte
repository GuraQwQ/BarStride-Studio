<script lang="ts">
  import { useDisplay } from '../playback.svelte';
  import { hint } from '../ui/hint.svelte';
  import { pluginValue } from '../studio';
  import AutomationClips from './AutomationClips.svelte';
  import { beatPosition, builtinEffects as effectNames, millisecondsAt } from '../studio';
  import type { AutomationPoint, MixAutomationTarget, Snapshot, StudioAction, Timeline, Track } from '../studio';
  import { clamp, gridPosition, gridTick } from './editor-grid';
  import type { GridUnit } from './editor-grid';

  let { projectPath, playing, track, name, tracks, clips, parameters, timeline, ticks, tick, snap, busy, onAct }: {
    projectPath:string;playing:boolean;
    clips: Snapshot['project']['automationClips'];
    track: Pick<Track, 'id' | 'effects' | 'sends' | 'mix' | 'automation' | 'mixAutomation' | 'detachedAutomation'>
      & Partial<Pick<Track, 'frozen' | 'kind' | 'instrument' | 'instrumentUid' | 'instrumentProfile' | 'instrumentMacros'>>;
    name: string; tracks: Track[]; parameters: Snapshot['pluginParameters']; timeline: Timeline;
    ticks: number; tick: number; snap: GridUnit | 'off'; busy: boolean; onAct: (action: StudioAction) => Promise<boolean>;
  } = $props();

  const scale = 1_000_000;
  const gainFloor = Math.exp((-60 - 6) / 20);
  const gainValue = (db: number) => Math.round((Math.exp((db - 6) / 20) - gainFloor) / (1 - gainFloor) * scale);
  let source = $state('volume');
  let parameterIndex = $state<number>();
  let region = $state<HTMLDivElement>();
  let selection = $state<number[]>([]);
  let drag = $state<{ pointer: number; from: AutomationPoint; startX: number; startY: number; next?: AutomationPoint[] }>();
  let box = $state<{ pointer: number; start: number; end: number; top: number; bottom: number }>();
  let mode = $state<'read'|'touch'|'latch'>('read');
  const sourceTrack = $derived(track.id);
  type Binding = {device:string;status:number;cc:number};
  let access = $state.raw<MIDIAccess>();
  let inputs = $state.raw<MIDIInput[]>([]);
  let outputs = $state.raw<MIDIOutput[]>([]);
  let binding = $state<Binding>();
  let outputId = $state('');
  let saved = $state<Binding>();
  let online = $state(false);
  let mapping = $state('');
  let midiError = $state('');
  let pending = 0;
  let sampleId=0;
  let sampling=$state(false);
  let applied=$state<number>();
  $effect(()=>{ if(!playing){sampleId++;sampling=false;applied=undefined;} });
  function disconnect() {
    pending++;
    sampleId++;sampling=false;applied=undefined;
    for (const input of inputs) input.onmidimessage = null;
    access?.removeEventListener?.('statechange',refreshPorts);
    access=undefined;
    binding=undefined;
    outputId='';
    inputs = [];
    outputs=[];
    mapping = '';
  }
  $effect(() => {
    void source; void parameterIndex; void mode;
    const id=bindingKey;
    midiError='';
    saved=undefined;
    try {
      const v=JSON.parse(localStorage.getItem(id)??'null');
      if(v && typeof v.device==='string' && Number.isInteger(v.status) && v.status>=176 && v.status<=191 && Number.isInteger(v.cc) && v.cc>=0 && v.cc<120) saved=v;
    } catch { midiError='无法读取本机控制器映射'; }
    return disconnect;
  });
  function write(value:number, release:boolean) {
    if (!target || mode==='read' || locked) return;
    const raw = target.kind==='pan' ? value*200/scale-100 : target.kind==='volume'||target.kind==='send'
      ? 6+20*Math.log(gainFloor+(1-gainFloor)*value/scale) : value;
    const serial=++sampleId;
    sampling=true;
    const v=Math.round(raw);
    const normalized=target.kind==='pan'?(v+100)*scale/200:target.kind==='plugin'?v:gainValue(v);
    void onAct({kind:'write_automation',track:track.id,target,mode,value:v,release}).then(ok=>{
      if(serial===sampleId){sampling=false;applied=ok?normalized:undefined;}
    });
  }
  function refreshPorts(){
    if(!access)return;
    for(const input of inputs)input.onmidimessage=null;
    inputs=Array.from(access.inputs.values()).filter(p=>p.state!=='disconnected');
    outputs=Array.from(access.outputs?.values()??[]).filter(p=>p.state!=='disconnected');
    online=inputs.some(p=>p.id===binding?.device);
    for(const input of inputs)input.onmidimessage=e=>{
      if (!e.data || e.data.length!==3 || (e.data[0]&240)!==176 || e.data[1]>=120) return;
      const [status,cc,value]=e.data;
      if(!binding){
        binding={device:input.id,status,cc};
        saved=binding;
        online=true;
        mapping='CC'+cc+' · Ch'+((status&15)+1);
        try {localStorage.setItem(bindingKey,JSON.stringify(binding));}
        catch {midiError='映射只在本次连接有效';}
      }else if(binding.device===input.id && binding.status===status && binding.cc===cc){
        if(playing)write(value*scale/127,false);
      }
    };
  }
  async function learn(reconnect=false) {
    midiError='';
    if(access)return disconnect();
    const request=++pending;
    try {
      const ports=await navigator.requestMIDIAccess();
      if(request!==pending)return;
      access=ports;
      binding=reconnect?saved:undefined;
      if(binding)mapping='CC'+binding.cc+' · Ch'+((binding.status&15)+1);
      ports.addEventListener?.('statechange',refreshPorts);
      refreshPorts();
    }catch {if(request===pending)midiError='未找到可用的 Web MIDI 输入，请检查设备与授权';}
  }
  function feedback(){
    const output=outputs.find(o=>o.id===outputId);
    if(!binding || !output || sampling)return;
    try{output.send([binding.status,binding.cc,Math.round(clamp((applied??playedValue)/scale,0,1)*127)]);}
    catch{midiError='反馈发送失败，请检查 MIDI 输出';}
  }
  const master = $derived(track.id === 0);

  const sends = $derived(track.sends.map(send => ({ ...send, name: tracks.find(bus => bus.id === send.bus)?.name || `Bus ${send.bus}` })));
  const pluginEffect = $derived(track.effects.find(item => source === `effect-${item.id}`));
  const plugin = $derived((source === 'instrument' && Boolean(track.instrument)) || Boolean(pluginEffect));
  const mixTarget = $derived.by((): MixAutomationTarget | null => {
    if (source === 'volume' || source === 'pan') return source === 'volume' ? { kind: 'volume' } : { kind: 'pan' };
    if (source === 'mute') return { kind: 'mute' };
    const bypass = track.effects.find(item => source === `bypass-${item.id}`);
    if (bypass) return { kind: 'bypass', effect_id: bypass.id };
    const macro = track.instrumentProfile?.macros.find(item => source === `macro-${item.id}`);
    if (macro) return { kind: 'macro', id: macro.id };
    const send = sends.find(send => source === `send-${send.bus}`);
    return send ? { kind: 'send', bus: send.bus } : null;
  });
  const parameterOptions = $derived(plugin && parameters?.track === track.id && parameters.instrument === (source === 'instrument')
    && parameters.effectId === (pluginEffect?.id ?? null) ? parameters.items.filter(item => item.automatable) : []);
  const item = $derived(parameterOptions.find(value => value.index === parameterIndex) ?? parameterOptions[0]);
  const target = $derived(mixTarget ?? (item ? { kind: 'plugin' as const, effect_id: pluginEffect?.id, parameter: item.index } : null));
  const bindingKey = $derived('barstride.midi.v1.'+JSON.stringify([projectPath,sourceTrack,target,
    pluginEffect ? (pluginEffect.type==='vst3' ? [pluginEffect.id,pluginEffect.path,pluginEffect.class_uid] : [pluginEffect.id,pluginEffect.effect]) : plugin ? [track.instrument,track.instrumentUid] : null, item?.name]));
  const available = $derived(Boolean(target));
  const switched = $derived(mixTarget?.kind === 'mute' || mixTarget?.kind === 'bypass');
  const locked = $derived(busy || ((plugin || switched || mixTarget?.kind === 'macro') && track.frozen));
  const points = $derived(mixTarget ? track.mixAutomation.find(lane => lane.target.kind === mixTarget.kind
    && (lane.target.kind !== 'send' || (mixTarget.kind === 'send' && lane.target.bus === mixTarget.bus))
    && (lane.target.kind !== 'bypass' || (mixTarget.kind === 'bypass' && lane.target.effect_id === mixTarget.effect_id))
    && (lane.target.kind !== 'macro' || (mixTarget.kind === 'macro' && lane.target.id === mixTarget.id)))?.points ?? []
    : item ? track.automation.find(lane => lane.instrument === (source === 'instrument') && lane.effect_id === pluginEffect?.id
      && lane.parameter === item.index)?.points ?? [] : []);
  const baseValue = $derived(mixTarget?.kind === 'volume' ? gainValue(track.mix.db) : mixTarget?.kind === 'pan'
    ? Math.round((track.mix.pan + 100) / 200 * scale) : mixTarget?.kind === 'send'
      ? gainValue(sends.find(send => send.bus === (mixTarget?.kind === 'send' ? mixTarget.bus : -1))?.db ?? 0)
      : mixTarget?.kind === 'macro' ? (track.instrumentMacros?.[mixTarget.id] ?? 0) * 10_000
      : Math.round((item?.value ?? 0) * scale));
  const selectedPoints = $derived(points.filter(point => selection.includes(point.tick)));
  const active = $derived(drag?.next ?? selectedPoints);
  const preview = $derived(drag?.next ? merge(drag.next) : points);
  const playedValue = $derived(valueAt(clamp(tick, 0, ticks)));
  const selected = $derived(active[0]);
  const label = $derived(mixTarget?.kind === 'volume' ? '音量' : mixTarget?.kind === 'pan' ? '声像'
    : mixTarget?.kind === 'send' ? '发送' : mixTarget?.kind === 'mute' ? '静音'
    : mixTarget?.kind === 'bypass' ? '旁路' : mixTarget?.kind === 'macro' ? '音色宏' : item?.name ?? '插件参数');
  const path = $derived.by(() => {
    const y = (v: number) => 100 - v / scale * 100;
    let line = `M 0 ${y(preview[0]?.value ?? baseValue)}`;
    for (let i = 0; i < preview.length; i++) {
      const point = preview[i], prev = preview[i - 1];
      const x = point.tick / ticks * 1000;
      if (!prev || switched || prev.curve === 'step') line += ` H ${x}`;
      else {
        const between = timeline.timingPoints.filter(p => p.tick > prev.tick && p.tick < point.tick).map(p => p.tick);
        if (prev.curve === 'bezier') {
          for (let k = 1; k < 24; k++) between.push(prev.tick + (point.tick - prev.tick) * k / 24);
          between.sort((a, b) => a - b);
        }
        for (const at of between) line += ` L ${at / ticks * 1000} ${y(interpolate(prev, point, at))}`;
      }
      line += ` L ${x} ${y(point.value)}`;
    }
    return line + ' H 1000';
  });

  $effect(() => {
    if (!mixTarget && !plugin) source = 'volume';
  });

  function describe(value: number): string {
    const ratio = clamp(value / scale, 0, 1);
    if (switched) return ratio >= 0.5 ? '开' : '关';
    if (item && !mixTarget) return pluginValue(item, ratio);
    if (mixTarget?.kind === 'volume' || mixTarget?.kind === 'send') {
      const db = 20 * Math.log(gainFloor + (1 - gainFloor) * ratio) + 6;
      return `${db.toFixed(1)} dB`;
    }
    if (mixTarget?.kind === 'pan') {
      const pan = Math.round(ratio * 200 - 100);
      return pan ? `${pan < 0 ? '左' : '右'} ${Math.abs(pan)}%` : '居中';
    }
    return `${(ratio * 100).toFixed(1)}%`;
  }

  function valueAt(at: number, curve = points) {
    const right = curve.findIndex(point => point.tick >= at);
    if (right < 0) return curve.at(-1)?.value ?? baseValue;
    if (!right || curve[right].tick === at) return curve[right].value;
    return interpolate(curve[right - 1], curve[right], at);
  }

  function interpolate(a: AutomationPoint, b: AutomationPoint, at: number) {
    if (switched || a.curve === 'step') return a.value;
    const from = millisecondsAt(a.tick, timeline);
    const x = (millisecondsAt(at, timeline) - from) / (millisecondsAt(b.tick, timeline) - from);
    // Tracktion 二次贝塞尔的控制点为 ((1+c)/2, (1-c)/2)，先从时间反求曲线参数。
    const c = a.curve === 'bezier' ? (a.bend ?? 50) / 100 : 0;
    const t = c && x > 0 ? 2 * x / (1 + c + Math.sqrt(Math.max(0, (1 + c) ** 2 - 4 * c * x))) : x;
    return Math.round(a.value + (b.value - a.value) * (2 * t - x));
  }

  function replacePoint(values: AutomationPoint[], before?: number, after?: AutomationPoint): AutomationPoint[] {
    const next = values.filter(point => point.tick !== before && point.tick !== after?.tick);
    if (after) next.push({ ...values.find(point => point.tick === after.tick), ...after });
    return next.sort((a, b) => a.tick - b.tick);
  }

  function save(values: AutomationPoint[]) {
    if (!available || locked) return;
    if (target) onAct({ kind: 'set_param_automation', reference: { track: track.id, target }, points: values });
  }

  function merge(changed: AutomationPoint[], duplicate = false) {
    const rest = duplicate ? points : points.filter(point => !selection.includes(point.tick));
    return [...rest, ...changed].sort((a, b) => a.tick - b.tick);
  }

  function valid(changed: AutomationPoint[], duplicate = false) {
    const next = merge(changed, duplicate);
    return next.every((point, i) => point.tick >= 0 && point.tick <= ticks && (!i || point.tick !== next[i - 1].tick));
  }

  function commit(changed: AutomationPoint[], duplicate = false) {
    if (!valid(changed, duplicate)) return;
    const next = merge(changed, duplicate);
    selection = changed.map(point => point.tick);
    save(next);
  }

  function transform(factor: number, duplicate = false) {
    if (!selected) return [];
    const first = selected.tick;
    const end = active.at(-1)!.tick;
    const offset = !duplicate ? 0 : snap === 'off' ? end - first + 1
      : gridTick(Math.floor(gridPosition(end, snap, timeline)) + 1, snap, timeline) - first;
    return active.map(point => ({ ...point, tick: first + offset + Math.round((point.tick - first) * factor) }));
  }

  function shift(delta: number, amount: number) {
    return selectedPoints.map(point => ({ ...point, tick: point.tick + delta, value: clamp(point.value + amount, 0, scale) }));
  }

  function changeSource(next: string) {
    source = next;
    selection = [];
    parameterIndex = undefined;
    const pluginEffect = track.effects.find(value => next === `effect-${value.id}`);
    if (next === 'instrument' || pluginEffect) {
      onAct({ kind: 'get_plugin_parameters', track: track.id, instrument: next === 'instrument', effectId: pluginEffect?.id });
    }
  }

  const display = useDisplay();
  export function editing() { return !!(drag || box); }

  $effect(() => {
    void display.ratio;
    drag = box = undefined;
  });

  function position(at: number, free = false): number {
    const raw = clamp(at, 0, ticks);
    return free || snap === 'off' ? Math.round(raw) : clamp(gridTick(Math.round(gridPosition(raw, snap, timeline)), snap, timeline), 0, ticks);
  }

  function xAt(event: PointerEvent | MouseEvent): number {
    const rect = region?.getBoundingClientRect();
    return rect ? (event.clientX - rect.left) / rect.width * ticks : 0;
  }

  function valueFrom(y: number): number {
    const rect = region?.getBoundingClientRect();
    const value = rect ? Math.round(clamp(1 - (y - rect.top - 6) / (rect.height - 12), 0, 1) * scale) : baseValue;
    return switched ? Math.round(value / scale) * scale : value;
  }

  function startBox(event: PointerEvent) {
    if (!available || locked || event.button !== 0 || drag || box || !region) return;
    const start = xAt(event);
    const top = event.clientY - region.getBoundingClientRect().top;
    selection = [];
    region.setPointerCapture(event.pointerId);
    box = { pointer: event.pointerId, start, end: start, top, bottom: top };
  }

  function addAt(event: MouseEvent) {
    if (!available || locked || (event.target as Element | null)?.closest('.automation-point')) return;
    const point = { tick: position(xAt(event), event.altKey), value: valueFrom(event.clientY) };
    selection = [point.tick];
    save(replacePoint(points, undefined, point));
  }

  function movePoint(event: PointerEvent) {
    if (box?.pointer === event.pointerId && region) {
      const rect = region.getBoundingClientRect();
      box.end = clamp(xAt(event), 0, ticks);
      box.bottom = clamp(event.clientY - rect.top, 0, rect.height);
      const { start, end, top, bottom } = box;
      selection = points.filter(point => {
        const y = 6 + (1 - point.value / scale) * (rect.height - 12);
        return point.tick >= Math.min(start, end) && point.tick <= Math.max(start, end)
          && y >= Math.min(top, bottom) && y <= Math.max(top, bottom);
      }).map(point => point.tick);
      return;
    }
    if (!drag || drag.pointer !== event.pointerId || !selectedPoints.length) return;
    if (!drag.next && Math.hypot(event.clientX - drag.startX, event.clientY - drag.startY) < 3) return;
    const dx = Math.abs(event.clientX - drag.startX) < 3 ? 0 : position(xAt(event), event.altKey) - drag.from.tick;
    const dy = Math.abs(event.clientY - drag.startY) < 3 ? 0 : valueFrom(event.clientY) - drag.from.value;
    const changed = shift(dx, dy);
    if (valid(changed)) drag.next = changed;
  }

  function startPoint(event: PointerEvent, point: AutomationPoint) {
    if (!available || locked || event.button !== 0 || drag || box) return;
    event.preventDefault();
    event.stopPropagation();
    if (event.ctrlKey || event.shiftKey) {
      selection = selection.includes(point.tick) ? selection.filter(tick => tick !== point.tick) : [...selection, point.tick];
      return;
    }
    if (!selection.includes(point.tick)) selection = [point.tick];
    event.currentTarget instanceof HTMLButtonElement && event.currentTarget.focus({ preventScroll: true });
    region?.setPointerCapture(event.pointerId);
    drag = { pointer: event.pointerId, from: point, startX: event.clientX, startY: event.clientY };
  }

  function endPoint(event: PointerEvent) {
    if (display.ratio !== window.devicePixelRatio) { drag = box = undefined; return; }
    if (box?.pointer === event.pointerId) {
      movePoint(event);
      box = undefined;
      return;
    }
    if (drag?.pointer !== event.pointerId) return;
    movePoint(event);
    const changed = drag.next;
    drag = undefined;
    if (changed) commit(changed);
  }

  function pointKey(event: KeyboardEvent, point: AutomationPoint) {
    if (!available || locked) return;
    if (event.key === 'Delete' || event.key === 'Backspace') commit([]);
    else if (event.key === 'ArrowUp' || event.key === 'ArrowDown') {
      commit(shift(0, (event.key === 'ArrowUp' ? 1 : -1) * (switched ? scale : event.shiftKey ? 100_000 : 10_000)));
    } else if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
      const delta = event.key === 'ArrowLeft' ? -1 : 1;
      const nextTick = snap === 'off' || event.altKey ? point.tick + delta : gridTick(Math.round(gridPosition(point.tick, snap, timeline)) + delta, snap, timeline);
      commit(shift(nextTick - point.tick, 0));
    } else if (event.key === 'Escape') {
      drag = box = undefined;
      selection = [];
    } else if (event.ctrlKey && event.key.toLowerCase() === 'a') selection = points.map(point => point.tick);
    else if (event.ctrlKey && event.key.toLowerCase() === 'd') commit(transform(1, true), true);
    else return;
    event.preventDefault();
    event.stopPropagation();
  }
</script>

<div class="automation-heading" role="group" aria-label={name + ' 自动化设置'}>
  <select aria-label={name + ' 自动化目标'} value={source} disabled={busy} onchange={event => changeSource(event.currentTarget.value)}>
    <option value="volume">{master ? '主输出音量' : '音量'}</option>
    {#if !master}<option value="pan">声像</option><option value="mute">静音</option>{/if}
    {#each track.instrumentProfile?.macros ?? [] as macro}
      <option value={`macro-${macro.id}`}>{macro.label}</option>
    {/each}
    {#each sends as send (send.bus)}<option value={`send-${send.bus}`}>{`发送 · ${send.name}`}</option>{/each}
    {#if track.kind === 'midi' && track.instrument}<option value="instrument">乐器参数</option>{/if}
    {#each track.effects as effect (effect.id)}
      <option value={`effect-${effect.id}`}>{effect.type === 'builtin' ? effectNames[effect.effect] : effect.path.split(/[\\/]/).at(-1)}</option>
      <option value={`bypass-${effect.id}`}>旁路 · {effect.type === 'builtin' ? effectNames[effect.effect] : effect.path.split(/[\\/]/).at(-1)}</option>
    {/each}
    {#each track.detachedAutomation as lane}
      <option disabled>目标已移除 · {lane.points.length} 点</option>
    {/each}
  </select>
  {#if plugin}
    {#if track.frozen}<small>解冻轨道后可编辑参数</small>
    {:else if parameterOptions.length}
      <select aria-label={name + ' 自动化参数'} value={item?.index} disabled={busy} onchange={event => {
        selection = [];
        parameterIndex = Number(event.currentTarget.value);
      }}>
        {#each parameterOptions as value (value.index)}<option value={value.index}>{value.name}</option>{/each}
      </select>
    {:else if busy}<small>正在读取参数…</small>
    {:else}<button type="button" onclick={() => changeSource(source)}>读取可自动化参数</button>{/if}
  {/if}
  {#if target}
    {#if !master && ['volume','pan','send','plugin'].includes(target.kind)}
      <div class="automation-tools">
        <select aria-label="曲线写入模式" use:hint={{ title: '曲线写入模式', detail: 'Read 读取 · Touch 触控写入 · Latch 保持写入' }} bind:value={mode} disabled={locked}>
          <option value="read">Read</option><option value="touch">Touch</option><option value="latch">Latch</option>
        </select>
        {#if mode!=='read'}
          <input aria-label="录制当前参数" type="range" min="0" max={scale} value={playedValue} disabled={locked}
            oninput={e=>write(e.currentTarget.valueAsNumber,false)} onchange={e=>write(e.currentTarget.valueAsNumber,true)}
            onpointercancel={()=>target && onAct({kind:'finish_automation',cancel:true,track:track.id,target})}/>
          <button onclick={()=>onAct({kind:'finish_automation',cancel:false,track:track.id,target:target!})}>结束写入</button>
        {/if}
      </div>
      {#if mode==='latch'}
        <button type="button" aria-pressed={inputs.length>0} disabled={locked && !access} onclick={()=>learn()}
          title="首个 CC 绑定当前参数，后续消息在播放时写入。再次点击解除绑定">{access ? (mapping || '等待 CC')+' · 解绑' : 'MIDI Learn'}</button>
        {#if !access && saved}
          <div class="automation-tools">
            <button onclick={()=>learn(true)}>重连 CC{saved.cc}</button>
            <button onclick={()=>{try{localStorage.removeItem(bindingKey); saved=undefined;}catch{midiError='无法清除映射';}}}>忘记映射</button>
          </div>
        {:else if access && binding}
          {#if !online}<small>等待原设备重新连接</small>{/if}
          {#if outputs.length}
            <div class="automation-tools">
              <select aria-label="MIDI 反馈端口" bind:value={outputId}><option value="">选择输出</option>
                {#each outputs as o}<option value={o.id}>{o.name || o.id}</option>{/each}
              </select>
              <button disabled={!outputId || locked || sampling} onclick={feedback}>回传当前值</button>
            </div>
          {/if}
        {:else if access && !inputs.length}<small>等待 MIDI 输入设备</small>{/if}
        {#if midiError}<small role="status">{midiError}</small>{/if}
      {/if}
    {/if}
    <AutomationClips {clips} reference={{ track: track.id, target }} points={selectedPoints.length ? selectedPoints : points}
      {tracks} {timeline} start={position(tick)} {describe} {onAct} disabled={Boolean(locked)} />
    <div class="automation-tools">
      <button type="button" disabled={locked} title="在播放头添加当前曲线值" onclick={() => {
        const at = clamp(Math.round(tick), 0, ticks);
        selection = [at];
        save(replacePoint(points, undefined, { tick: at, value: valueAt(at) }));
      }}>加点</button>
      {#if selected}
        <button type="button" disabled={locked} aria-label="移除所选自动化点" onclick={() => commit([])}>移除{active.length > 1 ? active.length : ''}</button>
        <button type="button" disabled={locked || !valid(transform(1, true), true)} title="复制到下一网格 (Ctrl+D)" onclick={() => commit(transform(1, true), true)}>复制</button>
      {/if}
      {#if !selected}<output>{describe(playedValue)}</output>{/if}
    </div>
    {#if selected}
      <div class="automation-tools">
        {#if !switched}
          <select aria-label="所选点后续曲线" value={selected.curve ?? 'linear'} disabled={locked}
            onchange={event => {
              const curve = event.currentTarget.value as AutomationPoint['curve'];
              commit(active.map(point => ({ ...point, curve })));
            }}>
            <option value="linear">线性</option><option value="step">阶跃</option><option value="bezier">贝塞尔</option>
          </select>
        {/if}
        <output>{describe(selected.value)}</output>
      </div>
      {#if !switched && selected.curve === 'bezier'}
        <input aria-label="贝塞尔弯曲度" type="range" min="-100" max="100" value={selected.bend ?? 50} disabled={locked}
          onchange={event => { const bend = event.currentTarget.valueAsNumber; commit(active.map(point => ({ ...point, bend }))); }} />
      {/if}
      {#if active.length > 1}
        <div class="automation-tools">
          <span>时间</span>
          {#each [0.5, 2] as factor}
            <button type="button" disabled={locked || !valid(transform(factor))} onclick={() => commit(transform(factor))}>{factor}×</button>
          {/each}
        </div>
      {/if}
    {/if}
  {/if}
</div>
<div class="automation-lane" title={available ? '双击加点 · 拖动框选 · Ctrl 多选 · Alt 临时关闭吸附' : undefined} class:available aria-label={name + ' · ' + label + '自动化曲线'} role="group" bind:this={region} ondblclick={addAt}
  onpointerdown={startBox} onpointermove={movePoint} onpointerup={endPoint}
  onpointercancel={() => { drag = box = undefined; }} onlostpointercapture={() => { drag = box = undefined; }}>
  {#if available}
    <svg class:empty={!preview.length} aria-hidden="true" viewBox="0 0 1000 100" preserveAspectRatio="none">
      <path d={path} vector-effect="non-scaling-stroke" />
    </svg>
    {#if box}
      <div class="selection-box" style:left={Math.min(box.start, box.end) / ticks * 100 + '%'} style:width={Math.abs(box.end - box.start) / ticks * 100 + '%'}
        style:top={Math.min(box.top, box.bottom) + 'px'} style:height={Math.abs(box.bottom - box.top) + 'px'}></div>
    {/if}
    {#each preview as point (point.tick)}
      {@const description = `${label} · ${beatPosition(point.tick, timeline)} · ${describe(point.value)}`}
      <button type="button" class="automation-point" aria-label={description} title={description} disabled={locked} draggable={false}
        aria-pressed={active.some(item => item.tick === point.tick)} style:left={point.tick / ticks * 100 + '%'} style:top={`calc(6px + (100% - 12px) * ${1 - point.value / scale})`}
        onfocus={() => { if (!drag && !selection.includes(point.tick)) selection = [point.tick]; }}
        onclick={event => { if (!event.detail) selection = [point.tick]; }}
        onpointerdown={event => startPoint(event, point)} onkeydown={event => pointKey(event, point)}></button>
    {/each}
  {/if}
</div>

<style>
  .automation-heading { position: sticky; left: 0; z-index: 3; display: grid; align-content: center; gap: 3px; min-width: 0; padding: 4px 6px 4px 18px; background: var(--panel); border: solid var(--line-soft); border-width: 0 1px 1px 0; }
  .automation-heading select { width: 100%; min-height: 20px; min-width: 0; padding: 0 3px; font-size: 11.5px; }
  .selection-box { position: absolute; pointer-events: none; background: var(--selection); border: 1px solid var(--selection-line); }
  .automation-heading input { width: 100%; min-width: 0; margin: 0; }
  .automation-heading small { color: var(--subtle); }
  .automation-tools { display: flex; align-items: center; gap: 4px; font-size: 11px; }
  .automation-tools button { min-height: 20px; padding: 0 3px; }
  .automation-tools output { margin-left: auto; color: var(--brand-text); font-variant-numeric: tabular-nums; white-space: nowrap; }
  .automation-lane { position: relative; min-height: 58px; background: var(--lane-grid), var(--panel); border-bottom: 1px solid var(--line-soft); }
  .automation-lane.available { cursor: crosshair; user-select: none; touch-action: none; }
  .automation-lane svg { position: absolute; inset: 6px 0; width: 100%; height: calc(100% - 12px); overflow: visible; pointer-events: none; }
  .automation-lane path { fill: none; stroke: var(--brand-text); stroke-width: 1.5px; }
  .automation-lane .empty path { stroke: var(--subtle); stroke-dasharray: 5 4; }
  .automation-point { position: absolute; transform: translate(-50%, -50%); display: grid; place-content: center; width: 22px; height: 22px; min-width: 0; min-height: 0; padding: 0; font-size: 0; border: 0; background: transparent; cursor: grab; touch-action: none; }
  .automation-point[aria-pressed="true"] { background: transparent; }
  .automation-point::after { content: ''; width: 8px; height: 8px; border: 1px solid var(--brand-text); border-radius: 50%; background: var(--paper); }
  .automation-point[aria-pressed="true"]::after, .automation-point:hover::after { background: var(--brand-text); }
  .automation-point:active { cursor: grabbing; }
</style>
