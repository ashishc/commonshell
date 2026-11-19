// What the agents have learned (pf_memory::knowledge), for Settings → Knowledge.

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

/** One day's, or one tab's, token use (`pf_memory::tokens`). */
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
  /** Seconds the agents were active (see `pf_memory::tokens`). */
  active_secs: number;
  /** Tokens saved: lookups answered from memory plus caches kept warm across a break. */
  saved_est_tokens: number;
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

export async function loadKnowledge(): Promise<Knowledge> {
  const { invoke } = await import("@tauri-apps/api/core");
  const k = await invoke<Knowledge>("knowledge");
  // An app started before these existed sends none of them: show empty, not broken.
  const missing: Pick<Knowledge, "trust" | "grades" | "corrections" | "guidance" | "procedures" | "shares_refused"> = {
    trust: { learnings: [0, 0, 0, 0], research: [0, 0, 0, 0] },
    grades: { correct: 0, partial: 0, wrong: 0 },
    corrections: [],
    guidance: { total: 0, confirmed: 0, items: [] },
    procedures: [],
    shares_refused: 0,
  };
  return { ...missing, ...k };
}

export async function loadUsage(): Promise<Usage> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<Usage>("usage");
}

export async function loadMemorySettings(): Promise<MemorySettings> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<MemorySettings>("memory_settings");
}

export async function saveMemorySetting(name: keyof MemorySettings, value: string): Promise<MemorySettings> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<MemorySettings>("memory_set", { name, value });
}
