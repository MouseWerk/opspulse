import { SOURCE_URL } from './Login';
import { useQuery } from '@tanstack/react-query';
import { useEffect, useState } from 'react';
import { KV, Load, Mono, Notice, PageHeader, Panel } from '@/components/parts';
import { Status } from '@/components/status';
import { Button, Switch } from '@/components/ui';
import { useRun } from '@/lib/act';
import { api, errorText } from '@/lib/api';
import { dateTime, duration } from '@/lib/format';
import { usePermissions } from '@/lib/session';
import type { Settings } from '@/lib/types';

const NUM: [keyof Settings, string, string, string][] = [
  ['disk_warn_percent', 'Platte: Warnung ab', 'Ab diesem Füllstand gilt ein Mount als auffällig.', '%'],
  ['disk_critical_percent', 'Platte: kritisch ab', 'Ab diesem Füllstand löst OpsPulse einen kritischen Alert aus.', '%'],
  ['update_check_hours', 'Updates prüfen alle', 'So oft fragt der Agent den Paketmanager nach offenen Paketen.', 'Std.'],
  ['metrics_retention_days', 'Messwerte aufbewahren', 'Ältere Messpunkte der Telemetrie werden gelöscht.', 'Tage'],
  ['history_retention_days', 'Verläufe aufbewahren', 'Gilt für Meldungen, Prüfungen, Zustellungen und Beobachtungen.', 'Tage'],
];
const BOOL: [keyof Settings, string, string][] = [
  ['container_alerts', 'Alerts für Container', 'Zombies und abgestürzte Container lösen einen Alert aus.'],
  ['unit_alerts', 'Alerts für Units', 'Fällt eine angeheftete Unit aus, löst das einen Alert aus.'],
  ['update_alerts', 'Alerts für Updates und Neustart', 'Offene Sicherheitsupdates und ein nötiger Neustart lösen einen Alert aus.'],
];

export function SettingsPage() {
  const { gate, sys, host, readOnly, mutations, agentUp } = usePermissions();
  const admin = gate({ role: 'admin' });
  const run = useRun();
  const q = useQuery({ queryKey: ['settings'], queryFn: () => api.get<Settings>('/settings') });
  const [draft, setDraft] = useState<Settings | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    if (q.data) setDraft(q.data);
  }, [q.data]);
  const dirty = draft != null && q.data != null && JSON.stringify(draft) !== JSON.stringify(q.data);
  const invalid = draft != null && (draft.disk_warn_percent >= draft.disk_critical_percent || NUM.some(([k]) => !(Number(draft[k]) > 0)));

  const save = async () => {
    if (!draft) return;
    setBusy(true);
    setErr(null);
    try {
      await run(() => api.put('/settings', draft), 'Einstellungen gespeichert.', ['settings', 'overview']);
    } catch (e) {
      setErr(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <PageHeader title="Einstellungen" sub="Schwellen, Aufbewahrung und der Stand von Server und Agent." />
      {!admin.ok && <Notice kind="lock">{admin.text}</Notice>}
      {/* Neuer Schlüssel mit den Daten: am Telefon stehen die Spalten untereinander, und die linke
          würde beim Laden die rechte aus dem Bild schieben (Layout-Verschiebung). */}
      <div className="grid" key={q.isPending || !draft ? 'wait' : 'data'}>
        <div className="span-7 stack">
          <Load q={q} what="Die Einstellungen konnten nicht geladen werden.">
            {() =>
              draft && (
                <>
                  <Panel flush title="Schwellen und Aufbewahrung">
                    <div className="settings-grid">
                      {NUM.map(([k, label, hint, unit]) => (
                        <div className="setting" key={k}>
                          <label htmlFor={'set-' + k}><strong>{label}</strong></label>
                          <span className="hint">{hint}</span>
                          <span className="ctl">
                            <input id={'set-' + k} className="input" type="number" min={1} disabled={!admin.ok} value={String(draft[k])} onChange={(e) => setDraft({ ...draft, [k]: Number(e.target.value) })} />
                            <span className="subtle" style={{ minWidth: '2.5rem' }}>{unit}</span>
                          </span>
                        </div>
                      ))}
                    </div>
                  </Panel>
                  <Panel flush title="Alerts">
                    <div className="settings-grid">
                      {BOOL.map(([k, label, hint]) => (
                        <div className="setting" key={k}>
                          <strong>{label}</strong>
                          <span className="hint">{hint}</span>
                          <span className="ctl"><Switch label={label} checked={Boolean(draft[k])} gate={admin} onChange={(v) => setDraft({ ...draft, [k]: v })} /></span>
                        </div>
                      ))}
                    </div>
                  </Panel>
                  {draft.disk_warn_percent >= draft.disk_critical_percent && <Notice kind="warn" className="!mb-0">Die Warnschwelle der Platte muss unter der kritischen liegen.</Notice>}
                  {err && <Notice kind="crit" className="!mb-0">{err}</Notice>}
                  <div className="actions">
                    <Button variant="primary" gate={admin} busy={busy} disabled={!dirty || invalid} onClick={() => void save()}>Speichern</Button>
                    {dirty && <Button variant="ghost" onClick={() => setDraft(q.data ?? null)}>Verwerfen</Button>}
                    {dirty && <span className="subtle">Ungespeicherte Änderungen</span>}
                  </div>
                </>
              )
            }
          </Load>
        </div>
        <div className="span-5 stack">
          <Panel title="Steuerung">
            <p className="mb-3">
              <Status st={readOnly || !mutations ? { kind: 'warn', label: 'nur lesend' } : { kind: 'ok', label: 'an' }} />
            </p>
            <KV
              items={[
                ['Server', readOnly ? <>nur lesend (<Mono>OPSPULSE_READ_ONLY=true</Mono>)</> : 'Steuerbefehle erlaubt'],
                ['Agent', !agentUp ? 'nicht erreichbar' : mutations ? 'Steuerbefehle erlaubt' : <>Steuerbefehle aus (<Mono>allow_mutations = false</Mono>)</>],
                ['Unit-Allowlist', host?.unit_allowlist.length ? <Mono>{host.unit_allowlist.join(', ')}</Mono> : 'leer'],
                ['Quadlet-Benutzer', host?.quadlet_users.length ? <Mono>{host.quadlet_users.join(', ')}</Mono> : 'nur System'],
              ]}
            />
            <p className="hint subtle mt-3">Die Steuerung wird nicht hier geschaltet, sondern in der Konfiguration von Server und Agent auf dem Host. Das ist Absicht: Wer die Weboberfläche übernimmt, soll sie nicht selbst freischalten können.</p>
          </Panel>
          <Panel title="Server und Agent">
            <KV
              items={[
                ['OpsPulse', sys ? <><Mono>{sys.version}</Mono>, AGPL-3.0, <a href={SOURCE_URL} target="_blank" rel="noreferrer noopener">Quellcode</a></> : '–'],
                ['Gestartet', sys ? dateTime(sys.started_at) : '–'],
                ['Agent', host ? <><Mono>{host.agent_version}</Mono>, Protokoll {host.protocol_version}</> : <Status st={{ kind: 'crit', label: 'nicht erreichbar' }} />],
                ['Host', host ? <Mono>{host.hostname}</Mono> : '–'],
                ['System', host?.distro.pretty_name ?? '–'],
                ['Läuft seit', host ? duration(host.uptime_secs, true) : '–'],
                ['Container', sys?.podman.enabled ? (sys.podman.reachable ? <>{sys.podman.engine} {sys.podman.version}</> : <Status st={{ kind: 'crit', label: sys.podman.error ?? 'nicht erreichbar' }} />) : 'Modul aus'],
                ['Erkannt', host ? Object.entries(host.capabilities).filter(([, v]) => v).map(([k]) => k).join(', ') : '–'],
              ]}
            />
          </Panel>
          <Panel title="Schriften und Bibliotheken">
            <p className="muted">Atkinson Hyperlegible Next und Mono (SIL Open Font License 1.1), Lucide (ISC), Apache ECharts (Apache-2.0), Monaco Editor (MIT). Alles ist im Programm enthalten, zur Laufzeit wird nichts von außen geladen.</p>
          </Panel>
        </div>
      </div>
    </>
  );
}
