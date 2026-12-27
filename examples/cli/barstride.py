"""用 Python 标准库操作已有工程。所有写请求只暂存候选。"""
import json
import subprocess
from collections import defaultdict
from contextlib import contextmanager
from math import ceil


_PARTS = {
    "drums": ("鼓组", "builtin:drums/basic", -19),
    "bass": ("贝斯", "builtin:synth/reese_bass", -12),
    "chords": ("和弦", "builtin:synth/air_pad", -9),
    "lead": ("主旋律", "builtin:synth/liquid_keys", -8),
}
_NOTES_PER_GROUP = 128


def _note(event):
    if not isinstance(event, (list, tuple)) or len(event) != 4:
        raise ValueError("每个音符须提供起始拍、时值、MIDI 音高和力度")
    start, length, pitch, velocity = event
    if (type(start) not in (int, float) or type(length) not in (int, float)
            or start < 0 or length <= 0 or start * 960 % 1 or length * 960 % 1):
        raise ValueError("起始拍须非负，时值须为正，两者须能换算为整数 tick（每四分音符 960 tick）")
    if type(pitch) is not int or not 0 <= pitch <= 127 or type(velocity) is not int or not 1 <= velocity <= 127:
        raise ValueError("MIDI 音高须为 0–127 的整数，力度须为 1–127 的整数")
    return dict(start=int(start * 960), length=int(length * 960), pitch=pitch, velocity=velocity)


def _note_groups(title, clip, operations):
    for i in range(0, len(operations), _NOTES_PER_GROUP):
        yield dict(tool="propose_note_batch",
                   args=dict(clip=clip, title=title, operations=operations[i:i + _NOTES_PER_GROUP]))


def _note_key(note):
    return note["start"], note["length"], note["pitch"], note["velocity"]


class CommandError(RuntimeError):
    def __init__(self, reply):
        self.info = reply["error_info"]
        super().__init__(reply["error"])


class Session:
    def __init__(self, process):
        self._process = process
        self._seq = 0
        self.disconnected = False

    def call(self, op, **fields):
        self._seq += 1
        line = json.dumps(dict(fields, op=op, id=self._seq), ensure_ascii=False, allow_nan=False)
        print(line, file=self._process.stdin, flush=True)
        response = self._process.stdout.readline()
        if not response:
            raise EOFError("工作台已关闭")
        reply = json.loads(response)
        if reply["id"] != self._seq:
            raise RuntimeError("工作台回执 ID 不匹配")
        if not reply["ok"]:
            self.disconnected = reply["error_info"]["code"] == "WORKBENCH_DISCONNECTED"
            raise CommandError(reply)
        return reply["data"]

    def snapshot(self):
        return self.call("snapshot", reply="compact")

    def agent_tool(self, state, name, args, *, scope=None):
        """用最近的快照或工具回执调用制作工具。"""
        return self.call("agent_tool", context_id=state["context_id"], name=name, args=args, scope=scope)

    def search_audio(self, **query):
        return self.call("search_audio", **query)

    def _batch(self, snapshot, groups, scope=None):
        return self.call("propose_batch", reply="compact", if_context=snapshot["context_id"],
                         expected_revision=snapshot["revision"],
                         expected_candidate=snapshot["candidate_version"], scope=scope,
                         groups=groups)

    def propose_audio_plan(self, snapshot, lanes, scope=None):
        return self._batch(snapshot, [dict(tool="propose_audio_plan", args=dict(lanes=lanes))], scope)

    def propose_score(self, score, *, bars=8):
        """暂存 drums、bass、chords、lead 四个新声部，每行是从零起的四分音符拍、时值、音高、力度。"""
        if not isinstance(score, dict) or score.keys() != _PARTS.keys():
            raise ValueError("曲谱须包含 drums、bass、chords、lead 四个声部")
        if type(bars) is not int or bars < 1:
            raise ValueError("小节数须为正整数")
        for role, events in score.items():
            if not isinstance(events, (list, tuple)) or not events:
                raise ValueError(f"{_PARTS[role][0]}须提供非空音符列表")
        state = self.snapshot()
        if state["candidate_version"] or state.get("recoverable_candidate"):
            raise ValueError("已有待审候选，请先复核，改稿请使用原制谱回执")
        required = sum(2 + ceil(len(events) / _NOTES_PER_GROUP) for events in score.values())
        limit = state["group_limits"]["batch"]
        if required > limit:
            raise ValueError(f"制谱需要 {required} 组，单批上限为 {limit} 组，请缩短曲谱或调整组数上限")
        end = self.call("time_map", bar=bars + 1, if_context=state["context_id"])["tick"]
        groups, indices = [], {}
        for role, (title, instrument, db) in _PARTS.items():
            indices[role] = len(groups)
            ref = len(groups) + 1
            groups.append(dict(tool="propose_track_and_clip", args=dict(
                operation="add_clip", name=title, title=title, role=role, start=0, length=end, db=db)))
            voice = dict(track={"$ref": f"{ref}.track"}, instrument=instrument)
            if role == "bass":
                # 收窄 Reese 扫频的中频谐波，给主旋律留出空间。
                voice["macros"] = [dict(id="brightness", value=8), dict(id="release", value=35)]
            groups.append(dict(tool="propose_track_instrument", args=voice))
            inserts = [dict(kind="insert", note=_note(event)) for event in score[role]]
            groups.extend(_note_groups(title, {"$ref": f"{ref}.clip"}, inserts))
        result = self._batch(state, groups)
        created = {role: result["groups"][index] for role, index in indices.items()}
        return dict(context_id=result["context_id"], revision=result["revision"],
                    candidate_version=result["candidate_version"], bars=bars,
                    tracks={role: group["track"] for role, group in created.items()},
                    clips={role: group["clip"] for role, group in created.items()},
                    notes={role: len(score[role]) for role in _PARTS})

    def revise_score(self, state, role, events, *, first_bar, last_bar):
        """用全曲绝对拍替换指定小节内起音的音符。小节从 1 起，包含首尾两小节。"""
        if role not in _PARTS or not isinstance(events, (list, tuple)):
            raise ValueError("请指定声部和音符列表")
        if type(first_bar) is not int or type(last_bar) is not int or not 1 <= first_bar <= last_bar <= state["bars"]:
            raise ValueError("请指定曲谱内的起止小节")
        clip = state["clips"][role]
        query = dict(clip=clip, first_bar=first_bar, last_bar=last_bar, offset=0)
        existing = defaultdict(list)
        while True:
            page = self.agent_tool(state, "read_clip_notes", query)["result"]
            start, end = page["start"], page["end"]
            for note in page["notes"]:
                if start <= note["start"] < end:
                    existing[_note_key(note)].append(note["id"])
            if page["next_offset"] is None:
                break
            query["offset"] = page["next_offset"]
        inserts = []
        for note in map(_note, events):
            if not start <= note["start"] < end:
                raise ValueError("请用全曲绝对拍，所有起音须在指定小节内。仅传空列表可清空选区。")
            ids = existing.get(_note_key(note))
            if ids:
                ids.pop()
            else:
                inserts.append(dict(kind="insert", note=note))
        deletes = [dict(kind="delete", id=key) for ids in existing.values() for key in ids]
        if not deletes and not inserts:
            return state
        span = str(first_bar) if first_bar == last_bar else f"{first_bar}–{last_bar}"
        title = f"{_PARTS[role][0]} · 第 {span} 小节"
        result = self._batch(state, list(_note_groups(title, clip, deletes + inserts)))
        notes = state["notes"].copy()
        notes[role] += len(inserts) - len(deletes)
        return dict(state, notes=notes, context_id=result["context_id"],
                    candidate_version=result["candidate_version"])

    def propose_mix(self, snapshot, *, tracks, first_bar, last_bar, whole_track, **options):
        plan = dict(options, mode="mix", tracks=tracks, first_bar=first_bar,
                    last_bar=last_bar, whole_track=whole_track)
        return self.call("propose_studio_pass", context_id=snapshot["context_id"], **{"pass": plan})


@contextmanager
def open_project(executable, project, *, attach=False):
    """优先连接已有桌面。指定 attach 时只连接在线工程。"""
    command = [executable, "--project", project, "--candidate-only"]
    if attach:
        command.append("--attach")
    with subprocess.Popen(command,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          text=True, encoding="utf-8") as process:
        session = Session(process)
        try:
            yield session
        finally:
            if not session.disconnected and process.poll() is None:
                session.call("quit")
