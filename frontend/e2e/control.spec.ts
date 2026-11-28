import { expect, test, type Page } from '@playwright/test';
import { loadData } from './lib/env';
import { open, prepare, watch } from './lib/page';

/**
 * Die drei Zustände der Steuerung. Die Testinstanz ist nur lesend, deshalb werden die Antworten von
 * /system/status und /overview im Browser umgeschrieben. Es geht um Wortlaut und Sperren der
 * Oberfläche; ausgelöst wird nichts: Dialoge werden geöffnet und abgebrochen.
 */
type State = { name: string; readOnly: boolean; mutations: boolean; segment: string; containers: boolean; host: boolean };
const STATES: State[] = [
  { name: 'ganz aus', readOnly: true, mutations: false, segment: 'Steuerung: nur lesend', containers: false, host: false },
  { name: 'nur Container', readOnly: false, mutations: false, segment: 'Steuerung: nur Container', containers: true, host: false },
  { name: 'ganz an', readOnly: false, mutations: true, segment: 'Steuerung: an', containers: true, host: true },
];

async function mock(page: Page, s: State) {
  await page.route('**/api/v1/system/status', async (route) => {
    const res = await route.fetch();
    const body = (await res.json()) as { read_only: boolean; agent: { host: { mutations_allowed: boolean; unit_allowlist: string[] } | null } };
    body.read_only = s.readOnly;
    if (body.agent.host) {
      body.agent.host.mutations_allowed = s.mutations;
      body.agent.host.unit_allowlist = ['*'];
    }
    await route.fulfill({ response: res, json: body });
  });
  await page.route('**/api/v1/overview', async (route) => {
    const res = await route.fetch();
    const body = (await res.json()) as { read_only: boolean };
    body.read_only = s.readOnly;
    await route.fulfill({ response: res, json: body });
  });
  // Sicherheitsnetz: keine verändernde Anfrage an Container, Units, Caddy oder Quadlets verlässt den Browser.
  await page.route(/\/api\/v1\/(containers|systemd\/units|caddy\/(apply|snapshots)|quadlets)\/.*/, async (route) => {
    if (route.request().method() === 'GET') return route.fallback();
    throw new Error('Der Test hat eine verändernde Anfrage ausgelöst: ' + route.request().url());
  });
}

for (const s of STATES) {
  test.describe(`Steuerung ${s.name}`, () => {
    test.use({ viewport: { width: 1440, height: 900 } });

    test('Statuszeile und Hinweise nennen den Zustand', async ({ page }) => {
      const w = watch(page);
      await prepare(page, 'dark');
      await mock(page, s);
      await open(page, '/');
      await expect(page.locator('.statusline [data-control-state]')).toHaveText(s.segment);
      await page.locator('.statusline [data-control-state]').hover();
      const tip = page.locator('.tip');
      await expect(tip).toBeVisible();
      if (s.name === 'nur Container') {
        await expect(tip).toContainText('Container kannst du steuern');
        await expect(page.locator('.notice', { hasText: 'Host-Befehle sind abgeschaltet' })).toBeVisible();
      }
      if (s.name === 'ganz aus') await expect(page.locator('.notice', { hasText: 'nur lesend' })).toBeVisible();
      if (s.name === 'ganz an') await expect(page.locator('.main .notice-warn')).toHaveCount(0);
      expect(w.problems, w.problems.join('\n')).toEqual([]);
    });

    test('Containerliste: Aktionen und Rückfragen', async ({ page }) => {
      const w = watch(page);
      await prepare(page, 'dark');
      await mock(page, s);
      await open(page, '/containers');
      const restart = page.locator('.tbl button[aria-label$="neu starten…"]').first();
      if (!s.containers) {
        // Nur lesend: keine Schnellaktionen in der Liste, dafür der Hinweis.
        await expect(restart).toHaveCount(0);
        await expect(page.locator('.notice', { hasText: 'nur lesend' })).toBeVisible();
      } else {
        await expect(restart).toBeVisible();
        await expect(restart).not.toHaveAttribute('aria-disabled', 'true');
        await restart.click();
        const dlg = page.locator('.dialog');
        await expect(dlg).toContainText('neu starten?');
        await expect(dlg.locator('button', { hasText: 'Abbrechen' })).toBeFocused();
        await page.keyboard.press('Enter');
        await expect(dlg).toHaveCount(0);
        await page.locator('.tbl button[aria-label$="stoppen…"]').first().click();
        await expect(page.locator('.dialog')).toContainText('stoppen?');
        await expect(page.locator('.dialog .btn-danger')).toHaveText('Stoppen');
        await page.keyboard.press('Escape');
        await expect(page.locator('.dialog')).toHaveCount(0);
      }
      expect(w.problems, w.problems.join('\n')).toEqual([]);
    });

    test('Container-Detail und Unit-Detail sperren getrennt', async ({ page }) => {
      const d = loadData();
      test.skip(!d.container || !d.unit, 'Kein Container oder keine Unit auf diesem Host.');
      const w = watch(page);
      await prepare(page, 'dark');
      await mock(page, s);
      await open(page, '/containers/' + encodeURIComponent(d.container!));
      const stop = page.locator('.page-head button', { hasText: /Stoppen…|Starten/ }).first();
      await expect(stop).toBeVisible();
      if (s.containers) await expect(stop).not.toHaveAttribute('aria-disabled', 'true');
      else await expect(stop).toHaveAttribute('aria-disabled', 'true');
      if (s.containers && (await page.locator('.page-head button', { hasText: 'Stoppen…' }).count())) {
        await page.locator('.page-head button', { hasText: 'Stoppen…' }).click();
        await expect(page.locator('.dialog button', { hasText: 'Abbrechen' })).toBeFocused();
        await page.keyboard.press('Escape');
      }
      await open(page, '/units/' + encodeURIComponent(d.unit!));
      const unitBtn = page.locator('.page-head button', { hasText: /Neu starten…|Starten…/ }).first();
      await expect(unitBtn).toBeVisible();
      if (s.host) await expect(unitBtn).not.toHaveAttribute('aria-disabled', 'true');
      else await expect(unitBtn).toHaveAttribute('aria-disabled', 'true');
      expect(w.problems, w.problems.join('\n')).toEqual([]);
    });
  });
}
