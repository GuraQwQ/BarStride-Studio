# First session

Start with [the build guide](building.md). No provider, payment or plugin is required for the local exercise. The default language is Simplified Chinese. Press Ctrl+, and choose English from the first dropdown. Language changes take effect immediately.

## Create Night Keys

From the checkout root run the [demo generator](../examples/demo-project/create.mjs) after building the CLI.

~~~powershell
node .\examples\demo-project\create.mjs
~~~

The JSON result contains a new `project` path, four clip IDs, the saved revision and a proposal version. Keep the folder open. Each run creates another folder. The eight bars use only internal sounds.

1. Start `.\studio.ps1 -Project 'D:\path\to\Night Keys.bar'` with the printed path. Close any CLI holding that project first.
2. Choose **Editor**. Select a clip in the arrangement. The lower pane shows notes and velocities. Use **Mixer** to inspect the four outputs.
3. Choose **Restore proposal**, then **Compare**. The Hook track has one proposed A5 near the end of bar eight.
4. Compare **Original** and **Proposal** at a comfortable level. **Raw diff** plays B minus A. **Boosted diff** can amplify small differences substantially.
5. Use **Apply** to accept or **Discard** to discard. Undo restores the prior version. Use Ctrl+K to find commands.
6. Export a stereo mix as WAV or FLAC. Choose stems to receive separate audio files with a manifest.

## Set up the editor

Open **Settings → Workspace** with **Ctrl+,** to choose a 4, 8 or 16 bar phrase. Click a clip or a section in the arrangement to focus that part of the piano roll. You can silence note edits while keeping the piano keys audible. Choose a mixer strip width, set the hover delay or change playback follow. Manual horizontal scrolling pauses follow until you resume it or restart playback.

In the editor, use the diagonal arrows in the Agent sidebar to open the full conversation. Hover or focus an icon for its description. The proposal mixer shows the settings you hear alongside the original gain. Stop the preview to edit the project mix. When exporting, check the selected source. Exporting a proposal creates a separate listening copy and leaves the proposal pending.

## Keep the session portable

A `.bar` file stores structured project data. The adjacent `.barstride-audio` directory holds managed media. The sibling `.agent.json` can contain private conversations and pending work. Move the files together for personal backups. For sharing, collect the project, check missing assets and explicitly choose whether to include the session. Back up old JSON projects before opening them because the loader may rename them to `.bar`.

For optional sounds see [instruments](instruments.md). For remote model access see [providers](model-providers.md) and [privacy](privacy.md).
