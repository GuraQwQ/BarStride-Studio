import { ConfigError } from "./provider.mjs";
import { isAudioTool } from "./audio-transport.mjs";

function attachAudio(model, payload, audioResults) {
  const native = Number(model.id.match(/^gemini-(\d+)/)?.[1]) >= 3;
  const contents = [];
  let index = 0;
  const expected = audioResults.filter(Boolean).length;
  const responses = payload.contents.flatMap(item => item.parts ?? [])
    .filter(part => isAudioTool(part.functionResponse?.name));
  if (!expected || responses.length !== audioResults.length) return false;
  for (const content of payload.contents) {
    contents.push(content);
    const attachments = [];
    for (const part of content.parts ?? []) {
      const result = part.functionResponse;
      if (!isAudioTool(result?.name)) continue;
      const audio = audioResults[index++];
      if (!audio) continue;
      const inline = [audio, audio.mix].filter(Boolean).map(({ mimeType, data }) => ({ inlineData: { mimeType, data } }));
      if (native) (result.parts ??= []).push(...inline);
      else attachments.push({ text: result.response.output }, ...inline);
    }
    if (attachments.length) contents.push({ role: "user", parts: attachments });
  }
  payload.contents = contents;
  return true;
}

export function googleBinding(config, apiKey) {
  const options = {};
  if (config.provider === "google-vertex" && apiKey) {
    const { project, location = "global" } = config.providerOptions ?? {};
    if (!/^(?:\d+|[a-z][a-z\d-]{4,28}[a-z\d])$/.test(project ?? "") || !["global", "us"].includes(location)) {
      throw new ConfigError("Vertex 密钥路由需要正确的项目 ID 和 global 或 us 位置。");
    }
    options.fetch = (source, init) => {
      const url = new URL(source instanceof Request ? source.url : source);
      const suffix = `/publishers/google/models/${config.model}:streamGenerateContent`;
      if (url.origin !== "https://aiplatform.googleapis.com" || url.pathname !== `/v1${suffix}`) {
        throw new Error("未预期的模型请求地址");
      }
      // 使用指定项目的原生模型地址，保留 SDK 请求与工具签名。
      if (location === "us") url.hostname = "aiplatform.us.rep.googleapis.com";
      url.pathname = `/v1/projects/${project}/locations/${location}${suffix}`;
      url.searchParams.delete("key");
      const headers = new Headers(init?.headers ?? (source instanceof Request ? source.headers : undefined));
      headers.set("x-goog-api-key", apiKey);
      return fetch(url, { ...init, headers, redirect: "error" });
    };
  }
  return {
    options,
    onPayload: payload => {
      if (payload.config?.thinkingConfig) payload.config.thinkingConfig.includeThoughts = false;
    },
    audio: model => model.input.includes("audio")
      ? (payload, results) => attachAudio(model, payload, results)
      : undefined,
  };
}
