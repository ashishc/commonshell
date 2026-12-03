// What the New button, ⌘T, the welcome page and opening a folder start: the
// person picks it in the New menu. Kept in localStorage, per Mac.

import { useSyncExternalStore } from "react";

/** "agent" (Commonshell agent), "shell", "engine:<id>" (Kiro, Codex, …), or "command:<id>". */
export type NewDefault = "agent" | "shell" | `engine:${string}` | `command:${string}`;

const KEY = "cs.new.default";
const listeners = new Set<() => void>();

export function loadNewDefault(): NewDefault {
  try {
    const v = localStorage.getItem(KEY);
    if (
      v === "agent" ||
      v === "shell" ||
      (v?.startsWith("engine:") && v.length > 7) ||
      (v?.startsWith("command:") && v.length > 8)
    )
      return v as NewDefault;
  } catch {
    // Storage off: the default.
  }
  return "agent";
}

export function saveNewDefault(v: NewDefault): void {
  try {
    localStorage.setItem(KEY, v);
  } catch {
    // Storage full or off: it lasts until the window closes.
  }
  current = v;
  listeners.forEach((l) => l());
}

let current: NewDefault | null = null;

/** The current choice, re-rendering when it changes. */
export function useNewDefault(): NewDefault {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => (current ??= loadNewDefault()),
  );
}

/** The current choice, outside React. */
export function newDefault(): NewDefault {
  return (current ??= loadNewDefault());
}

/** The kind of tab New opens now, as App's `create` takes it. */
export function newKind(): { kind: "agent" | "shell" | "engine" | "command"; engine?: string; command?: string } {
  const d = newDefault();
  if (d.startsWith("engine:")) return { kind: "engine", engine: d.slice("engine:".length) };
  if (d.startsWith("command:")) return { kind: "command", command: d.slice("command:".length) };
  return { kind: d as "agent" | "shell" };
}
