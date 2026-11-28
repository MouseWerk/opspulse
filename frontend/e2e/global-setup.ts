import { request } from '@playwright/test';
import { mkdirSync, writeFileSync } from 'node:fs';
import { BASE, DATA, PASSWORD, STATE_DIR, STORAGE, USER, type TestData } from './lib/env';
import { sweep } from './lib/cleanup';

const PREFIX = 'e2e-';

/** Meldet an, legt Testdaten über die API an und merkt sich, was wieder weg muss. */
export default async function globalSetup() {
  if (!PASSWORD) throw new Error('OPSPULSE_E2E_PASSWORD fehlt. Setze OPSPULSE_E2E_URL, OPSPULSE_E2E_USER und OPSPULSE_E2E_PASSWORD.');
  mkdirSync(STATE_DIR, { recursive: true });
  const ctx = await request.newContext({ baseURL: BASE });
  const login = await ctx.post('/api/v1/auth/login', { data: { username: USER, password: PASSWORD } });
  if (!login.ok()) throw new Error(`Anmeldung an ${BASE} fehlgeschlagen: ${login.status()} ${await login.text()}`);
  const me = (await login.json()) as { csrf_token: string; role: string };
  if (me.role !== 'admin') throw new Error('Der Testbenutzer braucht die Rolle Admin, sonst fehlen Seiten.');
  const headers = { 'X-CSRF-Token': me.csrf_token };
  const get = async <T>(path: string): Promise<T> => (await (await ctx.get('/api/v1' + path)).json()) as T;
  const post = async (path: string, data: unknown): Promise<{ id: number } & Record<string, unknown>> => {
    const r = await ctx.post('/api/v1' + path, { data, headers });
    if (!r.ok()) throw new Error(`POST ${path}: ${r.status()} ${await r.text()}`);
    return (await r.json()) as { id: number };
  };

  // Reste eines abgebrochenen Laufs zuerst wegräumen.
  await sweep(ctx, headers, PREFIX);

  const d: TestData = { heartbeats: [], tls: [], drift: [], files: [], relaySources: [], relayTargets: [], relayRoutes: [], alertRules: [], managedUnits: [], caddyRoutes: [], container: null, unit: null, quadlet: null, readOnly: true };

  const status = await get<{ read_only: boolean }>('/system/status');
  d.readOnly = status.read_only;

  // Heartbeats in allen Zuständen, die sich ohne Warten herstellen lassen.
  const hb = async (name: string, extra: Record<string, unknown> = {}) => {
    const r = await post('/heartbeats', { name: PREFIX + name, interval_seconds: 86400, grace_seconds: 1800, ...extra });
    d.heartbeats.push(r.id);
    return r as unknown as { id: number; uuid: string };
  };
  const failed = await hb('Backup der Datenbank mit einem absichtlich langen Namen', { description: 'Nächtlicher Dump', tags: ['backup', 'nachts'] });
  const up = await hb('Zertifikats-Sync');
  const paused = await hb('Offsite-Sync', { interval_seconds: 3600, grace_seconds: 600 });
  await hb('Monatsreport', { interval_seconds: 2592000 });
  const ping = (uuid: string, suffix = '', body = '') => ctx.post(`/api/v1/ping/${uuid}${suffix}`, { data: body, headers: { 'Content-Type': 'text/plain' } });
  await ping(failed.uuid, '/start');
  await ping(failed.uuid, '', 'restic: 42 GiB gesichert');
  await ping(failed.uuid, '/start');
  await ping(failed.uuid, '/2', 'restic: repository locked');
  await ping(up.uuid);
  await ping(paused.uuid);
  await ctx.post(`/api/v1/heartbeats/${paused.id}/pause`, { headers, data: {} });

  // TLS-Endpunkte auf dem Host selbst: einer antwortet nicht, einer vielleicht.
  d.tls.push((await post('/tls', { name: PREFIX + 'Nicht erreichbar', host: '127.0.0.1', port: 9 })).id);
  d.tls.push((await post('/tls', { name: PREFIX + 'Lokaler Proxy', host: '127.0.0.1', port: 443, verify_chain: false })).id);

  d.drift.push((await post('/drift', { path: '/etc/fstab', label: PREFIX + 'Dateisysteme' })).id);

  const up1 = await ctx.post('/api/v1/files', { headers, multipart: { ttl_seconds: '3600', file: { name: PREFIX + 'probe.txt', mimeType: 'text/plain', buffer: Buffer.from('Probe\n') } } });
  if (up1.ok()) d.files.push(((await up1.json()) as { id: number }).id);

  const target = await post('/relay/targets', { name: PREFIX + 'Bereitschaft', kind: 'mattermost', config: { url: 'http://127.0.0.1:9/x' } });
  d.relayTargets.push(target.id);
  const source = await post('/relay/sources', { slug: PREFIX + 'quelle', name: PREFIX + 'Backup-Skript' });
  d.relaySources.push(source.id);
  d.relayRoutes.push((await post('/relay/routes', { source_id: source.id, target_id: target.id })).id);
  await ctx.post(`/api/v1/events/${PREFIX}quelle`, { data: { title: 'Backup fertig', message: '42 GB' }, headers: { Authorization: 'Bearer ' + String(source.token), 'X-OpsPulse-Event': 'backup.finished' } });
  d.alertRules.push((await post('/alert-rules', { name: PREFIX + 'Alles an die Bereitschaft', min_severity: 'warning', target_id: target.id })).id);

  // Erste Einträge der Listen für die Detailseiten.
  const units = await get<{ name: string; active_state: string }[]>('/systemd/units?kinds=service').catch(() => []);
  d.unit = (Array.isArray(units) ? units.find((u) => u.active_state === 'active')?.name : null) ?? null;
  if (d.unit) {
    const m = await ctx.post('/api/v1/systemd/managed', { headers, data: { unit_name: d.unit, display_name: PREFIX + 'Unit' } });
    if (m.ok()) d.managedUnits.push(((await m.json()) as { id: number }).id);
  }
  const quadlets = await get<{ name: string }[]>('/quadlets').catch(() => []);
  d.quadlet = (Array.isArray(quadlets) ? quadlets[0]?.name : null) ?? null;

  // Die Containerliste braucht nach dem Start des Servers einen Moment.
  for (let i = 0; i < 40 && !d.container; i++) {
    const c = await get<{ refreshed_at: string | null; containers: { name: string }[] }>('/containers').catch(() => null);
    if (c?.refreshed_at) {
      d.container = [...c.containers].sort((a, b) => a.name.localeCompare(b.name))[0]?.name ?? null;
      break;
    }
    await new Promise((r) => setTimeout(r, 2000));
  }
  if (d.container) {
    const sugg = await get<{ container: string; upstream: string }[]>('/caddy/upstream-suggestions').catch(() => []);
    const up2 = (Array.isArray(sugg) ? sugg[0]?.upstream : null) ?? '127.0.0.1:9';
    const cr = await ctx.post('/api/v1/caddy/routes', { headers, data: { domain: PREFIX + 'probe.example.internal', upstream: up2, tls_mode: 'auto', note: 'nur für die Layout-Prüfung' } });
    if (cr.ok()) d.caddyRoutes.push(((await cr.json()) as { id: number }).id);
  }

  writeFileSync(DATA, JSON.stringify(d, null, 2));
  await ctx.storageState({ path: STORAGE });
  await ctx.dispose();
}

export { PREFIX };
