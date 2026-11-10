// Agent sessions (desktop only). Mirrors crates/pf-session (serde); keep in sync.
// Commands go through the `session` IPC command; process output arrives as
// `session` events.

export const sessionsAvailable = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export type Mode = "terminal" | "chat";
export type SessionStatus = "stopped" | "starting" | "ready" | "busy" | "waiting" | "exited";
export type TitleSource = "folder" | "prompt" | "generated" | "manual";
export type Decision = "allow" | "allow_session" | "deny";

export interface SessionInfo {
  /** Also the Claude Code session id. */
  id: string;
  title: string;
  title_source: TitleSource;
  cwd: string;
  mode: Mode;
  status: SessionStatus;
  /** A Pathfinder agent session (▶): Claude with learning memory. */
  agent: boolean;
  /** Terminal mode: the menu Claude Code is showing (answer with `sessions.answer`). */
  prompt?: TerminalPrompt;
}

export interface TerminalPrompt {
  question: string;
  detail: string[];
  options: { key: string; label: string }[];
  /** Which option the cursor is on. */
  selected: number;
}

export interface Settings {
  mode: Mode;
  theme: "system" | "light" | "dark";
  default_cwd: string | null;
  claude_path: string | null;
  model: string | null;
  permission_mode: string | null;
  /** Name tabs from what they're about. */
  auto_titles: boolean;
  /** Keep the Mac from sleeping on mains power, so a paired phone can reach it. */
  keep_awake: boolean;
  /** Start Pathfinder in the background at login while a phone is paired. */
  open_at_login: boolean;
}

export type ChatItem =
  | { kind: "user"; text: string }
  | { kind: "text"; text: string }
  | { kind: "tool_use"; id: string; name: string; input: unknown }
  | { kind: "tool_result"; tool_use_id: string; content: string; is_error: boolean }
  | {
      kind: "done";
      is_error: boolean;
      result: string | null;
      input_tokens: number | null;
      output_tokens: number | null;
      duration_ms: number | null;
      denied: string[];
    }
  | { kind: "notice"; text: string }
  | {
      kind: "permission";
      request_id: string;
      tool_use_id: string | null;
      tool_name: string;
      description: string | null;
      input: unknown;
      suggestions: PermissionSuggestion[];
      decision: Decision | null;
    };

/** A rule Claude Code suggests for "allow for this session" (passed back as is). */
export type PermissionSuggestion = {
  type: string;
  mode?: string;
  destination?: string;
  rules?: { toolName?: string; ruleContent?: string }[];
};

export type SessionEvent =
  | { type: "pty"; id: string; offset: number; data: string }
  | { type: "pty_reset"; id: string }
  | { type: "chat"; id: string; seq: number; item: ChatItem }
  | { type: "chat_update"; id: string; seq: number; item: ChatItem }
  | { type: "chat_reset"; id: string }
  | { type: "title"; id: string; title: string; title_source: TitleSource }
  | { type: "sessions_changed" }
  | { type: "status"; id: string; status: SessionStatus; mode: Mode }
  | { type: "prompt"; id: string; prompt: TerminalPrompt | null }
  /** Shown as a system notification by the app (src-tauri/src/notify.rs, phone.rs). */
  | { type: "notify"; id: string; title: string; body: string; reason: "waiting" | "asked"; at_mac: boolean };

async function call<T>(name: string, args: Record<string, unknown> = {}): Promise<T> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>("session", { name, args });
}

type ListResult = { sessions: SessionInfo[]; settings: Settings; active?: string | null };

/** A row in the Sessions list: an open tab or a closed session to reopen. */
export interface HistoryEntry {
  id: string;
  title: string;
  cwd: string;
  open: boolean;
  status: SessionStatus | null;
  /** Unix seconds. */
  last_active: number | null;
  /** The first prompt. */
  preview: string | null;
}

/** A file the session read, edited or wrote (pf_session::files). */
export interface TouchedFile {
  path: string;
  /** Relative to the session folder when inside it, else with `~`. */
  display: string;
  read: boolean;
  edited: boolean;
  /** Written whole: created or replaced. */
  written: boolean;
  exists: boolean;
  /** Git's two-letter status (" M", "A ", "??", …) when it has changes. */
  git: string | null;
}

export type FileContent =
  | { kind: "text" | "markdown"; text: string; truncated: boolean }
  | { kind: "image"; mime: string; data: string }
  | { kind: "binary" | "too_large"; size: number }
  | { kind: "missing" };

export interface FileView {
  path: string;
  display: string;
  /** The extension, for highlighting. */
  language: string | null;
  content: FileContent;
  /** `uncommitted` changes, changes `committed` during the session, or `both`
   * (commits, then an "Uncommitted changes" line and the rest). */
  diff: { source: "uncommitted" | "committed" | "both"; text: string; truncated: boolean } | null;
}

export const sessions = {
  list: () => call<ListResult>("list"),
  /** Opens a tab and starts claude in it. `cwd` defaults to Settings → default folder. */
  create: (cwd?: string) => call<{ session: SessionInfo }>("create", { cwd: cwd ?? null }).then((r) => r.session),
  /** Opens a Pathfinder agent tab: recall at start, write-back at end, team sync. */
  createAgent: (cwd?: string) =>
    call<{ session: SessionInfo }>("create_agent", { cwd: cwd ?? null }).then((r) => r.session),
  /** Remembers the tab in front, so it is in front after a restart. */
  setActive: (id: string) => call<object>("set_active", { id }),
  /** Starts a tab restored from the last run, if it has not started yet. */
  ensure: (id: string) => call<object>("ensure", { id }),
  close: (id: string) => call<object>("close", { id }),
  rename: (id: string, title: string) => call<object>("rename", { id, title }),
  restart: (id: string) => call<object>("restart", { id }),
  write: (id: string, data: string) => call<object>("write", { id, data }),
  resize: (id: string, cols: number, rows: number) => call<object>("resize", { id, cols, rows }),
  /** Terminal scrollback (base64) and the byte offset it ends at. */
  ptySnapshot: (id: string) => call<{ data: string; offset: number }>("pty_snapshot", { id }),
  send: (id: string, text: string) => call<object>("send", { id, text }),
  /** Stop what Claude is doing now. */
  interrupt: (id: string) => call<object>("interrupt", { id }),
  /** Pick an option of a terminal menu ("1", "2", … or "esc"). */
  answer: (id: string, key: string) => call<object>("answer", { id, key }),
  /** On a phone, long logs come trimmed: `trimmed` earlier items were left
   * out and a notice put first, so item i holds event seq i + trimmed - 1. */
  chatLog: (id: string) => call<{ items: ChatItem[]; trimmed?: number }>("chat_log", { id }),
  /** Files the session read, edited or wrote, newest first. */
  files: (id: string) => call<{ files: TouchedFile[] }>("files", { id }).then((r) => r.files),
  /** One of those files: content and git diff (other files are refused). */
  fileView: (id: string, path: string) => call<FileView>("file_view", { id, path }),
  /** Open tabs first, then closed sessions with a conversation, newest first. */
  history: () => call<{ entries: HistoryEntry[] }>("history").then((r) => r.entries),
  /** Brings a closed session back as a tab, resuming its conversation. */
  reopen: (id: string) => call<{ session: SessionInfo }>("reopen", { id }).then((r) => r.session),
  /** Answers a permission request shown in chat mode. */
  respond: (id: string, requestId: string, decision: Decision) =>
    call<object>("respond", { id, request_id: requestId, decision }),
  /** Removes a closed session from the list (Claude Code keeps its transcript). */
  forget: (id: string) => call<object>("forget", { id }),
  /** Changing `mode` restarts every running tab in the new mode. */
  setSettings: (settings: Settings) => call<ListResult>("set_settings", { settings }),
};

type Listener = (e: SessionEvent) => void;
const listeners = new Set<Listener>();
let subscribed: Promise<void> | null = null;

/** Subscribe to session events. One Tauri listener fans out to all callers. */
export function onSessionEvent(fn: Listener): () => void {
  listeners.add(fn);
  if (!subscribed && sessionsAvailable) {
    subscribed = import("@tauri-apps/api/event").then(({ listen }) =>
      listen<SessionEvent>("session", (e) => listeners.forEach((l) => l(e.payload))).then(() => undefined),
    );
  }
  return () => listeners.delete(fn);
}

/** Resolves once the shared listener is attached (so no event is missed after it). */
export function sessionEventsReady(): Promise<void> {
  return subscribed ?? Promise.resolve();
}

export function decodeBase64(data: string): Uint8Array {
  const bin = atob(data);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}
