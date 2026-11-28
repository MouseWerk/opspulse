import { lazy, Suspense, useEffect, useState } from 'react';
import type { MonacoEditorProps } from './MonacoEditor';

const Monaco = lazy(() => import('./MonacoEditor'));

/** Nur lesende Anzeige mit Zeilennummern. Auch der Platzhalter, bis Monaco geladen ist. */
export function CodeView({ text, label, maxHeight }: { text: string; label: string; maxHeight?: string }) {
  const lines = text.replace(/\n$/, '').split('\n');
  return (
    <pre className="code mono" aria-label={label} tabIndex={0} style={maxHeight ? { maxHeight } : undefined}>
      {lines.map((l, i) => (
        <span key={i}>{l || ' '}</span>
      ))}
    </pre>
  );
}

function useNarrow() {
  const [narrow, setNarrow] = useState(() => window.matchMedia('(max-width: 47.99rem)').matches);
  useEffect(() => {
    const mq = window.matchMedia('(max-width: 47.99rem)');
    const on = () => setNarrow(mq.matches);
    mq.addEventListener('change', on);
    return () => mq.removeEventListener('change', on);
  }, []);
  return narrow;
}

/** Monaco am Computer, nur lesende Ansicht am Telefon (CONCEPT.md 12.7). */
export function CodeEditor(props: MonacoEditorProps) {
  const narrow = useNarrow();
  if (narrow) return <CodeView text={props.value} label={props.label} />;
  return (
    <Suspense fallback={<CodeView text={props.value} label={props.label} />}>
      <Monaco {...props} />
    </Suspense>
  );
}

export { useNarrow };
