import { spawn } from "node:child_process";
import { audioTransports } from "./audio-transport.mjs";
import { randomUUID } from "node:crypto";
import { mkdir, open, readFile, rename, rm, stat } from "node:fs/promises";
import { dirname, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";

export class ConfigError extends Error {}

const configPath = () => resolve(process.env.BARSTRIDE_AGENT_CONFIG || ".barstride/agent.json");
const connectionId = /^[a-zA-Z0-9_-]{1,100}$/;

export function connectionFields(value, id) {
  if (!value || typeof value !== "object" || typeof id !== "string" ||
      id === "__proto__" || !connectionId.test(id)) throw new ConfigError("模型连接标识无效。");
  if (typeof value.model !== "string" || !value.model.trim() ||
      !(typeof value.provider === "string" && value.provider.trim() ||
        typeof value.providerModule === "string" && value.providerModule.trim())) {
    throw new ConfigError("请填写提供方和默认模型。");
  }
  const model = value.model.trim();
  if (value.audioTransport != null && !audioTransports.includes(value.audioTransport)) {
    throw new ConfigError("请在 Agent 设置中选择支持的音频附件格式。");
  }
  if (value.input != null && (!Array.isArray(value.input) ||
    value.input.some(type => !["text", "image", "audio"].includes(type)))) {
    throw new ConfigError("请填写连接支持的输入类型。");
  }
  if (value.models != null && (!Array.isArray(value.models) || value.models.length > 400 ||
      value.models.some(item => typeof item !== "string" || !item.trim()))) {
    throw new ConfigError("请检查模型列表。最多可填写 400 个模型，名称不能为空。");
  }
  if (value.auth !== undefined && !["api-key", "oauth"].includes(value.auth)) throw new ConfigError("请在 Agent 设置中选择 API 密钥或授权登录。");
  for (const name of ["contextWindow", "maxTokens"]) {
    if (value[name] != null && (!Number.isSafeInteger(value[name]) || value[name] <= 0)) {
      throw new ConfigError("请为上下文窗口和最大输出填写正整数。");
    }
  }
  const result = {
    id, model, models: [...new Set([model, ...(value.models ?? []).map(item => item.trim())])],
    auth: value.auth ?? "api-key", audioListening: value.audioListening === true,
    name: typeof value.name === "string" && value.name.trim() ? value.name.trim() : value.provider || model,
  };
  for (const name of ["provider", "providerModule", "baseUrl", "protocol", "keyEnv", "keyFile", "thinking"]) {
    if (typeof value[name] === "string" && value[name].trim()) result[name] = value[name].trim();
  }
  for (const name of ["input", "reasoning", "contextWindow", "maxTokens", "providerOptions", "compat", "audioTransport"]) {
    if (value[name] != null) result[name] = value[name];
  }
  if (value.perceptionProfiles != null) {
    const profiles = value.perceptionProfiles;
    if (typeof profiles !== "object" || Array.isArray(profiles)) throw new ConfigError("模型感知档案格式无效。");
    result.perceptionProfiles = Object.fromEntries(Object.entries(profiles).map(([id, profile]) => {
      if (!id.trim() || typeof profile?.protocol !== "string" || !profile.protocol.trim()
        || !["light", "standard", "enhanced"].includes(profile.recommended)) {
        throw new ConfigError("模型感知档案需要协议和有效的推荐档位。");
      }
      const { protocol, recommended, benchmark } = profile;
      const entry = { protocol: protocol.trim(), recommended };
      if (benchmark != null) {
        const { suite, correct, total } = benchmark;
        if (typeof suite !== "string" || !suite.trim() || !Number.isSafeInteger(total) || total <= 0
          || !Number.isSafeInteger(correct) || correct < 0 || correct > total) {
          throw new ConfigError("感知基准需要测试集名称、答对数和正整数总题数。");
        }
        entry.benchmark = { suite: suite.trim(), correct, total };
      }
      return [id, entry];
    }));
  }
  return result;
}

export async function readConnections(path = configPath()) {
  let text;
  try { text = await readFile(path, "utf8"); }
  catch (error) {
    if (error.code !== "ENOENT") throw new ConfigError("无法读取模型连接配置。");
    return { version: 1, connections: [], defaultConnection: null, credentials: {} };
  }
  let raw;
  try { raw = JSON.parse(text.replace(/^\uFEFF/, "")); }
  catch { throw new ConfigError("无法解析模型连接配置。"); }
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) throw new ConfigError("模型连接配置格式无效。");
  const { node } = raw;
  if (Array.isArray(raw.connections)) {
    if (raw.version !== 1) throw new ConfigError("此版本无法读取模型连接配置。");
    const connections = raw.connections.map(item => connectionFields(item, item?.id ?? ""));
    if (new Set(connections.map(item => item.id)).size !== connections.length) throw new ConfigError("模型连接标识重复。");
    return { version: 1, node, connections, deviceId: raw.deviceId,
      defaultConnection: connections.some(item => item.id === raw.defaultConnection) ? raw.defaultConnection : connections[0]?.id ?? null,
      credentials: Object.assign(Object.create(null), raw.credentials ?? {}) };
  }
  if (raw.model === undefined && raw.provider === undefined && raw.providerModule === undefined) {
    return { version: 1, node, connections: [], defaultConnection: null, credentials: {}, legacy: true };
  }
  const connection = connectionFields(raw, "default");
  return { version: 1, node, connections: [connection], defaultConnection: connection.id, credentials: {}, legacy: true };
}

function processAlive(pid) {
  if (!Number.isSafeInteger(pid) || pid <= 0) return false;
  try { process.kill(pid, 0); return true; }
  catch (error) { return error.code !== "ESRCH"; }
}

// 桌面、CLI 和设置进程共用配置，OAuth 刷新和保存必须读取同一份最新凭据。
export async function updateConnections(edit, signal) {
  const path = configPath();
  await mkdir(dirname(path), { recursive: true });
  const lock = path + ".lock";
  const started = Date.now();
  let acquired;
  while (!acquired) {
    signal?.throwIfAborted();
    try { acquired = await open(lock, "wx"); }
    catch (error) {
      if (error.code !== "EEXIST") throw error;
      let owner = "";
      let age = 0;
      try {
        owner = await readFile(lock, "utf8");
        age = Date.now() - (await stat(lock)).mtimeMs;
      } catch (error) { if (error.code === "ENOENT") continue; throw error; }
      if (owner ? !processAlive(Number(owner)) : age > 30000) {
        // 仅删除已确认退出的实例持有的锁，正在建立文件的实例稍后再检查。
        if (await readFile(lock, "utf8").catch(() => null) === owner) await rm(lock, { force: true });
        continue;
      }
      if (Date.now() - started > 30000) throw new ConfigError("模型连接正在保存，请稍后重试。");
      await delay(45, undefined, { signal });
    }
  }
  let scratch;
  try {
    await acquired.writeFile(String(process.pid), "utf8");
    await acquired.close();
    const config = await readConnections(path);
    delete config.legacy;
    const outcome = await edit(config);
    signal?.throwIfAborted();
    if (outcome?.write) {
      scratch = path + "." + randomUUID() + ".tmp";
      const output = await open(scratch, "wx", 0o600);
      try {
        await output.writeFile(JSON.stringify(config, null, 2) + "\n", "utf8");
        await output.sync();
      } finally { await output.close(); }
      await rename(scratch, path);
      scratch = undefined;
    }
    return outcome && Object.hasOwn(outcome, "value") ? outcome.value : config;
  } finally {
    await acquired.close().catch(() => {});
    if (scratch) await rm(scratch, { force: true }).catch(() => {});
    await rm(lock, { force: true });
  }
}

function dpapi(value, encrypt, signal) {
  if (process.platform !== "win32") throw new ConfigError("保存凭据需要 Windows 当前用户保护存储。");
  signal?.throwIfAborted();
  const method = encrypt ? "Protect" : "Unprotect";
  const script =
    "$ErrorActionPreference='Stop'; Add-Type -AssemblyName System.Security; " +
    "$raw=[Convert]::FromBase64String([Console]::In.ReadToEnd()); " +
    `$result=[Security.Cryptography.ProtectedData]::${method}($raw,$null,[Security.Cryptography.DataProtectionScope]::CurrentUser); ` +
    "[Console]::Out.Write([Convert]::ToBase64String($result))";
  return new Promise((resolve, reject) => {
    const executable = process.env.SystemRoot
      ? resolvePowerShell(process.env.SystemRoot)
      : "powershell.exe";
    const child = spawn(executable, ["-NoProfile", "-NonInteractive", "-EncodedCommand",
      Buffer.from(script, "utf16le").toString("base64")], { windowsHide: true, signal, stdio: ["pipe", "pipe", "ignore"] });
    const fail = () => reject(new ConfigError("无法使用 Windows 当前用户保护存储。"));
    let output = "";
    child.once("error", fail);
    child.stdin.on("error", fail);
    child.stdout.setEncoding("ascii");
    child.stdout.on("data", chunk => { output += chunk; });
    child.once("close", code => code === 0 && output ? resolve(output) : fail());
    child.stdin.end(value, "ascii");
  });
}

const resolvePowerShell = root => resolve(root, "System32/WindowsPowerShell/v1.0/powershell.exe");

export async function protectedCredential(credential, signal) {
  return dpapi(Buffer.from(JSON.stringify(credential), "utf8").toString("base64"), true, signal);
}

export function credentialStore(connectionId) {
  const read = async (config, signal) => {
    const stored = Object.hasOwn(config.credentials, connectionId) && config.credentials[connectionId];
    if (!stored) return undefined;
    if (typeof stored !== "string") throw new ConfigError("保存的模型凭据格式无效。");
    const clear = await dpapi(stored, false, signal);
    try { return JSON.parse(Buffer.from(clear, "base64").toString("utf8")); }
    catch { throw new ConfigError("保存的模型凭据格式无效。"); }
  };
  return {
    read: async (_, options) => read(await readConnections(), options?.signal),
    list: async () => {
      const config = await readConnections();
      return config.connections.filter(item => item.id === connectionId && Object.hasOwn(config.credentials, connectionId))
        .map(item => ({ providerId: item.provider, type: item.auth === "oauth" ? "oauth" : "api_key" }));
    },
    modify: async (_, change, options) => updateConnections(async config => {
      const current = await read(config, options?.signal);
      const next = await change(current);
      if (!next || next === current) return { value: current };
      if (!config.connections.some(item => item.id === connectionId)) throw new ConfigError("模型连接已移除。");
      config.credentials[connectionId] = await protectedCredential(next, options?.signal);
      return { write: true, value: next };
    }, options?.signal),
    delete: async (_, options) => updateConnections(config => {
      const write = Object.hasOwn(config.credentials, connectionId);
      delete config.credentials[connectionId];
      return { write };
    }, options?.signal),
  };
}
