# JSONL CLI

## 校验听音与局部对照

- 当前会话的 `set_perception_assist` 有 `auto`、`off`、`light`、`standard`、`enhanced` 五档，下个任务生效。自动档最低为轻度。关闭会停用模型的自动取证和专属听音分析工具。显式授权后的原声输入仍可用，直接调用本地 CLI 检测不受影响。轻度及以上附带时间与电平测量。模型自报听到与服务完成请求分开判断。
- 在设置中保存支持音频输入的连接并开启听音，选择“校验音频输入”。也可用下面的请求，再轮询 `snapshot.conversation.settings`。最多两次模型请求，可能产生费用。先要求无附件时明确回答，再用合成的四个音检查实际音序，不读取工程。查看 `data.control`、`attached`、`accepted`、`reported_received`、`correct` 和逐请求 `requests`。只有 `status=verified` 表示本次通过，不能证明其他模型、其他协议或以后每次都能听到。

```json
{"op":"dispatch","action":{"kind":"agent_control","operation":{"op":"connection","request":{"op":"test_audio","id":"default"}}}}
{"op":"analyze_transcription","clip":2,"focus":"guide","start_s":0,"end_s":8,"limit":32,"crosscheck":["mix","piano"]}
```

`guide` 在同一原声窗口返回 DSP 事件、音高与声部备选、乐器风险、实测拍点和工程 tick。按各页 `columns` 解释 `events`，起止秒相对窗口。实测速度可能为空或存在半倍速歧义。片段须在 16 秒以内，每页 1–128 项。使用原声和默认 DSP，不叠加其他筛选。省略 `crosscheck` 不运行神经模型。可选至多三个不同来源，`mix` 用 Basic Pitch，`bass`、`piano`、`vocals`、`guitar`、`other` 先分离再用 Basic Pitch，`drums` 分离后检测瞬态。每个来源有自己的 `algorithm`、`source.source_id`、`index` 和 `next_offset`，使用共同的 offset 推进直到所有来源读完。子项失败仅返回该项的 `issue`。不同来源的检测索引不可互换。分轨试听仍用 `render_source`。

`compare_transcription` 的 `summary` 和各小节 `tail_delta_db` 给出末 150 ms 相对同窗平均能量的差异，正值表示目标更强。短窗或信号不足时为空。它也会受到新起音影响。模型在同一制作任务首次对照暂存稿后继续追加修改，会保留首稿。按相同参考、目标轨和范围复测可读 `first_pass`。直接追加 `propose_batch` 时传 `keep_first:true` 和当前版本，要求已有单一候选。用 `inspect_candidate.variants` 取得方案编号，再用 `dispatch` 的 `select_variant` 切换。改动均在候选内，最终仍需用户试听确认。

## 复音与声部

默认 `dsp` 的检测版本为 `polyphonic-v10`。音高搜索至 MIDI 108，受素材采样率限制。主线可跨入高音区，弱音补检和短余响接线仍可能误判。钟琴等音色的发声与谱面可能相差八度，慢起音也会偏离按键时间。先核对独立分轨或局部原声。用 `verify_transcription` 核对参考 MIDI 时仍按原音高和原起音评分。

单窗与 `dsp_long` 的来源随检测版本改变，长曲会重新计算旧块。升级后先重新分析，再用同次结果的 `source_id`、`voice_id` 和检测序号提案。

## 选区修订、试听与本机预检

- 在 `analyze_long` 或 `analyze_transcription` 的 `dsp_long` 分析完成后，用完整的 `source_id` 与原始检测序号提交 `propose_audio_transcription`。可选 `region_frames` 为相对片段的两个整数采样帧，含起点、不含终点。仅取选区内起音，持续至右界的音符在此截断。修订的 `start_s`、`end_s` 以片段开头为零，跨 30 秒分块时也不重置。使用 `corrections` 的 index 修改或删除检测事件，省略 index 补音。引用失效或越界时整组拒绝。结果进入候选。单组新轨默认按选区独听原声与修订轨。
- 例如在 16 kHz 完整片段中修订第 29–32 秒，以下为 `propose_batch.groups` 内的单项。请换成同一次查询的真实编号和来源。

```json
{"tool":"propose_audio_transcription","args":{"clip":2,"backend":"dsp_long","expected_source":"SOURCE_ID","region_frames":[464000,512000],"corrections":[{"index":59,"delete":true},{"index":60,"pitch":67},{"start_s":30.15,"end_s":30.45,"pitch":69,"velocity":88}]}}
```

以下为用户工作台的 `dispatch` 动作，受限 CLI 没有直接输出文件权限。

- `preview_take` 可附同一长曲分析的 source_id。疑点翻页和该回听入口检查片段及文件标识。另有 `start_candidate_preview`，传新 path、revision、review_id 和可选 spec，支持整曲或选区 WAV / FLAC。它保留当前候选，不采纳、不覆盖已有文件。轮询 exportJob，原单文件发布机制和 cancel_export 均适用。清单的 preview_review_id 标明试听快照。对照分析仍用 compare_render，含预卷最多 30 秒。
- `preflight_export` 接收 spec 和可选布尔值 stems。stems 为 true 才按 spec.stems 检查分轨。读取 preflight 的 ready、revision、issues、runtime_slots、frozen_tracks、rebuild_frozen 和 stem_count。issues 的 history 区分历史引用，blocking 表示本次是否阻断，action 给出修复方式，unfreeze 提醒先解冻。预检检查本机素材读锁、音色采样和插件授权，不加载新 VST3，runtime_slots 仍需运行时核实。正尾音或自动尾音会重算冻结轨，干声需要原件。文件或授权状态改变后重新检查。
- `deliver_goal` 在明确确认后对候选再做交付预检，阻断时保留候选，报告附 review_id。采纳后的渲染失败可对同一修订重试。delivery 记录 plan_version、里程碑、请求、尝试次数及分项 usage。未报告或部分缺失的分项和未知总费用为 null。Goal 与 attempts 的 known_cost_usd 仅为已报告小计。只改时间或淡化的音频步骤保留手调增益，直接写入同一增益的冲突仍需处理。
- exportJob 和清单新增 rendered_files、reused_files 和 input_files。分别统计实际渲染文件数、同批复用文件数及实际渲染所需的受管输入句柄累计数。复用仅限关闭抖动、无 MIDI 或 VST3、同轨且完整渲染投影相同的分轨。每份输出独立写入和校验。

## 迁移、复核与确认交付

下列操作均为工作台 `dispatch` 动作。路径使用绝对路径。先读取最新快照中的 ID 和版本。受限 Agent 不得替用户采纳。

- `collect_project` 写入新目录，`collection.json` 列出工程、可选会话、受管音频与 SFZ 包、跳过项、插件槽和音色包。外部插件需在目标机安装，归集工程每次重开都要逐槽恢复。可用 `relink_plugin` 指定 track、slot 和同类插件的本机 path。启动中断或显式安全模式先处理其安全限制。
- `verify_package` 传 directory，核对归集目录或含 `manifest.json` 的总混分轨目录。快照看 `packageCheck`，紧凑回执看 `package_check`。检查 complete、checked、issues 和外部依赖。SHA-256 用于检查完整性，不证明来源可信。旧清单缺少摘要需重新生成。原包编辑后摘要会改变。
- `restore_folder` 的 directory 指向备份中同名工程的 `.barstride-audio` 目录。仅恢复同名同摘要素材，逐项检查 restored、unresolved，再核验。若归集时已 skipped，补件后重新归集。
- `measure_loopback` 传原始录音 clips、预期 tick 以及可选 threshold（默认 0.25）。读取 loopback.inputs 各声道的 delta_frames 与 spread_frames，漏检为 null。正数为迟到。只测量，不改校正值。`retry_capture` 在释放空间或修复恢复队列后重试采集日志。
- `probe_playback` 可指定起点 start（tick）。轮询 probe，`cancel_probe` 取消。独立虚拟设备运行 375 个 256 帧回调，检查两声道最大块 RMS、替代音色、回调超时、插件延迟快照和变化。实际播放仍在宿主进程内。
- `analyze_long` 传原始音频 clip，选传 redo 如 `[48000,96000]`，按相对片段的起止帧重算涉及的分析窗。`cancel_long` 协作取消。轮询 longAnalysis，紧凑回执为 long_analysis。完成时返回 computed、reused、source_id、risk_count（疑点总数）、risk_offset（本页起始位置）和 risks（每页最多 64 条）。stale 要按最新片段重算。
- `page_long_risks` 传 clip、source_id 和 offset。使用上页的 next_offset 或 previous_offset，null 表示没有对应页面。翻页不重新分析音频，也不产生工程修订。risks 中的 index 是未筛选的检测序号，修订应与同一来源的 expected_source 配对。来源不符、位置越界或片段已修改时拒绝。
- `switch_take` 从 project.layout.comps 取 group、output（该行 track）、stamp，传零基 index 与同批同输入的替换 clip。重选后刷新快照。联动组整体更新，原录音保留。
- `arrange` 的 edit 用 `load_template`，传 name 和 template，template 为源工程快照中的内置模板对象。只迁移演奏法可用 `{"op":"import_articulations","track":3,"entries":{"短奏":[0,1,3]}}`。同名不同值会拒绝。
- `deliver_goal` 仅在用户已明确确认当前最终存档及输出后调用。传当前 revision、review_id（candidate.reviewId）、新 directory 和含总混与至少一种可用分轨的 spec。要求自动保存。先检查候选和资源，再整体采纳，最后异步导出。轮询 exportJob。采纳成功后即使导出失败也保留修订，可对当前修订用 `start_stems` 重试。清单 delivery 记录任务、存档、审查版本、预算实耗和费用未知标志，未知金额为 null。普通采纳不会自动交付。

## 逐轨录音、演奏法和逐音审查 · 开发版

以下均为用户工作台的 `dispatch` 动作。录音使用同一设备时钟。设备设置最多启用 32 路输入、2 路输出。先用 `add_audio_track` 建轨，再用实际轨道 ID 替换示例。

```json
{"op":"dispatch","action":{"kind":"set_track_inputs","inputs":[{"track":1,"channel":0,"armed":true,"monitor":"off"},{"track":2,"channel":1,"armed":true,"monitor":"auto"}]}}
{"op":"dispatch","action":{"kind":"record_armed","start":0,"end":7680,"looping":true}}
{"op":"dispatch","action":{"kind":"stop_recording"}}
```

- `inputs` 全量替换，空数组断开。channel 是已启用输入的零基序号，桌面显示从 1 开始。stereo 默认 false，立体声对从偶数序号起，不可重复使用同一通道。armed 默认 false。monitor 可选 off（默认）、auto（待命时）、in（常开）。开启软件监听前先检查耳返与硬件直通。切换设备或重开工程需重绑。单轨 `start_recording` 录音和麦克风哼唱前先断开逐轨输入。
- `start` 和可选 `end` 使用工程 tick，区间左闭右开。不传 end 就手动停止。指定 end 时轮询快照触发收尾并按时间图裁到边界。looping 默认 false，循环多遍要求指定至少两秒的范围，用 stop_recording 收尾。第二遍起保留在独立静音轨，整组一次撤销。设备或部分文件异常时检查 recordingPending 和 syncError，核对后用 stop_recording 重试或明确 cancel_recording 放弃。完整快照看 trackInputs、bankActive 和 punchEnd。
- `comp_takes` 的 segments 为 2–128 段，每项给出 clip 和绝对 start、end。按时间递增且相接或交叠，最多两段重叠，交叠处交叉淡化。仅使用未冻结、未循环、未伸缩移调的原始音频。created 返回新静音轨，源轨仍保留。
- `remap_cc` 的 clip、from、to 把整条曲线迁到空 CC。普通 CC 支持 cc0–cc119，值 0–127，通道模式消息不在其中。pitch_bend 是独立的 14 位弯音。RPN / NRPN 组合消息按顺序保留，不用单条曲线改写。标准 MIDI 文件按轨道和通道拆分导入，导出保留显式通道和 Program 序列，自动通道按余量分配。
- `perform_notes` 传 clip、音符 ID 数组 ids 及 style。style.kind 取 legato（到下个选中起音）、staccato（时值减半）、swing（另传 ticks 1–240，延后正八分反拍并保留结束位置）、keyswitch（另传 pitch 0–127，在首个选中音之前插入不超过 60 tick 的切换音）。切换键功能取决于目标乐器。
- 转录候选从完整快照 candidate.groups 定位 group，从 previewTracks 取音符 ID。带顶层 if_review 调用 `inspect_transcription_note`，传 group、note 和可选 listen。listen 为 true 时播放原声对应区间。完整快照 candidate.noteReview 给出绝对起止帧、频谱峰 peaks 和单声部 pitch 估计，重算最多取前两秒。使用 `edit_humming_candidate` 明确修正后刷新快照，正式写入仍需用户确认。doubtfulNotes 为低置信起音的 [片段内 tick, 音高]。整组试听用 `audition_humming` 的可选 group。

## 多轨制作 · 格式 11

### 连续编辑、录音素材和控制

以下示例的 ID 取自当前快照。编辑命令适用于用户工作台。Agent 通过候选提案，不直接改正式工程。

```json
{"op":"dispatch","action":{"kind":"arrange","edit":{"op":"region_gain","clip":4,"start":960,"end":2880,"gain_db":-3}}}
{"op":"dispatch","action":{"kind":"arrange","edit":{"op":"tag_media","clip":4,"tags":["鼓","主歌"]}}}
{"op":"dispatch","action":{"kind":"arrange","edit":{"op":"place_media","clip":4,"track":3,"start":7680}}}
{"op":"dispatch","action":{"kind":"arrange","edit":{"op":"midi_channel","track":1,"channel":13}}}
{"op":"dispatch","action":{"kind":"arrange","edit":{"op":"articulation","clip":2,"tick":0,"name":"拨奏","bank":[1,32,97]}}}
{"op":"dispatch","action":{"kind":"arrange","edit":{"op":"save_template","track":1,"name":"拨弦"}}}
{"op":"dispatch","action":{"kind":"arrange","edit":{"op":"load_template","name":"拨弦"}}}
```

- 区域增益为绝对 dB，按工程 tick 拆出选区，一次撤销。边界落入淡化时拒绝。桌面可就近按波形峰值提示拆分。循环前设置锚点，移动、剪裁和拆分保留映射。选区、片段与播放头都应按新快照 ID 重新定位。
- 媒体池显示当前使用中的音频片段。用 `preview_take` 预听，按原片段区间和处理参数放置到音频轨，多个片段共用同一文件的标签。空标签清除。模板可跨工程导入，限内置音源与内置效果，保留推子、声像、通道与演奏法。片段、路由、自动化、静音和独奏不复制。用 `delete_template` 传 name 移除。非空标签与模板见 `project.layout.tags` 和 `templates`。
- 通道 1–16，null 恢复自动。演奏法的 tick 相对片段，三值均为 0–127，依次写 CC0、CC32、Program。音色切换控制器名为 `program`。轨道快照含 midiChannel 和 articulations。SMF 导入保留通道和程序顺序。自动分配跳过显式通道，自动鼓轨使用通道 10。显式共享通道会共享音色与控制状态。内置音源不保证响应任意换音。
- 自动化曲线面板支持发送与插件。发送目标 `{"kind":"send","bus":5}` 接收 −60 至 6 dB 的整数。插件目标 `{"kind":"plugin","effect_id":8,"parameter":0}` 接收 0–1000000，乐器省略 effect_id。先查询可写且支持自动化的参数。Latch 下的 MIDI Learn 需要 Web MIDI 设备权限，首次 CC 绑定设备、通道和控制号，后续在播放中写入，切换目标或关闭面板即断开。本机按工程和参数保存映射，手动重连或忘记。可选择输出端口回传当前值。

### 长曲与制作候选

```json
{"op":"analyze_transcription","clip":4,"backend":"dsp_long","focus":"notes","limit":32}
{"op":"dispatch","action":{"kind":"agent_control","operation":{"op":"project_quota","tasks":8,"tokens":75000,"reset":false}}}
```

- 处理完整原始音频片段，最长 1800 秒。每次最多新算 6 个 30 秒块。按相同参数续算至 complete 为 true，blocks、computed、reused 分别为总块数、本次新算与复用数。完成后用 offset 翻页，notes 的 index 为未筛选序号。传 `backend=dsp_long` 和完整 `source.source_id` 作为 expected_source 给 `propose_audio_transcription`，沿用 corrections 与 voice_id。保留原时间，不能叠加分离、跟随或节拍校正。缓存损坏先重新分析，`clean_stretch_cache` 也清理长曲检测缓存。
- `inspect_song` 和 Agent 的 `inspect_song_overview` 提供音频 take、tags 与轨道 comp 来源。音频计划每个 comp 独占一个 lane，指定已有音频 track 或 new_track。segments 含 2–63 个 {clip,start,end}，用工程绝对 tick 连续排列，最多两段重叠，交叠生成淡化审查组。曲线操作 curve 只用于已有音频轨，target 选 volume、pan、send，points 提供 2–128 个严格递增的全曲 tick 和归一化整数 value。两侧补回读点，遇到无法保留的贝塞尔边界会拒绝。受限脚本写曲线还需 ramp 授权。
- `project_quota` 在各对话与重开间累计启动的任务和提供方已报 Token。省略或 null 取消对应限制，reset 明确置 true 才清零。见 conversation.project_quota。启动时检查，单个在途任务可能超出阈值。Goal 自己的时间、花费和渲染限制仍生效。未报告费用保持未知。


在桌面编排顶部打开“整理”，可选择多轨和多个片段。录音分层及重选在音频轨的“录音输入与选段”中。自动化录制模式在调音台通道条上。下列动作使用用户工作台 `dispatch`，不向受限 Agent 开放直接写入权限。

### 整理与时间标记

```json
{"op":"dispatch","action":{"kind":"arrange","edit":{"op":"folder","tracks":[1,4],"name":"弦乐"}}}
{"op":"dispatch","action":{"kind":"arrange","edit":{"op":"reorder","tracks":[1,4],"before":8}}}
{"op":"dispatch","action":{"kind":"arrange","edit":{"op":"shift","clips":[2,5],"ticks":-240}}}
{"op":"dispatch","action":{"kind":"arrange","edit":{"op":"marker","name":"桥段","start":7680,"end":15360}}}
```

- 用实际稳定 ID 替换示例。folder 以名称创建或加入同名文件夹，空名称移出，轨道不改路由。fold 传文件夹 id 和 collapsed。reorder 保留选中轨相对顺序，before 为空时移至末尾。rename 传 tracks 和 prefix，按工程顺序编号。shift 在一次事务里平移所选片段，涉及拉伸时轮询 stretchProcessing、stretchError。
- marker 的 end 可省略。remove_marker 传 id。完整快照 `project.layout` 与精简回执 `layout` 包含 folders、markers、takes、comps。文件夹和标记创建时返回 created。文件夹只控制编排可见性，音频 Bus 单独配置。
- 新版按格式 11 保存当前工程和历史，读入格式 10 时保留原编排和录音归属。格式 8、9 的编排元数据初始为空，保留原有片段和历史。旧候选内嵌的只读工程保留原始版本。需用旧版本回退时先备份工程、会话及素材目录。

### 采集与可重选合成

- 录音先写入同名 `.barstride-capture.json`。进程异常退出后，重开检查批次、源轨和遍次，读取可用 WAV。未回填长度的 24 位 PCM 尝试复制并修复，原件由保护标记保留。停止前未完成分遍的循环可能恢复为连续原声。遇文件占用或空间不足，解除障碍后再重开。恢复沿用 recordingPending 和 stop_recording。不要在恢复前移除侧车文件。
- `audio_devices` 的 audioDevices 返回 xruns、last_xruns、last_overloads、residual_frames、calibration_error。计数为负表示无可用读数。硬件与设备管理器计数可能包含相同事件，不能相加。用同一脉冲物理回送测出录制相对源的残差，偏晚为正。首次校准前使残差为零。用 `calibrate_input` 传刚回读的 active 作为 config 和有符号 residual_frames（总校正值，最多半秒），按本机设备、通道、采样率和缓冲保存，后续录制生效。
- `preview_take` 传 clip、start、end 独听源区间。comp_takes 增加可选 linked 和 track。先用同一输入的各遍指定 segments，linked=true 自动查找同批其他输入对应遍次。错位、缺遍及越界时拒绝整组。默认新建静音轨，created 是合成组首轨。传这个 ID 为 track 时须带上首轨最新 stamp 才能更新同一组。已有手改、源片段改变或联动批次不符时需另建。旧录音仍可手工选段，不能仅凭轨名推断联动关系。

### 播放写入与交付

```json
{"op":"dispatch","action":{"kind":"write_automation","track":1,"target":{"kind":"volume"},"mode":"touch","value":-12}}
{"op":"dispatch","action":{"kind":"write_automation","track":1,"target":{"kind":"volume"},"mode":"touch","value":-6,"release":true}}
```

- 先在正式工程关闭循环并播放。音量值为 −60 至 6 dB 整数，pan 为 −100 至 100。引擎提供 tick，同一时刻后值覆盖。touch 松手结束，latch 松手保持，直到停止或 `finish_automation`。cancel=true 可取消，带 track、target 能核验归属。快照 automationWrite 指示当前写入。一轮只写一个参数、一次撤销。联动包络须先解除联动。写入不能跨越需要改变选区外形状的贝塞尔边界。
- 上次 VST3 初始化中断后会提示按槽恢复。命令 `retry_plugin_startup` 只允许下次打开再尝试正常加载，本会话仍按槽授权。涉及外部插件的离线文件导出、分轨、回轨及冻结渲染使用子进程。播放和手动恢复仍在宿主内运行。可取消任务用 start_export 或 start_stems 并轮询 exportJob，取消用 cancel_export。同步命令会等待完成。插件进程连续 120 秒无响应时中止。导出前后复核素材，自动尾音在预热后解析，监测延迟和尾音变化。单文件发布中断后再次导出到相同路径时核对清单与音频摘要。

## 音频制作与恢复 · 开发版

工程格式 9 引入局部对拍。当前保存格式为 11。

以下操作使用工作台的 `dispatch`，由用户执行。受限外部 Agent 只能通过已授权的候选工具提案。涉及异步任务时轮询快照，开始成功只代表已受理。

- `slice_sample` 可选 `boundaries`，按原 WAV 的绝对帧填写首尾在内的 count + 1 个边界。首尾与已应用采样区间一致，每片至少两帧，不能同时设 transient 为 true。可选 `midi_start` 指定工程起始 tick，按时间图映射各切点并生成 MIDI，鼓垫和 MIDI 一起撤销。`preview_slice` 传 track、key、from、to 试听原声半开区间，不套用鼓垫音色参数。
- `set_audio_warp` 传 clip 和 markers。每个锚点是 [原文件绝对帧, 片段内目标 tick]，两列都须严格递增，首尾隐含，最多 128 个，限非循环音频。首次设置沿用当前拍长。空数组删除局部锚点，保留整体拍长。裁剪和拆分保留内部锚点。循环重复单周期，快照 warpPhase 表示循环内起始 tick。轮询 stretchProcessing 与 stretchError。快照 audio 含 sourceOffset、sourceLength 和 warp。Agent 用 `propose_audio_plan` 的 edit.warp 提交候选。
- `bounce_track` 传 track 和可选 spec，使用 WAV 导出规格，取推子后信号，保留上游及侧链，截断目标输出总线、发送和主链。保留原轨并创建默认静音的新音频轨。轮询 exportJob 的 running、error、bounce_track 和成功时的 bounce_clip，可用 `cancel_export`。渲染期间修订变更则取消提交。
- `barstride --project <工程.bar> --safe-plugins` 以独占安全模式打开。桌面可用 `--safe-plugins <工程.bar>` 启动。快照 safePlugins、skippedPlugins 标出跳过的槽，精简上下文用 safe_plugins、skipped_plugins。保存前后保留原状态。用户显式 `restore_plugin` 传 track 和 slot 逐个实际加载，主输出 track=0，乐器 slot=0。恢复只作用于本次会话。未恢复的 VST3 不用于正式渲染。安全模式暂不做旧插件类迁移和暂存参数探测。加载故障插件仍可能导致宿主退出。
- 全工程及限定小节的计划 `submit_plan` 支持 `action:"audio_plan"`，同名参数复用音频编排 lanes。按正式工程原片段、时间和素材摘要复核，当前步骤不能引用计划先前新建的片段 ID。Goal 可在预算内使用 analyze_mix 复核当步投影，source=original 指本步工作副本。遇到检查点冲突，先看 resume_milestone 与原因，再决定继续或重新拟定计划。不得自动采纳。

```json
{"id":1,"op":"dispatch","action":{"kind":"slice_sample","track":1,"key":36,"count":3,"boundaries":[0,12000,36000,48000],"midi_start":0}}
{"id":2,"op":"dispatch","action":{"kind":"set_audio_warp","clip":2,"markers":[[12000,600],[24000,960]]}}
{"id":3,"op":"dispatch","action":{"kind":"bounce_track","track":1,"spec":{"start_tick":0,"end_tick":3840,"tail_ms":800,"bits":32}}}
```

以上为三个独立示例，ID、源帧范围和 tick 取自实际工程。

Build with `.\studio.ps1 -BuildCli`. An open desktop project and CLI clients share one session. Keep the DLL beside the executable. Read and write UTF-8 with one JSON object per line. An input line is limited to 4 MiB.

~~~powershell
Get-Content examples/cli/inspect.jsonl -Encoding utf8 | .\.barstride\cli\barstride.exe --project 'D:\Music\Night Keys.bar'
~~~

Use a real existing project path if you want to inspect it. A new path can create a new project. The [demo client](../examples/demo-project/create.mjs) shows how to keep a session open, collect assigned IDs, handle errors and submit a proposal.

## Discover the current contract

~~~jsonl
{"id":1,"op":"capabilities","command":"propose_batch"}
{"id":2,"op":"snapshot","reply":"compact"}
{"id":3,"op":"inspect_song"}
{"id":4,"op":"list_instruments"}
~~~

Replies have `version`, echoed `id`, `ok` and `data` or `error`. Check `error_info` when present. Query `capabilities` with `command` set to an operation, `dispatch.<kind>`, `agent_control.<op>` or `propose_batch.<tool>`. Check `available_only`, current budgets and the saved revision. `if_context` protects the whole context. For specific dependencies use `inspect_resources` and its `read_set` with `if_reads`.

## Scoring and stem balance

The [score example](../examples/cli/score.py) takes the CLI path, an empty project, a score JSON file and an optional revision. Supply arrays named `drums`, `bass`, `chords` and `lead`. Each note is `[start, duration, pitch, velocity]` in quarter notes from beat zero and MIDI units. The example creates eight bars and replaces only lead onsets in bar seven. The default 12-group budget fits 128 notes per part. The example sets Reese bass brightness to 8 and release to 35 to leave room for the lead. These macros apply only to the new bass track. New tracks created with `propose_track_and_clip` accept an initial integer `db` from −60 to +6.

With whole-track permission, call `agent_tool` with `name` set to `propose_mix_calibration`. Choose 1–8 sources and a main window where all of them play. Optionally add up to two distinct windows to check sparser passages or transitions. Each window needs 400 ms of music and may span up to 30 seconds including pre-roll. Pass `read_set` to bind additional project reads.

```json
{"tracks":[1,985,1165,1685],"first_bar":65,"last_bar":72,"check_windows":[{"first_bar":1,"last_bar":8},{"first_bar":57,"last_bar":64}]}
```

The tool measures the pending candidate or current project in a separate process. Main-window loudness sets the initial faders. With extra windows, the tool limits selected chords, pad and bass tracks individually to an estimated 8 dB below the selected lead in the 250–2500 Hz band during active lead frames. Inspect `windows[].masking` for measured `before_db` and estimated `projected_db`. An empty list means there was no comparison. Check nonlinear processing and pre-fader sends separately.

If the user also authorizes volume automation, add `"restore_backing":true` to the example. Choose two or three non-overlapping windows, a lead and at least one chords, pad or bass track. The static balance remains the baseline. Within measured windows the accompaniment can rise by up to 3 dB while the lead plays and up to 6 dB in longer gaps, bounded by the main-window loudness target. Adjacent windows share a transition. `projected_db` estimates the active-lead plateau. Check `tracks[].automation_points` for the number of added points. Volume automation takes control of the fader, so edit the curve for later level changes. Existing volume and mute automation are protected.

`after_lufs` and `true_peak_dbtp` refer to the main window. `max_true_peak_dbtp` covers all measured windows. The tool rejects the whole proposal if any resulting master exceeds −1 dBTP. All faders and curves form one pending group. The main window costs one render per track plus one master render, with a second master render only when a fader or curve changes. Extra windows render the compared stems and the resulting master. Backing restoration rejects plans that could exceed 14 renders. Check `renders` and `render_ms` for the total. Refresh on `STALE_CONTEXT`.

## Sample search and batch editing

The [Python client](../examples/cli/barstride.py) uses the standard library and starts the CLI with `--candidate-only`. An existing desktop session is used automatically. Add `--attach` or use `open_project(executable, project, attach=True)` to require a running desktop. Otherwise a closed project opens headlessly. The desktop retains the project lock. Online `quit` disconnects just that client. On `WORKBENCH_DISCONNECTED`, reconnect and inspect the project before retrying a change.

While attached, `analyze_mix` measures a snapshot in a separate process. The desktop stays editable while the client waits for its reply. On `STALE_CONTEXT`, read a fresh snapshot and repeat the measurement. File output is unavailable to attached clients.

Online clients and headless `--candidate-only` clients can use the same production tools as the built-in editing Agent. Pass the latest `context_id` to `agent_tool` and read the new context from its reply. An optional first-call `scope` uses the batch scope format. Each connection keeps its own read evidence. Check `result`, `candidate_version` and `candidate_review_id`. Proposals remain pending until user confirmation.

~~~jsonl
{"op":"snapshot","reply":"compact"}
{"op":"agent_tool","context_id":"REPLACE_FROM_SNAPSHOT","name":"inspect_song_overview","args":{}}
~~~

Follow Agent is on by default. Use the status bar to pause or resume it. Manual edits in the proposed piano roll add a dependent group. Return to the project to edit the original. The two views share one transport and review history.

Run this example from `examples/cli` after substituting your CLI path, project path and audio clip ID.

~~~python
from barstride import open_project

with open_project("barstride.exe", "Session.bar") as studio:
    state = studio.snapshot()
    results = studio.search_audio(clips=[2], target_pitch=64, target_seconds=0.82)
    for hit in results["matches"]:
        print(hit["note"], hit["confidence"], hit["duration_s"], hit["from_frame"])
~~~

`search_audio` analyzes source audio on first use. It reuses the index by SHA-256, source frames, sample rate and algorithm version. Project asset cleanup removes these derived files. Supply up to 512 clips, 180 seconds and 17.28 million frames per query. For one clip, restrict the source window with `from_frame` and `to_frame`. Use `offset` and `limit` to page through matches. Filter with `voiced`, `feature` or `max_semitones`. Pitch is a single-tone estimate. With `nominal_pitch`, the reported `nominal_delta` measures the difference from that MIDI key in semitones. Audition uncertain notes, onsets and speech boundaries.

To arrange audio, send one `propose_batch` group with `tool: "propose_audio_plan"` and `args.lanes`. The following call inside the same Python session makes 260 placements in three review groups. Choose a source long enough to divide and leave room on the timeline.

~~~python
    proposal = studio.propose_audio_plan(state, [{
        "title": "Chops", "new_track": "Harmony",
        "operations": [{"kind": "place", "clip": 2, "start": 0,
                        "slices": 260, "interval": 240}]
    }])
    print(proposal["groups"][0]["review_groups"])
~~~

A lane can target an existing audio `track`. Reference clip IDs from the start of the plan. For a search match, pass its `clip`, `sha256`, `from_frame` and exclusive `to_frame` to `place`. For onset slices use the single-clip result's absolute `cuts` instead of `slices`. Use positive `interval` for multiple pieces or repetitions. Both `place` and `edit` support `start`, `length`, integer `semitones` (±24), `gain_db`, `fade_in_ms` and `fade_out_ms`. Positions and lengths use ticks. Stretch ratios must stay between 0.25 and 4. Use `split` with ascending ticks in `at`, or `crossfade` with overlapping `left` and `right` clip IDs. For repeated overlapping placements use `crossfade_previous`.

In a regular CLI session, Music Script v1 accepts `{"op":"audio_select","query":{"clips":[2],"target_pitch":64}}` with read permission after indexing. Grant `audio` for the first writing step `audio_plan`, passing the same lanes in `plan`. Run a dry run and inspect its groups before staging.

## Measured mixing

With no pending proposal and permission to change entire tracks, call `propose_studio_pass` with the current `context_id` and a `pass` object. For `mode: "mix"`, specify `whole_track: true`, 1–6 track IDs, `first_bar` and `last_bar` spanning up to 8 bars and 24 seconds. Optional `polish` uses isolated levels to propose filtering and compression. Set `rounds` from 1 to 4, `target_lufs` from −30 to −10, `target_peak_dbtp` from −12 to −0.5 and `render_budget` from the track count plus two up to 13. The budget includes the baseline and isolated tracks.

The first round compares balances. Subsequent rounds adjust gain on the best safe alternative. Check `optimization.history`, `best_variant`, `stop` and `recommendation` before listening to the same window and its transitions. The original may already be closer to the target. No variant is committed automatically.

## Questions and suggestions

The optional fields on `send` are `language` (`zh-CN` or `en`), `asyncQuestions` and `predictInput`. Both switches default to false. When `conversation.question` is present, supply its current ID in the same thread. For example, replace the placeholder below with that ID.

~~~jsonl
{"id":12,"op":"agent_control","operation":{"op":"answer","id":"<question-id>","answer":"Keep the drums unchanged."}}
~~~

A synchronous question waits for your reply. An asynchronous question permits independent read-only work. A pending question never grants approval. Check `questionId` in thread summaries when switching chats. The optional `conversation.prediction` is a draft suggestion, excluded from model history. It is never submitted automatically.

## Editing protocol

| Step | Operations and constraints |
| --- | --- |
| Read | `inspect_song`, `inspect_clip`, `inspect_music_blocks`, `inspect_routing`. Use IDs from the response. A quarter note is 960 ticks. Use `time_map` across tempo and meter changes. |
| Propose | `propose_batch` requires `expected_revision` and `expected_candidate`. Use JSON null for the first batch, then the returned version for each append. Supply the smallest appropriate scope. |
| Inspect | `inspect_candidate` shows impact, dependencies and up to 16 edits per group. Request `group`, `offset` and `limit` (1–256) for `edit_page`. Preserve the context across pages. |
| Compare | `analyze_mix`, `inspect_arrangement` and `compare_render` measure a chosen range. Check comparison validity before relying on a difference. |
| Decide | Use `dispatch` with `action.kind` equal to `accept` only after a musician approves. `discard` abandons the proposal. Direct manual commands can write immediately. |
| Export | Use `dispatch.export_wav`, `dispatch.export_flac` or `dispatch.start_stems` with a chosen path and spec. Poll the export status for asynchronous jobs. |
| Close | Send `quit` and wait for exit before opening the same file in the desktop. |

## Review and exit safely

Bind approval, discard, group toggles and variant changes to the `candidate_review_id` returned by `inspect_candidate` or a snapshot. Pass that value as top-level `if_review`. A stale action returns `STALE_REVIEW`. Refresh the proposal and ask for a new decision. Without this field, the CLI uses the last proposal or project view returned on this connection. `candidate_version` still guards batch appends. `dispatch.regenerate_candidate` reuses the original task and checks the original scope before starting the Agent.

If manual edits are unsaved, plain `quit` leaves the session open. Use `{"op":"quit","save_changes":true}` to save or choose `false` only after explicitly deciding to discard changes. Pending recordings must be resolved first. Restricted clients cannot make this decision.

After a native VST3 editor closes, a failed write leaves captured parameters in the unsaved revision. Retry `dispatch.save` and check `project.dirty`. To recover recordings after reopening, call `stop_recording` while `recordingPending` is true. A missing recording target is recreated with its original ID and track type. Unsaved names, sounds and routing are outside the recording journal.

An asynchronous replacement or regeneration can replace only the review it started with. Changes to a proposal, variant or group selection invalidate that replacement. Deleting a bus also checks sends, automation, output routes and sidechains on the other affected channels.

Freezing and offline exports check plugin instances, factory sounds and referenced assets. Restore missing inputs and retry. With positive or automatic `tail_ms`, the offline copy renders frozen tracks from their original sources and effects so later notes stay out of the tail. The original assets and plugins must be available. A zero tail uses the frozen audio. If a track was frozen with missing inputs in an earlier version, restore the inputs, unfreeze and freeze again.

Use a half-open tick range `[start_tick, end_tick)`. Each stereo WAV must fit the 32-bit RIFF limit, including the resolved tail and a 4 KiB header allowance. Shorten the range or lower the sample rate if it exceeds that limit. FLAC accepts 16- or 24-bit integer PCM only.

## Audition a MIDI phrase

For `match_timbre` with a MIDI track, the reference and bar range must overlap for 0.4–12 seconds. `phrase.frames` excludes pre-roll at 48 kHz. Submit all `optimization.groups` in order through `propose_batch`, preserving each `args.tone_evidence` string. In `inspect_candidate`, check the enabled groups for freshness and the full candidate for `projectable`. Repeat the trial if the source, performance or selected settings have changed. An independent instrument change can omit the evidence.

Fixed probes provide a shortlist. Phrase trials also balance the contribution of loud attacks across the window. Check `coverage.comparison`, `near_tie`, `skipped` and `baseline_distance` before interpreting a rank. A close match does not establish instrument identity. Set `render_budget` from 1 to 54 (default 54). The remaining Goal budget can lower this limit. Inspect `render_budget.used` and `optimization.status` before staging.

## Compare two anonymous takes

Choose a zero-based window from `inspect_candidate.review_windows` (up to three). For local review, call `prepare_blind_review` with `audio_listening: true` and `window_index`. Both this command and `dispatch.review_candidate` accept `level_mode`. The default `raw` preserves level differences. Use `loudness_matched` for timbre. Check the returned mode and `match_status` for fallback to raw if loudness is unavailable or the rendered files miss the 0.1 LU tolerance. File time starts at zero including pre-roll. Evaluate only the interval from `playback.evaluation_start_s` up to, but excluding, `evaluation_end_s`.

Listen to both local files. Send the returned `review_id`, a short `judgment` and a `status` to `submit_blind_review`. Only `distinguishable` and `indistinguishable` reveal the mapping. Use `not_received` for missing audio or `insufficient_evidence` for uncertainty. Free text alone may withhold the mapping. The token expires after 15 minutes. Use `cancel_blind_review` to release the files early.

## Restore a staged change

After reopening, compact snapshots may contain `recoverable_candidate` with no active `candidate_version`. Check the saved version before proceeding.

~~~jsonl
{"id":5,"op":"dispatch","action":{"kind":"restore_candidate"},"reply":"compact"}
{"id":6,"op":"inspect_candidate"}
{"id":7,"op":"quit"}
~~~

The engine checks locks and dependencies on restoration. A conflict should prompt a fresh read. Resending the previous operations can duplicate a change. Keep the sibling session file for this workflow. For Goal checkpoints see [Agent](agent.md).
