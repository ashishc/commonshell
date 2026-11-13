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

const PHONE_KEY = "pf.phone.theme";

/** The phone's own theme choice (each phone keeps its own, not the Mac's). */
export function phoneTheme(): ThemePref {
  try {
    const v = localStorage.getItem(PHONE_KEY);
    return v === "light" || v === "dark" ? v : "system";
  } catch {
    return "system";
  }
}

export function setPhoneTheme(next: ThemePref): void {
  try {
    localStorage.setItem(PHONE_KEY, next);
  } catch {
    // only a convenience: the theme still applies for this visit
  }
  applyTheme(next);
}

/** Text size as a percent of the default: only the text grows or shrinks, the layout stays put. */
export const TEXT_SCALE_MIN = 80;
export const TEXT_SCALE_MAX = 150;
export const TEXT_SCALE_STEP = 5;
const TEXT_SCALE_DEFAULT = 100;

const PHONE_TEXT_KEY = "pf.phone.textScale";
const DESKTOP_TEXT_KEY = "pf.desktop.textScale";
/** Sizes saved before the percent control, so a choice made then still applies. */
const NAMED_SIZES: Record<string, number> = { small: 90, medium: 100, large: 115, xlarge: 130 };

function clampScale(n: number): number {
  return Math.min(TEXT_SCALE_MAX, Math.max(TEXT_SCALE_MIN, Math.round(n / TEXT_SCALE_STEP) * TEXT_SCALE_STEP));
}

function readScale(key: string): number {
  try {
    const v = localStorage.getItem(key);
    if (v === null) return TEXT_SCALE_DEFAULT;
    const n = Number(v);
    return Number.isFinite(n) ? clampScale(n) : (NAMED_SIZES[v] ?? TEXT_SCALE_DEFAULT);
  } catch {
    return TEXT_SCALE_DEFAULT;
  }
}

function saveScale(key: string, scale: number): void {
  try {
    localStorage.setItem(key, String(scale));
  } catch {
    // only a convenience: the size still applies for this visit
  }
}

/**
 * Sets the text size for the whole app. Every text size in the UI is written as
 * a multiple of `--pf-text`, so this changes the text and nothing else.
 */
export function applyTextScale(scale: number): void {
  document.documentElement.style.setProperty("--pf-text", String(clampScale(scale) / 100));
}

/** The phone's own text size, as a percent (saved on this phone). */
export function phoneTextScale(): number {
  return readScale(PHONE_TEXT_KEY);
}

export function setPhoneTextScale(scale: number): void {
  saveScale(PHONE_TEXT_KEY, clampScale(scale));
  applyTextScale(scale);
}

/** The desktop app's text size, as a percent (saved on this Mac). */
export function desktopTextScale(): number {
  return readScale(DESKTOP_TEXT_KEY);
}

export function setDesktopTextScale(scale: number): void {
  saveScale(DESKTOP_TEXT_KEY, clampScale(scale));
  applyTextScale(scale);
}
