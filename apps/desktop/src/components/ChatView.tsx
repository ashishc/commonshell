import {
  ArrowUp,
  Bot,
  Check,
  ChevronRight,
  CircleAlert,
  FilePen,
  FileText,
  FolderOpen,
  Globe,
  Layers,
  ListTodo,
  RotateCw,
  Search,
  Square,
  SquareTerminal,
  Wrench,
  X,
} from "lucide-react";
import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { compactNumber, displayPath, prettyPath } from "../format";
import { onSessionEvent, sessions, type ChatItem, type SessionInfo } from "../sessions";
import { track } from "../pwa/track";
import { Linkified, Markdown } from "./Markdown";
import { PermissionCard, TerminalPromptCard } from "./PermissionCard";

type ToolUse = Extract<ChatItem, { kind: "tool_use" }>;
type ToolResult = Extract<ChatItem, { kind: "tool_result" }>;

const TOOL_ICONS: [RegExp, typeof Wrench][] = [
  [/^(Bash|BashOutput|KillShell)$/, SquareTerminal],
  [/^(Read|NotebookRead)$/, FileText],
  [/^(Edit|MultiEdit|Write|NotebookEdit)$/, FilePen],
  [/^(Grep|Glob|LS)$/, Search],
  [/^(WebFetch|WebSearch)$/, Globe],
  [/^(Task|Agent)$/, Bot],
  [/^(TodoWrite|TaskCreate|TaskUpdate)$/, ListTodo],
];

function toolIcon(name: string): typeof Wrench {
  return TOOL_ICONS.find(([re]) => re.test(name))?.[1] ?? Wrench;
}

/** The most telling argument of a tool call, for its one-line summary. */
function toolPreview(input: unknown, cwd: string): string {
  if (typeof input !== "object" || input === null) return "";
  const fields = input as Record<string, unknown>;
  for (const key of ["command", "file_path", "path", "pattern", "url", "query", "description", "prompt"]) {
    const value = fields[key];
    if (typeof value === "string") return key === "file_path" || key === "path" ? displayPath(value, cwd) : value;
  }
  return "";
}

/** What to show for a call's input when expanded, or null if the summary says it all. */
function inputDetail(name: string, input: unknown): string | null {
  if (typeof input !== "object" || input === null) return null;
  const fields = input as Record<string, unknown>;
  if (/^Bash/.test(name) && typeof fields.command === "string") return `$ ${fields.command}`;
  const extra = Object.keys(fields).filter((k) => !["file_path", "path", "pattern", "url", "query", "description"].includes(k));
  return extra.length === 0 ? null : JSON.stringify(input, null, 2);
}

const CLIP = 6000;

function clip(text: string, max = CLIP): string {
  return text.length > max ? `${text.slice(0, max)}\n…` : text;
}

/** A tool call and (once it arrives) its result, as one collapsible row. */
function ToolRow(props: { use: ToolUse; result?: ToolResult; running: boolean; cwd: string; step?: number }): React.JSX.Element {
  const { use, result, running } = props;
  const Icon = toolIcon(use.name);
  const preview = toolPreview(use.input, props.cwd);
  const detail = inputDetail(use.name, use.input);
  return (
    <details data-testid="tool-row" className="group rounded-lg border border-line bg-surface text-[length:calc(12.5px*var(--cs-text,1))] open:bg-canvas/40">
      <summary className="flex cursor-default list-none items-center gap-2 px-2.5 py-1.5 select-none [&::-webkit-details-marker]:hidden">
        <ChevronRight size={13} strokeWidth={2} className="shrink-0 text-subtle transition-transform group-open:rotate-90" />
        {props.step !== undefined && (
          <span data-testid="tool-step" className="min-w-4 shrink-0 text-right font-mono text-[length:calc(11px*var(--cs-text,1))] text-subtle tabular-nums">
            {props.step}
          </span>
        )}
        <Icon size={14} strokeWidth={1.8} className="shrink-0 text-dim" />
        <span className="shrink-0 font-medium text-fg">{use.name}</span>
        <span className="min-w-0 flex-1 truncate font-mono text-[length:calc(11.5px*var(--cs-text,1))] text-subtle">{preview}</span>
        {result ? (
          result.is_error ? (
            <span className="flex shrink-0 items-center gap-1 text-danger">
              <X size={13} strokeWidth={2.2} /> Failed
            </span>
          ) : (
            <Check size={14} strokeWidth={2.2} className="shrink-0 text-ok" aria-label="Done" />
          )
        ) : running ? (
          <span className="size-1.5 shrink-0 rounded-full bg-accent cs-pulse" aria-label="Running" />
        ) : null}
      </summary>
      <div className="space-y-2 border-t border-line px-3 py-2.5">
        {detail && (
          <pre className="max-h-48 overflow-auto rounded-md bg-raised px-2.5 py-2 font-mono text-[length:calc(11.5px*var(--cs-text,1))] leading-relaxed whitespace-pre-wrap text-dim">
            <Linkified text={detail} />
          </pre>
        )}
        {result && (
          <pre
            className={`max-h-80 overflow-auto rounded-md px-2.5 py-2 font-mono text-[length:calc(11.5px*var(--cs-text,1))] leading-relaxed whitespace-pre-wrap ${
              result.is_error ? "bg-danger-soft text-danger" : "bg-raised text-fg"
            }`}
          >
            {result.content ? (
              <Linkified text={clip(result.content)} cutAt={result.content.length > CLIP ? CLIP : undefined} />
            ) : (
              "(no output)"
            )}
          </pre>
        )}
      </div>
    </details>
  );
}

/** What kind of work a call is, for a group's summary: Claude's tool names, or the ACP `_kind` (Kiro and others). */
type Work = "command" | "read" | "edit" | "search" | "web" | "other";

function workOf(use: ToolUse): Work {
  const kind = typeof use.input === "object" && use.input !== null ? (use.input as Record<string, unknown>)._kind : undefined;
  if (/^(Bash|BashOutput|KillShell)$/.test(use.name) || kind === "execute") return "command";
  if (/^(Read|NotebookRead)$/.test(use.name) || kind === "read") return "read";
  if (/^(Edit|MultiEdit|Write|NotebookEdit)$/.test(use.name) || kind === "edit" || kind === "delete" || kind === "move") return "edit";
  if (/^(Grep|Glob|LS)$/.test(use.name) || kind === "search") return "search";
  if (/^(WebFetch|WebSearch)$/.test(use.name) || kind === "fetch") return "web";
  return "other";
}

const WORK_WORDS: Record<Work, (n: number) => string> = {
  command: (n) => `ran ${n} ${n === 1 ? "command" : "commands"}`,
  read: (n) => `read ${n} ${n === 1 ? "file" : "files"}`,
  edit: (n) => `edited ${n} ${n === 1 ? "file" : "files"}`,
  search: (n) => `searched ${n} ${n === 1 ? "time" : "times"}`,
  web: (n) => `fetched ${n} ${n === 1 ? "page" : "pages"}`,
  other: (n) => `used ${n} ${n === 1 ? "tool" : "tools"}`,
};

/** "Ran 4 commands, read 2 files": a group's calls by kind, in the order they first came. */
function groupSummary(uses: ToolUse[]): string {
  const counts = new Map<Work, number>();
  for (const u of uses) counts.set(workOf(u), (counts.get(workOf(u)) ?? 0) + 1);
  const text = [...counts].map(([w, n]) => WORK_WORDS[w](n)).join(", ");
  return text.charAt(0).toUpperCase() + text.slice(1);
}

/**
 * Several tool calls in a row, folded into one row so the chat isn't a wall of
 * commands. Expanding it shows each call. While one is still running, the row
 * shows it, so the work stays visible without expanding.
 */
function ToolGroup(props: { uses: ToolUse[]; results: Map<string, ToolResult>; running: boolean; cwd: string }): React.JSX.Element {
  const { uses, results, running } = props;
  const failed = uses.filter((u) => results.get(u.id)?.is_error).length;
  const pending = uses.filter((u) => !results.has(u.id));
  const live = running && pending.length > 0 ? pending[pending.length - 1] : null;
  const LiveIcon = live ? toolIcon(live.name) : null;
  return (
    <details data-testid="tool-group" className="group/g rounded-lg border border-line bg-surface text-[length:calc(12.5px*var(--cs-text,1))]">
      <summary
        data-testid="tool-group-summary"
        className="flex cursor-default list-none items-center gap-2 px-2.5 py-1.5 select-none [&::-webkit-details-marker]:hidden"
      >
        <ChevronRight size={13} strokeWidth={2} className="shrink-0 text-subtle transition-transform group-open/g:rotate-90" />
        <Layers size={14} strokeWidth={1.8} className="shrink-0 text-dim" />
        <span className="shrink-0 font-medium text-fg">{groupSummary(uses)}</span>
        {live && LiveIcon ? (
          <span data-testid="tool-group-live" className="flex min-w-0 flex-1 items-center gap-1.5 text-subtle">
            <LiveIcon size={13} strokeWidth={1.8} className="shrink-0" />
            <span className="min-w-0 truncate font-mono text-[length:calc(11.5px*var(--cs-text,1))]">{toolPreview(live.input, props.cwd) || live.name}</span>
          </span>
        ) : (
          <span className="flex-1" />
        )}
        <span data-testid="tool-group-steps" className="shrink-0 text-subtle tabular-nums">
          {live ? `step ${uses.indexOf(live) + 1} of ${uses.length}` : `${uses.length} steps`}
        </span>
        {failed > 0 ? (
          <span data-testid="tool-group-failed" className="flex shrink-0 items-center gap-1 text-danger">
            <X size={13} strokeWidth={2.2} /> {failed} failed
          </span>
        ) : live ? (
          <span className="size-1.5 shrink-0 rounded-full bg-accent cs-pulse" aria-label="Running" />
        ) : pending.length === 0 ? (
          <Check size={14} strokeWidth={2.2} className="shrink-0 text-ok" aria-label="Done" />
        ) : null}
      </summary>
      <div className="flex flex-col gap-1.5 border-t border-line p-1.5">
        {uses.map((u, i) => (
          <ToolRow key={u.id} use={u} result={results.get(u.id)} running={running} cwd={props.cwd} step={i + 1} />
        ))}
      </div>
    </details>
  );
}

type Block = { item: ChatItem; index: number } | { group: ToolUse[]; index: number };

/** The items to draw: tool calls in a row (results in between don't count) become one group. */
function blocks(items: ChatItem[], start: number): Block[] {
  const out: Block[] = [];
  let run: { uses: ToolUse[]; index: number } | null = null;
  const flush = () => {
    if (run) out.push(run.uses.length === 1 ? { item: run.uses[0], index: run.index } : { group: run.uses, index: run.index });
    run = null;
  };
  items.slice(start).forEach((item, i) => {
    if (item.kind === "tool_use") {
      if (run) run.uses.push(item);
      else run = { uses: [item], index: start + i };
    } else if (item.kind !== "tool_result") {
      flush();
      out.push({ item, index: start + i });
    }
  });
  flush();
  return out;
}

function TurnFooter({ item }: { item: Extract<ChatItem, { kind: "done" }> }): React.JSX.Element {
  const parts: string[] = [];
  if (item.duration_ms !== null) parts.push(`${(item.duration_ms / 1000).toFixed(1)}s`);
  if (item.input_tokens !== null || item.output_tokens !== null) {
    parts.push(`${compactNumber(item.input_tokens ?? 0)} in · ${compactNumber(item.output_tokens ?? 0)} out tokens`);
  }
  return (
    <div className="flex flex-col gap-2">
      <div
        data-testid="turn-footer"
        className={`flex items-center gap-2 text-[length:calc(11.5px*var(--cs-text,1))] tabular-nums ${item.is_error ? "text-danger" : "text-subtle"}`}
      >
        <span className="h-px flex-1 bg-line" />
        <span>{item.is_error ? "Turn failed" : parts.join(" · ")}</span>
        <span className="h-px flex-1 bg-line" />
      </div>

    </div>
  );
}

type ChatEvent = { type: "chat" | "chat_update"; seq: number; item: ChatItem };

/** Where a log's live events land: event seq s is item s - offset. A trimmed
 * log starts with a notice (item 0) that no event may replace. */
type Place = { offset: number; first: number };

function placeOf(trimmed: number | undefined): Place {
  return trimmed ? { offset: trimmed - 1, first: 1 } : { offset: 0, first: 0 };
}

/** Apply a live chat event (see `sessions.chatLog`). */
function applyChat(prev: ChatItem[], e: ChatEvent, at: Place): { items: ChatItem[]; gap: boolean } {
  const i = e.seq - at.offset;
  if (e.type === "chat_update") {
    return { items: i >= at.first && i < prev.length ? prev.map((it, j) => (j === i ? e.item : it)) : prev, gap: false };
  }
  if (i === prev.length) return { items: [...prev, e.item], gap: false };
  return { items: prev, gap: i > prev.length }; // behind: already have it; ahead: missed some
}

/** Phone only: the last log seen per session, so a cold start (Android
 * stopped the app in the background) shows the chat at once. */
const CACHE_PREFIX = "cs.chat.";
const CACHE_MAX_CHARS = 1_500_000;
const CACHE_SESSIONS = 6;

function readCache(id: string): { items: ChatItem[]; at: Place } | null {
  try {
    const raw = localStorage.getItem(CACHE_PREFIX + id);
    return raw ? (JSON.parse(raw) as { items: ChatItem[]; at: Place }) : null;
  } catch {
    return null;
  }
}

function writeCache(id: string, items: ChatItem[], at: Place): void {
  try {
    const raw = JSON.stringify({ items, at });
    const index = (JSON.parse(localStorage.getItem(`${CACHE_PREFIX}index`) ?? "[]") as string[]).filter((x) => x !== id);
    if (raw.length > CACHE_MAX_CHARS) localStorage.removeItem(CACHE_PREFIX + id);
    else {
      localStorage.setItem(CACHE_PREFIX + id, raw);
      index.unshift(id);
    }
    for (const old of index.splice(CACHE_SESSIONS)) localStorage.removeItem(CACHE_PREFIX + old);
    localStorage.setItem(`${CACHE_PREFIX}index`, JSON.stringify(index));
  } catch {
    // storage full or unavailable: only a convenience
  }
}

const DRAFT_PREFIX = "cs.draft.";

function readDraft(id: string): string {
  try {
    return localStorage.getItem(DRAFT_PREFIX + id) ?? "";
  } catch {
    return "";
  }
}

/** `refresh`: bump to reload the log in place (back from the background,
 * reconnected), keeping what is shown until the new log arrives.
 * `cached`: keep the last log on this device for an instant cold start. */

/** How many chat items a long conversation draws at first, and adds with each "Show earlier". */
const CHAT_WINDOW = 150;

/** What a tab's agent is called: Claude unless it runs another engine. */
const ENGINE_NAMES: Record<string, string> = { kiro: "Kiro", codex: "Codex", opencode: "OpenCode", antigravity: "Antigravity", grok: "Grok" };
function agentName(engine?: string | null): string {
  if (!engine || engine === "claude") return "Claude";
  return ENGINE_NAMES[engine] ?? engine.charAt(0).toUpperCase() + engine.slice(1);
}

function ChatViewImpl({
  session,
  refresh = 0,
  cached = false,
}: {
  session: SessionInfo;
  refresh?: number;
  cached?: boolean;
}): React.JSX.Element {
  const [initial] = useState(() => (cached ? readCache(session.id) : null));
  // The agent this tab runs, by name: Claude, or another engine (Kiro, Codex, …).
  const agent = agentName(session.cli_agent?.engine ?? session.engine);
  const [items, setItems] = useState<ChatItem[]>(initial?.items ?? []);
  // Long conversations draw only their latest part; "Show earlier" adds more.
  const [shown, setShown] = useState(CHAT_WINDOW);
  const start = Math.max(0, items.length - shown);
  const earlier = useRef<number | null>(null);
  /** Only the end of the transcript was read; `full` asks for all of it on the next load. */
  const [truncated, setTruncated] = useState(false);
  const full = useRef(false);
  /** The log has been read at least once (or came from the cache). */
  const [loaded, setLoaded] = useState(initial !== null);
  const [error, setError] = useState<string | null>(null);
  const [draft, setDraft] = useState(() => readDraft(session.id));
  const listRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const loadedRef = useRef(initial !== null);
  const place = useRef<Place>(initial?.at ?? placeOf(undefined));
  const reload = useRef<() => void>(() => {});

  useEffect(() => {
    let alive = true;
    /** Only the newest load applies; live events that arrive while one is
     * in flight are kept and applied on top of the log it returns. */
    let generation = 0;
    let pending: ChatEvent[] | null = null;
    const load = async () => {
      const mine = ++generation;
      pending = [];
      try {
        const r = await sessions.chatLog(session.id, full.current);
        if (!alive || mine !== generation) return;
        // The phone (`cached`) can't read more from its Mac; its log carries a note saying so.
        setTruncated(Boolean(r.truncated) && !cached);
        const at = placeOf(r.trimmed);
        let next = r.items;
        let gap = false;
        for (const e of pending) {
          const step = applyChat(next, e, at);
          next = step.items;
          gap ||= step.gap;
        }
        pending = null;
        place.current = at;
        setItems(next);
        loadedRef.current = true;
        setLoaded(true);
        setError(null);
        if (gap) void load();
      } catch (err) {
        if (!alive || mine !== generation) return;
        const missed = pending ?? [];
        pending = null;
        setItems((prev) => missed.reduce((acc, e) => applyChat(acc, e, place.current).items, prev));
        // While the Mac is away the phone's link banner says so; keep showing the last log.
        if (!loadedRef.current) setError(String(err));
      }
    };
    reload.current = () => void load();
    const off = onSessionEvent((e) => {
      if (!("id" in e) || e.id !== session.id || !alive) return;
      if (e.type === "chat_reset") void load();
      else if (e.type === "chat" || e.type === "chat_update") {
        if (pending) {
          pending.push(e);
          return;
        }
        setItems((prev) => {
          const step = applyChat(prev, e, place.current);
          if (step.gap) queueMicrotask(() => void load()); // reload outside the updater
          return step.items;
        });
      }
    });
    void load();
    return () => {
      alive = false;
      off();
    };
  }, [session.id]);

  // Reload in place when asked, not for the value it was mounted with (the
  // effect above loads then).
  const mountedRefresh = useRef(refresh);
  useEffect(() => {
    if (refresh !== mountedRefresh.current) reload.current();
  }, [refresh]);

  // Keep the cache current, at most once a second.
  useEffect(() => {
    if (!cached || !loaded) return;
    const t = setTimeout(() => writeCache(session.id, items, place.current), 1000);
    return () => clearTimeout(t);
  }, [cached, loaded, items, session.id]);

  // An unsent message survives switching sessions and the app being stopped.
  useEffect(() => {
    try {
      if (draft) localStorage.setItem(DRAFT_PREFIX + session.id, draft);
      else localStorage.removeItem(DRAFT_PREFIX + session.id);
    } catch {
      // only a convenience
    }
  }, [draft, session.id]);

  // Follow new output unless the reader has scrolled up.
  const pinned = useRef(true);
  useLayoutEffect(() => {
    const el = listRef.current;
    if (el && pinned.current) el.scrollTop = el.scrollHeight;
  }, [items.length, session.status]);

  // Grow the composer with its text, up to a limit.
  useLayoutEffect(() => {
    const el = inputRef.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 208)}px`;
  }, [draft]);

  const results = useMemo(() => {
    const map = new Map<string, ToolResult>();
    for (const it of items) if (it.kind === "tool_result") map.set(it.tool_use_id, it);
    return map;
  }, [items]);

  const waiting = session.status === "waiting";
  const busy = session.status === "busy" || waiting;
  // While Claude works, sending stops it first. A question waiting for an
  // answer (above) comes first, though.
  const canSend = draft.trim() !== "" && (session.status === "ready" || session.status === "busy");

  const stop = async () => {
    setError(null);
    try {
      await sessions.interrupt(session.id);
    } catch (err) {
      setError(String(err));
    }
  };

  const submit = async () => {
    if (!canSend) return;
    const text = draft;
    setDraft("");
    setError(null);
    pinned.current = true;
    try {
      if (session.status === "busy") {
        await sessions.interrupt(session.id);
        // Let the stopped turn wind down before the new message arrives.
        await new Promise((r) => setTimeout(r, 600));
      }
      await sessions.send(session.id, text);
      track("message_sent");
    } catch (err) {
      setDraft(text);
      setError(String(err));
    }
  };

  // After "Show earlier", keep the view where it was (the new items go above it).
  useLayoutEffect(() => {
    const before = earlier.current;
    const el = listRef.current;
    if (before === null || !el) return;
    earlier.current = null;
    el.scrollTop += el.scrollHeight - before;
  }, [shown]);

  return (
    <div className="flex h-full min-h-0 flex-col bg-surface">
      <div
        ref={listRef}
        data-testid="chat-list"
        onScroll={(e) => {
          const el = e.currentTarget;
          pinned.current = el.scrollHeight - el.scrollTop - el.clientHeight < 80;
        }}
        className="cs-no-scrollbar min-h-0 flex-1 overflow-y-auto"
      >
        <div className="mx-auto flex max-w-3xl flex-col gap-4 px-6 pt-6 pb-8">
          {loaded && items.length === 0 && (
            <div className="flex flex-col items-center gap-2 pt-[12vh] text-center">
              <p className="text-[length:calc(15px*var(--cs-text,1))] font-medium text-fg">What should {agent} work on?</p>
              <p className="flex items-center gap-1.5 text-[length:calc(12.5px*var(--cs-text,1))] text-subtle">
                <FolderOpen size={13} strokeWidth={1.8} /> {prettyPath(session.cwd)}
              </p>
            </div>
          )}
          {(start > 0 || truncated) && (
            <button
              type="button"
              data-testid="chat-earlier"
              onClick={() => {
                earlier.current = listRef.current?.scrollHeight ?? null;
                if (start === 0 && truncated) {
                  // Everything read so far is shown: read the whole conversation.
                  full.current = true;
                  reload.current?.();
                }
                setShown((n) => n + CHAT_WINDOW);
              }}
              className="self-center rounded-full border border-line px-3 py-1 text-[length:calc(12.5px*var(--cs-text,1))] text-dim hover:bg-raised hover:text-fg"
            >
              {start > 0 ? `Show earlier (${start} more)` : "Show earlier"}
            </button>
          )}
          {blocks(items, start).map((block, b, all) => {
            const index = block.index;
            if ("group" in block) {
              // Only the newest group can still be running; an older one left without results was stopped.
              return <ToolGroup key={index} uses={block.group} results={results} running={busy && b === all.length - 1} cwd={session.cwd} />;
            }
            const item = block.item;
            switch (item.kind) {
              case "user":
                return (
                  <div
                    key={index}
                    className="max-w-[80%] self-end rounded-2xl rounded-br-md bg-raised px-4 py-2.5 text-[length:calc(14px*var(--cs-text,1))] leading-relaxed whitespace-pre-wrap [overflow-wrap:anywhere] text-fg"
                  >
                    <Linkified text={item.text} />
                  </div>
                );
              case "text":
                return (
                  <div key={index} data-testid="chat-reply" className="min-w-0 text-[length:calc(14px*var(--cs-text,1))] text-fg">
                    <Markdown text={item.text} />
                  </div>
                );
              case "tool_use":
                return <ToolRow key={index} use={item} result={results.get(item.id)} running={busy} cwd={session.cwd} />;
              case "tool_result":
                return null; // shown inside its tool row
              case "done":
                // A failed turn is not shown in chat: the footer is for finished turns only.
                return item.is_error ? null : <TurnFooter key={index} item={item} />;
              case "permission":
                return <PermissionCard key={index} sessionId={session.id} cwd={session.cwd} item={item} agent={agent} />;
              case "notice":
                return (
                  <div
                    key={index}
                    className="flex gap-2.5 rounded-lg border border-line bg-canvas px-3 py-2.5 text-[length:calc(12.5px*var(--cs-text,1))] text-dim"
                  >
                    <CircleAlert size={15} strokeWidth={1.8} className="mt-0.5 shrink-0" />
                    <pre className="min-w-0 flex-1 font-mono text-[length:calc(11.5px*var(--cs-text,1))] whitespace-pre-wrap [overflow-wrap:anywhere]">
                      <Linkified text={item.text} />
                    </pre>
                  </div>
                );
            }
          })}
          {session.prompt && <TerminalPromptCard key={session.prompt.question} sessionId={session.id} prompt={session.prompt} />}
          {busy && !waiting && (
            <div className="flex items-center gap-2 text-[length:calc(12.5px*var(--cs-text,1))] text-dim" aria-live="polite">
              <span className="flex gap-1">
                {[0, 1, 2].map((i) => (
                  <span key={i} className="cs-dot size-1.5 rounded-full bg-accent" style={{ animationDelay: `${i * 0.15}s` }} />
                ))}
              </span>
              {agent} is working
            </div>
          )}
        </div>
      </div>

      <div className="shrink-0 px-6 pb-5">
        <div className="mx-auto max-w-3xl">
          {error && (
            <p data-testid="chat-error" className="mb-2 text-[length:calc(12.5px*var(--cs-text,1))] text-danger">
              {error}
            </p>
          )}
          {session.status === "exited" ? (
            <div className="flex items-center justify-between rounded-2xl border border-line bg-canvas px-4 py-3">
              <span className="text-[length:calc(13px*var(--cs-text,1))] text-dim">{agent} stopped in this session.</span>
              <button
                data-testid="chat-restart"
                type="button"
                onClick={() => {
                  setError(null);
                  sessions.restart(session.id).catch((err) => setError(String(err)));
                }}
                className="flex items-center gap-1.5 rounded-lg bg-ink px-3 py-1.5 text-[length:calc(12.5px*var(--cs-text,1))] font-medium text-ink-fg hover:opacity-90"
              >
                <RotateCw size={13} strokeWidth={2} /> Restart
              </button>
            </div>
          ) : (
            <form
              data-testid="chat-form"
              onSubmit={(e) => {
                e.preventDefault();
                void submit();
              }}
              // Narrow (phone): one row, send on the right. Wide: send under the text, with the folder.
              className="flex items-end rounded-2xl border border-line bg-surface shadow-card transition-colors focus-within:border-line-strong md:block"
            >
              <textarea
                ref={inputRef}
                data-testid="chat-input"
                rows={1}
                value={draft}
                onChange={(e) => setDraft(e.target.value)}
                placeholder={
                  session.status === "starting"
                    ? `Starting ${agent}…`
                    : waiting
                      ? "Answer above to continue"
                      : busy
                        ? "Say something new…"
                        : `Ask ${agent}…`
                }
                onKeyDown={(e) => {
                  if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                    e.preventDefault();
                    void submit();
                  }
                }}
                className="block max-h-52 min-w-0 flex-1 resize-none bg-transparent px-4 py-3 text-[length:calc(14px*var(--cs-text,1))] leading-relaxed outline-none [field-sizing:content] placeholder:text-subtle md:min-h-[calc(3lh+1rem)] md:w-full md:pt-3 md:pb-1"
              />
              <div className="flex shrink-0 items-center gap-2 pr-2 pb-2 md:px-3 md:pb-2.5">
                <span className="hidden min-w-0 items-center gap-1.5 truncate text-[length:calc(11.5px*var(--cs-text,1))] text-subtle md:flex">
                  <FolderOpen size={12} strokeWidth={1.8} className="shrink-0" />
                  <span className="truncate font-mono">{prettyPath(session.cwd)}</span>
                </span>
                <span className="ml-auto hidden shrink-0 text-[length:calc(11px*var(--cs-text,1))] whitespace-nowrap text-subtle md:inline">
                  <kbd>⏎</kbd> to send
                </span>
                {busy && draft.trim() === "" ? (
                  <button
                    data-testid="chat-stop"
                    type="button"
                    aria-label="Stop"
                    title={`Stop ${agent}`}
                    onClick={() => void stop()}
                    className="grid size-8 shrink-0 place-items-center rounded-full bg-ink text-ink-fg transition-opacity hover:opacity-90"
                  >
                    <Square size={12} strokeWidth={2.5} className="fill-current" />
                  </button>
                ) : (
                  <button
                    data-testid="chat-send"
                    type="submit"
                    aria-label={busy ? "Stop and send" : "Send"}
                    disabled={!canSend}
                    className="grid size-8 shrink-0 place-items-center rounded-full bg-ink text-ink-fg transition-opacity hover:opacity-90 disabled:opacity-25"
                  >
                    <ArrowUp size={16} strokeWidth={2.2} />
                  </button>
                )}
              </div>
            </form>
          )}
        </div>
      </div>
    </div>
  );
}

/** Switching tabs re-renders the app; a chat redraws only when its own session (or props) changed. */
export const ChatView = memo(ChatViewImpl);
