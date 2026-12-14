import { createHash } from "node:crypto";

const digest = text => createHash("sha256").update(text).digest("hex");
const json = value => JSON.stringify(value ?? null);
const bytes = value => value == null ? 0 : Buffer.byteLength(json(value));
const maxRecordedItems = 256;
const isInstruction = item => item?.role === "system" || item?.role === "developer";
const hasReasoning = item => ["reasoning", "thinking", "redacted_thinking"].includes(item?.type)
  || Boolean(item?.thoughtSignature || item?.thinkingSignature || item?.reasoning_content);
const parts = item => Array.isArray(item?.content) ? item.content : Array.isArray(item?.parts) ? item.parts : [];
const userText = item => typeof item.content === "string" ? item.content
  : parts(item).map(part => part.text ?? "").join("");

export function requestDiagnostics(state, binding, purpose, project) {
  const { model, connection, thinking } = binding;
  const slot = purpose === "compaction" ? "compaction" : "conversation";
  const overview = project ? { project_overview: project.overview, project_bytes: Buffer.byteLength(project.text) } : {};
  return latestText => {
    const previous = state.cache_request?.[slot];
    return payload => {
      const fallback = { observation: "unobserved", ...overview };
      if (!payload) return fallback;
      try {
        const config = payload.config;
        const instructions = payload.instructions ?? payload.system ?? config?.systemInstruction;
        const tools = payload.tools ?? config?.tools ?? payload.context?.tools;
        const messages = payload.messages ?? payload.input ?? payload.contents ?? payload.context?.messages;
        if (!Array.isArray(messages)) return fallback;
        const items = messages.map(item => {
          const text = json(item);
          return { hash: digest(text), size: Buffer.byteLength(text), instruction: isInstruction(item),
            reasoning: hasReasoning(item) || parts(item).some(hasReasoning) };
        });
        const leading = items.findIndex(item => !item.instruction);
        const prefixCount = leading < 0 ? items.length : leading;
        const latest = messages.findLastIndex(item => item?.role === "user" && userText(item) === latestText);
        const sizes = {
          instructions_bytes: bytes(instructions) + arrayBytes(items.slice(0, prefixCount)), tools_bytes: bytes(tools),
          history_bytes: latest < 0 ? undefined : arrayBytes(items.slice(prefixCount, latest)),
        };
        const current = {
          profile: digest(json([connection, model.provider, model.api, model.id, model.baseUrl, thinking, purpose, payload.model])),
          cache_key: digest(json([payload.prompt_cache_key, payload.prompt_cache_retention, payload.prompt_cache_options,
            config?.cachedContent, payload.options?.sessionId, payload.options?.cacheRetention])),
          instructions: digest(json(instructions)), tools: digest(json(tools)), compactions: state.compactions,
          count: items.length, leading: prefixCount, hashes: items.slice(0, maxRecordedItems).map(item => item.hash),
          tail: items.length > maxRecordedItems ? hashTail(items) : undefined,
          reasoning: items.slice(0, maxRecordedItems).flatMap((item, index) => item.reasoning ? [index] : []),
        };
        const result = compare(previous, current, items, purpose);
        state.cache_request = { ...state.cache_request, version: 1, [slot]: current };
        return { observation: "payload", ...overview, ...sizes, ...result };
      } catch {
        // 诊断不能影响适配器发送合法模型请求。
        return fallback;
      }
    };
  };
}

function arrayBytes(items) {
  return items.length ? items.reduce((size, item) => size + item.size, items.length + 1) : 0;
}

function hashTail(items, count = items.length) {
  return digest(items.slice(maxRecordedItems, count).map(item => item.hash).join(""));
}

function compare(previous, current, items, purpose) {
  if (!Array.isArray(previous?.hashes) || !Number.isSafeInteger(previous.count)) {
    return { comparison: "first", current_items: current.count };
  }
  let matched = 0;
  while (matched < current.hashes.length && previous.hashes[matched] === current.hashes[matched]) matched++;
  if (matched === maxRecordedItems && previous.count > matched && current.count > matched) {
    // 长历史只保存一个尾部摘要，验证旧输入是否完整保留。
    matched = previous.count <= current.count && previous.tail === hashTail(items, previous.count) ? previous.count : undefined;
  }
  const reason = previous.profile !== current.profile ? "request_profile_changed"
    : previous.cache_key !== current.cache_key ? "cache_key_changed"
    : (purpose !== "compaction" && previous.compactions !== current.compactions) ? "compaction"
    : previous.tools !== current.tools ? "tools_changed"
    : previous.instructions !== current.instructions || items[matched]?.instruction || matched < previous.leading ? "prefix_changed"
    : matched === previous.count ? undefined
    : items[matched]?.reasoning || (Array.isArray(previous.reasoning) && previous.reasoning.includes(matched)) ? "reasoning_boundary"
    : "history_changed";
  return { comparison: reason ? "different" : "stable_prefix", reason,
    matching_items: matched, previous_items: previous.count, current_items: current.count };
}
