import { expect, test } from '@playwright/test';
import { loadData, ROUTES, THEMES } from './lib/env';
import { open, prepare } from './lib/page';

/**
 * Pixel-Vergleich gegen gespeicherte Baselines (je Plattform, siehe playwright.config.ts).
 * Findet, was die geometrischen Prüfungen nicht sehen: falsche Farben, verrutschte Abstände,
 * fehlende Icons, falsche Schrift.
 *
 * Flüchtiges wird maskiert: Zeitangaben, Diagramme, Live-Punkte, die Uhr der Statuszeile und
 * die wandernde Pulslinie der Anmeldung. Verlässliche Baselines entstehen nur im Container
 * (gleiche Schriften, gleiche Darstellung), deshalb läuft diese Suite im Playwright-Image,
 * siehe tools/e2e/run.sh.
 */
const VISUAL_WIDTHS: [number, number][] = [
  [390, 844],
  [1440, 900],
];
/** Seiten, deren Inhalt von festen Testdaten (Fake-Agent) abhängt; Detailseiten über das Setup. */
const SKIP = new Set(['alerts-erledigt', 'nicht-gefunden']);

const MASK = ['time', '.chart', '.chart-wrap', '.live-dot', '.statusline', '.topbar .host', '.pulse', '.spark', '.log', '.stream-state', '[data-volatile]'];

for (const [width, height] of VISUAL_WIDTHS) {
  for (const theme of THEMES) {
    test.describe(`Pixel ${width} px, ${theme === 'dark' ? 'dunkel' : 'hell'}`, () => {
      test.use({ viewport: { width, height } });
      for (const route of ROUTES.filter((r) => !SKIP.has(r.name))) {
        test(route.name, async ({ page }) => {
          const path = route.path(loadData());
          test.skip(path == null, 'Auf diesem Host gibt es dafür keinen Eintrag.');
          await prepare(page, theme);
          await open(page, path!);
          await expect(page).toHaveScreenshot(`${route.name}-${width}-${theme}.png`, {
            fullPage: false,
            animations: 'disabled',
            caret: 'hide',
            mask: MASK.map((s) => page.locator(s)),
            maxDiffPixelRatio: 0.01,
          });
        });
      }

      test('anmeldung', async ({ browser }) => {
        const ctx = await browser.newContext({ viewport: { width, height }, storageState: { cookies: [], origins: [] }, reducedMotion: 'reduce' });
        const page = await ctx.newPage();
        await prepare(page, theme);
        await open(page, '/login');
        await expect(page).toHaveScreenshot(`anmeldung-${width}-${theme}.png`, {
          animations: 'disabled',
          caret: 'hide',
          mask: [page.locator('.login-pulse'), page.locator('.cursor')],
          maxDiffPixelRatio: 0.01,
        });
        await ctx.close();
      });
    });
  }
}
