---
name: reference-audio-matching
description: 音 MAD 与鬼畜切字、原声调音、音分与共振峰、滑音、倒放、节奏重组。也用于录音分析、混音对标、音频跟速、多声部扒谱、音色匹配和 MIDI 复核。
---

# 参考音频分析与协同制作

## 原声切片与调音

逐音处理先确认源片段和引导 MIDI 的稳定 ID。search_audio 用 guide_clip、guide_offset，单字占多个相连引导音时给 note_count，手写用 melisma。检查实际发声区、字界及长度，避免在辅音起点拉高音高。素材节拍已知时先用 match_media_timing 核对速度比和关系调。只有用户提供的工程内素材才能进入音频提案。

持续鼓型用 propose_step_grid，先用 read_clip_notes 查旧网格；局部处理用 propose_midi_transform 的 ids。并联和 CC 映射走 propose_mixer_edit。跨轨区间编辑先列出所有来源、选遍和锁定范围，获得全工程编辑授权后再用 propose_range_edit。校准既有平衡时从小幅提升开始并对照原稿。多段交付先调用 plan_render_queue，说明尚未写盘。

连续录音先核对人声来源、授权范围、语言和实际字音数。按音节拆词，明确字头时传源文件绝对帧。在 search_audio 顶层把 fit_notes 设为 true 可缩短无法拉到谱长的字。逐个检查返回的 issue、review_boundary、shortened 与实际 length。过密、气声或咬字不清时先分句再查，按原顺序将可用 operations 送入候选，试听辅音、音尾和伴奏抢位。缺字不补造歌词，不把测量结果当成人耳听辨。

已有单声部 MIDI 引导片段时，先核对工程位置和音符顺序。给 `search_audio` 传原声 `clips:[音频片段ID]`、`guide_clip`、从零起算的 `guide_offset` 及 `phrase`。每字填 `label`，可填 `phoneme`、字头 `from_frame`、元音起点 `vowel_frame`，均为原文件绝对帧。引导模式省略 start、length、pitch、melisma。每字默认占一音，拖腔用 `note_count` 取 2–16 个首尾相接的音。没有引导时给出工程绝对 start、length 和首音 pitch，后续音用 `melisma:[[240,64],[480,67]]` 指定字内转音 tick 与目标 MIDI，保持一个字头。检查辅音未升调、每个转音有稳定元音，发现 issue 时先修正，禁止重复整字充当拖腔。音素是原录音的人工标注，不会生成读音。

需要保留原声时，先读工程中的音频轨与片段。用 `search_audio` 指定 clips、target_pitch、target_seconds，记录素材的 sha256 和绝对源帧边界。单段可以加 contour=true，最多 30 秒，读 region.root 和每 10 ms 的曲线。无稳定基频的擦音和气声保留为原声，不伪造音高。首尾检查是否误切辅音。整理短字、停顿和重复的关系，避免声音从头铺到尾。

用 `propose_audio_plan` 的 place 复用原素材，按 source 的 clip、sha256、from_frame、to_frame，指定目标 start 和 length（工程 tick）。按次序安放，interval 和 repeat 可实现等距连打。要留下静音间隔时使 length 小于 interval。需要改原片段用 edit，保持节拍或时长。保留人声时带上 `tuning.preserve_formants=true`。校音须同时用检索的 semitones 与 tuning.cents。没有检索建议才按（目标 MIDI − 实测 MIDI）×100 得到总音分，再拆成整数半音和余下的音分。tuning 整组替换，保留用户未要求修改的曲线及倒放设置。滑音和颤音用 tuning.curve 的 [绝对源帧,相对音分] 转折点，合计 ±2400 音分以内。优先用少量转折点，避免逐帧复制。需要倒放用 tuning.reverse。短切加小于切片长度的数毫秒首尾淡化。

同一素材移到不同目标音，只需测一次 pitch。同轨切字用一个 lane 内的多个 place，也可用 steps 排节奏。先核查候选范围、主输出峰值与空拍，再具体说明改动和未定音区间。不得直接采纳，不得把原声转成 MIDI 后声称已给原音调音。

## 乐谱分析

仅在转谱任务且辅助开启时，先按声音段落调用 `analyze_transcription` 的 `focus=guide`，一次不超过 16 秒。用 `columns` 读原始序号、工程 tick 和疑点。原曲拍点以 `rhythm` 和原声为准。需要时追加 `crosscheck`，先查 `mix`，再查有分歧的分轨。不可跨来源套用检测序号。用 `compare_transcription` 对照首稿，局部修订后在同窗复测 `first_pass`、重音、末段能量和音色。末段较响不能单独证明音长过长。无收益时建议切回首稿。关闭辅助后不请求停用的分析工具。

工作台返回的长曲疑点只用于选择回听位置。片段或源文件变化后先更新证据。声部歧义、鼓声重叠和低置信需分别核对，不把疑点数量当成错音总数。使用实际可用的分析工具，修改只进候选。

1. 先用 `inspect_song_overview` 找到目标音频轨及音频片段的稳定 ID，区分用户是要“拿参考曲对标混音”“让导入音频对齐工程速度/调性”还是“把哼唱或单声部录音转成可编辑 MIDI”。遇到采样、切片或批量移动时，先用 `search_audio` 查源帧、哈希和实测音高。单片段返回的 `cuts` 是起音候选，逐段核对后交给 `propose_audio_plan` 的 `place`，按用途分组。`start`、`length` 和 `interval` 用 tick，`from_frame` 和 `to_frame` 用绝对源帧。禁止把单音估计当成复音、歌词或音节真值。在按需工具模式下，先调用 `discover_music_tools` 按需启用 `analyze_audio_clip`、`compare_reference`、`propose_audio_stretch`、`propose_audio_transcription`。
2. **解析音频素材事实**：调用 `analyze_audio_clip` 读取目标音频片段的裁剪范围、来源速度标签（ACID/元数据 BPM）、BPM 估算、分段能量、起音位置与三频段统计。对无来源标签或节拍模糊的素材，不要盲猜速度，先核对估算 BPM 与起音分布，拿不准时用 `ask_user` 向用户确认。
3. **参考曲混音对标**：调用 `compare_reference`（传入参考片段 `clip` 及全曲对照小节 `first_bar`/`last_bar`，可选 `source`）比较参考音频与当前混音（自动排除参考轨）的 `integrated_lufs`、真峰值以及 `[250, 2500] Hz` 三频段差值。
   - 把频段差值翻译为可执行的混音步骤（电平平衡、声像、EQ/高低通或 Bus 空间感），并结合 `mix-balance-and-loudness` 与 `effect-chain-and-bus-mixing` 暂存候选。
   - 调整后再次调用 `compare_reference`（`source: "candidate"`）与 `lint_candidate`（`measure_audio: true`），向用户报告收敛结果与仍需人耳判定的音色差异。
4. **音频跟速与移调**：确认音频原始四分音符拍数 `beats` 或来源速度 `source_bpm`（二者择一）后，调用 `propose_audio_stretch` 暂存跟速（可选 `semitones` `±24` 移调）。注意单段拉伸比例上限为 `0.25–4` 倍；幅度过大易产生人工伪影，优先核对是否出现倍速/半速误判。
5. 哼唱用 `propose_audio_transcription(mode=mono)`，最长 30 秒。混合成品先挑稀疏、密集、过渡三段各 4–8 小节，按参考片段内秒数调用 `analyze_transcription`。按 `models` 选可用后端，允许按需启用音频时听原音和分离结果。不要自己安装或上传音频。
6. 先保留自己的初听假设。区分键盘和弦、主线、装饰与低音，记下节奏空隙、音头、尾音及把握。无听音条件时只报告证据。默认不依赖下载包，原混音配合 DSP、局部峰值、重复乐句和低音核对。音高不确定时检查上下八度、同音重触发和立体声相消。听感与工具冲突时保留两种解释，单独试听。
7. 可选 HTDemucs 的 `stem` 依次查 drums、bass、other、vocals、guitar、piano，静音与串音先排除。鼓用 dsp，核对滚奏、切分和低频重音。其他声部按需用 basic_pitch 与 DSP 交叉核对，音高、音色与角色分别判断。起音不清晰的持续音优先保留，分离标签和最强峰都可能有误。音高正确且音色相似才扩写。
   逐个读 `crosscheck[].against_mix`。同窗同鼓类或非鼓类按音高、50 ms 一一配对。未配对起音的 index 属于该交叉来源。查弱鼓、持续和声和内声部，先排除串音及窗前延续，再用重复乐句找支持。低音同时有上下八度时，分别记录 MIDI、原声、分离估计和候选独听。若同音名至少两次只有上层得到分离起音支持，且无单独支持下层的反例，保留下层，另组仅试补有证据的起音。勿整轨移调。没有分离或证据相反时标为未决。
   单轨转录新轨可用 performance 的 gate_percent 试调松键，原声钢琴才可试配 pedal。核对踏板位置和起音、尾音，不以累计踩踏时长决定是否保留。换音色用同一 MIDI 和窗口，重写乐句后重测。compare_transcription 首次预留两次渲染，命中参考同窗后可用一次预算只测总和。分轨 skipped 不计作静音。

8. 按用户指定的乐器优先选音。转录新轨用 `instrument` 指定已安装音色。手写 MIDI 要显式选音。疑似击弦键盘以单层钢琴为起点，用 `match_timbre` 指定 `clip,track,first_bar,last_bar,family=piano` 在 12 秒内比较相同乐句，或用 `profiles` 比较不同音源。区分固定触键标定与 `phrase` 实奏。排名接近时保留原声部，先自行复核音头、延续、断奏及声像。用已知素材和测量排除重复、答案确定和两版均不合适的对照，默认自行完成听评。仅当关键选音取舍需要用户定方向时提供最短对照。检查 `coverage.comparison`、`near_tie` 和实际试奏范围。对照不足时不推断乐器身份。按剩余预算设置 `render_budget`，核实 `optimization.status` 和复测结果。检查 `voices[].unison_layers` 与 `octave_layers`，只有原音支持时才保留同音和八度叠层。过门和段落首尾检查 `bars[].accent_gaps` 与 `impact_gaps`。整拍响度接近时也要听前 40 毫秒、鼓身和低频延续。有 MIDI 起音时先分轨复听底鼓瞬态、低音延续和高频滚奏，再调力度、演奏法和电平。对 `check_notes` 逐个用 `check_audio_hypotheses` 核对局部音高与八度，避免整段重写。对重复动机用 `octave_base` 与 `repeat_of` 比较同一对音高的强弱和三次谐波，必要时听估计分轨，强峰不能独立证明高八度。短音核对触键和尾音，弦乐听弓段衔接，吹管听气息和滑入。仅在有依据时用力度、时值、CC11 和局部弯音调整。先按 voices 的起止和音域选线，按同窗 voice_id 与 expected_source 暂存。检查高音是否泛音，勿将 lead 当作确定主旋律。交叉或叠奏先独听可用分轨，分开发声层、起音包络和 MIDI 标注。慢起音与八度疑点只作局部复核，不能据此整轨移调。match_timbre 用同一乐句比较原声、整套采样和 Surge 预设。指定 sample_key 时只改目标键的包络，保留其他键。复听音头和持续段，实际交集至少 400 毫秒。采用建议时按顺序完整暂存 `optimization.groups`，原样保留各组 `tone_evidence`。试奏依据失效后重新测量。转录提案沿用窗口、stem、backend 和来源。手工 MIDI 也用 `compare_transcription` 对照，关注单轨响度、模板化鼓点、声部缺失和过密短音。复听 repair_windows 对应的原音和候选，局部修改后复测，若无听音权限只陈述测量。无对齐 MIDI 真值时不报音符准确率。等待用户试听确认。

已有自定义采样轨可用 `propose_track_instrument` 的 `sample` 指定 `key` 局部修改。多次同音选不同录音时设 `chromatic:true`，匹配 `low_key/high_key`、`low_velocity/high_velocity`，共用 `round_robin` 组号 1–16。单键无需轮替。循环交叉淡化少于区间一半。还原和等响比较保持 `random_cents` 与 `random_centidb` 为零。反向片段先核对时间锚点，有锚点时请用户确认先渲染回轨。

## 局部校时与续做

非循环片段只需校正局部拍位时，读取现有 warp、源帧范围和时间图，再用 `propose_audio_plan` 的 `edit.warp` 提交全部内部锚点。每点按 [绝对源帧, 片段内相对 tick] 排列，两列严格递增。保留无需改动的锚点。带锚点的片段可按时间轴拆分，按源帧截取部分素材的 place 仍需先回轨。未经授权不得清空锚点。

钢琴独奏优先用 `analyze_transcription` 的 `backend=piano_long`、`focus=notes`。不传起止或分离声部。模型在本机推理，每次最多新算两个 26 秒块。若 `complete=false`，用相同参数续算。按 `tool_calls_left` 预留提案和复核次数。30 分钟冷缓存需 35 次分析，超出单轮预算时报告进度，待用户明确继续后复用已完成分块。翻页只用于查看证据，候选针对整个来源。以最后的 `source.source_id` 作为 `expected_source`，用 `propose_audio_transcription` 的相同 backend、`align_to_beats=false` 和 `performance.pedal=true` 在新轨保留复音和 CC64。省略 track，不必先建空轨。默认按独立踏板区间自动分轨，全部音高不传 role。使用 `propose_reconstruction` 按角色重建时，同一角色内也按独立踏板区间分轨。读取回执 `review_groups` 核对实际生成的各轨。核对同键重击与踏板区间，严格区分实测衰减与估计松键。若 algorithm 为 transkun-2.0.1，模型分别预测键长和踏板。decoded_event 的数值 1 只代表选中，不能按概率解释。模型缺失时使用通用长曲分析并说明局限。

完整片段长曲取证可用 `analyze_transcription` 的 backend=dsp_long、focus=notes，最长 30 分钟。每次新算至多 6 块，complete 为 false 时按相同参数续做。完成后用返回的 source.source_id 传 expected_source，按原时间核对跨窗延音和同音重奏。修改长曲局部时传入 region_frames，按相对片段的整数采样帧指定左闭右开选区，只取其中起音。corrections 的秒数仍相对整个片段，index 始终取原检测编号。先核实疑点与漏音，再补删改并提交候选。保留人工 MIDI。

全工程和限定小节的 `audio_plan` 里程碑沿用相同 lanes。comp 显式列出已有素材、选段和重叠区。curve 需用户授权，核对边界与联动，脚本还要 ramp 权限。仅引用正式工程已有 ID。对拍和增益分步给出验收标准。出现手改或材料过期时保留人工结果，重新读受影响范围。已暂停的目标由用户明确续做，测量与试听分别说明来源。


## 逐字调音与回听

优先同一口气的自然短语，先听原速词组能否连贯，再选近音域的元音承担旋律。尽量保留字头、韵尾和呼吸，辅音不要均分拉长。若大幅移调才勉强到音，先换同词录音、移调伴奏或让乐器补出高音。素材多寡用同词同谱同响度对照，不能用目标音准证明歌词可懂。

暂存后默认自行听评 `tuning_check` 的候选短窗。先听 `audition` 独听，存在伴奏时再听 `mix.audition` 同窗总混。按实际收到的附件写明小节和时间点，先听写人声再核对目标词，标出听不清的字、断字、发颤和金属音。有固定歌词且两版同窗都已送达时，在 `report_tuning_review` 的 `lyrics` 中提交两版实际听写 `first`、`revision` 和本窗原词 `reference`，各限 256 个字符。带伴奏用总混，否则用独轨。听不出的字留空，保留同音错字和重复。错字增多保留首稿。听写统计仅描述这个窗口，不外推为整曲盲测。独听清楚而总混模糊时查遮蔽，独听也模糊时先检查字头、韵尾和拼接处，建议还原连续词组或减小移调与伸缩。重用已收到的附件，按实际听感和用户目标判断是否返工。

普通制作会话中，用户允许优化且问题确实位于本次候选片段时，用 `propose_tuning_revision` 返工一次。按 `tuning_check` 的窗口起点给出秒数和证据。只调整该片段的增益、边缘淡化或共振峰，不重复执行原提案。静态分析仅能支持削波、边界跃变修订。遮蔽需独轨和同窗总混均已送达。拿到两版同窗音频后，按处理目标和时间位置用 `report_tuning_review` 给出偏好，不能确定时选 `uncertain`。试听响度与原始测量分开看，不用峰值变化代替主观判断。两版均待用户审阅。

模型听音关闭、附件被拒或额度不足时，复用已有的 `measurement` 或 `audition.excerpt.audio`，分别说明独听和总混的静态分析结果与待复听范围。检查波形跃变、空隙和真峰值，不能据此断言字词可懂或音色自然。辅助关闭时不自动取证。保留已暂存的候选，不重放编辑。

对明确给出歌词和旋律的单声部素材，优先在一次 `search_audio` 中给出单个 clip 和 `phrase`。每字用 `label`（字、音节或音素）、绝对 `start`、`length`（tick）和目标 `pitch`（MIDI）。原声气口不填 pitch。读回 `phrase.syllables`，核对声带起止与歌词顺序。遇到 `review_boundary` 或 `issue`，先缩小区间、查原音或按源绝对帧给对应字指定 `from_frame` 后重算。此工具按能量谷分字，歌词由制作者提供。不要声称识别了未知歌词。核对后把 `phrase.operations` 交给 `propose_audio_plan` 的新音频轨。用户要求独立试听时在候选里处理原轨，保留锁定与无关手改。

短字使用短淡入淡出。听到齿音突出时先查电平、音区与发声边界，再考虑 `dynamic_eq`。读取实际槽位的参数，中心频率、衰减上限和阈值一起核对。过大的瞬态增益和立体声宽度会产生新的峰值，需等响复听并检查真峰值。输入素材与候选的试听回执分别核对。未启用直接听音时仅报告测量。
