# Changes

## Unreleased

- Keep consonants and breath closer to their original timing in automatically aligned vocal phrases.
- Recover quiet piano chord notes and check key releases against the recording and repeated passages.
- Compare a single, evidence-based tuning revision with its first draft. Review the reason and peak readings before choosing a take.

- Restore overlapping piano pedals on separate tracks so a sustained voice can ring while another stops.
- During tuning, audition the candidate vocal and backing by default with authorized audio input. Turning off model listening retains local measurements.

- The source build saves projects in format 14. Keep an earlier backup for Alpha 5.
- Preview a repair on the spectrogram, shape syllable timing and pitch, map slices from multiple samples and switch a section of a linked take across tempo changes.
- Keep MIDI chords, arpeggios, groove and pitch changes editable. Link faders, route backing tracks to cue outputs and combine insert effects with parallel returns. Seven new built-in effects cover dynamics, convolution, stereo imaging, phase and mastering.
- Check tuned vocals with waveform measurements and optional authorized audio. Compare the original and staged mix or solo the same track across both versions.
- Refine key releases and repeated attacks with the updated detector. The optional local Piano CRNN model adds whole-piece piano transcription and sustain pedal evidence. Save and relink video cuts from different sources, including files with nonzero start times.

- Keep the selected track available while dense arrangements and distant mixer controls load in stages. Windows uses software rasterization for the desktop and its 2D canvases while retaining GPU compositing. Performance depends on the WebView2 runtime and graphics driver.
- Save engine preferences in the background, retry temporary write failures and preserve unreadable settings files. If the file was locked at startup, release the lock and reopen the project before changing preferences.

## 0.1.0-alpha.5 · Windows x64

Back up projects, conversations and media before upgrading. Saving from Alpha 5 writes format 13. To return to Alpha 4, restore a format 12 backup. The incremental installer targets the published Alpha 4 build. Use the full installer for other builds.

- Pause a render queue or reopen the project after an interruption. Review destinations and resume explicitly. The studio checks the project, media, candidate and completed files.
- Ask the production Agent to listen by passage and propose notes for project memory. Audio requires opt-in and a compatible model. Review, edit or forget notes at any time.
- Reinterpret a motif or detach it, divide dense writing across tasks, and compare local revisions at matched loudness. Check competing frequency bands, attacks and loudness differences before changing a mix.
- Load sampler and drum pad files from Unicode project paths regardless of the Windows system locale.
- Record short loop tails and preserve the final input block. Inspect isolated plugin latency in frames and milliseconds.
- Switch large editor views with less redraw work. Step patterns, linked range edits, parallel returns and multi-note vocal syllables are also included.

## 0.1.0-alpha.4 · Windows x64

Back up your projects, sessions and media before upgrading. This release saves projects in format 12. The incremental installer requires the published Alpha 3 build.

### Workspace and playback

- Open **Settings → Workspace** to set piano roll phrase length, note audition, playback follow, mixer strip width and tooltip delay. The mixer and follow buttons also remember your choices.
- Expand a docked Agent chat, reuse a request or open the full mixer with labeled icon buttons. Hover or use the keyboard to see hints.
- Switch between arrangement and performance layouts, navigate a full song by section and see the selected phrase in the piano roll. Playback cursors update separately from score drawing.
- Inspect proposals by track while keeping the total number of changes to apply visible. Compare read-only proposal faders with the original mix. Choose the committed project or proposal explicitly for audio exports.
- Fix the bar and beat readout when a seek lands a fraction of a tick early at a section boundary.

### Team review and editing

- Inspect phrase endings, motif changes and instrumental responses during team review. Optionally let the team revise one passage and review both takes before approval.
- Split dense writing assignments by score and role. Share per-bar evidence, protect the sound of locked tracks and offer audio excerpts to authorized reviewers.
- Record multiple automation targets in one pass, draw CC, velocity and MPE curves, and import two MPE zones as separate tracks.
- Route shared inputs and cue pairs, move or copy complete linked takes, and restore eligible stereo effects in isolated workers for regular playback.

- Compare two orchestrations at matched loudness, share a palette between team members and test one phrase against multiple references.
- Edit per-note expression and exchange single-zone MPE tracks. Format 12 also reuses unchanged patterns in the first history entry. Back up projects for older versions.
- Choose new-track sounds, band and cinematic templates and view replacement suggestions for missing instruments.

- Continue a transferred team project and keep hand-entered notes when resolving overlapping proposals.
- Compare local sample bank contents and installation receipts. Keep external plugins under separate authorization.
- Publish eligible automatic saves in the background. Report file synchronization, publication and playback graph timings separately.
- Smooth both transitions between dry and processed audio during virtual effect recovery.

- Pin team versions, preview a merge across several tasks and inspect costs by pass.
- Keep edited comps while switching takes, preview asset recovery and check sample availability when reopening a package.
- Follow expression across MIDI clips, compare aligned stems and inspect individual effect failures in virtual playback.
- Coalesce saves for MIDI edits in mixed projects. Read the [CLI guide](docs/cli.md) for the probe ID and generation required when restarting an effect.

### Branches and long sessions

- Name production passes, compare changed assignments and merge notes from an earlier version into a selected range. Review the result with the chosen connection and budget.
- Limit arrangement rendering to nearby rows and reuse unchanged track data. Share immutable MIDI events across playback graphs while keeping each transport cursor independent.
- Avoid duplicating unchanged note lists in long undo histories. Keep the expanded-size limit for deep copies.
- Test up to four stereo effects in separate processes in virtual playback. Inspect each worker and restart a failed slot while others continue.
- Write pitch bend sensitivity on the timeline, preserve linked take alignment and match renamed SFZ entries by full bundle content.

### Editing across production passes

- Revise a range within a phrase, keep manual additions, lock a track's assignments and revisit up to six earlier reviews.
- Inspect usage by role and connection, instrument controller support and possible note collisions.
- Combine eligible MIDI autosaves and playback updates. Report published revisions separately from playback.
- Replace one failed test effect while the virtual graph continues, check media before publishing a delivery and extend aligned audio loops together.

### Multi-pass production

- Continue a reviewed score with new instrument, expression and mix assignments. Track production and review costs separately.
- Keep MIDI clip moves responsive while stopped. Start or cancel a manual save in the background.
- Restart a failed virtual effect test with the same slot authorization. Retain the previous fault and dry-frame count.
- Apply synchronized warp and crossfades as one edit. Include only available pads in the playable phrase count.
- Bind a delivery retry to the approved project, media and render specification, even when frozen tracks are rendered again for tails.

### Batch production and handoff

- Resume production in batches with separate production and review models, targeted revisions, MIDI expression assignments and up to 256 tasks.
- Compare two reviewed versions with matched loudness. Export preview stems with a review ID and verify the package before approval.
- Diagnose one stereo VST3 effect in virtual playback. Track missed audio and fall back to aligned dry sound.
- Apply warp markers to aligned recordings together. Recover renamed SFZ folders by matching the complete bundle.

### Full-song production

- Coordinate parts across sections, authorize local rewrites, rerun dependent assignments and save a reviewed team as Goal checkpoints.
- Check up to three mix windows and use the desktop's lighter progress updates during team work.
- Control isolated playback from the transport. Apply crossfades and named articulations across tracks.
- Restore renamed WAVs by content and reopen project data during package verification.

### Team production and editing

- Assign independent MIDI parts or track gain, measure a mix window and request a separate read-only review. Resume unfinished work or restore the previous reviewed version.
- Seek during isolated playback, set region gain across selected audio clips and reset held pedals and pitch bend at the playhead.
- Rank personal presets by MIDI phrase coverage. Poll background activity without an editing snapshot.

### Production workflow

- Insert, move, copy, replace and delete bars across tracks in one undo step. Batch proposals can build a section in one specified style.
- Pause a Goal at the next checkpoint, continue with an explicitly chosen model and inspect measured peak windows.
- Compare rendered files at matched loudness, inspect mono compatibility and see active automation targets before proposing mix edits.
- Audition a project in a separate process. In safe mode, test one skipped slot without permanently restoring it.
- Restore a region of ordinary MIDI from a preserved first draft. Dependent edits check the origin of temporary object IDs.

### Transcription and export reliability

- Review missed attacks and octave layers across sources, compare installed instruments on one phrase, and reuse unchanged reference measurements within a render budget.
- Apply optional performance controls to new transcription tracks. Check pedal timing by ear.
- Preserve the project loop during candidate review, reject out-of-range Python revisions and attempt recovery after a broken CLI reply pipe.
- Capture native plugin edits before export, surface unavailable VST3 parameter mappings and keep pre-fader frozen stems consistent across tail settings.

### Interface & Workflow

- Start in a low-glare dark workspace. The first window opens maximized and later sessions remember its size, position and display.
- See the project overview and a single prompt example in a new Agent chat. Enable starter cards in **Settings → Agent**. Choose **Off** to disable automatic analysis and dedicated listening tools for that chat.
- Compare the original and proposed notes with a separate chord lane and ghost notes in the editor. Use the revised zoom and scroll controls to keep the playing region in view.
- Read aligned mixer faders and meters across channels. Undo and redo messages now identify the completed action in both interface languages.

### Audio & Device Chain

- Meter a full 48 kHz stereo render through the CLI. Check loudness, true peak and the level envelope against a reference recording. The reconstruction example supports solo instruments and an optional dynamics pass.
- Read the accepted controller strings and batch sizes directly from the CLI command schemas.

- Resume analysis of long clips, select a passage and recreate up to four parts in one proposal. Restore selected note onsets from the first draft.
- Compare up to four audio models on the same two pitch-order trials. Inspect request usage, elapsed time and reported costs.

- Adjust instrument macros and effect parameters in the horizontal Device Chain while listening. Drag effects to reorder them, hold Shift for finer knob control and double-click to restore a default.
- Check an audio connection using a request without an attachment and a randomized four-tone clip. Active assistance adds local timing and level measurements.
- Compare DSP, Basic Pitch and estimated stems in the same passage. Review a first draft after local edits and compare accents, timbre and the energy at phrase endings.
- Search for pitches through C8, recover masked attacks and check sustained harmonics and releases when following a voice. Analyze again before reusing note indices after a detector upgrade.

### Fixes

- Keep meters responsive while editing parameters by refreshing playback readings separately from project edits.
- Distinguish **+Comp** from chat compaction and **+Delay** from device latency. Use consistent master, bus and proposal labels throughout the English interface.
- Show export ranges in bars with exact tick boundaries available on hover. Clarify which frozen tracks need a new render and which dry stems need the original media.
- Explain how to correct incompatible connection settings and unsafe resource paths without translating file names.

## 0.1.0-alpha.3 · Windows x64

- Start maximized on first launch while preserving the title bar and taskbar, and remember window position, size and maximized state across restarts with multi-monitor bounds checks.
- Add editor focus layouts (Split / Arrange / Roll via `Alt+1/2/3` or split-handle double-click), a collapsible lower-zone Quick Mixer drawer (`Alt+M`), and inline follow controls inside the proposal review bar.
- Increase mixer strip information density with live FX slots, send bars, a compact selected-track signal card and master FX previews.
- Add a one-click theme switcher (`System / Light / Dark`) in the app menu, calibrate light and dark piano-roll grid contrast, add a compact project overview bar to the Agent launchpad, and add an opt-in **Show starter prompts in new chats** toggle (off by default) under **Settings → Agent**.
- Correct, remove and add notes inside an audio selection. Compare the source with the proposed MIDI on the same timeline.
- Export a full proposal preview without accepting edits. Check local assets, instrument samples, plug-in authorization and frozen-track dependencies before delivery.
- Reuse identical audio-only stems within one export. Preserve unaffected clip identities during linked take changes.
- Keep manual gain edits when resuming compatible audio tasks. Include usage and retry information in delivery receipts. Unreported costs remain unknown.
- Refine octave suppression, same-pitch retriggers and note continuity across short dips in level.

- Page through all flagged notes in a long transcription and audition them without rerunning detection. Each snapshot contains at most 64 flags.

- Verify collected projects and stems with SHA-256 manifests. Restore matching media from backups and authorize external plug-ins per slot when opening a collected project.
- Measure loopback offsets per channel, retry interrupted captures and run a two-second playback diagnostic on a virtual device. Plug-in freezes use a separate process.
- Cancel background DSP transcription, recompute selected blocks, audition flagged notes and change linked takes on the timeline. Updating an existing comp requires its current stamp.
- Reconnect local Web MIDI mappings, send a CC value on request and transfer built-in templates or articulation maps between projects.
- Explicitly accept a final Goal checkpoint and start a master and stems export. Retry export separately if publication fails.

- Resume DSP note detection for clips up to 30 minutes. Reuse verified blocks and review corrections as a proposal.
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

- Compare proposed takes at original relative levels or matched loudness. See which part of each file to judge and whether the listener returned a usable answer.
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
- JSONL CLI, explicit draft recovery and paged proposal inspection.
- Key and velocity zones, transient slicing and optional resource packs.
- Windows installer with manifest-based updates and rollback.

See the [roadmap](docs/roadmap.md) for remaining work. This entry does not announce a signed binary release.
