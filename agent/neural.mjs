// 仅处理 Rust 写入的临时 PCM，不读取工程或连接配置。按固定的 ONNX Runtime 1.22 CPU 接口运行。
import { createRequire } from 'node:module';
import { join } from 'node:path';
import { readFileSync, writeFileSync, statSync, lstatSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { models } from './models.mjs';

const [id, root, work, rateArg] = process.argv.slice(2);
const rate = Number(rateArg);
const pack = models.find(p=>p.id===id);
const path = f => join(root,f.path);
function check(ok,msg) { if(!ok) throw Error(msg); }
class Tensor {
  constructor(type,data,dims) { Object.assign(this,{type,data,dims,location:'cpu'}); }
}
function session() {
  check(pack && Number.isInteger(rate) && rate>=8000 && rate<=384000,'无效模型或采样率');
  check(!lstatSync(root).isSymbolicLink(),'模型目录不支持符号链接，请改用本地真实路径。');
  for (const f of pack.files) {
    const name = path(f);
    check(lstatSync(name).isFile() && statSync(name).size===f.bytes &&
      createHash('sha256').update(readFileSync(name)).digest('hex')===f.sha256,
      '资源校验失败，请在「设置 → 资源下载」中修复以下音色或模型。\n'+pack.name);
  }
  const ort = createRequire(import.meta.url)(join(root,'onnxruntime_binding.node'));
  ort.initOrtOnce(3,Tensor);
  const s = new ort.InferenceSession();
  s.loadModel(path(pack.files[0]),{intraOpNumThreads:4, interOpNumThreads:1});
  return s;
}
function read(name) {
  const buf = readFileSync(join(work,name));
  return new Float32Array(buf.buffer,buf.byteOffset,buf.length/4);
}
// 预计算窗化低通核，44.1/48 kHz 等有理数转换逐相位复用。
function convert(input,from,to,len=Math.round(input.length*to/from)) {
  if(from===to && len===input.length) return input;
  const out=new Float32Array(len), kernels=new Map();
  const cut=Math.min(1,to/from), n=Math.ceil(8/cut);
  for(let i=0;i<len;i++){
    const j=Math.floor(i*from/to), phase=i*from%to;
    let k=kernels.get(phase);
    if(!k){
      k=new Float32Array(2*n);
      for(let h=0;h<k.length;h++){
        const x=h-n+1-phase/to, a=Math.PI*x*cut;
        k[h]=cut*(a===0?1:Math.sin(a)/a)*(0.5+0.5*Math.cos(Math.PI*x/n));
      }
      if(kernels.size<2048) kernels.set(phase,k);
    }
    let y=0;
    for(let h=0;h<k.length;h++) y+=(input[j+h-n+1]??0)*k[h];
    out[i]=y;
  }
  return out;
}
function demix(s,input){
  const mono=convert(input,rate,44100);
  const side=convert(read('side'),rate,44100);
  const n=343980, fade=44100, hop=n-fade;
  check(!side.length || side.length===mono.length,'左右声道时长不符');
  const layers=Array.from({length:6},()=>new Float32Array(mono.length));
  const sides=side.length ? layers.map(()=>new Float32Array(mono.length)) : [];
  const audio=new Float32Array(2*n);
  for(let pos=0;pos<mono.length;pos+=hop){
    const count=Math.min(n,mono.length-pos), last=pos+count===mono.length;
    audio.fill(0);
    for(let i=0;i<count;i++){
      const m=mono[pos+i], d=side[pos+i]||0;
      audio[i]=m-d; audio[n+i]=m+d;
    }
    const {sources}=s.run({mix:new Tensor('float32',audio,[1,2,n])},{sources:null},{});
    check(sources.dims.join()==='1,6,2,'+n,'分离输出规格异常');
    for(let c=0;c<6;c++){
      const base=c*2*n;
      for(let i=0;i<count;i++){
        const l=sources.data[base+i], r=sources.data[base+n+i];
        const weight=pos>0 && i<fade ? i/fade : !last && i>=hop ? (n-i)/fade : 1;
        layers[c][pos+i]+=(l+r)*0.5*weight;
        if(side.length) sides[c][pos+i]+=(r-l)*0.5*weight;
      }
    }
    if(last) break;
  }
  for(const [i,x] of layers.entries()){
    writeFileSync(join(work,'stem'+i),convert(x,44100,rate,input.length));
    if(side.length) writeFileSync(join(work,'side'+i),convert(sides[i],44100,rate,input.length));
  }
}
function transcribe(s,input){
  const mono=convert(input,rate,22050);
  const active=Array(88).fill(null), notes=[];
  function end(p,at){
    const a=active[p];
    if(!a) return;
    const stop=Math.min(at,mono.length/22050);
    if(stop-a.start_s>=0.058) notes.push({start_s:a.start_s,end_s:stop,pitch:p+21,
       confidence:a.sum/a.count,velocity:Math.round(35+85*Math.min(1,a.peak)),onset:a.onset});
    active[p]=null;
  }
  // 每次保留中部 140 帧，步长严格为 140×256 个采样，避免按模型整窗长度累积时差。
  const frame=new Float32Array(43844);
  const name='StatefulPartitionedCall:';
  for(let pos=0;pos<mono.length;pos+=140*256){
    frame.fill(0);
    const src=pos-16*256;
    frame.set(mono.subarray(Math.max(0,src),src+frame.length),Math.max(0,-src));
    const o=s.run({'serving_default_input_2:0':new Tensor('float32',frame,[1,43844,1])},
                  {[name+1]:null,[name+2]:null},{});
    const pitch=o[name+1].data, onset=o[name+2].data;
    check(pitch.length===88*172 && onset.length===pitch.length,'转录输出规格异常');
    for(let t=16;t<156;t++){
      const at=(pos+(t-16)*256)/22050;
      for(let p=0;p<88;p++){
        const i=t*88+p,f=pitch[i],b=onset[i];
        const attack=b>=0.5 && b>=onset[i-88] && b>onset[i+88];
        let a=active[p];
        if(a && attack && at-a.start_s>=0.065){ end(p,at); a=null; }
        if(!a && ((attack && Math.max(f,pitch[i+88])>=0.3) || f>=0.55))
          a=active[p]={start_s:at,sum:0,count:0,peak:0,onset:b,rest:0};
        if(!a) continue;
        if(f<0.3 && ++a.rest>=3){ end(p,at-2*256/22050); continue; }
        if(f>=0.3) a.rest=0;
        a.peak=Math.max(a.peak,f); a.sum+=f; a.count++;
      }
    }
  }
  for(let p=0;p<88;p++) end(p,mono.length/22050);
  writeFileSync(join(work,'notes.json'),JSON.stringify(notes.sort((a,b)=>a.start_s-b.start_s||a.pitch-b.pitch)));
}
try {
  const s=session();
  try { (id==='demucs'?demix:transcribe)(s,read('audio')); } finally { s.dispose(); }
} catch(e) { console.error(String(e.message).slice(0,400)); process.exitCode=1; }
