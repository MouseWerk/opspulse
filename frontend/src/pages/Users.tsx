import { useQuery } from '@tanstack/react-query';
import { KeyRound, Plus, Trash2 } from 'lucide-react';
import { useState } from 'react';
import { Confirm } from '@/components/confirm';
import { CopyLine, Empty, KV, Load, Mono, Notice, PageHeader, Panel, Rel } from '@/components/parts';
import { Status, Tag } from '@/components/status';
import { DataTable, Two, type Column } from '@/components/table';
import { Button, Check, Chip, Drawer, Modal, SelectField, TextField } from '@/components/ui';
import { useRun } from '@/lib/act';
import { api, errorText } from '@/lib/api';
import { dateTime, relative } from '@/lib/format';
import { usePermissions } from '@/lib/session';
import { ROLE_LABEL } from '@/lib/status';
import { useTheme, type ThemeChoice } from '@/lib/theme';
import type { ApiToken, AuthSession, Role, User } from '@/lib/types';
import { PasswordForm } from './Login';

const ROLES: [Role, string][] = [
  ['viewer', 'Sieht alles außer Benutzern und Einstellungen. Ändert nichts.'],
  ['operator', 'Steuert Units und Container, pflegt Heartbeats, TLS-Radar und File-Drop, bestätigt Alerts.'],
  ['admin', 'Dazu: Caddyfile und Quadlets, Benutzer, Ziele, Drift-Überwachung, Einstellungen.'],
];

function RolePicker({ value, onChange, max }: { value: Role; onChange: (r: Role) => void; max?: Role }) {
  const order: Role[] = ['viewer', 'operator', 'admin'];
  return (
    <fieldset className="form" style={{ border: 0, padding: 0, margin: 0 }}>
      <legend className="label mb-1">Rolle</legend>
      {ROLES.filter(([r]) => !max || order.indexOf(r) <= order.indexOf(max)).map(([r, text]) => (
        <label key={r} className="check" style={{ alignItems: 'flex-start' }}>
          <input type="radio" name="role" checked={value === r} onChange={() => onChange(r)} style={{ marginTop: '0.2rem' }} />
          <span><strong>{ROLE_LABEL[r]}</strong><br /><span className="subtle">{text}</span></span>
        </label>
      ))}
    </fieldset>
  );
}

function userState(u: User): { kind: 'ok' | 'warn' | 'paused' | 'unknown'; label: string } {
  if (u.is_disabled) return { kind: 'paused', label: 'deaktiviert' };
  if (u.locked_until && new Date(u.locked_until).getTime() > Date.now()) return { kind: 'warn', label: 'gesperrt, wieder frei ' + relative(u.locked_until) };
  if (u.must_change_password) return { kind: 'unknown', label: 'muss Passwort ändern' };
  return { kind: 'ok', label: 'aktiv' };
}

interface UserForm { id?: number; username: string; display_name: string; email: string; role: Role; password: string; is_disabled: boolean }

export function UsersPage() {
  const { me, gate } = usePermissions();
  const admin = gate({ role: 'admin' });
  const run = useRun();
  const q = useQuery({ queryKey: ['users'], queryFn: () => api.get<User[]>('/users'), enabled: admin.ok });
  const [form, setForm] = useState<UserForm | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [del, setDel] = useState<User | null>(null);
  const [reset, setReset] = useState<User | null>(null);
  const [newPw, setNewPw] = useState('');
  const admins = (q.data ?? []).filter((u) => u.role === 'admin' && !u.is_disabled).length;

  if (!admin.ok) return <><PageHeader title="Benutzer" /><Notice kind="lock">{admin.text}</Notice></>;

  const save = async () => {
    if (!form) return;
    setBusy(true);
    setErr(null);
    try {
      if (form.id) await run(() => api.put(`/users/${form.id}`, { display_name: form.display_name, email: form.email || null, role: form.role, is_disabled: form.is_disabled }), 'Benutzer gespeichert.', ['users']);
      else await run(() => api.post('/users', { username: form.username.trim(), display_name: form.display_name, email: form.email || null, role: form.role, password: form.password, must_change_password: true }), 'Benutzer angelegt. Beim ersten Anmelden muss ein eigenes Passwort gesetzt werden.', ['users']);
      setForm(null);
    } catch (e) {
      setErr(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  const cols: Column<User>[] = [
    { id: 'name', header: 'Benutzer', cell: (u) => <Two top={<><Mono>{u.username}</Mono>{u.id === me?.id && <> <Tag>du</Tag></>}</>} bottom={u.display_name || u.email} />, sort: (u) => u.username },
    { id: 'role', header: 'Rolle', cell: (u) => ROLE_LABEL[u.role], sort: (u) => u.role },
    { id: 'state', header: 'Zustand', hide: 'sm', cell: (u) => <Status st={userState(u)} /> },
    { id: 'last', header: 'Zuletzt angemeldet', hide: 'md', cell: (u) => <Rel at={u.last_login_at} />, sort: (u) => u.last_login_at },
  ];
  const lastAdmin = form?.id != null && (q.data ?? []).find((u) => u.id === form.id)?.role === 'admin' && admins <= 1;

  return (
    <>
      <PageHeader title="Benutzer" sub="Wer sich anmelden darf und was die Person tun kann." actions={<Button variant="primary" icon={Plus} onClick={() => { setErr(null); setForm({ username: '', display_name: '', email: '', role: 'viewer', password: '', is_disabled: false }); }}>Benutzer anlegen…</Button>} />
      <Panel flush>
        <Load q={q} what="Die Benutzer konnten nicht geladen werden.">
          {(rows) => <DataTable label="Benutzer" columns={cols} rows={rows} rowKey={(u) => u.id} onSelect={(u) => { setErr(null); setForm({ id: u.id, username: u.username, display_name: u.display_name, email: u.email ?? '', role: u.role, password: '', is_disabled: u.is_disabled }); }} />}
        </Load>
      </Panel>
      <Drawer
        open={form != null}
        onClose={() => setForm(null)}
        title={form?.id ? <>Benutzer <Mono>{form.username}</Mono></> : 'Benutzer anlegen'}
        footer={
          <>
            {form?.id && form.id !== me?.id && <Button variant="ghost" icon={Trash2} onClick={() => { setDel((q.data ?? []).find((u) => u.id === form.id) ?? null); setForm(null); }}>Löschen…</Button>}
            {form?.id && <Button icon={KeyRound} onClick={() => { setNewPw(''); setReset((q.data ?? []).find((u) => u.id === form.id) ?? null); setForm(null); }}>Passwort setzen…</Button>}
            <Button onClick={() => setForm(null)}>Abbrechen</Button>
            <Button variant="primary" busy={busy} disabled={!form || (!form.id && (!form.username.trim() || form.password.length < 12))} onClick={() => void save()}>Speichern</Button>
          </>
        }
      >
        {form && (
          <div className="form">
            {err && <Notice kind="crit" className="!mb-0">{err}</Notice>}
            {!form.id && <TextField mono label="Benutzername" value={form.username} autoCapitalize="none" autoComplete="off" onChange={(e) => setForm({ ...form, username: e.target.value })} />}
            <TextField label="Anzeigename" value={form.display_name} onChange={(e) => setForm({ ...form, display_name: e.target.value })} />
            <TextField label="E-Mail" type="email" value={form.email} placeholder="optional" onChange={(e) => setForm({ ...form, email: e.target.value })} />
            {!form.id && <TextField mono label="Einmalpasswort" value={form.password} autoComplete="off" onChange={(e) => setForm({ ...form, password: e.target.value })} hint="Mindestens 12 Zeichen. Die Person muss es beim ersten Anmelden ändern." error={form.password && form.password.length < 12 ? 'Noch zu kurz.' : undefined} />}
            <RolePicker value={form.role} onChange={(r) => !lastAdmin && setForm({ ...form, role: r })} />
            {lastAdmin && <p className="hint subtle">Das ist der letzte Admin. Rolle und Zugang lassen sich erst ändern, wenn es einen zweiten gibt.</p>}
            {form.id && form.id !== me?.id && <Check label="Konto deaktiviert (Anmeldung gesperrt, Sitzungen enden)" checked={form.is_disabled} disabled={lastAdmin} onChange={(v) => setForm({ ...form, is_disabled: v })} />}
          </div>
        )}
      </Drawer>
      <Modal open={reset != null} onClose={() => setReset(null)} title={<>Passwort für <Mono>{reset?.username}</Mono> setzen</>}
        footer={<><Button onClick={() => setReset(null)}>Abbrechen</Button><Button variant="primary" disabled={newPw.length < 12} onClick={() => void run(() => api.post(`/users/${reset!.id}/password`, { password: newPw }), 'Passwort gesetzt. Die Person muss es beim nächsten Anmelden ändern.', ['users']).then(() => setReset(null)).catch((e: unknown) => setErr(errorText(e)))}>Passwort setzen</Button></>}>
        <p>Gib der Person das Einmalpasswort auf einem sicheren Weg. Beim nächsten Anmelden muss sie ein eigenes setzen.</p>
        <TextField mono label="Einmalpasswort" value={newPw} autoComplete="off" onChange={(e) => setNewPw(e.target.value)} hint="Mindestens 12 Zeichen." />
      </Modal>
      <Confirm open={del != null} onClose={() => setDel(null)} title={<>Benutzer <Mono>{del?.username}</Mono> löschen?</>} action="Endgültig löschen" danger typeName={del?.username} onConfirm={() => run(() => api.del(`/users/${del!.id}`), 'Benutzer gelöscht.', ['users'])}>
        <p>Das Konto, seine Sitzungen und seine API-Tokens werden gelöscht. Im Audit-Log bleibt der Name stehen.</p>
      </Confirm>
    </>
  );
}

export function TokensPage() {
  const { me, isAdmin } = usePermissions();
  const run = useRun();
  const q = useQuery({ queryKey: ['tokens'], queryFn: () => api.get<ApiToken[]>('/tokens') });
  const [form, setForm] = useState<{ name: string; role: Role; days: string } | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [created, setCreated] = useState<{ token: string; name: string } | null>(null);
  const [rev, setRev] = useState<ApiToken | null>(null);
  const [showRevoked, setShowRevoked] = useState(false);

  const save = async () => {
    if (!form) return;
    setBusy(true);
    setErr(null);
    try {
      const r = await api.post<{ token: string }>('/tokens', { name: form.name.trim(), role: form.role, expires_in_days: form.days ? Number(form.days) : null });
      await run(async () => undefined, null, ['tokens']);
      setCreated({ token: r.token, name: form.name });
      setForm(null);
    } catch (e) {
      setErr(errorText(e));
    } finally {
      setBusy(false);
    }
  };
  const expired = (t: ApiToken) => t.expires_at != null && new Date(t.expires_at).getTime() < Date.now();
  const cols: Column<ApiToken>[] = [
    { id: 'name', header: 'Token', cell: (t) => <Two top={t.name} bottom={<Mono>{t.token_prefix}…</Mono>} />, sort: (t) => t.name },
    ...(isAdmin ? [{ id: 'user', header: 'Gehört', hide: 'sm' as const, cell: (t: ApiToken) => <Mono>{t.username}</Mono> }] : []),
    { id: 'scope', header: 'Rechte', hide: 'md', cell: (t) => t.scopes.map((s) => ROLE_LABEL[s] ?? s).join(', ') },
    { id: 'exp', header: 'Läuft ab', hide: 'sm', cell: (t) => (t.expires_at ? <Rel at={t.expires_at} /> : <span className="subtle">nie</span>) },
    { id: 'used', header: 'Zuletzt benutzt', hide: 'lg', cell: (t) => (t.last_used_at ? <><Rel at={t.last_used_at} />{t.last_used_ip && <span className="subtle mono"> {t.last_used_ip}</span>}</> : <span className="subtle">noch nie</span>) },
    { id: 'state', header: 'Zustand', cell: (t) => (t.revoked_at ? <Tag>widerrufen</Tag> : expired(t) ? <Tag kind="warn">abgelaufen</Tag> : <Tag kind="ok">gültig</Tag>) },
    { id: 'act', header: 'Aktionen', srOnly: true, cell: (t) => (t.revoked_at ? null : <div className="row-actions"><Button variant="ghost" iconOnly icon={Trash2} label={`Token ${t.name} widerrufen…`} onClick={() => setRev(t)} /></div>) },
  ];
  return (
    <>
      <PageHeader title="API-Tokens" sub={<>Für Skripte und Werkzeuge, die mit OpsPulse sprechen: <Mono>Authorization: Bearer ops_…</Mono></>} actions={<Button variant="primary" icon={Plus} onClick={() => { setErr(null); setForm({ name: '', role: me?.role === 'admin' ? 'operator' : (me?.role ?? 'viewer'), days: '90' }); }}>Token anlegen…</Button>} />
      <div className="toolbar"><div className="chips"><Chip pressed={!showRevoked} onClick={() => setShowRevoked(false)}>Gültige</Chip><Chip pressed={showRevoked} onClick={() => setShowRevoked(true)}>Auch widerrufene</Chip></div></div>
      <Panel flush>
        <Load q={q} what="Die Tokens konnten nicht geladen werden.">
          {(rows) => <DataTable label="API-Tokens" columns={cols} rows={rows.filter((t) => showRevoked || !t.revoked_at)} rowKey={(t) => t.id} empty={<Empty title="Noch kein Token.">Ein Token braucht, wer OpsPulse aus einem Skript abfragen will.</Empty>} />}
        </Load>
      </Panel>
      <Drawer open={form != null} onClose={() => setForm(null)} title="Token anlegen" footer={<><Button onClick={() => setForm(null)}>Abbrechen</Button><Button variant="primary" busy={busy} disabled={!form?.name.trim()} onClick={() => void save()}>Anlegen</Button></>}>
        {form && (
          <div className="form">
            {err && <Notice kind="crit" className="!mb-0">{err}</Notice>}
            <TextField label="Name" value={form.name} placeholder="deploy-skript" onChange={(e) => setForm({ ...form, name: e.target.value })} hint="Woran du das Token später erkennst." />
            <RolePicker value={form.role} max={me?.role} onChange={(r) => setForm({ ...form, role: r })} />
            <SelectField label="Läuft ab" value={form.days} onChange={(e) => setForm({ ...form, days: e.target.value })}>
              <option value="30">in 30 Tagen</option>
              <option value="90">in 90 Tagen</option>
              <option value="365">in einem Jahr</option>
              <option value="">nie</option>
            </SelectField>
          </div>
        )}
      </Drawer>
      <Modal open={created != null} onClose={() => setCreated(null)} title={`Token „${created?.name}“`} wide footer={<Button variant="primary" onClick={() => setCreated(null)}>Ich habe es kopiert</Button>}>
        <Notice kind="warn" className="!mb-0">Kopiere das Token jetzt. Es wird nicht noch einmal angezeigt.</Notice>
        {created && <CopyLine text={created.token} label="Token kopieren" />}
      </Modal>
      <Confirm open={rev != null} onClose={() => setRev(null)} title={`Token „${rev?.name}“ widerrufen?`} action="Widerrufen" danger onConfirm={() => run(() => api.del(`/tokens/${rev!.id}`), 'Token widerrufen.', ['tokens'])} affected={rev ? [['Zuletzt benutzt', rev.last_used_at ? dateTime(rev.last_used_at) : 'noch nie']] : undefined}>
        <p>Das Token gilt sofort nicht mehr. Wer es benutzt, bekommt ab jetzt Fehler.</p>
      </Confirm>
    </>
  );
}

export function AccountPage() {
  const { me } = usePermissions();
  const run = useRun();
  const theme = useTheme();
  const sessions = useQuery({ queryKey: ['auth-sessions'], queryFn: () => api.get<AuthSession[]>('/auth/sessions') });
  const [end, setEnd] = useState<AuthSession | null>(null);
  const cols: Column<AuthSession>[] = [
    { id: 'dev', header: 'Gerät', cell: (s) => <Two top={<>{s.ip ? <Mono>{s.ip}</Mono> : 'unbekannt'}{s.current && <> <Tag kind="ok">diese Sitzung</Tag></>}</>} bottom={<span className="wrap-anywhere">{s.user_agent ?? 'kein Browser gemeldet'}</span>} /> },
    { id: 'since', header: 'Seit', hide: 'sm', cell: (s) => <Rel at={s.created_at} /> },
    { id: 'seen', header: 'Zuletzt gesehen', cell: (s) => <Rel at={s.last_seen_at} /> },
    { id: 'act', header: 'Aktionen', srOnly: true, cell: (s) => (s.current ? null : <div className="row-actions"><Button variant="ghost" onClick={() => setEnd(s)}>Beenden…</Button></div>) },
  ];
  return (
    <>
      <PageHeader title="Mein Konto" sub={me ? <><Mono>{me.username}</Mono>, {ROLE_LABEL[me.role]}{me.display_name ? ', ' + me.display_name : ''}</> : undefined} />
      <div className="grid">
        <div className="span-5 stack">
          <Panel title="Passwort ändern"><PasswordForm /></Panel>
          <Panel title="Darstellung">
            <div className="chips" role="group" aria-label="Theme">
              {([['dark', 'Dunkel'], ['light', 'Hell'], ['system', 'Wie das System']] as [ThemeChoice, string][]).map(([v, l]) => <Chip key={v} pressed={theme.choice === v} onClick={() => theme.set(v)}>{l}</Chip>)}
            </div>
            <p className="hint subtle mt-2">Gilt für diesen Browser.</p>
          </Panel>
        </div>
        <div className="span-7 stack">
          <Panel flush title="Meine Sitzungen">
            <Load q={sessions} what="Die Sitzungen konnten nicht geladen werden." rows={2} cols={3}>
              {(rows) => <DataTable label="Meine Sitzungen" columns={cols} rows={rows} rowKey={(s) => s.id} />}
            </Load>
          </Panel>
          {me && <Panel title="Rolle"><KV items={[['Rolle', ROLE_LABEL[me.role]], ['Darf', ROLES.find(([r]) => r === me.role)?.[1]]]} /></Panel>}
        </div>
      </div>
      <Confirm open={end != null} onClose={() => setEnd(null)} title="Sitzung beenden?" action="Beenden" danger onConfirm={() => run(() => api.del(`/auth/sessions/${end!.id}`), 'Sitzung beendet.', ['auth-sessions'])} affected={end ? [['Gerät', <Mono key="i">{end.ip ?? 'unbekannt'}</Mono>], ['Zuletzt gesehen', dateTime(end.last_seen_at)]] : undefined}>
        <p>Das Gerät wird sofort abgemeldet.</p>
      </Confirm>
    </>
  );
}
