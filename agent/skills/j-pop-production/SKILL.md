---
name: j-pop-production
description: 制作现代 J-Pop（钢琴疾走流行、放克爵士色彩流行、高能动漫流行）的高密度编曲、功能转折和声、十六分切分律动、转调结构与宽声场混音。
---

# 现代 J-Pop 风格编曲与制作

1. 先用 `inspect_song_overview` 与 `list_instruments` 核实速度、调号、段落与可用音色，明确一条主风格路线：
   - **钢琴疾走 / 网生流行**（约 128–145 BPM 或 160–170 BPM）：四拍稳健底鼓托底、高密十六分钢琴跑动/分解、跳跃八度贝斯与宽声场合成器/弦乐点缀。
   - **放克 / 爵士色彩高密流行**（约 125–138 BPM）：高频和声转折、强切分弹拨感贝斯、敲击感钢琴/电钢、细腻十六分鼓组鬼音与吉他切音交错。
   - **多景切换高能流行**（约 155–175 BPM）：段落间强反差换景（极简铺垫/半拍律动瞬间切入满编副歌）、精准全员停顿（ブレイク）与多段转调。
2. 搭建高信息量但不混浊的 BarStride 音色矩阵（遵循 `instrument-idioms` 的音域与控制器规范）：
   - **键盘主角**：首选 `builtin:keyboard/grand` 写十六分跑动与切分柱式和弦（高密段落务必在换和弦瞬间松开 `cc64` 踏板防糊音）；放克/都市色彩改用或叠配 `builtin:keyboard/wurlitzer`、`builtin:keyboard/fm_keys` 与 `builtin:synth/chord_stab`。
   - **高存在感贝斯**：用 `builtin:bass/finger_yr` 写八度跳进、切分短音与大力度重音（模拟弹拨/Slap 颗粒感），或用 `builtin:bass/lately` 提供紧实 FM 合成低频；仅在副歌需要深潜托底时单轨辅以 `builtin:synth/sub_bass` / `deep_sub` 并错开频段。
   - **鼓组与华丽层**：以 `builtin:drums/virtuosity` 为主干，按需叠加 `builtin:drums/circuit_kit` / `drive_kit`（现代拍手与电子质感）与 `builtin:drums/shaker`（十六分流动感）；副歌华丽层用 `builtin:strings/spiccato`（短促跳弓切分）、`builtin:strings/ensemble`（长弓托线）与 `builtin:synth/stacked_saw` / `air_pad`。
3. 设计现代 J-Pop 的功能转折和声、切分句法与换景曲式（配合 `harmony-and-voicing` 与 `section-arrangement`）：
   - 常用**丸サ / Just the Two of Us 进行**（`IVM7–III7–vim7–I7`）、带七/九/挂留音的王道变形、离调二级五级（如 `iiø7–V7/vi`）与半音经过斜杠低音（`IV–#ivdim7–V/V`、`V/VII`）；优先调用 `propose_voice_leading` 与 `propose_bass_transition` 衔接密集和弦变换。
   - 善用十六分抢拍与切分重音（比正拍提前半拍或四分之一拍落音），在主旋律换气空档穿插钢琴上行短琶音、跳弓弦乐或切分和弦击奏做应答。
   - **曲式强调瞬间对比**：预副歌末拍常设 1–2 拍全员静音停顿（ブレイク）单留主奏或音效；全曲约 **72–79%** 处设「落ちサビ」抽离鼓组与次低频（能量降 6–11 dB），随后在**末副歌升半音（+1）或升全音（+2）转调**并全编回归。
4. 控制十六分律动与多轨避让纪律（配合 `drum-programming`）：
   - 125–138 BPM 曲目以四拍底鼓或切分底鼓搭配十六分踩镲/沙锤与轻力度军鼓鬼音（力度 25–45）撑起弹性；160+ BPM 曲目适度收紧碎镲密度，将推动感交给底鼓、贝斯跳进与副歌节奏切换。
   - 声部密集时严格执行频段与时间错位：贝斯居中独占 `C3(48)` 以下，钢琴左手轻化或上移，清音切音吉他（`builtin:guitar/fsbs_clean`）、跳弓弦乐与合成器左右错开声像并错开起音，避免三轨在中频同拍齐奏。
5. 混音取向与交付核验（对齐 `analyze_mix` `[250, 2500] Hz` 三频段）：
   - 现代 J-Pop 副歌动态紧凑且声场宽阔：低频（`<250 Hz` 含扎实次低频）严格单声道居中，中高频（`250–2500 Hz` 与 `>2500 Hz`）通过宽声像钢琴、合成器与弦乐拉开立体感；用 `high_pass` / `equaliser` 适度清理非低音轨的 `250–800 Hz` 堆积，使低频与中频持平或略高（约 `0` 至 `+5 dB`）、高频低于中频约 `5–7.5 dB`，保持明亮通透。
   - 暂存后结合 `mix-balance-and-loudness` 运行 `lint_candidate`（`measure_audio: true`）与 `analyze_mix`，确认真峰值 ≤ `-1.0 dBTP`、零削波且无低音区重叠后，向用户说明子风格路线、和声/转调设计与建议试听窗口。
