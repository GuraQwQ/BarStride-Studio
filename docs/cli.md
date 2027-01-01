# JSONL CLI

## Editing and mixing in the source build

Back up the project, conversation and media before using this build. Saving writes format 14. Keep a format 13 copy for Alpha 5.

### Audio and vocals

Use `preview_repair` with `clip`, `revision`, `start_frame` and `end_frame`. Frame ranges are relative to the original clip and exclude the end. Select at most 10 seconds and 960,000 frames. The result includes `levels`, a base64 WAV and a `source` identifier. For a comparison, pass that identifier as `expected_source` and add `spec` with a range inside the preview, `mode`, `low_hz`, `high_hz` and `strength` above zero through 1. Choose `declick`, `dehum50`, `dehum60`, `denoise`, `declip` or `spectral`. Use `dispatch.repair_audio` with the same clip, revision, expected source and spec. A successful repair creates a new recording. Undo restores the previous reference.

In `search_audio.phrase`, refine a syllable with `phoneme`, an absolute `vowel_frame`, `consonant_ms`, `slide_cents`, `slide_ms`, `vibrato_cents`, `vibrato_hz` and `protect_breath`. Check `phrase.syllables` and audition the proposed operations. For a single placement with a length, `warp` pairs absolute source frames with ticks relative to the placement.

Use `dispatch.slice_samples` with `track` and up to eight `slices` requests. Each takes `key`, `count` (2–16) and optional `transient`, `boundaries` or destination `keys` (36–51). Include one `midi_start` to write the original rhythm. The Agent can propose `slices` in `propose_track_instrument`. To replace all pads using the same sample on this track and rescale their boundaries, pass `track`, `key`, `path` and `replace_source:true` to `dispatch.set_drum_pad`.

### Performance and routing

Send up to eight stages to `dispatch.set_midi_chain`. The clip snapshot exposes `midiChain`. Clip and section harmony analysis uses the processed performance. The overview from `inspect_candidate` lists all available operation details, including each return and send. Source notes stay editable. A range cut that would change the arpeggio or groove is rejected. Split at a rest or temporarily bypass the affected stages. The processing applies to transport playback, rendering and MIDI export. Set `bypass:true` per stage or clear the chain with `[]`. Intervals and transposition use semitones, steps and offsets use ticks, and gate and strength are percentages. The other arpeggio orders are `up` and `down`. Use the current revision and clip ID in place of the example values.

```json
{"op":"dispatch","action":{"kind":"set_midi_chain","clip":2,"revision":7,"chain":[{"kind":"chord","intervals":[4,7]},{"kind":"arpeggio","step":240,"gate":80,"order":"up_down"},{"kind":"groove","step":240,"offsets":[0,40],"strength":50},{"kind":"transpose","semitones":2}]}}
```

- In `dispatch.switch_take`, give both `start` and `end` in absolute ticks to replace a subrange. Keep the current `group`, `output`, `index` and `stamp` and select a source `clip`. Linked microphones share cuts across tempo changes.
- Give each input in `dispatch.set_track_inputs` an optional `playback` array of backing sends with `track`, `output`, `db` and `pan`. Use even output indices from 2, tenths of a dB and pan from −100 to 100. Sends follow inserts and precede the track fader. Keep the same routing while recording. A backing feed cannot include a live input monitored through the main mix, even through a bus. Use a dedicated monitor output.
- Use `dispatch.link_faders` with `tracks` and `enabled` for relative moves. Check `project.faderLinks`. Remove volume automation before linking. For `dispatch.mixer_edit`, set `edit.kind` to `rack`, supply `tracks`, up to eight `serial` effects and up to four `parallel` returns with `name`, `effects`, `db` and `tap`. Agent proposals use `propose_mixer_edit`.
- Insert `multiband_compressor`, `de_esser`, `transient_shaper`, `convolution`, `stereo_imager`, `phase_align` or `mastering` with `add_effect`. Convolution supplies room, plate and hall responses. The mastering ceiling limits sample peaks. Check true peaks separately after export.
- Read `video_timeline` without arguments or send `timeline` with `cuts` and optional audio clip ID `anchor`. Each cut stores `file` (filename only), `fingerprint`, `from_frame` and `to_frame`. Keep the local `.barstride-video` folder beside the project and relink the original files by fingerprint on reopen.

## Passage listening, collaboration and recovery

Call `agent_tool` with `name:"plan_listening"` and optional `first_bar`, `last_bar` and `bars` (1–16, default 4). Windows follow section boundaries and the 30-second limit including pre-roll. Use `next_bar` to continue after a page of up to four windows. The plan itself sends no audio. With explicit audio authorization, use `listen_excerpt` with `mix:true` and both bar numbers to hear the mix. Both tools accept `source` (`original` by default or `candidate` for a single enabled proposal) and an optional source `track` for solo playback. Mix receipts identify the rendered projection and candidate version, include the WAV SHA-256 and report `audio.waveform`. External callers must also supply `audio_input:true` and receive a temporary WAV without pre-roll.

A pitch or timing proposal can include a `tuning_check` window. In ordinary editing, the built-in Agent defaults to auditioning the candidate solo. When `has_accompaniment` is true it also checks the same bars of the mix under `tuning_check.mix`. Each window uses a tool call. The Agent reserves calls for pending edits and uses local measurements when model listening is disabled or unavailable. External clients can pass its track and bars to `analyze_mix` or `listen_excerpt` with `source:"candidate"`. An audition failure leaves the staged edit intact.

The window reports clip edges as `clip_start_s` and `clip_end_s`, measured from the start of the selected bars. A negative start indicates a clip that began earlier. `audio.waveform.peak_s` locates the sample peak and is null for silence. During a regular editing conversation, the built-in Agent can make one local revision using evidence from that window. Inspect `conversation.trace[].perception.tuning_review` for the original and revised measurements, an optional listening vote, the recommended take and the reason. The revision and voting tools require the live editing session. When the Agent supplies a reference lyric and both same-window transcripts, `vote.lyrics` reports `characters`, `first_errors`, `revision_errors`, `first_cer` and `revision_cer`. The character error rate divides edit distance by the number of reference letters and digits, retaining case and repetitions. More transcription errors keep the original draft selected. The comparison requires both mixes when accompaniment is present. These counts describe the supplied transcripts and do not establish independent recognition accuracy. Use the existing variant controls to audition either draft before accepting.

Only the built-in production Worker can use `propose_listening_memory` with `evidence_id` and `text`. It needs a receipt for audio actually delivered in that turn. Recommendations carry the bars and source revision and require candidate approval. Use `set_project_memory` with the current revision to edit or remove notes. Turning memory off with `set_memory_enabled` prevents new proposals and excludes project memory from subsequent model context. Historical notes can be out of date.

In a score part, `notes_per_bar` estimates 1–128 notes for scheduling. A task with `"motif":{"task":0,"direction":"Keep the upbeat and change the ending"}` uses an earlier task as a creative reference. On `team_resume`, pass a zero-based `redo` with a new `motif` or `detach_motif:true`. Independent `depends_on` constraints remain. Use actual part indices after automatic splitting. Use `team_cancel` with `pause:true` to retain completed tasks, then `team_resume` with the current team ID. Resuming keeps usage and outstanding cost uncertainty.

In each calibration window, `lead_margin_db` compares lead midrange energy with the other measured tracks before adjustment. `masked_percent` counts active frames where competing energy in occupied bands reaches the lead level. `onset_collisions` counts midrange attacks within 30 ms. Check `compared_tracks` because follow-up windows can exclude drums. `dynamic_range_lu` gives the difference between the loudest and quietest measured output windows after adjustment. These are listening cues. Intentional doubling can also produce a high score.

Use `dispatch.pause_render_queue` to keep a queue. A compact snapshot lists `render_queue_recovery` when one is interrupted. Inspect every absolute destination. Supply its `id` to `dispatch.resume_render_queue`. For a candidate, restore the same proposal and supply the current `review_id`. The app verifies project and asset identity, mix selection, destinations, manifests and completed files before continuing. No export starts on open. Keep the sidecar next to the project on the same machine. Use `dispatch.discard_render_queue` with the ID to remove the record or `dispatch.cancel_export` to stop a running queue. Completed files stay in place.

## Step patterns and edits

Use `agent_tool` or `propose_batch` for edits that must be reviewed. The same candidate can be auditioned from the desktop.

```json
{"tool":"propose_step_grid","args":{"clip":2,"title":"Kick","grid":{"step":240,"swing":0,"seed":7,"rows":[{"pitch":36,"cycle":8,"cells":[{"at":0,"velocity":104,"probability":100,"repeat":1,"shift":0,"gate":80}]}]}}}
```

A row repeats every 1–64 steps. Use up to 32 unique pitches, a step length of 60–3840 ticks, swing up to half a step, and a zero-based cell position. A cell has velocity 1–127, probability 0–100, repeat 1–8, signed shift up to half a step and gate 1–100 percent. Playback and export use the same seeded notes. `read_clip_notes` returns `step_grid`. Use a duplicated clip for a variation. Changing the seed preserves manual edits and deletions for existing cells. Range cuts preserve the original step numbers, cycle phase and manual overrides.

With `propose_midi_transform`, use `ids` for a selection within the authorized clip. Additional kinds include `arpeggio` and `strum` with signed tick spacing, `chop` and `retrigger` with 2–32 divisions, `flam` with a 1–240 tick delay, `grace` with a signed semitone interval, `crescendo` with a velocity delta, `reverse` and `groove`. Chop divides each note’s expression at the original times and holds the value at each cut. Retrigger fits the full curve to each new note. The limit is 2,048 actual edits. For groove, supply the grid in `amount` and up to 64 signed offsets in `groove`. A custom drum instrument proposal may include `slice:{key,count,transient?,boundaries?}` to prepare consecutive pads before sequencing.

For a shared edit across tracks use `dispatch.arrange` with an edit such as `{"op":"range","tracks":[1,4],"mode":"ripple_delete","start":3840,"end":7680}`. The tick interval includes the start and excludes the end. Modes are `split`, `erase`, `insert`, `ripple_delete` and `duplicate`. Include all related take sources and comp tracks. Frozen or locked tracks, unsupported cuts across linked automation and unsafe retiming are rejected. With whole-project authorization, `propose_range_edit` takes a title and the same edit without `op`.

## Mixer actions and team comparison

Measured gain and calibration proposals retain a fingerprint of their media dependencies. Replacing a source invalidates the measurement even if the file name and length stay the same. The draft stays available. Restore the original material, disable the measured group or measure again before acceptance.

Use `dispatch.mixer_edit` with `edit`, or pass its contents to `propose_mixer_edit` to review first. A parallel return takes `kind:"parallel"`, `tracks`, `effects`, `name`, send level `db` and `tap`. It keeps the dry signal. Use `kind:"trim"` with tracks and a relative gain in dB. Use `kind:"map_cc"` with a source MIDI clip, CC number, target track, target and normalized integer min/max endpoints from 0 to 1000000. The target lane must be empty. This writes automation from recorded events. Changing the source controller invalidates its pending mapping.

To compare a reviewed team mix with a calibrated pass, add `balance` to `team_stage` and poll activity. An example using three tracks and two measurement windows follows.

```json
{"tracks":[1,4,7],"windows":[[17,18],[33,34]],"lead":1,"max_boost_db":3,"restore_backing":true,"render_budget":9}
```

Use 1–8 active source tracks and 1–3 windows with inclusive bar numbers. Choose a main window in which every selected part plays. The explicit extra render budget must cover one reference, all windows and their stems. Only enable backing automation with permission. It requires at least two nonoverlapping windows and caps the actual work at 14 renders. A temporary lead treats unassigned companions as chords for this pass. It does not change track roles. The team default boost ceiling is 3 dB. `propose_mix_calibration` also accepts `lead` and `max_boost_db`. Check `meter.balance` and compare the proposed version with the preserved mix. Staging does not accept the work.

## Media, video and batch delivery

- `browse_media` lists registered banks. The most recently scanned directory index is reused until a change notification. A scan allows up to 200,000 entries. The value of `analysis.source_key_origin` is `input`, `filename` or `unknown`. The audio analysis estimates tempo. Use a bank or a one-off local directory with query, offset and limit. Pass an item ID as `media_id` to analyze it. Optional `source_key`, `source_bpm` and `tick` control the sync suggestion. `import_audio` can bind its source with `library:{bank,media_id}`. The desktop rechecks this binding. `match_media_timing` takes just the source metadata and a project tick. It returns a speed ratio and a key shift, using relative keys across major/minor.
- `search_audio` accepts `guide_clip` and `guide_offset`. For one syllable across adjacent notes set `note_count` from 1 to 16. Or specify `melisma` as pairs of relative tick and MIDI pitch. Use `phoneme` and an absolute source `vowel_frame` to refine pronunciation and preserve the onset. Each target segment requires at least three voiced points. Review the voiced region and any issues.
- `video_index` includes `duration_us`. Optional `cuts` in `mux_video` selects 1–64 ordered source ranges with inclusive `from_frame` and exclusive `to_frame`. Cuts can repeat. Supply both `video` and `fingerprint` on each cut from another source. Edited output uses H.264 and AAC and reports `edited_frames`. Without cuts the video stream is copied. The soundtrack comes from the selected WAV starting at the project offset.
- `plan_render_queue` takes bar windows and optional tracks and render spec. It returns proposed entries with relative names and writes no files. For local output, use `dispatch.start_render_queue` with revision and 1–32 entries containing absolute path, stems flag and spec. Set `spec.stem_tracks` to restrict stem IDs. A stem entry produces a directory including the mix. A file entry writes WAV or FLAC. Add `review_id` for candidate previews only. New destinations must be unique. The queue checks the RIFF size limit for every WAV before starting, including fixed tails. Automatic tails are checked again when resolved. A change to transcription solo stops the next preview. Check `transcription_solo`, `mix_tracks` and `routing` in each manifest. Watch `export.queue` for completed and failed paths. `cancel_export` stops pending work and preserves completed output.

## Lead sheets, continuous vocals and local review

Use `team_start` with a melody part. Give that part explicit bar bounds and an optional `vocals` array. The guide is monophonic. The following part uses MIDI clip 2, a registered voice source clip 50 and an existing blank audio track 57.

```json
{"clip":2,"role":"melody","first_bar":1,"last_bar":2,"vocals":[{"source":50,"track":57,"labels":["turn","a","round"],"note_offset":0}]}
```

Each label consumes one guide note in time order. Use one label per syllable or phoneme. The source must be unlocked, unwarped, unlooped and no longer than 30 seconds. Optional `boundaries` contains all internal cuts in absolute source frames. Leave at least 40 ms between cuts, including the edges. Up to four phrases per part, 32 per team and 16 vocal destination tracks are allowed in addition to 16 MIDI tracks. Keep the destination free throughout those bars. Each phrase needs a candidate group. Check the actual tick lengths and flagged cuts in `meter.vocal_timing` and audition the result. This aligns a recording and does not synthesize a singer from text.

For a new pass, append a part with `"reprise":{"task":0,"transpose":0,"velocity_delta":-6}` through `team_resume`. This copies a reviewed same-role score into the new bar range. The source is a zero-based task index. Transpose by up to 24 semitones, adjust velocity by up to 63 and leave drums untransposed. The copy is independent. A local redo or merge must keep syllable assignments outside its window unchanged. Lock the destination with `team_lock` to protect its guide as well. Use `team_stage` to audition. Only accept after user approval.

For direct editing, set `fit_notes:true` beside `phrase` in `search_audio` to shorten infeasible long syllables. Inspect `shortened`, `issue` and `review_boundary` before proposing the returned operations. Pass a MIDI clip ID as `phrase` in `list_personal_presets`. A non-null `recommended_id` is the first compatible preset on this page with full coverage, a matching preferred range and available samples. Load it into a candidate using `propose_track_instrument`.

## Variable frame rate and video export

Set `BARSTRIDE_VIDEO_TOOLS` to the absolute local folder containing your own ffprobe.exe and ffmpeg.exe. Call `video_index` with an absolute `video` path. It returns `timestamps_us` in display order and a content `fingerprint`. Pass one timestamp to `time_map` as `video_time_us` with the optional `video_start_tick`. Omit `video_frame` for this lookup. Indexing accepts up to 200,000 strictly increasing frame times. Use the timeline relative to the first frame. The original offsets are available as `first_pts_us` and `container_start_us`.

For an audio preflight, call `inspect_video_audio` with `audio`, optional `video_start_tick` and the final `duration_us` from the index or the sum of the selected frame ranges. Check `padding_seconds`, `audio_offset_seconds`, `project_revision`, `mix_revision` and `source_status`. The latter identifies a matching project snapshot (`current`), a different version (`different`), a preview (`candidate`), a stem or partial mix (`partial`), a file that differs from the manifest (`changed`) or an unverified source (`unknown`). This compares the WAV digest and the project projection. External files and live plugin state require separate checks. Pass the complete result as `audio_check` to recheck the source and duration at export.

Call `mux_video` with the same `video`, its `fingerprint`, a full mix WAV in `audio`, a new MP4 destination in `path` and the same `video_start_tick`. The fingerprint is optional for CLI clients and required on desktop. The command trims the audio start using project time, replaces the soundtrack with AAC and copies compatible video into MP4. It preserves the original files. Neither command sends video to the model.

## Team production and polling

Use the unrestricted workbench for these user-initiated actions. Replace the revision, clips and selection with values from your project. Agents using candidate-only access cannot start a team or accept its work.

```jsonl
{"op":"dispatch","action":{"kind":"agent_control","operation":{"op":"team_start","plan":{"revision":12,"first_bar":1,"last_bar":4,"parts":[{"role":"melody","clip":2},{"role":"bass","clip":5}],"prompt":"Write a sparse four-bar answer in D minor.","selection":{"connection":"default","model":"your-model"},"token_budget":24000}}}
{"op":"poll_activity"}
{"op":"dispatch","action":{"kind":"agent_control","operation":{"op":"team_stage","id":"CURRENT_TEAM_ID"}}}
```

Read `poll_activity.team` or `snapshot.conversation.team`. Refresh the ID after every transition. A plan covers 1–128 bars, up to 16 MIDI tracks plus 16 vocal destinations and 256 tasks. Beyond 64 tasks, adjacent note assignments can share a candidate group if they have the same clip, role and replacement permission, stay within 32 bars and preserve dependency order. A 128-bar plan with 16 writing tracks can fit the default 128 groups. Check `group_count` and the one-based `parts[].group`. Use zero-based task indices for dependencies and revisions.

- With no explicit boundaries, the planner divides the score by part, density and note or controller boundaries. Use explicit windows if you need to control the task indices.
- Each part accepts `clip`, `role`, `first_bar`, `last_bar`, `instruction`, `depends_on`, `replace` and `notes`. Roles are `melody`, `chords`, `drums`, `bass`, `expression`, `instrument` and `mix`. An `expression` task names one `controller` such as `cc64` or `pitch_bend`. Optional `points` contain `{tick,value}` relative to the task start. Restore the outgoing state within the window when it would otherwise affect later music. Explicit writing windows cover at most 16 bars. Dependencies are zero-based indexes of earlier tasks. `replace:true` authorizes a rewrite inside that range. An `instrument` job chooses one of 1–8 allowed built-in IDs in `choices`. Assign at most one instrument and one static mix change per track, with mix last. Whole-track jobs depend on the preceding work for their track.
- After subdivision each imported writing job uses 1–128 `notes` arrays of [start, length, pitch, velocity] relative to the assignment’s first bar at 960 ticks per quarter. They skip the corresponding generation request. The reviewer receives a score summary for larger works.
- Set `batch_size` for 1–256 production calls per run and `render_budget` for cumulative mix measurements. Resume a paused team to launch the next batch. A missing render receipt retains the reserved budget. `selection` handles production. Optional `review_selection` pins a connection and model for the read-only review. Start, resume and rebase accept these fields. Charges can remain unknown.
- Read `meter.windows`, `meter.overlaps` and `meter.focus_task`. Overlaps identify a few simultaneous unisons and semitones worth checking. They can be intentional. The remaining bars have no audio measurement.
- A ready team can start another pass with `team_resume` and `append`. Pass the current team ID and new assignments. Explicit dependencies use global task indices. Provide bar limits for local work. Whole-track changes affect other clips on the track too. Append, local redo and manual rebase are separate operations.
- Each attempt reports `reviewer` and `usage` in input, output, cache read and cache write order. Missing figures are unknown. A retry still counts as a request.
- `team_resume` takes a current ID, optional zero-based `redo`, optional `guidance` for that redo, explicit `selection` and cumulative budgets. Dependent model tasks are invalidated. Fixed imports stay fixed unless named for regeneration. `team_rebase` takes the ID, current `revision` and a sorted `refresh` list of directly affected jobs. Start with an empty list, inspect the conflicts and explicitly authorize each affected job. Rebase accepts the same connection and budget fields. Specify both connection and model when switching. Unknown prices pause work under a cost ceiling. Only `clear_cost_budget:true` removes the ceiling.
- To create alternatives, keep the reviewed team ID, run `team_resume` with a short `title` (up to 48 characters), restore the common version, and resume with a different title. Use the latest team ID after each operation. `versions[].changed` compares the results of shared tasks. Also check `tasks` for appended assignments.
- `team_pin` takes `id`, `version` and `pinned`. Keep up to five historical versions pinned. Restoring one opens a working copy and leaves the original in history. Read the new team ID after a pin, lock or restore.
- Send `team_merge` with `id`, historical `version`, zero-based `task` and optional `additional` picks. Each pick names its own version and task. For notes, supply a non-overlapping `window:[lo,hi]` in ticks relative to that task. Both endpoints of a note must fit. Crossing notes remain in place. For expression, instrument or gain, omit the window and take the whole task. The limit is 64 picks.
- Set `preview:true` and read `team.merge_preview` in `poll_activity`. Remove conflicts by index, check downstream tasks in `refresh`, review the windows and inspect the budget. Resubmit the same picks with `preview:false` to run. The workbench validates the full set again. The result still needs your review.
- For `team_rebase`, send the current revision, `preserve` and `preview:true`. Inspect `team.rebase_preview.changed` and the full dependent set in `refresh`. To proceed, put the approved direct task numbers from `changed` in the request's `refresh`. `minimum_tokens` is a lower bound. Additional model output, retries and the final review may require more. If `note_conflicts` lists a manual note and `can_keep` is true, put that task number in both `preserve` and `manual_priority`. Preview again before approving the updated `changed` list. Only intersecting proposed notes are removed. Locked parts, an empty remainder or changed dependencies can prevent this choice. `pass_usage` reports work by production pass. Missing prices remain unknown.
- For a reviewed note task, send `team_resume` with `redo` and `window:[lo,hi]` in ticks relative to the first bar of the task. The end is exclusive. Notes crossing either edge stay intact. After manual inserts, `team_rebase` accepts `preserve:[task_index]` on additive tasks. Conflicts still require explicit refresh.
- Use `team_lock` with `id`, `track` and `locked` to protect a track’s reviewed assignments. Use the new team ID after each change. Unlocking and restoring a previous review remain available after a manual edit. Rebase before continuing.
- `billing` groups attempts, requests, interruptions, token and cache counts by role, connection and model. Missing usage and incomplete prices stay null. Check `failed`, `missing_usage`, `tokens` and `elapsed_ms` per group. Durations sum individual attempts and can overlap. Inspect `meter.controllers` for declared support and `meter.overlaps` for pitch intervals and simultaneous onsets. Repeated notes and intentional unisons can appear there.
- Use `team_restore` with the current ID and an optional `version` from `versions[].id` to restore one of up to six prior reviews. Omit the version for the latest one. Use `team_cancel` to discard or `team_stage` to combine a ready version. Alternatively use `team_goal` to create checkpoints and `goal_review` to open the final candidate. Closing review with `discard` and the current `if_review` keeps the checkpoints. Canceling the Goal returns to team editing. Accepting or delivering still requires user approval.
- Use `inspect_clip` with `source:"candidate"` to read the projected score. With `inspect_candidate`, use `group` and `limit` for full edits. New notes can include `preview_note_id` and `preview_clip_id`. A status poll supplies no edit credentials.

For example, replace the IDs and instrument choices with values from the current project and installed catalog.

```json
{"op":"dispatch","action":{"kind":"agent_control","operation":{"op":"team_resume","id":"TEAM_ID","append":[{"role":"instrument","clip":2,"choices":["builtin:synth/soft_pluck","builtin:synth/warm_pad"]},{"role":"expression","clip":2,"controller":"cc11","first_bar":1,"last_bar":4},{"role":"mix","clip":2}]}}}
```

After a revision, `team_stage` or `team_goal` can keep both reviewed versions when their media still match. Inspect the active variant and the alternative in `inspect_candidate`. Pass the other index in `compare_render.baseline_variant`, plus `expected_review` (the current `candidate_review_id`) and `expected_candidate`. The `original` output is then the other candidate. Each side carries its own candidate evidence. Set `loudness_match:true` to compare at matched loudness.

Use `start_candidate_preview` with `stems:true` and a new directory as `path` for an unapproved mix and stems. Pass the current `revision`, `review_id` and e.g. `spec:{"stems":["post_fader"],"tail_ms":1800}`. Verify the directory with `verify_package`. The report carries `preview_review_id`. Formal Goal delivery still requires approval.

Use `dispatch.start_save` for a background snapshot. Poll `saving`, `saved_revision` and `save_error` in `poll_activity`. A successful launch only means the save started. A changed revision cannot be overwritten by an older snapshot. After `dispatch.cancel_save`, wait for `saving:false` before starting another write. `dispatch.save` still waits for the file to be published. In `poll_activity.edit_timings`, check `save_revision`, `serialize_us`, `sync_file_us`, `publish_us` and the last MIDI refresh `graph_us`. Timings are in microseconds. Idle MIDI clip moves in projects without VST3 can leave the playback revision behind until playback, recording or `retry_projection`.
For a continuous virtual test, send `adjust_probe_slot` or `restart_probe_slot` with the original `authorize`, current `probe_id` and `generation` from that slot’s `restart_ack`. For a temporary adjustment, include a parameter ID and integer `value` from 0 to 1000000. Wait for `parameter_ack` to reach `parameter_sequence` and check `parameter_rejected`. A restart reloads saved settings. `dry_ratio` is the fraction of classified frames that used dry fallback. `fade_frames` counts frames blended when the wet signal returns. Compare `raw_return_step_ppm` and `return_step_ppm` for the largest single-frame jumps at those transitions, expressed in millionths of full scale. If one effect fails to load in a multi-slot probe, read `load_error` and the dry-frame count. For a single supported slot, omit `additional`. Omit `bridge` for a short, read-only probe.

Use `restore_folder` with `directory` and `preview:true` to list `planned` and `unresolved`. Run again without preview to recheck and restore. `verify_package` reports local instrument availability separately from package integrity. Use `instruments[].bank` and `local_bank` to check bank content and installation receipts. Missing samples, changed content, version differences and unavailable evidence have separate statuses. A plugin catalog match does not authorize loading. Check the rights to share recordings and samples. External plugins still require local authorization.

Use `switch_take` with `fork:true` to rebuild the selected takes on new tracks and keep manual edits on the originals. This uses the recorded sources and original segment plan.

For two aligned stereo 48 kHz stems up to 30 seconds, call `measure_render` with `path` for the other track and `lead_path` for the lead. A positive `stem_balance.other_minus_lead_db` means more energy in the other stem between 250 and 2500 Hz during active lead frames. Null means the ratio is unavailable. Check both stems and the mix by ear.
For multiple plugin slots, use `probe_playback` with `bridge:true`, `isolate:true`, `audible:false`, one `authorize` object and up to three additional authorizations in `additional`. Supply a distinct current track, slot, path and revision for each. Read `probe.isolations[]` by track and slot. Within each row compare `restart_ack` with `restarts`, then check `worker_ready`, `status`, `processed` and `dry_frames`. The primary slot also appears under `isolation`. Compare the plugin report `slot_latency` and the bridge-inclusive report `total_latency` in frames. For an isolated instrument, `first_note_on` and `first_wet` are one-based observations since the last seek or restart. Zero means unavailable. When both are detected in order, `note_to_wet_frames` includes instrument attack. Hardware round-trip and offline alignment need separate measurements. Wait for `seek_ack` to match `seek_sequence` after a seek.

Use `probe_playback` with `isolate:true`, `authorize:{track,slot,path,revision}` and without audible output to test a VST3 instrument or effect with mono or stereo output. Inspect `poll_activity.probe.isolation` for processed blocks, dry frames, queue pressure and latency. A degraded effect can pass aligned dry audio. An instrument can go silent. Check MIDI loss as well as timing. Add `bridge:true` for a continuous virtual run. After a stall, exit or unsupported latency, `restart_probe_slot` takes the identical `authorize` object and replaces just the worker while the graph continues on aligned dry audio or silence. Check `isolation.restart_ack` against `restarts` and confirm that processing resumes. Check `isolated_slot`, `restarts`, `prior_dry_frames`, `last_failure` and current segment `isolation`. See [plugins](plugins.md).

For eligible MIDI edits the session combines automatic saves. Poll `saving`, `autosaving`, `saved_revision` and `save_error`. Only the published revision is durable. Use `save` for a synchronous write. Check playback separately with `playback_revision` and `sync_error` in the compact snapshot.

Use `arrange` with `edit.op="bend_range"`, `clip`, clip-relative `tick`, `semitones` (0–127) and optional `cents` (0–99). The command writes RPN 0 and clears parameter selection. Conflicting parameter sequences are rejected. Verify instrument response separately. A shared pattern is detached before an edit.

Use `arrange` with `edit.op="loop_selection"`, `clips` and an absolute `end` tick to extend aligned audio loops together. Each track contributes one clip. A shorter end, mismatched timing, source frame range, warp or phase rejects the batch.

Other commands include `probe_playback` with `bridge:true` for transport control, `seek_probe` (tick), `list_personal_presets` with `phrase`, and `arrange` with `warp_selection` (aligned clips, `markers` of absolute source frame and clip-relative tick pairs, optional `crossfade_with` containing one overlapping partner per track), `crossfade_selection` (clips), `map_articulation` (clips, absolute at, name), `finish_expression` (clip, local tick) or `region_gain` (clip, optional linked_clips, absolute start and end ticks, gain_db).

## Whole-project edits and review

The following JSONL requests show independent operations. Use IDs from the open project and refresh the review ID after each candidate edit.

```jsonl
{"op":"dispatch","action":{"kind":"arrange","edit":{"op":"bars","action":"copy","first_bar":9,"last_bar":16,"before_bar":33}}}
{"op":"dispatch","action":{"kind":"agent_control","operation":{"op":"goal_resume","one_step":true,"selection":{"connection":"local","model":"studio"}}}}
{"op":"dispatch","if_review":"current-review-id","action":{"kind":"revert_candidate_region","clip":4,"start":3840,"end":7680}}
{"op":"measure_render","path":"D:/Music/revised.wav","compare_path":"D:/Music/first.wav","target_lufs":-18,"target_peak_dbtp":-1}
```

- The all-track bar command is a direct edit with one undo step. Use inclusive, one-based bar numbers from the original timeline. `insert` inserts that many silent bars at the start of the range under the local meter. `delete` closes the gap. `move` and `copy` insert before `before_bar`. `replace` copies over the same number of destination bars. Crossing notes and clips split at cuts. Check retriggers and audio fades. Unsupported Bézier cuts, linked takes, ambiguous MIDI controller state or partial automation links can block the operation.
- For an Agent arrangement, use `propose_batch` with `tool: "propose_section_arrangement"`. Its arguments require `section` and `arrangement_style` (`sustained`, `syncopated` or `arpeggiated`). Supply `chords` if the section lacks a saved progression. Optional `parts` select chords, bass and drums. Read `review_groups` for the assigned groups and created IDs. A changed allocation invalidates dependent edits. Use the standalone arrangement action to compare styles.
- Start or resume a Goal with `one_step:true` to pause after the next unfinished milestone. A final milestone enters review. Resume normally to keep the resolved provider and model. Supply `selection` only for an explicit change. The new provider receives the current work context. Checkpoints, consumed budgets and previous attempts remain. A measured master peak at or above 0 dBTP pauses automatic continuation. When present, `attempts[].peak_window` records the loudest measured peak as start tick, end tick and dBTP. Missing data means unmeasured.
- On a revision with a preserved first draft, `revert_candidate_region` removes subsequent ordinary MIDI edits by onset in the half-open project tick range. Crossing moves and changed dependencies can require a wider selection or fresh review. Transcribed parts use `revert_transcription_region`. Neither action confirms the proposal.
- Check `automated_targets` on song tracks and routing output edges before editing a static fader or plugin parameter. The song overview also exposes `master_automated_targets`. Detached curves are excluded.
- `measure_render` streams existing 48 kHz stereo WAVs. The optional comparison file can differ in length. `comparison.match` gives attenuation in dB for each file, based on full-length integrated loudness and the chosen peak ceiling. `delivery.gain_db` is a linear gain estimate for targets from −36 to −6 LUFS and ceilings from −18 to 0 dBTP (default −1). Check `peak_limited` and `review_full_scale`. No gain is suggested at full scale. For more level under a ceiling, revisit the mix. `mono_power_ratio` compares average-channel mono power to the mean channel power. `stereo_correlation` uses normalized cross energy. `active_400ms_lufs` reports the 10th and 95th percentiles above the absolute gate. These percentiles are separate from standardized LRA.

Build with `.\studio.ps1 -BuildCli`. An open desktop project and CLI clients share one session. Keep the DLL beside the executable. Read and write UTF-8 with one JSON object per line. An input line is limited to 4 MiB.

~~~powershell
Get-Content examples/cli/inspect.jsonl -Encoding utf8 | .\.barstride\cli\barstride.exe --project 'D:\Music\Night Keys.bar'
~~~

Use a real existing project path if you want to inspect it. A new path can create a new project. The [demo client](../examples/demo-project/create.mjs) shows how to keep a session open, collect assigned IDs, handle errors and submit a proposal.

## Check listening and compare passages

The session setting `set_perception_assist` takes effect on the next task. Choose `auto`, `off`, `light`, `standard` or `enhanced`. Auto always uses at least Light. Off disables automatic evidence collection and specialized listening tools for the Agent. Local CLI analysis and explicitly authorized audio input remain available. Light and higher include timing and level measurements. A model saying it heard a clip and a service completing a request are separate observations.
Save an audio-capable connection, grant listening permission and choose **Check audio input**. Alternatively send the following connection request and poll `snapshot.conversation.settings`. Up to two billable requests check a control without audio and the order of four synthetic tones. No project audio is read. Inspect `data.control`, `attached`, `accepted`, `reported_received`, `correct` and the individual `requests`. Only `status=verified` confirms success for this trial. Check other models or protocols separately.

```json
{"op":"dispatch","action":{"kind":"agent_control","operation":{"op":"connection","request":{"op":"test_audio","id":"default"}}}}
{"op":"analyze_transcription","clip":2,"focus":"guide","start_s":0,"end_s":8,"limit":32,"crosscheck":["mix","piano"]}
```

`guide` returns DSP events, alternative pitches and voices, instrument caveats, measured beats and project ticks for a single source window. Interpret `events` using the page’s `columns`. Seconds are relative to the window. Tempo can be missing or ambiguous by a factor of two. Use up to 16 seconds, 1–128 rows per page, the original audio and the default DSP with no filters.

Omit `crosscheck` to skip neural inference. Otherwise select up to three distinct sources. `mix` runs Basic Pitch directly. `bass`, `piano`, `vocals`, `guitar` and `other` use Basic Pitch after separation. `drums` uses transient detection after separation. Each source has its own `algorithm`, `source.source_id`, `index` and `next_offset`. Advance a common offset until all pages are complete. An individual failure produces an `issue` for that source. Never exchange event indices across sources. Audition a stem with `render_source`.
For a guide with `crosscheck`, read each source’s `against_mix` alongside its own events. Matching pairs exact pitches within 50 ms, one to one, with drums kept separate. The counts span the window. The page lists `unmatched`, `octave_layers` and `carry_in`. A row’s `index` belongs to that source. Each `mix_octaves` pair contains the mix event index and pitch. Sustained notes entering the window do not count as attacks. Check possible missing notes and octave layers by ear before editing.

A comparison can set `render_budget` from 1 to 10. Allow two renders for a new reference window. An unchanged window can reuse the measured reference and spend one render on the current MIDI. Check `reference_reused`, `render_budget.used` and per-voice `skipped` entries. The budget covers this call only. A new process starts with an empty reference cache.

In `compare_transcription`, `tail_delta_db` in `summary` and each bar compares the final 150 ms relative to average energy in the same window. A positive value means a stronger target ending. New attacks can affect it. Short or weak signals yield null. Adding edits after the first comparison in the same production task preserves a first draft. Retest the same reference, target track and range to read `first_pass`. Append to a single proposal with `propose_batch`, its current version and `keep_first:true`. Get IDs from `inspect_candidate.variants` and switch with `dispatch` action `select_variant`. Review and confirmation are still required.

## Recreate a recording as several parts

Use an original clip up to 30 minutes long. Repeat the first request until `complete` is true. Continue with `next_offset` to page by section. Substitute the current project revision and the returned `source.source_id` before staging. The example uses a project with no open proposal.

```jsonl
{"op":"analyze_transcription","clip":2,"focus":"structure"}
{"op":"analyze_transcription","clip":2,"focus":"structure","offset":0,"limit":1,"crosscheck":["auto"]}
{"op":"propose_batch","expected_revision":1,"expected_candidate":null,"groups":[{"tool":"propose_reconstruction","args":{"clip":2,"expected_source":"REPLACE_WITH_SOURCE_ID","parts":[{"role":"lead","performance":{"dynamics":true}},{"role":"accompaniment"},{"role":"bass"},{"role":"drums"}]}}]}
```

- Each section lists estimated tempo, key, similar earlier sections (`repeat_of`, zero-based), roles and flags. `region_frames` is relative to the clip. `project_ticks` uses the current tempo map. `index_range` addresses unfiltered whole-clip notes. All three ranges exclude the end. A supplementary `guide` has its own source IDs and indices. `guide_reused` indicates a cache hit. Failed checks can be retried.
- Select a continuous range with `region_frames` or omit it for the whole recording. Use each role once. Empty parts are skipped. Inspect `review_groups` for the resulting track, clip and group IDs. Each part accepts an installed built-in `instrument` and optional `performance` settings. Use `velocity_percent` (25–175), `gate_percent` (25–125), piano `pedal`, isolated lead or bass `bend` and pitched-part `dynamics`. These controls are inferred. A plan can use the same arguments in a `reconstruction` object with `action` set to `reconstruction`.
- With a first draft available, select the revision and dispatch `revert_transcription_region` with `group`, `start` and `end`. Pass the latest review ID as top-level `if_review`. The operation restores notes starting within the half-open range in project ticks. It leaves earlier sustained notes alone.
- Solo preview of new parts from one clip excludes the original. The original is still present on acceptance. Check the track mutes before confirming.
- Query `capabilities` with `command` set to `propose_batch.propose_midi_cc`. The controller is a string such as `"cc64"`, `"pitch_bend"` or `"program"`. Use up to 128 points per group. A `propose_note_batch` group takes 1–128 edits. Specify `operation:"add_clip"` to create a clip and, if needed, its track. `add_track` alone creates no clip to reference. Use `keep_first:true` once when appending the first revision.

### Check the rendered file

On a standalone CLI with file access, use a 48 kHz stereo render. This reads the file without rendering the project again. Supply an absolute path. The optional reference requires the file to start at project time zero and include the entire unwarped clip. No automatic time shift is applied.

```jsonl
{"op":"measure_render","path":"D:/Music/preview.wav","reference_clip":2}
```

Check `integrated_lufs`, `true_peak_dbtp`, `peak_dbfs`, `rms_dbfs` and `frames`. A null reading indicates insufficient signal or duration. `full_scale_samples` counts samples at or beyond the encoding limits. `clipped_samples` counts decoded values outside ±1. Integer files cannot reveal the original amount of overload. Use a floating-point render for gain decisions. `reference.envelope_r` compares changes in level with the source recording, using roughly 10 ms windows. It does not measure pitch or score accuracy.

### Run the reconstruction example

Use a dedicated project with just one source recording and no open proposal. Run the [example](../examples/cli/reconstruct.py) with a new output path. It stages a separate source mute when needed, checks up to three bars at different times, measures a 32-bit floating-point preview, tests a gain change and writes a 24-bit audition file. It leaves the proposal open for review. Check `peak_ok` and `final_render` before deciding on delivery. A preview with `peak_ok=false` is retained for inspection. Reduce the level and measure a fresh render before delivery.

```powershell
python examples/cli/reconstruct.py .\.barstride\cli\barstride.exe D:/Music/source.bar D:/Music/preview.wav --instrument builtin:keyboard/grand --follow-dynamics
```

With `--instrument builtin:keyboard/grand`, add `--compare-instrument builtin:piano/upright_kw` to audition the same notes on a second installed instrument. Repeat the option for more choices. The report includes distances and coverage. It leaves the choice to the reviewer. Optional `--gate-percent` (25–125) and `--pedal` use the new-track `performance` settings of `propose_audio_transcription`. Pedal events are an acoustic piano arrangement suggestion. Check releases and repeated notes against the recording. Leave pedal off when uncertain.

Omit `--instrument` for the four-part workflow. For a solo recording, pass the installed instrument ID to keep the pitched notes on one track. The example uses Basic Pitch if installed for clips up to 180 seconds, otherwise the cached whole-clip analysis. Optional `--follow-dynamics` tries a separate master curve on an unprocessed master at unity. It uses up to 128 points and at most 3 dB of adjustment. The script disables the group if the envelope correlation fails to improve, the true peak exceeds −1 dBTP, samples hit full scale or integrated loudness changes by more than 1 LU. Review any changes in articulation and balance by ear.

## Polyphony and voice assignment

The default `dsp` detector, `polyphonic-v13`, searches up to MIDI 108 subject to source sample rate. Leads may enter high registers. Weak attacks and short decays can be misidentified. Glockenspiel and similar instruments may sound an octave from their written pitch. Slow attacks may lag key presses. Check isolated stems or the original passage first. `verify_transcription` scores the actual reference MIDI pitches and onsets.

Single-window and `dsp_long` source IDs change with the detector version. Long recordings recompute older blocks. Analyze again after upgrading and use `source_id`, `voice_id` and event indices from the same run.

## Whole-piece piano transcription

Install **Piano CRNN** from Downloads. Processing runs on the local CPU. For an original, unwarped recording, use the piano option in the long analysis panel or query a clip for up to 1,800 seconds.

For acoustic recordings with a sustain pedal, you can opt into the local [Transkun V2 No Ext](https://github.com/Yujia-Yan/Transkun#model-cards) model for independent key release and pedal estimates. Install `transkun==2.0.1` and `soxr` in a dedicated Python environment with compatible PyTorch and torchaudio. The tested combination uses Python 3.12 and CPU PyTorch and torchaudio 2.7.1. Set `BARSTRIDE_TRANSKUN_PYTHON` to the absolute path of that environment's trusted Python executable before launching the app or CLI. Leave it unset to use the built-in Piano CRNN path and factory piano calibration. BarStride only uses the installed package, verifies the specific configuration and weight digests, and starts Python in isolated mode. No checkpoint or Python runtime is bundled. If the selected environment fails, fix the installation or unset the variable and analyze again.

Both engines use `piano_long`. Transkun returns `algorithm: "transkun-2.0.1"`. A `confidence_kind` of `decoded_event` means the decoder selected an event. Its value of 1 is a flag, not a calibrated probability. Enable `performance.pedal` to preserve physical key lengths separately from CC64 sustain. Each engine keeps its own analysis cache and correction indices. Saved drafts retain their original notes and pedal events when you switch engines.

```json
{"op":"analyze_transcription","clip":2,"backend":"piano_long","focus":"notes","limit":16}
```

Repeat until `complete` is true. Each call analyzes up to two new 26-second blocks, with three seconds of neighboring audio on either side. Page size changes the view only. The desktop background command `dispatch.analyze_long` takes `piano:true` and reports the mode as `longAnalysis.piano`. Use the resulting `source.source_id` in this `propose_batch.groups` item. The identifier includes the piano analysis version. After an upgrade, rerun analysis before using note indices for corrections. Saved drafts retain their own notes and verify the underlying recording when reopened.

```json
{"tool":"propose_audio_transcription","args":{"clip":2,"backend":"piano_long","mode":"polyphonic","align_to_beats":false,"performance":{"pedal":true},"expected_source":"SOURCE_ID"}}
```

Omit `track` to create piano tracks. With `performance.pedal` enabled, conflicting CC64 intervals and independent dry releases can produce separate tracks. This also applies within each role of `propose_reconstruction`. When a proposal splits, `review_groups` identifies each group, track and clip with its own `pedal_points`. Batch replies also include each group’s `created_ids`. The top-level track and clip refer to the first group, and `transcribed_notes` counts all groups. Each note appears once. The tracks group compatible pedal behavior and may differ from the original hands or channels. The proposal keeps the detected timing. A new strike closes the earlier key without lifting the entire pedal. A release under sustained sound is an estimate. Check repeated passages and neighboring attacks before relying on a key-up time. The model can confuse resonance and soft repetitions. With a strong waveform match to the bundled upright, BarStride measures damping against its individual samples. These measurements do not establish the same accuracy on other instruments or room recordings. The piano path writes CC64 from detected pedal intervals. It does not capture continuous half-pedal travel. The general `dsp_long` path remains available without a model.

## Revise, preview and preflight a selection

After `analyze_long` or `analyze_transcription` with `dsp_long` or `piano_long` completes, pass the full source ID and original event indices to `propose_audio_transcription`. Optional `region_frames` is a half-open pair of integer sample frames relative to the clip. Only onsets inside the range are included. Notes extending past its right edge are trimmed. Correction times `start_s` and `end_s` start from the clip origin, even across block boundaries. Include `index` in a `corrections` item to edit or delete a detection. Omit it to add a note. Invalid references or ranges reject the whole group. A single proposed new track defaults to solo comparison with the source over the selected range.
This `propose_batch.groups` item edits seconds 29–32 of a 16 kHz clip. Replace the IDs with values returned by the same query.

```json
{"tool":"propose_audio_transcription","args":{"clip":2,"backend":"dsp_long","expected_source":"SOURCE_ID","region_frames":[464000,512000],"corrections":[{"index":59,"delete":true},{"index":60,"pitch":67},{"start_s":30.15,"end_s":30.45,"pitch":69,"velocity":88}]}}
```

The following `dispatch` actions belong to the user workbench. A restricted CLI cannot write output files directly.

- `preview_take` accepts the long analysis `source_id`. Preview and flag pagination validate clip and file identity. `start_candidate_preview` takes a new `path`, `revision`, `review_id` and optional `spec`. Export the full proposal or a range to WAV or FLAC without accepting it or overwriting existing files. Poll `exportJob` or use `cancel_export`. The manifest records `preview_review_id`. For `compare_render`, keep the window including pre-roll within 30 seconds.
- `preflight_export` takes `spec` and optional `stems`. Set `stems:true` to check `spec.stems`. Inspect `preflight.ready`, `revision`, `issues`, `runtime_slots`, `frozen_tracks`, `rebuild_frozen` and `stem_count`. Each issue identifies historical references with `history`, whether it is `blocking` and the suggested `action`. `unfreeze` means unfreeze first. Preflight checks local media access, samples and plug-in permissions. It loads no new VST3 instances, so verify `runtime_slots` at runtime. Positive or automatic tails rebuild frozen tracks. Dry stems require original media. Repeat preflight when files or permissions change.
- `deliver_goal` checks the proposal again after explicit approval. Blocking issues preserve the proposal and report its `review_id`. Retry failed exports with `start_stems` on the accepted revision, with the same master chain, media and render settings. A new range or tail, or undo followed by redo, produces an ordinary export without the earlier receipt. The approved `project_id` and rendered `projection_id` may differ for frozen tracks with tails. The `delivery` record includes `plan_version`, milestones, requests, attempts and usage components. Missing or partial usage and unknown total costs are null. Goal and attempt `known_cost_usd` values are reported subtotals only. Timing and fade edits retain manual gain changes. Conflicting gain edits still need review.
- In `exportJob` and the manifest, `rendered_files` counts rendered outputs, `reused_files` counts outputs reused within the job and `input_files` sums managed input handles opened for actual renders. Reuse requires identical projections on the same track, dithering disabled and no MIDI or VST3. Each output is written and verified separately.

## Move a project, verify it and approve delivery

Use absolute paths and current snapshot IDs and versions for the following workbench `dispatch` actions. A restricted Agent cannot accept changes on behalf of the user.

- `collect_project` writes a new directory. `collection.json` lists the project, optional session, managed audio, SFZ packs, skipped items, plug-in slots and sound packs. Install external plug-ins on the destination and restore each slot every time a collected project opens. Use `relink_plugin` with `track`, `slot` and the local `path` for a matching plug-in. Resolve safe-mode restrictions after interrupted startup first.
- `verify_package` takes a `directory` containing a collection or a master and stems with `manifest.json`. Inspect `packageCheck` or compact `package_check` for `complete`, `checked`, `issues` and external dependencies. SHA-256 detects changes but cannot authenticate the publisher. Regenerate old manifests without digests. Editing the package changes its digest.
- For `restore_folder`, point `directory` at the backup project’s matching `.barstride-audio` folder. Original names are checked first. Renamed WAV files and SFZ directories can also match by digest. The SFZ entry filename and the full bundle contents must match. Check `restored` and `unresolved`, then verify again. Recollect after replacing files previously marked `skipped`.
- `measure_loopback` takes original recording `clips`, the expected `tick` and optional `threshold` (default 0.25). Inspect `loopback.inputs` for each channel’s `delta_frames` and `spread_frames`. Positive values mean late. Missing detections are null. This measurement leaves calibration unchanged. Use `retry_capture` after freeing space or fixing the recovery queue.
- `probe_playback` accepts optional `start` in ticks. Poll `probe` or use `cancel_probe`. A separate virtual device runs 375 callbacks of 256 frames and checks maximum block RMS per channel, substituted sounds, callback overruns and plug-in latency changes. For audible playback in a separate process, stop playback and recording, then set `audible:true`. The worker checks the configured output. An exclusive or unavailable device can prevent playback. In safe mode, pass `authorize` with `track`, `slot`, `path` and the exact current `revision` to allow one skipped plugin for this run. Other skipped slots stay disabled. Normal transport and native editors still run in the host.
- `analyze_long` takes an original audio `clip` and optional `redo` such as `[48000,96000]`, in clip-relative frames. This recomputes overlapping analysis windows. Request cooperative cancellation with `cancel_long`. Poll `longAnalysis` or compact `long_analysis`. Completion reports `computed`, `reused`, `source_id`, `risk_count`, `risk_offset` and up to 64 `risks` per page. Analyze the latest clip again if `stale`.
- `page_long_risks` takes `clip`, `source_id` and `offset`. Use `next_offset` or `previous_offset` from the last page. A null value marks the end. Paging neither reruns analysis nor revises the project. Pair each unfiltered `index` with its matching `expected_source`. Changed clips, mismatched sources and invalid offsets are rejected.
- `switch_take` takes `group`, `output` (the row’s track) and `stamp` from `project.layout.comps`, a zero-based `index` and a replacement `clip` from the same pass and input. Refresh the snapshot afterward. Linked groups update together and original recordings remain intact.
- Use the `arrange` edit `load_template` with `name` and a built-in `template` object from the source project snapshot. To transfer only articulations, use `{"op":"import_articulations","track":3,"entries":{"Staccato":[0,1,3]}}`. Conflicting values for existing names are rejected.
- Call `deliver_goal` only after the user confirms the final checkpoint and output. Supply current `revision`, `review_id` (from `candidate.reviewId`), a new `directory` and a `spec` with the master and at least one available stem type. Autosave must be on. The workbench validates the proposal and resources, accepts the changes together, then starts asynchronous export. Poll `exportJob`. Use `start_stems` to retry a failed export without reverting the accepted revision. The manifest’s `delivery` section includes task, checkpoint, review version, budget usage and cost availability. Ordinary acceptance does not start delivery.

## Multitrack recording, articulations and note review

Run these `dispatch` actions from the user workbench. All tracks share a device clock. Enable up to 64 inputs and 64 outputs, subject to the device. Create tracks with `add_audio_track` and substitute actual track IDs.

```json
{"op":"dispatch","action":{"kind":"set_track_inputs","inputs":[{"track":1,"channel":0,"armed":true,"monitor":"off"},{"track":2,"channel":1,"armed":true,"monitor":"auto"}]}}
{"op":"dispatch","action":{"kind":"record_armed","start":0,"end":7680,"looping":true}}
{"op":"dispatch","action":{"kind":"stop_recording"}}
```

- `inputs` replaces all assignments. An empty array disconnects them. `channel` is zero-based among enabled inputs. The desktop starts numbering at one. Stereo inputs start on even indices. Tracks can share channels. `stereo` and `armed` default to false. `monitor` takes `off` (default), `auto` (when armed) or `in` (always). Check headphone routing and hardware direct monitoring before enabling software monitoring. Rebind after device changes or reopening. Disconnect track inputs before single-track `start_recording` or microphone humming.
- `start` and optional `end` define a half-open project tick range. Stop manually without `end`. With `end`, poll snapshots to finish and trim against the time map. `looping` defaults to false. Loop recording requires at least two seconds and ends with `stop_recording`. Later takes go to separate muted tracks. Undo the group together. On device or file failure inspect `recordingPending` and `syncError`. Retry `stop_recording` or explicitly abandon with `cancel_recording`. The full snapshot includes `trackInputs`, `bankActive` and `punchEnd`.
- `comp_takes.segments` takes 2–128 ordered regions with `clip` and absolute `start` and `end`. Adjacent regions must meet or overlap. At most two can overlap, with automatic crossfades. Use unfrozen original clips without looping, stretching or transposition. `created` identifies a new muted track. Source tracks remain intact.
- `remap_cc` moves an entire curve on `clip` from `from` to an empty `to` controller. `cc0`–`cc119` take 0–127. Channel mode messages are excluded. `pitch_bend` is a separate 14-bit controller. Ordered RPN and NRPN messages stay intact. MIDI files import by track and channel. Export preserves explicit channels and Program order and assigns automatic channels from those remaining.
- `perform_notes` takes `clip`, note `ids` and `style`. Set `style.kind` to `legato` (extend to next selected onset), `staccato` (halve duration), `swing` (delay eighth-note offbeats by `ticks` from 1 to 240 while retaining end times), or `keyswitch` (insert `pitch` from 0 to 127 for up to 60 ticks before the first selection). Keyswitch behavior depends on the instrument.
- A full snapshot exposes the enabled changes in `candidate.previewTracks` and `candidate.previewMaster` (`masterDb`, `masterEffects`, `masterMixAutomation`). If preview generation fails, `previewMaster` is null. The committed mix remains in `project`.
- Find `group` in `candidate.groups` and note IDs in `previewTracks`. Call `inspect_transcription_note` with top-level `if_review`, action fields `group` and `note` and optional `listen:true` for the source passage. `candidate.noteReview` contains absolute frame bounds, spectral `peaks` and a monophonic `pitch` estimate from at most two seconds. Correct with `edit_humming_candidate` and refresh the snapshot. Acceptance still requires user approval. `doubtfulNotes` lists low-confidence onsets as `[clip-relative tick, pitch]`. Use `audition_humming` with optional `group` to hear the group.

## Production, routing and recording

- The automatic planner sizes writing jobs by role and by the actual notes in imported or replacement material. Empty drum parts normally use four bars, chord parts eight and other parts up to sixteen. A large plan can expand automatic drum windows to eight bars. Keep each explicitly bounded task within 16 bars and 128 notes or points. Avoid splitting a held note. A dense bar that cannot fit still requires manual subdivision. Task numbers refer to the expanded plan.
- The reviewer and dependent musicians receive compact bar-level evidence. In a mix job the default permission covers static gain changes of 1–6 dB. Set `allow_pan:true` on a mix part to permit a pan change of up to 25 points, alone or with gain. The workbench checks existing automation and locks before staging. A locked clip protects the sound, routing and mix of its track as well as its own contents. Other unlocked clips remain editable.
- Set `team_start.plan.auto_rework:true` to allow one extra writing pass after the first review. It defaults to off. A reviewer must return `revise:true`, a valid `targets[0]` and `bars:[first,last]` covering 1–4 consecutive project bars within that task. The workbench rewrites only notes wholly inside the window, including affected generated parts in that window. Imported notes stay fixed. A protected target, replacement of notes carrying per-note expression, a dependency requiring expression, instrumentation or mixing, or an insufficient batch or budget can prevent another pass.
- Read `team.rework` in `poll_activity`. A null value means there is no revision record. Otherwise check `status` (`running`, `skipped`, `kept` or `revised`), `task`, `first_bar`, `last_bar`, `first_review` and `reason`. The second review must report `improved:true` and `revise:false` on a changed target for the revision to become current. Otherwise the original stays current. Use the latest team ID for `team_stage` and compare compatible versions before approval. The extra requests and measurements count against the existing limits. After an interruption, explicitly resume the paused team. If the project has changed, rebasing drops the unfinished revision and checks the first take against the new project. A detected change to the measured assets during an interrupted review also invalidates that comparison. History entries expose `versions[].audio` with measured bar pairs, delivered window count and the reason for any fallback.
- `team.meter.phrasing` summarizes scored rests, three-note patterns, overlapping attacks, the longest shared break with its next entry, and kick/bass alignment. Check the score at the indicated positions. For 5–8 bars, two available measurements normally cover the beginning and end. The 30-second limit includes preroll. If a slow passage leaves a gap, the scheduler adds a third measurement for a targeted bar when available. With only two left, the target takes priority over the opening. With one measurement left, a manual revision can focus on the edited section. Check `meter.windows` for actual coverage.
- Set `team_start.plan.review_audio:true` only when the selected reviewer may receive project audio. The connection must also enable audio listening and support audio input. Only the reviewer can receive the sampled mix windows, up to three WAV excerpts of up to eight seconds each. Composition members receive no recordings. The reviewer gets distinct onset counts alongside note counts. Simultaneous notes on the same track share one onset. Held notes contribute to pitch and rest summaries without adding a new onset. Inspect `team.meter.windows[]` for `measured_ticks`, `excerpts` (ID, start and exclusive end ticks, seconds and delivery flag) and `uncovered_ticks`. Extra excerpts cover longer windows within the three-attachment budget. If a window will be truncated, the selection prioritizes the highest absolute sample. Inspect `team.meter.audio_delivered`, `delivered_windows` and `audio_reason`. The receipt covers attachment delivery. A successful request cannot establish that the reviewer used the sound correctly. Resuming an interrupted audio review may require a new render budget. Use the independent blind candidate review for anonymous A/B tests.
- Up to 64 inputs and mono or up to 32 stereo output pairs can be enabled if the driver provides them. Multiple tracks may share an input. In `set_track_inputs`, set `cue_output` to 2, 4, …, 62 to select the start of a stereo pair among **enabled** outputs. The first pair carries the main mix. The cue carries direct input monitoring, with `cue_db` in tenths of a decibel from −960 to 60. Set `cue_pan` from −100 to 100 for the independent cue, centered by default. Add independent monitor pairs with `cues:[{output,db,pan}]` using distinct even zero-based indices starting at 2. Omit the cue pair to follow the main mix. Turn off hardware direct monitoring when testing software monitoring.
- During non-loop playback `write_automations` takes 1–64 distinct entries in `updates` with track, target, mode, value and optional release. The whole request uses one transport tick. Touch ends individually. Latch continues until stopped. Omit track and target on `finish_automation` to finish or cancel the entire pass. The completed pass has one undo step.
- With a safe project open, call `restore_plugin` with track, slot and `isolate:true` for a supported mono or stereo VST3 effect or instrument (slot 0). The device buffer must be at most 2048 frames. Up to 64 authorized parameter lanes are supported. Native editors, sidechains, bypass automation and live manual edits are excluded. Watch `poll_activity.isolated_effects` for worker status and processed or dry frames. After a failure stop playback, then repeat the isolated restore to restart. Use `skip_isolated_plugin` to disconnect the worker and keep the slot skipped without loading the plugin in the host. Disconnect recording routes and isolated effects before device changes.
- `set_note_expressions` accepts a clip and up to 512 edits containing a distinct note ID and its expression or explicit null. The transaction is atomic. An MPE MIDI file can use two non-overlapping zones in one track, configured with RPN 6 at tick zero. Import separates the zones. Export assigns each resulting MPE track its own port. Each playback instrument still uses one zone with 15 member channels, including sustained notes.
- When editing bars, move or copy a complete linked recording and its comp together. A copy has its own recording group and output track. Keep all sources and passes intact. Edits that split a linked source, use a stale comp or require duplicating unsupported processing stop before modifying the project.

## Orchestration and expression

- Use `dispatch.apply_template` in an empty project with acoustic, synth_pop, lo_fi, band or cinematic. `dispatch.add_instrument_track` takes a built-in or approved personal profile ID in profile.
- `dispatch.propose_orchestration` and the matching Agent tool take a style and two directions. Give each a title and 1–16 parts with track, role, instrument and up to four optional built-in effects in order. Each part occupies one group including its effects. The default batch limit of 24 groups accommodates a 16-track direction. Both directions must cover the same tracks and differ in sound. Use an empty review and check locks, existing automation and plugin authorization first.
- Compare both with `compare_render` using the other baseline_variant, expected_review, expected_candidate, project_bars scope, loudness_match set to true and render_budget of 2. Confirm one proposal after review.
- `match_timbre` can compare one MIDI phrase with the main reference and up to five additional references. Each entry in references needs style and clip. Optional start_s and end_s are relative to each additional clip. Each match reports reference_distances in input order, main first. Distance is the mean. Multi-reference queries cannot optimize a patch.
- In `team_start.plan`, palette shares the sound direction. Set distinct_instruments to true to prevent reuse between instrument assignments. Infeasible assignments stop before a model call. The team still uses authorized built-in choices. Use the separate proposal for personal or external sounds.
- The `propose_performance` Agent tool accepts clip and optional pedal, breath and bend switches. It targets a full built-in instrument clip with up to 128 changes. Existing controller lanes take precedence. The note and controller groups are separately visible, with controller changes depending on the note group.
- `dispatch.set_note_expression` takes clip, note ID and expression. Supply lift and an array of points with tick, bend_cents, pressure and slide. Begin at tick 0 and increase within the note. Bend spans ±4800 cents. Pressure, slide and release use 0–127. The expression field is mandatory. Pass null to clear. In an edit_notes insert, optionally include expression alongside note to copy the curve onto the newly allocated note ID. Read back expression by note ID using `inspect_clip`. To capture MPE use automatic track channel selection and pass mpe set to true with midi_device to `start_recording`.

## Multitrack production

### Edit clips and control tracks

Replace example IDs with current snapshot values. These edits run in the user workbench. Agents stage proposals for review.

```json
{"op":"dispatch","action":{"kind":"arrange","edit":{"op":"region_gain","clip":4,"start":960,"end":2880,"gain_db":-3}}}
{"op":"dispatch","action":{"kind":"arrange","edit":{"op":"tag_media","clip":4,"tags":["drums","verse"]}}}
{"op":"dispatch","action":{"kind":"arrange","edit":{"op":"place_media","clip":4,"track":3,"start":7680}}}
{"op":"dispatch","action":{"kind":"arrange","edit":{"op":"midi_channel","track":1,"channel":13}}}
{"op":"dispatch","action":{"kind":"arrange","edit":{"op":"articulation","clip":2,"tick":0,"name":"Pizzicato","bank":[1,32,97]}}}
{"op":"dispatch","action":{"kind":"arrange","edit":{"op":"save_template","track":1,"name":"Plucked"}}}
{"op":"dispatch","action":{"kind":"arrange","edit":{"op":"load_template","name":"Plucked"}}}
```

- `region_gain` applies an absolute dB value to a range in project ticks. Splits and gain changes share one undo step. Boundaries inside fades are rejected. Use waveform peaks as split guides. Set warp markers before looping. Moves, trims and splits retain the mapping. Refresh clip and selection IDs and playhead position from the latest snapshot.
- The Media Pool lists audio clips in use. Audition with `preview_take`. Placing a clip on an audio track preserves its range and processing. Tags are shared by clips using the same file. Clear them with an empty list. Built-in templates can move between projects and retain instruments, internal effects, gain, pan, channel and articulations. They omit clips, routing, automation, mute and solo. Use `delete_template` with `name` to remove one. See `project.layout.tags` and `templates`.
- Choose channel 1–16 or null for automatic assignment. Articulations use clip-relative `tick` and three values from 0–127 for CC0, CC32 and Program, in order. The Program controller is `program`. Track snapshots expose `midiChannel` and `articulations`. SMF import preserves channels and program order. Automatic allocation skips explicit channels and uses channel 10 for drums. Shared channels share sounds and controller state. Built-in instruments may ignore program changes.
- For automation, `{"kind":"send","bus":5}` accepts integer dB from −60 to 6. `{"kind":"plugin","effect_id":8,"parameter":0}` accepts 0–1000000. Omit `effect_id` for instruments. Query writable, automatable parameters first. MIDI Learn in Latch needs Web MIDI permission. The first CC binds device, channel and controller. Subsequent events write during playback. Changing targets or closing the panel disconnects the device. Reconnect or forget local mappings by project and parameter. An optional output port can receive the current value.

### Long recordings and production proposals

```json
{"op":"analyze_transcription","clip":4,"backend":"dsp_long","focus":"notes","limit":32}
{"op":"dispatch","action":{"kind":"agent_control","operation":{"op":"project_quota","tasks":8,"tokens":75000,"reset":false}}}
```

- Analyze an entire original clip up to 1,800 seconds. The DSP path computes at most six new 30-second blocks per call. Repeat with the same arguments until `complete:true`. `blocks`, `computed` and `reused` report total, new and reused blocks. Page with `offset` after completion. Each note’s `index` refers to the unfiltered result. Pass `backend=dsp_long` and full `source.source_id` as `expected_source` to `propose_audio_transcription`, with optional `corrections` and `voice_id`. This path preserves timing and excludes separation, following and beat correction. Rerun analysis after cache corruption. `clean_stretch_cache` also clears long-form detections.
- `inspect_song` and the Agent’s `inspect_song_overview` expose audio takes, tags and comp sources. Each comp in an audio plan requires a separate lane with an existing audio `track` or `new_track`. Use 2–63 contiguous `{clip,start,end}` segments in project ticks. Up to two may overlap. Crossfades form review groups. Use `curve` on existing audio tracks only. Set `target` to volume, pan or send and supply 2–128 `points` with strictly increasing project ticks and normalized integer `value`. Readback points preserve both sides. Unpreservable Bézier boundaries are rejected. Restricted scripts need `ramp` permission.
- `project_quota` counts tasks started and tokens reported by providers across chats and restarts. Omit a limit or use null to remove it. Only `reset:true` clears counts. Inspect `conversation.project_quota`. Limits apply at startup, so a running task may exceed them. Goal time, cost and render budgets still apply. Unreported costs remain unknown.


In Arrange, open **Organize** to select multiple tracks and clips. Manage audio takes in **Inputs and comping** and automation write modes on mixer strips. Use the following `dispatch` actions from the user workbench.

### Organize tracks and add markers

```json
{"op":"dispatch","action":{"kind":"arrange","edit":{"op":"folder","tracks":[1,4],"name":"Strings"}}}
{"op":"dispatch","action":{"kind":"arrange","edit":{"op":"reorder","tracks":[1,4],"before":8}}}
{"op":"dispatch","action":{"kind":"arrange","edit":{"op":"shift","clips":[2,5],"ticks":-240}}}
{"op":"dispatch","action":{"kind":"arrange","edit":{"op":"marker","name":"Bridge","start":7680,"end":15360}}}
```

- `folder` creates or joins a named folder. An empty name removes membership without changing routing. Use `fold` with folder `id` and `collapsed`. `reorder` preserves relative order and appends when `before` is empty. `rename` takes `tracks` and `prefix` and numbers tracks in project order. `shift` moves clips together. For stretch jobs poll `stretchProcessing` and `stretchError`.
- `marker` accepts optional `end`. Use `remove_marker` with `id`. The full `project.layout` and compact `layout` include `folders`, `markers`, `takes` and `comps`. Newly created folder and marker IDs appear in `created`. Folders control visibility. Configure buses separately.
- Saves write format 14 for the project and history. Format 12 and 13 projects retain their earlier edits. Format 10 retains arrangement and recording assignments. Formats 8 and 9 start with empty layout metadata while retaining clips and history. Read-only projects embedded in older proposals keep their original version. Back up project, session and media before upgrading.

### Recover recordings and revise comps

- Keep the `.barstride-capture.json` sidecar. After a crash, reopening checks the pass, source track and take and reads usable WAVs. For unfinished 24-bit PCM headers, recovery attempts to repair a copy and protects the original. Unsliced loops may recover as continuous audio. Resolve locked files or low disk space before reopening. Check `recordingPending` and finish with `stop_recording`.
- `audio_devices` returns `audioDevices` with `xruns`, `last_xruns`, `last_overloads`, `residual_frames` and `calibration_error`. Negative counts mean unavailable. Hardware and device-manager counters may overlap. Do not add them. Start at zero residual for the first calibration. Measure the same pulse through physical loopback. Positive means late. Pass the latest `active` as `config` to `calibrate_input` with signed `residual_frames` for the total correction, up to half a second. Calibration applies to subsequent takes and is stored locally by device, channel, rate and buffer size.
- Solo a source with `preview_take` using `clip`, `start` and `end`. For `comp_takes`, choose `segments` from one input and use `linked:true` to find matching passes on other inputs. Misaligned, missing or out-of-range takes reject the group. New tracks start muted. `created` identifies the first comp track. To revise that group, pass this ID as `track` with its latest `stamp`. Create a new group after manual edits, source changes or a pass mismatch. Older recordings support manual selection. Track names alone cannot establish links.

### Write automation and deliver audio

```json
{"op":"dispatch","action":{"kind":"write_automation","track":1,"target":{"kind":"volume"},"mode":"touch","value":-12}}
{"op":"dispatch","action":{"kind":"write_automation","track":1,"target":{"kind":"volume"},"mode":"touch","value":-6,"release":true}}
```

- Start playback with looping disabled in the committed project. Volume takes integer dB from −60 to 6, pan from −100 to 100. The engine supplies ticks. The latest value wins at equal ticks. Touch ends on release. Latch continues until playback stops or `finish_automation`. Use `cancel:true` to abandon a write. Supply `track` and `target` to verify ownership. See `automationWrite` in the snapshot. Concurrent parameters share one undo step. Unlink linked envelopes first. Writes cannot alter Bézier shapes outside the range.
- After interrupted VST3 initialization, restore individual slots. `retry_plugin_startup` enables a normal attempt on the next open. Current permissions remain per slot. Offline exports, stems, bounces and freezes involving external plug-ins run in a child process. Playback and manual restoration run in the host. For cancellable jobs use `start_export` or `start_stems`, poll `exportJob` and cancel with `cancel_export`. Synchronous calls wait for completion. Unresponsive plug-in workers stop after 120 seconds. Media is checked before and after export. Automatic tails are resolved after warm-up and latency and tail changes are monitored. After an interrupted single-file export, retrying the same path checks the manifest and audio digest.

## Audio production and plug-in recovery

Format 9 introduced local warp markers. Current saves use format 14.

These `dispatch` actions require a user workbench. Restricted Agents can stage changes through authorized tools. Poll snapshots for asynchronous work. A successful start only confirms that the job was accepted.

- With `chromatic:true`, pads in the same `round_robin` group (1–16, 0 disables it) rotate in pad order when their key and velocity ranges match. For loops only, set `loop_crossfade_frames` below half the slice length. Set `random_cents` (0–100) and `random_centidb` (0–600) to zero for repeatable playback. Use `configure_sample` to replace settings or `propose_track_instrument` with `instrument:"builtin:drums/custom"` and `sample.key` to stage individual fields.
- Reverse playback requires a clip without warp markers. Split and repeat plans check the expanded curve count against 32,768 points.
- `slice_sample` accepts optional `boundaries` as `count + 1` absolute WAV frames including the applied region’s exact endpoints. Each slice requires at least two frames. Omit `transient:true` when supplying boundaries. Optional `midi_start` maps slices through the time map from the specified project tick. Pads and generated MIDI share one undo. `preview_slice` uses `track`, `key`, `from` and `to` to audition a half-open range without pad processing.
- `set_audio_warp` accepts `clip` and up to 128 `markers` for non-looping audio. Each pair holds an absolute source frame and a clip-relative destination tick. Both columns must increase strictly. Endpoints are implicit. The first edit retains the existing beat length. An empty list clears local anchors while retaining overall length. Trims and splits retain internal anchors. Loops repeat one cycle. `warpPhase` describes its starting tick. Poll `stretchProcessing` and `stretchError`. See `audio.sourceOffset`, `sourceLength` and `warp`. Agents propose `edit.warp` through `propose_audio_plan`.
- `bounce_track` takes `track` and optional WAV `spec`. It captures the post-fader signal with upstream sources and sidechains while bypassing the destination bus, sends and master chain. The original remains and the new audio track starts muted. Poll `exportJob.running`, `error`, `bounce_track` and `bounce_clip`. Use `cancel_export` to cancel. A revision change during rendering prevents the commit.
- Open an exclusive safe session with `barstride --project <project.bar> --safe-plugins` or launch the desktop with `--safe-plugins <project.bar>`. Inspect `safePlugins` and `skippedPlugins`, or compact `safe_plugins` and `skipped_plugins`. Saving retains skipped state. Explicitly call `restore_plugin` with `track` and `slot` to load one slot for this session. Track 0 is the master and slot 0 the instrument. Offline rendering is blocked until all skipped VST3s have been restored. Safe mode skips legacy plug-in class migration and staged parameter probes. Faulty plug-ins can still terminate the host.
- For whole projects or permitted bars, `submit_plan` accepts `action:"audio_plan"` with `audio_plan` lanes. Original clips, timing and media digests are revalidated. A step cannot reference clip IDs created by earlier steps. A Goal may use `analyze_mix` within budget. Here `source=original` means the current step’s working copy. Check `resume_milestone` and the reason for checkpoint conflicts before continuing or replanning. Never accept automatically.

```json
{"id":1,"op":"dispatch","action":{"kind":"slice_sample","track":1,"key":36,"count":3,"boundaries":[0,12000,36000,48000],"midi_start":0}}
{"id":2,"op":"dispatch","action":{"kind":"set_audio_warp","clip":2,"markers":[[12000,600],[24000,960]]}}
{"id":3,"op":"dispatch","action":{"kind":"bounce_track","track":1,"spec":{"start_tick":0,"end_tick":3840,"tail_ms":800,"bits":32}}}
```

These are three independent examples. Use real project IDs, frame ranges and ticks.

## Discover the current contract

~~~jsonl
{"id":1,"op":"capabilities","command":"propose_batch"}
{"id":2,"op":"snapshot","reply":"compact"}
{"id":3,"op":"inspect_song"}
{"id":4,"op":"list_instruments"}
~~~

Replies have `version`, echoed `id`, `ok` and `data` or `error`. Check `error_info` when present. Query `capabilities` with `command` set to an operation, `dispatch.<kind>`, `agent_control.<op>` or `propose_batch.<tool>`. Check `available_only`, current budgets and the saved revision. `if_context` protects the whole context. For specific dependencies use `inspect_resources` and its `read_set` with `if_reads`.

## Scoring and stem balance

The [score example](../examples/cli/score.py) takes the CLI path, an empty project, a score JSON file and an optional revision. Supply arrays named `drums`, `bass`, `chords` and `lead`. Each note is `[start, duration, pitch, velocity]` in quarter notes from beat zero and MIDI units. The example creates eight bars and replaces only lead onsets in bar seven. The default 24-group budget fits 128 notes per part. The example sets Reese bass brightness to 8 and release to 35 to leave room for the lead. These macros apply only to the new bass track. New tracks created with `propose_track_and_clip` accept an initial integer `db` from −60 to +6.

With whole-track permission, call `agent_tool` with `name` set to `propose_mix_calibration`. Choose 1–8 sources and a main window where all of them play. Optionally add up to two distinct windows to check sparser passages or transitions. Each window needs 400 ms of music and may span up to 30 seconds including pre-roll. Pass `read_set` to bind additional project reads.

```json
{"tracks":[1,985,1165,1685],"first_bar":65,"last_bar":72,"check_windows":[{"first_bar":1,"last_bar":8},{"first_bar":57,"last_bar":64}]}
```

The tool measures the pending proposal or current project in a separate process. Main-window loudness sets the initial faders. With extra windows, the tool limits selected chords, pad and bass tracks individually to an estimated 8 dB below the selected lead in the 250–2500 Hz band during active lead frames. Inspect `windows[].masking` for measured `before_db` and estimated `projected_db`. An empty list means there was no comparison. Check nonlinear processing and pre-fader sends separately.

If the user also authorizes volume automation, add `"restore_backing":true` to the example. Choose two or three non-overlapping windows, a lead and at least one chords, pad or bass track. The static balance remains the baseline. Within measured windows the accompaniment can rise by up to 3 dB while the lead plays and up to 6 dB in longer gaps, bounded by the main-window loudness target. Adjacent windows share a transition. `projected_db` estimates the active-lead plateau. Check `tracks[].automation_points` for the number of added points. Volume automation takes control of the fader, so edit the curve for later level changes. Existing volume and mute automation are protected.

`after_lufs` and `true_peak_dbtp` refer to the main window. `max_true_peak_dbtp` covers all measured windows. The tool rejects the whole proposal if any resulting master exceeds −1 dBTP. All faders and curves form one pending group. The main window costs one render per track plus one master render, with a second master render only when a fader or curve changes. Extra windows render the compared stems and the resulting master. Backing restoration rejects plans that could exceed 14 renders. Check `renders` and `render_ms` for the total. Refresh on `STALE_CONTEXT`.

## Sample search and batch editing

The [Python client](../examples/cli/barstride.py) uses the standard library and starts the CLI with `--candidate-only`. An existing desktop session is used automatically. Add `--attach` or use `open_project(executable, project, attach=True)` to require a running desktop. Otherwise a closed project opens headlessly. The desktop retains the project lock. Online `quit` disconnects just that client. On `WORKBENCH_DISCONNECTED`, reconnect and inspect the project before retrying a change.

While attached, `analyze_mix` measures a snapshot in a separate process. The desktop stays editable while the client waits for its reply. On `STALE_CONTEXT`, read a fresh snapshot and repeat the measurement. File output is unavailable to attached clients.

Online clients and headless `--candidate-only` clients can use the same production tools as the built-in editing Agent. Pass the latest `context_id` to `agent_tool` and read the new context from its reply. An optional first-call `scope` uses the batch scope format. Each connection keeps its own read evidence. Check `result`, `candidate_version` and `candidate_review_id`. Proposals remain pending until user confirmation.

~~~jsonl
{"op":"snapshot","reply":"compact"}
{"op":"agent_tool","context_id":"REPLACE_FROM_SNAPSHOT","name":"inspect_song_overview","args":{}}
~~~

Follow Agent is on by default. Use the status bar to pause or resume it. Manual edits in the proposed piano roll add a dependent group. Return to the project to edit the original. The two views share one transport and review history.

Run this example from `examples/cli` after substituting your CLI path, project path and audio clip ID.

~~~python
from barstride import open_project

with open_project("barstride.exe", "Session.bar") as studio:
    state = studio.snapshot()
    results = studio.search_audio(clips=[2], target_pitch=64, target_seconds=0.82)
    for hit in results["matches"]:
        print(hit["note"], hit["confidence"], hit["duration_s"], hit["from_frame"])
~~~

### Source pitch and slice sequencing

For one clip, pass `contour:true` to `search_audio` on at most 30 seconds. Each point gives an absolute source frame, fractional MIDI pitch or null, and clarity. Check `region.root`, `region.confidence` and `region.zero_range`. A missing pitch can mean silence, a consonant or an uncertain estimate. When matching a target, use both the integer `semitones` and the residual `tuning.cents`.

An optional `tuning` object works with `dispatch.set_audio_stretch`, `propose_audio_stretch` and the audio plan operations `place` and `edit`. Omitting the object retains the settings. Supplying it replaces them. An empty object clears them. Use integer `cents` (±99), `preserve_formants`, `formant_cents` (±2400), `reverse` and a `curve` of up to 4096 increasing [absolute source frame, additional cents] pairs. Interpolation is linear with held endpoints. The total shift must stay within ±24 semitones.

For repeated slices with different timing, use `steps` in place of `repeat` and `interval`. Select each zero-based `slice` and supply `at` in increasing ticks relative to the start. Each step can override `length`, `gain_db` and `semitones`, or flip its direction with `reverse:true`. Use the proposal path for Agents. The user workbench can apply one placement lane in a single undoable `dispatch.arrange` edit with `op:"remix"` and `plan`.

A turn allows 24 workbench tool calls and up to four authorized `listen_excerpt` clips. A separately authorized blind review can receive up to three A/B pairs. Common tool results include `tool_calls_left`. The built-in Agent has up to 24 model exchanges, subject to its token and cost budgets. Batch limits are 24, 32, 40 or 48 groups. Proposal limits are 128, 152, 176 or 200. The first value in each list is the default. Existing paired preferences migrate to the corresponding levels. The proposal budget is 32,768 items and 1 MiB. Inspect `capabilities.limits` before planning a batch.

`search_audio` analyzes source audio on first use. It reuses the index by SHA-256, source frames, sample rate and algorithm version. Project asset cleanup removes these derived files. Supply up to 512 clips, 180 seconds and 17.28 million frames per query. For one clip, restrict the source window with `from_frame` and `to_frame`. Use `offset` and `limit` to page through matches. Filter with `voiced`, `feature` or `max_semitones`. Pitch is a single-tone estimate. With `nominal_pitch`, the reported `nominal_delta` measures the difference from that MIDI key in semitones. Audition uncertain notes, onsets and speech boundaries.

For a single clip, read existing tuning points with `curve_offset:0`. Follow `curve_page.next_offset` in pages of 256. This reads saved edits separately from raw pitch analysis. The track overview reports `tuning.curve_count`.

Use `dispatch.arrange` with `edit:{"op":"map_samples","track":1}` to remap the custom pads on track 1. An Agent stages this through `propose_track_instrument` with `instrument:"builtin:drums/custom"` and `auto_map:true`. This replaces key zones and round-robin groups for the entire rack.

Use `label` to find a word or phoneme in labeled clips. For a monophonic recording with known words, send up to 64 syllables in a single 30-second source window. Supply absolute project ticks for `start`, ticks for `length`, and an optional MIDI target for `pitch`. Leave pitch out for breaths.

```json
{"op":"search_audio","clips":[2],"phrase":[{"label":"three","start":0,"length":960,"pitch":51},{"label":"two","start":960,"length":960,"pitch":55}]}
```

Check `phrase.syllables` for uncertain energy boundaries (`review_boundary`), the voiced range, and any `issue`. Override a boundary with an absolute `from_frame` on the corresponding syllable. The first syllable starts at the source selection. A valid result returns `phrase.operations` ready for a new lane in `propose_audio_plan`. Labels remain searchable after save and reopen. This workflow takes a supplied transcript. It does not recognize speech.

Use `{"op":"time_map","video_frame":90,"fps":30,"video_start_tick":3840}` to map a zero-based video frame to the nearest project tick. Set `fps` from 1 to 240. Reverse lookup accepts `tick` with the same frame rate and anchor. Video frames before the anchor return null. The `frame` field always denotes audio samples.

The built-in `dynamic_eq` exposes center, Q, threshold, reduction, attack, release, transient and width. Inspect the actual slot before changing parameters. Set effect bypass automation to 0 or 1000000. Use the compressor for external sidechains.

To arrange audio, send one `propose_batch` group with `tool: "propose_audio_plan"` and `args.lanes`. The following call inside the same Python session makes 260 placements in three review groups. Choose a source long enough to divide and leave room on the timeline.

~~~python
    proposal = studio.propose_audio_plan(state, [{
        "title": "Chops", "new_track": "Harmony",
        "operations": [{"kind": "place", "clip": 2, "start": 0,
                        "slices": 260, "interval": 240}]
    }])
    print(proposal["groups"][0]["review_groups"])
~~~

A lane can target an existing audio `track`. Reference clip IDs from the start of the plan. For a search match, pass its `clip`, `sha256`, `from_frame` and exclusive `to_frame` to `place`. For onset slices use the single-clip result's absolute `cuts` instead of `slices`. Use positive `interval` for multiple pieces or repetitions. Both `place` and `edit` support `start`, `length`, integer `semitones` (±24), `gain_db`, `fade_in_ms` and `fade_out_ms`. Positions and lengths use ticks. Stretch ratios must stay between 0.25 and 4. Use `split` with ascending ticks in `at`, or `crossfade` with overlapping `left` and `right` clip IDs. For repeated overlapping placements use `crossfade_previous`.

In a regular CLI session, Music Script v1 accepts `{"op":"audio_select","query":{"clips":[2],"target_pitch":64}}` with read permission after indexing. Grant `audio` for the first writing step `audio_plan`, passing the same lanes in `plan`. Run a dry run and inspect its groups before staging.

## Measured mixing

With no pending proposal and permission to change entire tracks, call `propose_studio_pass` with the current `context_id` and a `pass` object. For `mode: "mix"`, specify `whole_track: true`, 1–6 track IDs, `first_bar` and `last_bar` spanning up to 8 bars and 24 seconds. Optional `polish` uses isolated levels to propose filtering and compression. Set `rounds` from 1 to 4, `target_lufs` from −30 to −10, `target_peak_dbtp` from −12 to −0.5 and `render_budget` from the track count plus two up to 13. The budget includes the baseline and isolated tracks.

The first round compares balances. Subsequent rounds adjust gain on the best safe alternative. Check `optimization.history`, `best_variant`, `stop` and `recommendation` before listening to the same window and its transitions. The original may already be closer to the target. No variant is committed automatically.

## Questions and suggestions

The optional fields on `send` are `language` (`zh-CN` or `en`), `asyncQuestions` and `predictInput`. Both switches default to false. When `conversation.question` is present, supply its current ID in the same thread. For example, replace the placeholder below with that ID.

~~~jsonl
{"id":12,"op":"agent_control","operation":{"op":"answer","id":"<question-id>","answer":"Keep the drums unchanged."}}
~~~

A synchronous question waits for your reply. An asynchronous question permits independent read-only work. A pending question never grants approval. Check `questionId` in thread summaries when switching chats. The optional `conversation.prediction` is a draft suggestion, excluded from model history. It is never submitted automatically.

## Editing protocol

| Step | Operations and constraints |
| --- | --- |
| Read | `inspect_song`, `inspect_clip`, `inspect_music_blocks`, `inspect_routing`. Use IDs from the response. A quarter note is 960 ticks. Use `time_map` across tempo and meter changes. |
| Propose | `propose_batch` requires `expected_revision` and `expected_candidate`. Use JSON null for the first batch, then the returned version for each append. Supply the smallest appropriate scope. |
| Inspect | `inspect_candidate` shows impact, dependencies and up to 16 edits per group. Request `group`, `offset` and `limit` (1–256) for `edit_page`. Preserve the context across pages. |
| Compare | `analyze_mix`, `inspect_arrangement` and `compare_render` measure a chosen range. Check comparison validity before relying on a difference. |
| Decide | Use `dispatch` with `action.kind` equal to `accept` only after a musician approves. `discard` abandons the proposal. Direct manual commands can write immediately. |
| Export | Use `dispatch.export_wav`, `dispatch.export_flac` or `dispatch.start_stems` with a chosen path and spec. Poll the export status for asynchronous jobs. |
| Close | Send `quit` and wait for exit before opening the same file in the desktop. |

In Python, `revise_score` expects absolute project beats. Every onset must fall in the selected bars. A mixed or out-of-range list is rejected before staging any deletion. An empty list intentionally clears onsets in the range.

If a section moves or changes length, select the new range and start a fresh task. An attached script preview yields between groups and checks the project context before returning. If the standalone CLI loses its input or cannot write a reply, it attempts to save outstanding edits to a separate recovery project. Look for the path on stderr. This recovery depends on a writable project directory.

## Review and exit safely

Bind approval, discard, group toggles and variant changes to the `candidate_review_id` returned by `inspect_candidate` or a snapshot. Pass that value as top-level `if_review`. A stale action returns `STALE_REVIEW`. Refresh the proposal and ask for a new decision. Without this field, the CLI uses the last proposal or project view returned on this connection. `candidate_version` still guards batch appends. `dispatch.regenerate_candidate` reuses the original task and checks the original scope before starting the Agent.

If manual edits are unsaved, plain `quit` leaves the session open. Use `{"op":"quit","save_changes":true}` to save or choose `false` only after explicitly deciding to discard changes. Pending recordings must be resolved first. Restricted clients cannot make this decision.

After a native VST3 editor closes, a failed write leaves captured parameters in the unsaved revision. Retry `dispatch.save` and check `project.dirty`. To recover recordings after reopening, call `stop_recording` while `recordingPending` is true. A missing recording target is recreated with its original ID and track type. Unsaved names, sounds and routing are outside the recording journal.

An asynchronous replacement or regeneration can replace only the review it started with. Changes to a proposal, variant or group selection invalidate that replacement. Deleting a bus also checks sends, automation, output routes and sidechains on the other affected channels.

Freezing and offline exports check plugin instances, factory sounds and referenced assets. Restore missing inputs and retry. With positive or automatic `tail_ms`, the offline copy renders frozen tracks from their original sources and effects so later notes stay out of the tail. The original assets and plugins must be available. A zero tail uses the frozen audio. If a track was frozen with missing inputs in an earlier version, restore the inputs, unfreeze and freeze again.

Use a half-open tick range `[start_tick, end_tick)`. Each stereo WAV must fit the 32-bit RIFF limit, including the resolved tail and a 4 KiB header allowance. Shorten the range or lower the sample rate if it exceeds that limit. FLAC accepts 16- or 24-bit integer PCM only.

## Audition a MIDI phrase

For `match_timbre` with a MIDI track, the reference and bar range must overlap for 0.4–12 seconds. `phrase.frames` excludes pre-roll at 48 kHz. Submit all `optimization.groups` in order through `propose_batch`, preserving each `args.tone_evidence` string. In `inspect_candidate`, check the enabled groups for freshness and the full proposal for `projectable`. Repeat the trial if the source, performance or selected settings have changed. An independent instrument change can omit the evidence.

Fixed probes provide a shortlist. Phrase trials also balance the contribution of loud attacks across the window. Check `coverage.comparison`, `near_tie`, `skipped` and `baseline_distance` before interpreting a rank. A close match does not establish instrument identity. Set `render_budget` from 1 to 54 (default 54). The remaining Goal budget can lower this limit. Inspect `render_budget.used` and `optimization.status` before staging.

## Compare two anonymous takes

Choose a zero-based window from `inspect_candidate.review_windows` (up to three). For local review, call `prepare_blind_review` with `audio_listening: true` and `window_index`. Both this command and `dispatch.review_candidate` accept `level_mode`. The default `raw` preserves level differences. Use `loudness_matched` for timbre. Check the returned mode and `match_status` for fallback to raw if loudness is unavailable or the rendered files miss the 0.1 LU tolerance. File time starts at zero including pre-roll. Evaluate only the interval from `playback.evaluation_start_s` up to, but excluding, `evaluation_end_s`.

Listen to both local files. Send the returned `review_id`, a short `judgment` and a `status` to `submit_blind_review`. Only `distinguishable` and `indistinguishable` reveal the mapping. Use `not_received` for missing audio or `insufficient_evidence` for uncertainty. Free text alone may withhold the mapping. The token expires after 15 minutes. Use `cancel_blind_review` to release the files early.

## Restore a staged change

After reopening, compact snapshots may contain `recoverable_candidate` with no active `candidate_version`. Check the saved version before proceeding.

~~~jsonl
{"id":5,"op":"dispatch","action":{"kind":"restore_candidate"},"reply":"compact"}
{"id":6,"op":"inspect_candidate"}
{"id":7,"op":"quit"}
~~~

The engine checks locks and dependencies on restoration. A conflict should prompt a fresh read. Resending the previous operations can duplicate a change. Keep the sibling session file for this workflow. For Goal checkpoints see [Agent](agent.md).
