---
name: reference-audio-matching
description: 分析工程内参考音频或录音片段的速度、起音与频段，进行混音对标、音频跟速移调及单声部音频转 MIDI。
---

# 参考音频分析与协同制作

1. 先用 `inspect_song_overview` 找到目标音频轨及音频片段的稳定 ID，区分用户是要“拿参考曲对标混音”“让导入音频对齐工程速度/调性”还是“把哼唱或单声部录音转成可编辑 MIDI”。在按需工具模式下，先调用 `discover_music_tools` 按需启用 `analyze_audio_clip`、`compare_reference`、`propose_audio_stretch`、`propose_audio_transcription`。
2. **解析音频素材事实**：调用 `analyze_audio_clip` 读取目标音频片段的裁剪范围、来源速度标签（ACID/元数据 BPM）、BPM 估算、分段能量、起音位置与三频段统计。对无来源标签或节拍模糊的素材，不要盲猜速度，先核对估算 BPM 与起音分布，拿不准时用 `ask_user` 向用户确认。
3. **参考曲混音对标**：调用 `compare_reference`（传入参考片段 `clip` 及全曲对照小节 `first_bar`/`last_bar`，可选 `source`）比较参考音频与当前混音（自动排除参考轨）的 `integrated_lufs`、真峰值以及 `[250, 2500] Hz` 三频段差值。
   - 把频段差值翻译为可执行的混音步骤（电平平衡、声像、EQ/高低通或 Bus 空间感），并结合 `mix-balance-and-loudness` 与 `effect-chain-and-bus-mixing` 暂存候选。
   - 调整后再次调用 `compare_reference`（`source: "candidate"`）与 `lint_candidate`（`measure_audio: true`），向用户报告收敛结果与仍需人耳判定的音色差异。
4. **音频跟速与移调**：确认音频原始四分音符拍数 `beats` 或来源速度 `source_bpm`（二者择一）后，调用 `propose_audio_stretch` 暂存跟速（可选 `semitones` `±24` 移调）。注意单段拉伸比例上限为 `0.25–4` 倍；幅度过大易产生人工伪影，优先核对是否出现倍速/半速误判。
5. **单声部音频/哼唱转 MIDI**：仅对 30 秒以内的原始单声部音频片段调用 `propose_audio_transcription`（指定目标 MIDI 轨 `track`，省略则新建旋律轨）。生成 MIDI 候选后，结合 `harmony-and-voicing` 核查音高、量化节奏与音域，留给用户在候选对比视图中试听原录音与 MIDI 候选后再采纳。
