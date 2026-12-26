# Changes

## Unreleased

- Check a saved connection with a silent control request and a randomized audio challenge. Add an explicit Off position to listening assistance and include local level measurements when assistance is active.
- Compare DSP, Basic Pitch and separated stems on the same short recording. Revisit a first draft after local edits and compare end-of-window energy, accents and timbre.

- Extend DSP transcription through C8, recover masked attacks and check for sustained harmonics and note releases when following voices. Run analysis again before reusing note indices or selecting a voice.

## 0.1.0-alpha.3 · Windows x64

- Start maximized on first launch while preserving the title bar and taskbar, and remember window position, size and maximized state across restarts with multi-monitor bounds checks.
- Add editor focus layouts (Split / Arrange / Roll via `Alt+1/2/3` or split-handle double-click), a collapsible lower-zone Quick Mixer drawer (`Alt+M`), and inline follow controls inside the candidate review bar.
- Increase mixer strip information density with live FX slots, send bars, a compact selected-track signal card and master FX previews.
- Add a one-click theme switcher (`System / Light / Dark`) in the app menu, calibrate light and dark piano-roll grid contrast, add a compact project overview bar to the Agent launchpad, and add an opt-in **Show starter prompts in new chats** toggle (off by default) under **Settings → Agent**.
- Correct, remove and add notes inside an audio selection. Compare the source with the proposed MIDI on the same timeline.
- Export a full candidate preview without accepting edits. Check local assets, instrument samples, plug-in authorization and frozen-track dependencies before delivery.
- Reuse identical audio-only stems within one export. Preserve unaffected clip identities during linked take changes.
- Keep manual gain edits when resuming compatible audio tasks. Include usage and retry information in delivery receipts. Unreported costs remain unknown.
- Refine octave suppression, same-pitch retriggers and note continuity across short dips in level.

- Page through all flagged notes in a long transcription and audition them without rerunning detection. Each snapshot contains at most 64 flags.

- Verify collected projects and stems with SHA-256 manifests. Restore matching media from backups and authorize external plug-ins per slot when opening a collected project.
- Measure loopback offsets per channel, retry interrupted captures and run a two-second playback diagnostic on a virtual device. Plug-in freezes use a separate process.
- Cancel background DSP transcription, recompute selected blocks, audition flagged notes and change linked takes on the timeline. Updating an existing comp requires its current stamp.
- Reconnect local Web MIDI mappings, send a CC value on request and transfer built-in templates or articulation maps between projects.
- Explicitly accept a final Goal checkpoint and start a master and stems export. Retry export separately if publication fails.

- Resume DSP note detection for clips up to 30 minutes. Reuse verified blocks and review corrections as a candidate.
- Trim, split and loop warped audio. Apply gain to a region and split at a nearby transient.
- Preserve MIDI channels and bank/program sequences. Write send and plugin automation and learn a controller in Latch mode where Web MIDI is available.
- Tag and audition project clips, save built-in track templates, select multiple clips and expand take lanes.
- Stage comp and automation proposals and set shared task and token thresholds across project conversations.

- Recover interrupted recordings from a capture journal, retain originals and set a device-specific loopback correction in frames.
- Organize tracks in folders, move clips as a batch, add time markers and revise linked microphone takes. Write volume and pan in Touch or Latch mode.
- Reopen interrupted plugin loads with slots skipped. Render file exports with external plugins in a separate process. Playback still hosts plugins in-process.

- Assign mono inputs or stereo pairs, monitor armed tracks and record synchronized takes. Punch in once or loop for at least two seconds. Comp source ranges with automatic crossfades to a muted track.
- Move CC curves, shape selected notes and insert keyswitches. Check individual transcription notes against the source, inspect spectral peaks and preview a local pitch estimate.

- Edit sample boundaries, create a MIDI rhythm and adjust local timing before looping clips. Saving upgrades projects and history to format 11. Keep a copy for older builds.
- Render a track range with tails to a new muted audio track. Use `--safe-plugins` to reopen a project with VST3 slots skipped.
- Include audio operations in approved plans and resume interrupted checks with a cumulative render budget.

- Create a four-part score, revise a phrase and measure track balance with the [Python example](examples/cli/score.py). Review the proposed fader changes before applying them.
- Reduce FourOsc playback overhead and skip idle pre-roll waits when the built-in drum kit has finished loading.

- Attach external Agents to an open Windows project. Follow incoming edits in the piano roll, adjust proposed notes and review the combined changes before applying them.
- Use stable stereo positions to keep separated piano and guitar voices together when they cross.

- Compare candidate takes at original relative levels or matched loudness. See which part of each file to judge and whether the listener returned a usable answer.
- Limit timbre trial renders, inspect close rankings and try paired brightness and body changes on a MIDI phrase. Rerun older staged tone trials to refresh their evidence.
- Reduce duplicate note detections near the start of a sustained sound in local transcription.

- Share unchanged MIDI patterns across edit history and desktop updates. Reduce repeated encoding during autosave and keep unrelated MIDI events out of track-level proposal drafts.
- Edit tempo at the playhead, calculate crossfades across tempo changes, and keep selected MIDI notes with their clip when moving between tracks.
- Export exact loop ranges and partial final bars. Check RIFF capacity and available disk space before rendering WAV files.
- Verify legacy drum samples and the effective loudness window. Recheck phrase-based tone suggestions against the reference audio and the enabled edits.

- Protect unsaved edits and recorded takes on close. Reject stale review actions, preserve the original editing scope and check send automation before removing a send.
- Stop exports when required plugins or project assets are unavailable. Retain frozen stem tails. Run the [core regression suite](docs/building.md#verification) with generated inputs.
- Search project audio by estimated pitch and duration. Stage slicing, arrangement, pitch, length, gain and fade edits together through the Agent, Music Script or the [restricted CLI and Python client](docs/cli.md).
- Compare measured mix variants and refine gain under a render budget. Inspect the loudness, peak and stopping reason before auditioning.
- Review personal sounds for reuse across projects. Compare transcription voices against the source and audition instrument settings with a selected phrase.

## 0.1.0-alpha.2 · Windows x64

- Switch between English and Simplified Chinese, customize keyboard shortcuts and choose Agent preferences.
- Try prompt examples, optional next-input suggestions and asynchronous clarification with Windows notifications.
- Edit a larger waveform, inspect transients, browse favorite sounds, resize mixer strips and navigate individual proposal changes.
- Keep transport and review controls visible in smaller windows. Read full channel names and export filenames.

## 0.1.0-alpha.1 · Windows x64

First unsigned Windows installer. Verify SHA256SUMS before opening it. The Windows desktop interface is primarily in Simplified Chinese.

- Multitrack editing, MIDI and audio, mixing, VST3, automation and offline exports.
- Reviewable Agent proposals, project memory, Goal checkpoints, scoped scripts, provider adapters and production skills.
- JSONL CLI, explicit draft recovery and paged candidate inspection.
- Key and velocity zones, transient slicing and optional resource packs.
- Windows installer with manifest-based updates and rollback.

See the [roadmap](docs/roadmap.md) for remaining work. This entry does not announce a signed binary release.
