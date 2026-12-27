# Instruments and resource packs

For a saved preset, `list_personal_presets` accepts a MIDI `phrase`. Its report separates missing samples, unmapped pitch and velocity pairs, and notes outside the preferred range. Check the actual sound when a playable range is unknown. Use `match_timbre` to compare installed sounds on the same passage.

## Match a personal preset to a MIDI phrase

Pass a MIDI clip as `phrase` to `list_personal_presets`. Results prioritize note coverage, including repeated notes and sample-pad velocity layers. Check `unavailable_pads` and `pack_changed` before loading. Range coverage estimates playability. It cannot guarantee that the timbre suits the arrangement.

Open **Downloads** from the application menu. The core includes synth voices, a drum kit, upright piano, finger bass, classical guitar and acoustic drums. Optional downloads use the [pack catalog](../assets/instruments/packs.json).

| Pack ID | Includes |
| --- | --- |
| `surge` | Surge XT and factory and third-party presets |
| `guitar` | Clean and driven guitars, synth bass |
| `keys` | Grand piano, FM keys and electric piano |
| `drums` | Electronic kits, shakers and environmental sounds |
| `strings` | Violin and string ensembles |
| `orchestra` | Flute, horn, harp and marimba |

Check the displayed download estimate and temporary disk requirement first. A rate limit is shared across downloads. Restart installation to reuse verified files. Repair checks hashes. Installation data stays outside the version directory. The active workbench prevents removal of packs in use. Other projects may need them later.

The project can identify missing managed packs with `resourcePack` on a track. Use **Install missing** to restore them. Manually locate personal recordings and third-party plugins. Uninstallation preserves user presets, modified files and shared licenses.

## Personal sounds

Use the personal sound library to audition, search and favorite saved sounds. For a reusable sampler or Surge XT setup, review the proposed preset separately from the project edits. An external client can use `list_personal_presets`, `preview_personal_preset` and `propose_personal_preset`. The user decides whether to save it. A preset does not grant redistribution rights to its source samples.

## Try a sampled instrument

On an unfrozen custom drum track, assign an original WAV of at most 10 seconds and 16 MiB to MIDI 36–51. Set its playback range in source frames, with the end excluded. Configure root, key and velocity ranges, envelope, choke or loop. Overlapping ranges can layer voices. Use `slice_sample` to map equal or transient-based slices onto consecutive empty pads. The source WAV stays intact.

Inspect `list_instruments` and `list_surge_patches` to discover usable IDs on this machine. Never assume a preset exists solely because another system had it installed. Read the [asset and license notices](../packaging/windows/THIRD-PARTY-NOTICES.md).
