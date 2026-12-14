#Requires -Version 7.0
param(
    [Parameter(Mandatory)][string]$Payload,
    [Parameter(Mandatory)][string]$Staging,
    [Parameter(Mandatory)][string]$Compiler,
    [string]$BaseManifest
)
$ErrorActionPreference = 'Stop'
function Read-Inventory([string]$File) {
    $m = Get-Content -LiteralPath $File -Raw -Encoding utf8 | ConvertFrom-Json -Depth 5
    if ($m.architecture -ne 'x64' -or $m.version -notmatch '^\d+\.\d+\.\d+(?:-alpha\.\d+)?$' -or !$m.files.Count) {
        throw '请指定 Windows x64 的 runtime-manifest.json'
    }
    $text = ConvertTo-Json -InputObject $m.files -Depth 5 -Compress
    $hash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($text)))
    $m | Add-Member -NotePropertyName id -NotePropertyValue "$($m.version)-$($hash.Substring(0,16).ToLowerInvariant())"
    return $m
}

$manifest = Join-Path $Payload 'runtime-manifest.json'
$current = Read-Inventory $manifest
$helper = Join-Path $Staging 'Runtime.exe'
$csc = Join-Path $env:SystemRoot 'Microsoft.NET/Framework64/v4.0.30319/csc.exe'
& $csc /nologo /target:winexe /r:System.Web.Extensions.dll /codepage:65001 "/out:$helper" (Join-Path $PSScriptRoot 'Runtime.cs')
if ($LASTEXITCODE) { throw '无法生成独立安装助手' }
$icon = [IO.Path]::GetFullPath("$PSScriptRoot/../../apps/desktop/src-tauri/icons/icon.ico")
$full = "BarStride-Studio-$($current.version)-x64-setup.exe"
$numeric = ($current.version -split '-')[0]
$fullHash = '-'
function Write-Installer([string]$Name, [string]$Folder, [string]$Base) {
    $output = Join-Path $Staging $Name
    & $Compiler /V2 /INPUTCHARSET UTF8 "/DNUMERIC_VERSION=$numeric" "/DAPP_VERSION=$($current.version)" "/DRUNTIME_ID=$($current.id)" "/DBASE_ID=$Base" `
        "/DFULL_NAME=$full" "/DFULL_HASH=$fullHash" "/DHELPER=$helper" "/DPAYLOAD=$Folder" "/DOUTPUT=$output" "/DAPP_ICON=$icon" (Join-Path $PSScriptRoot 'installer.nsi') | Out-Host
    if ($LASTEXITCODE -or !(Test-Path -LiteralPath $output -PathType Leaf)) { throw 'Windows 安装包编译失败' }
    [PSCustomObject]@{ Name=$Name; Hash=(Get-FileHash -LiteralPath $output).Hash.ToLowerInvariant() }
}

if ($BaseManifest) {
    $base = Read-Inventory $BaseManifest
    if ($base.id -ne $current.id) {
        $delta = Join-Path $Staging 'delta'
        $null = New-Item -ItemType Directory -Path $delta
        Copy-Item -LiteralPath $manifest -Destination $delta
        $known = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
        foreach ($f in $base.files) { $known.Add($f.path, $f.sha256) }
        $reused = 0
        foreach ($f in $current.files) {
            if ($known[$f.path] -eq $f.sha256) { $reused++; continue }
            $dest = Join-Path $delta $f.path
            $null = [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($dest))
            Copy-Item -LiteralPath (Join-Path $Payload $f.path) -Destination $dest
        }
        Write-Host "增量基线 $($base.id)，复用 $reused 个文件"
    }
}
$release = Write-Installer $full $Payload '-'
$release
if ($delta) {
    $fullHash = $release.Hash
    Write-Installer "BarStride-$($base.id)-to-$($current.id)-x64-update.exe" $delta $base.id
}
