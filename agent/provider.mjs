import { randomUUID } from "node:crypto";
import { readFile } from "node:fs/promises";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { createModels } from "@earendil-works/pi-ai";
import { builtinProviders } from "@earendil-works/pi-ai/providers/all";
import { registerLazyOAuthFlows } from "@earendil-works/pi-ai/lazy-oauth";
import { ConfigError, connectionFields, credentialStore, protectedCredential, readConnections, updateConnections } from "./connections.mjs";
import { observeUsage } from "./conversation.mjs";

export { ConfigError };

registerLazyOAuthFlows();
const providers = builtinProviders();
const resolveProvider = id => providers.find(item => item.id === id);
const supportedThinking = new Set(["off", "minimal", "low", "medium", "high", "xhigh", "max"]);
const chosen = (store, id) => store.connections.find(item => item.id === (id ?? store.defaultConnection));

async function secret(config) {
  if (config.auth === "oauth") return undefined;
  const stored = await credentialStore(config.id).read();
  if (stored?.type === "api_key") return stored.key;
  const apiKey = config.keyFile
    ? await readFile(config.keyFile, "utf8").then(text => text.trim(), () => "")
    : config.keyEnv ? process.env[config.keyEnv] : undefined;
  if ((config.keyFile || config.keyEnv) && !apiKey) throw new ConfigError("无法读取配置的模型凭据。");
  return apiKey;
}

async function bind(config, apiKey) {
  let binding;
  if (config.providerModule) {
    const adapter = await import(pathToFileURL(resolve(config.providerModule)).href);
    binding = await adapter.default(config, apiKey);
  } else if (config.provider === "openai-compatible") {
    const { openAIBinding } = await import("./provider-openai.mjs");
    binding = openAIBinding(config, apiKey);
  } else {
    const provider = resolveProvider(config.provider);
    if (!provider) throw new ConfigError("找不到配置的内置提供方。");
    binding = { provider };
    if (provider.id === "openai") {
      const { nativeOpenAIBinding } = await import("./provider-openai.mjs");
      binding = nativeOpenAIBinding(provider);
    } else if (["google", "google-vertex"].includes(provider.id)) {
      const { googleBinding } = await import("./provider-google.mjs");
      binding = { ...binding, ...googleBinding(config, apiKey) };
    }
  }
  return binding;
}

export async function loadModel({ connection, model: modelId, thinking: requestedThinking, signal } = {}) {
  const config = chosen(await readConnections(), connection);
  if (!config) throw new ConfigError("请配置模型连接。");
  const modelName = modelId ?? config.model;
  if (!config.models.includes(modelName)) throw new ConfigError("模型未加入当前连接。");
  const apiKey = await secret(config);
  const binding = await bind({ ...config, model: modelName }, apiKey);
  const models = createModels({ credentials: credentialStore(config.id), identity: { attribution: null } });
  models.setProvider(binding.provider);
  let catalogModel = models.getModel(binding.provider.id, modelName);
  if (!catalogModel && binding.provider.refreshModels) {
    await models.refresh({ providers: [binding.provider.id], signal });
    catalogModel = models.getModel(binding.provider.id, modelName);
  }
  if (!catalogModel) throw new ConfigError("该提供方没有配置的模型；自定义模型可使用兼容接口或提供方模块。");
  if (config.auth === "oauth" && (await models.checkAuth(binding.provider.id, { signal }))?.type !== "oauth") {
    throw new ConfigError("请在模型连接设置中完成授权。");
  }
  const model = config.input ? { ...catalogModel, input: config.input } : catalogModel;
  const wanted = requestedThinking ?? config.thinking ?? (model.reasoning ? "medium" : "off");
  if (!supportedThinking.has(wanted)) throw new ConfigError("模型思考程度无效。");
  const thinking = model.reasoning ? wanted : "off";
  const audio = binding.audio?.(model);
  const options = { ...(apiKey ? { apiKey } : {}), ...binding.options };
  return {
    models, model, thinking, options, configurePayload: binding.onPayload, connection: config.id,
    customProvider: Boolean(config.providerModule),
    audioTransport: config.audioTransport ?? "wav",
    audioAuthorized: config.audioListening, profiles: config.perceptionProfiles, transportSupported: Boolean(audio),
    async audioAllowed() {
      const now = chosen(await readConnections(), config.id);
      return now?.audioListening === true && now.models.includes(modelName)
        && (now.input ? now.input.includes("audio") : !config.input)
        && ["provider", "providerModule", "baseUrl", "protocol", "auth", "audioTransport"].every(key => now[key] === config[key])
        && JSON.stringify(now.providerOptions) === JSON.stringify(config.providerOptions);
    },
    attachAudio: config.audioListening === true ? audio : undefined,
  };
}

const available = [...providers.map(provider => ({ id: provider.id, name: provider.name, oauth: Boolean(provider.auth.oauth) })),
  { id: "openai-compatible", name: "OpenAI 兼容", oauth: false }];

async function listConnections(store, signal) {
  const connections = await Promise.all(store.connections.map(async config => {
    const { compat, providerOptions, ...fields } = config;
    const routing = config.provider === "google-vertex" && providerOptions
      ? { providerOptions: { project: providerOptions.project, location: providerOptions.location } }
      : {};
    const present = Object.hasOwn(store.credentials, config.id);
    let configured = present;
    if (!configured && config.auth !== "oauth") {
      if (config.keyEnv) configured = Boolean(process.env[config.keyEnv]);
      else if (config.keyFile) configured = await readFile(config.keyFile, "utf8").then(text => Boolean(text.trim()), () => false);
      else if (config.providerModule || config.provider === "openai-compatible") configured = true;
      else if (resolveProvider(config.provider)) {
        const catalog = createModels();
        catalog.setProvider(resolveProvider(config.provider));
        configured = Boolean(await catalog.checkAuth(config.provider, { signal }).catch(() => undefined));
      }
    }
    return { provider: "", ...fields, ...routing, configured, storedKey: present && config.auth === "api-key" };
  }));
  return { connections, defaultConnection: store.defaultConnection, providers: available };
}

const modelFields = ({ id, name, input, reasoning, contextWindow, maxTokens }) =>
  ({ id, name, input, reasoning, contextWindow, maxTokens });

async function discover(config, signal, enteredKey) {
  const apiKey = enteredKey ?? await secret(config);
  if (config.provider === "openai-compatible" && !config.providerModule) {
    let url;
    try { url = new URL(config.baseUrl); }
    catch { throw new ConfigError("兼容接口需要有效的 baseUrl。"); }
    if (!["http:", "https:"].includes(url.protocol)) throw new ConfigError("baseUrl 需要使用 HTTP 或 HTTPS。");
    url.pathname = url.pathname.replace(/\/+$/, "") + "/models";
    const response = await fetch(url, { redirect: "error", signal: AbortSignal.any([signal, AbortSignal.timeout(20000)].filter(Boolean)),
      headers: apiKey ? { Authorization: `Bearer ${apiKey}` } : {} });
    if (!response.ok) throw new Error(String(response.status));
    const body = await response.json();
    if (!Array.isArray(body.data)) throw new ConfigError("兼容接口没有返回模型列表。");
    return body.data.filter(item => typeof item?.id === "string").map(item => modelFields({
      id: item.id, name: item.name ?? item.id, input: config.input ?? ["text"], reasoning: config.reasoning ?? null,
      contextWindow: item.context_window ?? config.contextWindow ?? null, maxTokens: item.max_tokens ?? config.maxTokens ?? null,
    }));
  }
  const { provider } = await bind(config, apiKey);
  const catalog = createModels({ credentials: credentialStore(config.id) });
  catalog.setProvider(provider);
  const refresh = await catalog.refresh({ providers: [provider.id], signal });
  if (refresh.errors.size && !catalog.getModels(provider.id).length) throw new ConfigError("无法刷新提供方模型列表。");
  const models = await catalog.getAvailable(provider.id, { signal });
  return (models.length ? models : catalog.getModels(provider.id)).map(modelFields);
}

export async function manageConnection(operation, interaction) {
  const { signal } = interaction;
  const store = await readConnections();
  const typed = operation?.connection;
  const id = operation?.id ?? typed?.id;
  const config = chosen(store, id);
  switch (operation?.op) {
    case "list":
      return listConnections(store, signal);
    case "save": {
      const newId = typed?.id ?? randomUUID();
      const updated = await updateConnections(async latest => {
        const index = latest.connections.findIndex(item => item.id === newId);
        const previous = latest.connections[index];
        const next = connectionFields({ ...previous, ...typed }, newId);
        if (previous && !Object.hasOwn(typed, "perceptionProfiles")
          && ["provider", "baseUrl", "providerModule"].some(key => previous[key] !== next[key])) {
          delete next.perceptionProfiles;
        }
        if (next.provider === "openai-compatible" && !next.providerModule) {
          await bind(next);
        } else if (!next.providerModule && !resolveProvider(next.provider)) {
          throw new ConfigError("找不到配置的内置提供方。");
        }
        if (next.auth === "oauth" && !resolveProvider(next.provider)?.auth.oauth) throw new ConfigError("该提供方不支持此授权方式。");
        if (index >= 0) latest.connections[index] = next;
        else latest.connections.push(next);
        if (previous && (previous.auth !== next.auth || previous.provider !== next.provider || previous.baseUrl !== next.baseUrl)) {
          delete latest.credentials[newId];
        }
        if (typeof typed.apiKey === "string" && typed.apiKey.trim() && next.auth === "api-key") {
          latest.credentials[newId] = await protectedCredential({ type: "api_key", key: typed.apiKey.trim() }, signal);
        } else if (typed.clearKey === true) {
          delete latest.credentials[newId];
        }
        if (!latest.defaultConnection || operation.makeDefault) latest.defaultConnection = newId;
        return { write: true };
      }, signal);
      return { ...await listConnections(updated, signal), id: newId };
    }
    case "delete":
    case "set_default": {
      if (!config) throw new ConfigError("未找到模型连接。");
      const updated = await updateConnections(latest => {
        if (!latest.connections.some(item => item.id === config.id)) throw new ConfigError("未找到模型连接。");
        if (operation.op === "set_default") latest.defaultConnection = config.id;
        else {
          latest.connections = latest.connections.filter(item => item.id !== config.id);
          delete latest.credentials[config.id];
          if (latest.defaultConnection === config.id) latest.defaultConnection = latest.connections[0]?.id ?? null;
        }
        return { write: true };
      }, signal);
      return listConnections(updated, signal);
    }
    case "discover": {
      const previous = typed ? (id ? chosen(store, id) : undefined) : config;
      if (!previous && !typed) throw new ConfigError("未找到模型连接。");
      const source = typed ? connectionFields({ ...previous, ...typed,
        model: typed.model || previous?.model || "models" }, previous?.id ?? "discovery") : previous;
      const enteredKey = typeof typed?.apiKey === "string" && typed.apiKey.trim() ? typed.apiKey.trim() : undefined;
      return { id: previous?.id ?? null, models: await discover(source, signal, enteredKey) };
    }
    case "test": {
      if (!config) throw new ConfigError("未找到模型连接。");
      const { models, model, options, configurePayload } = await loadModel({ connection: config.id, model: operation.model, signal });
      const context = { messages: [{ role: "user", content: "Reply OK.", timestamp: Date.now() }] };
      let usage;
      const measurement = observeUsage(model, context, "connection_test", value => { usage = value; });
      const reply = await models.completeSimple(model, context, {
        ...options, signal, maxTokens: Math.min(model.maxTokens, 48), timeoutMs: 20000, maxRetries: 0,
        onPayload: configurePayload, onProviderStreamEvent: measurement.onProviderStreamEvent,
      });
      measurement.finish(reply);
      if (reply.stopReason === "error" || reply.stopReason === "aborted") throw new Error(reply.errorMessage ?? "模型调用失败");
      return { ok: true, id: config.id, model: model.id, usage };
    }
    case "login":
    case "logout": {
      if (!config || config.auth !== "oauth" || config.providerModule) throw new ConfigError("请选择支持授权登录的连接。");
      const provider = resolveProvider(config.provider);
      if (!provider?.auth.oauth) throw new ConfigError("该提供方不支持此授权方式。");
      const catalog = createModels({ credentials: credentialStore(config.id) });
      catalog.setProvider(provider);
      if (operation.op === "login") {
        const deviceId = await updateConnections(latest => {
          const write = typeof latest.deviceId !== "string";
          if (write) latest.deviceId = randomUUID();
          return { write, value: latest.deviceId };
        }, signal);
        await catalog.login(provider.id, "oauth", interaction, { agentName: "BarStride Studio", getDeviceId: () => deviceId });
      } else await catalog.logout(provider.id, { signal });
      return listConnections(await readConnections(), signal);
    }
    default: throw new ConfigError("未知的模型连接操作。");
  }
}
