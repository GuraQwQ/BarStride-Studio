#Requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$DesktopExe,
    [Parameter(Mandatory)][string]$AudioDll,
    [Parameter(Mandatory)][string]$CliExe,
    [string]$BaseManifest
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$cache = [IO.Path]::GetFullPath((Join-Path $root '.barstride/packaging'))
if ([IO.Path]::GetPathRoot($cache) -ieq 'C:\') { throw '请在非 C 盘工作区构建安装包。' }
$env:TEMP = $env:TMP = $cache
$env:CARGO_HOME = Join-Path $root '.barstride/cargo'
# 发行号取自 Rust 内核。Tauri 自动使用桌面包版本，两个 Cargo 包必须同步。
function Get-PackageVersion([string]$Manifest) {
    $data = cargo metadata --locked --offline --no-deps --format-version 1 --manifest-path (Join-Path $root $Manifest) | ConvertFrom-Json
    if ($LASTEXITCODE -or $data.packages.Count -ne 1 -or !$data.packages[0].version) { throw "无法读取版本 $Manifest" }
    return $data.packages[0].version
}
$version = Get-PackageVersion 'Cargo.toml'
if ((Get-PackageVersion 'apps/desktop/src-tauri/Cargo.toml') -cne $version) { throw '内核和桌面版本不一致。' }
$node = (Get-Command node -ErrorAction Stop).Source
$nodeInfo = & $node -p 'JSON.stringify({version:process.versions.node,arch:process.arch,platform:process.platform})' | ConvertFrom-Json
if ($LASTEXITCODE -or $nodeInfo.platform -ne 'win32' -or $nodeInfo.arch -ne 'x64' -or [version]$nodeInfo.version -lt [version]'22.19.0') {
    throw '构建安装包需要 Windows x64 Node 22.19 或更新版本。'
}
$nodeLicense = Join-Path (Split-Path -Parent $node) 'LICENSE'
if (!(Test-Path -LiteralPath $nodeLicense -PathType Leaf)) { throw '请选用带同版本 LICENSE 的 Node 官方 Windows x64 分发。' }

$sourceAgent = Join-Path $root 'agent'
$agentPackage = Get-Content -LiteralPath (Join-Path $sourceAgent 'package.json') -Raw -Encoding utf8 | ConvertFrom-Json
$agentLock = Get-Content -LiteralPath (Join-Path $sourceAgent 'package-lock.json') -Raw -Encoding utf8 | ConvertFrom-Json -AsHashtable
foreach ($name in $agentPackage.dependencies.PSObject.Properties.Name) {
    $installedPath = Join-Path $sourceAgent "node_modules/$name/package.json"
    $expected = $agentLock.packages["node_modules/$name"].version
    if (!(Test-Path -LiteralPath $installedPath -PathType Leaf) -or !$expected -or
        (Get-Content -LiteralPath $installedPath -Raw -Encoding utf8 | ConvertFrom-Json).version -ne $expected) {
        throw "请运行 install.ps1 -AgentOnly 获取锁定的 $name。"
    }
}
$toolset = $env:VCToolsRedistDir
if (!$toolset) { throw '需要从 studio.ps1 加载 Visual Studio x64 构建环境。' }
$crt = Join-Path $toolset 'x64/Microsoft.VC143.CRT'
$stdout = & (Get-Command dumpbin.exe -ErrorAction Stop).Source /dependents $AudioDll
if ($LASTEXITCODE) { throw '无法识别音频引擎 DLL 依赖。' }
$crtFiles = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
foreach ($line in $stdout) {
    if ($line.Trim() -match '^(MSVCP|VCRUNTIME|CONCRT)[A-Z0-9_]*\.dll$') {
        $null = $crtFiles.Add($line.Trim().ToLowerInvariant())
    }
}

$null = New-Item -ItemType Directory -Path $cache -Force
$staging = ([IO.Directory]::CreateTempSubdirectory('barstride-package-')).FullName
try {
    $payload = Join-Path $staging 'payload'
    $agent = Join-Path $payload 'agent'
    $licenses = Join-Path $payload 'licenses'
    $null = New-Item -ItemType Directory -Path $agent, $licenses -Force
    Copy-Item -LiteralPath $DesktopExe -Destination (Join-Path $payload 'barstride-desktop.exe')
    Copy-Item -LiteralPath (Join-Path $root 'apps/desktop/src-tauri/icons/project.ico') -Destination $payload
    Copy-Item -LiteralPath $AudioDll -Destination (Join-Path $payload 'music_agent_engine.dll')
    Copy-Item -LiteralPath $CliExe -Destination (Join-Path $payload 'barstride.exe')
    foreach ($name in $crtFiles) { Copy-Item -LiteralPath (Join-Path $crt $name) -Destination $payload }
    Copy-Item -LiteralPath $node -Destination (Join-Path $agent 'node.exe')
    Copy-Item -LiteralPath $nodeLicense -Destination (Join-Path $licenses 'Node-LICENSE.txt')
    Get-ChildItem -LiteralPath $sourceAgent -File -Filter '*.mjs' | Copy-Item -Destination $agent
    Copy-Item -LiteralPath (Join-Path $sourceAgent 'skills') -Destination $agent -Recurse
    # 锁定依赖的运行入口均为 JS。保留动态导入、二进制及许可，升级依赖时复核入口。
    $dependencies = Join-Path $sourceAgent 'node_modules'
    $targetModules = Join-Path $agent 'node_modules'
    & robocopy.exe $dependencies $targetModules /E /XJ /R:2 /W:1 /NFL /NDL /NJH /NJS /NP /XD .bin /XF .barstride-lock .package-lock.json *.map *.ts *.d.mts *.d.cts *.tsbuildinfo | Out-Null
    if ($LASTEXITCODE -ge 8) { throw "复制 Agent 依赖失败，代码 $LASTEXITCODE" }
    Push-Location $agent
    try {
        & $node --input-type=module -e "await Promise.all(['@earendil-works/pi-agent-core','@earendil-works/pi-ai','yaml','openai','@anthropic-ai/sdk','@google/genai'].map(p=>import(p)))"
        if ($LASTEXITCODE) { throw '发行版 Agent 缺少运行依赖' }
    } finally { Pop-Location }

    $tracktion = Join-Path $root '.barstride/tracktion'
    $tracktionRevision = git -C $tracktion rev-parse --verify HEAD
    if ($LASTEXITCODE) { throw '无法核对 Tracktion 构建来源。' }
    $juceRevision = git -C (Join-Path $tracktion 'modules/juce') rev-parse --verify HEAD
    if ($LASTEXITCODE) { throw '无法核对 JUCE 构建来源。' }
    Copy-Item -LiteralPath (Join-Path $root 'LICENSE') -Destination (Join-Path $licenses 'AGPL-3.0.txt')
    Copy-Item -LiteralPath (Join-Path $root 'THIRD_PARTY_NOTICES.md') -Destination $licenses
    Copy-Item -LiteralPath (Join-Path $tracktion 'LICENSE.md') -Destination (Join-Path $licenses 'Tracktion-LICENSE.md')
    Copy-Item -LiteralPath (Join-Path $tracktion 'modules/juce/LICENSE.md') -Destination (Join-Path $licenses 'JUCE-LICENSE.md')
    $sdk = Join-Path $root '.barstride/vst3sdk'
    $sdkRevision = git -C $sdk rev-parse --verify HEAD
    if ($LASTEXITCODE) { throw '无法核对 VST3 SDK 构建来源。' }
    Copy-Item -LiteralPath (Join-Path $sdk 'LICENSE.txt') -Destination (Join-Path $licenses 'VST3-SDK-LICENSE.txt')
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'THIRD-PARTY-NOTICES.md') -Destination $licenses
    $signalsmith = Join-Path $root '.barstride/signalsmith'
    foreach ($component in 'stretch', 'signalsmith-linear') {
        $name = if ($component -eq 'stretch') { 'signalsmith-stretch' } else { $component }
        Copy-Item -LiteralPath (Join-Path $signalsmith "$component/LICENSE.txt") -Destination (Join-Path $licenses "$name-LICENSE.txt")
    }
    $metadata = cargo metadata --format-version 1 --locked --offline --filter-platform x86_64-pc-windows-msvc --manifest-path (Join-Path $root 'Cargo.toml') | ConvertFrom-Json -Depth 100
    if ($LASTEXITCODE) { throw '无法核对音频 Rust 依赖来源。' }
    foreach ($package in $metadata.packages | Where-Object { $_.name -match '^(pitch-estimate|realfft|rustfft|symphonia(?:-.+)?)$' }) {
        $license = if ($package.name -eq 'rustfft') { 'LICENSE-MIT' } else { 'LICENSE' }
        Copy-Item -LiteralPath (Join-Path (Split-Path -Parent $package.manifest_path) $license) -Destination (Join-Path $licenses "$($package.name)-LICENSE.txt")
    }
    $assetSource = Join-Path $root 'assets/instruments'
    $soundSources = Get-Content -LiteralPath (Join-Path $assetSource 'sources.json') -Raw -Encoding utf8 | ConvertFrom-Json
    $sfizz = Join-Path $root ".barstride/sfizz-$($soundSources.engine.version)"
    $sfizzLicenses = Join-Path $licenses 'sfizz'
    $null = New-Item -ItemType Directory -Path $sfizzLicenses -Force
    foreach ($relative in @(
        'LICENSE', 'AUTHORS.md', 'README.md', 'external/abseil-cpp/LICENSE', 'external/atomic_queue/LICENSE',
        'external/filesystem/LICENSE', 'external/cephes/LICENSE.txt', 'external/simde/COPYING',
        'external/st_audiofile/LICENSE.md', 'external/st_audiofile/thirdparty/dr_libs/LICENSE',
        'external/st_audiofile/thirdparty/libaiff/LICENSE', 'external/st_audiofile/thirdparty/wavpack/COPYING',
        'external/st_audiofile/thirdparty/stb_vorbis/LICENSE', 'src/external/hiir/license.txt',
        'src/external/kiss_fft/COPYING', 'src/external/tunings/LICENSE.md', 'src/external/pugixml/LICENSE.md',
        'src/external/cpuid/LICENSE.rst', 'src/external/cpuid/platform/LICENSE.rst', 'src/external/spline/LICENSE'
    )) {
        $target = Join-Path $sfizzLicenses $relative
        $null = New-Item -ItemType Directory -Path (Split-Path -Parent $target) -Force
        Copy-Item -LiteralPath (Join-Path $sfizz $relative) -Destination $target
    }
    Get-ChildItem -LiteralPath (Join-Path $sfizz 'src/sfizz/effects/impl') -File -Filter 'Resonant*.h' | ForEach-Object {
        Copy-Item -LiteralPath $_.FullName -Destination $sfizzLicenses
    }
    $factory = Join-Path $root '.barstride/instruments'
    # 仅内置离线基础音色。扩展包按需下载到版本目录以外的 data。
    $resources = Join-Path $payload 'assets/instruments'
    $null = New-Item -ItemType Directory -Path $resources -Force
    foreach ($entry in 'packs.json','surge-files.json','factory_sfz.inc','expansion','expansion.json','sources.json') {
        Copy-Item -LiteralPath (Join-Path $assetSource $entry) -Destination $resources -Recurse
    }
    foreach ($bank in 'piano','bass','guitar','drums') {
        $soundBank = Join-Path $factory $bank
        $targetBank = Join-Path $payload "instruments/$bank"
        $null = New-Item -ItemType Directory -Path $targetBank -Force
        Get-ChildItem -LiteralPath $soundBank | Where-Object Name -ne '.barstride-archive.json' | Copy-Item -Destination $targetBank -Recurse
    }

    & $node (Join-Path $agent 'resources.mjs') list $cache | Out-Null
    if ($LASTEXITCODE) { throw '资源清单读取失败' }
    $compiler = & (Join-Path $root 'install.ps1') -PackagingOnly
    & "$PSScriptRoot/notices.ps1" -Root $root -Licenses $licenses -Compiler $compiler
    $inventory = [ordered]@{
        version = $version
        architecture = 'x64'
        node = $nodeInfo.version
        pi = $agentPackage.dependencies.'@earendil-works/pi-agent-core'
        tracktion = $tracktionRevision
        vst3sdk = $sdkRevision
        juce = $juceRevision
        sfizz = $soundSources.engine.version
        files = @(Get-ChildItem -LiteralPath $payload -File -Recurse -Force | Sort-Object FullName | ForEach-Object {
            $file = $_.FullName
            $inputFile = [IO.File]::OpenRead($file)
            try {
                [ordered]@{
                    path = [IO.Path]::GetRelativePath($payload, $file).Replace('\', '/')
                    sha256 = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($inputFile)).ToLowerInvariant()
                }
            } finally {
                $inputFile.Dispose()
            }
        })
    }
    $inventoryText = $inventory | ConvertTo-Json -Depth 5 -Compress
    $manifest = Join-Path $payload 'runtime-manifest.json'
    [IO.File]::WriteAllText($manifest, $inventoryText)

    $payloadBytes = (Get-ChildItem -LiteralPath $payload -File -Recurse -Force | Measure-Object Length -Sum).Sum
    Write-Host "发行内容共 $payloadBytes 字节"
    $last = Join-Path $cache 'runtime-manifest.json'
    if (!$BaseManifest -and (Test-Path -LiteralPath $last)) { $BaseManifest = $last }
    $artifacts = @(& "$PSScriptRoot/emit.ps1" -Payload $payload -Staging $staging -Compiler $compiler -BaseManifest $BaseManifest)
    $sums = foreach ($item in $artifacts) {
        $dest = Join-Path $cache $item.Name
        [IO.File]::Move((Join-Path $staging $item.Name), $dest, $true)
        Write-Host $dest
        "$($item.Hash)  $($item.Name)"
    }
    $shaTemp = Join-Path $staging 'SHA256SUMS'
    [IO.File]::WriteAllLines($shaTemp, [string[]]$sums)
    [IO.File]::Move($shaTemp, (Join-Path $cache 'SHA256SUMS'), $true)
    [IO.File]::Move($manifest, $last, $true)
} finally {
    if ((Split-Path -Parent $staging) -ieq $cache -and (Split-Path -Leaf $staging).StartsWith('barstride-package-')) {
        Remove-Item -LiteralPath $staging -Recurse -Force
    }
}
