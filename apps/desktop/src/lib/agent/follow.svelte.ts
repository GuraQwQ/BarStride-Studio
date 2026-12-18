import { motionDuration } from '../preferences';
import type { Clip, Note, Snapshot, CandidateEdit } from '../studio';

export type Take = {
  clip: Clip;
  track: number;
  group: number;
  title: string;
  token?: string;
};

// 跟随只读 Rust 已校验的投影，不在前端重算提案或分配音符 ID。
function takes(view: Snapshot): Take[] {
  const live = view.agentPreview;
  if (live) return live.clip ? [{ ...live, clip: live.clip }] : [];
  const c = view.candidate;
  if (!c?.fresh || !c.reviewId) return [];
  const clips = new Map(c.previewTracks.flatMap(t => t.clips.map(clip => [clip.id, clip] as const)));
  const original = new Set(view.project.tracks.flatMap(t => t.clips.map(c => c.id)));
  const byClip = new Map<number, Take>();
  for (const g of c.groups) {
    const clip = clips.get(g.clip);
    if (g.enabled && g.fresh && clip && !clip.audio && (g.edits.length || !original.has(clip.id))) {
      byClip.set(clip.id, { clip, track: g.track, group: g.id, title: g.title });
    }
  }
  return [...byClip.values()];
}

function changedNotes(clip: Clip, prior?: Clip): Note[] {
  const before = new Map(prior?.notes.map(n => [n.id, n]));
  return clip.notes.filter(n => {
    const old = before.get(n.id);
    return !old || n.start !== old.start || n.length !== old.length || n.pitch !== old.pitch || n.velocity !== old.velocity;
  }).sort((a, b) => a.start - b.start || a.id - b.id);
}

export class Follow {
  current = $state.raw<Take | null>(null);
  focus = $state.raw<CandidateEdit | null>(null);
  paused = $state(false);
  selected = $state<number[]>([]);
  choices = $state.raw<Take[]>([]);
  count = $state(0);
  total = $state(0);
  private timer?: ReturnType<typeof setTimeout>;
  private complete: Take | null = null;

  stop(pause = false) {
    clearTimeout(this.timer);
    this.current = this.complete = null;
    this.selected = [];
    this.focus = null;
    this.paused = pause;
    this.choices = [];
    this.total = 0;
  }

  choose(id: number, open: (take: Take) => void) {
    const take = this.choices.find(t => t.clip.id === id);
    if (!take) return;
    this.interact();
    this.current = this.complete = take;
    this.focus = null;
    this.selected = [];
    this.total = 0;
    open(take);
  }

  interact() {
    clearTimeout(this.timer);
    if (this.complete) this.current = this.complete;
    this.count = this.total;
    this.paused = true;
  }

  sync(previous: Snapshot | null, view: Snapshot, enabled: boolean, open: (take: Take) => void, force = false) {
    if (!view.agentPreview && !view.candidate) {
      if (!view.conversation.running || this.current) this.stop();
      return;
    }
    const prior = previous?.agentPreview?.token ?? previous?.candidate?.reviewId;
    const now = view.agentPreview?.token ?? view.candidate?.reviewId;
    if (!force && now === prior && view.project.revision === previous?.project.revision) return;
    if (!enabled && !force) { this.stop(); return; }
    const choices = takes(view);
    if (this.paused && !force) {
      const keep = choices.find(t => t.clip.id === this.current?.clip.id);
      if (!keep) this.stop(true);
      else {
        this.choices = choices;
        this.current = this.complete = keep;
        this.total = 0;
      }
      return;
    }
    const priorClips = new Map([...(view.project.tracks ?? []), ...(previous?.candidate?.previewTracks ?? [])]
      .flatMap(t => t.clips.map(clip => [clip.id, clip] as const)));
    const queue = choices.flatMap(take => {
      const id = take.clip.id;
      const old = previous?.agentPreview?.clip;
      const baseline = old?.id === id ? old : priorClips.get(id);
      const notes = changedNotes(take.clip, baseline);
      return notes.length || force || this.current?.clip.id === id || !baseline || baseline.notes.length !== take.clip.notes.length
        ? [{ take, notes }] : [];
    });
    this.stop();
    this.choices = choices;
    const advance = () => {
      const item = queue.shift();
      if (!item) return;
      const { take, notes } = item;
      this.complete = take;
      this.selected = [];
      open(take);
      // 只改变画面。大批次按帧分块，播放、审批和手势不等待动画。
      const steps = motionDuration(60) ? Math.ceil(notes.length / 40) : notes.length;
      const changed = new Set(notes.map(n => n.id));
      const keep = take.clip.notes.filter(n => !changed.has(n.id));
      this.total = notes.length;
      this.count = 0;
      const draw = () => {
        this.count = Math.min(notes.length, this.count + steps);
        const point = notes[this.count - 1] ?? take.clip.notes[0];
        this.focus = point ? { before: null, after: point } : null;
        this.current = this.count === notes.length ? take : {
          ...take, clip: { ...take.clip, notes: keep.concat(notes.slice(0, this.count)) },
        };
        if (this.count < notes.length) this.timer = setTimeout(draw, 70);
        else if (queue.length) this.timer = setTimeout(advance, motionDuration(250));
      };
      draw();
    };
    advance();
  }
}
