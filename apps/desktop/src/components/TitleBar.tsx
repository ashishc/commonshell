import { FolderOpen, History, MonitorSmartphone, Plus, Settings, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { macWindow, prettyPath } from "../format";
import type { SessionInfo, SessionStatus } from "../sessions";
import { Logo } from "./Logo";

export const STATUS_DOT: Record<SessionStatus, string> = {
  stopped: "bg-subtle/60",
  starting: "bg-accent pf-pulse",
  ready: "bg-ok",
  busy: "bg-accent pf-pulse",
  waiting: "bg-accent ring-[3px] ring-accent/30",
  exited: "bg-danger",
};

export const STATUS_LABEL: Record<SessionStatus, string> = {
  stopped: "Not started",
  starting: "Starting",
  ready: "Ready",
  busy: "Working",
  waiting: "Needs your approval",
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
  activeId: string | null;
  view: View;
  sessionsOpen: boolean;
  onSessions: () => void;
  onSelect: (id: string) => void;
  onNew: (cwd?: string) => void;
  onClose: (id: string) => void;
  onRename: (id: string, title: string) => void;
  onView: (view: "settings" | "tasks") => void;
  microbrowserOpen: boolean;
  onMicrobrowser: () => void;
}): React.JSX.Element {
  const [editing, setEditing] = useState<string | null>(null);
  const [askFolder, setAskFolder] = useState(false);
  const showingSession = props.view === "session";

  return (
    <header
      data-tauri-drag-region
      data-testid="session-tabs"
      className={`flex h-11 shrink-0 items-center gap-1 border-b border-line bg-canvas pr-2 select-none ${
        macWindow ? "pl-[78px]" : "pl-2"
      }`}
    >
      <div data-tauri-drag-region className="flex items-center gap-2 pr-2 pl-1.5">
        <Logo size={20} />
        <span data-tauri-drag-region className="text-[13px] font-semibold tracking-tight">
          Pathfinder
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
      />

      <div className="mx-1.5 h-5 w-px bg-line" />

      <div role="tablist" className="flex min-w-0 items-center gap-1 overflow-x-auto py-1 [scrollbar-width:none]">
        {props.sessions.map((s, i) => {
          const active = showingSession && s.id === props.activeId;
          return (
            <div
              key={s.id}
              role="tab"
              aria-selected={active}
              data-testid={`session-tab-${i}`}
              title={`${prettyPath(s.cwd)} · ${STATUS_LABEL[s.status]}${i < 9 ? ` · ⌘${i + 1}` : ""}`}
              onClick={() => props.onSelect(s.id)}
              onDoubleClick={() => setEditing(s.id)}
              onAuxClick={(e) => e.button === 1 && props.onClose(s.id)}
              className={`group relative flex h-7 max-w-52 min-w-24 shrink-0 cursor-default items-center gap-2 rounded-md pr-1 pl-2.5 text-[12.5px] transition-colors ${
                active
                  ? "bg-surface text-fg shadow-card ring-1 ring-line"
                  : "text-dim hover:bg-raised hover:text-fg"
              }`}
            >
              {active && <span className="absolute inset-x-2.5 -bottom-[5px] h-[2px] rounded-full bg-accent" />}
              <span className={`size-1.5 shrink-0 rounded-full ${STATUS_DOT[s.status]}`} aria-label={STATUS_LABEL[s.status]} />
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

      <div className="relative flex shrink-0 items-center">
        <ToolbarButton
          testid="session-new"
          label="New session"
          hint="⌘T"
          onClick={() => props.onNew()}
          icon={<Plus size={16} strokeWidth={1.8} />}
        />
        <ToolbarButton
          testid="session-new-folder"
          label="New session in folder…"
          pressed={askFolder}
          onClick={() => setAskFolder((v) => !v)}
          icon={<FolderOpen size={15} strokeWidth={1.8} />}
        />
        {askFolder && (
          <FolderPrompt
            onCancel={() => setAskFolder(false)}
            onStart={(cwd) => {
              setAskFolder(false);
              props.onNew(cwd);
            }}
          />
        )}
      </div>

      <div data-tauri-drag-region className="h-full min-w-4 flex-1" />

      <ToolbarButton
        testid="microbrowser-toggle"
        label="Microbrowser"
        hint="watch web tests"
        pressed={props.microbrowserOpen}
        onClick={props.onMicrobrowser}
        icon={<MonitorSmartphone size={15} strokeWidth={1.8} />}
      />
      <ToolbarButton
        testid="view-settings"
        label="Settings"
        hint="⌘,"
        pressed={props.view === "settings"}
        onClick={() => props.onView("settings")}
        icon={<Settings size={15} strokeWidth={1.8} />}
      />
    </header>
  );
}

function ToolbarButton(props: {
  testid: string;
  label: string;
  hint?: string;
  icon: React.ReactNode;
  pressed?: boolean;
  showLabel?: boolean;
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
      className={`flex h-7 shrink-0 items-center gap-1.5 rounded-md text-[12.5px] transition-colors ${
        props.showLabel ? "px-2" : "w-7 justify-center"
      } ${props.pressed ? "bg-raised text-fg" : "text-dim hover:bg-raised hover:text-fg"}`}
    >
      {props.icon}
      {props.showLabel && <span className="font-medium">{props.label}</span>}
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

function FolderPrompt({ onStart, onCancel }: { onStart: (cwd: string) => void; onCancel: () => void }): React.JSX.Element {
  const [cwd, setCwd] = useState("");
  const ref = useRef<HTMLFormElement>(null);
  useEffect(() => {
    const close = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) onCancel();
    };
    document.addEventListener("mousedown", close);
    return () => document.removeEventListener("mousedown", close);
  }, [onCancel]);
  return (
    <form
      ref={ref}
      onSubmit={(e) => {
        e.preventDefault();
        if (cwd.trim()) onStart(cwd.trim());
      }}
      className="absolute top-full left-0 z-30 mt-2 w-96 rounded-xl border border-line bg-surface p-3 shadow-pop"
    >
      <label htmlFor="session-folder" className="mb-2 block text-[12px] font-medium text-dim">
        Start a session in
      </label>
      <div className="flex gap-2">
        <input
          id="session-folder"
          autoFocus
          data-testid="session-folder"
          value={cwd}
          onChange={(e) => setCwd(e.target.value)}
          onKeyDown={(e) => e.key === "Escape" && onCancel()}
          placeholder="~/code/my-project"
          className="min-w-0 flex-1 rounded-lg border border-line bg-canvas px-2.5 py-1.5 font-mono text-[12px] outline-none focus:border-accent"
        />
        <button type="submit" className="rounded-lg bg-ink px-3 text-[12.5px] font-medium text-ink-fg hover:opacity-90">
          Start
        </button>
      </div>
    </form>
  );
}
