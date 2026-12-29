# Project data and privacy

When audio listening is enabled for a compatible connection, the Agent can request audio by project bars. A mix excerpt excludes pre-roll. You can approve individual listening notes in a proposal, edit or remove them in project memory, or disable memory. Approved notes can enter later prompts as historical context. Changing memory does not delete previous conversation messages or earlier requests from a provider.

An interrupted export leaves a local record next to the project. It contains absolute output paths and file fingerprints. Review these paths before resuming and exclude the record from shared projects. Discarding a queue keeps completed audio. If a staging folder contains unknown files or folders after a process failure, the studio preserves it for inspection.

Global media folders are registered locally. The desktop reads file metadata and local previews. Removing a registered folder keeps the files. A standalone CLI may browse a local folder explicitly. Restricted clients can plan timing from supplied metadata and propose edits. They cannot scan arbitrary directories or launch an export queue.

Optional frame indexing and MP4 export run locally using the FFmpeg directory selected through `BARSTRIDE_VIDEO_TOOLS`. Indexing reads the chosen video and computes a content fingerprint. Export reads the reference and the selected full-mix WAV. No video is included in a model request. Lyrics supplied to a production team are part of its text context.

Project sessions can retain prior team scores, instructions, connection and model names, and reported usage. Review these before sharing a collection with its session. Automatic save files are staged beside the project and cleaned on the next exclusive open after an interruption.

Production and review can use separate connections. A follow-up pass can include a prior score, performance points and track-wide musical summaries. The reviewer receives the shared brief, score or summary, possible note overlaps and short-window meter readings. Review can send data to a different provider if you pin a different connection. A project collection includes team history only when you include the session. Check the brief, imported scores and chat history before sharing it.

## Team requests

A writing member receives the shared brief, role, timing, its part instructions and up to twelve tail notes from each explicit predecessor. A rewrite includes in-range notes. Mixing includes track gain and note statistics. The independent reviewer receives assigned scores or a summary, including imported material, plus local mix readings. Team requests exclude raw audio, chat history and general editing tools. A provider switch sends the new step's inputs to that provider.

Saved conversations can include completed parts, review notes, usage and Goal checkpoints. Include a conversation in a collected project only if the recipient should receive that material. Charges can remain unknown after an interruption.

| Location | What may be present |
| --- | --- |
| `*.bar` | Notes, arrangements, project history, memory, routing, plugin references and saved plugin state |
| `*.barstride-audio/` | Imported audio, recordings, samples, frozen media and derived data |
| `*.agent.json` | Conversation text, tool evidence, task checkpoints, scripts and unaccepted proposals |
| Application data | Provider settings, local paths, recent projects, resource packs, logs and WebView state |

For a checkout, the main application data root is `.barstride`. Installed versions share the installation's `data` directory. Keep private copies of the project and its companions before testing an unfamiliar plugin or build.

**Local work.** You can edit, measure and render without a model. Initial setup and optional downloads contact external repositories. Plugins and custom providers run code and may have their own network behavior.

**Remote models.** Sending a request can disclose prompts, conversation history, project context, track names and analysis results. Direct model listening also requires explicit audio permission. Use synthetic content to check the connection. Provider retention, billing and access policies depend on the selected service.

**Before sharing.** Review project memory, paths, embedded plugin data and names. Check rights to redistribute the music and samples. Exclude credentials and session history. Redact command transcripts, crash logs and screenshots. Report accidental exposure through the [security process](../SECURITY.md).

## Video and vocal labels

The reference video is opened locally for the current session. The editor does not send its frames to the model. Vocal labels and phrase timings are project text and can appear in Agent or team requests. Remove sensitive labels before using a remote provider.
