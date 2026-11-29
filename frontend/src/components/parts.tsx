import { Check, ChevronRight, Copy, Info, Lock, ShieldAlert, TriangleAlert } from 'lucide-react';
import { useEffect, useState, type ReactNode } from 'react';
import { Link } from 'react-router-dom';
import { ApiError, errorText } from '@/lib/api';
import { cn } from '@/lib/cn';
import { full, relative } from '@/lib/format';
import { Button, Tip } from './ui';
import { StatusGlyph } from './status';

export function PageHeader({ title, sub, actions, crumbs }: { title: ReactNode; sub?: ReactNode; actions?: ReactNode; crumbs?: { to?: string; label: string }[] }) {
  return (
    <header className="page-head">
      <div className="titles">
        {crumbs && crumbs.length > 0 && (
          <p className="crumbs">
            {crumbs.map((c, i) => (
              <span key={i} className="inline-flex items-center gap-1.5">
                {i > 0 && <ChevronRight className="i" />}
                {c.to ? <Link to={c.to}>{c.label}</Link> : <span>{c.label}</span>}
              </span>
            ))}
          </p>
        )}
        <h1>{title}</h1>
        {sub && <p className="sub">{sub}</p>}
      </div>
      {actions && <div className="actions">{actions}</div>}
    </header>
  );
}

export function Panel({ title, aside, children, className, bodyClass, flush }: { title?: ReactNode; aside?: ReactNode; children: ReactNode; className?: string; bodyClass?: string; flush?: boolean }) {
  return (
    <section className={cn('panel', className)}>
      {(title || aside) && (
        <div className="panel-head">
          <h2>{title}</h2>
          {aside}
        </div>
      )}
      {flush ? children : <div className={cn('panel-body', bodyClass)}>{children}</div>}
    </section>
  );
}

type NoticeKind = 'info' | 'warn' | 'crit' | 'ok' | 'lock';
export function Notice({ kind = 'info', title, children, action, className }: { kind?: NoticeKind; title?: ReactNode; children?: ReactNode; action?: ReactNode; className?: string }) {
  const Icon = kind === 'lock' ? Lock : kind === 'warn' ? TriangleAlert : kind === 'crit' ? ShieldAlert : Info;
  return (
    <div className={cn('notice', (kind === 'warn' || kind === 'lock') && 'notice-warn', kind === 'crit' && 'notice-crit', kind === 'ok' && 'notice-ok', className)} role={kind === 'crit' ? 'alert' : 'note'}>
      {kind === 'ok' ? <StatusGlyph kind="ok" /> : kind === 'crit' ? <StatusGlyph kind="crit" /> : <Icon className="i" />}
      <div className="body">
        {title && <strong>{title} </strong>}
        {children}
      </div>
      {action}
    </div>
  );
}

export function KV({ items }: { items: [ReactNode, ReactNode][] }) {
  return (
    <dl className="kv">
      {items.map(([k, v], i) => (
        <div key={i} className="contents">
          <dt>{k}</dt>
          <dd>{v ?? '–'}</dd>
        </div>
      ))}
    </dl>
  );
}

export async function copyText(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    const ta = document.createElement('textarea');
    ta.value = text;
    ta.style.position = 'fixed';
    ta.style.opacity = '0';
    document.body.append(ta);
    ta.select();
    const ok = document.execCommand('copy');
    ta.remove();
    return ok;
  }
}

export function CopyButton({ text, label = 'Kopieren' }: { text: string; label?: string }) {
  const [done, setDone] = useState(false);
  useEffect(() => {
    if (!done) return;
    const t = window.setTimeout(() => setDone(false), 2000);
    return () => window.clearTimeout(t);
  }, [done]);
  return (
    <Tip text={done ? 'Kopiert' : label}>
      <button type="button" className="btn btn-ghost btn-icon" aria-label={done ? 'Kopiert' : label} onClick={() => void copyText(text).then(setDone)}>
        {done ? <Check className="i" /> : <Copy className="i" />}
      </button>
    </Tip>
  );
}

export function CopyLine({ text, label }: { text: string; label?: string }) {
  return (
    <div className="copyline">
      {/* Rollt bei langen Adressen waagerecht; mit tabIndex auch per Tastatur erreichbar. */}
      <code tabIndex={0} aria-label={label ? `${label}: ${text}` : text}>{text}</code>
      <CopyButton text={text} label={label} />
    </div>
  );
}

/** Relative Zeit, voller Zeitstempel im Tooltip. Frischt sich einmal je halbe Minute auf. */
export function Rel({ at, className }: { at: string | null | undefined; className?: string }) {
  const [, tick] = useState(0);
  useEffect(() => {
    const t = window.setInterval(() => tick((n) => n + 1), 30_000);
    return () => window.clearInterval(t);
  }, []);
  if (!at) return <span className={cn('subtle', className)}>–</span>;
  return (
    <time className={className} dateTime={at} title={full(at)}>
      {relative(at)}
    </time>
  );
}

export function Empty({ title, children, action }: { title: ReactNode; children?: ReactNode; action?: ReactNode }) {
  return (
    <div className="empty">
      <p>
        <strong>{title}</strong> {children}
      </p>
      {action}
    </div>
  );
}

export function GoodEmpty({ children }: { children: ReactNode }) {
  return (
    <div className="empty">
      <p className="st">
        <StatusGlyph kind="ok" />
        {children}
      </p>
    </div>
  );
}

/** Fehler an der Stelle des Inhalts: was scheiterte, was zu tun ist, Rohtext zum Aufklappen. */
export function ErrorBox({ error, retry, what }: { error: unknown; retry?: () => void; what?: string }) {
  const api = error instanceof ApiError ? error : null;
  const unsupported = api?.code === 'unsupported';
  return (
    <Notice kind={unsupported ? 'info' : 'crit'} title={what} action={retry && !unsupported ? <Button onClick={retry}>Erneut versuchen</Button> : undefined}>
      {errorText(error)}
      {api && api.message && api.code !== 'network' && (
        <details className="mt-1">
          <summary className="subtle cursor-pointer">Meldung des Servers</summary>
          <code className="block mt-1 wrap-anywhere">
            {api.code}: {api.message}
          </code>
        </details>
      )}
    </Notice>
  );
}

export function SkeletonRows({ rows = 6, cols = 4 }: { rows?: number; cols?: number }) {
  return (
    <div aria-busy="true" aria-label="Lädt" style={{ overflow: 'hidden' }}>
      <table className="tbl" style={{ tableLayout: 'fixed' }}>
        <tbody>
          {Array.from({ length: rows }, (_, r) => (
            <tr key={r}>
              {Array.from({ length: cols }, (_, c) => (
                <td key={c}>
                  <span className="skel" style={{ width: `${c === 0 ? 45 : 40 + ((r * 3 + c * 5) % 6) * 9}%` }} />
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

/** Rahmen für Abfragen: lädt, Fehler, Inhalt. */
export function Load<T>({ q, children, what, rows, cols }: { q: { data: T | undefined; error: unknown; isPending: boolean; refetch: () => unknown }; children: (data: T) => ReactNode; what?: string; rows?: number; cols?: number }) {
  if (q.data !== undefined) return <>{children(q.data)}</>;
  if (q.error) return <ErrorBox error={q.error} retry={() => void q.refetch()} what={what} />;
  return <SkeletonRows rows={rows} cols={cols} />;
}

/** Weiche Umbruchstellen nach Trennzeichen: „alert_rule.create“ bricht nach dem Punkt, nicht mitten im Wort. */
function breakable(text: string): ReactNode {
  if (text.length < 12) return text;
  // Nach _ / @ und nach einem Punkt vor einem Buchstaben; Zeiten und Daten („11:39“, „23.02.“) bleiben ganz.
  const parts = text.split(/(?<=[_/@])|(?<=\.)(?=[A-Za-z])/);
  return parts.length < 2 ? text : parts.map((p, i) => (i < parts.length - 1 ? <span key={i}>{p}<wbr /></span> : p));
}

export function Mono({ children, className }: { children: ReactNode; className?: string }) {
  return <span className={cn('mono', className)}>{typeof children === 'string' ? breakable(children) : children}</span>;
}
