<p align="center"><img src="docs/screenshots/brand.png" width="84" alt="BarStride Studio"></p>

# BarStride Studio

**An Agent-first digital audio workstation for Windows.** Write music in the piano roll, ask an Agent to change a passage, then audition the original and the proposal before deciding what to keep.

[简体中文](README.zh-CN.md) · [Quick start](docs/getting-started.md) · [Build from source](docs/building.md) · [CLI](docs/cli.md) · [Roadmap](docs/roadmap.md) · [License](LICENSE)

**Developer preview · Windows x64 · Chinese desktop UI · AGPL-3.0-only**

[Windows x64 · v0.1.0-alpha.1 · unsigned](https://github.com/GuraQwQ/BarStride-Studio/releases/tag/v0.1.0-alpha.1)

![Original and proposed MIDI side by side. The proposed A5 pickup appears at the end of bar eight.](docs/screenshots/compare.png)

In the included **Night Keys** example, a four-track arrangement ends with a proposed A5 pickup. The left pane shows the saved melody. The right pane includes the new note. The same proposal can start in a CLI session, survive a restart and be reviewed in the desktop app.

## Try it without a model account

Use PowerShell 7 on Windows x64. Choose a short writable path on a local drive other than C. Install Git, Rust stable MSVC, Visual Studio 2022 C++ Build Tools with the Windows SDK, CMake 3.22+, Node.js 22.19+ with npm and WebView2. The first build downloads dependencies and factory sounds.

~~~powershell
git clone https://github.com/GuraQwQ/BarStride-Studio.git
cd BarStride-Studio
.\install.ps1
.\studio.ps1 -BuildCli
node .\examples\demo-project\create.mjs
~~~

The last command creates a **new** eight-bar project in a unique folder under `.barstride`. Copy the printed project path into the command below. The generator exits before the desktop opens the project.

~~~powershell
.\studio.ps1 -Project 'D:\path\to\Night Keys.bar'
~~~

Click **恢复候选** to restore the proposal, open **候选对比** to compare versions, then choose **应用修改** or **放弃**. Accepting the group creates a single undo step. To open the regular workspace, run `.\studio.ps1`. See the [walkthrough](docs/getting-started.md) for project files and keyboard controls.

## What can I make?

| Workflow | What you can do |
| --- | --- |
| Compose | Edit multitrack MIDI, reusable patterns, notes, velocities and CC data. Arrange sections against tempo and meter changes. |
| Record and edit | Record audio or MIDI, trim and split clips, stretch, transpose, fade, loop and freeze. Map local WAVs to pads by key, velocity or transient. |
| Design sounds | Start with built-in instruments and SFZ samples. Install optional banks and Surge XT, select patches, automate parameters and compare variants. |
| Mix | Route tracks through buses, sends and sidechains. Use built-in effects, VST3, automation, loudness measurements and peak checks. |
| Review | Inspect grouped changes and their scope, audition A/B and raw or enhanced differences, reject individual groups, or request a local revision. |
| Deliver | Export MIDI, WAV, FLAC, mixdowns and stems. Choose WAV for 32-bit floating point. |

![Drum pattern, velocities and channel inspector in the editor](docs/screenshots/editor.png)

## Work with an Agent

Try selecting the hook and asking “Add a pickup at the end of bar eight. Leave the other tracks untouched.” Inspect the affected clips and audition the result. If you change a dependency by hand first, the candidate must pass validation again.

- The [Agent guide](docs/agent.md) covers grouped edits, planning, checkpoints and constrained music scripts. The [production skills](agent/skills) are included.
- The [JSONL CLI](docs/cli.md) lets external tools inspect a project, stage changes and render audio. Query `capabilities` to get the current contract. Only one workbench should hold a project at a time.
- [Audio assistance](docs/audio-perception.md) combines local analysis with optional direct listening. Configure a [provider](docs/model-providers.md) for model-assisted work. Direct audio transport requires explicit opt-in and a compatible connection.
- A model request can send text and musical context even when listening is disabled. Read [privacy and data handling](docs/privacy.md) before using a remote service.

## Instruments and mixing

The core installation includes upright piano, finger bass, classical guitar and acoustic drums. Open **资源下载** for optional packs. Projects store references to audio and plugins. Keep the companion media folder with the project and check plugin availability on the destination computer.

![Mixer with four channels and the master output](docs/screenshots/mixer.png)

[Instruments and resource packs](docs/instruments.md) · [Plugins and routing](docs/plugins.md) · [Architecture](docs/architecture.md)

## Preview boundaries

Keep backups of important sessions. Plugin scanning has isolation, while playback uses in-process plugins. Polyphonic transcription and instrument roles are estimates. Multichannel studio tracking, advanced comping, reliable source separation and online updating remain development areas. No independent hardware qualification or signed installer is claimed.

[Windows build workflow](https://github.com/GuraQwQ/BarStride-Studio/actions/workflows/windows.yml) · [Releases](https://github.com/GuraQwQ/BarStride-Studio/releases) · [Changes](CHANGELOG.md)

## Participate

Start with [contributing](CONTRIBUTING.md), [community guidelines](CODE_OF_CONDUCT.md) and [security reporting](SECURITY.md). Reproduction steps using a small original MIDI project are especially helpful.

BarStride Studio's original code and documentation are distributed under [GNU AGPL version 3 only](LICENSE). Third-party software, samples and patches retain their respective terms. See [code attribution](THIRD_PARTY_NOTICES.md) and [distribution notices](packaging/windows/THIRD-PARTY-NOTICES.md). Thanks to Tracktion Engine, JUCE, sfizz, the Rust audio ecosystem, the Pi project and the musicians and maintainers of the sample libraries.
