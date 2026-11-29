import type { ReactNode } from 'react';
import { cn } from '@/lib/cn';
import type { Kind, St } from '@/lib/status';

const INK = 'var(--st-ink)';
const sw = { strokeWidth: 1.8, strokeLinecap: 'round' as const, strokeLinejoin: 'round' as const };

/** Sieben eigene Zeichen mit eigener Silhouette, damit Zustand nie nur Farbe ist. */
function glyph(kind: Kind): ReactNode {
  switch (kind) {
    case 'ok':
      return (<><circle cx="8" cy="8" r="7" fill="currentColor" /><path d="M4.6 8.3l2.3 2.3 4.5-4.9" fill="none" stroke={INK} {...sw} /></>);
    case 'warn':
      return (<><path d="M8 1.2a1.2 1.2 0 0 1 1.05.6l6 10.6A1.2 1.2 0 0 1 14 14.2H2a1.2 1.2 0 0 1-1.05-1.8l6-10.6A1.2 1.2 0 0 1 8 1.2z" fill="currentColor" /><path d="M8 5.6v3.6" stroke={INK} {...sw} /><circle cx="8" cy="11.6" r="1" fill={INK} /></>);
    case 'crit':
      return (<><path d="M5.1 1h5.8L15 5.1v5.8L10.9 15H5.1L1 10.9V5.1z" fill="currentColor" /><path d="M5.5 5.5l5 5M10.5 5.5l-5 5" stroke={INK} {...sw} /></>);
    case 'paused':
      return (<><rect x="1" y="1" width="14" height="14" rx="3" fill="currentColor" /><path d="M6 5v6M10 5v6" stroke={INK} {...sw} /></>);
    case 'new':
      return <circle cx="8" cy="8" r="6.1" fill="none" stroke="currentColor" strokeWidth="1.8" />;
    case 'info':
      return (<><circle cx="8" cy="8" r="7" fill="currentColor" /><path d="M8 7.4v3.8" stroke={INK} {...sw} /><circle cx="8" cy="4.8" r="1" fill={INK} /></>);
    default:
      return (<><circle cx="8" cy="8" r="6.1" fill="none" stroke="currentColor" strokeWidth="1.8" strokeDasharray="2.6 2.2" /><circle cx="8" cy="8" r="1.4" fill="currentColor" /></>);
  }
}

export function StatusGlyph({ kind, label, className }: { kind: Kind; label?: string; className?: string }) {
  return (
    <svg className={cn('sg', 'sg-' + kind, className)} viewBox="0 0 16 16" role={label ? 'img' : undefined} aria-label={label} aria-hidden={label ? undefined : true}>
      {glyph(kind)}
    </svg>
  );
}

/** Zeichen plus Wort. */
export function Status({ st, children, hideLabelBelow }: { st: St; children?: ReactNode; hideLabelBelow?: 'sm' | 'md' | 'lg' }) {
  return (
    <span className="st" title={hideLabelBelow ? st.label : undefined}>
      <StatusGlyph kind={st.kind} label={hideLabelBelow ? st.label : undefined} />
      <span className={hideLabelBelow ? 'c-hide-' + hideLabelBelow : undefined} aria-hidden={hideLabelBelow ? true : undefined}>
        {children ?? st.label}
      </span>
    </span>
  );
}

export function Tag({ kind, children }: { kind?: 'ok' | 'warn' | 'crit' | 'paused' | 'accent'; children: ReactNode }) {
  return <span className={cn('tag', kind && 'tag-' + kind)}>{children}</span>;
}

export interface PulseItem { kind: Kind; title?: string }
const PULSE_CLASS: Record<Kind, string> = { ok: '', warn: 'w', crit: 'c', paused: 'p', unknown: 'n', new: 'n', info: '' };

/** Zustand über Zeit: Ruhe ist niedrig, Ausschlag ist hoch. Höhe und Farbe sagen dasselbe. */
export function PulseBand({ items, label }: { items: PulseItem[]; label: string }) {
  if (items.length === 0) items = [{ kind: 'unknown' }];
  return (
    <span className="pulse" role="img" aria-label={label}>
      {items.map((it, i) => (
        <i key={i} className={PULSE_CLASS[it.kind]} title={it.title} />
      ))}
    </span>
  );
}

export function PulseLegend({ items }: { items: [Kind, string][] }) {
  return (
    <span className="pulse-legend" aria-hidden="true">
      {items.map(([k, text]) => (
        <span key={text}>
          <span className="pulse"><i className={PULSE_CLASS[k]} /></span>
          {text}
        </span>
      ))}
    </span>
  );
}

export function Meter({ value, warn = 80, crit = 92, label = 'Auslastung' }: { value: number; warn?: number; crit?: number; label?: string }) {
  const v = Math.max(0, Math.min(100, value));
  return (
    <div className={cn('meter', v >= crit ? 'crit' : v >= warn && 'warn')} role="meter" aria-label={label} aria-valuenow={Math.round(v)} aria-valuetext={Math.round(v) + ' %'} aria-valuemin={0} aria-valuemax={100}>
      <i style={{ width: v + '%' }} />
    </div>
  );
}

export function Sparkline({ values, max, label }: { values: number[]; max?: number; label: string }) {
  if (values.length < 2) return <svg className="spark" role="img" aria-label={label + ': noch keine Daten'} />;
  const top = max ?? Math.max(...values, 1);
  const w = 100;
  const h = 32;
  const pts = values.map((y, i) => `${((i / (values.length - 1)) * w).toFixed(1)},${(h - 1 - (Math.min(y, top) / top) * (h - 2)).toFixed(1)}`).join(' ');
  return (
    <svg className="spark" viewBox={`0 0 ${w} ${h}`} preserveAspectRatio="none" role="img" aria-label={label}>
      <polygon points={`0,${h} ${pts} ${w},${h}`} />
      <polyline points={pts} />
    </svg>
  );
}
