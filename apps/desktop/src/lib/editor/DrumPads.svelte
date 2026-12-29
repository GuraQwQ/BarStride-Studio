<script lang="ts">
  import { onDestroy } from 'svelte';
  import { studio, type StudioAction, type Track } from '../studio';
  import { hint } from '../ui/hint.svelte';
  import SampleEditor from './SampleEditor.svelte';

  let { track, busy, playing, onAct }: { track: Track; busy: boolean; playing:boolean; onAct: (action: StudioAction) => Promise<boolean> } = $props();
  let problem = $state('');
  let choosing = $state(false);
  let over = $state<number>();
  let selected = $state<number>();
  let hit = $state<number>();
  let hitFrame = 0;
  let hitTimer: ReturnType<typeof setTimeout> | undefined;

  function pulsePad(key: number) {
    cancelAnimationFrame(hitFrame);
    clearTimeout(hitTimer);
    hit = undefined;
    hitFrame = requestAnimationFrame(() => {
      hit = key;
      hitTimer = setTimeout(() => { if (hit === key) hit = undefined; }, 190);
    });
  }

  onDestroy(() => { cancelAnimationFrame(hitFrame); clearTimeout(hitTimer); });

  async function choose(key: number) {
    const id = track.id;
    choosing = true;
    problem = '';
    try {
      const path = await studio.chooseWav();
      if (path && track.id === id) await onAct({ kind: 'set_drum_pad', track: id, key, path });
    } catch (error) {
      problem = String(error);
    } finally {
      choosing = false;
    }
  }

  function drag(event: DragEvent, key: number) {
    if (!event.dataTransfer?.types.includes('Files')) return;
    event.preventDefault();
    event.stopPropagation();
    event.dataTransfer.dropEffect = busy || track.frozen ? 'none' : 'copy';
    if (!busy && !track.frozen) over = key;
  }

  function drop(event: DragEvent, key: number) {
    event.preventDefault();
    event.stopPropagation();
    over = undefined;
    if (busy || track.frozen) return;
    const files = event.dataTransfer?.files;
    const file = files?.item(0);
    if (files?.length !== 1 || !file || !/\.wav$/i.test(file.name)) {
      problem = '每个鼓垫接收一个 WAV 文件。';
      return;
    }
    problem = '';
    selected = key;
    void onAct({ kind: 'drop_drum_pad', track: track.id, key, file });
  }

  async function select(key: number, loaded: boolean) {
    selected = key;
    if (!loaded) return choose(key);
    const pad = track.drumPads[key];
    const id = track.id;
    if (pad.settings.chromatic) {
      if (playing) return;
      pulsePad(key);
      await onAct({kind:'preview_slice',track:id,key,from:pad.settings.start_frame,to:pad.settings.end_frame??pad.frames});
      return;
    }
    pulsePad(key);
    const velocity = Math.max(pad.settings.low_velocity, Math.min(100,pad.settings.high_velocity));
    if (await onAct({ kind: 'preview_note', track: id, pitch: key, velocity })) {
      if (track.drumPads[key]?.settings.mode !== 'one_shot') {
        await new Promise(resolve => setTimeout(resolve, 550));
      }
      void onAct({ kind: 'preview_note', track: id, pitch: key, velocity: 0 });
    }
  }
</script>

<fieldset class="pads">
  <legend>自定义鼓垫</legend>
  {#if Object.keys(track.drumPads).length}
    <button type="button" disabled={busy || choosing || !!track.frozen}
      use:hint={{title:'按根音映射采样',detail:'检测未指定根音的采样，按力度层重排键区，同音轮替。可整体撤销。'}}
      onclick={()=>void onAct({kind:'arrange',edit:{op:'map_samples',track:track.id}})}>按根音映射采样</button>
  {/if}
  <div class="grid">
    {#each (track.instrumentProfile?.drumMap ?? []) as [key, label] (key)}
      {@const sample = track.drumPads?.[key]}
      <button type="button" aria-pressed={selected === key} class:empty={!sample} class:loaded={Boolean(sample)} class:over={over === key} class:hit={hit === key} disabled={busy || choosing || track.frozen}
        ondragover={(event) => drag(event, key)} ondragleave={() => { if (over === key) over = undefined; }}
        ondrop={(event) => drop(event, key)} onclick={() => void select(key, !!sample)}
        aria-label={sample?.settings.chromatic ? `采样槽 ${key} · ${playing ? "选择" : "试听原声"} ${sample.name}` : sample ? `${label} MIDI ${key} 试听 ${sample.name}` : `${label} MIDI ${key} 选择 WAV`}
        use:hint={{
          title: sample ? `${label} · ${sample.name}` : `${label} · 空鼓垫`,
          detail: sample?.settings.chromatic ? `键区 ${sample.settings.low_key}–${sample.settings.high_key} · ${playing ? "播放中只选择鼓垫" : "点击独听这份原声"}` : sample ? `MIDI 键号 ${key} · 点击试听采样，拖入新 WAV 可替换` : `MIDI 键号 ${key} · 点击选择或直接拖入 WAV 音频加载鼓垫`,
          badge: `K${key}`,
        }}>
        <span class="pad-key mono">{key}</span>
        <span class="pad-name">{sample?.name ?? '+'}</span>
        <i class="pad-led" aria-hidden="true"></i>
      </button>
    {/each}
  </div>
  {#if selected !== undefined && track.drumPads?.[selected]}
    {@const key = selected}
    <div class="actions">
      <button type="button" disabled={busy || choosing || track.frozen} onclick={() => void choose(key)}>更换 WAV</button>
      <button type="button" disabled={busy || choosing || track.frozen} onclick={() => void onAct({ kind: 'set_drum_pad', track: track.id, key, path: null })}>清空鼓垫</button>
    </div>
    {#key JSON.stringify([track.id, key, track.drumPads[key]])}
      <SampleEditor track={track.id} pitch={key} pad={track.drumPads[key]} disabled={busy || choosing || !!track.frozen} {onAct} />
    {/key}
  {/if}
  {#if problem}<p role="status">{problem}</p>{/if}
</fieldset>

<style>
  .pads { display: grid; gap: 8px; min-width: 0; border: 1px solid var(--line); border-radius: 8px; padding: 8px; background: var(--canvas); }
  .pads legend { padding-inline: 4px; color: var(--subtle); font-size: 11.5px; font-weight: 600; }
  .grid { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 5px; }
  .grid button {
    position: relative;
    min-height: 48px;
    min-width: 0;
    aspect-ratio: 1.12 / 1;
    display: grid;
    align-content: space-between;
    padding: 5px 5px 8px;
    border-radius: 6px;
    text-align: left;
    overflow: hidden;
    transition: transform 90ms var(--ease), border-color 120ms var(--ease), background-color 120ms var(--ease), box-shadow 120ms var(--ease);
  }
  .grid button.empty {
    border-style: dashed;
    border-color: var(--line-soft);
    background: color-mix(in srgb, var(--panel) 65%, transparent);
    color: var(--subtle);
  }
  .grid button.empty .pad-name { justify-self: center; font-size: 13px; opacity: 0.45; }
  .grid button.empty .pad-led { opacity: 0; }
  .grid button.empty:hover:enabled { border-color: var(--hover-border); background: var(--surface-hover); }
  .grid button.loaded {
    background: linear-gradient(180deg, color-mix(in srgb, var(--track-accent, var(--focus)) 16%, var(--paper)) 0%, color-mix(in srgb, var(--track-accent, var(--focus)) 7%, var(--panel)) 100%);
    border-color: color-mix(in srgb, var(--track-accent, var(--focus)) 48%, var(--line));
    box-shadow: inset 0 1px 0 rgb(255 255 255 / 10%);
  }
  .grid button.loaded .pad-led {
    position: absolute;
    left: 6px;
    right: 6px;
    bottom: 3px;
    height: 2px;
    border-radius: 999px;
    background: var(--track-accent, var(--focus));
    box-shadow: 0 0 5px color-mix(in srgb, var(--track-accent, var(--focus)) 55%, transparent);
  }
  .grid button:active:enabled { transform: scale(0.95); }
  .pad-key { font-size: 9.5px; color: var(--subtle); line-height: 1; }
  .pad-name { display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 11px; font-weight: 500; }
  .grid button[aria-pressed="true"] { border-color: var(--track-accent, var(--focus)); background: var(--selection); box-shadow: inset 0 0 0 1px var(--track-accent, var(--focus)); }
  .grid button.over { border-color: var(--track-accent, var(--focus)); border-style: solid; background: var(--selection); transform: scale(1.03); }
  .grid button.hit { animation: pad-hit 190ms var(--ease-out); }
  @keyframes pad-hit {
    0% { transform: scale(0.95); box-shadow: 0 0 0 0 color-mix(in srgb, var(--track-accent, var(--focus)) 50%, transparent); }
    45% { transform: scale(1.02); box-shadow: 0 0 0 3px color-mix(in srgb, var(--track-accent, var(--focus)) 22%, transparent); }
    100% { transform: scale(1); box-shadow: 0 0 0 0 color-mix(in srgb, var(--track-accent, var(--focus)) 0%, transparent); }
  }
  .actions { display: flex; flex-wrap: wrap; gap: 6px; }
  p { margin: 0; }
</style>
