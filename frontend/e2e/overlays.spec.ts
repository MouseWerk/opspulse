import { expect, test, type Page } from '@playwright/test';
import { loadData, THEMES, WIDTHS, type TestData } from './lib/env';
import { attach, expectClean, hoverAll, open, prepare, tabThrough, watch } from './lib/page';

/**
 * Seiten mit Knöpfen, die einen Dialog oder ein Seitenfach öffnen. In OpsPulse enden solche Knöpfe
 * auf „…“ (CONCEPT.md 12.4): das Öffnen ändert nichts, erst der Knopf im Dialog. Die Tests öffnen,
 * prüfen und schließen mit Esc. Sie drücken nie den Knopf, der etwas auslöst.
 */
const DIALOG_ROUTES: { name: string; path: (d: TestData) => string | null }[] = [
  { name: 'alerts-regeln', path: () => '/alerts?tab=rules' },
  { name: 'container-detail', path: (d) => (d.container ? '/containers/' + encodeURIComponent(d.container) : null) },
  { name: 'quadlets', path: () => '/quadlets' },
  { name: 'proxy-routen', path: () => '/proxy/routes' },
  { name: 'units-angeheftet', path: () => '/units' },
  { name: 'updates', path: () => '/host/updates' },
  { name: 'heartbeat-detail', path: (d) => (d.heartbeats[0] ? '/heartbeats/' + d.heartbeats[0] : null) },
  { name: 'tls-detail', path: (d) => (d.tls[0] ? '/tls/' + d.tls[0] : null) },
  { name: 'drift-detail', path: (d) => (d.drift[0] ? '/drift/' + d.drift[0] : null) },
  { name: 'files', path: () => '/files' },
  { name: 'relay-quellen', path: () => '/relay/sources' },
  { name: 'relay-ziele', path: () => '/relay/targets' },
  { name: 'relay-weiterleitungen', path: () => '/relay/routes' },
  { name: 'benutzer', path: () => '/users' },
  { name: 'tokens', path: () => '/tokens' },
  { name: 'konto', path: () => '/account' },
];

/** Zeilen, die beim Anwählen ein Seitenfach öffnen (kein Seitenwechsel). */
const ROW_DRAWERS = ['/alerts', '/audit', '/proxy/certs', '/relay', '/relay/targets', '/users', '/alerts?tab=rules'];

async function overlayChecks(page: Page): Promise<string[]> {
  const problems = await page.evaluate(() => window.__e2e.overlay());
  const hover = await hoverAll(page, '[role="dialog"]');
  problems.push(...hover.problems);
  const focus = await tabThrough(page, 20);
  problems.push(...focus.problems);
  return problems;
}

async function closeOverlay(page: Page): Promise<string[]> {
  await page.keyboard.press('Escape');
  await page.waitForFunction(() => !document.querySelector('[role="dialog"]'), undefined, { timeout: 3000 }).catch(() => undefined);
  if ((await page.locator('[role="dialog"]').count()) > 0) return ['Esc schließt den Dialog nicht'];
  return [];
}

for (const [width, height] of WIDTHS) {
  for (const theme of THEMES) {
    test.describe(`Überlagerungen, ${width} px, ${theme === 'dark' ? 'dunkel' : 'hell'}`, () => {
      test.use({ viewport: { width, height } });

      test('Befehlspalette öffnet, sucht und schließt', async ({ page }, info) => {
        const w = watch(page);
        await prepare(page, theme);
        await open(page, '/');
        const problems: string[] = [];
        if (width < 768) await page.locator('.topbar button[aria-label="Suchen und springen"]').click();
        else await page.keyboard.press('Control+k');
        await page.waitForSelector('.dialog.palette');
        problems.push(...(await page.evaluate(() => window.__e2e.overlay())));
        problems.push(...(await hoverAll(page, '.dialog.palette')).problems);
        await page.locator('.palette-input input').fill('heart');
        await page.waitForTimeout(150);
        problems.push(...(await page.evaluate(() => window.__e2e.overlay())));
        await page.locator('.palette-input input').fill('gibtesnichtxyz');
        await page.waitForTimeout(150);
        problems.push(...(await page.evaluate(() => window.__e2e.overlay())));
        problems.push(...(await closeOverlay(page)));
        problems.push(...w.problems);
        await attach(info, page, problems);
        expectClean(problems);
      });

      test('Navigation: Fach mobil, Umschalter ab 768 px', async ({ page }, info) => {
        const w = watch(page);
        await prepare(page, theme);
        await open(page, '/');
        const problems: string[] = [];
        if (width < 768) {
          await page.locator('.tabbar button', { hasText: 'Mehr' }).click();
          await page.waitForSelector('.nav-drawer');
          problems.push(...(await page.evaluate(() => window.__e2e.overlay())));
          problems.push(...(await page.evaluate(() => window.__e2e.overlaps(document.querySelector('.nav-drawer')!))));
          problems.push(...(await hoverAll(page, '.nav-drawer')).problems);
          await page.locator('.nav-drawer a', { hasText: 'Heartbeats' }).click();
          await page.waitForURL('**/heartbeats');
          if ((await page.locator('.nav-drawer').count()) > 0) problems.push('Das Fach bleibt nach dem Seitenwechsel offen');
        } else {
          // Beide Formen der Seitenleiste: Fuß sichtbar, nichts läuft über, nichts überlappt.
          for (let i = 0; i < 2; i++) {
            await page.locator('.shell > .nav .nav-toggle').click();
            await page.waitForTimeout(250);
            problems.push(...(await page.evaluate(() => window.__e2e.horizontal())));
            problems.push(...(await page.evaluate(() => window.__e2e.overlaps(document.querySelector('.shell > .nav')!))));
            const foot = await page.locator('.shell > .nav .nav-foot').boundingBox();
            if (!foot || foot.y + foot.height > height - 27) problems.push('Der Fuß der Seitenleiste liegt nicht ganz im Fenster');
          }
          const pref = await page.evaluate(() => localStorage.getItem('opspulse-nav'));
          if (pref !== null) problems.push(`Zweimal Umschalten sollte die Wahl der Breite überlassen, gespeichert ist „${pref}“`);
        }
        problems.push(...w.problems);
        await attach(info, page, problems);
        expectClean(problems);
      });

      for (const route of DIALOG_ROUTES) {
        test(`Dialoge auf ${route.name}`, async ({ page }, info) => {
          const path = route.path(loadData());
          test.skip(path == null, 'Auf diesem Host gibt es dafür keinen Eintrag.');
          const w = watch(page);
          await prepare(page, theme);
          await open(page, path!);
          const problems: string[] = [];
          // Jeder sichtbare, nicht gesperrte Knopf, dessen Name auf „…“ endet.
          const labels = await page.evaluate(() =>
            [...document.querySelectorAll<HTMLElement>('.main button')]
              .filter((b) => b.checkVisibility() && b.getAttribute('aria-disabled') !== 'true')
              .map((b) => (b.getAttribute('aria-label') || b.textContent || '').trim())
              .filter((t) => t.endsWith('…')),
          );
          const unique = [...new Set(labels)].slice(0, 6);
          for (const label of unique) {
            const btn = page.locator('.main button', { hasText: label }).or(page.locator(`.main button[aria-label="${label.replace(/"/g, '\\"')}"]`)).first();
            await btn.scrollIntoViewIfNeeded();
            await btn.click();
            const opened = await page.waitForSelector('[role="dialog"]', { timeout: 4000 }).catch(() => null);
            if (!opened) {
              problems.push(`„${label}“ öffnet keinen Dialog, obwohl der Name auf „…“ endet`);
              continue;
            }
            await page.waitForTimeout(250);
            problems.push(...(await overlayChecks(page)).map((p) => `[${label}] ${p}`));
            problems.push(...(await closeOverlay(page)));
          }
          problems.push(...w.problems);
          info.annotations.push({ type: 'dialoge', description: String(unique.length) });
          await attach(info, page, problems);
          expectClean(problems);
        });
      }

      test('Zeilen öffnen ihr Seitenfach', async ({ page }, info) => {
        const w = watch(page);
        await prepare(page, theme);
        const problems: string[] = [];
        for (const path of ROW_DRAWERS) {
          await open(page, path);
          const row = page.locator('.main .tbl tbody tr[data-href]').first();
          if ((await row.count()) === 0) continue;
          await row.locator('td').first().click();
          const opened = await page.waitForSelector('[role="dialog"]', { timeout: 3000 }).catch(() => null);
          if (!opened) continue;
          await page.waitForTimeout(250);
          problems.push(...(await overlayChecks(page)).map((p) => `[${path}] ${p}`));
          problems.push(...(await closeOverlay(page)));
        }
        problems.push(...w.problems);
        await attach(info, page, problems);
        expectClean(problems);
      });

      test('Meldung verdeckt keine Hauptaktion', async ({ page }, info) => {
        const d = loadData();
        test.skip(d.heartbeats.length === 0, 'Keine Testdaten.');
        const w = watch(page);
        await prepare(page, theme);
        const problems: string[] = [];
        // Auslöser ohne Wirkung auf den Host: ein Test-Heartbeat wird pausiert und gleich wieder fortgesetzt.
        await open(page, '/heartbeats/' + d.heartbeats[1]);
        const pause = page.locator('.detail button', { hasText: 'Pausieren' });
        await pause.scrollIntoViewIfNeeded();
        await pause.click();
        await page.waitForSelector('[data-sonner-toast]', { timeout: 5000 });
        await page.waitForTimeout(450);
        problems.push(...(await page.evaluate(() => window.__e2e.toasts())));
        // Mit offener Meldung ein Seitenfach und einen Dialog öffnen: deren Knöpfe müssen frei bleiben.
        await page.locator('.page-head button', { hasText: 'Heartbeat anlegen' }).click();
        await page.waitForSelector('.drawer');
        await page.waitForTimeout(250);
        problems.push(...(await page.evaluate(() => window.__e2e.toasts())).map((p) => '[Seitenfach] ' + p));
        await closeOverlay(page);
        await page.locator('.detail button', { hasText: 'Löschen' }).click();
        await page.waitForSelector('.dialog');
        await page.waitForTimeout(250);
        problems.push(...(await page.evaluate(() => window.__e2e.toasts())).map((p) => '[Dialog] ' + p));
        await expect(page.locator('.dialog button', { hasText: 'Abbrechen' })).toBeFocused();
        await closeOverlay(page);
        const resume = page.locator('.detail button', { hasText: 'Fortsetzen' });
        await resume.click();
        await page.waitForSelector('.detail button:has-text("Pausieren")');
        problems.push(...w.problems);
        await attach(info, page, problems);
        expectClean(problems);
      });
    });
  }
}
