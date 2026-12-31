# 第三方代码声明

音频宿主使用 [Steinberg VST3 SDK 3.8.1 build 84](https://github.com/steinbergmedia/vst3sdk/tree/v3.8.1_build_84) 的 base、pluginterfaces 和 public.sdk。Copyright (c) 2026 Steinberg Media Technologies GmbH，[MIT 许可](https://github.com/steinbergmedia/vst3sdk/blob/v3.8.1_build_84/LICENSE.txt)全文随安装包提供（VST3-SDK-LICENSE.txt）。

`src/studio/music.rs` 的和弦进行分栏、节奏格展开、编排交界声部匹配和音阶内模进改编自 [Muser](https://github.com/claw-works/muser/tree/460779bb713db076d40f216cfc914f35222af649) 的 `chord::progression`、`chordal_notes`、`voice`、`sequence_scale` 和 `scale_step`。所用代码采用 MIT 许可。

```text
MIT License

Copyright (c) 2026 muser contributors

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
```

## 按需下载的本地音乐分析模型

模型与推理库不随基础安装器分发。安装或修复时校验 [下载清单](agent/models.mjs) 中的版本与 SHA-256。资源目录 `models/` 保留各自的许可与声明。

- [Basic Pitch ICASSP 2022](https://github.com/spotify/basic-pitch/tree/fa5997af0a8210982619003269994a1be25eddf3)，Spotify AB，Apache-2.0，随附 BasicPitch.txt。
- [High-resolution Piano Transcription with Pedals](https://arxiv.org/abs/2010.01815)，Qiuqiang Kong、Bochen Li、Xuchen Song、Yuan Wan、Yuxuan Wang，2020 年。Qiuqiang Kong 发布的[原始权重](https://doi.org/10.5281/zenodo.4034264)采用 [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)。stelee 从 [Genius-Society 的副本](https://huggingface.co/Genius-Society/piano_trans)转换为 [ONNX](https://huggingface.co/stelee/piano-transcription-onnx/tree/24c14424609da2cc2c4b16d051365904327dd242)，模型卡标注 MIT。BarStride 按需下载未修改的转换版，解码参考 [piano_transcription_inference](https://github.com/qiuqiangkong/piano_transcription_inference/tree/566057930a8423aa31b91296e7002c513269446d)。随附 PianoCRNN.txt 及 PianoCRNN-MIT.txt。
- [HTDemucs 6s ONNX](https://huggingface.co/smank/htdemucs-onnx/tree/fb1fd25aa6260c253d86bbb4aa26b73aebc79f10)，上游 [Meta Demucs](https://github.com/facebookresearch/demucs) 和 [Mixxx 的 ONNX 导出](https://github.com/mixxxdj/demucs)，模型发布者标注 MIT，随附 Demucs.txt。
- [ONNX Runtime 1.22.0](https://github.com/microsoft/onnxruntime/tree/v1.22.0)，Microsoft，MIT，随附 MIT.txt 及 NOTICE.txt。可选模型共用 Windows x64 CPU 运行库。
