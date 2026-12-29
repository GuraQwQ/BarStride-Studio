export type Library = {
  banks:{id:string;name:string}[];
  items:{id:string;name:string;path:string;bytes:number}[];
  total:number;
  next_offset:number|null;
  analysis:{
    sample_rate:number;channels:number;wav:string;preview_seconds:number;
    source_bpm:number|null;estimated_bpm:number|null;tagged_bpm:number|null;source_key:string|null;source_key_origin:'input'|'filename'|'unknown';
    target_bpm:number;target_key:string;tempo_ratio:number|null;semitones:number|null;
  }|null;
};

// 只改内存中 PCM 试听副本的采样率，再由播放器保音高变速，节奏和移调独立。
export function previewAudio(info:NonNullable<Library['analysis']>,sync:boolean) {
  const bytes=Uint8Array.from(atob(info.wav),s=>s.charCodeAt(0));
  const wav=new DataView(bytes.buffer);
  const rate=Math.round(info.sample_rate*2**((sync?info.semitones??0:0)/12));
  wav.setUint32(24,rate,true);
  wav.setUint32(28,rate*info.channels*2,true);
  const factor=rate/info.sample_rate;
  const url=URL.createObjectURL(new Blob([bytes],{type:'audio/wav'}));
  const audio=new Audio(url);
  audio.preservesPitch=true;
  audio.volume=.65;
  return {audio,url,factor,bpm:sync?info.source_bpm:null};
}
