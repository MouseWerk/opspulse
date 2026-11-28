import { ArrowDownToLine, ArrowUpToLine, Download, Filter, Pause, Play, TriangleAlert, WrapText } from 'lucide-react';
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { cn } from '@/lib/cn';
import { clockMs, day, int } from '@/lib/format';
import { StatusGlyph } from './status';
import { Button } from './ui';

export type Level = 'info' | 'warn' | 'err' | 'debug';
/** Eine Zeile, wie die Quelle sie liefert. `key` erkennt Doppelte: Cursor im Journal, Zeit plus Text bei Containern. */
export interface LineInput { key: string; ts: string | null; level: Level; text: string; meta?: string }
export interface StreamLine extends LineInput { kind: 'line'; id: number }
interface Gap { kind: 'gap'; id: number; text: string }
interface Note { kind: 'note'; id: number; text: string }
type Item = StreamLine | Gap | Note;

const MAX = 5000;
const GAP_TEXT = 'Hier fehlen Zeilen. Sie ließen sich nicht nachladen.';

export interface StreamSource<T> {
  /** Adresse des SSE-Stroms */
  url: string;
  /** Name des Ereignisses mit einer Zeile */
  event: string;
  toLine: (data: T) => LineInput;
  /**
   * Ältere Zeilen nachladen. `oldest` ist die älteste Zeile im Fenster, `round` zählt die Aufrufe.
   * `more` sagt, ob es danach noch ältere geben kann.
   */
  older?: (oldest: StreamLine | null, round: number) => Promise<{ lines: LineInput[]; more: boolean }>;
  /**
   * Zeilen nach `last` nachholen (nach einer Trennung oder wenn der Agent Zeilen verworfen hat).
   * `complete` ist falsch, wenn sich die Lücke nicht ganz schließen ließ.
   */
  fill?: (last: StreamLine) => Promise<{ lines: LineInput[]; complete: boolean }>;
}

/**
 * Live-Strom für Logs und Journal (CONCEPT.md 12.2): Folgen, Anhalten, Filter,
 * sichtbare Lücke bei „lagged“, Trennzeile bei Verbindungsverlust.
 */
export function LogStream<T>({ source, label, footer, toolbar, initialLevel = 'all' }: { source: StreamSource<T>; label: string; footer?: ReactNode; toolbar?: ReactNode; initialLevel?: 'all' | 'warn' | 'err' }) {
  const [items, setItems] = useState<Item[]>([]);
  const [paused, setPaused] = useState(false);
  const [follow, setFollow] = useState(true);
  const [held, setHeld] = useState(0);
  const [wrap, setWrap] = useState(true);
  const [filter, setFilter] = useState('');
  const [level, setLevel] = useState<'all' | 'warn' | 'err'>(initialLevel);
  const [conn, setConn] = useState<'connecting' | 'live' | 'lost' | 'ended'>('connecting');

  const [olderState, setOlderState] = useState<'idle' | 'busy' | 'done' | 'error'>('idle');

  const box = useRef<HTMLDivElement>(null);
  const buffer = useRef<Item[]>([]);
  const heldBuf = useRef<Item[]>([]);
  const pausedRef = useRef(false);
  const followRef = useRef(true);
  const seq = useRef(0);
  const keys = useRef(new Set<string>());
  const lastLine = useRef<StreamLine | null>(null);
  /** Solange eine Lücke nachgeladen wird, warten neue Zeilen hier, damit die Reihenfolge stimmt. */
  const filling = useRef(false);
  const waiting = useRef<LineInput[]>([]);
  const olderRound = useRef(0);
  const extra = useRef(0);
  const keepScroll = useRef<number | null>(null);
  const src = useRef(source);
  src.current = source;

  const enqueue = useCallback((item: Item) => {
    if (pausedRef.current) heldBuf.current.push(item);
    else buffer.current.push(item);
  }, []);

  /** Nimmt eine Zeile an, wenn sie noch nicht im Fenster steht. */
  const addLine = useCallback(
    (l: LineInput) => {
      if (keys.current.has(l.key)) return;
      keys.current.add(l.key);
      const item: StreamLine = { ...l, kind: 'line', id: ++seq.current };
      lastLine.current = item;
      enqueue(item);
    },
    [enqueue],
  );
  const addMarker = useCallback((kind: 'gap' | 'note', text: string) => enqueue({ kind, text, id: ++seq.current }), [enqueue]);

  /** Holt nach, was seit der letzten Zeile fehlt. Ein Lückenzeichen gibt es nur, wenn das nicht ganz gelingt. */
  const fillGap = useCallback(
    async (fallback: string) => {
      const last = lastLine.current;
      const fill = src.current.fill;
      if (!last || !fill) {
        if (!fill) addMarker('gap', fallback);
        return;
      }
      if (filling.current) return;
      filling.current = true;
      try {
        const res = await fill(last);
        if (!res.complete) addMarker('gap', GAP_TEXT);
        res.lines.forEach(addLine);
      } catch {
        addMarker('gap', GAP_TEXT);
      } finally {
        filling.current = false;
        const rest = waiting.current;
        waiting.current = [];
        rest.forEach(addLine);
      }
    },
    [addLine, addMarker],
  );

  // Zeilen sammeln und höchstens alle 100 ms in den DOM schreiben.
  useEffect(() => {
    const t = window.setInterval(() => {
      if (pausedRef.current) {
        setHeld(heldBuf.current.length);
        return;
      }
      if (buffer.current.length === 0) return;
      const add = buffer.current;
      buffer.current = [];
      setItems((prev) => {
        const next = prev.concat(add);
        const cap = MAX + extra.current;
        return next.length > cap ? next.slice(next.length - cap) : next;
      });
    }, 100);
    return () => window.clearInterval(t);
  }, []);

  useEffect(() => {
    let es: EventSource | null = null;
    let closed = false;
    let retry: number | undefined;
    let lostAt: string | null = null;
    setItems([]);
    buffer.current = [];
    heldBuf.current = [];
    waiting.current = [];
    keys.current = new Set();
    lastLine.current = null;
    olderRound.current = 0;
    extra.current = 0;
    setOlderState('idle');
    setConn('connecting');

    const connect = () => {
      if (closed) return;
      es = new EventSource(source.url, { withCredentials: true });
      es.onopen = () => {
        setConn('live');
        if (lostAt) {
          const [now] = clockMs(new Date().toISOString());
          addMarker('note', `Verbindung war von ${lostAt} bis ${now} getrennt.`);
          lostAt = null;
          // Der Strom schickt seinen Rückblick erneut; Doppelte fallen über den Schlüssel heraus.
          void fillGap(GAP_TEXT);
        }
      };
      es.onerror = () => {
        if (closed) return;
        if (!lostAt) lostAt = clockMs(new Date().toISOString())[0];
        setConn('lost');
        if (es && es.readyState === EventSource.CLOSED) {
          window.clearTimeout(retry);
          retry = window.setTimeout(connect, 5000);
        }
      };
      es.addEventListener(source.event, (e) => {
        try {
          const line = src.current.toLine(JSON.parse((e as MessageEvent<string>).data) as T);
          if (filling.current) waiting.current.push(line);
          else addLine(line);
        } catch {
          /* unlesbare Zeile überspringen */
        }
      });
      es.addEventListener('lagged', (e) => {
        const n = Number((e as MessageEvent<string>).data) || 0;
        void fillGap(`${n > 0 ? int(n) + ' Zeilen fehlen' : 'Zeilen fehlen'} hier. Der Agent kam mit dem Schreiben nicht nach.`);
      });
      es.addEventListener('error', (e) => {
        const data = (e as MessageEvent<string>).data;
        if (typeof data === 'string' && data) addMarker('note', 'Fehler im Strom: ' + data);
      });
      es.addEventListener('end', () => {
        closed = true;
        es?.close();
        setConn('ended');
        addMarker('note', 'Der Strom ist beendet.');
      });
    };
    connect();
    return () => {
      closed = true;
      window.clearTimeout(retry);
      es?.close();
    };
  }, [source.url, source.event, addLine, addMarker, fillGap]);

  /** „Ältere laden“: setzt Zeilen oben an und hält die Leseposition. */
  const loadOlder = async () => {
    const older = src.current.older;
    if (!older || olderState === 'busy') return;
    setOlderState('busy');
    try {
      const oldest = items.find((it): it is StreamLine => it.kind === 'line') ?? null;
      const res = await older(oldest, olderRound.current++);
      const fresh: StreamLine[] = [];
      for (const l of res.lines) {
        if (keys.current.has(l.key)) continue;
        // Nur, was wirklich älter ist: Neueres kommt über den Strom und gehört ans Ende.
        if (oldest?.ts && l.ts && l.ts > oldest.ts) continue;
        keys.current.add(l.key);
        fresh.push({ ...l, kind: 'line', id: ++seq.current });
      }
      if (fresh.length) {
        extra.current += fresh.length;
        const el = box.current;
        keepScroll.current = el ? el.scrollHeight - el.scrollTop : null;
        followRef.current = false;
        setFollow(false);
        setItems((prev) => [...fresh, ...prev]);
      }
      setOlderState(res.more ? 'idle' : 'done');
    } catch {
      setOlderState('error');
    }
  };

  useLayoutEffect(() => {
    const el = box.current;
    if (el && keepScroll.current != null) {
      el.scrollTop = el.scrollHeight - keepScroll.current;
      keepScroll.current = null;
    }
  }, [items]);

  const needle = filter.trim().toLowerCase();
  const shown = useMemo(
    () =>
      items.filter((it) => {
        if (it.kind !== 'line') return true;
        if (level === 'warn' && it.level !== 'warn' && it.level !== 'err') return false;
        if (level === 'err' && it.level !== 'err') return false;
        return !needle || it.text.toLowerCase().includes(needle);
      }),
    [items, needle, level],
  );

  useEffect(() => {
    if (followRef.current && box.current) box.current.scrollTop = box.current.scrollHeight;
  }, [shown]);

  const onScroll = () => {
    const el = box.current;
    if (!el) return;
    const atEnd = el.scrollHeight - el.scrollTop - el.clientHeight < 24;
    followRef.current = atEnd;
    setFollow(atEnd);
  };

  const toEnd = () => {
    const el = box.current;
    if (el) el.scrollTop = el.scrollHeight;
    followRef.current = true;
    setFollow(true);
  };

  const togglePause = () => {
    const next = !pausedRef.current;
    pausedRef.current = next;
    setPaused(next);
    if (!next) {
      buffer.current = buffer.current.concat(heldBuf.current);
      heldBuf.current = [];
      setHeld(0);
    }
  };

  const download = () => {
    const text = shown.map((it) => (it.kind === 'line' ? `${it.ts ?? ''} ${it.text}` : `--- ${it.text} ---`)).join('\n');
    const a = document.createElement('a');
    a.href = URL.createObjectURL(new Blob([text], { type: 'text/plain' }));
    a.download = label.replace(/[^\w.-]+/g, '_') + '.log';
    a.click();
    URL.revokeObjectURL(a.href);
  };

  const stateText = paused
    ? `Angehalten, ${int(held)} neue Zeilen warten`
    : conn === 'lost'
      ? 'Getrennt, neuer Versuch läuft'
      : conn === 'connecting'
        ? 'Verbindet'
        : conn === 'ended'
          ? 'Beendet'
          : follow
            ? 'Live, folgt dem Ende'
            : 'Live, du liest weiter oben';

  let lastDay = '';
  const lineCount = items.reduce((n, it) => n + (it.kind === 'line' ? 1 : 0), 0);

  return (
    <div className="stream">
      <div className="stream-bar">
        <span className={cn('stream-state', (paused || conn !== 'live') && 'paused-state')} aria-live="polite">
          <i className="live-dot" />
          <span>{stateText}</span>
        </span>
        <div className="input-icon grow">
          <Filter className="i" />
          <input className="input" type="search" placeholder="Zeilen filtern" aria-label="Zeilen filtern" value={filter} onChange={(e) => setFilter(e.target.value)} />
        </div>
        <select className="select" style={{ width: 'auto' }} aria-label="Mindeststufe" value={level} onChange={(e) => setLevel(e.target.value as 'all' | 'warn' | 'err')}>
          <option value="all">Alle Stufen</option>
          <option value="warn">ab Warnung</option>
          <option value="err">nur Fehler</option>
        </select>
        {toolbar}
        <Button icon={paused ? Play : Pause} aria-pressed={paused} onClick={togglePause}>
          {paused ? 'Fortsetzen' : 'Anhalten'}
        </Button>
        <Button className="c-hide-sm" icon={WrapText} iconOnly label="Lange Zeilen umbrechen" aria-pressed={wrap} onClick={() => setWrap((w) => !w)} />
        <Button className="c-hide-sm" icon={Download} iconOnly label="Fenster als Datei laden" onClick={download} />
      </div>
      <div className="stream-body">
        <div
          className={cn('log', !wrap && 'nowrap-lines')}
          ref={box}
          role="log"
          aria-live="off"
          aria-label={label}
          tabIndex={0}
          onScroll={onScroll}
          onKeyDown={(e) => {
            if (e.key === 'End') toEnd();
            if (e.key === ' ' && e.target === e.currentTarget) {
              e.preventDefault();
              togglePause();
            }
          }}
        >
          {source.older && lineCount > 0 && (
            <div className="log-older">
              {olderState === 'done' ? (
                <span className="subtle">Keine älteren Zeilen mehr.</span>
              ) : (
                <Button variant="ghost" icon={ArrowUpToLine} busy={olderState === 'busy'} onClick={() => void loadOlder()}>
                  {olderState === 'busy' ? 'Lädt…' : olderState === 'error' ? 'Ältere laden (erneut versuchen)' : 'Ältere laden'}
                </Button>
              )}
            </div>
          )}
          {shown.length === 0 && <p className="log-day">{conn === 'connecting' ? 'Verbindet…' : needle || level !== 'all' ? 'Keine Zeile passt zum Filter.' : 'Noch keine Zeilen.'}</p>}
          {shown.map((it) => {
            if (it.kind === 'gap') {
              return (
                <div key={it.id} className="log-gap" role="note">
                  <TriangleAlert className="i" />
                  <span>{it.text}</span>
                </div>
              );
            }
            if (it.kind === 'note') return <div key={it.id} className="log-day">{it.text}</div>;
            const [t, ms] = clockMs(it.ts);
            const d = it.ts ? day(it.ts) : '';
            const head = d && d !== lastDay ? <div className="log-day">{d === 'heute' ? 'Heute' : d === 'gestern' ? 'Gestern' : d}</div> : null;
            if (d) lastDay = d;
            return (
              <div key={it.id}>
                {head}
                <div className={cn('log-line', it.level === 'warn' && 'lv-warn', it.level === 'err' && 'lv-err', it.level === 'debug' && 'lv-debug')} title={it.meta}>
                  <time>
                    {t}
                    <span className="ms">{ms}</span>
                  </time>
                  {it.level === 'err' ? <StatusGlyph kind="crit" label="Fehler" className="lv" /> : it.level === 'warn' ? <StatusGlyph kind="warn" label="Warnung" className="lv" /> : <span />}
                  <span className="msg" title={wrap ? undefined : it.text}>{needle ? mark(it.text, needle) : it.text}</span>
                </div>
              </div>
            );
          })}
        </div>
        {!follow && !paused && (
          <Button className="stream-jump" icon={ArrowDownToLine} onClick={toEnd}>
            Zum Ende und folgen
          </Button>
        )}
      </div>
      <div className="stream-foot">
        <span>{int(lineCount)} Zeilen im Fenster</span>
        <span>Fenster hält höchstens {int(MAX)} neue Zeilen</span>
        {footer && <span className="c-hide-sm">{footer}</span>}
      </div>
    </div>
  );
}

function mark(text: string, needle: string): ReactNode {
  const i = text.toLowerCase().indexOf(needle);
  if (i < 0) return text;
  return (
    <>
      {text.slice(0, i)}
      <mark>{text.slice(i, i + needle.length)}</mark>
      {text.slice(i + needle.length)}
    </>
  );
}

/** Stufe einer Container-Zeile schätzen: stderr allein ist kein Fehler, viele Dienste loggen dorthin. */
export function guessLevel(line: string): Level {
  const head = line.slice(0, 160);
  if (/\b(error|fatal|panic|exception|critical|crit|emerg)\b/i.test(head) || /"level":\s*"(error|fatal)"/.test(head)) return 'err';
  if (/\b(warn|warning)\b/i.test(head) || /"level":\s*"warn/.test(head)) return 'warn';
  if (/\b(debug|trace)\b/i.test(head)) return 'debug';
  return 'info';
}
