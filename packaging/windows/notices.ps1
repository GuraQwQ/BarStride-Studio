#Requires -Version 7.0
param([string]$Root, [string]$Licenses, [string]$Compiler)
$ErrorActionPreference = 'Stop'
Copy-Item "$PSScriptRoot/GPL-3.0.txt" $Licenses
Copy-Item (Join-Path (Split-Path $Compiler) 'COPYING') "$Licenses/NSIS-COPYING.txt"
$entries = [Collections.Generic.List[string]]::new()
function Add-Notices($name, $dir) {
    $entries.Add("=== $name ===")
    $files = @(Get-ChildItem -LiteralPath $dir -File | Where-Object Name -Match '^(licen[cs]e|copying|notice|unlicense)([._-]|$)' | Sort-Object Name)
    foreach ($file in $files) { $entries.Add([IO.File]::ReadAllText($file.FullName)) }
    if (!$files) {
        # 部分发布包仅在上游仓库提供许可，补充署名并引用同包内的完整条款。
        switch -Regex ($name) {
            '^webview2-com' { $entries.Add('Copyright (c) 2021 Bill Avery. MIT (see THIRD-PARTY-NOTICES.md).') }
            '^selectors ' { $entries.Add('MPL-2.0 (see symphonia-LICENSE.txt).') }
            '^(is-reference|locate-character) ' { $entries.Add('Rich Harris. MIT (see THIRD-PARTY-NOTICES.md).') }
            '^proxy-agent-negotiate ' { $entries.Add('Nathan Rajlich. MIT (see THIRD-PARTY-NOTICES.md).') }
            '^standardwebhooks ' { $entries.Add('Standard Webhooks. MIT (see THIRD-PARTY-NOTICES.md).') }
            '^data-uri-to-buffer ' { $entries.Add([IO.File]::ReadAllText("$dir/README.md")) }
            '^@earendil-works/' { $entries.Add('See THIRD-PARTY-NOTICES.md, Pi 1.7.') }
            '^@aws-sdk/' { $entries.Add('Amazon Web Services. Apache-2.0 (see JUCE-sheenbidi.txt).') }
            default { throw "缺少许可文件，请复核 $name" }
        }
    }
}
# 桌面依赖图包含工程核心。合并 CLI 专属依赖，按名称与实际版本去重。
$packages = foreach ($manifest in 'Cargo.toml','apps/desktop/src-tauri/Cargo.toml') {
    $metadata = cargo metadata --format-version 1 --locked --offline --filter-platform x86_64-pc-windows-msvc --manifest-path "$Root/$manifest" | ConvertFrom-Json -Depth 100
    if ($LASTEXITCODE) { throw "无法读取 $manifest 依赖" }
    $metadata.packages | Where-Object source
}
foreach ($p in $packages | Sort-Object id -Unique) {
    Add-Notices "$($p.name) $($p.version) $($p.license)" (Split-Path $p.manifest_path)
}
foreach ($dir in 'apps/desktop','agent') {
    $lock = Get-Content "$Root/$dir/package-lock.json" -Raw | ConvertFrom-Json -AsHashtable
    foreach ($key in $lock.packages.Keys) {
        $p = $lock.packages[$key]
        if (!$key -or $p.dev -or !(Test-Path -LiteralPath "$Root/$dir/$key")) { continue }
        Add-Notices "$($key.Split('node_modules/')[-1]) $($p.version) $($p.license)" "$Root/$dir/$key"
    }
}
[IO.File]::WriteAllLines("$Licenses/dependencies.txt", $entries)
foreach ($file in 'juce_audio_formats/codecs/flac/Flac Licence.txt','juce_audio_formats/codecs/oggvorbis/Ogg Vorbis Licence.txt',
    'juce_graphics/image_formats/jpglib/README','juce_graphics/image_formats/pnglib/LICENSE','juce_core/zip/zlib/README',
    'juce_graphics/fonts/harfbuzz/COPYING','juce_graphics/unicode/sheenbidi/LICENSE') {
    $name = $file.Split('/')[-2]
    Copy-Item -LiteralPath "$Root/.barstride/tracktion/modules/juce/modules/$file" -Destination "$Licenses/JUCE-$name.txt"
}
