import { useQuery } from '@tanstack/react-query';
import { FileCog, Plus, Trash2 } from 'lucide-react';
import { useEffect, useMemo, useState } from 'react';
import { Link, Route, Routes, useNavigate, useParams, useSearchParams } from 'react-router-dom';
import { CodeEditor, useNarrow } from '@/components/code';
import { Confirm } from '@/components/confirm';
import { DiffStat, DiffView, diffStat, diffTexts } from '@/components/diff';
import { Empty, KV, Load, Mono, Notice, PageHeader, Panel, Rel } from '@/components/parts';
import { Status, Tag } from '@/components/status';
import { DataTable, Two, type Column } from '@/components/table';
import { Button, Check, Chip, Modal, SelectField, TextField } from '@/components/ui';
import { useRun } from '@/lib/act';
import { api, ApiError, errorText } from '@/lib/api';
import { bytes, shortHash } from '@/lib/format';
import { usePermissions } from '@/lib/session';
import * as st from '@/lib/status';
import type { QuadletEntry, QuadletFile } from '@/lib/types';

const KINDS = ['container', 'network', 'volume', 'pod', 'kube', 'image', 'build'];
const TEMPLATE: Record<string, string> = {
  container: '[Unit]\nDescription=\n\n[Container]\nImage=\nContainerName=\nPublishPort=127.0.0.1:8080:80\n\n[Service]\nRestart=on-failure\n\n[Install]\nWantedBy=multi-user.target\n',
  network: '[Network]\nNetworkName=\n',
  volume: '[Volume]\nVolumeName=\n',
  pod: '[Pod]\nPodName=\n',
};

export default function QuadletsPage() {
  return (
    <Routes>
      <Route index element={<QuadletList />} />
      <Route path=":name" element={<QuadletEdit />} />
    </Routes>
  );
}

function QuadletList() {
  const { gate, host, controlsOff } = usePermissions();
  const nav = useNavigate();
  const [sp, setSp] = useSearchParams();
  const user = sp.get('user') ?? '';
  const g = gate({ role: 'admin', via: 'agent' });
  const q = useQuery({ queryKey: ['quadlets', user], queryFn: () => api.get<QuadletEntry[]>('/quadlets', { user }) });
  const [create, setCreate] = useState<{ name: string; kind: string } | null>(null);
  const users = host?.quadlet_users ?? [];
  const cols: Column<QuadletEntry>[] = [
    { id: 'name', header: 'Datei', cell: (e) => <Two mono top={e.name} bottom={e.path} />, sort: (e) => e.name },
    { id: 'unit', header: 'Erzeugte Unit', cell: (e) => <div className="two"><Link className="mono" to={'/units/' + encodeURIComponent(e.service_name) + (user ? '?user=' + user : '')}>{e.service_name}</Link><small><Status st={st.unit(e.service_state)} /></small></div> },
    { id: 'mod', header: 'Geändert', hide: 'md', cell: (e) => <Rel at={e.modified_at} />, sort: (e) => e.modified_at },
    { id: 'size', header: 'Größe', num: true, hide: 'lg', cell: (e) => bytes(e.size_bytes) },
  ];
  const fileName = create ? create.name.trim().replace(/\.[a-z]+$/, '') + '.' + create.kind : '';
  return (
    <>
      <PageHeader title="Quadlets" sub="Dateien, aus denen systemd Container, Netze und Volumes erzeugt." actions={<Button variant="primary" icon={Plus} gate={g} onClick={() => setCreate({ name: '', kind: 'container' })}>Quadlet anlegen…</Button>} />
      {controlsOff && <Notice kind="lock" title="Steuerbefehle sind abgeschaltet.">Quadlets öffnen sich nur zum Lesen. Speichern und Löschen sind gesperrt.</Notice>}
      {users.length > 0 && (
        <div className="toolbar">
          <div className="chips" role="group" aria-label="Geltungsbereich">
            <Chip pressed={!user} onClick={() => setSp({}, { replace: true })}>System</Chip>
            {users.map((u) => <Chip key={u} pressed={user === u} onClick={() => setSp({ user: u }, { replace: true })}>Benutzer {u}</Chip>)}
          </div>
        </div>
      )}
      <Panel flush>
        <Load q={q} what="Die Quadlets konnten nicht geladen werden.">
          {(rows) => (
            <DataTable label="Quadlets" columns={cols} rows={rows} rowKey={(e) => e.name} href={(e) => '/quadlets/' + encodeURIComponent(e.name) + (user ? '?user=' + user : '')}
              empty={<Empty title="Auf diesem Host gibt es noch kein Quadlet.">Quadlets liegen unter <Mono>/etc/containers/systemd</Mono>. Container, die anders gestartet wurden, findest du unter <Link to="/containers">Container</Link>.</Empty>} />
          )}
        </Load>
      </Panel>
      <Modal open={create != null} onClose={() => setCreate(null)} title="Quadlet anlegen" footer={<><Button onClick={() => setCreate(null)}>Abbrechen</Button><Button variant="primary" disabled={!/^[A-Za-z0-9][\w.@-]*$/.test(create?.name.trim() ?? '')} onClick={() => nav('/quadlets/' + encodeURIComponent(fileName) + '?new=1' + (user ? '&user=' + user : ''))}>Weiter zum Editor</Button></>}>
        {create && (
          <div className="form">
            <TextField mono label="Name" value={create.name} placeholder="nextcloud" autoCapitalize="none" onChange={(e) => setCreate({ ...create, name: e.target.value })} hint={fileName ? <>Die Datei heißt <Mono>{fileName}</Mono>.</> : undefined} />
            <SelectField label="Art" value={create.kind} onChange={(e) => setCreate({ ...create, kind: e.target.value })}>
              {KINDS.map((k) => <option key={k} value={k}>.{k}</option>)}
            </SelectField>
          </div>
        )}
      </Modal>
    </>
  );
}

function QuadletEdit() {
  const { name = '' } = useParams();
  const [sp] = useSearchParams();
  const user = sp.get('user') ?? '';
  const isNew = sp.get('new') === '1';
  const nav = useNavigate();
  const narrow = useNarrow();
  const { gate, controlsOff } = usePermissions();
  const g = gate({ role: 'admin', via: 'agent' });
  const run = useRun();
  const q = useQuery({ queryKey: ['quadlet', name, user], queryFn: () => api.get<QuadletFile>('/quadlets/' + encodeURIComponent(name), { user }), enabled: !isNew, retry: false });
  const kind = name.split('.').pop() ?? 'container';
  const [text, setText] = useState<string | null>(isNew ? (TEMPLATE[kind] ?? '') : null);
  const [saving, setSaving] = useState(false);
  const [reload, setReload] = useState(true);
  const [del, setDel] = useState(false);
  const [result, setResult] = useState<string | null>(null);
  const [conflict, setConflict] = useState(false);

  useEffect(() => {
    if (q.data && text == null) setText(q.data.content);
  }, [q.data, text]);

  const original = isNew ? '' : (q.data?.content ?? '');
  const dirty = text != null && text !== original;
  const lines = useMemo(() => (dirty && text != null ? diffTexts(original, text) : []), [dirty, text, original]);
  const stat = diffStat(lines);
  const entry = q.data?.entry;
  const readOnly = controlsOff || !g.ok || narrow;

  const save = async () => {
    setConflict(false);
    try {
      const res = await api.put<{ generator_output: string; daemon_reloaded: boolean }>('/quadlets/' + encodeURIComponent(name), { content: text, expected_sha256: isNew ? undefined : entry?.sha256, daemon_reload: reload }, { user });
      await run(async () => undefined, res.daemon_reloaded ? 'Gespeichert, systemd neu geladen.' : 'Gespeichert.', ['quadlets', 'quadlet']);
      setResult(res.generator_output || 'Der Generator hat nichts gemeldet.');
      if (isNew) nav('/quadlets/' + encodeURIComponent(name) + (user ? '?user=' + user : ''), { replace: true });
      setText(null);
    } catch (e) {
      if (e instanceof ApiError && e.code === 'conflict') setConflict(true);
      throw e;
    }
  };

  const crumbs = [{ to: '/quadlets' + (user ? '?user=' + user : ''), label: 'Quadlets' }, { label: name }];
  return (
    <>
      <PageHeader
        crumbs={crumbs}
        title={<><Mono>{name}</Mono>{entry && <span style={{ fontSize: 'var(--text-base)', fontWeight: 'var(--font-weight-regular)' }}><Status st={st.unit(entry.service_state)} /></span>}</>}
        sub={entry ? <>Erzeugt die Unit <Link className="mono" to={'/units/' + encodeURIComponent(entry.service_name)}>{entry.service_name}</Link>. Geändert <Rel at={entry.modified_at} />.</> : isNew ? 'Neue Datei, noch nicht gespeichert.' : undefined}
        actions={!isNew && <Button variant="ghost" icon={Trash2} gate={g} onClick={() => setDel(true)}>Löschen…</Button>}
      />
      {controlsOff && <Notice kind="lock" title="Steuerbefehle sind abgeschaltet.">Du kannst die Datei lesen. Speichern und Löschen sind gesperrt.</Notice>}
      {narrow && !controlsOff && <Notice>Auf dem Telefon öffnet sich die Datei nur zum Lesen. Zum Bearbeiten brauchst du einen breiteren Bildschirm.</Notice>}
      {q.error && !isNew ? (
        <Notice kind="crit" title="Die Datei konnte nicht geladen werden.">{errorText(q.error)}</Notice>
      ) : text == null ? (
        <Load q={q}>{() => null}</Load>
      ) : (
        <div className="grid">
          <div className="span-8 stack">
            <div className="editor">
              <div className="editor-bar">
                <span className="file"><FileCog className="i" /><Mono>{entry?.path ?? name}</Mono>{dirty ? <Tag kind="accent">geändert, +{stat.add} −{stat.del}</Tag> : readOnly ? <Tag kind="warn">nur lesend</Tag> : <Tag>unverändert</Tag>}</span>
                {dirty && !isNew && <Button variant="ghost" className="c-hide-sm" onClick={() => setText(original)}>Verwerfen</Button>}
                <Button variant="primary" className="c-hide-sm" gate={g} disabled={!dirty} onClick={() => setSaving(true)}>Speichern…</Button>
              </div>
              <CodeEditor value={text} onChange={readOnly ? undefined : setText} language="quadlet" readOnly={readOnly} label={'Quadlet ' + name} onSave={() => dirty && g.ok && setSaving(true)} />
              <div className="check-out">
                {result ? <><span className="st"><Status st={{ kind: 'ok', label: 'Gespeichert. Ausgabe des Generators:' }} /></span><pre className="mono">{result}</pre></> : <span className="subtle">Beim Speichern prüft der Agent die Datei mit dem Quadlet-Generator und lädt systemd neu. Der Container startet dadurch nicht neu.</span>}
              </div>
            </div>
          </div>
          <aside className="span-4 stack">
            <Panel title="Datei">
              <KV items={[['Art', '.' + kind], ['Bereich', user ? 'Benutzer ' + user : 'System'], ['Größe', entry ? bytes(entry.size_bytes) : '–'], ['Hash', entry ? <span className="hash">{shortHash(entry.sha256, 16)}</span> : '–']]} />
            </Panel>
            <Panel title="Kurz erklärt">
              <p className="muted">Ein Quadlet beschreibt einen Container wie eine systemd-Unit. Abschnitte wie <Mono>[Container]</Mono> und <Mono>[Service]</Mono>, darin Zeilen <Mono>Schlüssel=Wert</Mono>. Nach dem Speichern steuerst du den Dienst unter Systemd.</p>
            </Panel>
          </aside>
        </div>
      )}
      <Confirm open={saving} onClose={() => setSaving(false)} title={<><Mono>{name}</Mono> speichern?</>} action="Speichern" busyLabel="Wird gespeichert…" wide onConfirm={save}
        affected={[['Änderung', <DiffStat key="d" lines={lines} />], ['Unit', <Mono key="u">{entry?.service_name ?? name.replace(/\.container$/, '.service')}</Mono>]]}
        extra={<><DiffView lines={lines} label="Änderungen am Quadlet" title={isNew ? 'Neue Datei' : 'Gespeicherte Fassung gegen deine Änderung'} /><Check label="systemd danach neu laden (daemon-reload)" checked={reload} onChange={setReload} />{conflict && <Notice kind="warn" className="!mb-0">Die Datei wurde inzwischen auf dem Host geändert. Lade die Seite neu, um den aktuellen Stand zu sehen. Deine Änderung geht dabei verloren, kopiere sie vorher.</Notice>}</>}>
        <p>Der Agent schreibt die Datei und lässt den Quadlet-Generator sie prüfen. Ein laufender Container wird dadurch nicht neu gestartet.</p>
      </Confirm>
      <Confirm open={del} onClose={() => setDel(false)} title={<><Mono>{name}</Mono> löschen?</>} action="Endgültig löschen" danger typeName={name}
        affected={entry ? [['Unit', <><Mono>{entry.service_name}</Mono> verschwindet nach dem Neuladen</>]] : undefined}
        onConfirm={async () => { await run(() => api.del('/quadlets/' + encodeURIComponent(name), { user, expected_sha256: entry?.sha256, daemon_reload: true }), 'Quadlet gelöscht.', ['quadlets']); nav('/quadlets'); }}>
        <p>Die Datei wird gelöscht und systemd neu geladen. Ein laufender Container läuft weiter, bis er gestoppt wird, startet danach aber nicht mehr.</p>
      </Confirm>
    </>
  );
}
