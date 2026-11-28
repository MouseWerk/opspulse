#!/usr/bin/env node
// Prüft, dass der fertige Build nichts von außen lädt: OpsPulse läuft auf internen Servern ohne Netz.
// Gesucht wird jede http(s)-Adresse in dist/. Erlaubt sind nur Zeichenketten, die nie abgerufen werden;
// jede davon steht hier mit ihrem Grund. Alles andere lässt die Prüfung scheitern.
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { dirname, extname, join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';

const dist = join(dirname(fileURLToPath(import.meta.url)), '..', 'dist');

/** Erlaubte Literale: Muster und Begründung. */
const ALLOWED = [
  [/^http:\/\/www\.w3\.org\/(XML\/1998\/namespace$|1998\/|1999\/|2000\/)/, 'XML-Namensräume (SVG, XLink, MathML, XHTML): Kennungen, keine Adressen, die jemand abruft'],
  [/^https:\/\/react\.dev\/(errors|link)\//, 'Text von React-Fehlermeldungen in der Konsole'],
  [/^https:\/\/reactrouter\.com\//, 'Text einer Entwicklerwarnung von React Router'],
  [/^https:\/\/github\.com\/(microsoft\/(vscode|monaco-editor)|markedjs\/marked|ungap\/url-search-params)/, 'Verweise in Hinweis- und Lizenztexten von Monaco'],
  [/^https:\/\/code\.visualstudio\.com\/docs\//, 'Hilfetexte von Monaco (Suchen, Mehrfachcursor), nur als Text gezeigt'],
  [/^https:\/\/microsoft\.com\/?$/, 'Lizenzkopf von Monaco'],
  [/^https:\/\/tailwindcss\.com\/?$/, 'Lizenzkommentar im Stylesheet'],
  [/^http:\/\/localhost\/?$/, 'Platzhalter-Basis beim Zerlegen relativer Adressen (new URL(pfad, basis)), wird nie abgerufen'],
  [/^https?:\/\/[a-z0-9.-]+\.example\.internal(\/|$)/, 'Platzhalter in Eingabefeldern der Oberfläche'],
  [/^https:\/\/…$/, 'Platzhalter in Eingabefeldern der Oberfläche'],
  [/^https:\/\/github\.com\/MouseWerk\/opspulse$/, 'Link zum Quellcode (AGPL): nur ein Verweis, den Nutzer anklicken, nichts wird geladen'],
];

const TEXT = new Set(['.js', '.mjs', '.css', '.html', '.json', '.svg', '.map', '.txt', '.webmanifest']);
const URL_RE = /https?:\/\/[^\s"'`<>\\)\]}]+/g;

function walk(dir, out = []) {
  for (const f of readdirSync(dir)) {
    const p = join(dir, f);
    if (statSync(p).isDirectory()) walk(p, out);
    else out.push(p);
  }
  return out;
}

const problems = [];
let files = 0;
let urls = 0;
const used = new Map();

for (const file of walk(dist)) {
  const rel = relative(dist, file);
  if (extname(file) === '.map') problems.push(`${rel}: Source-Maps gehören nicht in den Build`);
  if (!TEXT.has(extname(file))) continue;
  files++;
  const text = readFileSync(file, 'utf8');

  // Harte Fälle, unabhängig von der Liste: Nachladen von außen.
  for (const m of text.matchAll(/sourceMappingURL=(https?:\/\/[^\s*]+)/g)) problems.push(`${rel}: Source-Map von außen: ${m[1]}`);
  if (extname(file) === '.css') {
    for (const m of text.matchAll(/(?:url\(\s*["']?|@import\s+["'])(https?:\/\/[^"')\s]+)/g)) problems.push(`${rel}: Stylesheet lädt von außen: ${m[1]}`);
  }
  if (extname(file) === '.html') {
    for (const m of text.matchAll(/(?:src|href)\s*=\s*["'](https?:\/\/[^"']+|\/\/[^"']+)/g)) problems.push(`${rel}: Seite verweist nach außen: ${m[1]}`);
  }

  for (const m of text.matchAll(URL_RE)) {
    const url = m[0].replace(/[.,;:]+$/, '');
    urls++;
    const rule = ALLOWED.find(([re]) => re.test(url));
    if (rule) used.set(rule[1], (used.get(rule[1]) ?? 0) + 1);
    else problems.push(`${rel}: nicht erlaubte Adresse ${url}`);
  }
}

if (files === 0) {
  console.error('dist/ ist leer. Erst „npm run build“.');
  process.exit(2);
}
if (problems.length) {
  console.error(`Offline-Prüfung gescheitert: ${problems.length} Fund(e) in ${files} Dateien.\n`);
  for (const p of [...new Set(problems)]) console.error('  ' + p);
  console.error('\nEntweder die Abhängigkeit entfernen oder, wenn die Adresse nie abgerufen wird, in scripts/check-offline.mjs mit Begründung erlauben.');
  process.exit(1);
}
console.log(`Offline-Prüfung bestanden: ${files} Dateien, ${urls} Adressen, alle als nie abgerufene Literale erlaubt.`);
for (const [reason, n] of used) console.log(`  ${String(n).padStart(3)} × ${reason}`);
