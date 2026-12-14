import { t } from '../i18n.svelte';

export interface PaletteCommand {
  id: string;
  group: string;
  label: string;
  slash?: string;
  shortcut?: string;
  description?: string;
  keywords?: string;
  disabled?: boolean;
  active?: boolean;
  run: () => void;
}

/** 检测输入框是否正在输入行首斜杠命令（仅在无换行、未带空格时激活筛选）。 */
export function slashQuery(draft: string): string | null {
  if (!draft.startsWith('/')) return null;
  if (/[\s\n]/.test(draft)) return null;
  return draft.slice(1).trim().toLowerCase();
}

export function filterCommands<T extends Pick<PaletteCommand, 'label' | 'slash' | 'description' | 'keywords'>>(
  items: T[],
  query: string,
): T[] {
  const needle = query.trim().toLowerCase().replace(/^\//, '');
  if (!needle) return items;
  return items.filter(item => {
    const haystack = `${item.label} ${item.slash ?? ''} ${item.description ?? ''} ${item.keywords ?? ''}`.toLowerCase();
    return haystack.includes(needle) || t(item.label).toLowerCase().includes(needle) || t(item.description ?? '').toLowerCase().includes(needle);
  });
}
