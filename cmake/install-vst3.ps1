param([Parameter(Mandatory)][string]$Cache)
$ErrorActionPreference = 'Stop'
# 音频宿主维护者在插件回归通过后更新此修订，确保构建与分发许可来自同一版 SDK。
$revision = '3cdf9ca5d1f5b1b21e0a86832aa4abe55607bd96' # v3.8.1_build_84
$sdk = Join-Path $Cache 'vst3sdk'
if (!(Test-Path -LiteralPath (Join-Path $sdk '.git'))) {
    git init -q $sdk
    if ($LASTEXITCODE) { throw '初始化 VST3 SDK 失败' }
}
if (!(git -C $sdk remote get-url origin 2>$null)) {
    git -C $sdk remote add origin https://github.com/steinbergmedia/vst3sdk.git
    if ($LASTEXITCODE) { throw '设置 VST3 SDK 来源失败' }
}
if ((git -C $sdk rev-parse --verify --quiet HEAD) -ne $revision) {
    git -C $sdk fetch --depth 1 origin $revision
    if ($LASTEXITCODE) { throw '获取 VST3 SDK 失败' }
    git -C $sdk checkout -q --detach $revision
    if ($LASTEXITCODE) { throw '切换 VST3 SDK 失败' }
}
git -C $sdk submodule update --init --depth 1 -- base pluginterfaces public.sdk
if ($LASTEXITCODE) { throw '准备 VST3 SDK 子模块失败' }
git -C $sdk diff --quiet HEAD -- base pluginterfaces public.sdk LICENSE.txt
if ($LASTEXITCODE -or (Get-Content -LiteralPath (Join-Path $sdk 'LICENSE.txt') -First 1) -ne 'MIT License') {
    throw 'VST3 SDK 源码或许可核验失败'
}
