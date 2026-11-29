import { useEffect, type RefObject } from 'react';

/**
 * Seitenkopf mit Filtern bleibt beim Rollen oben (nur Desktop, siehe components.css).
 *
 * Die Seiten bauen ihren Kopf unterschiedlich: Titel, dann Tabs und Filterleisten, teils mit
 * Hinweisen dazwischen. Statt jede Seite anzupassen, sucht der Rahmen am Anfang der Seite die
 * direkten Kinder `.page-head`, `.tabs` und `.toolbar`, bis der eigentliche Inhalt beginnt.
 * Hinweise (`.notice`) dazwischen rollen weg. Jedes gefundene Element bekommt `data-sticky` und
 * seinen Abstand nach oben (Summe der Höhen davor); die Gesamthöhe steht als `--sticky-h` an
 * `.main`, damit Detailspalten darunter andocken.
 */
const STICKY = '.page-head, .tabs, .toolbar';
const SKIP = '.notice';
/** Mehr als dieser Anteil der Fensterhöhe wäre zu viel festgehaltene Fläche. */
const MAX_SHARE = 0.4;

export function useStickyHead(main: RefObject<HTMLElement | null>, key: string) {
  useEffect(() => {
    const root = main.current;
    const page = root?.querySelector<HTMLElement>(':scope > .page');
    if (!root || !page) return;
    const desktop = window.matchMedia('(min-width: 48rem) and (min-height: 40rem)');
    let frame = 0;

    const clear = () => {
      for (const el of page.querySelectorAll<HTMLElement>(':scope > [data-sticky]')) {
        delete el.dataset.sticky;
        el.style.removeProperty('top');
      }
      root.style.removeProperty('--sticky-h');
    };

    const layout = () => {
      frame = 0;
      clear();
      if (!desktop.matches) return;
      const picked: HTMLElement[] = [];
      for (const el of page.children) {
        if (!(el instanceof HTMLElement)) continue;
        if (el.matches(STICKY)) picked.push(el);
        else if (el.matches(SKIP)) continue;
        else break;
      }
      if (!picked.length || !picked[0]!.matches('.page-head')) return;
      // Erst alle markieren, dann messen: die Markierung ändert Innenabstände (CSS), und die
      // Höhen müssen die endgültigen sein, sonst überlappen Titel und Tabs um diese Differenz.
      picked.forEach((el, i) => (el.dataset.sticky = i === picked.length - 1 ? 'last' : ''));
      const heights = picked.map((el) => el.offsetHeight);
      const total = heights.reduce((a, b) => a + b, 0);
      if (total > root.clientHeight * MAX_SHARE) {
        clear();
        return;
      }
      let top = 0;
      picked.forEach((el, i) => {
        el.style.top = top + 'px';
        top += heights[i]!;
      });
      root.style.setProperty('--sticky-h', top + 'px');
    };
    const schedule = () => {
      if (!frame) frame = requestAnimationFrame(layout);
    };

    // Kanten zeigen, sobald Inhalt darunter rollt.
    const onScroll = () => root.toggleAttribute('data-scrolled', root.scrollTop > 4);

    layout();
    onScroll();
    const ro = new ResizeObserver(schedule);
    ro.observe(root);
    const mo = new MutationObserver(() => {
      ro.disconnect();
      ro.observe(root);
      for (const el of page.children) ro.observe(el);
      schedule();
    });
    mo.observe(page, { childList: true, subtree: true });
    for (const el of page.children) ro.observe(el);
    desktop.addEventListener('change', schedule);
    root.addEventListener('scroll', onScroll, { passive: true });
    return () => {
      cancelAnimationFrame(frame);
      ro.disconnect();
      mo.disconnect();
      desktop.removeEventListener('change', schedule);
      root.removeEventListener('scroll', onScroll);
      clear();
    };
  }, [main, key]);
}
