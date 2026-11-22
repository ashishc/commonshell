// Usage counts for the phone web app and the Android/iPhone app, sent to Analite
// (app.analite.dev). Always on: there is no switch to turn them off.
//
// Counts only. Each event has a fixed name, and its props are short values from a
// fixed list: never a prompt, a session or file name, or anything the person typed.
// Each carries this browser's random ID (usageId), so distinct phones can be counted.
// The desktop app shares some of these components, and it never calls setSurface,
// so track() does nothing there. The phone apps call it with their platform
// (App.tsx), so their counts carry `android` or `ios` instead of `pwa`.

const ENDPOINT = "https://app.analite.dev/collect/batch";
const SITE_ID = "pathfinder-pwa";
const FLUSH_AFTER_MS = 5_000;
const MAX_QUEUED = 50;
const LOCAL = /^(localhost|127\.\d+\.\d+\.\d+|\[::1\])$/;
/** Where this browser's random ID is kept: it lets Analite count distinct phones. */
const ID_KEY = "cs.usage.id";

type NoProps = Record<string, never>;

/** Every event the phone web app sends, with the only props each may carry. */
export interface PwaEvents {
  pwa_opened: { display: "browser" | "installed" };
  install_prompt_shown: { platform: "iphone" | "other" };
  install_accepted: NoProps;
  pair_attempted: NoProps;
  pair_succeeded: NoProps;
  pair_failed: NoProps;
  /** A bottom tab, or an app opened from Apps (the old tabs keep their names). */
  tab_viewed: { tab: "session" | "projects" | "browser" | "apps" | "schedule" | "memory" | "team" | "files" | "usage" | "settings" };
  message_sent: NoProps;
}

type EventName = keyof PwaEvents;

type Surface = "pwa" | "android" | "ios";

let surface: Surface | null = null;
let queue: { e: string; ep: string; pf: string; uid?: string }[] = [];

/**
 * This browser's ID: 32 random hex characters made on first use and kept in
 * localStorage. Not the Mac's ID, and made from nothing about the phone or the
 * person. Undefined when storage is off, so the count goes without one.
 */
export function usageId(): string | undefined {
  try {
    const kept = localStorage.getItem(ID_KEY);
    if (kept && /^[0-9a-f]{32}$/.test(kept)) return kept;
    const bytes = crypto.getRandomValues(new Uint8Array(16));
    const id = Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
    localStorage.setItem(ID_KEY, id);
    return id;
  } catch {
    return undefined;
  }
}
let timer: ReturnType<typeof setTimeout> | undefined;

/** Turn tracking on. Only the phone web app and the phone apps call this, once, before they render. */
export function setSurface(name: Surface): void {
  surface = name;
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "hidden") void flush();
  });
}

/** Queue one event. Sent in a batch a few seconds later, or when the page is hidden. */
export function track<E extends EventName>(name: E, props?: PwaEvents[E]): void {
  if (surface === null) return;
  // A copy served on this machine (tests, `npm run pwa:dev`) isn't a person using the app.
  // The phone apps always load from a local origin (tauri.localhost) with no port;
  // a dev build loads from the Vite server, which has one.
  if (surface === "pwa" ? LOCAL.test(location.hostname) : location.port !== "") return;
  if (queue.length >= MAX_QUEUED) return;
  queue.push({ e: name, ep: JSON.stringify(props ?? {}), pf: surface, uid: usageId() });
  timer ??= setTimeout(() => void flush(), FLUSH_AFTER_MS);
}

/** Send what is queued. A failed send is dropped: usage counts are not worth retrying. */
export async function flush(): Promise<void> {
  clearTimeout(timer);
  timer = undefined;
  if (queue.length === 0) return;
  const hits = queue;
  queue = [];
  try {
    await fetch(ENDPOINT, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ sid: SITE_ID, hits }),
      keepalive: true,
    });
  } catch {
    /* offline or blocked: drop the batch */
  }
}
