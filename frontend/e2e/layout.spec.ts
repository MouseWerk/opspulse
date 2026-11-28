import { test } from '@playwright/test';
import { loadData, ROUTES, THEMES, WIDTHS } from './lib/env';
import { attach, expectClean, hoverAll, open, prepare, staticChecks, tabThrough, watch } from './lib/page';

/**
 * Jede Route in jeder Breite und in beiden Themes:
 * Konsole und Netz, waagerechtes Rollen, Überlappung, Ende der Seite, gekürzter Text,
 * Hover über alles Bedienbare im Fenster, Fokusring beim Durchgehen mit Tab.
 */
for (const [width, height] of WIDTHS) {
  for (const theme of THEMES) {
    test.describe(`${width} px, ${theme === 'dark' ? 'dunkel' : 'hell'}`, () => {
      test.use({ viewport: { width, height } });
      for (const route of ROUTES) {
        test(route.name, async ({ page }, info) => {
          const path = route.path(loadData());
          test.skip(path == null, 'Auf diesem Host gibt es dafür keinen Eintrag.');
          const w = watch(page);
          await prepare(page, theme);
          await open(page, path!);

          const problems: string[] = [];
          problems.push(...(await staticChecks(page)));
          const hover = await hoverAll(page);
          problems.push(...hover.problems);
          const focus = await tabThrough(page);
          problems.push(...focus.problems);
          problems.push(...w.problems);

          info.annotations.push({ type: 'hover', description: String(hover.count) }, { type: 'fokus', description: String(focus.count) });
          await attach(info, page, problems);
          expectClean(problems);
        });
      }
    });
  }
}
