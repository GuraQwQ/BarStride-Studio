# Architecture

Step data expands into normal MIDI events on the Rust side. A stored binding separates generated notes from hand edits. Range edits share the bar editor’s projection for note expression, CC, audio and automation. The render queue runs one item at a time and rechecks the project revision and candidate identity before continuing.

The team projects each vocal phrase into a dependent audio group. Projection checks the original recording, destination permissions and occupancy again before commit. Reprises store an independent score. Isolated instruments and effects exchange bounded audio and MIDI blocks with a local worker. Optional video indexing and muxing run off the desktop UI thread and share the project tempo map.

The workbench checks merge selections and their dependencies before running a production pass. Preview reports are transient. Pinning protects a stored version across interrupted reviews. Pending changes stay outside the accepted song.

MIDI content edits can share background saves in projects containing audio and plugins. A native editor requires a current playback revision. The engine reuses aligned audio clips and cached MIDI sequences only after verifying the timeline and topology. Full synchronization remains available on a mismatch.

The Rust session owns team assignments, validated member responses, project quotas and proposal groups. Each writer sees one assignment, the roles active in the same bars and short context from declared dependencies. A handoff from an upstream writer is a musical suggestion. The host alone controls permissions and task boundaries. A read-only reviewer receives bar-level score evidence, phrasing cues and up to three mix readings. Only the Rust session can schedule an optional second pass. It retains the reviewed score, restricts changes to the authorized bars, checks dependencies and charges both passes to the same budgets. With per-plan and connection permission a compatible reviewer can receive audio from those same windows. Only the delivery status survives a session restart. Approved scopes and checkpoints are stored with the conversation. The desktop polls team activity separately from large editing snapshots. No worker can accept the combined candidate. See [production teams](agent.md).

A production batch limits calls. Candidate groups determine review granularity. Goal checkpoints record dependency levels, with separate final alternatives for compatible reviews. The Rust session validates the controller, clip, tick range and inherited MIDI state. It reserves mix measurements before dispatch and checks media again at handoff. See the [CLI contract](cli.md).

The desktop reuses unchanged rows only with an exact snapshot token and unchanged pattern references. The arrangement keeps row positions and mounts detailed content near the viewport. Editing, audition and transport revisions remain separate. The playback engine can reuse paired MIDI event lists during eligible live edits. Each new node keeps its own cursor. Full projection, changed timing, clip range, notes, channel or controllers invalidate the affected cache.

Pattern and timing data use shared immutable snapshots with copy-on-write edits. The engine compares clip position, timing generation and notes before updating a MIDI sequence. Background saves serialize patterns directly into a temporary file. The session checks the revision and cancellation before publishing. The session queues the newest eligible MIDI revision behind one active automatic save. During playback it batches score updates, except near the end of the song. Recording, automation monitoring and candidate playback have priority. The project, disk and playback revisions can differ.

~~~mermaid
flowchart LR
    UI[Svelte and Canvas] --> Host[Tauri session]
    Host --> Rust[Rust workbench]
    CLI[JSONL CLI] --> Rust
    Rust <--> Worker[Node Agent worker]
    Worker <--> Provider[Configured model]
    Rust --> Proposal[Proposal projection]
    Proposal --> Review[Review and accept]
    Review --> Song[Project and undo history]
    Song --> Engine[Tracktion and JUCE]
    Proposal --> Engine
    Engine --> Audio[Playback and offline rendering]
~~~

| Path | Responsibility |
| --- | --- |
| [Desktop](../apps/desktop/src) | Gestures, arrangement, piano roll, mixer and review surfaces |
| [Tauri](../apps/desktop/src-tauri/src) | Project lifecycle, native windows, background jobs and resources |
| [Studio](../src/studio) | Project state, command validation, analysis, undo and persistence |
| [Proposal model](../src/studio/candidate.rs) | Resolve dependencies, enforce scope, construct the preview |
| [Agent](../agent) | Provider adapters, tool interaction, context and production skills |
| [Audio bridge](../src/studio/tracktion.cpp) | Build the audio graph, host plugins and render |
| [Build patches](../cmake) | Changes applied to the pinned upstream engine and JUCE sources |

## Boundaries

Collected project files carry their plug-in isolation flag across renames and saves. Authorization belongs to one session and one slot. The owning process verifies file digests and output layout before publishing a stems directory. A confirmed Goal edit remains saved if a later export fails. External plug-in freezes and virtual playback diagnostics share the offline worker. Interactive playback still runs in the host.

Format 12 stores per-note expression with each pattern. The first undo and redo entries can reference unchanged patterns in the current project by position and ID. Subsequent entries reference the preceding snapshot. Existing projects upgrade on save. Format 12 keeps folders, markers, comp plans, MIDI channels, articulation maps, per-project built-in templates and media tags in the Rust project. Relative loop phase and absolute source frames drive playback and rendering. Long-form DSP uses disposable per-block caches. Proposal approval rechecks the source and current edit permissions. Project conversations share usage counters independently of musical undo. Folders organize the view independently of audio routing. Automation uses the engine clock and commits one gesture at a time. File exports involving external plugins render in a separate process, with validation and publication in the owning session.

Input assignments and software monitoring last for the current device session. Armed tracks share one recording transport. The recovery journal preserves track IDs, take numbers and audio references together. Comping creates clips that reference the original recordings. The editable plan retains the source clips and microphone assignments. Transcription checks use the proposal version and project time map, and corrections stay in the proposal until approval.

A project has one owning session. Tracks contain clips that may share a pattern. A clip-specific edit separates a shared pattern on write. IDs identify objects across tools, and revision or read-set checks protect edits against stale assumptions.

Manual edits use the project command path. The Agent stages groups in a proposal. Review projects the enabled groups against current dependencies. Acceptance creates a single undoable change. Session persistence is separate from the project so pending work can be restored explicitly. Device synchronization and saved revisions are distinct.

The CLI and desktop call the same Rust domain logic. JSONL is a local control interface. Keep it within the same trust boundary as the desktop user. See [CLI usage](cli.md) and [plugin risks](plugins.md).

## Source editing and playback

Format 13 stores vocal labels, reverse state, formant controls and pitch curves at absolute source frames. Compatible adjacent slices can share one continuous render. Playback, waveform overviews and processed pitch checks reference the same span. The stretch cache is disposable. The first use verifies a content digest and later reads reuse the check while file metadata stays unchanged.

The desktop video reference uses a local object URL for the current session. Frame stepping and CLI video queries use the same tempo map. The video stays muted and its bytes are excluded from the project and the model request.
