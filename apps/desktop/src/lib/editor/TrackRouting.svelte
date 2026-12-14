<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { SendTap, StudioAction, Track } from '../studio';
  import { hint } from '../ui/hint.svelte';

  let { track, tracks, busy, onAct, strip = false, showSends = true, companion }: {
    track: Track;
    tracks: Track[];
    busy: boolean;
    onAct: (action: StudioAction) => Promise<boolean>;
    strip?: boolean;
    showSends?: boolean;
    companion?: Snippet;
  } = $props();

  let sendTarget = $state('');
  const buses = $derived(tracks.flatMap((item, index) =>
    item.kind === 'bus' && item.id !== track.id ? [{ id: item.id, name: item.name || 'Bus ' + (index + 1) }] : []));
  const availableSends = $derived(buses.filter(bus => !track.sends.some(send => send.bus === bus.id)));
  const selectedSend = $derived(availableSends.find(bus => String(bus.id) === sendTarget));
  const inputCount = $derived(tracks.filter(source =>
    source.outputBus === track.id || source.sends.some(send => send.bus === track.id)).length);
</script>

<div class="routing" class:strip>
  {#if track.kind === 'bus'}<span class="bus-inputs">输入轨道数 · {inputCount}</span>{/if}
  <div class="routing-row" class:paired={!strip && Boolean(companion)}>
    <label class="output" use:hint={strip ? { title: '轨道输出路由', detail: '选择该通道信号送往主输出或某个 Bus 编组总线' } : undefined}>
      <span class="field-caption">{strip ? '输出' : '轨道输出'}</span>
      <select aria-label="轨道输出" value={track.outputBus ?? ''} disabled={busy}
        onchange={async event => {
          const select = event.currentTarget;
          if (!await onAct({kind: 'set_track_output', track: track.id, bus: Number(select.value) || null})) {
            select.value = String(track.outputBus ?? '');
          }
        }}>
        <option value="">主输出</option>
        {#each buses as bus (bus.id)}<option value={bus.id}>{bus.name}</option>{/each}
      </select>
    </label>
    {#if !strip && companion}
      {@render companion()}
    {/if}
  </div>
    {#if buses.length && showSends}
      <div class="sends">
        <h3>发送</h3>
        {#each track.sends as send (send.bus)}
          {@const label = buses.find(bus => bus.id === send.bus)?.name ?? String(send.bus)}
          <div class="send">
            <label>
              <span class="send-name" title={label}>{label}</span>
              <input type="number" step="1" min="-60" max="6" value={send.db} disabled={busy} aria-label={label + ' 发送音量'}
                onchange={(event) => {
                  const input = event.currentTarget;
                  if (input.validity.valid && Number.isInteger(input.valueAsNumber)) {
                    void onAct({kind: 'set_track_send', track: track.id, bus: send.bus, db: input.valueAsNumber, tap: send.tap});
                  } else input.value = String(send.db);
                }} />
              <span>dB</span>
            </label>
            <button disabled={busy} aria-label={'移除至 ' + label + ' 的发送'}
              onclick={() => onAct({kind: 'set_track_send', track: track.id, bus: send.bus, db: null})}>移除</button>
          </div>
          <select value={send.tap} aria-label={label + ' 发送位置'} disabled={busy} onchange={async event => {
            const select = event.currentTarget;
            if (!await onAct({kind: 'set_track_send', track: track.id, bus: send.bus, db: send.db, tap: select.value as SendTap})) {
              select.value = send.tap;
            }
          }}>
            <option value="pre_fx">效果前</option>
            <option value="pre_fader">效果后 · 推子前</option>
            <option value="post_fader">推子后</option>
          </select>
        {/each}
        {#if availableSends.length}
          <div class="send">
            <select aria-label="发送目标" bind:value={sendTarget} disabled={busy}>
              <option value="">选择 Bus</option>
              {#each availableSends as bus (bus.id)}<option value={String(bus.id)}>{bus.name}</option>{/each}
            </select>
            <button disabled={busy || !selectedSend} onclick={async () => {
              if (selectedSend && await onAct({kind: 'set_track_send', track: track.id, bus: selectedSend.id, db: -12})) sendTarget = '';
            }}>添加发送</button>
          </div>
        {/if}
      </div>
    {/if}
</div>

<style>
  .routing { display: grid; gap: 8px; min-width: 0; }
  .routing-row { display: grid; gap: 6px; min-width: 0; }
  .routing-row.paired { grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 8px; }
  label, .bus-inputs { color: var(--subtle); }
  .output { display: grid; gap: 3px; min-width: 0; }
  .field-caption { font-size: 11px; color: var(--subtle); }
  .output select { width: 100%; min-width: 0; }
  .send, .send label { display: flex; align-items: center; gap: 6px; min-width: 0; }
  .send select, .send label { flex: 1; min-width: 0; }
  .bus-inputs, .strip { font-size: 12px; }
  .sends { display: grid; grid-template-columns: minmax(0, 1fr); gap: 6px; }
  .send-name { overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
  .send input { width: 54px; flex: 0 0 54px; }
  .strip { border-top: 1px solid var(--line); padding-top: 8px; }
  .strip .field-caption { font-size: 10.5px; }
  .strip .output select { min-height: 24px; padding: 1px 22px 1px 6px; font-size: 11.5px; }
  .strip .send { flex-wrap: wrap; }
  .strip .send select { flex-basis: 100%; }
  .strip .sends select { min-width: 0; width: 100%; }
  .strip .send button { white-space: nowrap; padding-inline: 6px; }
  .strip .send:has(input) { align-items: end; }
  .strip .send label { display: grid; grid-template-columns: auto 1fr; }
  .strip .send-name { grid-column: 1 / -1; }
</style>
