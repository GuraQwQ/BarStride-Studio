import { english } from './english';

let locale = $state<'zh-CN' | 'en'>('zh-CN');

export function setLanguage(value: 'zh-CN' | 'en') {
  locale = value;
  const root = document.documentElement;
  root.lang = value;
  root.style.setProperty('--current-label', value === 'en' ? "' · Current'" : "' · 当前'");
}

const singular = /^(groups|changes|chats|notes|turns|points|packs|items|tracks|requests|files|steps|frames|samples|events)\b/;
function unit(text: string, count?: number) {
  return count === 1 ? text.replace(singular, word => word.slice(0,-1)) : text;
}

// 动态回执按标签和单位分段，保留数字、标识符和文件名。
export function t(value: string, count?: number): string;
export function t<T>(value: T): T;
export function t(value: unknown, count?: number) {
  if (typeof value !== 'string' || locale !== 'en' || !/\p{Script=Han}/u.test(value)) return value;
  const exact = english[value.trim()];
  if (typeof exact === 'string') return value.replace(value.trim(), () => unit(exact, count));
  return value.replace(/(定位|全曲)?第\s*(\d+)(?:–(\d+))?\s*小节/g, (_, prefix, first, last) =>
    (prefix === '定位' ? 'Go to ' : '') + (last ? 'Bars ' + first + '–' + last : 'Bar ' + first))
    .replace(/[\p{Script=Han}]+/gu, (part, i, all) => {
      const label = english[part];
      if (!label) return part;
      const before = /\d/.test(all[i - 1] ?? '') ? ' ' : '';
      const after = /\d/.test(all[i + part.length] ?? '') ? ' ' : '';
      return before + label + after;
    })
    .replace(/(\d+) Notes\b/g, (_, n) => n + (+n === 1 ? ' note' : ' notes'))
    .replace(/\b1 (changes|notes|groups|turns|items|tracks|requests|files|points|steps|proposed notes)\b/g, (_, noun) => '1 ' + noun.slice(0,-1))
    .replaceAll('：', ': ').replaceAll('，', ', ').replaceAll('（', ' (').replaceAll('）', ')').replaceAll('、', ', ');
}
