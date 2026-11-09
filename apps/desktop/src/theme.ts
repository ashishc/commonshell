// Light / dark appearance. The resolved theme is set as `data-theme` on <html>,
// which Tailwind's `dark:` variant keys on (see index.css). "system" follows
// macOS as it changes. In the desktop app the native window (title bar) follows too.

export type ThemePref = "system" | "light" | "dark";
export type Theme = "light" | "dark";

const media = window.matchMedia("(prefers-color-scheme: dark)");
const listeners = new Set<(t: Theme) => void>();
let pref: ThemePref = "system";

export function currentTheme(): Theme {
  return document.documentElement.dataset.theme === "dark" ? "dark" : "light";
}

/** Called with the new theme whenever it changes. */
export function onThemeChange(fn: (t: Theme) => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

function render() {
  const theme: Theme = pref === "system" ? (media.matches ? "dark" : "light") : pref;
  const root = document.documentElement;
  if (root.dataset.theme === theme) return;
  root.dataset.theme = theme;
  root.style.colorScheme = theme; // native scrollbars and form controls
  listeners.forEach((l) => l(theme));
}

media.addEventListener("change", () => {
  if (pref === "system") render();
});

const CACHE_KEY = "pf.theme";

export function applyTheme(next: ThemePref): void {
  pref = next;
  render();
  try {
    localStorage.setItem(CACHE_KEY, next); // read by index.html before first paint
  } catch {
    // the saved setting is the source of truth; this only avoids a flash
  }
  if ("__TAURI_INTERNALS__" in window) {
    void import("@tauri-apps/api/window")
      .then(({ getCurrentWindow }) => getCurrentWindow().setTheme(next === "system" ? null : next))
      .catch(() => {}); // cosmetic: the page itself is already themed
  }
}
