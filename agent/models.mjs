// CPU 推理接口与权重一同固定。升级时重新核对输出维度、分轨顺序、授权和文件摘要。
const ort = 'https://unpkg.com/onnxruntime-node@1.22.0/bin/napi-v6/win32/x64/';
const microsoft = 'https://raw.githubusercontent.com/microsoft/onnxruntime/v1.22.0/';
const spotify = 'https://raw.githubusercontent.com/spotify/basic-pitch/fa5997af0a8210982619003269994a1be25eddf3/';
const file = (path, url, bytes, sha256) => ({path, url, bytes, sha256});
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
  {id:'demucs', name:'HTDemucs 6s', version:'4.0.1', detail:'六声部音源分离 · 本地 CPU · MIT', files:[
    file('htdemucs_6s.onnx','https://huggingface.co/smank/htdemucs-onnx/resolve/fb1fd25aa6260c253d86bbb4aa26b73aebc79f10/htdemucs_6s.onnx',246034354,'82cd0479a55b6b4018b948c0bb620975f8cdc75f682f40ad1357d5eb834b438e'),
    file('Demucs.txt','https://raw.githubusercontent.com/facebookresearch/demucs/e976d93ecc3865e5757426930257e200846a520a/LICENSE',1087,'cf9b17822d1fcd4ff32ccbe14183386fb3adf6f2ff92dc184130823f7fc28173'),
  ]},
].map(p => ({...p, model:true, files:[...p.files,...runtime.map(f=>({...f,runtime:true}))]}));
