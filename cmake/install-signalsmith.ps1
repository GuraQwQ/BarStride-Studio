param([Parameter(Mandatory)][string]$Cache, [switch]$Clean)

$ErrorActionPreference = 'Stop'
$Cache = [IO.Path]::GetFullPath($Cache)
if ([IO.Path]::GetPathRoot($Cache) -ieq 'C:\') { throw '请在非 C 盘准备 Signalsmith 源码。' }
$vendor = Join-Path $Cache 'signalsmith'
$null = New-Item -ItemType Directory -Path $Cache -Force
$lock = [IO.File]::Open((Join-Path $Cache 'signalsmith.lock'), 'OpenOrCreate', 'ReadWrite', 'None')
try {
    if ($Clean) {
        if (Test-Path -LiteralPath $vendor) {
            $item = Get-Item -LiteralPath $vendor -Force
            if ($item.Parent.FullName -ine $Cache -or $item.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) {
                throw 'Signalsmith 缓存路径与工程缓存目录不符。'
            }
            [IO.Directory]::Delete($item.FullName, $true)
        }
        return
    }
    $null = New-Item -ItemType Directory -Path $vendor -Force
    # 固定 Windows 音频构建输入。更新 Stretch 时按上游依赖同步更新 Linear，并重跑 PCM 验收。
    $sources = @(
        @{Repo='signalsmith-stretch'; Commit='a670068d9aeb64913331d5cc29337b19a457a7df'; Directory='stretch';
          Sha256='892FCC9158043DAF3DE6A3BE2D5988436BA840DF8E71AB480731FE8E3B6653AA'; Header='signalsmith-stretch.h'},
        @{Repo='linear'; Commit='de55e6a50ffcf6f8f43f649692d94691c7025151'; Directory='signalsmith-linear';
          Sha256='AEB1ED9A039CE401EB05584EF159D5338B20745B4D054FBC9C3BE5B74ACC9625'; Header='stft.h'}
    )
    foreach ($source in $sources) {
        $target = Join-Path $vendor $source.Directory
        $archive = Join-Path $vendor "$($source.Repo).zip"
        $ready = Join-Path $target '.barstride-source'
        if ((Test-Path -LiteralPath $ready -PathType Leaf) -and
            (Get-Content -LiteralPath $ready -Raw) -eq $source.Commit -and
            (Test-Path -LiteralPath (Join-Path $target $source.Header) -PathType Leaf) -and
            (Test-Path -LiteralPath (Join-Path $target 'LICENSE.txt') -PathType Leaf)) { continue }
        if (!(Test-Path -LiteralPath $archive -PathType Leaf) -or (Get-FileHash -LiteralPath $archive).Hash -ine $source.Sha256) {
            $url = "https://codeload.github.com/Signalsmith-Audio/$($source.Repo)/zip/$($source.Commit)"
            Invoke-WebRequest -Uri $url -OutFile "$archive.part" -TimeoutSec 120 -MaximumRetryCount 2 -RetryIntervalSec 2
            if ((Get-FileHash -LiteralPath "$archive.part").Hash -ine $source.Sha256) { throw "Signalsmith 源码压缩包校验失败：$url" }
            [IO.File]::Move("$archive.part", $archive, $true)
        }
        $zip = [IO.Compression.ZipFile]::OpenRead($archive)
        try {
            foreach ($entry in $zip.Entries) {
                $relative = $entry.FullName.Substring($entry.FullName.IndexOf('/') + 1)
                if ($relative -notmatch '^(?:[a-zA-Z0-9._-]+\.h|LICENSE\.txt|platform/[a-zA-Z0-9._-]+\.h)$') { continue }
                $destination = Join-Path $target $relative
                $null = New-Item -ItemType Directory -Path (Split-Path -Parent $destination) -Force
                [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, "$destination.part", $true)
                [IO.File]::Move("$destination.part", $destination, $true)
            }
        } finally { $zip.Dispose() }
        [IO.File]::WriteAllText("$ready.part", $source.Commit)
        [IO.File]::Move("$ready.part", $ready, $true)
    }
} finally { $lock.Dispose() }
