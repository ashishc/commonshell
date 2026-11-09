import {
  ArrowLeft,
  ArrowRight,
  Check,
  CircleDashed,
  Camera,
  Globe,
  Loader2,
  Maximize2,
  Minimize2,
  PanelRight,
  PictureInPicture2,
  RotateCw,
  Square,
  Video,
  X,
} from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";

// The microbrowser: one desktop browser, shared by the user (who uses it
// like any browser, full screen) and Claude (whose .side tests run in it with
// `pf test --shared-browser`). Test progress still streams to the app
// (src-tauri/src/microbrowser.rs), which opens this panel when a run starts.

type StepState = "pending" | "running" | "ok" | "fail";
type LiveStep = { index: number; command: string; target: string; value: string; state: StepState; error?: string | null; ms?: number };
type LiveRun = {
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

/** The shared browser (pf_core::webtest::browse), as the Mac reports it. */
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
};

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
    <div data-testid="mb-captured" className="flex min-w-0 items-center gap-2 rounded-lg bg-[color-mix(in_srgb,var(--ok)_12%,transparent)] px-3 py-1.5 text-[11.5px]">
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

/** Follow live runs. One `pf test` can run several tests; they are kept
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

/** The browser in a window frame; `children` is the page (or `empty`). */
function Device(props: {
  url: string;
  empty?: React.ReactNode;
  /** Width / height of the page, when known. */
  aspect?: number;
  busy?: boolean;
  children?: React.ReactNode;
}): React.JSX.Element {
  return (
    <div data-testid="mb-device" className="flex w-full flex-col overflow-hidden rounded-xl bg-[#0f1211] shadow-card ring-1 ring-line-strong">
      <div className="flex items-center gap-2 px-2.5 py-1.5">
        <span className="flex gap-1">
          <span className="size-2 rounded-full bg-[#ff5f57]" />
          <span className="size-2 rounded-full bg-[#febc2e]" />
          <span className="size-2 rounded-full bg-[#28c840]" />
        </span>
        <div className="flex min-w-0 flex-1 items-center gap-1.5 rounded-full border border-line bg-canvas px-3 py-1 text-[11.5px] text-dim">
          <Globe size={12} strokeWidth={1.8} className="shrink-0 text-subtle" />
          <span data-testid="mb-url" className="min-w-0 truncate font-mono">
            {props.url ? hostOf(props.url) : "about:blank"}
          </span>
          {props.busy && <Loader2 size={12} className="ml-auto shrink-0 animate-spin text-subtle" />}
        </div>
      </div>
      <div className="relative overflow-hidden bg-white" style={{ aspectRatio: String(props.aspect ?? 1280 / 800) }}>
        {props.children ?? <div className="absolute inset-0 grid place-items-center bg-canvas p-6 text-center">{props.empty}</div>}
      </div>
    </div>
  );
}

function StepIcon({ state }: { state: StepState }): React.JSX.Element {
  switch (state) {
    case "running":
      return <Loader2 size={14} strokeWidth={2} className="shrink-0 animate-spin text-accent" />;
    case "ok":
      return <Check size={14} strokeWidth={2.4} className="shrink-0 text-ok" />;
    case "fail":
      return <X size={14} strokeWidth={2.4} className="shrink-0 text-danger" />;
    default:
      return <CircleDashed size={14} strokeWidth={1.6} className="shrink-0 text-subtle" />;
  }
}

function StepList({ steps }: { steps: LiveStep[] }): React.JSX.Element {
  return (
    <ol data-testid="mb-steps" className="flex flex-col">
      {steps.map((s) => (
        <li key={s.index} data-state={s.state} className="flex flex-col gap-0.5 border-b border-line px-1 py-1.5 last:border-0">
          <div className="flex items-center gap-2 text-[12px]">
            <StepIcon state={s.state} />
            <span className={`shrink-0 font-medium ${s.state === "pending" ? "text-subtle" : "text-fg"}`}>{s.command}</span>
            <span className="min-w-0 flex-1 truncate font-mono text-[11px] text-subtle" title={s.target}>
              {s.target}
              {s.value ? ` · ${s.value}` : ""}
            </span>
            {s.ms !== undefined && <span className="shrink-0 text-[10.5px] text-subtle tabular-nums">{s.ms} ms</span>}
          </div>
          {s.error && <p className="pl-[22px] text-[11.5px] leading-snug text-danger">{s.error}</p>}
        </li>
      ))}
    </ol>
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
}): React.JSX.Element {
  const { act } = props;
  const img = useRef<HTMLImageElement>(null);
  const sink = useRef<HTMLTextAreaElement>(null);
  const [focused, setFocused] = useState(false);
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
        // A field: bring up the keyboard.
        if (st?.editable) sink.current?.focus();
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
            e.currentTarget.setPointerCapture(e.pointerId);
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
            className="pf-tap pointer-events-none absolute size-8 rounded-full bg-accent/40 ring-2 ring-accent"
            style={{ left: `${ripple.x * 100}%`, top: `${ripple.y * 100}%` }}
            onAnimationEnd={() => setRipple(null)}
          />
        )}
      </div>
      {/* Off to the side and see-through: receives the keyboard for the page. */}
      <textarea
        ref={sink}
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
      {zoom.s > 1 && (
        <button
          type="button"
          data-testid="mb-zoom-reset"
          onPointerDown={(e) => e.stopPropagation()}
          onClick={() => setZoom({ s: 1, tx: 0, ty: 0 })}
          className="absolute top-2 right-2 rounded-full bg-[#0f1211]/80 px-2.5 py-1 text-[11px] font-medium text-white"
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
          // A hover answers without a picture; keep the last one.
          if (next.frame || !next.open) setState(next);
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

function BrowseView(props: { source: RunSource; suggestUrl: string; phone: boolean }): React.JSX.Element {
  const { state, act, busy, error } = useBrowser(props.source);
  const [address, setAddress] = useState("");
  const [editingAddress, setEditingAddress] = useState(false);
  const [full, setFull] = useState(false);
  const [captured, setCaptured] = useState<BrowseState["captured"] | null>(null);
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
    if (!editingAddress) setAddress(state?.url || props.suggestUrl);
  }, [state?.url, props.suggestUrl, editingAddress]);

  const go = (e: React.FormEvent) => {
    e.preventDefault();
    setEditingAddress(false);
    addressBox.current?.blur();
    if (!address.trim()) return;
    void act(open ? { action: "go", url: address } : { action: "open", url: address });
  };

  const setFullscreen = (on: boolean) => {
    setFull(on);
    if (props.phone || !("__TAURI_INTERNALS__" in window)) return;
    void import("@tauri-apps/api/window")
      .then(({ getCurrentWindow }) => getCurrentWindow().setFullscreen(on))
      .catch(() => {}); // still fills the window
    // Back to the usual size; full screen sizes the page to fit as it opens.
    if (!on) void act({ action: "resize", width: 1280, height: 800 });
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
      <button type="button" title="Reload (⌘R)" aria-label="Reload" disabled={!open} onClick={() => void act({ action: "reload" })} className={iconButton}>
        <RotateCw size={14} strokeWidth={2} />
      </button>
      <input
        ref={addressBox}
        data-testid="mb-address"
        value={address}
        onChange={(e) => setAddress(e.target.value)}
        onFocus={(e) => {
          setEditingAddress(true);
          e.currentTarget.select();
        }}
        onBlur={() => setEditingAddress(false)}
        inputMode="url"
        autoCapitalize="none"
        autoCorrect="off"
        spellCheck={false}
        placeholder="Enter a web address"
        className={`min-w-0 flex-1 rounded-lg border border-line bg-canvas px-2.5 font-mono outline-none focus:border-line-strong ${props.phone ? "h-10 text-[14px]" : "h-8 text-[12px]"}`}
      />
      <button type="submit" data-testid="mb-go" className="h-8 shrink-0 rounded-lg bg-ink px-3 text-[12px] font-medium text-ink-fg">
        {open ? "Go" : "Open"}
      </button>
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
          className="flex h-8 shrink-0 items-center gap-1.5 rounded-md bg-danger-soft px-2 text-[11.5px] font-medium text-danger tabular-nums"
        >
          <span className="size-2 rounded-full bg-danger pf-pulse" />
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
    </form>
  );
  const screen = state?.open && state.frame ? <BrowserScreen state={state} act={act} touch={props.phone} onShortcut={shortcut} /> : undefined;
  const save = () => void act({ action: "save", name: state?.title || "recorded" });

  if (full && open) {
    return createPortal(
      <FullscreenBrowser
        toolbar={toolbar}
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

  return (
    <div className="flex flex-col gap-3 p-4">
      {toolbar}
      {error && <p className="rounded-lg bg-danger-soft px-3 py-2 text-[12px] text-danger">{error}</p>}
      {notice}
      <Device
        url={open ? state?.url ?? "" : ""}
        aspect={state?.viewport ? state.viewport[0] / state.viewport[1] : undefined}
        busy={busy}
        empty={
          busy ? (
            <Loader2 size={22} className="animate-spin text-subtle" />
          ) : (
            <div className="flex flex-col items-center gap-2">
              <Globe size={26} strokeWidth={1.4} className="text-subtle" />
              <p className="max-w-[240px] text-[12.5px] leading-snug text-dim">
                Open a page and use it like any browser. Claude can run tests in it too, and your clicks and typing are recorded as steps.
              </p>
            </div>
          )
        }
      >
        {props.phone || !state?.frame ? (
          screen
        ) : (
          // Too small to use here: a click opens it full screen, where it works like any browser.
          <button
            type="button"
            data-testid="mb-open-fullscreen"
            onClick={() => setFullscreen(true)}
            className="group absolute inset-0 cursor-zoom-in"
            aria-label="Use the browser full screen"
          >
            <img data-testid="mb-frame" src={state.frame} alt={state.title || "The shared browser"} className="absolute inset-0 size-full object-fill" />
            <span className="absolute inset-0 grid place-items-center bg-black/0 transition-colors group-hover:bg-black/35">
              <span className="flex items-center gap-1.5 rounded-full bg-[#0f1211]/85 px-3 py-1.5 text-[12px] font-medium text-white opacity-0 transition-opacity group-hover:opacity-100">
                <Maximize2 size={13} strokeWidth={2} /> Click to use full screen
              </span>
            </span>
          </button>
        )}
      </Device>
      {open && (
        <div className="flex items-center gap-2 text-[11.5px] text-subtle">
          <span className="min-w-0 flex-1">{props.phone ? "Tap to click; pinch to zoom." : "Click the page to use it full screen."}</span>
          <button type="button" onClick={() => void act({ action: "close" })} className="shrink-0 font-medium text-dim hover:text-fg">
            Close browser
          </button>
        </div>
      )}
      {steps.length > 0 && (
        <div className="flex flex-col gap-1.5">
          <div className="flex items-center gap-2 text-[11.5px]">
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
          {state?.saved && <p className="break-all text-[11px] text-ok">Saved to {state.saved}</p>}
          <StepList steps={steps.map((st, index) => ({ index, ...st, state: "ok" as const }))} />
        </div>
      )}
    </div>
  );
}

/** The shared browser filling the screen; the page is resized to fit, so it
 * looks and works as it would in a browser window this size. */
function FullscreenBrowser(props: {
  toolbar: React.ReactNode;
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
          <button type="button" onClick={props.onSave} title={props.saved ? `Saved to ${props.saved}` : "Save the recorded steps as a test"} className="shrink-0 rounded-md px-2 py-1 text-[11.5px] font-medium text-dim hover:bg-raised hover:text-fg">
            {props.saved ? "Saved" : `Save ${props.steps} steps as test`}
          </button>
        )}
      </div>
      {props.notice && <div className="absolute top-14 right-3 z-10 w-[360px] max-w-[calc(100%-24px)] rounded-lg bg-surface shadow-pop">{props.notice}</div>}
      <div ref={area} className="relative min-h-0 flex-1 bg-white">
        {props.children}
      </div>
    </div>
  );
}

/** The microbrowser, docked in the main window or filling the floating one. */
export function Microbrowser(props: {
  /** Docked in the main window, filling the floating one, or full screen on a phone. */
  mode: "docked" | "floating" | "phone";
  onClose?: () => void;
  source?: RunSource;
  /** Where to start: the site the last test ran against. */
  suggestUrl?: string;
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
        data-tauri-drag-region={props.mode === "floating" ? true : undefined}
        className="flex h-11 shrink-0 items-center gap-1 border-b border-line px-2"
      >
        <span className="pl-1.5 text-[12.5px] font-semibold">Microbrowser</span>
        <span className="flex-1" />
        {props.mode === "phone" ? null : props.mode === "docked" ? (
          <button type="button" title="Pop out (stays on top)" aria-label="Pop out" onClick={() => void popout()} className="grid size-7 place-items-center rounded-md text-dim hover:bg-raised hover:text-fg">
            <PictureInPicture2 size={15} strokeWidth={1.8} />
          </button>
        ) : (
          <button type="button" title="Dock in Pathfinder" aria-label="Dock" onClick={() => void dock()} className="grid size-7 place-items-center rounded-md text-dim hover:bg-raised hover:text-fg">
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
      <div className="min-h-0 flex-1 overflow-y-auto">
        <BrowseView source={source} suggestUrl={props.suggestUrl ?? ""} phone={props.mode === "phone"} />
      </div>
    </aside>
  );
}

/** The floating window's whole page (index.html#microbrowser). */
export function MicrobrowserWindow(): React.JSX.Element {
  return (
    <div className="h-full bg-surface text-fg">
      <Microbrowser mode="floating" />
    </div>
  );
}
