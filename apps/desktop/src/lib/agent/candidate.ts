import { pitchName } from '../studio';
import type { CandidateEdit, Clip, Track } from '../studio';

export function noteChange(edit: CandidateEdit): string {
  if (edit.deleted) return `删除 ${pitchName(edit.after.pitch)}`;
  if (!edit.before) return `新增 ${pitchName(edit.after.pitch)}`;
  const { before, after } = edit;
  if (before.pitch !== after.pitch) return `${pitchName(before.pitch)} → ${pitchName(after.pitch)}`;
  if (before.velocity !== after.velocity) return `${pitchName(after.pitch)} · 力度 ${before.velocity} → ${after.velocity}`;
  if (before.length !== after.length) return `${pitchName(after.pitch)} · 时值 ${before.length} → ${after.length}`;
  const shift = after.start - before.start;
  return `移动 ${pitchName(after.pitch)} · ${shift > 0 ? '+' : ''}${shift} ticks`;
}

export function alignClips(left: Clip | null, right: Clip | null): [Clip, Clip] | null {
  const source = left ?? right;
  if (!source) return null;
  const first = Math.min(left?.start ?? source.start, right?.start ?? source.start);
  const last = Math.max((left?.start ?? source.start) + (left?.length ?? source.length), (right?.start ?? source.start) + (right?.length ?? source.length));
  const align = (clip: Clip | null): Clip => ({
    ...(clip ?? source), start: first, length: last - first,
    notes: clip?.notes.map(note => ({ ...note, start: note.start + clip.start - first })) ?? [],
    midiControls: clip?.midiControls?.map(event => ({ ...event, tick: event.tick + clip.start - first })) ?? [],
  });
  return [align(left), align(right)];
}

export function compareNotes(original: Clip, alternate: Clip): CandidateEdit[] {
  const before = new Map(original.notes.map(note => [note.id, note]));
  const after = new Map(alternate.notes.map(note => [note.id, note]));
  const changes: CandidateEdit[] = [];
  for (const note of original.notes) {
    const next = after.get(note.id);
    if (!next) changes.push({ before: note, after: note, deleted: true });
    else if (note.start !== next.start || note.length !== next.length || note.pitch !== next.pitch || note.velocity !== next.velocity) {
      changes.push({ before: note, after: next });
    }
  }
  for (const note of alternate.notes) if (!before.has(note.id)) changes.push({ before: null, after: note });
  return changes;
}

export function compareInstruments(tracks: Track[], preview: Track[]) {
  const beforeById = new Map(tracks.filter(track => track.kind === 'midi').map(track => [track.id, track]));
  return preview.flatMap(after => {
    const before = beforeById.get(after.id);
    if (!before || after.kind !== 'midi') return [];
    const name = (track: Track) => track.instrument?.split(/[\\/]/).at(-1) ?? track.instrumentProfile?.name ?? '内置乐器';
    const identity = (track: Track) => track.instrument ?? track.instrumentProfile?.id;
    const changed = identity(before) !== identity(after);
    const previousMacros = new Map(before.instrumentProfile?.macros?.map(macro => [macro.id, macro]));
    const macros = (after.instrumentProfile?.macros ?? []).flatMap(macro => {
      const oldMacro = previousMacros.get(macro.id);
      const oldValue = oldMacro ? before.instrumentMacros[macro.id] ?? oldMacro.default : null;
      const newValue = after.instrumentMacros[macro.id] ?? macro.default;
      if (changed ? newValue === macro.default : oldValue === newValue) return [];
      return [{ id: macro.id, label: macro.label, before: oldValue, after: newValue }];
    });
    return changed || macros.length ? [{ track: after.id, name: after.name || `MIDI 轨 #${after.id}`, before: name(before), after: name(after), changed, macros }] : [];
  });
}
