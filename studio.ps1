param(
    [switch]$VerifyCore,
    [switch]$Verify,
    [switch]$VerifyAgent,
    [switch]$BuildCli,
    [switch]$BuildInstaller,
    [string]$BaseManifest,
    [string]$Project,
    [string]$Instrument,
    [string]$Effect
)

$ErrorActionPreference = 'Stop'
if ($VerifyCore -and $PSBoundParameters.Count -ne 1) { throw '请单独运行 -VerifyCore' }
if ($BuildCli -and ($Verify -or $VerifyAgent -or $Project -or $Instrument -or $Effect)) {
    throw '单独使用 -BuildCli 构建命令行。'
}
if ($BaseManifest -and !$BuildInstaller) { throw '-BaseManifest 只用于构建安装包。' }
if ($BuildInstaller -and ($BuildCli -or $Verify -or $VerifyAgent -or $Project -or $Instrument -or $Effect)) {
    throw '单独使用 -BuildInstaller 构建 Windows x64 安装包。'
}
if ($BuildInstaller -and [IO.Path]::GetPathRoot($PSScriptRoot) -ieq 'C:\') {
    throw '请在非 C 盘工作区构建安装包。'
}
if (($Verify -or $VerifyAgent) -and (
    !(Test-Path -LiteralPath (Join-Path $PSScriptRoot 'src/studio/verify.rs')) -or
    !(Test-Path -LiteralPath (Join-Path $PSScriptRoot 'fixtures/two-notes.xml')))) {
    throw '运行验收需要工作区内的本地验收脚本和夹具。'
}
if ($Project) { $Project = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Project) }
$cache = Join-Path $PSScriptRoot '.barstride'
$null = New-Item -ItemType Directory -Path $cache -Force
$build = Join-Path $cache 'build'
$env:CARGO_HOME = Join-Path $cache 'cargo'
$env:CARGO_TARGET_DIR = Join-Path $cache 'rust-build'
$env:TEMP = $cache
$env:TMP = $cache
$env:BARSTRIDE_AGENT_ENTRY = Join-Path $PSScriptRoot 'agent/worker.mjs'
$agentConfig = if ($env:BARSTRIDE_AGENT_CONFIG) {
    [IO.Path]::GetFullPath($env:BARSTRIDE_AGENT_CONFIG, $PSScriptRoot)
} else { Join-Path $cache 'agent.json' }
if (!$VerifyCore -and (Test-Path -LiteralPath $agentConfig)) {
    $agent = Get-Content -LiteralPath $agentConfig -Raw -Encoding utf8 | ConvertFrom-Json
    if (!$env:BARSTRIDE_NODE -and $agent.node) {
        $env:BARSTRIDE_NODE = [IO.Path]::GetFullPath($agent.node, $PSScriptRoot)
    }
}
if ($env:BARSTRIDE_NODE) {
    $env:PATH = (Split-Path -Parent $env:BARSTRIDE_NODE) + [IO.Path]::PathSeparator + $env:PATH
}

$cmake = (Get-Command cmake -ErrorAction SilentlyContinue).Source
if (!$cmake) { $cmake = Join-Path $cache 'cmake-3.31.12-windows-x86_64/bin/cmake.exe' }
if (!(Test-Path -LiteralPath $cmake)) { throw '需要可用的 CMake' }

if (!(Get-Command cl.exe -ErrorAction SilentlyContinue)) {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
    if (!(Test-Path -LiteralPath $vswhere)) { throw '需要 Visual Studio C++ Build Tools' }
    $vs = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if (!$vs) { throw '未找到 Visual Studio C++ Build Tools' }
    $vcvars = Join-Path $vs 'VC/Auxiliary/Build/vcvars64.bat'
    $env:VSCMD_SKIP_SENDTELEMETRY = '1'
    $variables = cmd.exe /d /c ('call "' + $vcvars + '" >nul && set')
    if ($LASTEXITCODE -ne 0) { throw '加载 MSVC 环境失败' }
    foreach ($entry in $variables) {
        $separator = $entry.IndexOf('=')
        if ($separator -gt 0) {
            [Environment]::SetEnvironmentVariable($entry.Substring(0, $separator), $entry.Substring($separator + 1), 'Process')
        }
    }
}

Push-Location $PSScriptRoot
try {
    $verifyMode = $Verify -or $VerifyAgent -or $VerifyCore
    if (!$verifyMode -or $VerifyAgent) {
        & (Join-Path $PSScriptRoot 'install.ps1') -AgentOnly
    }
    & (Join-Path $PSScriptRoot 'cmake/install-instruments.ps1') -Cache $cache -CoreOnly
    & (Join-Path $PSScriptRoot 'cmake/install-signalsmith.ps1') -Cache $cache
    & (Join-Path $PSScriptRoot 'cmake/install-vst3.ps1') -Cache $cache
    if (!(Test-Path -LiteralPath (Join-Path $build 'CMakeCache.txt'))) {
        if (!(Test-Path -LiteralPath (Join-Path $cache 'tracktion/modules/juce/CMakeLists.txt'))) {
            & (Join-Path $PSScriptRoot 'install.ps1') -AudioOnly
        }
        $ninja = (Get-Command ninja -ErrorAction SilentlyContinue).Source
        if (!$ninja) { $ninja = Join-Path $cache 'ninja.exe' }
        if (Test-Path -LiteralPath $ninja) {
            & $cmake -S $PSScriptRoot -B $build -G Ninja "-DCMAKE_MAKE_PROGRAM=$ninja" -DCMAKE_BUILD_TYPE=Release
        } else {
            & $cmake -S $PSScriptRoot -B $build -A x64
        }
        if ($LASTEXITCODE -ne 0) { throw 'Tracktion 构建配置失败' }
    }
    & $cmake --build $build --config Release --target music_agent_engine
    if ($LASTEXITCODE -ne 0) { throw 'Tracktion 适配库构建失败' }

    if ($VerifyCore) {
        $dll = Join-Path $build 'Release/music_agent_engine.dll'
        if (!(Test-Path -LiteralPath $dll)) { $dll = Join-Path $build 'music_agent_engine.dll' }
        $priorCore, $priorAudio, $priorPresets = $env:BARSTRIDE_CORE_ONLY, $env:BARSTRIDE_AUDIO_CONFIG, $env:BARSTRIDE_PRESET_DIR
        try {
            $env:BARSTRIDE_CORE_ONLY = '1'
            $env:BARSTRIDE_AUDIO_CONFIG = Join-Path $cache 'core-audio.json'
            $env:BARSTRIDE_PRESET_DIR = Join-Path $cache 'core-presets'
            # Cargo 的测试程序目录随工具链变化，音频引擎只从进程所在目录加载。
            $tests = @(cargo test --locked --release --lib --no-run --message-format=json-render-diagnostics |
                ForEach-Object { $_ | ConvertFrom-Json } |
                Where-Object { $_.reason -eq 'compiler-artifact' -and $_.profile.test -and $_.executable })
            if ($LASTEXITCODE -or $tests.Count -ne 1) { throw '无法确定核心测试程序' }
            $testExe = (Get-Item -LiteralPath $tests[0].executable -ErrorAction Stop).FullName
            Copy-Item -LiteralPath $dll -Destination (Split-Path -Parent $testExe) -Force
            & $testExe 'reliability::bs_' --ignored --test-threads=1 --color never | Tee-Object -Variable report
            if ($LASTEXITCODE) { throw '核心回归失败' }
        } finally {
            $env:BARSTRIDE_CORE_ONLY = $priorCore
            $env:BARSTRIDE_AUDIO_CONFIG = $priorAudio
            $env:BARSTRIDE_PRESET_DIR = $priorPresets
        }
        foreach ($id in '01','02','03','04','05','06','07','08','14','16','23','25','26') {
            if (!($report -match "reliability::bs_${id}_.* \.\.\. ok$")) { throw "未执行 BS-$id" }
        }
        return
    }
    if ($verifyMode) {
        cargo build --locked --release --bin barstride-verify
    } elseif ($BuildCli) {
        cargo build --locked --release --bin barstride
    } else {
        $desktop = Join-Path $PSScriptRoot 'apps/desktop'
        & (Join-Path $PSScriptRoot 'install.ps1') -DesktopOnly
        $node = (Get-Command node -ErrorAction Stop).Source
        $npm = Join-Path (Split-Path -Parent $node) 'node_modules/npm/bin/npm-cli.js'
        & $node $npm --prefix $desktop run build
        if ($LASTEXITCODE -ne 0) { throw 'Svelte 前端构建失败' }
        cargo build --locked --release --manifest-path (Join-Path $desktop 'src-tauri/Cargo.toml')
        if ($BuildInstaller -and !$LASTEXITCODE) { cargo build --locked --release --bin barstride }
    }
    if ($LASTEXITCODE -ne 0) { throw 'BarStride Studio 构建失败' }
    $dll = Join-Path $build 'Release/music_agent_engine.dll'
    if (!(Test-Path -LiteralPath $dll)) { $dll = Join-Path $build 'music_agent_engine.dll' }
    $runtime = Join-Path $env:CARGO_TARGET_DIR 'release'
    if ($BuildCli) {
        $cli = Join-Path $runtime 'barstride.exe'
        $runtime = Join-Path $cache 'cli'
        $null = New-Item -ItemType Directory -Path $runtime -Force
        $installed = Join-Path $runtime 'barstride.exe'
        if (!(Test-Path -LiteralPath $installed) -or
            (Get-FileHash -LiteralPath $cli).Hash -ne (Get-FileHash -LiteralPath $installed).Hash) {
            Copy-Item -LiteralPath $cli -Destination $installed -Force
        }
    }
    $runtimeDll = Join-Path $runtime 'music_agent_engine.dll'
    if (!(Test-Path -LiteralPath $runtimeDll) -or
        (Get-FileHash -LiteralPath $dll).Hash -ne (Get-FileHash -LiteralPath $runtimeDll).Hash) {
        Copy-Item -LiteralPath $dll -Destination $runtimeDll -Force
    }
    if ($verifyMode) {
        $exe = Join-Path $runtime 'barstride-verify.exe'
        $mode = if ($VerifyAgent) { '--verify-agent' } else { '--verify' }
        $verifyArgs = @($mode, ('"' + (Join-Path $cache 'studio-verify/project.bar') + '"'))
        foreach ($plugin in @($Instrument, $Effect)) {
            $pluginPath = if ($plugin) { $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($plugin) } else { '' }
            $verifyArgs += '"' + $pluginPath + '"'
        }
        $log = Join-Path $cache 'studio-verify.stderr'
        $process = Start-Process -FilePath $exe -ArgumentList $verifyArgs -WindowStyle Hidden -Wait -PassThru -RedirectStandardError $log
        if ($process.ExitCode -ne 0) { throw (Get-Content -LiteralPath $log -Raw -Encoding UTF8) }
        Write-Output '四小节实时编辑、空片段批量候选、双轨混音、撤销/重做、工程重开和 WAV 导出验收通过。'
        if ($Instrument -or $Effect) { Write-Output '指定的 VST3 加载、渲染及工程重开验收通过。' }
        if ($VerifyAgent) { Write-Output '实连模型的空片段旋律生成、双小节移调、试听确认、整体撤销及会话重开验收通过。' }
    } elseif ($BuildCli) {
        Write-Output (Join-Path $runtime 'barstride.exe')
    } elseif ($BuildInstaller) {
        & (Join-Path $PSScriptRoot 'packaging/windows/package.ps1') `
            -DesktopExe (Join-Path $runtime 'barstride-desktop.exe') -AudioDll $runtimeDll `
            -CliExe (Join-Path $runtime 'barstride.exe') -BaseManifest $BaseManifest
    } else {
        $exe = Join-Path $runtime 'barstride-desktop.exe'
        if ($Project) {
            Start-Process -FilePath $exe -ArgumentList ('"' + $Project + '"')
        } else {
            Start-Process -FilePath $exe
        }
    }
}
finally {
    Pop-Location
}
