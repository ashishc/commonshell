// Test-only data for tests/harness/knowledge.html: the shapes the desktop
// backend returns (`pf_memory::knowledge`, `pf_memory::tokens`, `memory_settings`).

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
    denied: 0,
    retried: i % 4 === 0 ? 1 : 0,
    summaries: 3 + (i % 3),
    summary_tokens: 4200 * (3 + (i % 3)),
    active_secs: 2400 + (i % 6) * 1100,
    saved_est_tokens: (2 + (i % 5)) * 1500,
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
  denied: 0,
  retried: sum("retried"),
  summaries: sum("summaries"),
  summary_tokens: sum("summary_tokens"),
  active_secs: sum("active_secs"),
  saved_est_tokens: sum("saved_est_tokens"),
};

const tabs = [
  { tab: "b9f20511", project: "pathfinder", day: days[29].day, ...days[29], requests: 412, per_prompt: 14.9, context: 336_000_000, cache_pct: 98.6, skipped: 4, retried: 1 },
  { tab: "1d00e94c", project: "pathfinder", day: days[28].day, ...days[28], requests: 330, per_prompt: 15.1, context: 299_000_000, cache_pct: 97.9, skipped: 2, retried: 0 },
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
  research_reuse: { value: "auto", values: ["auto", "skip", "offer", "off"], env: "PF_RESEARCH_REUSE", overridden: false },
  summary_model: { value: "haiku", values: ["haiku", "sonnet", "opus"], env: "PF_SUMMARY_MODEL", overridden: false },
};

const team = {
  id: "t1",
  name: "Orders crew",
  role: "admin",
  members: [
    { id: "m1", name: "Kiyaan", role: "admin", this_device: true, joined_at: "2026-11-02T10:00:00Z", last_sync_at: "2026-11-12T20:10:00Z", last_error: null },
    { id: "m2", name: "Asha", role: "member", this_device: false, joined_at: "2026-11-05T09:00:00Z", last_sync_at: "2026-11-12T18:02:00Z", last_error: null },
  ],
  backup: null,
};

const now = Date.now();
const phoneSessions = [
  { id: "s1", title: "Orders API", title_source: "auto", cwd: "/Users/kiyaan/code/orders", mode: "terminal", status: "busy", agent: true, shell: false, engine: null },
  { id: "s2", title: "Docs site", title_source: "auto", cwd: "/Users/kiyaan/code/docs", mode: "terminal", status: "ready", agent: false, shell: false, engine: null },
  { id: "s3", title: "Billing fix", title_source: "auto", cwd: "/Users/kiyaan/code/billing", mode: "terminal", status: "waiting", agent: true, shell: false, engine: null },
];
void now;

const schedules = [
  { id: "x1", prompt: "Run the test suite and fix anything that fails.", cwd: "/Users/me/code/orders", start_at: new Date(Date.now() + 3 * 3600e3).toISOString(), idle_minutes: 15, repeat: "weekdays", time_of_day: "09:00", runs: 0, state: "pending", session_id: null, created_at: new Date().toISOString(), note: null },
  { id: "x2", prompt: "Update the changelog for the release.", cwd: "/Users/me/code/docs", start_at: null, idle_minutes: 30, repeat: "once", time_of_day: null, runs: 1, state: "running", session_id: "s9", created_at: new Date().toISOString(), note: null },
  { id: "x3", prompt: "Triage the open issues.", cwd: "/Users/me/code/app", start_at: null, idle_minutes: 5, repeat: "once", time_of_day: null, runs: 1, state: "done", session_id: "s8", created_at: new Date().toISOString(), note: "Closed after 5 idle minutes" },
  { id: "x4", prompt: "Fix the flaky test.", cwd: "/Users/me/code/gone", start_at: null, idle_minutes: 15, repeat: "once", time_of_day: null, runs: 0, state: "failed", session_id: null, created_at: new Date().toISOString(), note: "/Users/me/code/gone is not a folder on this Mac" },
];

const longChatItems = [
  { kind: "user", text: "Check https://example.com/orders/2026/11/very/long/path/with-no-spaces/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" },
  { kind: "text", text: "The build failed in `apps/desktop/src/components/SomeVeryLongComponentNameForTesting.tsx`, with `Cannot find module '@tauri-apps/plugin-barcode-scanner/dist/some/deep/path/file.js'`.\n\n| column | value |\n|---|---|\n| a | bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb |" },
  { kind: "notice", text: "Hindwise noticed: /Users/kiyaan/code/some-project/node_modules/.pnpm/very-long-package-name@1.2.3/node_modules/very-long-package-name/dist/index.js" },
  { kind: "done", is_error: false, result: null, input_tokens: 1000, output_tokens: 200, duration_ms: 5000, denied: [] },
];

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
    if (name === "phone_status") return { paired: true, mac: { id: "m1", name: "Kiyaan's MacBook" }, macs: [{ id: "m1", name: "Kiyaan's MacBook" }], connected: true };
    if (name === "link") return { state: "connected", mac: "Kiyaan's MacBook", error: null };
    if (name === "list") return { sessions: phoneSessions, settings: { theme: new URLSearchParams(location.search).get("theme") ?? "system", mode: "chat", permission_mode: "", model: "", engines: [] } };
    if (name === "history") return { entries: [
      ...phoneSessions.map((s, i) => ({ ...s, open: true, preview: "Fix the failing test", updated_at: new Date(Date.now() - i * 3600e3).toISOString(), created_at: new Date(Date.now() - i * 7200e3).toISOString() })),
      { id: "h1", title: "Login refactor", title_source: "auto", cwd: "/Users/kiyaan/code/app", mode: "terminal", status: "stopped", agent: false, shell: false, engine: null, open: false, preview: "Move auth to the new session store", updated_at: new Date(Date.now() - 86400e3).toISOString(), created_at: new Date(Date.now() - 2 * 86400e3).toISOString() },
    ] };
    if (name === "chat_log") {
      // ?chatlong=1: a transcript with the long, unbroken text real chats have (URLs, paths, tables).
      const items = new URLSearchParams(location.search).has("chatlong") ? longChatItems : [];
      return { items, total: items.length };
    }
    if (name === "wake_info") return { addrs: [] };
    if (name === "microbrowser_replay") return { events: [] };
    if (name === "test_runs") return { runs: [] };
    return {};
  },
  team: () => ({ collections: [], chunks: 0 }),
  api: (p: unknown) => {
    const name = (p as { name: string }).name;
    if (name === "teams_list") return { id: "device-1", teams: [team] };
    return {};
  },
  knowledge: () => knowledge,
  usage: () => ({ total, today: days[29], days, tabs }),
  memory_settings: () => settings,
  memory_set: (p: unknown) => {
    const { name, value } = p as { name: "research_reuse" | "summary_model"; value: string };
    settings[name] = { ...settings[name], value };
    return settings;
  },
};
