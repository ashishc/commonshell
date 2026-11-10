import { AppWindow, Check, ChevronDown, FileCode2, Globe, MessageSquare, Laptop, MoreHorizontal, Pencil, Plus, QrCode, RotateCw, X, XCircle } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { onSessionEvent, sessions, type SessionInfo } from "../sessions";
import { applyTheme } from "../theme";
import { ChatView } from "./ChatView";
import { FilesPanel } from "./FilesPanel";
import { type BrowseState, Microbrowser, type LiveEvent, type RunSource, useLiveRun } from "./Microbrowser";
import { Logo } from "./Logo";
import { SessionRow, useHistory } from "./SessionsPanel";

// The phone app: chat with the sessions running on the paired Mac. Session
// calls go through the same `session` command; on the phone it forwards them
// to the Mac over the peer-to-peer link (src-tauri/src/phone.rs).

type Mac = { id: string; name: string };
type Status = { paired: boolean; mac: Mac | null; macs: Mac[]; connected: boolean };
type LinkState = "connecting" | "connected" | "waking" | "app_closed" | "offline" | "unpaired";
type Link = { state: LinkState; mac: string | null; error: string | null };

/** The microbrowser on a phone shows the Mac's test runs. */
const macRuns: RunSource = {
  replay: () => phoneCall<{ events: LiveEvent[] }>("microbrowser_replay").then((r) => r.events),
  browse: (args) => phoneCall<BrowseState>("browse", args),
};

/** What to say about the link to the Mac, in the header and the banner. */
function describe(link: Link, macName: string): { short: string; title: string; detail: string } {
  const mac = link.mac ?? macName;
  switch (link.state) {
    case "connected":
      return { short: `On ${mac}`, title: "", detail: "" };
    case "connecting":
      return { short: "Connecting…", title: `Connecting to ${mac}…`, detail: "" };
    case "waking":
      return { short: "Waking your Mac…", title: `Waking ${mac}…`, detail: "It looks asleep. Your phone is waking it." };
    case "app_closed":
      return {
        short: "Pathfinder is closed on your Mac",
        title: `Pathfinder isn't open on ${mac}`,
        detail: "Open Pathfinder on your Mac. Your phone connects by itself as soon as it's running.",
      };
    case "offline":
      return {
        short: "Can't reach your Mac",
        title: `Can't reach ${mac}`,
        detail: "It may be asleep on battery, turned off, or offline. Your phone keeps trying.",
      };
    case "unpaired":
      return { short: "Not paired", title: `This phone was removed from ${mac}`, detail: "Pair again to continue." };
  }
}

async function phoneCall<T>(name: string, args: Record<string, unknown> = {}): Promise<T> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>("session", { name, args });
}

const ACTIVE_KEY = "pf.phone.active";
const TAB_KEY = "pf.phone.tab";
const STATUS_KEY = "pf.phone.status";
const LIST_KEY = "pf.phone.list";

/** Android stops the app in the background and may end it; on the next start
 * the last screen is shown from these at once, then brought up to date. */
function readJson<T>(key: string): T | null {
  try {
    const raw = localStorage.getItem(key);
    return raw ? (JSON.parse(raw) as T) : null;
  } catch {
    return null;
  }
}

function writeJson(key: string, value: unknown): void {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    // only a convenience
  }
}

const NOTIFY_ASKED_KEY = "pf.phone.notify-asked";

async function askToNotify(): Promise<void> {
  try {
    if (localStorage.getItem(NOTIFY_ASKED_KEY)) return;
    const n = await import("@tauri-apps/plugin-notification");
    if (!(await n.isPermissionGranted())) await n.requestPermission();
    localStorage.setItem(NOTIFY_ASKED_KEY, "1");
  } catch {
    // not available (browser harness) or refused: the app works without
  }
}

/** `on`, but only once it has stayed true for `ms` (no flash for short blips). */
function useSettled(on: boolean, ms: number): boolean {
  const [settled, setSettled] = useState(false);
  useEffect(() => {
    if (!on) {
      setSettled(false);
      return;
    }
    const t = setTimeout(() => setSettled(true), ms);
    return () => clearTimeout(t);
  }, [on, ms]);
  return on && settled;
}

type Tab = "session" | "files" | "browser";

export function PhoneApp(): React.JSX.Element {
  const [status, setStatus] = useState<Status | null>(() => readJson<Status>(STATUS_KEY));
  const [error, setError] = useState<string | null>(null);
  /** Why the pair screen is showing again (removed on the Mac, user asked). */
  const [pairNotice, setPairNotice] = useState<string | null>(null);
  const [pairAnyway, setPairAnyway] = useState(false);

  const refresh = useCallback(() => {
    phoneCall<Status>("phone_status")
      .then((s) => {
        writeJson(STATUS_KEY, s);
        setStatus(s);
        setError(null);
      })
      .catch((e) => setError(String(e)));
  }, []);
  useEffect(refresh, [refresh]);

  return (
    <div className="flex h-full flex-col bg-surface pt-[env(safe-area-inset-top)] text-fg">
      {status === null && !error && <Centered>Starting…</Centered>}
      {status === null && error && <Centered>{error}</Centered>}
      {status !== null && error && (
        <p data-testid="phone-error" className="border-b border-line px-4 py-2 text-[13px] text-danger">
          {error}
        </p>
      )}
      {status && (!status.paired || pairAnyway) && (
        <PairScreen
          notice={pairNotice}
          onCancel={status.paired ? () => setPairAnyway(false) : undefined}
          onPaired={() => {
            setPairAnyway(false);
            setPairNotice(null);
            refresh();
          }}
        />
      )}
      {status?.paired && !pairAnyway && (
        <PhoneSessions
          // A different Mac starts fresh: its own sessions, link and browser.
          key={status.mac?.id}
          macName={status.mac?.name ?? "your Mac"}
          mac={status.mac}
          macs={status.macs ?? []}
          onSwitchMac={(id) => {
            phoneCall("select_mac", { id }).then(refresh, (e) => setError(String(e)));
          }}
          onPairAnother={() => {
            setPairNotice("Pair another Mac. You can switch between your Macs from the Sessions list.");
            setPairAnyway(true);
          }}
          onUnpaired={(mac) => {
            setPairNotice(`This phone was removed from ${mac}. Pair again to continue.`);
            refresh();
          }}
          onPairAgain={() => {
            setPairNotice("If you reinstalled Pathfinder, changed Macs, or paired with a different copy of Pathfinder, pair again here.");
            setPairAnyway(true);
          }}
        />
      )}
    </div>
  );
}

function Centered({ children }: { children: React.ReactNode }): React.JSX.Element {
  return <div className="flex flex-1 items-center justify-center px-6 text-center text-[14px] text-dim">{children}</div>;
}

function PairScreen(props: { onPaired: () => void; notice: string | null; onCancel?: () => void }): React.JSX.Element {
  const { onPaired } = props;
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const pair = async (value: string) => {
    setBusy(true);
    setError(null);
    try {
      await phoneCall("pair", { code: value.trim() });
      onPaired();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const scan = async () => {
    setError(null);
    try {
      const scanner = await import("@tauri-apps/plugin-barcode-scanner");
      if ((await scanner.checkPermissions()) !== "granted" && (await scanner.requestPermissions()) !== "granted") {
        setError("Pathfinder needs the camera to scan the code. You can also paste the code below.");
        return;
      }
      const result = await scanner.scan({ windowed: false, formats: [scanner.Format.QRCode] });
      if (result?.content) await pair(result.content);
    } catch (e) {
      setError(String(e));
    }
  };

  return (
    <div className="flex flex-1 flex-col justify-center gap-7 overflow-y-auto px-6 pb-[max(24px,env(safe-area-inset-bottom))]">
      {props.notice && (
        <p className="rounded-xl bg-accent-soft px-4 py-3 text-[13.5px] leading-relaxed text-fg">{props.notice}</p>
      )}
      <div className="flex flex-col items-start gap-4">
        <Logo size={52} />
        <div>
          <h1 className="text-[24px] font-semibold tracking-tight">Pair with your Mac</h1>
          <p className="mt-1.5 text-[14.5px] leading-relaxed text-dim">
            Continue your Claude sessions from your phone. The connection goes straight to your Mac, encrypted, from any
            network.
          </p>
        </div>
      </div>
      <ol className="list-decimal space-y-1.5 pl-5 text-[14px] text-dim">
        <li>On your Mac, open Pathfinder → Settings → Phone.</li>
        <li>Click Pair a phone, then scan the code it shows.</li>
      </ol>
      <button
        type="button"
        onClick={() => void scan()}
        disabled={busy}
        className="flex items-center justify-center gap-2 rounded-xl bg-ink py-3.5 text-[15px] font-medium text-ink-fg active:opacity-80 disabled:opacity-50"
      >
        <QrCode size={18} strokeWidth={1.9} /> {busy ? "Pairing…" : "Scan the code"}
      </button>
      <details className="text-[13px] text-dim">
        <summary className="cursor-default py-1">Paste the code instead</summary>
        <div className="mt-2 flex flex-col gap-2">
          <textarea
            value={code}
            onChange={(e) => setCode(e.target.value)}
            rows={3}
            placeholder="pf1.…"
            className="rounded-lg border border-line bg-canvas px-3 py-2 font-mono text-[12px] text-fg outline-none focus:border-accent"
          />
          <button
            type="button"
            disabled={busy || !code.trim()}
            onClick={() => void pair(code)}
            className="self-start rounded-lg border border-line-strong px-3 py-1.5 font-medium text-fg disabled:opacity-40"
          >
            Pair
          </button>
        </div>
      </details>
      {error && <p className="text-[13px] text-danger">{error}</p>}
      {props.onCancel && (
        <button type="button" onClick={props.onCancel} className="self-start text-[13.5px] font-medium text-dim">
          Back to sessions
        </button>
      )}
    </div>
  );
}

function PhoneSessions(props: {
  macName: string;
  mac: Mac | null;
  macs: Mac[];
  onSwitchMac: (id: string) => void;
  onPairAnother: () => void;
  onUnpaired: (mac: string) => void;
  onPairAgain: () => void;
}): React.JSX.Element {
  const { macName } = props;
  /** Bumped when what the chat shows may be stale (reconnect, resync, resume). */
  const [epoch, setEpoch] = useState(0);
  const [notice, setNotice] = useState<string | null>(null);
  const listKey = props.mac ? `${LIST_KEY}.${props.mac.id}` : LIST_KEY;
  const [list, setList] = useState<SessionInfo[] | null>(() => readJson<SessionInfo[]>(listKey));
  const activeKey = props.mac ? `${ACTIVE_KEY}.${props.mac.id}` : ACTIVE_KEY;
  const [activeId, setActiveId] = useState<string | null>(() => {
    try {
      return localStorage.getItem(activeKey) ?? localStorage.getItem(ACTIVE_KEY);
    } catch {
      return null;
    }
  });
  const [picker, setPicker] = useState(false);
  /** Session whose actions sheet is open, and what it's doing. */
  const [acting, setActing] = useState<{ id: string; title: string; step: "menu" | "rename" | "close" } | null>(null);
  const [link, setLink] = useState<Link>({ state: "connecting", mac: macName, error: null });
  const [error, setError] = useState<string | null>(null);
  /** Bottom tabs: the chat, or the microbrowser in its place. */
  const [tab, setTab] = useState<Tab>(() => {
    try {
      const saved = localStorage.getItem(TAB_KEY);
      return saved === "browser" || saved === "files" ? saved : "session";
    } catch {
      return "session";
    }
  });
  const watching = tab === "browser";
  useEffect(() => {
    try {
      localStorage.setItem(TAB_KEY, tab);
    } catch {
      // only a convenience
    }
  }, [tab]);
  /** A test started while the chat was showing: offer to watch it. */
  const [testStarted, setTestStarted] = useState<string | null>(null);
  const live = useLiveRun(undefined, macRuns);
  const running = live.runs.some((r) => !r.done);
  useEffect(() => {
    const latest = live.runs.at(-1);
    if (latest && !latest.done && !watching) setTestStarted(latest.name);
    if (!running || watching) setTestStarted(null);
  }, [live.runs, running, watching]);
  // Back after a gap: catch up on the run in progress too.
  const { resync } = live;
  useEffect(() => {
    if (epoch > 0) resync();
  }, [epoch, resync]);

  /** Reloads are coalesced: one runs at a time, and a request made while one
   * runs is served by one more run after it. */
  const loading = useRef({ busy: false, again: false });
  /** A load that ends after this Mac's screen is gone (another Mac picked)
   * would show, and cache, the other Mac's sessions here. */
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  const load = useCallback(async () => {
    const l = loading.current;
    if (l.busy) {
      l.again = true;
      return;
    }
    l.busy = true;
    try {
      const r = await sessions.list();
      if (!mounted.current) return;
      // Reaching the Mac is proof of the link, whatever event we missed.
      setLink((l) => ({ ...l, state: "connected", error: null }));
      writeJson(listKey, r.sessions);
      setList(r.sessions);
      applyTheme(r.settings.theme);
      setActiveId((id) => {
        if (id && !r.sessions.some((s) => s.id === id)) {
          setNotice("That session was closed on your Mac.");
          return r.sessions[0]?.id ?? null;
        }
        return id ?? r.sessions[0]?.id ?? null;
      });
      setError(null);
    } catch (e) {
      if (mounted.current) setError(String(e));
    } finally {
      const again = loading.current.again;
      loading.current = { busy: false, again: false };
      if (again && mounted.current) void load();
    }
  }, [listKey]);

  /** What is shown may be stale (back from the background, link back, events
   * dropped): reload the list and, in place, the chat and test runs. Several
   * triggers at once (screen on, then link back) make one refresh. */
  const lastCatchUp = useRef(0);
  const catchUp = useCallback(() => {
    const now = Date.now();
    if (now - lastCatchUp.current < 1500) return;
    lastCatchUp.current = now;
    setEpoch((e) => e + 1);
    void load();
  }, [load]);

  useEffect(() => {
    let off: (() => void) | undefined;
    let alive = true;
    // Subscribe first, then read the current state (it may have connected
    // while pairing, before this screen existed), then load.
    void import("@tauri-apps/api/event")
      .then(({ listen }) =>
        listen<Link>("phone", ({ payload }) => {
          setLink(payload);
          // Back after a gap: reload what is shown so nothing missed is lost.
          if (payload.state === "connected") catchUp();
          if (payload.state === "unpaired") props.onUnpaired(payload.mac ?? macName);
        }),
      )
      .then((u) => (alive ? (off = u) : u()))
      .then(() => phoneCall<Link>("link"))
      .then((current) => alive && setLink(current))
      .catch(() => {})
      .finally(() => void load());
    // The Mac dropped events for us: reload everything shown.
    let offResync: (() => void) | undefined;
    void import("@tauri-apps/api/event").then(({ listen }) =>
      listen("phone-resync", () => {
        lastCatchUp.current = 0;
        catchUp();
      }).then((u) => (alive ? (offResync = u) : u())),
    );
    // Android pauses the app in the background (and the network may have
    // changed meanwhile). On return, check the link still answers (else
    // reconnect), then reload what is shown, in place. The same when the
    // phone gets its network back.
    const onBack = () => {
      const visible = document.visibilityState === "visible";
      // Notifications show only while the app is off screen (phone.rs).
      phoneCall("visible", { on: visible }).catch(() => {});
      if (!visible) return;
      phoneCall("resume").then(catchUp, () => {});
    };
    document.addEventListener("visibilitychange", onBack);
    window.addEventListener("online", onBack);
    const offSession = onSessionEvent((e) => {
      // An update from the Mac proves the link, whatever the last status said.
      setLink((l) => (l.state === "connected" || l.state === "unpaired" ? l : { ...l, state: "connected", error: null }));
      if (e.type === "sessions_changed") {
        void load();
        return;
      }
      if (e.type === "status") setList((p) => p?.map((s) => (s.id === e.id ? { ...s, status: e.status, mode: e.mode } : s)) ?? p);
      else if (e.type === "title") setList((p) => p?.map((s) => (s.id === e.id ? { ...s, title: e.title, title_source: e.title_source } : s)) ?? p);
      else if (e.type === "prompt") setList((p) => p?.map((s) => (s.id === e.id ? { ...s, prompt: e.prompt ?? undefined } : s)) ?? p);
    });
    return () => {
      alive = false;
      off?.();
      offResync?.();
      document.removeEventListener("visibilitychange", onBack);
      window.removeEventListener("online", onBack);
      offSession();
    };
  }, [load, catchUp]);

  // Ask once whether Pathfinder may notify (Android 13+ needs it): only
  // when a session waits for you or you asked Claude to tell you.
  useEffect(() => {
    void askToNotify();
  }, []);

  useEffect(() => {
    try {
      if (activeId) localStorage.setItem(activeKey, activeId);
    } catch {
      // only a convenience
    }
    if (activeId) sessions.ensure(activeId).catch(() => {});
  }, [activeId, activeKey]);

  const active = list?.find((s) => s.id === activeId) ?? null;
  // Reconnecting after the screen was off takes a moment: say so only if it lasts.
  const linkDown = link.state !== "connected" && (list !== null || link.state === "connecting");
  const transient = link.state === "connecting" || link.state === "waking";
  const showBanner = useSettled(linkDown, transient ? 1500 : 0) || (linkDown && !transient);

  const open = async (id: string, isOpen: boolean) => {
    setPicker(false);
    setTab("session");
    try {
      if (!isOpen) {
        const s = await sessions.reopen(id);
        setList((p) => (p && !p.some((x) => x.id === s.id) ? [...p, s] : p));
      }
      setActiveId(id);
    } catch (e) {
      setError(String(e));
    }
  };

  const create = async () => {
    setPicker(false);
    setTab("session");
    try {
      const s = await sessions.create();
      setList((p) => [...(p ?? []), s]);
      setActiveId(s.id);
    } catch (e) {
      setError(String(e));
    }
  };

  const retry = () => {
    setLink((l) => ({ ...l, state: "connecting" }));
    phoneCall("connect").then(catchUp, () => {});
  };

  const rename = async (id: string, title: string) => {
    setActing(null);
    const t = title.trim();
    if (!t) return;
    setList((p) => p?.map((s) => (s.id === id ? { ...s, title: t, title_source: "manual" } : s)) ?? p);
    try {
      await sessions.rename(id, t);
    } catch (e) {
      setError(String(e));
      void load();
    }
  };

  const close = async (id: string) => {
    setActing(null);
    // Move off it first, so closing here doesn't read as "closed on your Mac".
    const rest = (list ?? []).filter((s) => s.id !== id);
    if (activeId === id) setActiveId(rest[0]?.id ?? null);
    setList(rest);
    try {
      await sessions.close(id);
    } catch (e) {
      setError(String(e));
      void load();
    }
  };

  return (
    <>
      <header className="flex h-13 shrink-0 items-center gap-2 border-b border-line bg-canvas px-3">
        <Logo size={26} />
        <button
          type="button"
          onClick={() => setPicker(true)}
          className="flex min-w-0 flex-1 items-center gap-1.5 rounded-lg px-2 py-1.5 text-left active:bg-raised"
        >
          <span className="min-w-0 flex-1">
            <span className="block truncate text-[15px] font-semibold">{active?.title ?? "Sessions"}</span>
            <span className="block truncate text-[11.5px] text-subtle">
              {describe(link, macName).short}
            </span>
          </span>
          <ChevronDown size={16} strokeWidth={2} className="shrink-0 text-subtle" />
        </button>
        {active && (
          <button
            type="button"
            aria-label="Session actions"
            data-testid="active-more"
            onClick={() => setActing({ id: active.id, title: active.title, step: "menu" })}
            className="grid size-10 place-items-center rounded-lg text-dim active:bg-raised"
          >
            <MoreHorizontal size={20} strokeWidth={1.9} />
          </button>
        )}
        <button
          type="button"
          aria-label="New session"
          onClick={() => void create()}
          className="grid size-10 place-items-center rounded-lg text-dim active:bg-raised"
        >
          <Plus size={20} strokeWidth={1.9} />
        </button>
      </header>

      {showBanner && <LinkBanner link={link} macName={macName} onRetry={retry} />}

      {testStarted && (
        <button
          type="button"
          data-testid="phone-test-started"
          onClick={() => setTab("browser")}
          className="flex items-center gap-2.5 border-b border-line bg-accent-soft px-4 py-2.5 text-left text-[13px]"
        >
          <span className="size-2 shrink-0 rounded-full bg-accent pf-pulse" />
          <span className="min-w-0 flex-1 truncate">
            Running test <span className="font-medium">{testStarted}</span>
          </span>
          <span className="shrink-0 font-medium">Watch</span>
        </button>
      )}

      {notice && (
        <div className="flex items-center gap-2 border-b border-line bg-canvas px-4 py-2 text-[13px] text-dim">
          <span className="min-w-0 flex-1">{notice}</span>
          <button type="button" aria-label="Dismiss" onClick={() => setNotice(null)} className="grid size-7 place-items-center rounded-md active:bg-raised">
            <X size={14} strokeWidth={2} />
          </button>
        </div>
      )}

      {/* While the link is down, the link banner says why; raw errors would repeat it. */}
      {error && link.state === "connected" && <p className="border-b border-line px-4 py-2 text-[13px] text-danger">{error}</p>}

      <main className="relative min-h-0 flex-1">
        {tab === "files" && active ? (
          <div className="absolute inset-0">
            <FilesPanel session={active} layout="phone" />
          </div>
        ) : watching ? (
          <div className="absolute inset-0">
            <Microbrowser mode="phone" source={macRuns} suggestUrl={live.runs.at(-1)?.base_url} />
          </div>
        ) : active ? (
          <ChatView key={active.id} session={active} refresh={epoch} cached />
        ) : list ? (
          <Centered>
            <span className="flex flex-col items-center gap-3">
              No sessions on {macName} yet.
              <button type="button" onClick={() => void create()} className="rounded-xl bg-ink px-4 py-2.5 font-medium text-ink-fg">
                Start a session
              </button>
            </span>
          </Centered>
        ) : link.state === "connecting" ? (
          <Centered>Loading sessions…</Centered>
        ) : (
          <LinkScreen link={link} macName={macName} onRetry={retry} onPairAgain={props.onPairAgain}>
            {props.macs.length > 1 && (
              <MacSwitcher macs={props.macs} current={props.mac?.id ?? null} onSwitch={props.onSwitchMac} />
            )}
          </LinkScreen>
        )}
      </main>

      <nav role="tablist" className="flex shrink-0 border-t border-line bg-canvas pb-[env(safe-area-inset-bottom)]">
        {(
          [
            ["session", "Session", MessageSquare],
            ["files", "Files", FileCode2],
            ["browser", "Browser", Globe],
          ] as const
        ).map(([id, label, Icon]) => (
          <button
            key={id}
            type="button"
            role="tab"
            data-testid={`phone-tab-${id}`}
            aria-selected={tab === id}
            onClick={() => setTab(id)}
            className={`flex flex-1 flex-col items-center gap-0.5 pt-2 pb-1.5 text-[11px] font-medium ${tab === id ? "text-fg" : "text-subtle"}`}
          >
            <span className="relative">
              <Icon size={21} strokeWidth={tab === id ? 2.1 : 1.8} />
              {id === "browser" && running && <span className="absolute -top-0.5 -right-1 size-2 rounded-full bg-accent pf-pulse" />}
            </span>
            {label}
          </button>
        ))}
      </nav>

      {picker && (
        <SessionPicker
          macs={props.macs}
          mac={props.mac}
          onSwitchMac={(id) => {
            setPicker(false);
            props.onSwitchMac(id);
          }}
          onPairAnother={() => {
            setPicker(false);
            props.onPairAnother();
          }}
          onClose={() => setPicker(false)}
          onOpen={(id, isOpen) => void open(id, isOpen)}
          onNew={() => void create()}
          onMore={(id, title) => {
            setPicker(false);
            setActing({ id, title, step: "menu" });
          }}
        />
      )}

      {acting && (
        <SessionActions
          title={acting.title}
          step={acting.step}
          onStep={(step) => setActing((a) => (a ? { ...a, step } : a))}
          onRename={(t) => void rename(acting.id, t)}
          onClose={() => void close(acting.id)}
          onCancel={() => setActing(null)}
        />
      )}
    </>
  );
}

function SessionPicker(props: {
  macs: Mac[];
  mac: Mac | null;
  onSwitchMac: (id: string) => void;
  onPairAnother: () => void;
  onClose: () => void;
  onOpen: (id: string, open: boolean) => void;
  onNew: () => void;
  onMore: (id: string, title: string) => void;
}): React.JSX.Element {
  const { entries } = useHistory();
  return (
    <div className="fixed inset-0 z-40 flex flex-col bg-black/40" onClick={props.onClose}>
      <div
        onClick={(e) => e.stopPropagation()}
        className="mt-auto flex max-h-[85vh] flex-col rounded-t-2xl bg-surface pb-[env(safe-area-inset-bottom)] shadow-pop"
      >
        <div className="flex items-center justify-between px-4 pt-4 pb-2">
          <h2 className="text-[17px] font-semibold">Sessions</h2>
          <button type="button" aria-label="Close" onClick={props.onClose} className="grid size-9 place-items-center rounded-lg text-dim active:bg-raised">
            <X size={18} strokeWidth={1.9} />
          </button>
        </div>
        {props.macs.length > 1 && (
          <div className="px-4 pb-2">
            <MacSwitcher macs={props.macs} current={props.mac?.id ?? null} onSwitch={props.onSwitchMac} />
          </div>
        )}
        <div className="min-h-0 flex-1 overflow-y-auto px-2 pb-2">
          {entries === null && <p className="px-3 py-6 text-center text-[13px] text-subtle">Loading…</p>}
          {entries?.length === 0 && (
            <p className="px-3 py-6 text-center text-[13px] text-subtle">No sessions yet.</p>
          )}
          {entries?.map((e) => (
            <SessionRow
              key={e.id}
              entry={e}
              onOpen={() => props.onOpen(e.id, e.open)}
              onMore={e.open ? () => props.onMore(e.id, e.title) : undefined}
            />
          ))}
        </div>
        <button
          type="button"
          onClick={props.onNew}
          className="m-3 flex items-center justify-center gap-2 rounded-xl bg-ink py-3 text-[15px] font-medium text-ink-fg"
        >
          <Plus size={18} strokeWidth={2} /> New session
        </button>
        <button
          type="button"
          data-testid="pair-another-mac"
          onClick={props.onPairAnother}
          className="mx-3 mb-3 -mt-1 flex items-center justify-center gap-2 py-1.5 text-[13.5px] font-medium text-dim"
        >
          <Laptop size={15} strokeWidth={1.9} /> Pair another Mac
        </button>
      </div>
    </div>
  );
}

/** The Macs this phone is paired with; one is talked to at a time. */
function MacSwitcher(props: { macs: Mac[]; current: string | null; onSwitch: (id: string) => void }): React.JSX.Element {
  return (
    <div data-testid="mac-switcher" className="w-full">
      <p className="pb-1.5 text-[11.5px] font-medium tracking-wide text-subtle uppercase">Mac</p>
      <div className="flex flex-col overflow-hidden rounded-xl border border-line">
        {props.macs.map((m) => {
          const on = m.id === props.current;
          return (
            <button
              key={m.id}
              type="button"
              data-testid="mac-option"
              aria-pressed={on}
              onClick={() => !on && props.onSwitch(m.id)}
              className="flex items-center gap-2.5 border-b border-line px-3 py-2.5 text-left text-[14.5px] last:border-b-0 active:bg-raised"
            >
              <Laptop size={16} strokeWidth={1.8} className={on ? "text-accent" : "text-subtle"} />
              <span className={`min-w-0 flex-1 truncate ${on ? "font-semibold" : ""}`}>{m.name}</span>
              {on && <Check size={16} strokeWidth={2.2} className="text-accent" />}
            </button>
          );
        })}
      </div>
    </div>
  );
}

function LinkIcon({ state }: { state: LinkState }): React.JSX.Element {
  if (state === "connecting" || state === "waking") return <span className="size-2 shrink-0 rounded-full bg-accent pf-pulse" />;
  return state === "app_closed" ? (
    <AppWindow size={16} strokeWidth={1.8} className="shrink-0 text-accent" />
  ) : (
    <Laptop size={16} strokeWidth={1.8} className="shrink-0 text-accent" />
  );
}

/** A slim strip above the chat while the link is down. */
function LinkBanner({ link, macName, onRetry }: { link: Link; macName: string; onRetry: () => void }): React.JSX.Element {
  const d = describe(link, macName);
  const settled = link.state === "app_closed" || link.state === "offline";
  return (
    <div data-testid="link-banner" className="flex items-center gap-2.5 border-b border-line bg-accent-soft px-4 py-2.5 text-[13px] text-fg">
      <LinkIcon state={link.state} />
      <span className="min-w-0 flex-1">{d.title}</span>
      {settled && (
        <button type="button" onClick={onRetry} className="flex items-center gap-1 rounded-lg px-2 py-1 font-medium active:bg-raised">
          <RotateCw size={14} strokeWidth={2} /> Retry
        </button>
      )}
    </div>
  );
}

/** Full screen when there is nothing to show yet because the Mac isn't there. */
function LinkScreen(props: {
  link: Link;
  macName: string;
  onRetry: () => void;
  onPairAgain: () => void;
  children?: React.ReactNode;
}): React.JSX.Element {
  const { link, macName, onRetry } = props;
  const d = describe(link, macName);
  return (
    <div data-testid="link-screen" className="flex h-full flex-col items-center justify-center gap-4 px-8 text-center">
      <div className="grid size-16 place-items-center rounded-2xl bg-accent-soft">
        {link.state === "app_closed" ? (
          <AppWindow size={28} strokeWidth={1.6} className="text-accent" />
        ) : link.state === "waking" ? (
          <span className="size-3 rounded-full bg-accent pf-pulse" />
        ) : (
          <Laptop size={28} strokeWidth={1.6} className="text-accent" />
        )}
      </div>
      <div>
        <p className="text-[18px] font-semibold text-balance">{d.title}</p>
        <p className="mt-1.5 text-[14px] leading-relaxed text-dim">{d.detail}</p>
      </div>
      {link.state !== "waking" && (
        <button type="button" onClick={onRetry} className="flex items-center gap-2 rounded-xl border border-line-strong px-4 py-2.5 text-[14px] font-medium">
          <RotateCw size={15} strokeWidth={2} /> Try now
        </button>
      )}
      {link.state !== "waking" && (
        <p className="flex items-center gap-1.5 text-[12px] text-subtle">
          <span className="size-1.5 rounded-full bg-subtle pf-pulse" /> Checking again every few seconds
        </p>
      )}
      {(link.state === "offline" || link.state === "app_closed") && (
        <button type="button" onClick={props.onPairAgain} className="text-[13px] font-medium text-dim underline underline-offset-2">
          Pathfinder is open but this won't connect? Pair again
        </button>
      )}
      {props.children && <div className="mt-2 w-full max-w-xs text-left">{props.children}</div>}
    </div>
  );
}

/** Bottom sheet: rename or close a session (asks before closing). */
function SessionActions(props: {
  title: string;
  step: "menu" | "rename" | "close";
  onStep: (step: "menu" | "rename" | "close") => void;
  onRename: (title: string) => void;
  onClose: () => void;
  onCancel: () => void;
}): React.JSX.Element {
  const [name, setName] = useState(props.title);
  return (
    <div className="fixed inset-0 z-50 flex flex-col bg-black/40" onClick={props.onCancel}>
      <div
        data-testid="session-actions"
        onClick={(e) => e.stopPropagation()}
        className="mt-auto flex flex-col gap-1 rounded-t-2xl bg-surface p-3 pb-[max(12px,env(safe-area-inset-bottom))] shadow-pop"
      >
        {props.step === "menu" && (
          <>
            <p className="truncate px-3 pt-1 pb-2 text-[13px] text-subtle">{props.title}</p>
            <SheetButton icon={<Pencil size={18} strokeWidth={1.8} />} label="Rename" testid="action-rename" onClick={() => props.onStep("rename")} />
            <SheetButton
              icon={<XCircle size={18} strokeWidth={1.8} />}
              label="Close session"
              testid="action-close"
              danger
              onClick={() => props.onStep("close")}
            />
            <SheetButton label="Cancel" onClick={props.onCancel} muted />
          </>
        )}
        {props.step === "rename" && (
          <form
            onSubmit={(e) => {
              e.preventDefault();
              props.onRename(name);
            }}
            className="flex flex-col gap-3 p-2"
          >
            <label htmlFor="rename-session" className="text-[15px] font-semibold">
              Rename session
            </label>
            <input
              id="rename-session"
              autoFocus
              data-testid="rename-input"
              value={name}
              onChange={(e) => setName(e.target.value)}
              onFocus={(e) => e.target.select()}
              maxLength={80}
              className="rounded-xl border border-line bg-canvas px-3.5 py-3 text-[15px] text-fg outline-none focus:border-accent"
            />
            <p className="text-[12.5px] text-dim">Your name stays; automatic naming won't change it.</p>
            <div className="flex gap-2">
              <button type="button" onClick={props.onCancel} className="flex-1 rounded-xl border border-line-strong py-3 text-[15px] font-medium">
                Cancel
              </button>
              <button
                type="submit"
                data-testid="rename-save"
                disabled={!name.trim()}
                className="flex-1 rounded-xl bg-ink py-3 text-[15px] font-medium text-ink-fg disabled:opacity-40"
              >
                Save
              </button>
            </div>
          </form>
        )}
        {props.step === "close" && (
          <div className="flex flex-col gap-3 p-2">
            <p className="text-[15px] font-semibold">Close “{props.title}”?</p>
            <p className="text-[13.5px] leading-relaxed text-dim">
              Claude stops in this session on your Mac. You can reopen it from Sessions; the conversation is kept.
            </p>
            <div className="flex gap-2">
              <button type="button" onClick={props.onCancel} className="flex-1 rounded-xl border border-line-strong py-3 text-[15px] font-medium">
                Cancel
              </button>
              <button
                type="button"
                data-testid="close-confirm"
                onClick={props.onClose}
                className="flex-1 rounded-xl bg-danger py-3 text-[15px] font-medium text-white"
              >
                Close session
              </button>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}

function SheetButton(props: {
  label: string;
  icon?: React.ReactNode;
  testid?: string;
  danger?: boolean;
  muted?: boolean;
  onClick: () => void;
}): React.JSX.Element {
  return (
    <button
      type="button"
      data-testid={props.testid}
      onClick={props.onClick}
      className={`flex items-center gap-3 rounded-xl px-3 py-3.5 text-left text-[15px] font-medium active:bg-raised ${
        props.danger ? "text-danger" : props.muted ? "justify-center text-dim" : "text-fg"
      }`}
    >
      {props.icon}
      {props.label}
    </button>
  );
}
