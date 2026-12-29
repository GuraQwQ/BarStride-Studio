# Making music with the Agent

For an exact drum cycle, use a step grid with a stable seed. For linked time edits, first identify every affected source and comp track. A team can optionally measure the completed candidate and stage a second mix with a gain ceiling and backing automation. [See team comparison](cli.md#mixer-actions-and-team-comparison). Agents can plan an export queue. Directory access and writing files remain local operations.

A team can reuse a reviewed phrase in a later section, then align existing recordings to its guide notes. The [CLI workflow](cli.md#lead-sheets-continuous-vocals-and-local-review) describes syllable labels, target protection and local rework. Reviewers receive timing flags and score summaries. Direct model listening still requires an enabled audio provider. A request to rework a phrase is a proposal. Compare both versions at matched loudness before accepting.

## Production team

Open **Production team** in a production chat. Choose 1–128 bars, write a shared brief and assign melody, chords, bass, drums, instruments, MIDI expression or mix to existing MIDI clips on up to 16 tracks plus separate vocal destinations. Up to two workers run together. The panel shows the number of tasks and the project's proposal group limit before you start.

The workbench divides parts by density and shares compact bar-level harmony, rhythmic accents, bass, motifs and dynamics across authorized dependencies. Writers can leave a short musical handoff with the phrase location and where they intend to make room. The next member checks it against the actual notes. Explicit tasks retain their ranges. Choose **Choose ranges and dependencies** to work on separate clips on the same track or to set an explicit order. A writing assignment spans at most 16 bars. Note windows on a track must be disjoint. Expression tasks can share a note window and must use distinct controllers there. **Allow local rewriting** authorizes replacing existing notes in that window. A note crossing a boundary must be resolved first. Mixing changes the whole track’s static level by 1–6 dB. Enable pan changes explicitly to move up to 25 points, alone or with a gain change. A frozen, locked or volume-automated mix target is unavailable.

### Check phrasing and revise once

Look for places where one instrument finishes a phrase and another answers it. The reviewer receives locations of rests, recurring three-note shapes, simultaneous attacks and bass notes that meet the kick. Sustained lines and deliberate doubling can fit the brief. These counts help locate passages to check by ear.

When starting a team you can allow one automatic revision. The first review must identify a writing task and one to four bars. The team can adjust generated parts that depend on it in the same bars. Notes crossing either boundary stay intact. Both passes share the same limits and can incur charges. The team measures and reviews the result again. It keeps the first take as the default unless the second review finds a clear improvement on a changed task. Compare both available takes before you approve anything. You can leave the option off and request changes yourself. When resuming against a manually edited project, the workbench starts from the reviewed first take and discards unfinished revisions. Check any hand-entered notes you want to preserve.

### Combine two versions

1. Name the next version and revise a phrase. After review, open **Version history** and restore the common starting point. The completed pass stays in history.
2. Make a second pass. Open **Revise range** for the same assignment and choose the bars or ticks you want to take from the first pass.
3. Pin the versions you want to keep. At each task, choose a version under **Add to merge**. Select the local range first for notes. You can also take a whole expression, instrument or mix task.
4. Choose **Check conflicts and budget**. Remove individual picks to keep the current version, then run **Merge and review**. If someone edits the project, choose **Check manual edits** and approve the direct tasks to redo. Review the resulting candidate before applying it.

The reviewer can see which assignments authorize an instrument change. A member’s private rewrite instructions stay with that member.

### Continue after a review

Use **Add a production pass** to keep the reviewed notes and assign subsequent work. Choose **Orchestration** to allow a choice among installed built-in instruments. Assign expression to a controller and range. Place the mix last on each track. It sees the previous assignments for that track, including their instrument and performance decisions.

Choose **Revise range** on a reviewed part, select a bar or enter start and end ticks relative to the assignment, then choose **Redo range**. Only notes fully inside that range are replaced. Notes held across an edge and the rest of a fixed import stay in place. Use **Lock part** to protect the reviewed assignments on a track.

To continue a transferred team project, close the candidate review and choose **End goal and return to team**. After editing, choose **Keep inserted notes** on an additive task, then **Check manual edits**. If an inserted note overlaps a proposed note of the same pitch, **Keep manual notes** removes only the conflicting proposals. Check the count and any dependent tasks before continuing. An instrument or mix pass can depend on every clip on its track. **Version history** keeps up to six earlier reviews. Restoring a version preserves cumulative usage. A change to a source, track binding or lock can make earlier versions unavailable for comparison. Review the compatible versions before approving one.

For longer sessions, choose a batch size and a cumulative measurement limit. You can close and reopen a paused project between batches. A production model writes the parts. The read-only reviewer uses the same model by default. To use a separate model, select it, pin it for review, then choose the production model. Check the destination before sending the score.

The group number beside a task identifies the edits that can be enabled together. For example, adjacent 16-bar sections may share a single group in a 128-task piece. You can still request a revision of one task.

A separate reviewer receives the combined score or a summary and readings from up to three short mix windows. The optional audio review uses excerpts from the same measurements. Enable both the plan setting and audio listening on a supported connection. The panel shows the number delivered or the reason the reviewer used score and meter data alone. This samples the project and cannot certify an entire song. A flagged section is a suggestion to listen. Inspect the marked tasks, write revision instructions and redo the relevant member. Dependent generated tasks run again. Imported material stays fixed until you explicitly request regeneration. Reopening the final Goal can offer compatible earlier versions for listening. Use the preview stems option to share an unapproved mix and individual tracks. A retry can incur charges even if you reject the output.

After manual edits, use **Recheck and resume**. Review the affected task numbers before authorizing a recalculation. Keep the original connection or explicitly select a new one. Stage the result as a regular candidate, or choose **Save as a full-song Goal**. The latter groups completed work by dependency level. Review the final checkpoint and audition it before approving. Canceling a team Goal returns the parts to the team.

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

## Vocal cues and tool limits

Label phrases by word or phoneme in a staged audio plan. The team reads cues for each assignment, including relative onsets, durations, base transposition, reverse, mute and lock flags. A base transposition is relative to the recording. Recheck pitch before using it as a melody. Longer lists are sampled and disclose their stride. Moving a cue between sections updates the input fingerprints for both ranges.

Each turn allows 24 workbench tool calls including preflight. Count each batched score range separately. The four authorized excerpt slots and the three pairs in a separately authorized blind review have distinct limits. Token, cost and render budgets remain in force.
