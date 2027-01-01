import { randomUUID } from "node:crypto";
import { ConfigError } from "./connections.mjs";
import { requestDiagnostics } from "./request-diagnostics.mjs";

// Pi 的 Agent 回合结束才写入完整工具交换。保留已完成用户轮次，压缩时按轮切割。
export function loadContext(request) {
  const previous = request.context;
  if (previous?.version === 1 && Array.isArray(previous.turns)) {
    const music = Array.isArray(previous.music?.targets) && Array.isArray(previous.music?.motifs) ? previous.music : undefined;
    const compactions = Number.isSafeInteger(previous.compactions) ? previous.compactions : 0;
    return { version: 1, summary: typeof previous.summary === "string" ? previous.summary : "",
      sources: Array.isArray(previous.sources) ? previous.sources : [], compactions, music,
      // 已压缩的旧会话在加载时建立一次快照，之后的公开回合仍原样重放。
      summary_music: Object.hasOwn(previous, "summary_music") ? previous.summary_music : compactions ? music ?? null : undefined,
      cache_request: previous.cache_request?.version === 1 ? previous.cache_request : undefined,
      turns: previous.turns.filter(item => typeof item?.prompt === "string" && Array.isArray(item.messages))
        .map(turn => typeof turn.model_prompt === "string" ? turn : { ...turn, model_prompt: turn.prompt }) };
  }
  const turns = [];
  for (const [index, entry] of (request.history ?? []).entries()) {
    if (entry.role === "user" && typeof entry.text === "string") {
      turns.push({ id: `legacy:${index}`, prompt: entry.text, model_prompt: entry.text, messages: [] });
    } else if (entry.role === "assistant" && typeof entry.text === "string") {
      if (!turns.length) turns.push({ id: `legacy:${index}`, prompt: "", model_prompt: "", messages: [] });
      turns.at(-1).messages.push(userMessage(`此前助手回复：${entry.text}`, 0));
    }
  }
  return { version: 1, summary: Array.isArray(request.summary) ? request.summary.join("\n") : "",
    sources: [], compactions: 0, turns };
}

export function preserveMusicContext(state, request, messages) {
  const revision = request.project?.revision;
  if (!Number.isSafeInteger(revision)) return;
  const locked = (request.project.tracks ?? []).flatMap(track => (track.clips ?? [])
    .filter(clip => clip.agent_locked).map(clip => clip.id));
  const targets = [...(state.music?.targets ?? []), {
    prompt: request.prompt.slice(0, 1400), revision, clip: request.clip?.clip, section: request.section?.id,
    bars: request.anchor, anchor_ticks: request.anchor_ticks,
    selected_notes: request.note_ids?.slice(0, 128), locked_clips: locked.slice(0, 128),
  }].slice(-3);
  const reference = ({ track, clip, start, end, note_ids, agent_locked }) => ({
    track, clip, start, end, note_ids, agent_locked,
  });
  const evidence = [];
  const resources = [...(state.music?.resources ?? [])];
  for (const message of messages) {
    if (message.role === "toolResult" && !message.isError && ["inspect_music_blocks","analyze_mix","inspect_music_script"].includes(message.toolName)) {
      let data;
      try { data = JSON.parse(message.content[0]?.text); } catch { continue; }
      if (!data || !Array.isArray(data.read_set)) continue;
      const refs = data.read_set.slice(0,16);
      resources.push({ tool: message.toolName, revision:data.revision, read_set:refs,
        change_set_id:data.change_set_id, seed:data.seed, evidence_id:data.evidence?.evidence_id,
        projection_id:data.evidence?.projection_id, candidate_version:data.evidence?.candidate_version,
        range: data.evidence?.read_scope, blocks:data.blocks?.map(b => [b.clip,b.start,b.end,b.count]) });
      continue;
    }
    if (message.role !== "toolResult" || message.toolName !== "find_motif" || message.isError) continue;
    let data;
    try { data = JSON.parse(message.content[0]?.text); } catch { continue; }
    if (!data?.source || !Array.isArray(data.matches)) continue;
    evidence.push({ revision: data.revision, section: data.section, rhythm_tolerance_ticks: data.rhythm_tolerance_ticks,
      source: reference(data.source), matches: data.matches.slice(0, 4).map(match => ({ ...reference(match),
        kind: match.kind, transpose: match.transpose, interval_edits: match.interval_edits,
        max_rhythm_error_ticks: match.max_rhythm_error_ticks,
      })) });
  }
  state.music = { targets, resources:resources.slice(-4), motifs: [...(state.music?.motifs ?? []), ...evidence].slice(-4) };
}

const text = value => [{ type: "text", text: value }];
export const userMessage = (content, timestamp = Date.now()) => ({ role: "user", content, timestamp });
export const projection = turns => turns.flatMap(turn => [
  ...(turn.model_prompt ? [userMessage(turn.model_prompt, turn.timestamp ?? 0)] : []), ...turn.messages,
]);
const estimate = value => Math.ceil(Buffer.byteLength(JSON.stringify(value ?? ""), "utf8") / 3);

function billableUsage(model, response, observation, requestId, purpose, contextSize) {
  const usage = response?.usage;
  const numeric = value => Number.isFinite(value) && value >= 0 ? value : null;
  const measured = Boolean(observation.usage || usage?.totalTokens || usage?.input || usage?.output ||
    usage?.cacheRead || usage?.cacheWrite || usage?.cost?.totalFromProvider);
  const raw = observation.usage;
  let cacheRead = numeric(usage?.cacheRead);
  let cacheWrite = numeric(usage?.cacheWrite);
  if (raw?.api === "openai-completions") {
    cacheRead = numeric(raw.data.prompt_tokens_details?.cached_tokens ?? raw.data.prompt_cache_hit_tokens ?? raw.data.cached_tokens);
    cacheWrite = numeric(raw.data.prompt_tokens_details?.cache_write_tokens);
  } else if (raw?.api === "openai-responses") {
    cacheRead = numeric(raw.data.input_tokens_details?.cached_tokens);
    cacheWrite = numeric(raw.data.input_tokens_details?.cache_write_tokens);
  } else if (["google-generative-ai", "google-vertex"].includes(model.api)) {
    cacheRead = numeric(raw?.data.cachedContentTokenCount);
    cacheWrite = null;
  } else if (cacheRead === 0 || cacheWrite === 0) {
    if (cacheRead === 0) cacheRead = numeric(raw?.data.cache_read_input_tokens);
    if (cacheWrite === 0) cacheWrite = numeric(raw?.data.cache_creation_input_tokens);
  }
  const costAvailable = usage?.cost?.totalFromProvider || Object.values(model.cost ?? {}).some(price => typeof price === "number" && price > 0);
  return {
    request_id: requestId, input: measured ? numeric(usage?.input) : null,
    output: measured ? numeric(usage?.output) : null,
    cache_read: measured ? cacheRead : null, cache_write: measured ? cacheWrite : null,
    context_tokens: measured ? numeric(usage?.totalTokens) || contextSize : contextSize,
    context_window: numeric(model.contextWindow), cost_usd: measured && costAvailable ? numeric(usage?.cost?.total) : null,
    provider: model.provider, model: model.id, estimated: !measured || (costAvailable && !usage?.cost?.totalFromProvider),
    purpose,
  };
}

export function observeUsage(model, context, purpose, emit, diagnose) {
  const observation = {};
  let cacheDiagnostics = diagnose?.() ?? { observation: "unobserved" };
  const requestId = randomUUID();
  const contextSize = estimate(context);
  return {
    requestId,
    onPayload(payload) {
      if (diagnose) cacheDiagnostics = diagnose(payload);
    },
    onProviderStreamEvent(event) {
      if (!event || typeof event !== "object") return;
      const api = model.api;
      let data;
      if (api === "openai-completions") data = event.usage;
      else if (["openai-responses", "openai-codex-responses", "azure-openai-responses"].includes(api)) data = event.response?.usage;
      else if (api === "anthropic-messages" || api === "pi-messages") data = event.message?.usage ?? event.usage;
      else if (["google-generative-ai", "google-vertex"].includes(api)) data = event.usageMetadata;
      if (data) {
        observation.usage = { api: typeof data.input_tokens === "number" && api.includes("responses") ? "openai-responses" : api,
          data: { ...observation.usage?.data, ...data } };
      }
    },
    finish(response) {
      emit({ ...billableUsage(model, response, observation, requestId, purpose, contextSize),
        cache_diagnostics: cacheDiagnostics });
    },
  };
}

export function completeTurn(agentMessages) {
  const messages = [];
  for (let index = 0; index < agentMessages.length; index++) {
    const message = agentMessages[index];
    if (message.role !== "assistant" || ["error", "aborted", "pending"].includes(message.stopReason)) continue;
    const batch = [];
    while (agentMessages[index + 1]?.role === "toolResult") batch.push(agentMessages[++index]);
    const toolIds = new Set(batch.map(item => item.toolCallId));
    const content = message.content.flatMap(item => {
      if (item.type === "text") return [item];
      if (item.type === "toolCall" && toolIds.has(item.id)) {
        const { id, name, arguments: args } = item;
        // 只归档偏好和计分回执，不把两版逐字听写重放给后续会话。
        if (name === "report_tuning_review") {
          const ok = batch.some(result => result.toolCallId === id && !result.isError);
          const vote = ok ? { preferred: args?.preferred, reason: args?.reason } : {};
          return [{ type: "toolCall", id, name, arguments: vote }];
        }
        return [{ type: "toolCall", id, name, arguments: args }];
      }
      return [];
    });
    if (!content.length) continue;
    const { api, model, provider, timestamp, usage } = message;
    const calls = new Set(content.filter(item => item.type === "toolCall").map(item => item.id));
    messages.push({ role: "assistant", content, model, provider, api, timestamp, usage,
      stopReason: calls.size ? "toolUse" : message.stopReason });
    for (const item of batch.filter(item => calls.has(item.toolCallId))) {
      // 音频附件只存在当前请求，持久层仅保留原有工具文本和结果关联。
      // 参数校验失败的错误正文可能回显整份听写。
      const content = item.toolName === "report_tuning_review" && item.isError
        ? text("调音复听结论未记录。")
        : item.content.filter(part => part.type === "text");
      messages.push({
        role: "toolResult", toolCallId: item.toolCallId, toolName: item.toolName, isError: item.isError,
        timestamp: item.timestamp, content: content.length ? content : text("工具结果没有可保存的文字。"),
      });
    }
  }
  return messages;
}

function excerpt(value, budget) {
  const chars = Math.max(64, budget);
  if (value.length <= chars) return value;
  const half = Math.floor(chars / 2);
  return value.slice(0, half) + "…[超长历史工具输出已节选]…" + value.slice(-half);
}

function renderTurn(turn, chunkLimit) {
  const { id, prompt, messages } = turn;
  const payload = JSON.stringify({ id, prompt, messages });
  if (estimate(payload) <= chunkLimit) return payload;
  const budget = Math.floor(chunkLimit / (messages.length + 2));
  return JSON.stringify({ id, prompt: excerpt(prompt, budget),
    messages: messages.map(message => ({ role: message.role, toolCallId: message.toolCallId, toolName: message.toolName,
      content: message.content.map(item => item.type === "toolCall" ? { id: item.id, name: item.name,
        args: excerpt(JSON.stringify(item.arguments), budget) } : { text: excerpt(item.text, budget) }) })) });
}

export async function compactContext(state, binding, options) {
  const { model, models, options: providerOptions, configurePayload } = binding;
  const { force, signal, onUsage, report, systemPrompt, toolDefinitions, upcoming } = options;
  const inputTokens = estimate(projection(state.turns)) + estimate(state.summary) + estimate(state.summary_music) + estimate(systemPrompt) +
    estimate(toolDefinitions) + estimate(upcoming);
  const capacity = model.contextWindow;
  const reserveTokens = Math.min(Math.max(Math.floor(capacity / 4), 512), 16384);
  const threshold = Math.max(1, capacity - reserveTokens);
  if (!force && inputTokens < threshold) return false;
  const turns = state.turns;
  if (!turns.length) {
    if (force) throw new ConfigError("暂时没有可以压缩的历史回合。");
    return false;
  }
  const keepRecent = Math.min(20000, Math.max(1, Math.floor(capacity / 4)));
  let cut = turns.length;
  let retained = 0;
  while (cut > 1) {
    const tokens = estimate(projection([turns[cut - 1]]));
    if (retained + tokens > keepRecent) break;
    retained += tokens;
    cut--;
  }
  if (force && turns.length === 1) cut = 1;
  const archive = turns.slice(0, cut);
  report();
  // 用完整旧回合总结，可以压缩再保留最近回合，便于继续追溯调用及结果。
  let last = state.summary;
  let slice = [];
  let tokens = 0;
  const diagnose = requestDiagnostics(state, binding, "compaction");
  const chunkLimit = Math.max(128, Math.floor(capacity * 0.45));
  const summarize = async () => {
    const prompt = `此前摘要：${last}\n完整旧回合：\n${slice.join("\n")}`;
    const context = {
      systemPrompt: "把给出的旧音乐制作对话压缩成中文结构化摘要，保留已确认目标、风格、和声、约束、决策、未完成事项和关键工具结论。保留原有物件引用用于历史追溯，后续以当前工程为准。只输出摘要。",
      messages: [userMessage(prompt)],
    };
    const measurement = observeUsage(model, context, "compaction", onUsage, diagnose(prompt));
    const reply = await models.completeSimple(model, context, {
      ...providerOptions, signal, maxTokens: Math.min(2048, model.maxTokens, Math.max(32, Math.floor(capacity / 4))), maxRetries: 2,
      onProviderStreamEvent: measurement.onProviderStreamEvent,
      onPayload: async payload => {
        const configured = await configurePayload?.(payload);
        measurement.onPayload(configured === undefined ? payload : configured);
        return configured;
      },
    });
    measurement.finish(reply);
    if (["error", "aborted"].includes(reply.stopReason)) throw new Error(reply.errorMessage ?? "压缩模型请求失败");
    const summary = reply.content.filter(item => item.type === "text").map(item => item.text).join("\n").trim();
    if (!summary) throw new ConfigError("模型没有生成可保存的会话摘要。");
    last = summary;
    slice = [];
    tokens = 0;
  };
  for (const turn of archive) {
    const rendered = renderTurn(turn, chunkLimit);
    const size = estimate(rendered);
    if (slice.length && tokens + size > chunkLimit) await summarize();
    slice.push(rendered);
    tokens += size;
  }
  if (slice.length) await summarize();
  state.summary = last;
  state.summary_music = state.music ?? null;
  state.sources = [...state.sources, ...archive.map(turn => turn.id).filter(id => id !== undefined)];
  state.turns = turns.slice(cut);
  state.compactions++;
  return true;
}
