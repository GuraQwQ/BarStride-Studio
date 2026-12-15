# Changes

## Unreleased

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
