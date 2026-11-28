import { useQueryClient } from '@tanstack/react-query';
import { useCallback } from 'react';
import { toast } from 'sonner';
import { errorText } from './api';

/** Führt eine Aktion aus, meldet das Ergebnis und frischt die betroffenen Abfragen auf. */
export function useAct() {
  const qc = useQueryClient();
  return useCallback(
    async (fn: () => Promise<unknown>, ok: string | null, keys: string[] = []): Promise<boolean> => {
      try {
        await fn();
        if (ok) toast(ok);
        keys.forEach((k) => void qc.invalidateQueries({ queryKey: [k] }));
        return true;
      } catch (e) {
        toast.error(errorText(e));
        return false;
      }
    },
    [qc],
  );
}

/** Für Dialoge: Fehler wandern in den Dialog, Erfolg wird gemeldet. */
export function useRun() {
  const qc = useQueryClient();
  return useCallback(
    async (fn: () => Promise<unknown>, ok: string | null, keys: string[] = []) => {
      await fn();
      if (ok) toast(ok);
      keys.forEach((k) => void qc.invalidateQueries({ queryKey: [k] }));
    },
    [qc],
  );
}
