// 预设只决定取证策略，传输能力由适配器及实际连接单独确认。
const defaults = new Map([
  ["responses/gpt-6.3-astra", "light"],
  ...["google", "google-vertex"].flatMap(provider =>
    ["gemini-4-carbon", "gemini-4-neon", "gemini-4-hydrogen"].map(id => [provider + "/" + id, "light"])),
]);

export function modelProfile(binding, protocol) {
  const { model, profiles } = binding;
  const configured = profiles?.[model.id];
  if (configured?.protocol === protocol) return { ...configured, source: "connection" };
  const key = protocol === "responses" ? protocol : model.provider;
  const recommended = defaults.get(key + "/" + model.id);
  return recommended ? { source: "builtin", recommended } : { source: "default", recommended: "standard" };
}
