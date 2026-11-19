// Keep the phone app on the latest deploy. Android resumes the page that was
// open, so without this a phone keeps running an old build until someone
// pulls to refresh. When the app starts or comes back to the screen, it reads
// version.json (never cached) and reloads once if a newer build is out. Drafts
// and the last chat are kept on the phone, so a reload loses nothing.

declare const __PWA_BUILD__: string | undefined;

const RUNNING = typeof __PWA_BUILD__ === "string" ? __PWA_BUILD__ : null;
/** The build this tab already reloaded for, so a stale CDN copy can't cause a reload loop. */
const TRIED = "pf.pwa.reloaded-for";

export async function checkForUpdate(): Promise<boolean> {
  if (!RUNNING) return false; // development server
  try {
    const res = await fetch(`/version.json?t=${Date.now()}`, { cache: "no-store" });
    if (!res.ok) return false;
    const { build } = (await res.json()) as { build?: string };
    if (!build || build === RUNNING || sessionStorage.getItem(TRIED) === build) return false;
    sessionStorage.setItem(TRIED, build);
    location.reload();
    return true;
  } catch {
    return false; // offline: keep running what we have
  }
}

/** A screen's code (a lazy chunk) is gone: a new build replaced it while this
 * one was open. Reload into the new build instead of showing the error, once
 * per page load so a missing file can't loop. */
const CHUNK = "pf.pwa.chunk-reload";
function reloadForMissingChunk(event: Event): void {
  if (!RUNNING) return;
  if (sessionStorage.getItem(CHUNK) === RUNNING) return; // already tried: let the error show
  event.preventDefault();
  sessionStorage.setItem(CHUNK, RUNNING);
  location.reload();
}

/** Check now, and whenever the app comes back to the screen. */
export function watchForUpdates(): void {
  window.addEventListener("vite:preloadError", reloadForMissingChunk);
  void checkForUpdate();
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "visible") void checkForUpdate();
  });
}
