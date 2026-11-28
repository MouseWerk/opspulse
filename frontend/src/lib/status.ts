// Zuordnung der Zustände aus der API auf die fünf Bedeutungen der Oberfläche (CONCEPT.md 6.2).
import type { ActiveState, ContainerInfo, DriftStatus, HeartbeatStatus, Severity, TlsStatus } from './types';

export type Kind = 'ok' | 'warn' | 'crit' | 'unknown' | 'paused' | 'new' | 'info';
export interface St { kind: Kind; label: string }

export const rank: Record<Kind, number> = { crit: 0, warn: 1, unknown: 3, new: 3, paused: 4, info: 2, ok: 5 };

export function heartbeat(s: HeartbeatStatus): St {
  switch (s) {
    case 'up': return { kind: 'ok', label: 'pünktlich' };
    case 'late': return { kind: 'warn', label: 'verspätet' };
    case 'down': return { kind: 'crit', label: 'ausgeblieben' };
    case 'failed': return { kind: 'crit', label: 'fehlgeschlagen' };
    case 'paused': return { kind: 'paused', label: 'pausiert' };
    default: return { kind: 'new', label: 'neu' };
  }
}

export function container(c: Pick<ContainerInfo, 'state' | 'health' | 'zombie' | 'exit_code'>): St & { reason: string } {
  if (c.zombie) {
    const z = c.zombie;
    const reason = z.kind === 'unhealthy' ? 'unhealthy' : z.kind === 'restart_loop' ? 'Neustart-Schleife' : 'hängt im Neustart';
    return { kind: 'crit', label: 'Zombie', reason };
  }
  switch (c.state) {
    case 'running':
      if (c.health === 'starting') return { kind: 'unknown', label: 'startet', reason: 'Health-Check läuft an' };
      return { kind: 'ok', label: 'läuft', reason: c.health === 'healthy' ? 'healthy' : 'kein Health-Check' };
    case 'paused': return { kind: 'paused', label: 'pausiert', reason: '' };
    case 'restarting': return { kind: 'warn', label: 'startet neu', reason: '' };
    case 'created': return { kind: 'new', label: 'angelegt', reason: 'noch nie gestartet' };
    case 'exited':
    case 'stopped':
      if (c.exit_code && c.exit_code !== 0) return { kind: 'crit', label: 'abgestürzt', reason: 'Exit-Code ' + c.exit_code };
      return { kind: 'unknown', label: 'beendet', reason: 'Exit-Code 0' };
    case 'dead': return { kind: 'crit', label: 'tot', reason: '' };
    default: return { kind: 'unknown', label: c.state, reason: '' };
  }
}

export function observation(state: string, health: string | null): Kind {
  if (health === 'unhealthy' || state === 'dead') return 'crit';
  if (state === 'restarting') return 'warn';
  if (state === 'running') return health === 'starting' ? 'warn' : 'ok';
  if (state === 'paused') return 'paused';
  return 'unknown';
}

export function unit(s: ActiveState | null | undefined, sub?: string): St {
  switch (s) {
    case 'active': return { kind: 'ok', label: sub && sub !== 'running' ? 'aktiv (' + sub + ')' : 'aktiv' };
    case 'failed': return { kind: 'crit', label: 'fehlgeschlagen' };
    case 'maintenance': return { kind: 'warn', label: 'Wartung' };
    case 'reloading': return { kind: 'warn', label: 'lädt neu' };
    case 'refreshing': return { kind: 'warn', label: 'aktualisiert' };
    case 'activating': return { kind: 'unknown', label: 'startet' };
    case 'deactivating': return { kind: 'unknown', label: 'stoppt' };
    case 'inactive': return { kind: 'unknown', label: 'inaktiv' };
    default: return { kind: 'unknown', label: 'unbekannt' };
  }
}

export function tls(s: TlsStatus, enabled = true): St {
  if (!enabled) return { kind: 'paused', label: 'Prüfung aus' };
  switch (s) {
    case 'ok': return { kind: 'ok', label: 'gültig' };
    case 'warning': return { kind: 'warn', label: 'läuft bald ab' };
    case 'critical': return { kind: 'crit', label: 'läuft ab' };
    case 'expired': return { kind: 'crit', label: 'abgelaufen' };
    case 'invalid': return { kind: 'crit', label: 'ungültig' };
    case 'unreachable': return { kind: 'crit', label: 'nicht erreichbar' };
    default: return { kind: 'unknown', label: 'noch nicht geprüft' };
  }
}

export function certDays(days: number | null): St {
  if (days == null) return { kind: 'unknown', label: 'unbekannt' };
  if (days < 0) return { kind: 'crit', label: 'abgelaufen' };
  if (days < 3) return { kind: 'crit', label: 'läuft ab' };
  if (days < 30) return { kind: 'warn', label: 'läuft bald ab' };
  return { kind: 'ok', label: 'gültig' };
}

export function drift(s: DriftStatus, enabled = true): St {
  if (!enabled) return { kind: 'paused', label: 'Überwachung aus' };
  switch (s) {
    case 'in_sync': return { kind: 'ok', label: 'unverändert' };
    case 'drifted': return { kind: 'warn', label: 'weicht ab' };
    case 'missing': return { kind: 'crit', label: 'fehlt' };
    case 'error': return { kind: 'crit', label: 'Fehler' };
    case 'not_allowed': return { kind: 'unknown', label: 'nicht freigegeben' };
    default: return { kind: 'unknown', label: 'noch nicht geprüft' };
  }
}

export function severity(s: Severity): St {
  if (s === 'critical') return { kind: 'crit', label: 'kritisch' };
  if (s === 'warning') return { kind: 'warn', label: 'Warnung' };
  return { kind: 'info', label: 'Hinweis' };
}

export function delivery(s: string): St {
  switch (s) {
    case 'delivered': return { kind: 'ok', label: 'zugestellt' };
    case 'failed': return { kind: 'warn', label: 'Wiederholung geplant' };
    case 'dead': return { kind: 'crit', label: 'aufgegeben' };
    case 'in_flight': return { kind: 'unknown', label: 'wird zugestellt' };
    default: return { kind: 'unknown', label: 'wartet' };
  }
}

export function journalLevel(p: string | null | undefined): 'err' | 'warn' | 'debug' | 'info' {
  switch (p) {
    case 'emerg': case 'alert': case 'crit': case 'err': return 'err';
    case 'warning': return 'warn';
    case 'debug': return 'debug';
    default: return 'info';
  }
}

export const ROLE_LABEL: Record<string, string> = { viewer: 'Betrachter', operator: 'Operator', admin: 'Admin' };
export const SOURCE_LABEL: Record<string, string> = {
  heartbeat: 'Heartbeat', tls: 'TLS-Radar', drift: 'Config-Drift', container: 'Container', unit: 'Systemd',
  updates: 'Updates', reboot: 'Neustart', agent: 'Agent', disk: 'Platte',
};
export const SOURCE_ROUTE: Record<string, string> = {
  heartbeat: '/heartbeats', tls: '/tls', drift: '/drift', container: '/containers', unit: '/units',
  updates: '/host/updates', reboot: '/host/updates', agent: '/settings', disk: '/host',
};
