import { useQuery } from '@tanstack/react-query';
import { Bot, Download, Lock, Search, Server, ShieldCheck, User } from 'lucide-react';
import { useMemo, useState } from 'react';
import { useSearchParams } from 'react-router-dom';
import { DiffView, diffTexts, parseUnified, stableJson } from '@/components/diff';
import { Empty, KV, Load, Mono, Notice, PageHeader, Panel } from '@/components/parts';
import { Status, StatusGlyph } from '@/components/status';
import { DataTable, type Column } from '@/components/table';
import { Button, Chip, Drawer, Modal } from '@/components/ui';
import { api, errorText } from '@/lib/api';
import { clock, dateTime, full, groupHash, int } from '@/lib/format';
import { usePermissions } from '@/lib/session';
import type { AuditEntry, AuditVerify } from '@/lib/types';

const OUTCOME: Record<string, { kind: 'ok' | 'crit' | 'warn'; label: string }> = { success: { kind: 'ok', label: 'ausgeführt' }, failure: { kind: 'crit', label: 'fehlgeschlagen' }, denied: { kind: 'warn', label: 'abgelehnt' } };

function Actor({ e }: { e: AuditEntry }) {
  const Icon = e.actor_kind === 'api_token' ? Bot : e.actor_kind === 'system' ? Server : User;
  return <span className={e.actor_kind === 'system' ? 'st subtle' : 'st'}><Icon className="i" />{e.actor_name}</span>;
}

function Outcome({ e, hide }: { e: AuditEntry; hide?: boolean }) {
  const o = OUTCOME[e.outcome] ?? OUTCOME.success!;
  if (e.outcome === 'denied') {
    return <span className="st st-warn" title={o.label}><Lock className="i" role="img" aria-label={o.label} /><span className={hide ? 'c-hide-lg' : undefined} aria-hidden={hide}>{o.label}</span></span>;
  }
  return <Status st={o} hideLabelBelow={hide ? 'lg' : undefined} />;
}

function target(e: AuditEntry): string {
  if (!e.target_type) return '–';
  return e.target_type.replace(/_/g, ' ') + (e.target_id ? ' ' + e.target_id : '');
}

export function AuditPage() {
  const { gate, isAdmin } = usePermissions();
  const [sp, setSp] = useSearchParams();
  const [exporting, setExporting] = useState(false);
  const [format, setFormat] = useState<'csv' | 'jsonl'>('csv');
  const outcome = sp.get('outcome') ?? '';
  const range = sp.get('range') ?? '7';
  const [search, setSearch] = useState('');
  const [sel, setSel] = useState<AuditEntry | null>(null);
  const [limit, setLimit] = useState(200);
  const since = useMemo(() => (range === 'all' ? undefined : new Date(Date.now() - Number(range) * 86_400_000).toISOString()), [range]);
  const q = useQuery({ queryKey: ['audit', outcome, range, limit], queryFn: () => api.get<AuditEntry[]>('/audit', { outcome, since, limit }), refetchInterval: 30_000 });
  const [verify, setVerify] = useState<{ busy: boolean; res: AuditVerify | null; err: string | null; at: Date | null }>({ busy: false, res: null, err: null, at: null });

  const set = (k: string, v: string) => {
    const n = new URLSearchParams(sp);
    if (v) n.set(k, v);
    else n.delete(k);
    setSp(n, { replace: true });
  };
  const rows = useMemo(() => {
    const n = search.trim().toLowerCase();
    return (q.data ?? []).filter((e) => !n || e.action.toLowerCase().includes(n) || e.actor_name.toLowerCase().includes(n) || target(e).toLowerCase().includes(n));
  }, [q.data, search]);

  const runVerify = async () => {
    setVerify((v) => ({ ...v, busy: true, err: null }));
    try {
      const res = await api.get<AuditVerify>('/audit/verify');
      setVerify({ busy: false, res, err: null, at: new Date() });
    } catch (e) {
      setVerify((v) => ({ ...v, busy: false, err: errorText(e) }));
    }
  };

  const multiDay = range !== '1';
  const cols: Column<AuditEntry>[] = [
    { id: 't', header: 'Zeit', cell: (e) => <Mono className="nowrap">{multiDay ? dateTime(e.occurred_at, true) : clock(e.occurred_at)}</Mono> },
    { id: 'who', header: 'Wer', hide: 'sm', cell: (e) => <Actor e={e} /> },
    { id: 'action', header: 'Aktion', cell: (e) => <div className="two"><span className="mono">{e.action}</span><small className="mob-only">{e.actor_name}</small></div> },
    { id: 'target', header: 'Ziel', hide: 'sm', className: 'wrap', cell: (e) => target(e) },
    { id: 'out', header: 'Ergebnis', cell: (e) => <Outcome e={e} hide /> },
  ];

  const diffLines = useMemo(() => {
    if (!sel) return [];
    if (sel.diff) return parseUnified(sel.diff);
    if (sel.before_state != null || sel.after_state != null) return diffTexts(stableJson(sel.before_state), stableJson(sel.after_state), 50);
    return [];
  }, [sel]);
  const meta = sel ? stableJson(sel.metadata) : '';

  return (
    <>
      <PageHeader
        title="Audit-Log"
        sub="Jede Änderung und jeder abgelehnte Versuch. Einträge lassen sich nicht ändern oder löschen, jeder trägt den Hash seines Vorgängers."
        actions={isAdmin ? <Button icon={Download} onClick={() => setExporting(true)}>Exportieren…</Button> : undefined}
      />
      {verify.res ? (
        verify.res.intact ? (
          <Notice kind="ok" title="Hash-Kette lückenlos." action={<Button busy={verify.busy} gate={gate({ role: 'admin' })} onClick={() => void runVerify()}>Jetzt prüfen</Button>}>
            {int(verify.res.entries_checked)} Einträge geprüft um {clock(verify.at)}.
          </Notice>
        ) : (
          <Notice kind="crit" title={`Die Kette bricht bei Eintrag ${verify.res.first_broken_id}.`} action={<Button busy={verify.busy} onClick={() => void runVerify()}>Erneut prüfen</Button>}>
            Einträge davor sind unverändert, alles danach ist nicht mehr belegbar. Geprüft: {int(verify.res.entries_checked)} Einträge.
          </Notice>
        )
      ) : (
        <Notice title="Die Hash-Kette wurde in dieser Sitzung noch nicht geprüft." action={<Button icon={ShieldCheck} busy={verify.busy} gate={gate({ role: 'admin' })} onClick={() => void runVerify()}>{verify.busy ? 'Wird geprüft…' : 'Kette prüfen'}</Button>}>
          {verify.err ?? 'Die Prüfung rechnet jeden Eintrag nach und meldet die erste Stelle, an der etwas nicht passt.'}
        </Notice>
      )}
      <div className="toolbar">
        <div className="input-icon grow"><Search className="i" /><input className="input" type="search" placeholder="Aktion, Ziel oder Person" aria-label="Audit-Log durchsuchen" value={search} onChange={(e) => setSearch(e.target.value)} /></div>
        <select className="select" style={{ width: 'auto' }} aria-label="Zeitraum" value={range} onChange={(e) => set('range', e.target.value === '7' ? '' : e.target.value)}>
          <option value="1">Letzte 24 Stunden</option>
          <option value="7">Letzte 7 Tage</option>
          <option value="30">Letzte 30 Tage</option>
          <option value="all">Alles</option>
        </select>
        <div className="chips" role="group" aria-label="Nach Ergebnis filtern">
          <Chip pressed={!outcome} onClick={() => set('outcome', '')}>Alle</Chip>
          <Chip pressed={outcome === 'failure'} onClick={() => set('outcome', 'failure')}><StatusGlyph kind="crit" />Fehlgeschlagen</Chip>
          <Chip pressed={outcome === 'denied'} onClick={() => set('outcome', 'denied')}><Lock className="i" />Abgelehnt</Chip>
        </div>
      </div>
      <Panel flush>
        <Load q={q} what="Das Audit-Log konnte nicht geladen werden." rows={10} cols={5}>
          {(data) => (
            <>
              <DataTable label="Audit-Log" columns={cols} rows={rows} rowKey={(e) => e.id} selected={sel?.id} onSelect={setSel} empty={<Empty title="Kein Eintrag passt zum Filter." />} />
              {data.length >= limit && <div className="tbl-more"><Button onClick={() => setLimit((l) => l + 300)}>Ältere laden</Button></div>}
            </>
          )}
        </Load>
      </Panel>
      <Modal
        open={exporting}
        onClose={() => setExporting(false)}
        title="Audit-Log exportieren"
        footer={
          <>
            <Button onClick={() => setExporting(false)}>Abbrechen</Button>
            {/* Ein gewöhnlicher Link: der Browser lädt die Datei mit der Sitzung, ohne dass sie durch den Speicher der Seite muss. */}
            <a className="btn btn-primary" href={api.url('/audit/export', { format, outcome, since })} download onClick={() => setExporting(false)}>
              <Download className="i" />
              Herunterladen
            </a>
          </>
        }
      >
        <p>Exportiert werden die Einträge, die zu Zeitraum und Ergebnis oben passen: {range === 'all' ? 'alles' : range === '1' ? 'die letzten 24 Stunden' : `die letzten ${range} Tage`}{outcome ? (outcome === 'failure' ? ', nur fehlgeschlagene' : ', nur abgelehnte') : ''}. Die Textsuche zählt dabei nicht.</p>
        <fieldset className="form" style={{ border: 0, padding: 0, margin: 0 }}>
          <legend className="label mb-1">Format</legend>
          <label className="check" style={{ alignItems: 'flex-start' }}>
            <input type="radio" name="audit-format" checked={format === 'csv'} onChange={() => setFormat('csv')} style={{ marginTop: '0.2rem' }} />
            <span><strong>CSV</strong><br /><span className="subtle">Für Tabellenprogramme und Berichte.</span></span>
          </label>
          <label className="check" style={{ alignItems: 'flex-start' }}>
            <input type="radio" name="audit-format" checked={format === 'jsonl'} onChange={() => setFormat('jsonl')} style={{ marginTop: '0.2rem' }} />
            <span><strong>JSONL</strong><br /><span className="subtle">Eine JSON-Zeile je Eintrag. Das ist das exakte Format für die Prüfung der Hash-Kette: nur damit lässt sie sich außerhalb von OpsPulse nachrechnen.</span></span>
          </label>
        </fieldset>
        <p className="subtle">Der Export selbst wird im Audit-Log festgehalten.</p>
      </Modal>
      <Drawer open={sel != null} onClose={() => setSel(null)} title={sel ? 'Eintrag ' + int(sel.id) : ''} wide>
        {sel && (
          <>
            <p><strong>{sel.actor_name}</strong>: <Mono>{sel.action}</Mono>{sel.target_type ? <> an {target(sel)}</> : null}. <Outcome e={sel} /></p>
            <KV
              items={[
                ['Zeit', <Mono key="t">{full(sel.occurred_at)}</Mono>],
                ['Wer', <Actor key="a" e={sel} />],
                ['Art', sel.actor_kind === 'user' ? 'Person' : sel.actor_kind === 'api_token' ? 'API-Token' : 'System'],
                ['Von', sel.source_ip ? <Mono>{sel.source_ip}</Mono> : '–'],
                ['Aktion', <Mono key="ac">{sel.action}</Mono>],
                ['Ziel', target(sel)],
              ]}
            />
            {diffLines.length > 0 ? <DiffView lines={diffLines} label="Änderung dieses Eintrags" title="Vorher und nachher" /> : <p className="muted">Dieser Eintrag hat keinen Vorher-Nachher-Stand.</p>}
            {meta && meta !== '{}' && (
              <div className="field"><span className="label">Zusatzangaben</span><pre className="rules-pre mono">{meta}</pre></div>
            )}
            <KV items={[['Hash', <span key="h" className="hash">{groupHash(sel.entry_hash)}</span>], ['Vorgänger', <span key="p" className="hash">{groupHash(sel.prev_hash)}</span>]]} />
          </>
        )}
      </Drawer>
    </>
  );
}
