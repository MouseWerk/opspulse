/* OpsPulse Mockup: Rahmen, Befehlspalette, Dialoge, Live-Strom. Nur für die statischen Entwürfe. */
(() => {
  const qs = new URLSearchParams(location.search);
  const $ = (s, r = document) => r.querySelector(s);
  const $$ = (s, r = document) => [...r.querySelectorAll(s)];
  const ic = (n, c = '') => `<svg class="i ${c}" aria-hidden="true"><use href="#i-${n}"/></svg>`;
  const sg = (n) => `<svg class="sg sg-${n}" aria-hidden="true"><use href="#s-${n}"/></svg>`;
  window.OP = { ic, sg };

  const root = document.documentElement;
  const store = { get: (k) => { try { return sessionStorage.getItem(k); } catch { return null; } }, set: (k, v) => { try { sessionStorage.setItem(k, v); } catch {} } };
  root.dataset.theme = qs.get('theme') || store.get('op-theme') || 'dark';
  const ro = (qs.get('ro') ?? store.get('op-ro') ?? '0') === '1';
  document.body.classList.toggle('ro', ro);
  document.body.insertAdjacentHTML('afterbegin', window.OP_SPRITE);

  const page = document.body.dataset.page;
  const NAV = [
    ['', [['index.html', 'layout-dashboard', 'Übersicht', 'overview'], ['#', 'bell', 'Alerts', 'alerts', '<span class="count">' + sg('crit') + '3</span>']]],
    ['Dienste', [['containers.html', 'box', 'Container', 'containers'], ['#', 'file-cog', 'Quadlets', 'quadlets'], ['caddy.html', 'route', 'Proxy', 'caddy'], ['#', 'cog', 'Systemd', 'units']]],
    ['Host', [['#', 'activity', 'Telemetrie', 'host'], ['#', 'network', 'Ports', 'ports'], ['#', 'package-check', 'Updates', 'updates'], ['#', 'shield', 'Sicherheit', 'security']]],
    ['Wächter', [['heartbeats.html', 'heart-pulse', 'Heartbeats', 'heartbeats'], ['#', 'radar', 'TLS-Radar', 'tls'], ['#', 'file-diff', 'Config-Drift', 'drift']]],
    ['Werkzeuge', [['#', 'upload', 'File-Drop', 'files'], ['#', 'webhook', 'Webhook-Relay', 'relay']]],
    ['Verwaltung', [['audit.html', 'scroll-text', 'Audit-Log', 'audit'], ['#', 'users', 'Benutzer', 'users'], ['#', 'key-round', 'API-Tokens', 'tokens'], ['#', 'settings', 'Einstellungen', 'settings']]],
  ];
  const keep = location.search;
  const href = (h) => (h === '#' ? '#' : h + keep);

  const shell = $('.shell');
  if (shell) {
    const nav = document.createElement('nav');
    nav.className = 'nav';
    nav.setAttribute('aria-label', 'Hauptnavigation');
    nav.innerHTML = `
      <div class="nav-head"><svg class="logo" viewBox="0 0 20 20" aria-hidden="true"><path d="M1 12h4l2-7 3 12 3-9 1.5 4H19" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg><a class="wordmark" href="${href('index.html')}">OpsPulse</a></div>
      <button class="nav-search" data-palette aria-label="Befehlspalette öffnen">${ic('search')}<span>Suchen</span><kbd>Strg+K</kbd></button>
      ${NAV.map(([g, items]) => `<div class="nav-group">${g ? `<h2>${g}</h2>` : ''}${items.map(([h, i, l, id, extra = '']) =>
        `<a class="nav-item" href="${href(h)}" title="${l}" ${id === page ? 'aria-current="page"' : ''} ${h === '#' ? 'data-stub' : ''}>${ic(i)}<span class="lbl">${l}</span>${extra}</a>`).join('')}</div>`).join('')}
      <div class="nav-foot"><a class="nav-item" href="login.html" title="Abmelden">${ic('log-out')}<span class="lbl">Abmelden</span></a></div>`;
    shell.prepend(nav);

    const roSeg = ro
      ? `<button class="seg-ro" data-ro-toggle title="Im Mockup: umschalten">${ic('lock')}Steuerung: nur lesend</button>`
      : `<button data-ro-toggle title="Im Mockup: umschalten">${ic('check')}Steuerung: an</button>`;
    shell.insertAdjacentHTML('beforeend', `
      <footer class="statusline" aria-label="Statuszeile">
        <span title="Host">${ic('server')}ops01.example.internal</span>
        <span title="Agent über /run/opspulse/agent.sock"><i class="live-dot"></i>Agent verbunden</span>
        ${roSeg}
        <a href="#" data-stub>${sg('crit')}2 kritisch</a>
        <a href="#" data-stub class="s-wide">${sg('warn')}1 Warnung</a>
        <span class="grow"></span>
        <span class="right s-wide">${ic('user')}m.keller, Operator</span>
        <button class="right" data-theme-toggle aria-label="Theme wechseln">${ic(root.dataset.theme === 'dark' ? 'sun' : 'moon')}</button>
        <span class="right" id="clock">14:32:07 MEZ</span>
      </footer>
      <header class="topbar">
        <span class="host trunc">ops01.example.internal</span>
        <span class="seg"><i class="live-dot"></i>Agent</span>
        ${ro ? `<span class="seg seg-ro">${ic('lock')}nur lesend</span>` : ''}
        <button class="btn btn-icon" data-palette aria-label="Suchen und springen">${ic('search')}</button>
      </header>
      <nav class="tabbar" aria-label="Schnellnavigation">
        <a href="${href('index.html')}" ${page === 'overview' ? 'aria-current="page"' : ''}>${ic('layout-dashboard', 'i-lg')}Übersicht</a>
        <a href="#" data-stub>${ic('bell', 'i-lg')}Alerts<span class="badge">3</span></a>
        <a href="${href('containers.html')}" ${page === 'containers' ? 'aria-current="page"' : ''}>${ic('box', 'i-lg')}Container</a>
        <a href="${href('heartbeats.html')}" ${page === 'heartbeats' ? 'aria-current="page"' : ''}>${ic('heart-pulse', 'i-lg')}Heartbeats</a>
        <button data-palette>${ic('menu', 'i-lg')}Mehr</button>
      </nav>`);
  }

  /* Meldungen */
  document.body.insertAdjacentHTML('beforeend', '<div class="toasts" role="status" aria-live="polite"></div>');
  const toast = (msg, icon = 'info') => {
    const t = document.createElement('div');
    t.className = 'toast';
    t.innerHTML = `${ic(icon)}<div>${msg}</div>`;
    $('.toasts').append(t);
    setTimeout(() => t.remove(), 4500);
  };
  window.OP.toast = toast;

  /* Pulsband und Verlaufslinie aus Datenattributen */
  const P = { o: '', w: 'w', c: 'c', p: 'p', n: 'n' };
  $$('[data-p]').forEach((el) => { el.classList.add('pulse'); el.setAttribute('role', 'img'); el.innerHTML = [...el.dataset.p].map((c) => `<i class="${P[c] ?? ''}"></i>`).join(''); });
  $$('svg[data-v]').forEach((el) => {
    const v = el.dataset.v.split(',').map(Number), max = Number(el.dataset.max || 100), w = 100, h = 32;
    const pts = v.map((y, i) => `${(i / (v.length - 1) * w).toFixed(1)},${(h - 1 - (y / max) * (h - 2)).toFixed(1)}`).join(' ');
    el.setAttribute('viewBox', `0 0 ${w} ${h}`); el.setAttribute('preserveAspectRatio', 'none'); el.classList.add('spark');
    el.innerHTML = `<polygon points="0,${h} ${pts} ${w},${h}"/><polyline points="${pts}"/>`;
  });

  /* Nur lesend: Steuerknöpfe bleiben sichtbar, sind aber gesperrt und erklären sich. */
  const RO_MSG = '<strong>Steuerbefehle sind im Agent deaktiviert.</strong><br>Du kannst alles ansehen. Ein Admin schaltet die Steuerung in der Konfiguration des Agents auf dem Host frei.';
  if (ro) $$('[data-control]').forEach((b) => {
    b.setAttribute('aria-disabled', 'true');
    b.title = 'Steuerbefehle sind im Agent deaktiviert';
    const i = b.querySelector('use'); if (i && !b.classList.contains('btn-icon')) i.setAttribute('href', '#i-lock');
  });

  /* Dialoge: natives <dialog>, Fokus startet auf „Abbrechen“. */
  const openDialog = (id) => { const d = document.getElementById(id); if (!d) return; d.showModal(); (d.querySelector('[data-cancel]') || d).focus(); };
  document.addEventListener('click', (e) => {
    const t = e.target.closest('[data-control],[data-dialog],[data-stub],[data-cancel],[data-confirm],[data-palette],[data-ro-toggle],[data-theme-toggle],[data-copy],tr[data-href]');
    if (!t) return;
    if (t.matches('[aria-disabled="true"]')) { e.preventDefault(); toast(RO_MSG, 'lock'); return; }
    if (t.matches('[data-ro-toggle]')) { store.set('op-ro', ro ? '0' : '1'); qs.delete('ro'); location.search = qs.toString(); return; }
    if (t.matches('[data-theme-toggle]')) { const n = root.dataset.theme === 'dark' ? 'light' : 'dark'; root.dataset.theme = n; store.set('op-theme', n); t.querySelector('use').setAttribute('href', '#i-' + (n === 'dark' ? 'sun' : 'moon')); return; }
    if (t.matches('[data-palette]')) { openPalette(); return; }
    if (t.matches('[data-dialog]')) { openDialog(t.dataset.dialog); return; }
    if (t.matches('[data-cancel]')) { t.closest('dialog').close(); return; }
    if (t.matches('[data-confirm]')) { t.closest('dialog').close(); toast(t.dataset.confirm, 'check'); return; }
    if (t.matches('[data-copy]')) { toast('In die Zwischenablage kopiert.', 'copy'); return; }
    if (t.matches('[data-stub]')) { e.preventDefault(); toast('Dieser Bereich ist im Mockup nicht ausgeführt. Aufbau siehe CONCEPT.md.'); return; }
    if (t.matches('tr[data-href]') && !e.target.closest('button,a')) location.href = t.dataset.href + keep;
  });

  /* Tabs mit Pfeiltasten */
  $$('[role="tablist"]').forEach((list) => {
    const tabs = $$('[role="tab"]', list);
    const pick = (tab, focus = true) => {
      tabs.forEach((x) => { const on = x === tab; x.setAttribute('aria-selected', on); x.tabIndex = on ? 0 : -1; const p = document.getElementById(x.getAttribute('aria-controls')); if (p) p.hidden = !on; });
      if (focus) tab.focus();
    };
    list.addEventListener('click', (e) => { const t = e.target.closest('[role="tab"]'); if (t) pick(t); });
    list.addEventListener('keydown', (e) => {
      const i = tabs.indexOf(document.activeElement); if (i < 0) return;
      if (e.key === 'ArrowRight') pick(tabs[(i + 1) % tabs.length]);
      if (e.key === 'ArrowLeft') pick(tabs[(i - 1 + tabs.length) % tabs.length]);
    });
    const want = qs.get('tab'); const start = tabs.find((x) => x.id === 'tab-' + want);
    if (start) pick(start, false);
  });

  /* Zeilenauswahl (Heartbeats, Audit, Versionen) */
  $$('[data-select-group]').forEach((g) => g.addEventListener('click', (e) => {
    const row = e.target.closest('[data-select]'); if (!row || e.target.closest('a,button:not([data-select])')) return;
    $$('[data-select]', g).forEach((r) => r.setAttribute('aria-selected', r === row));
    $$(`[data-detail-of="${g.dataset.selectGroup}"]`).forEach((d) => { d.hidden = d.dataset.detail !== row.dataset.select; });
  }));

  /* Befehlspalette */
  const CMDS = [
    ['Springen', 'layout-dashboard', 'Übersicht', 'index.html', 'g ü'],
    ['Springen', 'box', 'Container', 'containers.html', 'g c'],
    ['Springen', 'route', 'Proxy: Caddyfile', 'caddy.html', 'g p'],
    ['Springen', 'heart-pulse', 'Heartbeats', 'heartbeats.html', 'g h'],
    ['Springen', 'scroll-text', 'Audit-Log', 'audit.html', 'g a'],
    ['Container', 'box', 'nextcloud', 'container.html', 'läuft'],
    ['Container', 'box', 'postgres', 'container.html', 'läuft'],
    ['Container', 'box', 'paperless-worker', 'container.html', 'Zombie'],
    ['Container', 'box', 'caddy', 'container.html', 'läuft'],
    ['Aktionen', 'rotate-cw', 'Container neu starten…', '!ctl', ''],
    ['Aktionen', 'terminal', 'Logs von nextcloud folgen', 'container.html', ''],
    ['Aktionen', 'plus', 'Heartbeat anlegen…', 'heartbeats.html', ''],
    ['Aktionen', 'shield-check', 'Hash-Kette des Audit-Logs prüfen', 'audit.html', ''],
    ['Aktionen', 'sun', 'Theme wechseln', '!theme', ''],
  ];
  document.body.insertAdjacentHTML('beforeend', `
    <dialog class="palette" id="palette" aria-label="Befehlspalette">
      <div class="palette-input">${ic('search')}<input type="text" placeholder="Seite, Container, Unit oder Aktion" aria-controls="palette-list" aria-autocomplete="list" role="combobox" aria-expanded="true"></div>
      <div class="palette-list" id="palette-list" role="listbox"></div>
      <div class="palette-foot"><span><kbd>↑</kbd> <kbd>↓</kbd> wählen</span><span><kbd>Eingabe</kbd> öffnen</span><span><kbd>Esc</kbd> schließen</span><span class="desk-only">Mit <kbd>&gt;</kbd> nur Aktionen, mit <kbd>@</kbd> nur Container und Units</span></div>
    </dialog>`);
  const pal = $('#palette'), pin = $('input', pal), plist = $('#palette-list');
  let sel = 0, shown = [];
  const renderPal = () => {
    const q = pin.value.trim().toLowerCase();
    shown = CMDS.filter((c) => !q || c[2].toLowerCase().includes(q) || c[0].toLowerCase().includes(q));
    if (sel >= shown.length) sel = 0;
    if (!shown.length) { plist.innerHTML = `<p class="palette-empty">Nichts gefunden für „${pin.value.replace(/[<&]/g, '')}“. Suche nach einem Container, einer Unit oder einer Seite.</p>`; return; }
    let g = '', h = '';
    shown.forEach((c, i) => {
      if (c[0] !== g) { g = c[0]; h += `<h3>${g}</h3>`; }
      const lock = ro && c[3] === '!ctl';
      h += `<div class="palette-item" role="option" id="pal-${i}" aria-selected="${i === sel}" data-i="${i}">${ic(lock ? 'lock' : c[1])}<span>${c[2]}</span><span class="hint">${lock ? 'im Agent deaktiviert' : c[4] === 'Zombie' ? sg('crit') + 'Zombie' : c[4].startsWith('g ') ? `<kbd>${c[4]}</kbd>` : c[4]}</span></div>`;
    });
    plist.innerHTML = h;
    $(`#pal-${sel}`)?.scrollIntoView({ block: 'nearest' });
    pin.setAttribute('aria-activedescendant', 'pal-' + sel);
  };
  const run = (c) => {
    pal.close();
    if (c[3] === '!theme') return $('[data-theme-toggle]')?.click();
    if (c[3] === '!ctl') return ro ? toast(RO_MSG, 'lock') : (location.href = 'container.html' + keep);
    location.href = c[3] + keep;
  };
  function openPalette() { pin.value = ''; sel = 0; renderPal(); pal.showModal(); pin.focus(); }
  pin.addEventListener('input', () => { sel = 0; renderPal(); });
  pal.addEventListener('keydown', (e) => {
    if (e.key === 'ArrowDown') { sel = (sel + 1) % shown.length; renderPal(); e.preventDefault(); }
    if (e.key === 'ArrowUp') { sel = (sel - 1 + shown.length) % shown.length; renderPal(); e.preventDefault(); }
    if (e.key === 'Enter' && shown[sel]) { run(shown[sel]); e.preventDefault(); }
  });
  plist.addEventListener('click', (e) => { const it = e.target.closest('.palette-item'); if (it) run(shown[+it.dataset.i]); });
  pal.addEventListener('click', (e) => { if (e.target === pal) pal.close(); });
  document.addEventListener('keydown', (e) => {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') { e.preventDefault(); if (!document.querySelector('dialog[open]')) openPalette(); }
  });

  /* Live-Strom: neue Zeilen, Pause, Folgen, Lücke */
  const log = $('#log');
  if (log) {
    const state = $('#stream-state'), jump = $('#stream-jump'), pauseBtn = $('#stream-pause'), counter = $('#stream-count');
    let paused = false, follow = true, held = 0, n = log.querySelectorAll('.log-line').length, s = 7;
    const feed = [
      ['info', 'GET /status.php 200 12ms "curl/8.9.1" (Health-Check)'],
      ['info', 'GET /remote.php/dav/files/jwagner/Projekte/ 207 48ms'],
      ['info', 'PROPFIND /remote.php/dav/calendars/mkeller/personal/ 207 31ms'],
      ['warn', 'Trusted proxy header X-Forwarded-For enthält 2 Einträge, nutze den ersten'],
      ['info', 'cron.php: 14 Hintergrundaufträge ausgeführt in 2.1s'],
      ['info', 'PUT /remote.php/dav/files/jwagner/Projekte/Angebot-2026-114.odt 204 96ms'],
      ['err', 'PDOException: SQLSTATE[08006] could not connect to server: Connection refused (postgres:5432)'],
      ['info', 'Datenbankverbindung wiederhergestellt nach 1 Versuch'],
    ];
    let k = 0;
    const setState = () => {
      state.classList.toggle('paused-state', paused);
      state.lastChild.textContent = paused ? `Angehalten, ${held} neue Zeilen warten` : follow ? 'Live, folgt dem Ende' : 'Live, du liest weiter oben';
      pauseBtn.setAttribute('aria-pressed', paused);
      pauseBtn.innerHTML = paused ? ic('play') + 'Fortsetzen' : ic('pause') + 'Anhalten';
      jump.hidden = follow || paused;
      counter.textContent = n.toLocaleString('de-DE') + ' Zeilen im Fenster';
    };
    const add = () => {
      if (paused) { held++; setState(); return; }
      const [lv, msg] = feed[k++ % feed.length]; s += 1 + (k % 3);
      const t = `14:32:${String(s % 60).padStart(2, '0')}`;
      const el = document.createElement('div');
      el.className = 'log-line' + (lv === 'info' ? '' : ' lv-' + lv);
      el.innerHTML = `<time>${t}<span class="ms">.${String((k * 137) % 1000).padStart(3, '0')}</span></time>${lv === 'info' ? '<span></span>' : `<svg class="lv sg sg-${lv === 'err' ? 'crit' : 'warn'}" role="img" aria-label="${lv === 'err' ? 'Fehler' : 'Warnung'}"><use href="#s-${lv === 'err' ? 'crit' : 'warn'}"/></svg>`}<span class="msg"></span>`;
      el.lastChild.textContent = msg;
      log.append(el); n++;
      if (follow) log.scrollTop = log.scrollHeight;
      setState();
    };
    log.addEventListener('scroll', () => { follow = log.scrollHeight - log.scrollTop - log.clientHeight < 24; setState(); });
    pauseBtn.addEventListener('click', () => { paused = !paused; if (!paused) held = 0; setState(); });
    jump.addEventListener('click', () => { log.scrollTop = log.scrollHeight; follow = true; setState(); });
    $('#stream-wrap')?.addEventListener('click', (e) => { const on = e.currentTarget.getAttribute('aria-pressed') !== 'true'; e.currentTarget.setAttribute('aria-pressed', on); log.classList.toggle('nowrap-lines', !on); });
    log.scrollTop = log.scrollHeight; setState();
    if (qs.get('still') !== '1') setInterval(add, 1400);
  }

  if (qs.get('sel')) document.querySelector(`[data-select="${qs.get('sel')}"]`)?.click();
  if (qs.get('open') === 'palette') openPalette();
  else if (qs.get('open')) openDialog(qs.get('open'));
})();
