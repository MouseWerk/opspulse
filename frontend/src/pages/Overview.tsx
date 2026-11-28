import { useQuery } from '@tanstack/react-query';
import { ChevronRight } from 'lucide-react';
import type { ReactNode } from 'react';
import { Link } from 'react-router-dom';
import { ErrorBox, GoodEmpty, KV, Mono, Notice, PageHeader, Panel, Rel, SkeletonRows } from '@/components/parts';
import { Meter, Sparkline, Status, StatusGlyph, Tag } from '@/components/status';
import { Button, LinkButton } from '@/components/ui';
import { useAct } from '@/lib/act';
import { api } from '@/lib/api';
import { bytes, clock, date, daysUntil, dec1, dec2, duration, int, NBSP, plural } from '@/lib/format';
import { usePermissions } from '@/lib/session';
import * as st from '@/lib/status';
import type { Alert, AuditEntry, HostMetrics, ManagedUnit, MetricsHistory, Overview, RelayEvent, Settings } from '@/lib/types';

const WORDS = ['Kein', 'Ein', 'Zwei', 'Drei', 'Vier', 'Fünf', 'Sechs', 'Sieben', 'Acht', 'Neun', 'Zehn', 'Elf', 'Zwölf'];

function headline(o: Overview): string {
  if (!o.agent_reachable) return 'Der Agent antwortet nicht';
  const n = o.alerts.firing.length;
  if (n === 0) return 'Alles ruhig';
  if (n === 1) return 'Ein offener Alert, sonst läuft alles';
  return `${WORDS[n] ?? int(n)} offene Alerts, sonst läuft alles`;
}

export function alertLink(a: Alert): string {
  const base = st.SOURCE_ROUTE[a.source_type] ?? '/alerts';
  if (a.source_type === 'container') return base + '/' + encodeURIComponent(a.source_ref);
  if ((a.source_type === 'heartbeat' || a.source_type === 'tls' || a.source_type === 'drift') && /^\d+$/.test(a.source_ref)) return base + '/' + a.source_ref;
  if (a.source_type === 'unit') return base + '/' + encodeURIComponent(a.source_ref);
  return base;
}

export function AlertRow({ a }: { a: Alert }) {
  const { gate } = usePermissions();
  const act = useAct();
  const s = st.severity(a.severity);
  return (
    <div className="alert-row">
      <StatusGlyph kind={s.kind} label={s.label} />
      <span className="title">{a.title}</span>
      <span className="meta">
        {a.message ? a.message.replace(/[.\s]+$/, '') + '. ' : ''}
        Seit {clock(a.first_fired_at, false)} (<Rel at={a.first_fired_at} />).
        {a.acknowledged_at && <> Bestätigt <Rel at={a.acknowledged_at} />.</>}
      </span>
      <span className="actions">
        <LinkButton to={alertLink(a)}>Zur Ursache</LinkButton>
        {!a.acknowledged_at && a.state === 'firing' && (
          <Button variant="ghost" gate={gate({ role: 'operator' })} onClick={() => void act(() => api.post(`/alerts/${a.id}/ack`), 'Alert bestätigt. Er bleibt offen, bis die Ursache behoben ist.', ['alerts', 'overview'])}>
            Bestätigen
          </Button>
        )}
      </span>
    </div>
  );
}

function LageRow({ to, kind, label, mod, children }: { to: string; kind: st.Kind; label: string; mod: string; children: ReactNode }) {
  return (
    <Link className="lage-row" to={to}>
      <span className="st">
        <StatusGlyph kind={kind} label={label} />
      </span>
      <span className="mod">{mod}</span>
      <span className="say">{children}</span>
      <span />
      <ChevronRight className="i" />
    </Link>
  );
}

const KIND_LABEL: Record<string, string> = { ok: 'In Ordnung', warn: 'Auffällig', crit: 'Gestört', unknown: 'Unbekannt', paused: 'Pausiert', new: 'Neu', info: 'Hinweis' };

function parts(list: [number | undefined, string][]): ReactNode {
  const shown = list.filter(([n]) => (n ?? 0) > 0);
  if (shown.length === 0) return null;
  return shown.map(([n, text], i) => (i === 0 ? <b key={text}>{n} {text}</b> : <span key={text}>, {n} {text}</span>));
}

export function OverviewPage() {
  const { control, agentUp, me } = usePermissions();
  const ov = useQuery({ queryKey: ['overview'], queryFn: () => api.get<Overview>('/overview'), refetchInterval: 20_000 });
  const live = useQuery<HostMetrics>({ queryKey: ['host-metrics'], queryFn: () => api.get<HostMetrics>('/host/metrics'), staleTime: 60_000, enabled: agentUp });
  const hist = useQuery({ queryKey: ['metrics-history', 1], queryFn: () => api.get<MetricsHistory>('/host/metrics/history', { hours: 1 }), refetchInterval: 60_000 });
  const units = useQuery({ queryKey: ['managed-units'], queryFn: () => api.get<{ items: ManagedUnit[] }>('/systemd/managed'), refetchInterval: 30_000 });
  const settings = useQuery({ queryKey: ['settings'], queryFn: () => api.get<Settings>('/settings'), staleTime: 300_000, retry: false });
  const relay = useQuery({ queryKey: ['relay-events', 'failed'], queryFn: () => api.get<RelayEvent[]>('/relay/events', { status: 'failed', limit: 100 }), staleTime: 60_000 });
  const audit = useQuery({ queryKey: ['audit', 'last'], queryFn: () => api.get<AuditEntry[]>('/audit', { limit: 4 }), enabled: me?.role !== 'viewer', staleTime: 30_000, retry: false });

  if (ov.error && !ov.data) return <ErrorBox error={ov.error} retry={() => void ov.refetch()} what="Die Übersicht konnte nicht geladen werden." />;
  if (!ov.data) return <SkeletonRows rows={8} cols={3} />;
  const o = ov.data;
  const m = live.data ?? o.metrics;
  const host = o.host;
  const warnAt = settings.data?.disk_warn_percent ?? 80;
  const critAt = settings.data?.disk_critical_percent ?? 92;

  const hb = o.heartbeats;
  const hbBad = (hb.down ?? 0) + (hb.failed ?? 0);
  const hbKind: st.Kind = hbBad > 0 ? 'crit' : (hb.late ?? 0) > 0 ? 'warn' : 'ok';
  const hbTotal = Object.values(hb).reduce((a, b) => a + b, 0);

  const tlsBad = (o.tls.critical ?? 0) + (o.tls.expired ?? 0) + (o.tls.invalid ?? 0) + (o.tls.unreachable ?? 0);
  const tlsKind: st.Kind = tlsBad > 0 ? 'crit' : (o.tls.warning ?? 0) > 0 ? 'warn' : 'ok';
  const tlsTotal = Object.values(o.tls).reduce((a, b) => a + b, 0);
  const nextCert = o.tls_next_expiries[0];
  const nextDays = daysUntil(nextCert?.not_after);

  const drBad = (o.drift.missing ?? 0) + (o.drift.error ?? 0);
  const drKind: st.Kind = drBad > 0 ? 'crit' : (o.drift.drifted ?? 0) > 0 ? 'warn' : 'ok';
  const drTotal = Object.values(o.drift).reduce((a, b) => a + b, 0);

  const c = o.containers;
  const cKind: st.Kind = !c.enabled ? 'unknown' : !c.reachable ? 'crit' : c.zombies.length > 0 ? 'crit' : 'ok';

  const mu = units.data?.items ?? [];
  const muFailed = mu.filter((u) => u.state?.active_state === 'failed').length;
  const muActive = mu.filter((u) => u.state?.active_state === 'active').length;

  const pending = relay.data?.length ?? 0;
  const points = hist.data?.points ?? [];

  return (
    <>
      {control === 'off' && (
        <Notice kind="lock" title="Diese Instanz ist nur lesend.">
          Steuerbefehle sind auf dem Server abgeschaltet. Du siehst alles, kannst aber nichts starten, stoppen oder anwenden.
        </Notice>
      )}
      {control === 'containers' && (
        <Notice kind="lock" title="Host-Befehle sind abgeschaltet.">
          Container kannst du starten, stoppen und neu starten. Units, Caddyfile und Quadlets lassen sich nicht ändern{agentUp ? ', weil der Agent Steuerbefehle ablehnt' : ', weil der Agent nicht antwortet'}.
        </Notice>
      )}
      <PageHeader
        crumbs={[{ label: 'Übersicht' }]}
        title={headline(o)}
        sub={
          host ? (
            <>
              <Mono>{host.hostname}</Mono>, {host.distro.pretty_name}, läuft seit {duration(host.uptime_secs, true).replace('Tage', 'Tagen')}. Wird live aktualisiert.
            </>
          ) : (
            'Der Host-Agent ist nicht verbunden. Du siehst, was der Server selbst weiß.'
          )
        }
      />
      {!o.agent_reachable && (
        <Notice kind="crit" title="Der Agent antwortet nicht.">
          Host-Daten fehlen oder sind veraltet. Prüfe auf dem Host <code>systemctl status opspulse-agent</code>. Heartbeats, TLS-Radar, File-Drop und Relay laufen weiter.
        </Notice>
      )}

      <div className="grid">
        <div className="stack span-8">
          <Panel flush title={<>Offene Alerts {o.alerts.firing.length > 0 && <Tag>{o.alerts.firing.length}</Tag>}</>} aside={<Link className="more" to="/alerts">Alle Alerts</Link>}>
            {o.alerts.firing.length === 0 ? <GoodEmpty>Keine offenen Alerts.</GoodEmpty> : o.alerts.firing.map((a) => <AlertRow key={a.id} a={a} />)}
          </Panel>

          <Panel flush title="Lagebild" className="lage">
            {c.enabled && (
              <LageRow to="/containers" kind={cKind} label={KIND_LABEL[cKind]!} mod="Container">
                {!c.reachable ? (
                  <b>Podman ist nicht erreichbar</b>
                ) : c.total === 0 ? (
                  <b>Noch kein Container</b>
                ) : (
                  <>
                    <b>{c.running} laufen</b>
                    {c.zombies.length > 0 && <>, {plural(c.zombies.length, 'Zombie', 'Zombies')}: <Mono>{c.zombies.slice(0, 2).map((z) => z.name).join(', ')}</Mono></>}
                    {c.stopped > 0 && <>, {c.stopped} beendet</>}
                  </>
                )}
              </LageRow>
            )}
            <LageRow to="/units" kind={muFailed > 0 ? 'crit' : mu.length === 0 ? 'unknown' : 'ok'} label={muFailed > 0 ? 'Gestört' : 'In Ordnung'} mod="Systemd">
              {mu.length === 0 ? (
                <span>Noch keine Unit angeheftet</span>
              ) : (
                <>
                  <b>{muActive} von {mu.length} angehefteten Units aktiv</b>
                  {muFailed > 0 && <>, {muFailed} fehlgeschlagen</>}
                </>
              )}
            </LageRow>
            {host?.capabilities.caddy && (
              <LageRow to="/proxy" kind="ok" label="In Ordnung" mod="Proxy">
                {o.caddy?.active_snapshot_id ? (
                  <>
                    <b>Version {o.caddy.active_snapshot_id} aktiv</b>, abgeglichen <Rel at={o.caddy.last_synced_at} />
                  </>
                ) : (
                  <span>Noch keine Version übernommen</span>
                )}
              </LageRow>
            )}
            <LageRow to="/heartbeats" kind={hbTotal === 0 ? 'unknown' : hbKind} label={KIND_LABEL[hbKind]!} mod="Heartbeats">
              {hbTotal === 0 ? <span>Noch kein Heartbeat angelegt</span> : parts([[hb.up, 'pünktlich'], [hb.down, 'ausgeblieben'], [hb.failed, 'fehlgeschlagen'], [hb.late, 'verspätet'], [hb.paused, 'pausiert'], [hb.new, 'neu']])}
            </LageRow>
            <LageRow to="/tls" kind={tlsTotal === 0 ? 'unknown' : tlsKind} label={KIND_LABEL[tlsKind]!} mod="TLS-Radar">
              {tlsTotal === 0 ? (
                <span>Noch kein Endpunkt angelegt</span>
              ) : (
                <>
                  <b>{o.tls.ok ?? 0} von {tlsTotal} Endpunkten gültig</b>
                  {nextDays != null && nextCert && (nextDays < 0 ? <>, abgelaufen: <Mono>{nextCert.host}</Mono></> : <>, nächster Ablauf in {plural(nextDays, 'Tag', 'Tagen')}: <Mono>{nextCert.host}</Mono></>)}
                </>
              )}
            </LageRow>
            <LageRow to="/drift" kind={drTotal === 0 ? 'unknown' : drKind} label={KIND_LABEL[drKind]!} mod="Config-Drift">
              {drTotal === 0 ? <span>Noch keine Datei überwacht</span> : parts([[o.drift.in_sync, 'unverändert'], [o.drift.drifted, 'weichen ab'], [o.drift.missing, 'fehlen'], [o.drift.error, 'mit Fehler'], [o.drift.not_allowed, 'nicht freigegeben'], [o.drift.unknown, 'ungeprüft']])}
            </LageRow>
            <LageRow to="/host/updates" kind={!o.updates ? 'unknown' : o.updates.security > 0 || o.updates.reboot_required ? 'warn' : 'ok'} label={o.updates?.reboot_required ? 'Auffällig' : 'In Ordnung'} mod="Updates">
              {!o.updates ? (
                <span>Noch nicht geprüft</span>
              ) : (
                <>
                  <b>{o.updates.pending === 0 ? 'Alles aktuell' : plural(o.updates.pending, 'Paket offen', 'Pakete offen')}</b>
                  {o.updates.security > 0 && <>, davon {o.updates.security} Sicherheit</>}
                  {o.updates.reboot_required && <>. Neustart nötig</>}
                </>
              )}
            </LageRow>
            <LageRow to="/relay" kind={pending > 0 ? 'warn' : 'ok'} label={pending > 0 ? 'Auffällig' : 'In Ordnung'} mod="Webhook-Relay">
              {pending > 0 ? <b>{plural(pending, 'Ereignis wartet', 'Ereignisse warten')} auf Wiederholung</b> : <span>Keine Zustellung wartet auf Wiederholung</span>}
            </LageRow>
          </Panel>
        </div>

        <div className="stack span-4">
          <Panel title="Auslastung" aside={<Link className="more" to="/host">Telemetrie</Link>} bodyClass="res">
            {m ? (
              <>
                <div className="duo">
                  <div>
                    <div className="label">CPU, {m.cpu.logical_cores} Kerne</div>
                    <div className="big">{int(m.cpu.usage_percent)}{NBSP}<small>%</small></div>
                    <Sparkline values={points.map((p) => p.cpu)} max={100} label="CPU-Verlauf der letzten Stunde" />
                    <div className="subtle mono">Load {dec2(m.cpu.load_average.one)} {dec2(m.cpu.load_average.five)} {dec2(m.cpu.load_average.fifteen)}</div>
                  </div>
                  <div>
                    <div className="label">Arbeitsspeicher</div>
                    <div className="big">{dec1(m.memory.used_bytes / 2 ** 30)}{NBSP}<small>von {dec1(m.memory.total_bytes / 2 ** 30)} GiB</small></div>
                    <Sparkline values={points.map((p) => (p.mem_total ? (p.mem_used / p.mem_total) * 100 : 0))} max={100} label="RAM-Verlauf der letzten Stunde" />
                    <div className="subtle mono">Swap {bytes(m.memory.swap_used_bytes)} von {bytes(m.memory.swap_total_bytes)}</div>
                  </div>
                </div>
                {m.disks.map((d) => {
                  const used = d.total_bytes - d.available_bytes;
                  const pct = d.total_bytes ? (used / d.total_bytes) * 100 : 0;
                  const k: st.Kind | null = pct >= critAt ? 'crit' : pct >= warnAt ? 'warn' : null;
                  return (
                    <div className="res-row" key={d.mount_point}>
                      {k ? <Status st={{ kind: k, label: '' }}><Mono>{d.mount_point}</Mono></Status> : <Mono>{d.mount_point}</Mono>}
                      <span className="val">{int(pct)}{NBSP}% <small>{bytes(used)} von {bytes(d.total_bytes)}</small></span>
                      <Meter value={pct} warn={warnAt} crit={critAt} />
                    </div>
                  );
                })}
              </>
            ) : (
              <p className="muted">Keine Messwerte, solange der Agent nicht antwortet.</p>
            )}
          </Panel>

          {host && (
            <Panel title="Host">
              <KV
                items={[
                  ['System', host.distro.pretty_name],
                  ['Kernel', <Mono key="k">{host.distro.kernel_release}</Mono>],
                  ['Gestartet', <>{date(host.boot_time)}, {clock(host.boot_time, false)}</>],
                  ['Neustart', o.updates?.reboot_required ? <Status st={{ kind: 'warn', label: 'nötig' }} /> : 'nicht nötig'],
                  ['Agent', <><Mono>{host.agent_version}</Mono>, Protokoll {host.protocol_version}</>],
                  ['Erkannt', Object.entries(host.capabilities).filter(([, v]) => v).map(([k]) => k).join(', ')],
                ]}
              />
            </Panel>
          )}

          {audit.data && audit.data.length > 0 && (
            <Panel flush title="Zuletzt geändert" aside={<Link className="more" to="/audit">Audit-Log</Link>}>
              <div className="tbl-wrap">
                <table className="tbl">
                  <tbody>
                    {audit.data.slice(0, 4).map((e) => (
                      <tr key={e.id}>
                        <td className="mono subtle nowrap">{clock(e.occurred_at, false)}</td>
                        <td className="wrap">
                          {e.actor_name}: <Mono>{e.action}</Mono>
                          {e.outcome !== 'success' && <> ({e.outcome === 'denied' ? 'abgelehnt' : 'fehlgeschlagen'})</>}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            </Panel>
          )}
        </div>
      </div>
    </>
  );
}
