import { useQueryClient } from '@tanstack/react-query';
import { Eye, EyeOff, LockKeyhole, TriangleAlert, User as UserIcon } from 'lucide-react';
import { useState, type FormEvent, type KeyboardEvent } from 'react';
import { api, ApiError, errorText, setCsrf } from '@/lib/api';
import { useMe } from '@/lib/session';
import type { Me } from '@/lib/types';
import { Notice } from '@/components/parts';
import { Logo } from '@/components/shell';
import { Button, Field, TextField } from '@/components/ui';

/** Die Pulslinie aus dem Logo, groß gezogen: Erkennungszeichen der Anmeldung. */
function PulseLine() {
  return (
    <svg className="login-pulse" viewBox="0 0 480 120" preserveAspectRatio="none" aria-hidden="true">
      <path className="base" d="M0 72h120l24-56 36 96 36-72 18 32h246" />
      <path className="beat" d="M0 72h120l24-56 36 96 36-72 18 32h246" pathLength={1} />
    </svg>
  );
}

function Banner() {
  // /system/status braucht eine Sitzung. Vor der Anmeldung steht hier nur, was jeder wissen darf.
  const host = window.location.hostname;
  return (
    <aside className="login-side" aria-label="Über diese Instanz">
      <PulseLine />
      <div className="login-term">
        <div className="term-head">
          <i className="live-dot" aria-hidden="true" />
          <span className="trunc" title={host}>{host}</span>
        </div>
        <pre className="issue">
          <b>OpsPulse</b>
          {'\n\n'}Zugriff nur für berechtigte Personen.{'\n'}Anmeldungen und alle Änderungen werden im Audit-Log festgehalten.
          {'\n\n'}<span className="prompt">login:</span> <span className="cursor" aria-hidden="true" />
        </pre>
      </div>
    </aside>
  );
}

export function LoginPage() {
  const qc = useQueryClient();
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [show, setShow] = useState(false);
  const [caps, setCaps] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const host = window.location.hostname;

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      const me = await api.post<Me>('/auth/login', { username, password });
      setCsrf(me.csrf_token);
      qc.setQueryData(['me'], me);
      void qc.invalidateQueries({ predicate: (q) => q.queryKey[0] !== 'me' });
    } catch (err) {
      setError(err);
      setPassword('');
      document.getElementById('login-password')?.focus();
    } finally {
      setBusy(false);
    }
  };

  const msg =
    error instanceof ApiError && error.status === 401
      ? 'Benutzername oder Passwort stimmt nicht.'
      : error instanceof ApiError && error.code === 'rate_limited'
        ? 'Zu viele Versuche. Warte kurz und versuche es erneut.'
        : error
          ? errorText(error)
          : null;

  const onKey = (e: KeyboardEvent<HTMLInputElement>) => setCaps(e.getModifierState('CapsLock'));

  return (
    <main className="login">
      <div className="login-main">
        <div className="login-form">
          <div className="login-brand">
            <Logo />
            <span className="wordmark">OpsPulse</span>
          </div>
          <div className="login-title">
            <h1>Anmelden</h1>
            <p className="muted">
              an <span className="mono">{host}</span>
            </p>
          </div>
          {msg && (
            <Notice kind="crit" className="!mb-0">
              <strong>{msg}</strong>
              {error instanceof ApiError && error.status === 401 && error.message && !/invalid|credentials|authentication/i.test(error.message) ? ' ' + error.message : ''}
            </Notice>
          )}
          <form onSubmit={(e) => void submit(e)} noValidate={false}>
            <Field label="Benutzername" htmlFor="login-user">
              <div className="input-icon">
                <UserIcon className="i" />
                <input id="login-user" className="input" name="username" autoComplete="username" autoCapitalize="none" spellCheck={false} autoFocus required value={username} onChange={(e) => setUsername(e.target.value)} />
              </div>
            </Field>
            <Field label="Passwort" htmlFor="login-password" hint={caps ? <span className="caps"><TriangleAlert className="i" />Die Feststelltaste ist an.</span> : undefined}>
              <div className="input-icon pw">
                <LockKeyhole className="i" />
                <input id="login-password" className="input" name="password" type={show ? 'text' : 'password'} autoComplete="current-password" required value={password} onChange={(e) => setPassword(e.target.value)} onKeyUp={onKey} onKeyDown={onKey} />
                <button type="button" className="pw-toggle" onClick={() => setShow((v) => !v)} aria-label={show ? 'Passwort verbergen' : 'Passwort zeigen'} aria-pressed={show} title={show ? 'Passwort verbergen' : 'Passwort zeigen'}>
                  {show ? <EyeOff className="i" /> : <Eye className="i" />}
                </button>
              </div>
            </Field>
            <Button type="submit" variant="primary" busy={busy} disabled={!username || !password} className="login-submit">
              {busy ? 'Wird angemeldet…' : 'Anmelden'}
            </Button>
          </form>
          <p className="subtle login-help">Passwort vergessen? Ein Admin setzt es dir in der Benutzerverwaltung zurück.</p>
        </div>
        <p className="login-foot subtle">
          Freie Software unter der AGPL-3.0 · <a href={SOURCE_URL} target="_blank" rel="noreferrer noopener">Quellcode</a>
        </p>
      </div>
      <Banner />
    </main>
  );
}

/** Quellcode, den die AGPL Nutzern über das Netz anzubieten verlangt. */
export const SOURCE_URL = 'https://github.com/MouseWerk/opspulse';

/** Passwort ändern. `forced`: der Server verlangt es vor allem anderen. */
export function PasswordChangePage({ forced, onDone }: { forced?: boolean; onDone?: () => void }) {
  const qc = useQueryClient();
  const me = useMe();
  return (
    <main className="fullpage login-bg">
      <div className="login-card">
        <div className="login-brand">
          <Logo />
          <span className="wordmark">OpsPulse</span>
        </div>
        <h1>Neues Passwort setzen</h1>
        {forced && <Notice kind="warn" className="!mb-0">Bevor du weitermachst, brauchst du ein eigenes Passwort{me.data ? ', ' + me.data.username : ''}.</Notice>}
        <PasswordForm
          onDone={() => {
            onDone?.();
            void qc.invalidateQueries({ queryKey: ['me'] });
          }}
        />
        <Button variant="ghost" onClick={() => void api.post('/auth/logout').finally(() => window.location.assign('/login'))}>
          Abmelden
        </Button>
      </div>
    </main>
  );
}

export function PasswordForm({ onDone }: { onDone?: () => void }) {
  const [current, setCurrent] = useState('');
  const [next, setNext] = useState('');
  const [repeat, setRepeat] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState(false);
  const tooShort = next.length > 0 && next.length < 12;
  const mismatch = repeat.length > 0 && repeat !== next;

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (next.length < 12 || next !== repeat) return;
    setBusy(true);
    setError(null);
    try {
      await api.post('/auth/password', { current_password: current, new_password: next });
      setDone(true);
      setCurrent('');
      setNext('');
      setRepeat('');
      onDone?.();
    } catch (err) {
      setError(err instanceof ApiError && err.status === 401 ? 'Das aktuelle Passwort stimmt nicht.' : errorText(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <form className="form" onSubmit={(e) => void submit(e)}>
      {error && <Notice kind="crit" className="!mb-0">{error}</Notice>}
      {done && <Notice kind="ok" className="!mb-0">Passwort geändert. Alle anderen Sitzungen wurden beendet.</Notice>}
      <TextField label="Aktuelles Passwort" type="password" autoComplete="current-password" required value={current} onChange={(e) => setCurrent(e.target.value)} />
      <TextField label="Neues Passwort" type="password" autoComplete="new-password" required value={next} onChange={(e) => setNext(e.target.value)} hint="Mindestens 12 Zeichen." error={tooShort ? 'Noch zu kurz.' : undefined} />
      <TextField label="Neues Passwort wiederholen" type="password" autoComplete="new-password" required value={repeat} onChange={(e) => setRepeat(e.target.value)} error={mismatch ? 'Die beiden Eingaben stimmen nicht überein.' : undefined} />
      <div>
        <Button type="submit" variant="primary" busy={busy} disabled={next.length < 12 || next !== repeat || !current}>
          {busy ? 'Wird geändert…' : 'Passwort ändern'}
        </Button>
      </div>
    </form>
  );
}
