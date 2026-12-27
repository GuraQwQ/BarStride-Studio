---
name: mix-balance-and-loudness
description: 依据 ITU-R BS.1770 响度、真峰值与三频段实测证据进行轨道电平平衡、声像摆位与混音交付前核验。
---

# 混音平衡与响度控制

1. 用 `inspect_song_overview` 核对来源轨 ID、Bus、效果器和保护范围。先读轨道的 `automated_targets` 及主输出的 `master_automated_targets`。推子、声像、发送和插件参数已有曲线时，不用静态值覆盖。按用户授权的范围建独立自动化组，保留原点。用户只要求测量或只授权局部时，用 `analyze_mix` 查主输出和关键单轨，勿调整整轨推子。缺少工具时用 `discover_music_tools` 一次启用所需工具，可与查轨同轮进行。
2. 用户明确授权整轨平衡时优先用 `propose_mix_calibration`，传入 1–8 条授权来源轨的 `tracks`。用声部齐全的主段设 `first_bar` 和 `last_bar`，长曲再传 `check_windows`，用同样的小节字段选稀疏段和过渡段。每窗含预卷最多 30 秒。优先测当前候选。核对每轨主窗 `lufs`、`before_db` 与 `db`，逐窗查看 `windows` 的实测真峰值和 `masking`。其中 `projected_db` 是主奏活跃时伴奏相对中频的推子估算，空列表表示缺少证据。仅当用户同时授权伴奏音量自动化时传 `restore_backing:true`，选择主奏及和声、铺底或贝斯，使用 2–3 个不重叠窗口。校准最多渲染 14 次。核对 `automation_points` 和主奏留白是否自然，已有音量曲线时需改曲线才能调整增益。仅 `changed` 为真时暂存一组。保留锁定、静音与自动化。
3. 另需调整时先查过载和频段掩蔽。按 `band_rms_dbfs` 的 250、2500 Hz 分界核对底鼓、贝斯、和弦低音和主奏中频。若 Reese 贝斯盖住主奏，先同窗独听对比。获准调整音色后在 `propose_track_instrument` 中试 `brightness=8`、`release=35`，保留拍频，重新实测推子。只获准调推子时保留原音色。按授权用 `propose_mix_adjust` 调绝对电平、静音或声像（−100 到 100），底鼓、主贝斯和主旋律通常居中，铺底适当分开。单轨增量试探用 `propose_mix_gain`（±1–6 dB），按目标真峰值精调用 `refine_mix_gain`。
4. 交付前用 `lint_candidate` 传 `measure_audio: true`，多方案另传从 1 起的 `variant`，检查主输出真峰值不高于 −1 dBTP、`clipped_samples` 为 0。用 `analyze_mix` 同窗对比原版和候选的响度与频段，另查稀疏段和过渡。按作品保留动态，勿将局部 LUFS 当作全曲响度。区分测量与听感，仅在模型听音已授权且可用时调用 `listen_excerpt`。
