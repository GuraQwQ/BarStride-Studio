param([Parameter(Mandatory)][string]$Cache, [switch]$Clean, [switch]$CoreOnly)

$ErrorActionPreference = 'Stop'
$Cache = [IO.Path]::GetFullPath($Cache)
if ([IO.Path]::GetPathRoot($Cache) -ieq 'C:\') { throw '请在非 C 盘准备内置音色。' }
$source = Join-Path (Split-Path -Parent $PSScriptRoot) 'assets/instruments'
$manifest = Get-Content -LiteralPath (Join-Path $source 'sources.json') -Raw -Encoding utf8 | ConvertFrom-Json
$downloadRoot = Join-Path $Cache 'instrument-cache'
$instrumentRoot = Join-Path $Cache 'instruments'
$engineRoot = Join-Path $Cache "sfizz-$($manifest.engine.version)"
$null = New-Item -ItemType Directory -Path $Cache -Force
$lock = [IO.File]::Open((Join-Path $Cache 'instruments.lock'), 'OpenOrCreate', 'ReadWrite', 'None')
try {
    if ($Clean) {
        foreach ($folder in @($downloadRoot, $instrumentRoot, $engineRoot, (Join-Path $Cache 'instrument-staging'))) {
            if ((Split-Path -Parent ([IO.Path]::GetFullPath($folder))) -ieq $Cache -and (Test-Path -LiteralPath $folder)) {
                $item = Get-Item -LiteralPath $folder -Force
                if ($item.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) { throw "音色缓存路径是链接：$folder" }
                [IO.Directory]::Delete($item.FullName, $true)
            }
        }
        return
    }

    $cmake = (Get-Command cmake -ErrorAction SilentlyContinue).Source
    if (!$cmake) { $cmake = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../.barstride/cmake-3.31.12-windows-x86_64/bin/cmake.exe')) }
    if (!(Test-Path -LiteralPath $cmake -PathType Leaf)) { throw '解包音色需要 CMake。' }
    $null = New-Item -ItemType Directory -Path $downloadRoot, $instrumentRoot -Force
    $studioStaging = Join-Path $Cache 'instrument-staging'
    if (Test-Path -LiteralPath $studioStaging) {
        $item = Get-Item -LiteralPath $studioStaging -Force
        if ($item.Parent.FullName -ieq $Cache -and !$item.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) {
            [IO.Directory]::Delete($item.FullName, $true)
        }
    }
    $ProgressPreference = 'SilentlyContinue'

    function Test-Hash($Path, $Sha256) {
        (Test-Path -LiteralPath $Path -PathType Leaf) -and (Get-FileHash -LiteralPath $Path).Hash -ieq $Sha256
    }

    function Install-File($Url, $Sha256, $Destination) {
        if (Test-Hash $Destination $Sha256) { return }
        $null = New-Item -ItemType Directory -Path (Split-Path -Parent $Destination) -Force
        $part = "$Destination.part"
        Invoke-WebRequest -Uri $Url -OutFile $part -TimeoutSec 120 -MaximumRetryCount 2 -RetryIntervalSec 2
        if (!(Test-Hash $part $Sha256)) { throw "文件 SHA-256 核验失败：$Url" }
        [IO.File]::Move($part, $Destination, $true)
    }

    function Install-Archive($Item, $Destination, $FileName, $Folder, $Entry, [string[]]$Patches = @()) {
        $patchKey = ($Patches | ForEach-Object { (Get-FileHash -LiteralPath $_).Hash }) -join '-'
        $receipt = Join-Path $Destination '.barstride-archive.json'
        if (Test-Path -LiteralPath $receipt -PathType Leaf) {
            try { $installed = Get-Content -LiteralPath $receipt -Raw -Encoding utf8 | ConvertFrom-Json } catch { $installed = $null }
            if ($installed.archive -eq $Item.sha256 -and (!$Patches -or $installed.patches -eq $patchKey) -and (Test-Path -LiteralPath (Join-Path $Destination $Entry) -PathType Leaf)) {
                $ready = $true
                foreach ($file in $installed.files) {
                    if (!(Test-Hash (Join-Path $Destination $file.path) $file.sha256)) { $ready = $false; break }
                }
                if ($ready -and $installed.files.Count -gt 0) { return }
            }
        }
        $archive = Join-Path $downloadRoot $FileName
        Install-File $Item.url $Item.sha256 $archive
        $staging = Join-Path $Cache 'instrument-staging'
        $null = New-Item -ItemType Directory -Path $staging -Force
        Push-Location $staging
        try {
            & $cmake -E tar xf $archive
            if ($LASTEXITCODE) { throw "无法解包：$archive" }
        } finally { Pop-Location }
        $content = Join-Path $staging $Folder
        if (!(Test-Path -LiteralPath (Join-Path $content $Entry) -PathType Leaf)) { throw "未找到音色入口：$Entry" }
        # 清单记录应用补丁后的文件，后续安装和打包才能复用同一份输入。
        foreach ($patch in $Patches) {
            git -C $content apply --ignore-space-change $patch
            if ($LASTEXITCODE) { throw "无法准备采样器补丁：$patch" }
        }
        $files = @(Get-ChildItem -LiteralPath $content -File -Recurse | Sort-Object FullName | ForEach-Object {
            $relative = [IO.Path]::GetRelativePath($content, $_.FullName)
            $target = Join-Path $Destination $relative
            $null = New-Item -ItemType Directory -Path (Split-Path -Parent $target) -Force
            $hash = (Get-FileHash -LiteralPath $_.FullName).Hash
            if (!(Test-Hash $target $hash)) { [IO.File]::Move($_.FullName, $target, $true) }
            @{path = $relative; sha256 = $hash}
        })
        @{archive = $Item.sha256; patches = $patchKey; files = $files} | ConvertTo-Json -Depth 4 -Compress | Set-Content -LiteralPath "$receipt.part" -Encoding utf8NoBOM
        [IO.File]::Move("$receipt.part", $receipt, $true)
        $resolved = (Resolve-Path -LiteralPath $staging).ProviderPath
        if ((Split-Path -Parent $resolved) -ieq $Cache -and (Split-Path -Leaf $resolved) -eq 'instrument-staging') {
            [IO.Directory]::Delete($resolved, $true)
        }
    }

    $sfizzPatches = 'sfizz-pads','sfizz-cycle','sfizz-windows-utf8' | ForEach-Object { Join-Path $PSScriptRoot "$_.patch" }
    Install-Archive $manifest.engine $engineRoot "sfizz-$($manifest.engine.version).tar.gz" "sfizz-$($manifest.engine.version)" 'src/sfizz.h' $sfizzPatches
    foreach ($item in $manifest.archives) {
        Install-Archive $item (Join-Path $instrumentRoot $item.id) "$($item.id).7z" $item.folder $item.entry
    }

    # 每个下载文件单独校验和替换，部分完成后直接续装。
    $banks = if ($CoreOnly) { 'drums' } else { 'drums', 'violin' }
    foreach ($bank in $banks) {
        foreach ($file in $manifest.$bank) {
            Install-File $file.url $file.sha256 (Join-Path $instrumentRoot "$bank/$($file.path)")
        }
    }
    if (!$CoreOnly) {
        foreach ($file in (Get-Content -LiteralPath (Join-Path $source 'expansion.json') -Raw -Encoding utf8 | ConvertFrom-Json)) {
            Install-File $file.url $file.sha256 (Join-Path $instrumentRoot $file.path)
        }
    }
    function Update-Mapping($Text, $Pattern, $Value) {
        if ([regex]::Matches($Text, $Pattern).Count -ne 1) { throw "上游音色入口与已核验版本不符：$Pattern" }
        [regex]::Replace($Text, $Pattern, $Value, 1)
    }

    $piano = [IO.File]::ReadAllText((Join-Path $instrumentRoot 'piano/UprightPianoKW-20220221.sfz'))
    $bass = [IO.File]::ReadAllText((Join-Path $instrumentRoot 'bass/FingerBassYR 20190930.sfz'))
    # 弱音踏板压低音量及中高频谐波，保留钢琴原有力度层与逐采样滤波。
    $mappings = @{
        piano = Update-Mapping $piano '(?m)^<global>' "<global>`n volume_oncc67=-4 eq3_freq=3300 eq3_bw=2.5 eq3_gain_oncc67=-8"
        electricBass = Update-Mapping $bass '\blokey=39 hikey=45\b' 'lokey=39 hikey=60'
        acousticDrums = [IO.File]::ReadAllText((Join-Path $source 'virtuosity.sfz'))
    }

    foreach ($sfz in Get-ChildItem -LiteralPath (Join-Path $source 'expansion') -Filter '*.sfz') {
        $mappings[$sfz.BaseName] = [IO.File]::ReadAllText($sfz.FullName)
    }
    foreach ($line in Get-Content -LiteralPath (Join-Path $source 'factory_sfz.inc') -Encoding utf8) {
        if ($line -notmatch '^BARSTRIDE_SFZ\((\w+), (\w+), "([^"]+)", (\d+)\)$') { throw "无效的内置音色入口：$line" }
        $bank = $Matches[1]
        if ($CoreOnly -and $bank -notin @('piano','electricBass','classicalGuitar','acousticDrums')) { continue }
        $entry = Join-Path $instrumentRoot $Matches[3]
        $expected = [int]$Matches[4]
        $replace = $mappings.ContainsKey($bank)
        $text = if ($replace) { $mappings[$bank] } else { [IO.File]::ReadAllText($entry) }
        $samples = @([regex]::Matches($text, '(?m)\bsample=([^\r\n]+)') | ForEach-Object { $_.Groups[1].Value.Trim() } | Sort-Object -Unique)
        if ($samples.Count -ne $expected) { throw "音色样本数与目录不符：$entry" }
        $relative = [regex]::Match($text, '(?m)^\s*default_path=([^\r\n]+)').Groups[1].Value.Trim()
        $entryFolder = Split-Path -Parent $entry
        if ($relative) { $entryFolder = Join-Path $entryFolder $relative }
        foreach ($sample in $samples) {
            if (!(Test-Path -LiteralPath (Join-Path $entryFolder $sample) -PathType Leaf)) { throw "缺少音色样本：$sample" }
        }
        if ($replace -and (!(Test-Path -LiteralPath $entry -PathType Leaf) -or [IO.File]::ReadAllText($entry) -cne $text)) {
            [IO.File]::WriteAllText("$entry.part", $text)
            [IO.File]::Move("$entry.part", $entry, $true)
        }
    }
    Write-Output "sfizz 与内置声学音色已就绪：$instrumentRoot"
} finally { $lock.Dispose() }
