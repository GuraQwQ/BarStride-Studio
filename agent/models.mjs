// CPU 推理接口与权重一同固定。升级时重新核对输出维度、分轨顺序、授权和文件摘要。
import { createHash } from 'node:crypto';

const ort = 'https://unpkg.com/onnxruntime-node@1.22.0/bin/napi-v6/win32/x64/';
const microsoft = 'https://raw.githubusercontent.com/microsoft/onnxruntime/v1.22.0/';
const spotify = 'https://raw.githubusercontent.com/spotify/basic-pitch/fa5997af0a8210982619003269994a1be25eddf3/';
const file = (path, url, bytes, sha256) => ({path, url, bytes, sha256});
const pianoNotice = Buffer.from(`High-resolution Piano Transcription with Pedals by Regressing Onsets and Offsets Times
Qiuqiang Kong, Bochen Li, Xuchen Song, Yuan Wan, Yuxuan Wang (2020)
https://arxiv.org/abs/2010.01815
原始权重由 Qiuqiang Kong 发布，按 CC BY 4.0 许可使用，不提供担保。
https://doi.org/10.5281/zenodo.4034264
https://creativecommons.org/licenses/by/4.0/
权重副本 https://huggingface.co/Genius-Society/piano_trans
stelee 将权重转换为 ONNX，模型卡标注 MIT。BarStride 直接下载该转换版，未修改权重。
https://huggingface.co/stelee/piano-transcription-onnx/tree/24c14424609da2cc2c4b16d051365904327dd242
解码参考 Qiuqiang Kong 的 piano_transcription_inference，MIT 许可见 PianoCRNN-MIT.txt。
https://github.com/qiuqiangkong/piano_transcription_inference
`);
const runtime = [
  file('onnxruntime.dll', ort+'onnxruntime.dll', 21296680, 'ba2a8a791133d97d6a80da393815565709dd6936f457bc00d8ce4c707873e3a6'),
  file('onnxruntime_binding.node', ort+'onnxruntime_binding.node', 294448, '93ef9b1ad9d7297ea0a61e8c06d2d58c13df4a4e8b82acef63e454bd0feac0cb'),
  file('MIT.txt', microsoft+'LICENSE', 1073, '2f07c72751aed99790b8a4869cf2311df85a860b22ded05fa22803587a48922c'),
  file('NOTICE.txt', microsoft+'ThirdPartyNotices.txt', 326866, 'e9e90971a8e75a9a8ac0c6412e29c1202d079998389915aa485f46c816c3b4cc'),
];
export const models = [
  {id:'basic-pitch', name:'Basic Pitch', version:'2022.1', detail:'多音高转录 · 本地 CPU · Apache-2.0', files:[
    file('nmp.onnx', spotify+'basic_pitch/saved_models/icassp_2022/nmp.onnx',230444,'2c3c1d144bfa61ad236e92e169c13535c880469a12a047d4e73451f2c059a0ec'),
    file('BasicPitch.txt', spotify+'LICENSE',11384,'929c910bae2152fa87199a5d0660e09263419b7eee6d4b301d05ee2aaf211c37'),
  ]},
  {id:'piano-crnn', name:'Piano CRNN', version:'2026.6', detail:'钢琴起止音与延音踏板 · 本地 CPU · Qiuqiang Kong 等 · CC BY 4.0 / MIT', files:[
    file('piano_crnn.onnx','https://huggingface.co/stelee/piano-transcription-onnx/resolve/24c14424609da2cc2c4b16d051365904327dd242/piano_crnn.onnx',154206740,'743cf9fc88d1c24e5d4cc7a47ba55abd5c52c8623274355d79a981955fbbea99'),
    file('PianoCRNN-MIT.txt','https://raw.githubusercontent.com/qiuqiangkong/piano_transcription_inference/566057930a8423aa31b91296e7002c513269446d/LICENSE',1070,'3e34153b2e7902bf0ba1d2c010678b7addf9a7ba0fc6e09fce862f183f78b37d'),
    {path:'PianoCRNN.txt', data:pianoNotice, bytes:pianoNotice.length, sha256:createHash('sha256').update(pianoNotice).digest('hex')},
  ]},
  {id:'demucs', name:'HTDemucs 6s', version:'4.0.1', detail:'六声部音源分离 · 本地 CPU · MIT', files:[
    file('htdemucs_6s.onnx','https://huggingface.co/smank/htdemucs-onnx/resolve/fb1fd25aa6260c253d86bbb4aa26b73aebc79f10/htdemucs_6s.onnx',246034354,'82cd0479a55b6b4018b948c0bb620975f8cdc75f682f40ad1357d5eb834b438e'),
    file('Demucs.txt','https://raw.githubusercontent.com/facebookresearch/demucs/e976d93ecc3865e5757426930257e200846a520a/LICENSE',1087,'cf9b17822d1fcd4ff32ccbe14183386fb3adf6f2ff92dc184130823f7fc28173'),
  ]},
].map(p => ({...p, model:true, files:[...p.files,...runtime.map(f=>({...f,runtime:true}))]}));
