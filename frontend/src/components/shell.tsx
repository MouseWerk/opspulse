import { useQuery } from '@tanstack/react-query';
import { Check, Lock, LogOut, Menu, Moon, Search, Server, Sun, User } from 'lucide-react';
import { Suspense, useEffect, useRef, useState, type ReactNode } from 'react';
import { NavLink, Outlet, useLocation, useNavigate } from 'react-router-dom';
import { api } from '@/lib/api';
import { cn } from '@/lib/cn';
import { clock } from '@/lib/format';
import { useLive } from '@/lib/live';
import { NAV, visibleNav } from '@/lib/nav';
import { usePermissions } from '@/lib/session';
import { ROLE_LABEL } from '@/lib/status';
import { useTheme } from '@/lib/theme';
import type { Alert } from '@/lib/types';
import { CommandPalette } from './palette';
import { SkeletonRows } from './parts';
import { StatusGlyph } from './status';
import { Kbd, Tip } from './ui';

export function Logo({ className }: { className?: string }) {
  return (
    <svg className={cn('logo', className)} viewBox="0 0 20 20" aria-hidden="true">
      <path d="M1 12h4l2-7 3 12 3-9 1.5 4H19" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}

export function useFiringAlerts() {
  return useQuery({ queryKey: ['alerts', 'firing'], queryFn: () => api.get<Alert[]>('/alerts', { state: 'firing' }), refetchInterval: 60_000 });
}

function Clock() {
  const [now, setNow] = useState(() => new Date());
  useEffect(() => {
    const t = window.setInterval(() => setNow(new Date()), 1000);
    return () => window.clearInterval(t);
  }, []);
  const zone = new Intl.DateTimeFormat('de-DE', { timeZoneName: 'short' }).formatToParts(now).find((p) => p.type === 'timeZoneName')?.value ?? '';
  return (
    <span title="Zeit dieses Computers">
      {clock(now)} {zone}
    </span>
  );
}

export function Shell() {
  const { me, sys, host, control, agentUp } = usePermissions();
  const live = useLive();
  const alerts = useFiringAlerts().data ?? [];
  const nav = useNavigate();
  const loc = useLocation();
  const theme = useTheme();
  const [palette, setPalette] = useState(false);
  const main = useRef<HTMLElement>(null);
  const role = me?.role ?? 'viewer';

  const open = alerts.filter((a) => !a.acknowledged_at);
  const crit = alerts.filter((a) => a.severity === 'critical').length;
  const warn = alerts.filter((a) => a.severity === 'warning').length;
  const worst = crit > 0 ? 'crit' : warn > 0 ? 'warn' : alerts.length > 0 ? 'info' : null;

  // Seitenwechsel: nach oben, Fokus auf den Inhalt.
  useEffect(() => {
    main.current?.scrollTo(0, 0);
  }, [loc.pathname]);

  // Kürzel: Strg+K, „g“ dann Buchstabe, F6 zwischen Regionen. Nicht in Feldern, nicht hinter Dialogen.
  useEffect(() => {
    let g = 0;
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        if (!document.querySelector('[role="dialog"]')) setPalette(true);
        return;
      }
      if (document.querySelector('[role="dialog"]')) return;
      if (e.key === 'F6') {
        e.preventDefault();
        const regions = [document.querySelector<HTMLElement>('nav.nav a'), main.current, document.querySelector<HTMLElement>('.statusline button, .statusline a')].filter(Boolean) as HTMLElement[];
        const idx = regions.findIndex((r) => r === document.activeElement || r.contains(document.activeElement));
        regions[(idx + 1) % regions.length]?.focus();
        return;
      }
      const t = e.target as HTMLElement;
      if (t.closest('input, textarea, select, [contenteditable], .monaco-editor') || e.ctrlKey || e.metaKey || e.altKey) return;
      if (e.key === '/') {
        const s = document.querySelector<HTMLInputElement>('main input[type="search"]');
        if (s) {
          e.preventDefault();
          s.focus();
        }
        return;
      }
      const now = Date.now();
      if (e.key === 'g') {
        g = now;
        return;
      }
      if (now - g < 1200) {
        g = 0;
        const hit = NAV.flatMap((x) => x.items).find((i) => i.keys === 'g ' + e.key.toLowerCase());
        if (hit) {
          e.preventDefault();
          nav(hit.to);
        }
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [nav]);

  const hostname = host?.hostname ?? 'Host';
  const agentSeg = !agentUp ? (
    <span className="seg-crit" title={sys?.agent.error ?? undefined}>
      <StatusGlyph kind="crit" />
      Agent getrennt
    </span>
  ) : (
    <span title={host ? `Agent ${host.agent_version}, Protokoll ${host.protocol_version}` : undefined}>
      <i className="live-dot" />
      Agent verbunden
    </span>
  );
  const controlText = control === 'off' ? 'Steuerung: nur lesend' : control === 'containers' ? 'Steuerung: nur Container' : 'Steuerung: an';
  const controlTip =
    control === 'off'
      ? 'Der Server läuft nur lesend. Weder Container noch Host-Befehle lassen sich auslösen.'
      : control === 'containers'
        ? agentUp
          ? 'Container kannst du steuern. Host-Befehle (Units, Caddyfile, Quadlets) sind im Agent abgeschaltet.'
          : 'Container kannst du steuern. Host-Befehle gehen nicht, weil der Agent nicht antwortet.'
        : 'Container und Host-Befehle lassen sich auslösen, soweit deine Rolle reicht.';

  return (
    <div className="shell">
      <a className="btn skip" href="#main" onClick={(e) => { e.preventDefault(); main.current?.focus(); }}>
        Zum Inhalt
      </a>
      <nav className="nav" aria-label="Hauptnavigation">
        <div className="nav-head">
          <Logo />
          <NavLink className="wordmark" to="/">
            OpsPulse
          </NavLink>
        </div>
        <button type="button" className="nav-search" onClick={() => setPalette(true)} aria-label="Befehlspalette öffnen">
          <Search className="i" />
          <span>Suchen</span>
          <Kbd>Strg+K</Kbd>
        </button>
        {visibleNav(role).map((g) => (
          <div className="nav-group" key={g.title || 'top'}>
            {g.title && <h2>{g.title}</h2>}
            {g.items.map((it) => (
              <NavLink key={it.to} to={it.to} end={it.to === '/' || it.to === '/host'} className="nav-item" title={it.label}>
                <it.icon className="i" />
                <span className="lbl">{it.label}</span>
                {it.to === '/alerts' && worst && (
                  <span className="count">
                    <StatusGlyph kind={worst} />
                    {alerts.length}
                  </span>
                )}
              </NavLink>
            ))}
          </div>
        ))}
        <div className="nav-foot">
          <NavLink to="/account" className="nav-item" title="Mein Konto">
            <User className="i" />
            <span className="lbl">Mein Konto</span>
          </NavLink>
          <button
            type="button"
            className="nav-item w-full"
            style={{ background: 'none', border: 0, cursor: 'pointer' }}
            title="Abmelden"
            onClick={() => void api.post('/auth/logout').finally(() => window.location.assign('/login'))}
          >
            <LogOut className="i" />
            <span className="lbl">Abmelden</span>
          </button>
        </div>
      </nav>

      <header className="topbar">
        <span className="host trunc" title={hostname}>{hostname}</span>
        <span className={cn('seg', !agentUp && 'seg-crit')}>
          {agentUp ? <i className="live-dot" /> : <StatusGlyph kind="crit" />}
          Agent
        </span>
        {control !== 'on' && (
          <span className={cn('seg', control === 'off' && 'seg-ro')} title={controlTip}>
            <Lock className="i" />
            {control === 'off' ? 'nur lesend' : 'nur Container'}
          </span>
        )}
        <button type="button" className="btn btn-icon" onClick={() => setPalette(true)} aria-label="Suchen und springen">
          <Search className="i" />
        </button>
      </header>

      <main className="main" id="main" tabIndex={-1} ref={main}>
        <div className="page">
          <Suspense fallback={<SkeletonRows rows={8} cols={4} />}>
            <Outlet />
          </Suspense>
        </div>
      </main>

      <footer className="statusline" aria-label="Statuszeile">
        <span className="seg-host" title={hostname}>
          <Server className="i" />
          <span>{hostname}</span>
        </span>
        {agentSeg}
        {!live.connected && live.lostAt != null && <span className="seg-crit">Live getrennt seit {clock(new Date(live.lostAt))}</span>}
        <Tip text={controlTip}>
          <button type="button" className={control === 'off' ? 'seg-ro' : undefined} data-control-state={control}>
            {control === 'on' ? <Check className="i" /> : <Lock className="i" />}
            {controlText}
          </button>
        </Tip>
        {crit > 0 && (
          <NavLink to="/alerts">
            <StatusGlyph kind="crit" />
            {crit} kritisch
          </NavLink>
        )}
        {warn > 0 && (
          <NavLink to="/alerts" className={crit > 0 ? 's-wide' : 's-mid'}>
            <StatusGlyph kind="warn" />
            {warn === 1 ? '1 Warnung' : warn + ' Warnungen'}
          </NavLink>
        )}
        <span className="grow" />
        {me && (
          <NavLink to="/account" className="s-wide">
            <User className="i" />
            {me.username}, {ROLE_LABEL[me.role]}
          </NavLink>
        )}
        <Tip text={theme.resolved === 'dark' ? 'Helles Theme' : 'Dunkles Theme'}>
          <button type="button" aria-label="Theme wechseln" onClick={() => theme.set(theme.resolved === 'dark' ? 'light' : 'dark')}>
            {theme.resolved === 'dark' ? <Sun className="i" /> : <Moon className="i" />}
          </button>
        </Tip>
        <Clock />
      </footer>

      <nav className="tabbar" aria-label="Schnellnavigation">
        <TabLink to="/" end icon={NAV[0]!.items[0]!.icon}>Übersicht</TabLink>
        <TabLink to="/alerts" icon={NAV[0]!.items[1]!.icon} badge={open.length || undefined}>Alerts</TabLink>
        <TabLink to="/containers" icon={NAV[1]!.items[0]!.icon}>Container</TabLink>
        <TabLink to="/heartbeats" icon={NAV[3]!.items[0]!.icon}>Heartbeats</TabLink>
        <button type="button" onClick={() => setPalette(true)}>
          <Menu className="i i-lg" />
          Mehr
        </button>
      </nav>

      <CommandPalette open={palette} onClose={() => setPalette(false)} />
    </div>
  );
}

function TabLink({ to, end, icon: Icon, children, badge }: { to: string; end?: boolean; icon: typeof Menu; children: ReactNode; badge?: number }) {
  return (
    <NavLink to={to} end={end}>
      <Icon className="i i-lg" />
      {children}
      {badge != null && <span className="badge">{badge}</span>}
    </NavLink>
  );
}
