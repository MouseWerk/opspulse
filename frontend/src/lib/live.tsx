import { useQueryClient } from '@tanstack/react-query';
import { createContext, useContext, useEffect, useRef, useState, type ReactNode } from 'react';
import { api } from './api';
import type { HostMetrics } from './types';

export interface LiveState {
  connected: boolean;
  /** Zeitpunkt der letzten Trennung, solange getrennt */
  lostAt: number | null;
  /** Zahl verpasster Ereignisse seit dem letzten Verbinden */
  lagged: number;
}

const Ctx = createContext<LiveState>({ connected: false, lostAt: null, lagged: 0 });
export const useLive = () => useContext(Ctx);

/** Eine Verbindung zu /stream/live für die ganze App. Ereignisse frischen die betroffenen Abfragen auf. */
export function LiveProvider({ children }: { children: ReactNode }) {
  const qc = useQueryClient();
  const [state, setState] = useState<LiveState>({ connected: false, lostAt: null, lagged: 0 });
  const retry = useRef<number | undefined>(undefined);

  useEffect(() => {
    let es: EventSource | null = null;
    let closed = false;
    const inv = (...keys: string[]) => keys.forEach((k) => void qc.invalidateQueries({ queryKey: [k] }));

    const connect = () => {
      if (closed) return;
      es = new EventSource(api.url('/stream/live'), { withCredentials: true });
      es.onopen = () => setState({ connected: true, lostAt: null, lagged: 0 });
      es.onerror = () => {
        setState((s) => ({ ...s, connected: false, lostAt: s.lostAt ?? Date.now() }));
        if (es && es.readyState === EventSource.CLOSED) {
          window.clearTimeout(retry.current);
          retry.current = window.setTimeout(connect, 5000);
        }
      };
      es.addEventListener('metrics', (e) => {
        try {
          qc.setQueryData<HostMetrics>(['host-metrics'], JSON.parse((e as MessageEvent<string>).data) as HostMetrics);
        } catch {
          /* unlesbares Ereignis überspringen */
        }
      });
      es.addEventListener('alert', () => inv('alerts', 'overview'));
      es.addEventListener('heartbeat_ping', () => inv('heartbeats', 'heartbeat-pings'));
      es.addEventListener('heartbeat_status', () => inv('heartbeats', 'overview'));
      es.addEventListener('containers', () => inv('containers', 'container'));
      es.addEventListener('agent', () => inv('system', 'overview'));
      es.addEventListener('lagged', (e) => {
        const n = Number((e as MessageEvent<string>).data) || 1;
        setState((s) => ({ ...s, lagged: s.lagged + n }));
        inv('alerts', 'overview', 'containers', 'heartbeats');
      });
    };
    connect();
    return () => {
      closed = true;
      window.clearTimeout(retry.current);
      es?.close();
    };
  }, [qc]);

  return <Ctx.Provider value={state}>{children}</Ctx.Provider>;
}
