# JSONL CLI

## 逐轨录音、演奏法和逐音审查 · 开发版

以下均为用户工作台的 `dispatch` 动作。录音使用同一设备时钟。设备设置最多启用 32 路输入、2 路输出。先用 `add_audio_track` 建轨，再用实际轨道 ID 替换示例。

```json
{"op":"dispatch","action":{"kind":"set_track_inputs","inputs":[{"track":1,"channel":0,"armed":true,"monitor":"off"},{"track":2,"channel":1,"armed":true,"monitor":"auto"}]}}
{"op":"dispatch","action":{"kind":"record_armed","start":0,"end":7680,"looping":true}}
{"op":"dispatch","action":{"kind":"stop_recording"}}
```

- `inputs` 全量替换，空数组断开。channel 是已启用输入的零基序号，桌面显示从 1 开始。stereo 默认 false，立体声对从偶数序号起，不可重复使用同一通道。armed 默认 false。monitor 可选 off（默认）、auto（待命时）、in（常开）。开启软件监听前先检查耳返与硬件直通。切换设备或重开工程需重绑。单轨 `start_recording` 录音和麦克风哼唱前先断开逐轨输入。
- `start` 和可选 `end` 使用工程 tick，区间左闭右开。不传 end 就手动停止。指定 end 时轮询快照触发收尾并按时间图裁到边界。looping 默认 false，循环多遍要求指定至少两秒的范围，用 stop_recording 收尾。第二遍起保留在独立静音轨，整组一次撤销。设备或部分文件异常时检查 recordingPending 和 syncError，核对后用 stop_recording 重试或明确 cancel_recording 放弃。完整快照看 trackInputs、bankActive 和 punchEnd。
- `comp_takes` 的 segments 为 2–128 段，每项给出 clip 和绝对 start、end。按时间递增且相接或交叠，最多两段重叠，交叠处交叉淡化。仅使用未冻结、未循环、未伸缩移调的原始音频。created 返回新静音轨，源轨仍保留。
- `remap_cc` 的 clip、from、to 把整条曲线迁到空 CC。普通 CC 支持 cc0–cc119，值 0–127，通道模式消息不在其中。pitch_bend 是独立的 14 位弯音。RPN / NRPN 组合消息按顺序保留，不用单条曲线改写。标准 MIDI 文件按轨道和通道拆分导入，导出分配通道和音色，未保留原始 Program 序列。
- `perform_notes` 传 clip、音符 ID 数组 ids 及 style。style.kind 取 legato（到下个选中起音）、staccato（时值减半）、swing（另传 ticks 1–240，延后正八分反拍并保留结束位置）、keyswitch（另传 pitch 0–127，在首个选中音之前插入不超过 60 tick 的切换音）。切换键功能取决于目标乐器。
- 转录候选从完整快照 candidate.groups 定位 group，从 previewTracks 取音符 ID。带顶层 if_review 调用 `inspect_transcription_note`，传 group、note 和可选 listen。listen 为 true 时播放原声对应区间。完整快照 candidate.noteReview 给出绝对起止帧、频谱峰 peaks 和单声部 pitch 估计，重算最多取前两秒。使用 `edit_humming_candidate` 明确修正后刷新快照，正式写入仍需用户确认。doubtfulNotes 为低置信起音的 [片段内 tick, 音高]。整组试听用 `audition_humming` 的可选 group。

## 音频制作与恢复 · 开发版

工程格式升至 9。格式 8 的素材和历史保留，旧片段默认无锚点。下次保存时迁移，旧版不能打开格式 9。需与旧版协作时先保留副本。

以下操作使用工作台的 `dispatch`，由用户执行。受限外部 Agent 只能通过已授权的候选工具提案。涉及异步任务时轮询快照，开始成功只代表已受理。

- `slice_sample` 可选 `boundaries`，按原 WAV 的绝对帧填写首尾在内的 count + 1 个边界。首尾与已应用采样区间一致，每片至少两帧，不能同时设 transient 为 true。可选 `midi_start` 指定工程起始 tick，按时间图映射各切点并生成 MIDI，鼓垫和 MIDI 一起撤销。`preview_slice` 传 track、key、from、to 试听原声半开区间，不套用鼓垫音色参数。
- `set_audio_warp` 传 clip 和 markers。每个锚点是 [原文件绝对帧, 片段内目标 tick]，两列都须严格递增，首尾隐含，最多 128 个，限非循环音频。首次设置沿用当前拍长。空数组删除局部锚点，保留整体拍长。剪裁、拆分和循环前先清除锚点。轮询 stretchProcessing 与 stretchError。快照 audio 含 sourceOffset、sourceLength 和 warp。Agent 用 `propose_audio_plan` 的 edit.warp 提交候选。
- `bounce_track` 传 track 和可选 spec，使用 WAV 导出规格，取推子后信号，保留上游及侧链，截断目标输出总线、发送和主链。保留原轨并创建默认静音的新音频轨。轮询 exportJob 的 running、error、bounce_track 和成功时的 bounce_clip，可用 `cancel_export`。渲染期间修订变更则取消提交。
- `barstride --project <工程.bar> --safe-plugins` 以独占安全模式打开。桌面可用 `--safe-plugins <工程.bar>` 启动。快照 safePlugins、skippedPlugins 标出跳过的槽，精简上下文用 safe_plugins、skipped_plugins。保存前后保留原状态。用户显式 `restore_plugin` 传 track 和 slot 逐个实际加载，主输出 track=0，乐器 slot=0。恢复只作用于本次会话。未恢复的 VST3 不用于正式渲染。安全模式暂不做旧插件类迁移和暂存参数探测。加载故障插件仍可能导致宿主退出。
- 全工程计划 `submit_plan` 新增 `action:"audio_plan"`，同名参数复用音频编排 lanes。按正式工程原片段、时间和素材摘要复核，当前步骤不能引用计划先前新建的片段 ID。Goal 可在预算内使用 analyze_mix 复核当步投影，source=original 指本步工作副本。遇到检查点冲突，先看 resume_milestone 与原因，再决定继续或重新拟定计划。不得自动采纳。

```json
{"id":1,"op":"dispatch","action":{"kind":"slice_sample","track":1,"key":36,"count":3,"boundaries":[0,12000,36000,48000],"midi_start":0}}
{"id":2,"op":"dispatch","action":{"kind":"set_audio_warp","clip":2,"markers":[[12000,600],[24000,960]]}}
{"id":3,"op":"dispatch","action":{"kind":"bounce_track","track":1,"spec":{"start_tick":0,"end_tick":3840,"tail_ms":800,"bits":32}}}
```

以上为三个独立示例，ID、源帧范围和 tick 取自实际工程。

Build with `.\studio.ps1 -BuildCli`. An open desktop project and CLI clients share one session. Keep the DLL beside the executable. Read and write UTF-8 with one JSON object per line. An input line is limited to 4 MiB.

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

## Scoring and stem balance

The [score example](../examples/cli/score.py) takes the CLI path, an empty project, a score JSON file and an optional revision. Supply arrays named `drums`, `bass`, `chords` and `lead`. Each note is `[start, duration, pitch, velocity]` in quarter notes from beat zero and MIDI units. The example creates eight bars and replaces only lead onsets in bar seven. The default 12-group budget fits 128 notes per part. The example sets Reese bass brightness to 8 and release to 35 to leave room for the lead. These macros apply only to the new bass track. New tracks created with `propose_track_and_clip` accept an initial integer `db` from −60 to +6.

With whole-track permission, call `agent_tool` with `name` set to `propose_mix_calibration`. Choose 1–8 sources and a main window where all of them play. Optionally add up to two distinct windows to check sparser passages or transitions. Each window needs 400 ms of music and may span up to 30 seconds including pre-roll. Pass `read_set` to bind additional project reads.

```json
{"tracks":[1,985,1165,1685],"first_bar":65,"last_bar":72,"check_windows":[{"first_bar":1,"last_bar":8},{"first_bar":57,"last_bar":64}]}
```

The tool measures the pending candidate or current project in a separate process. Main-window loudness sets the initial faders. With extra windows, the tool limits selected chords, pad and bass tracks individually to an estimated 8 dB below the selected lead in the 250–2500 Hz band during active lead frames. Inspect `windows[].masking` for measured `before_db` and estimated `projected_db`. An empty list means there was no comparison. Check nonlinear processing and pre-fader sends separately.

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

`search_audio` analyzes source audio on first use. It reuses the index by SHA-256, source frames, sample rate and algorithm version. Project asset cleanup removes these derived files. Supply up to 512 clips, 180 seconds and 17.28 million frames per query. For one clip, restrict the source window with `from_frame` and `to_frame`. Use `offset` and `limit` to page through matches. Filter with `voiced`, `feature` or `max_semitones`. Pitch is a single-tone estimate. With `nominal_pitch`, the reported `nominal_delta` measures the difference from that MIDI key in semitones. Audition uncertain notes, onsets and speech boundaries.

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

## Review and exit safely

Bind approval, discard, group toggles and variant changes to the `candidate_review_id` returned by `inspect_candidate` or a snapshot. Pass that value as top-level `if_review`. A stale action returns `STALE_REVIEW`. Refresh the proposal and ask for a new decision. Without this field, the CLI uses the last proposal or project view returned on this connection. `candidate_version` still guards batch appends. `dispatch.regenerate_candidate` reuses the original task and checks the original scope before starting the Agent.

If manual edits are unsaved, plain `quit` leaves the session open. Use `{"op":"quit","save_changes":true}` to save or choose `false` only after explicitly deciding to discard changes. Pending recordings must be resolved first. Restricted clients cannot make this decision.

After a native VST3 editor closes, a failed write leaves captured parameters in the unsaved revision. Retry `dispatch.save` and check `project.dirty`. To recover recordings after reopening, call `stop_recording` while `recordingPending` is true. A missing recording target is recreated with its original ID and track type. Unsaved names, sounds and routing are outside the recording journal.

An asynchronous replacement or regeneration can replace only the review it started with. Changes to a proposal, variant or group selection invalidate that replacement. Deleting a bus also checks sends, automation, output routes and sidechains on the other affected channels.

Freezing and offline exports check plugin instances, factory sounds and referenced assets. Restore missing inputs and retry. With positive or automatic `tail_ms`, the offline copy renders frozen tracks from their original sources and effects so later notes stay out of the tail. The original assets and plugins must be available. A zero tail uses the frozen audio. If a track was frozen with missing inputs in an earlier version, restore the inputs, unfreeze and freeze again.

Use a half-open tick range `[start_tick, end_tick)`. Each stereo WAV must fit the 32-bit RIFF limit, including the resolved tail and a 4 KiB header allowance. Shorten the range or lower the sample rate if it exceeds that limit. FLAC accepts 16- or 24-bit integer PCM only.

## Audition a MIDI phrase

For `match_timbre` with a MIDI track, the reference and bar range must overlap for 0.4–12 seconds. `phrase.frames` excludes pre-roll at 48 kHz. Submit all `optimization.groups` in order through `propose_batch`, preserving each `args.tone_evidence` string. In `inspect_candidate`, check the enabled groups for freshness and the full candidate for `projectable`. Repeat the trial if the source, performance or selected settings have changed. An independent instrument change can omit the evidence.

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
