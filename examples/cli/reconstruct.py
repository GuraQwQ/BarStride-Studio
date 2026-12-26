"""在仅含一条原录音的独立工程上生成多轨提案与本地试听文件。不会采纳提案。"""
import argparse
import json
from math import floor
from pathlib import Path
from statistics import median
import subprocess
import time

from barstride import Session


def reconstruct(session, output):
    call = session.call
    state = session.snapshot()
    song = call("inspect_song")
    if state["candidate_version"] or state.get("recoverable_candidate"):
        raise ValueError("请先处理已有提案")
    if len(song["tracks"]) != 1 or len(song["tracks"][0]["audio_clips"]) != 1:
        raise ValueError("请使用只含一个原录音片段的独立工程")
    track = song["tracks"][0]
    clip = track["audio_clips"][0]
    if not clip["raw"] or track["mix"]["solo"] or clip["agent_locked"]:
        raise ValueError("请使用未变速、未独奏且允许编辑的原录音")
    if output.exists() or output.suffix.lower() != ".wav" or not output.parent.is_dir():
        raise ValueError("请选择已有目录中的新 WAV 文件")

    # 重启后只续算未完成的块，分页期间绑定同一份整曲证据。
    segments = []
    source = None
    for _ in range(32):
        page = call("analyze_transcription", clip=clip["id"], focus="structure", offset=len(segments))
        if not page["complete"]:
            continue
        current = page["source"]["source_id"]
        if source and source != current:
            raise RuntimeError("分析时原录音已变化")
        source = current
        segments.extend(page["segments"])
        if page["next_offset"] is None:
            break
    else:
        raise RuntimeError("整曲分析未完成，请重试")

    def stage(groups, previous=None):
        return call("propose_batch", reply="compact", expected_revision=song["revision"],
                    if_context=(previous or state)["context_id"], keep_first=previous is not None,
                    expected_candidate=previous and previous["candidate_version"], groups=groups)

    parts = [dict(role=r, performance=dict(dynamics=r != "drums"))
             for r in ("lead", "accompaniment", "bass", "drums")]
    groups = [dict(tool="propose_reconstruction", args=dict(
        clip=clip["id"], expected_source=source, parts=parts))]
    if not track["mix"]["muted"]:
        groups.append(dict(tool="propose_mix_adjust", args=dict(
            track=track["id"], muted=True, rationale="试听时避免叠加原录音")))
    draft = stage(groups)
    lanes = draft["groups"][0]["review_groups"]
    windows = sorted({call("time_map", tick=row["project_ticks"][0])["bar"]
                      for row in (segments[0], segments[len(segments)//2], segments[-1])})

    def measure(version):
        return [call("compare_transcription", clip=clip["id"], first_bar=bar, last_bar=bar,
                     expected_candidate=version, source="candidate", recheck=False,
                     measure_tracks=False)["summary"] for bar in windows]

    def gaps(rows):
        return [row["reference"]["lufs"] - row["actual"]["lufs"] for row in rows
                if all(row[key]["lufs"] is not None and row[key]["lufs"] > -70
                       for key in ("actual", "reference"))]

    before = measure(draft["candidate_version"])
    differences = gaps(before)
    peaks = [r["actual"]["true_peak_dbtp"] for r in before]
    gain = 0
    if differences and all(p is not None for p in peaks):
        gain = max(-12, min(12, round(median(differences)), floor(-1 - max(peaks))))
    after = None
    applied = 0
    selected = draft
    if gain:
        preview = call("snapshot")["candidate"]["previewTracks"]
        levels = {t["id"]: t["mix"]["db"] for t in preview}
        changes = [dict(tool="propose_mix_adjust", depends_on=[lane["group"]],
                        args=dict(track=lane["track"], db=levels[lane["track"]] + gain,
                                  rationale="按分段试听的响度差调整复刻声部"))
                   for lane in lanes]
        revised = stage(changes, draft)
        after = measure(revised["candidate_version"])
        corrected = gaps(after)
        if (len(corrected) == len(differences) and sum(map(abs, corrected)) < sum(map(abs, differences))
                and all(abs(a) <= abs(b) + 0.5 for a, b in zip(corrected, differences))
                and all(r["actual"]["true_peak_dbtp"] is not None
                        and r["actual"]["true_peak_dbtp"] <= -1 for r in after)):
            applied = gain
            selected = revised
        else:
            call("dispatch", if_review=revised["candidate_review_id"], reply="compact",
                 action=dict(kind="select_variant", variant=1))
            selected = session.snapshot()
    review = selected["candidate_review_id"]
    call("dispatch", if_review=review, reply="compact", action=dict(
        kind="start_candidate_preview", path=str(output), revision=song["revision"], review_id=review))
    while True:
        job = session.snapshot()["export"]
        if not job or not job["running"]:
            break
        time.sleep(0.2)
    if not job or job.get("error") or job.get("progress") != 1 or not output.is_file():
        raise RuntimeError((job or {}).get("error") or "试听导出未完成")
    return dict(preview=str(output), review_id=review, roles=[r["role"] for r in lanes],
                segments=len(segments), bars=windows, before_lu=differences,
                after_lu=gaps(after) if after else None,
                gain_db=applied, sampled_peak_dbtp=[r["actual"]["true_peak_dbtp"] for r in (after if applied else before)])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable")
    parser.add_argument("project", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    # 写试听文件需要本地 CLI。只读和提案专用的附加连接没有文件导出权限。
    with subprocess.Popen([args.executable, "--project", args.project.resolve(strict=True)],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          text=True, encoding="utf-8") as process:
        session = Session(process)
        try:
            print(json.dumps(reconstruct(session, args.output.absolute()), ensure_ascii=False))
        finally:
            if process.poll() is None:
                session.call("quit")
