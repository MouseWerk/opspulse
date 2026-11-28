import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

export const BASE = process.env.OPSPULSE_E2E_URL ?? 'http://127.0.0.1:7481';
export const USER = process.env.OPSPULSE_E2E_USER ?? 'admin';
export const PASSWORD = process.env.OPSPULSE_E2E_PASSWORD ?? '';
const here = dirname(fileURLToPath(import.meta.url));
export const LIB_DIR = here;
export const STATE_DIR = join(here, '..', '.state');
export const STORAGE = join(STATE_DIR, 'storage.json');
export const DATA = join(STATE_DIR, 'data.json');

/** Was das Setup angelegt oder gefunden hat. */
export interface TestData {
  heartbeats: number[];
  tls: number[];
  drift: number[];
  files: number[];
  relaySources: number[];
  relayTargets: number[];
  relayRoutes: number[];
  alertRules: number[];
  managedUnits: number[];
  caddyRoutes: number[];
  container: string | null;
  unit: string | null;
  quadlet: string | null;
  readOnly: boolean;
}

export function loadData(): TestData {
  return JSON.parse(readFileSync(DATA, 'utf8')) as TestData;
}

export const WIDTHS: [number, number][] = [
  [360, 740],
  [390, 844],
  [768, 1024],
  [1024, 768],
  [1440, 900],
  [1920, 1080],
];
export const THEMES = ['dark', 'light'] as const;

export interface RouteDef { name: string; path: (d: TestData) => string | null }

const fixed = (name: string, path: string): RouteDef => ({ name, path: () => path });
const enc = encodeURIComponent;

/**
 * Alle Routen der App. Detailseiten nehmen den ersten Eintrag ihrer Liste; den kennt erst das
 * Setup, deshalb wird der Pfad zur Laufzeit gebildet. Fehlt der Eintrag, wird der Test übersprungen.
 */
export const ROUTES: RouteDef[] = [
  fixed('uebersicht', '/'),
  fixed('alerts-offen', '/alerts'),
  fixed('alerts-erledigt', '/alerts?tab=resolved'),
  fixed('alerts-regeln', '/alerts?tab=rules'),
  fixed('container', '/containers'),
  { name: 'container-detail', path: (d) => (d.container ? '/containers/' + enc(d.container) : null) },
  { name: 'container-verlauf', path: (d) => (d.container ? '/containers/' + enc(d.container) + '?tab=history' : null) },
  fixed('quadlets', '/quadlets'),
  { name: 'quadlet-detail', path: (d) => (d.quadlet ? '/quadlets/' + enc(d.quadlet) : null) },
  fixed('proxy-caddyfile', '/proxy'),
  fixed('proxy-routen', '/proxy/routes'),
  fixed('proxy-zertifikate', '/proxy/certs'),
  fixed('units-angeheftet', '/units'),
  fixed('units-alle', '/units?tab=all'),
  fixed('units-journal', '/units?tab=journal'),
  { name: 'unit-detail', path: (d) => (d.unit ? '/units/' + enc(d.unit) : null) },
  fixed('telemetrie', '/host'),
  fixed('ports', '/host/ports'),
  fixed('updates', '/host/updates'),
  fixed('firewall', '/security/firewall'),
  fixed('selinux', '/security/selinux'),
  fixed('sitzungen', '/security/sessions'),
  fixed('logins', '/security/logins'),
  fixed('heartbeats', '/heartbeats'),
  { name: 'heartbeat-detail', path: (d) => (d.heartbeats[0] ? '/heartbeats/' + d.heartbeats[0] : null) },
  fixed('tls', '/tls'),
  { name: 'tls-detail', path: (d) => (d.tls[0] ? '/tls/' + d.tls[0] : null) },
  fixed('drift', '/drift'),
  { name: 'drift-detail', path: (d) => (d.drift[0] ? '/drift/' + d.drift[0] : null) },
  fixed('files', '/files'),
  fixed('relay-zustellungen', '/relay'),
  fixed('relay-quellen', '/relay/sources'),
  fixed('relay-ziele', '/relay/targets'),
  fixed('relay-weiterleitungen', '/relay/routes'),
  fixed('audit', '/audit'),
  fixed('benutzer', '/users'),
  fixed('tokens', '/tokens'),
  fixed('konto', '/account'),
  fixed('einstellungen', '/settings'),
  fixed('nicht-gefunden', '/gibt-es-nicht'),
];
