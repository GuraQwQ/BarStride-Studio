# Making music with the Agent

## Production team

In a production chat, open **Production team**, enter a shared brief and select 1–16 bars. Assign up to four members to different tracks. Choose empty MIDI ranges for melody, chords, bass and drums. Mixing requires an existing part and changes the whole track’s static gain by at most 6 dB. Frozen, protected or volume-automated mix targets are unavailable.

Each member runs in a separate worker with the shared brief and its own role. Up to two work at once. A separate reviewer receives the combined score and readings from a short mix window. The review is advisory. Check the bar numbers and audition the full candidate before accepting. A request can incur charges even when the result is interrupted or rejected.

Resume unfinished work after a pause, or redo one part. To switch providers, explicitly choose the current connection and model when resuming. The last reviewed version remains recoverable during a redo. Combining parts opens a normal candidate for approval. Any change to the source revision requires a fresh assignment.

## Resuming production

Pause at a milestone when you want to edit between steps. On resume, the workspace rechecks the saved work against the current project. Keep the resolved connection or explicitly select another connection and model. Review the destination before switching, since it receives the current production context. Previous requests and render costs remain charged to the Goal. Use the peak window and review notes to choose the next check. An unmeasured window has no peak result.

When a revision has a saved first draft, restore selected MIDI onsets from that draft. The reference draft is protected against ordinary note changes and group toggles. Recheck the whole candidate before approving it.

New chats show a project overview and one example below the input. To see prompt cards, enable **Show starter prompts in new chats** in **Settings → Agent**.

Choose a connection in **Agent → Select model**. Start with a copy of the [demo](getting-started.md). Select Hook, bars 5–8, and try “Vary the last two bars. Keep the downbeats, avoid the bass register and leave the mix alone.”

## Questions, notifications and suggested prompts

Open **Settings → Agent** to select how the Agent interacts with you. A question normally pauses the turn. With asynchronous questions enabled, the Agent can continue independent read-only analysis while you decide. Choose an option or write your own response. Return to the original chat to answer. Cancelling the task also cancels its question.

Windows notifications are on by default. They report questions, completed work and proposals ready for review without including chat text. Windows notification preferences can prevent them from appearing.

Predictive input is off by default. When enabled, the current model can suggest your next request at the end of its answer. Only available project memory is used. The suggestion is removed from the conversation context. Tab fills the draft and Escape dismisses it. A suggestion does not authorize an edit.

## Review the result

1. Inspect the plan and track references. Confirm any change in scope before asking for a whole-track processor.
2. Read the affected clips and downstream routing. Disable a group to hear its contribution. Dependent groups can become unavailable.
3. Compare versions over the same window. Use local measurements when the question concerns clipping, exact timing or gain.
4. Accept the enabled groups as one change, or discard the proposal. An unrelated hand edit should survive. A changed dependency requires checking again.

**Planning and recovery.** Goal checkpoints track progress, branches, limits and local redos. On interruption reopen the project and continue explicitly. Ordinary staged work uses **Restore proposal**. A Goal continues from its own checkpoint. A reported budget is only as complete as the provider's usage data. Stop and inspect unknown cost before continuing paid work.

**Skills.** The [built-in skills](../agent/skills) cover voicing, phrasing, drums, arrangement, reference matching and mixing. They guide the model. Rust still enforces the allowed operations.

## Constrained music scripts

Use the [velocity example](../examples/music-scripts/humanize.json) with the demo's drum clip. Query the actual clip ID first. Supply a current context, selection and allowed actions to `authorize_music_script`. Pass the returned token and program to `run_music_script` in `dry_run` mode, poll to completion and inspect the preview. Only `propose_music_script` stages it. A new authorization is needed after expiry or a scope change.

The script vocabulary is limited to supported musical operations. A fixed seed makes the transform reproducible. It does not grant filesystem or process execution. Inspect current limits through [capabilities](cli.md).

## Audio milestones in development builds

Keep the first proposal available. Check missing attacks against the separated source, then compare the solo render and the mix. Repeated octave disagreements can indicate two parts. Audition an additional layer separately before replacing the lower line. After editing notes, repeat the same-phrase instrument trial if its evidence has expired.

For an identified solo instrument, keep its low notes and harmonies together. For an ensemble, check the proposed parts against the recording. Use `compare_transcription` for aligned bars. The standalone [CLI workflow](cli.md#check-the-rendered-file) can measure a complete stereo preview, including peak overshoot between samples. Inspect timing, expression and sustained notes separately. A closer level envelope does not guarantee the correct pitches.

An approved whole-project plan can contain `audio_plan` steps. The studio checks each step against the preceding preview. Use existing clip and track IDs. Local timing edits use source frames and clip-relative ticks. A stopped measurement still consumes its reserved render. On resume, review the last valid checkpoint and any source conflicts. Final edits remain pending until you approve them.
