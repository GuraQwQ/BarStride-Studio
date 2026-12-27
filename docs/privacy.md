# Project data and privacy

## Team requests

A team member receives the shared music brief and assigned part information. The read-only reviewer receives the combined note data, including imported notes, plus local meter readings. Team requests do not include chat history, other members’ reasoning, raw audio or general editing tools. Choosing a different connection for a retry sends that step’s input to the new provider. Completed parts, review notes and usage records persist in the project’s conversation file. Usage may be incomplete if the connection closes early.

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
