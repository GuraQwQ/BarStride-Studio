---
name: instrument-idioms
description: 选择 BarStride 内置合成器、出厂 SFZ 或 VST3 音色，并按乐器真实音域、力度层、宏参数与有效 MIDI 控制器编写演奏表现力。
---

# 乐器法与表现力编写

先写清曲风、声部功能和希望听到的起音与尾音，再查可用音色。新轨默认音色、旧工程占位音色和列表顺序都不能代表用户配器意图。尊重已指定的音色、锁定和原自动化。结合 list_instruments、list_personal_presets、list_surge_patches 和已授权的本机插件，优先选能覆盖音域和奏法的来源。

用户要求探索整轨配器时，在空候选上用 propose_orchestration 设计两套可解释的方向。先保持谱面和音量一致，再按需要加少量效果，说明其功能。交给用户等响对照，未经确认不写入工程。选定音源后可用 propose_performance 调整整段力度和连断，踏板、气息和滑入先查能力。已存在控制器或逐音表情时保留原演奏，不为增加多样性强换音色。

工程可保存 cc0–cc119、program 和 pitch_bend。核对轨道的 midi_channel 和 articulations。同刻的 CC0、CC32 和 Program 有先后语义，多次消息不可当单条曲线改写。写入候选前以目标乐器实际映射为准。未经核实的键位切换可能发出普通音符。遇到 RPN / NRPN 顺序消息时保留原始顺序，避免用单条曲线改写。

1. 选音色或写表现力前，先调用 `list_instruments` 核实当前工程实际可用的内置音色 ID、音域、宏和 `supportsCc`，以及已扫描的 VST3 类标识。换音色调用 `propose_track_instrument`；随后写音符或控制点时用 `depends_on` 引用该音色改动组。
   - 先决定主奏的起音和尾音、应答声部出现的位置，再按 `sourceBank` 和 `timbreTags` 选出两种不同发声方式。用同一短句比较候选，检查重叠时主奏是否仍清楚。已有作品先读 `inspect_arrangement.active_builtin_tracks` 核对音色复用，保留有意的统一音色。
   - VSCO 2 CE 的跳弓用于短音、长弓用于连线，长笛应答留换气，大提琴和合成低音错开。VCSL 三角钢琴与 FM 电钢琴可对照机械起音和金属泛音。过渡可抽掉一拍或改变织体，无需每段叠加扫频。
   - 已安装 Surge XT 时，用 `list_surge_patches` 按英文类别和关键词检索，选择完整 `surge:` ID。整轨换预设前检查原插件参数和自动化。已有用户设计时优先调参，换预设会重设这些值。
   - 音色设计从音头、音尾和主奏位置入手。用 `inspect_plugin_parameters` 按名查 A Filter 1 Cutoff、A Amp EG Release 和 Send FX 1 Return。以实际读到的 parameter_id 和当前值调用 `propose_plugin_parameter`，新参数组依赖音色组。归一化 0–1000000，不能按 Hz 直接填。轨道宏只适用于内置乐器。需要跨段亮度时用自动化点，保留未授权范围。
   - 分层时令主音承担轮廓，弱层只补瞬态或尾音。在副歌和留白段用同一 MIDI 先比较起音与低音，再检查总混峰值、相位与动态，不用增大音量证明改善。已授权时试听候选，未收到音频时只报本地证据。
   - 整轨已授权、无待审改动时可调用 `propose_studio_pass` 的 `dynamics` 模式。先查轨道角色、发送和已有自动化。按 1–128 小节估算起伏，明确意图时用每小节一个 0–100 的 energy。对照 contour 和低高能小节的 windows。自动闪避使用已映射的底鼓事件，音频鼓循环需另用真实侧链。抽测通过仍需单独检查段落交界。用户要求只验证时不发起听审。
2. 严格遵守 BarStride 出厂音色的物理与映射边界，避免写进无效控制器或失声音区：
   - **原声立式钢琴**（`builtin:piano/upright_kw`）：有效 `[21, 108]`、舒适 `[45, 84]`；2 力度层（`1–80` 柔和、`81–127` 明亮）。支持 `cc64`、`cc67`、`cc11`、`pitch_bend`。延音踏板 `cc64` 在换和弦后立刻松开并重踩（`0` → `127`），避免跨和弦糊音；柔音踏板 `cc67` 用于安静段落降低亮度和约 4 dB 电平。
   - **指弹电贝斯**（`builtin:bass/finger_yr`）：有效 `[26, 60]`、舒适 `[28, 52]`；单力度层，支持 `cc11`、`pitch_bend`。保持单音演奏，避免同声部音符重叠。
   - **尼龙弦古典吉他**（`builtin:guitar/spanish_classical`）：有效 `[29, 88]`、舒适 `[45, 76]`；支持 `cc11`、`pitch_bend`。自然释音较长（约 1.5 秒），低音区和弦分解保持稀疏清晰，避免超过 6 弦物理跨度的密集和声。
   - **独奏小提琴**（`builtin:strings/solo_violin`）：有效 `[55, 96]`、舒适 `[60, 88]`；2 力度层（`1–62` 轻柔、`63–127` 饱满），支持 `cc1`、`cc11`、`pitch_bend`。用 `cc11` 塑造长音起→推→收的弓法起伏，用 `cc1` 微调音色明暗与动态推进。
   - **内置合成器预设**（`builtin:synth/*`，含单音 `sub_bass`）：支持 `cc1`（颤音调制）、`cc11`（表情电平）、`cc64`（延音）、`pitch_bend`（弯音），并开放 6 个宏（`brightness`、`body`、`dynamics`、`space`、`attack`、`release`，0–100）。采样乐器与鼓组开放 4 个混音宏（前四项）。
   - **用户自导 SFZ / VST3 乐器**：若轨道已加载用户 SFZ 或 VST3，先读工程概览与已有音符确认音区与响应特性，必要时调用 `inspect_plugin_parameters` 核对公开参数。
3. 编写控制点调用 `propose_midi_cc`：`tick` 为片段内偏移，`first_bar`/`last_bar` 为片段内从 1 起的小节，CC 取 `0–127`，`pitch_bend` 取 `0–16383`（`8192` 居中）。句尾及时归位（如弯音回 `8192`、延音回 `0`）。
4. 每次暂存后检查回执中的 `lint` 诊断，清除 `outside_playable_range` 和不必要的 `outside_comfort_range`，再向用户说明音色选择、控制曲线和建议试听小节。
