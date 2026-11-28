import { Activity, Bell, Box, Cog, FileCog, FileDiff, HeartPulse, KeyRound, LayoutDashboard, Network, PackageCheck, Radar, Route, ScrollText, Settings, Shield, Upload, Users, Webhook, type LucideIcon } from 'lucide-react';
import type { Role } from './types';

export interface NavItem { to: string; label: string; icon: LucideIcon; role?: Role; keys?: string; cap?: 'podman' | 'caddy' | 'systemd' }
export interface NavGroup { title: string; items: NavItem[] }

export const NAV: NavGroup[] = [
  { title: '', items: [
    { to: '/', label: 'Übersicht', icon: LayoutDashboard, keys: 'g ü' },
    { to: '/alerts', label: 'Alerts', icon: Bell, keys: 'g l' },
  ] },
  { title: 'Dienste', items: [
    { to: '/containers', label: 'Container', icon: Box, keys: 'g c' },
    { to: '/quadlets', label: 'Quadlets', icon: FileCog, keys: 'g q' },
    { to: '/proxy', label: 'Proxy', icon: Route, keys: 'g p' },
    { to: '/units', label: 'Systemd', icon: Cog, keys: 'g s' },
  ] },
  { title: 'Host', items: [
    { to: '/host', label: 'Telemetrie', icon: Activity, keys: 'g t' },
    { to: '/host/ports', label: 'Ports', icon: Network },
    { to: '/host/updates', label: 'Updates', icon: PackageCheck, keys: 'g u' },
    { to: '/security', label: 'Sicherheit', icon: Shield },
  ] },
  { title: 'Wächter', items: [
    { to: '/heartbeats', label: 'Heartbeats', icon: HeartPulse, keys: 'g h' },
    { to: '/tls', label: 'TLS-Radar', icon: Radar },
    { to: '/drift', label: 'Config-Drift', icon: FileDiff, keys: 'g d' },
  ] },
  { title: 'Werkzeuge', items: [
    { to: '/files', label: 'File-Drop', icon: Upload, keys: 'g f' },
    { to: '/relay', label: 'Webhook-Relay', icon: Webhook, keys: 'g r' },
  ] },
  { title: 'Verwaltung', items: [
    { to: '/audit', label: 'Audit-Log', icon: ScrollText, role: 'operator', keys: 'g a' },
    { to: '/users', label: 'Benutzer', icon: Users, role: 'admin' },
    { to: '/tokens', label: 'API-Tokens', icon: KeyRound },
    { to: '/settings', label: 'Einstellungen', icon: Settings, role: 'admin' },
  ] },
];

export const ROLE_LEVEL: Record<Role, number> = { viewer: 0, operator: 1, admin: 2 };
export function visibleNav(role: Role): NavGroup[] {
  return NAV.map((g) => ({ ...g, items: g.items.filter((i) => !i.role || ROLE_LEVEL[role] >= ROLE_LEVEL[i.role]) })).filter((g) => g.items.length > 0);
}
