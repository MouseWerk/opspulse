// Monaco lokal gebündelt: Kern-API, wenige Editor-Funktionen, zwei eigene Sprachen.
// Kein CDN-Lader, der Worker kommt aus dem eigenen Bundle (CSP: worker-src 'self' blob:).
import * as monaco from 'monaco-editor/editor/editor.api.js';
import 'monaco-editor/features/codeEditor/register.js';
import 'monaco-editor/features/codicon/register.js';
import 'monaco-editor/features/readOnlyMessage/register.js';
import 'monaco-editor/features/find/register.js';
import 'monaco-editor/features/folding/register.js';
import 'monaco-editor/features/bracketMatching/register.js';
import 'monaco-editor/features/comment/register.js';
import 'monaco-editor/features/linesOperations/register.js';
import 'monaco-editor/features/multicursor/register.js';
import 'monaco-editor/features/clipboard/register.js';
import 'monaco-editor/features/contextmenu/register.js';
import 'monaco-editor/features/hover/register.js';
import 'monaco-editor/features/indentation/register.js';
import 'monaco-editor/features/wordHighlighter/register.js';
import EditorWorker from 'monaco-editor/editor/editor.worker.js?worker';
import { loader } from '@monaco-editor/react';
import { token } from './theme';

(self as unknown as { MonacoEnvironment: { getWorker: () => Worker } }).MonacoEnvironment = {
  getWorker: () => new EditorWorker(),
};

loader.config({ monaco: monaco as unknown as NonNullable<Parameters<typeof loader.config>[0]['monaco']> });

monaco.languages.register({ id: 'caddyfile' });
monaco.languages.setLanguageConfiguration('caddyfile', {
  comments: { lineComment: '#' },
  brackets: [['{', '}'], ['(', ')']],
  autoClosingPairs: [{ open: '{', close: '}' }, { open: '"', close: '"' }, { open: '(', close: ')' }, { open: '`', close: '`' }],
  indentationRules: { increaseIndentPattern: /\{\s*$/, decreaseIndentPattern: /^\s*\}/ },
});
monaco.languages.setMonarchTokensProvider('caddyfile', {
  defaultToken: '',
  directives: [
    'reverse_proxy', 'file_server', 'encode', 'header', 'respond', 'redir', 'rewrite', 'handle', 'handle_path', 'handle_errors', 'route', 'root', 'tls', 'log', 'import',
    'basic_auth', 'basicauth', 'php_fastcgi', 'try_files', 'uri', 'request_header', 'request_body', 'templates', 'bind', 'abort', 'error', 'forward_auth', 'map', 'vars',
    'method', 'metrics', 'push', 'tracing', 'skip_log', 'log_skip', 'invoke', 'fs', 'intercept', 'email', 'acme_ca', 'admin', 'servers', 'storage', 'on_demand_tls',
    'auto_https', 'debug', 'order', 'grace_period', 'http_port', 'https_port', 'default_sni', 'local_certs', 'skip_install_trust', 'cert_issuer', 'acme_dns', 'persist_config',
    'header_up', 'header_down', 'transport', 'lb_policy', 'health_uri', 'health_interval', 'health_timeout', 'flush_interval', 'dns', 'protocols', 'ciphers', 'curves', 'output', 'format', 'level',
  ],
  tokenizer: {
    root: [
      [/#.*$/, 'comment'],
      [/"/, 'string', '@dq'],
      [/`/, 'string', '@bt'],
      [/\{\$[^}]+\}/, 'variable'],
      [/\{[a-zA-Z_][\w.\-:>]*\}/, 'variable'],
      [/@[\w-]+/, 'type'],
      [/\([\w-]+\)/, 'type'],
      [/^\s*(?:https?:\/\/)?(?:\*\.)?[\w-]+(?:\.[\w*-]+)+(?::\d+)?(?:\/\S*)?(?=[\s,{]|$)/, 'tag'],
      [/^\s*:\d+(?=[\s,{]|$)/, 'tag'],
      [/\b\d+(?:\.\d+)+(?::\d+)?(?:\/\d+)?\b/, 'number'],
      [/\b\d+[smhdkKMG]?[bB]?\b/, 'number'],
      [/[a-z_][\w]*/, { cases: { '@directives': 'keyword', '@default': '' } }],
      [/[{}]/, 'delimiter.bracket'],
    ],
    dq: [[/[^\\"]+/, 'string'], [/\\./, 'string.escape'], [/"/, 'string', '@pop']],
    bt: [[/[^`]+/, 'string'], [/`/, 'string', '@pop']],
  },
} as monaco.languages.IMonarchLanguage);

monaco.languages.register({ id: 'quadlet' });
monaco.languages.setLanguageConfiguration('quadlet', { comments: { lineComment: '#' } });
monaco.languages.setMonarchTokensProvider('quadlet', {
  defaultToken: '',
  tokenizer: {
    root: [
      [/^\s*[#;].*$/, 'comment'],
      [/^\s*\[[^\]]+\]\s*$/, 'keyword'],
      [/^(\s*[A-Za-z][\w-]*)(\s*=)/, ['tag', 'delimiter']],
      [/\\$/, 'string.escape'],
      [/%[a-zA-Z%]/, 'variable'],
      [/\b\d+(?:\.\d+)+(?::\d+)*\b/, 'number'],
      [/\b(?:true|false|yes|no|on|off)\b/, 'number'],
      [/\b\d+[smhd]?\b/, 'number'],
      [/"[^"]*"/, 'string'],
    ],
  },
} as monaco.languages.IMonarchLanguage);

/** Zwei Themes aus den Tokens. Wird bei jedem Theme-Wechsel neu aufgebaut. */
export function defineThemes() {
  const prev = document.documentElement.dataset.theme;
  for (const name of ['dark', 'light'] as const) {
    document.documentElement.dataset.theme = name;
    const c = (v: string) => token(v).replace('#', '');
    monaco.editor.defineTheme('opspulse-' + name, {
      base: name === 'dark' ? 'vs-dark' : 'vs',
      inherit: false,
      rules: [
        { token: '', foreground: c('--text') },
        { token: 'comment', foreground: c('--syn-comment') },
        { token: 'keyword', foreground: c('--syn-keyword') },
        { token: 'string', foreground: c('--syn-string') },
        { token: 'string.escape', foreground: c('--syn-string') },
        { token: 'number', foreground: c('--syn-number') },
        { token: 'tag', foreground: c('--syn-name') },
        { token: 'type', foreground: c('--syn-keyword') },
        { token: 'variable', foreground: c('--syn-number') },
        { token: 'delimiter', foreground: c('--text-muted') },
      ],
      colors: {
        'editor.background': token('--code-bg'),
        'editorBracketHighlight.foreground1': token('--text-muted'),
        'editorBracketHighlight.foreground2': token('--text-muted'),
        'editorBracketHighlight.foreground3': token('--text-muted'),
        'editorBracketHighlight.foreground4': token('--text-muted'),
        'editorBracketHighlight.foreground5': token('--text-muted'),
        'editorBracketHighlight.foreground6': token('--text-muted'),
        'editorBracketMatch.background': token('--bg-active'),
        'editorBracketMatch.border': token('--border-strong'),
        'editor.foreground': token('--text'),
        'editorLineNumber.foreground': token('--text-subtle'),
        'editorLineNumber.activeForeground': token('--text'),
        'editor.lineHighlightBackground': token('--bg-hover'),
        'editor.lineHighlightBorder': token('--bg-hover'),
        'editor.selectionBackground': token('--accent-soft'),
        'editor.inactiveSelectionBackground': token('--bg-active'),
        'editorCursor.foreground': token('--text'),
        'editorIndentGuide.background1': token('--border'),
        'editorIndentGuide.activeBackground1': token('--border-strong'),
        'editorWidget.background': token('--surface-3'),
        'editorWidget.border': token('--border-strong'),
        'editorHoverWidget.background': token('--surface-3'),
        'editorHoverWidget.border': token('--border-strong'),
        'input.background': token('--surface-2'),
        'input.border': token('--border-control'),
        'focusBorder': token('--focus-ring'),
        'scrollbarSlider.background': token('--bg-active'),
        'scrollbarSlider.hoverBackground': token('--border-strong'),
        'editorError.foreground': token('--crit'),
        'editorWarning.foreground': token('--warn'),
        'editorGutter.background': token('--code-bg'),
        'menu.background': token('--surface-3'),
        'menu.foreground': token('--text'),
        'menu.selectionBackground': token('--bg-active'),
        'menu.selectionForeground': token('--text'),
      },
    });
  }
  if (prev) document.documentElement.dataset.theme = prev;
}
defineThemes();

export { monaco };
