# Windows x64 安装包的第三方组件

BarStride Studio 自有代码采用 AGPL-3.0-only。第三方组件、补丁涉及的上游代码与素材分别遵循各自许可。分发二进制前须按实际构建内容核对许可并提供对应源码及构建说明。

| 组件 | 本包来源及分发条件 |
| --- | --- |
| Tracktion Engine | v3.2.0 的固定源码提交 GPL-3.0-or-later / 商业双许可。编入音频 DLL。 |
| JUCE | 配套子模块 JUCE 8.0.6 AGPLv3 / 商业双许可。编入音频 DLL。 |
| Signalsmith Stretch、Signalsmith Linear | MIT。使用 Stretch 1.4.0 标签及其上游要求的 Linear 0.6.4，编入音频 DLL。 |
| Symphonia | MPL-2.0。启用 WAV／PCM、MP3、FLAC 与 Ogg Vorbis 解码，源码和依赖版本见 Cargo.lock。 |
| Muser（部分乐理与编排算法改编） | MIT。`src/studio/music.rs` 的和弦进行分栏、节奏格展开、编排交界声部匹配与音阶模进改编自 Muser，详见仓库根目录 `THIRD_PARTY_NOTICES.md`。 |
| pitch-estimate、realfft、RustFFT | 哼唱分析的 YIN 与 FFT。pitch-estimate 与 realfft 使用 MIT，RustFFT 采用其 MIT 许可选项。源码和依赖版本见 Cargo.lock。 |
| Steinberg VST3 SDK | 3.8.1 build 84，MIT，见 VST3-SDK-LICENSE.txt。第三方 VST3 插件由用户自行安装。 |
| Node.js | x64 运行程序与同版本 Node-LICENSE.txt 一同提供。具体版本见 runtime-manifest.json。 |
| Pi Agent Core、Pi AI | 以 Agent lockfile 解析的生产依赖随包提供。包内 node_modules 保留依赖自带的许可，Pi 1.7 的 MIT 许可列在下方。 |
| yaml | ISC。用于读取制作 Skill 的 YAML 文件头，许可随 node_modules/yaml 一同提供。 |
| Microsoft Visual C++ Runtime | 附带 Visual Studio Build Tools Redist 目录中的 x64 app-local DLL，按 Microsoft 重分发条款。 |
| Microsoft Edge WebView2 | 使用设备上已有的 Evergreen Runtime，或通过 WEBVIEW2_BROWSER_EXECUTABLE_FOLDER 指定兼容的 Fixed Version Runtime。 |

本安装程序使用 NSIS，许可见 NSIS-COPYING.txt。打包器版本由项目安装脚本记录，并按 SHA-256 核对上游文件。

This software is based in part on the work of the Independent JPEG Group.

Rust、前端和 Agent 依赖的版本、许可声明及补充文本见 dependencies.txt。Agent 原始许可也保留在 agent/node_modules。Tracktion 和 JUCE 有本地修改，补丁位于对应版本源码的 cmake 目录。源码、构建脚本及第三方源码下载见 https://github.com/GuraQwQ/BarStride-Studio/releases ，请按 runtime-manifest.json 中的版本选取同名 v 标签。软件按各许可提供，不附带担保。

## 基础与选装音色

| 音色 | 制作与许可 |
| --- | --- |
| Upright Piano KW 2022-02-21 | Gonzalo 与 Roberto 录制，Roberto 为 FreePats 编辑。CC0 1.0。BarStride 在独立映射中加入 CC67 弱音踏板。 |
| Finger Bass YR 2019-09-30 | Andrea Biasior 录制，Roberto 为 FreePats 整理。CC0 1.0。BarStride 在独立映射中延伸最高采样的键域。 |
| Spanish Classical Guitar 2019-06-18 | Roberto 为 FreePats 录制及编辑。CC0 1.0。 |
| Virtuosity Drums | Versilian Studios LLC、Karoryfer Lecolds，演奏 Austin McMahon。CC0 1.0。BarStride 从原包选用原始 overhead 样本并编写三力度层 GM 映射，涵盖踩镲及开镲制音。 |
| FreePats FSBS Clean、Dist2 与 Lately Bass | [清音](https://github.com/freepats/electric-guitar-FSBS-clean)、[失真](https://github.com/freepats/electric-guitar-FSBS-dist2)、[合成贝斯](https://github.com/freepats/lately-bass)，CC0 1.0。电吉他取两个轮换样本，保留原音区与力度边界。 |
| [Wurlitzer EP200](https://github.com/sfzinstruments/GregSullivan.E-Pianos) | Greg Sullivan 采样，kinwie 转制，依据 [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/) 使用。BarStride 调整映射、释音和文件名引用。 |
| VSCO 2 CE、VCSL | Versilian Studios，CC0 1.0。选用弦乐、竖琴、长笛、圆号、马林巴、沙锤、Kawai 三角钢琴和 TX81Z FM 电钢琴。映射由 BarStride 编写。 |
| Stargate DAW Sample Pack | Fugue State Audio 公有领域电子鼓，选用 Synthkit、x0xproc1、x0xproc2、环境录音及吉他音效。上游版本与校验值见 `../assets/instruments/expansion.json`，原声明随选装包下载到数据目录 instruments/licenses。 |
| VSCO 2 CE Solo Violin Arco Vib | Sam Gossner、Simon Dalzell 录制，Elan Hickler／Soundemote 编辑。CC0 1.0。BarStride 基于上游双力度映射加入 CC1 调制。 |

Surge XT 通过应用内资源下载从 Surge Synth Team 的官方便携包独立安装。发行包不内嵌 Surge XT。

本地分析模型由用户在资源页另行下载。Piano CRNN 使用 Qiuqiang Kong 发布的[钢琴转录权重](https://doi.org/10.5281/zenodo.4034264)（[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)）及 [stelee 的 ONNX 转换版](https://huggingface.co/stelee/piano-transcription-onnx/tree/24c14424609da2cc2c4b16d051365904327dd242)（模型卡标注 MIT）。完整来源及署名见同目录 `THIRD_PARTY_NOTICES.md` 与资源目录 `models/PianoCRNN.txt`、`models/PianoCRNN-MIT.txt`。

素材来源修订与 SHA-256 见`../assets/instruments/sources.json`。各音色库保留原许可或来源说明。

`sfizz` 1.2.3 采用 BSD-2-Clause，静态链接进音频引擎，使用内置解码器方案。`sfizz/` 附对应许可和署名，包括 Abseil、atomic_queue、filesystem、Cephes、SIMDe、st_audiofile、dr_libs、libaiff、WavPack、stb_vorbis、hiir、KISS FFT、Surge Tuning、pugixml、cpuid、spline，以及随源码保留的 Faust／STK 生成代码声明。

## Pi 1.7

MIT License

Copyright (c) 2026 Earendil Inc.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
