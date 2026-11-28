import { useQuery } from '@tanstack/react-query';
import { ArrowLeft, Pencil, Plus, RefreshCw, Trash2 } from 'lucide-react';
import { useMemo, useState } from 'react';
import { useNavigate, useParams } from 'react-router-dom';
import { Confirm } from '@/components/confirm';
import { DiffView, diffTexts, parseUnified } from '@/components/diff';
import { Empty, KV, Load, Mono, Notice, PageHeader, Panel, Rel } from '@/components/parts';
import { PulseBand, Status, Tag } from '@/components/status';
import { DataTable, Two, type Column } from '@/components/table';
import { Button, Check, Drawer, LinkButton, TextField } from '@/components/ui';
import { useAct, useRun } from '@/lib/act';
import { api, errorText } from '@/lib/api';
import { bytes, dateTime, duration, mode, shortHash } from '@/lib/format';
import { usePermissions } from '@/lib/session';
import * as st from '@/lib/status';
import type { DriftRevision, DriftRevisionDetail, DriftWatch } from '@/lib/types';

const CONTENT: Record<string, string> = { binary: 'Binärdatei, nur der Hash wird verglichen.', too_large: 'Die Datei ist zu groß, ihr Inhalt wird nicht gespeichert.', not_stored: 'Der Inhalt wird für diese Datei nicht gespeichert.', missing: 'Die Datei fehlt.' };

interface FormState { id?: number; path: string; label: string; interval: string; store_content: boolean; enabled: boolean }
const EMPTY: FormState = { path: '', label: '', interval: '5', store_content: true, enabled: true };

export function DriftPage() {
  const { id } = useParams();
  const sel = id ? Number(id) : null;
  const nav = useNavigate();
  const { gate } = usePermissions();
  const admin = gate({ role: 'admin' });
  const op = gate({ role: 'operator' });
  const act = useAct();
  const run = useRun();
  const q = useQuery({ queryKey: ['drift'], queryFn: () => api.get<DriftWatch[]>('/drift'), refetchInterval: 30_000 });
  const revs = useQuery({ queryKey: ['drift-revisions', sel], queryFn: () => api.get<DriftRevision[]>(`/drift/${sel}/revisions`), enabled: sel != null, refetchInterval: 30_000 });
  const [form, setForm] = useState<FormState | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [del, setDel] = useState<DriftWatch | null>(null);
  const [accept, setAccept] = useState(false);
  const [pick, setPick] = useState<number | null>(null);

  const all = q.data ?? [];
  const rows = [...all].sort((a, b) => st.rank[st.drift(a.last_status, a.enabled).kind] - st.rank[st.drift(b.last_status, b.enabled).kind] || a.path.localeCompare(b.path));
  const cur = all.find((w) => w.id === sel) ?? null;
  const list = useMemo(() => revs.data ?? [], [revs.data]);
  const baseline = list.find((r) => r.is_baseline) ?? null;
  const latest = list[0] ?? null;
  const shownId = pick ?? latest?.id ?? null;
  const shown = list.find((r) => r.id === shownId) ?? null;

  const revDetail = useQuery({ queryKey: ['drift-rev', sel, shownId], queryFn: () => api.get<DriftRevisionDetail>(`/drift/${sel}/revisions/${shownId}`), enabled: sel != null && shownId != null, staleTime: 300_000 });
  const baseDetail = useQuery({ queryKey: ['drift-rev', sel, baseline?.id], queryFn: () => api.get<DriftRevisionDetail>(`/drift/${sel}/revisions/${baseline!.id}`), enabled: sel != null && baseline != null && cur?.last_status === 'drifted', staleTime: 300_000 });

  // Bei Abweichung: Baseline gegen den gewählten Stand. Sonst: Unterschied zur Vorgängerin.
  const againstBaseline = cur?.last_status === 'drifted' && baseline != null && shown != null && shown.id !== baseline.id && baseDetail.data?.content != null && revDetail.data?.content != null;
  const lines = useMemo(() => {
    if (!revDetail.data) return [];
    if (againstBaseline) return diffTexts(baseDetail.data!.content!, revDetail.data.content!);
    return revDetail.data.diff_from_previous ? parseUnified(revDetail.data.diff_from_previous) : [];
  }, [revDetail.data, baseDetail.data, againstBaseline]);

  const save = async () => {
    if (!form) return;
    setBusy(true);
    setErr(null);
    const body = { path: form.path.trim(), label: form.label.trim(), check_interval_seconds: Math.round(Number(form.interval) * 60), store_content: form.store_content, enabled: form.enabled };
    try {
      const res = await api[form.id ? 'put' : 'post']<{ id?: number }>(form.id ? `/drift/${form.id}` : '/drift', body);
      await run(async () => undefined, form.id ? 'Überwachung gespeichert.' : 'Datei wird überwacht. Der erste Stand wird die Baseline.', ['drift', 'overview']);
      setForm(null);
      if (!form.id && res?.id) nav('/drift/' + res.id);
    } catch (e) {
      setErr(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  const cols: Column<DriftWatch>[] = [
    { id: 'state', header: 'Zustand', cell: (w) => <Status st={st.drift(w.last_status, w.enabled)} />, sort: (w) => st.rank[st.drift(w.last_status, w.enabled).kind] },
    { id: 'path', header: 'Datei', cell: (w) => <Two mono top={w.path} bottom={w.label} />, sort: (w) => w.path },
    { id: 'changed', header: 'Zuletzt geändert', hide: 'md', cell: (w) => <Rel at={w.last_changed_at} />, sort: (w) => w.last_changed_at },
    { id: 'checked', header: 'Geprüft', hide: 'lg', cell: (w) => <Rel at={w.last_checked_at} /> },
  ];
  const meta = (r: DriftRevision | null): [string, React.ReactNode][] =>
    r ? [['Hash', <span key="h" className="hash">{shortHash(r.sha256, 16)}</span>], ['Größe', bytes(r.size_bytes)], ['Rechte', <Mono key="m">{mode(r.mode)}</Mono>], ['Besitzer', <Mono key="o">{r.uid ?? '–'}:{r.gid ?? '–'}</Mono>], ...(r.selinux_context ? [['SELinux', <Mono key="s">{r.selinux_context}</Mono>] as [string, React.ReactNode]] : [])] : [];
  const metaChanged = baseline && latest && (baseline.mode !== latest.mode || baseline.uid !== latest.uid || baseline.gid !== latest.gid || baseline.selinux_context !== latest.selinux_context);

  return (
    <>
      <PageHeader title="Config-Drift" sub="OpsPulse merkt sich den Hash wichtiger Dateien und meldet, wenn sich eine ändert. Es schreibt diese Dateien nie zurück." actions={<Button variant="primary" icon={Plus} gate={admin} onClick={() => { setErr(null); setForm(EMPTY); }}>Datei überwachen…</Button>} />
      <div className="split wide-detail" data-detail={cur != null}>
        <Panel flush className="split-list">
          <Load q={q} what="Die überwachten Dateien konnten nicht geladen werden.">
            {() => (
              <DataTable label="Überwachte Dateien" columns={cols} rows={rows} rowKey={(w) => w.id} selected={sel} onSelect={(w) => { setPick(null); nav('/drift/' + w.id); }}
                empty={<Empty title="Noch keine Datei überwacht." action={<Button variant="primary" icon={Plus} gate={admin} onClick={() => setForm(EMPTY)}>Datei überwachen…</Button>}>Trage Dateien ein, deren Änderung dir nicht entgehen darf, zum Beispiel <Mono>/etc/ssh/sshd_config</Mono>.</Empty>} />
            )}
          </Load>
        </Panel>
        {cur && (
          <Panel className="detail" flush title={<span className="mono trunc" title={cur.path}>{cur.path}</span>} aside={<Button variant="ghost" iconOnly icon={Pencil} label="Bearbeiten…" gate={admin} onClick={() => { setErr(null); setForm({ id: cur.id, path: cur.path, label: cur.label, interval: String(cur.check_interval_seconds / 60), store_content: cur.store_content, enabled: cur.enabled }); }} />}>
            <div className="panel-body stack">
              <LinkButton to="/drift" icon={ArrowLeft} variant="ghost" className="back-narrow" style={{ justifySelf: 'start' }}>Alle Dateien</LinkButton>
              <p><Status st={st.drift(cur.last_status, cur.enabled)} />{cur.label && <span className="muted">. {cur.label}</span>}</p>
              {cur.last_status === 'drifted' && (
                <Notice kind="warn" className="!mb-0" title={`Diese Datei weicht seit ${dateTime(cur.last_changed_at)} von der Baseline ab.`} action={<Button gate={op} onClick={() => setAccept(true)}>Baseline bestätigen…</Button>}>
                  Sieh dir den Unterschied an. Ist die Änderung gewollt, bestätige den neuen Stand.
                </Notice>
              )}
              {cur.last_status === 'not_allowed' && <Notice kind="lock" className="!mb-0" title="Der Agent darf diese Datei nicht lesen.">Der Pfad fehlt in <code>drift_paths</code> der Agent-Konfiguration.</Notice>}
              {cur.last_status === 'missing' && <Notice kind="crit" className="!mb-0" title="Die Datei fehlt.">Sie war beim letzten Prüfen nicht mehr vorhanden.</Notice>}
              {cur.last_error && cur.last_status === 'error' && <Notice kind="crit" className="!mb-0" title="Die Prüfung ist fehlgeschlagen.">{cur.last_error}</Notice>}
              <KV
                items={[
                  ['Baseline', cur.baseline_set_at ? <>{dateTime(cur.baseline_set_at)}, <span className="hash">{shortHash(cur.baseline_sha256, 16)}</span></> : 'noch keine'],
                  ['Stand jetzt', cur.last_sha256 ? <span className="hash">{shortHash(cur.last_sha256, 16)}</span> : '–'],
                  ['Prüfabstand', duration(cur.check_interval_seconds, true)],
                  ['Inhalt', cur.store_content ? 'wird gespeichert, Diff möglich' : 'wird nicht gespeichert, nur der Hash'],
                  ['Geprüft', <Rel key="c" at={cur.last_checked_at} />],
                ]}
              />
              {metaChanged && (
                <div className="tbl-wrap">
                  <table className="tbl">
                    <thead><tr><th>Metadaten</th><th>Baseline</th><th>Jetzt</th></tr></thead>
                    <tbody>
                      <tr><td>Rechte</td><td className="mono">{mode(baseline.mode)}</td><td className="mono">{mode(latest.mode)}</td></tr>
                      <tr><td>Besitzer</td><td className="mono">{baseline.uid}:{baseline.gid}</td><td className="mono">{latest.uid}:{latest.gid}</td></tr>
                      {(baseline.selinux_context || latest.selinux_context) && <tr><td>SELinux</td><td className="mono wrap">{baseline.selinux_context ?? '–'}</td><td className="mono wrap">{latest.selinux_context ?? '–'}</td></tr>}
                    </tbody>
                  </table>
                </div>
              )}
              {shown && (
                revDetail.data && shown.content_state !== 'stored' ? (
                  <Notice className="!mb-0">{CONTENT[shown.content_state] ?? shown.content_state}</Notice>
                ) : (
                  <DiffView
                    lines={lines}
                    label={'Unterschied in ' + cur.path}
                    title={againstBaseline ? <><strong>Baseline</strong> gegen den Stand von <strong>{dateTime(shown.observed_at)}</strong></> : <>Stand von <strong>{dateTime(shown.observed_at)}</strong> gegen den davor</>}
                    empty={shown.id === list[list.length - 1]?.id ? 'Das ist der erste beobachtete Stand. Es gibt noch nichts zu vergleichen.' : 'Kein Unterschied im Inhalt.'}
                  />
                )
              )}
              <div>
                <div className="flex items-end gap-3 mb-2">
                  <h3 className="label" style={{ flex: 1 }}>Revisionen</h3>
                  {list.length > 1 && <PulseBand label={`${list.length} beobachtete Stände`} items={[...list].reverse().slice(-30).map((r) => ({ kind: r.content_state === 'missing' ? 'crit' : r.is_baseline ? 'ok' : 'warn', title: dateTime(r.observed_at) }))} />}
                </div>
                <Load q={revs} what="Die Revisionen konnten nicht geladen werden." rows={3} cols={2}>
                  {() =>
                    list.length === 0 ? <p className="muted">Noch kein Stand beobachtet.</p> : (
                      <div className="versions" role="listbox" aria-label="Revisionen">
                        {list.slice(0, 20).map((r) => (
                          <button type="button" key={r.id} className="version" role="option" aria-selected={r.id === shownId} onClick={() => setPick(r.id)}>
                            <Status st={{ kind: r.content_state === 'missing' ? 'crit' : r.is_baseline ? 'ok' : 'unknown', label: '' }}>{''}</Status>
                            <span className="when">{dateTime(r.observed_at, true)}</span>
                            {r.is_baseline ? <Tag kind="ok">Baseline</Tag> : <span />}
                            <span className="meta mono">{shortHash(r.sha256, 16)}, {bytes(r.size_bytes)}, {mode(r.mode)}</span>
                          </button>
                        ))}
                      </div>
                    )
                  }
                </Load>
                {shown && <details className="mt-2"><summary className="cursor-pointer muted">Metadaten des gewählten Stands</summary><div className="mt-2"><KV items={meta(shown)} /></div></details>}
              </div>
              <div className="actions">
                <Button icon={RefreshCw} gate={op} onClick={() => void act(() => api.post(`/drift/${cur.id}/check`), 'Geprüft.', ['drift', 'drift-revisions', 'overview'])}>Jetzt prüfen</Button>
                <Button variant="ghost" icon={Trash2} gate={admin} onClick={() => setDel(cur)}>Löschen…</Button>
              </div>
            </div>
          </Panel>
        )}
      </div>

      <Drawer open={form != null} onClose={() => setForm(null)} title={form?.id ? 'Überwachung bearbeiten' : 'Datei überwachen'} footer={<><Button onClick={() => setForm(null)}>Abbrechen</Button><Button variant="primary" busy={busy} disabled={!form?.path.startsWith('/')} onClick={() => void save()}>Speichern</Button></>}>
        {form && (
          <div className="form">
            {err && <Notice kind="crit" className="!mb-0">{err}</Notice>}
            <TextField mono label="Pfad" value={form.path} placeholder="/etc/ssh/sshd_config" autoCapitalize="none" onChange={(e) => setForm({ ...form, path: e.target.value })} hint="Absoluter Pfad. Er muss in drift_paths der Agent-Konfiguration freigegeben sein." error={form.path && !form.path.startsWith('/') ? 'Der Pfad muss mit / beginnen.' : undefined} />
            <TextField label="Bezeichnung" value={form.label} placeholder="SSH-Server" onChange={(e) => setForm({ ...form, label: e.target.value })} />
            <TextField mono label="Prüfabstand in Minuten" type="number" min={0.5} step="any" value={form.interval} onChange={(e) => setForm({ ...form, interval: e.target.value })} />
            <Check label="Inhalt speichern, damit ein Diff möglich ist" checked={form.store_content} onChange={(v) => setForm({ ...form, store_content: v })} />
            <p className="hint subtle">Schalte das für Dateien mit Geheimnissen aus. Dann vergleicht OpsPulse nur Hash und Metadaten.</p>
            <Check label="Überwachung aktiv" checked={form.enabled} onChange={(v) => setForm({ ...form, enabled: v })} />
          </div>
        )}
      </Drawer>
      <Confirm open={accept} onClose={() => setAccept(false)} title="Baseline bestätigen?" action="Bestätigen" wide
        onConfirm={() => run(() => api.post(`/drift/${cur!.id}/baseline`), 'Baseline bestätigt. Der Alert wird erledigt.', ['drift', 'drift-revisions', 'overview', 'alerts'])}
        extra={lines.length > 0 ? <DiffView lines={lines} label="Unterschied zur Baseline" title="Das wird die neue Baseline" /> : undefined}>
        <p>Der aktuelle Stand von <Mono>{cur?.path}</Mono> wird die neue Baseline. Ein offener Alert zu dieser Datei wird erledigt.</p>
      </Confirm>
      <Confirm open={del != null} onClose={() => setDel(null)} title={<>Überwachung von <Mono>{del?.path}</Mono> löschen?</>} action="Endgültig löschen" danger typeName={del?.path}
        onConfirm={async () => { await run(() => api.del(`/drift/${del!.id}`), 'Überwachung gelöscht.', ['drift', 'overview']); nav('/drift'); }}>
        <p>Die Datei selbst bleibt unberührt. Gelöscht werden Baseline und alle gespeicherten Revisionen.</p>
      </Confirm>
    </>
  );
}
