// Ein Zugang zur API: Cookie-Sitzung, CSRF-Header, einheitliche Fehler.

const BASE = '/api/v1';
let csrf = '';

export function setCsrf(token: string) {
  csrf = token;
}

export class ApiError extends Error {
  status: number;
  code: string;
  details: unknown;
  constructor(status: number, code: string, message: string, details?: unknown) {
    super(message);
    this.status = status;
    this.code = code;
    this.details = details;
  }
}

type Listener = (e: ApiError) => void;
const authListeners = new Set<Listener>();
/** Meldet 401 und „Passwort ändern“ an die App, egal welche Anfrage sie trifft. */
export function onAuthError(fn: Listener) {
  authListeners.add(fn);
  return () => void authListeners.delete(fn);
}

async function parseError(res: Response): Promise<ApiError> {
  let code = 'http_' + res.status;
  let message = res.statusText || 'Anfrage fehlgeschlagen';
  let details: unknown;
  try {
    const body = (await res.json()) as { error?: { code?: string; message?: string; details?: unknown } };
    if (body.error) {
      code = body.error.code ?? code;
      message = body.error.message ?? message;
      details = body.error.details;
    }
  } catch {
    /* kein JSON */
  }
  return new ApiError(res.status, code, message, details);
}

export type Query = Record<string, string | number | boolean | null | undefined>;

export function qs(query?: Query): string {
  if (!query) return '';
  const p = new URLSearchParams();
  for (const [k, v] of Object.entries(query)) {
    if (v === undefined || v === null || v === '') continue;
    p.set(k, String(v));
  }
  const s = p.toString();
  return s ? '?' + s : '';
}

async function request<T>(method: string, path: string, body?: unknown, query?: Query): Promise<T> {
  const headers: Record<string, string> = { Accept: 'application/json' };
  let payload: BodyInit | undefined;
  if (body instanceof FormData) {
    payload = body;
  } else if (body !== undefined) {
    headers['Content-Type'] = 'application/json';
    payload = JSON.stringify(body);
  }
  if (method !== 'GET' && csrf) headers['X-CSRF-Token'] = csrf;
  let res: Response;
  try {
    res = await fetch(BASE + path + qs(query), { method, headers, body: payload, credentials: 'same-origin' });
  } catch {
    throw new ApiError(0, 'network', 'Der Server ist nicht erreichbar.');
  }
  if (!res.ok) {
    const err = await parseError(res);
    if (err.status === 401 || err.code === 'password_change_required') authListeners.forEach((fn) => fn(err));
    throw err;
  }
  if (res.status === 204) return undefined as T;
  const text = await res.text();
  return (text ? JSON.parse(text) : undefined) as T;
}

export const api = {
  get: <T>(path: string, query?: Query) => request<T>('GET', path, undefined, query),
  post: <T>(path: string, body?: unknown, query?: Query) => request<T>('POST', path, body ?? {}, query),
  put: <T>(path: string, body?: unknown, query?: Query) => request<T>('PUT', path, body ?? {}, query),
  del: <T>(path: string, query?: Query) => request<T>('DELETE', path, undefined, query),
  url: (path: string, query?: Query) => BASE + path + qs(query),
};

/** Hochladen mit Fortschritt. fetch kann das nicht, deshalb XMLHttpRequest. */
export function upload<T>(path: string, form: FormData, onProgress: (loaded: number, total: number) => void, signal?: AbortSignal): Promise<T> {
  return new Promise((resolve, reject) => {
    const xhr = new XMLHttpRequest();
    xhr.open('POST', BASE + path);
    xhr.setRequestHeader('Accept', 'application/json');
    if (csrf) xhr.setRequestHeader('X-CSRF-Token', csrf);
    xhr.upload.onprogress = (e) => {
      if (e.lengthComputable) onProgress(e.loaded, e.total);
    };
    xhr.onerror = () => reject(new ApiError(0, 'network', 'Der Server ist nicht erreichbar.'));
    xhr.onabort = () => reject(new ApiError(0, 'aborted', 'Hochladen abgebrochen.'));
    xhr.onload = () => {
      let body: unknown;
      try {
        body = JSON.parse(xhr.responseText);
      } catch {
        body = undefined;
      }
      if (xhr.status >= 200 && xhr.status < 300) return resolve(body as T);
      const e = (body as { error?: { code?: string; message?: string; details?: unknown } } | undefined)?.error;
      reject(new ApiError(xhr.status, e?.code ?? 'http_' + xhr.status, e?.message ?? 'Hochladen fehlgeschlagen.', e?.details));
    };
    signal?.addEventListener('abort', () => xhr.abort());
    xhr.send(form);
  });
}

/** Fehlertext für Menschen: was scheiterte, in Klartext. Der Rohtext des Servers steht dahinter. */
export function errorText(e: unknown): string {
  if (!(e instanceof ApiError)) return e instanceof Error ? e.message : 'Unbekannter Fehler.';
  switch (e.code) {
    case 'network': return 'Der Server ist nicht erreichbar. Prüfe deine Verbindung.';
    case 'unauthorized': return 'Deine Sitzung ist abgelaufen. Melde dich wieder an.';
    case 'forbidden': return 'Dafür reicht deine Rolle nicht.';
    case 'read_only': return 'Diese Instanz ist nur lesend. Steuerbefehle sind abgeschaltet.';
    case 'agent_forbidden': return 'Der Agent lehnt das ab: ' + e.message;
    case 'agent_unavailable': return 'Der Agent antwortet nicht. Prüfe auf dem Host „systemctl status opspulse-agent“.';
    case 'agent_timeout': return 'Der Agent hat nicht rechtzeitig geantwortet.';
    case 'unsupported': return 'Das gibt es auf diesem Host nicht: ' + e.message;
    case 'unavailable': return 'Nicht verfügbar: ' + e.message;
    case 'conflict': return 'Der Stand hat sich inzwischen geändert: ' + e.message;
    case 'rate_limited': return 'Zu viele Versuche. Warte kurz und versuche es erneut.';
    case 'not_found': return 'Nicht gefunden.';
    default: return e.message;
  }
}
