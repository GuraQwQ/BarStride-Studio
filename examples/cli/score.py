"""用法：python -B score.py barstride.exe 工程.bar 初稿.json [改稿.json]"""
import json
import sys
from pathlib import Path

from barstride import open_project


def read_score(path):
    return json.loads(Path(path).read_text(encoding="utf-8-sig"))


if __name__ == "__main__":
    if len(sys.argv) not in (4, 5):
        raise SystemExit(__doc__)
    score = read_score(sys.argv[3])
    lead = read_score(sys.argv[4])["lead"] if len(sys.argv) == 5 else None
    with open_project(sys.argv[1], sys.argv[2]) as studio:
        state = studio.propose_score(score, bars=8)
        if lead is not None:
            state = studio.revise_score(state, "lead", lead, first_bar=7, last_bar=7)
        mix = studio.agent_tool(state, "propose_mix_calibration", dict(
            tracks=list(state["tracks"].values()), first_bar=1, last_bar=8))
        print(json.dumps(dict(candidate_version=mix["candidate_version"], notes=state["notes"],
                              mix=mix["result"]["tracks"]), ensure_ascii=False))
