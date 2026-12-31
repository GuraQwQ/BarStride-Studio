# Development roadmap

## Alpha 5

A production team can draw on reviewed listening notes for each passage. You can point a later part at a different motif, change its direction or detach it. Teams split dense phrases, check mix balance and compare a local revision at matched loudness. Paused work and interrupted exports wait for explicit resumption. See the [CLI guide](cli.md) for examples and constraints.

This is a developer preview. The following objectives are open work. There are no scheduled delivery dates.

| Area | Next verification |
| --- | --- |
| Production teams | Review competing edits on the same notes, check branch recovery after asset changes and measure how often a local revision wins a blind comparison across repeated briefs, styles and longer works. |
| Arrangement quality | Compare orchestration, dynamics and expression using labeled intentional doublings and masking examples. Measure false alarms per passage. |
| Long tasks | Check real-provider costs, cancellation during requests and recovery after manual edits. |
| Audio host | Extend virtual fault tests to longer sessions and physical devices. Verify wet recovery and track alignment on hardware. |
| Large projects | Trace first-frame delays, file publication stalls and memory pressure in mixed sessions. |
| Recording and editing | Verify hardware loopback, interruption recovery, grouped take selection and automation recording. |
| Music understanding | Compare pitch, instrument and separation estimates against independent stems. Separate transcription errors from sound design differences. |
| Mixing and matching | Compare spectra, transients and dynamics at matched loudness. Keep proposed changes reviewable. |
| Distribution | Verify denser lossless sample storage, shared runtimes and signed online updates. Local installer updates already use manifests. |

Contributions are welcome through the [contribution guide](../CONTRIBUTING.md).

## Audio editing in development

The development build supports interrupted recording recovery, track folders, batch editing, take selection across linked microphones, and Touch and Latch for volume and pan. External plugins run in a separate process for file exports. The source build adds resumable DSP transcription, warped clip editing, MIDI channel and program handling, a project media pool, send and plugin automation, and scoped Agent audio plans. Project collection and stem exports now include verifiable manifests. You can check loopback pulses, run an isolated virtual playback diagnostic, cancel long analyses, switch linked takes, reconnect controllers and explicitly approve a final Goal checkpoint for delivery. Next work covers clean-machine migration, physical loopback and device loss, variable plug-in latency, dense polyphonic material and longer provider-backed tasks. The main transport still hosts plugins in-process. An optional child process can play a saved projection, including a one-time authorized slot in safe mode. Live editing and recording through an isolated plugin bridge remain open work. See the changelog for release status.

## Source build after Alpha 5

[Editing and mixing](cli.md#editing-and-mixing-in-the-source-build) now covers spectrogram repairs, vocal transitions and vibrato, slice maps, linked take edits, MIDI processing chains, cue mixes and multi-source video timelines. Check transcription against held-out recordings, particularly overlapping releases, octave doublings and quiet percussion. Test cue balance and alignment with physical inputs and outputs.

## Source build after Alpha 4

The development branch includes editable pitch curves, sample rotation, vocal cue sharing, slice sequencing, a dynamic EQ and session video reference. The team can align syllables from a continuous recording and rework a short passage without rebinding later lyrics. Current checks cover a 128-bar production, simulated cue routing and selected stereo VST3 instruments and effects. Open work includes human singing references, longer blind listening comparisons, physical loopback and a wider plugin matrix.
