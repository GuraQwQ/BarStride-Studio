# Development roadmap

This is a developer preview. The following objectives are open work. There are no scheduled delivery dates.

| Area | Next verification |
| --- | --- |
| Production teams | Compare competing passes and merge independent revisions within a phrase. Keep separate approvals and costs for each branch. |
| Arrangement quality | Compare orchestration, dynamics and expression using labeled intentional doublings and masking examples. Measure false alarms per passage. |
| Long tasks | Check real-provider costs, cancellation during requests and recovery after manual edits. |
| Audio host | Stress multiple isolated effects, variable latency and physical device playback. Compare alignment and fallback at every restart. |
| Large projects | Measure sustained editing, worst-case playback graph refresh and time to durable save. |
| Recording and editing | Verify hardware loopback, interruption recovery, grouped take selection and automation recording. |
| Music understanding | Compare pitch, instrument and separation estimates against independent stems. Separate transcription errors from sound design differences. |
| Mixing and matching | Compare spectra, transients and dynamics at matched loudness. Keep proposed changes reviewable. |
| Distribution | Verify denser lossless sample storage, shared runtimes and signed online updates. Local installer updates already use manifests. |

Contributions are welcome through the [contribution guide](../CONTRIBUTING.md).

## Audio editing in development

The development build supports interrupted recording recovery, track folders, batch editing, take selection across linked microphones, and Touch and Latch for volume and pan. External plugins run in a separate process for file exports. The source build adds resumable DSP transcription, warped clip editing, MIDI channel and program handling, a project media pool, send and plugin automation, and scoped Agent audio plans. Project collection and stem exports now include verifiable manifests. You can check loopback pulses, run an isolated virtual playback diagnostic, cancel long analyses, switch linked takes, reconnect controllers and explicitly approve a final Goal checkpoint for delivery. Next work covers clean-machine migration, physical loopback and device loss, variable plug-in latency, dense polyphonic material and longer provider-backed tasks. The main transport still hosts plugins in-process. An optional child process can play a saved projection, including a one-time authorized slot in safe mode. Live editing and recording through an isolated plugin bridge remain open work. See the changelog for release status.
