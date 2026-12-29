# Building on Windows x64

The Windows workflow checks the desktop types, runs the core engine regressions, builds the public source tree, installs it silently and verifies the manifest, licenses and CLI on pushes to main and pull requests. Start the workflow manually for downloadable artifacts. The core Cargo package supplies the installer version. Packaging rejects a mismatch with the desktop package. Tauri uses the desktop package version.

Optional video indexing and MP4 export use a local FFmpeg installation. Set `BARSTRIDE_VIDEO_TOOLS` to the absolute folder containing ffprobe.exe and ffmpeg.exe before starting the desktop app or CLI. The tools are not bundled. The [video workflow](cli.md#variable-frame-rate-and-video-export) lists accepted input and output constraints.

The build applies the repository’s Tracktion patches for live MIDI sequence reuse and FourOSC pitch bend sensitivity. Keep the complete `cmake/` directory when building from source. The bend patch depends on the per-channel expression patch. Verify a fresh build and a repeated build when changing either patch.

Use PowerShell 7 from a short checkout path such as `D:\src\BarStride-Studio`. The current build and resource installers require a local volume other than C. Allow several GB for dependencies and intermediate files. Spaces are supported. Very deep paths may exceed Windows tool limits.

| Tool | Purpose |
| --- | --- |
| Git with HTTPS access | Fetch the repository and pinned audio dependencies |
| Rust stable, MSVC x64 toolchain | Compile the CLI and desktop host |
| Visual Studio 2022 Build Tools, Desktop development with C++, Windows SDK | Compile the audio DLL and supply the VC143 runtime |
| CMake 3.22 or later, optional Ninja | Configure and build the audio bridge |
| Node.js x64 22.19 or later, npm | Build the UI and run the Agent. Use a Node distribution with LICENSE for packaging |
| WebView2 Runtime | Display the Tauri desktop |
| .NET Framework 4.x x64 C# compiler | Build installer maintenance code |

~~~powershell
git clone https://github.com/GuraQwQ/BarStride-Studio.git
cd BarStride-Studio
.\install.ps1
.\studio.ps1 -BuildCli
.\.barstride\cli\barstride.exe --help
.\studio.ps1
~~~

Run `install.ps1` again after an interrupted download. It prepares the Node workspaces, Rust dependencies, Tracktion and JUCE sources, VST3 SDK, sfizz, time stretching and core sounds. Version pins and integrity checks are in the installation scripts and resource manifests. If a cached dependency reports a revision mismatch, inspect its changes before replacing it. Avoid deleting the whole `.barstride` directory because it may also contain settings or projects.

## Verification

Run `pwsh -NoProfile -File .\studio.ps1 -VerifyCore` after installation on Windows x64. It builds the native engine, generates its own audio and MIDI in temporary projects and checks all thirteen cases, including legacy drum samples, phrase-based tone suggestions and loudness-matched review. This suite requires no model credentials or external test media. Run it separately from the following checks.

~~~powershell
$env:CARGO_HOME = "$PWD\.barstride\cargo"
$env:CARGO_TARGET_DIR = "$PWD\.barstride\rust-build"
cargo test --release --locked --lib --bin barstride -- --test-threads=1
npm --prefix apps/desktop run check
node examples/demo-project/create.mjs
~~~

Use a Visual Studio x64 developer shell for standalone Cargo commands. Run `.\studio.ps1 -VerifyCore` for engine regressions. It reads the test executable path from Cargo and copies `music_agent_engine.dll` next to it. For standalone tests, use the executable reported by Cargo for that build. Some tests use local hardware or separately obtained fixtures. The private verification switches require additional local assets and are outside the public quick start.

## Windows package

Run `.\studio.ps1 -BuildInstaller`. Outputs are under `.barstride/packaging`. A manual run of the [Windows workflow](../.github/workflows/windows.yml) publishes a short-lived build artifact. It does not sign the executable, create a release or need a model key.

For a directed update keep a previous runtime manifest and specify `-BaseManifest`. Follow the [installation and rollback guide](../packaging/windows/README.md). Confirm the SHA-256 against the expected build, keep project backups, and review [third-party obligations](../packaging/windows/THIRD-PARTY-NOTICES.md) before redistributing binaries.
