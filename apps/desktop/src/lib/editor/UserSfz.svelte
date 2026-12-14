<script lang="ts">
  import { studio, type StudioAction, type Track } from '../studio';
  import Icon from '../ui/Icon.svelte';
  import { hint } from '../ui/hint.svelte';

  let { track, busy, onAct, compact = false }: {
    track: Track;
    busy: boolean;
    onAct: (action: StudioAction) => void;
    compact?: boolean;
  } = $props();
  let choosing = $state(false);
  let error = $state('');

  async function choose() {
    choosing = true;
    error = '';
    try {
      const path = await studio.chooseSfz();
      if (path) onAct({ kind: 'import_user_sfz', track: track.id, path });
    } catch (failure) {
      error = String(failure);
    } finally {
      choosing = false;
    }
  }
</script>

<div class="sfz-wrap" class:compact>
  <button
    type="button"
    class:compact-btn={compact}
    aria-label="导入本地 SFZ"
    use:hint={{ title: '导入本地 SFZ 采样包', detail: '选择 .sfz 乐器文件并将同目录采样自动归集到当前工程' }}
    disabled={busy || choosing || track.frozen}
    onclick={() => void choose()}
  >
    <Icon name="folder" size={14} />
    {#if !compact}<span>导入本地 SFZ</span>{/if}
  </button>
  {#if error}<small class="error-text" role="alert">{error}</small>{/if}
</div>

<style>
  .sfz-wrap { display: inline-flex; flex-direction: column; gap: 4px; }
  .sfz-wrap button { display: inline-flex; align-items: center; justify-content: center; gap: 5px; }
  .compact-btn { min-width: 28px; padding-inline: 6px; }
</style>
