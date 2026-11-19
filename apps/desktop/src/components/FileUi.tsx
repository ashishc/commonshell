import type { LucideIcon } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";

// Small pieces the Files panel shares: a menu (a file's actions), and
// dialogs to confirm something or to ask for a name.

export interface MenuItem {
  label: string;
  icon?: LucideIcon;
  danger?: boolean;
  testid?: string;
  onSelect: () => void;
}

/** A menu at a point (a right-click, or under a "…" button); closes on a pick, Escape or a click outside. */
export function Menu(props: { at: { x: number; y: number }; items: MenuItem[]; phone: boolean; onClose: () => void }): React.JSX.Element {
  const box = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState(props.at);
  useLayoutEffect(() => {
    const r = box.current?.getBoundingClientRect();
    if (!r) return;
    setPos({
      x: Math.max(8, Math.min(props.at.x, window.innerWidth - r.width - 8)),
      y: Math.max(8, props.at.y + r.height > window.innerHeight - 8 ? props.at.y - r.height : props.at.y),
    });
  }, [props.at]);
  useEffect(() => {
    const away = (e: Event) => {
      if (!box.current?.contains(e.target as Node)) props.onClose();
    };
    const key = (e: KeyboardEvent) => e.key === "Escape" && props.onClose();
    document.addEventListener("pointerdown", away, true);
    document.addEventListener("keydown", key);
    return () => {
      document.removeEventListener("pointerdown", away, true);
      document.removeEventListener("keydown", key);
    };
  }, [props]);
  return createPortal(
    <div
      ref={box}
      role="menu"
      data-testid="file-menu"
      style={{ left: pos.x, top: pos.y }}
      className={`fixed z-50 rounded-xl border border-line bg-surface p-1 shadow-pop ${props.phone ? "min-w-[220px]" : "min-w-[180px]"}`}
    >
      {props.items.map((item) => (
        <button
          key={item.label}
          type="button"
          role="menuitem"
          data-testid={item.testid}
          onClick={() => {
            props.onClose();
            item.onSelect();
          }}
          className={`flex w-full items-center gap-2.5 rounded-lg px-2.5 text-left hover:bg-raised active:bg-raised ${
            props.phone ? "py-3 text-[length:calc(15px*var(--cs-text,1))]" : "py-1.5 text-[length:calc(13px*var(--cs-text,1))]"
          } ${item.danger ? "text-danger" : "text-fg"}`}
        >
          {item.icon && <item.icon size={props.phone ? 17 : 14} strokeWidth={1.8} className={item.danger ? "" : "text-dim"} />}
          {item.label}
        </button>
      ))}
    </div>,
    document.body,
  );
}

export interface DialogAction {
  label: string;
  kind?: "primary" | "danger" | "plain";
  testid?: string;
  onClick: () => void;
}

export function Dialog(props: {
  title: string;
  children?: React.ReactNode;
  actions: DialogAction[];
  phone: boolean;
  onCancel: () => void;
}): React.JSX.Element {
  useEffect(() => {
    const key = (e: KeyboardEvent) => e.key === "Escape" && props.onCancel();
    document.addEventListener("keydown", key);
    return () => document.removeEventListener("keydown", key);
  }, [props]);
  return createPortal(
    <div
      className="fixed inset-0 z-50 grid place-items-center bg-black/30 p-4"
      onPointerDown={(e) => e.target === e.currentTarget && props.onCancel()}
    >
      <div role="dialog" aria-label={props.title} data-testid="file-dialog" className="w-full max-w-[400px] rounded-2xl border border-line bg-surface p-5 shadow-pop">
        <h2 className={`font-semibold text-fg ${props.phone ? "text-[length:calc(17px*var(--cs-text,1))]" : "text-[length:calc(14.5px*var(--cs-text,1))]"}`}>{props.title}</h2>
        {props.children && <div className={`mt-2 leading-relaxed text-dim ${props.phone ? "text-[length:calc(15px*var(--cs-text,1))]" : "text-[length:calc(13px*var(--cs-text,1))]"}`}>{props.children}</div>}
        <div className={`mt-5 flex justify-end gap-2 ${props.phone ? "flex-col-reverse" : "flex-wrap"}`}>
          {props.actions.map((a) => (
            <button
              key={a.label}
              type="button"
              data-testid={a.testid}
              onClick={a.onClick}
              className={`rounded-lg font-medium ${props.phone ? "py-3 text-[length:calc(15.5px*var(--cs-text,1))]" : "px-3.5 py-1.5 text-[length:calc(13px*var(--cs-text,1))]"} ${
                a.kind === "primary"
                  ? "bg-ink text-ink-fg hover:opacity-90"
                  : a.kind === "danger"
                    ? "bg-danger text-white hover:opacity-90"
                    : "border border-line text-fg hover:bg-raised"
              }`}
            >
              {a.label}
            </button>
          ))}
        </div>
      </div>
    </div>,
    document.body,
  );
}

/** Ask for a name (a new file, a rename). `check` returns what's wrong with it, if anything. */
export function NamePrompt(props: {
  title: string;
  hint?: string;
  initial: string;
  action: string;
  phone: boolean;
  check: (name: string) => string | null;
  onDone: (name: string) => void;
  onCancel: () => void;
}): React.JSX.Element {
  const [name, setName] = useState(props.initial);
  const [problem, setProblem] = useState<string | null>(null);
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    const el = input.current;
    if (!el) return;
    el.focus();
    // Select the name without its extension, as Finder does.
    const dot = props.initial.lastIndexOf(".");
    el.setSelectionRange(0, dot > 0 ? dot : props.initial.length);
  }, [props.initial]);
  const submit = () => {
    const wrong = props.check(name.trim());
    if (wrong) setProblem(wrong);
    else props.onDone(name.trim());
  };
  return (
    <Dialog
      title={props.title}
      phone={props.phone}
      onCancel={props.onCancel}
      actions={[
        { label: "Cancel", onClick: props.onCancel },
        { label: props.action, kind: "primary", testid: "file-prompt-ok", onClick: submit },
      ]}
    >
      {props.hint && <p className="mb-2">{props.hint}</p>}
      <input
        ref={input}
        data-testid="file-prompt-input"
        value={name}
        autoCapitalize="off"
        autoCorrect="off"
        spellCheck={false}
        onChange={(e) => {
          setName(e.target.value);
          setProblem(null);
        }}
        onKeyDown={(e) => e.key === "Enter" && submit()}
        className={`w-full rounded-lg border border-line-strong bg-surface px-3 font-mono text-fg outline-none focus:border-accent ${
          props.phone ? "py-2.5 text-[length:calc(15px*var(--cs-text,1))]" : "py-1.5 text-[length:calc(13px*var(--cs-text,1))]"
        }`}
      />
      {problem && <p className="mt-2 text-danger">{problem}</p>}
    </Dialog>
  );
}

/** What's wrong with a name typed for a new file or a rename (it may include folders: `src/new.ts`). */
export function badName(name: string): string | null {
  if (!name) return "Type a name.";
  if (name.startsWith("/") || name.startsWith("~")) return "Give a name inside this folder, not a full path.";
  const parts = name.split("/");
  if (parts.some((p) => p === "" || p === "." || p === "..")) return "That name isn't usable.";
  if (parts.includes(".git")) return "Files inside .git can't be changed here.";
  return null;
}
