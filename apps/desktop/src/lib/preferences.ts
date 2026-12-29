import { defaults, normalizeShortcuts, toolbarIds, type Shortcuts, type ToolbarId } from './shortcuts';

export type DefaultView = 'agent' | 'editor' | 'mixer';
export type ThemePreference = 'system' | 'light' | 'dark';
export type MotionPreference = 'system' | 'full' | 'reduced';
export type DensityPreference = 'comfortable' | 'compact';

export interface AppPreferences {
  language: 'zh-CN' | 'en';
  asyncQuestions: boolean;
  notifications: boolean;
  followAgent: boolean;
  predictInput: boolean;
  showStarterPrompts: boolean;
  shortcuts: Shortcuts;
  toolbar: ToolbarId[];
  dockSide: 'left' | 'right';
  defaultView: DefaultView;
  keyboardOctave: number;
  keyboardVelocity: number;
  theme: ThemePreference;
  motion: MotionPreference;
  density: DensityPreference;
  mixerDensity: 'compact' | 'normal' | 'expanded';
  phraseBars: 4 | 8 | 16;
  previewEdits: boolean;
  followPlayback: boolean;
  hintDelay: 200 | 520 | 900;
  musicTask: 'arrange' | 'perform';
  arrangeHeight: number;
  performHeight: number;
}

const STORAGE_KEY = 'barstride.preferences.v1';

export const DEFAULT_PREFERENCES: AppPreferences = {
  language: 'zh-CN',
  asyncQuestions: false,
  notifications: true,
  followAgent: true,
  predictInput: false,
  showStarterPrompts: false,
  shortcuts: defaults,
  toolbar: [],
  dockSide: 'right',
  defaultView: 'agent',
  keyboardOctave: 4,
  keyboardVelocity: 96,
  theme: 'dark',
  motion: 'system',
  density: 'comfortable',
  mixerDensity: 'normal',
  phraseBars: 8,
  previewEdits: true,
  followPlayback: true,
  hintDelay: 520,
  musicTask: 'arrange',
  arrangeHeight: 69,
  performHeight: 34,
};

function clampInt(value: unknown, min: number, max: number, fallback: number): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) return fallback;
  return Math.min(max, Math.max(min, Math.round(value)));
}

export function normalizePreferences(raw: unknown): AppPreferences {
  const data = raw && typeof raw === 'object' ? (raw as Record<string, unknown>) : {};
  const defaultView: DefaultView =
    data.defaultView === 'editor' || data.defaultView === 'mixer' ? data.defaultView : 'agent';
  const theme: ThemePreference =
    data.theme === 'light' || data.theme === 'system' ? data.theme : 'dark';
  const motion: MotionPreference =
    data.motion === 'full' || data.motion === 'reduced' ? data.motion : 'system';
  const density: DensityPreference =
    data.density === 'compact' ? 'compact' : 'comfortable';
  return {
    language: data.language === 'en' ? 'en' : 'zh-CN',
    asyncQuestions: data.asyncQuestions === true,
    notifications: data.notifications !== false,
    followAgent: data.followAgent !== false,
    predictInput: data.predictInput === true,
    showStarterPrompts: data.showStarterPrompts === true,
    shortcuts: normalizeShortcuts(data.shortcuts),
    toolbar: Array.isArray(data.toolbar) ? [...new Set(data.toolbar.filter((id): id is ToolbarId => toolbarIds.includes(id)))] : [],
    dockSide: data.dockSide === 'left' ? 'left' : 'right',
    mixerDensity: data.mixerDensity === 'compact' || data.mixerDensity === 'expanded' ? data.mixerDensity : DEFAULT_PREFERENCES.mixerDensity,
    phraseBars: data.phraseBars === 4 || data.phraseBars === 16 ? data.phraseBars : DEFAULT_PREFERENCES.phraseBars,
    previewEdits: data.previewEdits !== false,
    followPlayback: data.followPlayback !== false,
    hintDelay: data.hintDelay === 200 || data.hintDelay === 900 ? data.hintDelay : DEFAULT_PREFERENCES.hintDelay,
    musicTask: data.musicTask === 'perform' ? 'perform' : 'arrange',
    arrangeHeight: clampInt(data.arrangeHeight, 10, 90, DEFAULT_PREFERENCES.arrangeHeight),
    performHeight: clampInt(data.performHeight, 10, 90, DEFAULT_PREFERENCES.performHeight),
    defaultView,
    keyboardOctave: clampInt(data.keyboardOctave, 0, 6, DEFAULT_PREFERENCES.keyboardOctave),
    keyboardVelocity: clampInt(data.keyboardVelocity, 1, 127, DEFAULT_PREFERENCES.keyboardVelocity),
    theme,
    motion,
    density,
  };
}

export function loadPreferences(): AppPreferences {
  try {
    const text = window.localStorage.getItem(STORAGE_KEY);
    if (!text) return { ...DEFAULT_PREFERENCES };
    return normalizePreferences(JSON.parse(text));
  } catch {
    return { ...DEFAULT_PREFERENCES };
  }
}

export function savePreferences(preferences: AppPreferences): void {
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(preferences));
  } catch {
    // 忽略受限存储环境写入失败，当前会话仍保持已应用状态。
  }
}

export function resolveTheme(theme: ThemePreference): 'light' | 'dark' {
  if (theme === 'light' || theme === 'dark') return theme;
  return typeof window !== 'undefined' && window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
}

let activeThemePreference: ThemePreference = 'system';
let systemThemeBound = false;

function syncDocumentTheme() {
  if (typeof document === 'undefined') return;
  const resolved = resolveTheme(activeThemePreference);
  if (document.documentElement.getAttribute('data-theme') !== resolved) {
    document.documentElement.setAttribute('data-theme', resolved);
    if (typeof window !== 'undefined') window.dispatchEvent(new CustomEvent('barstride-theme', { detail: resolved }));
  }
}

export function applyAppearance(preferences: Pick<AppPreferences, 'theme' | 'motion' | 'density'>): void {
  const root = document.documentElement;
  activeThemePreference = preferences.theme;
  syncDocumentTheme();
  if (!systemThemeBound && typeof window !== 'undefined') {
    systemThemeBound = true;
    window.matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => {
      if (activeThemePreference === 'system') syncDocumentTheme();
    });
  }

  if (preferences.motion === 'system') root.removeAttribute('data-motion');
  else root.setAttribute('data-motion', preferences.motion);

  if (preferences.density === 'compact') root.setAttribute('data-density', 'compact');
  else root.removeAttribute('data-density');
}

export function isMotionReduced(): boolean {
  if (typeof document === 'undefined') return false;
  const override = document.documentElement.getAttribute('data-motion');
  if (override === 'reduced') return true;
  if (override === 'full') return false;
  return typeof window !== 'undefined' && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
}

export function motionDuration(ms: number): number {
  return isMotionReduced() ? 0 : ms;
}
