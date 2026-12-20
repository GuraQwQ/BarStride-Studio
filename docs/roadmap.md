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

Manual sample cuts, MIDI generation, non-looping warp markers, rendering to a muted track, plugin recovery and audio-plan checkpoints are under development. See the changelog for the released baseline. Next priorities include independent input monitoring, multi-track capture, comping, MIDI controller round trips and local transcription corrections.
