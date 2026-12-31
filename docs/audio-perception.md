# Audio assistance

To investigate a masked part, compare the lead and backing stems over exactly the same bars. The CLI can measure relative midrange energy from these files without rendering again. A unison, inversion or missing chord root can be intentional. Check the musical role in the full mix before proposing a change.

The choice of evidence and the permission to send audio are independent. Switching a session to Enhanced does not authorize a transfer. Check connection settings, selected window and delivery status.

A low peak may belong to a second instrument doubling the bass. Compare the original, a separated estimate and the solo candidate render at several attacks. Keep the MIDI label and observed spectral layers separate. A separated stem can contain leakage. A pitch conflict alone is insufficient evidence to shift a complete part.

| Session setting | Typical use |
| --- | --- |
| Auto | Use at least Light. Adapt to the subtask and available evidence. Recheck passages with conflicting results. |
| Off | Disable automatic evidence collection and the Agent’s dedicated listening tools. Authorized direct audio and local CLI queries remain available. |
| Light | Use local timing, levels and note evidence. Focus on the excerpt and disputed notes. Separate lead and harmony decisions. |
| Standard | Combine lead, bass, harmony and beat estimates. |
| Enhanced | Examine alternative pitches, voice assignment and timing in greater detail. |

To test a connection, save the model and grant audio permission, then choose **Check audio input**. The test uses up to two potentially billable requests with synthetic tones and a control without audio. No project audio is sent. A correct response verifies that trial only.

For a timbre judgment, audition the source. For a note ID or start time, inspect MIDI. For clipping, use measured peaks. A generated description alone does not prove the model received the clip.

## Check tuned vocals

With assistance active, an ordinary pitch or stretch proposal can trigger a short check on the candidate track. Local measurements include the largest sample step and its time, eight RMS levels and internal quiet intervals. These locate possible cuts or missing consonants. They cannot establish what words are audible.

With permission and audio input support, the Agent defaults to listening to the tuned track. If other tracks feed the mix during those bars, it checks the same passage with the backing as well. Turning off model listening keeps local waveform and level analysis active. Switching assistance to Off disables the automatic check. Compare the same bars in the full mix and listen for changes in consonants, breath and vowel transitions. A mono attachment cannot establish stereo width. Only delivered excerpts of the committed master are eligible for listening memory. Anonymous comparisons stay separate.

### Compare a tuning revision

For short phrases, the check includes the beginning and end of the clip when both fit. Audition copies aim for −23 LUFS, capped at 6 dB of boost and −1 dBTP. The measurement retains the original level. A missing loudness reading or a difference greater than 0.5 LU prevents an automatic recommendation based on preference.

The built-in Agent can make one local change to a draft when the task permits it. With local analysis alone, it can reduce gain for measured clipping or soften a large step at a clip edge. A change to a consonant or formant requires a delivered solo. Raising a masked vocal requires a delivered solo and mix. The Agent checks the same bars again. The first draft stays selected if the follow-up is missing, peak risk increases, or there is no evidence of improvement. Both drafts remain available for review. Choosing a draft does not commit it.

## Compare models

In Agent settings, save a connection with audio input enabled and at least two compatible models. The comparison runs the first four eligible models at most. The CLI also accepts an explicit `models` list of two to four distinct IDs in the `test_audio` request. Both rounds use a shared synthetic melody within the round, with the model order reversed for round two. A model can make up to four billable requests. Each trial checks a silent control request without an attachment before asking for the pitch order with the audio attached.

Inspect `comparison[].trials`, `correct`, `elapsed_ms`, `input`, `output`, `cache_read` and `cost_usd`. Totals with missing usage stay unknown. Only provider-reported charges count toward actual cost. A failed trial is not proof that audio was received. GPT-6.2 Sol has no audio input. Use local tools with this model. Per-connection audio settings cannot enable an audio input on Sol.

## Comparing two versions

Compare a common window and verify its alignment and stability. Raw difference keeps the original level of the subtraction. Enhanced difference adds a listening gain, so a very small change can become prominent. Check the measured RMS, peak and gain. A non-repeatable render can invalidate subtraction.

## Transcription

`analyze_transcription` returns hypotheses. Use `render_source` for the reference window and `verify_transcription` to examine a reconstruction. Check weak percussion, overlapping instruments, octaves and phrase boundaries by ear. A stem exported from a multitrack project is different from an estimated voice in a stereo mixture. Use a reference MIDI file when evaluating note accuracy.

## Vocal analysis

Use a single dry voice and supply the words. The source editor detects pitch at roughly 10 ms intervals, suggests energy-based boundaries and reports missing or uncertain pitches. A voiced span is an estimate. Check consonants, breaths and connected syllables against the recording. Pitch targets use absolute source frames and the pitch editor measures the processed output separately. Direct model listening still requires permission and compatible transport.
