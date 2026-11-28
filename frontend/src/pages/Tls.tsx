import { useQuery } from '@tanstack/react-query';
import { ArrowLeft, Pencil, Plus, RefreshCw, Trash2 } from 'lucide-react';
import { useState } from 'react';
import { useNavigate, useParams } from 'react-router-dom';
import { Confirm } from '@/components/confirm';
import { Empty, KV, Load, Mono, Notice, PageHeader, Panel, Rel } from '@/components/parts';
import { PulseBand, Status, Tag } from '@/components/status';
import { DataTable, Two, type Column } from '@/components/table';
import { Button, Check, Drawer, LinkButton, SelectField, TextArea, TextField } from '@/components/ui';
import { useAct, useRun } from '@/lib/act';
import { api, errorText } from '@/lib/api';
import { date, dateTime, duration, groupHash, int, plural } from '@/lib/format';
import { usePermissions } from '@/lib/session';
import * as st from '@/lib/status';
import type { TlsCheck, TlsDetail, TlsEndpoint } from '@/lib/types';

const PROTO: Record<string, string> = { tls: 'TLS', smtp_starttls: 'SMTP mit STARTTLS', imap_starttls: 'IMAP mit STARTTLS', pop3_starttls: 'POP3 mit STARTTLS', ldap_starttls: 'LDAP mit STARTTLS' };

function checkKind(c: TlsCheck): st.Kind {
  if (!c.reachable) return 'crit';
  if (c.chain_valid === false || c.hostname_matches === false) return 'crit';
  return 'ok';
}

function daysLabel(e: TlsEndpoint): string {
  if (e.days_left == null) return '–';
  if (e.days_left < 0) return 'seit ' + plural(-e.days_left, 'Tag', 'Tagen');
  return plural(e.days_left, 'Tag', 'Tage');
}

function reached(e: TlsEndpoint): string | null {
  if (e.days_left == null) return null;
  const hit = [...e.warn_days].sort((a, b) => a - b).find((d) => e.days_left! <= d);
  return hit != null ? `Schwelle ${hit} Tage erreicht` : null;
}

interface FormState { id?: number; name: string; host: string; port: string; sni: string; protocol: string; verify_chain: boolean; custom_ca_pem: string; warn: string; interval: string; enabled: boolean }
const EMPTY: FormState = { name: '', host: '', port: '443', sni: '', protocol: 'tls', verify_chain: true, custom_ca_pem: '', warn: '30, 14, 3', interval: '6', enabled: true };

export function TlsPage() {
  const { id } = useParams();
  const sel = id ? Number(id) : null;
  const nav = useNavigate();
  const { gate } = usePermissions();
  const op = gate({ role: 'operator' });
  const act = useAct();
  const run = useRun();
  const q = useQuery({ queryKey: ['tls'], queryFn: () => api.get<TlsEndpoint[]>('/tls'), refetchInterval: 60_000 });
  const detail = useQuery({ queryKey: ['tls-detail', sel], queryFn: () => api.get<TlsDetail>('/tls/' + sel), enabled: sel != null });
  const [form, setForm] = useState<FormState | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [del, setDel] = useState<TlsEndpoint | null>(null);
  const [checking, setChecking] = useState(false);

  const all = q.data ?? [];
  const rows = [...all].sort((a, b) => (a.days_left ?? 99999) - (b.days_left ?? 99999));

  const save = async () => {
    if (!form) return;
    setBusy(true);
    setErr(null);
    const body: Record<string, unknown> = {
      name: form.name.trim() || form.host.trim(), host: form.host.trim(), port: Number(form.port), sni: form.sni.trim(), protocol: form.protocol, verify_chain: form.verify_chain,
      warn_days: form.warn.split(/[\s,]+/).map(Number).filter((n) => n > 0), check_interval_seconds: Math.round(Number(form.interval) * 3600), enabled: form.enabled,
    };
    if (form.custom_ca_pem.trim()) body.custom_ca_pem = form.custom_ca_pem;
    try {
      const res = await api[form.id ? 'put' : 'post']<{ id?: number }>(form.id ? `/tls/${form.id}` : '/tls', body);
      await run(async () => undefined, form.id ? 'Endpunkt gespeichert.' : 'Endpunkt angelegt. Die erste Prüfung läuft.', ['tls', 'tls-detail', 'overview']);
      setForm(null);
      if (!form.id && res?.id) nav('/tls/' + res.id);
    } catch (e) {
      setErr(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  const cols: Column<TlsEndpoint>[] = [
    { id: 'state', header: 'Zustand', cell: (e) => <Status st={st.tls(e.last_status, e.enabled)} hideLabelBelow="sm" />, sort: (e) => st.rank[st.tls(e.last_status, e.enabled).kind] },
    { id: 'name', header: 'Endpunkt', cell: (e) => <Two top={e.name} bottom={<Mono>{e.host}:{e.port}</Mono>} />, sort: (e) => e.name },
    { id: 'proto', header: 'Protokoll', hide: 'xl', cell: (e) => PROTO[e.protocol] ?? e.protocol },
    { id: 'exp', header: 'Läuft ab', hide: 'md', cell: (e) => (e.last_not_after ? <Mono>{date(e.last_not_after)}</Mono> : <span className="subtle">–</span>), sort: (e) => e.last_not_after },
    { id: 'left', header: 'Rest', num: true, cell: (e) => daysLabel(e), sort: (e) => e.days_left },
    { id: 'checked', header: 'Geprüft', hide: 'lg', cell: (e) => <Rel at={e.last_checked_at} /> },
  ];
  const cur = all.find((e) => e.id === sel) ?? null;
  const d = detail.data;
  const last = d?.checks[0];

  return (
    <>
      <PageHeader title="TLS-Radar" sub="Zertifikate an beliebigen Endpunkten, mit Warnung 30, 14 und 3 Tage vor dem Ablauf." actions={<Button variant="primary" icon={Plus} gate={op} onClick={() => { setErr(null); setForm(EMPTY); }}>Endpunkt anlegen…</Button>} />
      <div className="split" data-detail={cur != null}>
        <Panel flush className="split-list">
          <Load q={q} what="Die Endpunkte konnten nicht geladen werden.">
            {() => (
              <DataTable label="TLS-Endpunkte" columns={cols} rows={rows} rowKey={(e) => e.id} selected={sel} onSelect={(e) => nav('/tls/' + e.id)}
                empty={<Empty title="Noch kein Endpunkt." action={<Button variant="primary" icon={Plus} gate={op} onClick={() => setForm(EMPTY)}>Endpunkt anlegen…</Button>}>Trage Host und Port ein. OpsPulse prüft das Zertifikat regelmäßig und warnt vor dem Ablauf.</Empty>} />
            )}
          </Load>
        </Panel>
        {cur && (
          <Panel className="detail" flush title={<span className="trunc" title={cur.name}>{cur.name}</span>} aside={<Button variant="ghost" iconOnly icon={Pencil} label="Bearbeiten…" gate={op} onClick={() => { setErr(null); setForm({ id: cur.id, name: cur.name, host: cur.host, port: String(cur.port), sni: cur.sni, protocol: cur.protocol, verify_chain: cur.verify_chain, custom_ca_pem: '', warn: cur.warn_days.join(', '), interval: String(cur.check_interval_seconds / 3600), enabled: cur.enabled }); }} />}>
            <div className="panel-body stack">
              <LinkButton to="/tls" icon={ArrowLeft} variant="ghost" className="back-narrow" style={{ justifySelf: 'start' }}>Alle Endpunkte</LinkButton>
              <p><Status st={st.tls(cur.last_status, cur.enabled)} />{cur.days_left != null && <span className="muted">, {cur.days_left < 0 ? 'abgelaufen ' + daysLabel(cur) : 'noch ' + daysLabel(cur)}</span>}{reached(cur) && <span className="muted">. {reached(cur)}.</span>}</p>
              {cur.last_error && <Notice kind="crit" className="!mb-0" title="Letzte Prüfung fehlgeschlagen.">{cur.last_error}</Notice>}
              <KV
                items={[
                  ['Adresse', <Mono key="a">{cur.host}:{cur.port}</Mono>],
                  ['Protokoll', PROTO[cur.protocol] ?? cur.protocol],
                  ...(cur.sni ? [['SNI', <Mono key="s">{cur.sni}</Mono>] as [string, React.ReactNode]] : []),
                  ['Schwellen', cur.warn_days.join(', ') + ' Tage'],
                  ['Prüfabstand', duration(cur.check_interval_seconds, true)],
                  ['Kette prüfen', cur.verify_chain ? (cur.has_custom_ca ? 'ja, mit eigener CA' : 'ja') : 'nein'],
                  ['Nächste Prüfung', <Rel key="n" at={cur.next_check_at} />],
                ]}
              />
              {last && last.reachable && (
                <>
                  <h3 className="label">Zertifikat</h3>
                  <KV
                    items={[
                      ['Subject', <Mono key="a">{last.subject ?? '–'}</Mono>],
                      ['Namen', last.san?.length ? <Mono>{last.san.join(', ')}</Mono> : '–'],
                      ['Aussteller', last.issuer ?? '–'],
                      ['Gültig', `${date(last.not_before)} bis ${date(last.not_after)}`],
                      ['Kette', last.chain_valid == null ? 'nicht geprüft' : last.chain_valid ? 'gültig' : <Status st={{ kind: 'crit', label: 'ungültig' }} />],
                      ['Name passt', last.hostname_matches == null ? 'nicht geprüft' : last.hostname_matches ? 'ja' : <Status st={{ kind: 'crit', label: 'nein' }} />],
                      ['TLS-Version', last.tls_version ?? '–'],
                      ['Latenz', last.latency_ms != null ? int(last.latency_ms) + ' ms' : '–'],
                      ['Seriennummer', <span key="s" className="hash">{last.serial_hex ?? '–'}</span>],
                      ['Fingerabdruck', <span key="f" className="hash">{groupHash(last.fingerprint_sha256)}</span>],
                    ]}
                  />
                </>
              )}
              {d && d.checks.length > 0 && (
                <div>
                  <div className="flex items-end gap-3 mb-2">
                    <h3 className="label" style={{ flex: 1 }}>Prüfungen</h3>
                    <PulseBand label={`Die letzten ${Math.min(30, d.checks.length)} Prüfungen`} items={d.checks.slice(0, 30).reverse().map((c) => ({ kind: checkKind(c), title: `${dateTime(c.checked_at)}: ${c.reachable ? 'erreichbar' : (c.error ?? 'nicht erreichbar')}` }))} />
                  </div>
                  <div className="tbl-wrap">
                    <table className="tbl">
                      <thead><tr><th>Zeit</th><th>Ergebnis</th></tr></thead>
                      <tbody>
                        {d.checks.slice(0, 8).map((c, i) => {
                          const prev = d.checks[i + 1];
                          const renewed = prev && prev.fingerprint_sha256 && c.fingerprint_sha256 && prev.fingerprint_sha256 !== c.fingerprint_sha256;
                          return (
                            <tr key={c.checked_at}>
                              <td className="mono nowrap">{dateTime(c.checked_at)}</td>
                              <td className="wrap"><Status st={{ kind: checkKind(c), label: c.reachable ? (c.chain_valid === false ? 'Kette ungültig' : c.hostname_matches === false ? 'Name passt nicht' : 'in Ordnung') : 'nicht erreichbar' }} />{renewed && <> <Tag kind="accent">Zertifikat erneuert</Tag></>}{c.error && <div className="subtle">{c.error}</div>}</td>
                            </tr>
                          );
                        })}
                      </tbody>
                    </table>
                  </div>
                </div>
              )}
              <div className="actions">
                <Button icon={RefreshCw} gate={op} busy={checking} onClick={() => { setChecking(true); void act(() => api.post(`/tls/${cur.id}/check`), 'Geprüft.', ['tls', 'tls-detail', 'overview']).finally(() => setChecking(false)); }}>Jetzt prüfen</Button>
                <Button variant="ghost" icon={Trash2} gate={op} onClick={() => setDel(cur)}>Löschen…</Button>
              </div>
            </div>
          </Panel>
        )}
      </div>

      <Drawer open={form != null} onClose={() => setForm(null)} title={form?.id ? 'Endpunkt bearbeiten' : 'Endpunkt anlegen'} footer={<><Button onClick={() => setForm(null)}>Abbrechen</Button><Button variant="primary" busy={busy} disabled={!form?.host.trim() || !(Number(form?.port) > 0)} onClick={() => void save()}>Speichern</Button></>}>
        {form && (
          <div className="form">
            {err && <Notice kind="crit" className="!mb-0">{err}</Notice>}
            <TextField label="Name" value={form.name} placeholder={form.host || 'Mailserver'} onChange={(e) => setForm({ ...form, name: e.target.value })} />
            <div className="form-row">
              <TextField mono label="Host" value={form.host} placeholder="mail.example.internal" autoCapitalize="none" onChange={(e) => setForm({ ...form, host: e.target.value })} />
              <TextField mono label="Port" type="number" min={1} max={65535} value={form.port} onChange={(e) => setForm({ ...form, port: e.target.value })} />
            </div>
            <SelectField label="Protokoll" value={form.protocol} onChange={(e) => setForm({ ...form, protocol: e.target.value })}>
              {Object.entries(PROTO).map(([k, l]) => <option key={k} value={k}>{l}</option>)}
            </SelectField>
            <TextField mono label="SNI" value={form.sni} placeholder="wie Host" onChange={(e) => setForm({ ...form, sni: e.target.value })} hint="Nur nötig, wenn der Server unter einem anderen Namen antworten soll." />
            <div className="form-row">
              <TextField mono label="Schwellen in Tagen" value={form.warn} onChange={(e) => setForm({ ...form, warn: e.target.value })} />
              <TextField mono label="Prüfabstand in Stunden" type="number" min={0.1} step="any" value={form.interval} onChange={(e) => setForm({ ...form, interval: e.target.value })} />
            </div>
            <Check label="Zertifikatskette prüfen" checked={form.verify_chain} onChange={(v) => setForm({ ...form, verify_chain: v })} />
            {form.verify_chain && <TextArea label="Eigene CA (PEM)" rows={4} value={form.custom_ca_pem} placeholder={form.id ? 'leer lassen: unverändert' : '-----BEGIN CERTIFICATE-----'} onChange={(e) => setForm({ ...form, custom_ca_pem: e.target.value })} hint="Für interne Zertifizierungsstellen, denen das System nicht von sich aus vertraut." />}
            <Check label="Regelmäßig prüfen" checked={form.enabled} onChange={(v) => setForm({ ...form, enabled: v })} />
          </div>
        )}
      </Drawer>
      <Confirm open={del != null} onClose={() => setDel(null)} title={`Endpunkt „${del?.name}“ löschen?`} action="Endgültig löschen" danger typeName={del?.name}
        onConfirm={async () => { await run(() => api.del(`/tls/${del!.id}`), 'Endpunkt gelöscht.', ['tls', 'overview']); nav('/tls'); }}>
        <p>Der Endpunkt wird nicht mehr geprüft, sein Prüfverlauf wird gelöscht.</p>
      </Confirm>
    </>
  );
}
