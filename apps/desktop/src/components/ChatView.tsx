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
  ListTodo,
  RotateCw,
  Search,
  Square,
  SquareTerminal,
  Wrench,
  X,
} from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { compactNumber, displayPath, prettyPath } from "../format";
import { onSessionEvent, sessions, type ChatItem, type SessionInfo } from "../sessions";
import { Markdown } from "./Markdown";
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

function clip(text: string, max = 6000): string {
  return text.length > max ? `${text.slice(0, max)}\n…` : text;
}

/** A tool call and (once it arrives) its result, as one collapsible row. */
function ToolRow(props: { use: ToolUse; result?: ToolResult; running: boolean; cwd: string }): React.JSX.Element {
  const { use, result, running } = props;
  const Icon = toolIcon(use.name);
  const preview = toolPreview(use.input, props.cwd);
  const detail = inputDetail(use.name, use.input);
  return (
    <details data-testid="tool-row" className="group rounded-lg border border-line bg-surface text-[12.5px] open:bg-canvas/40">
      <summary className="flex cursor-default list-none items-center gap-2 px-2.5 py-1.5 select-none [&::-webkit-details-marker]:hidden">
        <ChevronRight size={13} strokeWidth={2} className="shrink-0 text-subtle transition-transform group-open:rotate-90" />
        <Icon size={14} strokeWidth={1.8} className="shrink-0 text-dim" />
        <span className="shrink-0 font-medium text-fg">{use.name}</span>
        <span className="min-w-0 flex-1 truncate font-mono text-[11.5px] text-subtle">{preview}</span>
        {result ? (
          result.is_error ? (
            <span className="flex shrink-0 items-center gap-1 text-danger">
              <X size={13} strokeWidth={2.2} /> Failed
            </span>
          ) : (
            <Check size={14} strokeWidth={2.2} className="shrink-0 text-ok" aria-label="Done" />
          )
        ) : running ? (
          <span className="size-1.5 shrink-0 rounded-full bg-accent pf-pulse" aria-label="Running" />
        ) : null}
      </summary>
      <div className="space-y-2 border-t border-line px-3 py-2.5">
        {detail && (
          <pre className="max-h-48 overflow-auto rounded-md bg-raised px-2.5 py-2 font-mono text-[11.5px] leading-relaxed whitespace-pre-wrap text-dim">
            {detail}
          </pre>
        )}
        {result && (
          <pre
            className={`max-h-80 overflow-auto rounded-md px-2.5 py-2 font-mono text-[11.5px] leading-relaxed whitespace-pre-wrap ${
              result.is_error ? "bg-danger-soft text-danger" : "bg-raised text-fg"
            }`}
          >
            {clip(result.content) || "(no output)"}
          </pre>
        )}
      </div>
    </details>
  );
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
        className={`flex items-center gap-2 text-[11.5px] tabular-nums ${item.is_error ? "text-danger" : "text-subtle"}`}
      >
        <span className="h-px flex-1 bg-line" />
        <span>{item.is_error ? "Turn failed" : parts.join(" · ")}</span>
        <span className="h-px flex-1 bg-line" />
      </div>

    </div>
  );
}

export function ChatView({ session }: { session: SessionInfo }): React.JSX.Element {
  const [items, setItems] = useState<ChatItem[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [draft, setDraft] = useState("");
  const listRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLTextAreaElement>(null);

  useEffect(() => {
    let alive = true;
    const load = async () => {
      try {
        const log = await sessions.chatLog(session.id);
        if (alive) setItems(log);
      } catch (err) {
        if (alive) setError(String(err));
      }
    };
    const off = onSessionEvent((e) => {
      if (!("id" in e) || e.id !== session.id || !alive) return;
      if (e.type === "chat_reset") void load();
      else if (e.type === "chat_update") {
        setItems((prev) => (e.seq < prev.length ? prev.map((it, i) => (i === e.seq ? e.item : it)) : prev));
      }
      else if (e.type === "chat") {
        setItems((prev) => {
          if (e.seq === prev.length) return [...prev, e.item];
          if (e.seq < prev.length) return prev; // already have it
          queueMicrotask(() => void load()); // a gap; reload outside the updater
          return prev;
        });
      }
    });
    void load();
    return () => {
      alive = false;
      off();
    };
  }, [session.id]);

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
    el.style.height = `${Math.min(el.scrollHeight, 220)}px`;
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
    } catch (err) {
      setDraft(text);
      setError(String(err));
    }
  };

  return (
    <div className="flex h-full min-h-0 flex-col bg-surface">
      <div
        ref={listRef}
        data-testid="chat-list"
        onScroll={(e) => {
          const el = e.currentTarget;
          pinned.current = el.scrollHeight - el.scrollTop - el.clientHeight < 80;
        }}
        className="min-h-0 flex-1 overflow-y-auto"
      >
        <div className="mx-auto flex max-w-3xl flex-col gap-4 px-6 pt-6 pb-8">
          {items.length === 0 && (
            <div className="flex flex-col items-center gap-2 pt-[12vh] text-center">
              <p className="text-[15px] font-medium text-fg">What should Claude work on?</p>
              <p className="flex items-center gap-1.5 text-[12.5px] text-subtle">
                <FolderOpen size={13} strokeWidth={1.8} /> {prettyPath(session.cwd)}
              </p>
            </div>
          )}
          {items.map((item, index) => {
            switch (item.kind) {
              case "user":
                return (
                  <div
                    key={index}
                    className="max-w-[80%] self-end rounded-2xl rounded-br-md bg-raised px-4 py-2.5 text-[14px] leading-relaxed whitespace-pre-wrap text-fg"
                  >
                    {item.text}
                  </div>
                );
              case "text":
                return (
                  <div key={index} data-testid="chat-reply" className="min-w-0 text-[14px] text-fg">
                    <Markdown text={item.text} />
                  </div>
                );
              case "tool_use":
                return <ToolRow key={index} use={item} result={results.get(item.id)} running={busy} cwd={session.cwd} />;
              case "tool_result":
                return null; // shown inside its tool row
              case "done":
                return <TurnFooter key={index} item={item} />;
              case "permission":
                return <PermissionCard key={index} sessionId={session.id} cwd={session.cwd} item={item} />;
              case "notice":
                return (
                  <div
                    key={index}
                    className="flex gap-2.5 rounded-lg border border-line bg-canvas px-3 py-2.5 text-[12.5px] text-dim"
                  >
                    <CircleAlert size={15} strokeWidth={1.8} className="mt-0.5 shrink-0" />
                    <pre className="min-w-0 font-mono text-[11.5px] whitespace-pre-wrap">{item.text}</pre>
                  </div>
                );
            }
          })}
          {session.prompt && <TerminalPromptCard key={session.prompt.question} sessionId={session.id} prompt={session.prompt} />}
          {busy && !waiting && (
            <div className="flex items-center gap-2 text-[12.5px] text-dim" aria-live="polite">
              <span className="flex gap-1">
                {[0, 1, 2].map((i) => (
                  <span key={i} className="pf-dot size-1.5 rounded-full bg-accent" style={{ animationDelay: `${i * 0.15}s` }} />
                ))}
              </span>
              Claude is working
            </div>
          )}
        </div>
      </div>

      <div className="shrink-0 px-6 pb-5">
        <div className="mx-auto max-w-3xl">
          {error && (
            <p data-testid="chat-error" className="mb-2 text-[12.5px] text-danger">
              {error}
            </p>
          )}
          {session.status === "exited" ? (
            <div className="flex items-center justify-between rounded-2xl border border-line bg-canvas px-4 py-3">
              <span className="text-[13px] text-dim">Claude stopped in this session.</span>
              <button
                data-testid="chat-restart"
                type="button"
                onClick={() => {
                  setError(null);
                  sessions.restart(session.id).catch((err) => setError(String(err)));
                }}
                className="flex items-center gap-1.5 rounded-lg bg-ink px-3 py-1.5 text-[12.5px] font-medium text-ink-fg hover:opacity-90"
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
              className="rounded-2xl border border-line bg-surface shadow-card transition-colors focus-within:border-line-strong"
            >
              <textarea
                ref={inputRef}
                data-testid="chat-input"
                rows={1}
                value={draft}
                onChange={(e) => setDraft(e.target.value)}
                placeholder={
                  session.status === "starting"
                    ? "Starting Claude…"
                    : waiting
                      ? "Claude is waiting for your answer above"
                      : busy
                        ? "Send to stop Claude and say something new"
                        : "Ask Claude to do something"
                }
                onKeyDown={(e) => {
                  if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                    e.preventDefault();
                    void submit();
                  }
                }}
                className="block w-full resize-none bg-transparent px-4 pt-3 pb-1 text-[14px] leading-relaxed outline-none placeholder:text-subtle"
              />
              <div className="flex items-center gap-2 px-3 pb-2.5">
                <span className="flex min-w-0 items-center gap-1.5 truncate text-[11.5px] text-subtle">
                  <FolderOpen size={12} strokeWidth={1.8} className="shrink-0" />
                  <span className="truncate font-mono">{prettyPath(session.cwd)}</span>
                </span>
                <span className="ml-auto hidden shrink-0 text-[11px] whitespace-nowrap text-subtle md:inline">
                  <kbd>⏎</kbd> to send
                </span>
                {busy && draft.trim() === "" ? (
                  <button
                    data-testid="chat-stop"
                    type="button"
                    aria-label="Stop"
                    title="Stop Claude"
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
