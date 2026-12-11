import { useSyncExternalStore } from 'react';
import * as OpenCC from 'opencc-js/t2cn';
import en from './locales/en';
import ja from './locales/ja';
import ko from './locales/ko';
import es from './locales/es';

// Zh-TW source text is the translation key. Other languages map key -> translated text.
// Missing keys fall back to the zh-TW source text, so the UI never shows blanks.

export type UiLang = 'zh-TW' | 'zh-CN' | 'en' | 'ja' | 'ko' | 'es';

export const UI_LANGUAGES: { code: UiLang; label: string }[] = [
  { code: 'zh-TW', label: '繁體中文' },
  { code: 'zh-CN', label: '简体中文' },
  { code: 'en', label: 'English' },
  { code: 'ja', label: '日本語' },
  { code: 'ko', label: '한국어' },
  { code: 'es', label: 'Español' },
];

type Dict = Record<string, string>;
const dictionaries: Partial<Record<UiLang, Dict>> = { en, ja, ko, es };

// Simplified Chinese is derived from the zh-TW source text (with Taiwan phrase conversion).
const toSimplified = OpenCC.Converter({ from: 'twp', to: 'cn' });
const cnCache = new Map<string, string>();

export function registerDictionary(lang: UiLang, dict: Dict): void {
  dictionaries[lang] = { ...(dictionaries[lang] ?? {}), ...dict };
}

const STORAGE_KEY = 'veloce.uiLang';

function detectLang(): UiLang {
  try {
    const saved = localStorage.getItem(STORAGE_KEY) as UiLang | null;
    if (saved && UI_LANGUAGES.some((l) => l.code === saved)) return saved;
  } catch {
    /* ignore */
  }
  const nav = (typeof navigator !== 'undefined' ? navigator.language : 'en').toLowerCase();
  if (nav.startsWith('zh')) {
    return /(tw|hk|mo|hant)/.test(nav) ? 'zh-TW' : 'zh-CN';
  }
  const base = nav.split('-')[0];
  const hit = UI_LANGUAGES.find((l) => l.code === base);
  return hit ? hit.code : 'en';
}

let current: UiLang = detectLang();
const listeners = new Set<() => void>();

export function getLang(): UiLang {
  return current;
}

export function setLang(lang: UiLang): void {
  if (lang === current) return;
  current = lang;
  try {
    localStorage.setItem(STORAGE_KEY, lang);
  } catch {
    /* ignore */
  }
  listeners.forEach((l) => l());
}

function subscribe(cb: () => void): () => void {
  listeners.add(cb);
  // Other windows (overlay / dashboard) share localStorage: follow their changes live.
  const onStorage = (e: StorageEvent) => {
    if (e.key === STORAGE_KEY && e.newValue && e.newValue !== current) {
      current = e.newValue as UiLang;
      listeners.forEach((l) => l());
    }
  };
  window.addEventListener('storage', onStorage);
  return () => {
    listeners.delete(cb);
    window.removeEventListener('storage', onStorage);
  };
}

/** Translate a zh-TW source string. `{0}`, `{1}` are replaced by params. */
export function t(key: string, params?: ReadonlyArray<unknown>): string {
  let raw: string;
  if (current === 'zh-TW') raw = key;
  else if (current === 'zh-CN') {
    let hit = cnCache.get(key);
    if (hit === undefined) {
      hit = toSimplified(key);
      cnCache.set(key, hit);
    }
    raw = hit;
  } else raw = dictionaries[current]?.[key] ?? key;
  if (!params || params.length === 0) return raw;
  return raw.replace(/\{(\d+)\}/g, (_m, i) => String(params[Number(i)] ?? ''));
}

/** Subscribe a component to language changes; returns the current language. */
export function useLang(): UiLang {
  return useSyncExternalStore(subscribe, getLang, getLang);
}
