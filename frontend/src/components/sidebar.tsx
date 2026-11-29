import { LogOut, PanelLeftClose, PanelLeftOpen, Search, X } from 'lucide-react';
import { useEffect, useRef, useState, type ReactNode } from 'react';
import { NavLink } from 'react-router-dom';
import { api } from '@/lib/api';
import { cn } from '@/lib/cn';
import { visibleNav } from '@/lib/nav';
import { ROLE_LABEL } from '@/lib/status';
import type { Me } from '@/lib/types';
import type { Kind } from '@/lib/status';
import { StatusGlyph } from './status';
import { Kbd, Tip } from './ui';

export function Logo({ className }: { className?: string }) {
  return (
    <svg className={cn('logo', className)} viewBox="0 0 20 20" aria-hidden="true">
      <path d="M1 12h4l2-7 3 12 3-9 1.5 4H19" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}

const logout = () => void api.post('/auth/logout').finally(() => window.location.assign('/login'));

/** Fade-Kanten oben und unten, solange sich in die Richtung noch etwas rollen lässt. */
function useScrollEdges() {
  const ref = useRef<HTMLDivElement>(null);
  const [edges, setEdges] = useState({ top: false, bottom: false });
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const update = () => {
      const top = el.scrollTop > 1;
      const bottom = el.scrollTop + el.clientHeight < el.scrollHeight - 1;
      setEdges((e) => (e.top === top && e.bottom === bottom ? e : { top, bottom }));
    };
    update();
    el.addEventListener('scroll', update, { passive: true });
    const ro = new ResizeObserver(update);
    ro.observe(el);
    for (const c of el.children) ro.observe(c);
    return () => {
      el.removeEventListener('scroll', update);
      ro.disconnect();
    };
  }, []);
  return { ref, edges };
}

/** In der Symbolleiste trägt jeder Eintrag seinen Namen als Tooltip rechts daneben. */
function RailTip({ rail, text, children }: { rail: boolean; text: ReactNode; children: ReactNode }) {
  return rail ? <Tip text={text} side="right">{children}</Tip> : <>{children}</>;
}

export interface SidebarProps {
  me: Me | null | undefined;
  alertCount: number;
  worst: Kind | null;
  /** Symbolleiste: nur Symbole, Namen als Tooltip */
  rail?: boolean;
  /** Knopf zum Umschalten zwischen breit und Symbolleiste; fehlt im mobilen Fach */
  onToggle?: () => void;
  /** Mobiles Fach: Schließen-Knopf statt Umschalter */
  onClose?: () => void;
  onSearch: () => void;
  /** Nach dem Klick auf einen Eintrag, etwa um das mobile Fach zu schließen */
  onNavigate?: () => void;
}

/** Inhalt der Seitenleiste: fester Kopf, rollende Mitte, fester Fuß. Dient Desktop und mobilem Fach. */
export function SidebarContent({ me, alertCount, worst, rail = false, onToggle, onClose, onSearch, onNavigate }: SidebarProps) {
  const role = me?.role ?? 'viewer';
  const { ref, edges } = useScrollEdges();
  const alertLabel = alertCount > 0 ? `Alerts, ${alertCount} offen` : 'Alerts';

  return (
    <>
      <div className="nav-head">
        <NavLink className="wordmark" to="/" onClick={onNavigate} aria-label="OpsPulse, zur Übersicht">
          <Logo />
          <span className="lbl">OpsPulse</span>
        </NavLink>
        {onToggle && (
          <Tip text={rail ? 'Seitenleiste ausklappen' : 'Seitenleiste einklappen'} side={rail ? 'right' : 'bottom'}>
            <button type="button" className="nav-toggle" onClick={onToggle} aria-label={rail ? 'Seitenleiste ausklappen' : 'Seitenleiste einklappen'} aria-expanded={!rail}>
              {rail ? <PanelLeftOpen className="i" /> : <PanelLeftClose className="i" />}
            </button>
          </Tip>
        )}
        {onClose && (
          <button type="button" className="nav-toggle" onClick={onClose} aria-label="Navigation schließen">
            <X className="i" />
          </button>
        )}
      </div>

      <RailTip rail={rail} text={<>Suchen <Kbd>Strg+K</Kbd></>}>
        <button type="button" className="nav-search" onClick={onSearch} aria-label={rail ? 'Suchen' : undefined} aria-keyshortcuts="Control+K">
          <Search className="i" />
          <span className="lbl">Suchen</span>
          <Kbd>Strg+K</Kbd>
        </button>
      </RailTip>

      <div ref={ref} className={cn('nav-scroll', edges.top && 'fade-top', edges.bottom && 'fade-bottom')}>
        {visibleNav(role).map((g) => (
          <div className="nav-group" key={g.title || 'top'} role="group" aria-label={g.title || 'Start'}>
            {g.title && <h2>{g.title}</h2>}
            {g.items.map((it) => {
              const isAlerts = it.to === '/alerts';
              return (
                <RailTip key={it.to} rail={rail} text={isAlerts ? alertLabel : it.label}>
                  <NavLink to={it.to} end={it.to === '/' || it.to === '/host'} className="nav-item" onClick={onNavigate} aria-label={rail ? (isAlerts ? alertLabel : it.label) : undefined}>
                    <span className="ico">
                      <it.icon className="i" />
                      {isAlerts && worst && <span className={cn('dot', 'dot-' + worst)} aria-hidden="true" />}
                    </span>
                    <span className="lbl">{it.label}</span>
                    {isAlerts && worst && (
                      <span className="count">
                        <StatusGlyph kind={worst} />
                        {alertCount}
                      </span>
                    )}
                  </NavLink>
                </RailTip>
              );
            })}
          </div>
        ))}
      </div>

      <div className="nav-foot">
        <RailTip rail={rail} text={me ? `${me.username}, ${ROLE_LABEL[me.role]}` : 'Mein Konto'}>
          <NavLink to="/account" className="nav-item nav-me" onClick={onNavigate} aria-label={rail ? 'Mein Konto' : undefined}>
            <span className="avatar" aria-hidden="true">{(me?.username ?? '?').slice(0, 1).toUpperCase()}</span>
            <span className="lbl who">
              <span className="trunc" title={me?.username}>{me?.username ?? 'Mein Konto'}</span>
              {me && <span className="role">{ROLE_LABEL[me.role]}</span>}
            </span>
          </NavLink>
        </RailTip>
        <Tip text="Abmelden" side={rail ? 'right' : 'top'}>
          <button type="button" className="nav-logout" aria-label="Abmelden" onClick={logout}>
            <LogOut className="i" />
          </button>
        </Tip>
      </div>
    </>
  );
}
