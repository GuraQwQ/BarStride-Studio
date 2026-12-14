// 只在新建的演示工程里编辑，不读取外部工程或连接模型。
import { spawn } from 'node:child_process';
import { mkdtempSync, mkdirSync } from 'node:fs';
import { resolve, join } from 'node:path';
import { createInterface } from 'node:readline';
import assert from 'node:assert/strict';

const cache = resolve('.barstride');
mkdirSync(cache, {recursive: true});
const folder = mkdtempSync(join(cache, 'demo-'));
const project = join(folder, 'Night Keys.bar');
const cli = spawn(resolve(process.argv[2] || '.barstride/cli/barstride.exe'), ['--project', project], {
  stdio: ['pipe', 'pipe', 'inherit'], windowsHide: true,
  env: {...process.env, BARSTRIDE_AUDIO_CONFIG: join(folder, 'audio.json'), BARSTRIDE_AGENT_CONFIG: join(folder, 'offline.json')}
});
const lines = createInterface({ input: cli.stdout })[Symbol.asyncIterator]();
let id = 0;
async function request(op, args = {}) {
  cli.stdin.write(JSON.stringify({id: ++id, op, ...args}) + '\n');
  const reply = JSON.parse((await lines.next()).value);
  assert.equal(reply.id, id);
  assert(reply.ok, reply.error);
  return reply.data;
}
const edit = (kind, args = {}) => request('dispatch', {reply: 'compact', action: {kind, ...args}});
try {
  const bar = 3840;
  const kit = [['Pulse', 'drum_kit'], ['Bass', 'sub_bass'], ['Chords', 'electric_keys'], ['Hook', 'soft_pluck']];
  const chords = [[57,60,64,67],[53,57,60,64],[48,52,55,59],[55,59,62,65]];
  const clips = [];
  for (const [i,[name,builtin]] of kit.entries()) {
    const track = (await edit('add_track')).created;
    await edit('set_track', {track,name,role:['drums','bass','chords','lead'][i],color:[2301391,12663093,3894950,7496669][i]});
    await edit('set_track_instrument',i===0 ? {track,builtin} : {track,builtin:'synth',preset:builtin});
    const clip = (await edit('add_clip',{track,start:0,length:8*bar})).created;
    clips.push(clip);
    const operations = [];
    for (let b=0; b<8; b++) {
      const chord=chords[b%4];
      const note=(beat,pitch,length,velocity)=>operations.push({kind:'insert',note:{id:0,start:b*bar+beat*240,pitch,length,velocity}});
      if (i===0) {
        for (const k of [0,6,10]) note(k,36,160,94);
        for (const k of [4,12]) note(k,38,200,89);
        for (const k of [2,6,10,14]) note(k,42,90,61);
      }
      if (i===1) for (const k of [0,7,10]) note(k,chord[0]-12,580,80);
      if (i===2) for (const p of chord) note(0,p,3130,56);
      if (i===3) [0,3,6,10,13].forEach((k,j)=>note(k,chord[[2,3,1,2,b<4?0:3][j]]+12,360,80-j*3));
    }
    await edit('edit_notes',{clip,operations});
  }
  const before=await request('snapshot',{reply:'compact'});
  await request('propose_batch',{expected_revision:before.revision,expected_candidate:null,
    scope:{clip:clips[3],first_bar:5,last_bar:8},
    groups:[{tool:'propose_note_batch',args:{title:'Hook pickup',clip:clips[3],
      operations:[{kind:'insert',note:{pitch:81,start:7*bar+3600,length:160,velocity:79}}]}}]});
  const review=await request('inspect_candidate');
  assert(review.projectable);
  const after=await request('snapshot',{reply:'compact'});
  assert.equal(after.revision,before.revision);
  assert(after.candidate_version);
  console.log(JSON.stringify({project,clips,revision:after.revision,candidate:after.candidate_version}));
  await request('quit');
} finally { cli.stdin.end(); }
