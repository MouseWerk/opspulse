import AxeBuilder from '@axe-core/playwright';
import { test, type Page } from '@playwright/test';
import { loadData, ROUTES, THEMES } from './lib/env';
import { attach, expectClean, open, prepare } from './lib/page';

/**
 * Barrierefreiheit mit axe-core: WCAG 2.0, 2.1 und 2.2 auf Stufe A und AA, in beiden Themes
 * (Kontrast unterscheidet sich). Ergänzt die Kontrasttests der Tokens (src/test/styles.test.ts)
 * um echte Zustände: fehlende Beschriftungen, falsche Rollen, Kontrast auf echten Flächen.
 * Fokusführung prüft axe nicht; dafür gibt es tabThrough in layout.spec.ts.
 */
const TAGS = ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'];
/** Fremd gezeichnete Bereiche, auf deren Innenleben wir keinen Einfluss haben. */
const EXCLUDE = ['.monaco-editor', '.chart canvas'];

async function scan(page: Page): Promise<string[]> {
  let builder = new AxeBuilder({ page }).withTags(TAGS);
  for (const sel of EXCLUDE) builder = builder.exclude(sel);
  const res = await builder.analyze();
  return res.violations.flatMap((v) =>
    v.nodes.slice(0, 5).map((n) => `${v.impact ?? 'minor'} ${v.id}: ${v.help} -> ${n.target.join(' ')}${n.failureSummary ? ' (' + n.failureSummary.split('\n').slice(1, 2).join(' ').trim() + ')' : ''}`),
  );
}

for (const theme of THEMES) {
  test.describe(`axe, ${theme === 'dark' ? 'dunkel' : 'hell'}`, () => {
    test.use({ viewport: { width: 1440, height: 900 } });
    for (const route of ROUTES) {
      test(route.name, async ({ page }, info) => {
        const path = route.path(loadData());
        test.skip(path == null, 'Auf diesem Host gibt es dafür keinen Eintrag.');
        await prepare(page, theme);
        await open(page, path!);
        const problems = await scan(page);
        await attach(info, page, problems);
        expectClean(problems);
      });
    }

    test('anmeldung', async ({ browser }, info) => {
      const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, storageState: { cookies: [], origins: [] } });
      const page = await ctx.newPage();
      await prepare(page, theme);
      await open(page, '/login');
      const problems = await scan(page);
      await attach(info, page, problems);
      await ctx.close();
      expectClean(problems);
    });
  });
}
