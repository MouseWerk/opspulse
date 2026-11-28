// Wächter für die Gestaltungsregeln (AICodeGuidelines/design/guard-tests.md, CONCEPT.md 16).
import { existsSync, readFileSync, readdirSync, statSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';

const root = join(__dirname, '..');
const css = (f: string) => readFileSync(join(root, 'styles', f), 'utf8');
const tokens = css('tokens.css');
const components = css('components.css');
const index = css('index.css');

function sources(dir: string, out: string[] = []): string[] {
  for (const f of readdirSync(dir)) {
    const p = join(dir, f);
    if (statSync(p).isDirectory()) {
      if (f !== 'test' && f !== 'fonts') sources(p, out);
    } else if (/\.(tsx?|css)$/.test(f)) out.push(p);
  }
  return out;
}

/** Zerlegt ein Stylesheet grob in Regeln (Selektor, Deklarationen), auch innerhalb von @-Blöcken. */
function rules(text: string): { selector: string; body: string }[] {
  const out: { selector: string; body: string }[] = [];
  const clean = text.replace(/\/\*[\s\S]*?\*\//g, '');
  const re = /([^{}]+)\{([^{}]*)\}/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(clean))) out.push({ selector: m[1]!.trim(), body: m[2]! });
  return out;
}

describe('Stylesheets', () => {
  it('haben geschlossene Klammern und keine Merge-Marker', () => {
    for (const [name, text] of [['tokens', tokens], ['components', components], ['index', index]] as const) {
      const t = text.replace(/\/\*[\s\S]*?\*\//g, '');
      expect(t.split('{').length, name).toBe(t.split('}').length);
      expect(/^(<<<<<<<|=======|>>>>>>>)/m.test(t), name).toBe(false);
    }
  });

  it('tokens.css ist dieselbe Datei wie design/tokens.css', () => {
    const source = join(root, '..', '..', 'design', 'tokens.css');
    // Im Container-Build liegt nur frontend/ vor, dort gibt es nichts zu vergleichen.
    if (!existsSync(source)) return;
    expect(tokens).toBe(readFileSync(source, 'utf8'));
  });

  it('enthalten literale Farben nur in tokens.css', () => {
    for (const f of sources(root)) {
      if (f.endsWith('tokens.css')) continue;
      const text = readFileSync(f, 'utf8').replace(/\/\*[\s\S]*?\*\//g, '');
      const hits = text.match(/(?<![\w&-])#[0-9a-fA-F]{3,8}\b(?![\w-])|\b(?:rgb|rgba|hsl|hsla|oklch)\(/g) ?? [];
      // Erlaubt: Anker in JSX (href="#main") und Farbwerte, die aus Tokens gelesen werden.
      const real = hits.filter((h) => !/^#(main|root)$/.test(h));
      expect(real, f).toEqual([]);
    }
  });

  it('nutzen Tokens für Gewichte, Ebenen und Radien', () => {
    const text = components.replace(/\/\*[\s\S]*?\*\//g, '');
    expect(text.match(/font-weight:\s*\d/g) ?? []).toEqual([]);
    expect(text.match(/z-index:\s*\d/g) ?? []).toEqual([]);
    expect(text.match(/border-radius:\s*\d+px/g) ?? []).toEqual([]);
    expect((text.match(/outline:[^;]*;/g) ?? []).filter((o) => !o.includes('--focus') && !/outline:\s*none;/.test(o))).toEqual([]);
  });

  it('haben keine Balken links', () => {
    expect(components.match(/border-(left|inline-start)\s*:/g) ?? []).toEqual([]);
  });

  it('färben Zustände nie über Rahmen in Akzent- oder Statusfarbe', () => {
    const STATE = /\.(active|selected|sel|current|on|checked|picked|now|today|focused|running|live|playing|over)\b|:checked|:focus(-visible|-within)?\b|\[aria-(selected|current|pressed|checked)|\[data-(state|selected)/;
    const FRAME = /(?:^|;)\s*(border(?:-[\w-]+)?|outline(?:-color)?|box-shadow)\s*:\s*([^;]+)/g;
    const ACCENT = /--(accent(-strong|-soft)?|ok|warn|crit|paused|unknown|danger-fill)\b/;
    const bad: string[] = [];
    for (const r of rules(components)) {
      if (!STATE.test(r.selector)) continue;
      for (const m of r.body.matchAll(FRAME)) if (ACCENT.test(m[2]!)) bad.push(`${r.selector} { ${m[1]}: ${m[2]} }`);
    }
    expect(bad).toEqual([]);
  });
});

/* ---------- Kontrast ---------- */
function block(selector: string): Record<string, string> {
  const start = tokens.indexOf(selector);
  const open = tokens.indexOf('{', start);
  const close = tokens.indexOf('}', open);
  const vars: Record<string, string> = {};
  for (const m of tokens.slice(open, close).matchAll(/(--[\w-]+):\s*(#[0-9a-fA-F]{6})/g)) vars[m[1]!] = m[2]!;
  return vars;
}
const lin = (c: number) => (c / 255 <= 0.04045 ? c / 255 / 12.92 : ((c / 255 + 0.055) / 1.055) ** 2.4);
const lum = (h: string) => 0.2126 * lin(parseInt(h.slice(1, 3), 16)) + 0.7152 * lin(parseInt(h.slice(3, 5), 16)) + 0.0722 * lin(parseInt(h.slice(5, 7), 16));
const contrast = (a: string, b: string) => (Math.max(lum(a), lum(b)) + 0.05) / (Math.min(lum(a), lum(b)) + 0.05);

describe('Kontrast (WCAG AA)', () => {
  const themes = { dunkel: block(':root,\n:root[data-theme="dark"]'), hell: block(':root[data-theme="light"]') };
  for (const [name, t] of Object.entries(themes)) {
    it(`Text und Status erreichen 4,5:1 im Theme ${name}`, () => {
      const fgs = ['--text', '--text-muted', '--text-subtle', '--accent', '--ok', '--warn', '--crit', '--unknown', '--paused'];
      const bgs = ['--bg', '--surface', '--surface-2', '--surface-3', '--code-bg', '--bg-hover', '--bg-active'];
      for (const fg of fgs) for (const bg of bgs) expect(contrast(t[fg]!, t[bg]!), `${fg} auf ${bg}`).toBeGreaterThanOrEqual(4.5);
      for (const s of ['ok', 'warn', 'crit', 'unknown', 'paused']) expect(contrast(t['--' + s]!, t[`--${s}-soft`]!), s + ' auf soft').toBeGreaterThanOrEqual(4.5);
      expect(contrast(t['--on-accent']!, t['--accent']!)).toBeGreaterThanOrEqual(4.5);
      expect(contrast(t['--on-danger']!, t['--danger-fill']!)).toBeGreaterThanOrEqual(4.5);
      expect(contrast(t['--text']!, t['--diff-add-bg']!)).toBeGreaterThanOrEqual(4.5);
      expect(contrast(t['--text']!, t['--diff-del-bg']!)).toBeGreaterThanOrEqual(4.5);
    });
    it(`Feldkanten und Fokusring erreichen 3:1 im Theme ${name}`, () => {
      for (const bg of ['--bg', '--surface', '--surface-2']) expect(contrast(t['--border-control']!, t[bg]!), bg).toBeGreaterThanOrEqual(3);
      for (const bg of ['--bg', '--surface', '--surface-3']) expect(contrast(t['--focus-ring']!, t[bg]!), bg).toBeGreaterThanOrEqual(3);
    });
  }
});

describe('Texte', () => {
  it('halten das Glossar ein: kein „Rechner“, keine Sie-Anrede, kein Leerzeichen vor …, keine Emojis', () => {
    for (const f of sources(root).filter((x) => x.endsWith('.tsx'))) {
      const text = readFileSync(f, 'utf8');
      expect(/Rechner/.test(text), f + ': Rechner').toBe(false);
      expect(/\b(Ihre[nmrs]?|Ihr)\b/.test(text), f + ': Sie-Anrede').toBe(false);
      expect(/[A-Za-zäöüß] …/.test(text), f + ': Leerzeichen vor …').toBe(false);
      expect(/[\u{1F300}-\u{1FAFF}\u{2600}-\u{26FF}\u{2700}-\u{27BF}]/u.test(text), f + ': Emoji').toBe(false);
    }
  });
});
