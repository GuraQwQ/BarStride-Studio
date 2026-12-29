# VST3 and signal routing

Isolated slots support up to 64 authorized parameter automation lanes. Inspect `automation_lanes`, `automation_writes`, `input_channels` and `output_channels`. An automated parameter cannot be manually overridden by a diagnostic command. In the mixer, linked trims, parallel returns and MIDI CC mapping operate on the project or a staged candidate. Input monitoring can feed several independent stereo pairs while recording the source once.

## Use a separate process for a live instrument or effect

Start in safe mode and stop playback and recording. In the skipped plugin dialog choose isolated restore for an eligible mono or stereo VST3 instrument or effect. This authorizes the current session only. Check the status before recording. If the worker exits or misses a deadline an effect uses delay-aligned dry audio and an instrument may go silent. Stop and restart isolation to restore processing, or skip the effect to remove the worker. Loading it in the host is a separate, explicit action.

This route supports device buffers of up to 2048 frames. It excludes sidechains, frozen material, bypass automation, live parameter editing and native editors. Input monitoring can use a separate output pair. Monitor levels before connecting a feedback path. File delivery still requires all dependencies.

## Test one plugin

For an isolated instrument use slot 0. Watch `midi_sent`, `midi_lost`, resets, queue pressure and latency after starting, seeking or restarting. A dropped MIDI event makes the diagnostic degraded. The Windows worker separates plugin messages from audio processing. Check `mmcss` to see whether the audio thread joined the multimedia scheduler. Host scheduling delays are reported separately from wet and dry frame counts. A block holds up to 256 short MIDI messages. Bypass applies to effects only. Separate cue gain and pan affect the monitor pair, leaving the recorded input unchanged.

Virtual playback can isolate up to four authorized VST3 slots in separate processes. Select the exact slots and choose **Run selected plugins in isolation**. A separate status row reports each worker. Effects with sidechains or bypass automation and frozen tracks are excluded. Select **Test effect in isolation** on a skipped plugin. The diagnostic uses a bounded 48 kHz queue and a fixed compensation delay. Late responses, excessive latency or a stalled child can produce dry audio. Check the dry-frame count, queue and slot latency changes. In a continuous test the graph can keep running on aligned dry audio. Choose **Restart failed plugin** to reload the saved state in a new worker process. The virtual graph keeps its timeline and delay. After dry fallback the returning wet signal fades in over 5 ms. This also applies when a temporary latency increase returns within the compensation limit. Check the acknowledgment, processed blocks, last fault and cumulative dry frames. A failed slot can stay dry while the rest of a virtual test continues. Inspect the longest dry interval and the wet-return count. Parameter changes in a virtual test affect only that instance. Device playback needs separate testing. Plugin processing time and virtual callback scheduling delay are measured separately. A successful graph run alone does not establish that the effect processed audio.

This diagnostic excludes sidechains, bypass automation and frozen tracks. Standard device playback loads plugins in the host unless the user restores an eligible instrument or effect in isolation. The child process has the user's permissions. Only load trusted plugins.

## Seek during an isolated audition

Start **Isolated transport** and use the main playhead to seek, rewind or stop the child. The child reports the latest playhead position, maximum individual slot latency and the number of observed latency changes. The CLI can route an audible audition with `probe_playback` using `audible:true` and `bridge:true`. Omit `audible` for a virtual 48 kHz test without a device.

Use either `authorize` or `bypass` with a slot's track, slot, path and revision. Bypass removes one unfrozen VST3 effect from this audition only. Other skipped slots remain masked. A lost device, stalled playhead or changed revision ends the audition. Restart explicitly after checking the issue. The bridge controls one playback graph in a separate process. Recording, native plugin windows and regular playback still use their existing host.

## Auditioning a saved project

In Project Settings, run the virtual playback diagnostic or choose playback in a separate process. The latter plays a snapshot on a matching output device. A subsequent edit or a stop command cancels it. In safe mode the one-time playback button lets a selected skipped slot load in the worker without restoring it to the host. Only authorize plugins you trust. Process isolation limits crash propagation and provides no security sandbox. A worker failure leaves the project open. Normal transport, input monitoring and native editors keep their usual in-process behavior.

## Before exporting

WAV, FLAC and stem exports capture open native editors before creating the offline project. An editor change can invalidate an existing review. Refresh it before rendering a candidate. If a loaded VST3 can no longer resolve a saved parameter or automation target, the render stops. Inspect the affected slot and update the mapping.

A frozen track with mute automation uses the live signal path for a pre-fader stem so that a mute already printed into the freeze cannot leak into the stem. Keep the original media and plugins available. Post-fader stems retain mute automation.

## Moving a project

Verify the collected folder before editing. A successful check covers the files listed in the manifest. Install required sound packs and external plug-ins separately. A collected project carrying external plug-ins opens with slots skipped each time. Check the vendor and file before authorizing a slot. For a changed installation path, choose the local copy of the same plug-in class. Explicit safe mode and interrupted startup restrict path selection.

The development build can run a two-second diagnostic at 48 kHz with 256-frame blocks in a child process. It reports levels, callback overruns, sampled latency changes and fallback instruments. Physical device latency and live plug-in stability require separate checks.

Use trusted Windows x64 plugins. Add an instrument on a MIDI track or insert an effect on a track, bus or master channel. Scan before selecting a class. A single bundle can expose multiple classes.

1. Query the catalog after scanning. Keep both the path and the class UID.
2. Use `inspect_plugin_parameters` to discover writable parameters, choices and native IDs. Page through results. A list position is not a stable automation target.
3. Route the output to a bus or add a send. Check dry and wet paths, polarity, gain, latency and tails. Sidechain support depends on the plugin's actual input buses.
4. Save a copy and reopen it. Confirm class identity and state before resuming edits. Use `relink_plugin` when the original path is unavailable.

Scan isolation does not provide runtime isolation. A crashing or unresponsive plugin can affect the entire session. Save backups and test updates on a copy. For a timing report include sample rate, buffer size, routing, plugin version, relevant parameter changes and a short synthetic impulse example.

The [audio host](../src/studio/tracktion.cpp) and [build patches](../cmake) implement the bridge to Tracktion and JUCE. The VST3 SDK license applies to the SDK. Individual plugin licenses remain separate.

## Recovery in development builds

If initialization was interrupted, the next open skips external plugins. Restoring a slot authorizes that instance in this session. After resolving the issue, retry normal startup on the next open. Keep an independent backup.

File exports with VST3 plugins use a separate process. Use an asynchronous export for cancellation. The host verifies the output and publishes it after rendering succeeds. Repeating an interrupted single-file export to the same destination checks the publication journal. Playback, freeze and manual slot restoration still load plugins in the host.

Launch the desktop application with `--safe-plugins <project.bar>` or the CLI with `--project <project.bar> --safe-plugins`. Start with the project closed in other instances. VST3 slots are skipped for this session. Save a backup before restoring a slot. Restoration loads code in the host process and can crash it. Resolve skipped dependencies before rendering.

## Dynamic EQ

The built-in dynamic EQ starts at 6.5 kHz with a 6 dB maximum cut. Adjust the threshold and Q for the recording. The stereo detector shares one envelope. Transient gain and stereo width can raise peaks, so check the master after adjusting either. Use the compressor for a keyed sidechain. Edit existing bypass curves in the automation lane. The slot switch preserves those curves.
