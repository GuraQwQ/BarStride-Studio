<p align="center"><img src="docs/screenshots/brand.png" width="84" alt="BarStride Studio"></p>

# BarStride Studio

**面向音乐人与 Agent 协作的 Windows 数字音频工作站。** 你可以亲自编写旋律，也可以让 Agent 只改一段。先看音符变化、比较原版与候选，再决定保留哪些改动。

[English](README.md) · [快速开始](docs/getting-started.md) · [源码构建](docs/building.md) · [CLI 接口](docs/cli.md) · [公开路线图](docs/roadmap.md)

**开发者预览版 · Windows x64 · 简体中文与英文界面 · AGPL-3.0-only**

[下载 Windows x64 预览版 · v0.1.0-alpha.3 · 未签名](https://github.com/GuraQwQ/BarStride-Studio/releases/tag/v0.1.0-alpha.3)

源码开发版支持媒体池检索和拖放、录音分层、工程轨道模板、带锚点片段的拆分与循环，以及显式 MIDI 通道、Bank 和 Program。CLI 可按 30 秒块继续转录。保存升级到格式 11，使用旧版回退前请先备份原工程、会话和媒体目录。

按 **Ctrl+,** 打开设置，可切换界面语言、自定义快捷键或调整 Agent。点击底部灰色示例可填入草稿。异步提问和预测输入默认关闭，Windows 系统通知默认开启。启用预测后，按 **Tab** 采纳建议或按 **Esc** 忽略，发送前仍可编辑。

![候选对比，右侧第八小节末尾新增了一个 A5 弱起音](docs/screenshots/compare.png)

随仓库提供的《Night Keys》是一份可重建的四轨编曲。左侧是工程内的原旋律，右侧多出一枚 A5。这个改动由 CLI 提出，关闭进程后仍能在桌面打开审查。

## 无需模型账号，先做一首八小节的小样

在非 C 盘的本地可写目录中使用 PowerShell 7。准备 Git、Rust stable MSVC、Visual Studio 2022 C++ Build Tools 与 Windows SDK、CMake 3.22+、Node.js 22.19+ 与 npm、WebView2。首次构建需要联网下载引擎依赖和基础音色。

~~~powershell
git clone https://github.com/GuraQwQ/BarStride-Studio.git
cd BarStride-Studio
.\install.ps1
.\studio.ps1 -BuildCli
node .\examples\demo-project\create.mjs
~~~

生成器每次在 `.barstride` 下新建目录，输出 `project` 工程路径和候选版本。将实际路径填入下方命令。

~~~powershell
.\studio.ps1 -Project 'D:\示例\Night Keys.bar'
~~~

点击底部的 **恢复候选**，在 **候选对比** 中检查第 8 小节。点击 **应用修改** 后可以一次撤销，也可以直接放弃。平时用 `.\studio.ps1` 启动桌面端。

## 从编曲到交付

| 场景 | 当前能力 |
| --- | --- |
| MIDI 与编排 | 多轨、共享 Pattern、钢琴卷帘、鼓组视图、力度、MIDI CC、段落、变速与变拍 |
| 录音与音频处理 | 音频和 MIDI 录制，裁剪、分割、淡化、移调、拉伸、循环、轨道冻结 |
| 音色设计 | 内置合成器、SFZ 采样、瞬态切片、键区和力度分层、Surge XT 预设与参数控制 |
| 混音 | 总线、发送、侧链、主输出效果链、VST3、自动化、响度与峰值分析 |
| 候选审查 | 分组开关、作用域和依赖检查、原版与候选试听、原始与增强差分、局部重做、一次撤销 |
| 交付 | MIDI、WAV、FLAC、总混与分轨，32 位浮点请使用 WAV |

![编排、钢琴卷帘和弦参考、底部横向设备链与轨道检查器](docs/screenshots/editor.png)

## 如何与 Agent 合作

![制作对话与输入建议](docs/screenshots/agent.png)

例如，选中主旋律片段，提出“在第八小节结尾加一个弱起音，保持其他轨道不变”。审查列表会显示改动组及影响范围。若期间手动修改过依赖，采纳前会重新校验。

- **制作与规划**　[Agent 工作流](docs/agent.md)介绍计划、检查点、候选、受限脚本与[内置音乐技能](agent/skills)。
- **外部控制**　[JSONL CLI](docs/cli.md)支持读取工程、提交候选、检查改动和导出。用 `capabilities` 获取当前协议。同一时间只让一个工作台持有工程。
- **音频辅助感知**　[本地分析与模型听音](docs/audio-perception.md)分开控制。直接听音要求用户显式开启，并需要支持音频输入的[模型连接](docs/model-providers.md)。
- **隐私**　关闭音频传输后，发送给远程模型的文字与音乐上下文仍可能包含工程信息。使用前请阅读[数据处理说明](docs/privacy.md)。

## 音库和插件

基础版带立式钢琴、指弹贝斯、古典吉他和原声鼓。通过 **资源下载** 安装附加音库或 Surge XT。迁移工程时同时带走素材目录，并确认目标机器上的插件可用。

![四通道与主输出调音台](docs/screenshots/mixer.png)

[音色管理](docs/instruments.md) · [插件与路由](docs/plugins.md) · [架构](docs/architecture.md) · [Windows 安装与升级](packaging/windows/README.md)

## 开发阶段与参与方式

请保留重要工程的备份。插件实际播放仍在进程内，复杂音乐的扒谱、声部和乐器归属属于估计。开发版已接入逐轨监听、同步录音、循环多遍、交叉淡化合成、CC 映射与转录逐音复核。录音面板可划选和联动换遍，编排区支持文件夹与批量操作，调音台可录制音量与声像。带外部插件的文件导出使用独立进程。可修订音频选区内的检测结果，与原声同窗试听，采纳前可单独导出整曲候选。导出预检会列出本机依赖与修复方式。源码版支持编排内换遍、后台转录取消和局部重算、控制器重连、模板与演奏法迁移。可核验归集与分轨目录，逐槽重定位外部插件。用户确认最终 Goal 存档后可采纳并交付总混和分轨。两秒虚拟播放诊断在独立进程运行。实体回环、正式播放隔离与在线更新仍待推进。预览安装包未经签名。

[构建任务](https://github.com/GuraQwQ/BarStride-Studio/actions/workflows/windows.yml) · [发行页](https://github.com/GuraQwQ/BarStride-Studio/releases) · [更新记录](CHANGELOG.md) · [贡献指南](CONTRIBUTING.md) · [安全反馈](SECURITY.md) · [社区行为准则](CODE_OF_CONDUCT.md)

项目自有代码和文档采用 [GNU AGPL 第 3 版](LICENSE)，仅限该版本。第三方软件、补丁对应的上游代码及素材保留各自许可。详见[第三方代码声明](THIRD_PARTY_NOTICES.md)和[分发说明](packaging/windows/THIRD-PARTY-NOTICES.md)。感谢 Tracktion Engine、JUCE、sfizz、Pi、Rust 音频生态以及各开源音色库作者。
