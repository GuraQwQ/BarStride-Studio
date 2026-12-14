// 应用和工程设置共用方向键及焦点规则。
export function settingsTabs(list: HTMLElement) {
  function move(event: KeyboardEvent) {
    const tabs = [...list.querySelectorAll<HTMLButtonElement>('button[role=tab]')];
    const index = tabs.indexOf(event.target as HTMLButtonElement);
    if (index < 0 || event.altKey || event.ctrlKey || event.metaKey) return;
    const last = tabs.length - 1;
    const next = event.key === 'Home' ? 0 : event.key === 'End' ? last
      : ['ArrowUp','ArrowLeft'].includes(event.key) ? (index + last) % tabs.length
      : ['ArrowDown','ArrowRight'].includes(event.key) ? (index + 1) % tabs.length : -1;
    if (next < 0) return;
    event.preventDefault();
    tabs[next].focus();
    tabs[next].click();
  }
  list.addEventListener('keydown', move);
  return { destroy: () => list.removeEventListener('keydown', move) };
}
