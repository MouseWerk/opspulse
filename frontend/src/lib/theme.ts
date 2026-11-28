import { useCallback, useSyncExternalStore } from 'react';

export type ThemeChoice = 'dark' | 'light' | 'system';
const KEY = 'opspulse-theme';
const listeners = new Set<() => void>();

function read(): ThemeChoice {
  try {
    const v = localStorage.getItem(KEY);
    return v === 'light' || v === 'system' ? v : 'dark';
  } catch {
    return 'dark';
  }
}

function resolve(c: ThemeChoice): 'dark' | 'light' {
  if (c !== 'system') return c;
  return window.matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark';
}

function apply(c: ThemeChoice) {
  document.documentElement.dataset.theme = resolve(c);
  listeners.forEach((l) => l());
}

window.matchMedia('(prefers-color-scheme: light)').addEventListener('change', () => apply(read()));

export function useTheme() {
  const choice = useSyncExternalStore(
    (cb) => {
      listeners.add(cb);
      return () => void listeners.delete(cb);
    },
    read,
  );
  const set = useCallback((c: ThemeChoice) => {
    try {
      localStorage.setItem(KEY, c);
    } catch {
      /* ohne Speicher gilt die Wahl bis zum Neuladen */
    }
    apply(c);
  }, []);
  return { choice, resolved: resolve(choice), set };
}

/** Liest einen Farbwert aus den Tokens, für ECharts und Monaco. */
export function token(name: string): string {
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim();
}
