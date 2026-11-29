// Läuft im Browser (addInitScript). Sammelt Geometrie und meldet Layoutfehler als Klartext.
// Bewusst ohne Abhängigkeiten und ohne Build, damit die Prüfung dasselbe sieht wie ein Mensch.
(() => {
  /** Bereiche, in denen sich Inhalt laufend bewegt oder die ein fremdes Widget zeichnet. */
  const VOLATILE = '.monaco-editor, .chart, [data-sonner-toaster], .log';
  /** Beabsichtigte Schichtung: liegt über Inhalt und darf das. */
  const LAYERED = 'th, .drawer-head, .drawer-foot, .stream-jump, .skip, .tip, .input-icon > button';
  /** Rollbereiche, die waagerecht rollen dürfen (Code, Diff, Logs ohne Umbruch, Tab-Leisten). */
  const MAY_SCROLL_X = '.code, .codeview, .diff-body, .rules-pre, .copyline code, .tabs, .log, .monaco-editor *, .chips, pre';
  const INTERACTIVE = 'a[href], button, input:not([type="hidden"]), select, textarea, summary, [role="tab"], [role="switch"], [role="option"], [tabindex]:not([tabindex="-1"])';
  const HOVERABLE = 'a[href], button, summary, [role="tab"], [role="option"], [role="menuitem"], tr[data-href], .version, .dropzone';

  const round = (n) => Math.round(n * 10) / 10;
  const name = (el) => {
    if (!el) return '(nichts)';
    const cls = typeof el.className === 'string' && el.className ? '.' + el.className.trim().split(/\s+/).slice(0, 2).join('.') : '';
    const text = (el.getAttribute('aria-label') || el.textContent || '').trim().replace(/\s+/g, ' ').slice(0, 40);
    return `<${el.tagName.toLowerCase()}${cls}>${text ? ' „' + text + '“' : ''}`;
  };
  const isVisible = (el) => {
    if (!el.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })) return false;
    const r = el.getBoundingClientRect();
    return r.width >= 2 && r.height >= 2;
  };
  const intersect = (a, b) => {
    const w = Math.min(a.right, b.right) - Math.max(a.left, b.left);
    const h = Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top);
    return w > 1 && h > 1 ? { w, h } : null;
  };
  const rectOf = (r) => ({ left: r.left, top: r.top, right: r.right, bottom: r.bottom });

  /** Oberste Ebene, in der ein Element liegt: Dialog, Seitenfach, Navigation, Inhalt, Statuszeile. */
  function layerOf(el) {
    return el.closest('[role="dialog"], .nav, .statusline, .topbar, .tabbar, .main') || document.body;
  }

  /** Sichtbarer Ausschnitt: an allen Rollbereichen unterhalb der Ebene beschnitten. */
  function clip(el, rect, layer) {
    const out = rectOf(rect);
    // Beim Element selbst beginnen: Text, der in seinem eigenen Kasten abgeschnitten wird, ist nicht zu sehen.
    for (let p = el; p && p !== layer && p !== document.body; p = p.parentElement) {
      const cs = getComputedStyle(p);
      if (cs.overflowX === 'visible' && cs.overflowY === 'visible') continue;
      const pr = p.getBoundingClientRect();
      if (cs.overflowX !== 'visible') {
        out.left = Math.max(out.left, pr.left);
        out.right = Math.min(out.right, pr.right);
      }
      if (cs.overflowY !== 'visible') {
        out.top = Math.max(out.top, pr.top);
        out.bottom = Math.min(out.bottom, pr.bottom);
      }
    }
    return out.right - out.left >= 2 && out.bottom - out.top >= 2 ? out : null;
  }

  /** Alle Kästen, die Text tragen oder bedienbar sind. */
  function collect(root) {
    const items = [];
    const seenInteractive = new Set();
    for (const el of root.querySelectorAll(INTERACTIVE)) {
      if (el.closest(VOLATILE) || !isVisible(el)) continue;
      const layer = layerOf(el);
      const rects = [];
      const list = getComputedStyle(el).display === 'inline' ? el.getClientRects() : [el.getBoundingClientRect()];
      for (const r of list) {
        const c = clip(el, r, layer);
        if (c) rects.push(c);
      }
      if (rects.length) {
        items.push({ el, rects, layer, layered: Boolean(el.closest(LAYERED)), kind: 'bedienbar' });
        seenInteractive.add(el);
      }
    }
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    const range = document.createRange();
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      if (!node.nodeValue || !node.nodeValue.trim()) continue;
      const el = node.parentElement;
      if (!el || el.closest(VOLATILE) || el.closest('option, script, style, .sr') || !isVisible(el)) continue;
      if (seenInteractive.has(el)) continue;
      const cs = getComputedStyle(el);
      const lineHeight = parseFloat(cs.lineHeight) || parseFloat(cs.fontSize) * 1.2;
      const layer = layerOf(el);
      range.selectNodeContents(node);
      const rects = [];
      for (const r of range.getClientRects()) {
        if (r.width < 1 || r.height < 1) continue;
        // Der Kasten einer Zeile ist ihre Zeilenhöhe, nicht die Höhe der Schrift mit Ober- und Unterlänge.
        const extra = Math.max(0, r.height - lineHeight) / 2;
        const c = clip(el, { left: r.left, right: r.right, top: r.top + extra, bottom: r.bottom - extra }, layer);
        if (c) rects.push(c);
      }
      if (rects.length) items.push({ el, rects, layer, layered: Boolean(el.closest(LAYERED)), kind: 'Text' });
    }
    return items;
  }

  /** Überlappung zwischen Kästen derselben Ebene, die nicht ineinander liegen. */
  function overlaps(root) {
    const items = collect(root || document.body);
    const problems = [];
    const seen = new Set();
    for (let i = 0; i < items.length; i++) {
      const a = items[i];
      if (a.layered) continue;
      for (let j = i + 1; j < items.length; j++) {
        const b = items[j];
        if (b.layered || a.layer !== b.layer || a.el === b.el) continue;
        if (a.el.contains(b.el) || b.el.contains(a.el)) continue;
        let hit = null;
        for (const ra of a.rects) {
          for (const rb of b.rects) {
            hit = intersect(ra, rb);
            if (hit) break;
          }
          if (hit) break;
        }
        if (!hit) continue;
        const key = name(a.el) + '|' + name(b.el);
        if (seen.has(key)) continue;
        seen.add(key);
        problems.push(`Überlappung ${round(hit.w)}×${round(hit.h)} px: ${a.kind} ${name(a.el)} und ${b.kind} ${name(b.el)}`);
        if (problems.length >= 12) return problems;
      }
    }
    return problems;
  }

  /** Kein waagerechtes Rollen: Dokument, Inhalt und jeder Behälter, der dafür nicht gedacht ist. */
  function horizontal() {
    const problems = [];
    const doc = document.documentElement;
    if (doc.scrollWidth > window.innerWidth + 1) problems.push(`Das Dokument ist ${doc.scrollWidth - window.innerWidth} px breiter als das Fenster`);
    for (const el of document.querySelectorAll('.main, .page, .panel, .tbl-wrap, .toolbar, .page-head, .drawer, .drawer-body, .dialog, .dlg-body, .editor-bar, .diff-head, .stream-bar, .statusline, .topbar, .tabbar, .nav, .notice, .kv, .split, .grid, .stack')) {
      if (!isVisible(el) || el.matches(MAY_SCROLL_X)) continue;
      if (el.scrollWidth > el.clientWidth + 1) problems.push(`${name(el)} läuft waagerecht über: ${el.scrollWidth - el.clientWidth} px`);
    }
    // Rollbereiche, die niemand so gedacht hat.
    for (const el of document.querySelectorAll('.main *')) {
      if (el.closest(VOLATILE) || el.matches(MAY_SCROLL_X) || el.closest('.code, .codeview, .diff-body')) continue;
      const cs = getComputedStyle(el);
      if ((cs.overflowX === 'auto' || cs.overflowX === 'scroll') && el.scrollWidth > el.clientWidth + 1 && isVisible(el)) problems.push(`${name(el)} braucht einen waagerechten Rollbalken: ${el.scrollWidth - el.clientWidth} px`);
    }
    // Statuszeile und Kopfzeile schneiden ab statt zu rollen: dort darf nichts über den Rand ragen.
    for (const bar of document.querySelectorAll('.statusline, .topbar')) {
      if (!isVisible(bar)) continue;
      const br = bar.getBoundingClientRect();
      for (const child of bar.children) {
        if (!isVisible(child)) continue;
        const r = child.getBoundingClientRect();
        if (r.right > br.right + 1 || r.left < br.left - 1) problems.push(`${name(bar)} schneidet ${name(child)} ab (${round(r.right - br.right)} px über den Rand)`);
      }
    }
    return [...new Set(problems)].slice(0, 12);
  }

  /** Die großen Bereiche des Rahmens dürfen sich nicht überlagern. */
  function regions() {
    const problems = [];
    const list = [...document.querySelectorAll('.nav, .main, .statusline, .topbar, .tabbar')].filter(isVisible);
    for (let i = 0; i < list.length; i++) {
      for (let j = i + 1; j < list.length; j++) {
        const hit = intersect(list[i].getBoundingClientRect(), list[j].getBoundingClientRect());
        if (hit) problems.push(`Bereiche überlagern sich: ${name(list[i])} und ${name(list[j])} um ${round(hit.w)}×${round(hit.h)} px`);
      }
    }
    return problems;
  }

  /** Gekürzter Text braucht den vollen Text als title oder aria-label. */
  function truncation() {
    const problems = [];
    for (const el of document.querySelectorAll('body *')) {
      if (el.closest(VOLATILE) || !isVisible(el)) continue;
      const cs = getComputedStyle(el);
      if (cs.textOverflow !== 'ellipsis' || cs.overflowX === 'visible') continue;
      if (el.scrollWidth <= el.clientWidth + 1) continue;
      const full = (el.textContent || '').trim();
      const holder = el.closest('[title], [aria-label]');
      const given = holder ? holder.getAttribute('title') || holder.getAttribute('aria-label') || '' : '';
      if (!given || (full.length > 3 && !given.includes(full.slice(0, Math.min(12, full.length))))) problems.push(`Gekürzter Text ohne vollen Text im title: ${name(el)}`);
    }
    return problems.slice(0, 8);
  }

  /** Das Ende des Inhalts muss sich über Statuszeile und Tab-Leiste in den Blick rollen lassen. */
  function endOfPage() {
    const main = document.querySelector('.main');
    const page = document.querySelector('.main .page');
    if (!main || !page) return [];
    const before = main.scrollTop;
    main.scrollTop = main.scrollHeight;
    const problems = [];
    let last = null;
    const all = page.querySelectorAll('*');
    for (let i = all.length - 1; i >= 0; i--) {
      const el = all[i];
      if (isVisible(el) && !el.closest(VOLATILE) && el.children.length === 0) {
        last = el;
        break;
      }
    }
    if (last) {
      const r = last.getBoundingClientRect();
      const mr = main.getBoundingClientRect();
      if (r.bottom > mr.bottom + 1) problems.push(`Das letzte Element ${name(last)} bleibt ${round(r.bottom - mr.bottom)} px unter dem sichtbaren Inhalt`);
      const x = Math.min(Math.max(r.left + r.width / 2, 1), window.innerWidth - 2);
      const y = Math.min(r.bottom - 2, window.innerHeight - 1);
      const top = document.elementFromPoint(x, y);
      if (top && !main.contains(top)) problems.push(`Das letzte Element ${name(last)} liegt hinter ${name(top)}`);
    }
    main.scrollTop = before;
    return problems;
  }

  /** Ziele für die Hover-Prüfung: alles Bedienbare, dessen Mitte im Fenster liegt. */
  function hoverTargets(rootSelector) {
    const root = rootSelector ? document.querySelector(rootSelector) : document.body;
    const out = [];
    if (!root) return out;
    let i = 0;
    for (const el of root.querySelectorAll(HOVERABLE)) {
      if (el.closest(VOLATILE) || !isVisible(el)) continue;
      if (!rootSelector && el.closest('[role="dialog"]')) continue;
      const layer = layerOf(el);
      const c = clip(el, el.getBoundingClientRect(), layer === document.querySelector('.main') ? null : layer);
      if (!c) continue;
      const x = (c.left + c.right) / 2;
      const y = (c.top + c.bottom) / 2;
      if (x < 1 || y < 1 || x > window.innerWidth - 1 || y > window.innerHeight - 1) continue;
      // Liegt die Mitte im beschnittenen Teil eines Rollbereichs, ist das Element dort nicht zu sehen.
      const visiblePart = clip(el, el.getBoundingClientRect(), document.body);
      if (!visiblePart || x < visiblePart.left || x > visiblePart.right || y < visiblePart.top || y > visiblePart.bottom) continue;
      el.setAttribute('data-e2e-hover', String(i));
      out.push({ i, x, y, tip: el.hasAttribute('data-state'), label: name(el) });
      i++;
    }
    return out;
  }

  function around(el) {
    const set = new Set([el]);
    for (let p = el.parentElement, n = 0; p && n < 3; p = p.parentElement, n++) set.add(p);
    const parent = el.parentElement;
    if (parent) for (const s of parent.children) set.add(s);
    const grand = parent && parent.parentElement;
    if (grand) for (const s of grand.children) set.add(s);
    return [...set].filter((e) => !e.closest(VOLATILE)).slice(0, 60);
  }

  let baseline = null;
  /** Vor dem Hover: Kästen der Umgebung merken. */
  function beforeHover(i) {
    const el = document.querySelector(`[data-e2e-hover="${i}"]`);
    if (!el) return false;
    baseline = around(el).map((e) => ({ e, r: rectOf(e.getBoundingClientRect()) }));
    return true;
  }

  /** Nach dem Hover: liegt das Element oben, sitzt der Tooltip richtig, hat sich nichts verschoben? */
  function afterHover(i, x, y) {
    const el = document.querySelector(`[data-e2e-hover="${i}"]`);
    if (!el) return [];
    const problems = [];
    const top = document.elementFromPoint(x, y);
    if (top && !(el === top || el.contains(top))) problems.push(`${name(el)} ist an seiner Mitte von ${name(top)} verdeckt`);
    for (const tip of document.querySelectorAll('.tip, [role="tooltip"]')) {
      if (!isVisible(tip) || tip.classList.contains('sr') || getComputedStyle(tip).position === 'absolute' && tip.getBoundingClientRect().width < 3) continue;
      const r = tip.getBoundingClientRect();
      if (r.left < 0 || r.top < 0 || r.right > window.innerWidth || r.bottom > window.innerHeight) problems.push(`Tooltip „${(tip.textContent || '').trim().slice(0, 40)}“ ragt aus dem Fenster (${round(r.left)}, ${round(r.top)}, ${round(r.right)}, ${round(r.bottom)})`);
      const hit = intersect(r, el.getBoundingClientRect());
      if (hit) problems.push(`Tooltip „${(tip.textContent || '').trim().slice(0, 40)}“ verdeckt seinen Auslöser ${name(el)} um ${round(hit.w)}×${round(hit.h)} px`);
    }
    if (baseline) {
      for (const { e, r } of baseline) {
        if (!e.isConnected) continue;
        const n = e.getBoundingClientRect();
        const d = Math.max(Math.abs(n.left - r.left), Math.abs(n.top - r.top), Math.abs(n.right - r.right), Math.abs(n.bottom - r.bottom));
        if (d > 1) {
          problems.push(`Hover auf ${name(el)} verschiebt ${name(e)} um ${round(d)} px`);
          break;
        }
      }
    }
    return problems;
  }

  /** Nach einem Tab: sichtbarer Fokusring, im Fenster, nicht verdeckt. */
  function focusState() {
    const el = document.activeElement;
    if (!el || el === document.body) return { done: true, problems: [] };
    if (el.closest('.monaco-editor')) return { done: true, editor: true, problems: [] };
    const problems = [];
    const cs = getComputedStyle(el);
    const ring = cs.outlineStyle !== 'none' && parseFloat(cs.outlineWidth) >= 1.5;
    if (!ring) problems.push(`Kein sichtbarer Fokusring an ${name(el)}`);
    const r = el.getBoundingClientRect();
    if (r.width < 1 || r.height < 1) return { done: false, key: name(el), problems };
    // Was der Browser nach dem Fokussieren zeigt: der Ausschnitt, den Rollbereiche übrig lassen.
    const part = clip(el, r, document.body);
    if (!part) problems.push(`Fokussiertes Element ${name(el)} ist nicht zu sehen (aus seinem Rollbereich gerollt)`);
    else if (part.bottom < 0 || part.top > window.innerHeight || part.right < 0 || part.left > window.innerWidth) problems.push(`Fokus liegt außerhalb des Fensters: ${name(el)}`);
    else {
      if (part.bottom - part.top < Math.min(r.height, 16) - 1) problems.push(`Vom fokussierten Element ${name(el)} sind nur ${round(part.bottom - part.top)} px Höhe zu sehen`);
      const x = Math.min(Math.max((part.left + part.right) / 2, 1), window.innerWidth - 2);
      const y = Math.min(Math.max((part.top + part.bottom) / 2, 1), window.innerHeight - 2);
      const top = document.elementFromPoint(x, y);
      if (top && !(el === top || el.contains(top) || top.contains(el))) problems.push(`Fokussiertes Element ${name(el)} ist von ${name(top)} verdeckt`);
    }
    return { done: false, key: name(el) + '@' + Math.round(r.left) + ',' + Math.round(r.top), problems };
  }

  /** Ein Dialog, Seitenfach oder die Palette: im Fenster, ohne Überlauf, ohne Überlappung. */
  function overlay() {
    const problems = [];
    const dialogs = [...document.querySelectorAll('[role="dialog"]')].filter(isVisible);
    if (dialogs.length === 0) return ['Es hat sich kein Dialog geöffnet'];
    const d = dialogs[dialogs.length - 1];
    const r = d.getBoundingClientRect();
    if (r.left < -1 || r.top < -1 || r.right > window.innerWidth + 1 || r.bottom > window.innerHeight + 1) problems.push(`${name(d)} ragt aus dem Fenster (${round(r.left)}, ${round(r.top)}, ${round(r.right)}, ${round(r.bottom)})`);
    if (d.scrollWidth > d.clientWidth + 1) problems.push(`${name(d)} läuft waagerecht über: ${d.scrollWidth - d.clientWidth} px`);
    if (!d.contains(document.activeElement)) problems.push(`Der Fokus liegt nicht im Dialog, sondern auf ${name(document.activeElement)}`);
    problems.push(...overlaps(d));
    for (const el of d.querySelectorAll('.dlg-foot .btn, .drawer-foot .btn')) {
      const b = el.getBoundingClientRect();
      if (b.bottom > window.innerHeight + 1 || b.top < -1) problems.push(`Knopf ${name(el)} im Dialogfuß liegt außerhalb des Fensters`);
    }
    return problems;
  }

  /** Eine Meldung darf keine Hauptaktion verdecken und keine Klicks abfangen. */
  function toasts() {
    const problems = [];
    const list = [...document.querySelectorAll('[data-sonner-toast]')].filter(isVisible);
    if (list.length === 0) return ['Es ist keine Meldung erschienen'];
    for (const t of list) {
      const r = t.getBoundingClientRect();
      if (r.left < 0 || r.top < 0 || r.right > window.innerWidth || r.bottom > window.innerHeight) problems.push(`Meldung ragt aus dem Fenster (${round(r.left)}, ${round(r.top)}, ${round(r.right)}, ${round(r.bottom)})`);
      if (getComputedStyle(t).pointerEvents !== 'none') problems.push('Meldung fängt Klicks ab');
      for (const b of document.querySelectorAll('.btn-primary, .btn-danger, .page-head .actions .btn, .dlg-foot .btn, .drawer-foot .btn, .tabbar a, .tabbar button, .nav-item')) {
        if (!isVisible(b)) continue;
        const hit = intersect(r, b.getBoundingClientRect());
        if (hit) problems.push(`Meldung verdeckt ${name(b)} um ${round(hit.w)}×${round(hit.h)} px`);
      }
    }
    return problems;
  }

  window.__e2e = { overlaps, horizontal, regions, truncation, endOfPage, hoverTargets, beforeHover, afterHover, focusState, overlay, toasts };
})();
