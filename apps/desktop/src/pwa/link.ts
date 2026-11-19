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
const QUICK = 12_000;
/** How often the background retry looks for the Mac. */
const RETRY_EVERY = 4_000;
/** How long a connection that survived the background gets to answer. */
const HEALTH = 5_000;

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
  private visible = true;
  /** Web push reaches this browser: the service worker shows notifications, not the page. */
  private pushOn = false;
  private link: Json = { state: "connecting", mac: null, error: null };

  constructor(private emit: Emit) {}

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
    this.link = { state, mac, error };
    this.emit("phone", this.link);
  }

  private drop(): void {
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
    try {
      return await this.attempt(mac);
    } catch (e) {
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
    const device = await this.start();
    const generation = ++this.generation;
    const client = await device.connect(JSON.stringify(mac.addr), QUICK);
    // The first call proves the Mac still trusts this phone.
    try {
      await client.call("wake_info", "{}", QUICK);
    } catch (e) {
      if (client.was_refused()) throw this.forget(mac);
      client.close();
      throw e;
    }
    if (this.mac()?.id !== mac.id) {
      client.close();
      throw new Error("another Mac was picked");
    }
    this.drop();
    this.client = client;
    this.status("connected", mac.name);
    void this.pump(client, mac, generation);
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
  private async resume(): Promise<void> {
    const live = this.live();
    if (live) {
      try {
        await live.call("wake_info", "{}", HEALTH);
        return;
      } catch {
        if (this.client === live) this.drop();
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
        this.visible = args.on !== false;
        return {};
      case "resume":
        await this.resume();
        return {};
      default: {
        const client = await this.connected();
        const call = () => client.call(name, JSON.stringify(args ?? {}), 0);
        try {
          return JSON.parse(await call());
        } catch (e) {
          // The link dropped (the phone slept, the network changed): reconnect once.
          if (!client.is_closed()) throw e;
          const again = await this.connected();
          return JSON.parse(await again.call(name, JSON.stringify(args ?? {}), 0));
        }
      }
    }
  }
}

/** A notification, through the service worker when there is one (needed on phones). */
export async function showNotification(title: string, body: string): Promise<void> {
  if (!("Notification" in window) || Notification.permission !== "granted") return;
  const reg = await navigator.serviceWorker?.getRegistration();
  if (reg) await reg.showNotification(title, { body, icon: "/icon-192.png", badge: "/icon-192.png" });
  else new Notification(title, { body });
}
