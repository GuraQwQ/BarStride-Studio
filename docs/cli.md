# JSONL CLI

Build with `.\studio.ps1 -BuildCli`. Launch one process per project. Keep the DLL beside the executable. Read and write UTF-8 with one JSON object per line. An input line is limited to 4 MiB.

~~~powershell
Get-Content examples/cli/inspect.jsonl -Encoding utf8 | .\.barstride\cli\barstride.exe --project 'D:\Music\Night Keys.bar'
~~~

Use a real existing project path if you want to inspect it. A new path can create a new project. The [demo client](../examples/demo-project/create.mjs) shows how to keep a session open, collect assigned IDs, handle errors and submit a proposal.

## Discover the current contract

~~~jsonl
{"id":1,"op":"capabilities","command":"propose_batch"}
{"id":2,"op":"snapshot","reply":"compact"}
{"id":3,"op":"inspect_song"}
{"id":4,"op":"list_instruments"}
~~~

Replies have `version`, echoed `id`, `ok` and `data` or `error`. Check `error_info` when present. Query `capabilities` with `command` set to an operation, `dispatch.<kind>`, `agent_control.<op>` or `propose_batch.<tool>`. Check `available_only`, current budgets and the saved revision. `if_context` protects the whole context. For specific dependencies use `inspect_resources` and its `read_set` with `if_reads`.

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

## Restore a staged change

After reopening, compact snapshots may contain `recoverable_candidate` with no active `candidate_version`. Check the saved version before proceeding.

~~~jsonl
{"id":5,"op":"dispatch","action":{"kind":"restore_candidate"},"reply":"compact"}
{"id":6,"op":"inspect_candidate"}
{"id":7,"op":"quit"}
~~~

The engine checks locks and dependencies on restoration. A conflict should prompt a fresh read. Resending the previous operations can duplicate a change. Keep the sibling session file for this workflow. For Goal checkpoints see [Agent](agent.md).
