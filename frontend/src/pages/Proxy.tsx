import { useQuery } from '@tanstack/react-query';
import { FileText, Pencil, Plus, Search, Trash2, Undo2 } from 'lucide-react';
import { useEffect, useMemo, useState } from 'react';
import { useLocation, useNavigate } from 'react-router-dom';
import { CodeEditor, CodeView, useNarrow } from '@/components/code';
import { Confirm } from '@/components/confirm';
import { DiffStat, DiffView, diffStat, diffTexts, parseUnified } from '@/components/diff';
import type { Marker } from '@/components/MonacoEditor';
import { Empty, KV, Load, Mono, Notice, PageHeader, Panel } from '@/components/parts';
import { Status, StatusGlyph, Tag } from '@/components/status';
import { DataTable, Two, type Column } from '@/components/table';
import { Button, Check, Chip, Drawer, SelectField, Switch, Tabs, TextField } from '@/components/ui';
import { useAct, useRun } from '@/lib/act';
import { api, ApiError, errorText } from '@/lib/api';
import { clock, date, dateTime, daysUntil, int, plural, shortHash } from '@/lib/format';
import { usePermissions } from '@/lib/session';
import * as st from '@/lib/status';
import type { CaddyConfig, CaddySnapshot, CaddySnapshotDetail, CaddyStatus, CaddyValidation, ManagedCertificate, ProxyRoute, RoutesPreview, UpstreamSuggestion } from '@/lib/types';

const TABS = [{ id: 'file', label: 'Caddyfile und Verlauf' }, { id: 'routes', label: 'Routen' }, { id: 'certs', label: 'Zertifikate' }];
const DRAFT_KEY = 'opspulse-draft-caddyfile';
const SOURCE: Record<string, string> = { editor: 'über den Editor', routes: 'über Routen', rollback: 'Rollback', import: 'vom Host übernommen', external: 'von außen geändert' };

export default function ProxyPage() {
  const loc = useLocation();
  const nav = useNavigate();
  const tab = TABS.find((t) => loc.pathname.endsWith('/' + t.id))?.id ?? 'file';
  const { controlsOff } = usePermissions();
  const status = useQuery({ queryKey: ['caddy-status'], queryFn: () => api.get<CaddyStatus>('/caddy/status'), staleTime: 30_000 });
  const s = status.data;
  return (
    <>
      <PageHeader
        title="Proxy"
        sub={
          s ? (
            <>
              <Status st={s.admin_api_reachable ? { kind: 'ok', label: 'Caddy antwortet' } : { kind: 'crit', label: 'Die Admin-API von Caddy antwortet nicht' }} />
              {s.version ? `, Version ${s.version}` : ''}. Datei <Mono>{s.caddyfile_path}</Mono>.
            </>
          ) : (
            'Caddy als Reverse Proxy: Datei, Verlauf, Routen und Zertifikate.'
          )
        }
      />
      {controlsOff && <Notice kind="lock" title="Steuerbefehle sind abgeschaltet.">Du kannst die Caddyfile lesen, prüfen und Versionen vergleichen. Anwenden und Zurücksetzen sind gesperrt.</Notice>}
      <div className="notice mob-only"><FileText className="i" /><div className="body">Auf dem Telefon kannst du die Caddyfile lesen, Versionen vergleichen und zurücksetzen. Zum Bearbeiten brauchst du einen breiteren Bildschirm.</div></div>
      <Tabs label="Bereiche des Proxys" tabs={TABS} value={tab} onChange={(v) => nav(v === 'file' ? '/proxy' : '/proxy/' + v, { replace: true })} />
      {tab === 'file' && <FileTab />}
      {tab === 'routes' && <RoutesTab />}
      {tab === 'certs' && <CertsTab />}
    </>
  );
}

function loadDraft(): { text: string; base: string } | null {
  try {
    const raw = localStorage.getItem(DRAFT_KEY);
    return raw ? (JSON.parse(raw) as { text: string; base: string }) : null;
  } catch {
    return null;
  }
}

/** Zeilennummern aus der Ausgabe von `caddy validate` fischen, für Marker im Editor. */
function markersFrom(output: string, valid: boolean): Marker[] {
  const out: Marker[] = [];
  for (const m of output.matchAll(/(?:Caddyfile|line)[: ](\d+)[^\n]*/gi)) {
    const line = Number(m[1]);
    if (line > 0 && !out.some((x) => x.line === line)) out.push({ line, message: m[0].trim(), severity: valid ? 'warning' : 'error' });
  }
  return out.slice(0, 20);
}

function snapKind(s: CaddySnapshot): st.Kind {
  if (s.apply_status === 'failed' || s.validation_status === 'invalid') return 'crit';
  if (s.source === 'external') return 'unknown';
  if (s.apply_status === 'applied') return 'ok';
  return 'unknown';
}

function FileTab() {
  const { gate, controlsOff } = usePermissions();
  const narrow = useNarrow();
  const run = useRun();
  const applyGate = gate({ role: 'admin', via: 'agent' });
  const cfg = useQuery({ queryKey: ['caddy-config'], queryFn: () => api.get<CaddyConfig>('/caddy/config') });
  const snaps = useQuery({ queryKey: ['caddy-snapshots'], queryFn: () => api.get<CaddySnapshot[]>('/caddy/snapshots') });
  const [text, setText] = useState<string | null>(null);
  const [base, setBase] = useState<string | null>(null);
  const [sel, setSel] = useState<'draft' | number>('draft');
  /** Womit die gewählte Version verglichen wird: mit der aktiven oder mit einer beliebigen anderen. */
  const [cmp, setCmp] = useState<'active' | number>('active');
  const [check, setCheck] = useState<{ text: string; res: CaddyValidation; at: Date } | null>(null);
  const [checking, setChecking] = useState(false);
  const [checkErr, setCheckErr] = useState<string | null>(null);
  const [applying, setApplying] = useState(false);
  const [comment, setComment] = useState('');
  const [rollback, setRollback] = useState<CaddySnapshot | null>(null);
  const [applyOut, setApplyOut] = useState<string | null>(null);

  // Entwurf aus dem Browser wieder aufnehmen, sonst mit dem Stand des Hosts beginnen.
  useEffect(() => {
    if (!cfg.data || text != null) return;
    const d = loadDraft();
    if (d && d.text !== cfg.data.content) {
      setText(d.text);
      setBase(d.base);
    } else {
      setText(cfg.data.content);
      setBase(cfg.data.sha256);
    }
  }, [cfg.data, text]);

  const active = cfg.data?.content ?? '';
  const dirty = text != null && cfg.data != null && text !== active;
  const stale = dirty && base != null && cfg.data != null && base !== cfg.data.sha256;

  useEffect(() => {
    if (text == null || !cfg.data) return;
    try {
      if (text !== cfg.data.content) localStorage.setItem(DRAFT_KEY, JSON.stringify({ text, base }));
      else localStorage.removeItem(DRAFT_KEY);
    } catch {
      /* ohne Speicher bleibt der Entwurf nur im Fenster */
    }
  }, [text, base, cfg.data]);

  const draftLines = useMemo(() => (dirty && text != null ? diffTexts(active, text) : []), [dirty, text, active]);
  const stat = diffStat(draftLines);
  const snap = useQuery({ queryKey: ['caddy-snapshot', sel], queryFn: () => api.get<CaddySnapshotDetail>('/caddy/snapshots/' + sel), enabled: typeof sel === 'number', staleTime: 300_000 });
  const baseSnap = useQuery({ queryKey: ['caddy-snapshot', cmp], queryFn: () => api.get<CaddySnapshotDetail>('/caddy/snapshots/' + cmp), enabled: typeof cmp === 'number' && typeof sel === 'number', staleTime: 300_000 });
  const custom = typeof cmp === 'number' && cmp !== sel;
  const baseText = custom ? baseSnap.data?.content : active;
  const snapLines = useMemo(() => (snap.data && baseText != null ? diffTexts(baseText, snap.data.content) : []), [snap.data, baseText]);
  // Was ein Zurücksetzen kostet, bemisst sich immer an der aktiven Version.
  const lost = useMemo(() => (snap.data ? diffStat(diffTexts(active, snap.data.content)) : null), [snap.data, active]);

  const validate = async () => {
    if (text == null) return;
    setChecking(true);
    setCheckErr(null);
    try {
      const res = await api.post<CaddyValidation>('/caddy/validate', { caddyfile: text });
      setCheck({ text, res, at: new Date() });
    } catch (e) {
      if (e instanceof ApiError && e.code === 'validation_failed') {
        const out = (e.details as { output?: string } | undefined)?.output ?? e.message;
        setCheck({ text, res: { valid: false, output: out, warnings: [] }, at: new Date() });
      } else setCheckErr(errorText(e));
    } finally {
      setChecking(false);
    }
  };

  const checked = check != null && check.text === text;
  const canApply = dirty && checked && check.res.valid && !stale;
  const markers = useMemo(() => (checked ? markersFrom(check.res.output, check.res.valid) : []), [checked, check]);
  const list = snaps.data ?? [];
  const activeSnap = list.find((s) => s.is_active);

  const discard = () => {
    if (!cfg.data) return;
    setText(cfg.data.content);
    setBase(cfg.data.sha256);
    setCheck(null);
  };

  const doApply = async () => {
    setApplyOut(null);
    try {
      await run(() => api.post('/caddy/apply', { caddyfile: text, base_sha256: cfg.data!.sha256, comment }), 'Angewendet. Die neue Version ist aktiv.', ['caddy-config', 'caddy-snapshots', 'overview', 'caddy-certs']);
      try {
        localStorage.removeItem(DRAFT_KEY);
      } catch {
        /* nichts zu tun */
      }
      setText(null);
      setCheck(null);
      setComment('');
    } catch (e) {
      if (e instanceof ApiError && e.code === 'validation_failed') setApplyOut((e.details as { output?: string } | undefined)?.output ?? null);
      throw e;
    }
  };

  const editorPane = (
    <div className="editor">
      <div className="editor-bar">
        <span className="file">
          <FileText className="i" />
          <Mono>{cfg.data?.path}</Mono>
          {dirty ? <Tag kind="accent">Entwurf, +{stat.add} −{stat.del}</Tag> : controlsOff ? <Tag kind="warn">nur lesend</Tag> : <Tag>unverändert</Tag>}
        </span>
        {dirty && <Button className="c-hide-sm" variant="ghost" onClick={discard}>Verwerfen</Button>}
        <Button className="c-hide-sm" busy={checking} gate={gate({ role: 'operator' })} onClick={() => void validate()}>{checking ? 'Wird geprüft…' : 'Prüfen'}</Button>
        <Button className="c-hide-sm" variant="primary" gate={applyGate} disabled={!canApply} onClick={() => { setApplyOut(null); setApplying(true); }}>Anwenden…</Button>
      </div>
      {text != null && <CodeEditor value={text} onChange={controlsOff ? undefined : (v) => { setText(v); if (!dirty && cfg.data) setBase(cfg.data.sha256); }} language="caddyfile" readOnly={controlsOff || narrow} markers={markers} label="Caddyfile" onSave={() => void validate()} />}
      <div className="check-out">
        {checkErr ? (
          <span className="st"><StatusGlyph kind="crit" />Die Prüfung konnte nicht laufen: {checkErr}</span>
        ) : !check ? (
          <span className="subtle">{dirty ? 'Noch nicht geprüft. „Prüfen“ lässt Caddy den Entwurf lesen, ohne etwas zu ändern. Erst danach lässt er sich anwenden.' : controlsOff ? 'Nur lesend. „Prüfen“ lässt Caddy die Datei lesen, ohne etwas zu ändern.' : 'Bearbeite die Datei, prüfe sie und wende sie dann an. Strg+S prüft.'}</span>
        ) : (
          <>
            <span className="st">
              <StatusGlyph kind={check.res.valid ? 'ok' : 'crit'} />
              {check.res.valid ? 'Prüfung bestanden' : 'Prüfung fehlgeschlagen'} um {clock(check.at)}
              {!checked && <span className="subtle">, aber der Text hat sich seitdem geändert. Prüfe erneut.</span>}
            </span>
            {check.res.warnings.map((w, i) => <span className="st" key={i}><StatusGlyph kind="warn" />{w}</span>)}
            {check.res.output.trim() && <pre className="mono">{check.res.output.trim()}</pre>}
          </>
        )}
      </div>
    </div>
  );

  return (
    <Load q={cfg} what="Die Caddyfile konnte nicht geladen werden." rows={10}>
      {(c) => (
        <>
          {c.external_change_detected && <Notice kind="warn" title="Die Caddyfile wurde auf dem Host geändert, nicht über OpsPulse.">Der Stand wurde als eigene Version in den Verlauf übernommen.</Notice>}
          {stale && <Notice kind="warn" title="Die Datei hat sich geändert, seit du deinen Entwurf begonnen hast." action={<Button onClick={discard}>Entwurf verwerfen</Button>}>Dein Entwurf beruht auf einem älteren Stand. Vergleiche ihn im Verlauf mit der aktiven Version, übernimm, was du brauchst, und verwirf ihn dann.</Notice>}
          <div className="grid">
            <div className="span-8 stack">
              {sel === 'draft' ? (
                editorPane
              ) : (
                <Load q={snap} what="Die Version konnte nicht geladen werden.">
                  {(sd) => (
                    <>
                      {sd.is_active && !custom ? (
                        <div className="editor">
                          <div className="editor-bar"><span className="file"><FileText className="i" /><strong>Version {sd.id}</strong><Tag kind="ok">aktiv</Tag></span></div>
                          <CodeView text={sd.content} label={'Caddyfile, Version ' + sd.id} />
                        </div>
                      ) : (
                        <DiffView
                          lines={snapLines}
                          label={custom ? `Unterschiede zwischen Version ${cmp} und Version ${sd.id}` : `Unterschiede zwischen der aktiven Version und Version ${sd.id}`}
                          title={custom ? <><strong>Version {cmp}</strong> gegen <strong>Version {sd.id}</strong></> : <>Die aktive <strong>Version {activeSnap?.id ?? ''}</strong> gegen <strong>Version {sd.id}</strong></>}
                          empty={custom && baseSnap.isPending ? 'Lädt…' : custom ? 'Die beiden Versionen sind inhaltlich gleich.' : 'Diese Version ist inhaltlich gleich der aktiven.'}
                          action={!sd.is_active && sd.validation_status !== 'invalid' && <Button icon={Undo2} gate={applyGate} onClick={() => setRollback(sd)}>Auf Version {sd.id} zurücksetzen…</Button>}
                        />
                      )}
                      {(sd.apply_error || (sd.validation_status === 'invalid' && sd.validation_output)) && <Notice kind="crit" className="!mb-0" title={sd.apply_error ? 'Anwenden fehlgeschlagen.' : 'Von der Prüfung abgelehnt.'}><pre className="mono whitespace-pre-wrap m-0">{sd.apply_error ?? sd.validation_output}</pre></Notice>}
                    </>
                  )}
                </Load>
              )}
            </div>
            <Panel className="span-4" flush title="Verlauf" aside={<span className="subtle">{plural(list.length, 'Version', 'Versionen')}</span>}>
              {list.length > 1 && (
                <div className="compare-with">
                  <label htmlFor="caddy-compare">Vergleichen mit</label>
                  <select id="caddy-compare" className="select" value={String(cmp)} onChange={(e) => setCmp(e.target.value === 'active' ? 'active' : Number(e.target.value))}>
                    <option value="active">aktive Version{activeSnap ? ` (${activeSnap.id})` : ''}</option>
                    {list.map((v) => (
                      <option key={v.id} value={v.id}>
                        Version {v.id}, {dateTime(v.created_at)}
                      </option>
                    ))}
                  </select>
                  <span className="hint">Wähle unten eine Version. Der Vergleich zeigt, was sich von der hier gewählten zu ihr geändert hat.</span>
                </div>
              )}
              <div className="versions" role="listbox" aria-label="Versionen der Caddyfile">
                <button type="button" className="version" role="option" aria-selected={sel === 'draft'} onClick={() => setSel('draft')}>
                  <span className="st st-info"><Pencil className="i" /></span>
                  <span className="when">{dirty ? 'Dein Entwurf' : 'Editor'}</span>
                  {dirty ? <Tag kind="accent">nicht angewendet</Tag> : <span />}
                  <span className="meta">{dirty ? `+${stat.add} −${stat.del} gegenüber der aktiven Version` : 'Zeigt die aktive Datei zum Bearbeiten'}</span>
                </button>
                {list.map((s) => (
                  <button type="button" key={s.id} className="version" role="option" aria-selected={sel === s.id} onClick={() => setSel(s.id)}>
                    <span className="st"><StatusGlyph kind={snapKind(s)} /></span>
                    <span className="when">Version {s.id}, {dateTime(s.created_at)}</span>
                    {s.is_active ? <Tag kind="ok">aktiv</Tag> : s.validation_status === 'invalid' ? <Tag kind="crit">abgelehnt</Tag> : s.apply_status === 'failed' ? <Tag kind="crit">fehlgeschlagen</Tag> : s.source === 'external' ? <Tag>von außen</Tag> : <span />}
                    <span className="meta">{s.author_name}, {SOURCE[s.source] ?? s.source}{s.rollback_of_id ? ' auf Version ' + s.rollback_of_id : ''}{s.comment ? `: „${s.comment}“` : ''}</span>
                  </button>
                ))}
              </div>
            </Panel>
          </div>

          <Confirm
            open={applying}
            onClose={() => setApplying(false)}
            title="Entwurf anwenden?"
            action="Anwenden"
            busyLabel="Wird angewendet…"
            wide
            onConfirm={doApply}
            affected={[['Änderung', <DiffStat key="d" lines={draftLines} />], ['Prüfung', check ? `bestanden um ${clock(check.at)}${check.res.warnings.length ? ', ' + plural(check.res.warnings.length, 'Warnung', 'Warnungen') : ''}` : '–'], ['Beruht auf', <Mono key="b">{shortHash(c.sha256)}</Mono>]]}
            extra={
              <>
                <DiffView lines={draftLines} label="Änderungen des Entwurfs" title="Aktive Version gegen deinen Entwurf" />
                <TextField label="Kommentar für den Verlauf" value={comment} placeholder="Was ändert sich und warum?" onChange={(e) => setComment(e.target.value)} />
                {applyOut && <pre className="rules-pre mono">{applyOut}</pre>}
              </>
            }
          >
            <p>Caddy lädt die neue Caddyfile ohne Unterbrechung. Scheitert das Laden, stellt der Agent die bisherige Datei wieder her.</p>
          </Confirm>
          <Confirm
            open={rollback != null}
            onClose={() => setRollback(null)}
            title={`Auf Version ${rollback?.id} zurücksetzen?`}
            action="Zurücksetzen"
            busyLabel="Wird zurückgesetzt…"
            danger
            affected={rollback ? [['Geht verloren', lost ? `${lost.del} Zeilen der aktiven Version fallen weg, ${lost.add} kommen zurück` : '–'], ['Dein Entwurf', dirty ? 'bleibt als Entwurf liegen' : 'keiner offen']] : undefined}
            onConfirm={async () => {
              await run(() => api.post(`/caddy/snapshots/${rollback!.id}/rollback`, { comment: `Rollback auf Version ${rollback!.id}` }), 'Zurückgesetzt. Die neue Version ist aktiv.', ['caddy-config', 'caddy-snapshots', 'overview']);
              setSel('draft');
              if (!dirty) setText(null);
            }}
          >
            <p>Die Caddyfile vom {rollback ? dateTime(rollback.created_at) : ''} wird wieder aktiv. Der Verlauf bleibt erhalten, das Zurücksetzen wird eine neue Version.</p>
          </Confirm>
        </>
      )}
    </Load>
  );
}

interface RouteForm { id?: number; domain: string; path_matcher: string; upstream: string; source_container: string; tls_mode: ProxyRoute['tls_mode']; enable_compression: boolean; websocket_friendly: boolean; enabled: boolean; note: string }
const R_EMPTY: RouteForm = { domain: '', path_matcher: '', upstream: '', source_container: '', tls_mode: 'auto', enable_compression: true, websocket_friendly: true, enabled: true, note: '' };
const TLS_MODE: Record<string, string> = { auto: 'automatisch', internal: 'interne CA', off: 'aus' };

function RoutesTab() {
  const { gate } = usePermissions();
  const admin = gate({ role: 'admin' });
  const applyGate = gate({ role: 'admin', via: 'agent' });
  const act = useAct();
  const run = useRun();
  const q = useQuery({ queryKey: ['caddy-routes'], queryFn: () => api.get<ProxyRoute[]>('/caddy/routes') });
  const sugg = useQuery({ queryKey: ['caddy-suggestions'], queryFn: () => api.get<UpstreamSuggestion[]>('/caddy/upstream-suggestions'), staleTime: 60_000, retry: false });
  const preview = useQuery({ queryKey: ['caddy-routes-preview', q.dataUpdatedAt], queryFn: () => api.post<RoutesPreview>('/caddy/routes/preview'), enabled: (q.data?.length ?? 0) > 0 && gate({ role: 'operator' }).ok, retry: false });
  const [form, setForm] = useState<RouteForm | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [del, setDel] = useState<ProxyRoute | null>(null);
  const [applying, setApplying] = useState(false);
  const [comment, setComment] = useState('');
  const [sq, setSq] = useState('');

  const save = async () => {
    if (!form) return;
    setBusy(true);
    setErr(null);
    const body = { ...form, domain: form.domain.trim(), upstream: form.upstream.trim(), source_container: form.source_container || null };
    try {
      await run(() => (form.id ? api.put(`/caddy/routes/${form.id}`, body) : api.post('/caddy/routes', body)), 'Route gespeichert. Sie wird erst mit „Anwenden…“ aktiv.', ['caddy-routes']);
      setForm(null);
    } catch (e) {
      setErr(errorText(e));
    } finally {
      setBusy(false);
    }
  };
  const cols: Column<ProxyRoute>[] = [
    { id: 'domain', header: 'Domain', cell: (r) => <div className="two"><span className="mono name">{r.domain}{r.path_matcher}</span><small className="mono mob-only">{r.upstream}</small>{r.note && <small className="c-hide-sm">{r.note}</small>}</div>, sort: (r) => r.domain },
    { id: 'up', header: 'Ziel', hide: 'sm', cell: (r) => <Mono>{r.upstream}</Mono> },
    { id: 'cont', header: 'Container', hide: 'lg', cell: (r) => (r.source_container ? <Mono>{r.source_container}</Mono> : <span className="subtle">keiner</span>) },
    { id: 'tls', header: 'TLS', hide: 'lg', cell: (r) => TLS_MODE[r.tls_mode] },
    { id: 'on', header: 'Aktiv', cell: (r) => <Switch label={`Route ${r.domain} aktiv`} checked={r.enabled} gate={admin} onChange={(v) => void act(() => api.put(`/caddy/routes/${r.id}`, { ...r, enabled: v }), v ? 'Route eingeschaltet. Wirkt nach dem Anwenden.' : 'Route ausgeschaltet. Wirkt nach dem Anwenden.', ['caddy-routes'])} /> },
    { id: 'act', header: 'Aktionen', srOnly: true, hide: 'sm', cell: (r) => <div className="row-actions"><Button variant="ghost" iconOnly icon={Trash2} label={`Route ${r.domain} löschen…`} gate={admin} onClick={() => setDel(r)} /></div> },
  ];
  const pending = preview.data?.changed ?? false;
  const previewLines = useMemo(() => (preview.data ? parseUnified(preview.data.diff) : []), [preview.data]);
  const free = useMemo(() => {
    const n = sq.trim().toLowerCase();
    const seen = new Set<string>();
    return (sugg.data ?? [])
      .filter((s) => !s.already_routed && s.state === 'running')
      .filter((s) => !n || s.container.toLowerCase().includes(n) || s.upstream.includes(n))
      .filter((s) => (seen.has(s.container + s.upstream) ? false : (seen.add(s.container + s.upstream), true)));
  }, [sugg.data, sq]);

  return (
    <>
      {pending && (
        <Notice kind="warn" title="Die Routen weichen von der aktiven Caddyfile ab." action={<Button variant="primary" gate={applyGate} onClick={() => setApplying(true)}>Anwenden…</Button>}>
          Änderungen an Routen werden erst aktiv, wenn du sie anwendest. <DiffStat lines={previewLines} />
        </Notice>
      )}
      <div className="toolbar">
        <p className="grow muted">Routen schreibt OpsPulse in einen eigenen Abschnitt der Caddyfile. Alles außerhalb davon bleibt unberührt.</p>
        <Button variant="primary" icon={Plus} gate={admin} onClick={() => { setErr(null); setSq(''); setForm(R_EMPTY); }}>Route anlegen…</Button>
      </div>
      <Panel flush>
        <Load q={q} what="Die Routen konnten nicht geladen werden.">
          {(rows) => (
            <DataTable label="Routen" columns={cols} rows={rows} rowKey={(r) => r.id} onSelect={admin.ok ? (r) => { setErr(null); setSq(''); setForm({ id: r.id, domain: r.domain, path_matcher: r.path_matcher, upstream: r.upstream, source_container: r.source_container ?? '', tls_mode: r.tls_mode, enable_compression: r.enable_compression, websocket_friendly: r.websocket_friendly, enabled: r.enabled, note: r.note }); } : undefined}
              empty={<Empty title="Noch keine Route aus OpsPulse.">Was von Hand in der Caddyfile steht, bleibt dort und erscheint hier nicht. Lege eine Route an, um einen Container unter einer Domain erreichbar zu machen.</Empty>} />
          )}
        </Load>
      </Panel>
      <Drawer open={form != null} onClose={() => setForm(null)} title={form?.id ? 'Route bearbeiten' : 'Route anlegen'} footer={<><Button onClick={() => setForm(null)}>Abbrechen</Button><Button variant="primary" busy={busy} disabled={!form?.domain.trim() || !form?.upstream.trim()} onClick={() => void save()}>Speichern</Button></>}>
        {form && (
          <div className="form">
            {err && <Notice kind="crit" className="!mb-0">{err}</Notice>}
            <TextField mono label="Domain" value={form.domain} placeholder="cloud.example.internal" autoCapitalize="none" onChange={(e) => setForm({ ...form, domain: e.target.value })} />
            <TextField mono label="Pfad" value={form.path_matcher} placeholder="leer: alle Pfade" onChange={(e) => setForm({ ...form, path_matcher: e.target.value })} hint="Zum Beispiel /api/*" />
            <TextField mono label="Ziel" value={form.upstream} placeholder="127.0.0.1:8080" autoCapitalize="none" onChange={(e) => setForm({ ...form, upstream: e.target.value, source_container: '' })} />
            <div className="field">
              <span className="label">Vorschläge aus laufenden Containern, noch ohne Route</span>
              <div className="input-icon"><Search className="i" /><input className="input" type="search" placeholder="Container suchen" aria-label="Vorschläge durchsuchen" value={sq} onChange={(e) => setSq(e.target.value)} /></div>
              <div className="chips" style={{ maxHeight: '9rem', overflowY: 'auto' }}>
                {free.slice(0, 30).map((s) => (
                  <Chip key={s.container + s.upstream} pressed={form.upstream === s.upstream} onClick={() => setForm({ ...form, upstream: s.upstream, source_container: s.container })}>
                    <span className="mono" title={s.container}>{s.container.length > 24 ? s.container.slice(0, 22) + '…' : s.container} :{s.upstream.split(':').pop()}</span>
                  </Chip>
                ))}
                {free.length === 0 && <span className="subtle">{sugg.isPending ? 'Lädt…' : 'Kein passender Container mit veröffentlichtem Port.'}</span>}
              </div>
            </div>
            <SelectField label="TLS" value={form.tls_mode} onChange={(e) => setForm({ ...form, tls_mode: e.target.value as ProxyRoute['tls_mode'] })}>
              <option value="auto">Automatisch (ACME)</option>
              <option value="internal">Interne CA von Caddy</option>
              <option value="off">Aus, nur HTTP</option>
            </SelectField>
            <Check label="Antworten komprimieren" checked={form.enable_compression} onChange={(v) => setForm({ ...form, enable_compression: v })} />
            <Check label="WebSocket durchreichen" checked={form.websocket_friendly} onChange={(v) => setForm({ ...form, websocket_friendly: v })} />
            <Check label="Route aktiv" checked={form.enabled} onChange={(v) => setForm({ ...form, enabled: v })} />
            <TextField label="Notiz" value={form.note} onChange={(e) => setForm({ ...form, note: e.target.value })} />
            <p className="hint subtle">Die Route wird zuerst nur gespeichert. Aktiv wird sie mit „Anwenden…“, nach einem Blick auf die Vorschau.</p>
          </div>
        )}
      </Drawer>
      <Confirm open={applying} onClose={() => setApplying(false)} title="Routen anwenden?" action="Anwenden" busyLabel="Wird angewendet…" wide
        onConfirm={() => run(() => api.post('/caddy/routes/apply', { base_sha256: preview.data!.base_sha256, comment }), 'Angewendet. Die Routen sind aktiv.', ['caddy-routes', 'caddy-config', 'caddy-snapshots', 'overview']).then(() => setComment(''))}
        extra={<><DiffView lines={previewLines} label="Vorschau der Caddyfile" title="Aktive Caddyfile gegen die Fassung mit deinen Routen" /><TextField label="Kommentar für den Verlauf" value={comment} onChange={(e) => setComment(e.target.value)} /></>}>
        <p>OpsPulse schreibt den Abschnitt der Routen neu, lässt Caddy die Datei prüfen und lädt sie. Scheitert das, bleibt die bisherige Datei aktiv.</p>
      </Confirm>
      <Confirm open={del != null} onClose={() => setDel(null)} title={<>Route <Mono>{del?.domain}</Mono> löschen?</>} action="Löschen" danger onConfirm={() => run(() => api.del(`/caddy/routes/${del!.id}`), 'Route gelöscht. Wirkt nach dem Anwenden.', ['caddy-routes'])}>
        <p>Die Route verschwindet aus der Liste. Erreichbar bleibt die Domain, bis du die Routen anwendest.</p>
      </Confirm>
    </>
  );
}

function CertsTab() {
  const q = useQuery({ queryKey: ['caddy-certs'], queryFn: () => api.get<ManagedCertificate[]>('/caddy/certificates'), staleTime: 60_000 });
  const [search, setSearch] = useState('');
  const [only, setOnly] = useState(false);
  const [sel, setSel] = useState<ManagedCertificate | null>(null);
  const rows = useMemo(() => {
    const n = search.trim().toLowerCase();
    return (q.data ?? [])
      .map((c) => ({ ...c, days: daysUntil(c.not_after) }))
      .filter((c) => !only || (c.days ?? 99) < 30)
      .filter((c) => !n || c.subjects.some((s) => s.toLowerCase().includes(n)) || c.issuer.toLowerCase().includes(n))
      .sort((a, b) => (a.days ?? 9999) - (b.days ?? 9999));
  }, [q.data, search, only]);
  type Row = (typeof rows)[number];
  const cols: Column<Row>[] = [
    { id: 'state', header: 'Zustand', cell: (c) => <Status st={st.certDays(c.days)} hideLabelBelow="sm" />, sort: (c) => c.days },
    { id: 'dom', header: 'Domain', cell: (c) => <Two mono top={c.subjects[0] ?? '–'} bottom={c.subjects.length > 1 ? `und ${c.subjects.length - 1} weitere` : undefined} />, sort: (c) => c.subjects[0] },
    { id: 'iss', header: 'Aussteller', hide: 'md', cell: (c) => <>{c.issuer} <span className="subtle">({c.issuer_kind === 'acme' ? 'ACME' : c.issuer_kind === 'internal' ? 'intern' : 'andere'})</span></> },
    { id: 'from', header: 'Gültig ab', hide: 'lg', cell: (c) => <Mono>{date(c.not_before)}</Mono> },
    { id: 'to', header: 'Läuft ab', hide: 'sm', cell: (c) => <Mono>{date(c.not_after)}</Mono>, sort: (c) => c.not_after },
    { id: 'rest', header: 'Rest', num: true, cell: (c) => (c.days == null ? '–' : c.days < 0 ? 'abgelaufen' : plural(c.days, 'Tag', 'Tage')), sort: (c) => c.days },
  ];
  const soon = (q.data ?? []).filter((c) => (daysUntil(c.not_after) ?? 99) < 30).length;
  return (
    <>
      <div className="toolbar">
        <div className="chips" role="group" aria-label="Filter">
          <Chip pressed={!only} onClick={() => setOnly(false)} count={q.data?.length}>Alle</Chip>
          <Chip pressed={only} onClick={() => setOnly(true)} count={soon}><StatusGlyph kind="warn" />Unter 30 Tagen</Chip>
        </div>
        <div className="input-icon grow"><Search className="i" /><input className="input" type="search" placeholder="Domain oder Aussteller" aria-label="Zertifikate suchen" value={search} onChange={(e) => setSearch(e.target.value)} /></div>
      </div>
      <Panel flush>
        <Load q={q} what="Die Zertifikate konnten nicht geladen werden." rows={8}>
          {() => <DataTable label="Zertifikate aus Caddys Speicher" columns={cols} rows={rows} rowKey={(c) => c.storage_path} onSelect={setSel} empty={<Empty title="Kein Zertifikat passt zum Filter." />} />}
        </Load>
      </Panel>
      <p className="subtle mt-3">Caddy erneuert Zertifikate von selbst, meist 30 Tage vor dem Ablauf. Bleibt eines darunter stehen, klemmt die Erneuerung. {q.data ? int(q.data.length) + ' Zertifikate im Speicher.' : ''}</p>
      <Drawer open={sel != null} onClose={() => setSel(null)} title={<Mono>{sel?.subjects[0]}</Mono>}>
        {sel && <KV items={[['Namen', <Mono key="n">{sel.subjects.join(', ')}</Mono>], ['Aussteller', sel.issuer], ['Gültig', `${date(sel.not_before)} bis ${date(sel.not_after)}`], ['Seriennummer', <span key="s" className="hash">{sel.serial_hex}</span>], ['Speicherpfad', <Mono key="p">{sel.storage_path}</Mono>]]} />}
      </Drawer>
    </>
  );
}
