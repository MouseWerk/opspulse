import { useQuery } from '@tanstack/react-query';
import { useMemo, useState } from 'react';
import { useLocation, useNavigate } from 'react-router-dom';
import { Empty, GoodEmpty, KV, Load, Mono, Notice, PageHeader, Panel, Rel } from '@/components/parts';
import { Status, Tag } from '@/components/status';
import { DataTable, Two, type Column } from '@/components/table';
import { Chip, Tabs } from '@/components/ui';
import { api } from '@/lib/api';
import { clock, dateTime, int } from '@/lib/format';
import type { FailedLogin, FirewallBackendStatus, FirewallReport, LoginSession, NftChain, SelinuxStatus, UfwRule } from '@/lib/types';

const TABS = [{ id: 'firewall', label: 'Firewall' }, { id: 'selinux', label: 'SELinux' }, { id: 'sessions', label: 'Sitzungen' }, { id: 'logins', label: 'Abgewiesene Logins' }];

export function SecurityPage() {
  const loc = useLocation();
  const nav = useNavigate();
  const tab = TABS.find((t) => loc.pathname.endsWith('/' + t.id))?.id ?? 'firewall';
  return (
    <>
      <PageHeader title="Sicherheit" sub="Firewall, SELinux, wer angemeldet ist und wer es vergeblich versucht hat. Diese Seiten zeigen nur, sie ändern nichts." />
      <Tabs label="Bereiche der Sicherheit" tabs={TABS} value={tab} onChange={(v) => nav('/security/' + v, { replace: true })} />
      {tab === 'firewall' && <Firewall />}
      {tab === 'selinux' && <Selinux />}
      {tab === 'sessions' && <Sessions />}
      {tab === 'logins' && <FailedLogins />}
    </>
  );
}

const BACKEND_LABEL: Record<string, string> = { firewalld: 'firewalld', ufw: 'ufw', nftables: 'nftables' };

function List({ items }: { items: string[] }) {
  return items.length ? <Mono>{items.join(', ')}</Mono> : <span className="subtle">keine</span>;
}

function Firewall() {
  const q = useQuery({ queryKey: ['firewall'], queryFn: () => api.get<FirewallReport>('/host/firewall'), staleTime: 60_000 });
  const [pick, setPick] = useState<string | null>(null);
  return (
    <Load q={q} what="Der Firewall-Zustand konnte nicht geladen werden.">
      {(r) => {
        const installed = r.backends.filter((b) => b.installed);
        const anyActive = r.backends.some((b) => b.active);
        const cur = installed.find((b) => b.backend === (pick ?? r.primary)) ?? installed[0];
        return (
          <>
            {!anyActive && <Notice kind="crit" title="Auf diesem Host ist keine Firewall aktiv." />}
            {installed.length > 1 && (
              <div className="toolbar">
                <div className="chips" role="group" aria-label="Firewall-Backend">
                  {installed.map((b) => (
                    <Chip key={b.backend} pressed={cur?.backend === b.backend} onClick={() => setPick(b.backend)}>
                      {BACKEND_LABEL[b.backend]}
                      {b.backend === r.primary && <Tag>führend</Tag>}
                    </Chip>
                  ))}
                </div>
              </div>
            )}
            {cur ? <Backend b={cur} /> : <Empty title="Auf diesem Host ist keine Firewall installiert.">Gesucht wurde nach firewalld, ufw und nftables.</Empty>}
          </>
        );
      }}
    </Load>
  );
}

function Backend({ b }: { b: FirewallBackendStatus }) {
  const d = b.detail;
  const head = (
    <p className="mb-3">
      <Status st={b.active ? { kind: 'ok', label: BACKEND_LABEL[b.backend] + ' ist aktiv' } : { kind: 'unknown', label: BACKEND_LABEL[b.backend] + ' ist installiert, aber nicht aktiv' }} />
    </p>
  );
  if (b.error) return <>{head}<Notice kind="warn" title="Die Regeln konnten nicht gelesen werden.">{b.error}</Notice></>;
  if (!d) return <>{head}<p className="muted">Keine Einzelheiten gemeldet.</p></>;
  if (d.backend === 'firewalld') {
    return (
      <>
        {head}
        <Panel flush title="Zonen" aside={<span className="subtle">Standardzone <Mono>{d.default_zone}</Mono></span>}>
          {d.zones.map((z) => (
            <div className="zone" key={z.name}>
              <h3><Mono>{z.name}</Mono>{z.active && <Tag kind="ok">aktiv</Tag>}{z.name === d.default_zone && <Tag>Standard</Tag>}{z.masquerade && <Tag>Masquerade</Tag>}</h3>
              <KV items={[['Ziel', <Mono key="t">{z.target}</Mono>], ['Schnittstellen', <List key="i" items={z.interfaces} />], ['Quellen', <List key="s" items={z.sources} />], ['Dienste', <List key="d" items={z.services} />], ['Ports', <List key="p" items={z.ports} />], ['Weiterleitungen', <List key="f" items={z.forward_ports} />]]} />
              {z.rich_rules.length > 0 && <pre className="rules-pre mono">{z.rich_rules.join('\n')}</pre>}
            </div>
          ))}
        </Panel>
      </>
    );
  }
  if (d.backend === 'ufw') {
    const cols: Column<UfwRule>[] = [
      { id: 'n', header: 'Nr.', num: true, cell: (r) => r.number, sort: (r) => r.number },
      { id: 'to', header: 'Nach', cell: (r) => <Two mono top={r.to} bottom={r.comment} />, sort: (r) => r.to },
      { id: 'action', header: 'Aktion', cell: (r) => <Status st={{ kind: /ALLOW/.test(r.action) ? 'ok' : /DENY|REJECT/.test(r.action) ? 'crit' : 'unknown', label: r.action }} /> },
      { id: 'from', header: 'Von', cell: (r) => <Mono>{r.from}</Mono>, hide: 'sm' },
      { id: 'v6', header: 'IPv6', hide: 'md', cell: (r) => (r.ipv6 ? 'ja' : 'nein') },
    ];
    return (
      <>
        {head}
        <Panel className="mb-4" title="Standard">
          <KV items={[['Eingehend', <Mono key="a">{d.default_incoming}</Mono>], ['Ausgehend', <Mono key="b">{d.default_outgoing}</Mono>], ['Geroutet', <Mono key="c">{d.default_routed}</Mono>]]} />
        </Panel>
        <Panel flush title="Regeln" aside={<span className="subtle">{int(d.rules.length)}</span>}>
          <DataTable label="ufw-Regeln" columns={cols} rows={d.rules} rowKey={(r) => r.number + '-' + (r.ipv6 ? 6 : 4)} empty={<Empty title="Keine Regel." />} />
        </Panel>
      </>
    );
  }
  return <>{head}<Nft chains={d.chains} /></>;
}

function Nft({ chains }: { chains: NftChain[] }) {
  const [all, setAll] = useState(false);
  const tables = useMemo(() => {
    const m = new Map<string, NftChain[]>();
    for (const c of chains) {
      if (!all && !c.hook && c.rules.length === 0) continue;
      const k = c.family + ' ' + c.table;
      m.set(k, [...(m.get(k) ?? []), c]);
    }
    return [...m.entries()];
  }, [chains, all]);
  const hidden = chains.filter((c) => !c.hook && c.rules.length === 0).length;
  return (
    <>
      <div className="toolbar">
        <span className="grow muted">{int(chains.length)} Ketten in {int(new Set(chains.map((c) => c.family + c.table)).size)} Tabellen.</span>
        {hidden > 0 && <Chip pressed={all} onClick={() => setAll((v) => !v)}>Leere Ketten zeigen<span className="n">{hidden}</span></Chip>}
      </div>
      <div className="stack">
        {tables.map(([name, list]) => (
          <Panel flush key={name} title={<Mono>{name}</Mono>} aside={<span className="subtle">{list.length} Ketten</span>}>
            {list.map((c) => (
              <details className="zone" key={c.name} open={Boolean(c.hook) && c.rules.length > 0 && c.rules.length <= 12}>
                <summary className="cursor-pointer">
                  <span className="mono" style={{ fontWeight: 'var(--font-weight-strong)' }}>{c.name}</span>{' '}
                  <span className="subtle">{[c.hook ? 'Hook ' + c.hook : null, c.priority != null ? 'Priorität ' + c.priority : null, c.policy ? 'Policy ' + c.policy : null, int(c.rules.length) + ' Regeln'].filter(Boolean).join(', ')}</span>
                </summary>
                {c.rules.length > 0 && <pre className="rules-pre mono">{c.rules.join('\n')}</pre>}
              </details>
            ))}
          </Panel>
        ))}
      </div>
    </>
  );
}

function Selinux() {
  const q = useQuery({ queryKey: ['selinux'], queryFn: () => api.get<SelinuxStatus>('/host/selinux'), staleTime: 60_000 });
  return (
    <Load q={q} what="Der SELinux-Zustand konnte nicht geladen werden.">
      {(s) =>
        !s.supported ? (
          <Empty title="Auf diesem Host gibt es kein SELinux.">Das ist bei Debian und Ubuntu der Normalfall. Dort übernimmt meist AppArmor diese Aufgabe.</Empty>
        ) : (
          <Panel title="SELinux">
            <p className="big mb-3">
              <Status st={{ kind: s.current_mode === 'enforcing' ? 'ok' : s.current_mode === 'permissive' ? 'warn' : 'crit', label: s.current_mode }} />
            </p>
            {s.config_mode && s.config_mode !== s.current_mode && <Notice kind="warn">Nach dem nächsten Neustart gilt <Mono>{s.config_mode}</Mono>.</Notice>}
            <KV items={[['Modus jetzt', <Mono key="a">{s.current_mode}</Mono>], ['Modus laut Konfiguration', <Mono key="b">{s.config_mode ?? '–'}</Mono>], ['Policy', <Mono key="c">{s.policy ?? '–'}</Mono>], ['container-selinux', s.container_selinux == null ? 'unbekannt' : s.container_selinux ? 'installiert' : 'fehlt'], ['Verweigerungen, 24 Std.', s.recent_denials == null ? 'unbekannt' : int(s.recent_denials)]]} />
          </Panel>
        )
      }
    </Load>
  );
}

function Sessions() {
  const q = useQuery({ queryKey: ['host-sessions'], queryFn: () => api.get<LoginSession[]>('/host/sessions'), refetchInterval: 30_000 });
  const cols: Column<LoginSession>[] = [
    { id: 'user', header: 'Benutzer', cell: (s) => <Two mono top={s.user} bottom={'UID ' + s.uid} />, sort: (s) => s.user },
    { id: 'from', header: 'Von', cell: (s) => (s.remote_host ? <Mono>{s.remote_host}</Mono> : <span className="subtle">lokal</span>), sort: (s) => s.remote_host },
    { id: 'tty', header: 'TTY', hide: 'md', cell: (s) => (s.tty ? <Mono>{s.tty}</Mono> : '–') },
    { id: 'svc', header: 'Dienst', hide: 'sm', cell: (s) => <Two top={s.service} bottom={s.class} /> },
    { id: 'state', header: 'Zustand', hide: 'lg', cell: (s) => s.state },
    { id: 'since', header: 'Seit', cell: (s) => <Rel at={s.started_at} />, sort: (s) => s.started_at },
  ];
  return (
    <Panel flush>
      <Load q={q} what="Die Sitzungen konnten nicht geladen werden.">
        {(rows) => <DataTable label="Sitzungen auf dem Host" columns={cols} rows={[...rows].sort((a, b) => Number(Boolean(b.remote_host)) - Number(Boolean(a.remote_host)))} rowKey={(s) => s.id} empty={<Empty title="Niemand ist angemeldet." />} />}
      </Load>
    </Panel>
  );
}

const KIND_LABEL: Record<string, string> = { invalid_user: 'unbekannter Benutzer', wrong_password: 'falsches Passwort', public_key_rejected: 'Schlüssel abgelehnt', preauth_disconnect: 'vor der Anmeldung getrennt', other: 'sonstiges' };

function FailedLogins() {
  const [hours, setHours] = useState(24);
  const q = useQuery({ queryKey: ['failed-logins', hours], queryFn: () => api.get<FailedLogin[]>('/host/failed-logins', { hours, limit: 2000 }), staleTime: 60_000 });
  const [open, setOpen] = useState<number | null>(null);
  const rows = useMemo(() => q.data ?? [], [q.data]);
  const top = (key: (f: FailedLogin) => string | null) => {
    const m = new Map<string, number>();
    for (const f of rows) {
      const k = key(f);
      if (k) m.set(k, (m.get(k) ?? 0) + 1);
    }
    return [...m.entries()].sort((a, b) => b[1] - a[1]).slice(0, 6);
  };
  const buckets = useMemo(() => {
    const n = Math.min(hours, 48);
    const size = (hours * 3600_000) / n;
    const start = Date.now() - hours * 3600_000;
    const b = new Array<number>(n).fill(0);
    for (const f of rows) {
      const i = Math.floor((new Date(f.timestamp).getTime() - start) / size);
      if (i >= 0 && i < n) b[i] = (b[i] ?? 0) + 1;
    }
    return b;
  }, [rows, hours]);
  const max = Math.max(1, ...buckets);
  const cols: Column<FailedLogin & { i: number }>[] = [
    { id: 't', header: 'Zeit', cell: (f) => <Mono className="nowrap">{hours > 24 ? dateTime(f.timestamp, true) : clock(f.timestamp)}</Mono>, sort: (f) => f.timestamp },
    { id: 'user', header: 'Benutzer', cell: (f) => <div className="two"><span className="mono">{f.user ?? '–'}</span>{open === f.i && <small className="mono wrap-anywhere">{f.raw}</small>}</div>, sort: (f) => f.user },
    { id: 'ip', header: 'Quell-IP', cell: (f) => <Mono>{f.source_ip ?? '–'}</Mono>, sort: (f) => f.source_ip },
    { id: 'kind', header: 'Art', hide: 'sm', cell: (f) => KIND_LABEL[f.kind] ?? f.kind, sort: (f) => f.kind },
    { id: 'svc', header: 'Dienst', hide: 'md', cell: (f) => f.service },
  ];
  return (
    <>
      <div className="toolbar">
        <div className="chips" role="group" aria-label="Zeitraum">
          {[[1, '1 Std.'], [24, '24 Std.'], [168, '7 Tage']].map(([v, l]) => <Chip key={v} pressed={hours === v} onClick={() => setHours(v as number)}>{l}</Chip>)}
        </div>
        <span className="grow muted">{q.data ? `${int(rows.length)} abgewiesene Versuche${rows.length >= 2000 ? ' (Anzeige auf 2.000 begrenzt)' : ''}` : ''}</span>
      </div>
      <Load q={q} what="Die abgewiesenen Logins konnten nicht geladen werden.">
        {() =>
          rows.length === 0 ? (
            <Panel flush><GoodEmpty>Keine abgewiesenen Logins in diesem Zeitraum.</GoodEmpty></Panel>
          ) : (
            <div className="grid">
              <Panel className="span-12" title="Versuche über die Zeit">
                <div className="daybar" role="img" aria-label={`Abgewiesene Logins über ${hours} Stunden, höchstens ${max} je Abschnitt`}>
                  {buckets.map((v, i) => <i key={i} style={{ height: (v / max) * 100 + '%' }} title={int(v) + ' Versuche'} />)}
                </div>
              </Panel>
              <Panel className="span-6" flush title="Häufigste Quell-IPs">
                <table className="tbl"><tbody>{top((f) => f.source_ip).map(([k, n]) => <tr key={k}><td className="mono">{k}</td><td className="num">{int(n)}</td></tr>)}</tbody></table>
              </Panel>
              <Panel className="span-6" flush title="Häufigste Benutzernamen">
                <table className="tbl"><tbody>{top((f) => f.user).map(([k, n]) => <tr key={k}><td className="mono">{k}</td><td className="num">{int(n)}</td></tr>)}</tbody></table>
              </Panel>
              <Panel className="span-12" flush title="Einzelne Versuche" aside={<span className="subtle">Zeile wählen für die Rohzeile</span>}>
                <DataTable label="Abgewiesene Logins" columns={cols} rows={rows.slice(0, 300).map((f, i) => ({ ...f, i }))} rowKey={(f) => f.i} onSelect={(f) => setOpen(open === f.i ? null : f.i)} />
              </Panel>
            </div>
          )
        }
      </Load>
      {rows[0] && <p className="subtle mt-3">Quelle: {rows[0].source === 'journal' ? 'Journal' : rows[0].source === 'var_log_secure' ? '/var/log/secure' : '/var/log/auth.log'}.</p>}
    </>
  );
}
