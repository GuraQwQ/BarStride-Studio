<script lang="ts">
  import type { compareInstruments } from './candidate';

  let { changes, panel = false }: { changes: ReturnType<typeof compareInstruments>; panel?: boolean } = $props();
</script>

<section class="instrument-changes" class:panel aria-label="候选音色改动">
  <h3>音色改动</h3>
  <ul>
    {#each changes as change (change.track)}
      <li>
        <strong>{change.name}</strong>
        {#if change.changed}
          <div class="change">
            <span class="before"><span class="side">原版</span>{change.before}</span>
            <span aria-hidden="true">→</span>
            <span class="after"><span class="side">候选</span>{change.after}</span>
          </div>
        {/if}
        {#each change.macros as macro (macro.id)}
          <div class="macro-change">
            <span>{macro.label}</span>
            <span class="mono">{macro.before === null ? macro.after : `${macro.before} → ${macro.after}`}</span>
          </div>
        {/each}
      </li>
    {/each}
  </ul>
</section>

<style>
  .instrument-changes { min-width: 0; flex: none; font-size: 12px; }
  .instrument-changes.panel { padding: 6px 10px; }
  h3 { margin: 0 0 4px; font-size: 12px; }
  ul { max-height: 114px; overflow: auto; display: grid; gap: 4px; margin: 0; padding: 0; list-style: none; }
  li { display: grid; gap: 2px; min-width: 0; padding-top: 4px; border-top: 1px solid var(--line-soft); }
  strong { overflow-wrap: anywhere; }
  .change { display: flex; align-items: baseline; flex-wrap: wrap; gap: 2px 8px; }
  .change > span { overflow-wrap: anywhere; }
  .before, .side { color: var(--subtle); }
  .after { color: var(--brand-text); }
  .side { margin-inline-end: 5px; font-size: 11px; }
  .macro-change { display: flex; align-items: baseline; flex-wrap: wrap; gap: 2px 8px; }
</style>
