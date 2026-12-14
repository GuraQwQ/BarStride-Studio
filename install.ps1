param([switch]$AgentOnly, [switch]$AudioOnly, [switch]$DesktopOnly, [switch]$PackagingOnly,
      [switch]$SurgeOnly, [switch]$InstrumentsOnly, [switch]$CleanInstruments, [switch]$CleanSignalsmith)

$ErrorActionPreference = 'Stop'
$cache = Join-Path $PSScriptRoot '.barstride'
if ($PackagingOnly -and [IO.Path]::GetPathRoot($cache) -ieq 'C:\') {
    throw '请在非 C 盘工作区准备打包工具。'
}
$null = New-Item -ItemType Directory -Path $cache -Force
$env:TEMP = $cache
$env:TMP = $cache

if ($SurgeOnly) {
    if ($PSBoundParameters.Count -ne 1) { throw '请单独安装 Surge XT。' }
    # 版本与校验值由音频宿主维护者随 FXP、参数 ID 与状态回归一起更新。
    $node = if ($env:BARSTRIDE_NODE) { $env:BARSTRIDE_NODE } else { (Get-Command node -ErrorAction Stop).Source }
    & $node (Join-Path $PSScriptRoot 'agent/resources.mjs') install $cache surge
    if ($LASTEXITCODE) { throw 'Surge XT 安装失败' }
    return
}

if ($CleanSignalsmith) {
    if ($AudioOnly -or $AgentOnly -or $DesktopOnly -or $PackagingOnly -or $InstrumentsOnly -or $CleanInstruments) {
        throw '请单独清理 Signalsmith 缓存。'
    }
    & (Join-Path $PSScriptRoot 'cmake/install-signalsmith.ps1') -Cache $cache -Clean
    return
}

if ($InstrumentsOnly -or $CleanInstruments) {
    if ($AgentOnly -or $AudioOnly -or $DesktopOnly -or $PackagingOnly -or ($InstrumentsOnly -and $CleanInstruments)) {
        throw '音色安装或清理须单独执行。'
    }
    & (Join-Path $PSScriptRoot 'cmake/install-instruments.ps1') -Cache $cache -Clean:$CleanInstruments
    return
}

if ($PackagingOnly) {
    if ($AudioOnly -or $AgentOnly -or $DesktopOnly) { throw '请单独使用 -PackagingOnly。' }
    if ($env:BARSTRIDE_NSIS) {
        $compiler = (Resolve-Path -LiteralPath $env:BARSTRIDE_NSIS).Path
        if (!(Test-Path -LiteralPath $compiler -PathType Leaf)) { throw 'BARSTRIDE_NSIS 须指向 makensis.exe。' }
        return $compiler
    }
    # 与 Tauri 2.12 的 Windows 打包工具版本对齐。升级时重跑安装、重装及卸载验收。
    $toolRoot = Join-Path $cache 'package-tools'
    $compiler = Join-Path $toolRoot 'nsis-3.13/makensis.exe'
    if (!(Test-Path -LiteralPath (Join-Path $toolRoot 'nsis-3.13.ready') -PathType Leaf) -or
        !(Test-Path -LiteralPath $compiler -PathType Leaf)) {
        $null = New-Item -ItemType Directory -Path $toolRoot -Force
        $archive = Join-Path $toolRoot 'nsis-3.13.zip'
        $sha256 = 'ba63dffc4410ee89193e1cb5a41989991bd77c61068da17e3156d136b7b0b3d8'
        if (!(Test-Path -LiteralPath $archive -PathType Leaf) -or
            (Get-FileHash -LiteralPath $archive).Hash -ine $sha256) {
            Invoke-WebRequest -Uri 'https://github.com/tauri-apps/binary-releases/releases/download/nsis-3.13/nsis-3.13.zip' -OutFile $archive
        }
        if ((Get-FileHash -LiteralPath $archive).Hash -ine $sha256) { throw 'NSIS 压缩包 SHA-256 校验失败。可重新运行安装脚本。' }
        Expand-Archive -LiteralPath $archive -DestinationPath $toolRoot -Force
        if (!(Test-Path -LiteralPath $compiler -PathType Leaf)) { throw '未找到解压后的 NSIS 编译器。' }
        [IO.File]::WriteAllText((Join-Path $toolRoot 'nsis-3.13.ready'), $sha256)
    }
    return $compiler
}

function Install-NodePackages($packageRoot, $requiredPackage) {
    $marker = Join-Path $packageRoot 'node_modules/.barstride-lock'
    $lockHash = (Get-FileHash -LiteralPath (Join-Path $packageRoot 'package-lock.json')).Hash
    if (!(Test-Path -LiteralPath $marker) -or (Get-Content -LiteralPath $marker -Raw).Trim() -ne $lockHash -or
        !(Test-Path -LiteralPath (Join-Path $packageRoot "node_modules/$requiredPackage/package.json"))) {
        $node = if ($env:BARSTRIDE_NODE) { $env:BARSTRIDE_NODE } else { (Get-Command node -ErrorAction Stop).Source }
        $version = (& $node -p 'process.versions.node').Trim()
        if ([version]$version -lt [version]'22.19.0') { throw '需要 Node 22.19 或更新版本。请设置 BARSTRIDE_NODE。' }
        $npm = Join-Path (Split-Path -Parent $node) 'node_modules/npm/bin/npm-cli.js'
        $env:NPM_CONFIG_CACHE = Join-Path $cache 'npm-cache'
        & $node $npm ci --prefix $packageRoot --ignore-scripts --prefer-offline --no-audit --no-fund --registry https://registry.npmjs.org/
        if ($LASTEXITCODE -ne 0) { throw "获取 $requiredPackage 依赖失败，可重新运行 install.ps1" }
        Set-Content -LiteralPath $marker -Value $lockHash -Encoding utf8 -NoNewline
    }
}

if (!$AudioOnly -and !$DesktopOnly) {
    Install-NodePackages (Join-Path $PSScriptRoot 'agent') '@earendil-works/pi-agent-core'
}
if (!$AudioOnly -and !$AgentOnly) {
    Install-NodePackages (Join-Path $PSScriptRoot 'apps/desktop') 'vite'
}
if ($AgentOnly -or $DesktopOnly) { return }

$tracktion = Join-Path $cache 'tracktion'
$repo = 'https://github.com/Tracktion/tracktion_engine.git'
# 固定可复现的音频构建输入，切换版本后需重跑音频与插件验收。
$tracktionCommit = '0a5f4e6a5f53d09c89b414a44386a12df7fa1ec6'
$juceCommit = '19edd538429c93d277bf95b55aaa7e3eb545f951'

if (!(Test-Path -LiteralPath (Join-Path $tracktion '.git'))) {
    git init --quiet $tracktion
    if ($LASTEXITCODE -ne 0) { throw '无法初始化 Tracktion 源码目录' }
}

$head = git -C $tracktion rev-parse --verify --quiet HEAD
if ($LASTEXITCODE -ne 0) {
    git -C $tracktion fetch --quiet --depth 1 $repo $tracktionCommit
    if ($LASTEXITCODE -ne 0) { throw '获取 Tracktion 源码失败，可重新运行 install.ps1' }
    git -C $tracktion switch --quiet --detach $tracktionCommit
    if ($LASTEXITCODE -ne 0) { throw '无法检出 Tracktion 源码' }
} elseif ($head -ne $tracktionCommit) {
    throw '缓存目录内的 Tracktion 修订与构建输入不一致'
}

git -C $tracktion -c 'url.https://github.com/.insteadOf=git@github.com:' submodule update --init --depth 1
if ($LASTEXITCODE -ne 0) { throw '获取配套 JUCE 失败，可重新运行 install.ps1' }
$actualJuce = git -C (Join-Path $tracktion 'modules/juce') rev-parse --verify HEAD
if ($LASTEXITCODE -ne 0 -or $actualJuce -ne $juceCommit) { throw 'JUCE 修订核验失败' }
& (Join-Path $PSScriptRoot 'cmake/install-vst3.ps1') -Cache $cache

Write-Output "音频引擎源码依赖已就绪：$tracktion"
& (Join-Path $PSScriptRoot 'cmake/install-instruments.ps1') -Cache $cache -CoreOnly
& (Join-Path $PSScriptRoot 'cmake/install-signalsmith.ps1') -Cache $cache

$env:CARGO_HOME = Join-Path $cache 'cargo'
$env:CARGO_TARGET_DIR = Join-Path $cache 'rust-build'
cargo fetch --locked --manifest-path (Join-Path $PSScriptRoot 'Cargo.toml')
if ($LASTEXITCODE -ne 0) { throw '获取 Rust 核心依赖失败，可重新运行 install.ps1' }
if (!$AudioOnly) {
    cargo fetch --locked --target x86_64-pc-windows-msvc --manifest-path (Join-Path $PSScriptRoot 'apps/desktop/src-tauri/Cargo.toml')
    if ($LASTEXITCODE -ne 0) { throw '获取 Tauri 依赖失败，可重新运行 install.ps1' }
}
