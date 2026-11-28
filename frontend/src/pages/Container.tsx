import { useQuery } from '@tanstack/react-query';
import { Play, RotateCw, Square } from 'lucide-react';
import { useMemo, useState } from 'react';
import { Link, useParams, useSearchParams } from 'react-router-dom';
import { guessLevel, LogStream, type StreamSource } from '@/components/logstream';
import { ErrorBox, KV, Mono, Notice, PageHeader, Panel, SkeletonRows } from '@/components/parts';
import { PulseBand, Status } from '@/components/status';
import { Button, Tabs } from '@/components/ui';
import { api } from '@/lib/api';
import { bytes, dateTime, duration, groupHash, int, NBSP } from '@/lib/format';
import { usePermissions } from '@/lib/session';
import * as st from '@/lib/status';
import type { ContainerDetail, LogLine, ProxyRoute } from '@/lib/types';
import { ContainerActionDialog, portsText, startContainer, useContainers, type ContainerAction } from './Containers';
import { useAct } from '@/lib/act';

export function ContainerPage() {
  const { id = '' } = useParams();
  const [sp, setSp] = useSearchParams();
  const tab = sp.get('tab') ?? 'logs';
  const { gate, readOnly } = usePermissions();
  const ctl = gate({ role: 'operator', via: 'container' });
  const [action, setAction] = useState<ContainerAction | null>(null);
  const list = useContainers();
  const act = useAct();
  const q = useQuery({ queryKey: ['container', id], queryFn: () => api.get<ContainerDetail>('/containers/' + encodeURIComponent(id)), refetchInterval: 10_000 });
  const routes = useQuery({ queryKey: ['caddy-routes'], queryFn: () => api.get<ProxyRoute[]>('/caddy/routes'), staleTime: 60_000, retry: false });

  const source = useMemo<StreamSource<LogLine>>(() => {
    const toLine = (l: LogLine) => ({ key: (l.timestamp ?? '') + '|' + l.line, ts: l.timestamp, level: guessLevel(l.line), text: l.line, meta: l.stream });
    const path = `/containers/${encodeURIComponent(id)}/logs`;
    // Die Engine kennt nur „die letzten N Zeilen“. Älteres heißt deshalb: einen größeren Rückblick holen.
    const TAILS = [1000, 2000, 5000, 10_000];
    return {
      url: api.url(path + '/stream', { tail: 300 }),
      event: 'line',
      toLine,
      older: async (_oldest, round) => {
        const tail = TAILS[Math.min(round, TAILS.length - 1)]!;
        const res = await api.get<{ lines: LogLine[] }>(path, { tail });
        return { lines: res.lines.map(toLine), more: res.lines.length >= tail && tail < 10_000 };
      },
      // Lücke: ein großer Rückblick. Geschlossen ist sie, wenn er bis zur letzten bekannten Zeile zurückreicht.
      fill: async (last) => {
        const tail = 2000;
        const res = await api.get<{ lines: LogLine[] }>(path, { tail });
        const lines = res.lines.map(toLine);
        const at = lines.findIndex((l) => l.key === last.key);
        return { lines: at >= 0 ? lines.slice(at + 1) : lines, complete: at >= 0 || lines.length < tail };
      },
    };
  }, [id]);

  // Direkt nach dem Start des Servers läuft die erste Abfrage noch: dann ist „nicht gefunden“ kein Fehler.
  if (!q.data && list.data && list.data.refreshed_at == null) {
    return (
      <>
        <PageHeader crumbs={[{ to: '/containers', label: 'Container' }, { label: id }]} title={<Mono>{id}</Mono>} sub="Die erste Abfrage der Container läuft noch. Das dauert bei vielen Containern etwa eine halbe Minute." />
        <SkeletonRows rows={6} cols={3} />
      </>
    );
  }
  if (q.error && !q.data) return <><PageHeader crumbs={[{ to: '/containers', label: 'Container' }, { label: id }]} title={<Mono>{id}</Mono>} /><ErrorBox error={q.error} retry={() => void q.refetch()} what="Der Container konnte nicht geladen werden." /></>;
  if (!q.data) return <SkeletonRows rows={8} cols={3} />;
  const c = q.data;
  const s = st.container(c);
  const running = c.state === 'running';
  const myRoutes = (routes.data ?? []).filter((r) => r.source_container === c.name);
  const hist = [...c.history].reverse();

  const facts = (
    <Panel title="Eckdaten">
      <KV
        items={[
          ['Image', <Mono key="i">{c.image}</Mono>],
          ['Image-ID', <span key="d" className="hash">{groupHash(c.image_id.replace(/^sha256:/, ''))}</span>],
          ['Ports', portsText(c).length ? <Mono>{portsText(c).join(', ')}</Mono> : 'keine veröffentlicht'],
          ['Route', myRoutes.length ? myRoutes.map((r) => <Link key={r.id} to="/proxy/routes" className="mono">{r.domain} </Link>) : <span className="subtle">keine aus OpsPulse</span>],
          ['Health', c.health ? <Status st={{ kind: c.health === 'healthy' ? 'ok' : c.health === 'unhealthy' ? 'crit' : 'unknown', label: c.health }} /> : 'kein Health-Check'],
          ['Unit', c.systemd_unit ? <Link to={'/units/' + encodeURIComponent(c.systemd_unit)} className="mono">{c.systemd_unit}</Link> : <span className="subtle">kein Quadlet</span>],
          ['Pod', c.pod ?? <span className="subtle">keiner</span>],
          ['Gestartet', dateTime(c.started_at)],
          ['Neustarts', int(c.restart_count)],
          ['Container-ID', <span key="id" className="hash">{c.short_id}</span>],
        ]}
      />
    </Panel>
  );

  return (
    <>
      <PageHeader
        crumbs={[{ to: '/containers', label: 'Container' }, { label: c.name }]}
        title={
          <>
            <Mono>{c.name}</Mono>
            <span style={{ fontSize: 'var(--text-base)', fontWeight: 'var(--font-weight-regular)' }}>
              <Status st={s}>{s.label}{s.reason ? ', ' + s.reason : ''}</Status>
            </span>
          </>
        }
        sub={running && c.uptime_secs != null ? <>Läuft seit {duration(c.uptime_secs, true).replace('Tage', 'Tagen')}, {int(c.restart_count)} Neustarts.</> : c.status_text}
        actions={
          running ? (
            <>
              <Button icon={RotateCw} gate={ctl} onClick={() => setAction('restart')}>Neu starten…</Button>
              <Button icon={Square} gate={ctl} onClick={() => setAction('stop')}>Stoppen…</Button>
            </>
          ) : (
            <Button icon={Play} gate={ctl} onClick={() => void startContainer(act, c)}>Starten</Button>
          )
        }
      />
      {readOnly && <Notice kind="lock" title="Diese Instanz ist nur lesend.">Neustart und Stopp sind gesperrt. Die Logs laufen weiter live.</Notice>}
      {c.zombie && (
        <Notice kind="crit" title="Dieser Container ist ein Zombie.">
          {c.zombie.kind === 'unhealthy' ? `Der Health-Check schlägt fehl, ${c.health_failing_streak ?? 'mehrere'}-mal in Folge.` : c.zombie.kind === 'restart_loop' ? 'Er wurde in kurzer Zeit mehrfach neu gestartet.' : 'Er hängt im Zustand „restarting“.'} Letzter Exit-Code: {c.exit_code ?? 'unbekannt'}{c.oom_killed ? ', vom Kernel wegen Speichermangel beendet' : ''}.
        </Notice>
      )}
      <Tabs
        label={'Ansichten von ' + c.name}
        value={tab}
        onChange={(v) => setSp(v === 'logs' ? {} : { tab: v }, { replace: true })}
        tabs={[{ id: 'logs', label: 'Logs' }, { id: 'history', label: 'Verlauf', count: c.history.length }, { id: 'facts', label: 'Eckdaten' }]}
      />
      <div className="grid">
        <div className="span-8 stack">
          {tab === 'logs' && <LogStream source={source} label={'Logs von ' + c.name} footer="Quelle: Container-Engine, stdout und stderr" initialLevel="all" />}
          {tab === 'history' && (
            <Panel flush title="Beobachtungen" aside={<PulseBand label="Verlauf der Beobachtungen" items={hist.slice(-40).map((h) => ({ kind: st.observation(h.state, h.health), title: `${dateTime(h.observed_at)}: ${h.state}${h.health ? ', ' + h.health : ''}` }))} />}>
              <div className="tbl-wrap">
                <table className="tbl">
                  <thead><tr><th>Zeit</th><th>Zustand</th><th className="num">Neustarts</th><th className="num c-hide-sm">Exit-Code</th></tr></thead>
                  <tbody>
                    {c.history.map((h) => (
                      <tr key={h.observed_at}>
                        <td className="mono nowrap">{dateTime(h.observed_at, true)}</td>
                        <td><Status st={{ kind: st.observation(h.state, h.health), label: h.state + (h.health ? ', ' + h.health : '') }} /></td>
                        <td className="num">{h.restart_count}</td>
                        <td className="num c-hide-sm">{h.exit_code ?? '–'}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
              <p className="subtle px-4 py-2">OpsPulse hält fest, wenn sich Zustand, Health oder die Zahl der Neustarts ändern.</p>
            </Panel>
          )}
          {tab === 'facts' && facts}
        </div>
        <aside className="span-4 stack" aria-label="Eckdaten">
          <Panel title="Auslastung" aside={<span className="subtle">jetzt</span>} bodyClass="duo">
            <div>
              <div className="label">CPU</div>
              <div className="big">{c.cpu_percent == null ? '–' : int(c.cpu_percent)}{NBSP}<small>%</small></div>
            </div>
            <div>
              <div className="label">RAM</div>
              <div className="big">{bytes(c.memory_bytes)}</div>
              {c.memory_limit_bytes ? <div className="subtle mono">Grenze {bytes(c.memory_limit_bytes)}</div> : null}
            </div>
          </Panel>
          {tab !== 'facts' && facts}
        </aside>
      </div>
      <ContainerActionDialog target={action ? { c, action } : null} onClose={() => setAction(null)} />
    </>
  );
}
