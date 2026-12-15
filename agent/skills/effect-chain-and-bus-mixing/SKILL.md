---
name: effect-chain-and-bus-mixing
description: 在候选中为单轨、主输出与新建 Bus 搭建内置效果链、配置发送路由并精确调整效果器参数或自动化曲线。
---

# 效果链与 Bus 空间混音

1. 先用 `inspect_song_overview` 查看现有轨道、Bus 和效果器 ID，并结合 `analyze_mix` 明确要解决的音频问题（如低频混浊、动态起伏过大、缺乏空间融合或主输出削波）。在按需工具模式下，先调用 `discover_music_tools` 按需启用 `propose_effect_chain`、`propose_bus`、`inspect_plugin_parameters`、`propose_plugin_parameter`。
   - 整工程无待审候选时可用 `propose_studio_pass`，先按最拥挤窗口选 1–6 轨，比较电平方案和空间方案。仅经整轨授权才用 mix。需要组合时用 `take_b` 指明取 B 的轨道。用户给出响度或真峰值目标时可用 `rounds`（1–4）、`target_lufs`、`target_peak_dbtp` 与 `render_budget`（含基线、独听和试探，最多 13 次）。查看 `optimization.history`、`stop` 和 `recommendation`。若原版更接近目标，明确提示用户保留原版。先核对主输出真峰值和削波，再试听同窗、过渡和稀疏段。不同窗口偏好冲突时交给用户选择，保留原版。
2. 明确选区前置条件：
   - 调整单轨内置效果链可用 `propose_effect_chain`（支持 `add`/`remove`/`move`，可用内置效果为 `low_pass`、`high_pass`、`compressor`、`equaliser`、`reverb`、`delay`、`chorus`、`limiter`、`saturation`）。
   - 调整**主输出效果链**（`propose_effect_chain` 传 `track: 0`）、**新建 Bus 与路由**（`propose_bus`）以及修改轨道输出/发送（`propose_track_output`、`propose_track_send`）均要求在**整个工程选区**下操作；若当前锁定在局部片段/段落，先向用户说明需要切回全曲选区。
3. 遵循清晰实用的效果链顺序与 Bus 分工：
   - **单轨插入顺序**：减法清理（`high_pass` / `equaliser`）→ 动态控制（`compressor`）→ 色彩调制（`chorus` / `delay`）→ 局部氛围（`reverb`）。非贝斯/底鼓轨通常可轻挂 `high_pass` 清理无用极低频，避免拖浑低端。
   - **空间效果优先走共享 Bus**：用 `propose_bus` 建混响或延迟 Bus（如“空间混响 Bus”挂 `reverb`），再把多轨按不同 `send_db`（`-60..6`）并行发送过去，既统一声场空间感又保持主干清晰；需要编组压缩时再将 `send_db` 设为 `null` 把同组轨道主输出汇入编组 Bus。
   - **主输出总链**：仅作轻度粘合与安全护栏（如末尾挂 `limiter` 控制采样峰值，另测真峰值），不拿总链极限压缩替代分轨平衡。
4. 调节具体参数或画自动化曲线前，先调用 `inspect_plugin_parameters`（查效果器传 `instrument: false` 与 `effect_id`，主输出传 `track: 0`）核实 `parameter_id`、当前值、物理范围与 `automatable`。若是刚刚在同轮新建的效果器，在 `propose_plugin_parameter` 中用 `depends_on` 引用前序改动组并传入回执的 `created_ids`。
5. 搭好效果链或调完参数后，调用 `lint_candidate`（`measure_audio: true`）和 `analyze_mix`（`source: "candidate"`）核对真峰值、响度与三频段改善，向用户清晰说明效果顺序、发送比例和建议试听段落。
