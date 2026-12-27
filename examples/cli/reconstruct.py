"""在仅含一条原录音的独立工程上生成多轨提案与本地试听文件。不会采纳提案。"""
import argparse
import json
from math import floor
from pathlib import Path
from statistics import median
import subprocess
import tempfile
import time

from barstride import Session


def try_dynamics(session, snapshot, before, render):
    """将形状修正独立成组。复测不通过就停用这一组。"""
    points = before["reference"]["dynamics_points"]
    if not points or before["reference"]["envelope_r"] is None:
        return snapshot, False
    candidate = session.call("snapshot")["candidate"]
    if not candidate or candidate["reviewId"] != snapshot["candidate_review_id"]:
        raise RuntimeError("候选已变化，请重新复测")
    parents = [g["id"] for g in candidate["groups"] if g["enabled"]]
    group = dict(tool="propose_mix_automation", depends_on=parents, args=dict(
        track=0, target=dict(kind="volume"), points=points, rationale="按参考录音的起伏修正主输出"))
    revised = session.call("propose_batch", reply="compact", if_context=snapshot["context_id"],
                           expected_revision=snapshot["revision"], expected_candidate=snapshot["candidate_version"],
                           keep_first=len(candidate["variants"]) <= 1, groups=[group])
    passed = False
    try:
        after = render(revised)
        if (after["reference"]["envelope_r"] is not None
                and after["reference"]["envelope_r"] > before["reference"]["envelope_r"]
                and after["true_peak_dbtp"] is not None and after["true_peak_dbtp"] <= -1
                and not after["full_scale_samples"]
                and before["integrated_lufs"] is not None and after["integrated_lufs"] is not None
                and abs(after["integrated_lufs"] - before["integrated_lufs"]) <= 1):
            passed = True
            return revised, True
    finally:
        if not passed:
            session.call("dispatch", if_review=revised["candidate_review_id"], reply="compact",
                         action=dict(kind="toggle_candidate_group", group=revised["groups"][0]["group"], enabled=False))
    return session.snapshot(), False


def reconstruct(session, output, *, instrument=None, follow_dynamics=False, compare=(), pedal=False, gate=100):
    if (compare or pedal or gate != 100) and not instrument:
        raise ValueError("独奏试奏和演奏选项需要 --instrument")
    profiles = list(dict.fromkeys([instrument, *compare]))
    if not 25 <= gate <= 125 or (compare and not 2 <= len(profiles) <= 12):
        raise ValueError("时值应为 25–125%，音色对照需要 2–12 个不同 ID")
    call = session.call
    caps = call("capabilities")
    required = {"measure_render", "dispatch.start_candidate_preview"}
    if caps.get("candidate_only") or caps.get("attached") or not required.issubset(caps["commands"]):
        raise RuntimeError("需要支持成品测量及试听导出的独立 CLI，请关闭该工程的桌面窗口并检查 CLI 版本")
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
    if (output.exists() or output.with_suffix(".wav.manifest.json").exists()
            or output.suffix.lower() != ".wav" or not output.parent.is_dir()):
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

    if instrument:
        # 单件乐器的音域不决定配器，低音和和弦仍交给同一音源。
        backend = "dsp_long"
        take = dict(clip=clip["id"], instrument=instrument, expected_source=source)
        if clip["duration_s"] <= 180:
            models = call("analyze_transcription", clip=clip["id"], focus="guide", limit=1,
                          end_s=min(clip["duration_s"], 1))["models"]
            if models["basic_pitch"]:
                backend = "basic_pitch"
                query = dict(clip=clip["id"], backend=backend, start_s=0, end_s=clip["duration_s"])
                evidence = call("analyze_transcription", **query, focus="notes", limit=1)
                take.update(query, expected_source=evidence["source"]["source_id"], align_to_beats=False)
        take["backend"] = backend
        if pedal or gate != 100:
            take["performance"] = dict(pedal=pedal, gate_percent=gate)
        groups = [dict(tool="propose_audio_transcription", args=take)]
    else:
        backend = "dsp_long"
        parts = [dict(role=r, performance=dict(dynamics=r != "drums"))
                 for r in ("lead", "accompaniment", "bass", "drums")]
        groups = [dict(tool="propose_reconstruction", args=dict(
            clip=clip["id"], expected_source=source, parts=parts))]
    if not track["mix"]["muted"]:
        groups.append(dict(tool="propose_mix_adjust", args=dict(
            track=track["id"], muted=True, rationale="试听时避免叠加原录音")))
    # 按播放时间分三段。时长不足或预卷超限的单小节不参与校正。
    start = call("time_map", tick=clip["start"])["seconds"]
    end_tick = clip["start"] + clip["length"]
    end = call("time_map", tick=end_tick)["seconds"]
    last_bar = call("time_map", tick=end_tick-1)["bar"]
    windows = []
    trial_bars = set()
    for i in (1, 3, 5):
        bar = call("time_map", seconds=start + (end-start)*i/6)["bar"]
        if bar in windows:
            continue
        left = max(start, call("time_map", bar=bar)["seconds"])
        right = end if bar == last_bar else call("time_map", bar=bar+1)["seconds"]
        preroll = call("time_map", bar=max(1, bar-1))["seconds"]
        if right-left >= 0.1 and right-preroll <= 30:
            windows.append(bar)
            if 0.4 <= right-left <= 12:
                trial_bars.add(bar)

    draft = stage(groups)
    proposal = draft["groups"][0]
    lanes = proposal.get("review_groups", [proposal])

    def render(selection, path):
        review = selection["candidate_review_id"]
        call("dispatch", if_review=review, reply="compact", action=dict(
            kind="start_candidate_preview", path=str(path), revision=song["revision"], review_id=review,
            spec=dict(bits=24 if path == output else 32)))
        while True:
            job = session.snapshot()["export"]
            if not job or not job["running"]:
                break
            time.sleep(0.2)
        if not job or job.get("error") or job.get("progress") != 1 or not path.is_file():
            raise RuntimeError((job or {}).get("error") or "试听导出未完成")
        return call("measure_render", path=str(path), reference_clip=clip["id"])

    checks = []
    def measure(version):
        rows = [call("compare_transcription", clip=clip["id"], first_bar=bar, last_bar=bar,
                     expected_candidate=version, source="candidate", recheck=False,
                     measure_tracks=False, render_budget=2) for bar in windows]
        checks.extend(dict(bar=bar, reused=row["reference_reused"], renders=row["render_budget"]["used"])
                      for bar, row in zip(windows, rows))
        if compare:
            take = next(t for t in call("snapshot")["candidate"]["previewTracks"] if t["id"] == lanes[0]["track"])
            for bar, row in zip(windows, rows):
                if not any(c["start"] + n["start"] < row["end"] and c["start"] + n["start"] + n["length"] > row["start"]
                           for c in take["clips"] for n in c["notes"]):
                    trial_bars.discard(bar)
        return [row["summary"] for row in rows]

    def gaps(rows):
        return [row["reference"]["lufs"] - row["actual"]["lufs"] for row in rows
                if all(row[key]["lufs"] is not None and row[key]["lufs"] > -70
                       for key in ("actual", "reference"))]

    before = measure(draft["candidate_version"])
    # 同一候选、同一段 MIDI 试奏。相对排序不足以识别原演奏的乐器。
    trial = None
    if compare:
        trial = dict(skipped="未找到含音符且双方有声的 0.4–12 秒对照小节")
        for bar, row in sorted(zip(windows, before), key=lambda pair: pair[1]["actual"]["lufs"] or -200, reverse=True):
            if bar not in trial_bars or row["actual"]["lufs"] is None or row["reference"]["lufs"] is None:
                continue
            data = call("match_timbre", clip=clip["id"], first_bar=bar, last_bar=bar,
                        source="candidate", track=lanes[0]["track"], expected_candidate=draft["candidate_version"],
                        profiles=profiles, limit=len(profiles), render_budget=len(profiles))
            trial = dict(bar=bar, coverage=data["coverage"], skipped=data["skipped"], budget=data["render_budget"],
                         distances=[(v["profile_id"], v["distance"]) for v in data["matches"]])
            break
    differences = gaps(before)
    preview = call("snapshot")["candidate"]["previewTracks"]
    levels = {t["id"]: t["mix"]["db"] for t in preview}
    with tempfile.TemporaryDirectory(dir=output.parent) as tmp:
        first = render(draft, Path(tmp) / "first.wav")
    peaks = [r["actual"]["true_peak_dbtp"] for r in before] + [first["true_peak_dbtp"]]
    peak = max((x for x in peaks if x is not None), default=None)
    target = round(median(differences)) if differences else 0
    gain = 0
    if peak is not None:
        gain = max(max(-60 - levels[r["track"]] for r in lanes),
                   min(target, floor(-1 - peak), min(6 - levels[r["track"]] for r in lanes)))
    after = None
    applied = 0
    selected = draft
    if gain:
        changes = [dict(tool="propose_mix_adjust", depends_on=[lane["group"]],
                        args=dict(track=lane["track"], db=levels[lane["track"]] + gain,
                                  rationale="按分段试听的响度差调整复刻声部"))
                   for lane in lanes]
        revised = stage(changes, draft)
        after = measure(revised["candidate_version"])
        corrected = gaps(after)
        improved = (len(corrected) == len(differences)
                    and sum(map(abs, corrected)) < sum(map(abs, differences))
                    and all(abs(a) <= abs(b) + 0.5 for a, b in zip(corrected, differences)))
        if ((improved or peak > -1)
                and all(r["actual"]["true_peak_dbtp"] is None or r["actual"]["true_peak_dbtp"] <= -1
                        for r in after)):
            applied = gain
            selected = revised
        else:
            call("dispatch", if_review=revised["candidate_review_id"], reply="compact",
                 action=dict(kind="select_variant", variant=1))
            selected = session.snapshot()
    followed = False
    if follow_dynamics and (applied or not gain):
        with tempfile.TemporaryDirectory(dir=output.parent) as tmp:
            current = render(selected, Path(tmp) / "level.wav") if applied else first
            selected, followed = try_dynamics(session, selected, current,
                                              lambda proposal: render(proposal, Path(tmp) / "curve.wav"))
    final = render(selected, output)
    return dict(preview=str(output), review_id=selected["candidate_review_id"],
                roles=[r.get("role") or "solo" for r in lanes], backend=backend,
                first_render=first, final_render=final, dynamics_applied=followed,
                peak_ok=(final["true_peak_dbtp"] is not None and final["true_peak_dbtp"] <= -1
                         and not final["full_scale_samples"]),
                comparisons=checks, timbre_trial=trial, segments=len(segments), bars=windows, before_lu=differences,
                after_lu=gaps(after) if after else None,
                gain_db=applied, sampled_peak_dbtp=[r["actual"]["true_peak_dbtp"] for r in (after if applied else before)])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable")
    parser.add_argument("project", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--instrument", help="独奏录音使用的已安装内置音色 ID")
    parser.add_argument("--compare-instrument", action="append", default=[], help="在相同独奏乐句上对照另一已安装音色，可重复")
    parser.add_argument("--pedal", action="store_true", help="为原声钢琴和弦试配 CC64")
    parser.add_argument("--gate-percent", type=int, default=100, help="调整独奏音符长度，范围 25–125")
    parser.add_argument("--follow-dynamics", action="store_true", help="在独立工程试用有界主输出自动化并复测")
    args = parser.parse_args()
    # 写试听文件需要本地 CLI。只读和提案专用的附加连接没有文件导出权限。
    with subprocess.Popen([args.executable, "--project", args.project.resolve(strict=True)],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          text=True, encoding="utf-8") as process:
        session = Session(process)
        try:
            print(json.dumps(reconstruct(session, args.output.absolute(), instrument=args.instrument, follow_dynamics=args.follow_dynamics,
                                         compare=args.compare_instrument, pedal=args.pedal, gate=args.gate_percent), ensure_ascii=False))
        finally:
            if process.poll() is None:
                session.call("quit")
