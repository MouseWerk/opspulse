import { useMemo, useState, type ReactNode } from 'react';
import { cn } from '@/lib/cn';

export interface DiffLine { type: 'ctx' | 'add' | 'del' | 'hunk'; a?: number; b?: number; text: string }

/** Unified-Diff (wie ihn der Server liefert) in Zeilen zerlegen. */
export function parseUnified(diff: string): DiffLine[] {
  const out: DiffLine[] = [];
  let a = 0;
  let b = 0;
  for (const raw of diff.split('\n')) {
    if (raw.startsWith('+++') || raw.startsWith('---') || raw.startsWith('diff ') || raw.startsWith('index ')) continue;
    if (raw.startsWith('@@')) {
      const m = /@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@(.*)/.exec(raw);
      if (m) {
        a = Number(m[1]);
        b = Number(m[2]);
        out.push({ type: 'hunk', text: `Zeile ${a}${m[3] ? ':' + m[3] : ''}` });
      }
      continue;
    }
    if (raw.startsWith('\\')) continue;
    if (raw.startsWith('+')) out.push({ type: 'add', b: b++, text: raw.slice(1) });
    else if (raw.startsWith('-')) out.push({ type: 'del', a: a++, text: raw.slice(1) });
    else if (raw.startsWith(' ') || raw === '') {
      if (raw === '' && a === 0 && b === 0) continue;
      out.push({ type: 'ctx', a: a++, b: b++, text: raw.slice(1) });
    }
  }
  while (out.length && out[out.length - 1]?.type === 'ctx' && out[out.length - 1]?.text === '') out.pop();
  return out;
}

/** Zeilenweiser Vergleich zweier Texte (LCS), mit drei Zeilen Umgebung. */
export function diffTexts(before: string, after: string, context = 3): DiffLine[] {
  const A = before.split('\n');
  const B = after.split('\n');
  const n = A.length;
  const m = B.length;
  if (n * m > 6_000_000) {
    return [...A.map((text, i): DiffLine => ({ type: 'del', a: i + 1, text })), ...B.map((text, i): DiffLine => ({ type: 'add', b: i + 1, text }))];
  }
  const w = m + 1;
  const L = new Uint32Array((n + 1) * w);
  for (let i = n - 1; i >= 0; i--) {
    for (let j = m - 1; j >= 0; j--) {
      L[i * w + j] = A[i] === B[j] ? (L[(i + 1) * w + j + 1] ?? 0) + 1 : Math.max(L[(i + 1) * w + j] ?? 0, L[i * w + j + 1] ?? 0);
    }
  }
  const all: DiffLine[] = [];
  let i = 0;
  let j = 0;
  while (i < n && j < m) {
    if (A[i] === B[j]) all.push({ type: 'ctx', a: ++i, b: ++j, text: A[i - 1] ?? '' });
    else if ((L[(i + 1) * w + j] ?? 0) >= (L[i * w + j + 1] ?? 0)) all.push({ type: 'del', a: ++i, text: A[i - 1] ?? '' });
    else all.push({ type: 'add', b: ++j, text: B[j - 1] ?? '' });
  }
  while (i < n) all.push({ type: 'del', a: ++i, text: A[i - 1] ?? '' });
  while (j < m) all.push({ type: 'add', b: ++j, text: B[j - 1] ?? '' });

  const keep = new Uint8Array(all.length);
  all.forEach((l, k) => {
    if (l.type !== 'ctx') for (let x = Math.max(0, k - context); x <= Math.min(all.length - 1, k + context); x++) keep[x] = 1;
  });
  const out: DiffLine[] = [];
  let skipped = 0;
  all.forEach((l, k) => {
    if (keep[k]) {
      if (skipped > 0 || out.length === 0) out.push({ type: 'hunk', text: `Zeile ${l.a ?? l.b ?? 1}` + (skipped ? `, ${skipped} unveränderte Zeilen davor` : '') });
      skipped = 0;
      out.push(l);
    } else skipped++;
  });
  return out;
}

export function diffStat(lines: DiffLine[]): { add: number; del: number } {
  let add = 0;
  let del = 0;
  for (const l of lines) {
    if (l.type === 'add') add++;
    else if (l.type === 'del') del++;
  }
  return { add, del };
}

export function DiffStat({ lines }: { lines: DiffLine[] }) {
  const s = diffStat(lines);
  return (
    <span className="diff-stat" aria-label={`${s.add} Zeilen hinzugefügt, ${s.del} entfernt`}>
      <span className="a">+{s.add}</span>
      <span className="d">−{s.del}</span>
    </span>
  );
}

function Row({ l }: { l: DiffLine }) {
  if (l.type === 'hunk') {
    return (
      <div className="dl hunk">
        <b />
        <b />
        <span>@@ {l.text}</span>
      </div>
    );
  }
  return (
    <div className={cn('dl', l.type === 'add' && 'add', l.type === 'del' && 'del')}>
      <b>{l.a ?? ''}</b>
      <b>{l.b ?? ''}</b>
      {l.type === 'add' ? <em aria-label="hinzugefügt">+</em> : l.type === 'del' ? <em aria-label="entfernt">−</em> : <em> </em>}
      <span>{l.text}</span>
    </div>
  );
}

/** Nebeneinander: entfernte und hinzugefügte Zeilen eines Blocks stehen sich gegenüber. */
function pair(lines: DiffLine[]): [DiffLine | null, DiffLine | null][] {
  const out: [DiffLine | null, DiffLine | null][] = [];
  let k = 0;
  while (k < lines.length) {
    const l = lines[k]!;
    if (l.type === 'hunk' || l.type === 'ctx') {
      out.push([l, l]);
      k++;
      continue;
    }
    const dels: DiffLine[] = [];
    const adds: DiffLine[] = [];
    while (k < lines.length && lines[k]!.type === 'del') dels.push(lines[k++]!);
    while (k < lines.length && lines[k]!.type === 'add') adds.push(lines[k++]!);
    for (let x = 0; x < Math.max(dels.length, adds.length); x++) out.push([dels[x] ?? null, adds[x] ?? null]);
  }
  return out;
}

export function DiffView({ lines, title, action, label, empty }: { lines: DiffLine[]; title: ReactNode; action?: ReactNode; label: string; empty?: ReactNode }) {
  const [side, setSide] = useState(false);
  const pairs = useMemo(() => (side ? pair(lines) : []), [side, lines]);
  const none = lines.every((l) => l.type === 'ctx' || l.type === 'hunk');
  return (
    <div className="diff">
      <div className="diff-head">
        <span className="grow">{title}</span>
        <DiffStat lines={lines} />
        <div className="btn-group" role="group" aria-label="Darstellung">
          <button type="button" className="btn" aria-pressed={!side} onClick={() => setSide(false)}>
            Untereinander
          </button>
          <button type="button" className="btn" aria-pressed={side} onClick={() => setSide(true)}>
            Nebeneinander
          </button>
        </div>
        {action}
      </div>
      {none ? (
        <p className="muted p-3">{empty ?? 'Kein Unterschied.'}</p>
      ) : side ? (
        <div className="diff-body" tabIndex={0} aria-label={label}>
          {pairs.map(([l, r], i) =>
            l && l.type === 'hunk' ? (
              <Row key={i} l={l} />
            ) : (
              <div key={i} className="grid grid-cols-2">
                <div className={cn('dl !min-w-0', l?.type === 'del' && 'del')} style={{ gridTemplateColumns: '2.5rem 1.25rem minmax(0,1fr)' }}>
                  <b>{l?.a ?? ''}</b>
                  {l?.type === 'del' ? <em aria-label="entfernt">−</em> : <em> </em>}
                  <span className="overflow-hidden text-ellipsis" title={l?.text}>{l?.text ?? ''}</span>
                </div>
                <div className={cn('dl !min-w-0', r?.type === 'add' && 'add')} style={{ gridTemplateColumns: '2.5rem 1.25rem minmax(0,1fr)' }}>
                  <b>{r?.b ?? ''}</b>
                  {r?.type === 'add' ? <em aria-label="hinzugefügt">+</em> : <em> </em>}
                  <span className="overflow-hidden text-ellipsis" title={r?.text}>{r?.text ?? ''}</span>
                </div>
              </div>
            ),
          )}
        </div>
      ) : (
        <div className="diff-body" tabIndex={0} aria-label={label}>
          {lines.map((l, i) => (
            <Row key={i} l={l} />
          ))}
        </div>
      )}
    </div>
  );
}

/** JSON stabil einrücken und sortieren, damit Vorher und Nachher vergleichbar sind. */
export function stableJson(v: unknown): string {
  const sortKeys = (x: unknown): unknown => {
    if (Array.isArray(x)) return x.map(sortKeys);
    if (x && typeof x === 'object') {
      return Object.fromEntries(Object.entries(x as Record<string, unknown>).sort(([a], [b]) => a.localeCompare(b)).map(([k, val]) => [k, sortKeys(val)]));
    }
    return x;
  };
  if (typeof v === 'string') {
    try {
      return JSON.stringify(sortKeys(JSON.parse(v)), null, 2);
    } catch {
      return v;
    }
  }
  return v == null ? '' : JSON.stringify(sortKeys(v), null, 2);
}
