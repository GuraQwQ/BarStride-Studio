import { createProvider } from "@earendil-works/pi-ai";
import { openAICompletionsApi } from "@earendil-works/pi-ai/api/openai-completions.lazy";
import { openAIResponsesApi } from "@earendil-works/pi-ai/api/openai-responses.lazy";
import { ConfigError } from "./provider.mjs";
import { audioPart } from "./audio-transport.mjs";

export function nativeOpenAIBinding(provider) {
  // Pi 的内置模型表可能晚于新型号发布，沿用原有的认证与 Responses 实现。
  const models = provider.getModels();
  if (!models.some(model => model.id === "gpt-6.3-astra")) {
    const astra = {
      id: "gpt-6.3-astra", name: "GPT-6.3 Astra", provider: provider.id, api: "openai-responses",
      baseUrl: provider.baseUrl, reasoning: true, input: ["text", "image", "audio"],
      contextWindow: 1050000, maxTokens: 128000,
      thinkingLevelMap: { off: null, minimal: null, low: "low", medium: "medium", high: "high", xhigh: "xhigh", max: "max" },
      cost: { input: 8, output: 40, cacheRead: 0.4, cacheWrite: 10,
        tiers: [{ inputTokensAbove: 272000, input: 16, output: 60, cacheRead: 0.8, cacheWrite: 20 }] },
    };
    const all = provider.getAllModels();
    provider = { ...provider, getModels: () => [...models, astra], getAllModels: () => [...all, astra] };
  }
  return {
    provider,
    audio: model => model.api === "openai-responses" && model.input.includes("audio")
      && provider.getModels().find(item => item.id === model.id)?.input.includes("audio") ? attachResponses : undefined,
  };
}

export function openAIBinding(config, apiKey) {
  if (!config.baseUrl || !URL.canParse(config.baseUrl)) throw new ConfigError("请在 Agent 设置中填写完整的服务地址。");
  const url = new URL(config.baseUrl);
  if (url.protocol !== "http:" && url.protocol !== "https:") throw new ConfigError("服务地址须以 http:// 或 https:// 开头，请检查 Agent 设置。");
  const protocol = config.protocol ?? "chat-completions";
  const api = new Map([
    ["chat-completions", ["openai-completions", openAICompletionsApi]],
    ["responses", ["openai-responses", openAIResponsesApi]],
  ]).get(protocol);
  if (!api) throw new ConfigError("兼容接口仅支持 Chat Completions 或 Responses，请在 Agent 设置中切换协议。");
  const [apiId, createApi] = api;
  const id = config.provider;
  const provider = createProvider({
    id, baseUrl: url.href, api: createApi(),
    auth: { apiKey: { name: "API key", resolve: async () => ({ auth: { apiKey: apiKey ?? "local" }, source: "工作台配置" }) } },
    models: [{
      id: config.model, name: config.model, provider: id, api: apiId, baseUrl: url.href,
      input: config.input ?? ["text"], reasoning: config.reasoning === true,
      contextWindow: config.contextWindow ?? 128000, maxTokens: config.maxTokens ?? 4096,
      compat: config.compat,
      cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
    }],
  });
  return {
    provider,
    onPayload: protocol === "responses" ? payload => ({
      ...payload,
      instructions: "沿用当前工程与最后一条用户指令，根据可核验的音乐证据决定工具调用。",
    }) : undefined,
    audio: model => model.input.includes("audio")
      ? (protocol === "responses" ? attachResponses : attachChat) : undefined,
  };
}


function attachResponses(payload, results, encoding) {
  return attachBatch(payload.input, results, true, encoding);
}

function attachChat(payload, results) {
  return attachBatch(payload.messages, results, false);
}

function attachBatch(items, results, responses, encoding) {
  // Pi 以 call_id|item_id 保存 Responses 调用，线上回执只带 call_id。
  const isResult = item => responses ? item?.type === "function_call_output" : item?.role === "tool";
  const byIndex = new Map();
  for (const audio of results.filter(Boolean)) {
    const id = responses ? audio.toolCallId.split("|", 1)[0] : audio.toolCallId;
    const index = items.findLastIndex(item => isResult(item) && (responses ? item.call_id : item.tool_call_id) === id);
    if (index < 0) return false;
    byIndex.set(index, audio);
  }
  if (!byIndex.size) return false;
  const messages = [];
  let parts = [];
  for (const [index, message] of items.entries()) {
    messages.push(message);
    const audio = byIndex.get(index);
    if (audio) {
      if (responses) {
        parts.push({ type: "input_text", text: message.output }, audioPart(audio.data, encoding));
      } else {
        parts.push({ type: "text", text: message.content },
          { type: "input_audio", input_audio: { data: audio.data, format: "wav" } });
      }
    }
    // 同一次工具调用批次的回执必须先全部返回。
    if (parts.length && !isResult(items[index + 1])) {
      messages.push({ role: "user", content: parts });
      parts = [];
    }
  }
  items.splice(0, items.length, ...messages);
  return true;
}
