import { useQuery, useQueryClient } from '@tanstack/react-query';
import { useCallback, useMemo } from 'react';
import { api, ApiError, setCsrf } from './api';
import type { Me, Role, SystemStatus } from './types';
import { ROLE_LABEL } from './status';

export function useMe() {
  return useQuery<Me | null>({
    queryKey: ['me'],
    queryFn: async () => {
      try {
        const me = await api.get<Me>('/auth/me');
        setCsrf(me.csrf_token);
        return me;
      } catch (e) {
        if (e instanceof ApiError && e.status === 401) return null;
        throw e;
      }
    },
    staleTime: 60_000,
    retry: false,
  });
}

export function useSystem() {
  return useQuery<SystemStatus>({
    queryKey: ['system'],
    queryFn: () => api.get<SystemStatus>('/system/status'),
    refetchInterval: 20_000,
    staleTime: 10_000,
  });
}

const LEVEL: Record<Role, number> = { viewer: 0, operator: 1, admin: 2 };

export type GateReason = 'role' | 'read_only' | 'agent_off' | 'agent_down' | 'allowlist';
export interface Gate { ok: boolean; reason?: GateReason; text?: string }

export interface GateRequest {
  /** Mindestrolle */
  role: Role;
  /** 'server': nur Rolle. 'container': dazu Server-Schalter. 'agent': dazu Agent und dessen Freigabe. */
  via?: 'server' | 'container' | 'agent';
  /** Unit, die auf der Allowlist des Agents stehen muss */
  unit?: string;
}

function globMatch(pattern: string, name: string): boolean {
  const re = new RegExp('^' + pattern.split('*').map((p) => p.replace(/[.+?^${}()|[\]\\]/g, '\\$&')).join('.*') + '$');
  return re.test(name);
}

/** Entscheidet, ob eine Aktion angeboten wird, und sagt bei „nein“ den genauen Grund. */
export function usePermissions() {
  const me = useMe().data ?? null;
  const sys = useSystem().data;
  const host = sys?.agent.host ?? null;
  const readOnly = sys?.read_only ?? false;
  const agentUp = sys?.agent.reachable ?? true;
  const mutations = host?.mutations_allowed ?? true;
  /** Container steuert der Server selbst: nur sein Schalter zählt. */
  const containerControl = !readOnly;
  /** Host-Befehle (Units, Caddy, Quadlets) brauchen dazu den Agent und dessen Freigabe. */
  const hostControl = !readOnly && agentUp && mutations;
  const controlsOff = !hostControl;
  const control: 'on' | 'containers' | 'off' = hostControl ? 'on' : containerControl ? 'containers' : 'off';

  const gate = useCallback(
    (req: GateRequest): Gate => {
      const role = me?.role ?? 'viewer';
      if (LEVEL[role] < LEVEL[req.role]) {
        return { ok: false, reason: 'role', text: `Dafür brauchst du die Rolle ${ROLE_LABEL[req.role]}. Deine Rolle: ${ROLE_LABEL[role]}.` };
      }
      const via = req.via ?? 'server';
      if (via === 'server') return { ok: true };
      if (readOnly) return { ok: false, reason: 'read_only', text: 'Diese Instanz ist nur lesend. Steuerbefehle sind auf dem Server abgeschaltet.' };
      if (via === 'container') return { ok: true };
      if (!agentUp) return { ok: false, reason: 'agent_down', text: 'Der Agent antwortet nicht.' };
      if (!mutations) return { ok: false, reason: 'agent_off', text: 'Steuerbefehle sind im Agent deaktiviert.' };
      if (req.unit && host && !host.unit_allowlist.some((p) => globMatch(p, req.unit!))) {
        return { ok: false, reason: 'allowlist', text: 'Diese Unit steht nicht auf der Allowlist des Agents.' };
      }
      return { ok: true };
    },
    [me?.role, readOnly, agentUp, mutations, host],
  );

  return useMemo(
    () => ({ me, sys, host, readOnly, agentUp, mutations, controlsOff, containerControl, hostControl, control, gate, isAdmin: me?.role === 'admin', isOperator: LEVEL[me?.role ?? 'viewer'] >= 1 }),
    [me, sys, host, readOnly, agentUp, mutations, controlsOff, containerControl, hostControl, control, gate],
  );
}

export function useInvalidate() {
  const qc = useQueryClient();
  return useCallback((...keys: string[]) => keys.forEach((k) => void qc.invalidateQueries({ queryKey: [k] })), [qc]);
}
