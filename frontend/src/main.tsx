import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import * as RTooltip from '@radix-ui/react-tooltip';
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { BrowserRouter } from 'react-router-dom';
import { Toaster } from 'sonner';
import { App } from './App';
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

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <QueryClientProvider client={queryClient}>
      <RTooltip.Provider delayDuration={350} skipDelayDuration={200}>
        <BrowserRouter>
          <App />
        </BrowserRouter>
        <Toaster
          position="bottom-right"
          visibleToasts={3}
          gap={8}
          toastOptions={{ unstyled: true, classNames: { toast: 'toast', title: '', description: 'muted', actionButton: 'btn', cancelButton: 'btn btn-ghost' } }}
          offset={{ bottom: '3rem', right: '1rem' }}
          mobileOffset={{ bottom: '4.5rem' }}
        />
      </RTooltip.Provider>
    </QueryClientProvider>
  </StrictMode>,
);
