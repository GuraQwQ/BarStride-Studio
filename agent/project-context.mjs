import { createHash } from "node:crypto";

const fullOverviewBytes = 16 * 1024;
const byId = (a, b) => a.id - b.id;
const excerpt = (value, length) => typeof value === "string" && value.length > length ? `${value.slice(0, length)}…` : value;

export function projectContext(request, state, profile) {
  const selection = {
    selected_clip: request.clip, selected_section: request.section?.id, selected_bars: request.anchor,
    selected_notes: request.note_ids, bar_ticks: request.bar_ticks, anchor_ticks: request.anchor_ticks,
  };
  const project = request.project;
  if (!project) return { text: JSON.stringify(selection), overview: "full" };

  const { revision, bpm_tenths, time_sig_num, time_sig_den, timing_points, micros_per_quarter, timeline_end, key_signature, end } = project;
  const tracks = (project.tracks ?? []).slice().sort(byId);
  const sections = (project.sections ?? []).slice().sort(byId);
  const memory = project.memory ?? [];
  const bytes = Math.min(fullOverviewBytes, Math.max(2048, Math.floor((request.context_window || 65536) / 4)));
  const full = Buffer.byteLength(JSON.stringify(project)) <= bytes;
  const overview = full ? "full" : "summary";
  const locked = [];
  let clipsTotal = 0;
  const trackIndex = tracks.map((track, index) => {
    const midi = track.clips ?? [];
    const audio = track.audio_clips ?? [];
    const clips = midi.length + audio.length;
    clipsTotal += clips;
    for (const clip of midi) if (clip.agent_locked) locked.push(clip.id);
    if (full) {
      // 保护状态来自消息尾部的当前轮，片段索引可以跨锁定变更复用。
      const clips = midi.slice().sort(byId).map(({ agent_locked, ...clip }) => clip);
      return { ...track, clips, audio_clips: audio.slice().sort(byId) };
    }
    const clipIndex = index < 8 ? [...midi, ...audio].sort((a, b) => a.start - b.start || byId(a, b)) : [];
    const stride = Math.ceil(clipIndex.length / 8);
    return { id: track.id, name: excerpt(track.name, 96), role: track.role, kind: track.kind,
      clip_count: clips, output_bus: track.output_bus, instrument_loaded: track.instrument_loaded,
      effects: track.effects?.slice(0, 8),
      clip_index: index < 8 ? clipIndex.filter((_, i) => i % stride === 0)
        .map(({ id, start, length, note_count }) => ({ id, start, length, note_count })) : undefined };
  });
  const index = {
    tracks: full ? trackIndex : trackIndex.slice(0, 32),
    sections: full ? sections : sections.slice(0, 24).map(item => ({ ...item,
      name: excerpt(item.name, 96), chords: excerpt(item.chords, 160) })),
    tracks_total: tracks.length, clips_total: clipsTotal, sections_total: sections.length,
    memory: full ? memory : memory.slice(-4).map(item => excerpt(item, 180)), memory_total: memory.length,
  };
  const context = {
    creative_rules: project.creative_rules, overview, revision, bpm_tenths, time_sig_num, time_sig_den, timing_points, micros_per_quarter, timeline_end, key_signature, end,
    ...selection, section_in_scope: !full && sections.findIndex(section => section.id === request.section?.id) >= 24
      ? request.section : undefined,
    neighbors: request.companions?.slice(0, full ? 16 : 8),
    locked_clips: locked.sort((a, b) => a - b).slice(0, 64), locked_clips_total: locked.length,
  };
  if (!state || !Number.isSafeInteger(revision)) {
    return { text: JSON.stringify({ ...context, project_index: index }), overview };
  }

  const id = createHash("sha256").update(JSON.stringify([2, state.compactions, profile, index])).digest("hex").slice(0, 24);
  const anchor = state.turns.findLast(turn => typeof turn.project_context === "string");
  if (anchor?.project_context === id) {
    return { text: JSON.stringify({ ...context, same_as_context: id }), overview: "summary" };
  }
  return { text: JSON.stringify({ ...context, context_id: id, project_index: index }), overview, id };
}
