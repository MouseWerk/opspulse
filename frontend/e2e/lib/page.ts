import { expect, type Page, type TestInfo } from '@playwright/test';
import { join } from 'node:path';
import { LIB_DIR } from './env';

declare global {
  interface Window {
    __e2e: {
      overlaps(root?: Element): string[];
      horizontal(): string[];
      regions(): string[];
      truncation(): string[];
      endOfPage(): string[];
      hoverTargets(root?: string): { i: number; x: number; y: number; tip: boolean; label: string }[];
      beforeHover(i: number): boolean;
      afterHover(i: number, x: number, y: number): string[];
      focusState(): { done: boolean; editor?: boolean; key?: string; problems: string[] };
      overlay(): string[];
      toasts(): string[];
    };
  }
}

/**
 * Erwartete Fehlantworten, jede mit Grund. Alles andere mit 4xx oder 5xx lässt den Test scheitern.
 */
const EXPECTED: { pattern: RegExp; status: number; reason: string }[] = [
  { pattern: /\/api\/v1\/caddy\/validate$/, status: 501, reason: 'Auf Hosts ohne caddy-Binary kann der Agent nicht prüfen; die Oberfläche zeigt das als Meldung.' },
  { pattern: /\/api\/v1\/host\/selinux$/, status: 501, reason: 'Hosts ohne SELinux melden „nicht vorhanden“.' },
  { pattern: /\/api\/v1\/quadlets/, status: 501, reason: 'Hosts ohne Podman-Quadlets.' },
];

export interface Watch { problems: string[] }

/** Hängt sich an Konsole und Netz und sammelt, was nicht sein darf. */
export function watch(page: Page): Watch {
  const w: Watch = { problems: [] };
  page.on('console', (m) => {
    if (m.type() !== 'error' && m.type() !== 'warning') return;
    const text = m.text();
    // Der Browser meldet jede Fehlantwort zusätzlich in der Konsole; die prüft der Netz-Wächter unten genauer.
    if (/Failed to load resource/.test(text)) return;
    w.problems.push(`Konsole (${m.type()}): ${text.slice(0, 300)}`);
  });
  page.on('pageerror', (e) => w.problems.push(`Skriptfehler: ${String(e).slice(0, 300)}`));
  page.on('response', (r) => {
    if (r.status() < 400) return;
    const url = r.url();
    if (EXPECTED.some((e) => e.pattern.test(new URL(url).pathname) && e.status === r.status())) return;
    w.problems.push(`Antwort ${r.status()} auf ${r.request().method()} ${new URL(url).pathname}`);
  });
  page.on('requestfailed', (r) => {
    const reason = r.failure()?.errorText ?? '';
    // Abgebrochen wird, was beim Seitenwechsel noch lief, und jeder SSE-Strom beim Schließen.
    if (/ERR_ABORTED/.test(reason)) return;
    w.problems.push(`Anfrage gescheitert: ${r.method()} ${r.url()} (${reason})`);
  });
  page.on('request', (r) => {
    const u = new URL(r.url());
    if (u.protocol === 'data:' || u.protocol === 'blob:') return;
    if (u.origin !== new URL(page.url() === 'about:blank' ? r.url() : page.url()).origin) w.problems.push(`Anfrage nach außen: ${r.url()}`);
  });
  return w;
}

export async function prepare(page: Page, theme: 'dark' | 'light') {
  await page.addInitScript({ path: join(LIB_DIR, 'inpage.js') });
  await page.addInitScript((t) => {
    try {
      localStorage.setItem('opspulse-theme', t);
    } catch {
      /* ohne Speicher gilt der Standard */
    }
  }, theme);
}

/** Öffnet eine Route und wartet, bis sie steht: Überschrift da, keine Skelette mehr, Netz ruhig. */
export async function open(page: Page, path: string) {
  await page.goto(path);
  await page.waitForSelector('.page h1, .login h1, .empty', { timeout: 30_000 });
  await page.waitForFunction(() => !document.querySelector('[aria-busy="true"]'), undefined, { timeout: 45_000 }).catch(() => undefined);
  await page.evaluate(() => document.fonts.ready);
  // Lazy geladene Teile (Monaco, ECharts) und der erste Schwung Live-Daten.
  await page.waitForLoadState('networkidle', { timeout: 4000 }).catch(() => undefined);
  await page.waitForTimeout(350);
}

export async function staticChecks(page: Page): Promise<string[]> {
  return page.evaluate(() => [...window.__e2e.regions(), ...window.__e2e.horizontal(), ...window.__e2e.overlaps(), ...window.__e2e.truncation(), ...window.__e2e.endOfPage()]);
}

/** Fährt über jedes bedienbare Element im Fenster und prüft Lage, Tooltip und Verschiebung. */
export async function hoverAll(page: Page, root?: string): Promise<{ problems: string[]; count: number }> {
  const targets = await page.evaluate((r) => window.__e2e.hoverTargets(r), root);
  const problems: string[] = [];
  for (const t of targets) {
    const ok = await page.evaluate((i) => window.__e2e.beforeHover(i), t.i);
    if (!ok) continue;
    await page.mouse.move(t.x, t.y);
    if (t.tip) await page.waitForSelector('.tip', { state: 'visible', timeout: 900 }).catch(() => undefined);
    problems.push(...(await page.evaluate(([i, x, y]) => window.__e2e.afterHover(i!, x!, y!), [t.i, t.x, t.y])));
    if (problems.length > 10) break;
  }
  await page.mouse.move(0, 0);
  return { problems: [...new Set(problems)], count: targets.length };
}

/** Geht mit Tab durch die Seite und prüft den Fokusring. */
export async function tabThrough(page: Page, max = 45): Promise<{ problems: string[]; count: number }> {
  const problems: string[] = [];
  const seen = new Set<string>();
  let count = 0;
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  for (let i = 0; i < max; i++) {
    await page.keyboard.press('Tab');
    const s = await page.evaluate(() => window.__e2e.focusState());
    if (s.done) break;
    if (s.key && seen.has(s.key)) break;
    if (s.key) seen.add(s.key);
    count++;
    problems.push(...s.problems);
  }
  return { problems: [...new Set(problems)], count };
}

export async function attach(info: TestInfo, page: Page, problems: string[]) {
  if (problems.length === 0) return;
  await info.attach('befunde.txt', { body: problems.join('\n'), contentType: 'text/plain' });
  await info.attach('seite.png', { body: await page.screenshot(), contentType: 'image/png' });
}

export function expectClean(problems: string[]) {
  expect(problems, problems.join('\n')).toEqual([]);
}
