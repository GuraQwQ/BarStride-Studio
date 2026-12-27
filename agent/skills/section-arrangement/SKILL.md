---
name: section-arrangement
description: 规划并编排多段落曲式层次、长音/切分/琶音伴奏织体、多轨重复乐句、鼓组摇摆与填花、低音衔接、CC 表情和多版本对比方案。
---

# 段落编曲与层次设计

1. 先用 `inspect_song_overview` 读取全部段落、轨道角色、已确认和弦、项目记忆与 `agent_locked` 片段。若目标工程为空，先规划轨道编配，必要时通过 `ask_user` 确认风格、速度或段落走向；计划模式下用 `submit_plan` 提交可验收的里程碑（支持 `arrangement`、`drum_fill`、`bass_transition`、`voice_leading`、`track_instrument`、`track_mix`、`midi_expression`）。
2. 按曲式能量阶梯拉开段落层次，避免整首歌从头到尾密度一致：
   - **主歌（Verse）**：精简声部（如立式钢琴长音/轻分解 + 简洁底鼓/边击），给主旋律留白。
   - **预副歌（Pre-Chorus）**：提高节奏推动力（切分或八分音符渐进、贝斯上行过渡、末拍鼓组填花）。
   - **副歌（Chorus）**：展开完整频段与织体（开放音区和弦、明确底鼓/军鼓/开闭镲律动、适度提高力度与空间感）。
   - **桥段/尾声（Bridge/Outro）**：通过切换音色、减轨留白或换和声色彩制造反差与收束。
3. 优先组合 BarStride 确定性编曲工具，提高结构一致性：
   - 需要接续现有候选或后续追加其他步骤，用 `propose_section_arrangement` 明确传 `arrangement_style` 生成单版。核对返回的 `review_groups` 与声部，不猜临时轨道号。停用或回退创建步骤后，重新查询当前投影。
   - 需要比较风格时，单段或相邻两段伴奏优先用 `propose_section_arrangement` / `propose_sections_arrangement`（生成长音 `sustained`、切分 `syncopated` 与琶音 `arpeggiated` 织体，按和弦、贝斯、鼓组分声部审查，且保留主旋律与锁定片段）。
   - 段落交界处用 `propose_drum_fill`、`propose_bass_transition`、`propose_voice_leading` 做自然衔接。
   - 需要多轨反复动机、变化尾奏或渐强时，按下方乐句配方预演。零散修饰可用 `propose_note_batch` 精细补充。
4. 当创作方向存在多种合理听感时，可先按需启用 `propose_variants`（按需工具模式下调用 `discover_music_tools`）提供 2–3 套对比方案；若用户明确提出跨会话沿用的编曲偏好，再用 `propose_project_memory`（附用户原文 `quote`）单独提议写入记忆。
5. 交付前核查回执中的 `lint` 诊断，确认未触碰锁定片段、各段起止与小节边界对齐，并明确告知用户各声部改动组与建议试听段落。

## 多轨乐句配方 v1

先读取目标片段和音符，确认稳定 ID、片段内可用空位、拍号、音域与鼓垫映射。使用 `discover_music_tools` 按需加载 `inspect_music_script` 和 `propose_music_script`。一个脚本可对多个现有片段各写一步，但不能越过授权。以下示例按 4/4、四分音符 960 tick，在空位上写两小节，需替换示例 ID。将 JSON 编码成 `inspect_music_script.program` 字符串。

```json
{"version":1,"seed":41,"steps":[
  {"op":"phrase","clip":2,"start":0,"repeat":2,"velocity":78,"pitch_range":[53,76],"events":[{"ticks":1920,"pitches":[60,64,67],"inversion":1},{"ticks":1920,"pitches":[57,60,64],"inversion":2}]},
  {"op":"phrase","clip":5,"start":0,"repeat":2,"velocity":88,"pitch_range":[33,48],"events":[{"ticks":1920,"pitches":[36],"approach_to":45},{"ticks":1920,"pitches":[45],"approach_to":36}]},
  {"op":"phrase","clip":8,"start":0,"repeat":4,"velocity":84,"swing":48,"jitter_velocity":4,"events":[{"ticks":480,"pitches":[36,42],"velocity":104},{"ticks":480,"pitches":[]},{"ticks":480,"pitches":[38,42]},{"ticks":480,"pitches":[38],"velocity":36}],"fill":[{"ticks":960,"pitches":[36,42]},{"ticks":480,"pitches":[38]},{"ticks":480,"pitches":[45]}]},
  {"op":"cc","clip":2,"controller":"cc11","start":0,"end":7680,"from":78,"to":108,"points":16}
]}
```

- `ticks` 决定下一格起点，`length` 可缩短发音。空数组为休止。每对等长格内将后格延迟 `swing` tick，首格等量延长。以单格力度指定重音、幽灵音，`fill` 等长替换最后一次循环。
- 和弦音升序排列，`inversion` 指定从低音起升高八度的音数。低音 `approach_to` 在格子后半奏目标附近的半音，不与 `length` 合用，下一格自行落到目标。先检查相邻声部和跨循环接缝。
- CC 替换片段内 [start, end) 的同类事件，最后一点落在 end−1。控制值会延续到下个事件，确保影响不超出选区并核实乐器响应。检查预演回执的窗口、音符数、控制点与剩余分组，通过后只凭本次 `preview_id` 暂存一次，再按原版与候选试听交界处。
