# Windows x64 本地安装验收

在非 C 盘的项目根目录，用 PowerShell 7 运行 `.\studio.ps1 -BuildInstaller`。构建沿用项目已有的 Rust、CMake、Visual Studio Build Tools、Node x64 和前端依赖。NODE 版本至少为 22.19，若系统有多个版本，用 `BARSTRIDE_NODE` 指定带同版本 LICENSE 的 Windows x64 Node 分发。`install.ps1 -PackagingOnly` 将打包工具准备到工作区，可用 `BARSTRIDE_NSIS` 指定已有的 makensis.exe。

安装助手由系统 .NET Framework 4.x 的 x64 C# 编译器构建。安装包、SHA256SUMS 和运行清单写在 `.barstride/packaging`。运行安装器并选一个非 C 盘目录。自动化验收可用 `/S /D=H:\路径\BarStride Studio`，`/D=` 放在参数最后，目录带空格时也用这个格式。

- 程序及运行资源位于 `versions/<版本及内容标识>`。根目录快捷方式指向最近完成安装的程序。命令行入口 `barstride.exe` 与桌面程序在同一个版本目录。
- 安装器为当前用户注册 `.bar` 工程。已有默认程序时，可在“打开方式”中选择 BarStride Studio。验收时双击带中文和空格的工程路径，核对打开的工程与文件图标。升级后重复检查，卸载旧目录后确认新版本的关联仍有效。
- 工程、WebView2 数据和模型配置存放在安装根目录的 `data`。模型配置位置为 `data/agent.json`，参见项目的 CLI 手册。安装器不携带工作区配置或凭据。
- 安装版使用已存在的系统 WebView2 Runtime。也可将 Fixed Version Runtime 解压到选定的非系统盘目录，并设置 `WEBVIEW2_BROWSER_EXECUTABLE_FOLDER` 后运行。
- 同版本中断可重试安装。卸载按有效版本清单移除哈希一致的文件，保留修改、未登记文件与工作台数据。

## 增量发行与回滚

默认以打包输出目录上一次的 `runtime-manifest.json` 为基线。针对指定旧版本构建时先另存其清单，再执行 `.\studio.ps1 -BuildInstaller -BaseManifest H:\发布\旧版清单.json`。每次生成完整包，有不同基线时另生成对应的 `*-update.exe`。以本次 SHA256SUMS 为准，版本号相同也应核对内容标识。

将更新包指向原安装根目录。安装器在同卷临时目录逐文件复用和校验，成功后切换快捷方式及工程打开命令。请为暂存的新版本预留完整落盘空间。若基线缺失或损坏，可在更新包旁放置同次构建的完整安装器，校验通过后自动回退到完整安装。没有匹配完整包时可直接运行最新完整安装器。诊断见安装根下的 `barstride-install.log`。

- 默认保留当前和上一版本。运行原安装器加 `/ROLLBACK /S /D=H:\BarStride Studio` 可切换回上一版本，先校验全部文件。回滚程序不会回滚工程和数据。
- 确认不再回滚时使用 `/CLEAN /S /D=H:\BarStride Studio` 回收除当前版本外的旧文件。运行中或被占用的版本跳过，关闭后可重试。两种命令均将 `/D=` 放在最后。

出厂音色位于各版本的 `instruments`，由安装清单管理。项目内安装可用 `install.ps1 -InstrumentsOnly`，清理缓存用 `install.ps1 -CleanInstruments`。`BARSTRIDE_INSTRUMENTS` 可指向其他非 C 盘的相同出厂目录。

安装包未签名。自选 NSIS 时请保留 makensis.exe 旁的 COPYING。公开分发前，按 [第三方组件声明](./THIRD-PARTY-NOTICES.md) 核对许可和相应源码交付。自有代码采用 [AGPL-3.0-only](../../LICENSE)。
