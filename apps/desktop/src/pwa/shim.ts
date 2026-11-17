// The web app runs the phone UI unchanged: it talks to "Tauri", and this
// stands in for it. `session` commands go to the link (link.ts), events come
// back through Tauri's event listeners, and the few plugins the phone uses
// (notifications, the QR scanner, opening links) map to the browser's own.

import { Link, showNotification } from "./link";
import { subscribePush } from "./push";
import { scanQr } from "./scan";

/** The project calls the Mac answers for this phone (see `PHONE_PROJECTS` in the desktop). */
const PROJECT_CALLS = new Set(["goals", "add_goal", "add_task", "set_status", "update_task", "task_history", "complete_task", "plan_goal", "set_goal_status"]);

type Callback = (message: unknown) => void;

const callbacks = new Map<number, Callback>();
const listeners: { id: number; event: string; handler: number }[] = [];
let next = 1;

function emit(event: string, payload: unknown): void {
  for (const l of listeners) if (l.event === event) callbacks.get(l.handler)?.({ event, id: l.id, payload });
}

const link = new Link(emit);

/** Tauri rejects with the error's text. */
function text(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

async function invoke(cmd: string, args: Record<string, unknown> = {}): Promise<unknown> {
  switch (cmd) {
    case "plugin:event|listen": {
      const id = next++;
      listeners.push({ id, event: String(args.event), handler: Number(args.handler) });
      return id;
    }
    case "plugin:event|unlisten": {
      const i = listeners.findIndex((l) => l.id === args.eventId);
      if (i >= 0) listeners.splice(i, 1);
      return null;
    }
    case "session":
      try {
        return await link.run(String(args.name), (args.args ?? {}) as Record<string, unknown>);
      } catch (e) {
        throw text(e);
      }
    // Learning memory, answered by the Mac (the same screens as the desktop's).
    case "knowledge":
    case "usage":
    case "memory_settings":
    case "memory_set":
      try {
        return await link.run(cmd, args);
      } catch (e) {
        throw text(e);
      }
    // Teams, answered by the Mac: `team` (the library and sync) and `api` (the
    // teams' own calls, sent as `teams`). Calls that need a folder on the Mac are refused there.
    // Scheduled sessions, answered by the Mac (the same commands as the desktop dialog).
    case "schedule_list":
    case "schedule_add":
    case "schedule_cancel":
    case "schedule_settings":
    case "schedule_settings_save":
      try {
        return await link.run("schedule", { name: cmd, args });
      } catch (e) {
        throw text(e);
      }
    case "team":
      try {
        return await link.run("team", args);
      } catch (e) {
        throw text(e);
      }
    case "api":
      // Projects (goals and their tasks) are answered by the Mac's `projects`.
      if (PROJECT_CALLS.has(String(args.name))) {
        try {
          return await link.run("projects", args);
        } catch (e) {
          throw text(e);
        }
      }
      if (!String(args.name).startsWith("teams_")) throw `not available in the web app: ${String(args.name)}`;
      try {
        return await link.run("teams", args);
      } catch (e) {
        throw text(e);
      }
    case "plugin:notification|is_permission_granted":
      return "Notification" in window && Notification.permission === "granted";
    case "plugin:notification|notify":
      await showNotification(String(args.title ?? "Commonshell"), String(args.body ?? ""));
      return null;
    case "plugin:barcode-scanner|check_permissions":
    case "plugin:barcode-scanner|request_permissions":
      // The browser asks when the camera opens.
      return { camera: "granted" };
    case "plugin:barcode-scanner|scan":
      try {
        return { content: await scanQr(), format: "QR_CODE", bounds: null };
      } catch (e) {
        throw text(e);
      }
    case "plugin:barcode-scanner|cancel":
      return null;
    case "plugin:opener|open_url":
      window.open(String(args.url), "_blank", "noopener,noreferrer");
      return null;
    default:
      throw `not available in the web app: ${cmd}`;
  }
}

export function installShim(): void {
  const w = window as unknown as Record<string, unknown>;
  w.__TAURI_INTERNALS__ = {
    transformCallback(cb: Callback, once = false) {
      const id = next++;
      callbacks.set(id, once ? (m) => (callbacks.delete(id), cb(m)) : cb);
      return id;
    },
    unregisterCallback(id: number) {
      callbacks.delete(id);
    },
    invoke,
    metadata: { currentWindow: { label: "main" }, currentWebview: { windowLabel: "main", label: "main" } },
  };
  w.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener() {} };
  // Notifications allowed: also when the app is closed (web push from the Mac).
  const ask = Notification?.requestPermission?.bind(Notification);
  if (ask) {
    Notification.requestPermission = (async () => {
      const result = await ask();
      if (result === "granted") void subscribePush(link).catch(() => {});
      return result;
    }) as typeof Notification.requestPermission;
  }
}

export { link };
