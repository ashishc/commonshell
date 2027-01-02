import { SavingsChip } from "./SavingsChip";
import { Clock, FolderOpen, Loader2, MoreHorizontal, Plus, Search, Trash2, X } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { appKeys, prettyPath, timeAgo } from "../format";
import { sessions, type HistoryEntry } from "../sessions";
import { STATUS_DOT, STATUS_LABEL } from "./TitleBar";

/** Where the last Sessions list is kept, so it shows at once on the next start. */
const HISTORY_CACHE = "cs.history.last";

function readHistory(): HistoryEntry[] | null {
  try {
    const raw = localStorage.getItem(HISTORY_CACHE);
    return raw ? (JSON.parse(raw) as HistoryEntry[]) : null;
  } catch {
    return null;
  }
}

/** Load the Sessions list; `reload` after opening or forgetting one. The list
 * from last time shows at once (reading every past conversation takes a
 * moment), then the fresh one replaces it. A failed read keeps what is shown. */
export function useHistory(deps: unknown[] = []): { entries: HistoryEntry[] | null; reload: () => void } {
  const [entries, setEntries] = useState<HistoryEntry[] | null>(readHistory);
  const [tick, setTick] = useState(0);
  useEffect(() => {
    let alive = true;
    sessions
      .history()
      .then((e) => {
        if (!alive) return;
        setEntries(e);
        try {
          localStorage.setItem(HISTORY_CACHE, JSON.stringify(e));
        } catch {
          // storage full or unavailable: only a convenience
        }
      })
      .catch(() => alive && setEntries((p) => p ?? []));
    return () => {
      alive = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [tick, ...deps]);
  return { entries, reload: () => setTick((t) => t + 1) };
}

/** One session: status or clock, title, folder, when, first prompt. */
export function SessionRow(props: {
  entry: HistoryEntry;
  selected?: boolean;
  onOpen: () => void;
  onForget?: () => void;
  /** Close this open session (it stays in history). */
  onClose?: () => void;
  onHover?: () => void;
  /** Touch: a ⋯ button for session actions (rename, close). */
  onMore?: () => void;
  /** Phone: a session that is starting or working shows a spinner instead of its dot. */
  spinner?: boolean;
}): React.JSX.Element {
  const e = props.entry;
  const working = props.spinner && e.open && (e.status === "busy" || e.status === "starting");
  return (
    <div
      role="option"
      aria-selected={props.selected}
      data-testid={`history-${e.open ? "open" : "recent"}`}
      onClick={props.onOpen}
      onMouseEnter={props.onHover}
      className={`group flex cursor-default gap-3 rounded-lg px-3 py-2.5 ${props.selected ? "bg-raised" : "hover:bg-raised/70"}`}
    >
      <div className="mt-1.5 shrink-0">
        {working ? (
          <Loader2
            size={14}
            strokeWidth={2.2}
            data-testid="session-working"
            role="img"
            aria-label={STATUS_LABEL[e.status!]}
            className="-mt-0.5 animate-spin text-accent-ink motion-reduce:animate-none"
          />
        ) : e.open && e.status ? (
          <span className={`block size-2 rounded-full ${STATUS_DOT[e.status]}`} title={STATUS_LABEL[e.status]} />
        ) : (
          <Clock size={13} strokeWidth={1.8} className="-mt-0.5 text-subtle" />
        )}
      </div>
      <div className="min-w-0 flex-1">
        <div className="flex items-baseline gap-3">
          {e.engine && (
            <span
              data-testid="history-engine"
              className="shrink-0 self-center rounded bg-accent-soft px-1 text-[length:calc(10px*var(--cs-text,1))] font-semibold tracking-wide text-accent-ink uppercase"
              aria-label={`Runs ${e.engine}`}
            >
              {e.engine}
            </span>
          )}
          <span className="min-w-0 truncate text-[length:calc(13px*var(--cs-text,1))] font-medium text-fg">{e.title}</span>
          <span className="ml-auto shrink-0 text-[length:calc(11px*var(--cs-text,1))] text-subtle tabular-nums">
            {e.open ? "Open" : timeAgo(e.last_active)}
          </span>
        </div>
        {e.preview && <p className="mt-0.5 line-clamp-2 text-[length:calc(12px*var(--cs-text,1))] leading-snug text-dim">{e.preview}</p>}
        <p className="mt-1 truncate font-mono text-[length:calc(10.5px*var(--cs-text,1))] text-subtle" title={e.cwd}>
          {prettyPath(e.cwd)}
        </p>
      </div>
      {props.onClose && (
        <button
          type="button"
          aria-label={`Close ${e.title}`}
          title="Close session"
          data-testid="session-row-close"
          onClick={(ev) => {
            ev.stopPropagation();
            props.onClose?.();
          }}
          className={`grid size-6 shrink-0 place-items-center self-start rounded-md text-subtle hover:bg-surface hover:text-fg ${
            props.selected ? "" : "opacity-0 group-hover:opacity-100 focus-visible:opacity-100"
          }`}
        >
          <X size={13} strokeWidth={2} />
        </button>
      )}
      {props.onMore && (
        <button
          type="button"
          aria-label={`Actions for ${e.title}`}
          data-testid="session-more"
          onClick={(ev) => {
            ev.stopPropagation();
            props.onMore?.();
          }}
          className="grid size-9 shrink-0 place-items-center self-center rounded-lg text-subtle active:bg-raised"
        >
          <MoreHorizontal size={18} strokeWidth={1.9} />
        </button>
      )}
      {props.onForget && (
        <button
          type="button"
          aria-label={`Remove ${e.title} from history`}
          title="Remove from history"
          data-testid="history-forget"
          onClick={(ev) => {
            ev.stopPropagation();
            props.onForget?.();
          }}
          className="grid size-6 shrink-0 place-items-center self-center rounded text-subtle opacity-0 group-hover:opacity-100 hover:bg-danger-soft hover:text-danger"
        >
          <Trash2 size={13} strokeWidth={1.8} />
        </button>
      )}
    </div>
  );
}

/** Popover listing open tabs and past sessions. */
export function SessionsPanel(props: {
  onSelect: (id: string) => void;
  onReopen: (id: string) => void;
  /** Close an open session from the list. */
  onCloseSession: (id: string) => void;
  onNew: () => void;
  onClose: () => void;
}): React.JSX.Element {
  const { entries, reload } = useHistory();
  const [query, setQuery] = useState("");
  const [cursor, setCursor] = useState(0);
  const ref = useRef<HTMLDivElement>(null);

  const visible = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!entries) return [];
    if (!q) return entries;
    return entries.filter((e) => `${e.title} ${e.cwd} ${e.preview ?? ""}`.toLowerCase().includes(q));
  }, [entries, query]);
  const open = visible.filter((e) => e.open);
  const recent = visible.filter((e) => !e.open);
  const ordered = [...open, ...recent];

  useEffect(() => setCursor(0), [query]);
  useEffect(() => {
    const close = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) props.onClose();
    };
    document.addEventListener("mousedown", close);
    return () => document.removeEventListener("mousedown", close);
  }, [props]);

  const choose = (e: HistoryEntry) => (e.open ? props.onSelect(e.id) : props.onReopen(e.id));

  const forget = (id: string) => {
    sessions.forget(id).then(reload).catch(() => {});
  };

  return (
    <div
      ref={ref}
      data-testid="sessions-panel"
      role="dialog"
      aria-label="Sessions"
      className="absolute top-12 left-[min(140px,10vw)] z-40 flex max-h-[min(560px,75vh)] w-[460px] max-w-[calc(100vw-min(140px,10vw)-12px)] flex-col overflow-hidden rounded-xl border border-line bg-surface shadow-pop"
    >
      <div className="flex items-center gap-2 border-b border-line px-3">
        <Search size={14} strokeWidth={1.8} className="text-subtle" />
        <input
          autoFocus
          data-testid="sessions-search"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Escape") props.onClose();
            else if (e.key === "ArrowDown") {
              e.preventDefault();
              setCursor((c) => Math.min(c + 1, ordered.length - 1));
            } else if (e.key === "ArrowUp") {
              e.preventDefault();
              setCursor((c) => Math.max(c - 1, 0));
            } else if (e.key === "Enter" && ordered[cursor]) choose(ordered[cursor]);
          }}
          placeholder="Search sessions by name, folder or prompt"
          className="h-11 min-w-0 flex-1 bg-transparent text-[length:calc(13px*var(--cs-text,1))] outline-none placeholder:text-subtle"
        />
        <SavingsChip />
        <kbd>esc</kbd>
      </div>

      <div role="listbox" className="min-h-0 flex-1 overflow-y-auto p-1.5">
        {entries === null && <p className="px-3 py-6 text-center text-[length:calc(12.5px*var(--cs-text,1))] text-subtle">Loading sessions…</p>}
        {entries !== null && ordered.length === 0 && (
          <p className="px-3 py-8 text-center text-[length:calc(12.5px*var(--cs-text,1))] text-subtle">
            {query ? `No sessions match “${query}”.` : `No sessions yet. Start one with ${appKeys("⌘T")}.`}
          </p>
        )}
        {open.length > 0 && <GroupLabel>Open</GroupLabel>}
        {open.map((e, i) => (
          <SessionRow
            key={e.id}
            entry={e}
            selected={cursor === i}
            onHover={() => setCursor(i)}
            onOpen={() => choose(e)}
            onClose={e.open && !e.shell ? () => props.onCloseSession(e.id) : undefined}
          />
        ))}
        {recent.length > 0 && <GroupLabel>Recent</GroupLabel>}
        {recent.map((e, i) => (
          <SessionRow
            key={e.id}
            entry={e}
            selected={cursor === open.length + i}
            onHover={() => setCursor(open.length + i)}
            onOpen={() => choose(e)}
            onForget={() => forget(e.id)}
          />
        ))}
      </div>

      <div className="flex items-center justify-between border-t border-line bg-canvas px-3 py-2 text-[length:calc(11.5px*var(--cs-text,1))] text-subtle">
        <span className="flex items-center gap-1.5">
          <FolderOpen size={12} strokeWidth={1.8} /> Reopening resumes the conversation
        </span>
        <button
          type="button"
          onClick={props.onNew}
          className="flex items-center gap-1 rounded-md px-2 py-1 font-medium text-fg hover:bg-raised"
        >
          <Plus size={13} strokeWidth={2} /> New session <kbd className="ml-1">{appKeys("⌘T")}</kbd>
        </button>
      </div>
    </div>
  );
}

function GroupLabel({ children }: { children: React.ReactNode }): React.JSX.Element {
  return (
    <div className="px-3 pt-2.5 pb-1 text-[length:calc(10.5px*var(--cs-text,1))] font-semibold tracking-[0.08em] text-subtle uppercase">{children}</div>
  );
}
