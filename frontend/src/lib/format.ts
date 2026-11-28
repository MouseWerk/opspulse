// Alle Formatierung von Zeit, Dauer und Zahlen an einer Stelle.

const nf0 = new Intl.NumberFormat('de-DE', { maximumFractionDigits: 0 });
const nf1 = new Intl.NumberFormat('de-DE', { minimumFractionDigits: 1, maximumFractionDigits: 1 });
const nf2 = new Intl.NumberFormat('de-DE', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
export const NBSP = ' ';

export const int = (n: number) => nf0.format(n);
export const dec1 = (n: number) => nf1.format(n);
export const dec2 = (n: number) => nf2.format(n);
export const percent = (n: number | null | undefined) => (n == null ? '–' : nf0.format(n) + NBSP + '%');

const UNITS = ['B', 'KiB', 'MiB', 'GiB', 'TiB', 'PiB'];
export function bytes(n: number | null | undefined): string {
  if (n == null) return '–';
  let v = n;
  let i = 0;
  while (v >= 1024 && i < UNITS.length - 1) {
    v /= 1024;
    i++;
  }
  const s = i === 0 || v >= 100 ? nf0.format(v) : nf1.format(v);
  return s + NBSP + UNITS[i];
}

export function plural(n: number, one: string, many: string): string {
  return int(n) + ' ' + (n === 1 ? one : many);
}

function parse(v: string | number | Date | null | undefined): Date | null {
  if (v == null || v === '') return null;
  const d = v instanceof Date ? v : new Date(v);
  return Number.isNaN(d.getTime()) ? null : d;
}

const tf = new Intl.DateTimeFormat('de-DE', { hour: '2-digit', minute: '2-digit' });
const tfs = new Intl.DateTimeFormat('de-DE', { hour: '2-digit', minute: '2-digit', second: '2-digit' });
const dfShort = new Intl.DateTimeFormat('de-DE', { day: '2-digit', month: '2-digit' });
const dfLong = new Intl.DateTimeFormat('de-DE', { day: '2-digit', month: '2-digit', year: 'numeric' });

function dayDiff(d: Date, now = new Date()): number {
  const a = new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const b = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  return Math.round((a - b) / 86_400_000);
}

export function clock(v: string | Date | null | undefined, seconds = true): string {
  const d = parse(v);
  return d ? (seconds ? tfs : tf).format(d) : '–';
}

export function clockMs(v: string | null | undefined): [string, string] {
  const d = parse(v);
  if (!d) return ['–', ''];
  return [tfs.format(d), '.' + String(d.getMilliseconds()).padStart(3, '0')];
}

export function day(v: string | Date | null | undefined): string {
  const d = parse(v);
  if (!d) return '–';
  const diff = dayDiff(d);
  if (diff === 0) return 'heute';
  if (diff === -1) return 'gestern';
  if (diff === 1) return 'morgen';
  return d.getFullYear() === new Date().getFullYear() ? dfShort.format(d) : dfLong.format(d);
}

export function date(v: string | Date | null | undefined): string {
  const d = parse(v);
  return d ? dfLong.format(d) : '–';
}

/** „heute, 11:02“, „gestern, 16:40“, „21.11., 08:15“ */
export function dateTime(v: string | Date | null | undefined, seconds = false): string {
  const d = parse(v);
  if (!d) return '–';
  return day(d) + ', ' + clock(d, seconds);
}

export function full(v: string | Date | null | undefined): string {
  const d = parse(v);
  return d ? dfLong.format(d) + ', ' + tfs.format(d) : '';
}

/** Dauer in Worten: „38 Sek.“, „12 Min.“, „3 Std. 28 Min.“, „12 Tage“ */
export function duration(secs: number | null | undefined, short = false): string {
  if (secs == null || !Number.isFinite(secs)) return '–';
  const s = Math.max(0, Math.round(secs));
  if (s < 60) return s + ' Sek.';
  const m = Math.floor(s / 60);
  if (m < 60) return short || s % 60 === 0 ? m + ' Min.' : m + ' Min. ' + (s % 60) + ' Sek.';
  const h = Math.floor(m / 60);
  if (h < 48) return short || m % 60 === 0 ? h + ' Std.' : h + ' Std. ' + (m % 60) + ' Min.';
  const d = Math.floor(h / 24);
  return d + ' Tage';
}

export function durationMs(ms: number | null | undefined): string {
  if (ms == null) return '–';
  if (ms < 1000) return int(ms) + NBSP + 'ms';
  if (ms < 60_000) return dec1(ms / 1000) + NBSP + 's';
  const s = Math.round(ms / 1000);
  return Math.floor(s / 60) + ':' + String(s % 60).padStart(2, '0');
}

/** Relative Zeit: „vor 4 Min.“, „in 3 Std.“, „gerade eben“ */
export function relative(v: string | Date | null | undefined, now = Date.now()): string {
  const d = parse(v);
  if (!d) return '–';
  const diff = (d.getTime() - now) / 1000;
  const abs = Math.abs(diff);
  if (abs < 20) return 'gerade eben';
  const txt = duration(abs, true);
  return diff < 0 ? 'vor ' + txt.replace('Tage', 'Tagen') : 'in ' + txt.replace('Tage', 'Tagen');
}

export function sinceText(v: string | Date | null | undefined, now = Date.now()): string {
  const d = parse(v);
  if (!d) return '–';
  return 'seit ' + duration((now - d.getTime()) / 1000, true).replace('Tage', 'Tagen');
}

export function daysUntil(v: string | null | undefined): number | null {
  const d = parse(v);
  return d ? Math.floor((d.getTime() - Date.now()) / 86_400_000) : null;
}

/** Takt eines Heartbeats: „täglich“, „alle 6 Std.“ */
export function interval(secs: number): string {
  if (secs === 3600) return 'stündlich';
  if (secs === 86_400) return 'täglich';
  if (secs === 604_800) return 'wöchentlich';
  if (secs % 86_400 === 0) return 'alle ' + secs / 86_400 + ' Tage';
  if (secs % 3600 === 0) return 'alle ' + secs / 3600 + ' Std.';
  if (secs % 60 === 0) return 'alle ' + secs / 60 + ' Min.';
  return 'alle ' + secs + ' Sek.';
}

export function shortHash(h: string | null | undefined, n = 12): string {
  if (!h) return '–';
  return h.replace(/^sha256:/, '').slice(0, n);
}

/** Lange Hashes in Gruppen, damit sie umbrechen und vergleichbar bleiben. */
export function groupHash(h: string | null | undefined): string {
  if (!h) return '–';
  return h.replace(/(.{32})(?=.)/g, '$1 ');
}

export function mode(m: number | null | undefined): string {
  return m == null ? '–' : '0' + (m & 0o7777).toString(8);
}
