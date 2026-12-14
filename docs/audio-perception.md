# Audio assistance · 音频辅助感知

The choice of evidence and the permission to send audio are independent. Switching a session to Enhanced does not authorize a transfer. Check connection settings, selected window and delivery status.

| Session setting | Typical use |
| --- | --- |
| 自动 · Auto | Adapt to the subtask and available evidence. Recheck passages with conflicting results. |
| 轻度 · Light | Focus on the excerpt and disputed notes. Separate lead and harmony decisions. |
| 标准 · Standard | Combine lead, bass, harmony and beat estimates. |
| 增强 · Enhanced | Examine alternative pitches, voice assignment and timing in greater detail. |

For a timbre judgment, audition the source. For a note ID or start time, inspect MIDI. For clipping, use measured peaks. A generated description alone does not prove the model received the clip.

## Comparing two versions

Compare a common window and verify its alignment and stability. Raw difference keeps the original level of the subtraction. Enhanced difference adds a listening gain, so a very small change can become prominent. Check the measured RMS, peak and gain. A non-repeatable render can invalidate subtraction.

## Transcription

`analyze_transcription` returns hypotheses. Use `render_source` for the reference window and `verify_transcription` to examine a reconstruction. Check weak percussion, overlapping instruments, octaves and phrase boundaries by ear. A stem exported from a multitrack project is different from an estimated voice in a stereo mixture. Use a reference MIDI file when evaluating note accuracy.
