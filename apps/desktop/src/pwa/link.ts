// The phone web app's link to its Macs: what src-tauri/src/phone.rs does for
// the Android app, on the browser build of the link (crates/cs-web). The phone
// UI calls the same `session` commands either way: phone_status, pair,
// select_mac, link, connect, visible, resume, and any session command, which
// goes to the picked Mac (reconnecting once if the link had dropped).
//
// A browser can't send Wake-on-LAN or probe the Mac's ports, so "asleep" and
// "Commonshell closed" both show as offline here, and it keeps retrying.

import init, { CsDevice, type CsSession } from "./pkg/cs_web.js";
import { subscribePush } from "./push";
import { DIAG_BUILD, DIAG_PAGE, allDiag, diag, errText, markDiagSent, onDiag, unsentDiag } from "../diag";

type Json = Record<string, unknown>;
type Emit = (event: string, payload: unknown) => void;

/** A paired Mac: how to reach it, its name, when it was paired. */
interface Mac {
  id: string;
  name: string;
  addr: unknown;
  added: number;
}

const KEY = "cs.pwa.key";
const MACS = "cs.pwa.macs";
const PICKED = "cs.pwa.mac";

/** One connection attempt (relays add a little to the first one). */
const QUICK = 15_000;
/** How often the background retry looks for the Mac. */
const RETRY_EVERY = 4_000;
/** How long a connection that survived the background gets to answer. */
const HEALTH = 5_000;
/** Calls that can take 15–30s on older Macs with serial RPC handling. */
const SLOW_CALLS = new Set(["knowledge", "usage"]);
/** The Memory / Token use screens' calls: every one is logged (src/diag.ts). */
const MEMORY_CALLS = new Set(["knowledge", "knowledge_graph", "knowledge_node", "usage", "memory_settings", "memory_set"]);
/** Other calls are logged only when they fail or take this long. */
const LOG_SLOW_MS = 3_000;
/** Wait after the last diagnostic line before sending a batch to the Mac. */
const DIAG_FLUSH_AFTER = 2_000;
/** Older Macs without `client_log`: the diagnostics go in this project's task instead. */
const DIAG_GOAL = "PWA diagnostics";
const DIAG_TASK = "Memory/token load logs from the phone";
const DIAG_IDS = "cs.diag.task";

function load<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem(key);
    return raw === null ? fallback : (JSON.parse(raw) as T);
  } catch {
    return fallback;
  }
}

function save(key: string, value: unknown): void {
  try {
    if (value === null) localStorage.removeItem(key);
    else localStorage.setItem(key, JSON.stringify(value));
  } catch {
    /* storage unavailable */
  }
}

/** What the Mac lists this device as. */
function deviceName(): string {
  const ua = navigator.userAgent;
  const what = /iPhone/.test(ua) ? "iPhone" : /iPad/.test(ua) ? "iPad" : /Android/.test(ua) ? "Android phone" : "Browser";
  return `${what} (web app)`;
}

export class Link {
  private device: Promise<CsDevice> | null = null;
  private client: CsSession | null = null;
  /** Bumped by each connection attempt: events from an older one are dropped. */
  private generation = 0;
  private retrying = false;
  /** One attempt at a time; others wait for it. */
  private attempting: Promise<CsSession> | null = null;
  /** One resume health check at a time; avoids concurrent wake_info races. */
  private resuming: Promise<void> | null = null;
  /** Count of slow RPCs (knowledge/usage) currently awaiting reply on `client`. */
  private slowInFlight = 0;
  private visible = true;
  /** Web push reaches this browser: the service worker shows notifications, not the page. */
  private pushOn = false;
  private link: Json = { state: "connecting", mac: null, error: null };
  /** Diagnostics: a send to the Mac is pending or running; how the Mac takes them. */
  private diagTimer: ReturnType<typeof setTimeout> | null = null;
  private diagSending = false;
  private diagVia: "client_log" | "projects" | null = null;

  constructor(private emit: Emit) {
    onDiag(() => this.scheduleDiag());
    diag("page load", { build: DIAG_BUILD, page: DIAG_PAGE, ua: navigator.userAgent, online: navigator.onLine });
  }

  /** Send the diagnostics batch soon (only over a live link: never connects for it). */
  private scheduleDiag(): void {
    if (this.diagTimer || this.diagSending) return;
    this.diagTimer = setTimeout(() => {
      this.diagTimer = null;
      void this.flushDiag();
    }, DIAG_FLUSH_AFTER);
  }

  /** The diagnostics not yet on the Mac, to the Mac: `client_log` (a file there),
   * or on Macs without it a task in the "PWA diagnostics" project, written only
   * when something failed or was slow so older Macs aren't sent every open. */
  private async flushDiag(): Promise<void> {
    const live = this.live();
    const lines = unsentDiag();
    if (!live || lines.length === 0 || this.diagSending) return;
    this.diagSending = true;
    try {
      if (this.diagVia !== "projects") {
        try {
          await live.call("client_log", JSON.stringify({ lines, build: DIAG_BUILD, page: DIAG_PAGE, device: deviceName() }), 30_000);
          this.diagVia = "client_log";
          markDiagSent(lines.length);
          return;
        } catch (e) {
          if (!/not available/i.test(errText(e))) return;
          this.diagVia = "projects";
        }
      }
      if (!lines.some((l) => l.ok === false || l.err || (l.ms ?? 0) >= LOG_SLOW_MS)) return;
      await this.diagToTask(live);
      markDiagSent(lines.length);
    } catch (e) {
      console.warn("[cs-diag] couldn't send diagnostics to the Mac:", errText(e));
    } finally {
      this.diagSending = false;
      if (unsentDiag().length > 0 && this.diagVia === "client_log") this.scheduleDiag();
    }
  }

  /** Older Macs: the last diagnostics as the context of one task, found or made once per Mac. */
  private async diagToTask(live: CsSession): Promise<void> {
    const mac = this.mac();
    const projects = async (name: string, args: Json): Promise<Json> =>
      JSON.parse(await live.call("projects", JSON.stringify({ name, args }), 60_000)) as Json;
    const saved = load<Record<string, string>>(DIAG_IDS, {});
    let taskId = mac ? saved[mac.id] : undefined;
    if (!taskId) {
      const { goals } = (await projects("goals", {})) as { goals?: { goal: Json; tasks: Json[] }[] };
      let entry = goals?.find((g) => g.goal.title === DIAG_GOAL);
      let goalId = entry?.goal.id as string | undefined;
      if (!goalId) {
        const made = await projects("add_goal", { text: `${DIAG_GOAL}\nDiagnostics the phone web app sent for the Memory / Token use screens (temporary; safe to delete).` });
        goalId = (made.goal as Json).id as string;
      }
      taskId = entry?.tasks.find((t) => t.title === DIAG_TASK)?.id as string | undefined;
      if (!taskId) {
        const made = await projects("add_task", { goal_id: goalId, title: DIAG_TASK });
        taskId = (made.task as Json).id as string;
      }
      if (mac) save(DIAG_IDS, { ...saved, [mac.id]: taskId });
    }
    // The task's context is replaced each time: the newest lines that fit.
    const text: string[] = [`build ${DIAG_BUILD} · page ${DIAG_PAGE} · ${deviceName()} · sent ${new Date().toISOString()}`];
    let size = text[0].length;
    const out: string[] = [];
    for (const l of allDiag().reverse()) {
      const row = JSON.stringify(l);
      if (size + row.length > 60_000) break;
      size += row.length + 1;
      out.unshift(row);
    }
    try {
      await projects("update_task", { task_id: taskId, context: [...text, ...out].join("\n") });
    } catch (e) {
      // The task was deleted on the Mac: make a new one next time.
      if (mac) save(DIAG_IDS, { ...load<Record<string, string>>(DIAG_IDS, {}), [mac.id]: "" });
      throw e;
    }
  }

  private start(): Promise<CsDevice> {
    this.device ??= (async () => {
      await init();
      const saved = load<string | null>(KEY, null);
      const device = await CsDevice.start(saved ?? undefined);
      if (!saved) save(KEY, device.secret());
      // Keep the key (and the paired Macs) from being cleared to free space.
      void navigator.storage?.persist?.();
      return device;
    })();
    this.device.catch(() => (this.device = null));
    return this.device;
  }

  private macs(): Mac[] {
    return load<Mac[]>(MACS, []).sort((a, b) => b.added - a.added);
  }

  /** The Mac to talk to: the one picked, else the most recently paired. */
  private mac(): Mac | null {
    const all = this.macs();
    const picked = load<string | null>(PICKED, null);
    return all.find((m) => m.id === picked) ?? all[0] ?? null;
  }

  private live(): CsSession | null {
    return this.client && !this.client.is_closed() ? this.client : null;
  }

  private status(state: string, mac: string | null, error: string | null = null): void {
    // A retry that started before the link came back can finish after it.
    if (this.live() && ["connecting", "waking", "offline", "app_closed"].includes(state)) state = "connected";
    if (this.link.state !== state || this.link.error !== error) diag(`link state ${state}`, { mac, ...(error ? { err: error } : {}) });
    this.link = { state, mac, error };
    this.emit("phone", this.link);
  }

  private drop(why = "drop"): void {
    if (this.client) diag("link drop", { why, slowInFlight: this.slowInFlight });
    this.client?.close();
    this.client = null;
  }

  /** Connected, or why not; then keeps retrying in the background. */
  private async connected(): Promise<CsSession> {
    const live = this.live();
    if (live) return live;
    const mac = this.mac();
    if (!mac) throw new Error("this phone isn't paired with a Mac yet");
    this.status("connecting", mac.name);
    const start = performance.now();
    try {
      return await this.attempt(mac);
    } catch (e) {
      // The screens only see "can't reach": keep the real reason here.
      diag("link connect", { ms: Math.round(performance.now() - start), ok: false, err: errText(e), mac: mac.name, online: navigator.onLine, visibility: document.visibilityState });
      if (String(e).includes("pair again")) throw e;
      this.status("offline", mac.name);
      this.retry();
      throw new Error(`can't reach ${mac.name}`);
    }
  }

  private attempt(mac: Mac): Promise<CsSession> {
    this.attempting ??= this.tryOnce(mac).finally(() => (this.attempting = null));
    return this.attempting;
  }

  private async tryOnce(mac: Mac): Promise<CsSession> {
    const live = this.live();
    if (live) return live;
    let t = performance.now();
    const device = await this.start().catch((e) => {
      diag("link device start", { ms: Math.round(performance.now() - t), ok: false, err: errText(e) });
      throw e;
    });
    const generation = ++this.generation;
    t = performance.now();
    let client: CsSession;
    try {
      client = await device.connect(JSON.stringify(mac.addr), QUICK);
    } catch (e) {
      diag("link dial", { ms: Math.round(performance.now() - t), ok: false, err: errText(e), relayUp: safe(() => device.relay_up()) });
      throw e;
    }
    diag("link dial", { ms: Math.round(performance.now() - t), ok: true, relayUp: safe(() => device.relay_up()) });
    // The first call proves the Mac still trusts this phone.
    t = performance.now();
    try {
      await client.call("wake_info", "{}", QUICK);
      diag("connect wake_info", { ms: Math.round(performance.now() - t), ok: true });
    } catch (e) {
      diag("connect wake_info", { ms: Math.round(performance.now() - t), ok: false, err: errText(e), refused: client.was_refused(), closed: client.is_closed() });
      if (client.was_refused()) throw this.forget(mac);
      client.close();
      throw e;
    }
    if (this.mac()?.id !== mac.id) {
      client.close();
      throw new Error("another Mac was picked");
    }
    this.drop("replaced by new connection");
    this.client = client;
    this.status("connected", mac.name);
    void this.pump(client, mac, generation);
    this.scheduleDiag();
    // Notifications while the app is closed come from the Mac connected to.
    void subscribePush(this).then(
      (on) => (this.pushOn = on),
      () => (this.pushOn = false),
    );
    return client;
  }

  /** The Mac removed this phone: stop trying it, back to pairing. */
  private forget(mac: Mac): Error {
    save(MACS, this.macs().filter((m) => m.id !== mac.id));
    if (load<string | null>(PICKED, null) === mac.id) save(PICKED, null);
    this.status("unpaired", mac.name);
    return new Error(`this phone was removed from ${mac.name}; pair again`);
  }

  /** The Mac's pushed events, as the Android app passes them on. */
  private async pump(client: CsSession, mac: Mac, generation: number): Promise<void> {
    for (;;) {
      const raw = await client.next_event().catch(() => undefined);
      if (raw === undefined) return;
      if (generation !== this.generation || this.mac()?.id !== mac.id) continue;
      const event = JSON.parse(raw as string) as Json;
      switch (event.type) {
        case "disconnected":
          diag("link disconnected", { err: String(event.reason ?? ""), current: this.client === client, slowInFlight: this.slowInFlight });
          if (this.client === client) this.client = null;
          this.status("connecting", mac.name);
          this.retry();
          return;
        case "microbrowser":
          this.emit("microbrowser", event.event);
          break;
        case "notify":
          // While the app is open; when it's closed, web push brings it.
          if (!this.visible && !this.pushOn && event.at_mac !== true) void showNotification(String(event.title ?? "Commonshell"), String(event.body ?? ""));
          this.emit("session", event);
          break;
        case "resync":
          this.emit("phone-resync", null);
          break;
        default:
          this.emit("session", event);
      }
    }
  }

  /** Keep looking for the Mac until connected (one loop at a time). */
  private retry(): void {
    if (this.retrying) return;
    this.retrying = true;
    void (async () => {
      try {
        for (;;) {
          await new Promise((r) => setTimeout(r, RETRY_EVERY));
          if (this.live()) {
            this.status("connected", this.mac()?.name ?? null);
            return;
          }
          const mac = this.mac();
          if (!mac) return;
          // A hidden page gets few timers anyway; coming back resumes at once.
          if (document.visibilityState === "hidden") continue;
          try {
            await this.attempt(mac);
            return;
          } catch (e) {
            diag("link retry", { ok: false, err: errText(e), mac: mac.name, online: navigator.onLine });
            if (String(e).includes("pair again")) return;
            this.status("offline", mac.name);
          }
        }
      } finally {
        this.retrying = false;
      }
    })();
  }

  /** Back from the background: a connection that went quiet can still look open. */
  private resume(): Promise<void> {
    this.resuming ??= this.doResume().finally(() => (this.resuming = null));
    return this.resuming;
  }

  private async doResume(): Promise<void> {
    const live = this.live();
    diag("resume", { live: live !== null, slowInFlight: this.slowInFlight, hadClient: this.client !== null });
    if (live) {
      // Older Macs handle RPCs serially on one stream: if a slow call like
      // `knowledge` or `usage` is already in flight, a 5s `wake_info` probe
      // would queue behind it, time out, and tear down a healthy connection.
      if (this.slowInFlight > 0) {
        diag("resume wake_info skipped", { slowInFlight: this.slowInFlight });
        return;
      }
      const t = performance.now();
      try {
        await live.call("wake_info", "{}", HEALTH);
        diag("resume wake_info", { ms: Math.round(performance.now() - t), ok: true });
        return;
      } catch (e) {
        diag("resume wake_info", { ms: Math.round(performance.now() - t), ok: false, err: errText(e), slowInFlight: this.slowInFlight, closed: live.is_closed() });
        // Re-check: if a slow call started while we probed, don't drop it unless closed.
        if (this.slowInFlight > 0 && !live.is_closed()) return;
        if (this.client === live) this.drop("resume health check failed");
      }
    }
    await this.connected();
  }

  async run(name: string, args: Json): Promise<unknown> {
    switch (name) {
      case "phone_status": {
        const mac = this.mac();
        return {
          paired: mac !== null,
          mac: mac && { id: mac.id, name: mac.name },
          macs: this.macs().map((m) => ({ id: m.id, name: m.name })),
          connected: this.live() !== null,
        };
      }
      case "pair": {
        const device = await this.start();
        let mac: Mac;
        try {
          const paired = JSON.parse(await device.pair(String(args.code ?? ""), deviceName())) as Omit<Mac, "added">;
          mac = { ...paired, added: Date.now() };
        } catch (e) {
          const text = String(e);
          if (text.includes("not a pairing code") || text.includes("damaged")) {
            throw new Error("That isn't a Commonshell pairing code. On your Mac, open Commonshell → Settings → Phone, click Pair a phone, and scan the code with your phone's Camera app.");
          }
          if (text.includes("already used") || text.includes("expired")) {
            throw new Error("That code was already used or has expired. On your Mac, click New code under the QR code (or Pair a phone) and scan the new one.");
          }
          if (text.includes("timed out") || text.includes("reach")) {
            throw new Error("Couldn't reach your Mac. Make sure Commonshell is open there and still showing the code, then try again.");
          }
          throw new Error(`Pairing didn't work: ${text}`);
        }
        save(MACS, [...this.macs().filter((m) => m.id !== mac.id), mac]);
        save(PICKED, mac.id);
        this.drop();
        await this.connected();
        return {};
      }
      case "select_mac": {
        const mac = this.macs().find((m) => m.id === args.id);
        if (!mac) throw new Error("that Mac isn't paired with this phone");
        save(PICKED, mac.id);
        this.drop();
        this.status("connecting", mac.name);
        return {};
      }
      case "link":
        return this.link;
      case "connect":
        await this.connected();
        return {};
      case "visible":
        if (this.visible !== (args.on !== false)) diag(`page ${args.on !== false ? "visible" : "hidden"}`, { live: this.live() !== null, slowInFlight: this.slowInFlight });
        this.visible = args.on !== false;
        // Going to the background: send what's pending while the link is still up.
        if (!this.visible) void this.flushDiag();
        return {};
      case "resume":
        await this.resume();
        return {};
      default: {
        const slow = SLOW_CALLS.has(name);
        const memory = MEMORY_CALLS.has(name);
        const what = memory ? `rpc ${name}` : `rpc ${name}${name === "projects" || name === "team" || name === "teams" || name === "schedule" || name === "assistant" ? ` ${String(args?.name ?? "")}` : ""}`;
        const argText = memory ? JSON.stringify(args ?? {}) : undefined;
        const invokeOn = async (session: CsSession, attempt: number): Promise<unknown> => {
          if (slow) this.slowInFlight++;
          const t = performance.now();
          try {
            const raw = await session.call(name, JSON.stringify(args ?? {}), 0);
            const ms = Math.round(performance.now() - t);
            if (memory || ms >= LOG_SLOW_MS) diag(what, { ms, ok: true, args: argText, attempt, bytes: raw.length, slowInFlight: this.slowInFlight });
            return JSON.parse(raw);
          } catch (e) {
            diag(what, { ms: Math.round(performance.now() - t), ok: false, err: errText(e), args: argText, attempt, closed: session.is_closed(), current: this.client === session, slowInFlight: this.slowInFlight });
            throw e;
          } finally {
            if (slow) this.slowInFlight = Math.max(0, this.slowInFlight - 1);
          }
        };
        let client: CsSession;
        const t = performance.now();
        try {
          client = await this.connected();
        } catch (e) {
          if (memory) diag(`${what} not sent`, { ms: Math.round(performance.now() - t), ok: false, err: errText(e), args: argText });
          throw e;
        }
        try {
          return await invokeOn(client, 1);
        } catch (e) {
          // The link dropped (the phone slept, the network changed): reconnect once.
          if (!client.is_closed()) throw e;
          if (this.client === client) this.client = null;
          if (memory) diag(`${what} reconnecting once`, { err: errText(e) });
          let again: CsSession;
          const t2 = performance.now();
          try {
            again = await this.connected();
          } catch (e2) {
            if (memory) diag(`${what} reconnect failed`, { ms: Math.round(performance.now() - t2), ok: false, err: errText(e2), first: errText(e) });
            throw e2;
          }
          return await invokeOn(again, 2);
        }
      }
    }
  }
}

/** A diagnostic read that must never throw. */
function safe<T>(read: () => T): T | string {
  try {
    return read();
  } catch (e) {
    return errText(e);
  }
}

/** A notification, through the service worker when there is one (needed on phones). */
export async function showNotification(title: string, body: string): Promise<void> {
  if (!("Notification" in window) || Notification.permission !== "granted") return;
  const reg = await navigator.serviceWorker?.getRegistration();
  if (reg) await reg.showNotification(title, { body, icon: "/icon-192.png", badge: "/icon-192.png" });
  else new Notification(title, { body });
}
