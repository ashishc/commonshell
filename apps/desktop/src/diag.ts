// Diagnostics for the phone's Memory / Token use screens: every learning-memory
// call, link probe, cache read and fallback, with its time, how long it took and
// the exact error. Lines go to the browser console ("[cs-diag]") and to a small
// ring kept in localStorage, and the phone web app sends them to the paired Mac
// over the same P2P link (pwa/link.ts `flushDiag`), never to anyone else.
// (Gate probe: this comment-only change has no test beside it, on purpose.)
// Read them in the console with `csDiag()`; on the Mac they land in
// ~/.commonshell/logs/pwa-diag.jsonl (Macs with `client_log`) or in the
// "PWA diagnostics" project's task (older Macs).

declare const __PWA_BUILD__: string | undefined;

export interface DiagLine {
  /** ISO time the event ended. */
  t: string;
  /** What happened: `rpc knowledge`, `resume wake_info`, `cache knowledge.summary`… */
  ev: string;
  /** How long it took, in ms (when it took any time). */
  ms?: number;
  ok?: boolean;
  /** The exact error text. */
  err?: string;
  [k: string]: unknown;
}

const KEY = "cs.diag.log";
const MAX_LINES = 400;
/** Lines already sent to the Mac (index into the ring of the last send). */
const SENT = "cs.diag.sent";

export const DIAG_BUILD = typeof __PWA_BUILD__ === "string" ? __PWA_BUILD__ : "dev";
/** One id per page load, so lines from separate loads can be told apart on the Mac. */
export const DIAG_PAGE = Math.random().toString(36).slice(2, 8);

let ring: DiagLine[] | null = null;
let sentUpTo = 0;
const listeners = new Set<() => void>();

function lines(): DiagLine[] {
  if (ring) return ring;
  try {
    ring = JSON.parse(localStorage.getItem(KEY) ?? "[]") as DiagLine[];
    if (!Array.isArray(ring)) ring = [];
    sentUpTo = Math.min(Number(localStorage.getItem(SENT) ?? 0) || 0, ring.length);
  } catch {
    ring = [];
  }
  return ring;
}

let saveTimer: ReturnType<typeof setTimeout> | null = null;
function persist(): void {
  if (saveTimer) return;
  saveTimer = setTimeout(() => {
    saveTimer = null;
    try {
      localStorage.setItem(KEY, JSON.stringify(lines()));
      localStorage.setItem(SENT, String(sentUpTo));
    } catch {
      /* storage full: the console still has them */
    }
  }, 250);
}

/** Error text as the screens show it (Tauri rejects with a string). */
export function errText(e: unknown): string {
  if (e instanceof Error) return e.message;
  return typeof e === "string" ? e : JSON.stringify(e);
}

/** Record one event. */
export function diag(ev: string, fields: Omit<DiagLine, "t" | "ev"> = {}): void {
  const line: DiagLine = { t: new Date().toISOString(), ev, ...fields };
  const all = lines();
  all.push(line);
  if (all.length > MAX_LINES) {
    const cut = all.length - MAX_LINES;
    all.splice(0, cut);
    sentUpTo = Math.max(0, sentUpTo - cut);
  }
  persist();
  const { t, ms, err, ...rest } = line;
  const head = `[cs-diag] ${t} ${ev}${ms !== undefined ? ` ${ms}ms` : ""}${err ? ` ERROR: ${err}` : ""}`;
  const extra = Object.keys(rest).length > 1 ? rest : undefined;
  (err ? console.warn : console.info)(head, ...(extra ? [extra] : []));
  for (const fn of listeners) fn();
}

/** Time an async step: logs `ev` with its duration and, on failure, the error. */
export async function timed<T>(ev: string, run: () => Promise<T>, fields: Record<string, unknown> = {}, describe?: (v: T) => Record<string, unknown>): Promise<T> {
  const start = performance.now();
  try {
    const v = await run();
    diag(ev, { ms: Math.round(performance.now() - start), ok: true, ...fields, ...(describe ? describe(v) : {}) });
    return v;
  } catch (e) {
    diag(ev, { ms: Math.round(performance.now() - start), ok: false, err: errText(e), ...fields });
    throw e;
  }
}

/** Size of a reply in bytes, for the log (0 if it can't be measured). */
export function sizeOf(v: unknown): number {
  try {
    return JSON.stringify(v)?.length ?? 0;
  } catch {
    return 0;
  }
}

export function allDiag(): DiagLine[] {
  return [...lines()];
}

/** Lines not yet on the Mac. */
export function unsentDiag(): DiagLine[] {
  return lines().slice(sentUpTo);
}

export function markDiagSent(count: number): void {
  sentUpTo = Math.min(lines().length, sentUpTo + count);
  persist();
}

/** Called after each new line (the link batches them to the Mac). */
export function onDiag(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

// `csDiag()` in the console prints everything kept on this phone.
if (typeof window !== "undefined") {
  (window as unknown as Record<string, unknown>).csDiag = () => {
    const all = allDiag();
    console.table(all);
    return all;
  };
}
