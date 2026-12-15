"""用 Python 标准库操作已有工程。所有写请求只暂存候选。"""
import json
import subprocess
from contextlib import contextmanager


class CommandError(RuntimeError):
    def __init__(self, reply):
        self.info = reply["error_info"]
        super().__init__(reply["error"])


class Session:
    def __init__(self, process):
        self._process = process
        self._seq = 0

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
            raise CommandError(reply)
        return reply["data"]

    def snapshot(self):
        return self.call("snapshot", reply="compact")

    def search_audio(self, **query):
        return self.call("search_audio", **query)

    def propose_audio_plan(self, snapshot, lanes, scope=None):
        return self.call("propose_batch", reply="compact", if_context=snapshot["context_id"],
                         expected_revision=snapshot["revision"],
                         expected_candidate=snapshot["candidate_version"], scope=scope,
                         groups=[dict(tool="propose_audio_plan", args=dict(lanes=lanes))])

    def propose_mix(self, snapshot, *, tracks, first_bar, last_bar, whole_track, **options):
        plan = dict(options, mode="mix", tracks=tracks, first_bar=first_bar,
                    last_bar=last_bar, whole_track=whole_track)
        return self.call("propose_studio_pass", context_id=snapshot["context_id"], **{"pass": plan})


@contextmanager
def open_project(executable, project):
    """独占打开一个已有工程。退出时保留待审候选，交给工作台恢复。"""
    with subprocess.Popen([executable, "--project", project, "--candidate-only"],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          text=True, encoding="utf-8") as process:
        session = Session(process)
        try:
            yield session
        finally:
            if process.poll() is None:
                session.call("quit")
