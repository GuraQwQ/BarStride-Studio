// 普通试听与匿名审查共用传输编码。格式选择不改变发送权限、端点和附件数量。
export const audioTransports = ["wav", "typed-wav", "pcm16", "nested"];

export function audioPart(data, encoding = "wav") {
  if (encoding === "nested") return { type: "input_audio", input_audio: { format: "wav", data } };
  if (encoding === "pcm16") {
    const wav = Buffer.from(data, "base64");
    const channels = wav.length >= 44 ? wav.readUInt16LE(22) : 0;
    if (![1, 2].includes(channels) || wav.toString("ascii", 0, 4) !== "RIFF"
      || wav.toString("ascii", 8, 16) !== "WAVEfmt " || wav.readUInt32LE(16) !== 16
      || wav.readUInt16LE(20) !== 1 || wav.readUInt16LE(34) !== 16
      || wav.toString("ascii", 36, 40) !== "data" || wav.readUInt32LE(40) !== wav.length - 44
      || (wav.length - 44) % (2 * channels)) throw new Error("试听 WAV 格式不支持 PCM16 传输");
    const sample_rate = wav.readUInt32LE(24);
    if (sample_rate < 8000 || sample_rate > 48000) throw new Error("试听采样率超出 PCM16 范围");
    const mono = Buffer.alloc((wav.length - 44) / channels);
    for (let offset = 0; offset < mono.length; offset += 2) {
      const index = 44 + offset * channels;
      const left = wav.readInt16LE(index);
      mono.writeInt16LE(channels === 1 ? left : Math.trunc((left + wav.readInt16LE(index + 2)) / 2), offset);
    }
    return { type: "input_audio", audio_url: "data:audio/pcm;base64," + mono.toString("base64"),
      format: { type: "audio/pcm", sample_rate } };
  }
  const part = { type: "input_audio", audio_url: "data:audio/wav;base64," + data };
  if (encoding === "typed-wav") part.format = { type: "audio/wav" };
  return part;
}
