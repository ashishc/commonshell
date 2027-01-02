// Agent sessions (desktop only). Mirrors crates/cs-session (serde); keep in sync.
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
  /** A Commonshell agent session (▶): Claude with learning memory. */
  agent: boolean;
  /** The coding agent it runs when not Claude Code (antigravity, opencode, kiro, codex, …). */
  engine?: string;
  /** A plain shell tab (the login shell), not Claude. Always a terminal. */
  shell: boolean;
  /** Its own git worktree, when it has one: its own branch and folder. */
  worktree?: { repo: string; path: string; branch: string; base: string };
  /** The menu waiting on an answer (with `sessions.answer`): Claude Code's in terminal mode, or "trust this folder?" before a chat starts. */
  prompt?: TerminalPrompt;
  /** A shell tab where the person started Claude Code, Kiro or Antigravity by hand: a phone shows its conversation as chat. */
  cli_agent?: { engine: "claude" | "kiro" | "antigravity" };
  /** The custom command id this tab runs (`settings.custom_commands`). */
  custom_command?: string;
  /** A custom agent's name and start prompt, when the tab runs one. */
  instructions?: { name: string; prompt: string };
  /** Monotonic per-session revision bumped on status/prompt/title changes. */
  rev?: number;
}

export interface CustomCommand {
  id: string;
  label: string;
  command: string;
  cwd?: string;
}

/** An agent made in the New menu: it runs on `cli` with `prompt` as its instructions. */
export interface CustomAgent {
  id: string;
  name: string;
  cli: "claude" | "kiro";
  prompt: string;
}

/** The CLIs a custom agent can run on. */
export const CUSTOM_AGENT_CLIS: { id: CustomAgent["cli"]; label: string }[] = [
  { id: "claude", label: "Claude Code" },
  { id: "kiro", label: "Kiro" },
];

export type GradingMode = "shadow" | "careful" | "balanced" | "autonomous" | "yolo";

export interface GradeStats {
  answered: number;
  would_save: number;
  false_allows: number;
  auto_allowed: number;
}

export interface TrustRecord {
  approvals: number;
  denials: number;
  last_approved_at: string | null;
  always: boolean;
}

export interface GradeLogEntry {
  at: string;
  session: string;
  project: string;
  tool: string;
  signature: string;
  grade: string;
  reason: string;
  would: "allow" | "ask" | "deny";
  auto: "allow" | "ask" | "deny" | null;
  answer: "allow" | "allow_always" | "deny" | null;
}

export interface PermissionsInfo {
  mode: GradingMode;
  stats: Record<string, GradeStats>;
  projects: Record<string, Record<string, TrustRecord>>;
  recent: GradeLogEntry[];
}

export interface EngineInfo {
  id: string;
  label: string;
  installed: boolean;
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
  /** Start Commonshell in the background at login while a phone is paired. */
  open_at_login: boolean;
  /** How agents' permission requests are graded and answered. */
  permissions: GradingMode;
  /** Where the phone web app is hosted (the pairing QR code links there); null = the default. */
  phone_web_url: string | null;
  /** The Claude Code agent new Claude tabs run (`--agent`); null = Claude Code's default. */
  agent: string | null;
  /** Where the app being built runs, e.g. http://localhost:3000; agents open it in the microbrowser. */
  app_url: string | null;
  /** How to start that app in the session's folder when it isn't up, e.g. npm run dev. */
  app_start: string | null;
  /** Start agents in the home folder itself without asking first. */
  allow_home: boolean;
  /** User-configured shell commands shown in the New ▾ menu. */
  custom_commands: CustomCommand[];
  /** Agents the person made in the New menu: a CLI and the prompt it starts with. Not sent by an older Mac. */
  custom_agents?: CustomAgent[];
  /** Rules for tasks from paired AI agents. Only the Mac can change them. Not sent by an older Mac. */
  agent_tasks: AgentTasks;
}

/** crates/cs-session/src/tasks.rs. These tasks run G0–G3 without asking, ask on G4–G5, and never ask in Yolo. */
export interface AgentTasks {
  /** The person has said they run every agent they pair themselves. Off: no agent can pair or send tasks. */
  own_agents: boolean;
  /** An Anthropic API key, or what the person's own Claude Code is signed in with. */
  billing: "api_key" | "claude_login";
  /** Whether `daily_cap` is enforced. Off by default: no daily cap. */
  daily_cap_on: boolean;
  /** Tasks one agent may start in any 24 hours, while `daily_cap_on`. Kept while off. */
  daily_cap: number;
  /** Tasks of one agent that may be unfinished at once. */
  concurrent: number;
  /** Work-distribution policy between Claude and Antigravity (optional from older Macs). */
  routing?: AgentRouting;
}

export type RoutingStrategy = "fallback_only" | "balanced" | "antigravity_first";

export interface AgentRouting {
  strategy: RoutingStrategy;
  /** Proactive switch threshold for Claude's 5-hour session window (1-100, default 75). */
  claude_session_threshold: number;
  /** Proactive switch threshold for Claude's 7-day weekly window (1-100, default 80). */
  claude_weekly_threshold: number;
  /** Max concurrent active auto tasks on Claude before parallel tasks overflow to Antigravity. */
  max_claude_concurrent: number;
  /** Split parallel auto bursts across Claude and Antigravity. */
  split_parallel: boolean;
  /** Cache TTL (seconds) for `claude -p "/usage"` quota checks. */
  quota_cache_secs: number;
  antigravity_patterns: string[];
  claude_patterns: string[];
}

/** Asked before an agent starts in the home folder (crates/cs-session/src/trust.rs). */
export const HOME_QUESTION = "Start in your home folder?";
/** The home card's "open a project folder" option: handled here, not sent to the agent. */
export const HOME_FOLDER = "folder";
export const HOME_ALWAYS = "always";
/** Ask the app to open a new tab in a folder (`detail` is the folder). */
export const NEW_TAB_EVENT = "cs:new-tab";
/** Settings changed outside the Settings panel (the home card's "Always…"): reload them. */
export const SETTINGS_CHANGED_EVENT = "cs:settings-changed";

/** A Claude Code agent set up on this Mac (~/.claude/agents, or from a plugin). */
export interface AgentInfo {
  name: string;
  description: string;
  /** "user", or the plugin it comes with. */
  source: string;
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

/** A rule Claude Code suggests for "allow for this session" (passed back as is),
 * or one of an ACP agent's answer options (`kind` allow_always, …). */
export type PermissionSuggestion = {
  type?: string;
  kind?: string;
  name?: string;
  optionId?: string;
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
  | { type: "title"; id: string; title: string; title_source: TitleSource; rev?: number }
  | { type: "sessions_changed" }
  | { type: "status"; id: string; status: SessionStatus; mode: Mode; rev?: number }
  | { type: "prompt"; id: string; prompt: TerminalPrompt | null; rev?: number }
  /** Shown as a system notification by the app (src-tauri/src/notify.rs, phone.rs). */
  | { type: "notify"; id: string; title: string; body: string; reason: "waiting" | "asked"; at_mac: boolean }
  /** Someone changed files in the session folder (here or on a phone). */
  | { type: "files"; id: string };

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
  /** An open shell tab. */
  shell: boolean;
  /** The coding agent other than Claude Code that runs it ("kiro"…). */
  engine?: string | null;
}

/** A file the session read, edited or wrote (cs_session::files). */
/** A closed session whose conversation (or title) says what was searched for. */
export interface HistoryHit {
  id: string;
  title: string;
  cwd: string;
  engine: string | null;
  /** Unix seconds. */
  last_active: number | null;
  /** Where it matched: the title, a prompt, or the agent's reply. */
  source: "title" | "prompt" | "reply";
  /** The text around the match, on one line. */
  snippet: string;
  /** The match in `snippet` (UTF-16 units, as JavaScript counts). */
  start: number;
  len: number;
}

export interface HistorySearchResult {
  hits: HistoryHit[];
  scanned: number;
  truncated: boolean;
  ms: number;
}

export interface TouchedFile {
  path: string;
  /** Relative to the session folder when inside it, else with `~`. */
  display: string;
  read: boolean;
  edited: boolean;
  /** Written whole: created or replaced (by the agent, or made or uploaded in Files). */
  written: boolean;
  /** Named in a prompt or a tool call, and a file in the session folder. */
  referred?: boolean;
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
  /** What the file is now; a save based on an older version is refused. */
  version?: string | null;
  /** Why it can't be edited here; null when it can. */
  readonly?: string | null;
}

/** An entry of a folder in the session folder (cs_session::workspace). */
export interface DirEntry {
  name: string;
  path: string;
  dir: boolean;
  link: boolean;
  size: number;
  /** Milliseconds since 1970. */
  modified: number;
  git: string | null;
  /** A folder with changes inside. */
  changed: boolean;
  /** Git ignores it. */
  ignored: boolean;
}

export interface DirListing {
  path: string;
  /** Relative to the session folder; "." for the folder itself. */
  display: string;
  entries: DirEntry[];
  /** Entries left out of a very large folder. */
  more: number;
}

export interface SearchHit {
  path: string;
  display: string;
  /** Contents search: line (from 1), the text around the match and where it is in it. */
  line: number | null;
  text: string | null;
  start: number;
  len: number;
  column: number;
}

export interface SearchResult {
  hits: SearchHit[];
  files: number;
  truncated: boolean;
}

/** A save: done, or why not (the file `changed` or was `deleted` since it was
 * opened, or a new file's name `exists`), with the version on disk. */
export interface SaveResult {
  saved: boolean;
  conflict: "changed" | "deleted" | "exists" | null;
  version: string | null;
}

/** What to do when a name is taken. */
export type OnConflict = "ask" | "replace" | "keep_both";

export interface Uploaded {
  path: string | null;
  conflict: boolean;
}

export const sessions = {
  list: () => call<ListResult>("list"),
  /** Opens a tab and starts claude in it. `cwd` defaults to Settings → default folder. */
  create: (cwd?: string) => call<{ session: SessionInfo }>("create", { cwd: cwd ?? null }).then((r) => r.session),
  /** Opens a Claude tab in its own git worktree of the repo `cwd` is in. */
  createWorktree: (cwd?: string) =>
    call<{ session: SessionInfo }>("create_worktree", { cwd: cwd ?? null }).then((r) => r.session),
  /** Opens a tab running the login shell instead of Claude. */
  createShell: (cwd?: string) =>
    call<{ session: SessionInfo }>("create_shell", { cwd: cwd ?? null }).then((r) => r.session),
  /** Opens a Commonshell agent tab: recall at start, write-back at end, team sync. */
  /** Grading: mode, track record per grade, what was learned, recent decisions. */
  permissions: () => call<PermissionsInfo>("permissions", { cwd: null }),
  revokeTrust: (cwd: string, signature: string) => call<object>("revoke_trust", { cwd, signature }),
  /** The coding agents a tab can run (Claude Code first), and which are installed. */
  engines: () => call<{ engines: EngineInfo[] }>("engines").then((r) => r.engines),
  agents: () => call<{ agents: AgentInfo[] }>("agents").then((r) => r.agents),
  /** A tab running another coding agent, with learning memory (over ACP in chat mode). */
  createEngine: (engine: string, cwd?: string) =>
    call<{ session: SessionInfo }>("create_engine", { engine, cwd: cwd ?? null }).then((r) => r.session),
  /** Opens a tab running a user-configured custom shell command. */
  createCommand: (id: string, cwd?: string) =>
    call<{ session: SessionInfo }>("create_command", { id, cwd: cwd ?? null }).then((r) => r.session),
  /** A Commonshell agent tab; with `agent`, it runs that Claude Code agent instead of the default one. */
  createAgent: (cwd?: string, agent?: string) =>
    call<{ session: SessionInfo }>("create_agent", { cwd: cwd ?? null, agent: agent ?? null }).then((r) => r.session),
  /** A tab running one of the person's custom agents (Settings `custom_agents`, by id). */
  createCustom: (agent: string, cwd?: string) =>
    call<{ session: SessionInfo }>("create_custom", { agent, cwd: cwd ?? null }).then((r) => r.session),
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
  /** What a terminal shows now, as text, and its size (the phone's read-only view). */
  ptyScreen: (id: string) => call<{ text: string; cols: number; rows: number }>("pty_screen", { id }),
  send: (id: string, text: string) => call<object>("send", { id, text }),
  /** Stop what Claude is doing now. */
  interrupt: (id: string) => call<object>("interrupt", { id }),
  /** Pick an option of a terminal menu ("1", "2", … or "esc"). */
  answer: (id: string, key: string) => call<object>("answer", { id, key }),
  /** On a phone, long logs come trimmed: `trimmed` earlier items were left
   * out and a notice put first, so item i holds event seq i + trimmed - 1. */
  /** A long conversation comes from its end (`truncated`: there's more before it) unless `full`. */
  chatLog: (id: string, full = false) =>
    call<{ items: ChatItem[]; trimmed?: number; truncated?: boolean }>("chat_log", { id, ...(full ? { full } : {}) }),
  /** Files the session read, edited, wrote or referred to, and the ones made or uploaded in Files, newest first. */
  files: (id: string) => call<{ files: TouchedFile[] }>("files", { id }).then((r) => r.files),
  /** One of those files: content and git diff (other files are refused). */
  fileView: (id: string, path: string) => call<FileView>("file_view", { id, path }),
  fileVersion: (id: string, path: string) =>
    call<{ version: string | null }>("file_version", { id, path }).then((r) => r.version),
  /** A folder of the session folder (the folder itself when `path` is empty). */
  dirList: (id: string, path = "") => call<DirListing>("dir_list", { id, path }),
  fileSearch: (id: string, query: string, opts: { contents: boolean; case: boolean; regex: boolean }) =>
    call<SearchResult>("file_search", { id, query, ...opts }),
  /** `base`: the version the text was opened at (null for a new file). */
  fileSave: (id: string, path: string, text: string, base: string | null, force = false) =>
    call<SaveResult>("file_save", { id, path, text, base, force }),
  fileCreate: (id: string, path: string, dir: boolean) =>
    call<{ path: string }>("file_create", { id, path, dir }).then((r) => r.path),
  fileRename: (id: string, from: string, to: string) =>
    call<{ path: string }>("file_rename", { id, from, to }).then((r) => r.path),
  /** To the Trash, or for good with `permanent`. */
  fileDelete: (id: string, paths: string[], permanent = false) => call<object>("file_delete", { id, paths, permanent }),
  /** `data`: the file's bytes, base64. */
  fileUpload: (id: string, path: string, data: string, onConflict: OnConflict) =>
    call<Uploaded>("file_upload", { id, path, data, on_conflict: onConflict }),
  /** Mac only: copy files and folders dropped from Finder into `dir`. */
  fileImport: (id: string, dir: string, sources: string[], onConflict: OnConflict) =>
    call<{ done: Uploaded[] }>("file_import", { id, dir, sources, on_conflict: onConflict }).then((r) => r.done),
  /** Open tabs first, then closed sessions with a conversation, newest first. */
  history: () => call<{ entries: HistoryEntry[] }>("history").then((r) => r.entries),
  /** Searches inside closed sessions' conversations (not only titles), newest first. */
  historySearch: (query: string, limit = 30) => call<HistorySearchResult>("history_search", { query, limit }),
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

type SessionPatch = {
  status?: { status: SessionStatus; mode: Mode; rev: number };
  prompt?: { prompt: TerminalPrompt | null; rev: number };
  title?: { title: string; title_source: TitleSource; rev: number };
  snapshotRev?: number;
};

/**
 * Reconciles live session events (`status`, `prompt`, `title`) against RPC
 * snapshots (`list`, `create`, `reopen`) using the backend's monotonic `rev`.
 *
 * Prevents two cross-channel races:
 *  1. An event (e.g. `status: "ready"`) arrives before `create()` resolves and
 *     adds the session to `list`: buffered here and merged as soon as `create()`
 *     returns.
 *  2. An in-flight `sessions.list()` (triggered by `sessions_changed`) resolves
 *     with an older snapshot after a newer live event was already received:
 *     newer per-field events win over older snapshots.
 */
export function createSessionReconciler() {
  const seen = new Map<string, SessionPatch>();
  const slot = (id: string): SessionPatch => {
    let entry = seen.get(id);
    if (!entry) {
      entry = {};
      seen.set(id, entry);
    }
    return entry;
  };

  const applyEvent = (list: SessionInfo[], e: SessionEvent): SessionInfo[] => {
    if (e.type === "status") {
      if (e.rev !== undefined) {
        const entry = slot(e.id);
        const floor = Math.max(entry.status?.rev ?? -1, entry.snapshotRev ?? -1);
        if (e.rev < floor) return list;
        entry.status = { status: e.status, mode: e.mode, rev: e.rev };
      }
      return list.map((s) =>
        s.id === e.id
          ? { ...s, status: e.status, mode: e.mode, ...(e.rev !== undefined ? { rev: Math.max(s.rev ?? 0, e.rev) } : {}) }
          : s,
      );
    }
    if (e.type === "prompt") {
      if (e.rev !== undefined) {
        const entry = slot(e.id);
        const floor = Math.max(entry.prompt?.rev ?? -1, entry.snapshotRev ?? -1);
        if (e.rev < floor) return list;
        entry.prompt = { prompt: e.prompt, rev: e.rev };
      }
      return list.map((s) =>
        s.id === e.id
          ? { ...s, prompt: e.prompt ?? undefined, ...(e.rev !== undefined ? { rev: Math.max(s.rev ?? 0, e.rev) } : {}) }
          : s,
      );
    }
    if (e.type === "title") {
      if (e.rev !== undefined) {
        const entry = slot(e.id);
        const floor = Math.max(entry.title?.rev ?? -1, entry.snapshotRev ?? -1);
        if (e.rev < floor) return list;
        entry.title = { title: e.title, title_source: e.title_source, rev: e.rev };
      }
      return list.map((s) =>
        s.id === e.id
          ? { ...s, title: e.title, title_source: e.title_source, ...(e.rev !== undefined ? { rev: Math.max(s.rev ?? 0, e.rev) } : {}) }
          : s,
      );
    }
    return list;
  };

  const reconcileOne = (s: SessionInfo): SessionInfo => {
    if (s.rev === undefined) return s;
    const entry = slot(s.id);
    if (entry.snapshotRev === undefined || s.rev >= entry.snapshotRev) {
      entry.snapshotRev = s.rev;
    }
    let out = s;
    let rev = s.rev;
    if (entry.status && entry.status.rev > s.rev) {
      out = { ...out, status: entry.status.status, mode: entry.status.mode };
      rev = Math.max(rev, entry.status.rev);
    }
    if (entry.prompt && entry.prompt.rev > s.rev) {
      out = { ...out, prompt: entry.prompt.prompt ?? undefined };
      rev = Math.max(rev, entry.prompt.rev);
    }
    if (entry.title && entry.title.rev > s.rev) {
      out = { ...out, title: entry.title.title, title_source: entry.title.title_source };
      rev = Math.max(rev, entry.title.rev);
    }
    return rev === out.rev ? out : { ...out, rev };
  };

  const reconcileList = (prev: SessionInfo[], next: SessionInfo[]): SessionInfo[] => {
    const byId = new Map(prev.map((s) => [s.id, s]));
    return next.map((s) => {
      const merged = reconcileOne(s);
      const existing = byId.get(s.id);
      if (existing && existing.rev !== undefined && merged.rev !== undefined && existing.rev > merged.rev) {
        return existing;
      }
      return merged;
    });
  };

  const upsert = (prev: SessionInfo[], s: SessionInfo): SessionInfo[] => {
    const merged = reconcileOne(s);
    const existing = prev.find((p) => p.id === s.id);
    if (!existing) return [...prev, merged];
    if (existing.rev !== undefined && merged.rev !== undefined && existing.rev > merged.rev) {
      return prev;
    }
    return prev.map((p) => (p.id === s.id ? merged : p));
  };

  const forget = (id: string): void => {
    seen.delete(id);
  };

  const reset = (): void => {
    seen.clear();
  };

  return { applyEvent, reconcileOne, reconcileList, upsert, forget, reset };
}

export function decodeBase64(data: string): Uint8Array {
  const bin = atob(data);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}
