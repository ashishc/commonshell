import { Check, ShieldAlert, X } from "lucide-react";
import { useState } from "react";
import { displayPath } from "../format";
import { HOME_ALWAYS, HOME_FOLDER, HOME_QUESTION, NEW_TAB_EVENT, SETTINGS_CHANGED_EVENT, sessions, type ChatItem, type Decision, type PermissionSuggestion, type TerminalPrompt } from "../sessions";

type Permission = Extract<ChatItem, { kind: "permission" }>;

function field(input: unknown, key: string): string | null {
  if (typeof input !== "object" || input === null) return null;
  const v = (input as Record<string, unknown>)[key];
  return typeof v === "string" ? v : null;
}

/** The first location an ACP agent gave with the call. */
function location(input: unknown): string | null {
  const locs = typeof input === "object" && input !== null ? (input as Record<string, unknown>)._locations : null;
  if (!Array.isArray(locs) || locs.length === 0) return null;
  return field(locs[0], "path");
}

/** "Claude wants to …" in words a person recognises. */
function action(p: Permission, cwd: string): string {
  const path = field(p.input, "file_path") ?? field(p.input, "notebook_path") ?? field(p.input, "path") ?? location(p.input);
  const where = path ? displayPath(path, cwd) : (p.description ?? "a file");
  // ACP agents (Kiro, Codex, …) say what kind of tool it is.
  switch (field(p.input, "_kind")) {
    case "edit":
      return `edit ${where}`;
    case "delete":
      return `delete ${where}`;
    case "move":
      return `move ${where}`;
    case "read":
      return `read ${where}`;
    case "search":
      return "search the project";
    case "execute":
      return "run a command";
    case "fetch":
      return `fetch ${field(p.input, "url") ?? "a web page"}`;
  }
  switch (p.tool_name) {
    case "Write":
      return `write ${where}`;
    case "Edit":
    case "MultiEdit":
    case "NotebookEdit":
      return `edit ${where}`;
    case "Bash":
      return "run a command";
    case "WebFetch":
      return `fetch ${field(p.input, "url") ?? "a web page"}`;
    case "WebSearch":
      return "search the web";
    default:
      return `use ${p.tool_name}`;
  }
}

/** What is about to happen: the command, the new file, or the edit. */
function Detail({ p }: { p: Permission }): React.JSX.Element | null {
  const command = field(p.input, "command");
  if (command) return <Code>{`$ ${command}`}</Code>;
  const content = field(p.input, "content") ?? field(p.input, "text");
  if (content !== null) return <Code>{clipLines(content, 14)}</Code>;
  const oldText = field(p.input, "old_string");
  const newText = field(p.input, "new_string");
  if (oldText !== null && newText !== null) {
    return (
      <pre className="max-h-64 overflow-auto rounded-lg border border-line bg-surface font-mono text-[length:calc(11.5px*var(--cs-text,1))] leading-relaxed">
        {clipLines(oldText, 8)
          .split("\n")
          .map((l, i) => (
            <div key={`o${i}`} className="bg-danger-soft px-3 text-danger">
              − {l}
            </div>
          ))}
        {clipLines(newText, 8)
          .split("\n")
          .map((l, i) => (
            <div key={`n${i}`} className="bg-[color-mix(in_srgb,var(--ok)_12%,transparent)] px-3 text-ok">
              + {l}
            </div>
          ))}
      </pre>
    );
  }
  const url = field(p.input, "url") ?? field(p.input, "query");
  if (url) return <Code>{url}</Code>;
  if (field(p.input, "file_path") ?? field(p.input, "path") ?? location(p.input)) return null;
  // What is left to show, without Commonshell's own `_kind`/`_locations`.
  const rest = Object.fromEntries(
    Object.entries(typeof p.input === "object" && p.input !== null ? p.input : {}).filter(([k]) => !k.startsWith("_")),
  );
  if (Object.keys(rest).length === 0) return null;
  return <Code>{JSON.stringify(rest, null, 2)}</Code>;
}

function Code({ children }: { children: string }): React.JSX.Element {
  return (
    <pre className="max-h-64 overflow-auto rounded-lg border border-line bg-surface px-3 py-2 font-mono text-[length:calc(11.5px*var(--cs-text,1))] leading-relaxed whitespace-pre-wrap text-fg">
      {children}
    </pre>
  );
}

function clipLines(text: string, max: number): string {
  const lines = text.split("\n");
  return lines.length > max ? [...lines.slice(0, max), `… ${lines.length - max} more lines`].join("\n") : text;
}

/** Label for "allow for this session", from Claude Code's suggestion, or
 * an ACP agent's own "always allow" option. */
function sessionLabel(suggestions: PermissionSuggestion[]): string | null {
  if (suggestions.some((s) => s.kind)) {
    const always = suggestions.find((s) => s.kind === "allow_always");
    return always ? (always.name ?? "Always allow") : null;
  }
  const s = suggestions[0];
  if (!s) return null;
  const scope = s.destination === "session" || !s.destination ? "this session" : "this project";
  if (s.type === "setMode" && s.mode === "acceptEdits") return `Allow all edits in ${scope}`;
  const rule = s.rules?.[0];
  if (rule?.ruleContent) return `Always allow “${rule.ruleContent}” in ${scope}`;
  if (rule?.toolName) return `Always allow ${rule.toolName} in ${scope}`;
  return `Allow for ${scope}`;
}

const DONE: Record<Decision, { text: string; ok: boolean }> = {
  allow: { text: "Allowed", ok: true },
  allow_session: { text: "Allowed for the rest of the session", ok: true },
  deny: { text: "Denied", ok: false },
};

/** The agent asks to use a tool that needs approval (chat mode). */
export function PermissionCard({
  sessionId,
  cwd,
  item,
  agent = "Claude",
}: {
  sessionId: string;
  cwd: string;
  item: Permission;
  agent?: string;
}): React.JSX.Element {
  const [sending, setSending] = useState<Decision | null>(null);
  const [error, setError] = useState<string | null>(null);

  if (item.decision) {
    const d = DONE[item.decision];
    return (
      <div data-testid="permission-answered" className="flex items-center gap-2 px-1 text-[length:calc(12px*var(--cs-text,1))] text-subtle">
        {d.ok ? <Check size={13} strokeWidth={2.2} className="text-ok" /> : <X size={13} strokeWidth={2.2} className="text-danger" />}
        <span>
          {d.text}: {action(item, cwd)}
        </span>
      </div>
    );
  }

  const answer = async (decision: Decision) => {
    setSending(decision);
    setError(null);
    try {
      await sessions.respond(sessionId, item.request_id, decision);
    } catch (e) {
      setError(String(e));
      setSending(null);
    }
  };
  const always = sessionLabel(item.suggestions);

  return (
    <div
      data-testid="permission"
      role="alertdialog"
      aria-label={`${agent} wants to ${action(item, cwd)}`}
      className="flex flex-col gap-3 rounded-xl border border-accent/45 bg-accent-soft p-3.5"
    >
      <div className="flex items-center gap-2 text-[length:calc(13px*var(--cs-text,1))] font-medium text-fg">
        <ShieldAlert size={16} strokeWidth={1.8} className="shrink-0 text-accent-ink" />
        <span className="min-w-0">
          {agent} wants to {action(item, cwd)}
        </span>
      </div>
      <Detail p={item} />
      <div className="flex flex-wrap items-center gap-2">
        <button
          type="button"
          autoFocus
          data-testid="permission-allow"
          disabled={sending !== null}
          onClick={() => void answer("allow")}
          className="rounded-lg bg-ink px-3.5 py-1.5 text-[length:calc(12.5px*var(--cs-text,1))] font-medium text-ink-fg hover:opacity-90 disabled:opacity-50"
        >
          Allow
        </button>
        {always && (
          <button
            type="button"
            data-testid="permission-allow-session"
            disabled={sending !== null}
            onClick={() => void answer("allow_session")}
            className="rounded-lg border border-line-strong bg-surface px-3.5 py-1.5 text-[length:calc(12.5px*var(--cs-text,1))] font-medium text-fg hover:bg-raised disabled:opacity-50"
          >
            {always}
          </button>
        )}
        <button
          type="button"
          data-testid="permission-deny"
          disabled={sending !== null}
          onClick={() => void answer("deny")}
          className="rounded-lg px-3.5 py-1.5 text-[length:calc(12.5px*var(--cs-text,1))] font-medium text-dim hover:bg-danger-soft hover:text-danger disabled:opacity-50"
        >
          Deny
        </button>
        {error && <span className="text-[length:calc(12px*var(--cs-text,1))] text-danger">{error}</span>}
      </div>
    </div>
  );
}

/** A menu waiting on an answer: one Claude Code shows in a terminal tab (a
 * permission prompt, trusting a folder, …), or Commonshell's "trust this
 * folder?" before a chat-mode agent starts, or "start in your home folder?"
 * before any agent starts there. Answered by picking an option. */
export function TerminalPromptCard({ sessionId, prompt }: { sessionId: string; prompt: TerminalPrompt }): React.JSX.Element {
  const [sending, setSending] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [folder, setFolder] = useState<string | null>(null);
  const pick = async (key: string) => {
    if (prompt.question === HOME_QUESTION && key === HOME_FOLDER) {
      setFolder("");
      return;
    }
    setSending(key);
    setError(null);
    try {
      await sessions.answer(sessionId, key);
      if (prompt.question === HOME_QUESTION && key === HOME_ALWAYS) window.dispatchEvent(new Event(SETTINGS_CHANGED_EVENT));
    } catch (e) {
      setError(String(e));
      setSending(null);
    }
  };
  return (
    <div data-testid="terminal-prompt" role="alertdialog" aria-label={prompt.question} className="flex flex-col gap-3 rounded-xl border border-accent/45 bg-accent-soft p-3.5">
      <div className="flex items-start gap-2 text-[length:calc(13px*var(--cs-text,1))] font-medium text-fg">
        <ShieldAlert size={16} strokeWidth={1.8} className="mt-px shrink-0 text-accent-ink" />
        <span className="min-w-0">{prompt.question}</span>
      </div>
      {prompt.detail.length > 0 && <Code>{prompt.detail.join("\n")}</Code>}
      <div className="flex flex-col gap-1.5">
        {prompt.options.map((o, i) => (
          <button
            key={o.key}
            type="button"
            data-testid="terminal-prompt-option"
            disabled={sending !== null}
            onClick={() => void pick(o.key)}
            className={`rounded-lg px-3.5 py-2 text-left text-[length:calc(12.5px*var(--cs-text,1))] font-medium disabled:opacity-50 ${
              i === 0 ? "bg-ink text-ink-fg hover:opacity-90" : "border border-line-strong bg-surface text-fg hover:bg-raised"
            }`}
          >
            {o.label}
          </button>
        ))}
      </div>
      {folder !== null && (
        <form
          data-testid="home-folder-form"
          onSubmit={(e) => {
            e.preventDefault();
            if (folder.trim()) window.dispatchEvent(new CustomEvent(NEW_TAB_EVENT, { detail: folder.trim() }));
          }}
          className="flex items-center gap-1.5"
        >
          <input
            autoFocus
            aria-label="Project folder"
            data-testid="home-folder-input"
            value={folder}
            onChange={(e) => setFolder(e.target.value)}
            placeholder="~/code/app"
            className="min-w-0 flex-1 rounded-lg border border-line bg-canvas px-2.5 py-1.5 font-mono text-[length:calc(12px*var(--cs-text,1))] outline-none focus:border-accent"
          />
          <button type="submit" data-testid="home-folder-open" className="rounded-lg bg-ink px-3 py-1.5 text-[length:calc(12.5px*var(--cs-text,1))] font-medium text-ink-fg hover:opacity-90">
            Open in a new tab
          </button>
        </form>
      )}
      {error && <p className="text-[length:calc(12px*var(--cs-text,1))] text-danger">{error}</p>}
    </div>
  );
}
