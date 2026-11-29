import * as RDialog from '@radix-ui/react-dialog';
import * as RTooltip from '@radix-ui/react-tooltip';
import { Lock, LoaderCircle, X } from 'lucide-react';
import { forwardRef, useId, type ButtonHTMLAttributes, type ComponentType, type InputHTMLAttributes, type ReactNode, type SelectHTMLAttributes, type TextareaHTMLAttributes } from 'react';
import { Link, type LinkProps } from 'react-router-dom';
import { toast } from 'sonner';
import { cn } from '@/lib/cn';
import type { Gate } from '@/lib/session';

type IconType = ComponentType<{ className?: string }>;

/* ---------- Tooltip ---------- */
export function Tip({ text, children, side }: { text: ReactNode; children: ReactNode; side?: 'top' | 'right' | 'bottom' | 'left' }) {
  if (!text) return <>{children}</>;
  return (
    <RTooltip.Root>
      <RTooltip.Trigger asChild>{children}</RTooltip.Trigger>
      <RTooltip.Portal>
        <RTooltip.Content className="tip" side={side} sideOffset={6} collisionPadding={8}>
          {text}
        </RTooltip.Content>
      </RTooltip.Portal>
    </RTooltip.Root>
  );
}

/* ---------- Knopf ---------- */
export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: 'default' | 'primary' | 'danger' | 'ghost';
  icon?: IconType;
  /** Nur Symbol: label wird zu aria-label und Tooltip */
  iconOnly?: boolean;
  label?: string;
  busy?: boolean;
  /** Ergebnis von usePermissions().gate(): gesperrt, sichtbar, erklärend */
  gate?: Gate;
}

/**
 * Gesperrte Knöpfe bleiben fokussierbar (aria-disabled statt disabled), tragen ein Schloss
 * und sagen bei Klick, warum sie gesperrt sind.
 */
export const Button = forwardRef<HTMLButtonElement, ButtonProps>(function Button(
  { variant = 'default', icon: Icon, iconOnly, label, busy, gate, className, children, onClick, disabled, type = 'button', ...rest },
  ref,
) {
  const locked = gate ? !gate.ok : false;
  const inactive = locked || disabled || busy;
  const Shown = busy ? LoaderCircle : locked && !iconOnly ? Lock : Icon;
  const btn = (
    <button
      ref={ref}
      type={type}
      className={cn('btn', variant === 'primary' && 'btn-primary', variant === 'danger' && 'btn-danger', variant === 'ghost' && 'btn-ghost', iconOnly && 'btn-icon', className)}
      aria-disabled={inactive || undefined}
      aria-label={iconOnly ? label : undefined}
      data-control={gate ? '' : undefined}
      data-locked={locked ? '' : undefined}
      onClick={(e) => {
        if (locked) {
          e.preventDefault();
          toast(gate?.text ?? 'Gesperrt.', { icon: <Lock className="i" /> });
          return;
        }
        if (inactive) {
          e.preventDefault();
          return;
        }
        onClick?.(e);
      }}
      {...rest}
    >
      {Shown && <Shown className={cn('i', busy && 'spin')} />}
      {!iconOnly && (children ?? label)}
    </button>
  );
  const tip = locked ? gate?.text : iconOnly ? label : undefined;
  return tip ? <Tip text={tip}>{btn}</Tip> : btn;
});

export function LinkButton({ icon: Icon, variant, className, children, ...rest }: LinkProps & { icon?: IconType; variant?: 'primary' | 'ghost' }) {
  return (
    <Link className={cn('btn', variant === 'primary' && 'btn-primary', variant === 'ghost' && 'btn-ghost', className)} {...rest}>
      {Icon && <Icon className="i" />}
      {children}
    </Link>
  );
}

/* ---------- Felder ---------- */
export function Field({ label, hint, error, children, htmlFor }: { label: ReactNode; hint?: ReactNode; error?: ReactNode; children: ReactNode; htmlFor?: string }) {
  return (
    <div className="field">
      <label htmlFor={htmlFor}>{label}</label>
      {children}
      {hint && <span className="hint">{hint}</span>}
      {error && <span className="err" role="alert">{error}</span>}
    </div>
  );
}

interface LabeledProps { label: ReactNode; hint?: ReactNode; error?: ReactNode; mono?: boolean }

export function TextField({ label, hint, error, mono, className, id: given, ...rest }: LabeledProps & InputHTMLAttributes<HTMLInputElement>) {
  // Eine übergebene id gilt für Feld und Label, sonst zeigt das Label ins Leere.
  const generated = useId();
  const id = given ?? generated;
  return (
    <Field label={label} hint={hint} error={error} htmlFor={id}>
      <input id={id} className={cn('input', mono && 'mono', className)} aria-invalid={error ? true : undefined} {...rest} />
    </Field>
  );
}

export function TextArea({ label, hint, error, className, ...rest }: LabeledProps & TextareaHTMLAttributes<HTMLTextAreaElement>) {
  const id = useId();
  return (
    <Field label={label} hint={hint} error={error} htmlFor={id}>
      <textarea id={id} className={cn('input', className)} aria-invalid={error ? true : undefined} {...rest} />
    </Field>
  );
}

export function SelectField({ label, hint, error, children, className, ...rest }: LabeledProps & SelectHTMLAttributes<HTMLSelectElement>) {
  const id = useId();
  return (
    <Field label={label} hint={hint} error={error} htmlFor={id}>
      <select id={id} className={cn('select', className)} {...rest}>
        {children}
      </select>
    </Field>
  );
}

export function Check({ label, checked, onChange, disabled }: { label: ReactNode; checked: boolean; onChange: (v: boolean) => void; disabled?: boolean }) {
  return (
    <label className="check">
      <input type="checkbox" checked={checked} disabled={disabled} onChange={(e) => onChange(e.target.checked)} />
      <span>{label}</span>
    </label>
  );
}

export function Switch({ checked, onChange, label, gate }: { checked: boolean; onChange: (v: boolean) => void; label: string; gate?: Gate }) {
  const locked = gate ? !gate.ok : false;
  const el = (
    <button
      type="button"
      role="switch"
      className="switch"
      aria-checked={checked}
      aria-label={label}
      aria-disabled={locked || undefined}
      onClick={() => (locked ? toast(gate?.text ?? 'Gesperrt.', { icon: <Lock className="i" /> }) : onChange(!checked))}
    />
  );
  return locked ? <Tip text={gate?.text}>{el}</Tip> : el;
}

export function Chip({ pressed, onClick, children, count }: { pressed: boolean; onClick: () => void; children: ReactNode; count?: number }) {
  return (
    <button type="button" className="chip" aria-pressed={pressed} onClick={onClick}>
      {children}
      {count != null && <span className="n">{count}</span>}
    </button>
  );
}

export function Kbd({ children }: { children: ReactNode }) {
  return <kbd>{children}</kbd>;
}

/* ---------- Dialog und Seitenfach ---------- */
export function Modal({ open, onClose, title, children, footer, wide, describedBy }: { open: boolean; onClose: () => void; title: ReactNode; children: ReactNode; footer?: ReactNode; wide?: boolean; describedBy?: string }) {
  return (
    <RDialog.Root open={open} onOpenChange={(o) => !o && onClose()}>
      <RDialog.Portal>
        <RDialog.Overlay className="dialog-overlay" />
        <RDialog.Content className={cn('dialog', wide && 'wide')} aria-describedby={describedBy}>
          <div className="dlg-body">
            <RDialog.Title asChild>
              <h2>{title}</h2>
            </RDialog.Title>
            {children}
          </div>
          {footer && <div className="dlg-foot">{footer}</div>}
        </RDialog.Content>
      </RDialog.Portal>
    </RDialog.Root>
  );
}

export function Drawer({ open, onClose, title, children, footer, wide }: { open: boolean; onClose: () => void; title: ReactNode; children: ReactNode; footer?: ReactNode; wide?: boolean }) {
  return (
    <RDialog.Root open={open} onOpenChange={(o) => !o && onClose()}>
      <RDialog.Portal>
        <RDialog.Overlay className="drawer-overlay" />
        <RDialog.Content className={cn('drawer', wide && 'wide')} aria-describedby={undefined}>
          <div className="drawer-head">
            <RDialog.Title asChild>
              <h2>{title}</h2>
            </RDialog.Title>
            <RDialog.Close asChild>
              <button type="button" className="btn btn-ghost btn-icon" aria-label="Schließen">
                <X className="i" />
              </button>
            </RDialog.Close>
          </div>
          <div className="drawer-body">{children}</div>
          {footer && <div className="drawer-foot">{footer}</div>}
        </RDialog.Content>
      </RDialog.Portal>
    </RDialog.Root>
  );
}

/* ---------- Tabs innerhalb einer Seite (Zustand im Aufrufer oder in der URL) ---------- */
export interface TabDef { id: string; label: ReactNode; count?: number }
export function Tabs({ tabs, value, onChange, label }: { tabs: TabDef[]; value: string; onChange: (id: string) => void; label: string }) {
  return (
    <div
      className="tabs"
      role="tablist"
      aria-label={label}
      onKeyDown={(e) => {
        const i = tabs.findIndex((t) => t.id === value);
        let n = -1;
        if (e.key === 'ArrowRight') n = (i + 1) % tabs.length;
        if (e.key === 'ArrowLeft') n = (i - 1 + tabs.length) % tabs.length;
        if (e.key === 'Home') n = 0;
        if (e.key === 'End') n = tabs.length - 1;
        const next = tabs[n];
        if (next) {
          e.preventDefault();
          onChange(next.id);
          (e.currentTarget.querySelectorAll('[role="tab"]')[n] as HTMLElement | undefined)?.focus();
        }
      }}
    >
      {tabs.map((t) => (
        <button key={t.id} type="button" role="tab" className="tab" aria-selected={t.id === value} tabIndex={t.id === value ? 0 : -1} onClick={() => onChange(t.id)}>
          {t.label}
          {t.count != null && <span className="n">{t.count}</span>}
        </button>
      ))}
    </div>
  );
}
