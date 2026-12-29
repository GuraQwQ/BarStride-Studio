export const toolbarCommands = {
  'layout-split': ['双栏视图', 'Alt+1'],
  'layout-arrangement': ['编排专注', 'Alt+2'],
  'layout-roll': ['卷帘专注', 'Alt+3'],
  'lower-mixer': ['混音与设备链', 'Alt+M'],
  'fit-song': ['适配全曲', ''],
  'split-audio': ['拆分音频片段', ''],
  'quantize-notes': ['量化到吸附网格', ''],
  'toggle-metronome': ['节拍器', ''],
  'dock-agent': ['停靠对话', ''],
  'export-dialog': ['导出', ''],
  'reference-video': ['参考视频', ''],
  'project-settings': ['工程设置', ''],
  presets: ['个人音色库', ''],
  'cycle-theme': ['切换明暗主题', ''],
} as const;

export type ToolbarId = keyof typeof toolbarCommands;
export const toolbarIds = Object.keys(toolbarCommands) as ToolbarId[];

export const commands = {
  newThread: ['新建制作对话', 'Ctrl+N'],
  search: ['搜索本工程对话', 'Ctrl+Shift+F'],
  palette: ['全局命令面板', 'Ctrl+K'],
  settings: ['应用设置', 'Ctrl+,'],
  sidebar: ['切换侧栏', 'Ctrl+B'],
  agent: ['Agent 对话', 'Ctrl+1'],
  editor: ['编辑器', 'Ctrl+2'],
  mixer: ['调音台', 'Ctrl+3'],
  save: ['保存工程', 'Ctrl+S'],
  undo: ['撤销', 'Ctrl+Z'],
  redo: ['重做', 'Ctrl+Y'],
  redoAlt: ['重做（备用）', 'Ctrl+Shift+Z'],
  play: ['播放或停止', 'Space'],
  resume: ['从暂停处继续播放', 'Shift+Space'],
  record: ['开始或停止录制', 'R'],
  rewind: ['回到开头', 'Home'],
  loop: ['循环播放', 'L'],
  mute: ['轨道静音', 'M'],
  solo: ['轨道独奏或仅听改动轨', 'S'],
  ...toolbarCommands,
} as const;

export type CommandId = keyof typeof commands;
export type Shortcuts = Record<CommandId, string>;
export const commandIds = Object.keys(commands) as CommandId[];
export const defaults = Object.fromEntries(commandIds.map(id => [id, commands[id][1]])) as Shortcuts;

export function chord(e: KeyboardEvent) {
  if (e.isComposing || e.getModifierState('AltGraph')) return '';
  const key = e.code === 'Space' ? 'Space'
    : /^Key[A-Z]$/.test(e.code) ? e.code.slice(3)
    : /^Digit\d$/.test(e.code) ? e.code.slice(5)
    : e.code === 'Comma' ? ',' : e.code === 'Period' ? '.' : e.key;
  if (!/^(?:[A-Z0-9,.]|F(?:[1-9]|1[0-2])|Space|Home|End)$/.test(key)) return '';
  return [e.ctrlKey || e.metaKey ? 'Ctrl' : '', e.altKey ? 'Alt' : '', e.shiftKey ? 'Shift' : '', key].filter(Boolean).join('+');
}

export function reserved(value: string) {
  return /^(Ctrl\+(?:A|C|X|V|D|R|W|F4)|Alt\+(?:F4|A|B)|F5|F12)$/.test(value);
}

export function normalizeShortcuts(raw: unknown): Shortcuts {
  const result = { ...defaults };
  if (!raw || typeof raw !== 'object') return result;
  const assigned = new Set<string>();
  const missing: CommandId[] = [];
  for (const id of commandIds) {
    const value = (raw as Record<string, unknown>)[id];
    if (typeof value === 'string' && !reserved(value) && !assigned.has(value) &&
        /^(Ctrl\+)?(Alt\+)?(Shift\+)?([A-Z0-9,.]|F([1-9]|1[0-2])|Space|Home|End)$/.test(value)) {
      result[id] = value;
      assigned.add(value);
    } else if (value === '') result[id] = '';
    else missing.push(id);
  }
  // 新命令的默认键不能覆盖用户已经绑定的组合键。
  for (const id of missing) if (assigned.has(defaults[id])) result[id] = '';
  return result;
}
