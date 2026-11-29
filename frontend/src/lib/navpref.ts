import { useCallback, useSyncExternalStore } from 'react';

/**
 * Breite der Seitenleiste ab 768 px: „auto“ folgt dem Fenster (ab 1280 px breit, darunter Symbolleiste),
 * „full“ und „rail“ hat jemand ausdrücklich gewählt. Die wirksame Form steht als data-nav an <html>,
 * damit CSS und Meldungen (Toaster außerhalb des Rahmens) dieselbe Breite sehen.
 * public/theme-init.js setzt das Attribut schon vor dem ersten Zeichnen.
 */
export type NavPref = 'auto' | 'full' | 'rail';
const KEY = 'opspulse-nav';
const WIDE = '(min-width: 80rem)';
const listeners = new Set<() => void>();

function readPref(): NavPref {
  try {
    const v = localStorage.getItem(KEY);
    return v === 'full' || v === 'rail' ? v : 'auto';
  } catch {
    return 'auto';
  }
}

let pref: NavPref = readPref();
const wide = window.matchMedia(WIDE);

function effective(): 'full' | 'rail' {
  return pref === 'auto' ? (wide.matches ? 'full' : 'rail') : pref;
}

function apply() {
  document.documentElement.dataset.nav = effective();
  listeners.forEach((l) => l());
}

wide.addEventListener('change', apply);
apply();

const subscribe = (cb: () => void) => {
  listeners.add(cb);
  return () => void listeners.delete(cb);
};

export function useNavMode() {
  const mode = useSyncExternalStore(subscribe, effective);
  const toggle = useCallback(() => {
    const next: NavPref = effective() === 'rail' ? 'full' : 'rail';
    // Wer zur Form zurückkehrt, die das Fenster ohnehin hätte, überlässt die Wahl wieder dem Fenster.
    pref = next === (wide.matches ? 'full' : 'rail') ? 'auto' : next;
    try {
      if (pref === 'auto') localStorage.removeItem(KEY);
      else localStorage.setItem(KEY, pref);
    } catch {
      /* ohne Speicher gilt die Wahl bis zum Neuladen */
    }
    apply();
  }, []);
  return { mode, toggle };
}
