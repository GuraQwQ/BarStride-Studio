# Making music with the Agent

Choose a connection in **Agent → 选择模型**. Start with a copy of the [demo](getting-started.md). Select Hook, bars 5–8, and try “Vary the last two bars. Keep the downbeats, avoid the bass register and leave the mix alone.”

## Review the result

1. Inspect the plan and track references. Confirm any change in scope before asking for a whole-track processor.
2. Read the affected clips and downstream routing. Disable a group to hear its contribution. Dependent groups can become unavailable.
3. Compare versions over the same window. Use local measurements when the question concerns clipping, exact timing or gain.
4. Accept the enabled groups as one change, or discard the proposal. An unrelated hand edit should survive. A changed dependency requires checking again.

**Planning and recovery.** Goal checkpoints track progress, branches, limits and local redos. On interruption reopen the project and continue explicitly. Ordinary staged work uses **恢复候选**. A Goal continues from its own checkpoint. A reported budget is only as complete as the provider's usage data. Stop and inspect unknown cost before continuing paid work.

**Skills.** The [built-in skills](../agent/skills) cover voicing, phrasing, drums, arrangement, reference matching and mixing. They guide the model. Rust still enforces the allowed operations.

## Constrained music scripts

Use the [velocity example](../examples/music-scripts/humanize.json) with the demo's drum clip. Query the actual clip ID first. Supply a current context, selection and allowed actions to `authorize_music_script`. Pass the returned token and program to `run_music_script` in `dry_run` mode, poll to completion and inspect the preview. Only `propose_music_script` stages it. A new authorization is needed after expiry or a scope change.

The script vocabulary is limited to supported musical operations. A fixed seed makes the transform reproducible. It does not grant filesystem or process execution. Inspect current limits through [capabilities](cli.md).
