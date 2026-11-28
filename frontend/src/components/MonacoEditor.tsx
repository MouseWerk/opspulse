import Editor from '@monaco-editor/react';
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

export default function MonacoEditor({ value, onChange, language, readOnly, markers, label, onSave }: MonacoEditorProps) {
  const { resolved } = useTheme();
  const ed = useRef<monaco.editor.IStandaloneCodeEditor | null>(null);
  const save = useRef(onSave);
  save.current = onSave;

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
        endColumn: model.getLineMaxColumn(Math.min(m.line, model.getLineCount())),
        message: m.message,
        severity: m.severity === 'error' ? monaco.MarkerSeverity.Error : monaco.MarkerSeverity.Warning,
      })),
    );
  }, [markers]);

  return (
    <div className="monaco-host">
      <Editor
        value={value}
        language={language}
        theme={'opspulse-' + resolved}
        onChange={(v) => onChange?.(v ?? '')}
        onMount={(editor) => {
          ed.current = editor;
          editor.addCommand(monaco.KeyMod.CtrlCmd | monaco.KeyCode.KeyS, () => save.current?.());
          // Esc verlässt den Editor, damit Tab nicht gefangen ist.
          editor.addCommand(monaco.KeyCode.Escape, () => (document.activeElement as HTMLElement | null)?.blur(), '!findWidgetVisible && !suggestWidgetVisible');
        }}
        options={{
          readOnly,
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
        }}
      />
    </div>
  );
}
