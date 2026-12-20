# Architecture

~~~mermaid
flowchart LR
    UI[Svelte and Canvas] --> Host[Tauri session]
    Host --> Rust[Rust workbench]
    CLI[JSONL CLI] --> Rust
    Rust <--> Worker[Node Agent worker]
    Worker <--> Provider[Configured model]
    Rust --> Candidate[Candidate projection]
    Candidate --> Review[Review and accept]
    Review --> Song[Project and undo history]
    Song --> Engine[Tracktion and JUCE]
    Candidate --> Engine
    Engine --> Audio[Playback and offline rendering]
~~~

| Path | Responsibility |
| --- | --- |
| [Desktop](../apps/desktop/src) | Gestures, arrangement, piano roll, mixer and review surfaces |
| [Tauri](../apps/desktop/src-tauri/src) | Project lifecycle, native windows, background jobs and resources |
| [Studio](../src/studio) | Project state, command validation, analysis, undo and persistence |
| [Candidate model](../src/studio/candidate.rs) | Resolve dependencies, enforce scope, construct the preview |
| [Agent](../agent) | Provider adapters, tool interaction, context and production skills |
| [Audio bridge](../src/studio/tracktion.cpp) | Build the audio graph, host plugins and render |
| [Build patches](../cmake) | Changes applied to the pinned upstream engine and JUCE sources |

## Boundaries

Format 10 keeps folders, time markers and editable comp plans in the Rust project. Folders organize the view independently of audio routing. Automation uses the engine clock and commits one gesture at a time. File exports involving external plugins render in a separate process, with validation and publication in the owning session.

Input assignments and software monitoring last for the current device session. Armed tracks share one recording transport. The recovery journal preserves track IDs, take numbers and audio references together. Comping creates clips that reference the original recordings. The editable plan retains the source clips and microphone assignments. Transcription checks use the candidate version and project time map, and corrections stay in the candidate until approval.

A project has one owning session. Tracks contain clips that may share a pattern. A clip-specific edit separates a shared pattern on write. IDs identify objects across tools, and revision or read-set checks protect edits against stale assumptions.

Manual edits use the project command path. The Agent stages groups in a candidate. Review projects the enabled groups against current dependencies. Acceptance creates a single undoable change. Session persistence is separate from the project so pending work can be restored explicitly. Device synchronization and saved revisions are distinct.

The CLI and desktop call the same Rust domain logic. JSONL is a local control interface. Keep it within the same trust boundary as the desktop user. See [CLI usage](cli.md) and [plugin risks](plugins.md).
