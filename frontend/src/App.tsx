import { useQueryClient } from '@tanstack/react-query';
import { lazy, Suspense, useEffect, useState } from 'react';
import { Navigate, Route, Routes, useLocation } from 'react-router-dom';
import { Shell } from './components/shell';
import { ArrowLeft, LayoutDashboard } from 'lucide-react';
import { ErrorBox, Mono, PageHeader, SkeletonRows } from './components/parts';
import { Button, LinkButton } from './components/ui';
import { onAuthError } from './lib/api';
import { LiveProvider } from './lib/live';
import { useMe } from './lib/session';
import { LoginPage, PasswordChangePage } from './pages/Login';
import { OverviewPage } from './pages/Overview';
import { AlertsPage } from './pages/Alerts';
import { ContainersPage } from './pages/Containers';
import { ContainerPage } from './pages/Container';
import { HeartbeatsPage } from './pages/Heartbeats';
import { UnitsPage, UnitPage } from './pages/Units';
import { SecurityPage } from './pages/Security';
import { TlsPage } from './pages/Tls';
import { DriftPage } from './pages/Drift';
import { FilesPage } from './pages/Files';
import { RelayPage } from './pages/Relay';
import { AuditPage } from './pages/Audit';
import { UsersPage, TokensPage, AccountPage } from './pages/Users';
import { SettingsPage } from './pages/Settings';

const ProxyPage = lazy(() => import('./pages/Proxy'));
// Die Host-Seiten bringen ECharts mit und laden erst bei Bedarf.
const TelemetryPage = lazy(() => import('./pages/Host').then((m) => ({ default: m.TelemetryPage })));
const PortsPage = lazy(() => import('./pages/Host').then((m) => ({ default: m.PortsPage })));
const UpdatesPage = lazy(() => import('./pages/Host').then((m) => ({ default: m.UpdatesPage })));
const QuadletsPage = lazy(() => import('./pages/Quadlets'));

function NotFound() {
  const loc = useLocation();
  return (
    <>
      <PageHeader title="Seite nicht gefunden" sub={<>Unter <Mono>{loc.pathname}</Mono> gibt es nichts. Mit Strg+K findest du, was du suchst.</>} />
      <div className="flex flex-wrap gap-2">
        <LinkButton to="/" icon={LayoutDashboard} variant="primary">Zur Übersicht</LinkButton>
        <Button icon={ArrowLeft} onClick={() => window.history.back()}>Zurück</Button>
      </div>
    </>
  );
}

export function App() {
  const me = useMe();
  const qc = useQueryClient();
  const loc = useLocation();
  const [mustChange, setMustChange] = useState(false);

  useEffect(
    () =>
      onAuthError((e) => {
        if (e.code === 'password_change_required') setMustChange(true);
        else if (e.status === 401) qc.setQueryData(['me'], null);
      }),
    [qc],
  );

  if (me.isPending) return <div className="fullpage" aria-busy="true" />;
  if (me.error) {
    return (
      <div className="fullpage">
        <ErrorBox error={me.error} retry={() => void me.refetch()} what="OpsPulse ist nicht erreichbar." />
      </div>
    );
  }
  if (!me.data) {
    if (loc.pathname !== '/login') return <Navigate to="/login" replace state={{ from: loc.pathname + loc.search }} />;
    return <LoginPage />;
  }
  if (me.data.must_change_password || mustChange) return <PasswordChangePage forced onDone={() => setMustChange(false)} />;
  if (loc.pathname === '/login') {
    const from = (loc.state as { from?: string } | null)?.from;
    return <Navigate to={from && from !== '/login' ? from : '/'} replace />;
  }

  return (
    <LiveProvider>
      <Suspense fallback={<SkeletonRows />}>
        <Routes>
          <Route element={<Shell />}>
            <Route index element={<OverviewPage />} />
            <Route path="alerts/*" element={<AlertsPage />} />
            <Route path="containers" element={<ContainersPage />} />
            <Route path="containers/:id" element={<ContainerPage />} />
            <Route path="quadlets/*" element={<QuadletsPage />} />
            <Route path="proxy/*" element={<ProxyPage />} />
            <Route path="units" element={<UnitsPage />} />
            <Route path="units/:name" element={<UnitPage />} />
            <Route path="host" element={<TelemetryPage />} />
            <Route path="host/ports" element={<PortsPage />} />
            <Route path="host/updates" element={<UpdatesPage />} />
            <Route path="security/*" element={<SecurityPage />} />
            <Route path="heartbeats" element={<HeartbeatsPage />} />
            <Route path="heartbeats/:id" element={<HeartbeatsPage />} />
            <Route path="tls" element={<TlsPage />} />
            <Route path="tls/:id" element={<TlsPage />} />
            <Route path="drift" element={<DriftPage />} />
            <Route path="drift/:id" element={<DriftPage />} />
            <Route path="files" element={<FilesPage />} />
            <Route path="relay/*" element={<RelayPage />} />
            <Route path="audit" element={<AuditPage />} />
            <Route path="users" element={<UsersPage />} />
            <Route path="tokens" element={<TokensPage />} />
            <Route path="account" element={<AccountPage />} />
            <Route path="settings" element={<SettingsPage />} />
            <Route path="*" element={<NotFound />} />
          </Route>
        </Routes>
      </Suspense>
    </LiveProvider>
  );
}
