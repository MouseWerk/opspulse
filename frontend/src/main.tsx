import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as RTooltip from '@radix-ui/react-tooltip';
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { BrowserRouter } from 'react-router-dom';
import { Toaster } from 'sonner';
import { App } from './App';
import { useNarrow } from './components/code';
import { ApiError } from './lib/api';
import './styles/index.css';

const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      staleTime: 5_000,
      refetchOnWindowFocus: true,
      retry: (count, error) => {
        if (error instanceof ApiError && error.status >= 400 && error.status < 500) return false;
        if (error instanceof ApiError && (error.code === 'unsupported' || error.code === 'agent_unavailable')) return false;
        return count < 1;
      },
    },
  },
});

/**
 * Meldungen liegen dort, wo keine Hauptaktion sitzt: am Computer unten links im Inhaltsbereich
 * (Seitenköpfe, Seitenfach und Dialogfüße liegen rechts oder mittig), am Telefon oben unter der
 * Kopfzeile (Dialoge kommen dort von unten). Sie fangen keine Klicks ab.
 */
function Toasts() {
  const narrow = useNarrow();
  return (
    <Toaster
      position={narrow ? 'top-center' : 'bottom-left'}
      visibleToasts={3}
      gap={8}
      toastOptions={{ unstyled: true, classNames: { toast: 'toast', title: '', description: 'muted', actionButton: 'btn', cancelButton: 'btn btn-ghost' } }}
    />
  );
}

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <QueryClientProvider client={queryClient}>
      <RTooltip.Provider delayDuration={350} skipDelayDuration={200}>
        <BrowserRouter>
          <App />
        </BrowserRouter>
        <Toasts />
      </RTooltip.Provider>
    </QueryClientProvider>
  </StrictMode>,
);
