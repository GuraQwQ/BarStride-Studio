<p align="center"><img src="docs/screenshots/brand.png" width="84" alt="BarStride Studio"></p>

# BarStride Studio

**An Agent-first digital audio workstation for Windows.** Record a take, edit a melody or ask the Agent to try a different ending. Listen to both versions, choose the changes to keep and apply them in one undoable step.

[Download the unsigned Windows x64 preview · v0.1.0-alpha.5](https://github.com/GuraQwQ/BarStride-Studio/releases/tag/v0.1.0-alpha.5) · [简体中文](README.zh-CN.md) · [Quick start](docs/getting-started.md) · [Build from source](docs/building.md) · [CLI](docs/cli.md) · [Roadmap](docs/roadmap.md) · [License](LICENSE)

![Dark comparison view with the original Hook melody on the left, a proposed A5 at the end of bar eight on the right and one change group under review.](docs/screenshots/compare-en.png)

In **Night Keys**, a four-track example, the CLI stages a single A5 pickup. Close the CLI and open the project on the desktop to review that note against the original.

## Try it without a model account

Use PowerShell 7 in a short, writable path on a local drive other than C. Install Git, Rust stable MSVC, Visual Studio 2022 C++ Build Tools with the Windows SDK, CMake 3.22+, Node.js 22.19+ with npm and WebView2. The first build downloads dependencies and factory sounds.

~~~powershell
git clone https://github.com/GuraQwQ/BarStride-Studio.git
cd BarStride-Studio
.\install.ps1
.\studio.ps1 -BuildCli
node .\examples\demo-project\create.mjs
~~~

Each run creates a fresh eight-bar project under `.barstride`. Use the printed `project` path in the following command.

~~~powershell
.\studio.ps1 -Project 'D:\Music\Night Keys.bar'
~~~

Press **Ctrl+,** and choose **English** in the first language menu. Select **Restore proposal**, then **Compare**. Listen to bar eight and choose **Apply** or **Discard**. Launch the regular workspace with `.\studio.ps1`. See the [walkthrough](docs/getting-started.md) for keyboard controls and project files.

## From composition to delivery

The [source build](docs/cli.md#editing-and-mixing-in-the-source-build) supports spectral repairs, syllable tuning, editable MIDI chains, linked faders, seven additional effects, multi-source video editing, a step grid, MIDI transforms, recorded vocal melismas, cross-track range edits, parallel returns, independent cue mixes, isolated automation, local media previews, video cuts and a render queue. Customize shortcuts, toolbar actions and side panel placement. [See the workflow guide](docs/cli.md#step-patterns-and-edits).

In the source build, reuse reviewed phrases, align recorded syllables to a guide and rework a passage in a staged candidate. [See the CLI workflow](docs/cli.md#lead-sheets-continuous-vocals-and-local-review) for vocal production and optional local video delivery.

| Workflow | What you can do |
| --- | --- |
| Compose | Arrange sections and reusable MIDI patterns across tempo and meter changes. Edit notes, velocities and controller curves. |
| Record | Capture audio or MIDI, compare takes and combine sections with crossfades. |
| Edit audio | Trim, split, stretch, transpose, loop and freeze clips. Slice a WAV onto pads by transient. |
| Mix | Route tracks through buses, sends and sidechains. Automate built-in effects or VST3 and monitor loudness and peaks. |
| Review | Check affected clips and dependencies. Compare versions, isolate a difference or request a local revision. |
| Deliver | Export MIDI, WAV, FLAC, a stereo master or separate stems. Choose WAV for 32-bit float. |

![Dark editor showing the arrangement above the Chords piano roll, chord lane, ghost notes, right-hand track inspector and horizontal device chain.](docs/screenshots/editor-en.png)

## Work with the Agent

Check how instruments trade phrases and where the melody leaves space. You can allow one local revision and compare it with the first take after a second review.

Try two arrangements from the same reviewed version. Pin a take, collect phrases from several tasks and choose which expression and mix settings to keep. Check conflicts, dependent tasks and remaining budgets before merging. Audition the result before approving it. See the [production guide](docs/agent.md).

Use a [production team](docs/agent.md) for up to 128 bars and 16 MIDI tracks plus separate vocal destinations. Write in batches, edit by hand, arrange the existing score and add instrument, expression and mix passes. Review the versions and hand off a mix and stems for approval.

![Agent workspace with the Night Keys overview, a restore link, a scoped composer and a one-line example below it.](docs/screenshots/agent-en.png)

A new chat opens with a project overview and one example below the input. Enable starter cards under **Settings → Agent** for more ideas. Asynchronous questions and predictive input are off by default. Notifications are on. When prediction is enabled, press **Tab** to fill the draft or **Esc** to dismiss the suggestion.

Select the Hook and ask, “Add a pickup at the end of bar eight. Leave the other tracks untouched.” Review each group. Manual changes to a dependency trigger another validation before acceptance.

- The [Agent guide](docs/agent.md) covers plans, checkpoints and constrained music scripts. [Production skills](agent/skills) ship with the app.
- External tools can query `capabilities` over the [JSONL CLI](docs/cli.md) and stage edits. One workbench owns each open project.
- [Audio assistance](docs/audio-perception.md) uses local measurements. Direct listening requires explicit permission and a compatible [model provider](docs/model-providers.md). Remote requests can still send text and musical context when listening is off. Check [privacy settings](docs/privacy.md) first.

## Vocal editing in the source build

Select an audio clip and open **Pitch and source**. Edit pitch in cents, draw a curve, adjust formants or sequence slices on a new track. For a spoken phrase, enter space-separated syllables and their MIDI targets. Check the estimated boundaries before placing the result. The project menu also opens a muted video reference.

The Agent can stage the same edits. Team members use labeled vocal clips for cues. Each turn allows 24 workbench calls. The defaults are 24 groups per batch and 128 per proposal. See the [CLI guide](docs/cli.md) for the limits and examples.

## Instruments, Device Chain and Mixer

Start with upright piano, finger bass, classical guitar and acoustic drums. Use **Downloads** for optional sound packs, including additional SFZ instruments and Surge XT. In the source build, adjust device controls directly in the lower panel and drag effects to change their order. Keep the media folder with your project and check plug-ins on the destination computer.

![Four mixer strips for Pulse, Bass, Chords and Hook with the Chords signal path and master effects on the right.](docs/screenshots/mixer-en.png)

[Instruments and packs](docs/instruments.md) · [Plug-ins and routing](docs/plugins.md) · [Architecture](docs/architecture.md)

## Source build and known limits

**Recent work in the source build**

- The dark workspace opens maximized on first launch and remembers your window layout. Playback meters refresh at about 30 Hz independently of project edits.
- A dedicated chord lane and ghost notes help align parts in the piano roll. Drag tagged audio from the Media Pool to the timeline.
- Record multiple inputs, switch linked takes and write volume or pan moves. Save built-in track templates and reconnect MIDI controllers.
- Resume long transcriptions, review flagged notes against the source and export a proposal preview before accepting changes.
- Check dependencies before export, verify collected projects and stems, and approve a final Goal checkpoint for delivery.

**Before upgrading or sharing**

- The source build saves format 14. Alpha 5 saves format 13. Alpha 4 saves format 12. Back up the project, conversation and media folder before upgrading if you need to return to an older build.
- Voice assignments and transcribed pitches are estimates. Check overlaps and octaves against the source.
- Scanning runs separately. Playback still hosts plug-ins in process. Hardware coverage remains limited.
- The preview is unsigned. Automatic updates are unavailable.

[Windows build workflow](https://github.com/GuraQwQ/BarStride-Studio/actions/workflows/windows.yml) · [Releases](https://github.com/GuraQwQ/BarStride-Studio/releases) · [Changes](CHANGELOG.md)

## Contributing and license

Small original MIDI projects make bug reports easier to reproduce. Read the [contribution guide](CONTRIBUTING.md), [community guidelines](CODE_OF_CONDUCT.md) and [security policy](SECURITY.md).

Original code and documentation use [GNU AGPL version 3 only](LICENSE). Third-party software, patches and samples retain their own terms. See [code attribution](THIRD_PARTY_NOTICES.md) and [distribution notices](packaging/windows/THIRD-PARTY-NOTICES.md). Thanks to Tracktion Engine, JUCE, sfizz, Pi, the Rust audio community and the sample library authors.
