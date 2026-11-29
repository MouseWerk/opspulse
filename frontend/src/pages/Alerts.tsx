import { useQuery } from '@tanstack/react-query';
import { Plus } from 'lucide-react';
import { useState } from 'react';
import { Link, useSearchParams } from 'react-router-dom';
import { Confirm } from '@/components/confirm';
import { Empty, GoodEmpty, KV, Load, PageHeader, Panel, Rel } from '@/components/parts';
import { Status } from '@/components/status';
import { DataTable, Two, type Column } from '@/components/table';
import { Button, Check, Chip, Drawer, SelectField, Switch, Tabs, TextField } from '@/components/ui';
import { useAct, useRun } from '@/lib/act';
import { api, errorText } from '@/lib/api';
import { duration, full } from '@/lib/format';
import { usePermissions } from '@/lib/session';
import * as st from '@/lib/status';
import type { Alert, AlertRule, RelayTarget, Severity } from '@/lib/types';
import { alertLink } from './Overview';

const SOURCES = Object.keys(st.SOURCE_LABEL);

export function AlertsPage() {
  const [sp, setSp] = useSearchParams();
  const tab = sp.get('tab') ?? 'open';
  const src = sp.get('source') ?? '';
  const { gate } = usePermissions();
  const act = useAct();
  const [detail, setDetail] = useState<Alert | null>(null);

  const q = useQuery({ queryKey: ['alerts', 'all'], queryFn: () => api.get<Alert[]>('/alerts', { state: 'all' }), refetchInterval: 30_000 });
  const all = q.data ?? [];
  const open = all.filter((a) => a.state === 'firing' && !a.acknowledged_at);
  const acked = all.filter((a) => a.state === 'firing' && a.acknowledged_at);
  const resolved = all.filter((a) => a.state === 'resolved');
  const list = (tab === 'open' ? open : tab === 'acked' ? acked : resolved).filter((a) => !src || a.source_type === src);
  const set = (k: string, v: string) => {
    const n = new URLSearchParams(sp);
    if (v) n.set(k, v);
    else n.delete(k);
    setSp(n, { replace: true });
  };

  const cols: Column<Alert>[] = [
    { id: 'sev', header: 'Stufe', cell: (a) => <Status st={st.severity(a.severity)} hideLabelBelow="sm" />, sort: (a) => st.rank[st.severity(a.severity).kind] },
    { id: 'title', header: 'Alert', cell: (a) => <Two top={a.title} bottom={a.message} />, sort: (a) => a.title },
    { id: 'src', header: 'Quelle', hide: 'md', cell: (a) => <Link className="nowrap" to={alertLink(a)}>{st.SOURCE_LABEL[a.source_type] ?? a.source_type}</Link>, sort: (a) => a.source_type },
    { id: 'since', header: 'Seit', hide: 'sm', cell: (a) => <Rel at={a.first_fired_at} />, sort: (a) => a.first_fired_at },
    { id: 'last', header: tab === 'resolved' ? 'Erledigt' : 'Zuletzt ausgelöst', hide: 'lg', cell: (a) => <Rel at={tab === 'resolved' ? a.resolved_at : a.last_fired_at} /> },
    {
      id: 'act', header: 'Aktionen', srOnly: true, hide: 'sm',
      cell: (a) =>
        a.state === 'firing' && !a.acknowledged_at ? (
          <div className="row-actions">
            <Button variant="ghost" gate={gate({ role: 'operator' })} onClick={() => void act(() => api.post(`/alerts/${a.id}/ack`), 'Alert bestätigt.', ['alerts', 'overview'])}>
              Bestätigen
            </Button>
          </div>
        ) : null,
    },
  ];

  return (
    <>
      <PageHeader title="Alerts" sub="Was OpsPulse auffällt, steht hier, bis die Ursache behoben ist. Bestätigen heißt: gesehen, jemand kümmert sich." />
      <Tabs
        label="Alerts nach Zustand"
        value={tab}
        onChange={(v) => set('tab', v === 'open' ? '' : v)}
        tabs={[
          { id: 'open', label: 'Offen', count: open.length },
          { id: 'acked', label: 'Bestätigt', count: acked.length },
          { id: 'resolved', label: 'Erledigt', count: resolved.length },
          { id: 'rules', label: 'Regeln' },
        ]}
      />
      {tab === 'rules' ? (
        <Rules />
      ) : (
        <>
          <div className="toolbar">
            <div className="chips" role="group" aria-label="Nach Quelle filtern">
              <Chip pressed={!src} onClick={() => set('source', '')}>Alle Quellen</Chip>
              {SOURCES.filter((s) => all.some((a) => a.source_type === s)).map((s) => (
                <Chip key={s} pressed={src === s} onClick={() => set('source', s)}>
                  {st.SOURCE_LABEL[s]}
                </Chip>
              ))}
            </div>
          </div>
          <Panel flush>
            <Load q={q} what="Die Alerts konnten nicht geladen werden.">
              {() => (
                <DataTable
                  label="Alerts"
                  columns={cols}
                  rows={list}
                  rowKey={(a) => a.id}
                  onSelect={setDetail}
                  empty={tab === 'open' ? <GoodEmpty>Keine offenen Alerts.</GoodEmpty> : <Empty title={tab === 'acked' ? 'Kein bestätigter Alert.' : 'Noch kein erledigter Alert.'} />}
                />
              )}
            </Load>
          </Panel>
        </>
      )}
      <Drawer open={detail != null} onClose={() => setDetail(null)} title={detail?.title ?? ''}>
        {detail && (
          <>
            <p>{detail.message || 'Keine weitere Nachricht.'}</p>
            <KV
              items={[
                ['Stufe', <Status key="s" st={st.severity(detail.severity)} />],
                ['Quelle', <Link key="l" to={alertLink(detail)}>{st.SOURCE_LABEL[detail.source_type] ?? detail.source_type}: {detail.source_ref}</Link>],
                ['Ausgelöst', full(detail.first_fired_at)],
                ['Zuletzt', full(detail.last_fired_at)],
                ['Bestätigt', detail.acknowledged_at ? full(detail.acknowledged_at) : 'nein'],
                ['Erledigt', detail.resolved_at ? full(detail.resolved_at) : 'nein'],
                ['Benachrichtigt', detail.last_notified_at ? full(detail.last_notified_at) : 'noch nicht'],
                ['Kennung', <span key="f" className="mono">{detail.fingerprint}</span>],
              ]}
            />
          </>
        )}
      </Drawer>
    </>
  );
}

const SEV: [Severity, string][] = [['info', 'Hinweis'], ['warning', 'Warnung'], ['critical', 'kritisch']];

function Rules() {
  const { gate } = usePermissions();
  const admin = gate({ role: 'admin' });
  const act = useAct();
  const run = useRun();
  const rules = useQuery({ queryKey: ['alert-rules'], queryFn: () => api.get<AlertRule[]>('/alert-rules') });
  const targets = useQuery({ queryKey: ['relay-targets'], queryFn: () => api.get<RelayTarget[]>('/relay/targets') });
  const [edit, setEdit] = useState<Partial<AlertRule> | null>(null);
  const [del, setDel] = useState<AlertRule | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const save = async () => {
    if (!edit) return;
    setBusy(true);
    setErr(null);
    const body = {
      name: edit.name ?? '', source_type: edit.source_type || null, min_severity: edit.min_severity ?? 'warning', target_id: Number(edit.target_id),
      notify_on_resolve: edit.notify_on_resolve ?? true, repeat_every_seconds: edit.repeat_every_seconds || null, enabled: edit.enabled ?? true,
    };
    try {
      await run(() => (edit.id ? api.put(`/alert-rules/${edit.id}`, body) : api.post('/alert-rules', body)), 'Regel gespeichert.', ['alert-rules']);
      setEdit(null);
    } catch (e) {
      setErr(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  const cols: Column<AlertRule>[] = [
    { id: 'name', header: 'Regel', cell: (r) => <Two top={r.name} bottom={`${r.source_type ? st.SOURCE_LABEL[r.source_type] : 'Alle Quellen'}, ab ${SEV.find(([k]) => k === r.min_severity)?.[1]}`} /> },
    { id: 'target', header: 'Ziel', cell: (r) => r.target_name },
    { id: 'repeat', header: 'Wiederholung', hide: 'md', cell: (r) => (r.repeat_every_seconds ? 'alle ' + duration(r.repeat_every_seconds, true) : 'einmal') },
    { id: 'res', header: 'Bei Erledigung', hide: 'lg', cell: (r) => (r.notify_on_resolve ? 'melden' : 'still') },
    { id: 'on', header: 'Aktiv', cell: (r) => <Switch label={`Regel ${r.name} aktiv`} checked={r.enabled} gate={admin} onChange={(v) => void act(() => api.put(`/alert-rules/${r.id}`, { ...r, enabled: v }), v ? 'Regel eingeschaltet.' : 'Regel ausgeschaltet.', ['alert-rules'])} /> },
  ];

  return (
    <>
      <div className="toolbar">
        <p className="grow muted">Eine Regel schickt Alerts ab einer Stufe an ein Ziel aus dem Webhook-Relay.</p>
        <Button variant="primary" icon={Plus} gate={admin} onClick={() => { setErr(null); setEdit({ min_severity: 'warning', notify_on_resolve: true, enabled: true }); }}>
          Regel anlegen…
        </Button>
      </div>
      <Panel flush>
        <Load q={rules} what="Die Regeln konnten nicht geladen werden.">
          {(rows) => (
            <DataTable
              label="Alert-Regeln"
              columns={cols}
              rows={rows}
              rowKey={(r) => r.id}
              onSelect={admin.ok ? (r) => { setErr(null); setEdit(r); } : undefined}
              empty={<Empty title="Noch keine Regel.">Ohne Regel bleiben Alerts in OpsPulse und werden nirgends gemeldet. Lege zuerst im Webhook-Relay ein Ziel an, dann hier eine Regel.</Empty>}
            />
          )}
        </Load>
      </Panel>
      <Drawer
        open={edit != null}
        onClose={() => setEdit(null)}
        title={edit?.id ? 'Regel bearbeiten' : 'Regel anlegen'}
        footer={
          <>
            {edit?.id && <Button variant="ghost" onClick={() => { setDel(edit as AlertRule); setEdit(null); }}>Löschen…</Button>}
            <Button onClick={() => setEdit(null)}>Abbrechen</Button>
            <Button variant="primary" busy={busy} disabled={!edit?.name || !edit?.target_id} onClick={() => void save()}>Speichern</Button>
          </>
        }
      >
        {edit && (
          <div className="form">
            {err && <p className="err" role="alert">{err}</p>}
            <TextField label="Name" value={edit.name ?? ''} onChange={(e) => setEdit({ ...edit, name: e.target.value })} />
            <SelectField label="Quelle" value={edit.source_type ?? ''} onChange={(e) => setEdit({ ...edit, source_type: e.target.value || null })}>
              <option value="">Alle Quellen</option>
              {SOURCES.map((s) => <option key={s} value={s}>{st.SOURCE_LABEL[s]}</option>)}
            </SelectField>
            <SelectField label="Ab Stufe" value={edit.min_severity ?? 'warning'} onChange={(e) => setEdit({ ...edit, min_severity: e.target.value as Severity })}>
              {SEV.map(([k, l]) => <option key={k} value={k}>{l}</option>)}
            </SelectField>
            <SelectField label="Ziel" value={edit.target_id ?? ''} onChange={(e) => setEdit({ ...edit, target_id: Number(e.target.value) })} hint={(targets.data?.length ?? 0) === 0 ? 'Noch kein Ziel vorhanden. Lege eines unter Webhook-Relay, Ziele an.' : undefined}>
              <option value="">Ziel wählen</option>
              {(targets.data ?? []).map((t) => <option key={t.id} value={t.id}>{t.name}</option>)}
            </SelectField>
            <SelectField label="Wiederholen, solange der Alert offen ist" value={edit.repeat_every_seconds ?? ''} onChange={(e) => setEdit({ ...edit, repeat_every_seconds: Number(e.target.value) || null })}>
              <option value="">nicht wiederholen</option>
              <option value="900">alle 15 Min.</option>
              <option value="3600">stündlich</option>
              <option value="21600">alle 6 Std.</option>
              <option value="86400">täglich</option>
            </SelectField>
            <Check label="Auch melden, wenn der Alert erledigt ist" checked={edit.notify_on_resolve ?? true} onChange={(v) => setEdit({ ...edit, notify_on_resolve: v })} />
          </div>
        )}
      </Drawer>
      <Confirm
        open={del != null}
        onClose={() => setDel(null)}
        title={`Regel „${del?.name}“ löschen?`}
        action="Löschen"
        danger
        onConfirm={() => run(() => api.del(`/alert-rules/${del!.id}`), 'Regel gelöscht.', ['alert-rules'])}
      >
        <p>Alerts dieser Art werden danach nicht mehr an „{del?.target_name}“ gemeldet.</p>
      </Confirm>
    </>
  );
}
