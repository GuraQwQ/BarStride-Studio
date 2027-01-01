use std::{
    io::{self, Read, Write},
    path::PathBuf,
    sync::mpsc::{self, RecvTimeoutError},
    time::Duration,
};

use barstride_studio::{
    project::{Result, ensure},
    studio::{engine::Engine, protocol, session::StudioSession},
};

const HELP: &str = r#"BarStride Studio CLI
barstride --project <工程.bar> [--attach] [--candidate-only] [--safe-plugins]
安全启动跳过 VST3，独占打开。快照 skippedPlugins。restore_plugin（track、slot、isolate?）显式恢复单槽，默认宿主加载。isolate:true 在子进程运行受支持的单声道或双声道输出乐器（slot:0）及效果器，重复调用可重启；skip_isolated_plugin（track、slot）解除隔离并保留跳过。
桌面已打开同一工程时自动连接，--attach 要求桌面在线。在线或 --candidate-only 使用内置 Agent 的制作权限，quit 只断开在线连接。
先用 snapshot(reply:compact) 取得 context_id，再调用 agent_tool(context_id,name,args,scope?)。后续使用最新回执，scope 仅在本轮开始指定。
混音报告 windows 的 lead_margin_db、masked_percent、onset_collisions 是校准前的同窗分轨估计，dynamic_range_lu 是校准后各窗主输出响度差。
整轨授权后可用 propose_mix_calibration（tracks 为 1–8 条来源轨 ID、first_bar、last_bar，可选 check_windows 为最多两个 {first_bar,last_bar}）实测并暂存推子。
每窗含预卷最多 30 秒。多窗按主奏活跃时的中频估算限制伴奏推子。windows 返回各窗主输出实测和 masking 估算，max_true_peak_dbtp 为最高真峰值，renders 为实际渲染次数。propose_track_and_clip 新建轨道可设 db。
仅获准写伴奏音量自动化时可传 restore_backing:true。选主奏与和声、铺底或贝斯，提供 2–3 个不重叠窗口。最多渲染 14 次，tracks[].automation_points 返回新增点数。
示例 {"op":"agent_tool","context_id":"填写当前值","name":"inspect_song_overview","args":{}}
plan_listening {first_bar?,last_bar?,bars?,source?,track?} 按段落、速度与时长返回 windows 和 next_bar。每页至多四窗。
listen_excerpt 的 mix:true 使用全曲小节，source 选 original 或 candidate，可传来源轨 track 独听，附件不含预卷。
混音回执包含 WAV 的 sha256、projection_id、candidate_version 和 audio.waveform。不得用波形代替听感。
内置制作 Agent 暂存移调或伸缩后默认通过 tuning_check 复听候选短窗。has_accompaniment 为真时追加同窗总混 mix。
听音需启用 audioListening、支持音频输入且本轮额度足够，未开启或不可用时回退本地静态分析。关闭辅助则不自动复核。
候选窗口 clip_start_s、clip_end_s、waveform.peak_s 以窗口起点为 0 秒。短句优先涵盖字头和字尾。
普通制作会话据同窗证据可局部返工一次，保留首稿和修订稿。trace[].perception.tuning_review 记录两版测量、复听偏好和推荐原因。可选 vote.lyrics 记录同窗听写的字符数、错误数和错误率。
模型听音关闭时只可依据独轨削波或边界跃变实测返工。用户确认后才采纳。
只有内置制作 Agent 能用 propose_listening_memory {evidence_id,text} 将本轮已送达的正式混音听辨建议放进候选。关闭记忆后不会提出新记忆。
listen_excerpt 指定 mix:true、clip 或 audio_clip 之一，须已开启听音并显式传 audio_input:true。仅生成本地临时文件，不自动上传。
个人音色：list_personal_presets（search、instrument、style、pitch、favorite、phrase、clip 与 start_s/end_s、offset、limit）
  可传 phrase（MIDI 片段 ID）按实际音符覆盖率排序，检查个人库采样缺件与资源包版本。
  poll_activity 轻量轮询任务、协作、隔离播放和导出，不返回编辑凭证。
  propose_personal_preset（track、name、instrument、style、range、favorite、preset_id，取候选轨请传 expected_candidate）
  preview_personal_preset（preset_id）返回受管试听路径。review_personal_preset（preset_id、approve）仅用户确认后写入个人库。
  载入用 propose_batch 的 propose_track_instrument，instrument 填 personal: 开头的已确认 ID。

用法：barstride --project <工程.bar>
旧工程 .json 经校验后同目录改名为 .bar。capabilities 的 project_path 为实际工程路径。
输入和输出为 UTF-8 JSONL。回执包含 version、id、ok，以及 data 或 error。

发现：{"op":"capabilities"} 列出操作，command 指定 op、dispatch.<kind>、agent_control.<op> 或 propose_batch.<tool> 获取参数。
      完整候选快照的 previewTracks 和 previewMaster 分别给出勾选后的轨道与主输出，无法预览时主输出为 null。
      snapshot、dispatch、import_midi、propose_batch 可加顶层 "reply":"compact" 省略完整快照。
      capabilities 返回 registry_id、context_id，可按 access 和 available_only 过滤。
      dispatch.regenerate_candidate 沿用原制作任务、连接与选区。目标变化时请重新选择并发起新的编辑任务。
      审查动作可传顶层 if_review（最近的 candidate_review_id 或 candidate.reviewId），旧标识返回 STALE_REVIEW。
      send 的 replace:true 和 regenerate_candidate 在任务完成时复查原候选，审查标识变化后保留当前候选。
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
      search_audio(clips?,from_frame?,to_frame?,target_pitch?,target_seconds?,max_semitones?,nominal_pitch?,label?,phrase?,curve_offset?,voiced?,feature?,contour?,offset?,limit?)
      检索工程素材的起音区间。音高为 MIDI 值，帧区间仅限单片段，最多 180 秒，返回绝对源帧和 sha256。
      工程概览给出 tuning.curve_count，读取单片段已写入的调音曲线传 curve_offset，从 0 起每页 256 点，见 curve_page。
      label 按字词检索。phrase 列表按字传 label、start、length，可选 pitch 和绝对 from_frame，单声部限 64 字。
      检查返回的 phrase.syllables，边界有疑问时修正。phrase.operations 非空时交给 propose_audio_plan 新轨。
      contour:true 限单片段 30 秒，返回 [源帧,MIDI小数音高或null,置信度]。按目标音高选材时同时取 semitones 和 tuning.cents。
      propose_batch 的 propose_audio_plan 参数为 lanes，每组 title、可选 track 或 new_track 及 operations。
      comp 以 segments:[{clip,start,end}] 在独立分组暂存 2–63 个连续原音选段，重叠自动淡化。curve 为已有音频轨设置 target 与 points。
      dynamic_eq 提供中心频率、Q、阈值、最大衰减、启动、释放、瞬态和宽度。旁路自动化用 0 或 1000000。
      place 可指定字词或音素 label。从 clip 按源帧 [from_frame,to_frame) 放到 start，可用 cuts 或 slices 切片，interval、length 单位 tick。
      place 可传 steps:[{slice,at,length?,reverse?,semitones?,gain_db?}] 自由重排。倒放前需清空 warp 或渲染回轨。slice 从0起，at 为递增相对 tick，不与 repeat 或 interval 混用。
      dispatch.arrange(edit:{op:"remix",plan:{lanes:[...]}}) 用一组 place 手动重排，Agent 使用 propose_audio_plan。
      place 与 edit 可传 tuning（同 set_audio_stretch）。edit 编辑位置、时长、semitones、gain_db 与淡化，split 的 at 为递增 tick 数组，crossfade 用 left、right。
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
      dispatch.set_group_limits 的 limits.batch 可选 24/32/40/48，limits.candidate 可选 128/152/176/200，默认 24/128。
      每轮最多 24 次工程工具调用，listen_excerpt 授权试听最多 4 段，独立候选盲审最多 3 对。候选累计载荷 32768 项，字节和费用上限独立校验。
      propose_batch.read_set 随候选复核。错误含 error_info.code 和 recovery。每行最多 4 MiB。
      inspect_candidate 的新增音符可用 preview_clip_id、preview_note_id 定位当次投影，切换方案或改动后请重读。
      inspect_candidate.review_windows 最多三窗，prepare_blind_review(audio_listening:true,window_index:0,level_mode:raw|loudness_matched) 仅导出本地匿名 A/B。playback 标记有效起止帧和文件相对秒数。submit_blind_review(review_id,judgment,status?)
      status 选 not_received、insufficient_evidence、indistinguishable 或 distinguishable，后两种才揭晓。自由文本未指定状态时按证据不足处理。cancel_blind_review 取消，15 分钟后过期。不会自动上传或采纳。
      插件 profile 提供类、版本、单位、枚举与映射。物理值或 choice 需 expected_profile 与 parameter_id。
      {"op":"dispatch","action":{"kind":"agent_control","operation":{"op":"set_perception_assist","thread_id":"t1","value":"auto"}}}
      value 可取 auto、off、light、standard、enhanced。off 停用自动取证与专属分析工具；听音仍需 audioListening。
      用 agent_control.connection 的 request={"op":"test_audio","id":"连接ID"} 校验已授权连接，单模型最多两次请求，仅用合成音。传 models 数组可同题正反序对比 2–4 个已配置音频模型，每个最多四次请求。comparison 记录音序、耗时、Token 和实际费用，缺项为 null。
      propose_batch 追加时可用 keep_first:true 保留单一首稿，inspect_candidate.variants 列出可用方案，select_variant 从 0 起切换。
候选：propose_batch（expected_revision、expected_candidate，无候选传 null，groups 为 tool、args 和可选 depends_on）
      可选 scope:{track?,clip?,note_ids?,first_bar?,last_bar?} 限定编辑，追加继承授权，impact 返回实际影响范围。
      compare_render（scope:{basis:"project_bars",first_bar,last_bar,track?}，可选 expected_revision、expected_candidate、
      directory、outputs、loudness_match、render_budget，A/B 至少 2 次，差分复测默认 4 次）
差分：compare_render 对照另一候选可传 baseline_variant，须同时指定 expected_candidate、expected_review（当前 candidate_review_id）。
      audition_difference.mode 和 compare_render.difference_mode 可选 enhanced（默认）或 raw（Float32 原电平）。
归集：collect_project 默认不含会话，include_session:true 可携带。检查 collection.complete 和 skipped。
      preflight_export（spec、stems?）检查当前工程的素材、外部插件授权、音色和历史缺件，不加载新插件。读取 preflight.ready 与 issues。
      verify_package（directory）校验归集或分轨目录。归集包复读工程、历史及可选会话，返回 reopen。restore_folder（directory）先按原名再按同层 WAV 的长度和内容摘要找回，返回 matched_by_content。preview:true 只列 planned、unresolved 与多入口备选，恢复时重新校验。verify_package 分列本机音色版本、插件授权和素材分发核对。
      归集工程默认隔离外部插件，逐槽 restore_plugin 或 relink_plugin。probe_playback（start?）默认虚拟诊断，audible:true 使用独立进程和当前设备试听。seek_probe（tick）在原进程定位，poll_activity.probe.seek_ack 回报序号。cancel_probe 停止。
      连续 MIDI 编辑可合并自动保存，autosaving 表示正在处理，saved_revision 仅报告实际落盘修订。播放中播放图按批次同步。
      start_save 后台保存当前修订，poll_activity 查看 saving、saved_revision、save_error、edit_timings（微秒），cancel_save 取消未发布的写入。save 仍同步等待。
      连续虚拟隔离可在 authorize 之外传 additional:[{track,slot,path,revision}]，合计最多 4 槽，逐槽查看 probe.isolations 的 dry_ratio、fade_frames 及硬切与实测重入跳变 raw_return_step_ppm、return_step_ppm。多槽部分加载失败时保留该槽的干声与 load_error。
      adjust_probe_slot（authorize、probe_id 取本轮 probe.probe_id、generation 取 restart_ack、parameter 为参数 ID、value 为 0–1000000 整数）仅临时调整虚拟副本，查看 parameter_sequence、parameter_ack、parameter_rejected、wet_returns、longest_dry。
      restart_probe_slot（authorize、probe_id、generation）使用同一授权仅重建故障效果进程，保留虚拟走带和干声延迟。用 isolation.restart_ack 核对重启代次。检查 isolation.max_process_us、pacing_misses 和 max_lag_us。
      probe_playback 指定 isolate:true、authorize:{track,slot,path,revision} 使用单乐器或效果槽隔离，仅限虚拟图。支持至多 64 个已授权参数的自动化，不支持侧链、旁通自动化、编辑器和在线静态调参。查看 probe.isolation 的 automation_lanes、automation_writes 和 midi_lost。slot_latency 和 total_latency 分别为插件和含桥接申报帧数，note_to_wet_frames 是首个起音到首次湿声的观察帧差。
      probe_playback 可传 bridge:true 接管走带、定位、回到开头与停止。audible:false 为虚拟回调，bypass:{track,slot,path,revision} 仅在副本旁通一个 VST3 效果，不能与 authorize 同用。
      安全模式可用 authorize:{track,slot,path,revision} 仅为本次诊断或试听授权一个已跳过的槽。
      analyze_long（clip、redo? 相对起止帧对、piano? 使用本地钢琴模型）、cancel_long 从 longAnalysis 查看进度与风险。
      page_long_risks（clip、source_id、offset）按 previous_offset、next_offset 翻页，每页最多 64 条，index 是原检测序号。
      arrange 的 edit 支持 load_template（name、template?）及 import_articulations（track、entries）。
素材：inspect_assets 返回素材清单，可用 offset、limit 分页，每页最多 128 项。dispatch 支持 refresh_assets 和 relink_asset（asset_id、path）。
设备：dispatch audio_devices（可选 probe）列出设备及实际延迟，configure_audio（config）应用通道、采样率和缓冲。
恢复：dispatch retry_capture、measure_loopback（clips、tick、threshold?）、retry_projection、cancel_recording、cancel_humming、cancel_stretch、cancel_export。
      recordingPending 为真时用 stop_recording 逐条重试，未落盘的目标轨会按原 ID 和类型重建。
      插件关窗写盘失败后用 save 重试，退出前检查 project.dirty。
试听：start_candidate_preview（path、revision、review_id、spec?、stems?）stems:true 时 path 为新目录，附分轨和待审清单。异步生成未采纳候选试听文件，读取 exportJob，禁止覆盖。
交付：deliver_goal（directory、spec、revision、review_id）仅限用户明确确认最终存档，采纳后启动总混与分轨。失败可用 start_stems 重试。仅同工程、同修订、同导出规格沿用交付回执。
导出：export_wav、export_flac、start_export、start_stems 可带 spec（format 为 wav/flac，FLAC 支持 16/24 位，sample_rate、bits、dither、start_tick、end_tick、
      tail_ms、include_master、stems），从 exportJob 读取进度、错误与 manifest。时间轴最长 48 小时。WAV 按双声道、含尾音、每文件预留 4 KiB 校验 RIFF 上限。
      冻结与导出检查实际插件和素材。tail_ms 为正数或 auto 时从原轨重算冻结轨尾音，需要原始素材、音色和插件。
查询：snapshot、transport、history、inspect_song（page 可含 track、section、offset、limit、clip_offset、clip_limit）
      inspect_clip（clip、start、end，可选 source:original|candidate、offset、limit，最多 128 音符/页）
      inspect_plugin_parameters（track、instrument，可选 effect_id、parameter_id、name、offset、limit，最多 32 项/页）
      time_map（tick、bar、seconds、frame、video_frame、video_time_us 六选一，变帧率填相对首帧显示时间（微秒），固定帧率传 fps 1–240 和可选 video_start_tick，bar 可带 beat 和 tick_in_beat，可选 sample_rate，默认 48000）
    list_personal_presets 指定 phrase 时，recommended_id 只推荐本页音域匹配、映射完整、采样校验通过且资源版本相符的音色。search_audio 传 phrase 时可在顶层设 fit_notes:true 按谱拟合字长。
    browse_media {bank?,directory?,query?,offset?,limit?,media_id?,tick?,source_bpm?,source_key?}。仅本机，bank 与 directory 互斥。最多 20 万项，analysis.source_key_origin 指明 input、filename 或 unknown。import_audio 可传 library:{bank,media_id} 复核素材。
    match_media_timing {tick,source_bpm,source_key?} 返回 tempo_ratio、semitones。plan_render_queue {windows:[[首小节,末小节]],tracks?,spec?} 只规划交付，不写文件。
    dispatch.start_render_queue {revision,review_id?,entries:[{path,spec,stems}]} 指定 1–32 项绝对新路径。给 review_id 导出待审试听。分轨可用 spec.stem_tracks 选择轨道，启动前检查各项 WAV 容量，切换复刻独听会停止后续项。清单含 transcription_solo 与 mix_tracks。查看 export.queue，cancel_export 取消当前队列并保留已写入文件。
    pause_render_queue 保留队列。重开或中断后在紧凑快照读取 render_queue_recovery，用 resume_render_queue {id,review_id?} 显式复核并继续。候选须恢复原版本并用当前 review_id。discard_render_queue {id} 仅放弃队列记录。
    search_audio 可传 guide_clip、guide_offset，phrase 项可用 phoneme、vowel_frame、note_count（引导连音 1–16 个）或 melisma:[[相对tick,MIDI]]。
    phrase 字项还可传 consonant_ms、slide_cents、slide_ms、vibrato_cents、vibrato_hz、protect_breath。place.warp 以源绝对帧与相对 tick 配对。
    preview_repair {clip,revision,start_frame,end_frame,spec?,expected_source?} 取片段内原声帧和频谱，至多 10 秒。试修传原声 source 作为 expected_source。
    dispatch.repair_audio {clip,revision,expected_source,spec} 新建素材。spec 含 mode、start_frame、end_frame、low_hz、high_hz、strength（大于 0 至 1）。
    mode 选 declick、dehum50、dehum60、denoise、declip、spectral。帧从零起，含首不含末。
    video_timeline 读取本地工程镜头表。写入传 timeline:{cuts:[{file,fingerprint,from_frame,to_frame}],anchor?}，file 只用文件名，anchor 为音频片段 ID。
    video_index {video} 提取 first_pts_us、container_start_us 及相对首帧 timestamps_us。inspect_video_audio {audio,duration_us,video_start_tick?} 用成片时长预查 source_status、mix_revision 和 padding_seconds。
    mux_video {video,audio,path,video_start_tick?,fingerprint?,cuts?,audio_check?} 可附上完整预查回执，传入索引的 fingerprint 复查视频，用全曲 WAV 和视频封装新 MP4，设置 BARSTRIDE_VIDEO_TOOLS 指向本地 FFmpeg 目录。cuts 为 1–64 个 {from_frame,to_frame,video?,fingerprint?} 半开帧段，附加视频须有指纹，按序重排。
      inspect_routing（source 为 original 或 candidate，查询主链、Bus、发送与侧链）
      inspect_plugin_parameters 可附 source:"candidate" 查询待审音色参数。改预设会重设原乐器参数与自动化。
      list_surge_patches(query:{search?,offset?,limit?}) 查询已安装的 Surge XT，选 patches 中的 ID 传 preview_instrument.profile_id 或 propose_track_instrument.instrument。
      list_instruments（出厂音色、sourceBank、timbreTags、drumMap 及已扫描的 VST3 乐器）。选音先对比不同音源的主奏、鼓和低音，用 preview_instrument 试听。
分析：analyze_harmony（clip、start、end）、analyze_excerpt（clip、first_bar、last_bar、source，可选 measure_audio）
      analyze_section_harmony（section；读取段落 MIDI，提供逐小节和弦建议）。两项和声查询均以 MIDI 处理链生效后的音符为准。
      find_motif（clip、start、end、section；源片段内的半开 tick 范围，在指定段落查找动机）
      analyze_transcription（clip、可选 start_s/end_s、follow_at_s 指定主线锚点、prompt 自动按任务取证、focus 选 full/notes/guide/spectrum/rhythm/summary、
      guide 限原声 16 秒，每页 1–128，可选 crosscheck 数组（mix 或分轨名，最多 3 个），各来源独立分页，按 columns 解释 events。
      role 选 lead/bass/accompaniment/drums、voice_id 选同一窗口内联合追踪的声部、step_s、below_confidence、offset、limit，默认 30 秒，显式复音分析可到 180 秒）
      check_audio_hypotheses（clip、可选 stem、start_s/end_s、claims:[{at_s,pitch,confidence,onset_s?,octave_base?,repeat_of?}] 或 chords:[{start_s,end_s,chord}]，可分项核对主线、和弦与转位）
      dispatch.separate_audio（clip）后台生成六条估计分轨、重建差值和静音总线。保持 CLI 运行，snapshot 的 separation.state 为 ready 后可切换，dispatch.cancel_separation 取消。
      measure_render（path 为 48 kHz 双声道成品绝对路径，整曲可选 reference_clip 对照原声包络，compare_path 比较另一份成品，target_lufs / target_peak_dbtp 指定交付目标），仅独立非受限 CLI。流式核对全长响度、真峰值、采样峰值、满刻度与超量程样本数，不再渲染。另可传 lead_path，以 path 为伴奏分轨，在主奏活跃处测 stem_balance.other_minus_lead_db，须同起点、等长且不超过 30 秒。
      render_source（clip、path、可选 start_s/end_s 和 role，最多 30 秒，原音和分离试听均保留声道数。boost_weak 自动补偿或 gain_db 指定增益）
      analyze_transcription 的 focus=structure 复用整曲分块，complete=false 时续算，offset 按乐段分页。返回 segments 的 region_frames、project_ticks、index_range、tempo、key、repeat_of、roles。crosscheck=["auto"] 和 limit=1 按需复查一段。
      propose_batch 的 propose_reconstruction 需要 clip、整曲 expected_source 和 parts，region_frames 可选。每声部指定唯一 role（lead、accompaniment、bass、drums），可选 instrument 和 performance（velocity_percent、gate_percent、pedal、bend、dynamics）。返回 review_groups。制作计划可用 reconstruction 步骤。
      inspect_song 及 inspect_routing 的输出边提供 automated_targets。dispatch.revert_candidate_region（clip、start、end、if_review）按正式工程 tick 半开区间恢复普通 MIDI 首稿起音。
      dispatch.revert_transcription_region（group、start、end）在修订稿按工程 tick 半开区间还原首稿起音，传 if_review 校验版本。纯复刻独听时 start_candidate_preview 仅输出新轨。
      guide 的 crosscheck[].against_mix 含一一配对计数、未配对起音与同时八度层，均需复听。
      钢琴长曲新轨的 performance.pedal=true 会将冲突的踏板分到独立 MIDI 轨，按 review_groups 核对各轨的 group、track、clip、pedal_points，批量回执另含 created_ids。顶层 track、clip 指向首轨，transcribed_notes 为总音数。
      propose_batch 支持 propose_audio_transcription，新轨可选 performance（gate_percent、velocity_percent、pedal、bend、dynamics），按声部指定 role、expected_source 和 corrections，dsp_long 和 piano_long 可传 region_frames 相对起止帧，修订秒数仍相对整个片段。默认复音。按 voice_id 暂存时传同窗 expected_source。新轨可选已安装的内置 instrument，旋律与伴奏默认试奏原声钢琴。已有 track 保留音源。
      compare_transcription（clip 原音频、first_bar、last_bar、可选 track/source/measure_tracks/expected_candidate/render_budget。预算 1–10 次，参考同窗命中可只渲染 1 次，查看 reference_reused。逐段比较任意 MIDI，默认优先重扒疑点小节，recheck=false 可关闭。看 bars[].accent_gaps、impact_gaps 与 voices[].octave_layers，按 local_recheck 修订后传 retest 复测）
      match_timbre（clip、start_s/end_s、可选 stem、family、profiles、surge_search、optimize。family=piano 只试原声钢琴，或选 list_instruments 的 category。family 与 profiles/surge_search 互斥。核对 coverage，省略 clip 标定音色。实际 MIDI 试奏用 track、first_bar、last_bar 和 family、profiles 或 sample_key 替代秒数。optimize 支持内置宏、采样包络和 Surge XT，optimization.groups 需完整暂存并原样传入每组 tone_evidence，可选 source、expected_candidate。实际乐句有效交集 0.4–12 秒。render_budget 为 1–54，coverage.comparison 与 near_tie 提示对照不足及近似并列）
      扒谱先独听原音，先写旋律走向、节奏、乐器假设，再按起音、泛音、左右声道和重复句核验。默认 dsp 无需模型。先用单音色重放实际乐句，检查 voices[].unison_layers 后再叠层。
      backend=dsp_long 或 piano_long 时选 focus=notes，完整原片段最多 1800 秒。通用分析每次新算至多 6 块，钢琴分析默认使用本地 Piano CRNN。BARSTRIDE_TRANSKUN_PYTHON 指向已安装 Transkun 2.0.1 的 Python 绝对路径时用独立松键模型，algorithm=transkun-2.0.1，decoded_event 表示选中事件。每次至多 2 块。重复到 complete=true，再用 source.source_id 作 expected_source 提案。钢琴 source_id 包含分析版本，重新分析后按新序号纠错，不复用旧索引。
      render_source、analyze_transcription 和 propose_audio_transcription 可选 stem=drums/bass/other/vocals/guitar/piano（需 HTDemucs 6s）。
      后两项另可选 backend=basic_pitch（需 Basic Pitch，鼓组用默认 dsp）。乐器标签仅为假设。核对声部、音头、延音和逐轨响度后再扩展整曲。
      verify_transcription（group、可选 expected_candidate、reference_clip。无 MIDI 参考时仅计检测一致性）
      analyze_mix（first_bar、last_bar，可选 track、source、path、expected_projection、expected_candidate）
      桌面连接在后台测量，等待期间可手调，STALE_CONTEXT 时刷新后重测。独立非受限模式可写 path，output 可选 audition（默认 PCM16）或 measurement（Float32）。
      inspect_candidate（details 列出完整操作明细，音符编辑摘要最多列 16 项。tone_evidence 为原试奏依据，需同时核对 enabled、fresh 和 projectable。传 group、offset、limit 1–256 分页读取 edit_page.edits）
渲染：render_excerpt（clip、first_bar、last_bar、path、source 可选 original 或 candidate）
      preview_instrument（path；profile_id 或 vst3_path 二选一，独立渲染试奏 WAV）
导出：export_midi（path 为绝对 .mid 或 .midi 路径；标准 MIDI Format 1，可选 overwrite）
执行：dispatch（action），使用 action.kind 指定动作。
退出：quit（工程有未保存修改时必须指定 save_changes:true 保存或 false 放弃，省略则保留会话）

工程动作：
  add_track、set_track、delete_track、create_first_clip、add_clip、move_clip、move_clip_to_track
  add_bus、set_track_output（track；bus 为 Bus ID 或 null）
  add_audio_track、start_recording（track、start、可选 midi_device 和 mpe，逐音录弹需使用自动通道）、stop_recording
  computer_midi_note（track、pitch、velocity；0 释放，电脑键盘录制输入为 computer-keyboard）
  set_metronome（enabled、可选 count_in），snapshot.midiInputs 查询 MIDI 输入
  import_audio（path、start、可选 track）、import_midi（path、start）、clone_track、apply_template
  set_drum_pad（track、key 36–51、path 指向本地 WAV，null 清空）
  dispatch.arrange 的 map_samples 传 track，按根音重排采样。Agent 用 propose_track_instrument 的 auto_map:true。
  configure_sample（track、key、settings 完整替换，原始帧区间左闭右开、根音、ADSR、循环、反向、复音与互斥组）
      相同跨键和力度层用 round_robin 1–16 轮替，0 关闭。仅循环支持 loop_crossfade_frames，须小于区间一半。
      random_cents 0–100、random_centidb 0–600。Agent 用 propose_track_instrument.sample 局部修改已有键。
  键区 chromatic=true 时 low_key/high_key 0–127，力度层 low_velocity/high_velocity 1–127。
  propose_batch 的 propose_step_grid 传 title、clip、grid:{step,swing,seed,rows:[{pitch,cycle,cells:[{at,velocity,probability,repeat,shift,gate}]}]}。
  step 60–3840 tick，每行 cycle 为 1–64，at 从零起，概率和门长用百分数，repeat 为 1–8。read_clip_notes 返回 step_grid。区间切分保留原始步号与手改。propose_track_instrument 可给 slice:{key,count,transient?,boundaries?}。
  propose_midi_transform 可传 ids，新增 arpeggio、strum、chop、retrigger、grace、flam、groove、reverse、crescendo。切音 2–32 份，chop 沿原时间分割表情，retrigger 每段重放表情。每次最多 2048 项实际改动。groove 提供偏移数组。
  dispatch.set_midi_chain {clip,revision,chain} 设置最多 8 步播放与导出处理，空数组清除。快照 midiChain 不改变源音符。
  每步可选 bypass，kind 为 chord（intervals）、arpeggio（step、gate、order=up|down|up_down）、groove（step、offsets、strength）或 transpose（semitones）。
  dispatch.link_faders {tracks,enabled} 联动或解除音量推子。快照 project.faderLinks 列出联动组。
  dispatch.arrange 的 edit.op=range，传 tracks、start、end、mode（split、erase、insert、ripple_delete、duplicate）。全曲 tick 含开始不含结束。Agent 使用 propose_range_edit 的 edit，不传 op。
  dispatch.mixer_edit 的 edit.kind=rack（tracks、serial、parallel 数组，分支含 effects、name、db、tap）、parallel（tracks、effects、name、db、tap）、trim（tracks、db）、map_cc（clip、cc、track、target、min、max）。Agent 使用 propose_mixer_edit 直接传 edit 内容。
  slice_samples（track、slices、可选 midi_start）。每项含 key、count，可选 transient、boundaries、keys 目标键数组。候选 propose_track_instrument 也可传 slices。
  set_drum_pad 传 track、key、path、replace_source:true 同步替换该轨同源样本并换算切点。
  slice_sample（track、key、count 2–16、transient 默认 false 等分，true 按瞬态至多 count 片；从原键占用相邻空垫）
    可传 boundaries 完整绝对帧边界且 transient=false，midi_start 同步生成原节奏 MIDI。preview_slice（track、key、from、to）试听源帧。
  set_audio_warp（clip、markers 为 [源绝对帧,片段内 tick] 对的数组，[] 清空）。在单周期设置最多 128 点，可随后循环、拆分和裁剪。音频计划 edit.warp 同义。
  bounce_track（track、spec）推子后 WAV 选区与尾音到静音新轨，跳过主链及发送。轮询 exportJob.bounce_clip 或 error，可 cancel_export。
  set_audio_stretch（clip、beats、semitones、可选 tuning）、clean_stretch_cache、start_stems（directory）
  tuning 整组替换，省略保留。cents 为 ±99 音分，preserve_formants 保持共振峰，formant_cents 为 ±2400，reverse 倒放。
  curve 为至多 4096 个 [绝对源帧,附加音分] 严格递增点，线性插值，总移调限 ±24 半音。
  retry_plugin_startup 允许下次重开再尝试全部插件，本次会话仍逐槽授权。
  arrange（edit.op=folder / fold / reorder / rename / shift / marker / remove_marker / bars），快照 project.layout
  arrange 支持 crossfade_selection(clips) 每轨选两个重叠片段，map_articulation(clips,at,name) 按全局 tick 插入各轨已保存的同名演奏法。
  arrange 还支持 region_gain(clip,start,end,gain_db,linked_clips? 同步切分的其他音频片段 ID)、tag_media(clip,tags)、place_media(clip,track,start)
  save_template(track,name)、load_template(name)、delete_template(name)、midi_channel(track,channel 1..16 或 null)
  bend_range(clip,tick,semitones,cents?) 在片段内 tick 写入 RPN 0 与空选择，半音 0–127，音分 0–99。实际音源响应需试听。
  loop_selection(clips,end) 同步延长选中录音的循环至工程 tick，要求每轨一段并对齐。
  warp_selection(clips,markers,crossfade_with?) 多轨同步对拍，使用相同的绝对源帧和相对 tick 锚点，要求录音已对齐。
  finish_expression(clip,tick) 在片段内松开正在按下的 CC64/66/67 并复位弯音。
  articulation(clip,tick 片段内位置,name,bank:[MSB,LSB,Program])，三值均 0..127
  write_automation（track、target.kind=volume|pan|send|plugin、mode=touch|latch、value 为 dB 或声像整数、release?）
  send 填 bus，plugin 填 parameter 和可选 effect_id，插件 value 为 0..1000000
  agent_control.operation.op=project_quota(tasks?,tokens?,reset?)，工程对话共用，在任务启动前检查。留空为不限，reset 清零已用计数
  write_automations（updates）同 tick 写入 1–64 个不同目标，沿用 write_automation 参数，整体一次撤销。
  finish_automation（可选 track、target 限定，cancel? 取消），非循环正式播放时写入；calibrate_input（config、residual_frames，偏晚为正）
  每个输入可设 playback:[{track,output,db,pan}]，按已启用输出通道对送出推子前伴奏，output 从 2 起取偶数，db 单位 0.1 dB。
  set_track_inputs（inputs 全量替换，每轨 track、channel 从 0 起按已启用通道计、stereo、armed、monitor=off|auto|in，空数组断开）
  最多 64 路输入和单路或 32 对输出。各轨可共享输入。cue_output 为启用输出对起始索引 2、4 等，cue_db 为 −960 到 60 的 0.1 dB 整数，cue_pan 为 −100 到 100。另用 cues:[{output,db,pan}] 指定附加独立返听对，同一输入只录一份原声。
  record_armed（start、end?、looping?，循环需 end 且至少两秒），stop_recording 同组提交
  comp_takes（segments 为 2–128 个 {clip,start,end}，绝对 tick，交叠淡化。linked? 多麦联动，track? 重选原合成组时必传 stamp）
  switch_take（group、output、index、stamp、clip，原合成组内替换一段，可成对传绝对 tick start、end 替换局部。fork:true 从原录音另建合成轨，保留当前手改）
  preview_take（clip、start、end，试听原声）
  start_humming、transcribe_humming、audition_humming（group?）、edit_humming_candidate、revert_transcription_region
  inspect_transcription_note（group、note、listen?，使用预览音符 ID，候选快照 noteReview 返回源帧、频谱峰和前两秒单音估计）
  import_wav（track、start、path；将 WAV 复制到工程素材目录）
  trim_audio_clip（clip、start、end；保留范围的全曲 tick）
  split_audio_clip（clip、at；拆分位置的全曲 tick）
  set_audio_clip_fades（clip、fade_in_ms、fade_out_ms；线性淡入与淡出）
  set_audio_clip_gain（clip、gain_db；-100 至 +24 dB）、set_audio_clip_loop（clip、end；绝对 tick）
  crossfade_audio_clips（left、right；同轨、按开始时间从前到后排列的音频片段 ID）
  set_track_send（track、bus、db；-60 至 +6 dB，null 移除；tap 可选 pre_fx、pre_fader 或 post_fader）
  set_sidechain（track、effect_id、sidechain 为 {source,port} 或 null；内置压缩器端口 1）
  arrange 的 edit.op=bars 用 first_bar、last_bar 和 action=insert/delete/copy/move/replace；后三者用编辑前的 before_bar 指定目标。全轨一次撤销。
  set_param_automation（reference 指定 track 和 target，points 替换整条曲线，空数组清除）
    track=0 为主输出。target.kind 可用 volume、pan、mute、send（bus）、macro（id）、
    bypass（effect_id）、plugin（parameter，乐器省略 effect_id，效果使用稳定 effect_id）。
    points 每点含全曲 tick、0–1000000 的 value、可选 curve（linear、step、bezier）及 bend（-100 至 100）。
  set_mix_automation（track、target、points，混音目标同上）
  set_track_frozen（track、frozen；冻结或解冻一条 MIDI 或音频来源轨）
  duplicate_clip、resize_clip、delete_clip、insert_note、edit_note、delete_note、edit_notes
  edit_candidate_notes（clip、group、operations，只调整候选并保留依赖，需最新 if_review）
  set_midi_controls（clip、controller、points：{tick,value}；tick 小于片段长度，空数组清除该泳道）
    controller 可用 cc0–cc119、program、pitch_bend。CC 和 Program 取 0–127，弯音取 0–16383，8192 居中。
  remap_cc（clip、from、to，目标 CC 须为空），perform_notes（clip、ids、style）
    style.kind 可用 legato、staccato、swing（ticks 为 1–240）、keyswitch（pitch 为 0–127）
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
  add_effect 的内置效果含 low_pass、high_pass、compressor、equaliser、reverb、delay、chorus、limiter、dynamic_eq、multiband_compressor、de_esser、transient_shaper、convolution、stereo_imager、phase_align、mastering。
  add_effect、move_effect、remove_effect、get_plugin_parameters 和 set_plugin_parameter 使用 track:0 管理主输出内置及 VST3 效果。
  scan_plugins 后从快照 plugins 的效果器条目 读取 path 和 class_uid，候选调用 propose_effect_chain 的 add_vst3。
  close_plugin_ui、save_plugin_state、get_plugin_parameters、set_plugin_parameter、set_automation
  get_plugin_parameters 可读参数 ID、宿主显示范围与自动化能力。模型可按 parameter_id 暂存，内置低通可使用 value_hz 或 points_hz。
  查询及编辑链中效果时传 instrument: false 和 effect_id
  export_wav、export_flac、start_export、cancel_export
  propose_orchestration（style、两组 directions，各含 title、parts 的 track、role、instrument 和可选 effects）暂存同谱配器。
  agent_tool.propose_performance（clip、pedal、breath、bend）设计演奏表情。match_timbre 可传 references 追加不同风格参考。
  add_instrument_track（profile）从内置或个人预设建轨。apply_template 支持 acoustic、synth_pop、lo_fi、band、cinematic。
  set_note_expressions（clip、edits）最多 512 个不同 note 和必填 expression，一次撤销。双区 MIDI 导入按区分轨。
  set_note_expression（clip、note、expression）写入逐音 MPE，含 lift 和 points[tick,bend_cents,pressure,slide]，null 清除。
  propose_transpose、propose_insert、propose_arrangement、propose_variants、toggle_candidate_group
  propose_melody_variation（clip、steps；可选 first_bar、last_bar、note_ids、replace）
  propose_rhythm_variation（clip；可选 first_bar、last_bar、note_ids、replace；把拍头短音移到反拍）
  propose_batch 的 propose_section_arrangement 需传 arrangement_style（sustained / syncopated / arpeggiated），单版按声部分组。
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
    全工程或限定小节计划可提交 audio_plan 里程碑，参数同 propose_audio_plan。冲突查看 resume_milestone。
    team_start {plan:{revision,prompt,first_bar,last_bar,parts:[{clip,role,choices?,controller?,points?,notes?,first_bar?,last_bar?,replace?,depends_on?,instruction?}],selection,review_selection?,review_audio?,auto_rework?,batch_size?,render_budget?,token_budget,cost_budget_usd?}} 支持 1–128 小节、最多 16 轨、256 项，超过 64 项后自动合并相邻同授权写谱（组上限仍生效）。
    默认鼓组按 4 小节、和弦按 8 小节、其他至多 16 小节自动切分；导入和替换按密度选择安全边界，每项至多 128 音。自动分段时最多两个任务并行。显式分段时每个写谱任务最多 16 小节，同轨同类写入不重叠。depends_on 为前序任务的零基序号，replace:true 允许改编范围内已有 MIDI。
    role 为 melody/chords/bass/drums（空白范围，notes 可传相对窗口的 [start,length,pitch,velocity] 列表）或 mix（整轨静态增益，allow_pan:true 可授权声像移动至多 25）。
    plan.auto_rework:true 授权首轮复核后至多一次局部返工，默认关闭。review.revise=true 时仅取 targets[0] 和 bars:[首,末]，限任务内 1–4 小节，连带同窗依赖写谱。复用原预算，保留首稿，不自动采纳。
    team.rework.status 为 running、revised、kept 或 skipped。meter.phrasing 提供留白、三音窗、声部交织与底鼓对位线索。
    plan.review_audio:true 在模型支持且连接已授权时附复核窗口。meter.windows 每窗记录 measured_ticks、excerpts、uncovered_ticks，最多 3 段各 8 秒。meter.audio_delivered 和 delivered_windows 记录实际附带情况。
    expression 仅编辑 controller，points?:[{tick,value}] 使用任务内相对位置。batch_size 每批制作调用数，render_budget 累计抽测次数，review_selection 只读复核模型，续跑与重算均可设置三项。
    team_stage 另传 balance:{tracks,windows:[[首小节,末小节]],lead?,restore_backing?,max_boost_db?,render_budget} 可授权复核后校准。默认提升上限 3 dB，保留原复核版，仍须确认。用 poll_activity 查看进度。
    propose_mix_calibration 同样可传 lead、max_boost_db。lead 仅标出本轮主奏，其他未指定角色的所选轨按和声计算。
    melody 可设 vocals:[{source,track,labels,note_offset?,boundaries?}]，按旋律顺序把已导入的连续人声对齐到空白音频轨；长段明确指定起止小节。boundaries 填写源文件绝对帧，只含中间切点，间隔至少 40 ms。最多 16 条 MIDI 轨及 16 条人声目标轨。
    team_resume 的 append 可传 reprise:{task,transpose?,velocity_delta?}，复制已完成任务的音符快照到新范围，局部返工不改源稿。
    复核后 team_resume 可单独传 append:[任务] 续作，使用全局任务序号。instrument 从 choices 的 1–8 个内置音色中选择，mix 须排在该轨最后。配器和混音自动跟随同轨任务。attempts.usage 为输入、输出、缓存读、缓存写，缺失时为 null。
    team_restore 回到共同起点后可用 team_resume 的 title 命名新版本，versions[].changed 标出结果有差异的任务序号。
    team_pin {id,version,pinned} 最多固定五个历史版本。team_merge {id,version,task,window?,title?,additional?:[{version,task,window?}],preview?} 最多合并 64 项。写谱须传任务相对 tick [lo,hi) 且同任务选区不交叠，保留当前跨界音。表情、配器和混音按整项取用。
    preview:true 不派发，读取 team.merge_preview 的 conflicts、refresh、windows、requests 和剩余预算。去掉冲突项后重新预演。执行时重查并整批合入待审版，pass_usage 分轮记录请求、失败、token、费用及渲染。
    team_lock {id,track,locked} 保护复核后的待审声部。team_resume 的 redo 可附 window:[lo,hi]，单位为相对该任务开头的 tick，仅替换完全落在区间内的音符，不含终点。
    conversation.team 给出至多三窗抽测、复核目标及用量。team_resume {id,append?,redo?,guidance?,selection?,token_budget?,cost_budget_usd?} 重做指定成员及依赖它的后续成员。
    team_resume 默认沿用原连接。clear_cost_budget:true 显式解除费用上限，保留未知费用。team_restore {id,version?} 按 versions[].id 恢复，缺省为最近版本。累计用量不回退，billing 按职责、连接和模型分列失败、缺失回执、缓存、token、累计耗时与费用。
    team_rebase {id,revision,refresh:[],preserve?:[],manual_priority?:[],preview?} 可用 preview:true 查看 team.rebase_preview.changed 及含后继的 refresh。 使用 preserve 指定需保留手工插音的非替换写谱任务。预演查看 note_conflicts，manual_priority 仅填同时列入 preserve 且可保留的任务，移除重叠候选音后再预演。refresh 须列出所有直接失效的序号。续作和重算都可传 selection 和预算，切换时须同时指定连接与模型。team_goal {id} 保存分批里程碑，goal_review 打开最终审查。
    parts[].notes_per_bar 为每小节 1–128 音预估。motif:{task,direction} 可引用此前写谱任务，按零起算序号，在 team_resume {id,redo} 里传 motif 改换或 detach_motif:true 解除。
    team_cancel {id,pause:true} 暂停并保留已完成项，team_resume {id} 明确继续。team_cancel {id} 放弃，team_stage {id} 仅送入待审候选。
    goal_start 和 goal_resume 可传 one_step:true 完成下一里程碑后暂停，goal_resume 可用 selection:{connection,model,thinking?} 明确换连接和模型。attempts[].peak_window 为最高实测总混窗 [起点,终点,dBTP]。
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
send 可带 tool_catalog（默认 on_demand，Goal 默认 fixed）与 music_skills（布尔）。
轮询 snapshot 的 conversation 查看用量、任务追踪、上下文、计划、Goal 存档与模型设置。
涉及模型请求的操作为异步，退出前保持会话管道打开。
"#;

fn serve(mut session: StudioSession,restricted:bool) -> Result<()> {
    let (tx, lines) = mpsc::sync_channel(8);
    std::thread::spawn(move || {
        let mut source = io::stdin().lock();
        loop {
            let line = protocol::read_request(&mut source);
            match line {
                Ok(None) => break,
                Ok(Some(data)) => if tx.send(Ok(data)).is_err() { break; },
                Err(error) => { let _ = tx.send(Err(error)); break; }
            }
        }
    });
    // 客户端可能在编辑已生效、回执尚未送达时离开。任意读写失败均走同一抢救路径。
    match serve_lines(&mut session, restricted, lines, io::stdout().lock()) {
        Ok(true) => Ok(()),
        Ok(false) => session.end_input(),
        Err(error) => {
            if let Err(recovery) = session.end_input() {
                return Err(format!("{error}；工程抢救失败：{recovery}").into());
            }
            Err(error)
        }
    }
}

fn serve_lines(session: &mut StudioSession, restricted: bool,
    lines: mpsc::Receiver<io::Result<(Vec<u8>, usize)>>, mut output: impl Write) -> Result<bool> {
    let mut client = protocol::Client::standalone(restricted);
    loop {
        // 播放与候选始终在持有工程会话的线程推进。
        session.advance_headless();
        let line = match lines.recv_timeout(Duration::from_millis(16)) {
            Ok(line) => line?,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Ok(false),
        };
        let mut response = client.handle(session, line);
        while response.is_none() {
            std::thread::sleep(Duration::from_millis(10));
            session.advance_headless();
            response = client.poll_pending(session);
        }
        let (reply, quit) = response.unwrap();
        serde_json::to_writer(&mut output, &reply)?;
        writeln!(output)?;
        output.flush()?;
        if quit {
            return Ok(true);
        }
    }
}

// 管道内用长度限定请求，超长行只传原始长度。对外仍为同一份 JSONL。
fn relay(mut pipe: std::fs::File) -> Result<()> {
    use barstride_studio::studio::tool_contract::MAX_LINE;
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    while let Some((bytes, len)) = protocol::read_request(&mut input)? {
        let mut header = [0; 9];
        let delivered = (|| -> io::Result<()> {
            pipe.write_all(&(len as u64).to_le_bytes())?;
            if len <= MAX_LINE { pipe.write_all(&bytes)?; }
            pipe.read_exact(&mut header)
        })();
        if delivered.is_err() {
            let input = serde_json::from_slice::<serde_json::Value>(&bytes).unwrap_or_default();
            writeln!(output, "{}", serde_json::json!({"version":protocol::VERSION,"id":input["id"],
                "ok":false,"error":"桌面连接已断开。请重新连接并核对当前工程，勿直接重发操作。",
                "error_info":{"code":"WORKBENCH_DISCONNECTED","recovery":"snapshot"}}))?;
            output.flush()?;
            return Ok(());
        }
        let length = u64::from_le_bytes(header[1..].try_into().unwrap());
        ensure(io::copy(&mut (&mut pipe).take(length), &mut output)? == length, "桌面回执中断")?;
        writeln!(output)?;
        output.flush()?;
        if header[0] != 0 { break; }
    }
    Ok(())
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
    if arg == "--barstride-offline" {
        return barstride_studio::studio::render::run_export_worker();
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
    let mut restricted = false;
    let mut attach = false;
    for arg in args {
        if arg == "--candidate-only" { restricted = true; }
        else if arg == "--attach" { attach = true; }
        else if arg != "--safe-plugins" { return Err("请指定 --attach、--safe-plugins 或 --candidate-only".into()); }
    }
    if let Ok(project) = std::fs::canonicalize(&path) {
        use std::os::windows::fs::OpenOptionsExt;
        // 匿名安全上下文，管道服务端不能模拟调用者权限。
        match std::fs::File::options().read(true).write(true).security_qos_flags(0)
            .open(protocol::pipe_name(&project)) {
            Ok(pipe) => {
                ensure(!std::env::args_os().any(|x| x=="--safe-plugins"), "安全模式请先关闭持有工程的桌面工作台")?;
                return relay(pipe);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("无法连接桌面工作台：{error}").into()),
        }
    }
    ensure(!attach, "指定工程没有在线桌面工作台")?;
    ensure(!restricted || (path.is_file() && path.extension().is_some_and(|x|x.eq_ignore_ascii_case("bar"))),"受限模式请指定现有 .bar 工程")?;
    serve(StudioSession::open(path)?,restricted)
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
