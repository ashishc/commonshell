import { Clock, GitBranch, PanelLeftClose, Search, Sparkles, SquareTerminal, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { appKeys, prettyPath, timeAgo } from "../format";
import { onSessionEvent, type SessionInfo } from "../sessions";
import { HistoryResults, useHistorySearch } from "./HistorySearch";
import { useHistory } from "./SessionsPanel";
import { RenameInput, STATUS_DOT, STATUS_LABEL, type Led } from "./TitleBar";

// The left sidebar of the desktop window: the open sessions (Active) at the
// top, closed ones (Past) below, with a deep search inside past
// conversations. ⌘B shows and hides it; its width and whether it is shown
// are kept in localStorage (cs.sidebar.width, cs.sidebar.open).

export const SIDEBAR_MIN = 200;
export const SIDEBAR_MAX = 440;
export const SIDEBAR_DEFAULT = 260;

export function loadSidebar(): { open: boolean; width: number } {
  let open = true;
  let width = SIDEBAR_DEFAULT;
  try {
    const o = localStorage.getItem("cs.sidebar.open");
    if (o !== null) open = o === "1";
    const w = Number(localStorage.getItem("cs.sidebar.width"));
    if (w >= SIDEBAR_MIN && w <= SIDEBAR_MAX) width = w;
  } catch {
    /* defaults */
  }
  return { open, width };
}

export function saveSidebar(state: { open?: boolean; width?: number }): void {
  try {
    if (state.open !== undefined) localStorage.setItem("cs.sidebar.open", state.open ? "1" : "0");
    if (state.width !== undefined) localStorage.setItem("cs.sidebar.width", String(Math.round(state.width)));
  } catch {
    /* not kept */
  }
}

/** Whether the sidebar shows and how wide it is. `toggle` is for buttons;
 * `shortcut` is ⌘B, from the app menu and from the keyboard where the menu
 * doesn't take the key. */
export function useSidebar(): {
  sidebar: { open: boolean; width: number };
  setWidth: (w: number) => void;
  toggle: () => void;
  shortcut: () => void;
} {
  const [sidebar, setSidebar] = useState(loadSidebar);
  const last = useRef(0);
  const toggle = useCallback(() => setSidebar((s) => ({ ...s, open: !s.open })), []);
  const shortcut = useCallback(() => {
    // The menu and the key can both see one press of ⌘B: it counts once.
    if (Date.now() - last.current < 150) return;
    last.current = Date.now();
    toggle();
  }, [toggle]);
  useEffect(() => saveSidebar({ open: sidebar.open }), [sidebar.open]);
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.metaKey && !e.ctrlKey && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "b") {
        e.preventDefault();
        shortcut();
      }
    };
    window.addEventListener("keydown", key, true);
    return () => window.removeEventListener("keydown", key, true);
  }, [shortcut]);
  const setWidth = useCallback((width: number) => setSidebar((s) => ({ ...s, width })), []);
  return { sidebar, setWidth, toggle, shortcut };
}

export function SessionsSidebar(props: {
  sessions: SessionInfo[];
  /** Tabs whose finished work you haven't looked at yet. */
  done: ReadonlySet<string>;
  activeId: string | null;
  /** A session is shown (not Settings or Projects). */
  showingSession: boolean;
  width: number;
  onWidth: (width: number) => void;
  onHide: () => void;
  onSelect: (id: string) => void;
  onClose: (id: string) => void;
  onRename: (id: string, title: string) => void;
  onReopen: (id: string) => void;
}): React.JSX.Element {
  const [editing, setEditing] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  // Past sessions change when a tab closes or reopens, here or from a phone.
  const [changed, setChanged] = useState(0);
  useEffect(() => onSessionEvent((e) => e.type === "sessions_changed" && setChanged((n) => n + 1)), []);
  const { entries } = useHistory([props.sessions.length, changed]);
  const past = (entries ?? []).filter((e) => !e.open);
  const search = useHistorySearch(query);

  const startResize = (e: React.PointerEvent) => {
    e.preventDefault();
    const startX = e.clientX;
    const start = props.width;
    let last = start;
    const move = (ev: PointerEvent) => {
      last = Math.min(SIDEBAR_MAX, Math.max(SIDEBAR_MIN, start + ev.clientX - startX));
      props.onWidth(last);
    };
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      saveSidebar({ width: last });
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };

  return (
    <aside
      data-testid="sessions-sidebar"
      aria-label="Sessions"
      style={{ width: props.width }}
      className="relative flex h-full min-h-0 shrink-0 flex-col border-r border-line bg-canvas"
    >
      <div className="flex h-9 shrink-0 items-center gap-1 pr-1 pl-3">
        <span className="flex-1 text-[length:calc(10.5px*var(--cs-text,1))] font-semibold tracking-[0.08em] text-subtle uppercase">
          Active <span className="tabular-nums">· {props.sessions.length}</span>
        </span>
        <button
          type="button"
          aria-label="Hide the sidebar"
          title={`Hide the sidebar (${appKeys("⌘B")})`}
          data-testid="sidebar-hide"
          onClick={props.onHide}
          className="grid size-6 place-items-center rounded-md text-subtle hover:bg-raised hover:text-fg"
        >
          <PanelLeftClose size={14} strokeWidth={1.8} />
        </button>
      </div>
      <div data-testid="sidebar-active" role="list" className="max-h-[45%] shrink-0 overflow-y-auto px-1.5 pb-2">
        {props.sessions.length === 0 && <p className="px-2 py-3 text-[length:calc(12px*var(--cs-text,1))] text-subtle">No open sessions. Start one with {appKeys("⌘T")}.</p>}
        {props.sessions.map((s, i) => {
          const active = props.showingSession && s.id === props.activeId;
          const led: Led = s.status === "ready" && props.done.has(s.id) ? "done" : s.status;
          const folder = prettyPath(s.worktree?.repo ?? s.cwd);
          return (
            <div
              key={s.id}
              role="listitem"
              aria-current={active ? "true" : undefined}
              data-testid={`sidebar-session-${i}`}
              data-id={s.id}
              title={`${folder}${s.worktree ? ` · branch ${s.worktree.branch}` : ""} · ${s.shell ? (s.status === "exited" ? "Exited" : "Running") : STATUS_LABEL[led]}${i < 9 ? ` · ${appKeys(`⌘${i + 1}`)}` : ""}`}
              onClick={() => props.onSelect(s.id)}
              onDoubleClick={() => setEditing(s.id)}
              onAuxClick={(e) => e.button === 1 && props.onClose(s.id)}
              className={`group flex cursor-default items-start gap-2 rounded-md px-2 py-1.5 ${
                active ? "bg-surface shadow-card ring-1 ring-line" : "hover:bg-raised"
              }`}
            >
              <span
                data-testid={`sidebar-led-${i}`}
                data-led={led}
                aria-label={STATUS_LABEL[led]}
                className={`mt-[7px] size-1.5 shrink-0 rounded-full ${STATUS_DOT[led]}`}
              />
              <span className="min-w-0 flex-1">
                <span className="flex min-w-0 items-center gap-1.5">
                  {s.shell && <SquareTerminal size={12} strokeWidth={2} className="shrink-0 text-dim" aria-label="Shell" />}
                  {s.agent && (!s.engine || s.engine === "antigravity") && !s.shell && <Sparkles size={11} strokeWidth={2} className="shrink-0 text-accent-ink" aria-label="Commonshell agent" />}
                  {s.engine && (
                    <span
                      data-testid={`sidebar-engine-${i}`}
                      aria-label={`Runs ${s.engine}`}
                      className="shrink-0 rounded bg-accent-soft px-1 text-[length:calc(10px*var(--cs-text,1))] font-semibold tracking-wide text-accent-ink uppercase"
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
                    <span data-testid={`sidebar-title-${i}`} className={`min-w-0 flex-1 truncate text-[length:calc(12.5px*var(--cs-text,1))] ${active ? "font-medium text-fg" : "text-fg"}`}>
                      {s.title}
                    </span>
                  )}
                </span>
                <span className="flex min-w-0 items-center gap-1.5 text-[length:calc(10.5px*var(--cs-text,1))] text-subtle">
                  {s.worktree && (
                    <span data-testid={`sidebar-branch-${i}`} className="flex min-w-0 shrink items-center gap-0.5 text-dim">
                      <GitBranch size={10} strokeWidth={2} className="shrink-0" aria-label="Branch" />
                      <span className="truncate">{s.worktree.branch}</span>
                    </span>
                  )}
                  <span className="min-w-0 flex-1 truncate font-mono">{folder}</span>
                </span>
              </span>
              <button
                type="button"
                aria-label={`Close ${s.title}`}
                title={`Close session (${appKeys("⌘W")})`}
                data-testid={`sidebar-close-${i}`}
                onClick={(e) => {
                  e.stopPropagation();
                  props.onClose(s.id);
                }}
                className={`grid size-5 shrink-0 place-items-center rounded text-subtle hover:bg-line hover:text-fg ${active ? "" : "opacity-0 group-hover:opacity-100 focus-visible:opacity-100"}`}
              >
                <X size={12} strokeWidth={2} />
              </button>
            </div>
          );
        })}
      </div>

      <div className="flex min-h-0 flex-1 flex-col border-t border-line">
        <div className="flex h-9 shrink-0 items-center px-3">
          <span className="flex-1 text-[length:calc(10.5px*var(--cs-text,1))] font-semibold tracking-[0.08em] text-subtle uppercase">
            Past <span className="tabular-nums">· {past.length}</span>
          </span>
        </div>
        <div className="shrink-0 px-2 pb-1.5">
          <div className="flex h-7 items-center gap-1 rounded-md border border-line bg-surface pl-2 focus-within:border-accent">
            <Search size={12} strokeWidth={1.8} className="shrink-0 text-subtle" />
            <input
              data-testid="sidebar-search"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => e.key === "Escape" && setQuery("")}
              placeholder="Search inside past chats"
              aria-label="Search inside past sessions"
              autoCapitalize="off"
              autoCorrect="off"
              spellCheck={false}
              className="min-w-0 flex-1 bg-transparent text-[length:calc(12px*var(--cs-text,1))] text-fg outline-none placeholder:text-subtle"
            />
            {query && (
              <button type="button" aria-label="Clear search" data-testid="sidebar-search-clear" onClick={() => setQuery("")} className="grid size-6 place-items-center rounded text-subtle hover:text-fg">
                <X size={12} strokeWidth={2} />
              </button>
            )}
          </div>
        </div>
        <div data-testid="sidebar-past" role="list" className="min-h-0 flex-1 overflow-y-auto px-1.5 pb-2">
          {query.trim() ? (
            <HistoryResults query={query} {...search} onOpen={props.onReopen} />
          ) : entries === null ? (
            <p className="px-2 py-3 text-[length:calc(12px*var(--cs-text,1))] text-subtle">Loading…</p>
          ) : past.length === 0 ? (
            <p className="px-2 py-3 text-[length:calc(12px*var(--cs-text,1))] leading-relaxed text-subtle">Sessions you close show up here, ready to reopen.</p>
          ) : (
            past.map((e) => (
              <button
                key={e.id}
                type="button"
                role="listitem"
                data-testid="sidebar-past-row"
                data-id={e.id}
                title={`${prettyPath(e.cwd)} · reopen it`}
                onClick={() => props.onReopen(e.id)}
                className="flex w-full flex-col gap-0.5 rounded-md px-2 py-1.5 text-left hover:bg-raised"
              >
                <span className="flex min-w-0 items-center gap-1.5">
                  <Clock size={11} strokeWidth={1.8} className="shrink-0 text-subtle" />
                  {e.engine && (
                    <span className="shrink-0 rounded bg-accent-soft px-1 text-[length:calc(10px*var(--cs-text,1))] font-semibold tracking-wide text-accent-ink uppercase">{e.engine}</span>
                  )}
                  <span className="min-w-0 flex-1 truncate text-[length:calc(12.5px*var(--cs-text,1))] text-fg">{e.title}</span>
                  <span className="shrink-0 text-[length:calc(10.5px*var(--cs-text,1))] text-subtle tabular-nums">{timeAgo(e.last_active)}</span>
                </span>
                {e.preview && <span className="truncate pl-[17px] text-[length:calc(11px*var(--cs-text,1))] text-dim">{e.preview}</span>}
              </button>
            ))
          )}
        </div>
      </div>

      <div
        role="separator"
        aria-orientation="vertical"
        aria-label="Resize the sidebar"
        data-testid="sidebar-resize"
        onPointerDown={startResize}
        onDoubleClick={() => {
          props.onWidth(SIDEBAR_DEFAULT);
          saveSidebar({ width: SIDEBAR_DEFAULT });
        }}
        className="absolute inset-y-0 -right-1 z-10 w-2 cursor-col-resize hover:bg-accent/40"
      />
    </aside>
  );
}
