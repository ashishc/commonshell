// Small display helpers shared by session views.

const HOME_PREFIX = /^\/Users\/[^/]+/;

/** `/Users/me/code/app` → `~/code/app`. */
export function prettyPath(path: string): string {
  return path.replace(HOME_PREFIX, "~") || path;
}

/** A path inside the session's folder as `src/cart.ts`; others as prettyPath. */
export function displayPath(path: string, cwd?: string): string {
  if (cwd) {
    const base = cwd.endsWith("/") ? cwd : `${cwd}/`;
    if (path.startsWith(base)) return path.slice(base.length);
  }
  return prettyPath(path);
}

/** 950 → "950", 19142 → "19.1k", 2_400_000 → "2.4M". */
export function compactNumber(n: number): string {
  if (n < 1000) return String(n);
  if (n < 1_000_000) return `${(n / 1000).toFixed(n < 10_000 ? 1 : 0)}k`;
  return `${(n / 1_000_000).toFixed(1)}M`;
}

/** Unix seconds → "just now", "5 min ago", "yesterday", "12 Oct". */
export function timeAgo(unixSeconds: number | null | undefined, now = Date.now()): string {
  if (!unixSeconds) return "";
  const s = Math.max(0, Math.round(now / 1000 - unixSeconds));
  if (s < 60) return "just now";
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  if (s < 86_400) return `${Math.floor(s / 3600)} h ago`;
  if (s < 2 * 86_400) return "yesterday";
  if (s < 7 * 86_400) return `${Math.floor(s / 86_400)} days ago`;
  return new Date(unixSeconds * 1000).toLocaleDateString(undefined, { day: "numeric", month: "short" });
}

/** True inside the macOS desktop app, where the title bar holds the window buttons. */
export const macWindow =
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window && /Mac/.test(navigator.platform);

const appleKeys = typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform);
const keyNames: Record<string, string> = { "⌃": "Ctrl+", "⌥": "Alt+", "⇧": "Shift+", "⌘": "Ctrl+" };

/** A shortcut as this computer writes it: `keys("⌘S")` is "⌘S" on a Mac, "Ctrl+S" on Windows. */
export function keys(shortcut: string): string {
  if (appleKeys) return shortcut;
  return shortcut.replace(/[⌃⌥⇧⌘]+/g, (mods) => [...new Set([...mods].map((m) => keyNames[m]))].join(""));
}

/** The app's own shortcuts on Windows and Linux, where Ctrl+letter belongs to the
 * terminal and to Claude Code (Ctrl+O, Ctrl+T, Ctrl+B): as in Windows Terminal,
 * they add Shift. */
const otherAppKeys: Record<string, string> = { "⌘,": "Ctrl+,", "⌘⇧]": "Ctrl+Tab", "⌘⇧[": "Ctrl+Shift+Tab", "⌘1–9": "Ctrl+1–9" };

/** One of the app's shortcuts (the Mac menu's) as this computer writes it:
 * `appKeys("⌘T")` is "⌘T" on a Mac, "Ctrl+Shift+T" on Windows. See `shortcuts.ts`. */
export function appKeys(shortcut: string): string {
  if (appleKeys) return shortcut;
  if (otherAppKeys[shortcut]) return otherAppKeys[shortcut];
  if (/^⌘[1-9]$/.test(shortcut)) return `Ctrl+${shortcut.slice(1)}`; // tab N, as in browsers
  return shortcut.replace(/[⌃⌥⇧⌘]+/g, (mods) => {
    const has = (m: string) => mods.includes(m) || (m === "⇧" && mods.includes("⌘"));
    return ["⌘", "⌃", "⌥", "⇧"].filter(has).map((m) => keyNames[m]).filter((v, i, all) => all.indexOf(v) === i).join("");
  });
}

/** Whether this is a Mac (or iPhone): shortcuts use ⌘ and the native menu. */
export const isApple = appleKeys;

const windows = typeof navigator !== "undefined" && /Win/.test(navigator.platform);
/** What the desktop app calls the computer it runs on ("this Mac", "this PC"). */
export const computer = isApple ? "Mac" : "PC";
/** Where deleted files go on this computer. */
export const trash = windows ? "Recycle Bin" : "Trash";
