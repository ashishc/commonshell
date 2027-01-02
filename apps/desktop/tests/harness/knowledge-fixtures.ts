// Test-only data for tests/harness/knowledge.html: the shapes the desktop
// backend returns (`cs_memory::knowledge`, `cs_memory::tokens`, `memory_settings`).

const days = Array.from({ length: 30 }, (_, i) => {
  const d = new Date(Date.UTC(2026, 9, 14 + i));
  const wave = 0.5 + 0.5 * Math.sin(i / 3);
  const requests = Math.round(60 + 140 * wave + (i % 4) * 9);
  const context = Math.round(requests * (900_000 + (i % 5) * 70_000));
  const cache = 96 + (i % 6) * 0.6;
  return {
    day: d.toISOString().slice(0, 10),
    requests,
    subagent_requests: Math.round(requests * 0.08),
    prompts: Math.round(requests / 10),
    per_prompt: Math.round((requests / Math.max(1, requests / 10)) * 10) / 10,
    context,
    cache_read: Math.round(context * cache / 100),
    cache_pct: Math.round(cache * 10) / 10,
    misses: Math.round(requests * 0.02),
    cold_misses: i % 7 === 0 ? 2 : 0,
    idle_misses: i % 3,
    skipped: 2 + (i % 5),
    answered: 2 + (i % 5),
    denied: 0,
    retried: i % 4 === 0 ? 1 : 0,
    summaries: 3 + (i % 3),
    summary_tokens: 4200 * (3 + (i % 3)),
    active_secs: 2400 + (i % 6) * 1100,
    memory_reuses: 12 + (i % 7),
    memory_saved_tokens: (12 + (i % 7)) * 3000,
    side_runs: 6 + (i % 5),
    side_saved_tokens: (6 + (i % 5)) * 2000,
    lookup_saved_tokens: (2 + (i % 5)) * 1500,
    saved_est_tokens: (12 + (i % 7)) * 3000 + (6 + (i % 5)) * 2000 + (2 + (i % 5)) * 1500,
  };
});

const sum = (k: keyof (typeof days)[number]) => days.reduce((a, d) => a + Number(d[k]), 0);
const total = {
  requests: sum("requests"),
  subagent_requests: sum("subagent_requests"),
  prompts: sum("prompts"),
  per_prompt: 10.2,
  context: sum("context"),
  cache_read: sum("cache_read"),
  cache_pct: 98.4,
  misses: sum("misses"),
  cold_misses: sum("cold_misses"),
  idle_misses: sum("idle_misses"),
  skipped: sum("skipped"),
  answered: sum("answered"),
  denied: 0,
  retried: sum("retried"),
  summaries: sum("summaries"),
  summary_tokens: sum("summary_tokens"),
  active_secs: sum("active_secs"),
  memory_reuses: sum("memory_reuses"),
  memory_saved_tokens: sum("memory_saved_tokens"),
  side_runs: sum("side_runs"),
  side_saved_tokens: sum("side_saved_tokens"),
  lookup_saved_tokens: sum("lookup_saved_tokens"),
  saved_est_tokens: sum("saved_est_tokens"),
};

const tabs = [
  { tab: "b9f20511", project: "commonshell", day: days[29].day, ...days[29], requests: 412, per_prompt: 14.9, context: 336_000_000, cache_pct: 98.6, skipped: 4, retried: 1 },
  { tab: "1d00e94c", project: "commonshell", day: days[28].day, ...days[28], requests: 330, per_prompt: 15.1, context: 299_000_000, cache_pct: 97.9, skipped: 2, retried: 0 },
  { tab: "83c292b5", project: "orders-api", day: days[25].day, ...days[25], requests: 254, per_prompt: 15.6, context: 250_000_000, cache_pct: 99.3, skipped: 0, retried: 0 },
  { tab: "12dd06f1", project: "docs", day: days[20].day, ...days[20], requests: 174, per_prompt: 9.1, context: 57_600_000, cache_pct: 98.6, skipped: 1, retried: 0 },
];

const guidance = [
  { text: "Always run the Rust tests with cargo test -p <crate> before reporting done.", confirmed: true, level: 2, uses: 9, created_at: "2026-11-02T10:00:00Z" },
  { text: "Use pnpm instead of npm in this repository.", confirmed: true, level: 2, uses: 4, created_at: "2026-11-05T10:00:00Z" },
  { text: "Never push to main without asking me first.", confirmed: false, level: 1, uses: 1, created_at: "2026-11-11T10:00:00Z" },
];

const procedures = [
  {
    text: "In this project, run `APP_ENV=test make test` (it passed; the settings in front of it are needed).",
    request: "Run the tests and get them passing.",
    failed: "make test",
    error: "error: database connection refused (localhost:5432)",
    steps: ["APP_ENV=test make test"],
    verify: "APP_ENV=test make test",
    project: "orders-api",
    uses: 3,
    level: 2,
    created_at: "2026-11-10T10:00:00Z",
  },
  // Long unbroken worktree commands + multi-line scripts, as agents really run them.
  {
    text: "In this project, run the memory tests with cargo on the PATH.",
    request: "Run the cs-memory tests in the agent worktree and fix what fails.",
    failed: "cd /Users/someone/.commonshell/agents/work/9e88f096e979c6d7ae50d7db/commonshell && cargo test -p cs-memory -p cs-core -p commonshell-desktop --locked",
    error: "zsh:1: command not found: cargo (/Users/someone/.commonshell/agents/work/9e88f096e979c6d7ae50d7db/commonshell/target/debug/build/cs-memory-0f3c9a1e2b4d5c6e/out)",
    steps: [
      'export PATH="$HOME/.cargo/bin:$PATH"\ncd /Users/someone/.commonshell/agents/work/9e88f096e979c6d7ae50d7db/commonshell\ncargo test -p cs-memory -p cs-core -p commonshell-desktop --locked',
    ],
    verify: "CARGO_TARGET_DIR=/Users/someone/code/commonshell/target/shared-between-worktrees-to-save-disk cargo test -p cs-memory --locked",
    project: "commonshell",
    uses: 5,
    level: 2,
    created_at: "2026-12-09T10:00:00Z",
  },
  {
    text: "Use Homebrew llvm clang when building the wasm bundle.",
    request: "Build the phone web app with wasm-pack.",
    failed: "npm run pwa:build",
    error: "error: clang does not support target wasm32-unknown-unknown",
    steps: ['CLANG="/opt/homebrew/opt/llvm/bin/clang" npm run pwa:build'],
    verify: null,
    project: "commonshell",
    uses: 2,
    level: 2,
    created_at: "2026-12-10T10:00:00Z",
  },
  {
    text: "Check PR status from inside the worktree folder.",
    request: "Check whether CI is green on PR #58.",
    failed: "gh pr checks 58",
    error: "no git remotes found",
    steps: ["cd /Users/someone/code/commonshell && gh pr checks 58"],
    verify: null,
    project: "commonshell",
    uses: 1,
    level: 1,
    created_at: "2026-12-11T10:00:00Z",
  },
  {
    text: "Run Playwright/Chrome against loopback only.",
    request: "Verify the site harness locally.",
    failed: "npx vite --port 5173",
    error: "EADDRINUSE: address already in use",
    steps: ["npx vite --port 0 --host 127.0.0.1"],
    verify: null,
    project: "docs",
    uses: 0,
    level: 1,
    created_at: "2026-12-12T10:00:00Z",
  },
  {
    text: "Format SQL migrations before running schema check.",
    request: "Apply database migrations and run schema validation.",
    failed: "make migrate-check",
    error: "migration checksum mismatch",
    steps: ["make migrate-fmt", "make migrate-check"],
    verify: "make migrate-check",
    project: "orders-api",
    uses: 4,
    level: 2,
    created_at: "2026-12-13T10:00:00Z",
  },
];

const corrections = [
  { text: "iroh needs Rust 1.85 (from an old Cargo.toml on crates.io).", signal: "the user said: that's outdated", at: "2026-11-09T12:00:00Z", level: 0, kind: "research" },
];

const knowledge = {
  totals: {
    learnings: 46,
    kinds: { worked: 19, failed: 9, decision: 8, environment: 6, note: 2, procedure: 2 },
    agents: { claude: 44, codex: 2 },
    projects: 4,
    topics: 6,
    team: 3,
    from_team: 2,
    stale: 2,
    duplicates: 4,
  },
  reuse: { learning_uses: 118, learnings_used: 31, research: 14, research_offers: 9, searches_skipped: 3, searched_again: 1 },
  growth: Array.from({ length: 12 }, (_, i) => ({ week: `2026-08-${String(3 + i * 7).padStart(2, "0")}`, added: 2 + (i % 4), total: Math.round(46 * (i + 1) / 12) })),
  since: "2026-08-03T09:00:00Z",
  graph: { nodes: [], edges: [] },
  top: [{ text: "Use pnpm instead of npm in this repository.", kind: "decision", uses: 4 }],
  trust: { learnings: [3, 14, 19, 10], research: [1, 5, 6, 2] },
  grades: { correct: 88, partial: 6, wrong: 3 },
  corrections,
  guidance: { total: 3, confirmed: 2, items: guidance },
  procedures,
  shares_refused: 1,
};

const settings = {
  research_reuse: { value: "auto", values: ["auto", "skip", "offer", "off"], env: "CS_RESEARCH_REUSE", overridden: false },
  summary_model: { value: "haiku", values: ["haiku", "sonnet", "opus"], env: "CS_SUMMARY_MODEL", overridden: false },
};

const team = {
  id: "t1",
  name: "Orders crew",
  role: "admin",
  members: [
    { id: "m1", name: "Sam", role: "admin", this_device: true, joined_at: "2026-11-02T10:00:00Z", last_sync_at: "2026-11-12T20:10:00Z", last_error: null },
    { id: "m2", name: "Asha", role: "member", this_device: false, joined_at: "2026-11-05T09:00:00Z", last_sync_at: "2026-11-12T18:02:00Z", last_error: null },
  ],
  backup: null,
};

const now = Date.now();
const phoneSessions = [
  { id: "s1", title: "Orders API", title_source: "auto", cwd: "/Users/sam/code/orders", mode: "terminal", status: "busy", agent: true, shell: false, engine: null },
  { id: "s2", title: "Docs site", title_source: "auto", cwd: "/Users/sam/code/docs", mode: "terminal", status: "ready", agent: false, shell: false, engine: null },
  { id: "s3", title: "Billing fix", title_source: "auto", cwd: "/Users/sam/code/billing", mode: "terminal", status: "waiting", agent: true, shell: false, engine: null },
];
void now;

const schedules = [
  { id: "x1", prompt: "Run the test suite and fix anything that fails.", cwd: "/Users/me/code/orders", start_at: new Date(Date.now() + 3 * 3600e3).toISOString(), idle_minutes: 15, repeat: "weekdays", time_of_day: "09:00", runs: 0, state: "pending", session_id: null, created_at: new Date().toISOString(), note: null },
  { id: "x2", prompt: "Update the changelog for the release.", cwd: "/Users/me/code/docs", start_at: null, idle_minutes: 30, repeat: "once", time_of_day: null, runs: 1, state: "running", session_id: "s9", created_at: new Date().toISOString(), note: null },
  { id: "x3", prompt: "Triage the open issues.", cwd: "/Users/me/code/app", start_at: null, idle_minutes: 5, repeat: "once", time_of_day: null, runs: 1, state: "done", session_id: "s8", created_at: new Date().toISOString(), note: "Closed after 5 idle minutes" },
  { id: "x4", prompt: "Fix the flaky test.", cwd: "/Users/me/code/gone", start_at: null, idle_minutes: 15, repeat: "once", time_of_day: null, runs: 0, state: "failed", session_id: null, created_at: new Date().toISOString(), note: "/Users/me/code/gone is not a folder on this Mac" },
];

// ?mdtable=1: a reply with a wide, wordy table, as Claude writes comparisons.
const tableChatItems = [
  { kind: "user", text: "find the best analytics alternatives which are free" },
  { kind: "text", text: "**PostHog Cloud's free plan is the best single replacement.**\n\n| Tool | Free plan | Fit for OpenAloud |\n|---|---|---|\n| **PostHog Cloud** | About 1M product events a month, no card | Covers everything: website, custom events, funnels such as landing → download, retention, iOS/Android SDKs and a full API. Heavier, and has cookies unless you turn them off. |\n| **Aptabase** | 20,000 events a month, unlimited apps, no card | Built for desktop and mobile apps, with a Tauri plugin plus Swift and Android SDKs, and no cookies. |\n| **Umami** | Cloud plan: 100,000 events a month, 1 website, 6 months of history | Clean and cookie-free, with custom events and an API. |\n| **Cloudflare Web Analytics** | Free, no limit | Nothing to set up, but page views only. |\n\nFree-plan limits change often." },
];

const longChatItems = [
  { kind: "user", text: "Check https://example.com/orders/2026/11/very/long/path/with-no-spaces/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" },
  { kind: "text", text: "The build failed in `apps/desktop/src/components/SomeVeryLongComponentNameForTesting.tsx`, with `Cannot find module '@tauri-apps/plugin-barcode-scanner/dist/some/deep/path/file.js'`.\n\n| column | value |\n|---|---|\n| a | bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb |" },
  { kind: "notice", text: "Commonshell noticed: /Users/sam/code/some-project/node_modules/.pnpm/very-long-package-name@1.2.3/node_modules/very-long-package-name/dist/index.js" },
  { kind: "done", is_error: false, result: null, input_tokens: 1000, output_tokens: 200, duration_ms: 5000, denied: [] },
];

// Projects (goals and their tasks), kept in memory so the screens can be used.
type FixtureTask = {
  id: string; goal_id: string; parent_id: string | null; title: string; description: string;
  status: "todo" | "in_progress" | "blocked" | "done" | "cancelled"; position: number; estimate_minutes: number | null;
  criteria: { text: string; met: boolean | null }[]; depends_on: string[]; created_at: string; updated_at: string;
  completed_at: string | null; started_at: string | null;
};
type FixtureGoal = {
  id: string; title: string; description: string; status: "open" | "planned" | "done" | "archived";
  repo: string | null; languages: string[]; planned_by: string | null; created_at: string; updated_at: string;
};
const stamp = new Date().toISOString();
const goals: FixtureGoal[] = [
  { id: "g1", title: "Launch the website", description: "commonshell.com live with the download.", status: "planned", repo: null, languages: [], planned_by: null, created_at: stamp, updated_at: stamp },
  { id: "g2", title: "Worktree per session", description: "", status: "open", repo: null, languages: [], planned_by: null, created_at: stamp, updated_at: stamp },
];
const fixtureTask = (id: string, goal: string, title: string, status: FixtureTask["status"], position: number, criteria: string[] = []): FixtureTask => ({
  id, goal_id: goal, parent_id: null, title, description: "", status, position, estimate_minutes: null,
  criteria: criteria.map((text) => ({ text, met: null })), depends_on: [], created_at: stamp, updated_at: stamp,
  completed_at: status === "done" ? stamp : null, started_at: null,
});
const tasks: FixtureTask[] = [
  fixtureTask("t1", "g1", "Add the CNAME records", "done", 0),
  Object.assign(fixtureTask("t2", "g1", "Publish the site", "in_progress", 1, ["commonshell.com loads over HTTPS"]), {
    description: "Local copy in ~/code/commonshell-site is ready (signed-installer steps, new favicon).\nWaiting on: the user saying \"publish\".\nNext: deploy with wrangler pages, then check commonshell.com at desktop and phone width.",
  }),
  fixtureTask("t3", "g1", "Notarize the installer", "blocked", 2),
  fixtureTask("t4", "g1", "Write the Conductor page", "todo", 3),
];
let nextId = 10;
function projectsApi(name: string, a: Record<string, unknown>): unknown {
  switch (name) {
    case "goals":
      // Like the store: done ones only with include_done, archived ones only with include_archived.
      return { goals: goals.filter((g) => (a.include_done || g.status !== "done") && (a.include_archived || g.status !== "archived")).map((goal) => ({ goal, tasks: tasks.filter((t) => t.goal_id === goal.id) })) };
    case "add_goal": {
      const [title, ...rest] = String(a.text).split("\n");
      const goal: FixtureGoal = { id: `g${nextId++}`, title: title.trim(), description: rest.join("\n").trim(), status: "open", repo: null, languages: [], planned_by: null, created_at: stamp, updated_at: stamp };
      goals.unshift(goal);
      return { goal };
    }
    case "add_task": {
      const goal = goals.find((g) => g.id === a.goal_id);
      if (!goal) throw "unknown goal";
      const t = fixtureTask(`t${nextId++}`, goal.id, String(a.title).trim(), "todo", tasks.length, (a.criteria as string[] | undefined) ?? []);
      tasks.push(t);
      goal.status = "planned";
      return { task: t };
    }
    case "set_status": {
      const t = tasks.find((x) => x.id === a.task_id);
      if (!t) throw "unknown task";
      t.status = a.status as FixtureTask["status"];
      return { task: t };
    }
    case "complete_task": {
      const t = tasks.find((x) => x.id === a.task_id);
      if (!t) throw "unknown task";
      t.status = a.result === "pass" ? "done" : "todo";
      return { task: t, goal_closed: false, learned: [] };
    }
    case "update_task": {
      const t = tasks.find((x) => x.id === a.task_id);
      if (!t) throw "unknown task";
      if (typeof a.title === "string") t.title = a.title.trim();
      if (typeof a.context === "string") t.description = a.context.trim();
      t.updated_at = new Date().toISOString();
      return { task: t };
    }
    case "task_history":
      return { attempts: a.task_id === "t2" ? [{ task_id: "t2", outcome: "fail", notes: "DNS not live yet; CNAME pending at the registrar", created_at: stamp }] : [] };
    case "set_goal_status": {
      const goal = goals.find((g) => g.id === a.goal_id);
      if (!goal) throw "unknown goal";
      goal.status = a.status as FixtureGoal["status"];
      return { goal };
    }
    case "plan_goal":
      throw "planning needs Claude, which the harness doesn't have";
    default:
      return undefined;
  }
}

// Closed sessions and what was said in them, for the deep search
// (`history_search` on the Mac searches the real transcripts).
const pastChats = [
  { id: "h1", title: "Login refactor", cwd: "/Users/sam/code/app", engine: null, ago: 86400, said: [
    ["prompt", "Move auth to the new session store"],
    ["reply", "I moved the cookie handling into SessionStore and the Safari test passes now."],
  ] },
  { id: "h2", title: "Checkout flake", cwd: "/Users/sam/code/shop", engine: null, ago: 3 * 86400, said: [
    ["prompt", "The checkout test fails on CI about once a day"],
    ["reply", "The Payment mock times out after 2 s on slow runners; I raised the timeout and made it wait for the iframe."],
  ] },
  { id: "h3", title: "Kiro: docs tidy", cwd: "/Users/sam/code/docs", engine: "kiro", ago: 9 * 86400, said: [
    ["prompt", "Tidy the changelog and link the payment docs"],
    ["reply", "Done: the changelog groups fixes by release now."],
  ] },
];

/** What the harness records of deep searches: each query the Mac was asked. */
const searchCalls: string[] = ((globalThis as unknown as { __historySearchCalls?: string[] }).__historySearchCalls ??= []);

function historySearch(query: string, limit: number) {
  searchCalls.push(query);
  const q = query.trim().toLowerCase();
  const hits = [];
  for (const c of pastChats) {
    const where: [string, string][] = [["title", c.title], ...(c.said as [string, string][])];
    const found = where.find(([, t]) => t.toLowerCase().includes(q));
    if (!q || !found) continue;
    const [source, text] = found;
    const at = text.toLowerCase().indexOf(q);
    hits.push({ id: c.id, title: c.title, cwd: c.cwd, engine: c.engine, last_active: Math.floor(Date.now() / 1000) - c.ago, source, snippet: text, start: at, len: q.length });
    if (hits.length >= limit) break;
  }
  return { hits, scanned: pastChats.length, truncated: false, ms: 3 };
}

export const mocks: Record<string, (payload?: unknown) => unknown> = {
  history: () => ({ entries: [
    { id: "a", title: "Orders API", cwd: "/Users/me/code/orders", preview: "Fix the failing test", open: true, shell: false, status: "busy", last_active: null },
    { id: "b", title: "Docs site", cwd: "/Users/me/code/docs", preview: "Update the changelog", open: true, shell: false, status: "ready", last_active: null },
    { id: "h1", title: "Login refactor", cwd: "/Users/me/code/app", preview: "Move auth to the new session store", open: false, shell: false, status: null, last_active: Date.now() / 1000 - 86400 },
  ] }),
  schedule_settings: () => ({ enabled: true, default_idle_minutes: 15, default_folder: "", max_running: 2, window_from: 9, window_to: 18 }),
  schedule_settings_save: (p: unknown) => (p as { settings: unknown }).settings,
  schedule_list: () => schedules,
  schedule_add: () => schedules[0],
  schedule_cancel: () => schedules[1],
  "plugin:event|listen": () => 0,
  session: (p: unknown) => {
    const name = (p as { name: string }).name;
    if (name === "phone_status") return { paired: true, mac: { id: "m1", name: "Sam's MacBook" }, macs: [{ id: "m1", name: "Sam's MacBook" }], connected: true };
    if (name === "link") return { state: "connected", mac: "Sam's MacBook", error: null };
    if (name === "list") return { sessions: phoneSessions, settings: { theme: new URLSearchParams(location.search).get("theme") ?? "system", mode: "chat", permission_mode: "", model: "", engines: [] } };
    // ?historyDelay=never: the Mac never answers history (the list from last time must show).
    if (name === "history" && new URLSearchParams(location.search).get("historyDelay") === "never") return new Promise(() => {});
    if (name === "history" && new URLSearchParams(location.search).get("show") === "sidebar") return { entries: [
      ...pastChats.map((c) => ({ id: c.id, title: c.title, cwd: c.cwd, open: false, status: null, shell: false, engine: c.engine, preview: c.said[0][1], last_active: Math.floor(Date.now() / 1000) - c.ago })),
    ] };
    // ?show=sessions: one session, open until the test sets window.__closed.
    if (name === "history" && new URLSearchParams(location.search).get("show") === "sessions") {
      const closed = Boolean((window as unknown as { __closed?: boolean }).__closed);
      return { entries: [{ id: "a", title: "Orders API", cwd: "/Users/me/code/orders", preview: "Fix the failing test", open: !closed, shell: false, status: closed ? null : "ready", last_active: null }] };
    }
    if (name === "history") return { entries: [
      ...phoneSessions.map((s, i) => ({ ...s, open: true, preview: "Fix the failing test", updated_at: new Date(Date.now() - i * 3600e3).toISOString(), created_at: new Date(Date.now() - i * 7200e3).toISOString() })),
      { id: "h1", title: "Login refactor", title_source: "auto", cwd: "/Users/sam/code/app", mode: "terminal", status: "stopped", agent: false, shell: false, engine: null, open: false, preview: "Move auth to the new session store", updated_at: new Date(Date.now() - 86400e3).toISOString(), created_at: new Date(Date.now() - 2 * 86400e3).toISOString() },
    ] };
    if (name === "history_search") {
      const args = ((p as { args?: { query?: string; limit?: number } }).args ?? {}) as { query?: string; limit?: number };
      return historySearch(String(args.query ?? ""), Number(args.limit ?? 30));
    }
    if (name === "browse") {
      // A page in the Mac's browser: a plain picture, and a tap lands in a field.
      const action = (p as { args?: { action?: string } }).args?.action;
      // What the phone asked the Mac's browser to do (tap, text, key, go…), for the tests to read.
      const calls = ((window as unknown as { __browse?: unknown[] }).__browse ??= []);
      if (action && action !== "status" && action !== "state") calls.push((p as { args?: unknown }).args);
      const frame =
        "data:image/svg+xml;utf8," +
        encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" width="390" height="700"><rect width="390" height="700" fill="#fff"/><rect x="24" y="200" width="342" height="48" rx="8" fill="none" stroke="#999"/><text x="36" y="230" font-size="16" fill="#666">Email</text></svg>');
      return { open: true, url: "https://example.com/sign-in", title: "Sign in", viewport: [390, 700], frame, editable: action === "tap" && new URLSearchParams(location.search).get("editable") !== "0", tabs: [] };
    }
    if (name === "chat_log") {
      // ?chatlong=1: a transcript with the long, unbroken text real chats have (URLs, paths, tables).
      const q = new URLSearchParams(location.search);
      const items = q.has("mdtable") ? tableChatItems : q.has("chatlong") ? longChatItems : [];
      return { items, total: items.length };
    }
    if (name === "agents") return { agents: [
      { name: "code-reviewer", description: "Reviews diffs for bugs before you commit.", source: "user" },
      { name: "frontend-dev", description: "Builds React screens and checks them in the browser.", source: "user" },
      { name: "qa:tester", description: "Writes and runs end-to-end tests.", source: "qa" },
    ] };
    if (name === "wake_info") return { addrs: [] };
    if (name === "microbrowser_replay") return { events: [] };
    if (name === "test_runs") return { runs: [] };
    // The New menu's other agents (test-only data).
    if (name === "engines") return { engines: [
      { id: "claude", label: "Claude Code", installed: true },
      { id: "kiro", label: "Kiro", installed: true },
      { id: "codex", label: "Codex", installed: false },
    ] };
    return {};
  },
  team: () => ({ collections: [], chunks: 0 }),
  api: (p: unknown) => {
    const name = (p as { name: string }).name;
    if (name === "teams_list") return { id: "device-1", teams: [team] };
    const project = projectsApi(name, (p as { args?: Record<string, unknown> }).args ?? {});
    if (project !== undefined) return project;
    return {};
  },
  knowledge: () => knowledge,
  // The phone loads the graph and node details on demand (crates/cs-memory knowledge::graph_slim, node_detail, search_graph).
  knowledge_graph: (p?: unknown) => {
    const q = (p as { q?: string } | undefined)?.q?.toLowerCase();
    if (q === undefined) return knowledge.graph;
    const matches = knowledge.graph.nodes.filter((n) => JSON.stringify(n).toLowerCase().includes(q)).map((n) => n.id);
    return { matches };
  },
  knowledge_node: (p?: unknown) => knowledge.graph.nodes.find((n) => n.id === (p as { id?: string } | undefined)?.id) ?? null,
  usage: () => ({ total, today: days[29], days, tabs }),
  memory_settings: () => settings,
  memory_set: (p: unknown) => {
    const { name, value } = p as { name: "research_reuse" | "summary_model"; value: string };
    settings[name] = { ...settings[name], value };
    return settings;
  },
};
