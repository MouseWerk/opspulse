import { expect, test, type Page } from '@playwright/test';
import { loadData } from './lib/env';
import { open, prepare, watch } from './lib/page';

/** Live-Ströme: „Ältere laden“ setzt oben an und hält die Leseposition; eine Trennung hinterlässt keine Doppelten. */
const lines = (page: Page) => page.locator('.log .log-line');
const texts = (page: Page) => page.evaluate(() => [...document.querySelectorAll('.log .log-line')].map((l) => (l.querySelector('time')?.textContent ?? '') + ' ' + (l.querySelector('.msg')?.textContent ?? '')));

for (const kind of ['journal', 'container'] as const) {
  test.describe(`Strom: ${kind}`, () => {
    test.use({ viewport: { width: 1440, height: 900 } });

    test('Ältere laden', async ({ page }) => {
      const d = loadData();
      const path = kind === 'journal' ? '/units?tab=journal' : d.container ? '/containers/' + encodeURIComponent(d.container) : null;
      test.skip(path == null, 'Kein Container auf diesem Host.');
      const w = watch(page);
      await prepare(page, 'dark');
      await open(page, path!);
      await expect(lines(page).first()).toBeVisible({ timeout: 15_000 });
      await page.waitForTimeout(800);
      const before = await lines(page).count();
      const firstBefore = (await texts(page))[0];
      const older = page.locator('.log-older button');
      test.skip((await older.count()) === 0, 'Der Strom hat keine älteren Zeilen.');
      await page.locator('.log').evaluate((el) => (el.scrollTop = 0));
      await older.click();
      // Fertig ist das Nachladen, wenn oben eine andere Zeile steht oder es nichts Älteres gibt.
      // Die Zeilenzahl taugt dafür nicht: im Journal kommen laufend neue Zeilen unten dazu.
      await expect.poll(async () => (await texts(page))[0] !== firstBefore || (await page.locator('.log-older .subtle').count()) > 0, { timeout: 30_000 }).toBe(true);
      const after = await texts(page);
      expect(after.length).toBeGreaterThanOrEqual(before);
      if (after[0] !== firstBefore) {
        // Die bisher erste Zeile steht noch da, jetzt weiter unten, und bleibt im Blick.
        const idx = after.indexOf(firstBefore!);
        expect(idx).toBeGreaterThan(0);
        const visible = await lines(page).nth(idx).evaluate((el) => {
          const r = el.getBoundingClientRect();
          const b = el.closest('.log')!.getBoundingClientRect();
          return r.bottom > b.top && r.top < b.bottom;
        });
        expect(visible, 'Die Leseposition springt beim Nachladen').toBe(true);
        // Zeitstempel bleiben aufsteigend sortiert: Älteres steht oben.
        const stamps = await page.evaluate(() => [...document.querySelectorAll('.log .log-line time')].map((t) => t.textContent ?? ''));
        const days = await page.locator('.log .log-day').count();
        if (days <= 1) expect([...stamps].sort()).toEqual(stamps);
      }
      await expect(page.locator('.log-gap')).toHaveCount(0);
      expect(w.problems, w.problems.join('\n')).toEqual([]);
    });

    test('Trennung: Lücke wird gefüllt, keine Doppelten, kein Lückenzeichen', async ({ page }) => {
      const d = loadData();
      const path = kind === 'journal' ? '/units?tab=journal' : d.container ? '/containers/' + encodeURIComponent(d.container) : null;
      test.skip(path == null, 'Kein Container auf diesem Host.');
      await prepare(page, 'dark');
      // Jede geöffnete Verbindung merken, damit der Test sie kappen kann.
      await page.addInitScript(() => {
        const Original = window.EventSource;
        const streams: EventSource[] = [];
        (window as unknown as { __streams: EventSource[] }).__streams = streams;
        window.EventSource = class extends Original {
          constructor(url: string | URL, init?: EventSourceInit) {
            super(url, init);
            streams.push(this);
          }
        };
      });
      await open(page, path!);
      await expect(lines(page).first()).toBeVisible({ timeout: 15_000 });
      await page.waitForTimeout(800);
      const before = await texts(page);
      // Die Verbindung kappen, wie es ein Netzabbruch täte: geschlossen und mit Fehler gemeldet.
      // Die Oberfläche baut dann nach fünf Sekunden von selbst eine neue auf.
      const dropped = await page.evaluate(() => {
        const list = (window as unknown as { __streams: EventSource[] }).__streams.filter((e) => /\/(logs|journal)\/stream/.test(e.url) && e.readyState !== 2);
        for (const es of list) {
          es.close();
          es.onerror?.(new Event('error'));
        }
        return list.length;
      });
      expect(dropped).toBeGreaterThan(0);
      await expect(page.locator('.log .log-day', { hasText: 'Verbindung war von' })).toBeVisible({ timeout: 30_000 });
      await page.waitForTimeout(2500);
      await expect(page.locator('.log-gap')).toHaveCount(0);
      const after = await texts(page);
      // Jede Zeile von vorher steht genau so oft da wie vorher: der wiederholte Rückblick hat nichts verdoppelt.
      const count = (list: string[]) => list.reduce<Record<string, number>>((m, t) => ((m[t] = (m[t] ?? 0) + 1), m), {});
      const a = count(after);
      const b = count(before);
      const doubled = Object.keys(b).filter((k) => (a[k] ?? 0) > b[k]!);
      expect(doubled, 'Doppelte Zeilen nach dem Wiederverbinden').toEqual([]);
      expect(after.length).toBeGreaterThanOrEqual(before.length);
    });
  });
}
