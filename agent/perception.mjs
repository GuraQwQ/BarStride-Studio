import { modelProfile } from "./model-profiles.mjs";
import { attachBlind, isAudioTool } from "./audio-transport.mjs";

const guidance = {
  off: "用户关闭了听音辅助，不自动分析或使用专属扒谱工具。",
  light: "至少结合随附电平与时间范围，主线与和弦分开核对，只补查有疑问的局部。",
  standard: "结合相关 MIDI 摘要、起音和电平变化，指出差异时间窗。",
  enhanced: "按问题先查小节和声部的 MIDI 事件、起音与实测变化，再按需展开和声、分轨或对照。",
};

export function perception(binding, request, isolated, report) {
  const { model, attachAudio, audioAuthorized } = binding;
  const protocol = model.api === "openai-responses" ? "responses"
    : model.api === "openai-completions" ? "chat-completions" : model.api;
  const profile = modelProfile(binding, protocol);
  const review = request.mode === "review" && request.review_window;
  const supported = binding.transportSupported ?? Boolean(attachAudio);
  const audioClips = request.project?.tracks?.flatMap(track => track.audio_clips ?? []) ?? [];
  const editingAudio = request.mode === "edit" && audioClips.length > 0 &&
    /音\s*mad|鬼畜|人力调音|切字|倒放|音分|共振峰|调音曲线|切片重排|重排切片|vocal tun|pitch correct|formant|stutter|remix/i.test(request.prompt);
  const scope = review ? review.listen : request.clip || audioClips.length || request.project?.end > 0;
  const precision = request.precision ?? { kind: "general", minimum: "light" };
  const openAI = !binding.customProvider && ["responses", "chat-completions"].includes(protocol);
  const supportsPairs = openAI || (!binding.customProvider && ["google", "google-vertex"].includes(model.provider));
  let available = Boolean(!isolated && scope && audioAuthorized === true && supported && attachAudio && (!review || supportsPairs));
  const delivered = new Set();
  let reason = isolated ? "isolated" : !audioAuthorized || (review && !review.listen) ? "disabled" : !scope ? "no_clip"
    : !available ? "unsupported" : profile.recommended === "light" ? "music_input" : "audio_input";
  const off = request.perception_assist === "off";
  const manual = Object.hasOwn(guidance, request.perception_assist);
  const choose = minimum => manual ? request.perception_assist
    : !available || profile.recommended === "enhanced" || minimum === "enhanced" ? "enhanced"
    : minimum === "standard" ? "standard" : profile.recommended;
  const steps = [];
  const analyzed = [];
  const lead = precision.melody || (!precision.chords && !precision.bass && ["transcription","harmony"].includes(precision.kind));
  let uncertain = false;
  let current;
  const effective = () => choose(current ?? precision.minimum);
  function record(task, minimum, { clip, audio_clip, start_s, end_s }, why) {
    current = minimum;
    steps.push({ task, level: effective(), clip: clip ?? audio_clip, start_s, end_s, why });
  }
  const publish = () => report({
    precision: { ...precision, uncertain, steps: steps.slice(-24), parts: precision.parts?.map(p => ({...p, level: choose(p.minimum)})) }, model: model.id, provider: model.provider, protocol, effective: effective(), reason, profile, transport_supported: supported,
    audio_listening: available, audio_delivered: delivered.size > 0, delivered_calls: [...delivered],
  });
  const audioByCall = new Map();
  // OpenAI 回执可能不带工具名，须保留所有工具的位置。其他适配器只接收音频工具。
  const isResult = item => item.role === "toolResult" && (openAI || isAudioTool(item.toolName));
  let historySize;
  function disable(why) {
    available = false;
    reason = why;
    audioByCall.clear();
    publish();
  }
  async function recheck(clip, origin, value, points, call) {
    // 每次只补一个窗口，优先排查主副声部混淆。
    for (const point of points.toSorted((a, b) => Number(b.issue_kind === "voice") - Number(a.issue_kind === "voice"))) {
      const kind = point.issue_kind;
      if (point.action === "retain" || point.decision === "retain" || point.status === "consistent") continue;
      const role = { voice: "accompaniment", pitch: "lead", inversion: "bass", harmony: "accompaniment" }[kind];
      const focus = role ? "notes" : kind === "octave" || kind === "instrument" ? "spectrum" : kind === "timing" ? "rhythm" : null;
      if (!focus) continue;
      const [a, b] = point.review_s ?? [point.start_s, point.end_s];
      const start_s = origin + a;
      const end_s = origin + Math.min(b, a + 3, value.source.duration_s);
      if (!(end_s > start_s)) continue;
      // 整段频谱是时间平均，不能代替争议点的局部频谱。
      if (analyzed.some(q => q.clip === clip && q[focus] && (!role || !q.role || q.role === role)
        && (focus === "spectrum" ? q.start_s === start_s && q.end_s === end_s : q.start_s <= start_s && q.end_s >= end_s))) continue;
      const query = { clip, start_s, end_s, focus, ...(value.stem && {stem:value.stem}), ...(role && { role, limit: 12 }) };
      record("verify", "enhanced", query, kind);
      publish();
      const result = await call(query).catch(error => ({ issue: error.message }));
      if (!result.issue) analyzed.push({ ...query, [focus]: true });
      value.recheck = { issue_kind: kind, args: query, issue: result.issue, source: result.source,
        notes: result.notes, peaks: result.peaks, rhythm: result.rhythm };
      break;
    }
  }
  publish();
  return {
    audioByCall,
    supportsPairs,
    mono: protocol === "responses" && binding.audioTransport === "pcm16",
    off,
    get available() { return available; },
    get verifyDifference() { return !off && (effective() === "enhanced" || (!manual && precision.measure === true)); },
    async collect(name, args, call) {
      if (off) return call();
      const route = {
        listen_excerpt: ["listening", args.role ? "enhanced" : "light"],
        analyze_transcription: [args.focus ?? "transcription", args.focus === "full" || precision.minimum === "enhanced" ? "enhanced" : "standard"],
        analyze_mix: ["measurement","standard"], analyze_rendered_audio: ["measurement","standard"],
        check_audio_hypotheses: [args.claims ? "check" : "harmony","light"], verify_transcription: ["verify","enhanced"], compare_transcription: ["compare","enhanced"], match_timbre: ["timbre","standard"],
        read_clip_notes: ["notes","standard"], analyze_harmony_and_scale: ["harmony","standard"],
      }[name];
      if (!route) return call();
      const sameListening = name === "listen_excerpt" && choose(route[1]) === effective();
      record(...route, args, "task");
      if (!sameListening) publish();
      try {
        const value = await call();
        if (value.issue || value.complete === false || !value.source || isolated || review) return value;
        const from = value.source.clip_offset_s ?? args.start_s ?? 0;
        let points;
        if (name === "check_audio_hypotheses") {
          points = [...(value.checks ?? []), ...(value.chord_checks ?? [])];
          for (const point of points) {
            if (point.decision !== "retain" && point.status !== "consistent") uncertain = true;
            const [a, b] = point.review_s ?? [point.start_s ?? point.at_s, point.end_s ?? point.at_s];
            record(point.at_s == null ? "harmony" : "check", point.assist,
              { clip: args.clip, start_s: from + a, end_s: from + b }, point.issue_kind);
          }
        } else if (name === "analyze_transcription" && !manual) {
          analyzed.push({ clip: args.clip, role: args.role, start_s: from, end_s: from + value.source.duration_s,
            rhythm: !!value.rhythm, spectrum: !!value.peaks,
            notes: !!value.notes && !args.offset && args.below_confidence == null && args.follow_at_s == null && !value.next_offset });
          const relevant = { instrument: precision.kind === "transcription", voice: lead, inversion: precision.chords || precision.bass, harmony: precision.chords };
          points = (value.windows ?? []).filter(w => relevant[w.issue_kind]);
          if (points.length || (precision.rhythm && value.rhythm?.confidence < 0.6)) uncertain = true;
        }
        if (!manual && !args.offset && !args.stem && points?.length) await recheck(args.clip, from, value, points, call);
        return value;
      } finally {
        current = undefined;
        if (!sameListening) publish();
      }
    },
    // 仅在来源与范围明确时主动取证。多轨、时间指令与选区由模型按工程坐标请求对应工具。
    preflight() {
      if (off || isolated || review || request.compact || request.anchor || request.section ||
          /\d+\s*(秒|小节|分|:|s\b)|第.+段/.test(request.prompt)) return;
      if (editingAudio) {
        if (audioClips.length === 1 && !request.clip && audioClips[0].duration_s <= 30)
          return ["search_audio", {clips:[audioClips[0].id],limit:16}];
        return;
      }
      const kind = precision.kind;
      const exact = kind === "transcription" || precision.measure;
      if (effective() === "light" && !precision.measure && !exact) return;
      if (request.clip) {
        if (precision.measure) return ["analyze_rendered_audio", {clip:request.clip.clip, first_bar:1, last_bar:1, source:"original"}];
        if (kind === "harmony") return ["analyze_harmony_and_scale", { clip:request.clip.clip, first_bar:1, last_bar:Math.min(4,request.clip.bar_count ?? 1) }];
        if (exact || kind === "rhythm") return ["read_clip_notes", { clip:request.clip.clip, limit:64 }];
        return;
      }
      if (kind === "measurement" && request.project?.end) return ["analyze_mix",{first_bar:1,last_bar:1,source:"original"}];
      if (request.project?.tracks?.some(t => t.clips?.length) || audioClips.length !== 1 || !["transcription","rhythm","harmony","spectrum"].includes(kind)) return;
      const clip = audioClips[0];
      if (kind === "transcription" && !precision.rhythm && !precision.spectrum && effective() === "light") {
        return ["analyze_transcription",{clip:clip.id,start_s:0,end_s:Math.min(clip.duration_s,16),focus:"guide",limit:32}];
      }
      const focus = ["rhythm","spectrum"].includes(kind) ? kind
        : precision.rhythm || precision.spectrum || (manual && effective() === "enhanced") ? "full" : "notes";
      const role = lead ? "lead" : precision.bass ? "bass" : "accompaniment";
      return ["analyze_transcription",{clip:clip.id, start_s:0, end_s:Math.min(clip.duration_s,16), focus,
        limit:effective()==="enhanced"?32:12, ...(["notes","full"].includes(focus) && { role })}];
    },
    protocol,
    get heardPair() { return [...audioByCall.keys()].some(id => delivered.has(id)); },
    guidance() {
      if (off) return guidance.off + (available ? "授权只允许直接听原声，未收到时须说明。" : "当前没有音频输入，不得声称听过。");
      let instruction = available
        ? "需要听感或补听时调用 listen_excerpt，主观评价须指明实际收到的音频版本。比较前后变化时对同一范围做原版与候选 A/B。"
        : "当前仅有本地证据。依据静态分析说明测量结果和待听范围，不得声称听过。";
      if (available && request.mode === "edit" && !request.goal_action && audioClips.length) {
        instruction += "调音暂存后默认自行听评 tuning_check 的候选独听和同窗总混，不重复请求已有附件。";
      }
      if (editingAudio) return instruction + "这是原声剪辑任务，复用已有源帧、音高和 sha256。一个音源改变多个目标音只测一次，按 pitch 计算每次的半音和音分，不能把 0.01 半音直接取整丢掉。把全句多次 place 放在同一个 propose_audio_plan 内，先暂存，再核验 candidate。仅在确需转谱或多声部辨认时才查 analyze_transcription。";
      const direct = available && effective() === "light" ? "听辨录音或判断音色、风格和编曲听感时结合本地测量听原音短段。" : "";
      const task = precision.kind === "transcription" || precision.kind === "harmony"
        ? "跨段任务先用 focus=structure 分页定位疑点，按需用 crosscheck=[\"auto\"] 复查单段，多轨暂存用 propose_reconstruction。按任务区分主奏身份、音高、起音和和弦。主副声部交叉时按同窗 voice_id 复听前后多拍，比较音色、声像与备选。和弦根音和实测低音分列，核对转位。稀疏段和密集段分别复查。用 analyze_transcription 的 guide 获取同窗拍位、备选音高和疑点，结合本地证据与已授权的原声判断。针对短段按需用 crosscheck 追加混音神经结果和目标分轨，分轨独听用 listen_excerpt。无听音权限注明仅有测量。声部冲突且已安装模型时再选 stem；分离与神经转录可选。持续音不要按谱峰重弹。主奏角色不决定乐器。保留用户指定音源，疑似击弦先用原声钢琴。已有 MIDI 时用 match_timbre 的 track、first_bar、last_bar 配合 family=piano 或 profiles 同乐句试奏，检查 coverage。用 optimize 试内置宏、sample_key 包络或 Surge 可写参数，复听后再暂存。先单音色重放，再检查 unison_layers 和 octave_layers。单凭泛音勿复制一整条旋律。过渡处检查 accent_gaps，逐拍核对鼓、低音与高频起音。音频复刻任务有参考片段时，用 compare_transcription 检查暂存 MIDI，并按 repair_windows 定位修订后复测。verify_transcription 的检测一致性不代表准确率。"
        : precision.kind === "rhythm" ? "核对拍点与半倍速候选，工程 BPM 不代表原始音频。" : "";
      const meter = precision.measure ? "使用 analyze_mix 或 analyze_rendered_audio 实测请求的窗口，未测到的指标不能推断。" : "";
      const check = "从原录音听辨具体音名或和弦时，先保留初稿，再用 check_audio_hypotheses 分项核对。claims 核对逐点音高和起音，chords 单独核对和弦。只修正有证据的字段，核和弦时沿用原旋律。retain 或未标记的点有新增证据时才改。争议点按 issue_kind 和 action 查看已有 recheck，强峰可能是泛音或伴奏。"
        + (available ? "仍有冲突时优先复听 review_windows 或争议和弦对应的原音或相关声部，弱声部可用 boost_weak，鼓声用于核对打击乐。" : "仍有冲突时用 analyze_transcription 查对应局部，标出待试听项。");
      return instruction + direct + task + meter + guidance[effective()] + (audioClips.length ? check : "") + "精确音高和位置查 MIDI，时间按节拍图换算，响度和削波用实测数值。";
    },
    async checkPermission() {
      if (audioByCall.size && !await binding.audioAllowed().catch(() => false)) disable("permission_changed");
    },
    attach(payload, messages) {
      if (!audioByCall.size) {
        if (available && !review) historySize ??= messages.filter(isResult).length;
        return [];
      }
      if (review) {
        const [id, parts] = audioByCall.entries().next().value;
        if (parts?.length === 2 && attachBlind(payload, protocol, parts, binding.audioTransport)) return [id];
        disable("unsupported");
        return [];
      }
      // 调音独听和同窗总混共用一次模型工具回执，渲染与实际交付按各自的调用 ID 记账。
      const pending = new Map();
      for (const [id, part] of audioByCall) {
        const anchor = part.toolCallId ?? id;
        const solo = pending.get(anchor);
        pending.set(anchor, solo ? { ...solo, mix:part } : part);
      }
      // 历史回合允许复用 ID。同一轮复用完整 ID 时不能把旧附件挂到后来的静态回执。
      const results = messages.filter(isResult);
      for (let i = results.length - 1; i >= (historySize ?? 0); i--) {
        const { toolCallId: id, toolName } = results[i];
        if (pending.has(id) && (!isAudioTool(toolName) ||
            (historySize != null && results.slice(historySize, i).some(item => item.toolCallId === id)))) break;
        results[i] = pending.get(id);
        pending.delete(id);
      }
      if (historySize) results.fill(undefined, 0, historySize);
      const attached = !pending.size && attachAudio(payload, results, binding.audioTransport);
      if (attached === false) disable("unsupported");
      return attached === true ? [...audioByCall.keys()] : [];
    },
    delivered(ids) {
      const previous = delivered.size;
      for (const id of ids) delivered.add(id);
      if (delivered.size !== previous) publish();
    },
    // 只重试本次模型请求，已执行的工程工具不会再次运行。
    withFallback(stream, retry) {
      if (!audioByCall.size) return stream;
      return {
        result: () => stream.result(),
        async *[Symbol.asyncIterator]() {
          let started = false;
          let producedOutput = false;
          for await (const event of stream) {
            if (!producedOutput && event.type === "error" && audioRejected(event.error)) {
              disable("audio_rejected");
              stream = retry();
              for await (const next of stream) {
                if (started && next.type === "start") continue;
                yield next;
              }
              return;
            }
            if (event.type === "start") started = true;
            else producedOutput = true;
            yield event;
          }
        },
      };
    },
  };
}

function audioRejected(error) {
  const message = error?.errorMessage ?? "";
  // 只识别状态码位置，错误正文中的 512 KiB 等大小限制不能当成 5xx。
  const status = message.match(/(?:^\s*|\b(?:http|status|code|error)["\s:=(]+)([45]\d\d)\b/i)?.[1];
  return error?.stopReason === "error" && !/timeout|timed out|abort/i.test(message)
    && !/^(401|403|404|429|5\d\d)$/.test(status)
    && (["400", "413", "415"].includes(status) || /audio|modality|音频|request_schema_invalid/i.test(message));
}
