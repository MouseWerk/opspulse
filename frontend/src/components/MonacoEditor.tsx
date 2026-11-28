import { useEffect, useRef } from 'react';
import { monaco } from '@/lib/monaco';
import { useTheme } from '@/lib/theme';

export interface Marker { line: number; message: string; severity: 'error' | 'warning' }

export interface MonacoEditorProps {
  value: string;
  onChange?: (v: string) => void;
  language: 'caddyfile' | 'quadlet';
  readOnly?: boolean;
  markers?: Marker[];
  label: string;
  /** Strg+S */
  onSave?: () => void;
}

/** Monaco direkt eingebunden, ohne Lader: alles kommt aus dem eigenen Bundle. */
export default function MonacoEditor({ value, onChange, language, readOnly, markers, label, onSave }: MonacoEditorProps) {
  const { resolved } = useTheme();
  const host = useRef<HTMLDivElement>(null);
  const ed = useRef<monaco.editor.IStandaloneCodeEditor | null>(null);
  const change = useRef(onChange);
  const save = useRef(onSave);
  change.current = onChange;
  save.current = onSave;

  // Einmal anlegen. Wert, Sprache, Theme und Schreibschutz folgen in eigenen Effekten.
  useEffect(() => {
    if (!host.current) return;
    const editor = monaco.editor.create(host.current, {
      value: '',
      ariaLabel: label,
      fontFamily: '"Atkinson Hyperlegible Mono", ui-monospace, monospace',
      fontSize: 13,
      lineHeight: 20,
      fontLigatures: false,
      minimap: { enabled: false },
      insertSpaces: false,
      tabSize: 4,
      detectIndentation: false,
      scrollBeyondLastLine: false,
      renderLineHighlight: 'line',
      automaticLayout: true,
      wordWrap: 'off',
      padding: { top: 8, bottom: 8 },
      stickyScroll: { enabled: false },
      overviewRulerBorder: false,
      tabFocusMode: false,
      unicodeHighlight: { ambiguousCharacters: false },
      bracketPairColorization: { enabled: false },
      guides: { bracketPairs: false, indentation: true },
      folding: false,
      contextmenu: false,
      hover: { enabled: 'off' },
      occurrencesHighlight: 'off',
      links: false,
      quickSuggestions: false,
      suggestOnTriggerCharacters: false,
      lightbulb: { enabled: 'off' as monaco.editor.ShowLightbulbIconMode },
    });
    ed.current = editor;
    const sub = editor.onDidChangeModelContent(() => change.current?.(editor.getValue()));
    editor.addCommand(monaco.KeyMod.CtrlCmd | monaco.KeyCode.KeyS, () => save.current?.());
    // Esc verlässt den Editor, damit Tab nicht gefangen ist.
    editor.addCommand(monaco.KeyCode.Escape, () => (document.activeElement as HTMLElement | null)?.blur(), '!findWidgetVisible && !suggestWidgetVisible');
    return () => {
      sub.dispose();
      editor.getModel()?.dispose();
      editor.dispose();
      ed.current = null;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    const editor = ed.current;
    if (editor && editor.getValue() !== value) editor.setValue(value);
  }, [value]);

  useEffect(() => {
    const model = ed.current?.getModel();
    if (model) monaco.editor.setModelLanguage(model, language);
  }, [language]);

  useEffect(() => {
    monaco.editor.setTheme('opspulse-' + resolved);
  }, [resolved]);

  useEffect(() => {
    ed.current?.updateOptions({ readOnly: Boolean(readOnly), ariaLabel: label });
  }, [readOnly, label]);

  useEffect(() => {
    const model = ed.current?.getModel();
    if (!model) return;
    monaco.editor.setModelMarkers(
      model,
      'opspulse',
      (markers ?? []).map((m) => ({
        startLineNumber: m.line,
        endLineNumber: m.line,
        startColumn: 1,
        endColumn: model.getLineMaxColumn(Math.min(Math.max(1, m.line), model.getLineCount())),
        message: m.message,
        severity: m.severity === 'error' ? monaco.MarkerSeverity.Error : monaco.MarkerSeverity.Warning,
      })),
    );
  }, [markers, value]);

  return <div className="monaco-host" ref={host} />;
}
