import { expect, test, type Page } from '@playwright/test';
import { open, prepare, watch } from './lib/page';

/** Verlauf mit drei Versionen vortäuschen: die Testinstanz hat nur eine und darf keine neue anwenden. */
async function mockSnapshots(page: Page) {
  const text = (extra: string) => `{\n\temail admin@example.internal\n}\n\ncloud.example.internal {\n\treverse_proxy 127.0.0.1:8080\n${extra}}\n`;
  const content: Record<number, string> = { 1: text(''), 2: text('\tencode gzip\n'), 3: text('\tencode zstd gzip\n\theader Strict-Transport-Security "max-age=31536000"\n') };
  const snap = (id: number) => ({
    id, created_at: `2026-11-2${id}T10:00:00.000Z`, created_by_user_id: 1, author_name: 'admin', source: 'editor', comment: 'Version ' + id, sha256: String(id).repeat(64),
    size_bytes: content[id]!.length, parent_id: id > 1 ? id - 1 : null, rollback_of_id: null, validation_status: 'valid', apply_status: 'applied', apply_error: null,
    applied_at: `2026-11-2${id}T10:00:00.000Z`, reload_method: 'admin_api', is_active: id === 3,
  });
  await page.route('**/api/v1/caddy/snapshots', (route) => route.fulfill({ json: [snap(3), snap(2), snap(1)] }));
  await page.route(/\/api\/v1\/caddy\/snapshots\/(\d+)$/, (route) => {
    const id = Number(/(\d+)$/.exec(new URL(route.request().url()).pathname)![1]);
    return route.fulfill({ json: { ...snap(id), content: content[id], validation_output: '', diff_from_parent: null } });
  });
}

for (const [width, height] of [[1440, 900], [390, 844]] as const) {
  test.describe(`Caddy-Verlauf vergleichen, ${width} px`, () => {
    test.use({ viewport: { width, height } });
    test('zwei beliebige Versionen', async ({ page }) => {
      const w = watch(page);
      await prepare(page, 'dark');
      await mockSnapshots(page);
      await open(page, '/proxy');
      const version = (n: number) => page.locator('.version', { hasText: `Version ${n},` });
      await version(2).scrollIntoViewIfNeeded();
      await version(2).click();
      // Standard: gegen die aktive Version.
      await expect(page.locator('.diff-head')).toContainText('Version 3');
      await expect(page.locator('.diff-head')).toContainText('Version 2');
      // Beliebige Basis wählen: 1 gegen 2.
      await page.locator('#caddy-compare').selectOption('1');
      await expect(page.locator('.diff-head')).toContainText('Version 1 gegen Version 2');
      await expect(page.locator('.diff-body .dl.add')).toHaveCount(1);
      await expect(page.locator('.diff-body .dl.add')).toContainText('encode gzip');
      await expect(page.locator('.diff-body .dl.del')).toHaveCount(0);
      // Auch die aktive Version lässt sich gegen eine ältere vergleichen.
      await version(3).click();
      await expect(page.locator('.diff-head')).toContainText('Version 1 gegen Version 3');
      await expect(page.locator('.diff-body .dl.add')).toHaveCount(2);
      // Kein waagerechtes Rollen der Seite, auch am Telefon.
      expect(await page.evaluate(() => window.__e2e.horizontal())).toEqual([]);
      expect(w.problems, w.problems.join('\n')).toEqual([]);
    });
  });
}

test.describe('Audit-Export', () => {
  test.use({ viewport: { width: 1440, height: 900 } });

  test('Admins sehen den Export, der Link trägt Format und Filter', async ({ page }) => {
    const w = watch(page);
    await prepare(page, 'dark');
    await open(page, '/audit?outcome=denied&range=30');
    await page.locator('.page-head button', { hasText: 'Exportieren…' }).click();
    const dlg = page.locator('.dialog');
    await expect(dlg).toContainText('exakte Format für die Prüfung der Hash-Kette');
    const link = dlg.locator('a', { hasText: 'Herunterladen' });
    // Nicht klicken: der Export schreibt einen Eintrag ins Audit-Log. Geprüft wird die Adresse.
    let href = new URL((await link.getAttribute('href'))!, page.url());
    expect(href.pathname).toBe('/api/v1/audit/export');
    expect(href.searchParams.get('format')).toBe('csv');
    expect(href.searchParams.get('outcome')).toBe('denied');
    expect(Date.now() - new Date(href.searchParams.get('since')!).getTime()).toBeGreaterThan(29 * 86_400_000);
    await dlg.getByText('JSONL', { exact: true }).click();
    href = new URL((await link.getAttribute('href'))!, page.url());
    expect(href.searchParams.get('format')).toBe('jsonl');
    expect(await page.evaluate(() => window.__e2e.overlay())).toEqual([]);
    await page.keyboard.press('Escape');
    await expect(dlg).toHaveCount(0);
    expect(w.problems, w.problems.join('\n')).toEqual([]);
  });

  test('Operatoren sehen das Audit-Log, aber keinen Export', async ({ page, browser, baseURL }) => {
    // Einen Operator anlegen (nur in der Datenbank von OpsPulse), mit ihm anmelden, wieder löschen.
    const csrf = await page.request.get('/api/v1/auth/me').then(async (r) => ((await r.json()) as { csrf_token: string }).csrf_token);
    const name = 'e2e-operator-' + Date.now();
    const created = await page.request.post('/api/v1/users', { headers: { 'X-CSRF-Token': csrf }, data: { username: name, role: 'operator', password: 'e2e-passwort-operator-1', must_change_password: false } });
    expect(created.ok()).toBe(true);
    const id = ((await created.json()) as { id: number }).id;
    const ctx = await browser.newContext({ baseURL, storageState: { cookies: [], origins: [] }, viewport: { width: 1440, height: 900 } });
    try {
      const p = await ctx.newPage();
      await prepare(p, 'dark');
      await p.goto('/login');
      await p.fill('input[name=username]', name);
      await p.fill('input[name=password]', 'e2e-passwort-operator-1');
      await p.click('button[type=submit]');
      await p.waitForSelector('.shell');
      await open(p, '/audit');
      await expect(p.locator('.tbl tbody tr').first()).toBeVisible();
      await expect(p.locator('button', { hasText: 'Exportieren' })).toHaveCount(0);
    } finally {
      await ctx.close();
      await page.request.delete('/api/v1/users/' + id, { headers: { 'X-CSRF-Token': csrf } });
    }
  });
});

test.describe('Editor', () => {
  test.use({ viewport: { width: 1440, height: 900 } });

  test('Monaco lädt aus dem eigenen Bundle, färbt die Caddyfile ein und kann suchen', async ({ page }) => {
    const w = watch(page);
    const outside: string[] = [];
    page.on('request', (r) => {
      if (!r.url().startsWith(new URL(page.url() === 'about:blank' ? r.url() : page.url()).origin) && !/^(data|blob):/.test(r.url())) outside.push(r.url());
    });
    await prepare(page, 'dark');
    await open(page, '/proxy');
    await page.waitForSelector('.monaco-editor .view-line', { timeout: 20_000 });
    // Eigene Sprache: mehrere Token-Farben, nicht nur Fließtext.
    await expect.poll(() => page.evaluate(() => new Set([...document.querySelectorAll('.monaco-editor .view-line span span')].map((s) => s.className)).size), { timeout: 10_000 }).toBeGreaterThan(2);
    // Der Worker des Editors kommt von der eigenen Adresse oder als Blob, nie von außen.
    expect(page.workers().every((wk) => wk.url().startsWith('blob:') || wk.url().startsWith(new URL(page.url()).origin))).toBe(true);
    await page.locator('.monaco-editor .view-lines').click();
    await page.keyboard.press('Control+f');
    await expect(page.locator('.monaco-editor .find-widget')).toBeVisible();
    await page.keyboard.press('Escape');
    expect(outside, 'Anfragen nach außen').toEqual([]);
    expect(w.problems, w.problems.join('\n')).toEqual([]);
  });
});
