import { ChevronDown } from "lucide-react";
import { useEffect, useRef, useState } from "react";

// The phone's shared pieces, so every screen reads the same: a title and
// subtitle, section cards with list rows, a segmented control, a switch, and a
// bottom sheet for forms. Sizes follow one scale: 22 for screen titles, 16 for
// rows that lead, 14 for body text, 12 for details, 11 for labels.

/** A screen's title and what it is for. */
export function ScreenHeader(props: { title: string; subtitle?: string; children?: React.ReactNode }): React.JSX.Element {
  return (
    <header className="flex items-start justify-between gap-3 pt-[max(env(safe-area-inset-top),0.75rem)]">
      <div className="flex min-w-0 flex-col gap-1">
        <h1 className="text-[length:calc(22px*var(--pf-text,1))] leading-tight font-semibold tracking-tight">{props.title}</h1>
        {props.subtitle && <p className="text-[length:calc(13px*var(--pf-text,1))] leading-relaxed text-subtle">{props.subtitle}</p>}
      </div>
      {props.children}
    </header>
  );
}

/** A group of rows in one card, under a small label. */
export function Section(props: { label?: string; children: React.ReactNode }): React.JSX.Element {
  return (
    <section className="flex flex-col gap-2">
      {props.label && <h2 className="px-1 text-[length:calc(11px*var(--pf-text,1))] font-semibold tracking-[0.08em] text-subtle uppercase">{props.label}</h2>}
      <div className="divide-y divide-line overflow-hidden rounded-2xl border border-line bg-surface">{props.children}</div>
    </section>
  );
}

/** Two to four choices in one row: the active one is raised. */
export function Segmented(props: {
  label: string;
  value: string;
  onChange: (value: string) => void;
  options: { value: string; label: string; badge?: React.ReactNode }[];
  testid?: string;
}): React.JSX.Element {
  return (
    <div role="radiogroup" aria-label={props.label} data-testid={props.testid} className="flex gap-1 rounded-xl bg-raised p-1">
      {props.options.map((o) => {
        const on = o.value === props.value;
        return (
          <button
            key={o.value}
            type="button"
            role="radio"
            aria-checked={on}
            onClick={() => props.onChange(o.value)}
            className={`relative flex min-w-0 flex-1 items-center justify-center gap-1.5 rounded-lg px-2 py-2 text-[length:calc(13px*var(--pf-text,1))] font-medium whitespace-nowrap transition-colors active:opacity-80 ${
              on ? "bg-surface text-fg shadow-sm" : "text-dim"
            }`}
          >
            {o.label}
            {o.badge}
          </button>
        );
      })}
    </div>
  );
}

/** An on/off switch sized for a thumb. */
export function Switch(props: { label: string; on: boolean; onChange: (on: boolean) => void }): React.JSX.Element {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={props.on}
      aria-label={props.label}
      onClick={() => props.onChange(!props.on)}
      style={{ width: 48, height: 28 }}
      className={`relative shrink-0 rounded-full transition-colors ${props.on ? "bg-ink" : "bg-raised"}`}
    >
      <span
        style={{ width: 24, height: 24, top: 2, left: 2, transform: props.on ? "translateX(20px)" : "translateX(0px)" }}
        className="absolute rounded-full bg-surface shadow transition-transform"
      />
    </button>
  );
}

/** A row with a title, a detail line, and a control on the right. */
export function ToggleRow(props: { title: string; detail?: string; children: React.ReactNode }): React.JSX.Element {
  return (
    <div className="flex items-center justify-between gap-4 px-4 py-3.5">
      <div className="flex min-w-0 flex-col gap-0.5">
        <span className="text-[length:calc(15px*var(--pf-text,1))] font-medium">{props.title}</span>
        {props.detail && <span className="text-[length:calc(12.5px*var(--pf-text,1))] leading-snug text-subtle">{props.detail}</span>}
      </div>
      <div className="shrink-0">{props.children}</div>
    </div>
  );
}

/** A bottom sheet: the content slides up over the screen; tapping outside or Close dismisses it. */
export function Sheet(props: { title: string; onClose: () => void; children: React.ReactNode; footer?: React.ReactNode }): React.JSX.Element {
  const panel = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const esc = (e: KeyboardEvent) => e.key === "Escape" && props.onClose();
    window.addEventListener("keydown", esc);
    return () => window.removeEventListener("keydown", esc);
  }, [props]);
  return (
    <div className="fixed inset-0 z-40 flex flex-col justify-end bg-black/40" onClick={props.onClose}>
      <div
        ref={panel}
        role="dialog"
        aria-modal="true"
        aria-label={props.title}
        onClick={(e) => e.stopPropagation()}
        className="flex max-h-[90vh] flex-col rounded-t-3xl bg-surface shadow-pop"
      >
        <div className="mx-auto mt-2 h-1 w-10 shrink-0 rounded-full bg-line" aria-hidden="true" />
        <div className="flex items-center justify-between gap-3 px-5 pt-3 pb-2">
          <h2 className="text-[length:calc(18px*var(--pf-text,1))] font-semibold tracking-tight">{props.title}</h2>
          <button
            type="button"
            onClick={props.onClose}
            className="rounded-full px-3 py-1.5 text-[length:calc(13.5px*var(--pf-text,1))] font-medium text-dim active:bg-raised"
          >
            Close
          </button>
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto px-5 pt-2 pb-4">{props.children}</div>
        {props.footer && <div className="border-t border-line px-5 pt-3 pb-[max(env(safe-area-inset-bottom),0.75rem)]">{props.footer}</div>}
      </div>
    </div>
  );
}

/** A labelled field for forms. */
export function Field(props: { label: string; hint?: string; children: React.ReactNode }): React.JSX.Element {
  return (
    <label className="flex flex-col gap-2">
      <span className="text-[length:calc(13.5px*var(--pf-text,1))] font-medium">{props.label}</span>
      {props.children}
      {props.hint && <span className="text-[length:calc(12px*var(--pf-text,1))] leading-snug text-subtle">{props.hint}</span>}
    </label>
  );
}

/** The field style shared by phone forms. */
export const phoneInput =
  "w-full rounded-xl border border-line bg-canvas px-3.5 py-3 text-[length:calc(15px*var(--pf-text,1))] outline-none placeholder:text-subtle focus:border-accent";

/** The primary action at the foot of a screen or sheet. */
export function PrimaryButton(props: { onClick: () => void; disabled?: boolean; testid?: string; children: React.ReactNode }): React.JSX.Element {
  return (
    <button
      type="button"
      data-testid={props.testid}
      disabled={props.disabled}
      onClick={props.onClick}
      className="flex w-full items-center justify-center gap-2 rounded-2xl bg-ink py-3.5 text-[length:calc(15px*var(--pf-text,1))] font-semibold text-ink-fg active:opacity-90 disabled:opacity-40"
    >
      {props.children}
    </button>
  );
}

/** A dropdown-looking control that opens a list of choices. */
export function Chevron(): React.JSX.Element {
  return <ChevronDown size={15} strokeWidth={2} className="shrink-0 text-subtle" />;
}

/** Keeps a value in step with a timer (used for "updated x ago" style text). */
export function useNow(everyMs: number): number {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const id = setInterval(() => setNow(Date.now()), everyMs);
    return () => clearInterval(id);
  }, [everyMs]);
  return now;
}
