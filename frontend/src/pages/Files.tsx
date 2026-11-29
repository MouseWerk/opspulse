import { useQuery } from '@tanstack/react-query';
import { Lock, Trash2, Upload } from 'lucide-react';
import { useRef, useState, type DragEvent } from 'react';
import { Confirm } from '@/components/confirm';
import { CopyButton, CopyLine, Empty, Load, Mono, Notice, PageHeader, Panel, Rel } from '@/components/parts';
import { DataTable, Two, type Column } from '@/components/table';
import { Button, Check, Chip, SelectField, TextField } from '@/components/ui';
import { useRun } from '@/lib/act';
import { errorText, api, upload } from '@/lib/api';
import { cn } from '@/lib/cn';
import { bytes, int, relative } from '@/lib/format';
import { usePermissions } from '@/lib/session';
import type { FileDrop } from '@/lib/types';

const TTL: [number, string][] = [[3600, '1 Stunde'], [86_400, '1 Tag'], [604_800, '7 Tage'], [2_592_000, '30 Tage']];
const REASON: Record<string, string> = { expired: 'abgelaufen', manual: 'von Hand gelöscht', max_downloads: 'Abrufe erreicht' };

function randomPassword(): string {
  const chars = 'abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789';
  const buf = new Uint32Array(16);
  crypto.getRandomValues(buf);
  return [...buf].map((n) => chars[n % chars.length]).join('');
}

export function FilesPage() {
  const { gate } = usePermissions();
  const op = gate({ role: 'operator' });
  const run = useRun();
  const [deleted, setDeleted] = useState(false);
  const q = useQuery({ queryKey: ['files', deleted], queryFn: () => api.get<FileDrop[]>('/files', { include_deleted: deleted }), refetchInterval: 60_000 });
  const input = useRef<HTMLInputElement>(null);
  const [file, setFile] = useState<File | null>(null);
  const [ttl, setTtl] = useState(86_400);
  const [usePw, setUsePw] = useState(false);
  const [pw, setPw] = useState('');
  const [maxDl, setMaxDl] = useState('');
  const [over, setOver] = useState(false);
  const [progress, setProgress] = useState<{ loaded: number; total: number; started: number } | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [done, setDone] = useState<{ file: FileDrop; password: string | null } | null>(null);
  const [del, setDel] = useState<FileDrop | null>(null);
  const abort = useRef<AbortController | null>(null);

  const send = async () => {
    if (!file) return;
    setErr(null);
    setDone(null);
    const form = new FormData();
    form.append('ttl_seconds', String(ttl));
    if (usePw && pw) form.append('password', pw);
    if (maxDl) form.append('max_downloads', maxDl);
    form.append('file', file);
    abort.current = new AbortController();
    setProgress({ loaded: 0, total: file.size, started: Date.now() });
    try {
      const res = await upload<FileDrop>('/files', form, (loaded, total) => setProgress((p) => (p ? { ...p, loaded, total } : p)), abort.current.signal);
      await run(async () => undefined, 'Datei hochgeladen.', ['files']);
      setDone({ file: res, password: usePw && pw ? pw : null });
      setFile(null);
      setPw('');
      setUsePw(false);
      setMaxDl('');
    } catch (e) {
      setErr(errorText(e));
    } finally {
      setProgress(null);
    }
  };

  const onDrop = (e: DragEvent) => {
    e.preventDefault();
    setOver(false);
    const f = e.dataTransfer.files[0];
    if (f && op.ok) setFile(f);
  };

  const rate = progress && progress.loaded > 0 ? progress.loaded / Math.max(0.2, (Date.now() - progress.started) / 1000) : 0;
  const pwShort = usePw && pw.length > 0 && pw.length < 6;

  const cols: Column<FileDrop>[] = [
    { id: 'name', header: 'Datei', cell: (f) => <Two top={<span className="wrap-anywhere">{f.original_name}</span>} bottom={`${bytes(f.size_bytes)}, von ${f.uploaded_by_name}`} />, sort: (f) => f.original_name },
    {
      id: 'exp', header: deleted ? 'Zustand' : 'Läuft ab', sort: (f) => f.expires_at,
      cell: (f) => (f.deleted_at ? <span className="subtle">{REASON[f.delete_reason ?? ''] ?? 'gelöscht'}</span> : <span className="nowrap">{relative(f.expires_at)}</span>),
    },
    { id: 'dl', header: 'Abrufe', num: true, hide: 'sm', cell: (f) => (f.max_downloads ? `${f.download_count} von ${f.max_downloads}` : int(f.download_count)), sort: (f) => f.download_count },
    { id: 'pw', header: 'Schutz', hide: 'md', cell: (f) => (f.has_password ? <span className="st"><Lock className="i" />Passwort</span> : <span className="subtle">keiner</span>) },
    { id: 'up', header: 'Hochgeladen', hide: 'lg', cell: (f) => <Rel at={f.created_at} />, sort: (f) => f.created_at },
    {
      id: 'act', header: 'Aktionen', srOnly: true,
      cell: (f) => (f.deleted_at ? null : (
        <div className="row-actions">
          <CopyButton text={f.url} label="Link kopieren" />
          <Button variant="ghost" iconOnly icon={Trash2} label={`${f.original_name} löschen…`} gate={op} onClick={() => setDel(f)} />
        </div>
      )),
    },
  ];

  return (
    <>
      <PageHeader title="File-Drop" sub="Eine Datei hochladen und als Kurzlink weitergeben. Der Link läuft von selbst ab." />
      <div className="grid">
        <Panel className="span-5" title="Hochladen">
          <div className="form">
            <input ref={input} type="file" className="sr" tabIndex={-1} aria-label="Datei auswählen" onChange={(e) => setFile(e.target.files?.[0] ?? null)} />
            <div
              className={cn('dropzone', over && 'over')}
              role="button"
              tabIndex={0}
              aria-disabled={!op.ok || undefined}
              onClick={() => op.ok && input.current?.click()}
              onKeyDown={(e) => (e.key === 'Enter' || e.key === ' ') && op.ok && input.current?.click()}
              onDragOver={(e) => { e.preventDefault(); setOver(true); }}
              onDragLeave={() => setOver(false)}
              onDrop={onDrop}
            >
              <Upload className="i i-lg" />
              {file ? <span><strong className="wrap-anywhere">{file.name}</strong>, {bytes(file.size)}</span> : <span>Datei hierher ziehen oder auswählen</span>}
            </div>
            {!op.ok && <p className="hint subtle">{op.text}</p>}
            <SelectField label="Läuft ab nach" value={ttl} onChange={(e) => setTtl(Number(e.target.value))}>
              {TTL.map(([v, l]) => <option key={v} value={v}>{l}</option>)}
            </SelectField>
            <TextField label="Höchstzahl der Abrufe" type="number" min={1} value={maxDl} placeholder="unbegrenzt" onChange={(e) => setMaxDl(e.target.value)} />
            <Check label="Mit Passwort schützen" checked={usePw} onChange={(v) => { setUsePw(v); if (v && !pw) setPw(randomPassword()); }} />
            {usePw && (
              <div className="flex gap-2 items-end">
                <div style={{ flex: 1 }}><TextField mono label="Passwort" value={pw} onChange={(e) => setPw(e.target.value)} error={pwShort ? 'Mindestens 6 Zeichen.' : undefined} /></div>
                <Button onClick={() => setPw(randomPassword())}>Erzeugen</Button>
              </div>
            )}
            {progress ? (
              <div className="stack" style={{ gap: '0.375rem' }}>
                <div className="progress" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round((progress.loaded / Math.max(1, progress.total)) * 100)}><i style={{ width: (progress.loaded / Math.max(1, progress.total)) * 100 + '%' }} /></div>
                <div className="flex gap-3 items-center">
                  <span className="mono muted" style={{ flex: 1 }}>{int((progress.loaded / Math.max(1, progress.total)) * 100)} %, {bytes(rate)}/s</span>
                  <Button onClick={() => abort.current?.abort()}>Abbrechen</Button>
                </div>
              </div>
            ) : (
              <div><Button variant="primary" icon={Upload} gate={op} disabled={!file || pwShort} onClick={() => void send()}>Hochladen</Button></div>
            )}
            {err && <Notice kind="crit" className="!mb-0">{err}</Notice>}
          </div>
        </Panel>
        <div className="span-7 stack">
          {done && (
            <Panel title="Dein Link">
              <div className="form">
                <p><strong className="wrap-anywhere">{done.file.original_name}</strong> ist hochgeladen und {relative(done.file.expires_at)} nicht mehr abrufbar.</p>
                <CopyLine text={done.file.url} label="Link kopieren" />
                {done.password && (
                  <>
                    <span className="label">Passwort</span>
                    <CopyLine text={done.password} label="Passwort kopieren" />
                    <p className="hint subtle">Das Passwort siehst du nur jetzt. Gib es auf einem anderen Weg weiter als den Link.</p>
                  </>
                )}
              </div>
            </Panel>
          )}
          <div className="toolbar !mb-0">
            <div className="chips" role="group" aria-label="Filter">
              <Chip pressed={!deleted} onClick={() => setDeleted(false)}>Abrufbar</Chip>
              <Chip pressed={deleted} onClick={() => setDeleted(true)}>Auch abgelaufene und gelöschte</Chip>
            </div>
          </div>
          <Panel flush>
            <Load q={q} what="Die Dateien konnten nicht geladen werden.">
              {(rows) => <DataTable label="Dateien" columns={cols} rows={rows} rowKey={(f) => f.id} empty={<Empty title="Keine Datei abrufbar.">Was du hochlädst, erscheint hier mit seinem Link.</Empty>} />}
            </Load>
          </Panel>
        </div>
      </div>
      <Confirm open={del != null} onClose={() => setDel(null)} title={<>„{del?.original_name}“ löschen?</>} action="Löschen" danger onConfirm={() => run(() => api.del(`/files/${del!.id}`), 'Datei gelöscht.', ['files'])} affected={del ? [['Link', <Mono key="l">{del.url}</Mono>], ['Abrufe bisher', int(del.download_count)]] : undefined}>
        <p>Der Link funktioniert danach nicht mehr.</p>
      </Confirm>
      <p className="subtle mt-3">Wer den Link hat, kann die Datei laden. Für Vertrauliches nimm ein Passwort.</p>
    </>
  );
}
