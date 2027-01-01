"""只读取工作台临时单声道 PCM 和本地 Transkun V2 No Ext 模型。"""

import hashlib
import io
import json
import math
import os
import sys
from importlib.metadata import version
from pathlib import Path


def checked(path, digest):
    data = path.read_bytes()
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError(f"Transkun 模型校验失败，请修复本地 transkun 2.0.1 的 {path.name}")
    return data


def activations(events, duration):
    notes, pedals = [], []
    for event in events:
        if not math.isfinite(event.start) or not math.isfinite(event.end):
            raise ValueError("Transkun 返回无效时间")
        start = max(0.0, event.start)
        end = min(duration, event.end)
        if start >= end:
            continue
        if event.pitch == -64:
            pedals.append((start, end))
        elif 21 <= event.pitch <= 108:
            # 模型已解码为离散事件，两个 1.0 仅表示命中。
            notes.append(dict(pitch=event.pitch, start_s=start, end_s=end,
                              velocity=max(1, event.velocity), confidence=1.0, onset=1.0))
    notes.sort(key=lambda n: (n["start_s"], n["pitch"]))
    pedals.sort()
    # 延音可能跨过整段没有新起音的窗口，按原区间交给工作台拼接。
    return {"notes": notes, "pedals": pedals}


def main():
    _, backend, _, work, rate = sys.argv
    work, rate = Path(work), int(rate)
    if backend != "transkun" or not 8000 <= rate <= 384000:
        raise ValueError("无效模型或采样率")
    pcm = work / "audio"
    size = pcm.stat().st_size
    if size % 4 or not 0 < size <= 32 * rate * 4:
        raise ValueError("Transkun 输入须为最长 32 秒的单声道 float32")
    for key in ("TMP", "TEMP", "TMPDIR", "HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA",
                "XDG_CACHE_HOME", "TORCH_HOME", "TORCH_EXTENSIONS_DIR", "TORCHINDUCTOR_CACHE_DIR"):
        os.environ[key] = str(work)
    os.environ["CUDA_VISIBLE_DEVICES"] = "-1"
    os.environ["CUDA_CACHE_DISABLE"] = "1"

    if version("transkun") != "2.0.1":
        raise ValueError("请使用与已验证权重配套的 transkun 2.0.1")
    import numpy as np
    import torch
    from transkun import ModelTransformer

    audio = np.fromfile(pcm, dtype="<f4")
    if audio.size * 4 != size or not np.isfinite(audio).all():
        raise ValueError("Transkun 输入采样无效")
    duration = audio.size / rate
    folder = Path(ModelTransformer.__file__).parent / "pretrained"
    # 固定 PyPI transkun 2.0.1 随包模型。更换时同步复核标签语义和转录缓存版本。
    config = checked(folder / "2.0.conf", "d3d989214eb148230ee5df476d994dcde6af595904d3f968f1221d2e3bea5ac6")
    weights = checked(folder / "2.0.pt", "50a80010effc2a59ffcd068a95cd2b29bd7f23a27a3515bc3ccd209c89a3d44c")
    torch.set_num_threads(min(6, os.cpu_count() or 1))
    torch.set_grad_enabled(False)
    conf = ModelTransformer.Config()
    vars(conf).update(json.loads(config)["Model"]["config"])
    model = ModelTransformer.TransKun(conf=conf).cpu().eval()
    state = torch.load(io.BytesIO(weights), map_location="cpu", weights_only=True)
    model.load_state_dict(state["state_dict"])
    if rate != model.fs:
        import soxr
        audio = soxr.resample(audio, rate, model.fs)
    events = model.transcribe(torch.from_numpy(audio.reshape(-1, 1)))
    data = json.dumps(activations(events, duration), allow_nan=False, separators=(",", ":"))
    tmp = work / "notes.tmp"
    tmp.write_text(data, encoding="utf-8")
    tmp.replace(work / "notes.json")


if __name__ == "__main__":
    sys.stderr.reconfigure(encoding="utf-8", write_through=True)
    try:
        main()
    except Exception as error:
        sys.exit(f"Transkun 本地推理失败，{error}")
