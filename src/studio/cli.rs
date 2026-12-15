use std::{
    io::{self, BufRead, Write},
    path::{Path, PathBuf},
    sync::mpsc::{self, RecvTimeoutError},
    time::Duration,
};

use barstride_studio::{
    project::{Result, ensure, write_file},
    studio::{
        transcription::{Query,Listen,Verify,Check},
        analysis::{CompareRequest, MixAnalysisRequest, compare_render},
        engine::Engine,
        session::{script,Action, BatchError, BatchRequest, OverviewQuery, PluginQuery, StudioSession},
        workbench::{ExcerptRequest, ExcerptSource},
    },
};
use serde::Deserialize;
use serde_json::{Value, json};

#[path = "cli_catalog.rs"]
mod catalog;

const VERSION: u32 = 2;
const HELP: &str = r#"BarStride Studio CLI
barstride --project <工程.bar> --candidate-only 仅开放查询、无路径测量、候选暂存与恢复。不给外部 Agent 完整命令权限。
个人音色：list_personal_presets（search、instrument、style、pitch、favorite、clip 与 start_s/end_s、offset、limit）
  propose_personal_preset（track、name、instrument、style、range、favorite、preset_id，取候选轨请传 expected_candidate）
  preview_personal_preset（preset_id）返回受管试听路径。review_personal_preset（preset_id、approve）仅用户确认后写入个人库。
  载入用 propose_batch 的 propose_track_instrument，instrument 填 personal: 开头的已确认 ID。

用法：barstride --project <工程.bar>
旧工程 .json 经校验后同目录改名为 .bar。capabilities 的 project_path 为实际工程路径。
输入和输出为 UTF-8 JSONL。回执包含 version、id、ok，以及 data 或 error。

发现：{"op":"capabilities"} 列出操作，command 指定 op、dispatch.<kind>、agent_control.<op> 或 propose_batch.<tool> 获取参数。
      snapshot、dispatch、import_midi、propose_batch 可加顶层 "reply":"compact" 省略完整快照。
      capabilities 返回 registry_id、context_id，可按 access 和 available_only 过滤。
      dispatch.regenerate_candidate 沿用原制作任务、连接与选区。目标变化时请重新选择并发起新的编辑任务。
      审查动作可传顶层 if_review（最近的 candidate_review_id 或 candidate.reviewId），旧标识返回 STALE_REVIEW。
      省略时绑定本连接上一次返回候选的快照或提案回执。transport 不更新审查标识。
      顶层 if_context 严格校验，if_reads 仅检查 inspect_resources(scopes) 返回的 read_set。
      propose_studio_pass(context_id,pass:{mode:"expression"|"mix"|"dynamics",energy?,tracks,first_bar,last_bar,take_b?,whole_track?,polish?,target_lufs?,rounds?,target_peak_dbtp?,render_budget?})
      mix 可迭代 1–4 轮，渲染预算为轨数加二到 13。optimization 记录每轮响度与真峰值、最佳版本、停止原因。
      dynamics 需 whole_track:true，支持 1–128 小节，可选逐小节 energy 数组（0–100）。低高能窗口测量不覆盖全曲。
      其他模式比较两版及可选组合。1–6 轨、1–8 小节且不超过 24 秒，take_b 为组合中选 B 的轨道，其余取 A。混音须 whole_track:true。
      inspect_arrangement(query:{source:"original"|"candidate",first_bar?,last_bar?}) 最多 128 小节。对照改动前后 findings 与 scores，听音和电平另测。
      dispatch.set_memory_enabled(enabled) 设置本工程是否自动使用记忆。dispatch.set_project_memory(memory,revision) 整体更新，保留调号与曲式。
      音乐脚本 transform 还支持 length_percent（10–200，100 原时值）及 legato_ticks（单音连接，0 连至下一起音，负值留空，正值重叠）。
      inspect_music_blocks(query:{clips,first_bar,last_bar,note_limit?}) 正式版音符块和 read_set。样本 0–32。
      dispatch.set_creative_rules(rules) 每轨可指定 preserve_melody、hold_mix、pitch:[最低,最高]、max_velocity、style。
      dispatch.automation_clip(edit) 支持 save/place/update/unlink/remove。place 用 start、low、high、linked。
      set_plugin_parameter 的 value 默认 0..1。指定档案 unit 时使用对应物理值。
      goal_start / goal_resume 还可设累计 time_budget_ms、cost_budget_usd。未获费用时有费用上限的任务暂停。
      search_audio(clips?,from_frame?,to_frame?,target_pitch?,target_seconds?,max_semitones?,nominal_pitch?,voiced?,feature?,offset?,limit?)
      检索工程素材的起音区间。音高为 MIDI 值，帧区间仅限单片段，最多 180 秒，返回绝对源帧和 sha256。
      propose_batch 的 propose_audio_plan 参数为 lanes，每组 title、可选 track 或 new_track 及 operations。
      place 从 clip 按源帧 [from_frame,to_frame) 放到 start，可用 cuts 或 slices 切片，interval、length 单位 tick。
      edit 编辑位置、时长、semitones、gain_db 与淡化，split 的 at 为递增 tick 数组，crossfade 用 left、right。
      对已建索引的片段，用 read 权限执行 {"op":"audio_select","query":{"clips":[2],"target_pitch":64}}。
      音乐脚本 audio 权限支持首个写步骤 {"op":"audio_plan","plan":{"lanes":[...]}}，同样先 dry_run。
      音乐脚本 v1：authorize_music_script(context_id,scope,actions) → run_music_script(token,mode,script)
      → poll_music_script(token) 至 running=false。mode 为 query、validate 或 dry_run。
      phrase 使用 generate 授权，events 每项 ticks 是格长，pitches 升序，[] 为休止。length 为发音时值。
      可选 inversion/approach_to/velocity。fill 等总长覆盖最后一轮，swing 按 tick。cc 要 cc 授权，区间 [start,end)。
      dry_run 预演后用 propose_music_script(token,preview_id) 暂存。cancel_music_script(token) 取消。
      重开时先读取 compact.recoverable_candidate，dispatch.restore_candidate 复查后恢复待审候选，也可恢复本次打开后放弃的候选。另可用 music_script_history 读取本会话最近 4 份脚本。dispatch.replay_music_script(change_set_id)
      以原范围和种子重新预演，snapshot 的 compact 回执中查看 script_replay。已有候选只核对。
      可用 dispatch.cancel_script_replay(change_set_id) 取消，或 dispatch.stage_script_replay(preview_id) 重新暂存。
      dispatch.set_group_limits 的 limits.batch 可选 12/16/20/24，limits.candidate 可选 64/76/88/100，默认 12/64。
      propose_batch.read_set 随候选复核。错误含 error_info.code 和 recovery。每行最多 4 MiB。
      inspect_candidate.review_windows 最多三窗，prepare_blind_review(audio_listening:true,window_index:0,level_mode:raw|loudness_matched) 仅导出本地匿名 A/B。playback 标记有效起止帧和文件相对秒数。submit_blind_review(review_id,judgment,status?)
      status 选 not_received、insufficient_evidence、indistinguishable 或 distinguishable，后两种才揭晓。自由文本未指定状态时按证据不足处理。cancel_blind_review 取消，15 分钟后过期。不会自动上传或采纳。
      插件 profile 提供类、版本、单位、枚举与映射。物理值或 choice 需 expected_profile 与 parameter_id。
      {"op":"dispatch","action":{"kind":"agent_control","operation":{"op":"set_perception_assist","thread_id":"t1","value":"auto"}}}
      value 可取 auto、light、standard、enhanced，下次任务生效，直接听音仍需启用 audioListening。
候选：propose_batch（expected_revision、expected_candidate，无候选传 null，groups 为 tool、args 和可选 depends_on）
      可选 scope:{track?,clip?,note_ids?,first_bar?,last_bar?} 限定编辑，追加继承授权，impact 返回实际影响范围。
      compare_render（scope:{basis:"project_bars",first_bar,last_bar,track?}，可选 expected_revision、expected_candidate、
      directory、outputs、loudness_match、render_budget，A/B 至少 2 次，差分复测默认 4 次）
差分：audition_difference.mode 和 compare_render.difference_mode 可选 enhanced（默认）或 raw（Float32 原电平）。
归集：collect_project 默认不含会话，include_session:true 可携带。检查 collection.complete 和 skipped。
素材：inspect_assets 返回素材清单，可用 offset、limit 分页，每页最多 128 项。dispatch 支持 refresh_assets 和 relink_asset（asset_id、path）。
设备：dispatch audio_devices（可选 probe）列出设备及实际延迟，configure_audio（config）应用通道、采样率和缓冲。
恢复：dispatch retry_projection、cancel_recording、cancel_humming、cancel_stretch、cancel_export。
导出：export_wav、export_flac、start_export、start_stems 可带 spec（format 为 wav/flac，FLAC 支持 16/24 位，sample_rate、bits、dither、start_tick、end_tick、
      tail_ms、include_master、stems），从 exportJob 读取进度、错误与 manifest。时间轴最长 48 小时。WAV 按双声道、含尾音、每文件预留 4 KiB 校验 RIFF 上限。
查询：snapshot、transport、history、inspect_song（page 可含 track、section、offset、limit、clip_offset、clip_limit）
      inspect_clip（clip、start、end，可选 offset、limit，最多 128 音符/页）
      inspect_plugin_parameters（track、instrument，可选 effect_id、parameter_id、name、offset、limit，最多 32 项/页）
      time_map（tick、bar、seconds、frame 四选一，bar 可带 beat 和 tick_in_beat，可选 sample_rate，默认 48000）
      inspect_routing（source 为 original 或 candidate，查询主链、Bus、发送与侧链）
      inspect_plugin_parameters 可附 source:"candidate" 查询待审音色参数。改预设会重设原乐器参数与自动化。
      list_surge_patches(query:{search?,offset?,limit?}) 查询已安装的 Surge XT，选 patches 中的 ID 传 preview_instrument.profile_id 或 propose_track_instrument.instrument。
      list_instruments（出厂音色、sourceBank、timbreTags、drumMap 及已扫描的 VST3 乐器）。选音先对比不同音源的主奏、鼓和低音，用 preview_instrument 试听。
分析：analyze_harmony（clip、start、end）、analyze_excerpt（clip、first_bar、last_bar、source，可选 measure_audio）
      analyze_section_harmony（section；读取段落 MIDI，提供逐小节和弦建议）
      find_motif（clip、start、end、section；源片段内的半开 tick 范围，在指定段落查找动机）
      analyze_transcription（clip、可选 start_s/end_s、follow_at_s 指定主线锚点、prompt 自动按任务取证、focus 选 full/notes/spectrum/rhythm/summary、
      role 选 lead/bass/accompaniment/drums、voice_id 选同一窗口内联合追踪的声部、step_s、below_confidence、offset、limit，默认 30 秒，显式复音分析可到 180 秒）
      check_audio_hypotheses（clip、可选 stem、start_s/end_s、claims:[{at_s,pitch,confidence,onset_s?,octave_base?,repeat_of?}] 或 chords:[{start_s,end_s,chord}]，可分项核对主线、和弦与转位）
      dispatch.separate_audio（clip）后台生成六条估计分轨、重建差值和静音总线。保持 CLI 运行，snapshot 的 separation.state 为 ready 后可切换，dispatch.cancel_separation 取消。
      render_source（clip、path、可选 start_s/end_s 和 role，最多 30 秒，原音和分离试听均保留声道数。boost_weak 自动补偿或 gain_db 指定增益）
      propose_batch 支持 propose_audio_transcription，按声部指定 role、expected_source 和 corrections，默认复音。按 voice_id 暂存时传同窗 expected_source。新轨可选已安装的内置 instrument，旋律与伴奏默认试奏原声钢琴。已有 track 保留音源。
      compare_transcription（clip 原音频、first_bar、last_bar、可选 track/source/measure_tracks/expected_candidate。逐段比较任意 MIDI，默认优先重扒疑点小节，recheck=false 可关闭。看 bars[].accent_gaps、impact_gaps 与 voices[].octave_layers，按 local_recheck 修订后传 retest 复测）
      match_timbre（clip、start_s/end_s、可选 stem、family、profiles、surge_search、optimize。family=piano 只试原声钢琴，或选 list_instruments 的 category。family 与 profiles/surge_search 互斥。核对 coverage，省略 clip 标定音色。实际 MIDI 试奏用 track、first_bar、last_bar 和 family、profiles 或 sample_key 替代秒数。optimize 支持内置宏、采样包络和 Surge XT，optimization.groups 需完整暂存并原样传入每组 tone_evidence，可选 source、expected_candidate。实际乐句有效交集 0.4–12 秒。render_budget 为 1–54，coverage.comparison 与 near_tie 提示对照不足及近似并列）
      扒谱先独听原音，先写旋律走向、节奏、乐器假设，再按起音、泛音、左右声道和重复句核验。默认 dsp 无需模型。先用单音色重放实际乐句，检查 voices[].unison_layers 后再叠层。
      render_source、analyze_transcription 和 propose_audio_transcription 可选 stem=drums/bass/other/vocals/guitar/piano（需 HTDemucs 6s）。
      后两项另可选 backend=basic_pitch（需 Basic Pitch，鼓组用默认 dsp）。乐器标签仅为假设。核对声部、音头、延音和逐轨响度后再扩展整曲。
      verify_transcription（group、可选 expected_candidate、reference_clip。无 MIDI 参考时仅计检测一致性）
      analyze_mix（first_bar、last_bar，可选 track、source、path、expected_projection、expected_candidate）
      浮点测量，写 path 时 output 可选 audition（默认 PCM16）或 measurement（Float32）。
      inspect_candidate（组摘要最多列 16 个编辑。tone_evidence 为原试奏依据，需同时核对 enabled、fresh 和 projectable。传 group、offset、limit 1–256 分页读取 edit_page.edits）
渲染：render_excerpt（clip、first_bar、last_bar、path、source 可选 original 或 candidate）
      preview_instrument（path；profile_id 或 vst3_path 二选一，独立渲染试奏 WAV）
导出：export_midi（path 为绝对 .mid 或 .midi 路径；标准 MIDI Format 1，可选 overwrite）
执行：dispatch（action），使用 action.kind 指定动作。
退出：quit（工程有未保存修改时必须指定 save_changes:true 保存或 false 放弃，省略则保留会话）

工程动作：
  add_track、set_track、delete_track、create_first_clip、add_clip、move_clip、move_clip_to_track
  add_bus、set_track_output（track；bus 为 Bus ID 或 null）
  add_audio_track、start_recording（track、start、可选 midi_device）、stop_recording
  computer_midi_note（track、pitch、velocity；0 释放，电脑键盘录制输入为 computer-keyboard）
  set_metronome（enabled、可选 count_in），snapshot.midiInputs 查询 MIDI 输入
  import_audio（path、start、可选 track）、import_midi（path、start）、clone_track、apply_template
  set_drum_pad（track、key 36–51、path 指向本地 WAV，null 清空）
  configure_sample（track、key、settings 完整替换，原始帧区间左闭右开、根音、ADSR、循环、反向、复音与互斥组）
  键区 chromatic=true 时 low_key/high_key 0–127，力度层 low_velocity/high_velocity 1–127。
  slice_sample（track、key、count 2–16、transient 默认 false 等分，true 按瞬态至多 count 片；从原键占用相邻空垫）
  set_audio_stretch（clip、beats、semitones）、clean_stretch_cache、start_stems（directory）
  start_humming、transcribe_humming、audition_humming、edit_humming_candidate
  import_wav（track、start、path；将 WAV 复制到工程素材目录）
  trim_audio_clip（clip、start、end；保留范围的全曲 tick）
  split_audio_clip（clip、at；拆分位置的全曲 tick）
  set_audio_clip_fades（clip、fade_in_ms、fade_out_ms；线性淡入与淡出）
  set_audio_clip_gain（clip、gain_db；-100 至 +24 dB）、set_audio_clip_loop（clip、end；绝对 tick）
  crossfade_audio_clips（left、right；同轨、按开始时间从前到后排列的音频片段 ID）
  set_track_send（track、bus、db；-60 至 +6 dB，null 移除；tap 可选 pre_fx、pre_fader 或 post_fader）
  set_sidechain（track、effect_id、sidechain 为 {source,port} 或 null；内置压缩器端口 1）
  set_param_automation（reference 指定 track 和 target，points 替换整条曲线，空数组清除）
    track=0 为主输出。target.kind 可用 volume、pan、mute、send（bus）、macro（id）、
    bypass（effect_id）、plugin（parameter，乐器省略 effect_id，效果使用稳定 effect_id）。
    points 每点含全曲 tick、0–1000000 的 value、可选 curve（linear、step、bezier）及 bend（-100 至 100）。
  set_mix_automation（track、target、points，混音目标同上）
  set_track_frozen（track、frozen；冻结或解冻一条 MIDI 或音频来源轨）
  duplicate_clip、resize_clip、delete_clip、insert_note、edit_note、delete_note、edit_notes
  set_midi_controls（clip、controller、points：{tick,value}；tick 小于片段长度，空数组清除该泳道）
    controller 可用 cc64、cc67、cc1、cc11、pitch_bend。CC 取 0–127，弯音取 0–16383，8192 居中。
  set_clip_agent_lock（clip、locked；保护该片段免于候选编辑，可撤销）
  set_section_chords（section、chords；JSON null 或留空可清除，支持撤销）
  set_timing、set_timing_points（points，绝对 tick）、set_timing_change（change：start_bar、bpm_tenths、time_sig_num、time_sig_den，null 清除）、set_context、set_autosave、save、undo、redo、play、stop、rewind、seek、set_loop
  restore_revision（revision；从 history 返回的撤销或重做列表恢复）
  preview_note、all_notes_off、reopen_device、mix、preview_mix、set_master、plugin、scan_plugins、plugin_ui
  scan_plugins（可选 path 扫描单文件，retry 重试失败项）返回 plugins、scanFailures，pluginInfo 列出端口、延迟、尾音与缺失状态。
  plugin（track、instrument、path、class_uid），add_effect（track、type 为 builtin 或 vst3，内置传 effect，VST3 传 path 和 class_uid）
  relink_plugin（track、slot、path、可选 class_uid，乐器 slot=0，效果 slot=实例 ID）
  VST3 参数的 index 和命令 parameter 使用原生数字 ID，writable 标明可写性。
  move_effect（track、effect_id、从 0 起的 index）、remove_effect（track、effect_id）
  set_builtin_effect（替换首个效果，effect 为 low_pass、compressor 或 null）
  set_track_instrument（track、builtin、可选 preset）。snapshot.instrumentProfiles 列出已安装音色。
  snapshot.project.tracks[].resourcePack 标识所需选装包，缺失时可在桌面资源下载中补齐。
  set_instrument_macro（track、macro、value；macro 为 brightness、body、dynamics、space，合成器另有 attack、release，value 为 0–100）。
  add_effect 的内置效果含 low_pass、high_pass、compressor、equaliser、reverb、delay、chorus、limiter。
  add_effect、move_effect、remove_effect、get_plugin_parameters 和 set_plugin_parameter 使用 track:0 管理主输出内置及 VST3 效果。
  scan_plugins 后从快照 plugins 的效果器条目 读取 path 和 class_uid，候选调用 propose_effect_chain 的 add_vst3。
  close_plugin_ui、save_plugin_state、get_plugin_parameters、set_plugin_parameter、set_automation
  get_plugin_parameters 可读参数 ID、宿主显示范围与自动化能力。模型可按 parameter_id 暂存，内置低通可使用 value_hz 或 points_hz。
  查询及编辑链中效果时传 instrument: false 和 effect_id
  export_wav、export_flac、start_export、cancel_export
  propose_transpose、propose_insert、propose_arrangement、propose_variants、toggle_candidate_group
  propose_melody_variation（clip、steps；可选 first_bar、last_bar、note_ids、replace）
  propose_rhythm_variation（clip；可选 first_bar、last_bar、note_ids、replace；把拍头短音移到反拍）
  propose_section_arrangement（section；省略 chords 时使用段落已保存的和弦；parts 可选，默认补齐和弦、贝斯、鼓组，提供长音、切分和琶音）
  propose_sections_arrangement（sections 含两个相邻段落 ID；各自沿用已保存和弦；parts 可选）
  propose_drum_fill（sections 含两个相邻段落 ID；在前一段最后一拍暂存独立鼓组填花）
  propose_bass_transition（sections 含两个相邻段落 ID；按已保存和弦暂存最后一拍的贝斯连接音）
  propose_voice_leading（sections 含两个相邻段落 ID；按实际和弦 MIDI 暂存后一段开头的转位）
  toggle_candidate_section（section、enabled；一次切换该段的全部改动组）
  redo_candidate_arrangement（group、style：sustained／syncopated／arpeggiated，可选 first_bar／last_bar；追加单声部重做组）
  import_user_sfz（track、path；将 SFZ 所在独立音色目录收入工程）
  clean_project_assets、collect_project（directory；素材归集写入新目录，created 返回文件数）
    自动新建的和弦、贝斯、鼓轨分别使用 piano、electric_bass、acoustic_drums。鼓组 MIDI 36/38/42 对应底鼓、军鼓、闭镲。
  select_variant、audition、audition_difference、cancel_difference、set_audition_solo、set_audition_range、toggle_audition_playback
  差分首次后台复测后播放，重复试听复用缓存。轮询 snapshot.differenceJob 或 capabilities.difference_job 的 running、error、hits。
  accept、discard、restore_candidate、send、cancel_agent、resume_agent
  send 可选 asyncQuestions、predictInput（默认均关闭）、language（zh-CN 或 en）。
  conversation.question 存在时用 agent_control 的 answer 传 id 和 answer。异步时可继续独立读取。
  conversation.prediction 仅是临时输入建议，须用户编辑或确认发送。
  review_candidate（独立模型复核，可选 focus、connection、model、thinking、listen、level_mode，默认 raw，音色可选 loudness_matched，已授权时默认盲听 A/B）
  agent_control（operation.op：set_perception_assist、compact、answer、plan_revise、plan_approve、plan_execute、
    goal_start、goal_pause、goal_resume、goal_redo_part、goal_steer、goal_review、goal_cancel、connection、auth_open、auth_reply、connection_cancel）
    goal_start 和 goal_resume 可传累计 render_budget；goal_steer 可传 guidance 或 protect_clip。
    goal_resume 可传 checkpoint 和 arrangement_style（sustained、syncopated 或 arpeggiated），从存档继续另一版编曲。
    goal_redo_part 传已完成的 checkpoint、section、part 和 arrangement_style，只重做该段落的声部。
    Plan / Goal 还支持已批准的整轨音色、推子电平与声像，以及段落内 MIDI 力度候选。
    goal_review 可指定已完成的 checkpoint。用 select_variant 切换已保存的分支。
    制作对话：thread_create（可选 title）、thread_select（id）、thread_rename（id、title）、
    thread_pin（id、pinned）、thread_delete（id）。snapshot.conversations 列出对话与当前 ID。

示例：
  {"id":1,"op":"snapshot"}
  {"id":2,"op":"dispatch","action":{"kind":"send","prompt":"介绍你的制作能力"}}
  {"id":3,"op":"render_excerpt","clip":2,"first_bar":1,"last_bar":2,"path":"excerpt.wav"}
  {"id":4,"op":"dispatch","action":{"kind":"propose_section_arrangement","section":6,"chords":"Dm7 G/B | Cmaj7","parts":["chords","bass"]}}
  {"id":5,"op":"dispatch","action":{"kind":"send","mode":"plan","prompt":"为主歌和副歌拟定伴奏和衔接计划"}}
  {"id":6,"op":"dispatch","action":{"kind":"agent_control","operation":{"op":"plan_approve","version":1}}}
  {"id":7,"op":"dispatch","action":{"kind":"agent_control","operation":{"op":"goal_start","version":1,"token_budget":50000}}}
  {"id":8,"op":"dispatch","action":{"kind":"agent_control","operation":{"op":"thread_create","title":"副歌编曲"}}}
  {"id":9,"op":"dispatch","action":{"kind":"set_midi_controls","clip":2,"controller":"cc64","points":[{"tick":0,"value":127},{"tick":1920,"value":0}]}}
  {"id":10,"op":"list_instruments"}
  {"id":11,"op":"preview_instrument","profile_id":"builtin:piano/upright_kw","path":"H:/scores/piano-preview.wav"}
  {"id":12,"op":"export_midi","path":"H:/scores/song.mid"}

模型使用 .barstride/agent.json 或 BARSTRIDE_AGENT_CONFIG 配置。
填写 model，以及内置 provider 或自定义 providerModule。可选 keyFile、keyEnv、thinking、node。
使用 openai-compatible 时填写 baseUrl。可用 input 补充模型支持的输入类型。
模型默认使用本地分析；可用 audioListening 显式开启模型听音。
send 可带 mode（ask、plan、edit；默认 edit）、connection、model、thinking。
制作时可请求 refine_mix_gain 对指定来源轨和小节作主输出真峰值精修。
Agent 可用 read_clip_notes_batch 同时读取 2–4 个范围，每个范围独立分页和返回证据。
Agent 用 propose_mix_automation 或 propose_plugin_parameter 暂存曲线，保留选定小节以外的点。
Agent 可用 list_instruments 查询音色，用 propose_track_instrument 与 propose_midi_cc 暂存音色或 MIDI 控制点。
send 可带 tool_catalog（fixed、on_demand）与 music_skills（布尔）。
轮询 snapshot 的 conversation 查看用量、任务追踪、上下文、计划、Goal 存档与模型设置。
涉及模型请求的操作为异步，退出前保持会话管道打开。
"#;

#[derive(schemars::JsonSchema, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Request {
    Capabilities {
        thread_id: Option<String>,
        command: Option<String>,
        access: Option<String>,
        #[serde(default)]
        available_only: bool,
    },
    CompareRender {
        #[serde(flatten)]
        request: CompareRequest,
    },
    ProposeBatch {
        #[serde(flatten)]
        request: BatchRequest,
    },
    Snapshot,
    Transport,
    History,
    InspectSong { page: Option<OverviewQuery> },
    InspectPluginParameters {
        #[serde(default)] source: ExcerptSource,
        #[serde(flatten)]
        query: PluginQuery,
    },
    TimeMap {
        #[serde(flatten)]
        input: barstride_studio::studio::time_map::TimeQuery,
    },
    InspectRouting { #[serde(default)] source: ExcerptSource },
    InspectCandidate { group: Option<u32>, #[serde(default)] offset: usize, limit: Option<usize> },
    AuthorizeMusicScript { context_id:String, scope:script::Scope, actions:Vec<script::Access>, #[serde(default)] assets:Vec<String> },
    RunMusicScript { token:String, mode:script::Mode, script:script::Program },
    PollMusicScript { token:String },
    CancelMusicScript { token:String },
    ProposeMusicScript { token:String, preview_id:String },
    MusicScriptHistory,
    PrepareBlindReview { audio_listening: bool, #[serde(default)] window_index: usize, #[serde(default)] level_mode: barstride_studio::studio::analysis::ReviewLevel },
    SubmitBlindReview { review_id:String, judgment:String, status:Option<barstride_studio::studio::JudgmentStatus> },
    CancelBlindReview,
    ProposeStudioPass { context_id:String, pass:barstride_studio::studio::production::Pass },
    InspectArrangement { query: barstride_studio::studio::arrangement_review::Query },
    InspectMusicBlocks { query: barstride_studio::studio::resource::MusicBlocks },
    InspectResources { scopes: Vec<barstride_studio::studio::resource::ReadScope> },
    CheckAudioHypotheses { #[serde(flatten)] query:Check },
    CompareTranscription { #[serde(flatten)] query: barstride_studio::studio::transcription::Compare },
    SearchAudio { #[serde(flatten)] query: barstride_studio::studio::audio_index::Query },
    MatchTimbre { #[serde(flatten)] query: barstride_studio::studio::tone::Query },
    VerifyTranscription { #[serde(flatten)] query:Verify },
    AnalyzeTranscription { #[serde(flatten)] query:Query },
    RenderSource { #[serde(flatten)] listen:Listen, path:PathBuf },
    InspectAssets { offset: Option<usize>, limit: Option<usize> },
    ListPersonalPresets {#[serde(flatten)] query:barstride_studio::studio::personal::Search},
    ProposePersonalPreset {#[serde(flatten)] proposal:barstride_studio::studio::personal::Proposal},
    ReviewPersonalPreset {preset_id:String,approve:bool},
    PreviewPersonalPreset {preset_id:String},
    ListInstruments,
    ListSurgePatches { #[serde(default)] query: barstride_studio::studio::surge::Query },
    PreviewInstrument {
        profile_id: Option<String>,
        vst3_path: Option<String>,
        path: PathBuf,
    },
    ImportMidi {
        path: PathBuf,
        #[serde(default)]
        start: u32,
    },
    ExportMidi {
        path: PathBuf,
        #[serde(default)]
        overwrite: bool,
    },
    InspectClip {
        clip: u32,
        offset: Option<usize>,
        limit: Option<usize>,
        #[serde(default)]
        start: u32,
        end: Option<u32>,
    },
    AnalyzeHarmony {
        clip: u32,
        #[serde(default)]
        start: u32,
        end: Option<u32>,
    },
    AnalyzeSectionHarmony {
        section: u32,
    },
    FindMotif {
        clip: u32,
        start: u32,
        end: u32,
        section: u32,
    },
    RenderExcerpt {
        clip: u32,
        path: PathBuf,
        #[serde(flatten)]
        request: ExcerptRequest,
    },
    AnalyzeExcerpt {
        clip: u32,
        #[serde(default)]
        measure_audio: bool,
        #[serde(flatten)]
        request: ExcerptRequest,
    },
    AnalyzeMix {
        #[serde(flatten)]
        request: MixAnalysisRequest,
        path: Option<PathBuf>,
        expected_projection: Option<String>,
        expected_candidate: Option<String>,
    },
    Dispatch {
        action: Action,
    },
    Quit { save_changes:Option<bool> },
}

fn dispatch(session: &mut StudioSession, mut input: Value, observed: Option<&str>) -> Result<(Value, bool)> {
    use barstride_studio::studio::tool_contract::fault;
    let review=input.as_object_mut().and_then(|obj|obj.remove("if_review"));
    let expected=review.as_ref().map(|v|v.as_str().ok_or("if_review 需要字符串")).transpose()?;
    if expected.is_some() && session.review_id()?.as_deref()!=expected {
        return Err(fault("STALE_REVIEW","inspect_candidate","候选已变化，请刷新并重新审查"));
    }
    if let Some(value) = input.as_object_mut().and_then(|obj| obj.remove("if_reads")) {
        let reads: Vec<barstride_studio::studio::resource::EvidenceRef> = serde_json::from_value(value)?;
        session.check_resources(&reads)?;
    }
    if let Some(guard) = input.as_object_mut().and_then(|obj| obj.remove("if_context")) {
        let id = guard.as_str().ok_or("if_context 需要 context_id 字符串")?;
        if id != session.context_id()? { return Err(fault("STALE_CONTEXT","snapshot","工程或会话上下文已变化，请重新读取快照")); }
    }
    let compact = match input.get("reply") {
        None => false,
        Some(value) if value == "full" => false,
        Some(value) if value == "compact" => true,
        _ => return Err("reply 请选择 full 或 compact".into()),
    };
    let mut target = json!({});
    if compact && let Some(action) = input.get("action") {
        for key in ["kind", "track", "clip", "note", "section", "group", "effect_id", "bus", "tick", "start", "end"] {
            if let Some(value) = action.get(key).filter(|v| v.is_u64() || key == "kind") {
                target[key] = value.clone();
            }
        }
        for field in ["note", "after", "before"] {
            if let Some(id) = action[field]["id"].as_u64().filter(|id| *id != 0) {
                target["note"] = json!(id);
                break;
            }
        }
        if action["kind"] == "agent_control" && action["operation"]["op"] == "set_perception_assist" {
            target["thread_id"] = action["operation"]["thread_id"].clone();
        }
    }
    if input["op"]=="run_music_script" {
        barstride_studio::studio::tool_contract::budget("script_bytes",0,input["script"].to_string().len(),script::SOURCE)?;
    }
    if let Some(obj)=input.as_object_mut(){obj.remove("id");obj.remove("reply");}
    let request: Request = serde_json::from_value(input)?;
    let quit = matches!(request, Request::Quit{..});
    let versioned = matches!(request, Request::InspectArrangement{..} | Request::InspectMusicBlocks{..} | Request::InspectResources{..} | Request::InspectPluginParameters{..}
        | Request::InspectClip{..} | Request::InspectSong{..} | Request::InspectCandidate{..} | Request::InspectRouting{..}
        | Request::AnalyzeMix{..} | Request::SearchAudio{..} | Request::ProposeBatch{..} | Request::InspectAssets{..}
        | Request::AnalyzeTranscription{..} | Request::MatchTimbre{..} | Request::CompareTranscription{..} | Request::Dispatch { action: Action::ProposeBatch{..} });
    let review_response=matches!(request, Request::InspectCandidate{..} | Request::Snapshot
        | Request::ProposeBatch{..} | Request::ProposeStudioPass{..} | Request::ProposeMusicScript{..}
        | Request::Dispatch{..});
    let mut data = execute(session, request, compact, target, expected.or(observed))?;
    if data.is_object() && review_response {
        data["candidate_review_id"]=json!(session.review_id()?);
    }
    if versioned && data.is_object() { data["context_id"] = json!(session.context_id()?); }
    Ok((data, quit))
}

fn execute(session: &mut StudioSession, request: Request, compact: bool, target: Value, review:Option<&str>) -> Result<Value> {
    match request {
        Request::Capabilities { thread_id, command, access, available_only } => {
            let mut report=catalog::describe(session.cli_context(thread_id.as_deref())?, command.as_deref())?;
            catalog::filter(&mut report, access.as_deref(), available_only)?;
            Ok(report)
        }
        Request::CheckAudioHypotheses{query}=>session.check_audio_hypotheses(query),
        Request::CompareTranscription{query}=>session.compare_transcription(query),
        Request::SearchAudio{query}=>session.search_audio(query),
        Request::MatchTimbre{query}=>session.match_timbre(query),
        Request::VerifyTranscription{query}=>session.verify_transcription(query),
        Request::AnalyzeTranscription{query}=>session.analyze_transcription(query),
        Request::RenderSource{listen,path}=>session.render_source(listen,&path),
        Request::CompareRender { request } => {
            let mut report = compare_render(session, request)?;
            report["context_id"] = json!(session.context_id()?);
            Ok(report)
        }
        Request::ProposeBatch { request } | Request::Dispatch { action: Action::ProposeBatch { request } } => {
            let mut data = session.propose_batch(request)?;
            if !compact {
                data["snapshot"] = session.snapshot();
            }
            Ok(data)
        }
        Request::Snapshot if compact => session.cli_context(None),
        Request::Snapshot => Ok(session.snapshot()),
        Request::Transport => Ok(serde_json::to_value(session.transport())?),
        Request::History => Ok(session.history()),
        Request::TimeMap { input } => session.time_map(input),
        Request::InspectSong { page: None } => Ok(session.inspect_song()),
        Request::InspectSong { page: Some(page) } => session.inspect_song_page(page),
        Request::InspectPluginParameters { query, source } => session.inspect_plugin_parameters(query, source),
        Request::InspectRouting { source } => session.inspect_routing(source),
        Request::InspectCandidate {group,offset,limit} => session.inspect_candidate(group,offset,limit),
        Request::AuthorizeMusicScript{context_id,scope,actions,assets}=>session.authorize_music_script(scope,actions,assets,&context_id),
        Request::RunMusicScript{token,mode,script}=>session.run_music_script(&token,mode,script),
        Request::PollMusicScript{token}=>session.poll_music_script(&token,compact),
        Request::CancelMusicScript{token}=>session.cancel_music_script(&token),
        Request::ProposeMusicScript{token,preview_id}=>session.propose_music_script(&token,&preview_id),
        Request::MusicScriptHistory=>Ok(session.music_script_history()),
        Request::PrepareBlindReview{audio_listening,window_index,level_mode} => session.prepare_blind_review(audio_listening,window_index,level_mode),
        Request::SubmitBlindReview{review_id,judgment,status} => session.submit_blind_review(&review_id,&judgment,status),
        Request::CancelBlindReview => { session.cancel_blind_review(); Ok(Value::Null) },
        Request::ProposeStudioPass {context_id,pass} => session.propose_studio_pass(&context_id, pass),
        Request::InspectArrangement { query } => session.inspect_arrangement(query),
        Request::InspectMusicBlocks { query } => session.inspect_music_blocks(query),
        Request::InspectResources { scopes } => session.inspect_resources(scopes),
        Request::InspectAssets { offset, limit } => Ok(session.inspect_assets(offset, limit)),
        Request::ListSurgePatches { query } => barstride_studio::studio::surge::list(query),
        Request::ListPersonalPresets{query}=>session.list_personal_presets(query),
        Request::ProposePersonalPreset{proposal}=>session.propose_personal_preset(proposal),
        Request::ReviewPersonalPreset{preset_id,approve}=>session.review_personal_preset(&preset_id,approve),
        Request::PreviewPersonalPreset{preset_id}=>Ok(json!({"path":session.preview_personal_preset(&preset_id)?})),
        Request::ListInstruments => session.list_instruments(),
        Request::PreviewInstrument {
            profile_id,
            vst3_path,
            path,
        } => {
            validate_preview_path(&path)?;
            let wave = session.preview_instrument(profile_id.as_deref(), vst3_path.as_deref())?;
            write_file(&path, |file| Ok(file.write_all(&wave)?))?;
            Ok(Value::Null)
        }
        Request::ImportMidi { path, start } => {
            let imported = session.import_midi(&path, start)?;
            if compact {
                let mut state = session.cli_context(None)?;
                state["imported"] = json!(imported);
                return Ok(state);
            }
            Ok(json!({ "imported": imported, "snapshot": session.snapshot() }))
        }
        Request::ExportMidi { path, overwrite } => {
            session.export_midi(&path, overwrite)?;
            Ok(Value::Null)
        }
        Request::InspectClip { clip, start, end, offset, limit } => {
            let mut context = session.inspect_clip(clip, start, end)?;
            let mut data = json!({"start":start, "end":end.unwrap_or(context.length)});
            if offset.is_some() || limit.is_some() {
                let total = context.notes.len();
                let first = offset.unwrap_or_default().min(total);
                let next = first.saturating_add(limit.unwrap_or(128).clamp(1, 128)).min(total);
                context.notes = context.notes[first..next].to_vec();
                data["total"] = json!(total);
                data["next_offset"] = json!((next < total).then_some(next));
            }
            data["clip"] = serde_json::to_value(context)?;
            Ok(data)
        }
        Request::AnalyzeHarmony { clip, start, end } => session.analyze_harmony(clip, start, end),
        Request::AnalyzeSectionHarmony { section } => session.analyze_section_harmony(section),
        Request::FindMotif {
            clip,
            start,
            end,
            section,
        } => session.find_motif(clip, start, end, section),
        Request::AnalyzeMix {
            request,
            path,
            expected_projection,
            expected_candidate,
        } => Ok(serde_json::to_value(session.analyze_mix(
            request,
            path.as_deref(),
            expected_projection.as_deref(),
            expected_candidate.as_deref(),
        )?)?),
        Request::Dispatch { action } => {
            let created = session.checked_dispatch(action,review)?;
            if compact {
                let mut state = session.compact_result(&target)?;
                if target["kind"]=="collect_project"{state["collection"]=json!(session.collection);}
                state["created"] = json!(created);
                state["target"] = target;
                return Ok(state);
            }
            Ok(json!({ "created": created, "snapshot": session.snapshot() }))
        }
        Request::RenderExcerpt {
            clip,
            path,
            request,
        } => Ok(serde_json::to_value(
            session.render_excerpt(clip, request, &path)?,
        )?),
        Request::AnalyzeExcerpt {
            clip,
            request,
            measure_audio,
        } => Ok(serde_json::to_value(session.analyze_excerpt(
            clip,
            request,
            measure_audio,
        )?)?),
        Request::Quit{save_changes} => {
            ensure(session.request_close(||save_changes)?, "工程有未保存的修改，请指定 save_changes 或取消退出")?;
            Ok(Value::Null)
        },
    }
}

fn validate_preview_path(path: &Path) -> Result<()> {
    ensure(
        path.is_absolute()
            && path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("wav"))
            && !path.as_os_str().as_encoded_bytes().contains(&0),
        "请输入有效的 WAV 输出路径",
    )
}

// 受限管道只开放明确列出的查询和候选命令。新增命令默认不开放。
fn permitted(name:&str)->bool {
    matches!(name,"capabilities"|"snapshot"|"transport"|"history"|"inspect_song"|"inspect_clip"|"inspect_resources"|"inspect_music_blocks"|"inspect_plugin_parameters"|"inspect_routing"|"inspect_candidate"|"inspect_assets"|"inspect_arrangement"|"time_map"|"analyze_harmony"|"analyze_section_harmony"|"find_motif"|"list_instruments"|"list_surge_patches"|"list_personal_presets"|"preview_personal_preset"|"match_timbre"|"search_audio"|"analyze_transcription"|"check_audio_hypotheses"|"verify_transcription"|"compare_transcription"|"analyze_excerpt"|"analyze_mix"|"propose_batch"|"propose_studio_pass"|"propose_personal_preset"|"dispatch.propose_batch"|"dispatch.restore_candidate"|"quit")
}
fn authorize(input:&Value)->Result<()> {
    let op=input["op"].as_str().unwrap_or_default();
    let key=if op=="dispatch"{format!("dispatch.{}",input["action"]["kind"].as_str().unwrap_or_default())}else{op.to_owned()};
    if !permitted(&key) || (op=="quit" && !input["save_changes"].is_null()) || input.get("path").is_some_and(|p|!p.is_null()) ||
        (op=="capabilities" && input["command"].as_str().is_some_and(|name|!permitted(name)&& !name.starts_with("propose_batch."))) {
        return Err(barstride_studio::studio::tool_contract::fault("CANDIDATE_ONLY","capabilities","受限 CLI 仅允许查询和暂存，确认或直接编辑请由用户操作"));
    }
    Ok(())
}

fn serve(mut session: StudioSession,restricted:bool) -> Result<()> {
    let (tx, lines) = mpsc::sync_channel(8);
    std::thread::spawn(move || {
        use barstride_studio::studio::tool_contract::MAX_LINE;
        let mut source = io::stdin().lock();
        loop {
            let line = (|| -> io::Result<_> {
                let mut bytes = Vec::new();
                let mut length = 0usize;
                loop {
                    let block = source.fill_buf()?;
                    if block.is_empty() { return Ok((length != 0).then_some((bytes,length))); }
                    let newline = block.iter().position(|b| *b == b'\n');
                    let end = newline.unwrap_or(block.len());
                    length = length.saturating_add(end);
                    if length <= MAX_LINE { bytes.extend_from_slice(&block[..end]); }
                    source.consume(end + usize::from(newline.is_some()));
                    if newline.is_some() { return Ok(Some((bytes,length))); }
                }
            })();
            match line {
                Ok(None) => break,
                Ok(Some(data)) => if tx.send(Ok(data)).is_err() { break; },
                Err(error) => { let _ = tx.send(Err(error)); break; }
            }
        }
    });
    let mut output = io::stdout().lock();
    let mut observed:Option<String>=None;
    loop {
        // 播放与候选始终在持有工程会话的线程推进。
        session.advance_headless();
        let line = match lines.recv_timeout(Duration::from_millis(16)) {
            Ok(line) => line?,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                return session.end_input();
            }
        };
        let mut id = Value::Null;
        let mut quit = false;
        let result = (|| -> Result<Value> {
            use barstride_studio::studio::tool_contract::{budget,MAX_LINE};
            budget("jsonl_bytes",0,line.1,MAX_LINE)?;
            let mut value: Value = serde_json::from_slice(&line.0)?;
            if let Some(request_id) = value.get_mut("id") {
                id = request_id.take();
            }
            if restricted {authorize(&value)?;}
            let capabilities=value["op"]=="capabilities";
            let (mut data, should_quit) = dispatch(&mut session, value, observed.as_deref())?;
            if let Some(id)=data.get("candidate_review_id") && !capabilities {
                observed=id.as_str().map(str::to_owned);
            }
            if capabilities {
                data["candidate_only"]=json!(restricted);
                if restricted {
                    for field in ["commands","unavailable"] {
                        if let Some(obj)=data[field].as_object_mut(){obj.retain(|name,_|permitted(name));}
                    }
                }
            }
            quit = should_quit;
            Ok(data)
        })();
        let reply = match result {
            Ok(data) => json!({ "version": VERSION, "id": id, "ok": true, "data": data }),
            Err(error) => {
                let mut reply = json!({ "version": VERSION, "id": id, "ok": false, "error": error.to_string() });
                let mut info = barstride_studio::studio::tool_contract::error_info(error.as_ref());
                if let Some(issue) = error.downcast_ref::<BatchError>() {
                    info = issue.info.clone();
                    info["group"] = json!(issue.group);
                    info["operation"] = json!(issue.operation);
                    info["tool"] = json!(issue.tool);
                    info["reason"] = json!(issue.reason);
                    info["retry"] = json!("propose_batch");
                }
                reply["error_info"] = info;
                reply
            }
        };
        serde_json::to_writer(&mut output, &reply)?;
        writeln!(output)?;
        output.flush()?;
        if quit {
            return Ok(());
        }
    }
}

fn run() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let Some(arg) = args.next() else {
        print!("{HELP}");
        return Ok(());
    };
    if arg == "--help" || arg == "-h" {
        print!("{HELP}");
        return Ok(());
    }
    if arg == "--barstride-difference" {
        return barstride_studio::studio::workbench::run_difference_worker();
    }
    if arg == "--barstride-vst3-probe" {
        let path = args
            .next()
            .map(PathBuf::from)
            .ok_or("请指定 VST3 插件路径")?;
        ensure(args.next().is_none(), "只接受一个 VST3 插件路径")?;
        let plugins = Engine::probe_vst3(&path)?;
        println!("{}", serde_json::to_string(&plugins)?);
        return Ok(());
    }
    ensure(
        arg == "--project",
        "用法：barstride --project <文件> 或 barstride --help",
    )?;
    let path = args.next().map(PathBuf::from).ok_or("请指定工程文件")?;
    let restricted=match args.next(){None=>false,Some(flag) if flag=="--candidate-only"=>true,_=>return Err("只接受一个工程文件和可选 --candidate-only".into())};
    ensure(args.next().is_none(), "只接受一个工程文件")?;
    ensure(!restricted || (path.is_file() && path.extension().is_some_and(|x|x.eq_ignore_ascii_case("bar"))),"受限模式请指定现有 .bar 工程")?;
    serve(StudioSession::open(path)?,restricted)
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
