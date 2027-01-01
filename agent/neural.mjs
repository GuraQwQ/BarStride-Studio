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
  const options={intraOpNumThreads:4, interOpNumThreads:1};
  // 此图的 MatMul 与批归一化融合会把三维输入送入二维 Gemm。
  if(id==='piano-crnn') options.graphOptimizationLevel='disabled';
  s.loadModel(path(pack.files[0]),options);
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
// 峰值两侧须单调，按邻帧斜率插值到 10 ms 帧之间。
function peakShift(y,j,stride,n,threshold){
  if(y[j]<threshold) return;
  for(let d=0;d<n;d++){
    if(y[j+d*stride]<y[j+(d+1)*stride] || y[j-d*stride]<y[j-(d+1)*stride]) return;
  }
  const l=y[j-stride],r=y[j+stride];
  return (r-l)/Math.max(1e-8,2*(y[j]-Math.min(l,r)));
}

// 只对同时八度和疑似重击检查 80 ms 窗内的分音，避免把拍频起伏当作第二次触键。
function partials(x,at,pitch,count){
  const start=Math.round(at*16000), n=1280, hz=440*2**((pitch-69)/12);
  return Array.from({length:count},(_,k)=>{
    const f=hz*(k+1);
    if(f>=8000) return 0;
    const c=2*Math.cos(2*Math.PI*f/16000);
    let a=0,b=0;
    for(let i=0;i<n;i++){
      const v=(x[start+i]??0)*(1-Math.cos(2*Math.PI*i/n))+c*a-b;
      b=a; a=v;
    }
    return Math.sqrt(Math.max(0,a*a+b*b-c*a*b));
  });
}

function piano(s,input){
  check(input.length<=32*rate,'钢琴分析单窗最多 32 秒');
  const x=convert(input,rate,16000), duration=input.length/rate;
  const notes=[], carried=[], pedals=[], active=Array(88).fill(null), audio=new Float32Array(160000);
  const reserve=new Set(), short=[];
  const outputs={reg_onset:null,reg_offset:null,frame:null,velocity:null,
    pedal_onset:null,pedal_offset:null,pedal_frame:null};
  let down=null, release=null, pedalOn=0, wasHeld=false;
  function end(p,at){
    const a=active[p];
    if(!a) return;
    // 止音峰若更靠近起音，改用持续帧消失或下一次同键起音的时刻。
    const stop=a.stop>(a.start_s+at)/2 ? Math.min(a.stop,at) : at;
    const length=stop-a.start_s;
    if(length>=.03 || length>=.015 && a.strong){
      const note={pitch:p+21,start_s:a.start_s,end_s:stop,
        velocity:a.velocity,confidence:a.onset,onset:a.onset,carry_in:a.carry_in};
      if(length>=.03) (a.carry_in?carried:notes).push(note);
      if(a.strong){
        reserve.add(note);
        if(length<.03) short[p]=note;
      }
    }
    active[p]=null;
  }
  // 每个 10 秒窗保留中间 5 秒，跨窗保留按键与踏板状态。
  for(let pos=0;pos<x.length;pos+=80000){
    const from=pos-40000;
    audio.fill(0);
    audio.set(x.subarray(Math.max(0,from),from+audio.length),Math.max(0,-from));
    const o=s.run({audio:new Tensor('float32',audio,[1,160000])},outputs,{});
    for(const k of Object.keys(outputs)){
      check(o[k].dims.join()===('1,1001,'+(k.startsWith('pedal')?1:88)) &&
        o[k].data.every(v=>v>=0 && v<=1),'钢琴模型输出异常');
    }
    for(let t=250;t<750;t++){
      const at=(from+t*160)/16000;
      if(at>=duration) break;
      const held=o.pedal_frame.data[t]>.5;
      if(held && !wasHeld && down==null){
        down=at;
        pedalOn=Math.max(...o.pedal_onset.data.subarray(t-10,t+11));
      }
      wasHeld=held;
      if(held) release=null;
      else release??=at;
      const up=peakShift(o.pedal_offset.data,t,1,4,.2);
      if(down!=null && (up!=null || release!=null && at-release>=.1)){
        const stop=up!=null ? Math.min(duration,at+up/100) : release;
        if(stop>down) pedals.push([down,stop,pedalOn]);
        down=null;
      }
      for(let p=0;p<88;p++){
        const j=t*88+p;
        const shift=peakShift(o.reg_onset.data,j,88,2,.5);
        if(shift!=null){
          const start_s=Math.max(0,at+shift/100);
          end(p,Math.min(duration,start_s));
          // 接缝两侧可能命中同一个峰，不把被后峰截断的前帧当成独立短音。
          if(short[p] && start_s-short[p].start_s<.03) reserve.delete(short[p]);
          // 同时八度容易混入泛音。较弱的起音还需 40 ms 内有明确的持续帧。
          const onset=o.reg_onset.data[j];
          const strong=onset>=.85 || onset>=.7 && [0,1,2,3,4].some(k=>o.frame.data[j+88*k]>=.98);
          active[p]={start_s,onset,strong,velocity:Math.max(1,Math.round(127*o.velocity.data[j]))};
        }else if(at===0 && o.frame.data[j]>.1){
          // 左边界只有持续帧，不参加重击和八度筛选，只能续接上一块的真实起音。
          active[p]={start_s:0,onset:0,velocity:Math.max(1,Math.round(127*o.velocity.data[j])),carry_in:true};
        }else if(active[p]){
          const off=peakShift(o.reg_offset.data,j,88,4,.3);
          if(off!=null) active[p].stop??=at+off/100;
          if(o.frame.data[j]<=.1) end(p,at);
        }
      }
    }
  }
  for(let p=0;p<88;p++) end(p,duration);
  if(down!=null) pedals.push([down,duration,pedalOn]);
  notes.sort((a,b)=>a.start_s-b.start_s||a.pitch-b.pitch);
  const out=[], last=[];
  const brief=[...reserve].filter(a=>a.end_s-a.start_s<.03);
  const lowerOctave=(a,b)=>b.pitch===a.pitch-12 && Math.abs(b.start_s-a.start_s)<.018;
  function lacksHarmonics(a){
    const [f1,f2,f3,f4,,f6,,f8]=partials(x,a.start_s,a.pitch-12,8);
    return f2+f4+f6+f8<=.05*(f1+f3);
  }
  let first=0;
  for(const a of notes){
    const {pitch,start_s}=a;
    // 强断奏也可能是长音误判的低八度，不能因它先松键而忽略它。
    if(brief.some(b=>lowerOctave(a,b)) && lacksHarmonics(a)){
      reserve.delete(a);
      continue;
    }
    const prev=last[pitch];
    if(prev && start_s-prev.end_s<.05 && a.onset<prev.onset-.04){
      // 上方八度触键会抬高偶次分音，低音重击还应有奇次分音的上升。
      const before=partials(x,start_s-.08,pitch,4), after=partials(x,start_s,pitch,4);
      const level=amps=>amps.reduce((u,v)=>u+v);
      if(level(after)<1.05*level(before) || after[0]+after[2]<1.1*(before[0]+before[2])){
        prev.end_s=a.end_s;
        reserve.delete(a);
        continue;
      }
    }
    while(notes[first].start_s<=start_s-.018) first++;
    let lower=0,upper=0;
    for(let j=first;j<notes.length && notes[j].start_s<start_s+.018;j++){
      if(notes[j].pitch===pitch-12) lower=notes[j].onset;
      if(notes[j].pitch===pitch+12) upper=notes[j].onset;
    }
    if(Math.max(lower,upper)>a.onset+.18) continue;
    if(lower>a.onset-.08){
      const [f1,f2,f3,f4,,f6,,f8]=partials(x,start_s,pitch-12,8);
      if(f2<1.3*f1 && f4+f6+f8<.6*(f1+f3)) continue;
    }
    last[pitch]=a;
    out.push(a);
    reserve.delete(a);
  }
  // 权重的止音目标已含踏板延音，只附踏板证据，不重复延长音符。
  for(const [d,u,strength] of pedals){
    const held=out.filter(a=>d<a.end_s && u>a.start_s && a.end_s-u<=.1 && a.pedal_start_s==null);
    // 单次松键也会触发踏板帧，弱踏板信号需跨不同起音才采信。
    if(strength<.5 && (!held.length || held.at(-1).start_s-held[0].start_s<.06)) continue;
    for(const a of carried) if(d<a.end_s && a.end_s-u<=.1 && a.pedal_start_s==null) held.push(a);
    for(const a of reserve) if(d<a.end_s && u>a.start_s && a.end_s-u<=.1 && a.pedal_start_s==null) held.push(a);
    for(const a of held){a.pedal_start_s=d; a.pedal_end_s=u;}
  }
  // 实录的断奏和同击八度也会被分音筛选误删。模板校准后再决定是否采信。
  for(const a of [...reserve].sort((a,b)=>a.pitch-b.pitch)){
    // 包括跨窗短音在内的所有候补键都要排除无对应分音的高八度。
    if(out.some(b=>lowerOctave(a,b)) && lacksHarmonics(a)) continue;
    out.push({...a,reserve:true});
  }
  out.push(...carried);
  // 左边界可能看不到踩踏峰。独立保留抬踏时间，只供已有踏板证据续接。
  if(out.length && pedals[0]?.[0]===0) out[0].pedal_tail_s=pedals[0][1];
  return out;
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
  return notes.sort((a,b)=>a.start_s-b.start_s||a.pitch-b.pitch);
}
try {
  const s=session();
  try {
    const input=read('audio');
    if(id==='demucs') demix(s,input);
    else writeFileSync(join(work,'notes.json'),JSON.stringify((id==='piano-crnn'?piano:transcribe)(s,input)));
  } finally { s.dispose(); }
} catch(e) { console.error(String(e.message).slice(0,400)); process.exitCode=1; }
