# Development roadmap

This is a developer preview. The following objectives are open work. There are no scheduled delivery dates.

| Area | Next verification |
| --- | --- |
| Arrangement quality | Hold the MIDI and routing constant while comparing instrument choices, dynamic contrast and perceived loudness across sections. |
| Long tasks | Check real-provider costs, cancellation during requests and recovery after manual edits. |
| Audio host | Measure callback overruns in large projects. Test live plugin failure isolation, state recovery and routing latency. |
| Recording and editing | Develop independent input mapping, takes, comping, local warp markers and editable slice boundaries. |
| Music understanding | Compare pitch, instrument and separation estimates against independent stems. Separate transcription errors from sound design differences. |
| Mixing and matching | Compare spectra, transients and dynamics at matched loudness. Keep proposed changes reviewable. |
| Distribution | Verify denser lossless sample storage, shared runtimes and signed online updates. Local installer updates already use manifests. |

Contributions are welcome through the [contribution guide](../CONTRIBUTING.md).

## Audio editing in development

The development branch supports sample slicing, local warp, bounce, plugin recovery and plan checkpoints. It also includes track input monitoring, synchronized recording, loop takes, range-based comping, CC mapping and note-level transcription review. Next steps are four-channel hardware loopback tests, device-loss recovery, dedicated take lanes and resumable long-form transcription. See the changelog for release status.
