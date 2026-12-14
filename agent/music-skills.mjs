import { lstat, open, readdir, realpath } from "node:fs/promises";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { isMap, isScalar, parseDocument } from "yaml";

const packagedSkills = fileURLToPath(new URL("./skills/", import.meta.url));

function metadata(markdown) {
  const header = /^\uFEFF?---[ \t]*\r?\n([\s\S]*?)\r?\n---[ \t]*(?:\r?\n|$)/u.exec(markdown);
  if (!header) return undefined;
  const value = parseDocument(header[1]);
  if (value.errors.length || value.warnings.length || !isMap(value.contents)) return undefined;
  const text = key => {
    const field = value.get(key, true);
    return isScalar(field) && typeof field.value === "string" ? field.value.trim() : "";
  };
  const name = text("name");
  const description = text("description").replace(/\s+/gu, " ");
  if (!/^[a-z0-9-]+$/u.test(name) || name.length > 64 || !description || description.length > 1024) {
    return undefined;
  }
  return { name, description };
}

async function readSkill(root, folder) {
  const directory = join(root, folder);
  const file = join(directory, "SKILL.md");
  const [directoryInfo, fileInfo] = await Promise.all([lstat(directory), lstat(file, { bigint: true })]);
  if (!directoryInfo.isDirectory() || !fileInfo.isFile() || await realpath(file) !== file) {
    throw new Error("制作 Skill 须使用目录内的普通文件。");
  }
  const handle = await open(file, "r");
  try {
    // 核对打开的文件身份，避免扫描后被替换成符号链接。
    const opened = await handle.stat({ bigint: true });
    if (opened.dev !== fileInfo.dev || opened.ino !== fileInfo.ino || await realpath(file) !== file) {
      throw new Error("制作 Skill 文件在读取前已变更。");
    }
    return await handle.readFile("utf8");
  } finally {
    await handle.close();
  }
}

export async function discoverMusicSkills(directory = packagedSkills) {
  const entries = new Map();
  let root;
  try {
    if ((await lstat(directory)).isDirectory()) root = await realpath(directory);
  } catch (error) {
    if (error.code !== "ENOENT") throw error;
  }
  if (root) {
    const folders = (await readdir(root, { withFileTypes: true }))
      .filter(entry => entry.isDirectory()).map(entry => entry.name).sort();
    for (const folder of folders) {
      let info;
      try { info = metadata(await readSkill(root, folder)); }
      catch { continue; }
      if (info && !entries.has(info.name)) entries.set(info.name, { folder, ...info });
    }
  }
  return {
    names: [...entries.keys()],
    index: [...entries.values()].map(({ name, description }) => `${name}: ${description}`).join("\n"),
    async read(name) {
      const entry = entries.get(name);
      if (!entry) throw new Error("未找到已登记的制作 Skill。");
      try {
        const markdown = await readSkill(root, entry.folder);
        if (metadata(markdown)?.name !== name) throw new Error("文件头无效或名称已变更。");
        return markdown;
      } catch (error) {
        const reason = error.code === "ENOENT" ? "文件已移除。" : error.code ? `文件读取失败（${error.code}）。` : error.message;
        throw new Error(`无法读取制作 Skill ${name}，${reason}`, { cause: error });
      }
    },
  };
}
