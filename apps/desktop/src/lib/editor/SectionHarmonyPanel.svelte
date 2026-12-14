<script lang="ts">
  import { studio } from '../studio';
  import type { AccompanimentPart, Section, SectionHarmony, StudioAction } from '../studio';

  let { section, sections, revision, busy, pending, onAct }: {
    section: Section;
    sections: Section[];
    revision: number;
    busy: boolean;
    pending: boolean;
    onAct: (action: StudioAction) => Promise<boolean>;
  } = $props();

  let report = $state<SectionHarmony | null>(null);
  let draft = $state<string | null>(null);
  const choices = [{ id: 'chords', label: '和弦' }, { id: 'bass', label: '贝斯' }, { id: 'drums', label: '鼓组' }] as const;
  let parts = $state<AccompanimentPart[]>(['chords', 'bass', 'drums']);
  let neighborId = $state<number | null>(null);
  let loading = $state(false);
  let error = $state('');
  const current = $derived(report?.revision === revision);
  const canFill = $derived(current && report?.bars.every(bar => bar.suggestion !== null));
  const chords = $derived(draft ?? section.chords ?? '');
  const changed = $derived(chords.trim() !== (section.chords ?? ''));
  const neighbors = $derived(sections.filter(item => item.startBar + item.bars === section.startBar || section.startBar + section.bars === item.startBar));
  const neighbor = $derived(neighbors.find(item => item.id === neighborId));
  const missingChords = $derived(neighbor && (!section.chords || changed || !neighbor.chords));
  const tooLong = $derived(section.bars > 16 || (neighbor?.bars ?? 0) > 16);
  const canArrange = $derived(!busy && !pending && Boolean(chords.trim()) && parts.length > 0 && !tooLong && !missingChords);

  function keepButtonSpace(event: KeyboardEvent) {
    if (event.key === ' ') event.stopPropagation();
  }

  async function analyze() {
    loading = true;
    error = '';
    try {
      report = await studio.analyzeSectionHarmony(section.id);
    } catch (cause) {
      error = String(cause);
    } finally {
      loading = false;
    }
  }

  async function saveChords() {
    if (await onAct({ kind: 'set_section_chords', section: section.id, chords: chords.trim() || null })) {
      draft = null;
    }
  }

  function arrange(event: SubmitEvent) {
    event.preventDefault();
    if (!canArrange) return;
    if (neighbor) {
      void onAct({ kind: 'propose_sections_arrangement', sections: [section.id, neighbor.id], parts });
    } else {
      void onAct({ kind: 'propose_section_arrangement', section: section.id, chords: changed ? chords.trim() : undefined, parts });
    }
  }

  function proposeTransition(kind: 'propose_drum_fill' | 'propose_bass_transition' | 'propose_voice_leading') {
    if (neighbor) void onAct({ kind, sections: [section.id, neighbor.id] });
  }
</script>

<section class="harmony" aria-label="段落和声">
  <div class="heading">
    <h2>{section.name}</h2>
    <span>第 {section.bars === 1 ? section.startBar : `${section.startBar}–${section.startBar + section.bars - 1}`} 小节</span>
  </div>
  <div class="actions">
    <button type="button" disabled={busy || loading} onkeydown={keepButtonSpace} onclick={analyze}>{loading ? '分析中…' : '分析和声'}</button>
    {#if canFill && report}
      <button type="button" disabled={busy || loading} onkeydown={keepButtonSpace} onclick={() => { draft = report?.bars.map(bar => bar.suggestion).join(' ') ?? ''; }}>填入建议</button>
    {/if}
  </div>
  {#if error}<p role="alert" class="error">{error}</p>{/if}
  {#if report && current}
    <table aria-label="逐小节和声建议">
      <thead><tr><th scope="col">小节</th><th scope="col">和弦建议</th><th scope="col">MIDI 音高类</th></tr></thead>
      <tbody>
        {#each report.bars as bar (bar.bar)}
          <tr><th scope="row">{bar.bar}</th>
            <td>{bar.suggestion ?? (bar.matches.length ? `待确认 · ${bar.matches.join(' / ')}` : '待确认')}</td>
            <td>{bar.pitchClasses.join(' · ') || '—'}</td>
          </tr>
        {/each}
      </tbody>
    </table>
  {:else if report}
    <p role="status">工程已更新，可重新分析。</p>
  {/if}
  <form onsubmit={arrange}>
    <label for="section-chords">和弦进行</label>
    <input id="section-chords" value={chords} oninput={event => { draft = event.currentTarget.value; }}
      maxlength="512" placeholder="Dm7 G/B Cmaj7" spellcheck="false" disabled={busy} />
    <div class="actions">
      <button type="button" disabled={busy || !changed} onkeydown={keepButtonSpace} onclick={saveChords}>
        {section.chords && !chords.trim() ? '清除段落和弦' : '保存段落和弦'}
      </button>
      {#if changed}<p>未保存的编辑仅用于本次编曲。</p>
      {:else if section.chords}<p role="status">已确认和弦</p>{/if}
    </div>
    {#if neighbors.length}
      <label for="section-neighbor">编曲范围</label>
      <select id="section-neighbor" bind:value={neighborId} disabled={busy}>
        <option value={null}>仅本段</option>
        {#each neighbors as item (item.id)}
          <option value={item.id}>与{item.name}联合编曲（第 {item.startBar} 小节起）</option>
        {/each}
      </select>
    {/if}
    <fieldset disabled={busy}>
      <legend>编曲声部</legend>
      {#each choices as choice (choice.id)}
        <label><input type="checkbox" value={choice.id} bind:group={parts} /> {choice.label}</label>
      {/each}
    </fieldset>
    <button class="primary" type="submit" disabled={!canArrange} onkeydown={keepButtonSpace}>生成伴奏方案</button>
    {#if pending}<p>请先审查当前候选。</p>
    {:else if tooLong}<p>每段可编排 1–16 小节。</p>
    {:else if missingChords}<p>请先保存两段的和弦进行。</p>{/if}
  </form>
  {#if neighbor}
    <div class="transition-actions">
      <p>{neighbor.startBar < section.startBar ? neighbor.name : section.name}的最后一拍</p>
      <div class="actions">
        <button type="button" disabled={busy || pending} onkeydown={keepButtonSpace} onclick={() => proposeTransition('propose_drum_fill')}>生成鼓组填花</button>
        <button type="button" disabled={busy || pending || missingChords} onkeydown={keepButtonSpace} onclick={() => proposeTransition('propose_bass_transition')}>生成贝斯连接音</button>
      </div>
      <p>{neighbor.startBar < section.startBar ? section.name : neighbor.name}的开头和弦</p>
      <div class="actions">
        <button type="button" disabled={busy || pending} onkeydown={keepButtonSpace} onclick={() => proposeTransition('propose_voice_leading')}>衔接和弦声部</button>
      </div>
    </div>
  {/if}
</section>

<style>
  .harmony, form { display: grid; gap: 8px; padding: 12px; }
  form { padding: 0; }
  .heading, .actions { display: flex; align-items: baseline; flex-wrap: wrap; gap: 6px 8px; }
  .heading span, p { color: var(--subtle); font-size: 12px; margin: 0; }
  .transition-actions { display: grid; gap: 5px; border-top: 1px solid var(--line); padding-top: 8px; }
  p.error { color: var(--danger); }
  input { width: 100%; }
  fieldset { border: 0; padding: 0; margin: 0; display: flex; gap: 8px; flex-wrap: wrap; }
  fieldset label { display: inline-flex; align-items: center; gap: 3px; }
  fieldset input { width: auto; margin: 0; }
  table { width: 100%; border-collapse: collapse; text-align: left; font-size: 12px; }
  th, td { padding: 4px; border-bottom: 1px solid var(--line-soft); overflow-wrap: anywhere; }
  th { font-weight: 600; }
</style>
