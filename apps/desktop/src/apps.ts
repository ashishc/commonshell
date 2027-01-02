// Commonshell's screens other than a session, listed once for every surface:
// the desktop's Tools menu (and the toolbar buttons pinned from it) and the
// phone's Apps tab both read this list. Each surface maps every id to how it
// opens there (a `Record<AppId, …>`), so an app added here doesn't build until
// it opens on the desktop and the phone: every app is shared with the phone.

import { Brain, ClipboardCheck, Clock, Coins, FileCode2, ListChecks, Settings, Users, type LucideIcon } from "lucide-react";

export type AppId = "assistant" | "projects" | "schedule" | "memory" | "team" | "files" | "usage" | "settings";

export interface AppInfo {
  id: AppId;
  label: string;
  /** What it is for, in a few words. */
  hint: string;
  icon: LucideIcon;
  /** Desktop: on the toolbar until the person unpins it (every app is in the Tools menu). */
  pinned?: boolean;
  /** Phone: a bottom tab of its own instead of a tile in Apps. */
  tab?: boolean;
}

export const APPS: readonly AppInfo[] = [
  { id: "assistant", label: "Assistant", hint: "Keeps your projects moving", icon: ClipboardCheck, pinned: true, tab: true },
  { id: "projects", label: "Projects", hint: "Track each project's tasks", icon: ListChecks, tab: true },
  { id: "schedule", label: "Schedule", hint: "Run a session later or repeatedly", icon: Clock },
  { id: "memory", label: "Memory", hint: "What your agents learned", icon: Brain },
  { id: "team", label: "Team", hint: "Share learnings with your team", icon: Users },
  { id: "files", label: "Files", hint: "Files in this session's folder", icon: FileCode2, pinned: true },
  { id: "usage", label: "Usage", hint: "Tokens used and saved", icon: Coins },
  { id: "settings", label: "Settings", hint: "How Commonshell and Claude run", icon: Settings, pinned: true },
];

export const app = (id: AppId): AppInfo => APPS.find((a) => a.id === id) as AppInfo;

const PINS_KEY = "cs.toolbar.pins";

/** The apps pinned to the desktop toolbar, in `APPS` order (the defaults until the person changes them). */
export function loadPins(): AppId[] {
  try {
    const saved = JSON.parse(localStorage.getItem(PINS_KEY) ?? "null");
    if (Array.isArray(saved)) return APPS.filter((a) => saved.includes(a.id)).map((a) => a.id);
  } catch {
    // A broken value: fall back to the defaults.
  }
  return APPS.filter((a) => a.pinned).map((a) => a.id);
}

export function savePins(pins: readonly AppId[]): void {
  try {
    localStorage.setItem(PINS_KEY, JSON.stringify(pins));
  } catch {
    // Storage full or off: pins last until the window closes.
  }
}

const BROWSER_PIN_KEY = "cs.toolbar.browser";

/** The microbrowser (a Mac-only tool, not an app) can be pinned to the toolbar too. Off by default. */
export function loadBrowserPin(): boolean {
  try {
    return localStorage.getItem(BROWSER_PIN_KEY) === "1";
  } catch {
    return false;
  }
}

export function saveBrowserPin(pinned: boolean): void {
  try {
    localStorage.setItem(BROWSER_PIN_KEY, pinned ? "1" : "0");
  } catch {
    // Storage full or off: the pin lasts until the window closes.
  }
}
