import { useQuery } from '@tanstack/react-query';
import { Pin, PinOff, Play, RefreshCw, RotateCw, Search, Square } from 'lucide-react';
import { useMemo, useState } from 'react';
import { Link, useParams, useSearchParams } from 'react-router-dom';
import { Confirm } from '@/components/confirm';
import { LogStream, type StreamSource } from '@/components/logstream';
import { Empty, ErrorBox, KV, Load, Mono, Notice, PageHeader, Panel, SkeletonRows } from '@/components/parts';
import { Status, StatusGlyph, Tag } from '@/components/status';
import { DataTable, Two, type Column } from '@/components/table';
import { Button, Chip, Switch, Tabs } from '@/components/ui';
import { useAct, useRun } from '@/lib/act';
import { api } from '@/lib/api';
import { bytes, dateTime, int, sinceText } from '@/lib/format';
import { usePermissions, type Gate } from '@/lib/session';
import * as st from '@/lib/status';
import type { JournalEntry, JournalPage, ManagedUnit, UnitStatus, UnitSummary } from '@/lib/types';

type UnitAction = 'start' | 'stop' | 'restart' | 'reload';
const ACCESS_UNITS = /^(sshd?|opspulse(-agent)?|caddy|firewalld|ufw|nftables|systemd-networkd|NetworkManager)\.service$/;

const ACTION_CFG: Record<UnitAction, { q: string; text: string; verb: string; busy: string; done: string; danger: boolean }> = {
  start: { q: 'starten?', text: 'Die Unit wird gestartet.', verb: 'Starten', busy: 'Wird gestartet…', done: 'Unit gestartet.', danger: false },
  restart: { q: 'neu starten?', text: 'Die Unit wird gestoppt und sofort wieder gestartet. Offene Verbindungen brechen ab.', verb: 'Neu starten', busy: 'Wird neu gestartet…', done: 'Neustart ausgelöst.', danger: false },
  reload: { q: 'neu laden?', text: 'Die Unit liest ihre Konfiguration neu ein, ohne zu stoppen.', verb: 'Neu laden', busy: 'Wird neu geladen…', done: 'Unit neu geladen.', danger: false },
  stop: { q: 'stoppen?', text: 'Die Unit bleibt aus, bis sie jemand wieder startet oder der Host neu startet.', verb: 'Stoppen', busy: 'Wird gestoppt…', done: 'Unit gestoppt.', danger: true },
};

function UnitActionDialog({ target, user, onClose }: { target: { unit: string; action: UnitAction } | null; user: string; onClose: () => void }) {
  const run = useRun();
  if (!target) return null;
  const cfg = ACTION_CFG[target.action];
  const access = ACCESS_UNITS.test(target.unit) && target.action !== 'start';
  return (
    <Confirm
      open
      onClose={onClose}
      title={<><Mono>{target.unit}</Mono> {cfg.q}</>}
      action={cfg.verb}
      busyLabel={cfg.busy}
      danger={cfg.danger || access}
      typeName={access && target.action === 'stop' ? target.unit : undefined}
      onConfirm={() => run(() => api.post(`/systemd/units/${encodeURIComponent(target.unit)}/${target.action}`, {}, { user }), cfg.done, ['managed-units', 'unit', 'units'])}
    >
      <p>{cfg.text}</p>
      {access && <Notice kind="warn" className="!mb-0">An dieser Unit hängt der Zugang zum Host. Fällt sie aus, kommst du unter Umständen nur noch über die Konsole auf den Computer.</Notice>}
    </Confirm>
  );
}

function journalSource(units: string[], user: string, contains: string): StreamSource<JournalEntry> {
  const query = { units: units.join(','), user, contains };
  const toLine = (e: JournalEntry) => ({
    key: e.cursor,
    ts: e.timestamp,
    level: st.journalLevel(e.priority),
    text: (units.length === 1 ? '' : (e.unit ?? e.identifier ?? '') + ': ') + e.message,
    meta: [e.unit, e.identifier, e.pid ? 'PID ' + e.pid : null].filter(Boolean).join(', '),
  });
  return {
    url: api.url('/systemd/journal/stream', { ...query, limit: 300 }),
    event: 'entry',
    toLine,
    // Älteres: die letzten 500 Einträge bis zur ältesten gezeigten Zeile, mit denselben Filtern.
    older: async (oldest) => {
      const page = await api.get<JournalPage>('/systemd/journal', { ...query, until: oldest?.ts ?? undefined, limit: 500 });
      return { lines: page.entries.map(toLine), more: page.truncated };
    },
    // Lücke: alles nach dem letzten Cursor. Reicht die Obergrenze nicht, fehlt der Anfang der Lücke.
    fill: async (last) => {
      const page = await api.get<JournalPage>('/systemd/journal', { ...query, after_cursor: last.key, limit: 5000 });
      return { lines: page.entries.map(toLine), complete: !page.truncated };
    },
  };
}

export function UnitsPage() {
  const [sp, setSp] = useSearchParams();
  const tab = sp.get('tab') ?? 'pinned';
  const { gate, controlsOff } = usePermissions();
  const act = useAct();
  const run = useRun();
  const op = gate({ role: 'operator' });
  const managed = useQuery({ queryKey: ['managed-units'], queryFn: () => api.get<{ items: ManagedUnit[]; agent_error: string | null }>('/systemd/managed'), refetchInterval: 15_000 });
  const [target, setTarget] = useState<{ unit: string; action: UnitAction; user: string } | null>(null);
  const [unpin, setUnpin] = useState<ManagedUnit | null>(null);
  const [reload, setReload] = useState(false);

  const pinned = managed.data?.items ?? [];
  const cols: Column<ManagedUnit>[] = [
    { id: 'state', header: 'Zustand', cell: (u) => <Status st={st.unit(u.state?.active_state)} />, sort: (u) => st.rank[st.unit(u.state?.active_state).kind] },
    {
      id: 'name', header: 'Unit', sort: (u) => u.unit_name,
      cell: (u) => <Two mono top={u.unit_name} bottom={[u.display_name || u.state?.description, u.scope_user ? 'Benutzer ' + u.scope_user : null, u.state?.sub_state].filter(Boolean).join(', ')} />,
    },
    { id: 'file', header: 'Beim Start', hide: 'md', cell: (u) => u.state?.unit_file_state ?? '–' },
    {
      id: 'alert', header: 'Alert bei Ausfall', hide: 'sm',
      cell: (u) => <Switch label={`Alert bei Ausfall von ${u.unit_name}`} checked={u.alert_on_failed} gate={op} onChange={(v) => void act(() => api.put(`/systemd/managed/${u.id}`, { alert_on_failed: v }), v ? 'Alert bei Ausfall eingeschaltet.' : 'Alert bei Ausfall ausgeschaltet.', ['managed-units'])} />,
    },
    {
      id: 'act', header: 'Aktionen', srOnly: true, hide: 'sm',
      cell: (u) => {
        const g = gate({ role: 'operator', via: 'agent', unit: u.unit_name });
        const active = u.state?.active_state === 'active';
        return (
          <div className="row-actions">
            {!controlsOff && g.reason !== 'allowlist' && (active ? (
              <>
                <Button variant="ghost" iconOnly icon={RotateCw} label={`${u.unit_name} neu starten…`} gate={g} onClick={() => setTarget({ unit: u.unit_name, action: 'restart', user: u.scope_user })} />
                <Button variant="ghost" iconOnly icon={Square} label={`${u.unit_name} stoppen…`} gate={g} onClick={() => setTarget({ unit: u.unit_name, action: 'stop', user: u.scope_user })} />
              </>
            ) : (
              <Button variant="ghost" iconOnly icon={Play} label={`${u.unit_name} starten…`} gate={g} onClick={() => setTarget({ unit: u.unit_name, action: 'start', user: u.scope_user })} />
            ))}
            {!controlsOff && g.reason === 'allowlist' && <Tag>nicht freigegeben</Tag>}
            <Button variant="ghost" iconOnly icon={PinOff} label={`${u.unit_name} lösen…`} gate={op} onClick={() => setUnpin(u)} />
          </div>
        );
      },
    },
  ];

  return (
    <>
      <PageHeader
        title="Systemd"
        sub="Angeheftete Units hast du im Blick, mit Zustand, Steuerung und Journal."
        actions={<Button icon={RefreshCw} gate={gate({ role: 'admin', via: 'agent' })} onClick={() => setReload(true)}>daemon-reload…</Button>}
      />
      {controlsOff && <Notice kind="lock" title="Steuerbefehle sind abgeschaltet.">Starten, Stoppen und Neuladen sind gesperrt. Zustände und Journal siehst du weiter live.</Notice>}
      <Tabs label="Bereiche von Systemd" value={tab} onChange={(v) => setSp(v === 'pinned' ? {} : { tab: v }, { replace: true })} tabs={[{ id: 'pinned', label: 'Angeheftet', count: pinned.length }, { id: 'all', label: 'Alle Units' }, { id: 'journal', label: 'Journal' }]} />
      {tab === 'pinned' && (
        <>
          {managed.data?.agent_error && <Notice kind="warn" title="Der Agent liefert keine Zustände.">{managed.data.agent_error}</Notice>}
          <Panel flush>
            <Load q={managed} what="Die angehefteten Units konnten nicht geladen werden.">
              {() => (
                <DataTable
                  label="Angeheftete Units"
                  columns={cols}
                  rows={pinned}
                  rowKey={(u) => u.id}
                  href={(u) => '/units/' + encodeURIComponent(u.unit_name) + (u.scope_user ? '?user=' + encodeURIComponent(u.scope_user) : '')}
                  empty={<Empty title="Noch keine Unit angeheftet." action={<Button onClick={() => setSp({ tab: 'all' })}>Units ansehen</Button>}>Hefte die Dienste an, die du im Blick behalten willst. Fällt einer aus, löst OpsPulse einen Alert aus.</Empty>}
                />
              )}
            </Load>
          </Panel>
        </>
      )}
      {tab === 'all' && <AllUnits pinned={pinned} op={op} />}
      {tab === 'journal' && <JournalTab />}
      <UnitActionDialog target={target} user={target?.user ?? ''} onClose={() => setTarget(null)} />
      <Confirm open={unpin != null} onClose={() => setUnpin(null)} title={<><Mono>{unpin?.unit_name}</Mono> lösen?</>} action="Lösen" onConfirm={() => run(() => api.del(`/systemd/managed/${unpin!.id}`), 'Unit gelöst.', ['managed-units'])}>
        <p>Die Unit läuft unverändert weiter. Sie verschwindet nur aus dieser Liste, und ihr Ausfall löst keinen Alert mehr aus.</p>
      </Confirm>
      <Confirm open={reload} onClose={() => setReload(false)} title="systemd neu laden?" action="Neu laden" onConfirm={() => run(() => api.post('/systemd/daemon-reload'), 'systemd hat seine Unit-Dateien neu eingelesen.', ['managed-units', 'units'])}>
        <p><code>daemon-reload</code> liest alle Unit-Dateien neu ein. Laufende Dienste werden dadurch nicht neu gestartet.</p>
      </Confirm>
    </>
  );
}

function AllUnits({ pinned, op }: { pinned: ManagedUnit[]; op: Gate }) {
  const act = useAct();
  const [search, setSearch] = useState('');
  const [state, setState] = useState<'all' | 'active' | 'failed' | 'inactive'>('all');
  const [kind, setKind] = useState('service');
  const q = useQuery({ queryKey: ['units', kind], queryFn: () => api.get<UnitSummary[]>('/systemd/units', { kinds: kind }), staleTime: 15_000 });
  const pinnedNames = useMemo(() => new Set(pinned.filter((p) => !p.scope_user).map((p) => p.unit_name)), [pinned]);
  const rows = useMemo(() => {
    const n = search.trim().toLowerCase();
    return (q.data ?? [])
      .filter((u) => state === 'all' || (state === 'inactive' ? u.active_state !== 'active' && u.active_state !== 'failed' : u.active_state === state))
      .filter((u) => !n || u.name.toLowerCase().includes(n) || u.description.toLowerCase().includes(n))
      .sort((a, b) => st.rank[st.unit(a.active_state).kind] - st.rank[st.unit(b.active_state).kind] || a.name.localeCompare(b.name));
  }, [q.data, search, state]);
  const count = (f: (u: UnitSummary) => boolean) => (q.data ?? []).filter(f).length;

  const cols: Column<UnitSummary>[] = [
    { id: 'state', header: 'Zustand', cell: (u) => <Status st={st.unit(u.active_state)} />, sort: (u) => st.rank[st.unit(u.active_state).kind] },
    { id: 'name', header: 'Unit', cell: (u) => <Two mono top={u.name} bottom={u.description} />, sort: (u) => u.name },
    { id: 'sub', header: 'Unterzustand', hide: 'md', cell: (u) => u.sub_state },
    { id: 'file', header: 'Beim Start', hide: 'lg', cell: (u) => u.unit_file_state ?? '–' },
    {
      id: 'pin', header: 'Anheften', srOnly: true, hide: 'sm',
      cell: (u) =>
        pinnedNames.has(u.name) ? (
          <Tag>angeheftet</Tag>
        ) : (
          <div className="row-actions">
            <Button variant="ghost" iconOnly icon={Pin} label={`${u.name} anheften`} gate={op} onClick={() => void act(() => api.post('/systemd/managed', { unit_name: u.name }), `${u.name} angeheftet.`, ['managed-units'])} />
          </div>
        ),
    },
  ];
  return (
    <>
      <div className="toolbar">
        <div className="chips" role="group" aria-label="Nach Zustand filtern">
          <Chip pressed={state === 'all'} onClick={() => setState('all')} count={q.data?.length}>Alle</Chip>
          <Chip pressed={state === 'active'} onClick={() => setState('active')} count={count((u) => u.active_state === 'active')}><StatusGlyph kind="ok" />Aktiv</Chip>
          <Chip pressed={state === 'failed'} onClick={() => setState('failed')} count={count((u) => u.active_state === 'failed')}><StatusGlyph kind="crit" />Fehlgeschlagen</Chip>
          <Chip pressed={state === 'inactive'} onClick={() => setState('inactive')}><StatusGlyph kind="unknown" />Inaktiv</Chip>
        </div>
        <select className="select" style={{ width: 'auto' }} aria-label="Art der Unit" value={kind} onChange={(e) => setKind(e.target.value)}>
          <option value="service">Dienste</option>
          <option value="timer">Timer</option>
          <option value="socket">Sockets</option>
          <option value="service,timer,socket,mount,target">Alle Arten</option>
        </select>
        <div className="input-icon grow">
          <Search className="i" />
          <input className="input" type="search" placeholder="Name oder Beschreibung" aria-label="Units suchen" value={search} onChange={(e) => setSearch(e.target.value)} />
        </div>
      </div>
      <Panel flush>
        <Load q={q} what="Die Units konnten nicht geladen werden." rows={10}>
          {() => <DataTable label="Alle Units" columns={cols} rows={rows} rowKey={(u) => u.name} href={(u) => '/units/' + encodeURIComponent(u.name)} empty={<Empty title="Keine Unit passt zum Filter." />} />}
        </Load>
      </Panel>
    </>
  );
}

function JournalTab() {
  const [units, setUnits] = useState('');
  const [contains, setContains] = useState('');
  const [applied, setApplied] = useState({ units: '', contains: '' });
  const source = useMemo(() => journalSource(applied.units.split(/[\s,]+/).filter(Boolean), '', applied.contains), [applied]);
  return (
    <>
      <form className="toolbar" onSubmit={(e) => { e.preventDefault(); setApplied({ units, contains }); }}>
        <input className="input mono grow" placeholder="Units, mit Komma getrennt (leer: alle)" aria-label="Units" value={units} onChange={(e) => setUnits(e.target.value)} />
        <input className="input grow" placeholder="Text, der vorkommen muss" aria-label="Enthält" value={contains} onChange={(e) => setContains(e.target.value)} />
        <Button type="submit">Anwenden</Button>
      </form>
      <LogStream source={source} label="Journal" footer={'Quelle: Journal' + (applied.units ? ' von ' + applied.units : ' aller Units')} />
    </>
  );
}

export function UnitPage() {
  const { name = '' } = useParams();
  const [sp] = useSearchParams();
  const user = sp.get('user') ?? '';
  const { gate, controlsOff } = usePermissions();
  const act = useAct();
  const g = gate({ role: 'operator', via: 'agent', unit: name });
  const [target, setTarget] = useState<{ unit: string; action: UnitAction } | null>(null);
  const q = useQuery({ queryKey: ['unit', name, user], queryFn: () => api.get<UnitStatus>('/systemd/units/' + encodeURIComponent(name), { user }), refetchInterval: 10_000 });
  const managed = useQuery({ queryKey: ['managed-units'], queryFn: () => api.get<{ items: ManagedUnit[] }>('/systemd/managed') });
  const pin = managed.data?.items.find((m) => m.unit_name === name && m.scope_user === user);
  const source = useMemo(() => journalSource([name], user, ''), [name, user]);

  const crumbs = [{ to: '/units', label: 'Systemd' }, { label: name }];
  if (q.error && !q.data) return <><PageHeader crumbs={crumbs} title={<Mono>{name}</Mono>} /><ErrorBox error={q.error} retry={() => void q.refetch()} what="Die Unit konnte nicht geladen werden." /></>;
  if (!q.data) return <SkeletonRows rows={8} cols={3} />;
  const u = q.data;
  const s = st.unit(u.summary.active_state, u.summary.sub_state);
  const active = u.summary.active_state === 'active';

  return (
    <>
      <PageHeader
        crumbs={crumbs}
        title={<><Mono>{name}</Mono><span style={{ fontSize: 'var(--text-base)', fontWeight: 'var(--font-weight-regular)' }}><Status st={s} /></span></>}
        sub={<>{u.summary.description}{u.active_enter_timestamp && active ? <>. Aktiv {sinceText(u.active_enter_timestamp)}.</> : '.'}</>}
        actions={
          <>
            {active ? (
              <>
                <Button icon={RotateCw} gate={g} onClick={() => setTarget({ unit: name, action: 'restart' })}>Neu starten…</Button>
                <Button icon={RefreshCw} gate={g} onClick={() => setTarget({ unit: name, action: 'reload' })}>Neu laden…</Button>
                <Button icon={Square} gate={g} onClick={() => setTarget({ unit: name, action: 'stop' })}>Stoppen…</Button>
              </>
            ) : (
              <Button icon={Play} gate={g} onClick={() => setTarget({ unit: name, action: 'start' })}>Starten…</Button>
            )}
            {!pin && <Button icon={Pin} gate={gate({ role: 'operator' })} onClick={() => void act(() => api.post('/systemd/managed', { unit_name: name, user: user || undefined }), 'Unit angeheftet.', ['managed-units'])}>Anheften</Button>}
          </>
        }
      />
      {controlsOff ? (
        <Notice kind="lock" title="Steuerbefehle sind abgeschaltet.">Du siehst Zustand und Journal, kannst die Unit aber nicht schalten.</Notice>
      ) : g.reason === 'allowlist' ? (
        <Notice kind="lock" title="Diese Unit steht nicht auf der Allowlist des Agents.">Du kannst sie ansehen und anheften. Schalten lässt sie sich erst, wenn sie in der Konfiguration des Agents freigegeben ist.</Notice>
      ) : null}
      <div className="grid">
        <div className="span-8 stack">
          <LogStream source={source} label={'Journal von ' + name} footer={'Quelle: Journal von ' + name} />
        </div>
        <aside className="span-4 stack" aria-label="Eckdaten">
          <Panel title="Eckdaten">
            <KV
              items={[
                ['Zustand', `${u.summary.active_state} (${u.summary.sub_state})`],
                ['Geladen', u.summary.load_state],
                ['Beim Start', u.summary.unit_file_state ?? '–'],
                ['Aktiv seit', dateTime(u.active_enter_timestamp)],
                ['Haupt-PID', u.main_pid ? <Mono>{u.main_pid}</Mono> : '–'],
                ['Speicher', bytes(u.memory_current_bytes)],
                ['Tasks', u.tasks_current != null ? int(u.tasks_current) : '–'],
                ['Neustarts', u.restart_count != null ? int(u.restart_count) : '–'],
                ['Ergebnis', u.result ?? '–'],
                ['Datei', u.fragment_path ? <Mono>{u.fragment_path}</Mono> : '–'],
                ...(u.source_path ? [['Quadlet', <Link key="q" to="/quadlets" className="mono">{u.source_path}</Link>] as [string, React.ReactNode]] : []),
                ...(u.timer ? ([['Nächster Lauf', dateTime(u.timer.next_elapse)], ['Letzter Lauf', dateTime(u.timer.last_trigger)], ['Startet', u.timer.triggers_unit ?? '–']] as [string, React.ReactNode][]) : []),
              ]}
            />
          </Panel>
          {pin && <Panel title="Angeheftet"><p className="muted">{pin.alert_on_failed ? 'Fällt diese Unit aus, löst OpsPulse einen Alert aus.' : 'Diese Unit ist angeheftet, löst aber keinen Alert aus.'}</p></Panel>}
        </aside>
      </div>
      <UnitActionDialog target={target} user={user} onClose={() => setTarget(null)} />
    </>
  );
}
