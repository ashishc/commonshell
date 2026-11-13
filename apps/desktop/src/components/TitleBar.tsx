import {
  ChevronDown,
  Clock,
  FileCode2,
  History,
  MonitorSmartphone,
  Plus,
  Settings,
  Sparkles,
  SquareTerminal,
  X,
} from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { macWindow, prettyPath } from "../format";
import { sessions, type EngineInfo, type SessionInfo, type SessionStatus } from "../sessions";
import { Logo } from "./Logo";
import { ScheduleDialog } from "./ScheduleDialog";

/** What a tab's LED shows: the session status, or "done" for work finished while you were on another tab. */
export type Led = SessionStatus | "done";

export const STATUS_DOT: Record<Led, string> = {
  stopped: "bg-subtle/60",
  starting: "bg-accent/60 pf-pulse",
  ready: "bg-ok/50",
  busy: "bg-accent pf-working",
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

type View = "session" | "settings" | "tasks";

/**
 * The window's title bar: logo, Sessions, the session tabs (like Warp), and
 * app actions. It sits under the macOS window buttons (overlay title bar), so
 * its empty areas drag the window.
 */
export function TitleBar(props: {
  sessions: SessionInfo[];
  /** Tabs whose finished work you haven't looked at yet. */
  done: ReadonlySet<string>;
  activeId: string | null;
  view: View;
  sessionsOpen: boolean;
  onSessions: () => void;
  onSelect: (id: string) => void;
  onNew: (cwd?: string) => void;
  onAgent: () => void;
  /** Open a tab running another coding agent (an engine id). */
  onEngine: (engine: string) => void;
  onShell: () => void;
  onClose: (id: string) => void;
  onRename: (id: string, title: string) => void;
  onView: (view: "settings" | "tasks") => void;
  microbrowserOpen: boolean;
  /** A test is running in the browser: its button is highlighted. */
  browserBusy?: boolean;
  onMicrobrowser: () => void;
  filesOpen: boolean;
  onFiles: () => void;
}): React.JSX.Element {
  const [editing, setEditing] = useState<string | null>(null);
  const [scheduling, setScheduling] = useState(false);
  const activeCwd = props.sessions.find((s) => s.id === props.activeId)?.cwd ?? "";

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
          <span data-tauri-drag-region className="hidden text-[length:calc(13px*var(--pf-text,1))] font-semibold tracking-tight min-[760px]:inline">
            Hindwise
          </span>
        </div>

        <ToolbarButton
          testid="sessions-button"
          label="Sessions"
          hint="⌘O"
          pressed={props.sessionsOpen}
          onClick={props.onSessions}
          icon={<History size={15} strokeWidth={1.8} />}
          showLabel
          badge={props.sessions.filter((s) => s.status !== "stopped" && s.status !== "exited").length}
          working={props.sessions.some((s) => s.status === "busy")}
        />

        <div className="mx-1.5 h-5 w-px bg-line" />

        <div role="tablist" className="flex min-w-0 flex-1 items-center gap-1 overflow-x-auto overflow-y-hidden py-1 [scrollbar-width:none]">
          {props.sessions.map((s, i) => {
            const active = props.view === "session" && s.id === props.activeId;
            const led: Led = s.status === "ready" && props.done.has(s.id) ? "done" : s.status;
            return (
              <div
                key={s.id}
                role="tab"
                aria-selected={active}
                data-testid={`session-tab-${i}`}
                title={`${prettyPath(s.cwd)}${s.agent ? " · Hindwise agent" : ""}${s.shell ? " · Shell" : ""} · ${s.shell ? (s.status === "exited" ? "Exited" : "Running") : STATUS_LABEL[led]}${i < 9 ? ` · ⌘${i + 1}` : ""}`}
                onClick={() => props.onSelect(s.id)}
                onDoubleClick={() => setEditing(s.id)}
                onAuxClick={(e) => e.button === 1 && props.onClose(s.id)}
                className={`group relative flex h-7 max-w-52 min-w-24 shrink-0 cursor-default items-center gap-2 rounded-md pr-1 pl-2.5 text-[length:calc(12.5px*var(--pf-text,1))] transition-colors ${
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
                {s.agent && !s.engine && (
                  <Sparkles size={11} strokeWidth={2} className="shrink-0 text-accent" aria-label="Hindwise agent" />
                )}
                {s.engine && (
                  <span
                    data-testid={`session-engine-${i}`}
                    className="shrink-0 rounded bg-accent-soft px-1 text-[length:calc(10px*var(--pf-text,1))] font-semibold tracking-wide text-accent uppercase"
                    aria-label={`Runs ${s.engine}`}
                  >
                    {s.engine}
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
            title="New session (⌘T)"
            onClick={() => props.onNew()}
            className="flex h-7 items-center gap-1.5 rounded-l-md pr-2 pl-2 text-[length:calc(12.5px*var(--pf-text,1))] font-medium text-fg hover:bg-raised"
          >
            <Plus size={15} strokeWidth={2} />
            New
          </button>
          <span className="h-4 w-px bg-line" aria-hidden="true" />
          <AgentMenu
            onAgent={props.onAgent}
            onPick={(id) => (id === "claude" ? props.onAgent() : props.onEngine(id))}
            onShell={props.onShell}
            onSchedule={() => setScheduling(true)}
          />
        </div>

        <ToolbarButton
          testid="files-toggle"
          label="Files"
          hint="files this session touched"
          pressed={props.filesOpen}
          onClick={props.onFiles}
          showLabel
          icon={<FileCode2 size={15} strokeWidth={1.8} />}
        />
        <ToolbarButton
          testid="microbrowser-toggle"
          label="Browser"
          hint="watch web tests"
          pressed={props.microbrowserOpen}
          busy={props.browserBusy}
          onClick={props.onMicrobrowser}
          showLabel
          icon={<MonitorSmartphone size={15} strokeWidth={1.8} />}
        />
        <div className="mx-1.5 h-5 w-px bg-line" />
        <ToolbarButton
          testid="view-settings"
          label="Settings"
          hint="⌘,"
          pressed={props.view === "settings"}
          onClick={() => props.onView("settings")}
          icon={<Settings size={15} strokeWidth={1.8} />}
        />
      </header>
    {scheduling && <ScheduleDialog cwd={activeCwd} onClose={() => setScheduling(false)} />}
    </>
  );
}

/** The coding agents a new agent tab can run: Claude Code, Antigravity, OpenCode, Kiro, Codex, … */
function AgentMenu(props: {
  onPick: (engine: string) => void;
  onAgent: () => void;
  onShell: () => void;
  onSchedule: () => void;
}): React.JSX.Element {
  const [open, setOpen] = useState(false);
  const [engines, setEngines] = useState<EngineInfo[] | null>(null);
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    sessions
      .engines()
      .then(setEngines)
      .catch(() => setEngines([]));
    const away = (e: MouseEvent) => {
      if (!ref.current?.contains(e.target as Node)) setOpen(false);
    };
    window.addEventListener("mousedown", away);
    return () => window.removeEventListener("mousedown", away);
  }, [open]);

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
      {open && (
        <div
          role="menu"
          data-testid="agent-menu-list"
          className="absolute top-9 right-0 z-50 w-64 rounded-lg border border-line bg-surface p-1 shadow-card"
        >
          <button
            type="button"
            role="menuitem"
            data-testid="agent-start"
            onClick={() => {
              setOpen(false);
              props.onAgent();
            }}
            className="flex w-full items-start gap-2.5 rounded-md px-2 py-2 text-left hover:bg-raised"
          >
            <Sparkles size={14} strokeWidth={2} className="mt-0.5 shrink-0 text-accent" />
            <span className="min-w-0">
              <span className="block text-[length:calc(13px*var(--pf-text,1))] font-medium text-fg">Hindwise agent</span>
              <span className="block text-[length:calc(11.5px*var(--pf-text,1))] leading-snug text-dim">Claude that remembers this project</span>
            </span>
          </button>
          <button
            type="button"
            role="menuitem"
            data-testid="shell-new"
            onClick={() => {
              setOpen(false);
              props.onShell();
            }}
            className="flex w-full items-center justify-between gap-2 rounded-md px-2 py-2 text-left text-[length:calc(13px*var(--pf-text,1))] text-fg hover:bg-raised"
          >
            <span className="flex items-center gap-2.5">
              <SquareTerminal size={14} strokeWidth={1.8} className="shrink-0 text-dim" />
              New shell
            </span>
            <kbd className="text-[length:calc(11px*var(--pf-text,1))] text-subtle">⌥⌘T</kbd>
          </button>
          <button
            type="button"
            role="menuitem"
            data-testid="schedule-open"
            onClick={() => {
              setOpen(false);
              props.onSchedule();
            }}
            className="flex w-full items-center gap-2.5 rounded-md px-2 py-2 text-left text-[length:calc(13px*var(--pf-text,1))] text-fg hover:bg-raised"
          >
            <Clock size={14} strokeWidth={1.8} className="shrink-0 text-dim" />
            Scheduled session…
          </button>
          <div className="my-1 h-px bg-line" />
          <p className="px-2 pt-1 pb-1.5 text-[length:calc(11px*var(--pf-text,1))] font-semibold tracking-[0.08em] text-subtle uppercase">
            Other agents
          </p>
          {engines === null && <p className="px-2 py-1.5 text-[length:calc(12.5px*var(--pf-text,1))] text-dim">Looking…</p>}
          {engines?.map((e) => (
            <button
              key={e.id}
              type="button"
              role="menuitem"
              data-testid={`engine-${e.id}`}
              disabled={!e.installed}
              onClick={() => {
                setOpen(false);
                props.onPick(e.id);
              }}
              className="flex w-full items-center justify-between gap-2 rounded-md px-2 py-1.5 text-left text-[length:calc(13px*var(--pf-text,1))] text-fg hover:bg-raised disabled:cursor-default disabled:text-subtle disabled:hover:bg-transparent"
            >
              <span>{e.label}</span>
              {!e.installed && <span className="text-[length:calc(11px*var(--pf-text,1))]">not installed</span>}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

function ToolbarButton(props: {
  testid: string;
  label: string;
  hint?: string;
  icon: React.ReactNode;
  pressed?: boolean;
  /** Activity is happening behind this button: it is highlighted and pulses. */
  busy?: boolean;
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
      title={props.hint ? `${props.label} (${props.hint})` : props.label}
      onClick={props.onClick}
      className={`flex h-7 shrink-0 items-center gap-1.5 rounded-md text-[length:calc(12.5px*var(--pf-text,1))] transition-colors ${
        props.showLabel ? "px-2" : "w-7 justify-center"
      } ${
        props.busy ? "bg-accent-soft text-accent" : props.pressed ? "bg-raised text-fg" : "text-dim hover:bg-raised hover:text-fg"
      }`}
    >
      {props.icon}
      {props.busy && <span data-testid={`${props.testid}-busy`} className="size-1.5 shrink-0 rounded-full bg-accent pf-pulse" />}
      {props.showLabel && <span className="hidden font-medium min-[1000px]:inline">{props.label}</span>}
      {!!props.badge && (
        <span
          data-testid={`${props.testid}-count`}
          aria-label={`${props.badge} active`}
          className={`grid min-w-4 place-items-center rounded-full bg-accent px-1 text-[length:calc(10.5px*var(--pf-text,1))] leading-4 font-semibold text-ink-fg tabular-nums ${props.working ? "pf-working" : ""}`}
        >
          {props.badge}
        </span>
      )}
    </button>
  );
}

function RenameInput({ initial, onDone }: { initial: string; onDone: (title: string) => void }): React.JSX.Element {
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
