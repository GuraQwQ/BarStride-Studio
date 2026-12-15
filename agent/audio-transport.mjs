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
    let l2 = 0, r2 = 0, m2 = 0;
    for (let offset = 0; offset < mono.length; offset += 2) {
      const index = 44 + offset * channels;
      const left = wav.readInt16LE(index);
      const right = channels === 1 ? left : wav.readInt16LE(index + 2);
      const mid = (left + right) / 2;
      l2 += left * left;
      r2 += right * right;
      m2 += mid * mid;
      mono.writeInt16LE(Math.trunc(mid), offset);
    }
    // 仅限单声道传输。整段下混损失超过约 12 dB 时保留能量较大的原声道。
    if (channels === 2 && m2 * 32 < l2 + r2) {
      const channel = l2 >= r2 ? 0 : 2;
      for (let i = 0; i < mono.length; i += 2) {
        mono.writeInt16LE(wav.readInt16LE(44 + 2 * i + channel), i);
      }
    }
    return { type: "input_audio", audio_url: "data:audio/pcm;base64," + mono.toString("base64"),
      format: { type: "audio/pcm", sample_rate } };
  }
  const part = { type: "input_audio", audio_url: "data:audio/wav;base64," + data };
  if (encoding === "typed-wav") part.format = { type: "audio/wav" };
  return part;
}

// 只接受答卷自身的结构化结论。传输成功和听感是否正确分别记录。
export function reviewJudgment(text, encoding) {
  const uncertain = { status: "insufficient_evidence" };
  if (typeof text !== "string") return uncertain;
  if (/^(未收到|没有收到|no audio|not received)[。.!]?$/i.test(text.trim())) return { status: "not_received" };
  let answer;
  try { answer = JSON.parse(text); } catch { return uncertain; }
  if (answer?.status === "not_received") return { status: "not_received" };
  if (!["indistinguishable", "distinguishable"].includes(answer?.status)) return uncertain;
  const { status, judgment, at_s } = answer;
  if (typeof judgment !== "string" || !judgment.trim() || judgment.length > 4000
      || (at_s != null && (!Number.isFinite(at_s) || at_s < 0))) return uncertain;
  if (/(未收到|没有收到|附件缺失|未提供音频|无法播放|证据不足|no (audio|attachment)|cannot hear|could not access|n['’]ai pas reçu)/i.test(judgment)) return uncertain;
  if (status === "distinguishable" && /无法区分|听不出|indistinguishable|no difference/i.test(judgment)) return uncertain;
  if (encoding === "pcm16" && /声像|左[右侧声]|右[侧声]|立体声|\b(left|right|pan|stereo)\b/i.test(judgment)) return uncertain;
  return { status, judgment: judgment.trim(), at_s };
}
