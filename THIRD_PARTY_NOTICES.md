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
