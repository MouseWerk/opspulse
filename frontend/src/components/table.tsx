import { ArrowDown, ArrowUp } from 'lucide-react';
import { useMemo, useState, type KeyboardEvent, type ReactNode } from 'react';
import { useNavigate } from 'react-router-dom';
import { cn } from '@/lib/cn';
import { Empty } from './parts';

export interface Column<T> {
  id: string;
  header: ReactNode;
  cell: (row: T) => ReactNode;
  /** Spalte weicht unter dieser Stufe der Inhaltsbreite */
  hide?: 'sm' | 'md' | 'lg' | 'xl';
  num?: boolean;
  /** Wert zum Sortieren. Ohne ihn ist die Spalte nicht sortierbar. */
  sort?: (row: T) => string | number | null | undefined;
  className?: string;
  /** Kopf nur für Screenreader */
  srOnly?: boolean;
}

interface Props<T> {
  columns: Column<T>[];
  rows: T[];
  rowKey: (row: T) => string | number;
  href?: (row: T) => string | undefined;
  onSelect?: (row: T) => void;
  selected?: string | number | null;
  empty?: ReactNode;
  initialSort?: { id: string; dir: 'asc' | 'desc' };
  label: string;
}

export function DataTable<T>({ columns, rows, rowKey, href, onSelect, selected, empty, initialSort, label }: Props<T>) {
  const nav = useNavigate();
  const [sort, setSort] = useState(initialSort ?? null);

  const sorted = useMemo(() => {
    if (!sort) return rows;
    const col = columns.find((c) => c.id === sort.id);
    if (!col?.sort) return rows;
    const get = col.sort;
    const dir = sort.dir === 'asc' ? 1 : -1;
    return [...rows].sort((a, b) => {
      const x = get(a);
      const y = get(b);
      if (x == null && y == null) return 0;
      if (x == null) return 1;
      if (y == null) return -1;
      if (typeof x === 'number' && typeof y === 'number') return (x - y) * dir;
      return String(x).localeCompare(String(y), 'de', { numeric: true }) * dir;
    });
  }, [rows, sort, columns]);

  if (rows.length === 0) return <>{empty ?? <Empty title="Keine Einträge." />}</>;

  const activate = (row: T) => {
    const to = href?.(row);
    if (to) nav(to);
    else onSelect?.(row);
  };
  const clickable = Boolean(href || onSelect);

  const onKey = (e: KeyboardEvent<HTMLTableRowElement>, row: T) => {
    if (e.target !== e.currentTarget) return;
    if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault();
      activate(row);
    } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      const sib = e.key === 'ArrowDown' ? e.currentTarget.nextElementSibling : e.currentTarget.previousElementSibling;
      (sib as HTMLElement | null)?.focus();
    }
  };

  return (
    <div className="tbl-wrap">
      <table className="tbl" aria-label={label}>
        <thead>
          <tr>
            {columns.map((c) => {
              const active = sort?.id === c.id;
              return (
                <th key={c.id} scope="col" className={cn(c.hide && 'c-hide-' + c.hide, c.num && 'num')} aria-sort={active ? (sort?.dir === 'asc' ? 'ascending' : 'descending') : undefined}>
                  {c.srOnly ? (
                    <span className="sr">{c.header}</span>
                  ) : c.sort ? (
                    <button type="button" onClick={() => setSort(active && sort?.dir === 'asc' ? { id: c.id, dir: 'desc' } : { id: c.id, dir: 'asc' })}>
                      {c.header}
                      {active && (sort?.dir === 'asc' ? <ArrowUp className="i" style={{ width: '0.75rem', height: '0.75rem' }} /> : <ArrowDown className="i" style={{ width: '0.75rem', height: '0.75rem' }} />)}
                    </button>
                  ) : (
                    c.header
                  )}
                </th>
              );
            })}
          </tr>
        </thead>
        <tbody>
          {sorted.map((row) => {
            const key = rowKey(row);
            return (
              <tr
                key={key}
                tabIndex={clickable ? 0 : undefined}
                aria-selected={selected != null ? selected === key : undefined}
                data-href={clickable ? '' : undefined}
                onClick={clickable ? (e) => !(e.target as HTMLElement).closest('button,a,input,select') && activate(row) : undefined}
                onKeyDown={clickable ? (e) => onKey(e, row) : undefined}
              >
                {columns.map((c) => (
                  <td key={c.id} className={cn(c.hide && 'c-hide-' + c.hide, c.num && 'num', c.className)}>
                    {c.cell(row)}
                  </td>
                ))}
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

/** Zwei Zeilen in einer Zelle: Name und das Wichtigste darunter. */
export function Two({ top, bottom, mono }: { top: ReactNode; bottom?: ReactNode; mono?: boolean }) {
  return (
    <div className="two">
      <span className={cn('name', mono && 'mono')}>{top}</span>
      {bottom != null && bottom !== '' && <small>{bottom}</small>}
    </div>
  );
}
