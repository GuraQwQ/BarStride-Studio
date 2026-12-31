# Instruments and resource packs

Use the global media pool to register a local folder. Search and audition the first 12 seconds of a supported file, verify the tempo and key, then import the original. Removing a folder from the list leaves the source files untouched. Use the pad matrix to audition slices, then open the step grid for independent row lengths, velocity, probability, repeats, microtiming and swing. The grid can create a following pattern variation without changing the source clip.

Personal presets share verified samples by content across projects. Each destination project keeps its own portable copy. Repeated audio imports reuse an identical managed WAV in the same project after its bytes have been checked. In `list_personal_presets`, pass a MIDI clip as `phrase` and inspect `recommended_id`, missing pads and gaps before proposing an instrument. Drum coverage follows the mapped keys and velocity layers.

A blank project has no preselected ensemble. Use an acoustic, synth-pop, band, cinematic or lo-fi template in an empty arrangement. To choose a default for new MIDI tracks on this computer, expand the instrument browser or select an approved personal preset. An unset preference uses the basic synth. Templates and existing tracks keep their own sounds.

Select a sound as A, then select B and compare the same score. Choose matched loudness in candidate review. Switching an instrument may replace its parameters and automation. Check the proposed changes and confirm one version. The other version stays out of the project.

A team can share a description of its palette and optionally reserve distinct instruments for each orchestration assignment. Each member receives the earlier choices and the playable and comfortable ranges, attack, sustain and timbre tags of its approved built-ins. Use the separate orchestration proposal for approved personal sounds, Surge XT and scanned VST3 instruments. These proposals can append built-in effects to the existing chain.

## Per-note expression

Select up to 512 notes in the piano roll and open MPE from the note menu. Draw a freehand curve or a ramp. The longest note sets the visible time scale. Edited dimensions scale to each selected duration and other dimensions are preserved. CC and velocity lanes also offer curve brushes. Enter pitch in cents, pressure and slide at offsets from the note onset, plus release velocity. Points are discrete. Duplicate and paste preserve per-note expression. To remove a curve use the explicit clear command. A lower zone uses master channel 1 and up to 15 simultaneous member voices including sustained notes. Set the track to automatic channel selection before recording MPE. A pedal or expression take on the master channel can be recorded without playing any notes. The recorder expects a lower zone unless it receives an explicit zone configuration before the first note. MIDI file import accepts non-overlapping lower and upper zones configured at tick zero. Each becomes a separate instrument track. Export uses a separate port per MPE track. Check your destination's routing, bend range and support for pressure and CC74. Instrument response depends on the selected patch.

Projects saved in format 12 require a reader that understands the new history references and per-note expression. Keep a copy before saving if you need to use an older version.

For a collected project, inspect local instrument checks before opening a take for comparison. The package lists built-in instruments used by the project, history, team versions, staged candidates and goal checkpoints. Sample loading can succeed while the installed pack version remains unverified. Check the license before sharing any user samples or recordings.

Playback carries continuous expression across overlapping clips on the same track, including CC1, CC7, CC10, CC11, CC64, CC67, CC74 and pitch bend. A control at the destination overrides an earlier value. Each track has one MIDI channel. Per-note MPE requires separate verification.

On a MIDI clip, place the playhead and set the bend range in semitones and cents. The editor writes RPN 0. FourOSC applies the range per channel in its normal MIDI mode. MPE and third-party instruments use their own handling. Check both MIDI readback and the sound. Project recovery can recognize a renamed SFZ entry when the bundle has a single entry and restoring its original name yields the exact expected content digest.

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

## Mapping recorded samples

In the source build, use **Map samples by root** in the custom pad rack. Set a root manually for noisy or unpitched samples. For other pads the mapper checks the first two seconds of the trimmed source and corrects the tuning in cents. One edit assigns key ranges within each matching velocity layer and rotates pads with the same root. Undo restores the previous mapping. Manual sample settings specify the loop crossfade in source frames. Leave random pitch and level at zero for repeatable comparisons. Confirm a personal preset separately before reusing a sample bank in another project.

Use the [batch slicer](cli.md#audio-and-vocals) to map slices to specific keys, write the rhythm to MIDI or replace matching samples on one track. The source build saves format 14. Back up older projects before opening them.
