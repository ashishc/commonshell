import { AppWindow, Check, ChevronDown, FileCode2, Globe, Laptop, LayoutGrid, ListChecks, Loader2, MessageSquare, MoreHorizontal, Pencil, Plus, RotateCw, Search, SquareTerminal, X, XCircle } from "lucide-react";
import { Suspense, lazy, useCallback, useEffect, useRef, useState } from "react";
import { APPS, type AppId } from "../apps";
import type { NewKind } from "./PhoneNewSession";
import { NEW_TAB_EVENT, createSessionReconciler, onSessionEvent, sessions, type HistoryEntry, type SessionInfo } from "../sessions";
import { applyTextScale, applyTheme, phoneTextScale, phoneTheme } from "../theme";
import { ChatView } from "./ChatView";
import { type BrowseState, Microbrowser, type LiveEvent, type RunSource, useLiveRun } from "./Microbrowser";
import { Logo } from "./Logo";
import { SessionRow } from "./SessionsPanel";
import { HistoryResults, useHistorySearch } from "./HistorySearch";
import { SavingsChip } from "./SavingsChip";
import { clearKnowledgeCaches } from "../knowledge";
import { track } from "../pwa/track";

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

/** A round icon button for the app bar: quiet, or filled for the main action. */
function IconButton(props: {
  label: string;
  testid?: string;
  filled?: boolean;
  onClick: () => void;
  children: React.ReactNode;
}): React.JSX.Element {
  return (
    <button
      type="button"
      aria-label={props.label}
      title={props.label}
      data-testid={props.testid}
      onClick={props.onClick}
      className={`grid size-10 shrink-0 place-items-center rounded-full transition-colors active:scale-95 ${
        props.filled ? "bg-ink text-ink-fg" : "text-dim active:bg-raised"
      }`}
    >
      {props.children}
    </button>
  );
}

/** The state of the session in view, as a dot: working, waiting for you, ready, or the link is down. */
function StatusDot(props: { status?: SessionInfo["status"]; linkState: LinkState }): React.JSX.Element {
  if (props.linkState !== "connected") return <span className="size-1.5 shrink-0 rounded-full bg-subtle" aria-hidden="true" />;
  const cls =
    props.status === "busy"
      ? "bg-accent cs-pulse"
      : props.status === "waiting"
        ? "bg-accent ring-2 ring-accent/30"
        : props.status === "ready"
          ? "bg-ok"
          : "bg-subtle";
  return <span className={`size-1.5 shrink-0 rounded-full ${cls}`} aria-hidden="true" />;
}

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
        short: "Commonshell is closed on your Mac",
        title: `Commonshell isn't open on ${mac}`,
        detail: "Open Commonshell on your Mac. Your phone connects by itself as soon as it's running.",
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

const ACTIVE_KEY = "cs.phone.active";
const TAB_KEY = "cs.phone.tab";
const APP_KEY = "cs.phone.app";
const VIEW_KEY = "cs.phone.view";
const STATUS_KEY = "cs.phone.status";
const LIST_KEY = "cs.phone.list";
/** The Sessions sheet's history from last time, per Mac (`.<mac id>`). */
const HISTORY_KEY = "cs.phone.history";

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

const NOTIFY_ASKED_KEY = "cs.phone.notify-asked";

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

// Screens the first view doesn't need load when first opened, so the app starts fast.
const FilesPanel = lazy(() => import("./FilesPanel").then((m) => ({ default: m.FilesPanel })));
const PhoneNewSession = lazy(() => import("./PhoneNewSession").then((m) => ({ default: m.PhoneNewSession })));
const PhoneTerminal = lazy(() => import("./PhoneTerminal").then((m) => ({ default: m.PhoneTerminal })));
const AppsHome = lazy(() => import("./PhoneApps").then((m) => ({ default: m.AppsHome })));
const AppScreen = lazy(() => import("./PhoneApps").then((m) => ({ default: m.AppScreen })));

/** Once the phone is idle after starting: fetch the Projects and Memory chunks, so opening them doesn't wait for downloads. */
function warmUp(): void {
  const later = (f: () => void) =>
    typeof window.requestIdleCallback === "function" ? window.requestIdleCallback(f, { timeout: 3000 }) : setTimeout(f, 1500);
  later(() => {
    void import("./PhoneApps")
      .then(() => Promise.allSettled([import("./ProjectsPanel"), import("./PhoneMemory")]))
      .catch(() => {});
  });
}

/** Bottom tabs: sessions, projects, the Mac's test browser, and every other app (see `APPS`). */
type Tab = "session" | "projects" | "browser" | "apps";
/** What the session screen shows: the chat, the terminal, or the folder's files. */
type View = "chat" | "terminal" | "files";

const TABS: Tab[] = ["session", "projects", "browser", "apps"];
const VIEWS: View[] = ["chat", "terminal", "files"];
/** Tabs that became apps: they open in Apps now. */
const OLD_TABS = ["schedule", "memory", "team", "settings"];

/** Whether a session has a terminal to show: shells, and Claude in terminal mode. */
const hasTerminal = (s: SessionInfo | null | undefined) => !!s && (s.shell || s.mode === "terminal");
/** Shells have no conversation (only their terminal and files), unless Claude or Kiro was started in one by hand. */
const viewsFor = (s: SessionInfo | null | undefined): View[] =>
  s?.shell && !s.cli_agent ? ["terminal", "files"] : hasTerminal(s) ? ["chat", "terminal", "files"] : ["chat", "files"];

export function PhoneApp(): React.JSX.Element {
  useEffect(warmUp, []);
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
        <p data-testid="phone-error" className="border-b border-line px-4 py-2 text-[length:calc(13px*var(--cs-text,1))] text-danger">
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
            clearKnowledgeCaches();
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
            setPairNotice("If you reinstalled Commonshell, changed Macs, or paired with a different copy of Commonshell, pair again here.");
            setPairAnyway(true);
          }}
        />
      )}
    </div>
  );
}

function Centered({ children }: { children: React.ReactNode }): React.JSX.Element {
  return <div className="flex flex-1 items-center justify-center px-6 text-center text-[length:calc(14px*var(--cs-text,1))] text-dim">{children}</div>;
}

function PairScreen(props: { onPaired: () => void; notice: string | null; onCancel?: () => void }): React.JSX.Element {
  const { onPaired } = props;
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  /** A code from the camera link on iPhone Safari, kept unused for the home-screen app. */
  const [kept, setKept] = useState<string | null>(() => {
    try {
      return sessionStorage.getItem("cs.phone.pairCode");
    } catch {
      return null;
    }
  });
  const [copied, setCopied] = useState(false);
  const forget = () => {
    try {
      sessionStorage.removeItem("cs.phone.pairCode");
    } catch {
      /* storage unavailable */
    }
    setKept(null);
  };

  const pair = async (value: string) => {
    setBusy(true);
    setError(null);
    try {
      await phoneCall("pair", { code: value.trim() });
      forget();
      onPaired();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="flex flex-1 flex-col justify-center gap-7 overflow-y-auto px-6 pb-[max(24px,env(safe-area-inset-bottom))]">
      {props.notice && (
        <p className="rounded-xl bg-accent-soft px-4 py-3 text-[length:calc(13.5px*var(--cs-text,1))] leading-relaxed text-fg">{props.notice}</p>
      )}
      <div className="flex flex-col items-start gap-4">
        <Logo size={52} />
        <div>
          <h1 className="text-[length:calc(24px*var(--cs-text,1))] font-semibold tracking-tight">Pair with your Mac</h1>
          <p className="mt-1.5 text-[length:calc(14.5px*var(--cs-text,1))] leading-relaxed text-dim">
            Continue your Claude sessions from your phone. The connection is end-to-end
            encrypted, so no server can read it, and it works from any network.
          </p>
        </div>
      </div>
      {kept && (
        <div data-testid="pair-kept" className="flex flex-col gap-3 rounded-xl border border-line bg-canvas px-4 py-3.5">
          <p className="text-[length:calc(14.5px*var(--cs-text,1))] font-medium text-fg">
            Your code is ready. Add Commonshell to your Home Screen first
          </p>
          <ol className="list-decimal space-y-1 pl-5 text-[length:calc(13.5px*var(--cs-text,1))] text-dim">
            <li>Tap Copy code.</li>
            <li>Tap Share → Add to Home Screen.</li>
            <li>Open Commonshell from your Home Screen and paste the code there.</li>
          </ol>
          <div className="flex flex-wrap gap-2">
            <button
              type="button"
              data-testid="pair-kept-copy"
              onClick={() => void navigator.clipboard.writeText(kept).then(() => setCopied(true))}
              className="rounded-lg bg-ink px-3 py-1.5 text-[length:calc(13.5px*var(--cs-text,1))] font-medium text-ink-fg"
            >
              {copied ? "Copied" : "Copy code"}
            </button>
            <button
              type="button"
              data-testid="pair-kept-here"
              disabled={busy}
              onClick={() => void pair(kept)}
              className="rounded-lg border border-line-strong px-3 py-1.5 text-[length:calc(13.5px*var(--cs-text,1))] font-medium text-fg disabled:opacity-40"
            >
              Use it in Safari instead
            </button>
          </div>
        </div>
      )}
      <ol data-testid="pair-steps" className="list-decimal space-y-1.5 pl-5 text-[length:calc(14px*var(--cs-text,1))] text-dim">
        <li>On your Mac, open Commonshell → Settings → Phone and click Pair a phone.</li>
        <li>On this phone, open the Camera app and point it at the code on your Mac.</li>
        <li>Tap the link the camera shows. Commonshell opens here, paired.</li>
      </ol>
      <details data-testid="pair-paste" className="text-[length:calc(13px*var(--cs-text,1))] text-dim">
        <summary className="cursor-default py-1">Paste the code instead</summary>
        <div className="mt-2 flex flex-col gap-2">
          <textarea
            data-testid="pair-paste-code"
            value={code}
            onChange={(e) => setCode(e.target.value)}
            rows={3}
            placeholder="cs1.…"
            className="rounded-lg border border-line bg-canvas px-3 py-2 font-mono text-[length:calc(12px*var(--cs-text,1))] text-fg outline-none focus:border-accent"
          />
          <button
            type="button"
            data-testid="pair-paste-submit"
            disabled={busy || !code.trim()}
            onClick={() => void pair(code)}
            className="self-start rounded-lg border border-line-strong px-3 py-1.5 font-medium text-fg disabled:opacity-40"
          >
            Pair
          </button>
        </div>
      </details>
      {error && <p className="text-[length:calc(13px*var(--cs-text,1))] text-danger">{error}</p>}
      {props.onCancel && (
        <button type="button" onClick={props.onCancel} className="self-start text-[length:calc(13.5px*var(--cs-text,1))] font-medium text-dim">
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
  // Strip cached `rev` from localStorage so a restarted Mac's lower revisions are never ignored.
  const [list, setList] = useState<SessionInfo[] | null>(
    () => readJson<SessionInfo[]>(listKey)?.map(({ rev: _rev, ...rest }) => rest) ?? null,
  );
  const reconcilerRef = useRef<ReturnType<typeof createSessionReconciler> | null>(null);
  if (!reconcilerRef.current) reconcilerRef.current = createSessionReconciler();
  const reconciler = reconcilerRef.current;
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
      if (saved === "files") return "session";
      if (saved && OLD_TABS.includes(saved)) return "apps";
      return TABS.includes(saved as Tab) ? (saved as Tab) : "session";
    } catch {
      return "session";
    }
  });
  /** The app open in the Apps tab, or null for the grid; kept across reloads. */
  const [appOpen, setAppOpen] = useState<AppId | null>(() => {
    try {
      // A tab from before Apps (Memory, Settings…) opens as its app.
      const saved = localStorage.getItem(TAB_KEY) ?? "";
      if (OLD_TABS.includes(saved)) return saved as AppId;
      const app = localStorage.getItem(APP_KEY);
      return APPS.some((a) => a.id === app && !a.tab) ? (app as AppId) : null;
    } catch {
      return null;
    }
  });
  useEffect(() => {
    try {
      if (appOpen) localStorage.setItem(APP_KEY, appOpen);
      else localStorage.removeItem(APP_KEY);
    } catch {
      // only a convenience
    }
    if (appOpen) track("tab_viewed", { tab: appOpen });
  }, [appOpen]);
  /** The New session sheet. */
  const [creating, setCreating] = useState(false);
  const [view, setView] = useState<View>(() => {
    try {
      const saved = localStorage.getItem(VIEW_KEY);
      return VIEWS.includes(saved as View) ? (saved as View) : "chat";
    } catch {
      return "chat";
    }
  });
  const watching = tab === "browser";
  useEffect(() => {
    try {
      localStorage.setItem(VIEW_KEY, view);
    } catch {
      // only a convenience
    }
  }, [view]);
  // The phone keeps its own theme: the Mac's is not applied here.
  useEffect(() => {
    applyTheme(phoneTheme());
    applyTextScale(phoneTextScale());
  }, []);
  /** Sessions running on the Mac (open, not stopped or exited): the count on the Session tab. */
  const liveCount = (list ?? []).filter((s) => s.status !== "stopped" && s.status !== "exited").length;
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
      setList((prev) => {
        const merged = reconciler.reconcileList(prev ?? [], r.sessions);
        writeJson(listKey, merged);
        return merged;
      });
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
  }, [listKey, reconciler]);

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
        reconciler.reset();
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
      if (e.type === "status" || e.type === "title" || e.type === "prompt") {
        setList((p) => (p ? reconciler.applyEvent(p, e) : (reconciler.applyEvent([], e), p)));
      }
    });
    return () => {
      alive = false;
      off?.();
      offResync?.();
      document.removeEventListener("visibilitychange", onBack);
      window.removeEventListener("online", onBack);
      offSession();
    };
  }, [load, catchUp, reconciler]);

  // Ask once whether Commonshell may notify (Android 13+ needs it): only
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
  // Claude or Kiro just started by hand in the shell being shown: show it as chat.
  // Only a change seen while the session is shown counts: not the list loading.
  const shownId = active?.id ?? null;
  const cliAgent = active?.shell ? (active.cli_agent?.engine ?? null) : null;
  const seenAgent = useRef<{ id: string | null; engine: string | null }>({ id: null, engine: null });
  useEffect(() => {
    if (!shownId) return;
    const before = seenAgent.current;
    seenAgent.current = { id: shownId, engine: cliAgent };
    if (cliAgent && before.id === shownId && before.engine !== cliAgent) setView("chat");
  }, [shownId, cliAgent]);
  /** The view picked, or the first this session has (a shell has no chat). */
  const shownView: View = viewsFor(active).includes(view) ? view : viewsFor(active)[0];
  // Reconnecting after the screen was off takes a moment: say so only if it lasts.
  const linkDown = link.state !== "connected" && (list !== null || link.state === "connecting");
  const transient = link.state === "connecting" || link.state === "waking";
  const showBanner = useSettled(linkDown, transient ? 1500 : 0) || (linkDown && !transient);

  const open = async (id: string, isOpen: boolean) => {
    setPicker(false);
    setTab("session");
    // Show the session at once. A closed one takes a moment to start again on the Mac.
    setActiveId(id);
    if (isOpen) return;
    try {
      const s = await sessions.reopen(id);
      setList((p) => reconciler.upsert(p ?? [], s));
    } catch (e) {
      setError(String(e));
    }
  };

  const create = async (how: NewKind = { kind: "agent" }, cwd?: string) => {
    setPicker(false);
    setCreating(false);
    setTab("session");
    try {
      const s = await (how.kind === "engine"
        ? sessions.createEngine(how.engine, cwd)
        : how.kind === "custom"
          ? sessions.createCustom(how.agent, cwd)
        : how.kind === "worktree"
          ? sessions.createWorktree(cwd)
          : sessions.createAgent(cwd));
      setList((p) => reconciler.upsert(p ?? [], s));
      setActiveId(s.id);
      setView(s.shell ? "terminal" : "chat");
    } catch (e) {
      setError(String(e));
    }
  };
  // "Open a project folder instead" on a tab that would start in home.
  const createRef = useRef(create);
  createRef.current = create;
  useEffect(() => {
    const open = (e: Event) => void createRef.current({ kind: "agent" }, (e as CustomEvent<string>).detail);
    window.addEventListener(NEW_TAB_EVENT, open);
    return () => window.removeEventListener(NEW_TAB_EVENT, open);
  }, []);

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
    reconciler.forget(id);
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
      {(tab === "session" || tab === "browser") && <header className="flex h-14 shrink-0 items-center gap-1 border-b border-line bg-canvas/95 pr-2 pl-4 backdrop-blur">
        <button
          type="button"
          onClick={() => setPicker(true)}
          aria-label="Choose a session"
          data-testid="phone-session-picker"
          className="flex min-w-0 flex-1 flex-col items-start rounded-xl py-1 pr-2 text-left active:opacity-70"
        >
          <span className="flex max-w-full items-center gap-1.5">
            <span className="truncate text-[length:calc(16px*var(--cs-text,1))] font-semibold tracking-tight">{active?.title ?? "Sessions"}</span>
            <ChevronDown size={15} strokeWidth={2} className="shrink-0 text-subtle" />
          </span>
          <span className="flex min-w-0 items-center gap-1.5 text-[length:calc(12px*var(--cs-text,1))] text-dim">
            <StatusDot status={active?.status} linkState={link.state} />
            <span className="truncate">{describe(link, macName).short}</span>
          </span>
        </button>
        {active && <IconButton testid="active-more" label="Session actions" onClick={() => setActing({ id: active.id, title: active.title, step: "menu" })}><MoreHorizontal size={20} strokeWidth={1.9} /></IconButton>}
        <IconButton label="New session" filled onClick={() => setCreating(true)}><Plus size={19} strokeWidth={2} /></IconButton>
      </header>}

      {showBanner && <LinkBanner link={link} macName={macName} onRetry={retry} />}

      {testStarted && (
        <button
          type="button"
          data-testid="phone-test-started"
          onClick={() => {
            setTab("browser");
          }}
          className="flex items-center gap-2.5 border-b border-line bg-accent-soft px-4 py-2.5 text-left text-[length:calc(13px*var(--cs-text,1))]"
        >
          <span className="size-2 shrink-0 rounded-full bg-accent cs-pulse" />
          <span className="min-w-0 flex-1 truncate">
            Running test <span className="font-medium">{testStarted}</span>
          </span>
          <span className="shrink-0 font-medium">Watch</span>
        </button>
      )}

      {notice && (
        <div className="flex items-center gap-2 border-b border-line bg-canvas px-4 py-2 text-[length:calc(13px*var(--cs-text,1))] text-dim">
          <span className="min-w-0 flex-1">{notice}</span>
          <button type="button" aria-label="Dismiss" onClick={() => setNotice(null)} className="grid size-7 place-items-center rounded-md active:bg-raised">
            <X size={14} strokeWidth={2} />
          </button>
        </div>
      )}

      {/* While the link is down, the link banner says why; raw errors would repeat it. */}
      {error && link.state === "connected" && <p className="border-b border-line px-4 py-2 text-[length:calc(13px*var(--cs-text,1))] text-danger">{error}</p>}

      {tab === "session" && active && (
        <div className="shrink-0 border-b border-line bg-canvas px-4 py-2">
          <div role="radiogroup" aria-label="Session view" className="flex gap-1 rounded-xl bg-raised p-1">
            {(
              [
                ["chat", "Chat", MessageSquare],
                ["terminal", "Terminal", SquareTerminal],
                ["files", "Files", FileCode2],
              ] as const
            ).filter(([id]) => viewsFor(active).includes(id)).map(([id, label, Icon]) => {
              const on = shownView === id;
              return (
                <button
                  key={id}
                  type="button"
                  role="radio"
                  aria-checked={on}
                  data-testid={`phone-view-${id}`}
                  onClick={() => setView(id)}
                  className={`relative flex flex-1 items-center justify-center gap-1.5 rounded-lg py-1.5 text-[length:calc(13px*var(--cs-text,1))] font-medium transition-colors ${
                    on ? "bg-surface text-fg shadow-sm" : "text-dim"
                  }`}
                >
                  <Icon size={14} strokeWidth={2} />
                  {label}
                </button>
              );
            })}
          </div>
        </div>
      )}

      <main className="relative min-h-0 flex-1">
        {tab === "projects" ? (
          <Suspense fallback={null}>
            <AppScreen id="projects" macName={macName} active={active} onBack={() => {}} onOpen={(id) => { setTab("apps"); setAppOpen(id); }} />
          </Suspense>
        ) : tab === "apps" ? (
          <Suspense fallback={null}>
            {appOpen ? (
              <AppScreen id={appOpen} macName={macName} active={active} onBack={() => setAppOpen(null)} onOpen={setAppOpen} />
            ) : (
              <div className="absolute inset-0 overflow-y-auto bg-canvas pt-3">
                <AppsHome onOpen={setAppOpen} />
              </div>
            )}
          </Suspense>
        ) : shownView === "files" && active && !watching ? (
          <div className="absolute inset-0">
            <Suspense fallback={null}>
              <FilesPanel session={active} layout="phone" />
            </Suspense>
          </div>
        ) : shownView === "terminal" && active && !watching ? (
          <div className="absolute inset-0">
            <Suspense fallback={null}>
              <PhoneTerminal session={active} />
            </Suspense>
          </div>
        ) : watching ? (
          <div className="absolute inset-0">
            <Microbrowser mode="phone" source={macRuns} suggestUrl={live.runs.at(-1)?.base_url} runs={live.runs} />
          </div>
        ) : active ? (
          <ChatView key={active.id} session={active} refresh={epoch} cached />
        ) : activeId ? (
          <Centered>
            <span className="flex items-center gap-2.5 text-[length:calc(14px*var(--cs-text,1))] text-dim">
              <span className="size-2 rounded-full bg-accent cs-pulse" aria-hidden="true" />
              Opening this session on your Mac…
            </span>
          </Centered>
        ) : list ? (
          <Centered>
            <span className="flex flex-col items-center gap-3">
              No sessions on {macName} yet.
              <button type="button" onClick={() => setCreating(true)} className="rounded-xl bg-ink px-4 py-2.5 font-medium text-ink-fg">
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

      <nav role="tablist" className="flex shrink-0 border-t border-line bg-surface/95 px-2 pt-1.5 pb-[calc(env(safe-area-inset-bottom)+0.375rem)] backdrop-blur">
        {(
          [
            ["session", "Sessions", MessageSquare],
            ["projects", "Projects", ListChecks],
            ["browser", "Browser", Globe],
            ["apps", "Apps", LayoutGrid],
          ] as const
        ).map(([id, label, Icon]) => {
          const on = tab === id;
          return (
            <button
              key={id}
              type="button"
              role="tab"
              data-testid={`phone-tab-${id}`}
              aria-selected={on}
              onClick={() => {
                // Apps again goes back to the grid.
                if (id === "apps" && tab === "apps") setAppOpen(null);
                setTab(id);
                track("tab_viewed", { tab: id });
              }}
              className="flex min-w-0 flex-1 flex-col items-center gap-1 py-1"
            >
              <span
                className={`relative grid h-7 w-14 max-w-full place-items-center rounded-full transition-colors ${
                  on ? "bg-accent-soft text-fg" : "text-subtle"
                }`}
              >
                <Icon size={20} strokeWidth={on ? 2.1 : 1.8} />
                {id === "browser" && running && <span aria-label="A test is running" className="absolute top-0 right-2 size-2 rounded-full bg-accent cs-pulse ring-2 ring-surface" />}
                {id === "session" && liveCount > 0 && (
                  <span
                    data-testid="phone-session-count"
                    aria-label={`${liveCount} active ${liveCount === 1 ? "session" : "sessions"}`}
                    className="absolute -top-1 right-0 grid min-w-4 place-items-center rounded-full bg-accent px-1 text-[length:calc(10px*var(--cs-text,1))] leading-4 font-semibold text-accent-fg tabular-nums ring-2 ring-surface"
                  >
                    {liveCount}
                  </span>
                )}
              </span>
              {/* The tabs share the width: the label grows with the text size up to 13px, then stays, so it never spills. */}
              <span
                className={`max-w-full truncate text-[length:min(calc(11px*var(--cs-text,1)),13px)] leading-none ${on ? "font-semibold text-fg" : "font-medium text-subtle"}`}
              >
                {label}
              </span>
            </button>
          );
        })}
      </nav>

      {picker && (
        <SessionPicker
          open={list}
          historyKey={`${HISTORY_KEY}.${props.mac?.id ?? "local"}`}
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
          onNew={() => {
            setPicker(false);
            setCreating(true);
          }}
          onMore={(id, title) => {
            setPicker(false);
            setActing({ id, title, step: "menu" });
          }}
        />
      )}

      {creating && (
        <Suspense fallback={null}>
          <PhoneNewSession
            open={list ?? []}
            onStart={(how, cwd) => void create(how, cwd)}
            onSchedule={() => {
              setCreating(false);
              setTab("apps");
              setAppOpen("schedule");
            }}
            onClose={() => setCreating(false)}
          />
        </Suspense>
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
  /** The sessions open on the Mac, as this phone last heard (kept on the phone). */
  open: SessionInfo[] | null;
  /** Where the last history is kept on this phone, per Mac. */
  historyKey: string;
  macs: Mac[];
  mac: Mac | null;
  onSwitchMac: (id: string) => void;
  onPairAnother: () => void;
  onClose: () => void;
  onOpen: (id: string, open: boolean) => void;
  onNew: () => void;
  onMore: (id: string, title: string) => void;
}): React.JSX.Element {
  // History reads every past conversation on the Mac, so it can take a while, or
  // fail while the link is down. Show what is known at once: the open sessions
  // this phone already has, and the history from last time.
  const [past, setPast] = useState(() => readJson<HistoryEntry[]>(props.historyKey));
  // Until the Mac answers, History's count isn't known: a spinner shows, not a 0
  // (or last time's count) that jumps when the answer comes.
  const [historyLoading, setHistoryLoading] = useState(true);
  useEffect(() => {
    let alive = true;
    setHistoryLoading(true);
    sessions.history().then(
      (fresh) => {
        if (!alive) return;
        setPast(fresh);
        setHistoryLoading(false);
        writeJson(props.historyKey, fresh);
      },
      // Unreachable: keep what is shown (the open sessions, last history).
      () => {
        if (!alive) return;
        setPast((p) => p ?? []);
        setHistoryLoading(false);
      },
    );
    return () => {
      alive = false;
    };
  }, [props.historyKey]);
  const entries: HistoryEntry[] | null =
    props.open === null
      ? past
      : [
          ...props.open.map((s): HistoryEntry => {
            const h = past?.find((e) => e.id === s.id);
            return { id: s.id, title: s.title, cwd: s.cwd, open: true, status: s.status, shell: s.shell, engine: s.engine ?? null, last_active: h?.last_active ?? null, preview: h?.preview ?? null };
          }),
          ...(past ?? []).filter((e) => !e.open),
        ];
  // Active: sessions open on the Mac now. History: sessions you closed, which reopen.
  const [which, setWhich] = useState<"active" | "history">("active");
  // History: a deep search inside past conversations, on the Mac.
  const [query, setQuery] = useState("");
  const search = useHistorySearch(which === "history" ? query : "");
  // Open shells are listed (their terminal shows read-only); closed shells aren't kept.
  const real = entries ?? [];
  const activeList = real.filter((e) => e.open);
  const historyList = real.filter((e) => !e.open);
  const shown = which === "active" ? activeList : historyList;
  // With nothing open, the list opens on history, where there is something to pick.
  const started = useRef(false);
  useEffect(() => {
    if (started.current || entries === null) return;
    started.current = true;
    if (activeList.length === 0 && historyList.length > 0) setWhich("history");
  }, [entries, activeList.length, historyList.length]);
  return (
    <div className="fixed inset-0 z-40 flex flex-col bg-black/40" onClick={props.onClose}>
      <div
        onClick={(e) => e.stopPropagation()}
        className="mt-auto flex max-h-[88vh] flex-col rounded-t-3xl bg-surface pb-[env(safe-area-inset-bottom)] shadow-pop"
      >
        <div className="mx-auto mt-2 h-1 w-10 shrink-0 rounded-full bg-line" aria-hidden="true" />
        <div className="flex items-start justify-between gap-3 px-5 pt-3 pb-3">
          <div className="flex min-w-0 flex-col gap-2">
            <h2 className="text-[length:calc(20px*var(--cs-text,1))] font-semibold tracking-tight">Sessions</h2>
            <SavingsChip />
          </div>
          <IconButton label="Close" onClick={props.onClose}>
            <X size={19} strokeWidth={1.9} />
          </IconButton>
        </div>
        {props.macs.length > 1 && (
          <div className="px-4 pb-2">
            <MacSwitcher macs={props.macs} current={props.mac?.id ?? null} onSwitch={props.onSwitchMac} />
          </div>
        )}
        <div className="px-4 pb-3">
          <div role="tablist" aria-label="Sessions" className="flex gap-1 rounded-xl bg-raised p-1">
            {(
              [
                ["active", "Active", entries === null ? null : activeList.length],
                ["history", "History", historyLoading ? null : historyList.length],
              ] as const
            ).map(([id, label, count]) => (
              <button
                key={id}
                type="button"
                role="tab"
                aria-selected={which === id}
                data-testid={`sessions-tab-${id}`}
                onClick={() => setWhich(id)}
                className={`flex-1 rounded-lg px-3 py-2 text-[length:calc(13.5px*var(--cs-text,1))] font-medium transition-colors ${
                  which === id ? "bg-surface text-fg shadow-sm" : "text-dim"
                }`}
              >
                {label} ·{" "}
                {count === null ? (
                  <Loader2
                    size={13}
                    strokeWidth={2.2}
                    data-testid={`sessions-tab-${id}-loading`}
                    role="img"
                    aria-label="Loading"
                    className="inline-block -mt-0.5 animate-spin align-middle text-subtle motion-reduce:animate-none"
                  />
                ) : (
                  count
                )}
              </button>
            ))}
          </div>
        </div>
        {which === "history" && (
          <div className="px-4 pb-2">
            <div className="flex h-11 items-center gap-2 rounded-xl border border-line bg-canvas pl-3 focus-within:border-accent">
              <Search size={16} strokeWidth={1.8} className="shrink-0 text-subtle" />
              <input
                data-testid="phone-history-search"
                type="text"
                enterKeyHint="search"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder="Search inside past chats"
                aria-label="Search inside past sessions"
                autoCapitalize="off"
                autoCorrect="off"
                spellCheck={false}
                className="min-w-0 flex-1 bg-transparent text-[length:calc(15.5px*var(--cs-text,1))] text-fg outline-none placeholder:text-subtle"
              />
              {query && (
                <button type="button" aria-label="Clear search" data-testid="phone-history-search-clear" onClick={() => setQuery("")} className="grid size-10 place-items-center text-subtle">
                  <X size={16} strokeWidth={2} />
                </button>
              )}
            </div>
          </div>
        )}
        <div role="tabpanel" className="min-h-0 flex-1 overflow-y-auto px-3 pb-2">
          {which === "history" && query.trim() ? (
            <HistoryResults query={query} {...search} phone onOpen={(id) => props.onOpen(id, false)} />
          ) : (
          <>
          {(entries === null || (which === "history" && historyLoading && shown.length === 0)) && (
            <div data-testid="sessions-loading" role="status" className="flex items-center justify-center gap-2 px-3 py-8 text-[length:calc(13px*var(--cs-text,1))] text-subtle">
              <Loader2 size={16} strokeWidth={2.2} className="animate-spin motion-reduce:animate-none" aria-hidden="true" />
              Loading sessions…
            </div>
          )}
          {entries !== null && shown.length === 0 && !(which === "history" && historyLoading) && (
            <p className="px-3 py-8 text-center text-[length:calc(13px*var(--cs-text,1))] leading-relaxed text-subtle">
              {which === "active"
                ? "Nothing is open on your Mac. Start a session, or open one from History."
                : "No earlier sessions yet. Sessions you close appear here, ready to reopen."}
            </p>
          )}
          {shown.map((e) => (
            <SessionRow
              key={e.id}
              entry={e}
              spinner
              onOpen={() => props.onOpen(e.id, e.open)}
              onMore={e.open ? () => props.onMore(e.id, e.title) : undefined}
            />
          ))}
          </>
          )}
        </div>
        <div className="flex flex-col gap-1 border-t border-line px-4 pt-3 pb-2">
          <button
            type="button"
            onClick={props.onNew}
            className="flex items-center justify-center gap-2 rounded-2xl bg-ink py-3.5 text-[length:calc(15px*var(--cs-text,1))] font-semibold text-ink-fg active:opacity-90"
          >
            <Plus size={18} strokeWidth={2.2} /> New session
          </button>
        </div>
      </div>
    </div>
  );
}

/** The Macs this phone is paired with; one is talked to at a time. */
function MacSwitcher(props: { macs: Mac[]; current: string | null; onSwitch: (id: string) => void }): React.JSX.Element {
  return (
    <div data-testid="mac-switcher" className="w-full">
      <p className="pb-1.5 text-[length:calc(11.5px*var(--cs-text,1))] font-medium tracking-wide text-subtle uppercase">Mac</p>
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
              className="flex items-center gap-2.5 border-b border-line px-3 py-2.5 text-left text-[length:calc(14.5px*var(--cs-text,1))] last:border-b-0 active:bg-raised"
            >
              <Laptop size={16} strokeWidth={1.8} className={on ? "text-accent-ink" : "text-subtle"} />
              <span className={`min-w-0 flex-1 truncate ${on ? "font-semibold" : ""}`}>{m.name}</span>
              {on && <Check size={16} strokeWidth={2.2} className="text-accent-ink" />}
            </button>
          );
        })}
      </div>
    </div>
  );
}

function LinkIcon({ state }: { state: LinkState }): React.JSX.Element {
  if (state === "connecting" || state === "waking") return <span className="size-2 shrink-0 rounded-full bg-accent cs-pulse" />;
  return state === "app_closed" ? (
    <AppWindow size={16} strokeWidth={1.8} className="shrink-0 text-accent-ink" />
  ) : (
    <Laptop size={16} strokeWidth={1.8} className="shrink-0 text-accent-ink" />
  );
}

/** A slim strip above the chat while the link is down. */
function LinkBanner({ link, macName, onRetry }: { link: Link; macName: string; onRetry: () => void }): React.JSX.Element {
  const d = describe(link, macName);
  const settled = link.state === "app_closed" || link.state === "offline";
  return (
    <div data-testid="link-banner" className="flex items-center gap-2.5 border-b border-line bg-accent-soft px-4 py-2.5 text-[length:calc(13px*var(--cs-text,1))] text-fg">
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
          <AppWindow size={28} strokeWidth={1.6} className="text-accent-ink" />
        ) : link.state === "waking" ? (
          <span className="size-3 rounded-full bg-accent cs-pulse" />
        ) : (
          <Laptop size={28} strokeWidth={1.6} className="text-accent-ink" />
        )}
      </div>
      <div>
        <p className="text-[length:calc(18px*var(--cs-text,1))] font-semibold text-balance">{d.title}</p>
        <p className="mt-1.5 text-[length:calc(14px*var(--cs-text,1))] leading-relaxed text-dim">{d.detail}</p>
      </div>
      {link.state !== "waking" && (
        <button type="button" onClick={onRetry} className="flex items-center gap-2 rounded-xl border border-line-strong px-4 py-2.5 text-[length:calc(14px*var(--cs-text,1))] font-medium">
          <RotateCw size={15} strokeWidth={2} /> Try now
        </button>
      )}
      {link.state !== "waking" && (
        <p className="flex items-center gap-1.5 text-[length:calc(12px*var(--cs-text,1))] text-subtle">
          <span className="size-1.5 rounded-full bg-subtle cs-pulse" /> Checking again every few seconds
        </p>
      )}
      {(link.state === "offline" || link.state === "app_closed") && (
        <button type="button" onClick={props.onPairAgain} className="text-[length:calc(13px*var(--cs-text,1))] font-medium text-dim underline underline-offset-2">
          Commonshell is open but this won't connect? Pair again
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
            <p className="truncate px-3 pt-1 pb-2 text-[length:calc(13px*var(--cs-text,1))] text-subtle">{props.title}</p>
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
            <label htmlFor="rename-session" className="text-[length:calc(15px*var(--cs-text,1))] font-semibold">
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
              className="rounded-xl border border-line bg-canvas px-3.5 py-3 text-[length:calc(15px*var(--cs-text,1))] text-fg outline-none focus:border-accent"
            />
            <p className="text-[length:calc(12.5px*var(--cs-text,1))] text-dim">Your name stays; automatic naming won't change it.</p>
            <div className="flex gap-2">
              <button type="button" onClick={props.onCancel} className="flex-1 rounded-xl border border-line-strong py-3 text-[length:calc(15px*var(--cs-text,1))] font-medium">
                Cancel
              </button>
              <button
                type="submit"
                data-testid="rename-save"
                disabled={!name.trim()}
                className="flex-1 rounded-xl bg-ink py-3 text-[length:calc(15px*var(--cs-text,1))] font-medium text-ink-fg disabled:opacity-40"
              >
                Save
              </button>
            </div>
          </form>
        )}
        {props.step === "close" && (
          <div className="flex flex-col gap-3 p-2">
            <p className="text-[length:calc(15px*var(--cs-text,1))] font-semibold">Close “{props.title}”?</p>
            <p className="text-[length:calc(13.5px*var(--cs-text,1))] leading-relaxed text-dim">
              Claude stops in this session on your Mac. You can reopen it from Sessions; the conversation is kept.
            </p>
            <div className="flex gap-2">
              <button type="button" onClick={props.onCancel} className="flex-1 rounded-xl border border-line-strong py-3 text-[length:calc(15px*var(--cs-text,1))] font-medium">
                Cancel
              </button>
              <button
                type="button"
                data-testid="close-confirm"
                onClick={props.onClose}
                className="flex-1 rounded-xl bg-danger py-3 text-[length:calc(15px*var(--cs-text,1))] font-medium text-white"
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
      className={`flex items-center gap-3 rounded-xl px-3 py-3.5 text-left text-[length:calc(15px*var(--cs-text,1))] font-medium active:bg-raised ${
        props.danger ? "text-danger" : props.muted ? "justify-center text-dim" : "text-fg"
      }`}
    >
      {props.icon}
      {props.label}
    </button>
  );
}
