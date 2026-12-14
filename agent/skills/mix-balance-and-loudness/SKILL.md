---
name: mix-balance-and-loudness
description: 依据 ITU-R BS.1770 响度、真峰值与三频段实测证据进行轨道电平平衡、声像摆位与混音交付前核验。
---

# 混音平衡与响度控制

1. 任何混音改动前先用 `inspect_song_overview` 查清来源轨、Bus 路由和已有效果器，再调用 `analyze_mix`（`source: "original"`）测量全曲高潮段落的主输出与关键单轨。始终区分客观数据（`integrated_lufs`、`true_peak_dbtp`、`clipped_samples`、`rms_dbfs`、三频段 `[250, 2500] Hz` 的 `band_rms_dbfs`）与主观听感。
2. 遵循“先解决冲突与过载，再雕琢平衡与响度”的顺序：
   - **频段归位**：利用三频段能量（低频 `<250 Hz`、中频 `250–2500 Hz`、高频 `>2500 Hz`）识别掩蔽。低频过重先查底鼓、贝斯与和弦轨低音区；中频拥挤优先通过声像错位（`propose_mix_adjust` 的 `pan` `-100..100`）和电平退让为主旋律腾出中心位置。
   - **声像基本面**：底鼓、军鼓主干、主贝斯和主旋律保持居中（`pan: 0`）；双吉他、铺底键盘、打击乐点缀适当左右对称拉开。
3. 按任务精细度选择合适的电平工具：
   - 常规多轨推子/声像/静音平衡用 `propose_mix_adjust`。
   - 针对指定小节做安全增量试探用 `propose_mix_gain`（单次 `-6` 至 `+6 dB`）。
   - 需要贴近目标真峰值上限精修整轨推子时，先在按需模式下调用 `discover_music_tools` 启用 `refine_mix_gain`，设定合理 `target_peak_dbtp`（通常不超过 `-1.0`）。
4. 响度与动态参照 EBU R128 / 现代流媒体实践：不盲目把动态细腻的原声作品硬压到极高响度；流媒体流行/电子参考区间常在 `-14` 至 `-10 LUFS`，原声/动态作品保持 `-16` 至 `-13 LUFS` 更自然，且**主输出真峰值须留足 `-1.0 dBTP` 及以上余量、`clipped_samples` 为 0**。
5. 交付混音候选前，必须调用 `lint_candidate`（`measure_audio: true`，多方案时指定从 1 起的 `variant`）实测候选主输出真峰值与削波，并用 `analyze_mix`（`source: "candidate"`）对比原版与候选的响度与三频段变化；仅在用户明确要求主观听感且开启模型听音时再调用 `listen_excerpt`。
