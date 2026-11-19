// App updates (desktop only). The Tauri updater downloads a release, checks it against
// the public key in tauri.conf.json, installs it, and relaunches. An unsigned or altered
// download is refused, so only builds signed with the release key reach people.

import { useSyncExternalStore } from "react";
import { sessions, sessionsAvailable } from "./sessions";

export type UpdateState =
  | { status: "idle" }
  | { status: "checking" }
  | { status: "upToDate" }
  | { status: "available"; version: string; notes?: string }
  | { status: "installing"; version: string; downloaded: number; total: number | null }
  | { status: "error"; message: string };

type Pending = { version: string; notes?: string; install: () => Promise<void> };

let state: UpdateState = { status: "idle" };
const listeners = new Set<() => void>();
let pending: Pending | null = null;
let checking = false;

function set(next: UpdateState): void {
  state = next;
  listeners.forEach((l) => l());
}

export function useUpdate(): UpdateState {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => state,
  );
}

/** Asks the update server whether a newer release exists. A background check stays quiet on failure. */
export async function checkForUpdate(manual: boolean): Promise<void> {
  if (!sessionsAvailable || checking || state.status === "installing") return;
  checking = true;
  // A background re-check leaves the title bar's Update button in place while it runs.
  if (manual) set({ status: "checking" });
  try {
    const { check } = await import("@tauri-apps/plugin-updater");
    const update = await check();
    if (!update) {
      pending = null;
      set(manual ? { status: "upToDate" } : { status: "idle" });
      return;
    }
    pending = {
      version: update.version,
      notes: update.body,
      install: async () => {
        let total: number | null = null;
        let downloaded = 0;
        set({ status: "installing", version: update.version, downloaded, total });
        await update.downloadAndInstall((event) => {
          if (event.event === "Started") total = event.data.contentLength ?? null;
          if (event.event === "Progress") downloaded += event.data.chunkLength;
          set({ status: "installing", version: update.version, downloaded, total });
        });
        const { relaunch } = await import("@tauri-apps/plugin-process");
        await relaunch();
      },
    };
    set({ status: "available", version: update.version, notes: update.body });
  } catch (e) {
    // The update server is not reachable, or this build has no release key yet.
    // A background check keeps what it had (an update found earlier stays offered).
    if (manual) set({ status: "error", message: String(e) });
  } finally {
    checking = false;
  }
}

/** Downloads, installs and relaunches the release found by the last check. */
export async function installUpdate(): Promise<void> {
  if (!pending) return;
  const current = pending;
  try {
    await current.install();
  } catch (e) {
    set({ status: "error", message: `The update to ${current.version} did not install: ${String(e)}` });
  }
}

/** Sessions that are working or waiting for you: restarting the app stops them mid-turn. */
export async function busySessionCount(): Promise<number> {
  if (!sessionsAvailable) return 0;
  try {
    const { sessions: list } = await sessions.list();
    return list.filter((s) => s.status === "busy" || s.status === "waiting").length;
  } catch {
    return 0;
  }
}

const CHECK_AFTER_START_MS = 5_000;
const CHECK_EVERY_MS = 60 * 60 * 1000;

let started = false;

/** Checks once shortly after launch, then every hour. Safe to call more than once. */
export function startUpdateChecks(): void {
  if (!sessionsAvailable || started) return;
  started = true;
  // The test bridge may ask for a sooner first check (its `?checkAfter=`).
  const after = (window as { __csUpdateCheckAfterMs?: number }).__csUpdateCheckAfterMs ?? CHECK_AFTER_START_MS;
  setTimeout(() => void checkForUpdate(false), after);
  setInterval(() => void checkForUpdate(false), CHECK_EVERY_MS);
}
