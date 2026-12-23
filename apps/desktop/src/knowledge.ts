// What the agents have learned (cs_memory::knowledge), for Settings → Knowledge.

import { diag, sizeOf, timed } from "./diag";

export type Kind = "worked" | "failed" | "decision" | "environment" | "note";

export interface KnowledgeNode {
  id: string;
  type: "project" | "topic" | "learning" | "research";
  label: string;
  text?: string;
  why?: string | null;
  instead?: string | null;
  kind?: Kind;
  project?: string;
  agent?: string;
  author?: string;
  team?: boolean;
  from_team?: boolean;
  created_at?: string;
  uses?: number;
  stale?: string | null;
  topic?: string | null;
  sources?: string[];
}

export interface Knowledge {
  totals: {
    learnings: number;
    kinds: Partial<Record<Kind, number>>;
    agents: Record<string, number>;
    projects: number;
    topics: number;
    team: number;
    from_team: number;
    stale: number;
    duplicates: number;
  };
  reuse: {
    learning_uses: number;
    learnings_used: number;
    research: number;
    research_offers: number;
    searches_skipped: number;
    searched_again: number;
  };
  growth: { week: string; added: number; total: number }[];
  since: string | null;
  graph: { nodes: KnowledgeNode[]; edges: { source: string; target: string }[] };
  top: { text: string; kind: Kind; uses: number }[];
  /** Learnings and research by trust level: index 0 = wrong before, 1 = unproven, 2 = proven, 3 = proven well. */
  trust: { learnings: number[]; research: number[] };
  grades: { correct: number; partial: number; wrong: number };
  corrections: Correction[];
  guidance: { total: number; confirmed: number; items: Guidance[] };
  procedures: Procedure[];
  shares_refused: number;
  /** True when the Mac returned a slim summary without graph nodes/edges (mobile). */
  graph_deferred?: boolean;
  graph_counts?: { nodes: number; edges: number };
}

export interface Correction {
  text: string;
  signal: string;
  at: string;
  level: number;
  kind: string;
}

export interface Guidance {
  text: string;
  confirmed: boolean;
  level: number;
  uses: number;
  created_at: string;
}

export interface Procedure {
  text: string;
  request: string;
  failed: string;
  error: string;
  steps: string[];
  verify: string | null;
  project: string | null;
  uses: number;
  level: number;
  created_at: string;
}

/** One day's, or one tab's, token use (`cs_memory::tokens`). */
export interface Tally {
  requests: number;
  subagent_requests: number;
  prompts: number;
  per_prompt: number;
  context: number;
  cache_read: number;
  cache_pct: number;
  misses: number;
  cold_misses: number;
  idle_misses: number;
  skipped: number;
  /** Lookups answered from research without a search (learning log). */
  answered: number;
  denied: number;
  retried: number;
  summaries: number;
  summary_tokens: number;
  /** Seconds the agents were active (see `cs_memory::tokens`). */
  active_secs: number;
  /** Estimated tokens saved: memory reuses, .side test runs, answered lookups, plus warm caches. */
  saved_est_tokens: number;
  /** Distinct memory-reuse events (recall digests, memory_search calls, failure hints). */
  memory_reuses?: number;
  /** Estimated tokens saved by memory-reuse events. */
  memory_saved_tokens?: number;
  /** Recorded `.side` test runs executed. */
  side_runs?: number;
  /** Estimated tokens saved by `.side` test runs. */
  side_saved_tokens?: number;
  /** Lookups answered from memory, times the average search result (an estimate). */
  lookup_saved_tokens?: number;
  /** Input tokens' worth saved by keeping caches warm across breaks (measured). */
  cache_saved_tokens?: number;
  /** Requests that read their cache after a 5–60 minute break instead of rebuilding it. */
  warm_hits?: number;
  /** Whether Claude Code caches for only 5 minutes here by default (else nothing is counted). */
  short_cache_default?: boolean;
}

export interface Usage {
  total: Tally;
  today: Tally;
  days: (Tally & { day: string })[];
  tabs: (Tally & { tab: string; project: string; day: string })[];
  /** True when only `total` and `today` were fetched (dashboard strip / chip). */
  summary_only?: boolean;
}

export interface MemorySetting {
  value: string;
  values: string[];
  env: string;
  overridden: boolean;
}

export interface MemorySettings {
  research_reuse: MemorySetting;
  summary_model: MemorySetting;
}

const MISSING_KNOWLEDGE: Pick<Knowledge, "trust" | "grades" | "corrections" | "guidance" | "procedures" | "shares_refused"> = {
  trust: { learnings: [0, 0, 0, 0], research: [0, 0, 0, 0] },
  grades: { correct: 0, partial: 0, wrong: 0 },
  corrections: [],
  guidance: { total: 0, confirmed: 0, items: [] },
  procedures: [],
  shares_refused: 0,
};

const KNOWLEDGE_TTL_MS = 30_000;
const GRAPH_TTL_MS = 60_000;
const USAGE_TTL_MS = 55_000;
const SETTINGS_TTL_MS = 30_000;
/** Persisted mobile SWR cache lives across reloads/app switches, revalidating in background. */
const PERSIST_MAX_AGE_MS = 24 * 60 * 60 * 1000;
/** Cap per persisted entry so large payloads never bloat localStorage. */
const PERSIST_MAX_BYTES = 64 * 1024;

type CacheEntry<T> = { data: T; at: number };

let knowledgeCache: CacheEntry<Knowledge> | null = null;
let knowledgeInFlight: Promise<Knowledge> | null = null;

let knowledgeSummaryCache: CacheEntry<Knowledge> | null = null;
let knowledgeSummaryInFlight: Promise<Knowledge> | null = null;

let graphCache: CacheEntry<Knowledge["graph"]> | null = null;
let graphInFlight: Promise<Knowledge["graph"]> | null = null;
const nodeDetailCache = new Map<string, KnowledgeNode>();
const nodeDetailInFlight = new Map<string, Promise<KnowledgeNode>>();
let supportsGraphRpc: boolean | null = null;

let usageCache: CacheEntry<Usage> | null = null;
let usageInFlight: Promise<Usage> | null = null;
let usageSummaryCache: CacheEntry<Usage> | null = null;
let usageSummaryInFlight: Promise<Usage> | null = null;
const usageListeners = new Set<(u: Usage) => void>();

let settingsCache: CacheEntry<MemorySettings> | null = null;
let settingsInFlight: Promise<MemorySettings> | null = null;

function storageScope(): string {
  try {
    const raw = localStorage.getItem("cs.pwa.mac");
    if (raw) {
      try {
        const parsed = JSON.parse(raw);
        if (typeof parsed === "string" && parsed.trim()) return parsed;
      } catch {
        if (raw.trim()) return raw;
      }
    }
    const macsRaw = localStorage.getItem("cs.pwa.macs");
    if (macsRaw) {
      const macs = JSON.parse(macsRaw) as { id?: string; added?: number }[];
      if (Array.isArray(macs) && macs.length > 0) {
        const latest = [...macs].sort((a, b) => (b.added ?? 0) - (a.added ?? 0))[0];
        if (typeof latest?.id === "string" && latest.id.trim()) return latest.id;
      }
    }
    return "local";
  } catch {
    return "local";
  }
}

function isObject(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

function isValidKnowledge(v: unknown): v is Knowledge {
  if (!isObject(v)) return false;
  const totals = v.totals;
  const reuse = v.reuse;
  if (!isObject(totals) || typeof totals.learnings !== "number" || !isObject(totals.kinds) || !isObject(totals.agents)) {
    return false;
  }
  if (!isObject(reuse) || typeof reuse.learning_uses !== "number" || typeof reuse.research !== "number") {
    return false;
  }
  if (!Array.isArray(v.growth) || !Array.isArray(v.top)) return false;
  return true;
}

function isValidTally(v: unknown): v is Tally {
  return (
    isObject(v) &&
    typeof v.requests === "number" &&
    typeof v.active_secs === "number" &&
    typeof v.saved_est_tokens === "number" &&
    typeof v.cache_pct === "number"
  );
}

function isValidUsage(v: unknown): v is Usage {
  return (
    isObject(v) &&
    isValidTally(v.total) &&
    isValidTally(v.today) &&
    Array.isArray(v.days) &&
    Array.isArray(v.tabs)
  );
}

function isValidMemorySetting(v: unknown): boolean {
  return isObject(v) && typeof v.value === "string" && Array.isArray(v.values);
}

function isValidMemorySettings(v: unknown): v is MemorySettings {
  return isObject(v) && isValidMemorySetting(v.research_reuse) && isValidMemorySetting(v.summary_model);
}

function readPersisted<T>(slot: string, validate: (v: unknown) => v is T): CacheEntry<T> | null {
  try {
    const scope = storageScope();
    const key = `cs.cache.${slot}.${scope}`;
    // Also check legacy quoted key written before storageScope() unwrapped JSON quotes.
    const legacyKey = `cs.cache.${slot}.${JSON.stringify(scope)}`;
    const activeKey = localStorage.getItem(key) !== null ? key : legacyKey !== key && localStorage.getItem(legacyKey) !== null ? legacyKey : key;
    const raw = localStorage.getItem(activeKey);
    if (!raw) {
      diag(`cache ${slot}`, { hit: false, why: "empty", scope });
      return null;
    }
    const parsed = JSON.parse(raw) as CacheEntry<unknown>;
    if (!parsed || typeof parsed.at !== "number" || Date.now() - parsed.at > PERSIST_MAX_AGE_MS || !validate(parsed.data)) {
      diag(`cache ${slot}`, { hit: false, why: !parsed || typeof parsed.at !== "number" ? "corrupt" : Date.now() - parsed.at > PERSIST_MAX_AGE_MS ? "expired" : "invalid shape", ageMs: typeof parsed?.at === "number" ? Date.now() - parsed.at : undefined, bytes: raw.length, scope });
      try {
        localStorage.removeItem(activeKey);
      } catch {
        /* ignore */
      }
      return null;
    }
    diag(`cache ${slot}`, { hit: true, ageMs: Date.now() - parsed.at, bytes: raw.length, scope });
    return { data: parsed.data, at: parsed.at };
  } catch (e) {
    diag(`cache ${slot}`, { hit: false, why: "read failed", err: String(e) });
    try {
      const scope = storageScope();
      localStorage.removeItem(`cs.cache.${slot}.${scope}`);
      localStorage.removeItem(`cs.cache.${slot}.${JSON.stringify(scope)}`);
    } catch {
      /* ignore */
    }
    return null;
  }
}

function writePersisted<T>(slot: string, data: T): void {
  try {
    const raw = JSON.stringify({ data, at: Date.now() });
    if (raw.length > PERSIST_MAX_BYTES) return;
    localStorage.setItem(`cs.cache.${slot}.${storageScope()}`, raw);
  } catch {
    /* storage unavailable or quota exceeded */
  }
}

function normalizeKnowledge(k: Knowledge): Knowledge {
  const merged = { ...MISSING_KNOWLEDGE, ...k };
  if (!merged.graph || !Array.isArray(merged.graph.nodes) || !Array.isArray(merged.graph.edges)) {
    merged.graph = { nodes: [], edges: [] };
  }
  return merged;
}

function notifyUsage(u: Usage): void {
  for (const fn of usageListeners) fn(u);
}

export function subscribeUsage(fn: (u: Usage) => void): () => void {
  usageListeners.add(fn);
  return () => {
    usageListeners.delete(fn);
  };
}

export function peekKnowledge(): Knowledge | null {
  return knowledgeCache?.data ?? null;
}

export function peekKnowledgeSummary(): Knowledge | null {
  if (knowledgeSummaryCache) return knowledgeSummaryCache.data;
  if (knowledgeCache) return knowledgeCache.data;
  const persisted = readPersisted<Knowledge>("knowledge.summary", isValidKnowledge);
  if (persisted) {
    knowledgeSummaryCache = { data: normalizeKnowledge(persisted.data), at: 0 };
    return knowledgeSummaryCache.data;
  }
  return null;
}

/** True while a cold (uncached) knowledge summary RPC is in flight. */
export function isColdKnowledgeLoading(): boolean {
  return knowledgeSummaryInFlight !== null && knowledgeSummaryCache === null;
}

/** Wait for an in-flight cold knowledge load to settle so secondary RPCs don't head-of-line block it on older serial Macs. */
export async function awaitColdKnowledge(): Promise<void> {
  if (!isColdKnowledgeLoading() || !knowledgeSummaryInFlight) return;
  try {
    await knowledgeSummaryInFlight;
  } catch {
    /* caller proceeds regardless */
  }
}

export function peekKnowledgeGraph(): Knowledge["graph"] | null {
  if (graphCache) return graphCache.data;
  if (knowledgeCache && !knowledgeCache.data.graph_deferred && knowledgeCache.data.graph.nodes.length > 0) {
    return knowledgeCache.data.graph;
  }
  return null;
}

export function peekUsage(): Usage | null {
  if (usageCache) return usageCache.data;
  const persisted = readPersisted<Usage>("usage.full", isValidUsage);
  if (persisted && !persisted.data.summary_only) {
    usageCache = { data: persisted.data, at: 0 };
    return usageCache.data;
  }
  return null;
}

export function peekUsageSummary(): Usage | null {
  if (usageCache) return usageCache.data;
  if (usageSummaryCache) return usageSummaryCache.data;
  const full = peekUsage();
  if (full) return full;
  const persisted = readPersisted<Usage>("usage.summary", isValidUsage);
  if (persisted) {
    usageSummaryCache = { data: persisted.data, at: 0 };
    return usageSummaryCache.data;
  }
  return null;
}

export function peekMemorySettings(): MemorySettings | null {
  if (settingsCache) return settingsCache.data;
  const persisted = readPersisted<MemorySettings>("memory.settings", isValidMemorySettings);
  if (persisted) {
    settingsCache = { data: persisted.data, at: 0 };
    return settingsCache.data;
  }
  return null;
}

export function clearKnowledgeCaches(): void {
  diag("caches cleared (Mac switched)");
  knowledgeCache = null;
  knowledgeInFlight = null;
  knowledgeSummaryCache = null;
  knowledgeSummaryInFlight = null;
  graphCache = null;
  graphInFlight = null;
  nodeDetailCache.clear();
  nodeDetailInFlight.clear();
  supportsGraphRpc = null;
  usageCache = null;
  usageInFlight = null;
  usageSummaryCache = null;
  usageSummaryInFlight = null;
  settingsCache = null;
  settingsInFlight = null;
}

/** Delete a learning (its UUID). Returns what happened, in a sentence. */
export async function deleteLearning(id: string): Promise<string> {
  const { invoke } = await import("@tauri-apps/api/core");
  const r = await invoke<{ result: string }>("memory_delete", { id });
  // The deleted learning must not come back from a cached summary or graph.
  knowledgeCache = null;
  knowledgeSummaryCache = null;
  graphCache = null;
  nodeDetailCache.clear();
  return r.result;
}

export async function loadKnowledge(opts?: { force?: boolean }): Promise<Knowledge> {
  const force = opts?.force ?? false;
  if (!force && knowledgeCache && Date.now() - knowledgeCache.at < KNOWLEDGE_TTL_MS) {
    return knowledgeCache.data;
  }
  if (!force && knowledgeInFlight) return knowledgeInFlight;
  const run = (async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const merged = normalizeKnowledge(await timed("load knowledge (full)", () => invoke<Knowledge>("knowledge"), { force }, (v) => ({ bytes: sizeOf(v), nodes: v?.graph?.nodes?.length })));
    const now = Date.now();
    knowledgeCache = { data: merged, at: now };
    knowledgeSummaryCache = { data: merged, at: now };
    if (!merged.graph_deferred && merged.graph.nodes.length > 0) {
      graphCache = { data: merged.graph, at: now };
      for (const n of merged.graph.nodes) {
        if (n.text !== undefined) nodeDetailCache.set(n.id, n);
      }
    }
    const { graph: _g, ...summaryWithoutGraph } = merged;
    writePersisted("knowledge.summary", {
      ...summaryWithoutGraph,
      graph: { nodes: [], edges: [] },
      graph_deferred: true,
      graph_counts: merged.graph_counts ?? { nodes: merged.graph.nodes.length, edges: merged.graph.edges.length },
    });
    return merged;
  })();
  knowledgeInFlight = run;
  try {
    return await run;
  } finally {
    if (knowledgeInFlight === run) knowledgeInFlight = null;
  }
}

/** Mobile-first summary: requests `view: "summary"` (~9 KB instead of ~500 KB) and gracefully handles older Macs that return the full payload. */
export async function loadKnowledgeSummary(opts?: { force?: boolean }): Promise<Knowledge> {
  const force = opts?.force ?? false;
  if (!force && knowledgeSummaryCache && knowledgeSummaryCache.at > 0 && Date.now() - knowledgeSummaryCache.at < KNOWLEDGE_TTL_MS) {
    diag("load knowledge (summary) from memory", { ageMs: Date.now() - knowledgeSummaryCache.at });
    return knowledgeSummaryCache.data;
  }
  if (!force && knowledgeSummaryInFlight) {
    diag("load knowledge (summary) joins call in flight");
    return knowledgeSummaryInFlight;
  }
  const run = (async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const merged = normalizeKnowledge(
      await timed("load knowledge (summary)", () => invoke<Knowledge>("knowledge", { view: "summary" }), { force, cached: knowledgeSummaryCache !== null }, (v) => ({ bytes: sizeOf(v), graphDeferred: v?.graph_deferred === true, nodes: v?.graph?.nodes?.length })),
    );
    const now = Date.now();
    knowledgeSummaryCache = { data: merged, at: now };
    if (!merged.graph_deferred && merged.graph.nodes.length > 0) {
      // Older Mac ignored `view: "summary"` and returned the full graph: keep it so we never re-fetch!
      knowledgeCache = { data: merged, at: now };
      graphCache = { data: merged.graph, at: now };
      for (const n of merged.graph.nodes) {
        if (n.text !== undefined) nodeDetailCache.set(n.id, n);
      }
    } else if (force) {
      graphCache = null;
      nodeDetailCache.clear();
    }
    const { graph: _g, ...summaryWithoutGraph } = merged;
    writePersisted("knowledge.summary", {
      ...summaryWithoutGraph,
      graph: { nodes: [], edges: [] },
      graph_deferred: true,
      graph_counts: merged.graph_counts ?? { nodes: merged.graph.nodes.length, edges: merged.graph.edges.length },
    });
    return merged;
  })();
  knowledgeSummaryInFlight = run;
  try {
    return await run;
  } finally {
    if (knowledgeSummaryInFlight === run) knowledgeSummaryInFlight = null;
  }
}

/** Loads the slim knowledge graph on demand (mobile), falling back to full `knowledge` on older Macs. */
export async function loadKnowledgeGraph(opts?: { force?: boolean }): Promise<Knowledge["graph"]> {
  const force = opts?.force ?? false;
  if (!force && graphCache && Date.now() - graphCache.at < GRAPH_TTL_MS) {
    return graphCache.data;
  }
  if (!force && graphInFlight) return graphInFlight;
  const run = (async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    if (supportsGraphRpc !== false) {
      try {
        const g = await timed("load knowledge_graph (slim)", () => invoke<Knowledge["graph"]>("knowledge_graph", { slim: true }), {}, (v) => ({ bytes: sizeOf(v), nodes: v?.nodes?.length }));
        supportsGraphRpc = true;
        graphCache = { data: g, at: Date.now() };
        return g;
      } catch (e) {
        const msg = String(e);
        if (/not available|not found|unknown command|is not a learning-memory call/i.test(msg)) {
          supportsGraphRpc = false;
          diag("fallback knowledge_graph -> knowledge (Mac has no knowledge_graph)", { err: msg });
        } else {
          throw e;
        }
      }
    }
    // If a summary fetch is already in flight (e.g., on an older Mac that returns
    // the full graph inside `knowledge`), await it first instead of firing a second RPC.
    if (!force && knowledgeSummaryInFlight) {
      try {
        diag("fallback graph waits for summary in flight");
        const res = await knowledgeSummaryInFlight;
        if (!res.graph_deferred && res.graph.nodes.length > 0) {
          graphCache = { data: res.graph, at: Date.now() };
          return res.graph;
        }
      } catch {
        /* fall through to loadKnowledge */
      }
    }
    if (!force) {
      const ready = peekKnowledgeGraph();
      if (ready && ready.nodes.length > 0) return ready;
    }
    diag("fallback graph from full knowledge", { force });
    const full = await loadKnowledge({ force });
    graphCache = { data: full.graph, at: Date.now() };
    return full.graph;
  })();
  graphInFlight = run;
  try {
    return await run;
  } finally {
    if (graphInFlight === run) graphInFlight = null;
  }
}

/** Fetches full details (`text`, `why`, `instead`, `sources`) for one tapped graph node (~0.8 KB). */
export async function loadKnowledgeNode(node: KnowledgeNode): Promise<KnowledgeNode> {
  if (node.type === "project" || node.type === "topic") return node;
  if (node.text !== undefined) return node;
  const cached = nodeDetailCache.get(node.id);
  if (cached) return cached;
  const inflight = nodeDetailInFlight.get(node.id);
  if (inflight) return inflight;
  const run = (async () => {
    try {
      const { invoke } = await import("@tauri-apps/api/core");
      const full = await invoke<KnowledgeNode>("knowledge_node", { id: node.id });
      const merged = { ...node, ...full };
      nodeDetailCache.set(node.id, merged);
      return merged;
    } catch {
      return node;
    }
  })();
  nodeDetailInFlight.set(node.id, run);
  try {
    return await run;
  } finally {
    if (nodeDetailInFlight.get(node.id) === run) nodeDetailInFlight.delete(node.id);
  }
}

/** Matches a query against full learning text/why/instead on the Mac (< 1 KB), or null if unsupported. */
export async function searchKnowledgeGraph(q: string): Promise<Set<string> | null> {
  const trimmed = q.trim();
  if (!trimmed || supportsGraphRpc === false) return null;
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    const res = await invoke<{ matches?: string[] }>("knowledge_graph", { q: trimmed });
    if (Array.isArray(res?.matches)) return new Set(res.matches);
    return null;
  } catch {
    return null;
  }
}

export async function loadUsage(opts?: { force?: boolean }): Promise<Usage> {
  const force = opts?.force ?? false;
  if (!force && usageCache && usageCache.at > 0 && Date.now() - usageCache.at < USAGE_TTL_MS) {
    return usageCache.data;
  }
  if (!force && usageInFlight) return usageInFlight;
  const run = (async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const u = await timed("load usage (full)", () => invoke<Usage>("usage", force ? { force: true } : undefined), { force }, (v) => ({ bytes: sizeOf(v), days: v?.days?.length }));
    const now = Date.now();
    usageCache = { data: u, at: now };
    usageSummaryCache = { data: u, at: now };
    writePersisted("usage.full", u);
    writePersisted("usage.summary", { total: u.total, today: u.today, days: [], tabs: [], summary_only: true });
    notifyUsage(u);
    return u;
  })();
  usageInFlight = run;
  try {
    return await run;
  } finally {
    if (usageInFlight === run) usageInFlight = null;
  }
}

/** Lightweight `today` + `total` usage for DashboardStrip and SavingsChip (~0.8 KB instead of ~30 KB). */
export async function loadUsageSummary(opts?: { force?: boolean }): Promise<Usage> {
  const force = opts?.force ?? false;
  const now = Date.now();
  if (!force && usageCache && usageCache.at > 0 && now - usageCache.at < USAGE_TTL_MS) {
    return usageCache.data;
  }
  if (!force && usageSummaryCache && usageSummaryCache.at > 0 && now - usageSummaryCache.at < USAGE_TTL_MS) {
    return usageSummaryCache.data;
  }
  if (!force && usageInFlight) {
    diag("load usage (summary) joins full usage in flight");
    return usageInFlight;
  }
  if (!force && usageSummaryInFlight) return usageSummaryInFlight;
  const run = (async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const u = await timed("load usage (summary)", () => invoke<Usage>("usage", { view: "summary" }), { force }, (v) => ({ bytes: sizeOf(v), summaryOnly: v?.summary_only === true }));
    const ts = Date.now();
    usageSummaryCache = { data: u, at: ts };
    if (!u.summary_only && Array.isArray(u.days) && u.days.length > 0) {
      usageCache = { data: u, at: ts };
      writePersisted("usage.full", u);
    }
    writePersisted("usage.summary", { total: u.total, today: u.today, days: [], tabs: [], summary_only: true });
    notifyUsage(u);
    return u;
  })();
  usageSummaryInFlight = run;
  try {
    return await run;
  } finally {
    if (usageSummaryInFlight === run) usageSummaryInFlight = null;
  }
}

export async function loadMemorySettings(opts?: { force?: boolean }): Promise<MemorySettings> {
  const force = opts?.force ?? false;
  if (!force && settingsCache && settingsCache.at > 0 && Date.now() - settingsCache.at < SETTINGS_TTL_MS) {
    return settingsCache.data;
  }
  if (!force && settingsInFlight) return settingsInFlight;
  const run = (async () => {
    const { invoke } = await import("@tauri-apps/api/core");
    const s = await timed("load memory_settings", () => invoke<MemorySettings>("memory_settings"), { force });
    settingsCache = { data: s, at: Date.now() };
    writePersisted("memory.settings", s);
    return s;
  })();
  settingsInFlight = run;
  try {
    return await run;
  } finally {
    if (settingsInFlight === run) settingsInFlight = null;
  }
}

export async function saveMemorySetting(name: keyof MemorySettings, value: string): Promise<MemorySettings> {
  const { invoke } = await import("@tauri-apps/api/core");
  const s = await invoke<MemorySettings>("memory_set", { name, value });
  settingsCache = { data: s, at: Date.now() };
  writePersisted("memory.settings", s);
  return s;
}
