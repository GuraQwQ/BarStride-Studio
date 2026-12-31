// 桌面和命令行共用。同一资源目录只允许一个写入者。
import { createHash } from 'node:crypto';
import { createReadStream, createWriteStream, lstatSync } from 'node:fs';
import { setTimeout as pause } from 'node:timers/promises';
import { mkdtemp, mkdir, readFile, rename, rm, writeFile, stat, statfs, open, rmdir, unlink } from 'node:fs/promises';
import { join, dirname, basename, resolve, parse, relative, sep } from 'node:path';
import { pipeline } from 'node:stream/promises';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';

import { models } from './models.mjs';
const [task, directory, ids, speed = '0'] = process.argv.slice(2);
const root = resolve(directory);
const limit = speed === '--desktop' ? 0 : Number(speed);
let nextChunk = 0;
let index = 0, count = 1;
const report = (fraction, label) => send({ progress: (index + fraction) / count, label });
const source = resolve(import.meta.dirname, '../assets/instruments');
const modelDir = join(root, 'models');
const instruments = join(root, 'instruments');
const send = data => process.stdout.write(JSON.stringify(data) + '\n');
const json = async name => JSON.parse(await readFile(join(source, name), 'utf8'));
const abort = new AbortController();
const { signal } = abort;
const exists = path => stat(path).then(s => s.isFile(), () => false);
async function digest(path) {
  const hash = createHash('sha256');
  for await (const data of createReadStream(path, { signal })) hash.update(data);
  return hash.digest('hex');
}
async function checked(path, expected) {
  return await exists(path) && await digest(path) === expected;
}

async function publish(from, to) {
  for (let n = 0; ; n++) {
    signal.throwIfAborted();
    try { await rename(from, to); return; }
    catch (e) {
      if (!['EBUSY','EPERM','EACCES'].includes(e.code) || n >= 6) throw e;
      await pause(80 * (n + 1));
    }
  }
}

function inspect(path, cache) {
  const parts = relative(root, path).split(sep);
  let current = root;
  for (const part of ['', ...parts]) {
    current = join(current, part);
    const info = cache?.has(current) ? cache.get(current) : lstatSync(current, { throwIfNoEntry: false });
    cache?.set(current, info);
    if (!info) return;
    if (info.isSymbolicLink()) throw Error('资源路径含符号链接，操作已停止。请改用本地真实路径。\n' + current);
    if (current === path) return info;
  }
}

async function replace(tmp, dest) {
  const info = inspect(dest);
  let backup;
  signal.throwIfAborted();
  if (info) {
    if (!info.isFile()) throw Error('文件位置已被占用，请移开同名目录后重试。\n' + dest);
    backup = dest + '.local-' + Date.now();
    if (inspect(backup)) throw Error('备份文件已存在');
    await rename(dest, backup);
    preserved++;
  }
  try { await publish(tmp, dest); }
  catch (e) {
    if (backup) await rename(backup, dest);
    throw e;
  }
}

async function get(file, dest, progress) {
  signal.throwIfAborted();
  if (inspect(dest) && await checked(dest, file.sha256)) return;
  await mkdir(dirname(dest), { recursive: true });
  const tmp = dest + '.part';
  if (inspect(tmp)) await unlink(tmp);
  for (let attempt = 1; attempt <= 3; attempt++) {
    try {
      const timeout = 600000 + (limit ? Math.ceil(1000 * file.bytes / (limit * 1024)) * 4 : 0);
      const stop = AbortSignal.any([signal, AbortSignal.timeout(Math.min(timeout, 2147483647))]);
      const res = await fetch(file.url, { signal: stop });
      if (!res.ok || !res.body) throw Error('HTTP ' + res.status);
      const output = createWriteStream(tmp, { flags: 'wx' });
      await pipeline(res.body, async function* (chunks) {
        let bytes = 0;
        for await (const chunk of chunks) {
          bytes += chunk.length;
          if (bytes > file.bytes) throw Error('下载量超出清单');
          if (limit) {
            nextChunk = Math.max(Date.now(), nextChunk) + chunk.length * 1000 / (limit * 1024);
            await pause(Math.ceil(nextChunk - Date.now()), null, { signal: stop });
          }
          progress?.(bytes);
          yield chunk;
        }
      }, output, { signal: stop });
      if (!await checked(tmp, file.sha256)) throw Error('SHA-256 不匹配');
      signal.throwIfAborted();
      await replace(tmp, dest);
      return;
    } catch (e) {
      await rm(tmp, { force: true });
      signal.throwIfAborted();
      if (attempt === 3) throw Error(basename(dest) + ' 下载失败，' + e.message);
    }
  }
}

async function samples(pack, missing) {
  let done = 0;
  const queue = missing.filter(f => f.url);
  const jobs = Array.from({ length: 4 }, async () => {
    while (queue.length) {
      const file = queue.shift();
      await get(file, file.dest, pack.model && file.bytes > 1024*1024 ? bytes => {
        const percent = Math.floor(100*bytes/file.bytes);
        if (percent > (file.percent ?? -1)) {
          file.percent = percent;
          report((done+percent/100)/(missing.length+1), pack.name + ' · ' + basename(file.path) + ' ' + percent + '%');
        }
      } : undefined);
      report(++done / (missing.length + 1), pack.name + (pack.model ? ' · ' : ' · 采样 ') + done + '/' + missing.length);
    }
  });
  // 等待所有文件写入结束后释放目录锁。
  const results = await Promise.allSettled(jobs);
  const error = results.find(job => job.status === 'rejected');
  if (error) throw error.reason;
  for (const file of missing.filter(f => f.data)) {
    signal.throwIfAborted();
    await mkdir(dirname(file.dest), { recursive: true });
    const tmp = file.dest + '.part';
    if (inspect(tmp)) await unlink(tmp);
    await writeFile(tmp, file.data, { flag: 'wx' });
    await replace(tmp, file.dest);
  }
}

const vendor = 'Surge Synth Team';
const plugin = 'Surge XT.vst3';
const binary = join(plugin, 'Contents', 'x86_64-win', plugin);
const surge = join(root, 'surge-xt', vendor);
async function installSurge(pack, missing) {
  const path = join(root, basename(pack.url));
  const cached = await checked(path, pack.sha256);
  let last = -1;
  await get(pack, path, bytes => {
    const percent = Math.floor(80 * bytes / pack.bytes);
    if (percent !== last) report((last = percent) / 100, '下载 Surge XT');
  });
  const stage = await mkdtemp(join(root, '.surge-install-'));
  try {
    report(0.81, '解包并核对插件');
    const tar = join(process.env.SystemRoot, 'System32', 'tar.exe');
    await promisify(execFile)(tar, ['-xf', path, '-C', stage, vendor + '/' + plugin, vendor + '/SurgeXTData'],
      { signal, windowsHide: true });
    const data = join(stage, vendor);
    inspect(join(surge, 'SurgeXTUserData'));
    await mkdir(join(surge, 'SurgeXTUserData'), { recursive: true });
    // 压缩包已核对哈希。只发布清单中的缺件，最后发布插件二进制。
    for (const [i, file] of missing.entries()) {
      signal.throwIfAborted();
      if (i % 100 === 0) report(0.82 + 0.17 * i / missing.length, '安装插件资源');
      const from = join(data, file.path);
      if (!await checked(from, file.sha256)) throw Error('解包校验失败：' + file.path);
      await mkdir(dirname(file.dest), { recursive: true });
      await replace(from, file.dest);
    }
    if (!cached) await rm(path);
  } finally {
    await rm(stage, { recursive: true, force: true, maxRetries: 4 });
  }
}

let preserved = 0;
const sum = files => files.reduce((n, f) => n + f.bytes, 0);
async function catalog() {
  const packs = [...await json('packs.json'), ...models];
  const files = await json('expansion.json');
  for (const f of (await json('sources.json')).violin) files.push({ ...f, path: 'violin/' + f.path });
  const maps = [...(await readFile(join(source, 'factory_sfz.inc'), 'utf8')).matchAll(/BARSTRIDE_SFZ\((\w+), \w+, "([^"]+)"/g)];
  for (const p of packs) {
    p.receipt = join(root, '.resource-' + p.id + '.json');
    const synth = p.id === 'surge';
    if (p.model) {
      p.bytes = sum(p.files);
    } else if (synth) {
      p.files = (await json('surge-files.json')).map(([path, bytes, sha256]) => ({ path, bytes, sha256 }));
      if (join(p.files[0].path) !== binary) throw Error('缺少 Surge XT 插件');
      p.files.push(p.files.shift());
    } else {
      const inside = path => p.banks.includes(path.split('/')[0]);
      p.files = files.filter(f => inside(f.path) || f.path.startsWith('licenses/'));
      for (const [, key, path] of maps.filter(([, , path]) => inside(path))) {
        const data = await readFile(join(source, 'expansion', key + '.sfz'));
        p.files.push({ path, data, bytes: data.length, sha256: createHash('sha256').update(data).digest('hex') });
      }
      if (!p.files.some(f => f.data)) throw Error('缺少音色映射');
    }
    const signature = createHash('sha256');
    for (const f of p.files) {
      if (!Number.isSafeInteger(f.bytes) || f.bytes < 1 || !/^[a-f0-9]{64}$/.test(f.sha256)
          || f.path.split('/').some(k => !k || k === '.' || k === '..' || /[:\\]/.test(k))
          || (synth && !/^(SurgeXTData|Surge XT\.vst3)\//.test(f.path))) throw Error('资源清单异常');
      f.dest = join(p.model ? modelDir : synth ? surge : instruments, f.path);
      f.shared = f.path.startsWith('licenses/');
      signature.update(f.path + '\0' + f.sha256);
    }
    p.signature = signature.digest('hex');
  }
  return packs;
}

async function scan(p, verify) {
  const missing = [];
  const cache = new Map();
  let owned = 0, used = 0;
  const synth = p.id === 'surge';
  let receipt;
  if (inspect(p.receipt)) {
    try { receipt = JSON.parse(await readFile(p.receipt, 'utf8')); }
    catch (e) { if (!(e instanceof SyntaxError)) throw e; }
  }
  for (const [i, f] of p.files.entries()) {
    signal.throwIfAborted();
    const info = inspect(f.dest, cache);
    if (info?.isFile() && !f.shared) {
      if (!f.runtime) owned++;
      // 多个模型共用推理库，空间只归入已安装的第一项。
      if (!f.runtime || p === models.find(m => inspect(m.receipt))) used += info.size;
    }
    if (!info?.isFile() || info.size !== f.bytes || (verify && !await checked(f.dest, f.sha256))) missing.push(f);
    if (verify && i % 100 === 0) report(0, '核对 ' + p.name + ' · ' + i + '/' + p.files.length);
  }
  const installed = !missing.length;
  const version = receipt?.version;
  const newer = typeof version === 'string' && version.localeCompare(p.version, 'en', {numeric:true}) > 0;
  const update = !!version && !newer && (version !== p.version || receipt.signature !== p.signature);
  const cached = synth && missing.length && inspect(join(root, basename(p.url)))?.size === p.bytes
    && (!verify || await checked(join(root, basename(p.url)), p.sha256));
  const download = synth ? (missing.length && !cached ? p.bytes : 0) : sum(missing.filter(f => f.url));
  // 同卷解压后逐文件重命名。预留目录、簇对齐和收据的开销。
  const reserve = missing.length ? (synth ? sum(p.files) + download : sum(missing))
      + 4096 * (synth ? p.files.length : missing.length) + 1048576 : 0;
  return { missing, item: {
    id: p.id, name: p.name, detail: p.detail, version: p.version,
    localVersion: version ?? (installed && verify ? p.version : null), newer, update,
    installed, partial: !installed && !!(owned || receipt), missing: missing.length,
    used, size: sum(p.files), bytes: p.bytes, download, reserve
  } };
}

async function remove(pack) {
  // 只处理随包发布且内容未变的文件，不递归删除安装目录。
  const dirs = new Set();
  const keepRuntime = pack.model && models.some(p => p.id !== pack.id && inspect(p.receipt));
  for (const [i, f] of [...pack.files].reverse().entries()) {
    signal.throwIfAborted();
    if ((keepRuntime && f.runtime) || f.shared || !inspect(f.dest)) continue;
    if (!await checked(f.dest, f.sha256)) { preserved++; continue; }
    await unlink(f.dest);
    for (let d = dirname(f.dest); d !== instruments && d !== surge && d !== modelDir && d !== root; d = dirname(d)) dirs.add(d);
    if (i % 50 === 0) report(i / pack.files.length, '卸载 ' + pack.name);
  }
  for (const d of [...dirs].sort((a, b) => b.length - a.length)) {
    try { await rmdir(d); }
    catch (e) { if (!['ENOENT','ENOTEMPTY','EEXIST'].includes(e.code)) throw e; }
  }
  if (inspect(pack.receipt)) await unlink(pack.receipt);
}

async function freeSpace() {
  const { bavail, bsize } = await statfs(root);
  return bavail * bsize;
}

async function change(packs) {
  const plans = [];
  const requested = new Set();
  let required = 0;
  for (const p of packs) {
    const { missing, item } = await scan(p, task === 'install');
    if (item.newer) throw Error(p.name + ' 已由新版管理，请升级应用');
    if (task === 'remove') return remove(p);
    const unique = missing.filter(f => !f.runtime || !requested.has(f.dest));
    for (const f of unique) requested.add(f.dest);
    plans.push({ p, missing:unique });
    required += item.reserve - sum(missing.filter(f => !unique.includes(f)));
  }
  if (required > await freeSpace()) throw Error('磁盘空间不足，预计至少需要 ' + Math.ceil(required / 1048576) + ' MiB');
  for (const { p, missing } of plans) {
    signal.throwIfAborted();
    if (missing.length) {
      if (p.id === 'surge') await installSurge(p, missing);
      else await samples(p, missing);
    }
    const tmp = p.receipt + '.part';
    if (inspect(tmp)) await unlink(tmp);
    await writeFile(tmp, JSON.stringify({ version: p.version, signature: p.signature }), { flag: 'wx' });
    await publish(tmp, p.receipt);
    index++;
  }
}

async function main() {
  const packs = await catalog();
  if (parse(root).root.toLowerCase().startsWith('c:')) throw Error('请将资源目录设置在非 C 盘');
  inspect(root);
  await mkdir(root, { recursive: true });
  if (task === 'list') {
    const items = [];
    for (const p of packs) items.push((await scan(p, false)).item);
    return send({ items, free: await freeSpace() });
  }
  if (!Number.isInteger(limit) || limit < 0 || limit > 1048576) throw Error('限速值超出范围');
  const selected = packs.filter(p => ids?.split(',').includes(p.id));
  count = selected.length;
  if (!count || count !== ids.split(',').length || !(task === 'install' || (task === 'remove' && count === 1))) throw Error('未知资源操作');

  const lock = join(root, '.resource-download.lock');
  let handle;
  try { handle = await open(lock, 'wx'); }
  catch (e) {
    if (e.code !== 'EEXIST') throw e;
    const pid = Number(await readFile(lock, 'utf8'));
    if (pid) {
      try { process.kill(pid, 0); throw Error('另一工作台正在下载'); }
      catch (err) { if (err.code !== 'ESRCH') throw err; }
    } else if (Date.now() - (await stat(lock)).mtimeMs < 10000) throw Error('资源目录忙，请稍后再试');
    await rm(lock);
    handle = await open(lock, 'wx');
  }
  try {
    await handle.writeFile(String(process.pid));
    if (process.argv.includes('--desktop')) {
      process.stdin.once('data', () => abort.abort());
      process.stdin.once('end', () => abort.abort());
    }
    await change(selected);
    send({ progress: 1, label: task === 'install' ? '安装完成' : '卸载完成', preserved });
  } finally {
    process.stdin.pause();
    process.stdin.unref?.();
    await handle.close();
    await rm(lock, { force: true });
  }
}

main().catch(e => {
  send({ error: signal.aborted ? '已取消。再次安装可复用已校验的资源。' : e.message });
  process.exitCode = 1;
});
