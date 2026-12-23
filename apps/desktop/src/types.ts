// Mirrors the JSON produced by cs-core (serde). Keep in sync with crates/cs-core.

export type TaskStatus = "todo" | "in_progress" | "blocked" | "done" | "cancelled";

export interface Criterion {
  text: string;
  met: boolean | null;
}

export interface Task {
  id: string;
  goal_id: string;
  parent_id: string | null;
  title: string;
  description: string;
  status: TaskStatus;
  position: number;
  estimate_minutes: number | null;
  criteria: Criterion[];
  depends_on: string[];
  created_at: string;
  updated_at: string;
  completed_at: string | null;
  started_at: string | null;
}

/** A task as returned by `today`, with the titles shown next to it. */
export interface TodayTask extends Task {
  goal_title: string;
  parent_title: string | null;
}

export interface Goal {
  id: string;
  title: string;
  description: string;
  status: "open" | "planned" | "done" | "archived";
  repo: string | null;
  languages: string[];
  planned_by: string | null;
  created_at: string;
  updated_at: string;
}

export type PatternScope = "global" | "repo" | "language" | "site";
export type PatternStatus = "pending" | "approved" | "rejected";

export interface Pattern {
  id: string;
  trigger: string;
  guidance: string;
  scope: PatternScope;
  scope_value: string;
  confidence: number;
  status: PatternStatus;
  origin: "learned" | "user";
  source_episode_ids: number[];
  uses: number;
  last_used_at: string | null;
  created_at: string;
  updated_at: string;
}

export interface StepResult {
  index: number;
  command: string;
  target: string;
  value: string;
  ok: boolean;
  error: string | null;
  ms: number;
  /** Ran only to reach the selected steps (`cs test --steps` on a fresh browser). */
  setup?: boolean;
}

export interface TestRun {
  id: string;
  url: string;
  verify: string;
  name: string;
  status: "pass" | "fail";
  side_path: string | null;
  task_id: string | null;
  outcome: {
    steps: StepResult[];
    passed: boolean;
    console_errors: string[];
    network_failures: string[];
    /** Absolute paths; load them with api.screenshot(path). */
    screenshots: string[];
    final_url: string;
    title: string;
    log: string[];
  };
  visual: { verdict: "pass" | "fail" | "unsure"; issues: string[] } | null;
  episode_id: number;
  created_at: string;
}

export interface Device {
  /** iroh endpoint id (64 hex chars). */
  id: string;
  name: string;
  this_device: boolean;
  added_at: string;
  revoked_at: string | null;
  last_sync_at: string | null;
  last_error: string | null;
}

export interface SyncResult {
  peer: string;
  ok: boolean;
  error?: string;
}

/** One recorded try at a task: pass (it closed) or fail (it stays open), with notes. */
export interface TaskAttempt {
  task_id: string;
  outcome: "pass" | "fail";
  notes: string;
  created_at: string;
}
