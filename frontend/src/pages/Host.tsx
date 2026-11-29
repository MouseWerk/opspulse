import { useQuery } from '@tanstack/react-query';
import { RefreshCw, Search } from 'lucide-react';
import { Fragment, useMemo, useState } from 'react';
import { Link } from 'react-router-dom';
import { TimeSeriesChart } from '@/components/chart';
import { CopyLine, Empty, ErrorBox, GoodEmpty, Load, Mono, Notice, PageHeader, Panel, Rel } from '@/components/parts';
import { Meter, Status, Tag } from '@/components/status';
import { DataTable, Two, type Column } from '@/components/table';
import { Button, Check, Chip, Modal } from '@/components/ui';
import { useRun } from '@/lib/act';
import { api, errorText } from '@/lib/api';
import { bytes, dec1, dec2, int, NBSP, percent, plural } from '@/lib/format';
import { usePermissions } from '@/lib/session';
import type { DiskUsage, FirewallReport, HostMetrics, ListeningPort, MetricsHistory, PendingUpdate, RebootStatus, Settings, UpdateReport } from '@/lib/types';

const RANGES: [number, string][] = [[1, '1 Std.'], [6, '6 Std.'], [24, '24 Std.'], [168, '7 Tage']];
const pct = (v: number) => int(v) + NBSP + '%';
const gib = (v: number) => dec1(v) + NBSP + 'GiB';

export function TelemetryPage() {
  const { agentUp } = usePermissions();
  const [hours, setHours] = useState(6);
  const m = useQuery<HostMetrics>({ queryKey: ['host-metrics'], queryFn: () => api.get<HostMetrics>('/host/metrics'), staleTime: 60_000, enabled: agentUp });
  const h = useQuery({ queryKey: ['metrics-history', hours], queryFn: () => api.get<MetricsHistory>('/host/metrics/history', { hours }), refetchInterval: 60_000 });
  const settings = useQuery({ queryKey: ['settings'], queryFn: () => api.get<Settings>('/settings'), staleTime: 300_000, retry: false });
  const warnAt = settings.data?.disk_warn_percent ?? 80;
  const critAt = settings.data?.disk_critical_percent ?? 92;
  const pts = useMemo(() => h.data?.points ?? [], [h.data]);
  const t = (s: string) => new Date(s).getTime();
  const cpu = useMemo(() => [{ name: 'CPU', data: pts.map((p): [number, number] => [t(p.t), p.cpu]) }], [pts]);
  const load = useMemo(() => [{ name: 'Load 1', data: pts.map((p): [number, number] => [t(p.t), p.load1]) }], [pts]);
  const mem = useMemo(
    () => [
      { name: 'Belegt', data: pts.map((p): [number, number] => [t(p.t), p.mem_used / 2 ** 30]) },
      { name: 'Swap', data: pts.map((p): [number, number] => [t(p.t), p.swap_used / 2 ** 30]), dashed: true },
    ],
    [pts],
  );
  const memMax = pts[0] ? Math.ceil(pts[0].mem_total / 2 ** 30) : undefined;
  const cur = m.data;

  const diskCols: Column<DiskUsage>[] = [
    { id: 'mount', header: 'Mount', cell: (d) => <Two mono top={d.mount_point} bottom={d.device + ', ' + d.fs_type} />, sort: (d) => d.mount_point },
    { id: 'used', header: 'Belegt', num: true, cell: (d) => bytes(d.total_bytes - d.available_bytes), hide: 'sm' },
    { id: 'free', header: 'Frei', num: true, cell: (d) => bytes(d.available_bytes), sort: (d) => d.available_bytes },
    {
      id: 'pct', header: 'Anteil', num: true, sort: (d) => (d.total_bytes ? 1 - d.available_bytes / d.total_bytes : 0),
      cell: (d) => {
        const p = d.total_bytes ? ((d.total_bytes - d.available_bytes) / d.total_bytes) * 100 : 0;
        return <div className="cellbar">{pct(p)}<Meter value={p} warn={warnAt} crit={critAt} label={'Belegung ' + d.mount_point} /></div>;
      },
    },
    { id: 'ro', header: 'Hinweis', hide: 'md', cell: (d) => (d.read_only ? <Tag kind="warn">nur lesend eingehängt</Tag> : null) },
  ];
  const nets = useMemo(() => (cur?.network ?? []).filter((n) => !/^(veth|br-|docker|lo$|cni|podman)/.test(n.interface)), [cur]);

  return (
    <>
      <PageHeader
        title="Telemetrie"
        sub={cur ? <>CPU {percent(cur.cpu.usage_percent)}, Load {dec2(cur.cpu.load_average.one)}, Arbeitsspeicher {bytes(cur.memory.used_bytes)} von {bytes(cur.memory.total_bytes)}. Stand <Rel at={cur.collected_at} />.</> : 'Auslastung dieses Hosts.'}
        actions={
          <div className="chips" role="group" aria-label="Zeitraum">
            {RANGES.map(([v, l]) => <Chip key={v} pressed={hours === v} onClick={() => setHours(v)}>{l}</Chip>)}
          </div>
        }
      />
      {!agentUp && <Notice kind="crit" title="Der Agent antwortet nicht.">Aktuelle Werte fehlen. Der Verlauf zeigt, was bis zur Trennung gemessen wurde.</Notice>}
      {m.error && agentUp ? <ErrorBox error={m.error} retry={() => void m.refetch()} what="Die Messwerte konnten nicht geladen werden." /> : null}
      <div className="grid">
        <Panel className="span-12" flush title="Platten" aside={<span className="subtle">Schwellen {warnAt}{NBSP}% und {critAt}{NBSP}%</span>}>
          {cur ? <DataTable label="Platten je Mount" columns={diskCols} rows={cur.disks} rowKey={(d) => d.mount_point} /> : <p className="muted p-4">Keine aktuellen Werte.</p>}
        </Panel>
        <Panel className="span-6" title="CPU" aside={cur && <span className="subtle">{cur.cpu.logical_cores} Kerne</span>}>
          <TimeSeriesChart series={cpu} max={100} unit={pct} label="CPU-Auslastung im Zeitraum" spanHours={hours} />
          {cur && (
            <>
              <div className="label mt-3 mb-1">Je Kern, jetzt</div>
              <div className="cores" role="img" aria-label={'Auslastung je Kern: ' + cur.cpu.per_core_percent.map((v) => int(v) + ' %').join(', ')}>
                {cur.cpu.per_core_percent.map((v, i) => <i key={i} style={{ height: Math.max(3, v) + '%' }} title={`Kern ${i}: ${int(v)} %`} />)}
              </div>
            </>
          )}
        </Panel>
        <Panel className="span-6" title="Arbeitsspeicher" aside={cur && <span className="subtle">Swap {bytes(cur.memory.swap_used_bytes)} von {bytes(cur.memory.swap_total_bytes)}</span>}>
          <TimeSeriesChart series={mem} max={memMax} unit={gib} label="Arbeitsspeicher und Swap im Zeitraum" spanHours={hours} />
          <p className="subtle mt-3">Durchgezogen: belegter Arbeitsspeicher. Gestrichelt: Swap.</p>
        </Panel>
        <Panel className="span-6" title="Load" aside={cur && <span className="subtle mono">{dec2(cur.cpu.load_average.one)} {dec2(cur.cpu.load_average.five)} {dec2(cur.cpu.load_average.fifteen)}</span>}>
          <TimeSeriesChart small series={load} unit={(v) => dec1(v)} thresholds={cur ? [{ value: cur.cpu.logical_cores, label: cur.cpu.logical_cores + ' Kerne' }] : undefined} label="Load im Zeitraum" spanHours={hours} />
        </Panel>
        <Panel className="span-6" flush title="Netz" aside={<span className="subtle">seit dem Start, ohne Container-Brücken</span>}>
          <div className="tbl-wrap">
            <table className="tbl">
              <thead><tr><th>Schnittstelle</th><th className="num">Empfangen</th><th className="num">Gesendet</th></tr></thead>
              <tbody>
                {nets.map((n) => (
                  <tr key={n.interface}><td className="mono">{n.interface}</td><td className="num">{bytes(n.rx_bytes_total)}</td><td className="num">{bytes(n.tx_bytes_total)}</td></tr>
                ))}
                {nets.length === 0 && <tr><td colSpan={3} className="muted">Keine Schnittstelle gemeldet.</td></tr>}
              </tbody>
            </table>
          </div>
        </Panel>
      </div>
      {h.data && pts.length < 2 && <p className="subtle mt-3">Für diesen Zeitraum gibt es noch zu wenige Messpunkte. OpsPulse sammelt seit dem Start des Servers.</p>}
    </>
  );
}

function openToAll(addr: string) {
  return addr === '0.0.0.0' || addr === '::' || addr === '*';
}
function isLocal(addr: string) {
  return addr.startsWith('127.') || addr === '::1';
}

export function PortsPage() {
  const [search, setSearch] = useState('');
  const [f, setF] = useState<'all' | 'tcp' | 'udp' | 'open'>('all');
  const q = useQuery({ queryKey: ['ports'], queryFn: () => api.get<ListeningPort[]>('/host/ports'), refetchInterval: 30_000 });
  const fw = useQuery({ queryKey: ['firewall'], queryFn: () => api.get<FirewallReport>('/host/firewall'), staleTime: 300_000, retry: false });

  // Abgleich mit ufw: Ports, die auf allen Schnittstellen lauschen, aber keine Regel haben.
  const ufwAllowed = useMemo(() => {
    const d = fw.data?.backends.find((b) => b.backend === 'ufw' && b.active)?.detail;
    if (!d || d.backend !== 'ufw') return null;
    const set = new Set<string>();
    for (const r of d.rules) {
      if (!/ALLOW/.test(r.action)) continue;
      const m = /^(\d+)(?::(\d+))?(?:\/(tcp|udp))?/.exec(r.to);
      if (!m) continue;
      const a = Number(m[1]);
      const b = m[2] ? Number(m[2]) : a;
      for (let p = a; p <= b && p - a < 2000; p++) for (const proto of m[3] ? [m[3]] : ['tcp', 'udp']) set.add(proto + ':' + p);
    }
    return set;
  }, [fw.data]);

  const rows = useMemo(() => {
    const n = search.trim().toLowerCase();
    return (q.data ?? [])
      .filter((p) => (f === 'tcp' || f === 'udp' ? p.protocol === f : f === 'open' ? openToAll(p.address) : true))
      .filter((p) => !n || String(p.port).includes(n) || (p.process?.name ?? '').toLowerCase().includes(n) || (p.process?.unit ?? '').toLowerCase().includes(n) || p.address.includes(n))
      .sort((a, b) => a.port - b.port || a.address.localeCompare(b.address));
  }, [q.data, search, f]);

  const cols: Column<ListeningPort>[] = [
    { id: 'port', header: 'Port', num: true, cell: (p) => <span>{p.port}<span className="subtle">/{p.protocol}</span></span>, sort: (p) => p.port },
    {
      id: 'addr', header: 'Adresse', sort: (p) => p.address,
      cell: (p) => (
        <div className="two">
          <span className="mono">{p.address}</span>
          {openToAll(p.address) ? <small>alle Schnittstellen{ufwAllowed && !ufwAllowed.has(p.protocol + ':' + p.port) ? ', keine ufw-Regel' : ''}</small> : isLocal(p.address) ? <small>nur lokal</small> : null}
        </div>
      ),
    },
    { id: 'proc', header: 'Prozess', cell: (p) => (p.process ? <Two mono top={p.process.name} bottom={'PID ' + p.process.pid + (p.process.user ? ', ' + p.process.user : '')} /> : <span className="subtle">unbekannt</span>), sort: (p) => p.process?.name },
    { id: 'unit', header: 'Unit', hide: 'lg', cell: (p) => (p.process?.unit ? <Link className="mono" to={'/units/' + encodeURIComponent(p.process.unit)}>{p.process.unit}</Link> : <span className="subtle">–</span>), sort: (p) => p.process?.unit },
  ];
  const all = q.data ?? [];
  return (
    <>
      <PageHeader title="Ports" sub={<>Was auf diesem Host lauscht, mit dem Prozess dahinter. {all.length > 0 && <>{int(all.length)} Einträge, {int(all.filter((p) => openToAll(p.address)).length)} davon auf allen Schnittstellen.</>}</>} />
      <div className="toolbar">
        <div className="chips" role="group" aria-label="Filter">
          <Chip pressed={f === 'all'} onClick={() => setF('all')} count={all.length}>Alle</Chip>
          <Chip pressed={f === 'open'} onClick={() => setF('open')} count={all.filter((p) => openToAll(p.address)).length}>Alle Schnittstellen</Chip>
          <Chip pressed={f === 'tcp'} onClick={() => setF('tcp')}>TCP</Chip>
          <Chip pressed={f === 'udp'} onClick={() => setF('udp')}>UDP</Chip>
        </div>
        <div className="input-icon grow"><Search className="i" /><input className="input" type="search" placeholder="Port, Prozess oder Unit" aria-label="Ports suchen" value={search} onChange={(e) => setSearch(e.target.value)} /></div>
      </div>
      <Panel flush>
        <Load q={q} what="Die Ports konnten nicht geladen werden." rows={10}>
          {() => <DataTable label="Offene Ports" columns={cols} rows={rows} rowKey={(p) => `${p.protocol}-${p.address}-${p.port}-${p.process?.pid ?? 0}`} empty={<Empty title="Kein Port passt zum Filter." />} />}
        </Load>
      </Panel>
      <p className="subtle mt-3">Ports von Containern, die an <Mono>0.0.0.0</Mono> gebunden sind, gehen an der Host-Firewall vorbei. Prüfe sie besonders.</p>
    </>
  );
}

function reasonText(r: RebootStatus['reasons'][number]): string {
  if (r.kind === 'newer_kernel') return `Kernel ${r.installed} ist installiert, es läuft ${r.running}.`;
  if (r.kind === 'core_packages_updated') return `Diese Pakete brauchen einen Neustart: ${r.packages.join(', ')}.`;
  return 'Das System verlangt einen Neustart (reboot-required).';
}

export function UpdatesPage() {
  const { gate, agentUp } = usePermissions();
  const run = useRun();
  const q = useQuery({ queryKey: ['updates'], queryFn: () => api.get<UpdateReport | null>('/host/updates') });
  const [ask, setAsk] = useState(false);
  const [refresh, setRefresh] = useState(false);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [only, setOnly] = useState(false);
  const r = q.data;
  const rows = (r?.updates ?? []).filter((u) => !only || u.security).sort((a, b) => Number(b.security) - Number(a.security) || a.name.localeCompare(b.name));

  const check = async () => {
    setBusy(true);
    setErr(null);
    try {
      await run(() => api.post('/host/updates/check', { refresh_metadata: refresh }), 'Updates geprüft.', ['updates', 'overview']);
      setAsk(false);
    } catch (e) {
      setErr(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  const cols: Column<PendingUpdate>[] = [
    { id: 'name', header: 'Paket', cell: (u) => <Two mono top={u.name} bottom={u.arch} />, sort: (u) => u.name },
    { id: 'inst', header: 'Installiert', hide: 'md', cell: (u) => <Mono>{u.installed_version ?? '–'}</Mono> },
    { id: 'avail', header: 'Verfügbar', cell: (u) => <Mono>{u.available_version}</Mono> },
    { id: 'repo', header: 'Quelle', hide: 'lg', cell: (u) => u.repository ?? '–' },
    { id: 'sec', header: 'Sicherheit', cell: (u) => (u.security ? <Status st={{ kind: 'warn', label: u.severity ?? 'ja' }} /> : <span className="subtle">nein</span>), sort: (u) => Number(u.security) },
  ];
  const cmd = r?.manager === 'dnf' ? 'dnf upgrade --security' : 'apt update && apt upgrade';

  return (
    <>
      <PageHeader
        title="Updates"
        sub={r ? <>{r.updates.length === 0 ? 'Alles aktuell' : plural(r.updates.length, 'Paket offen', 'Pakete offen')}{r.security_count > 0 ? `, davon ${r.security_count} Sicherheit` : ''}. Geprüft <Rel at={r.checked_at} /> mit <Mono>{r.manager}</Mono>.</> : 'Offene Pakete und ob der Host einen Neustart braucht.'}
        actions={<Button icon={RefreshCw} gate={gate({ role: 'operator' })} disabled={!agentUp} onClick={() => { setErr(null); setAsk(true); }}>Jetzt prüfen…</Button>}
      />
      {/* Neuer Schlüssel, sobald die Daten da sind: Hinweis, Filter und Tabelle erscheinen zusammen
          als neue Elemente, statt die schon gezeichnete Tafel nach unten zu schieben. */}
      <Fragment key={q.isPending ? 'wait' : 'data'}>
      {q.error ? <ErrorBox error={q.error} retry={() => void q.refetch()} what="Der Update-Stand konnte nicht geladen werden." /> : null}
      {r?.reboot.required && (
        <Notice kind="warn" title="Neustart nötig.">
          {r.reboot.reasons.map(reasonText).join(' ')}
        </Notice>
      )}
      {r && r.updates.length > 0 && (
        <div className="toolbar">
          <div className="chips" role="group" aria-label="Filter">
            <Chip pressed={!only} onClick={() => setOnly(false)} count={r.updates.length}>Alle</Chip>
            <Chip pressed={only} onClick={() => setOnly(true)} count={r.security_count}>Sicherheit</Chip>
          </div>
        </div>
      )}
      <Panel flush>
        <Load q={q} what="Der Update-Stand konnte nicht geladen werden.">
          {(d) =>
            d == null ? (
              <Empty title="Noch nicht geprüft.">OpsPulse prüft regelmäßig von selbst. Du kannst die erste Prüfung auch jetzt anstoßen.</Empty>
            ) : (
              <DataTable label="Offene Pakete" columns={cols} rows={rows} rowKey={(u) => u.name + (u.arch ?? '')} empty={<GoodEmpty>Keine offenen Pakete.</GoodEmpty>} />
            )
          }
        </Load>
      </Panel>
      {r && r.updates.length > 0 && (
        <div className="mt-4 stack" style={{ maxWidth: '40rem' }}>
          <p className="muted">OpsPulse installiert nichts und startet den Host nicht neu. Auf dem Host:</p>
          <CopyLine text={cmd} label="Befehl kopieren" />
        </div>
      )}
      </Fragment>
      <Modal
        open={ask}
        onClose={() => !busy && setAsk(false)}
        title="Updates jetzt prüfen?"
        footer={<><Button onClick={() => setAsk(false)} disabled={busy}>Abbrechen</Button><Button variant="primary" busy={busy} onClick={() => void check()}>{busy ? 'Wird geprüft…' : 'Prüfen'}</Button></>}
      >
        <p>Der Agent fragt den Paketmanager nach offenen Paketen. Es wird nichts installiert.</p>
        <Check label="Paketlisten vorher aktualisieren (dauert länger, braucht Netz)" checked={refresh} onChange={setRefresh} />
        {err && <Notice kind="crit" className="!mb-0">{err}</Notice>}
      </Modal>
    </>
  );
}
