# First session · 第一次使用

Start with [the build guide](building.md). No provider, payment or plugin is required for the local exercise. The default language is Simplified Chinese. Press Ctrl+, and choose English from the first dropdown. Language changes take effect immediately.

## Create Night Keys

From the checkout root run the [demo generator](../examples/demo-project/create.mjs) after building the CLI.

~~~powershell
node .\examples\demo-project\create.mjs
~~~

The JSON result contains a new `project` path, four clip IDs, the saved revision and a candidate version. Keep the folder open. Each run creates another folder. The eight bars use only internal sounds.

1. Start `.\studio.ps1 -Project 'D:\path\to\Night Keys.bar'` with the printed path. Close any CLI holding that project first.
2. Choose **Editor**. Select a clip in the arrangement. The lower pane shows notes and velocities. Use **Mixer** to inspect the four outputs.
3. Choose **Restore proposal**, then **Compare**. The Hook track has one proposed A5 near the end of bar eight.
4. Compare **Original** and **Proposal** at a comfortable level. **Raw diff** plays B minus A. **Boosted diff** can amplify small differences substantially.
5. Use **Apply** to accept or **Discard** to discard. Undo restores the prior version. Use Ctrl+K to find commands.
6. Export a stereo mix as WAV or FLAC. Choose stems to receive separate audio files with a manifest.

## Keep the session portable

A `.bar` file stores structured project data. The adjacent `.barstride-audio` directory holds managed media. The sibling `.agent.json` can contain private conversations and pending work. Move the files together for personal backups. For sharing, collect the project, check missing assets and explicitly choose whether to include the session. Back up old JSON projects before opening them because the loader may rename them to `.bar`.

For optional sounds see [instruments](instruments.md). For remote model access see [providers](model-providers.md) and [privacy](privacy.md).
