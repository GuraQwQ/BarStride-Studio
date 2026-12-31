<p align="center"><img src="docs/screenshots/brand.png" width="84" alt="BarStride Studio"></p>

# BarStride Studio

**面向 Windows 的 Agent 优先数字音频工作站。** 录一遍演奏，编辑旋律，或让 Agent 试写另一种结尾。对比试听后，勾选要保留的改动，一次应用，也可一次撤销。

[下载 Windows x64 未签名预览版 · v0.1.0-alpha.5](https://github.com/GuraQwQ/BarStride-Studio/releases/tag/v0.1.0-alpha.5) · [English](README.md) · [快速入门](docs/getting-started.md) · [源码构建](docs/building.md) · [CLI](docs/cli.md) · [路线图](docs/roadmap.md) · [许可](LICENSE)

![深色候选对比视图，左侧是 Hook 原旋律，右侧候选在第 8 小节末尾多了一个 A5，右栏有一组待审改动。](docs/screenshots/compare.png)

四轨示例《Night Keys》由 CLI 暂存一个 A5 弱起音。关闭 CLI 后，仍可在桌面打开工程，对照原版检查这个音符。

按 **Ctrl+,** 打开「设置 → 工作区」，可调整卷帘乐句长度、编辑音符时试听、播放跟随、调音台通道宽度和悬停提示延时。编辑器右栏的双向斜箭头可展开 Agent 对话。升级前请备份工程、会话和媒体文件，Alpha 5 保存为工程格式 13，Alpha 4 使用格式 12。

## 无需模型账号，先做一份小样

在非 C 盘的本地可写短路径中使用 PowerShell 7。准备 Git、Rust stable MSVC、Visual Studio 2022 C++ Build Tools 与 Windows SDK、CMake 3.22+、Node.js 22.19+ 与 npm、WebView2。首次构建需要联网下载依赖和基础音色。

~~~powershell
git clone https://github.com/GuraQwQ/BarStride-Studio.git
cd BarStride-Studio
.\install.ps1
.\studio.ps1 -BuildCli
node .\examples\demo-project\create.mjs
~~~

每次运行都会在 `.barstride` 下新建一份 8 小节工程。将输出的 `project` 路径填入下方命令。

~~~powershell
.\studio.ps1 -Project 'D:\Music\Night Keys.bar'
~~~

按 **Ctrl+,** 可切换界面语言。选择**恢复候选**，打开**候选对比**，试听第 8 小节，再选择**应用修改**或**放弃**。平时运行 `.\studio.ps1` 即可启动工作台。[入门指南](docs/getting-started.md)介绍了快捷键和工程文件。

## 从编曲到交付

[源码版](docs/cli.md#editing-and-mixing-in-the-source-build)新增频谱修复、逐字调音、批量切片换样、MIDI 处理链、联动推子、七款内置效果、步进鼓组和乐句变体、九种 MIDI 变换、录音拖腔、跨轨区间编辑、并行返回、多耳返、隔离参数自动化、全局素材试听、多来源视频剪辑和批量交付。工具栏、快捷键和侧栏停靠可自定义。团队校准保留复核前后两版供比较。[查看命令与限制](docs/cli.md#step-patterns-and-edits)。

源码版可复用已复核的乐句，将连续录音逐字对齐引导谱，锁定人声后局部改稿。可选本地 FFmpeg 工具读取变帧率时码、替换视频音轨并输出 MP4。[CLI 操作说明](docs/cli.md#lead-sheets-continuous-vocals-and-local-review)。

| 场景 | 可以做什么 |
| --- | --- |
| 创作 | 编排段落和可复用的 MIDI 乐句，设置速度与拍号变化，编辑音符、力度和控制曲线。 |
| 录制 | 录制音频或 MIDI，对比多遍录音，选段拼接并应用交叉淡化。 |
| 音频编辑 | 裁切、拆分、拉伸、移调、循环和冻结片段，按瞬态切分 WAV 并映射到鼓垫。 |
| 混音 | 配置 Bus 总线、发送和侧链，为内置效果或 VST3 写入自动化，监测响度和峰值。 |
| 审查 | 核对改动范围与依赖，对比原版和候选，单听差异或要求局部重做。 |
| 交付 | 导出 MIDI、WAV、FLAC、立体声总混或分轨。32 位浮点音频请选择 WAV。 |

![深色编辑器，上方是编排，下方为 Chords 钢琴卷帘、和弦带和幽灵音符，右侧为轨道检查器，底部为横向设备链。](docs/screenshots/editor.png)

## 与 Agent 协作

从同一版出发写两套编曲。固定喜欢的版本，锁定声部，跨轨选取乐句、表情和混音。合并前检查手改、后继任务和剩余预算，试听后确认才写入工程。详见[制作指南](docs/agent.md)。

![Agent 工作区中央显示 Night Keys 概览和恢复入口，底部输入框已限定范围，下方有一行示例提示。](docs/screenshots/agent.png)

新对话默认显示工程概览和输入框下方的一行示例。需要更多创作思路时，可在**设置 → Agent** 开启起手推荐卡。异步提问和预测输入默认关闭，系统通知默认开启。启用预测输入后，按 **Tab** 填入草稿，按 **Esc** 忽略建议。

选中 Hook，试着输入“在第 8 小节末尾加一个弱起音，其他轨道不变”。逐组查看候选。若手工修改了候选依赖的内容，应用前会重新校验。

- 在制作对话打开“多 Agent 协作”，分批写谱、改编、编辑 MIDI 表情或调整整轨增益。支持 1–128 小节、最多 16 条 MIDI 轨、16 条人声目标轨和 256 项任务，合组后仍受工程上限约束。可在待审谱上继续配器、表情和混音，手动插改后局部返工、比较前后版本，交接待审工程、总混和分轨。正式采纳需用户确认。
- [Agent 指南](docs/agent.md)介绍制作计划、存档与受限音乐脚本。应用内置[制作技能](agent/skills)。
- 外部工具可用 [JSONL CLI](docs/cli.md) 查询 `capabilities` 并提交候选。同一工程由一个工作台持有。
- [音频辅助感知](docs/audio-perception.md)使用本地测量。直接听音需要明确授权，并选择支持音频输入的[模型提供商](docs/model-providers.md)。关闭听音后，远程请求仍可能发送文本和音乐上下文，请先查看[隐私说明](docs/privacy.md)。

## 多轨制作与监听

协作写谱按声部和密度分段，后续成员会看到前置声部的逐小节摘要。复核默认只读谱面和测量，可定位句尾休止、动机变化和声部接力。启动时可以允许一次局部返工，团队按原预算再复核，保留首稿供试听。需要听音时，须在任务和模型连接中都启用授权。已有锁定片段会阻止候选改变该轨的音色、混音或路由。

钢琴卷帘支持绘制力度、CC 和逐音表情曲线。多个自动化目标可在同一轮写入中撤销。录音时可让多轨共用输入，并将输入直监听送到独立输出对。安全模式可为受支持的单声道或双声道 VST3 乐器和效果器启用本次会话的进程隔离，限制见[插件说明](docs/plugins.md)。

## 人声切片与调音

从源码构建后，选中音频片段并展开「音高与原声」。可按原文件帧缩放选区、检测根音、手绘音高、调节共振峰、倒放或重排切片。使用「逐字演唱」时按空格分字，填入每个字的 MIDI 音高。核对自动估算的字界，再放到新轨。工程菜单可打开静音参考视频，首帧可跟随已选音频片段。

Agent 可以按歌词与旋律暂存人声，并把已标注片段的节奏交给协作成员。每轮最多 24 次工程工具调用。单批默认 24 组，单候选默认 128 组。可在工作区偏好中调整组数。交付前须试听确认。

## 音色库、设备链与调音台

空工程可以从原声、合成器流行、乐队、影视或 Lo-Fi 模板起步。展开音色浏览器可设置本机新轨默认音色、收藏、查看最近使用，或选定 A 和 B 后对同一份乐谱做候选对比。在审查中选择匹配响度，确认后才能写入工程。单选音符可在钢琴卷帘的音符菜单编辑 MPE。需要回退旧版本时，请从升级前的备份重新打开工程。

基础音色包括立式钢琴、指弹贝斯、古典吉他和原声鼓组。在**资源下载**中可安装更多 SFZ 音色和 Surge XT。源码版支持直接在底部设备链调节参数、拖动效果器改变顺序。迁移工程时请一并保留素材目录，并检查目标电脑上的插件。

![Pulse、Bass、Chords 与 Hook 四条调音台通道，右侧显示 Pulse 的信号路径和主输出效果链。](docs/screenshots/mixer.png)

[音色与资源包](docs/instruments.md) · [插件与路由](docs/plugins.md) · [架构](docs/architecture.md)

## 源码版进展与已知边界

**近期功能**

- 低眩光深色工作区首次启动时最大化，之后记忆窗口布局。播放电平约以 30 Hz 独立刷新。
- 钢琴卷帘支持独立和弦带和幽灵音符，媒体池中的音频可添加标签并拖入时间线。
- 可录制多路输入、联动切换录音遍次、写入音量和声像，保存内置轨道模板并重连 MIDI 控制器。
- 长曲转录支持续算，待核对音符可对照原声试听，应用候选前可导出试听文件。
- 导出前检查依赖，核验归集工程与分轨，确认最终 Goal 存档后再交付。

**升级与使用注意事项**

- 当前源码保存时写入格式 14，Alpha 5 使用格式 13，Alpha 4 使用格式 12。若需要回退旧版，升级前请备份工程、会话和素材目录。
- 声部归属和音高均为估计值。请对照原声检查重叠音符和八度关系。
- 插件扫描、虚拟诊断和授权的实时槽支持进程隔离。未选择隔离时仍在宿主内加载插件，实体硬件验证范围有限。
- 预览版未签名，暂无自动更新功能。

[Windows 构建任务](https://github.com/GuraQwQ/BarStride-Studio/actions/workflows/windows.yml) · [发行页](https://github.com/GuraQwQ/BarStride-Studio/releases) · [更新记录](CHANGELOG.md)

## 参与贡献与许可

报告问题时，建议附上一份能复现问题的小型原创 MIDI 工程。请阅读[贡献指南](CONTRIBUTING.md)、[社区行为准则](CODE_OF_CONDUCT.md)和[安全反馈说明](SECURITY.md)。

自有代码和文档采用 [GNU AGPL 第 3 版](LICENSE)，仅限该版本。第三方软件、补丁和素材保留各自许可。详见[代码归属](THIRD_PARTY_NOTICES.md)与[分发说明](packaging/windows/THIRD-PARTY-NOTICES.md)。感谢 Tracktion Engine、JUCE、sfizz、Pi、Rust 音频社区与音色库作者。
