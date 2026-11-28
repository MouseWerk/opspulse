import { useQuery } from '@tanstack/react-query';
import { ArrowLeft, Pause, Pencil, Play, Plus, Trash2 } from 'lucide-react';
import { useState } from 'react';
import { useNavigate, useParams, useSearchParams } from 'react-router-dom';
import { Confirm } from '@/components/confirm';
import { CopyButton, CopyLine, Empty, KV, Load, Notice, PageHeader, Panel, Rel } from '@/components/parts';
import { PulseBand, PulseLegend, Status, StatusGlyph, Tag, type PulseItem } from '@/components/status';
import { DataTable, type Column } from '@/components/table';
import { Button, Chip, Drawer, LinkButton, SelectField, Tabs, TextArea, TextField } from '@/components/ui';
import { useAct, useRun } from '@/lib/act';
import { api, errorText } from '@/lib/api';
import { dateTime, duration, durationMs, interval, relative, sinceText } from '@/lib/format';
import { usePermissions } from '@/lib/session';
import * as st from '@/lib/status';
import type { Heartbeat, HeartbeatPing, HeartbeatStatus } from '@/lib/types';

function schedule(h: Heartbeat) {
  return `${interval(h.interval_seconds)}, Karenz ${duration(h.grace_seconds, true)}`;
}

function dueText(h: Heartbeat): string {
  if (h.status === 'paused') return 'pausiert';
  if (h.status === 'new') return 'wartet auf erste Meldung';
  if (!h.next_due_at) return '–';
  const overdue = new Date(h.next_due_at).getTime() < Date.now();
  return overdue ? 'überfällig ' + sinceText(h.next_due_at) : relative(h.next_due_at);
}

function pingKind(p: HeartbeatPing): st.St {
  if (p.kind === 'success') return { kind: 'ok', label: 'Erfolg' };
  if (p.kind === 'fail') return { kind: 'crit', label: p.exit_code != null ? 'Fehler, Exit-Code ' + p.exit_code : 'Fehler' };
  if (p.kind === 'start') return { kind: 'new', label: 'Start' };
  return { kind: 'info', label: 'Protokoll' };
}

function usePings(id: number | null) {
  return useQuery({ queryKey: ['heartbeat-pings', id], queryFn: () => api.get<HeartbeatPing[]>(`/heartbeats/${id}/pings`, { limit: 100 }), enabled: id != null, refetchInterval: 30_000 });
}

function runsBand(pings: HeartbeatPing[]): PulseItem[] {
  return pings
    .filter((p) => p.kind === 'success' || p.kind === 'fail')
    .slice(0, 30)
    .reverse()
    .map((p) => ({ kind: p.kind === 'success' ? 'ok' : 'crit', title: `${dateTime(p.received_at)}: ${pingKind(p).label}` }));
}

interface FormState { id?: number; name: string; description: string; every: string; unit: string; grace: string; maxRuntime: string; tags: string }
const EMPTY: FormState = { name: '', description: '', every: '1', unit: '86400', grace: '30', maxRuntime: '', tags: '' };

function toForm(h: Heartbeat): FormState {
  const unit = h.interval_seconds % 86_400 === 0 ? 86_400 : h.interval_seconds % 3600 === 0 ? 3600 : 60;
  return { id: h.id, name: h.name, description: h.description, every: String(h.interval_seconds / unit), unit: String(unit), grace: String(Math.round(h.grace_seconds / 60)), maxRuntime: h.max_runtime_seconds ? String(Math.round(h.max_runtime_seconds / 60)) : '', tags: h.tags.join(', ') };
}

export function HeartbeatsPage() {
  const { id } = useParams();
  const sel = id ? Number(id) : null;
  const nav = useNavigate();
  const [sp, setSp] = useSearchParams();
  const filter = sp.get('filter') ?? 'all';
  const { gate } = usePermissions();
  const op = gate({ role: 'operator' });
  const act = useAct();
  const run = useRun();
  const q = useQuery({ queryKey: ['heartbeats'], queryFn: () => api.get<Heartbeat[]>('/heartbeats'), refetchInterval: 20_000 });
  const [form, setForm] = useState<FormState | null>(null);
  const [formErr, setFormErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [del, setDel] = useState<Heartbeat | null>(null);

  const all = q.data ?? [];
  const groups: Record<string, HeartbeatStatus[]> = { bad: ['down', 'failed'], late: ['late'], up: ['up'], paused: ['paused'], new: ['new'] };
  const count = (g: string) => all.filter((h) => groups[g]?.includes(h.status)).length;
  const rows = all.filter((h) => filter === 'all' || groups[filter]?.includes(h.status)).sort((a, b) => st.rank[st.heartbeat(a.status).kind] - st.rank[st.heartbeat(b.status).kind] || a.name.localeCompare(b.name));
  const current = all.find((h) => h.id === sel) ?? null;

  const save = async () => {
    if (!form) return;
    setBusy(true);
    setFormErr(null);
    const body = {
      name: form.name.trim(), description: form.description, interval_seconds: Math.round(Number(form.every) * Number(form.unit)), grace_seconds: Math.round(Number(form.grace) * 60),
      max_runtime_seconds: form.maxRuntime ? Math.round(Number(form.maxRuntime) * 60) : null, tags: form.tags.split(',').map((t) => t.trim()).filter(Boolean),
    };
    try {
      const res = await api[form.id ? 'put' : 'post']<{ id?: number }>(form.id ? `/heartbeats/${form.id}` : '/heartbeats', body);
      await run(async () => undefined, form.id ? 'Heartbeat gespeichert.' : 'Heartbeat angelegt. Trage die Ping-Adresse in deinen Job ein.', ['heartbeats', 'overview']);
      setForm(null);
      if (!form.id && res?.id) nav('/heartbeats/' + res.id);
    } catch (e) {
      setFormErr(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  const cols: Column<Heartbeat>[] = [
    { id: 'state', header: 'Zustand', cell: (h) => <Status st={st.heartbeat(h.status)} />, sort: (h) => st.rank[st.heartbeat(h.status).kind] },
    {
      id: 'name', header: 'Name', sort: (h) => h.name,
      cell: (h) => (
        <div className="two">
          <span className="name">{h.name}</span>
          <small className="c-hide-sm">{schedule(h)}</small>
          <small className="mob-only">{dueText(h)}</small>
        </div>
      ),
    },
    { id: 'last', header: 'Letzte Meldung', hide: 'xl', cell: (h) => <Rel at={h.last_ping_at} />, sort: (h) => h.last_ping_at },
    { id: 'due', header: 'Fällig', hide: 'sm', cell: (h) => <span className={h.status === 'down' ? 'st nowrap' : 'nowrap'}>{dueText(h)}</span>, sort: (h) => h.next_due_at },
    { id: 'tags', header: 'Schlagworte', hide: 'lg', cell: (h) => h.tags.map((t) => <Tag key={t}>{t}</Tag>) },
  ];
  const interval2 = form ? Math.round(Number(form.every) * Number(form.unit)) : 0;
  const valid = form != null && form.name.trim().length > 0 && interval2 >= 60 && Number(form.grace) >= 0;

  return (
    <>
      <PageHeader
        title="Heartbeats"
        sub="Jeder Cronjob meldet sich nach dem Lauf per HTTP. Bleibt die Meldung aus, schlägt OpsPulse Alarm."
        actions={<Button variant="primary" icon={Plus} gate={op} onClick={() => { setFormErr(null); setForm(EMPTY); }}>Heartbeat anlegen…</Button>}
      />
      <div className="toolbar">
        <div className="chips" role="group" aria-label="Nach Zustand filtern">
          <Chip pressed={filter === 'all'} onClick={() => setSp({}, { replace: true })} count={all.length}>Alle</Chip>
          <Chip pressed={filter === 'bad'} onClick={() => setSp({ filter: 'bad' }, { replace: true })} count={count('bad')}><StatusGlyph kind="crit" />Gestört</Chip>
          <Chip pressed={filter === 'late'} onClick={() => setSp({ filter: 'late' }, { replace: true })} count={count('late')}><StatusGlyph kind="warn" />Verspätet</Chip>
          <Chip pressed={filter === 'up'} onClick={() => setSp({ filter: 'up' }, { replace: true })} count={count('up')}><StatusGlyph kind="ok" />Pünktlich</Chip>
          <Chip pressed={filter === 'paused'} onClick={() => setSp({ filter: 'paused' }, { replace: true })} count={count('paused')}><StatusGlyph kind="paused" />Pausiert</Chip>
        </div>
      </div>
      <div className="split" data-detail={current != null}>
        <Panel flush className="split-list">
          <Load q={q} what="Die Heartbeats konnten nicht geladen werden.">
            {() => (
              <DataTable
                label="Heartbeats"
                columns={cols}
                rows={rows}
                rowKey={(h) => h.id}
                selected={sel}
                onSelect={(h) => nav('/heartbeats/' + h.id + (sp.toString() ? '?' + sp.toString() : ''))}
                empty={all.length === 0 ? <Empty title="Noch kein Heartbeat." action={<Button variant="primary" icon={Plus} gate={op} onClick={() => setForm(EMPTY)}>Heartbeat anlegen…</Button>}>Lege einen an und trage die Ping-Adresse in deinen Cronjob oder dein Backup-Skript ein.</Empty> : <Empty title="Kein Heartbeat in diesem Zustand." />}
              />
            )}
          </Load>
        </Panel>
        {current ? (
          <Detail h={current} onEdit={() => { setFormErr(null); setForm(toForm(current)); }} onDelete={() => setDel(current)} act={act} />
        ) : (
          all.length > 0 && <Panel className="detail c-hide-lg"><p className="muted">Wähle einen Heartbeat, um Ping-Adresse und Meldungen zu sehen.</p></Panel>
        )}
      </div>

      <Drawer
        open={form != null}
        onClose={() => setForm(null)}
        title={form?.id ? 'Heartbeat bearbeiten' : 'Heartbeat anlegen'}
        footer={<><Button onClick={() => setForm(null)}>Abbrechen</Button><Button variant="primary" busy={busy} disabled={!valid} onClick={() => void save()}>Speichern</Button></>}
      >
        {form && (
          <div className="form">
            {formErr && <Notice kind="crit" className="!mb-0">{formErr}</Notice>}
            <TextField label="Name" value={form.name} onChange={(e) => setForm({ ...form, name: e.target.value })} placeholder="Backup der Datenbank" />
            <TextArea label="Beschreibung" rows={2} style={{ fontFamily: 'var(--font-sans)' }} value={form.description} onChange={(e) => setForm({ ...form, description: e.target.value })} />
            <div className="form-row">
              <TextField label="Takt: alle" type="number" min={1} value={form.every} onChange={(e) => setForm({ ...form, every: e.target.value })} />
              <SelectField label="Einheit" value={form.unit} onChange={(e) => setForm({ ...form, unit: e.target.value })}>
                <option value="60">Minuten</option>
                <option value="3600">Stunden</option>
                <option value="86400">Tage</option>
              </SelectField>
            </div>
            <div className="form-row">
              <TextField label="Karenz in Minuten" type="number" min={0} value={form.grace} onChange={(e) => setForm({ ...form, grace: e.target.value })} />
              <TextField label="Höchstdauer in Minuten" type="number" min={1} value={form.maxRuntime} placeholder="keine" onChange={(e) => setForm({ ...form, maxRuntime: e.target.value })} />
            </div>
            <p className="hint subtle">
              {interval2 >= 60
                ? `Meldet sich der Job bis ${duration(Number(form.grace) * 60, true)} nach dem erwarteten Zeitpunkt nicht, gilt er als ausgeblieben.${form.maxRuntime ? ` Läuft er länger als ${duration(Number(form.maxRuntime) * 60, true)}, gilt er als hängend.` : ''}`
                : 'Der Takt muss mindestens eine Minute sein.'}
            </p>
            <TextField label="Schlagworte" value={form.tags} onChange={(e) => setForm({ ...form, tags: e.target.value })} hint="Mit Komma getrennt, zum Beispiel: backup, nachts" />
          </div>
        )}
      </Drawer>
      <Confirm
        open={del != null}
        onClose={() => setDel(null)}
        title={`Heartbeat „${del?.name}“ löschen?`}
        action="Endgültig löschen"
        danger
        typeName={del?.name}
        onConfirm={async () => {
          await run(() => api.del(`/heartbeats/${del!.id}`), 'Heartbeat gelöscht.', ['heartbeats', 'overview']);
          nav('/heartbeats');
        }}
      >
        <p>Die Ping-Adresse wird ungültig, Jobs melden danach ins Leere. Der Verlauf der Meldungen wird gelöscht. Das lässt sich nicht rückgängig machen.</p>
      </Confirm>
    </>
  );
}

function Detail({ h, onEdit, onDelete, act }: { h: Heartbeat; onEdit: () => void; onDelete: () => void; act: ReturnType<typeof useAct> }) {
  const { gate } = usePermissions();
  const op = gate({ role: 'operator' });
  const pings = usePings(h.id);
  const [ex, setEx] = useState('curl');
  const [openPing, setOpenPing] = useState<number | null>(null);
  const s = st.heartbeat(h.status);
  const list = pings.data ?? [];
  const band = runsBand(list);
  const examples: Record<string, string> = h.examples;

  return (
    <Panel
      className="detail"
      flush
      title={<span className="trunc" title={h.name}>{h.name}</span>}
      aside={<Button variant="ghost" iconOnly icon={Pencil} label="Bearbeiten…" gate={op} onClick={onEdit} />}
    >
      <div className="panel-body stack">
        <LinkButton to="/heartbeats" icon={ArrowLeft} variant="ghost" className="back-narrow" style={{ justifySelf: 'start' }}>Alle Heartbeats</LinkButton>
        <p><Status st={s} />{h.description ? <span className="muted">. {h.description}</span> : null}</p>
        {h.status === 'down' && (
          <Notice kind="crit" className="!mb-0" title={`Überfällig ${sinceText(h.next_due_at)}.`}>
            Erwartet {dateTime(h.next_due_at)}, die Karenz von {duration(h.grace_seconds, true)} ist abgelaufen.
            {h.last_start_at && (!h.last_success_at || h.last_start_at > h.last_success_at) ? ` Der Job hat ${dateTime(h.last_start_at)} den Start gemeldet, aber kein Ende.` : ''}
          </Notice>
        )}
        {h.status === 'failed' && <Notice kind="crit" className="!mb-0" title="Der letzte Lauf ist fehlgeschlagen.">{h.last_exit_code != null ? `Exit-Code ${h.last_exit_code}. ` : ''}Letzte Meldung {dateTime(h.last_ping_at)}.</Notice>}
        {h.status === 'late' && <Notice kind="warn" className="!mb-0" title="Die Meldung ist überfällig.">Erwartet {dateTime(h.next_due_at)}. Noch innerhalb der Karenz von {duration(h.grace_seconds, true)}.</Notice>}
        {h.status === 'new' && <Notice className="!mb-0">Dieser Heartbeat wartet auf seine erste Meldung. Trage die Ping-Adresse in deinen Job ein.</Notice>}
        <div className="field">
          <span className="label">Ping-Adresse</span>
          <CopyLine text={h.ping_url} label="Adresse kopieren" />
          <span className="hint">Hänge <code>/start</code> an, wenn der Job beginnt, und <code>/fail</code> oder den Exit-Code, wenn er scheitert.</span>
        </div>
        <details>
          <summary className="cursor-pointer muted">Beispiele für Cron, systemd und curl</summary>
          <div className="mt-2">
            <Tabs label="Beispiele" value={ex} onChange={setEx} tabs={[{ id: 'curl', label: 'curl' }, { id: 'cron', label: 'Cron' }, { id: 'systemd', label: 'systemd' }, { id: 'exit_code', label: 'Exit-Code' }]} />
            <div className="flex gap-2 items-start">
              <pre className="rules-pre mono grow" style={{ flex: 1 }}>{examples[ex]}</pre>
              <CopyButton text={examples[ex] ?? ''} label="Beispiel kopieren" />
            </div>
          </div>
        </details>
        <KV
          items={[
            ['Takt', schedule(h)],
            ['Höchstdauer', h.max_runtime_seconds ? duration(h.max_runtime_seconds, true) + ', danach gilt der Lauf als hängend' : 'keine'],
            ['Letzter Erfolg', h.last_success_at ? dateTime(h.last_success_at) : 'noch keiner'],
            ['Nächste Meldung', h.status === 'paused' ? 'pausiert' : h.next_due_at ? dateTime(h.next_due_at) : '–'],
            ['Schlagworte', h.tags.length ? h.tags.map((t) => <Tag key={t}>{t} </Tag>) : <span className="subtle">keine</span>],
          ]}
        />
        <div>
          <div className="flex items-end gap-3 mb-2 flex-wrap">
            <h3 className="label grow" style={{ flex: 1 }}>Meldungen</h3>
            {band.length > 0 && <PulseBand items={band} label={`Die letzten ${band.length} Läufe: ${band.filter((b) => b.kind === 'crit').length} fehlgeschlagen`} />}
          </div>
          {band.length > 0 && <PulseLegend items={[['ok', 'Erfolg'], ['crit', 'Fehler']]} />}
          <Load q={pings} what="Die Meldungen konnten nicht geladen werden." rows={3} cols={2}>
            {() =>
              list.length === 0 ? (
                <p className="muted mt-2">Noch keine Meldung eingegangen.</p>
              ) : (
                <div className="tbl-wrap mt-2">
                  <table className="tbl">
                    <thead><tr><th>Zeit</th><th>Art</th><th className="num c-hide-sm">Dauer</th></tr></thead>
                    <tbody>
                      {list.slice(0, 30).map((p) => (
                        <tr key={p.id} data-href="" tabIndex={0} onClick={() => setOpenPing(openPing === p.id ? null : p.id)} onKeyDown={(e) => e.key === 'Enter' && setOpenPing(openPing === p.id ? null : p.id)}>
                          <td className="mono nowrap">{dateTime(p.received_at)}</td>
                          <td>
                            <Status st={pingKind(p)} />
                            {openPing === p.id && (
                              <div className="subtle mt-1" style={{ fontSize: 'var(--text-xs)' }}>
                                <div>Von <span className="mono">{p.source_ip ?? 'unbekannt'}</span>{p.user_agent ? ', ' + p.user_agent : ''}</div>
                                {p.payload && <pre className="rules-pre mono mt-1">{p.payload}{p.payload_truncated ? '\n(gekürzt)' : ''}</pre>}
                              </div>
                            )}
                          </td>
                          <td className="num c-hide-sm">{p.duration_ms != null ? durationMs(p.duration_ms) : <span className="subtle">–</span>}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              )
            }
          </Load>
        </div>
        <div className="actions">
          {h.status === 'paused' ? (
            <Button icon={Play} gate={op} onClick={() => void act(() => api.post(`/heartbeats/${h.id}/resume`), 'Heartbeat läuft wieder.', ['heartbeats', 'overview'])}>Fortsetzen</Button>
          ) : (
            <Button icon={Pause} gate={op} onClick={() => void act(() => api.post(`/heartbeats/${h.id}/pause`), 'Pausiert. Solange er pausiert ist, löst dieser Heartbeat keinen Alert aus.', ['heartbeats', 'overview'])}>Pausieren</Button>
          )}
          <Button variant="ghost" icon={Trash2} gate={op} onClick={onDelete}>Löschen…</Button>
        </div>
      </div>
    </Panel>
  );
}
