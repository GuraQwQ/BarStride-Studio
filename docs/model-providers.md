# Model connections

Local editing, rendering, analysis and the demo work without model credentials. Use **Agent → Select model** to choose or add a connection. Check the endpoint, model identifier and input types with the operator of that service.

Source builds read `.barstride/agent.json`. Installed builds use `data/agent.json` under the installation directory. `BARSTRIDE_AGENT_CONFIG` can select another config. Keep it outside source control.

## Text-first configuration

~~~json
{
  "provider": "openai-compatible",
  "baseUrl": "https://api.example.com/v1",
  "model": "replace-with-your-model-id",
  "keyEnv": "BARSTRIDE_MODEL_KEY",
  "input": ["text"],
  "audioListening": false
}
~~~

The endpoint is a placeholder. Replace it and the model ID before connecting. Set the named key through your local credential manager or process environment. Alternatively use `keyFile` for a protected file. Never paste a live credential into a bug report.

## Optional audio

If your endpoint supports Responses, use `"protocol": "responses"`. Only for a verified audio-capable endpoint, set `"input": ["text", "audio"]` and explicitly enable `audioListening`. The model name alone does not establish transport compatibility. Connection-specific audio encoding must match the provider. Check the reported delivery status with a short synthetic clip first.

The repository includes [OpenAI](../agent/provider-openai.mjs) and [Google](../agent/provider-google.mjs) integration code. A custom `providerModule` executes local JavaScript. Load only code you trust. See [privacy](privacy.md).
