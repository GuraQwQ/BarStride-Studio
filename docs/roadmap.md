# Development roadmap

This is a developer preview. The following objectives are open work. There are no scheduled delivery dates.

| Area | Next verification |
| --- | --- |
| Arrangement quality | Hold the MIDI and routing constant while comparing instrument choices, dynamic contrast and perceived loudness across sections. |
| Long tasks | Check real-provider costs, cancellation during requests and recovery after manual edits. |
| Audio host | Measure callback overruns in large projects. Test live plugin failure isolation, state recovery and routing latency. |
| Recording and editing | Verify hardware loopback, interruption recovery, grouped take selection and automation recording. |
| Music understanding | Compare pitch, instrument and separation estimates against independent stems. Separate transcription errors from sound design differences. |
| Mixing and matching | Compare spectra, transients and dynamics at matched loudness. Keep proposed changes reviewable. |
| Distribution | Verify denser lossless sample storage, shared runtimes and signed online updates. Local installer updates already use manifests. |

Contributions are welcome through the [contribution guide](../CONTRIBUTING.md).

## Audio editing in development

The development build supports interrupted recording recovery, track folders, batch editing, take selection across linked microphones, and Touch and Latch for volume and pan. External plugins run in a separate process for file exports. Next work includes hardware loopback qualification, resumable long-form transcription, editing warped clips, MIDI channel fidelity, a unified media browser and end-to-end Agent tasks. Playback plugins still run in-process. See the changelog for release status.
