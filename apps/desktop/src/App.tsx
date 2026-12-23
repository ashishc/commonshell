import { Suspense, lazy, useCallback, useEffect, useRef, useState } from "react";
import { Plus, FolderOpen, X } from "lucide-react";
import { ChatView } from "./components/ChatView";
import { Logo } from "./components/Logo";
import { MicrobrowserPip, readMinimized, useBrowserOpen, useLiveRun, writeMinimized } from "./components/Microbrowser";
import { SessionRow, SessionsPanel, useHistory } from "./components/SessionsPanel";
import type { Tab as SettingsTab } from "./components/SettingsPanel";
import { TitleBar } from "./components/TitleBar";
import { PluginView } from "./components/PluginView";
import { onShowPlugin } from "./plugins";
import { SessionsSidebar, useSidebar } from "./components/SessionsSidebar";
import { DashboardStrip } from "./components/DashboardStrip";
import { openKnowledgeOn } from "./components/KnowledgePanel";
import { ErrorBoundary } from "./components/ErrorBoundary";
import { NEW_TAB_EVENT, SETTINGS_CHANGED_EVENT, createSessionReconciler, onSessionEvent, sessionEventsReady, sessions, sessionsAvailable, type SessionInfo, type Settings } from "./sessions";
import { applyTextScale, applyTheme, desktopTextScale } from "./theme";
import { startUpdateChecks } from "./update";
import { newKind } from "./newDefault";
import { appKeys, isApple } from "./format";
import { shortcutFor } from "./shortcuts";
import { setSurface, track } from "./pwa/track";
import { NoAgentBanner } from "./components/NoAgentBanner";

// Screens you open later load on demand, so the first window paints sooner
// (the file editor alone is a large part of the app's code). They are fetched
// in the background right after startup, so opening them stays instant.
const loadFiles = () => import("./components/FilesPanel");
const loadSettings = () => import("./components/SettingsPanel");
const loadProjects = () => import("./components/ProjectsPanel");
const loadTasks = () => import("./components/TasksApp");
const loadPhone = () => import("./components/PhoneApp");
const FilesPanel = lazy(() => loadFiles().then((m) => ({ default: m.FilesPanel })));
const SettingsPanel = lazy(() => loadSettings().then((m) => ({ default: m.SettingsPanel })));
const ProjectsPanel = lazy(() => loadProjects().then((m) => ({ default: m.ProjectsPanel })));
const StudioApp = lazy(() => import("./components/StudioApp").then((m) => ({ default: m.StudioApp })));
const TasksApp = lazy(() => loadTasks().then((m) => ({ default: m.TasksApp })));
const PhoneApp = lazy(() => loadPhone().then((m) => ({ default: m.PhoneApp })));
// The terminal (xterm) is only needed by terminal tabs; chat-mode windows never load it.
const TerminalView = lazy(() => import("./components/TerminalView").then((m) => ({ default: m.TerminalView })));

/** After the first paint, when the app is idle: fetch the on-demand screens. */
function warmUp(): void {
  const later = (f: () => void) =>
    typeof window.requestIdleCallback === "function" ? window.requestIdleCallback(f, { timeout: 3000 }) : setTimeout(f, 1500);
  later(() => {
    void loadSettings();
    void loadProjects();
    void loadFiles().then(() => import("./components/FileEditor"));
  });
}

export default function App(): React.JSX.Element {
  // Under `cs serve` (a browser) there is no agent to run; show the task screens.
  // On a phone, sessions run on the paired Mac.
  if (!sessionsAvailable)
    return (
      <Suspense fallback={null}>
        <TasksApp />
      </Suspense>
    );
  return isPhone ? (
    <Suspense fallback={null}>
      <PhoneApp />
    </Suspense>
  ) : (
    <ErrorBoundary label="Commonshell">
      <SessionsShell />
    </ErrorBoundary>
  );
}

type View = "session" | "settings" | "tasks" | "projects" | "studio" | "plugin";

const isPhone = /Android|iPhone|iPad/i.test(navigator.userAgent);

// The Android and iPhone apps can count usage like the phone web app: only if the person turns it on.
if (isPhone && sessionsAvailable) {
  setSurface(/Android/i.test(navigator.userAgent) ? "android" : "ios");
  track("pwa_opened", { display: "installed" });
}

const ACTIVE_KEY = "cs.activeSession";

function readActive(): string | null {
  try {
    return localStorage.getItem(ACTIVE_KEY);
  } catch {
    return null;
  }
}

function SessionsShell(): React.JSX.Element {
  useEffect(warmUp, []);
  const [list, setList] = useState<SessionInfo[]>([]);
  const [settings, setSettings] = useState<Settings | null>(null);
  const [activeId, setActiveId] = useState<string | null>(readActive);
  const [view, setView] = useState<View>("session");
  // The plugin shown in a panel on the right of the window, beside the session.
  const [pluginId, setPluginId] = useState<string | null>(null);
  // Half the window at first; the person drags its left edge to change it (kept).
  const [pluginWidth, setPluginWidth] = useState(() => {
    const saved = Number(localStorage.getItem("cs.plugin.width"));
    return saved >= PLUGIN_MIN ? saved : Math.round(window.innerWidth / 2);
  });
  useEffect(
    () =>
      onShowPlugin((id) => setPluginId(id)),
    [],
  );
  /** The Settings section to open on; `n` changes each time, so an open panel moves to it. */
  const [settingsOpen, setSettingsOpen] = useState<{ tab?: SettingsTab; n: number }>({ n: 0 });
  const openSettings = (tab: SettingsTab) => {
    setSettingsOpen((cur) => ({ tab, n: cur.n + 1 }));
    setView("settings");
  };
  const [error, setError] = useState<string | null>(null);
  const [switching, setSwitching] = useState(false);
  const [sessionsOpen, setSessionsOpen] = useState(false);
  /** The left sidebar of sessions (⌘B), kept in localStorage cs.sidebar.*. */
  const { sidebar, setWidth: setSidebarWidth, toggle: toggleSidebar, shortcut: sidebarShortcut } = useSidebar();
  const [microbrowser, setMicrobrowser] = useState(false);
  const browserOpen = useBrowserOpen();
  // Minimized, the window is gone from the screen; the Browser button brings it back.
  const [mbMinimized, setMbMinimized] = useState(readMinimized);
  const minimizeMicrobrowser = (on: boolean) => {
    setMbMinimized(on);
    writeMinimized(on);
  };
  /** The Files panel beside the session: what it read, edited or wrote. */
  const [files, setFiles] = useState(false);
  /** Its width (dragged by its left edge, remembered), or the whole window. */
  const [filesWidth, setFilesWidth] = useState(() => {
    const saved = Number(localStorage.getItem("cs.files.width"));
    return saved >= FILES_MIN ? saved : 760;
  });
  const [filesMax, setFilesMax] = useState(false);
  /** Tabs that finished working while you were looking elsewhere: their LED shows "done" until opened. */
  const [done, setDone] = useState<ReadonlySet<string>>(new Set());
  // A run starting opens picture in picture, unless the floating window shows it.
  const live = useLiveRun((popped) => {
    if (!popped) setMicrobrowser(true);
  });
  useEffect(() => startUpdateChecks(), []);
  useEffect(() => {
    let off: (() => void) | undefined;
    let alive = true;
    void import("@tauri-apps/api/event").then(({ listen }) =>
      listen("microbrowser-dock", () => setMicrobrowser(true)).then((u) => (alive ? (off = u) : u())),
    );
    return () => {
      alive = false;
      off?.();
    };
  }, []);

  // Menu handlers need the latest state without re-subscribing.
  const state = useRef({ list, activeId, view });
  state.current = { list, activeId, view };
  const reconcilerRef = useRef<ReturnType<typeof createSessionReconciler> | null>(null);
  if (!reconcilerRef.current) reconcilerRef.current = createSessionReconciler();
  const reconciler = reconcilerRef.current;
  const listSeqRef = useRef(0);
  const settingsRef = useRef(settings);
  const saveQueueRef = useRef<Promise<void>>(Promise.resolve());
  const saveSeqRef = useRef(0);
  const applySettings = useCallback((next: Settings) => {
    settingsRef.current = next;
    setSettings(next);
  }, []);

  useEffect(() => {
    let alive = true;
    const off = onSessionEvent((e) => {
      if (e.type === "status") {
        const { list: current, activeId: active, view: shownView } = state.current;
        const was = current.find((s) => s.id === e.id)?.status;
        const finished = (was === "busy" || was === "waiting") && e.status === "ready";
        const shown = shownView === "session" && e.id === active;
        setDone((prev) => {
          if (finished && !shown) return new Set(prev).add(e.id);
          if (e.status === "ready" || !prev.has(e.id)) return prev;
          const next = new Set(prev);
          next.delete(e.id);
          return next;
        });
        setList((prev) => reconciler.applyEvent(prev, e));
      } else if (e.type === "prompt" || e.type === "title") {
        setList((prev) => reconciler.applyEvent(prev, e));
      } else if (e.type === "sessions_changed") {
        // Opened, closed or reopened here or from a paired phone.
        const seq = ++listSeqRef.current;
        sessions
          .list()
          .then((r) => {
            if (!alive || listSeqRef.current !== seq) return;
            setList((prev) => reconciler.reconcileList(prev, r.sessions));
            setActiveId((id) => (r.sessions.some((s) => s.id === id) ? id : (r.sessions[0]?.id ?? null)));
          })
          .catch(() => {});
      }
    });
    const seq = ++listSeqRef.current;
    void sessionEventsReady()
      .then(() => sessions.list())
      .then((r) => {
        if (!alive) return;
        if (saveSeqRef.current === 0) applySettings(r.settings);
        if (listSeqRef.current !== seq) return;
        setList((prev) => reconciler.reconcileList(prev, r.sessions));
        // The tab that was in front last time (saved with the sessions).
        setActiveId((id) => {
          const saved = r.active ?? id;
          return r.sessions.some((s) => s.id === saved) ? saved : (r.sessions[0]?.id ?? null);
        });
      })
      .catch((e) => alive && setError(String(e)));
    return () => {
      alive = false;
      off();
    };
  }, [applySettings, reconciler]);

  useEffect(() => {
    if (activeId) sessions.setActive(activeId).catch(() => {});
  }, [activeId]);

  // Opening a tab marks its finished work as seen.
  useEffect(() => {
    if (!activeId || view !== "session") return;
    setDone((prev) => {
      if (!prev.has(activeId)) return prev;
      const next = new Set(prev);
      next.delete(activeId);
      return next;
    });
  }, [activeId, view]);

  // Tabs restored from the last run start when first shown.
  useEffect(() => {
    if (activeId && view === "session") sessions.ensure(activeId).catch((e) => setError(String(e)));
  }, [activeId, view]);

  // New tabs are Claude with learning memory: plain Claude tabs got no recall
  // or write-back, and they were what ⌘T, the welcome page and folders opened.
  const create = useCallback(
    async (
      cwd?: string,
      kind?: "claude" | "agent" | "shell" | "engine" | "worktree" | "command",
      engine?: string,
      agent?: string,
      command?: string,
    ) => {
      setError(null);
      // No kind given (New, ⌘T, the welcome page, a folder): what the person picked in the New menu.
      if (!kind) ({ kind, engine, command } = newKind());
      try {
        await saveQueueRef.current;
        ++listSeqRef.current;
        const s = await (kind === "command" && command
          ? sessions.createCommand(command, cwd)
          : kind === "engine" && engine
            ? sessions.createEngine(engine, cwd)
            : kind === "agent"
              ? sessions.createAgent(cwd, agent)
              : kind === "shell"
                ? sessions.createShell(cwd)
                : kind === "worktree"
                  ? sessions.createWorktree(cwd)
                  : sessions.create(cwd));
        setList((prev) => reconciler.upsert(prev, s));
        setActiveId(s.id);
        setView("session");
      } catch (e) {
        setError(String(e));
      }
    },
    [reconciler],
  );

  // A tab running one of the person's custom agents, in the default folder like New.
  const createCustom = useCallback(
    async (id: string) => {
      setError(null);
      try {
        await saveQueueRef.current;
        ++listSeqRef.current;
        const s = await sessions.createCustom(id);
        setList((prev) => reconciler.upsert(prev, s));
        setActiveId(s.id);
        setView("session");
      } catch (e) {
        setError(String(e));
      }
    },
    [reconciler],
  );

  // "Open a project folder instead" on a tab that would start in home.
  useEffect(() => {
    const open = (e: Event) => void create((e as CustomEvent<string>).detail);
    const reload = () => {
      const seq = saveSeqRef.current;
      void sessions
        .list()
        .then((r) => {
          if (saveSeqRef.current === seq) applySettings(r.settings);
        })
        .catch(() => {});
    };
    window.addEventListener(NEW_TAB_EVENT, open);
    window.addEventListener(SETTINGS_CHANGED_EVENT, reload);
    return () => {
      window.removeEventListener(NEW_TAB_EVENT, open);
      window.removeEventListener(SETTINGS_CHANGED_EVENT, reload);
    };
  }, [applySettings, create]);

  const close = useCallback(
    async (id: string) => {
      const { list: current } = state.current;
      const i = current.findIndex((s) => s.id === id);
      const rest = current.filter((s) => s.id !== id);
      ++listSeqRef.current;
      reconciler.forget(id);
      setList(rest);
      setActiveId((active) => (active === id ? (rest[Math.min(i, rest.length - 1)]?.id ?? null) : active));
      try {
        await sessions.close(id);
      } catch (e) {
        setError(String(e));
      }
    },
    [reconciler],
  );

  const select = useCallback((id: string) => {
    setActiveId(id);
    setView("session");
    setSessionsOpen(false);
  }, []);

  const reopen = useCallback(
    async (id: string) => {
      setSessionsOpen(false);
      setError(null);
      try {
        ++listSeqRef.current;
        const s = await sessions.reopen(id);
        setList((prev) => reconciler.upsert(prev, s));
        setActiveId(s.id);
        setView("session");
      } catch (e) {
        setError(String(e));
      }
    },
    [reconciler],
  );

  const rename = useCallback((id: string, title: string) => {
    setList((prev) => prev.map((s) => (s.id === id ? { ...s, title } : s)));
    sessions.rename(id, title).catch((e) => setError(String(e)));
  }, []);

  const saveSettings = useCallback(
    async (next: Settings) => {
      const seq = ++saveSeqRef.current;
      applySettings(next);
      setSwitching(true);
      let failure: unknown = null;
      const run = saveQueueRef.current.then(async () => {
        try {
          ++listSeqRef.current;
          const r = await sessions.setSettings(next);
          if (saveSeqRef.current === seq) applySettings(r.settings);
          setList((prev) => reconciler.reconcileList(prev, r.sessions));
          setView("session");
        } catch (e) {
          failure = e;
          if (saveSeqRef.current === seq) {
            void sessions
              .list()
              .then((r) => {
                if (saveSeqRef.current === seq) applySettings(r.settings);
              })
              .catch(() => {});
          }
        } finally {
          setSwitching(false);
        }
      });
      saveQueueRef.current = run;
      await run;
      if (failure !== null) throw failure;
    },
    [applySettings, reconciler],
  );

  // Native menu: ⌘T, ⌘W, ⌘O, ⌘1–9, ⌘⇧[ ], ⌘, (on Windows and Linux, the same
  // from the keyboard: see shortcuts.ts).
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let alive = true;
    const onMenu = (payload: string) => {
      const { list: current, activeId: active } = state.current;
      const at = current.findIndex((s) => s.id === active);
      if (payload === "session:new") void create();
      else if (payload === "session:shell") void create(undefined, "shell");
      else if (payload === "session:list") setSessionsOpen((v) => !v);
      else if (payload === "session:sidebar") sidebarShortcut();
      else if (payload === "session:close") {
        if (active) void close(active);
      } else if (payload === "session:settings") setView("settings");
      else if (payload === "session:next" || payload === "session:prev") {
        if (current.length === 0) return;
        const step = payload === "session:next" ? 1 : -1;
        select(current[(at + step + current.length) % current.length].id);
      } else if (payload.startsWith("session:goto:")) {
        const n = Number(payload.slice("session:goto:".length));
        // ⌘9 is the last tab, as in browsers and Warp.
        const target = n === 9 ? current[current.length - 1] : current[n - 1];
        if (target) select(target.id);
      }
    };
    void import("@tauri-apps/api/event").then(({ listen }) =>
      listen<string>("menu", ({ payload }) => onMenu(payload)).then((off) => (alive ? (unlisten = off) : off())),
    );
    // Before the terminal sees it (capture), so Ctrl+Shift+T opens a tab from anywhere.
    const onKey = (e: KeyboardEvent) => {
      const item = shortcutFor(e);
      if (!item) return;
      e.preventDefault();
      e.stopPropagation();
      if (!e.repeat || item === "session:next" || item === "session:prev") onMenu(item);
    };
    if (!isApple) window.addEventListener("keydown", onKey, true);
    return () => {
      alive = false;
      unlisten?.();
      window.removeEventListener("keydown", onKey, true);
    };
  }, [create, close, select, sidebarShortcut]);

  useEffect(() => {
    if (settings) applyTheme(settings.theme);
  }, [settings]);

  // The desktop's own text size (saved on this Mac, not in the Mac's settings file).
  useEffect(() => applyTextScale(desktopTextScale()), []);

  // Settings that apply at once (theme, keep awake), outside the Save button.
  // Optimistically applied and serialized through `saveQueueRef` so rapid toggles
  // or immediate close/reopen never read stale settings or reorder backend writes.
  const savePatch = useCallback(
    (patch: Partial<Settings>): Promise<void> => {
      if (patch.theme) applyTheme(patch.theme); // show it now; saving only persists it
      const current = settingsRef.current;
      if (!current) return Promise.resolve();
      const next: Settings = { ...current, ...patch };
      // A new mode restarts the open tabs: show it, and take the restarted list.
      const switchingMode = patch.mode !== undefined && patch.mode !== current.mode;
      const seq = ++saveSeqRef.current;
      applySettings(next);
      if (switchingMode) setSwitching(true);
      const run = saveQueueRef.current.then(async () => {
        try {
          if (switchingMode) ++listSeqRef.current;
          const saved = await sessions.setSettings(next);
          if (saveSeqRef.current === seq) applySettings(saved.settings);
          if (switchingMode) setList((prev) => reconciler.reconcileList(prev, saved.sessions));
        } catch (e) {
          setError(String(e));
          if (saveSeqRef.current === seq) {
            void sessions
              .list()
              .then((r) => {
                if (saveSeqRef.current === seq) applySettings(r.settings);
              })
              .catch(() => {});
          }
        } finally {
          if (switchingMode) setSwitching(false);
        }
      });
      saveQueueRef.current = run;
      return run;
    },
    [applySettings, reconciler],
  );

  // A shell tab has no conversation: its Files panel lists only what was made or uploaded there.
  const filesSession = list.find((s) => s.id === activeId) ?? null;

  return (
    <div className="relative flex h-full flex-col bg-canvas text-fg">
      <TitleBar
        sessions={list}
        done={done}
        activeId={activeId}
        view={view}
        onSelect={select}
        onNew={(cwd) => void create(cwd)}
        onAgent={() => void create(undefined, "agent")}
        onEngine={(engine) => void create(undefined, "engine", engine)}
        onClaudeAgent={(agent) => void create(undefined, "agent", undefined, agent)}
        defaultAgent={settings?.agent ?? null}
        onDefaultAgent={(agent) => void savePatch({ agent })}
        customAgents={settings?.custom_agents ?? []}
        onCustomAgent={(id) => void createCustom(id)}
        onCustomAgents={(custom_agents) => void savePatch({ custom_agents })}
        onShell={() => void create(undefined, "shell")}
        onWorktree={(cwd) => void create(cwd, "worktree")}
        customCommands={settings?.custom_commands ?? []}
        onCommand={(id, cwd) => void create(cwd, "command", undefined, undefined, id)}
        onSaveCustomCommands={(custom_commands) => void savePatch({ custom_commands })}
        onClose={(id) => void close(id)}
        onRename={rename}
        onView={(v) => setView((cur) => (cur === v ? "session" : v))}
        onMemory={() => openSettings("knowledge")}
        onUsage={() => {
          openKnowledgeOn("usage");
          openSettings("knowledge");
        }}
        onTeam={() => openSettings("team")}
        onPhone={() => openSettings("phone")}
        microbrowserOpen={microbrowser && !mbMinimized}
        browserBusy={live.runs.some((r) => !r.done)}
        browserOpen={browserOpen}
        onMicrobrowser={() => {
          if (microbrowser && mbMinimized) minimizeMicrobrowser(false);
          else setMicrobrowser((v) => !v);
        }}
        filesOpen={files}
        onFiles={() => setFiles((v) => !v)}
        sidebarOpen={sidebar.open}
        onSidebar={toggleSidebar}
      />
      {sessionsOpen && (
        <SessionsPanel
          onSelect={select}
          onReopen={(id) => void reopen(id)}
          onCloseSession={(id) => void close(id)}
          onNew={() => {
            setSessionsOpen(false);
            void create();
          }}
          onClose={() => setSessionsOpen(false)}
        />
      )}
      {error && (
        <div
          role="alert"
          className="flex items-center justify-between gap-3 border-b border-line bg-danger-soft px-4 py-2 text-[length:calc(12.5px*var(--cs-text,1))] text-danger"
        >
          <span>{error}</span>
          <button type="button" onClick={() => setError(null)} aria-label="Dismiss" className="rounded p-0.5 hover:bg-danger-soft">
            <X size={14} strokeWidth={2} />
          </button>
        </div>
      )}
      {settings && <NoAgentBanner claudePath={settings.claude_path} onSetUp={() => openSettings("general")} />}
      {switching && (
        <div data-testid="mode-switching" className="flex items-center gap-2 border-b border-line bg-accent-soft px-4 py-2 text-[length:calc(12.5px*var(--cs-text,1))] text-fg">
          <span className="size-1.5 rounded-full bg-accent cs-pulse" /> Restarting open sessions in the new mode…
        </div>
      )}

      <div className="relative flex min-h-0 flex-1">
      {sidebar.open && (
        <SessionsSidebar
          sessions={list}
          done={done}
          activeId={activeId}
          showingSession={view === "session"}
          width={sidebar.width}
          onWidth={setSidebarWidth}
          onHide={toggleSidebar}
          onSelect={select}
          onClose={(id) => void close(id)}
          onRename={rename}
          onReopen={(id) => void reopen(id)}
        />
      )}
      <main className={`relative min-h-0 min-w-0 flex-1 bg-surface ${files && filesMax && filesSession ? "hidden" : ""}`}>
        {list.map((s) => {
          const shown = view === "session" && s.id === activeId;
          return (
            <div key={s.id} data-testid={shown ? "session-active" : undefined} className={shown ? "absolute inset-0" : "hidden"}>
              <ErrorBoundary label={s.shell ? "The shell" : "This session"} resetKey={s.id}>
                {s.mode === "terminal" ? (
                  <Suspense fallback={null}>
                    <TerminalView session={s} active={shown} />
                  </Suspense>
                ) : (
                  <ChatView session={s} />
                )}
              </ErrorBoundary>
            </div>
          );
        })}

        {view === "session" && list.length === 0 && (
          <Welcome onNew={() => void create()} onFolder={(cwd) => void create(cwd)} onReopen={(id) => void reopen(id)} />
        )}

        {view === "settings" && settings && (
          <div className="cs-no-scrollbar absolute inset-0 overflow-y-auto bg-canvas">
            <Suspense fallback={null}>
              <SettingsPanel
                key={settingsOpen.n}
                initialTab={settingsOpen.tab}
                settings={settings}
                onSave={saveSettings}
                onPatch={savePatch}
                onClose={() => setView("session")}
              />
            </Suspense>
          </div>
        )}

        {view === "projects" && (
          <div className="cs-no-scrollbar absolute inset-0 overflow-y-auto bg-canvas">
            <Suspense fallback={null}>
              <ProjectsPanel />
            </Suspense>
          </div>
        )}
        {view === "studio" && (
          <div className="absolute inset-0 overflow-hidden bg-canvas">
            <Suspense fallback={null}>
              <StudioApp
                onOpenSession={(id) => {
                  setActiveId(id);
                  setView("session");
                }}
              />
            </Suspense>
          </div>
        )}
        {view === "tasks" && (
          <div className="absolute inset-0 overflow-hidden">
            <Suspense fallback={null}>
              <TasksApp />
            </Suspense>
          </div>
        )}
      </main>
      {files && (
        <div
          style={filesMax && filesSession ? undefined : { width: `min(${filesWidth}px, calc(100vw - ${FILES_LEAVE}px))` }}
          className={`relative border-l border-line ${filesMax && filesSession ? "min-w-0 flex-1" : "shrink-0"}`}
        >
          {!filesMax && <WidthHandle width={filesWidth} onWidth={setFilesWidth} />}
          {filesSession ? (
            <Suspense fallback={null}>
              <FilesPanel
                session={filesSession}
                layout="docked"
                maximized={filesMax}
                onMaximize={() => setFilesMax((v) => !v)}
                onClose={() => setFiles(false)}
              />
            </Suspense>
          ) : (
            <div className="flex h-full flex-col items-center justify-center gap-3 px-8 text-center text-[length:calc(13px*var(--cs-text,1))] text-subtle">
              Open a session to see and edit the files it touched.
              <button type="button" onClick={() => setFiles(false)} className="text-[length:calc(12.5px*var(--cs-text,1))] font-medium text-dim hover:text-fg">
                Close
              </button>
            </div>
          )}
        </div>
      )}
      {pluginId && (
        <div
          data-testid="plugin-panel"
          style={{ width: `min(${pluginWidth}px, calc(100vw - ${FILES_LEAVE}px))` }}
          className="relative shrink-0 border-l border-line"
        >
          <WidthHandle
            width={pluginWidth}
            onWidth={setPluginWidth}
            storageKey="cs.plugin.width"
            label="Resize the plugin panel"
            testid="plugin-width-handle"
            min={PLUGIN_MIN}
            usual={() => Math.round(window.innerWidth / 2)}
          />
          <PluginView id={pluginId} visible onClose={() => setPluginId(null)} />
        </div>
      )}
      {microbrowser && !mbMinimized && (
        <MicrobrowserPip
          runs={live.runs}
          suggestUrl={live.runs.at(-1)?.base_url}
          onClose={() => setMicrobrowser(false)}
          onMinimize={() => minimizeMicrobrowser(true)}
        />
      )}
      </div>
    </div>
  );
}

/** The Files panel is at least this wide, and leaves this much of the window to the session. */
const FILES_MIN = 320;
const FILES_LEAVE = 280;
/** A plugin panel (the Video Editor) is at least this wide. */
const PLUGIN_MIN = 420;

/** The Files panel's left edge: drag to resize, double-click for the usual width. */
function WidthHandle(props: {
  width: number;
  onWidth: (w: number) => void;
  /** Defaults: the Files panel. */
  storageKey?: string;
  label?: string;
  testid?: string;
  min?: number;
  /** The width a double-click puts back. */
  usual?: () => number;
}): React.JSX.Element {
  const min = props.min ?? FILES_MIN;
  const clamp = (w: number) => Math.round(Math.max(min, Math.min(w, window.innerWidth - FILES_LEAVE)));
  const save = (w: number) => {
    props.onWidth(w);
    try {
      localStorage.setItem(props.storageKey ?? "cs.files.width", String(w));
    } catch {
      /* not kept */
    }
  };
  return (
    <div
      role="separator"
      aria-orientation="vertical"
      aria-label={props.label ?? "Resize the Files panel"}
      data-testid={props.testid ?? "files-width-handle"}
      onDoubleClick={() => save(clamp(props.usual ? props.usual() : 760))}
      onPointerDown={(e) => {
        e.preventDefault();
        const startX = e.clientX;
        // What's on screen (the window may have shrunk since it was set).
        const start = clamp(props.width);
        let last = start;
        const move = (ev: PointerEvent) => {
          last = clamp(start + startX - ev.clientX);
          props.onWidth(last);
        };
        const up = () => {
          window.removeEventListener("pointermove", move);
          window.removeEventListener("pointerup", up);
          document.body.style.cursor = "";
          save(last);
        };
        document.body.style.cursor = "col-resize";
        window.addEventListener("pointermove", move);
        window.addEventListener("pointerup", up);
      }}
      className="absolute inset-y-0 -left-[3px] z-10 w-[6px] cursor-col-resize hover:bg-accent/40 active:bg-accent/60"
    />
  );
}

/** Shown when no session is open: start one, or pick up a recent one. */
function Welcome(props: { onNew: () => void; onFolder: (cwd: string) => void; onReopen: (id: string) => void }): React.JSX.Element {
  const { entries } = useHistory();
  const recent = (entries ?? []).filter((e) => !e.open).slice(0, 5);
  const [folder, setFolder] = useState("");
  return (
    <div className="cs-no-scrollbar h-full overflow-y-auto">
      <div className="mx-auto flex max-w-xl flex-col gap-8 px-6 pt-[14vh] pb-12">
        <div className="flex flex-col items-start gap-4">
          <Logo size={40} />
          <div>
            <h1 className="text-[length:calc(22px*var(--cs-text,1))] font-semibold tracking-tight text-balance">Start a Claude session</h1>
            <p className="mt-1 text-[length:calc(13.5px*var(--cs-text,1))] text-dim">Each tab runs Claude Code in a folder. Switch tabs any time with {appKeys("⌘1–9")}.</p>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              data-testid="start-first"
              onClick={props.onNew}
              className="flex items-center gap-1.5 rounded-lg bg-ink px-3.5 py-2 text-[length:calc(13px*var(--cs-text,1))] font-medium text-ink-fg hover:opacity-90"
            >
              <Plus size={15} strokeWidth={2} /> New session <kbd className="ml-1 border-transparent bg-white/15 text-ink-fg">{appKeys("⌘T")}</kbd>
            </button>
            <form
              onSubmit={(e) => {
                e.preventDefault();
                if (folder.trim()) props.onFolder(folder.trim());
              }}
              className="flex items-center gap-1.5 rounded-lg border border-line bg-canvas pl-2.5 focus-within:border-accent"
            >
              <FolderOpen size={14} strokeWidth={1.8} className="text-subtle" />
              <input
                aria-label="Start in folder"
                value={folder}
                onChange={(e) => setFolder(e.target.value)}
                placeholder="or a folder: ~/code/app"
                className="w-52 bg-transparent py-2 pr-2.5 font-mono text-[length:calc(12px*var(--cs-text,1))] outline-none placeholder:text-subtle"
              />
            </form>
          </div>
        </div>

        <DashboardStrip />

        {recent.length > 0 && (
          <section>
            <h2 className="mb-1 px-3 text-[length:calc(11px*var(--cs-text,1))] font-semibold tracking-[0.08em] text-subtle uppercase">Recent sessions</h2>
            <div className="-mx-0">
              {recent.map((e) => (
                <SessionRow key={e.id} entry={e} onOpen={() => props.onReopen(e.id)} />
              ))}
            </div>
          </section>
        )}
      </div>
    </div>
  );
}
