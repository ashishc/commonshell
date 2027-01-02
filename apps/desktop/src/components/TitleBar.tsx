import {
  Wrench,
  ChevronDown,
  Clapperboard,
  Puzzle,
  GitBranch,
  PanelLeft,
  Pencil,
  Clock,
  FileCode2,
  Globe,
  Pin,
  SlidersHorizontal,
  Smartphone,
  Plus,
  Settings,
  Sparkles,
  SquareTerminal,
  Star,
  Terminal,
  Trash2,
  X,
} from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { APPS, loadBrowserPin, loadPins, saveBrowserPin, savePins, type AppId } from "../apps";
import { appKeys, computer, macWindow, prettyPath } from "../format";
import { CUSTOM_AGENT_CLIS, sessions, type AgentInfo, type CustomAgent, type CustomCommand, type EngineInfo, type SessionInfo, type SessionStatus } from "../sessions";
import { showPlugin, usePlugins } from "../plugins";
import { newDefault, saveNewDefault, useNewDefault, type NewDefault } from "../newDefault";
import { Logo } from "./Logo";
import { PluginsDialog } from "./PluginsDialog";
import { ScheduleDialog } from "./ScheduleDialog";
import { TokensSavedButton } from "./SavingsChip";
import { UpdateButton } from "./UpdateControl";

/** What a tab's LED shows: the session status, or "done" for work finished while you were on another tab. */
export type Led = SessionStatus | "done";

export const STATUS_DOT: Record<Led, string> = {
  stopped: "bg-subtle/60",
  starting: "bg-accent/60 cs-pulse",
  ready: "bg-ok/50",
  busy: "bg-accent cs-working",
  waiting: "bg-accent ring-[3px] ring-accent/30",
  done: "bg-ok ring-[3px] ring-ok/35",
  exited: "bg-danger",
};

export const STATUS_LABEL: Record<Led, string> = {
  stopped: "Not started",
  starting: "Starting",
  ready: "Ready",
  busy: "Working",
  waiting: "Needs your approval",
  done: "Done working",
  exited: "Stopped",
};

type View = "session" | "settings" | "tasks" | "projects" | "studio" | "plugin";

/**
 * The window's title bar: logo, the sidebar toggle, the session tabs (like Warp), and
 * app actions. It sits under the macOS window buttons (overlay title bar), so
 * its empty areas drag the window.
 */
export function TitleBar(props: {
  sessions: SessionInfo[];
  /** Tabs whose finished work you haven't looked at yet. */
  done: ReadonlySet<string>;
  activeId: string | null;
  view: View;
  onSelect: (id: string) => void;
  onNew: (cwd?: string) => void;
  onAgent: () => void;
  /** Open a tab running another coding agent (an engine id). */
  onEngine: (engine: string) => void;
  /** Start a Commonshell agent tab running one of the Claude Code agents on this Mac. */
  onClaudeAgent?: (agent: string) => void;
  /** The Claude Code agent new Commonshell agent tabs run (Settings → Default agent). */
  defaultAgent?: string | null;
  /** Make it the default agent (null: none). */
  onDefaultAgent?: (agent: string | null) => void;
  /** The agents the person made (Settings `custom_agents`). */
  customAgents?: CustomAgent[];
  /** Open a tab running one of them, by id. */
  onCustomAgent?: (id: string) => void;
  /** Save the list after one is added or deleted. */
  onCustomAgents?: (list: CustomAgent[]) => void;
  onShell: () => void;
  /** A new Claude tab in its own git worktree of the repo `cwd` is in. */
  onWorktree: (cwd?: string) => void;
  /** User-configured shell commands shown in the New ▾ dropdown. */
  customCommands?: CustomCommand[];
  /** Launch a configured custom command tab by id. */
  onCommand?: (id: string, cwd?: string) => void;
  /** Persist updated custom commands to settings. */
  onSaveCustomCommands?: (commands: CustomCommand[]) => void;
  onClose: (id: string) => void;
  onRename: (id: string, title: string) => void;
  onView: (view: "settings" | "tasks" | "projects" | "studio") => void;
  /** Opens Settings on the Phone section (pairing the phone app). */
  onPhone: () => void;
  /** Opens Settings on the Memory and Teams sections. */
  onMemory: () => void;
  /** Opens where token use and savings are shown. */
  onUsage?: () => void;
  onTeam: () => void;
  microbrowserOpen: boolean;
  /** A test is running in the browser: its button is highlighted. */
  browserBusy?: boolean;
  /** The shared browser is open (driven by hand, by Claude, or from the phone). */
  browserOpen?: boolean;
  onMicrobrowser: () => void;
  filesOpen: boolean;
  onFiles: () => void;
  /** The left sessions sidebar (⌘B): shown, and its toggle. */
  sidebarOpen?: boolean;
  onSidebar?: () => void;
}): React.JSX.Element {
  const [editing, setEditing] = useState<string | null>(null);
  const [scheduling, setScheduling] = useState(false);
  const [configuringCommands, setConfiguringCommands] = useState(false);
  const customCommands = props.customCommands ?? [];
  const defaultNew = useNewDefault();
  const [engineLabels, setEngineLabels] = useState<Record<string, string>>({});
  const activeCwd = props.sessions.find((s) => s.id === props.activeId)?.cwd ?? "";
  const [pins, setPins] = useState<AppId[]>(loadPins);
  const [browserPinned, setBrowserPinned] = useState(loadBrowserPin);
  const toggleBrowserPin = () =>
    setBrowserPinned((v) => {
      saveBrowserPin(!v);
      return !v;
    });
  const browserLed: "pulse" | "on" | undefined = props.browserBusy ? "pulse" : props.browserOpen ? "on" : undefined;
  const togglePin = (id: AppId) =>
    setPins((p) => {
      const next = APPS.filter((a) => (a.id === id ? !p.includes(id) : p.includes(a.id))).map((a) => a.id);
      savePins(next);
      return next;
    });
  const open: Record<AppId, () => void> = {
    projects: () => props.onView("projects"),
    studio: () => props.onView("studio"),
    schedule: () => setScheduling(true),
    memory: props.onMemory,
    team: props.onTeam,
    files: props.onFiles,
    usage: props.onUsage ?? props.onMemory,
    settings: () => props.onView("settings"),
  };
  const pressed: Partial<Record<AppId, boolean>> = {
    projects: props.view === "projects",
    studio: props.view === "studio",
    files: props.filesOpen,
    settings: props.view === "settings",
  };
  // Settings keeps its place at the right end; other pinned apps follow Tools.
  const pinnedApps = APPS.filter((a) => pins.includes(a.id) && a.id !== "settings");
  const tabsRef = useRef<HTMLDivElement>(null);
  // Keep the active tab in view when it changes (⌘1…9, a new tab, the sidebar).
  useEffect(() => {
    tabsRef.current?.querySelector<HTMLElement>('[role="tab"][aria-selected="true"]')?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [props.activeId, props.view, props.sessions.length]);

  return (
    <>
      <header
        data-tauri-drag-region
        data-testid="session-tabs"
        className={`flex h-11 shrink-0 items-center gap-1 border-b border-line bg-canvas pr-2 select-none ${
          macWindow ? "pl-[78px]" : "pl-2"
        }`}
      >
        <div data-tauri-drag-region className="flex items-center gap-2 pr-2 pl-1.5">
          <Logo size={20} />
          <span data-tauri-drag-region className="hidden whitespace-nowrap text-[length:calc(13px*var(--cs-text,1))] font-semibold tracking-tight min-[960px]:inline">
            Commonshell
          </span>
        </div>

        <TokensSavedButton onClick={props.onUsage ?? props.onMemory} />

        <div data-tauri-drag-region className="min-w-0 flex-1" />

        <ToolsMenu
          pressed={APPS.some((a) => pressed[a.id] && !pins.includes(a.id))}
          tools={APPS.map((a) => ({
            id: a.id,
            label: a.label,
            hint: a.hint,
            icon: <a.icon size={15} strokeWidth={1.8} />,
            onClick: open[a.id],
            pinned: pins.includes(a.id),
          }))}
          onPin={togglePin}
          browser={{
            open: props.microbrowserOpen,
            busy: !!props.browserBusy,
            led: browserLed,
            onClick: props.onMicrobrowser,
            pinned: browserPinned,
            onPin: toggleBrowserPin,
          }}
          onPhone={props.onPhone}
        />
        <div className="mx-1.5 h-5 w-px bg-line" />
        {pinnedApps.map((a) => (
          <ToolbarButton
            key={a.id}
            testid={a.id === "files" ? "files-toggle" : `toolbar-app-${a.id}`}
            label={a.label}
            hint={a.id === "files" ? "files this session touched" : a.hint.toLowerCase()}
            pressed={pressed[a.id]}
            onClick={open[a.id]}
            showLabel
            icon={a.id === "files" ? <FileCode2 size={15} strokeWidth={1.8} /> : <a.icon size={15} strokeWidth={1.8} />}
          />
        ))}
        {browserPinned && (
          <ToolbarButton
            testid="toolbar-browser"
            label="Browser"
            hint="watch web tests"
            pressed={props.microbrowserOpen}
            busy={props.browserBusy}
            led={browserLed}
            ledLabel={props.browserBusy ? "a test is running in the microbrowser" : "the microbrowser is open"}
            onClick={props.onMicrobrowser}
            showLabel
            icon={<Globe size={15} strokeWidth={1.8} />}
          />
        )}
        {pins.includes("settings") && (
          <ToolbarButton
            testid="view-settings"
            label="Settings"
            hint={appKeys("⌘,")}
            pressed={props.view === "settings"}
            onClick={() => props.onView("settings")}
            icon={<Settings size={15} strokeWidth={1.8} />}
          />
        )}
        <UpdateButton />
      </header>
      <div className="flex min-w-0 items-center gap-2 border-b border-line bg-canvas px-2">
          {props.onSidebar && (
            <ToolbarButton
              testid="sidebar-toggle"
              label={props.sidebarOpen ? "Hide the sidebar" : "Show the sidebar"}
              hint={appKeys("⌘B")}
              pressed={props.sidebarOpen}
              onClick={props.onSidebar}
              icon={<PanelLeft size={15} strokeWidth={1.8} />}
            />
          )}
          <div
            ref={tabsRef}
            data-tauri-drag-region
            role="tablist"
            data-testid="session-tablist"
            // A mouse wheel only scrolls up and down; turn that into left-right so the tabs scroll.
            onWheel={(e) => {
              if (Math.abs(e.deltaY) > Math.abs(e.deltaX)) e.currentTarget.scrollLeft += e.deltaY;
            }}
            className="flex min-w-0 shrink items-center gap-1 overflow-x-auto overflow-y-hidden py-1 cs-no-scrollbar"
          >
            {props.sessions.map((s, i) => {
              const active = props.view === "session" && s.id === props.activeId;
              const led: Led = s.status === "ready" && props.done.has(s.id) ? "done" : s.status;
              const cmdLabel = s.custom_command
                ? (customCommands.find((c) => c.id === s.custom_command)?.label ?? s.custom_command)
                : null;
              return (
                <div
                  key={s.id}
                  role="tab"
                  aria-selected={active}
                  data-testid={`session-tab-${i}`}
                  title={`${prettyPath(s.worktree?.repo ?? s.cwd)}${s.worktree ? ` · branch ${s.worktree.branch}` : ""}${s.agent ? " · Commonshell agent" : ""}${s.shell ? " · Shell" : ""}${cmdLabel ? ` · ${cmdLabel}` : ""} · ${s.shell || s.custom_command ? (s.status === "exited" ? "Exited" : "Running") : STATUS_LABEL[led]}${i < 9 ? ` · ${appKeys(`⌘${i + 1}`)}` : ""}`}
                  onClick={() => props.onSelect(s.id)}
                  onDoubleClick={() => setEditing(s.id)}
                  onAuxClick={(e) => e.button === 1 && props.onClose(s.id)}
                  className={`group relative flex h-7 max-w-52 min-w-24 shrink-0 cursor-default items-center gap-2 rounded-md pr-1 pl-2.5 text-[length:calc(12.5px*var(--cs-text,1))] transition-colors ${
                    active
                      ? "bg-surface text-fg shadow-card ring-1 ring-line"
                      : "text-dim hover:bg-raised hover:text-fg"
                  }`}
                >
                  {active && <span className="absolute inset-x-2.5 -bottom-1 h-[2px] rounded-full bg-accent" />}
                  <span
                    data-testid={`session-led-${i}`}
                    data-led={led}
                    className={`size-1.5 shrink-0 rounded-full ${STATUS_DOT[led]}`}
                    aria-label={STATUS_LABEL[led]}
                  />
                  {s.shell && (
                    <SquareTerminal size={12} strokeWidth={2} className="shrink-0 text-dim" aria-label="Shell" />
                  )}
                  {s.worktree && (
                    <GitBranch
                      size={12}
                      strokeWidth={2}
                      className="shrink-0 text-dim"
                      aria-label={`Branch ${s.worktree.branch}`}
                      data-testid={`session-branch-${i}`}
                    />
                  )}
                  {s.agent && (!s.engine || s.engine === "antigravity") && (
                    <Sparkles size={11} strokeWidth={2} className="shrink-0 text-accent-ink" aria-label="Commonshell agent" />
                  )}
                  {s.engine && (
                    <span
                      data-testid={`session-engine-${i}`}
                      className="shrink-0 rounded bg-accent-soft px-1 text-[length:calc(10px*var(--cs-text,1))] font-semibold tracking-wide text-accent-ink uppercase"
                      aria-label={`Runs ${s.engine}`}
                    >
                      {s.engine}
                    </span>
                  )}
                  {cmdLabel && (
                    <span
                      data-testid={`session-command-${i}`}
                      className="shrink-0 rounded bg-accent-soft px-1 text-[length:calc(10px*var(--cs-text,1))] font-semibold tracking-wide text-accent-ink"
                      aria-label={`Runs ${cmdLabel}`}
                    >
                      {cmdLabel}
                    </span>
                  )}
                  {editing === s.id ? (
                    <RenameInput
                      initial={s.title}
                      onDone={(title) => {
                        setEditing(null);
                        if (title && title !== s.title) props.onRename(s.id, title);
                      }}
                    />
                  ) : (
                    <span className="min-w-0 flex-1 truncate">{s.title}</span>
                  )}
                  <button
                    type="button"
                    aria-label={`Close ${s.title}`}
                    data-testid={`session-close-${i}`}
                    onClick={(e) => {
                      e.stopPropagation();
                      props.onClose(s.id);
                    }}
                    className={`grid size-5 shrink-0 place-items-center rounded text-subtle hover:bg-raised hover:text-fg ${
                      active ? "" : "opacity-0 group-hover:opacity-100"
                    }`}
                  >
                    <X size={12} strokeWidth={2} />
                  </button>
                </div>
              );
            })}
          </div>
        <div className="relative flex shrink-0 items-center rounded-md border border-line bg-surface">
          <button
            type="button"
            data-testid="session-new"
            aria-label="New session"
            title={`New ${newLabel(defaultNew, engineLabels, props.defaultAgent, customCommands)} (${appKeys("⌘T")})`}
            onClick={() => props.onNew()}
            className="flex h-7 items-center gap-1.5 rounded-l-md pr-2 pl-2 text-[length:calc(12.5px*var(--cs-text,1))] font-medium text-fg hover:bg-raised"
          >
            <Plus size={15} strokeWidth={2} />
            New
          </button>
          <span className="h-4 w-px bg-line" aria-hidden="true" />
          <AgentMenu
            onAgent={props.onAgent}
            onPick={(id) => (id === "claude" ? props.onAgent() : props.onEngine(id))}
            onEngines={setEngineLabels}
            onClaudeAgent={(a) => props.onClaudeAgent?.(a)}
            defaultAgent={props.defaultAgent ?? null}
            onDefaultAgent={(a) => props.onDefaultAgent?.(a)}
            customAgents={props.customAgents ?? []}
            onCustomAgent={(id) => props.onCustomAgent?.(id)}
            onCustomAgents={(list) => props.onCustomAgents?.(list)}
            onShell={props.onShell}
            onWorktree={() => props.onWorktree(activeCwd || undefined)}
            onSchedule={() => setScheduling(true)}
            customCommands={customCommands}
            onCommand={(id) => props.onCommand?.(id)}
            onConfigureCommands={() => setConfiguringCommands(true)}
          />
        </div>
      </div>
    {scheduling && <ScheduleDialog cwd={activeCwd} onClose={() => setScheduling(false)} />}
    {configuringCommands && (
      <CustomCommandsDialog
        commands={customCommands}
        onSave={(next) => props.onSaveCustomCommands?.(next)}
        onClose={() => setConfiguringCommands(false)}
      />
    )}
    </>
  );
}

/** "Commonshell agent", "shell", a custom command's label, or the agent's name: what New opens. */
function newLabel(
  d: NewDefault,
  labels: Record<string, string>,
  agent?: string | null,
  customCommands?: CustomCommand[],
): string {
  if (d === "agent") return agent ? `${agent} agent` : "Commonshell agent";
  if (d === "shell") return "shell";
  if (d.startsWith("command:")) {
    const id = d.slice("command:".length);
    return customCommands?.find((c) => c.id === id)?.label ?? id;
  }
  const id = d.slice("engine:".length);
  return `${labels[id] ?? id} session`;
}

/** The coding agents a new agent tab can run: Claude Code, Antigravity, OpenCode, Kiro, Codex, … */
function AgentMenu(props: {
  onPick: (engine: string) => void;
  onEngines: (labels: Record<string, string>) => void;
  onAgent: () => void;
  onClaudeAgent: (agent: string) => void;
  defaultAgent: string | null;
  onDefaultAgent: (agent: string | null) => void;
  customAgents: CustomAgent[];
  onCustomAgent: (id: string) => void;
  onCustomAgents: (list: CustomAgent[]) => void;
  onShell: () => void;
  onWorktree: () => void;
  onSchedule: () => void;
  customCommands: CustomCommand[];
  onCommand: (id: string) => void;
  onConfigureCommands: () => void;
}): React.JSX.Element {
  const [open, setOpen] = useState(false);
  // The "New custom agent" form, while it is open.
  const [adding, setAdding] = useState(false);
  const [engines, setEngines] = useState<EngineInfo[] | null>(null);
  const [agents, setAgents] = useState<AgentInfo[]>([]);
  const ref = useRef<HTMLDivElement>(null);
  // Lined up with the whole New button (its group), not just the arrow.
  const { menuRef, style } = useDropdown(
    open,
    () => setOpen(false),
    ref,
    "left",
    256,
    `${engines?.length ?? -1}:${props.customCommands.length}:${props.customAgents.length}:${adding}`,
    () => ref.current?.parentElement,
  );

  useEffect(() => {
    if (!open) {
      setAdding(false);
      return;
    }
    sessions
      .engines()
      .then((list) => {
        setEngines(list);
        props.onEngines(Object.fromEntries(list.map((e) => [e.id, e.label])));
      })
      .catch(() => setEngines([]));
    sessions
      .agents()
      .then(setAgents)
      .catch(() => setAgents([]));
  }, [open]);
  const choice = useNewDefault();
  const agyInstalled = engines?.some((e) => e.id === "antigravity" && e.installed) ?? false;
  // The star on each row: filled on what New opens now.
  const star = (testid: string, label: string, on: boolean, pick: () => void) => (
    <button
      type="button"
      data-testid={testid}
      aria-pressed={on}
      aria-label={on ? `${label} is what New opens` : `Make ${label} what New opens`}
      title={on ? "New opens this" : "Make default"}
      onClick={(e) => {
        e.stopPropagation();
        pick();
      }}
      className={`grid size-6 shrink-0 place-items-center rounded hover:bg-canvas ${on ? "text-accent-ink" : "text-subtle hover:text-fg"}`}
    >
      <Star size={13} strokeWidth={2} fill={on ? "currentColor" : "none"} />
    </button>
  );

  return (
    <div ref={ref} className="relative">
      <button
        type="button"
        data-testid="agent-menu"
        aria-label="More ways to start a session"
        aria-expanded={open}
        title="Other ways to start"
        onClick={() => setOpen((v) => !v)}
        className="grid h-7 w-6 place-items-center rounded-r-md text-dim hover:bg-raised hover:text-fg"
      >
        <ChevronDown size={13} strokeWidth={2} />
      </button>
      {open && createPortal(
        <div
          ref={menuRef}
          role="menu"
          data-testid="agent-menu-list"
          style={style}
          className="fixed z-50 w-64 overflow-y-auto overscroll-contain rounded-lg border border-line bg-surface p-1 shadow-pop"
        >
          <div className="flex items-center gap-1 rounded-md pr-1 hover:bg-raised">
          <button
            type="button"
            role="menuitem"
            data-testid="agent-start"
            onClick={() => {
              setOpen(false);
              props.onAgent();
            }}
            className="flex min-w-0 flex-1 items-start gap-2.5 rounded-md px-2 py-2 text-left"
          >
            <Sparkles size={14} strokeWidth={2} className="mt-0.5 shrink-0 text-accent-ink" />
            <span className="min-w-0">
              <span className="block text-[length:calc(13px*var(--cs-text,1))] font-medium text-fg">Commonshell agent</span>
              <span className="block text-[length:calc(11.5px*var(--cs-text,1))] leading-snug text-dim">Claude that remembers this project</span>
            </span>
          </button>
          {star("default-star-agent", "Commonshell agent", choice === "agent" && !props.defaultAgent, () => {
            saveNewDefault("agent");
            if (props.defaultAgent) props.onDefaultAgent(null);
          })}
          </div>
          {agyInstalled && (
            <div className="flex items-center gap-1 rounded-md pr-1 hover:bg-raised">
              <button
                type="button"
                role="menuitem"
                data-testid="engine-antigravity"
                onClick={() => {
                  setOpen(false);
                  props.onPick("antigravity");
                }}
                className="flex min-w-0 flex-1 items-start gap-2.5 rounded-md px-2 py-2 text-left"
              >
                <Sparkles size={14} strokeWidth={2} className="mt-0.5 shrink-0 text-accent-ink" />
                <span className="min-w-0">
                  <span className="block text-[length:calc(13px*var(--cs-text,1))] font-medium text-fg">
                    Commonshell agent · Antigravity
                  </span>
                  <span className="block text-[length:calc(11.5px*var(--cs-text,1))] leading-snug text-dim">
                    Antigravity that remembers this project
                  </span>
                </span>
              </button>
              {star("default-star-engine-antigravity", "Commonshell agent (Antigravity)", choice === "engine:antigravity", () =>
                saveNewDefault("engine:antigravity"),
              )}
            </div>
          )}
          {agents.length > 0 && (
            <div data-testid="your-agents">
              <p className="px-2 pt-1.5 pb-1 text-[length:calc(11px*var(--cs-text,1))] font-semibold tracking-[0.08em] text-subtle uppercase">
                Your agents
              </p>
              {agents.map((a) => (
                <div key={a.name} className="flex items-center gap-1 rounded-md pr-1 hover:bg-raised">
                  <button
                    type="button"
                    role="menuitem"
                    data-testid={`claude-agent-${a.name}`}
                    title={a.description || undefined}
                    onClick={() => {
                      setOpen(false);
                      props.onClaudeAgent(a.name);
                    }}
                    className="flex min-w-0 flex-1 items-center gap-2.5 rounded-md px-2 py-1.5 text-left text-[length:calc(13px*var(--cs-text,1))] text-fg"
                  >
                    <Sparkles size={13} strokeWidth={1.8} className="shrink-0 text-dim" />
                    <span className="truncate">{a.name}</span>
                    {a.source !== "user" && (
                      <span className="shrink-0 text-[length:calc(11px*var(--cs-text,1))] text-subtle">{a.source}</span>
                    )}
                  </button>
                  {star(`default-star-agent-${a.name}`, a.name, choice === "agent" && props.defaultAgent === a.name, () => {
                    saveNewDefault("agent");
                    props.onDefaultAgent(a.name);
                  })}
                </div>
              ))}
            </div>
          )}
          <button
            type="button"
            role="menuitem"
            data-testid="shell-new"
            onClick={() => {
              setOpen(false);
              props.onShell();
            }}
            className="flex w-full items-center justify-between gap-2 rounded-md px-2 py-2 text-left text-[length:calc(13px*var(--cs-text,1))] text-fg hover:bg-raised"
          >
            <span className="flex items-center gap-2.5">
              <SquareTerminal size={14} strokeWidth={1.8} className="shrink-0 text-dim" />
              New shell
            </span>
            <kbd className="text-[length:calc(11px*var(--cs-text,1))] text-subtle">{appKeys("⌥⌘T")}</kbd>
          </button>
          <button
            type="button"
            role="menuitem"
            data-testid="worktree-new"
            onClick={() => {
              setOpen(false);
              props.onWorktree();
            }}
            className="flex w-full items-start gap-2.5 rounded-md px-2 py-2 text-left hover:bg-raised"
          >
            <GitBranch size={14} strokeWidth={1.8} className="mt-0.5 shrink-0 text-dim" />
            <span className="min-w-0">
              <span className="block text-[length:calc(13px*var(--cs-text,1))] font-medium text-fg">New session in its own worktree</span>
              <span className="block text-[length:calc(11.5px*var(--cs-text,1))] leading-snug text-dim">
                Its own branch and folder, so agents on one repo don't collide
              </span>
            </span>
          </button>
          <button
            type="button"
            role="menuitem"
            data-testid="schedule-open"
            onClick={() => {
              setOpen(false);
              props.onSchedule();
            }}
            className="flex w-full items-center gap-2.5 rounded-md px-2 py-2 text-left text-[length:calc(13px*var(--cs-text,1))] text-fg hover:bg-raised"
          >
            <Clock size={14} strokeWidth={1.8} className="shrink-0 text-dim" />
            Scheduled session…
          </button>
          <div className="my-1 h-px bg-line" />
          <p className="px-2 pt-1 pb-1.5 text-[length:calc(11px*var(--cs-text,1))] font-semibold tracking-[0.08em] text-subtle uppercase">
            Other agents
          </p>
          {engines === null && <p className="px-2 py-1.5 text-[length:calc(12.5px*var(--cs-text,1))] text-dim">Looking…</p>}
          {engines
            ?.filter((e) => !(agyInstalled && e.id === "antigravity"))
            .map((e) => (
            <div key={e.id} className={`flex items-center gap-1 rounded-md pr-1 ${e.installed ? "hover:bg-raised" : ""}`}>
              <button
                type="button"
                role="menuitem"
                data-testid={`engine-${e.id}`}
                disabled={!e.installed}
                onClick={() => {
                  setOpen(false);
                  props.onPick(e.id);
                }}
                className="flex min-w-0 flex-1 items-center justify-between gap-2 rounded-md px-2 py-1.5 text-left text-[length:calc(13px*var(--cs-text,1))] text-fg disabled:cursor-default disabled:text-subtle"
              >
                <span>{e.label}</span>
                {!e.installed && <span className="text-[length:calc(11px*var(--cs-text,1))]">not installed</span>}
              </button>
              {/* Claude Code is Commonshell agent: its star is that row's. */}
              {e.installed && e.id !== "claude" &&
                star(`default-star-engine-${e.id}`, e.label, choice === `engine:${e.id}`, () => saveNewDefault(`engine:${e.id}`))}
            </div>
          ))}
          <div className="my-1 h-px bg-line" />
          <div data-testid="custom-agents">
            <p className="px-2 pt-1.5 pb-1 text-[length:calc(11px*var(--cs-text,1))] font-semibold tracking-[0.08em] text-subtle uppercase">
              Custom agents
            </p>
            {props.customAgents.map((a) => (
              <div key={a.id} className="group flex items-center gap-1 rounded-md pr-1 hover:bg-raised">
                <button
                  type="button"
                  role="menuitem"
                  data-testid={`custom-agent-${a.id}`}
                  title={a.prompt}
                  onClick={() => {
                    setOpen(false);
                    props.onCustomAgent(a.id);
                  }}
                  className="flex min-w-0 flex-1 items-center gap-2.5 rounded-md px-2 py-1.5 text-left text-[length:calc(13px*var(--cs-text,1))] text-fg"
                >
                  <Sparkles size={13} strokeWidth={1.8} className="shrink-0 text-dim" />
                  <span className="truncate">{a.name}</span>
                  <span className="shrink-0 text-[length:calc(11px*var(--cs-text,1))] text-subtle">
                    {CUSTOM_AGENT_CLIS.find((c) => c.id === a.cli)?.label ?? a.cli}
                  </span>
                </button>
                <button
                  type="button"
                  data-testid={`custom-agent-delete-${a.id}`}
                  aria-label={`Delete ${a.name}`}
                  title="Delete"
                  onClick={(e) => {
                    e.stopPropagation();
                    props.onCustomAgents(props.customAgents.filter((x) => x.id !== a.id));
                  }}
                  className="grid size-6 shrink-0 place-items-center rounded text-subtle hover:bg-canvas hover:text-fg"
                >
                  <Trash2 size={12} strokeWidth={2} />
                </button>
              </div>
            ))}
            {adding ? (
              <CustomAgentForm
                onCancel={() => setAdding(false)}
                onSave={(a) => {
                  props.onCustomAgents([...props.customAgents, a]);
                  setAdding(false);
                }}
              />
            ) : (
              <button
                type="button"
                role="menuitem"
                data-testid="custom-agent-add"
                onClick={() => setAdding(true)}
                className="flex w-full items-center gap-2.5 rounded-md px-2 py-1.5 text-left text-[length:calc(13px*var(--cs-text,1))] text-dim hover:bg-raised hover:text-fg"
              >
                <Plus size={13} strokeWidth={2} className="shrink-0" />
                New custom agent…
              </button>
            )}
          </div>
          <div className="my-1 h-px bg-line" />
          <div data-testid="custom-commands-section">
            <p className="px-2 pt-1 pb-1.5 text-[length:calc(11px*var(--cs-text,1))] font-semibold tracking-[0.08em] text-subtle uppercase">
              Custom commands
            </p>
            {props.customCommands.map((c) => (
              <div key={c.id} className="flex items-center gap-1 rounded-md pr-1 hover:bg-raised">
                <button
                  type="button"
                  role="menuitem"
                  data-testid={`custom-command-${c.id}`}
                  title={c.command}
                  onClick={() => {
                    setOpen(false);
                    props.onCommand(c.id);
                  }}
                  className="flex min-w-0 flex-1 items-start gap-2.5 rounded-md px-2 py-1.5 text-left"
                >
                  <Terminal size={13} strokeWidth={1.8} className="mt-0.5 shrink-0 text-dim" />
                  <span className="min-w-0 flex-1">
                    <span className="block truncate text-[length:calc(13px*var(--cs-text,1))] font-medium text-fg">
                      {c.label}
                    </span>
                    <span className="block truncate font-mono text-[length:calc(11px*var(--cs-text,1))] text-dim">
                      {c.command}
                    </span>
                  </span>
                </button>
                {star(`default-star-command-${c.id}`, c.label, choice === `command:${c.id}`, () =>
                  saveNewDefault(`command:${c.id}`),
                )}
              </div>
            ))}
            <button
              type="button"
              role="menuitem"
              data-testid="custom-commands-configure"
              onClick={() => {
                setOpen(false);
                props.onConfigureCommands();
              }}
              className="flex w-full items-center gap-2.5 rounded-md px-2 py-1.5 text-left text-[length:calc(12.5px*var(--cs-text,1))] text-dim hover:bg-raised hover:text-fg"
            >
              <SlidersHorizontal size={13} strokeWidth={1.8} className="shrink-0" />
              Configure custom commands…
            </button>
          </div>
          <div className="my-1 h-px bg-line" />
          <label className="flex flex-col gap-1 px-2 pt-1 pb-1.5 text-[length:calc(11.5px*var(--cs-text,1))] text-dim">
            <span>New and {appKeys("⌘T")} open</span>
            <select
              data-testid="new-default"
              value={choice}
              onChange={(e) => saveNewDefault(e.target.value as NewDefault)}
              className="w-full rounded-md border border-line bg-canvas px-1.5 py-1 text-[length:calc(12.5px*var(--cs-text,1))] text-fg"
            >
              <option value="agent">Commonshell agent</option>
              <option value="shell">Shell</option>
              {engines
                ?.filter((e) => e.id !== "claude" && (e.installed || choice === `engine:${e.id}`))
                .map((e) => (
                  <option key={e.id} value={`engine:${e.id}`}>
                    {e.label}
                  </option>
                ))}
              {/* Picked before, not listed now (still looking, or gone): keep it shown. */}
              {choice.startsWith("engine:") && !engines?.some((e) => `engine:${e.id}` === choice) && (
                <option value={choice}>{choice.slice("engine:".length)}</option>
              )}
              {props.customCommands.map((c) => (
                <option key={c.id} value={`command:${c.id}`}>
                  {c.label}
                </option>
              ))}
              {choice.startsWith("command:") && !props.customCommands.some((c) => `command:${c.id}` === choice) && (
                <option value={choice}>{choice.slice("command:".length)}</option>
              )}
            </select>
          </label>
        </div>,
        document.body,
      )}
    </div>
  );
}

/** The form for a new custom agent: a name, the CLI it runs on, and its start prompt. */
function CustomAgentForm(props: { onSave: (a: CustomAgent) => void; onCancel: () => void }): React.JSX.Element {
  const [name, setName] = useState("");
  const [cli, setCli] = useState<CustomAgent["cli"]>("claude");
  const [prompt, setPrompt] = useState("");
  const ready = name.trim() !== "" && prompt.trim() !== "";
  const field =
    "w-full rounded-md border border-line bg-canvas px-1.5 py-1 text-[length:calc(12.5px*var(--cs-text,1))] text-fg";
  return (
    <form
      data-testid="custom-agent-form"
      onSubmit={(e) => {
        e.preventDefault();
        if (!ready) return;
        props.onSave({ id: `ca-${Date.now().toString(36)}`, name: name.trim(), cli, prompt: prompt.trim() });
      }}
      className="flex flex-col gap-1.5 rounded-md bg-raised px-2 py-2 text-[length:calc(11.5px*var(--cs-text,1))] text-dim"
    >
      <label className="flex flex-col gap-1">
        <span>Name</span>
        <input data-testid="custom-agent-name" autoFocus value={name} onChange={(e) => setName(e.target.value)} placeholder="Test writer" className={field} />
      </label>
      <label className="flex flex-col gap-1">
        <span>CLI</span>
        <select data-testid="custom-agent-cli" value={cli} onChange={(e) => setCli(e.target.value as CustomAgent["cli"])} className={field}>
          {CUSTOM_AGENT_CLIS.map((c) => (
            <option key={c.id} value={c.id}>
              {c.label}
            </option>
          ))}
        </select>
      </label>
      <label className="flex flex-col gap-1">
        <span>Start prompt</span>
        <textarea
          data-testid="custom-agent-prompt"
          value={prompt}
          onChange={(e) => setPrompt(e.target.value)}
          rows={4}
          placeholder="What this agent does and how it should work"
          className={`${field} resize-y`}
        />
      </label>
      <div className="flex justify-end gap-1.5 pt-0.5">
        <button type="button" data-testid="custom-agent-cancel" onClick={props.onCancel} className="rounded-md px-2 py-1 text-fg hover:bg-canvas">
          Cancel
        </button>
        <button
          type="submit"
          data-testid="custom-agent-save"
          disabled={!ready}
          className="rounded-md bg-accent px-2 py-1 font-medium text-white disabled:opacity-40"
        >
          Save
        </button>
      </div>
    </form>
  );
}

/**
 * Where a title-bar dropdown goes: in a portal on <body> (so no scrolling or
 * clipping ancestor can cut it), under its anchor, kept inside the window
 * sideways, and no taller than the room left below it (it scrolls past that).
 * Closes on a click outside the toggle and the menu, or Escape.
 */
function useDropdown(
  open: boolean,
  close: () => void,
  /** The toggle button's wrapper: clicks in it don't count as outside. */
  toggle: React.RefObject<HTMLElement | null>,
  align: "left" | "right",
  width: number,
  /** Re-measure when this changes (content loaded after opening). */
  content?: unknown,
  /** What the menu lines up with, when not the toggle. */
  anchor?: () => HTMLElement | null | undefined,
): { menuRef: React.RefObject<HTMLDivElement | null>; style: React.CSSProperties } {
  const menuRef = useRef<HTMLDivElement>(null);
  const [style, setStyle] = useState<React.CSSProperties>({ visibility: "hidden" });
  const closeRef = useRef(close);
  closeRef.current = close;
  const anchorRef = useRef(anchor ?? (() => toggle.current));
  anchorRef.current = anchor ?? (() => toggle.current);

  useLayoutEffect(() => {
    if (!open) {
      setStyle({ visibility: "hidden" });
      return;
    }
    const place = () => {
      const r = anchorRef.current()?.getBoundingClientRect();
      if (!r) return;
      const gap = 6;
      const edge = 8;
      const top = r.bottom + gap;
      const maxHeight = Math.max(120, window.innerHeight - top - edge);
      const left =
        align === "left"
          ? Math.max(edge, Math.min(r.left, window.innerWidth - width - edge))
          : Math.max(edge, Math.min(r.right - width, window.innerWidth - width - edge));
      setStyle({ left, top, maxHeight });
    };
    place();
    const away = (e: MouseEvent) => {
      const t = e.target as Node;
      if (!toggle.current?.contains(t) && !menuRef.current?.contains(t)) closeRef.current();
    };
    const key = (e: KeyboardEvent) => e.key === "Escape" && closeRef.current();
    window.addEventListener("mousedown", away);
    window.addEventListener("keydown", key);
    window.addEventListener("resize", place);
    return () => {
      window.removeEventListener("mousedown", away);
      window.removeEventListener("keydown", key);
      window.removeEventListener("resize", place);
    };
  }, [open, align, width, content, toggle]);

  return { menuRef, style };
}

type Tool = { id: AppId; label: string; hint: string; icon: React.ReactNode; onClick: () => void; pinned: boolean };

/** Tools ▾ in the title bar: every app (see `APPS`), each one pinnable to the toolbar. */
type BrowserTool = {
  open: boolean;
  busy: boolean;
  led?: "pulse" | "on";
  onClick: () => void;
  /** Pinned to the toolbar: its own button shows the light, so Tools doesn't. */
  pinned: boolean;
  onPin: () => void;
};

/** Tools ▾ in the title bar: every app (see `APPS`), each one pinnable to the toolbar, then the Mac-only tools (the browser, phone access). */
function ToolsMenu(props: {
  tools: Tool[];
  pressed?: boolean;
  onPin: (id: AppId) => void;
  browser: BrowserTool;
  onPhone: () => void;
}): React.JSX.Element {
  const [open, setOpen] = useState(false);
  const [managing, setManaging] = useState(false);
  const { plugins } = usePlugins();
  const installed = plugins.filter((p) => p.installed);
  const ref = useRef<HTMLDivElement>(null);
  // Right-aligned under the button.
  const { menuRef, style } = useDropdown(open, () => setOpen(false), ref, "right", 256);
  // The browser's state shows on Tools while it lives in here; pinned, its own button shows it.
  const onTools = props.browser.pinned ? { busy: false, open: false, led: undefined } : props.browser;
  return (
    <div ref={ref} className="relative shrink-0">
      <button
        type="button"
        data-testid="tools-menu"
        aria-label="Tools"
        aria-haspopup="menu"
        aria-expanded={open}
        title="Tools: every app (pin one to keep it on the toolbar)"
        onClick={() => setOpen((v) => !v)}
        className={`relative flex h-7 items-center gap-1.5 rounded-md px-2 text-[length:calc(12.5px*var(--cs-text,1))] transition-colors ${
          onTools.busy
            ? "bg-accent-soft text-accent-ink"
            : open || props.pressed || onTools.open
              ? "bg-raised text-fg"
              : "text-dim hover:bg-raised hover:text-fg"
        }`}
      >
        {/* A wrench, not a grid: the grid is kept for the app marketplace. */}
        <Wrench size={15} strokeWidth={1.8} />
        {/* The browser moved in here, so its in-use light shows on Tools. */}
        {onTools.led && (
          <span
            data-testid="tools-menu-led"
            data-led={onTools.led}
            title={onTools.busy ? "a test is running in the microbrowser" : "the microbrowser is open"}
            className={`absolute -top-0.5 left-5 size-2 rounded-full bg-ok shadow-[0_0_6px_var(--ok)] ring-2 ring-surface ${onTools.led === "pulse" ? "cs-pulse" : ""}`}
          />
        )}
        <span className="font-medium">Tools</span>
        <ChevronDown size={13} strokeWidth={2} className={`transition-transform ${open ? "rotate-180" : ""}`} />
        {onTools.busy && <span data-testid="tools-menu-busy" className="sr-only">a test is running in the browser</span>}
      </button>
      {open && createPortal(
        <div
          ref={menuRef}
          role="menu"
          data-testid="tools-menu-list"
          style={style}
          className="fixed z-50 w-64 overflow-y-auto overscroll-contain rounded-lg border border-line bg-surface p-1 shadow-pop"
        >
          <p className="px-2.5 pt-1.5 pb-1 text-[length:calc(11px*var(--cs-text,1))] font-semibold tracking-[0.08em] text-subtle uppercase">
            Apps
          </p>
          {props.tools.map((t) => (
            <div key={t.id} className="group flex items-start rounded-md hover:bg-raised">
              <button
                type="button"
                role="menuitem"
                data-testid={`tools-app-${t.id}`}
                onClick={() => {
                  setOpen(false);
                  t.onClick();
                }}
                className="flex min-w-0 flex-1 items-start gap-2.5 rounded-md py-2 pl-2.5 text-left"
              >
                <span className="mt-0.5 text-dim">{t.icon}</span>
                <span className="flex min-w-0 flex-col">
                  <span className="text-[length:calc(13px*var(--cs-text,1))] font-medium text-fg">{t.label}</span>
                  <span className="text-[length:calc(12px*var(--cs-text,1))] text-subtle">{t.hint}</span>
                </span>
              </button>
              {/* Pinning keeps the menu open, so several can be pinned in a row. */}
              <PinButton testid={`tools-pin-${t.id}`} label={t.label} pinned={t.pinned} onPin={() => props.onPin(t.id)} />
            </div>
          ))}
          <div className="mx-1.5 my-1 h-px bg-line" />
          <p className="px-2.5 pt-1 pb-1 text-[length:calc(11px*var(--cs-text,1))] font-semibold tracking-[0.08em] text-subtle uppercase">
            This {computer}
          </p>
          <MenuTool
            pin={{ testid: "tools-pin-browser", pinned: props.browser.pinned, onPin: props.browser.onPin }}
            testid="microbrowser-toggle"
            label="Browser"
            hint={props.browser.busy ? "a test is running" : props.browser.open ? "open: watch web tests" : "watch web tests"}
            icon={<Globe size={15} strokeWidth={1.8} />}
            pressed={props.browser.open}
            led={props.browser.led}
            onClick={() => {
              setOpen(false);
              props.browser.onClick();
            }}
          />
          <MenuTool
            testid="toolbar-phone"
            label="Phone access"
            hint="pair your phone"
            icon={<Smartphone size={15} strokeWidth={1.8} />}
            onClick={() => {
              setOpen(false);
              props.onPhone();
            }}
          />
          {installed.map((p) => (
            <MenuTool
              key={p.id}
              testid={`tools-plugin-${p.id}`}
              label={p.name}
              hint="plugin"
              icon={p.id === "commonshell-video-editor" ? <Clapperboard size={15} strokeWidth={1.8} /> : <Puzzle size={15} strokeWidth={1.8} />}
              onClick={() => {
                setOpen(false);
                showPlugin(p.id);
              }}
            />
          ))}
          <MenuTool
            testid="tools-plugins"
            label="Plugins…"
            hint={installed.length ? "install or remove add-ons" : "add-ons such as a video editor"}
            icon={<Puzzle size={15} strokeWidth={1.8} />}
            onClick={() => {
              setOpen(false);
              setManaging(true);
            }}
          />
        </div>,
        document.body,
      )}
      {managing && createPortal(<PluginsDialog onClose={() => setManaging(false)} />, document.body)}
    </div>
  );
}

/** A Tools menu row that isn't an app (no pin). */
function MenuTool(props: {
  testid: string;
  label: string;
  hint: string;
  icon: React.ReactNode;
  pressed?: boolean;
  led?: "pulse" | "on";
  onClick: () => void;
  /** Pinnable to the toolbar, like the apps. */
  pin?: { testid: string; pinned: boolean; onPin: () => void };
}): React.JSX.Element {
  const row = (
    <button
      type="button"
      role="menuitem"
      data-testid={props.testid}
      aria-pressed={props.pressed}
      onClick={props.onClick}
      className={`flex min-w-0 items-start gap-2.5 rounded-md py-2 pl-2.5 text-left ${props.pin ? "flex-1" : "w-full pr-2 hover:bg-raised"}`}
    >
      <span className="relative mt-0.5 text-dim">
        {props.icon}
        {props.led && (
          <span
            data-testid={`${props.testid}-led`}
            data-led={props.led}
            className={`absolute -top-0.5 -right-0.5 size-2 rounded-full bg-ok ring-2 ring-surface ${props.led === "pulse" ? "cs-pulse" : ""}`}
          />
        )}
      </span>
      <span className="flex min-w-0 flex-col">
        <span className="text-[length:calc(13px*var(--cs-text,1))] font-medium text-fg">{props.label}</span>
        <span className="text-[length:calc(12px*var(--cs-text,1))] text-subtle">{props.hint}</span>
      </span>
    </button>
  );
  if (!props.pin) return row;
  return (
    <div className="group flex items-start rounded-md hover:bg-raised">
      {row}
      <PinButton testid={props.pin.testid} label={props.label} pinned={props.pin.pinned} onPin={props.pin.onPin} />
    </div>
  );
}

/** The pin at the end of a Tools menu row: keeps that tool on the toolbar. */
function PinButton(props: { testid: string; label: string; pinned: boolean; onPin: () => void }): React.JSX.Element {
  return (
    <button
      type="button"
      role="menuitemcheckbox"
      aria-checked={props.pinned}
      aria-label={props.pinned ? `Unpin ${props.label} from the toolbar` : `Pin ${props.label} to the toolbar`}
      title={props.pinned ? "Unpin from toolbar" : "Pin to toolbar"}
      data-testid={props.testid}
      onClick={props.onPin}
      className={`m-1 grid size-7 shrink-0 place-items-center rounded-md transition-colors hover:bg-surface ${
        props.pinned ? "text-accent-ink" : "text-subtle opacity-60 group-hover:opacity-100 focus-visible:opacity-100"
      }`}
    >
      <Pin size={14} strokeWidth={2} className={props.pinned ? "fill-current" : ""} />
    </button>
  );
}

function ToolbarButton(props: {
  testid: string;
  label: string;
  hint?: string;
  icon: React.ReactNode;
  pressed?: boolean;
  /** Activity is happening behind this button: it is highlighted. */
  busy?: boolean;
  /** An in-use light on the icon: pulsing while something runs, steady while open. */
  led?: "pulse" | "on";
  ledLabel?: string;
  showLabel?: boolean;
  /** Sessions running, shown as a count on the button. */
  badge?: number;
  /** A session is working right now (the count gets a pulse). */
  working?: boolean;
  onClick: () => void;
}): React.JSX.Element {
  return (
    <button
      type="button"
      data-testid={props.testid}
      aria-label={props.label}
      aria-pressed={props.pressed}
      title={[props.hint ? `${props.label} (${props.hint})` : props.label, props.led && props.ledLabel].filter(Boolean).join(": ")}
      onClick={props.onClick}
      className={`flex h-7 shrink-0 items-center gap-1.5 rounded-md text-[length:calc(12.5px*var(--cs-text,1))] transition-colors ${
        props.showLabel ? "px-2" : "w-7 justify-center"
      } ${
        props.busy ? "bg-accent-soft text-accent-ink" : props.pressed ? "bg-raised text-fg" : "text-dim hover:bg-raised hover:text-fg"
      }`}
    >
      <span className="relative grid place-items-center">
        {props.icon}
        {props.led && (
          <span
            data-testid={`${props.testid}-led`}
            data-led={props.led}
            className={`absolute -top-0.5 -right-0.5 size-2 rounded-full bg-ok shadow-[0_0_6px_var(--ok)] ring-2 ring-surface ${props.led === "pulse" ? "cs-pulse" : ""}`}
          />
        )}
      </span>
      {props.busy && <span data-testid={`${props.testid}-busy`} className="sr-only">running</span>}
      {props.showLabel && <span className="hidden font-medium min-[860px]:inline">{props.label}</span>}
      {!!props.badge && (
        <span
          data-testid={`${props.testid}-count`}
          aria-label={`${props.badge} active`}
          className={`grid min-w-4 place-items-center rounded-full bg-accent-soft px-1 text-[length:calc(10.5px*var(--cs-text,1))] leading-4 font-semibold text-accent-ink tabular-nums ${props.working ? "cs-working" : ""}`}
        >
          {props.badge}
        </span>
      )}
    </button>
  );
}

export function RenameInput({ initial, onDone }: { initial: string; onDone: (title: string) => void }): React.JSX.Element {
  const [value, setValue] = useState(initial);
  const done = useRef(false);
  const finish = (title: string) => {
    if (done.current) return;
    done.current = true;
    onDone(title.trim());
  };
  return (
    <input
      autoFocus
      data-testid="session-rename"
      value={value}
      onChange={(e) => setValue(e.target.value)}
      onFocus={(e) => e.target.select()}
      onBlur={() => finish(value)}
      onKeyDown={(e) => {
        if (e.key === "Enter") finish(value);
        if (e.key === "Escape") finish(initial);
      }}
      onClick={(e) => e.stopPropagation()}
      className="min-w-0 flex-1 rounded bg-raised px-1 text-fg outline-none ring-1 ring-accent"
    />
  );
}

/** Generate a stable slug id for a newly added custom command. */
function makeCommandId(label: string, existing: CustomCommand[]): string {
  const base =
    label
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-+|-+$/g, "") || "command";
  const taken = new Set(existing.map((c) => c.id));
  if (!taken.has(base)) return base;
  let n = 2;
  while (taken.has(`${base}-${n}`)) n++;
  return `${base}-${n}`;
}

/** Modal dialog to add, edit, and delete custom shell commands shown in the New ▾ menu. */
function CustomCommandsDialog(props: {
  commands: CustomCommand[];
  onSave: (commands: CustomCommand[]) => void;
  onClose: () => void;
}): React.JSX.Element {
  const [editingId, setEditingId] = useState<string | null>(null);
  const [label, setLabel] = useState("");
  const [command, setCommand] = useState("");
  const [cwd, setCwd] = useState("");

  useEffect(() => {
    const esc = (e: KeyboardEvent) => e.key === "Escape" && props.onClose();
    window.addEventListener("keydown", esc);
    return () => window.removeEventListener("keydown", esc);
  }, [props.onClose]);

  const resetForm = () => {
    setEditingId(null);
    setLabel("");
    setCommand("");
    setCwd("");
  };

  const canSave = label.trim().length > 0 && command.trim().length > 0;

  const submit = (e: React.FormEvent) => {
    e.preventDefault();
    if (!canSave) return;
    const cleanLabel = label.trim();
    const cleanCommand = command.trim();
    const cleanCwd = cwd.trim() || undefined;
    if (editingId) {
      const next = props.commands.map((c) =>
        c.id === editingId
          ? { id: c.id, label: cleanLabel, command: cleanCommand, ...(cleanCwd ? { cwd: cleanCwd } : {}) }
          : c,
      );
      props.onSave(next);
    } else {
      const id = makeCommandId(cleanLabel, props.commands);
      const entry: CustomCommand = {
        id,
        label: cleanLabel,
        command: cleanCommand,
        ...(cleanCwd ? { cwd: cleanCwd } : {}),
      };
      props.onSave([...props.commands, entry]);
    }
    resetForm();
  };

  const startEdit = (c: CustomCommand) => {
    setEditingId(c.id);
    setLabel(c.label);
    setCommand(c.command);
    setCwd(c.cwd ?? "");
  };

  const remove = (id: string) => {
    const next = props.commands.filter((c) => c.id !== id);
    if (editingId === id) resetForm();
    if (newDefault() === `command:${id}`) saveNewDefault("agent");
    props.onSave(next);
  };

  return createPortal(
    <div
      data-testid="custom-commands-dialog"
      role="dialog"
      aria-modal="true"
      aria-labelledby="custom-commands-title"
      className="fixed inset-0 z-50 grid place-items-center bg-black/35 p-4"
      onMouseDown={(e) => e.target === e.currentTarget && props.onClose()}
    >
      <div className="flex max-h-[min(760px,92vh)] w-full max-w-xl flex-col overflow-hidden rounded-2xl border border-line bg-surface shadow-pop">
        <div className="flex items-start justify-between gap-4 border-b border-line px-6 py-5">
          <div className="flex flex-col gap-1">
            <h2 id="custom-commands-title" className="text-[length:calc(17px*var(--cs-text,1))] font-semibold tracking-tight">
              Custom commands
            </h2>
            <p className="text-[length:calc(12.5px*var(--cs-text,1))] leading-relaxed text-dim">
              Add your own agents and CLI tools to launch directly from the New menu.
            </p>
          </div>
          <button
            type="button"
            aria-label="Close"
            data-testid="custom-commands-close"
            onClick={props.onClose}
            className="grid size-8 shrink-0 place-items-center rounded-lg text-dim hover:bg-raised hover:text-fg"
          >
            <X size={17} strokeWidth={1.9} />
          </button>
        </div>

        <div className="flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto px-6 py-5">
          <form onSubmit={submit} className="flex flex-col gap-4">
            <label className="flex flex-col gap-1.5">
              <span className="text-[length:calc(12.5px*var(--cs-text,1))] font-medium">Name</span>
              <input
                data-testid="custom-command-label"
                value={label}
                onChange={(e) => setLabel(e.target.value)}
                placeholder="Antigravity"
                className="rounded-lg border border-line bg-canvas px-3 py-2 text-[length:calc(13px*var(--cs-text,1))] outline-none placeholder:text-subtle focus:border-accent"
              />
            </label>

            <label className="flex flex-col gap-1.5">
              <span className="text-[length:calc(12.5px*var(--cs-text,1))] font-medium">Shell command</span>
              <input
                data-testid="custom-command-cmd"
                value={command}
                onChange={(e) => setCommand(e.target.value)}
                placeholder="agy --agent commonshell --dangerously-skip-permissions"
                className="rounded-lg border border-line bg-canvas px-3 py-2 font-mono text-[length:calc(12.5px*var(--cs-text,1))] outline-none placeholder:text-subtle focus:border-accent"
              />
            </label>

            <label className="flex flex-col gap-1.5">
              <span className="text-[length:calc(12.5px*var(--cs-text,1))] font-medium">
                Folder <span className="font-normal text-subtle">(optional)</span>
              </span>
              <input
                data-testid="custom-command-cwd"
                value={cwd}
                onChange={(e) => setCwd(e.target.value)}
                placeholder="~/code/app"
                className="rounded-lg border border-line bg-canvas px-3 py-2 font-mono text-[length:calc(12.5px*var(--cs-text,1))] outline-none placeholder:text-subtle focus:border-accent"
              />
            </label>

            <div className="flex items-center justify-end gap-2">
              {editingId && (
                <button
                  type="button"
                  data-testid="custom-command-cancel-edit"
                  onClick={resetForm}
                  className="rounded-lg border border-line px-3.5 py-2 text-[length:calc(13px*var(--cs-text,1))] font-medium text-dim hover:bg-raised hover:text-fg"
                >
                  Cancel
                </button>
              )}
              <button
                type="submit"
                data-testid="custom-command-save"
                disabled={!canSave}
                className="flex shrink-0 items-center gap-2 rounded-lg bg-ink px-4 py-2 text-[length:calc(13px*var(--cs-text,1))] font-medium text-ink-fg hover:opacity-90 disabled:opacity-40"
              >
                <Plus size={15} strokeWidth={2} />
                {editingId ? "Save changes" : "Add command"}
              </button>
            </div>
          </form>

          <section className="flex flex-col gap-2 border-t border-line pt-5">
            <h3 className="text-[length:calc(11px*var(--cs-text,1))] font-semibold tracking-[0.08em] text-subtle uppercase">
              Configured commands
            </h3>
            {props.commands.length === 0 ? (
              <p data-testid="custom-commands-empty" className="text-[length:calc(12.5px*var(--cs-text,1))] text-dim">
                No custom commands yet.
              </p>
            ) : (
              <ul className="flex flex-col divide-y divide-line rounded-xl border border-line">
                {props.commands.map((c) => (
                  <li
                    key={c.id}
                    data-testid={`custom-command-item-${c.id}`}
                    className={`flex items-start gap-3 px-4 py-3 ${editingId === c.id ? "bg-raised/60" : ""}`}
                  >
                    <div className="flex min-w-0 flex-1 flex-col gap-0.5">
                      <span className="truncate text-[length:calc(13px*var(--cs-text,1))] font-medium text-fg">
                        {c.label}
                      </span>
                      <span className="truncate font-mono text-[length:calc(11.5px*var(--cs-text,1))] text-dim">
                        {c.command}
                      </span>
                      {c.cwd && (
                        <span className="truncate font-mono text-[length:calc(11px*var(--cs-text,1))] text-subtle">
                          {c.cwd}
                        </span>
                      )}
                    </div>
                    <div className="flex shrink-0 items-center gap-1">
                      <button
                        type="button"
                        data-testid={`custom-command-edit-${c.id}`}
                        aria-label={`Edit ${c.label}`}
                        title="Edit"
                        onClick={() => startEdit(c)}
                        className="grid size-7 place-items-center rounded-md text-dim hover:bg-raised hover:text-fg"
                      >
                        <Pencil size={13} strokeWidth={1.9} />
                      </button>
                      <button
                        type="button"
                        data-testid={`custom-command-delete-${c.id}`}
                        aria-label={`Delete ${c.label}`}
                        title="Delete"
                        onClick={() => remove(c.id)}
                        className="grid size-7 place-items-center rounded-md text-dim hover:bg-danger-soft hover:text-danger"
                      >
                        <Trash2 size={13} strokeWidth={1.9} />
                      </button>
                    </div>
                  </li>
                ))}
              </ul>
            )}
          </section>
        </div>
      </div>
    </div>,
    document.body,
  );
}
