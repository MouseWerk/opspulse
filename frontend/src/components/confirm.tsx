import * as RDialog from '@radix-ui/react-dialog';
import { useEffect, useRef, useState, type ReactNode } from 'react';
import { errorText } from '@/lib/api';
import { Button } from './ui';
import { Notice } from './parts';

export interface ConfirmProps {
  open: boolean;
  onClose: () => void;
  /** Die Frage mit dem Namen des Objekts */
  title: ReactNode;
  children?: ReactNode;
  /** Kasten „Betroffen“: was OpsPulse über die Folgen weiß */
  affected?: [string, ReactNode][];
  /** Verb der Aktion. Dasselbe Wort steht danach in der Meldung. */
  action: string;
  busyLabel?: string;
  danger?: boolean;
  /** Stufe 3: Name, der getippt werden muss */
  typeName?: string;
  onConfirm: () => Promise<unknown> | void;
  wide?: boolean;
  extra?: ReactNode;
}

/**
 * Bestätigungsdialog (CONCEPT.md 12.4). Der Fokus startet auf „Abbrechen“,
 * Eingabe löst die Aktion nie aus, Fehler stehen im Dialog.
 */
export function Confirm({ open, onClose, title, children, affected, action, busyLabel, danger, typeName, onConfirm, wide, extra }: ConfirmProps) {
  const cancel = useRef<HTMLButtonElement>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const [typed, setTyped] = useState('');

  useEffect(() => {
    if (open) {
      setError(null);
      setTyped('');
      setBusy(false);
    }
  }, [open]);

  const ready = !typeName || typed.trim() === typeName;

  const run = async () => {
    setBusy(true);
    setError(null);
    try {
      await onConfirm();
      onClose();
    } catch (e) {
      setError(e);
    } finally {
      setBusy(false);
    }
  };

  return (
    <RDialog.Root open={open} onOpenChange={(o) => !o && !busy && onClose()}>
      <RDialog.Portal>
        <RDialog.Overlay className="dialog-overlay" />
        <RDialog.Content
          className={wide ? 'dialog wide' : 'dialog'}
          aria-describedby={undefined}
          onOpenAutoFocus={(e) => {
            e.preventDefault();
            cancel.current?.focus();
          }}
        >
          <div className="dlg-body">
            <RDialog.Title asChild>
              <h2>{title}</h2>
            </RDialog.Title>
            {children}
            {affected && affected.length > 0 && (
              <div className="what">
                {affected.map(([k, v]) => (
                  <span key={k}>
                    <span className="subtle">{k}</span> {v}
                  </span>
                ))}
              </div>
            )}
            {extra}
            {typeName && (
              <div className="field">
                <label htmlFor="confirm-name">Tippe zur Bestätigung den Namen</label>
                <input id="confirm-name" className="input" placeholder={typeName} value={typed} onChange={(e) => setTyped(e.target.value)} autoComplete="off" />
              </div>
            )}
            {error != null && <Notice kind="crit" className="!mb-0">{errorText(error)}</Notice>}
          </div>
          <div className="dlg-foot">
            <Button ref={cancel} onClick={onClose} disabled={busy}>
              Abbrechen
            </Button>
            <Button variant={danger ? 'danger' : 'primary'} busy={busy} disabled={!ready} onClick={() => void run()}>
              {busy ? (busyLabel ?? action + '…') : action}
            </Button>
          </div>
        </RDialog.Content>
      </RDialog.Portal>
    </RDialog.Root>
  );
}
