---
name: harmony-and-voicing
description: 基于已有主旋律或段落和弦进行和声分析、平滑声部进行、转位低音设计与跨轨低音区避让。
---

# 和声编配与声部进行

1. 读取事实再配和声：用 `inspect_song_overview` 确认调号、段落 ID、轨道角色与 `agent_locked` 片段。已有段落和弦时优先调用 `analyze_section_harmony` 获取逐小节 `pitchClasses`、`matches`、`suggestion` 和 `evidence_ref`；尚未划分段落和弦时用 `analyze_harmony_and_scale` 分析主旋律片段，必要时用 `read_clip_notes` 核对强拍旋律音。
2. 和弦配置先服务主旋律与曲式张力：
   - 强拍旋律音优先落在和弦内音（根、三、五、七音）或清晰可解决的挂留/九音上，避免在弱准备条件下制造刺耳小二度/小九度撞音。
   - 利用斜杠转位和弦（如 `G/B`、`C/E`、`F/A`）形成级进低音线，减少根音生硬大跳。
3. 控制声部进行与织体密度：
   - 相邻和弦尽量保留共同音，其余内声部按半音或全音就近移动；已有相邻段落和弦轨时，优先用 `propose_voice_leading` 优化段首转位，用 `propose_bass_transition` 在前段末拍生成贝斯连接音。
   - 钢琴与和弦轨单手和弦保持 3–4 声部为主，高音区留给主旋律，内声部力度略低于顶音（约低 10–15）以突出线条。
4. 严格防范低音区混浊：BarStride 候选检查会把 `C3`（MIDI `48`）以下、±3 半音内且跨轨重叠 ≥120 ticks 的音符标为 `low_register_overlap`。存在独立贝斯轨时，和弦轨左手尽量保持在 `C3(48)` 及以上，或与贝斯错开起音与音区，不在低音区堆叠密集三度/二度。
5. 暂存编辑时把和声分析或读谱返回的 `evidence_refs` 原样传给 `propose_note_batch`；暂存后核查回执的 `lint` 结果并复查 `analyze_section_harmony`，确认无意外低频重叠与音域越界后再交用户试听。
