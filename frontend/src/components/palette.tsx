import * as RDialog from '@radix-ui/react-dialog';
import { useQuery } from '@tanstack/react-query';
import { Command } from 'cmdk';
import { Box, Cog, HeartPulse, LogOut, Moon, Search, Sun, User } from 'lucide-react';
import { useNavigate } from 'react-router-dom';
import { api } from '@/lib/api';
import { visibleNav } from '@/lib/nav';
import { usePermissions } from '@/lib/session';
import * as st from '@/lib/status';
import { useTheme } from '@/lib/theme';
import type { ContainerList, Heartbeat, ManagedUnit } from '@/lib/types';
import { StatusGlyph } from './status';
import { Kbd } from './ui';

/** Befehlspalette (Strg+K). Mobil ist sie zugleich die vollständige Navigation. */
export function CommandPalette({ open, onClose }: { open: boolean; onClose: () => void }) {
  const nav = useNavigate();
  const { me } = usePermissions();
  const theme = useTheme();
  const containers = useQuery({ queryKey: ['containers'], queryFn: () => api.get<ContainerList>('/containers'), enabled: open, staleTime: 15_000 });
  const heartbeats = useQuery({ queryKey: ['heartbeats'], queryFn: () => api.get<Heartbeat[]>('/heartbeats'), enabled: open, staleTime: 15_000 });
  const units = useQuery({ queryKey: ['managed-units'], queryFn: () => api.get<{ items: ManagedUnit[] }>('/systemd/managed'), enabled: open, staleTime: 15_000 });

  const go = (to: string) => {
    onClose();
    nav(to);
  };

  return (
    <RDialog.Root open={open} onOpenChange={(o) => !o && onClose()}>
      <RDialog.Portal>
        <RDialog.Overlay className="dialog-overlay palette-overlay" />
        <RDialog.Content className="dialog palette" aria-describedby={undefined}>
          <RDialog.Title className="sr">Befehlspalette</RDialog.Title>
          <Command label="Befehlspalette" loop>
            <div className="palette-input">
              <Search className="i" />
              <Command.Input placeholder="Seite, Container, Unit oder Aktion" />
            </div>
            <Command.List className="palette-list">
              <Command.Empty className="palette-empty">Nichts gefunden. Suche nach einem Container, einer Unit oder einer Seite.</Command.Empty>
              <Command.Group heading="Springen">
                {visibleNav(me?.role ?? 'viewer').flatMap((g) => g.items).map((it) => (
                  <Command.Item key={it.to} className="palette-item" value={'seite ' + it.label} onSelect={() => go(it.to)}>
                    <it.icon className="i" />
                    <span>{it.label}</span>
                    {it.keys && (
                      <span className="hint desk-only">
                        <Kbd>{it.keys}</Kbd>
                      </span>
                    )}
                  </Command.Item>
                ))}
              </Command.Group>
              {(containers.data?.containers.length ?? 0) > 0 && (
                <Command.Group heading="Container">
                  {containers.data!.containers.map((c) => {
                    const s = st.container(c);
                    return (
                      <Command.Item key={c.id} className="palette-item" value={'container ' + c.name + ' ' + c.image} onSelect={() => go('/containers/' + encodeURIComponent(c.name))}>
                        <Box className="i" />
                        <span className="mono trunc" title={c.name}>{c.name}</span>
                        <span className="hint">
                          <StatusGlyph kind={s.kind} />
                          {s.label}
                        </span>
                      </Command.Item>
                    );
                  })}
                </Command.Group>
              )}
              {(units.data?.items.length ?? 0) > 0 && (
                <Command.Group heading="Units">
                  {units.data!.items.map((u) => {
                    const s = st.unit(u.state?.active_state);
                    return (
                      <Command.Item key={u.id} className="palette-item" value={'unit ' + u.unit_name + ' ' + u.display_name} onSelect={() => go('/units/' + encodeURIComponent(u.unit_name) + (u.scope_user ? '?user=' + encodeURIComponent(u.scope_user) : ''))}>
                        <Cog className="i" />
                        <span className="mono trunc" title={u.unit_name}>{u.unit_name}</span>
                        <span className="hint">
                          <StatusGlyph kind={s.kind} />
                          {s.label}
                        </span>
                      </Command.Item>
                    );
                  })}
                </Command.Group>
              )}
              {(heartbeats.data?.length ?? 0) > 0 && (
                <Command.Group heading="Heartbeats">
                  {heartbeats.data!.map((h) => {
                    const s = st.heartbeat(h.status);
                    return (
                      <Command.Item key={h.id} className="palette-item" value={'heartbeat ' + h.name} onSelect={() => go('/heartbeats/' + h.id)}>
                        <HeartPulse className="i" />
                        <span className="trunc" title={h.name}>{h.name}</span>
                        <span className="hint">
                          <StatusGlyph kind={s.kind} />
                          {s.label}
                        </span>
                      </Command.Item>
                    );
                  })}
                </Command.Group>
              )}
              <Command.Group heading="Aktionen">
                <Command.Item className="palette-item" value="aktion theme wechseln hell dunkel" onSelect={() => { theme.set(theme.resolved === 'dark' ? 'light' : 'dark'); onClose(); }}>
                  {theme.resolved === 'dark' ? <Sun className="i" /> : <Moon className="i" />}
                  <span>{theme.resolved === 'dark' ? 'Helles Theme' : 'Dunkles Theme'}</span>
                </Command.Item>
                <Command.Item className="palette-item" value="aktion mein konto passwort sitzungen" onSelect={() => go('/account')}>
                  <User className="i" />
                  <span>Mein Konto</span>
                </Command.Item>
                <Command.Item className="palette-item" value="aktion abmelden" onSelect={() => void api.post('/auth/logout').finally(() => window.location.assign('/login'))}>
                  <LogOut className="i" />
                  <span>Abmelden</span>
                </Command.Item>
              </Command.Group>
            </Command.List>
            <div className="palette-foot">
              <span><Kbd>↑</Kbd> <Kbd>↓</Kbd> wählen</span>
              <span><Kbd>Eingabe</Kbd> öffnen</span>
              <span><Kbd>Esc</Kbd> schließen</span>
            </div>
          </Command>
        </RDialog.Content>
      </RDialog.Portal>
    </RDialog.Root>
  );
}
