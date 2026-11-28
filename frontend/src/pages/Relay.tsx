import { useQuery } from '@tanstack/react-query';
import { Plus, RefreshCw, RotateCw, Send, Trash2 } from 'lucide-react';
import { useState } from 'react';
import { useLocation, useNavigate } from 'react-router-dom';
import { Confirm } from '@/components/confirm';
import { CopyLine, Empty, KV, Load, Mono, Notice, PageHeader, Panel, Rel } from '@/components/parts';
import { Status, StatusGlyph, Tag } from '@/components/status';
import { DataTable, Two, type Column } from '@/components/table';
import { Button, Check, Chip, Drawer, Modal, SelectField, Switch, Tabs, TextField } from '@/components/ui';
import { useAct, useRun } from '@/lib/act';
import { api, errorText } from '@/lib/api';
import { dateTime, durationMs } from '@/lib/format';
import { usePermissions } from '@/lib/session';
import * as st from '@/lib/status';
import type { RelayEvent, RelayEventDetail, RelayRoute, RelaySource, RelaySourceCreated, RelayTarget, TargetKind } from '@/lib/types';

const TABS = [{ id: 'deliveries', label: 'Zustellungen' }, { id: 'sources', label: 'Quellen' }, { id: 'targets', label: 'Ziele' }, { id: 'routes', label: 'Weiterleitungen' }];
const KIND: Record<TargetKind, string> = { teams: 'Microsoft Teams', mattermost: 'Mattermost', matrix: 'Matrix', smtp: 'E-Mail (SMTP)', generic_webhook: 'Webhook' };
const ORIGIN: Record<string, string> = { inbound: 'Eingang', alert: 'Alert', system: 'System' };

export function RelayPage() {
  const loc = useLocation();
  const nav = useNavigate();
  const tab = TABS.find((t) => loc.pathname.endsWith('/' + t.id))?.id ?? 'deliveries';
  return (
    <>
      <PageHeader title="Webhook-Relay" sub="Nimmt Ereignisse von Skripten und Diensten an und stellt sie an Teams, Mattermost, Matrix oder per E-Mail zu, mit Wiederholung bei Fehlern." />
      <Tabs label="Bereiche des Relays" tabs={TABS} value={tab} onChange={(v) => nav('/relay/' + v, { replace: true })} />
      {tab === 'deliveries' && <Deliveries />}
      {tab === 'sources' && <Sources />}
      {tab === 'targets' && <Targets />}
      {tab === 'routes' && <Routes />}
    </>
  );
}

function eventState(e: RelayEvent): st.St {
  if (e.deliveries === 0) return { kind: 'unknown', label: 'kein Ziel' };
  if (e.dead > 0) return { kind: 'crit', label: 'aufgegeben' };
  if (e.failed > 0) return { kind: 'warn', label: 'Wiederholung geplant' };
  if (e.pending > 0) return { kind: 'unknown', label: 'wartet' };
  return { kind: 'ok', label: 'zugestellt' };
}

function Deliveries() {
  const { gate } = usePermissions();
  const act = useAct();
  const [status, setStatus] = useState('');
  const [sel, setSel] = useState<number | null>(null);
  const q = useQuery({ queryKey: ['relay-events', status], queryFn: () => api.get<RelayEvent[]>('/relay/events', { status, limit: 200 }), refetchInterval: 20_000 });
  const d = useQuery({ queryKey: ['relay-event', sel], queryFn: () => api.get<RelayEventDetail>('/relay/events/' + sel), enabled: sel != null, refetchInterval: 15_000 });
  const cols: Column<RelayEvent>[] = [
    { id: 'state', header: 'Zustand', cell: (e) => <Status st={eventState(e)} hideLabelBelow="sm" /> },
    { id: 'type', header: 'Ereignis', cell: (e) => <Two mono top={e.event_type} bottom={(ORIGIN[e.origin] ?? e.origin) + (e.source_name ? ', ' + e.source_name : '')} /> },
    { id: 'when', header: 'Empfangen', cell: (e) => <Rel at={e.received_at} /> },
    { id: 'n', header: 'Zugestellt', num: true, hide: 'sm', cell: (e) => `${e.delivered} von ${e.deliveries}` },
  ];
  return (
    <>
      <div className="toolbar">
        <div className="chips" role="group" aria-label="Nach Zustand filtern">
          <Chip pressed={!status} onClick={() => setStatus('')}>Alle</Chip>
          <Chip pressed={status === 'pending'} onClick={() => setStatus('pending')}><StatusGlyph kind="unknown" />Offen</Chip>
          <Chip pressed={status === 'failed'} onClick={() => setStatus('failed')}><StatusGlyph kind="warn" />Wiederholung geplant</Chip>
          <Chip pressed={status === 'dead'} onClick={() => setStatus('dead')}><StatusGlyph kind="crit" />Aufgegeben</Chip>
          <Chip pressed={status === 'delivered'} onClick={() => setStatus('delivered')}><StatusGlyph kind="ok" />Zugestellt</Chip>
        </div>
      </div>
      <Panel flush>
        <Load q={q} what="Die Ereignisse konnten nicht geladen werden.">
          {(rows) => <DataTable label="Ereignisse" columns={cols} rows={rows} rowKey={(e) => e.id} onSelect={(e) => setSel(e.id)} selected={sel} empty={<Empty title={status ? 'Kein Ereignis in diesem Zustand.' : 'Noch kein Ereignis.'}>Ereignisse kommen von Quellen oder entstehen aus Alerts.</Empty>} />}
        </Load>
      </Panel>
      <Drawer open={sel != null} onClose={() => setSel(null)} title={d.data ? <Mono>{d.data.event_type}</Mono> : 'Ereignis'} wide>
        <Load q={d} what="Das Ereignis konnte nicht geladen werden." rows={4} cols={2}>
          {(e) => (
            <>
              <KV items={[['Empfangen', dateTime(e.received_at, true)], ['Herkunft', ORIGIN[e.origin] ?? e.origin], ['Idempotency-Key', e.idempotency_key ? <Mono>{e.idempotency_key}</Mono> : '–']]} />
              <div className="field"><span className="label">Inhalt</span><pre className="rules-pre mono">{JSON.stringify(e.payload, null, 2)}</pre></div>
              <h3 className="label">Zustellungen</h3>
              {e.deliveries.length === 0 && <p className="muted">Keine Weiterleitung passte auf dieses Ereignis. Es wurde angenommen, aber nirgends zugestellt.</p>}
              {e.deliveries.map((x) => (
                <Panel key={x.id} flush title={x.target_name ?? 'gelöschtes Ziel'} aside={(x.status === 'failed' || x.status === 'dead') && <Button icon={RotateCw} gate={gate({ role: 'operator' })} onClick={() => void act(() => api.post(`/relay/deliveries/${x.id}/retry`), 'Neuer Versuch eingereiht.', ['relay-events', 'relay-event'])}>Erneut versuchen</Button>}>
                  <div className="panel-body stack">
                    <KV items={[['Zustand', <Status key="s" st={st.delivery(x.status)} />], ['Versuche', `${x.attempt_count} von ${x.max_attempts}`], ['Nächster Versuch', x.status === 'delivered' || x.status === 'dead' ? '–' : <Rel at={x.next_attempt_at} />], ['Letzter Status', x.last_http_status ? <Mono>HTTP {x.last_http_status}</Mono> : '–'], ...(x.last_error ? [['Letzter Fehler', x.last_error] as [string, React.ReactNode]] : [])]} />
                    {x.attempts.length > 0 && (
                      <div className="tbl-wrap"><table className="tbl">
                        <thead><tr><th>Zeit</th><th>Ergebnis</th><th className="num">Dauer</th></tr></thead>
                        <tbody>{x.attempts.map((a, i) => (
                          <tr key={i}><td className="mono nowrap">{dateTime(a.attempted_at, true)}</td><td className="wrap"><Status st={{ kind: a.error ? 'crit' : 'ok', label: a.http_status ? 'HTTP ' + a.http_status : a.error ? 'Fehler' : 'gesendet' }} />{a.error && <div className="subtle">{a.error}</div>}{a.response_excerpt && <div className="subtle mono">{a.response_excerpt}</div>}</td><td className="num">{durationMs(a.duration_ms)}</td></tr>
                        ))}</tbody>
                      </table></div>
                    )}
                  </div>
                </Panel>
              ))}
            </>
          )}
        </Load>
      </Drawer>
    </>
  );
}

function Sources() {
  const { gate } = usePermissions();
  const admin = gate({ role: 'admin' });
  const act = useAct();
  const run = useRun();
  const q = useQuery({ queryKey: ['relay-sources'], queryFn: () => api.get<RelaySource[]>('/relay/sources') });
  const [form, setForm] = useState<{ name: string; slug: string } | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [created, setCreated] = useState<{ token: string; url?: string; example?: string; name: string } | null>(null);
  const [del, setDel] = useState<RelaySource | null>(null);
  const [rot, setRot] = useState<RelaySource | null>(null);

  const save = async () => {
    if (!form) return;
    setBusy(true);
    setErr(null);
    try {
      const res = await api.post<RelaySourceCreated>('/relay/sources', { name: form.name.trim(), slug: form.slug.trim() });
      await run(async () => undefined, null, ['relay-sources']);
      setCreated({ ...res, name: form.name });
      setForm(null);
    } catch (e) {
      setErr(errorText(e));
    } finally {
      setBusy(false);
    }
  };
  const cols: Column<RelaySource>[] = [
    { id: 'name', header: 'Quelle', cell: (s) => <Two top={s.name} bottom={<Mono>{s.url ?? s.slug}</Mono>} />, sort: (s) => s.name },
    { id: 'tok', header: 'Token', hide: 'md', cell: (s) => <Mono>{s.token_prefix}…</Mono> },
    { id: 'last', header: 'Zuletzt empfangen', hide: 'sm', cell: (s) => <Rel at={s.last_received_at} /> },
    { id: 'on', header: 'Aktiv', cell: (s) => <Switch label={`Quelle ${s.name} aktiv`} checked={s.enabled} gate={admin} onChange={(v) => void act(() => api.put(`/relay/sources/${s.id}`, { name: s.name, enabled: v }), v ? 'Quelle eingeschaltet.' : 'Quelle ausgeschaltet. Sie nimmt nichts mehr an.', ['relay-sources'])} /> },
    { id: 'act', header: 'Aktionen', srOnly: true, hide: 'sm', cell: (s) => <div className="row-actions"><Button variant="ghost" iconOnly icon={RefreshCw} label="Token neu erzeugen…" gate={admin} onClick={() => setRot(s)} /><Button variant="ghost" iconOnly icon={Trash2} label="Quelle löschen…" gate={admin} onClick={() => setDel(s)} /></div> },
  ];
  return (
    <>
      <div className="toolbar">
        <p className="grow muted">Eine Quelle ist eine Adresse mit eigenem Token, an die ein Skript oder Dienst Ereignisse schickt.</p>
        <Button variant="primary" icon={Plus} gate={admin} onClick={() => { setErr(null); setForm({ name: '', slug: '' }); }}>Quelle anlegen…</Button>
      </div>
      <Panel flush>
        <Load q={q} what="Die Quellen konnten nicht geladen werden.">
          {(rows) => <DataTable label="Quellen" columns={cols} rows={rows} rowKey={(s) => s.id} empty={<Empty title="Noch keine Quelle.">Lege eine an, um Ereignisse von außen anzunehmen.</Empty>} />}
        </Load>
      </Panel>
      <Drawer open={form != null} onClose={() => setForm(null)} title="Quelle anlegen" footer={<><Button onClick={() => setForm(null)}>Abbrechen</Button><Button variant="primary" busy={busy} disabled={!form?.name.trim() || !/^[a-z0-9][a-z0-9-]*$/.test(form?.slug ?? '')} onClick={() => void save()}>Anlegen</Button></>}>
        {form && (
          <div className="form">
            {err && <Notice kind="crit" className="!mb-0">{err}</Notice>}
            <TextField label="Name" value={form.name} placeholder="Backup-Skript" onChange={(e) => setForm({ name: e.target.value, slug: form.slug || '' })} onBlur={() => !form.slug && setForm({ ...form, slug: form.name.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') })} />
            <TextField mono label="Kürzel in der Adresse" value={form.slug} placeholder="backup-skript" autoCapitalize="none" onChange={(e) => setForm({ ...form, slug: e.target.value })} hint="Kleinbuchstaben, Ziffern und Bindestriche." />
          </div>
        )}
      </Drawer>
      <Modal open={created != null} onClose={() => setCreated(null)} title={`Token für „${created?.name}“`} wide footer={<Button variant="primary" onClick={() => setCreated(null)}>Ich habe es kopiert</Button>}>
        <Notice kind="warn" className="!mb-0">Kopiere das Token jetzt. Es wird nicht noch einmal angezeigt.</Notice>
        {created && <CopyLine text={created.token} label="Token kopieren" />}
        {created?.url && <><span className="label">Adresse</span><CopyLine text={created.url} label="Adresse kopieren" /></>}
        {created?.example && <><span className="label">Beispiel</span><CopyLine text={created.example} label="Beispiel kopieren" /></>}
      </Modal>
      <Confirm open={rot != null} onClose={() => setRot(null)} title={`Token von „${rot?.name}“ neu erzeugen?`} action="Neu erzeugen" danger
        onConfirm={async () => { const r = await api.post<{ token: string }>(`/relay/sources/${rot!.id}/rotate`); setCreated({ token: r.token, name: rot!.name }); await run(async () => undefined, null, ['relay-sources']); }}>
        <p>Das alte Token gilt sofort nicht mehr. Wer es benutzt, bekommt Fehler, bis du das neue eingetragen hast.</p>
      </Confirm>
      <Confirm open={del != null} onClose={() => setDel(null)} title={`Quelle „${del?.name}“ löschen?`} action="Endgültig löschen" danger typeName={del?.name} onConfirm={() => run(() => api.del(`/relay/sources/${del!.id}`), 'Quelle gelöscht.', ['relay-sources', 'relay-routes'])}>
        <p>Die Adresse nimmt nichts mehr an. Die Weiterleitungen dieser Quelle werden mit gelöscht.</p>
      </Confirm>
    </>
  );
}

interface TargetForm { id?: number; name: string; kind: TargetKind; enabled: boolean; url: string; homeserver: string; room_id: string; host: string; port: string; tls: string; from: string; to: string; username: string; secret: string; has_secret: boolean }
const T_EMPTY: TargetForm = { name: '', kind: 'mattermost', enabled: true, url: '', homeserver: '', room_id: '', host: '', port: '587', tls: 'starttls', from: '', to: '', username: '', secret: '', has_secret: false };

function targetConfig(f: TargetForm): Record<string, unknown> {
  if (f.kind === 'matrix') return { homeserver: f.homeserver.trim(), room_id: f.room_id.trim() };
  if (f.kind === 'smtp') return { host: f.host.trim(), port: Number(f.port), tls: f.tls, from: f.from.trim(), to: f.to.split(/[\s,;]+/).filter(Boolean), ...(f.username ? { username: f.username } : {}) };
  return { url: f.url.trim() };
}

function summary(t: RelayTarget): string {
  const c = (typeof t.config === 'object' && t.config ? t.config : {}) as Record<string, unknown>;
  if (t.kind === 'matrix') return String(c.room_id ?? '');
  if (t.kind === 'smtp') return `${String(c.host ?? '')}, an ${Array.isArray(c.to) ? c.to.join(', ') : ''}`;
  try {
    return new URL(String(c.url ?? '')).host;
  } catch {
    return '';
  }
}

function Targets() {
  const { gate } = usePermissions();
  const admin = gate({ role: 'admin' });
  const act = useAct();
  const run = useRun();
  const q = useQuery({ queryKey: ['relay-targets'], queryFn: () => api.get<RelayTarget[]>('/relay/targets') });
  const [form, setForm] = useState<TargetForm | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [del, setDel] = useState<RelayTarget | null>(null);
  const [testing, setTesting] = useState<number | null>(null);

  const edit = (t: RelayTarget) => {
    const c = (typeof t.config === 'object' && t.config ? t.config : {}) as Record<string, unknown>;
    setErr(null);
    setForm({ ...T_EMPTY, id: t.id, name: t.name, kind: t.kind, enabled: t.enabled, has_secret: t.has_secret, url: String(c.url ?? ''), homeserver: String(c.homeserver ?? ''), room_id: String(c.room_id ?? ''), host: String(c.host ?? ''), port: String(c.port ?? '587'), tls: String(c.tls ?? 'starttls'), from: String(c.from ?? ''), to: Array.isArray(c.to) ? c.to.join(', ') : '', username: String(c.username ?? '') });
  };
  const save = async () => {
    if (!form) return;
    setBusy(true);
    setErr(null);
    const body: Record<string, unknown> = { name: form.name.trim(), kind: form.kind, config: targetConfig(form), enabled: form.enabled };
    if (form.secret) body.secret = form.secret;
    try {
      await run(() => (form.id ? api.put(`/relay/targets/${form.id}`, body) : api.post('/relay/targets', body)), 'Ziel gespeichert.', ['relay-targets']);
      setForm(null);
    } catch (e) {
      setErr(errorText(e));
    } finally {
      setBusy(false);
    }
  };
  const cols: Column<RelayTarget>[] = [
    { id: 'name', header: 'Ziel', cell: (t) => <Two top={t.name} bottom={summary(t)} />, sort: (t) => t.name },
    { id: 'kind', header: 'Art', cell: (t) => KIND[t.kind] ?? t.kind, hide: 'sm' },
    { id: 'sec', header: 'Geheimnis', hide: 'md', cell: (t) => (t.has_secret ? 'gesetzt' : <span className="subtle">keines</span>) },
    { id: 'on', header: 'Aktiv', cell: (t) => <Switch label={`Ziel ${t.name} aktiv`} checked={t.enabled} gate={admin} onChange={(v) => void act(() => api.put(`/relay/targets/${t.id}`, { name: t.name, kind: t.kind, config: t.config, enabled: v }), v ? 'Ziel eingeschaltet.' : 'Ziel ausgeschaltet.', ['relay-targets'])} /> },
    {
      id: 'act', header: 'Aktionen', srOnly: true, hide: 'sm',
      cell: (t) => (
        <div className="row-actions">
          <Button variant="ghost" iconOnly icon={Send} label="Testnachricht senden" busy={testing === t.id} gate={gate({ role: 'operator' })} onClick={() => { setTesting(t.id); void act(() => api.post(`/relay/targets/${t.id}/test`), `Testnachricht an „${t.name}“ gesendet.`, ['relay-events']).finally(() => setTesting(null)); }} />
          <Button variant="ghost" iconOnly icon={Trash2} label="Ziel löschen…" gate={admin} onClick={() => setDel(t)} />
        </div>
      ),
    },
  ];
  const f = form;
  const valid = f != null && f.name.trim() !== '' && (f.kind === 'matrix' ? f.homeserver && f.room_id && (f.secret || f.has_secret) : f.kind === 'smtp' ? f.host && f.from && f.to : /^https?:\/\//.test(f.url));
  return (
    <>
      <div className="toolbar">
        <p className="grow muted">Ein Ziel ist der Ort, an dem Nachrichten ankommen: ein Kanal, ein Raum oder ein Postfach.</p>
        <Button variant="primary" icon={Plus} gate={admin} onClick={() => { setErr(null); setForm(T_EMPTY); }}>Ziel anlegen…</Button>
      </div>
      <Panel flush>
        <Load q={q} what="Die Ziele konnten nicht geladen werden.">
          {(rows) => <DataTable label="Ziele" columns={cols} rows={rows} rowKey={(t) => t.id} onSelect={admin.ok ? edit : undefined} empty={<Empty title="Noch kein Ziel.">Ohne Ziel kann OpsPulse niemanden benachrichtigen.</Empty>} />}
        </Load>
      </Panel>
      <Drawer open={f != null} onClose={() => setForm(null)} title={f?.id ? 'Ziel bearbeiten' : 'Ziel anlegen'} footer={<><Button onClick={() => setForm(null)}>Abbrechen</Button><Button variant="primary" busy={busy} disabled={!valid} onClick={() => void save()}>Speichern</Button></>}>
        {f && (
          <div className="form">
            {err && <Notice kind="crit" className="!mb-0">{err}</Notice>}
            <TextField label="Name" value={f.name} placeholder="Bereitschaft" onChange={(e) => setForm({ ...f, name: e.target.value })} />
            <SelectField label="Art" value={f.kind} onChange={(e) => setForm({ ...f, kind: e.target.value as TargetKind })}>
              {Object.entries(KIND).map(([k, l]) => <option key={k} value={k}>{l}</option>)}
            </SelectField>
            {(f.kind === 'teams' || f.kind === 'mattermost' || f.kind === 'generic_webhook') && (
              <>
                <TextField mono label="Webhook-Adresse" value={f.url} placeholder="https://…" autoCapitalize="none" onChange={(e) => setForm({ ...f, url: e.target.value })} hint={f.kind === 'teams' ? 'Die Adresse des eingehenden Webhooks aus dem Teams-Kanal.' : f.kind === 'mattermost' ? 'Die Adresse des eingehenden Webhooks aus Mattermost.' : 'OpsPulse sendet das Ereignis als JSON per POST.'} />
                {f.kind === 'generic_webhook' && <TextField mono label="Geheimnis für die Signatur" type="password" autoComplete="off" value={f.secret} placeholder={f.has_secret ? 'gesetzt, zum Ändern neu eingeben' : 'optional'} onChange={(e) => setForm({ ...f, secret: e.target.value })} />}
              </>
            )}
            {f.kind === 'matrix' && (
              <>
                <TextField mono label="Homeserver" value={f.homeserver} placeholder="https://matrix.example.internal" autoCapitalize="none" onChange={(e) => setForm({ ...f, homeserver: e.target.value })} />
                <TextField mono label="Raum-ID" value={f.room_id} placeholder="!abc123:example.internal" autoCapitalize="none" onChange={(e) => setForm({ ...f, room_id: e.target.value })} />
                <TextField mono label="Access-Token" type="password" autoComplete="off" value={f.secret} placeholder={f.has_secret ? 'gesetzt, zum Ändern neu eingeben' : ''} onChange={(e) => setForm({ ...f, secret: e.target.value })} />
              </>
            )}
            {f.kind === 'smtp' && (
              <>
                <div className="form-row">
                  <TextField mono label="Server" value={f.host} placeholder="mail.example.internal" autoCapitalize="none" onChange={(e) => setForm({ ...f, host: e.target.value })} />
                  <TextField mono label="Port" type="number" value={f.port} onChange={(e) => setForm({ ...f, port: e.target.value })} />
                </div>
                <SelectField label="Verschlüsselung" value={f.tls} onChange={(e) => setForm({ ...f, tls: e.target.value })}>
                  <option value="starttls">STARTTLS</option>
                  <option value="tls">TLS</option>
                  <option value="none">keine</option>
                </SelectField>
                <TextField mono label="Absender" value={f.from} placeholder="opspulse@example.internal" onChange={(e) => setForm({ ...f, from: e.target.value })} />
                <TextField mono label="Empfänger" value={f.to} placeholder="bereitschaft@example.internal" onChange={(e) => setForm({ ...f, to: e.target.value })} hint="Mehrere mit Komma trennen." />
                <div className="form-row">
                  <TextField mono label="Benutzer" value={f.username} placeholder="optional" autoComplete="off" onChange={(e) => setForm({ ...f, username: e.target.value })} />
                  <TextField mono label="Passwort" type="password" autoComplete="new-password" value={f.secret} placeholder={f.has_secret ? 'gesetzt' : 'optional'} onChange={(e) => setForm({ ...f, secret: e.target.value })} />
                </div>
              </>
            )}
            <Check label="Ziel aktiv" checked={f.enabled} onChange={(v) => setForm({ ...f, enabled: v })} />
            <p className="hint subtle">Geheimnisse werden verschlüsselt gespeichert und nie wieder angezeigt.</p>
          </div>
        )}
      </Drawer>
      <Confirm open={del != null} onClose={() => setDel(null)} title={`Ziel „${del?.name}“ löschen?`} action="Endgültig löschen" danger typeName={del?.name} onConfirm={() => run(() => api.del(`/relay/targets/${del!.id}`), 'Ziel gelöscht.', ['relay-targets', 'relay-routes', 'alert-rules'])}>
        <p>Weiterleitungen und Alert-Regeln, die auf dieses Ziel zeigen, werden mit gelöscht. Offene Zustellungen dorthin verfallen.</p>
      </Confirm>
    </>
  );
}

function Routes() {
  const { gate } = usePermissions();
  const admin = gate({ role: 'admin' });
  const run = useRun();
  const q = useQuery({ queryKey: ['relay-routes'], queryFn: () => api.get<RelayRoute[]>('/relay/routes') });
  const sources = useQuery({ queryKey: ['relay-sources'], queryFn: () => api.get<RelaySource[]>('/relay/sources') });
  const targets = useQuery({ queryKey: ['relay-targets'], queryFn: () => api.get<RelayTarget[]>('/relay/targets') });
  const [form, setForm] = useState<{ source_id: string; target_id: string; pattern: string } | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [del, setDel] = useState<RelayRoute | null>(null);
  const save = async () => {
    if (!form) return;
    setBusy(true);
    setErr(null);
    try {
      await run(() => api.post('/relay/routes', { source_id: Number(form.source_id), target_id: Number(form.target_id), event_type_pattern: form.pattern.trim() || '*' }), 'Weiterleitung angelegt.', ['relay-routes']);
      setForm(null);
    } catch (e) {
      setErr(errorText(e));
    } finally {
      setBusy(false);
    }
  };
  const cols: Column<RelayRoute>[] = [
    { id: 'src', header: 'Quelle', cell: (r) => r.source_name, sort: (r) => r.source_name },
    { id: 'pat', header: 'Ereignisart', cell: (r) => (r.event_type_pattern === '*' ? <span className="subtle">alle</span> : <Mono>{r.event_type_pattern}</Mono>) },
    { id: 'tgt', header: 'Ziel', cell: (r) => r.target_name, sort: (r) => r.target_name },
    { id: 'on', header: 'Zustand', hide: 'sm', cell: (r) => (r.enabled ? <Tag kind="ok">aktiv</Tag> : <Tag>aus</Tag>) },
    { id: 'act', header: 'Aktionen', srOnly: true, cell: (r) => <div className="row-actions"><Button variant="ghost" iconOnly icon={Trash2} label="Weiterleitung löschen…" gate={admin} onClick={() => setDel(r)} /></div> },
  ];
  return (
    <>
      <div className="toolbar">
        <p className="grow muted">Eine Weiterleitung sagt, welche Ereignisse einer Quelle an welches Ziel gehen.</p>
        <Button variant="primary" icon={Plus} gate={admin} onClick={() => { setErr(null); setForm({ source_id: '', target_id: '', pattern: '*' }); }}>Weiterleitung anlegen…</Button>
      </div>
      <Panel flush>
        <Load q={q} what="Die Weiterleitungen konnten nicht geladen werden.">
          {(rows) => <DataTable label="Weiterleitungen" columns={cols} rows={rows} rowKey={(r) => r.id} empty={<Empty title="Noch keine Weiterleitung.">Ohne Weiterleitung nimmt eine Quelle Ereignisse an, stellt sie aber nirgends zu.</Empty>} />}
        </Load>
      </Panel>
      <Drawer open={form != null} onClose={() => setForm(null)} title="Weiterleitung anlegen" footer={<><Button onClick={() => setForm(null)}>Abbrechen</Button><Button variant="primary" busy={busy} disabled={!form?.source_id || !form?.target_id} onClick={() => void save()}>Anlegen</Button></>}>
        {form && (
          <div className="form">
            {err && <Notice kind="crit" className="!mb-0">{err}</Notice>}
            <SelectField label="Quelle" value={form.source_id} onChange={(e) => setForm({ ...form, source_id: e.target.value })}>
              <option value="">Quelle wählen</option>
              {(sources.data ?? []).map((s) => <option key={s.id} value={s.id}>{s.name}</option>)}
            </SelectField>
            <TextField mono label="Ereignisart" value={form.pattern} onChange={(e) => setForm({ ...form, pattern: e.target.value })} hint="* für alle, oder ein Muster wie backup.*" />
            <SelectField label="Ziel" value={form.target_id} onChange={(e) => setForm({ ...form, target_id: e.target.value })}>
              <option value="">Ziel wählen</option>
              {(targets.data ?? []).map((t) => <option key={t.id} value={t.id}>{t.name}</option>)}
            </SelectField>
          </div>
        )}
      </Drawer>
      <Confirm open={del != null} onClose={() => setDel(null)} title="Weiterleitung löschen?" action="Löschen" danger onConfirm={() => run(() => api.del(`/relay/routes/${del!.id}`), 'Weiterleitung gelöscht.', ['relay-routes'])}>
        <p>Ereignisse von „{del?.source_name}“ gehen danach nicht mehr an „{del?.target_name}“.</p>
      </Confirm>
    </>
  );
}
