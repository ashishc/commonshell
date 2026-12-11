import {
  ArrowLeft,
  ArrowRight,
  Check,
  ChevronDown,
  ChevronUp,
  CircleDashed,
  Camera,
  Globe,
  Keyboard,
  Loader2,
  Maximize2,
  Minimize2,
  Minus,
  Plus,
  PanelRight,
  PictureInPicture2,
  RotateCw,
  Square,
  Video,
  X,
} from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { keys } from "../format";

// The microbrowser: one desktop browser, shared by the user (who uses it
// like any browser, full screen) and Claude (whose .side tests run in it with
// `cs test --shared-browser`). Test progress still streams to the app
// (src-tauri/src/microbrowser.rs), which opens the picture-in-picture window
// when a run starts, with the test's commands ticking along its bottom.

type StepState = "pending" | "running" | "ok" | "fail";
type LiveStep = { index: number; command: string; target: string; value: string; state: StepState; error?: string | null; ms?: number };
export type LiveRun = {
  run_id: string;
  name: string;
  base_url: string;
  steps: LiveStep[];
  frame: string | null;
  url: string;
  done: boolean;
  passed: boolean | null;
};

export type LiveEvent =
  | { type: "run_start"; run_id: string; name: string; base_url: string; steps: Omit<LiveStep, "state">[]; popped?: boolean }
  | { type: "step"; run_id: string; index: number; state: StepState; error?: string | null; ms?: number }
  | { type: "frame"; run_id: string; png: string; url: string }
  | { type: "run_end"; run_id: string; passed: boolean; final_url: string }
  | { type: "saved"; ok: boolean }
  | { type: "resync" }
  | { type: "browse"; state: BrowseState };

/** The shared browser (cs_core::webtest::browse), as the Mac reports it. */
export type BrowseState = {
  open: boolean;
  url?: string;
  title?: string;
  /** The last click landed on a field. */
  editable?: boolean;
  steps?: { command: string; target: string; value: string }[];
  /** The page's size in CSS pixels. */
  viewport?: [number, number];
  /** A JPEG of the page, as a data URL. */
  frame?: string;
  saved?: string;
  /** Seconds since recording started, while recording video. */
  recording?: number | null;
  /** The screenshot or video just saved (on the Mac). */
  captured?: { kind: "screenshot" | "video"; path: string };
  /** Its tabs, in the order they opened; `active` is the one showing. */
  tabs?: BrowserTab[];
};

export type BrowserTab = { id: string; title: string; url: string; active: boolean };

function clock(seconds: number): string {
  const s = Math.floor(seconds);
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

/** "Saved" for a screenshot or video, with a way to find it (on the Mac). */
function CaptureNotice(props: { captured: NonNullable<BrowseState["captured"]>; phone: boolean; onDismiss: () => void }): React.JSX.Element {
  const name = props.captured.path.split("/").pop();
  const reveal = () =>
    void import("@tauri-apps/plugin-opener").then(({ revealItemInDir }) => revealItemInDir(props.captured.path)).catch(() => {});
  return (
    <div data-testid="mb-captured" className="flex min-w-0 items-center gap-2 rounded-lg bg-[color-mix(in_srgb,var(--ok)_12%,transparent)] px-3 py-1.5 text-[length:calc(11.5px*var(--cs-text,1))]">
      {props.captured.kind === "video" ? <Video size={13} className="shrink-0 text-ok" /> : <Camera size={13} className="shrink-0 text-ok" />}
      <span className="min-w-0 flex-1 truncate" title={props.captured.path}>
        {props.phone ? "Saved on your Mac: " : "Saved "}
        <span className="font-medium">{name}</span>
      </span>
      {!props.phone && (
        <button type="button" onClick={reveal} className="shrink-0 font-medium text-fg hover:underline">
          Show in Finder
        </button>
      )}
      <button type="button" aria-label="Dismiss" onClick={props.onDismiss} className="grid size-5 shrink-0 place-items-center rounded text-dim hover:text-fg">
        <X size={12} strokeWidth={2} />
      </button>
    </div>
  );
}

/** The Mac's microbrowser, from this app or (on a phone) over the link. */
export type RunSource = {
  /** The current batch so far, for a view that opens mid-run. */
  replay: () => Promise<LiveEvent[]>;
  /** Drive the hands-on browser (see BrowseState). */
  browse: (args: Record<string, unknown>) => Promise<BrowseState>;
};

async function invokeReplay(): Promise<LiveEvent[]> {
  const { invoke } = await import("@tauri-apps/api/core");
  return (await invoke<{ events: LiveEvent[] }>("microbrowser_replay")).events;
}

const localSource: RunSource = {
  replay: invokeReplay,
  browse: async (args) => {
    const { invoke } = await import("@tauri-apps/api/core");
    return invoke<BrowseState>("microbrowser_browse", { args });
  },
};

/** Whether the shared browser is open, for the title bar's in-use light. Asks
 * every few seconds while the window shows (`status` is instant: no frame). */
export function useBrowserOpen(source: RunSource = localSource): boolean {
  const [open, setOpen] = useState(false);
  useEffect(() => {
    let alive = true;
    const check = () => {
      if (document.visibilityState !== "visible") return;
      source.browse({ action: "status" }).then(
        (s) => alive && setOpen(s.open),
        () => alive && setOpen(false),
      );
    };
    check();
    const timer = setInterval(check, 3000);
    document.addEventListener("visibilitychange", check);
    return () => {
      alive = false;
      clearInterval(timer);
      document.removeEventListener("visibilitychange", check);
    };
    // The source is fixed for the app's life.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  return open;
}

/** Follow live runs. One `cs test` can run several tests; they are kept
 * together as a batch until it reports "saved". `onStart` fires per test.
 * `resync` reloads the current batch (after a reconnect). */
export function useLiveRun(
  onStart?: (popped: boolean) => void,
  source: RunSource = localSource,
): { runs: LiveRun[]; savedTick: number; resync: () => void } {
  const [runs, setRuns] = useState<LiveRun[]>([]);
  const [savedTick, setSavedTick] = useState(0);
  const batchDone = useRef(true);
  const resyncRef = useRef<() => void>(() => {});
  useEffect(() => {
    let off: (() => void) | undefined;
    let alive = true;
    const update = (id: string, f: (r: LiveRun) => LiveRun) => setRuns((rs) => rs.map((r) => (r.run_id === id ? f(r) : r)));
    const apply = (e: LiveEvent, live: boolean) => {
      switch (e.type) {
        case "resync":
          resyncRef.current();
          return;
        case "saved":
          batchDone.current = true;
          setSavedTick((t) => t + 1);
          return;
        case "run_start": {
          const run: LiveRun = {
            run_id: e.run_id,
            name: e.name,
            base_url: e.base_url,
            steps: e.steps.map((s) => ({ ...s, state: "pending" })),
            frame: null,
            url: e.base_url,
            done: false,
            passed: null,
          };
          const fresh = batchDone.current;
          batchDone.current = false;
          setRuns((rs) => {
            // Seen already (a replay overlapping live events): start it over in place.
            if (rs.some((r) => r.run_id === run.run_id)) return rs.map((r) => (r.run_id === run.run_id ? run : r));
            return fresh ? [run] : [...rs, run];
          });
          if (live) onStart?.(e.popped ?? false);
          return;
        }
        case "step":
          return update(e.run_id, (r) => ({
            ...r,
            steps: r.steps.map((s) => (s.index === e.index ? { ...s, state: e.state, error: e.error, ms: e.ms } : s)),
          }));
        case "frame":
          return update(e.run_id, (r) => ({ ...r, frame: `data:image/png;base64,${e.png}`, url: e.url || r.url }));
        case "run_end":
          return update(e.run_id, (r) => ({ ...r, done: true, passed: e.passed, url: e.final_url || r.url }));
      }
    };
    resyncRef.current = () => {
      source.replay().then(
        (events) => {
          if (!alive || events.length === 0) return;
          batchDone.current = true;
          setRuns([]);
          events.forEach((e) => apply(e, false));
        },
        () => {}, // nothing to catch up on (or the Mac is away); live events still arrive
      );
    };
    void import("@tauri-apps/api/event").then(({ listen }) =>
      listen<LiveEvent>("microbrowser", ({ payload }) => apply(payload, true))
        .then((u) => (alive ? (off = u) : u()))
        .then(() => alive && resyncRef.current()),
    );
    return () => {
      alive = false;
      off?.();
    };
    // onStart and source are read when an event arrives; re-subscribing would drop events.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  const resync = useCallback(() => resyncRef.current(), []);
  return { runs, savedTick, resync };
}

function hostOf(url: string): string {
  try {
    const u = new URL(url);
    return u.host + (u.pathname === "/" ? "" : u.pathname);
  } catch {
    return url;
  }
}

/** Height of the Device's address bar. */
const DEVICE_BAR = 34;

/** The browser in a window frame; `children` is the page (or `empty`). It
 * fills its area as far as the page's shape allows (the area is positioned). */
function Device(props: {
  url: string;
  empty?: React.ReactNode;
  /** Width / height of the page, when known. */
  aspect?: number;
  busy?: boolean;
  children?: React.ReactNode;
}): React.JSX.Element {
  const area = useRef<HTMLDivElement>(null);
  const [room, setRoom] = useState<{ w: number; h: number } | null>(null);
  useEffect(() => {
    const el = area.current;
    if (!el) return;
    const observer = new ResizeObserver(() => setRoom({ w: el.clientWidth, h: el.clientHeight }));
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  const aspect = props.aspect ?? 1280 / 800;
  const width = room ? Math.max(40, Math.min(room.w, (room.h - DEVICE_BAR) * aspect)) : undefined;
  return (
    <div ref={area} className="absolute inset-0 flex items-start justify-center">
    <div
      data-testid="mb-device"
      style={{ width: width ?? "100%" }}
      className="flex flex-col overflow-hidden rounded-xl bg-[#0f1211] shadow-card ring-1 ring-line-strong"
    >
      <div className="flex items-center gap-2 px-2.5 py-1.5">
        <span className="flex gap-1">
          <span className="size-2 rounded-full bg-[#ff5f57]" />
          <span className="size-2 rounded-full bg-[#febc2e]" />
          <span className="size-2 rounded-full bg-[#28c840]" />
        </span>
        <div className="flex min-w-0 flex-1 items-center gap-1.5 rounded-full border border-line bg-canvas px-3 py-1 text-[length:calc(11.5px*var(--cs-text,1))] text-dim">
          <Globe size={12} strokeWidth={1.8} className="shrink-0 text-subtle" />
          <span data-testid="mb-url" className="min-w-0 truncate font-mono">
            {props.url ? hostOf(props.url) : "about:blank"}
          </span>
          {props.busy && <Loader2 size={12} className="ml-auto shrink-0 animate-spin text-subtle" />}
        </div>
      </div>
      <div className="relative overflow-hidden bg-white" style={{ aspectRatio: String(aspect) }}>
        {props.children ?? (
          <div className="absolute inset-0 flex flex-col items-center overflow-y-auto bg-canvas p-3 text-center">
            <div className="my-auto">{props.empty}</div>
          </div>
        )}
      </div>
    </div>
    </div>
  );
}

/** Page sizes to try a site at, in CSS pixels. */
const PAGE_SIZES = [
  { label: "Desktop", w: 1280, h: 800 },
  { label: "Laptop", w: 1440, h: 900 },
  { label: "Tablet", w: 768, h: 1024 },
  { label: "Phone", w: 390, h: 844 },
] as const;
const SIZE_KEY = "cs.microbrowser.size";
const RECENT_KEY = "cs.microbrowser.recent";

function readRecent(): string[] {
  try {
    const v = JSON.parse(localStorage.getItem(RECENT_KEY) ?? "[]") as unknown;
    return Array.isArray(v) ? v.filter((u): u is string => typeof u === "string").slice(0, 5) : [];
  } catch {
    return [];
  }
}

function readSize(): { w: number; h: number } {
  try {
    const v = JSON.parse(localStorage.getItem(SIZE_KEY) ?? "null") as { w: number; h: number } | null;
    if (v && Number.isFinite(v.w) && Number.isFinite(v.h)) return v;
  } catch {
    // unreadable or no storage
  }
  return { w: 1280, h: 800 };
}

/** The command panel: shown or hidden, and how tall. */
const COMMANDS_KEY = "cs.microbrowser.commands";
const COMMANDS_MIN = 80;

function readCommands(): { hidden: boolean; height: number } {
  try {
    const v = JSON.parse(localStorage.getItem(COMMANDS_KEY) ?? "null") as { hidden: boolean; height: number } | null;
    if (v && typeof v.hidden === "boolean" && Number.isFinite(v.height)) return v;
  } catch {
    // unreadable or no storage
  }
  return { hidden: false, height: 220 };
}

function saveLocal(key: string, value: unknown): void {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    // not remembered this time
  }
}

function StepIcon({ state }: { state: StepState }): React.JSX.Element {
  switch (state) {
    case "running":
      return <Loader2 size={14} strokeWidth={2} className="shrink-0 animate-spin text-accent-ink" />;
    case "ok":
      return <Check size={14} strokeWidth={2.4} className="shrink-0 text-ok" />;
    case "fail":
      return <X size={14} strokeWidth={2.4} className="shrink-0 text-danger" />;
    default:
      return <CircleDashed size={14} strokeWidth={1.6} className="shrink-0 text-subtle" />;
  }
}

function StepList({ steps, testid = "mb-steps" }: { steps: LiveStep[]; testid?: string }): React.JSX.Element {
  return (
    <ol data-testid={testid} className="flex flex-col">
      {steps.map((s) => (
        <li key={s.index} data-state={s.state} className="flex flex-col gap-0.5 border-b border-line px-1 py-1.5 last:border-0">
          <div className="flex items-center gap-2 text-[length:calc(12px*var(--cs-text,1))]">
            <StepIcon state={s.state} />
            <span className={`shrink-0 font-medium ${s.state === "pending" ? "text-subtle" : "text-fg"}`}>{s.command}</span>
            <span className="min-w-0 flex-1 truncate font-mono text-[length:calc(11px*var(--cs-text,1))] text-subtle" title={s.target}>
              {s.target}
              {s.value ? ` · ${s.value}` : ""}
            </span>
            {s.ms !== undefined && <span className="shrink-0 text-[length:calc(10.5px*var(--cs-text,1))] text-subtle tabular-nums">{s.ms} ms</span>}
          </div>
          {s.error && <p className="pl-[22px] text-[length:calc(11.5px*var(--cs-text,1))] leading-snug text-danger">{s.error}</p>}
        </li>
      ))}
    </ol>
  );
}

/** The shared browser's tabs: pick one, close one, or open another. */
function TabStrip(props: { tabs: BrowserTab[]; act: Act; onNew: () => void }): React.JSX.Element {
  return (
    <div role="tablist" data-testid="mb-tabs" className="flex min-w-0 items-center gap-1 overflow-x-auto overflow-y-hidden cs-no-scrollbar">
      {props.tabs.map((t, i) => (
        <div
          key={t.id}
          role="tab"
          aria-selected={t.active}
          data-testid={`mb-tab-${i}`}
          title={t.url || "New tab"}
          onClick={() => !t.active && void props.act({ action: "tab_switch", id: t.id })}
          className={`group flex h-7 max-w-44 min-w-20 shrink-0 cursor-default items-center gap-1 rounded-md pr-0.5 pl-2.5 text-[length:calc(11.5px*var(--cs-text,1))] ${
            t.active ? "bg-canvas text-fg ring-1 ring-line" : "text-dim hover:bg-raised hover:text-fg"
          }`}
        >
          <span className="min-w-0 flex-1 truncate">{t.title || hostOf(t.url) || "New tab"}</span>
          <button
            type="button"
            data-testid={`mb-tab-close-${i}`}
            aria-label={`Close ${t.title || "tab"}`}
            title={props.tabs.length === 1 ? "Close tab (closes the browser)" : "Close tab"}
            onClick={(e) => {
              e.stopPropagation();
              void props.act({ action: "tab_close", id: t.id });
            }}
            className={`grid size-5 shrink-0 place-items-center rounded text-subtle hover:bg-raised hover:text-fg ${
              t.active ? "" : "opacity-0 group-hover:opacity-100"
            }`}
          >
            <X size={11} strokeWidth={2} />
          </button>
        </div>
      ))}
      <button
        type="button"
        data-testid="mb-tab-new"
        title="New tab"
        aria-label="New tab"
        onClick={props.onNew}
        className="grid size-7 shrink-0 place-items-center rounded-md text-dim hover:bg-raised hover:text-fg"
      >
        <Plus size={14} strokeWidth={2} />
      </button>
    </div>
  );
}

/** The commands of the tests Claude is running (or just ran), as they tick. */
function RunSteps({ runs }: { runs: LiveRun[] }): React.JSX.Element {
  const list = useRef<HTMLDivElement>(null);
  const running = runs.flatMap((r) => r.steps.filter((s) => s.state === "running" || s.state === "fail").map((s) => `${r.run_id}:${s.index}:${s.state}`)).at(-1);
  // Keep the command running now in sight, or the one that failed.
  useEffect(() => {
    const step = list.current?.querySelector<HTMLElement>('[data-state="running"], [data-state="fail"]');
    const box = step?.closest<HTMLElement>('[data-testid="mb-commands"]');
    if (!step || !box) return;
    // Scroll the commands list only. scrollIntoView also scrolls the window's hidden
    // overflow, which pushes its title bar and address bar out of sight.
    const s = step.getBoundingClientRect();
    const b = box.getBoundingClientRect();
    if (s.top < b.top) box.scrollTop -= b.top - s.top;
    else if (s.bottom > b.bottom) box.scrollTop += s.bottom - b.bottom;
  }, [running]);
  return (
    <div ref={list} data-testid="mb-run" className="flex flex-col gap-2">
      {runs.map((r) => {
        const finished = r.steps.filter((s) => s.state === "ok" || s.state === "fail").length;
        const status = !r.done ? "Running" : r.passed ? "Passed" : "Failed";
        return (
          <div key={r.run_id} className="flex flex-col gap-1">
            <div className="flex items-center gap-2 text-[length:calc(11.5px*var(--cs-text,1))]">
              <span className="min-w-0 flex-1 truncate font-medium text-fg" title={r.name}>
                {r.name}
              </span>
              <span className="shrink-0 text-subtle tabular-nums">
                {finished}/{r.steps.length}
              </span>
              <span
                data-testid="mb-run-status"
                className={`shrink-0 rounded px-1.5 py-0.5 text-[length:calc(10.5px*var(--cs-text,1))] font-semibold ${
                  !r.done ? "bg-accent-soft text-accent-ink" : r.passed ? "bg-ok/15 text-ok" : "bg-danger-soft text-danger"
                }`}
              >
                {status}
              </span>
            </div>
            <StepList steps={r.steps} testid="mb-run-steps" />
          </div>
        );
      })}
    </div>
  );
}

type Act = (args: Record<string, unknown>, opts?: { idleOnly?: boolean }) => Promise<BrowseState | null>;

/** Keys that go to the page as key presses (the rest arrive as text). */
const PAGE_KEYS = new Set([
  "Enter", "Tab", "Backspace", "Delete", "Escape", "ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End", "PageUp", "PageDown",
]);

/** The shared browser itself: the page as a live picture that takes the
 * mouse, the wheel and the keyboard (through a hidden text box, so typing,
 * accents and paste work), or taps and drags on a touch screen. */
function BrowserScreen(props: {
  state: BrowseState;
  act: Act;
  touch: boolean;
  onShortcut: (s: "address" | "fullscreen") => void;
  /** Set to the hidden text box, so the keyboard button under the page can focus it. */
  keyboard?: React.RefObject<HTMLTextAreaElement | null>;
}): React.JSX.Element {
  const { act } = props;
  const img = useRef<HTMLImageElement>(null);
  const sink = useRef<HTMLTextAreaElement>(null);
  const [focused, setFocused] = useState(false);
  /** A tap on a touch screen landed in a field: phones open the keyboard only from a
   * direct tap, not after the round trip to the Mac, so a button asks for one. */
  const [typeHere, setTypeHere] = useState(false);
  const pressed = useRef(false);
  const lastMove = useRef(0);
  const typed = useRef<{ text: string; timer: number | null }>({ text: "", timer: null });
  const composing = useRef(false);
  const [ripple, setRipple] = useState<{ x: number; y: number; key: number } | null>(null);
  const viewportWidth = props.state.viewport?.[0];
  const box = useRef<HTMLDivElement>(null);
  // Touch: pinch to zoom the picture, drag to pan it (or scroll the page when
  // not zoomed), tap to click. A tap lands where it looks, zoomed or not.
  const [zoom, setZoom] = useState({ s: 1, tx: 0, ty: 0 });
  const zoomRef = useRef(zoom);
  zoomRef.current = zoom;
  const touches = useRef(new Map<number, { x: number; y: number }>());
  const gesture = useRef<{
    start: { x: number; y: number };
    zoom: { s: number; tx: number; ty: number };
    pinch: { d: number; mx: number; my: number } | null;
    moved: boolean;
    pinched: boolean;
  } | null>(null);

  /** Keep the zoomed picture covering the frame. */
  const clampZoom = (z: { s: number; tx: number; ty: number }) => {
    const r = box.current?.getBoundingClientRect();
    const w = r?.width ?? 0;
    const h = r?.height ?? 0;
    const s = Math.min(5, Math.max(1, z.s));
    return { s, tx: Math.min(0, Math.max(w - w * s, z.tx)), ty: Math.min(0, Math.max(h - h * s, z.ty)) };
  };
  const local = (e: { clientX: number; clientY: number }) => {
    const r = box.current?.getBoundingClientRect();
    return { x: e.clientX - (r?.left ?? 0), y: e.clientY - (r?.top ?? 0) };
  };
  const onTouchDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!(props.touch || e.pointerType === "touch")) return;
    try {
      e.currentTarget.setPointerCapture(e.pointerId);
    } catch {
      // not a live pointer; the gesture still works without capture
    }
    touches.current.set(e.pointerId, local(e));
    const pts = [...touches.current.values()];
    if (pts.length === 1) {
      gesture.current = { start: pts[0], zoom: zoomRef.current, pinch: null, moved: false, pinched: false };
    } else if (pts.length === 2 && gesture.current) {
      const [a, b] = pts;
      gesture.current.zoom = zoomRef.current;
      gesture.current.pinch = { d: Math.hypot(a.x - b.x, a.y - b.y) || 1, mx: (a.x + b.x) / 2, my: (a.y + b.y) / 2 };
      gesture.current.pinched = true;
    }
  };
  const onTouchMove = (e: React.PointerEvent<HTMLDivElement>) => {
    const g = gesture.current;
    if (!g || !touches.current.has(e.pointerId)) return;
    touches.current.set(e.pointerId, local(e));
    const pts = [...touches.current.values()];
    if (pts.length >= 2 && g.pinch) {
      const [a, b] = pts;
      const d = Math.hypot(a.x - b.x, a.y - b.y);
      const mx = (a.x + b.x) / 2;
      const my = (a.y + b.y) / 2;
      const s = Math.min(5, Math.max(1, g.zoom.s * (d / g.pinch.d)));
      // Keep the spot under the fingers under the fingers.
      const px = (g.pinch.mx - g.zoom.tx) / g.zoom.s;
      const py = (g.pinch.my - g.zoom.ty) / g.zoom.s;
      setZoom(clampZoom({ s, tx: mx - px * s, ty: my - py * s }));
      return;
    }
    const p = pts[0];
    if (Math.hypot(p.x - g.start.x, p.y - g.start.y) > 8) g.moved = true;
    if (g.moved && g.zoom.s > 1 && !g.pinched) {
      setZoom(clampZoom({ s: g.zoom.s, tx: g.zoom.tx + p.x - g.start.x, ty: g.zoom.ty + p.y - g.start.y }));
    }
  };
  const onTouchUp = (e: React.PointerEvent<HTMLDivElement>) => {
    const g = gesture.current;
    if (!g || !touches.current.has(e.pointerId)) return;
    const end = local(e);
    touches.current.delete(e.pointerId);
    if (touches.current.size > 0) {
      // One finger left after a pinch: carry on from here, as a pan.
      const rest = [...touches.current.values()][0];
      gesture.current = { ...g, start: rest, zoom: zoomRef.current, pinch: null, moved: true };
      return;
    }
    gesture.current = null;
    if (g.pinched) return;
    const p = at(e);
    if (!g.moved) {
      setRipple({ x: p.x, y: p.y, key: Date.now() });
      void act({ action: "tap", x: p.x, y: p.y }).then((st) => {
        // A field: bring up the keyboard (on a phone, through the Tap to type button).
        if (!st?.editable) setTypeHere(false);
        else if (props.touch) setTypeHere(true);
        else sink.current?.focus();
      });
    } else if (g.zoom.s === 1) {
      // Not zoomed: a drag scrolls the page, like a phone.
      void act({ action: "wheel", x: p.x, y: p.y, dx: 0, dy: -(end.y - g.start.y) * p.scale });
    }
  };

  /** A point on the picture as fractions of the page, and page pixels per screen pixel. */
  const at = (e: { clientX: number; clientY: number }) => {
    const r = img.current?.getBoundingClientRect();
    if (!r || !r.width) return { x: 0.5, y: 0.5, scale: 1 };
    return { x: (e.clientX - r.left) / r.width, y: (e.clientY - r.top) / r.height, scale: (viewportWidth ?? r.width) / r.width };
  };

  const flushText = () => {
    const t = typed.current;
    if (t.timer !== null) window.clearTimeout(t.timer);
    t.timer = null;
    const text = t.text;
    t.text = "";
    if (text) void act({ action: "text", text });
  };
  const queueText = (text: string) => {
    const t = typed.current;
    t.text += text;
    if (t.timer !== null) window.clearTimeout(t.timer);
    t.timer = window.setTimeout(flushText, 40);
  };

  // The wheel scrolls the page, not the panel around it: needs a non-passive listener.
  useEffect(() => {
    const el = img.current;
    if (!el) return;
    const w = { dx: 0, dy: 0, x: 0.5, y: 0.5, timer: null as number | null };
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      const p = at(e);
      w.dx += e.deltaX * p.scale;
      w.dy += e.deltaY * p.scale;
      w.x = p.x;
      w.y = p.y;
      if (w.timer === null)
        w.timer = window.setTimeout(() => {
          w.timer = null;
          const { dx, dy, x, y } = w;
          w.dx = 0;
          w.dy = 0;
          void act({ action: "wheel", x, y, dx, dy });
        }, 50);
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
    // at() reads the image's current box; act is stable.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [act, viewportWidth]);

  return (
    <div
      ref={box}
      className={`absolute inset-0 touch-none overflow-hidden ${focused ? "ring-2 ring-inset ring-accent/70" : ""}`}
      onPointerDown={onTouchDown}
      onPointerMove={onTouchMove}
      onPointerUp={onTouchUp}
      onPointerCancel={onTouchUp}
    >
      <div
        className="absolute inset-0 origin-top-left"
        style={zoom.s > 1 ? { transform: `translate(${zoom.tx}px, ${zoom.ty}px) scale(${zoom.s})` } : undefined}
      >
        <img
          ref={img}
          data-testid="mb-frame"
          src={props.state.frame}
          alt={props.state.title || "The shared browser"}
          draggable={false}
          className="absolute inset-0 size-full cursor-default touch-none select-none object-fill"
          onPointerDown={(e) => {
            if (props.touch || e.pointerType === "touch" || e.button !== 0) return;
            e.preventDefault();
            sink.current?.focus();
            try {
              e.currentTarget.setPointerCapture(e.pointerId);
            } catch {
              // not a live pointer; the click still works without capture
            }
            pressed.current = true;
            flushText();
            const p = at(e);
            void act({ action: "mouse", kind: "down", x: p.x, y: p.y });
          }}
          onPointerMove={(e) => {
            if (props.touch || e.pointerType === "touch") return;
            const now = performance.now();
            // Drags (selecting text) need finer steps than hovering.
            if (now - lastMove.current < (pressed.current ? 50 : 120)) return;
            lastMove.current = now;
            const p = at(e);
            void act({ action: "mouse", kind: "move", x: p.x, y: p.y }, { idleOnly: !pressed.current });
          }}
          onPointerUp={(e) => {
            const p = at(e);
            if (!pressed.current) return;
            pressed.current = false;
            void act({ action: "mouse", kind: "up", x: p.x, y: p.y });
          }}
        />
        {ripple && (
          <span
            key={ripple.key}
            className="cs-tap pointer-events-none absolute size-8 rounded-full bg-accent/40 ring-2 ring-accent"
            style={{ left: `${ripple.x * 100}%`, top: `${ripple.y * 100}%` }}
            onAnimationEnd={() => setRipple(null)}
          />
        )}
      </div>
      {/* Off to the side and see-through: receives the keyboard for the page. */}
      <textarea
        ref={(el) => {
          sink.current = el;
          if (props.keyboard) props.keyboard.current = el;
        }}
        data-testid="mb-keyboard"
        aria-label="Type into the page"
        autoCapitalize="none"
        autoCorrect="off"
        spellCheck={false}
        className="pointer-events-none absolute top-0 left-0 size-px resize-none opacity-0"
        onFocus={() => setFocused(true)}
        onBlur={() => {
          setFocused(false);
          flushText();
        }}
        onCompositionStart={() => (composing.current = true)}
        onCompositionEnd={(e) => {
          composing.current = false;
          queueText(e.currentTarget.value);
          e.currentTarget.value = "";
        }}
        onInput={(e) => {
          if (composing.current) return;
          queueText(e.currentTarget.value);
          e.currentTarget.value = "";
        }}
        onPaste={(e) => {
          e.preventDefault();
          queueText(e.clipboardData.getData("text"));
        }}
        onKeyDown={(e) => {
          const mod = e.metaKey || e.ctrlKey;
          const key = e.key.toLowerCase();
          if (e.metaKey && e.ctrlKey && key === "f") {
            e.preventDefault();
            props.onShortcut("fullscreen");
          } else if (mod && key === "a") {
            e.preventDefault();
            flushText();
            void act({ action: "key", key: "SelectAll" });
          } else if (mod && key === "l") {
            e.preventDefault();
            props.onShortcut("address");
          } else if (mod && key === "r") {
            e.preventDefault();
            void act({ action: "reload" });
          } else if (!mod && PAGE_KEYS.has(e.key) && !e.nativeEvent.isComposing) {
            e.preventDefault();
            flushText();
            void act({ action: "key", key: e.key });
          }
        }}
      />
      {typeHere && !focused && (
        <button
          type="button"
          data-testid="mb-type"
          onPointerDown={(e) => e.stopPropagation()}
          onClick={() => {
            // Focused within the tap itself, so the phone opens its keyboard.
            sink.current?.focus();
            setTypeHere(false);
          }}
          className="absolute bottom-3 left-1/2 flex -translate-x-1/2 items-center gap-2 rounded-full bg-ink px-4 py-2.5 text-[length:calc(14px*var(--cs-text,1))] font-medium text-ink-fg shadow-pop"
        >
          <Keyboard size={16} strokeWidth={2} />
          Tap to type
        </button>
      )}
      {zoom.s > 1 && (
        <button
          type="button"
          data-testid="mb-zoom-reset"
          onPointerDown={(e) => e.stopPropagation()}
          onClick={() => setZoom({ s: 1, tx: 0, ty: 0 })}
          className="absolute top-2 right-2 rounded-full bg-[#0f1211]/80 px-2.5 py-1 text-[length:calc(11px*var(--cs-text,1))] font-medium text-white"
        >
          {zoom.s.toFixed(1)}× · Reset
        </button>
      )}
    </div>
  );
}

/** Run browser actions one at a time, in order; keep the newest picture. */
function useBrowser(source: RunSource): {
  state: BrowseState | null;
  act: Act;
  busy: boolean;
  error: string | null;
  setError: (e: string | null) => void;
} {
  const [state, setState] = useState<BrowseState | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const queue = useRef<Promise<unknown>>(Promise.resolve());
  const pending = useRef(0);
  const shown = useRef(0);
  const act = useCallback<Act>(
    (args, opts) => {
      if (opts?.idleOnly && pending.current > 0) return Promise.resolve(null);
      // Refreshes and hovering don't count as working on something.
      const quiet = args.action === "state" || (args.action === "mouse" && args.kind === "move");
      pending.current++;
      if (!quiet && ++shown.current === 1) setBusy(true);
      const run = queue.current.then(async () => {
        try {
          const next = await source.browse(args);
          // Hover and mouse-down answer without a picture; keep the last one.
          // If a full state update had no fresh frame (e.g. screenshot stalled
          // while a new tab was loading), still apply its tabs/url/title.
          if (next.frame || !next.open) setState(next);
          else if (next.tabs || next.url !== undefined) setState((prev) => ({ ...next, frame: prev?.frame }));
          if (!quiet) setError(null);
          return next;
        } catch (e) {
          if (!quiet) setError(String(e));
          return null;
        } finally {
          pending.current--;
          if (!quiet && --shown.current === 0) setBusy(false);
        }
      });
      queue.current = run;
      return run;
    },
    [source],
  );
  return { state, act, busy, error, setError };
}

function BrowseView(props: { source: RunSource; suggestUrl: string; phone: boolean; runs: LiveRun[] }): React.JSX.Element {
  const { state, act, busy, error } = useBrowser(props.source);
  const [address, setAddress] = useState("");
  // What you type stays until it's opened (or Escape): a page loading or a
  // click elsewhere doesn't swap it for the current address.
  const [typed, setTyped] = useState(false);
  const [size, setSize] = useState(readSize);
  const [commands, setCommands] = useState(readCommands);
  const changeCommands = (c: { hidden: boolean; height: number }) => {
    setCommands(c);
    saveLocal(COMMANDS_KEY, c);
  };
  const pickSize = (w: number, h: number) => {
    setSize({ w, h });
    saveLocal(SIZE_KEY, { w, h });
    void act({ action: "resize", width: w, height: h });
  };
  const body = useRef<HTMLDivElement>(null);
  /** Drag the bar above the commands: up makes them taller and the page smaller. */
  const dragCommands = (e: React.PointerEvent) => {
    if (e.button !== 0 || (e.target as HTMLElement).closest("button")) return;
    e.preventDefault();
    const [y0, h0] = [e.clientY, commands.hidden ? 0 : commands.height];
    const most = Math.max(COMMANDS_MIN, (body.current?.clientHeight ?? 600) - 200);
    let last = commands;
    const move = (ev: PointerEvent) => {
      const h = h0 + (y0 - ev.clientY);
      // Dragged nearly shut: hidden.
      last = h < COMMANDS_MIN / 2 ? { hidden: true, height: commands.height } : { hidden: false, height: Math.min(most, Math.max(COMMANDS_MIN, h)) };
      setCommands(last);
    };
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      document.body.style.userSelect = "";
      saveLocal(COMMANDS_KEY, last);
    };
    document.body.style.userSelect = "none";
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };
  const [full, setFull] = useState(false);
  const [captured, setCaptured] = useState<BrowseState["captured"] | null>(null);
  /** The page's hidden text box: the keyboard button under the page focuses it (phones). */
  const keyboard = useRef<HTMLTextAreaElement | null>(null);
  const addressBox = useRef<HTMLInputElement>(null);

  // Read it once, then keep refreshing: the page changes by itself, and so
  // do Claude's runs in it and what the other window or the phone does.
  useEffect(() => {
    void act({ action: "state" });
  }, [act]);
  const open = state?.open ?? false;
  useEffect(() => {
    if (!open) return;
    const timer = window.setInterval(
      () => {
        if (document.visibilityState === "visible") void act({ action: "state" }, { idleOnly: true });
      },
      props.phone ? 2000 : 700,
    );
    return () => window.clearInterval(timer);
  }, [open, act, props.phone]);

  useEffect(() => {
    if (!typed && document.activeElement !== addressBox.current) setAddress(state?.url || props.suggestUrl);
  }, [state?.url, props.suggestUrl, typed]);

  const [recent, setRecent] = useState(readRecent);
  const [dismissed, setDismissed] = useState<string | null>(null);
  const lastRun = props.runs.at(-1)?.run_id ?? null;
  const wasOpen = useRef(open);
  useEffect(() => {
    // Closing the browser clears the screen: a finished test's last page with it.
    if (wasOpen.current && !open) setDismissed(lastRun);
    wasOpen.current = open;
  }, [open, lastRun]);
  const visit = (url: string) =>
    void act(open ? { action: "go", url } : { action: "open", url })
      .then((st) => {
        // Remembered for the empty browser's quick picks.
        if (!st?.url) return;
        const next = [url, ...recent.filter((u) => u !== url)].slice(0, 5);
        setRecent(next);
        saveLocal(RECENT_KEY, next);
      })
      .finally(() => setTyped(false));
  const go = (e: React.FormEvent) => {
    e.preventDefault();
    addressBox.current?.blur();
    if (!address.trim()) return;
    visit(address.trim());
  };

  const setFullscreen = (on: boolean) => {
    setFull(on);
    if (props.phone || !("__TAURI_INTERNALS__" in window)) return;
    void import("@tauri-apps/api/window")
      .then(({ getCurrentWindow }) => getCurrentWindow().setFullscreen(on))
      .catch(() => {}); // still fills the window
    // Back to the chosen size; full screen sizes the page to fit as it opens.
    if (!on) void act({ action: "resize", width: size.w, height: size.h });
  };
  const shortcut = (s: "address" | "fullscreen") => {
    if (s === "fullscreen") setFullscreen(!full);
    else addressBox.current?.select();
  };

  const capture = (action: "screenshot" | "record_start" | "record_stop") =>
    void act({ action }).then((s) => {
      if (s?.captured) setCaptured(s.captured);
    });
  const recording = state?.recording ?? null;
  const notice = captured ? <CaptureNotice captured={captured} phone={props.phone} onDismiss={() => setCaptured(null)} /> : null;

  const iconButton = "grid size-8 shrink-0 place-items-center rounded-md text-dim hover:bg-raised hover:text-fg active:bg-raised disabled:opacity-40";
  const steps = state?.steps ?? [];
  const toolbar = (
    <form onSubmit={go} className="flex items-center gap-1">
      <button type="button" title="Back" aria-label="Back" disabled={!open} onClick={() => void act({ action: "back" })} className={iconButton}>
        <ArrowLeft size={15} strokeWidth={2} />
      </button>
      {/* Room for the address on a phone. */}
      {!props.phone && (
        <button type="button" title="Forward" aria-label="Forward" disabled={!open} onClick={() => void act({ action: "forward" })} className={iconButton}>
          <ArrowRight size={15} strokeWidth={2} />
        </button>
      )}
      <button type="button" title={`Reload (${keys("⌘R")})`} aria-label="Reload" disabled={!open} onClick={() => void act({ action: "reload" })} className={iconButton}>
        <RotateCw size={14} strokeWidth={2} />
      </button>
      <input
        ref={addressBox}
        data-testid="mb-address"
        value={address}
        onChange={(e) => {
          setAddress(e.target.value);
          setTyped(true);
        }}
        onFocus={(e) => e.currentTarget.select()}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            setTyped(false);
            e.currentTarget.blur();
          }
        }}
        inputMode="url"
        autoCapitalize="none"
        autoCorrect="off"
        spellCheck={false}
        placeholder="Enter a web address"
        className={`min-w-0 flex-1 rounded-lg border border-line bg-canvas px-2.5 font-mono outline-none focus:border-line-strong ${props.phone ? "h-10 text-[length:calc(14px*var(--cs-text,1))]" : "h-8 text-[length:calc(12px*var(--cs-text,1))]"}`}
      />
      <button type="submit" data-testid="mb-go" className="h-8 shrink-0 rounded-lg bg-ink px-3 text-[length:calc(12px*var(--cs-text,1))] font-medium text-ink-fg">
        {open ? "Go" : "Open"}
      </button>
    </form>
  );
  // Capture and full screen: beside the page size, below the page.
  const tools = (
    <div className="flex shrink-0 items-center">
      {props.phone && (
        <button
          type="button"
          data-testid="mb-keyboard-button"
          title="Open keyboard"
          aria-label="Open keyboard"
          disabled={!open}
          onClick={() => keyboard.current?.focus()}
          className="flex h-8 shrink-0 items-center gap-1.5 rounded-md bg-raised px-2.5 text-[length:calc(12.5px*var(--cs-text,1))] font-medium text-fg active:opacity-80 disabled:opacity-40"
        >
          <Keyboard size={15} strokeWidth={2} />
          Keyboard
        </button>
      )}
      <button type="button" data-testid="mb-screenshot" title="Take a screenshot" aria-label="Take a screenshot" disabled={!open} onClick={() => capture("screenshot")} className={iconButton}>
        <Camera size={15} strokeWidth={2} />
      </button>
      {recording === null ? (
        <button type="button" data-testid="mb-record" title="Record video" aria-label="Record video" disabled={!open} onClick={() => capture("record_start")} className={iconButton}>
          <Video size={15} strokeWidth={2} />
        </button>
      ) : (
        <button
          type="button"
          data-testid="mb-record-stop"
          title="Stop recording"
          aria-label="Stop recording"
          onClick={() => capture("record_stop")}
          className="flex h-8 shrink-0 items-center gap-1.5 rounded-md bg-danger-soft px-2 text-[length:calc(11.5px*var(--cs-text,1))] font-medium text-danger tabular-nums"
        >
          <span className="size-2 rounded-full bg-danger cs-pulse" />
          {clock(recording)}
          <Square size={11} strokeWidth={2.5} className="fill-current" />
        </button>
      )}
      {!props.phone && (
        <button
          type="button"
          data-testid="mb-fullscreen"
          title={full ? "Exit full screen (⌃⌘F)" : "Full screen (⌃⌘F)"}
          aria-label={full ? "Exit full screen" : "Full screen"}
          disabled={!open}
          onClick={() => setFullscreen(!full)}
          className={iconButton}
        >
          {full ? <Minimize2 size={15} strokeWidth={2} /> : <Maximize2 size={15} strokeWidth={2} />}
        </button>
      )}
    </div>
  );
  const screen = state?.open && state.frame ? <BrowserScreen state={state} act={act} touch={props.phone} onShortcut={shortcut} keyboard={keyboard} /> : undefined;
  const save = () => void act({ action: "save", name: state?.title || "recorded" });
  // A blank tab, with the address box ready for where to go.
  const newTab = () =>
    void act({ action: "tab_new" }).then(() => {
      setAddress("");
      setTyped(true);
      addressBox.current?.focus();
    });
  const tabs = open && state?.tabs?.length ? <TabStrip tabs={state.tabs} act={act} onNew={newTab} /> : null;
  // A test running in a browser of its own (not this one): show its pages as
  // it goes, to watch. A finished one stays until dismissed or the browser closes.
  const watched = open ? undefined : [...props.runs].reverse().find((r) => r.frame && (!r.done || r.run_id !== dismissed));

  if (full && open) {
    return createPortal(
      <FullscreenBrowser
        toolbar={
          <div className="flex items-center gap-1">
            <div className="min-w-0 flex-1">{toolbar}</div>
            {tools}
          </div>
        }
        tabs={tabs}
        notice={notice}
        steps={steps.length}
        saved={state?.saved}
        onSave={save}
        onExit={() => setFullscreen(false)}
        onResize={(width, height) => void act({ action: "resize", width, height })}
      >
        {screen}
      </FullscreenBrowser>,
      document.body,
    );
  }

  const quick = [...new Set([props.suggestUrl, ...recent].filter(Boolean))].slice(0, 4);
  const commandCount = props.runs.reduce((n, r) => n + r.steps.length, 0) + steps.length;
  const current = PAGE_SIZES.find((p) => p.w === state?.viewport?.[0] && p.h === state?.viewport?.[1]);
  // The page fills the space; below it the test's commands (and recorded
  // steps), which can be resized by their bar or hidden.
  return (
    <div ref={body} className="flex min-h-0 flex-1 flex-col">
    <div className="flex shrink-0 flex-col gap-2 px-3 pt-3 pb-2">
      {toolbar}
      {error && <p className="rounded-lg bg-danger-soft px-3 py-2 text-[length:calc(12px*var(--cs-text,1))] text-danger">{error}</p>}
      {notice}
      {tabs}
    </div>
    <div data-testid="mb-screen" className="relative mx-3 min-h-[120px] flex-1 overflow-hidden">
      <Device
        url={open ? state?.url ?? "" : watched?.url ?? ""}
        aspect={state?.viewport ? state.viewport[0] / state.viewport[1] : undefined}
        busy={busy}
        empty={
          busy ? (
            <Loader2 size={22} className="animate-spin text-subtle" />
          ) : (
            <div className="flex flex-col items-center gap-2.5">
              <Globe size={26} strokeWidth={1.4} className="text-subtle" />
              <p className="max-w-[260px] text-[length:calc(12.5px*var(--cs-text,1))] leading-snug text-dim">
                Open a site and use it like any browser. Claude's tests run here too, and your clicks and typing are recorded as steps.
              </p>
              {quick.length > 0 && (
                <div data-testid="mb-recent" className="flex max-w-full flex-wrap justify-center gap-1.5">
                  {quick.map((u) => (
                    <button
                      key={u}
                      type="button"
                      onClick={() => visit(u)}
                      title={u}
                      className="max-w-[200px] truncate rounded-full border border-line bg-surface px-2.5 py-1 font-mono text-[length:calc(11px*var(--cs-text,1))] text-dim hover:border-line-strong hover:text-fg"
                    >
                      {hostOf(u)}
                    </button>
                  ))}
                </div>
              )}
            </div>
          )
        }
      >
        {screen ??
          (watched?.frame && (
            <div data-testid="mb-run-view" className="absolute inset-0">
              <img data-testid="mb-run-frame" src={watched.frame} alt={`${watched.name}, as it runs`} className="absolute inset-0 size-full object-contain" />
              <span className="absolute bottom-2 left-2 flex items-center gap-1.5 rounded-full bg-[#0f1211]/80 py-1 pr-1 pl-2.5 text-[length:calc(11px*var(--cs-text,1))] font-medium text-white">
                {watched.done ? "Test browser · last page" : "Test browser · watch only"}
                {watched.done && (
                  <button
                    type="button"
                    data-testid="mb-run-dismiss"
                    aria-label="Dismiss"
                    title="Dismiss"
                    onClick={() => setDismissed(watched.run_id)}
                    className="grid size-4 place-items-center rounded-full hover:bg-white/20"
                  >
                    <X size={10} strokeWidth={2.5} />
                  </button>
                )}
              </span>
            </div>
          ))}
      </Device>
    </div>
    {open && (
      // Wrap the page size and Close button under the tools when narrow (phone or compact PiP,
      // especially with Windows' wider native <select> and Segoe UI font metrics).
      <div className="flex shrink-0 flex-wrap items-center gap-2 gap-y-1.5 px-3 pt-2 text-[length:calc(11.5px*var(--cs-text,1))] text-subtle">
        {tools}
        <span className="min-w-0 flex-1" />
        <select
          data-testid="mb-page-size"
          aria-label="Page size"
          title="The page's size, as a browser window that big would show it"
          value={current ? `${current.w}x${current.h}` : ""}
          onChange={(e) => {
            const [w, h] = e.target.value.split("x").map(Number);
            if (w && h) pickSize(w, h);
          }}
          className="shrink-0 rounded-md border border-line bg-canvas px-1.5 py-0.5 text-[length:calc(11.5px*var(--cs-text,1))] text-dim outline-none hover:text-fg"
        >
          {!current && <option value="">{state?.viewport ? `${state.viewport[0]}×${state.viewport[1]}` : "Size"}</option>}
          {PAGE_SIZES.map((p) => (
            <option key={p.label} value={`${p.w}x${p.h}`}>
              {p.label} · {p.w}×{p.h}
            </option>
          ))}
        </select>
        <button type="button" onClick={() => void act({ action: "close" })} className="shrink-0 font-medium text-dim hover:text-fg">
          Close browser
        </button>
      </div>
    )}
    <div
      data-testid="mb-commands-bar"
      onPointerDown={dragCommands}
      title={commands.hidden ? undefined : "Drag to resize"}
      className={`mt-2 flex h-8 shrink-0 items-center gap-2 border-t border-line px-3 text-[length:calc(11.5px*var(--cs-text,1))] ${commands.hidden ? "" : "cursor-row-resize"}`}
    >
      <span className="font-medium text-fg">Commands</span>
      {commandCount > 0 && <span className="text-subtle tabular-nums">{commandCount}</span>}
      <span className="flex-1" />
      <button
        type="button"
        data-testid="mb-commands-toggle"
        aria-expanded={!commands.hidden}
        onClick={() => changeCommands({ ...commands, hidden: !commands.hidden })}
        className="flex items-center gap-1 rounded-md px-1.5 py-0.5 font-medium text-dim hover:bg-raised hover:text-fg"
      >
        {commands.hidden ? <ChevronUp size={13} strokeWidth={2} /> : <ChevronDown size={13} strokeWidth={2} />}
        {commands.hidden ? "Show" : "Hide"}
      </button>
    </div>
    {!commands.hidden && (
    <div data-testid="mb-commands" style={{ height: commands.height }} className="flex shrink-0 flex-col gap-3 overflow-y-auto px-3 pb-2.5">
      {props.runs.length > 0 && <RunSteps runs={props.runs} />}
      {props.runs.length === 0 && steps.length === 0 && (
        <p className="text-[length:calc(11.5px*var(--cs-text,1))] leading-snug text-subtle">The commands of a test show here as it runs; so do the steps you record by using the page.</p>
      )}
      {steps.length > 0 && (
        <div className="flex flex-col gap-1.5">
          <div className="flex items-center gap-2 text-[length:calc(11.5px*var(--cs-text,1))]">
            <span className="font-medium text-fg">Recorded steps</span>
            <span className="text-subtle">{steps.length}</span>
            <span className="flex-1" />
            <button type="button" onClick={() => void act({ action: "clear" })} className="font-medium text-dim hover:text-fg">
              Clear
            </button>
            <button type="button" data-testid="mb-save" onClick={save} className="font-medium text-fg hover:underline">
              Save as test
            </button>
          </div>
          {state?.saved && <p className="break-all text-[length:calc(11px*var(--cs-text,1))] text-ok">Saved to {state.saved}</p>}
          <StepList steps={steps.map((st, index) => ({ index, ...st, state: "ok" as const }))} />
        </div>
      )}
    </div>
    )}
    </div>
  );
}

/** The shared browser filling the screen; the page is resized to fit, so it
 * looks and works as it would in a browser window this size. */
function FullscreenBrowser(props: {
  toolbar: React.ReactNode;
  tabs: React.ReactNode;
  notice: React.ReactNode;
  steps: number;
  saved?: string;
  onSave: () => void;
  onExit: () => void;
  onResize: (width: number, height: number) => void;
  children: React.ReactNode;
}): React.JSX.Element {
  const area = useRef<HTMLDivElement>(null);
  const { onResize, onExit } = props;
  useEffect(() => {
    const el = area.current;
    if (!el) return;
    let timer: number | null = null;
    const observer = new ResizeObserver(([entry]) => {
      if (timer !== null) window.clearTimeout(timer);
      // Wait for the window to finish going full screen.
      timer = window.setTimeout(() => onResize(Math.floor(entry.contentRect.width), Math.floor(entry.contentRect.height)), 250);
    });
    observer.observe(el);
    return () => {
      observer.disconnect();
      if (timer !== null) window.clearTimeout(timer);
    };
  }, [onResize]);
  // Escape leaves full screen, unless it's going to the page.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && (document.activeElement as HTMLElement | null)?.dataset.testid !== "mb-keyboard") onExit();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onExit]);
  return (
    <div data-testid="mb-fullscreen-view" className="fixed inset-0 z-50 flex flex-col bg-canvas text-fg">
      <div data-tauri-drag-region className="flex shrink-0 items-center gap-3 border-b border-line bg-surface py-1.5 pr-3 pl-20">
        <div className="min-w-0 flex-1">{props.toolbar}</div>
        {props.steps > 0 && (
          <button type="button" onClick={props.onSave} title={props.saved ? `Saved to ${props.saved}` : "Save the recorded steps as a test"} className="shrink-0 rounded-md px-2 py-1 text-[length:calc(11.5px*var(--cs-text,1))] font-medium text-dim hover:bg-raised hover:text-fg">
            {props.saved ? "Saved" : `Save ${props.steps} steps as test`}
          </button>
        )}
      </div>
      {props.tabs && <div className="shrink-0 border-b border-line bg-surface px-3 py-1">{props.tabs}</div>}
      {props.notice && <div className="absolute top-14 right-3 z-10 w-[360px] max-w-[calc(100%-24px)] rounded-lg bg-surface shadow-pop">{props.notice}</div>}
      <div ref={area} className="relative min-h-0 flex-1 bg-white">
        {props.children}
      </div>
    </div>
  );
}

/** The latest test's result, for a title bar: passed or failed. While it runs, the Browser button in the top bar is highlighted instead. */
function RunBadge({ runs }: { runs: LiveRun[] }): React.JSX.Element | null {
  const run = runs.at(-1);
  if (!run?.done) return null;
  return (
    <span
      data-testid="mb-title-status"
      title={run.name}
      className={`ml-1 flex min-w-0 items-center gap-1.5 truncate rounded-full px-2 py-0.5 text-[length:calc(11px*var(--cs-text,1))] font-medium ${
        run.passed ? "bg-ok/15 text-ok" : "bg-danger-soft text-danger"
      }`}
    >
      {run.passed ? "Passed" : "Failed"}
    </span>
  );
}

/** The microbrowser: floating over the main window (picture in picture),
 * filling its own always-on-top window, or full screen on a phone. */
export function Microbrowser(props: {
  mode: "pip" | "floating" | "phone";
  onClose?: () => void;
  source?: RunSource;
  /** Where to start: the site the last test ran against. */
  suggestUrl?: string;
  /** The tests running (or just run) in it, whose commands tick along the bottom. */
  runs?: LiveRun[];
  /** Pressing the title bar: picture in picture moves by it. */
  onTitlePointerDown?: (e: React.PointerEvent) => void;
  /** Shrink to a small bar (picture in picture). */
  onMinimize?: () => void;
}): React.JSX.Element {
  const source = props.source ?? localSource;
  const popout = async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("microbrowser_popout");
    props.onClose?.();
  };
  const dock = async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("microbrowser_dock");
  };
  return (
    <aside data-testid="microbrowser" className="flex h-full min-h-0 flex-col bg-surface">
      <div
        data-testid="mb-titlebar"
        data-tauri-drag-region={props.mode === "floating" ? true : undefined}
        onPointerDown={props.onTitlePointerDown}
        onDoubleClick={(e) => {
          if (!(e.target as HTMLElement).closest("button")) props.onMinimize?.();
        }}
        title={props.onMinimize ? "Drag to move · double-click to minimize" : undefined}
        className={`flex h-10 shrink-0 items-center gap-1 border-b border-line px-2 ${props.mode === "pip" ? "cursor-grab active:cursor-grabbing" : ""}`}
      >
        <span className="pl-1.5 text-[length:calc(12.5px*var(--cs-text,1))] font-semibold">Microbrowser</span>
        <RunBadge runs={props.runs ?? []} />
        <span className="flex-1" />
        {props.onMinimize && (
          <button type="button" data-testid="mb-minimize" title="Minimize" aria-label="Minimize microbrowser" onClick={props.onMinimize} className="grid size-7 place-items-center rounded-md text-dim hover:bg-raised hover:text-fg">
            <Minus size={15} strokeWidth={1.8} />
          </button>
        )}
        {props.mode === "phone" ? null : props.mode === "pip" ? (
          <button type="button" title="Own window (stays on top, even over other apps)" aria-label="Pop out" onClick={() => void popout()} className="grid size-7 place-items-center rounded-md text-dim hover:bg-raised hover:text-fg">
            <PictureInPicture2 size={15} strokeWidth={1.8} />
          </button>
        ) : (
          <button type="button" title="Back into Commonshell" aria-label="Dock" onClick={() => void dock()} className="grid size-7 place-items-center rounded-md text-dim hover:bg-raised hover:text-fg">
            <PanelRight size={15} strokeWidth={1.8} />
          </button>
        )}
        {props.onClose && (
          <button
            type="button"
            title="Close"
            aria-label="Close microbrowser"
            onClick={props.onClose}
            className={`grid place-items-center rounded-md text-dim hover:bg-raised hover:text-fg ${props.mode === "phone" ? "size-10" : "size-7"}`}
          >
            <X size={props.mode === "phone" ? 20 : 15} strokeWidth={1.8} />
          </button>
        )}
      </div>
      <BrowseView source={source} suggestUrl={props.suggestUrl ?? ""} phone={props.mode === "phone"} runs={props.runs ?? []} />
    </aside>
  );
}

/** The floating window's whole page (index.html#microbrowser). */
export function MicrobrowserWindow(): React.JSX.Element {
  const live = useLiveRun();
  return (
    <div className="h-full bg-surface text-fg">
      <Microbrowser mode="floating" runs={live.runs} suggestUrl={live.runs.at(-1)?.base_url} />
    </div>
  );
}

/** Where picture in picture sits: its gap to the right and bottom of the area it floats over, and its size. */
type PipBox = { right: number; bottom: number; width: number; height: number };
const PIP_KEY = "cs.microbrowser.pip";
const MIN_KEY = "cs.microbrowser.minimized";

/** Whether the floating window was minimized last time. */
export function readMinimized(): boolean {
  try {
    return localStorage.getItem(MIN_KEY) === "1";
  } catch {
    return false;
  }
}

export function writeMinimized(on: boolean): void {
  try {
    localStorage.setItem(MIN_KEY, on ? "1" : "0");
  } catch {
    // not remembered this time
  }
}
const PIP_MIN = { width: 320, height: 380 };

function readPip(): PipBox {
  try {
    const p = JSON.parse(localStorage.getItem(PIP_KEY) ?? "null") as PipBox | null;
    if (p && [p.right, p.bottom, p.width, p.height].every((n) => typeof n === "number" && Number.isFinite(n))) return p;
  } catch {
    // unreadable or no storage: the default
  }
  return { right: 16, bottom: 16, width: 440, height: 640 };
}

/** Within this of an edge when dropped, it snaps to the margin. */
const SNAP = 40;
const MARGIN = 16;

function snapPip(p: PipBox, w: number, h: number): PipBox {
  const left = w - p.right - p.width;
  const top = h - p.bottom - p.height;
  const right = p.right < SNAP ? MARGIN : left < SNAP ? Math.max(0, w - p.width - MARGIN) : p.right;
  const bottom = p.bottom < SNAP ? MARGIN : top < SNAP ? Math.max(0, h - p.height - MARGIN) : p.bottom;
  return { ...p, right, bottom };
}

/** Picture in picture resizes from each edge and corner; it's placed by its right and bottom gaps. */
const PIP_EDGES: { id: string; className: string; change: (dx: number, dy: number, f: PipBox) => PipBox }[] = [
  { id: "n", className: "inset-x-3 top-0 h-1.5 cursor-ns-resize", change: (_, dy, f) => ({ ...f, height: f.height - dy }) },
  { id: "s", className: "inset-x-3 bottom-0 h-1.5 cursor-ns-resize", change: (_, dy, f) => ({ ...f, height: f.height + dy, bottom: f.bottom - dy }) },
  { id: "w", className: "inset-y-3 left-0 w-1.5 cursor-ew-resize", change: (dx, _, f) => ({ ...f, width: f.width - dx }) },
  { id: "e", className: "inset-y-3 right-0 w-1.5 cursor-ew-resize", change: (dx, _, f) => ({ ...f, width: f.width + dx, right: f.right - dx }) },
  { id: "nw", className: "top-0 left-0 size-3 cursor-nwse-resize", change: (dx, dy, f) => ({ ...f, width: f.width - dx, height: f.height - dy }) },
  { id: "ne", className: "top-0 right-0 size-3 cursor-nesw-resize", change: (dx, dy, f) => ({ ...f, width: f.width + dx, right: f.right - dx, height: f.height - dy }) },
  { id: "sw", className: "bottom-0 left-0 size-3 cursor-nesw-resize", change: (dx, dy, f) => ({ ...f, width: f.width - dx, height: f.height + dy, bottom: f.bottom - dy }) },
  { id: "se", className: "right-0 bottom-0 size-3 cursor-nwse-resize", change: (dx, dy, f) => ({ ...f, width: f.width + dx, right: f.right - dx, height: f.height + dy, bottom: f.bottom - dy }) },
];

/** Kept whole inside the area (`w` × `h`). */
function fitPip(p: PipBox, w: number, h: number): PipBox {
  const width = Math.max(Math.min(p.width, w - 16), Math.min(PIP_MIN.width, w));
  const height = Math.max(Math.min(p.height, h - 16), Math.min(PIP_MIN.height, h));
  return {
    width,
    height,
    right: Math.min(Math.max(p.right, 0), Math.max(w - width, 0)),
    bottom: Math.min(Math.max(p.bottom, 0), Math.max(h - height, 0)),
  };
}

/** The microbrowser floating over the app, picture in picture: moved by its
 * title bar, resized from any edge or corner, remembered where you left it.
 * Its parent is the area it floats over (positioned). */
export function MicrobrowserPip(props: { runs: LiveRun[]; suggestUrl?: string; onClose: () => void; onMinimize: () => void }): React.JSX.Element {
  const [pip, setPip] = useState(readPip);
  const [area, setArea] = useState<{ w: number; h: number } | null>(null);
  const box = useRef<HTMLDivElement>(null);

  // Follow the area's size, so a smaller window doesn't hide it.
  useEffect(() => {
    const parent = box.current?.parentElement;
    if (!parent) return;
    const observer = new ResizeObserver(() => setArea({ w: parent.clientWidth, h: parent.clientHeight }));
    observer.observe(parent);
    return () => observer.disconnect();
  }, []);
  useEffect(() => {
    try {
      localStorage.setItem(PIP_KEY, JSON.stringify(pip));
    } catch {
      // not remembered this time
    }
  }, [pip]);

  const shown = area ? fitPip(pip, area.w, area.h) : pip;
  const track = (e: React.PointerEvent, change: (dx: number, dy: number, from: PipBox) => PipBox, snap = false) => {
    if (e.button !== 0 || (e.target as HTMLElement).closest("button, input, a")) return;
    e.preventDefault();
    const from = shown;
    const [x, y] = [e.clientX, e.clientY];
    const move = (ev: PointerEvent) => {
      const parent = box.current?.parentElement;
      const next = change(ev.clientX - x, ev.clientY - y, from);
      setPip(parent ? fitPip(next, parent.clientWidth, parent.clientHeight) : next);
    };
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      document.body.style.userSelect = "";
      const parent = box.current?.parentElement;
      // Let go near an edge: it settles at the margin, like picture in picture.
      if (snap && parent) setPip((p) => snapPip(fitPip(p, parent.clientWidth, parent.clientHeight), parent.clientWidth, parent.clientHeight));
    };
    document.body.style.userSelect = "none";
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };

  return (
    <div
      ref={box}
      data-testid="mb-pip"
      style={{ right: shown.right, bottom: shown.bottom, width: shown.width, height: shown.height }}
      className="absolute z-30 flex flex-col overflow-hidden rounded-xl bg-surface shadow-pop ring-1 ring-line-strong"
    >
      <Microbrowser
        mode="pip"
        runs={props.runs}
        suggestUrl={props.suggestUrl}
        onClose={props.onClose}
        onMinimize={props.onMinimize}
        onTitlePointerDown={(e) => track(e, (dx, dy, f) => ({ ...f, right: f.right - dx, bottom: f.bottom - dy }), true)}
      />
      {PIP_EDGES.map((edge) => (
        <div
          key={edge.id}
          data-testid={edge.id === "nw" ? "mb-pip-resize" : `mb-pip-resize-${edge.id}`}
          title="Drag to resize"
          onPointerDown={(e) => track(e, (dx, dy, f) => edge.change(dx, dy, f))}
          className={`absolute ${edge.className}`}
        />
      ))}
    </div>
  );
}

