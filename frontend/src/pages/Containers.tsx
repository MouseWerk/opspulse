import { useQuery } from '@tanstack/react-query';
import { Play, RotateCw, Search, Square } from 'lucide-react';
import { useMemo, useState } from 'react';
import { Link, useSearchParams } from 'react-router-dom';
import { Confirm } from '@/components/confirm';
import { Empty, ErrorBox, Mono, Notice, PageHeader, Panel, SkeletonRows } from '@/components/parts';
import { Meter, Status, StatusGlyph } from '@/components/status';
import { DataTable, type Column } from '@/components/table';
import { Button, Chip } from '@/components/ui';
import { useAct, useRun } from '@/lib/act';
import { api } from '@/lib/api';
import { bytes, duration, int, NBSP, shortHash } from '@/lib/format';
import { usePermissions } from '@/lib/session';
import * as st from '@/lib/status';
import type { ContainerInfo, ContainerList, ProxyRoute } from '@/lib/types';

export type ContainerAction = 'start' | 'stop' | 'restart';

/** Starten ist folgenlos und läuft ohne Rückfrage. Stoppen und Neustarten fragen nach. */
export function startContainer(act: ReturnType<typeof useAct>, c: ContainerInfo) {
  return act(() => api.post(`/containers/${encodeURIComponent(c.id)}/start`), `${c.name} wird gestartet.`, ['containers', 'container', 'overview']);
}

export function portsText(c: ContainerInfo): string[] {
  const seen = new Set<string>();
  for (const p of c.ports) {
    if (!p.host_port) continue;
    const ip = p.host_ip === '::' ? '' : p.host_ip;
    if (p.host_ip === '::' && c.ports.some((o) => o.host_ip === '0.0.0.0' && o.host_port === p.host_port)) continue;
    seen.add(`${ip ? ip + ':' : '[::]:'}${p.host_port}→${p.container_port}`);
  }
  return [...seen];
}

/** Bestätigungsdialog für Start, Stopp und Neustart eines Containers, mit den betroffenen Routen. */
export function ContainerActionDialog({ target, onClose }: { target: { c: ContainerInfo; action: ContainerAction } | null; onClose: () => void }) {
  const run = useRun();
  const routes = useQuery({ queryKey: ['caddy-routes'], queryFn: () => api.get<ProxyRoute[]>('/caddy/routes'), enabled: target != null, staleTime: 60_000, retry: false });
  if (!target) return null;
  const { c, action } = target;
  const hit = (routes.data ?? []).filter((r) => r.source_container === c.name && r.enabled).map((r) => r.domain);
  const affected: [string, React.ReactNode][] = [];
  if (c.systemd_unit) affected.push(['Unit', <Mono key="u">{c.systemd_unit}</Mono>]);
  affected.push(['Betroffen', hit.length ? <><Mono>{hit.join(', ')}</Mono> {action === 'stop' ? 'antwortet dann mit 502' : 'ist kurz nicht erreichbar'}</> : 'keine Proxy-Route aus OpsPulse']);
  const cfg = {
    restart: { title: 'neu starten?', text: 'Der Container wird gestoppt und sofort wieder gestartet. Offene Verbindungen brechen ab.', verb: 'Neu starten', busy: 'Wird neu gestartet…', done: 'Neustart ausgelöst.', danger: false },
    stop: { title: 'stoppen?', text: 'Der Container bleibt aus, bis ihn jemand wieder startet.', verb: 'Stoppen', busy: 'Wird gestoppt…', done: 'Container gestoppt.', danger: true },
    start: { title: 'starten?', text: 'Der Container wird gestartet.', verb: 'Starten', busy: 'Wird gestartet…', done: 'Container gestartet.', danger: false },
  }[action];
  return (
    <Confirm
      open
      onClose={onClose}
      title={<><Mono>{c.name}</Mono> {cfg.title}</>}
      action={cfg.verb}
      busyLabel={cfg.busy}
      danger={cfg.danger}
      affected={affected}
      onConfirm={() => run(() => api.post(`/containers/${encodeURIComponent(c.id)}/${action}`), cfg.done, ['containers', 'container', 'overview'])}
    >
      <p>{cfg.text}</p>
    </Confirm>
  );
}

export function useContainers() {
  return useQuery({
    queryKey: ['containers'],
    queryFn: () => api.get<ContainerList>('/containers'),
    // Solange die erste Abfrage des Servers läuft, öfter nachfragen.
    refetchInterval: (q) => (q.state.data && q.state.data.refreshed_at == null ? 3000 : 15_000),
  });
}

type FilterId = 'all' | 'running' | 'zombie' | 'stopped';

export function ContainersPage() {
  const [sp, setSp] = useSearchParams();
  const filter = (sp.get('filter') as FilterId | null) ?? 'all';
  const search = sp.get('q') ?? '';
  const { gate, readOnly } = usePermissions();
  const ctl = gate({ role: 'operator', via: 'container' });
  const q = useContainers();
  const act = useAct();
  const [target, setTarget] = useState<{ c: ContainerInfo; action: ContainerAction } | null>(null);

  const set = (k: string, v: string) => {
    const n = new URLSearchParams(sp);
    if (v && v !== 'all') n.set(k, v);
    else n.delete(k);
    setSp(n, { replace: true });
  };

  const all = useMemo(() => q.data?.containers ?? [], [q.data]);
  const counts = useMemo(
    () => ({
      all: all.length,
      running: all.filter((c) => c.state === 'running' && !c.zombie).length,
      zombie: all.filter((c) => c.zombie).length,
      stopped: all.filter((c) => c.state !== 'running' && !c.zombie).length,
    }),
    [all],
  );
  const rows = useMemo(() => {
    const needle = search.trim().toLowerCase();
    return all
      .filter((c) => (filter === 'running' ? c.state === 'running' && !c.zombie : filter === 'zombie' ? Boolean(c.zombie) : filter === 'stopped' ? c.state !== 'running' && !c.zombie : true))
      .filter((c) => !needle || c.name.toLowerCase().includes(needle) || c.image.toLowerCase().includes(needle) || c.ports.some((p) => String(p.host_port).includes(needle)))
      .sort((a, b) => st.rank[st.container(a).kind] - st.rank[st.container(b).kind] || a.name.localeCompare(b.name));
  }, [all, filter, search]);

  const cols: Column<ContainerInfo>[] = [
    { id: 'state', header: 'Zustand', cell: (c) => <Status st={st.container(c)} />, sort: (c) => st.rank[st.container(c).kind] },
    {
      id: 'name', header: 'Name', sort: (c) => c.name,
      cell: (c) => (
        <div className="two">
          <Link className="name mono row-link" to={'/containers/' + encodeURIComponent(c.name)}>{c.name}</Link>
          <small>{st.container(c).reason}{c.systemd_unit ? ', Quadlet' : ''}</small>
        </div>
      ),
    },
    {
      id: 'image', header: 'Image', hide: 'xl', sort: (c) => c.image,
      cell: (c) => (
        <div className="two" style={{ maxWidth: '22rem' }}>
          <span className="mono trunc" title={c.image}>{c.image.length > 40 ? c.image.slice(0, 18) + '…' + c.image.slice(-18) : c.image}</span>
          <small className="mono">sha256:{shortHash(c.image_id)}</small>
        </div>
      ),
    },
    { id: 'ports', header: 'Ports', hide: 'lg', cell: (c) => { const p = portsText(c); return p.length ? <Mono>{p.slice(0, 2).join(', ')}{p.length > 2 ? ` +${p.length - 2}` : ''}</Mono> : <span className="subtle">keine</span>; } },
    {
      id: 'cpu', header: 'CPU', num: true, hide: 'md', sort: (c) => c.cpu_percent,
      cell: (c) => (c.cpu_percent == null ? <span className="subtle">–</span> : <div className="cellbar">{int(c.cpu_percent)}{NBSP}%<Meter value={c.cpu_percent} warn={70} crit={95} /></div>),
    },
    { id: 'ram', header: 'RAM', num: true, hide: 'sm', sort: (c) => c.memory_bytes, cell: (c) => bytes(c.memory_bytes) },
    { id: 'restarts', header: 'Neustarts', num: true, sort: (c) => c.restart_count, cell: (c) => (c.zombie && c.restart_count > 0 ? <span className="st"><StatusGlyph kind="crit" />{c.restart_count}</span> : c.restart_count) },
    { id: 'up', header: 'Läuft seit', hide: 'md', sort: (c) => c.uptime_secs, cell: (c) => (c.state === 'running' && c.uptime_secs != null ? <span className="nowrap">{duration(c.uptime_secs, true).replace('Tage', 'Tagen')}</span> : <span className="subtle">–</span>) },
  ];
  // Schnellaktionen fallen weg, wenn die Instanz nur lesend ist: zwanzig gesperrte Symbole wären Lärm.
  if (!readOnly) {
    cols.push({
      id: 'act', header: 'Aktionen', srOnly: true, hide: 'sm',
      cell: (c) => (
        <div className="row-actions">
          {c.state === 'running' ? (
            <>
              <Button variant="ghost" iconOnly icon={RotateCw} label={`${c.name} neu starten…`} gate={ctl} onClick={() => setTarget({ c, action: 'restart' })} />
              <Button variant="ghost" iconOnly icon={Square} label={`${c.name} stoppen…`} gate={ctl} onClick={() => setTarget({ c, action: 'stop' })} />
            </>
          ) : (
            <Button variant="ghost" iconOnly icon={Play} label={`${c.name} starten`} gate={ctl} onClick={() => void startContainer(act, c)} />
          )}
        </div>
      ),
    });
  }

  const d = q.data;
  const firstRun = d != null && d.refreshed_at == null;

  return (
    <>
      {readOnly && (
        <Notice kind="lock" title="Diese Instanz ist nur lesend.">
          Starten, Stoppen und Neustarten sind gesperrt. Logs und Zustände siehst du weiter live.
        </Notice>
      )}
      <PageHeader
        title="Container"
        sub={d && d.reachable ? <>Container-Engine {d.version}. {int(all.length)} Container, {int(all.filter((c) => c.systemd_unit).length)} davon aus Quadlets.</> : 'Container auf diesem Host.'}
      />
      <div className="toolbar">
        <div className="chips" role="group" aria-label="Nach Zustand filtern">
          <Chip pressed={filter === 'all'} onClick={() => set('filter', 'all')} count={counts.all}>Alle</Chip>
          <Chip pressed={filter === 'running'} onClick={() => set('filter', 'running')} count={counts.running}><StatusGlyph kind="ok" />Laufen</Chip>
          <Chip pressed={filter === 'zombie'} onClick={() => set('filter', 'zombie')} count={counts.zombie}><StatusGlyph kind="crit" />Zombies</Chip>
          <Chip pressed={filter === 'stopped'} onClick={() => set('filter', 'stopped')} count={counts.stopped}><StatusGlyph kind="unknown" />Beendet</Chip>
        </div>
        <div className="input-icon grow">
          <Search className="i" />
          <input className="input" type="search" placeholder="Name, Image oder Port" aria-label="Container suchen" value={search} onChange={(e) => set('q', e.target.value)} />
        </div>
      </div>
      <Panel flush>
        {q.error && !d ? (
          <div className="p-4"><ErrorBox error={q.error} retry={() => void q.refetch()} what="Die Container konnten nicht geladen werden." /></div>
        ) : !d || firstRun ? (
          <>
            {firstRun && <p className="muted px-4 pt-3">Die erste Abfrage läuft noch. Bei vielen Containern dauert das etwa eine halbe Minute.</p>}
            <SkeletonRows rows={8} cols={5} />
          </>
        ) : !d.reachable ? (
          <div className="p-4"><Notice kind="crit" title="Podman ist nicht erreichbar." className="!mb-0">{d.error ?? 'Der Server bekommt keine Antwort vom Podman-Socket.'}</Notice></div>
        ) : (
          <DataTable
            label="Container"
            columns={cols}
            rows={rows}
            rowKey={(c) => c.id}
            href={(c) => '/containers/' + encodeURIComponent(c.name)}
            empty={all.length === 0 ? <Empty title="Noch kein Container.">Sobald auf diesem Host ein Container läuft, erscheint er hier.</Empty> : <Empty title="Kein Container passt zum Filter." action={<Button onClick={() => setSp({}, { replace: true })}>Filter zurücksetzen</Button>} />}
          />
        )}
      </Panel>
      <p className="subtle mt-3">Als Zombie gilt ein Container, der läuft, aber unhealthy ist, im Neustart hängt oder in kurzer Zeit mehrfach neu gestartet wurde.</p>
      <ContainerActionDialog target={target} onClose={() => setTarget(null)} />
    </>
  );
}
