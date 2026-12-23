// Backend calls. Inside the desktop app this goes through Tauri IPC; in a
// browser (`cs serve`) it posts to /api/<name> with the page's token.
import type { Device, Goal, Pattern, PatternScope, Task, TaskAttempt, TaskStatus, TestRun, TodayTask, SyncResult } from "./types";

const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export async function call<T>(name: string, args: Record<string, unknown> = {}): Promise<T> {
  if (inTauri) {
    const { invoke } = await import("@tauri-apps/api/core");
    return invoke<T>("api", { name, args });
  }
  const token = document.querySelector<HTMLMetaElement>('meta[name="cs-token"]')?.content ?? "";
  const res = await fetch(`/api/${name}`, {
    method: "POST",
    headers: { "content-type": "application/json", "x-cs-token": token },
    body: JSON.stringify(args),
  });
  const body = (await res.json()) as { ok: boolean; value?: T; error?: string };
  if (!body.ok) throw new Error(body.error ?? `request failed (${res.status})`);
  return body.value as T;
}

export const api = {
  status: () => call<{ claude: boolean; pending_patterns: number }>("status"),
  today: (count = 20) => call<{ tasks: TodayTask[] }>("today", { count }).then((r) => r.tasks),
  /** Projects with their tasks; `includeFinished` adds done and archived ones. */
  goals: (includeFinished = false) =>
    call<{ goals: { goal: Goal; tasks: Task[] }[] }>("goals", { include_done: includeFinished, include_archived: includeFinished }).then(
      (r) => r.goals,
    ),
  /** First line is the title, the rest the description. Does not plan. */
  addGoal: (text: string) => call<{ goal: Goal }>("add_goal", { text }).then((r) => r.goal),
  /** One task added by hand to a project, at the end of its list. */
  addTask: (goalId: string, title: string, criteria: string[] = []) =>
    call<{ task: Task }>("add_task", { goal_id: goalId, title, criteria }).then((r) => r.task),
  /** Finish, archive or reopen a project. */
  setProjectStatus: (goalId: string, status: Goal["status"]) =>
    call<{ goal: Goal }>("set_goal_status", { goal_id: goalId, status }).then((r) => r.goal),
  /** Slow (an LLM call). Rejects with an Error if no model is available. */
  planGoal: (goalId: string) =>
    call<{ backend: "local" | "claude"; model: string; tasks: Task[]; patterns_used: string[] }>("plan_goal", {
      goal_id: goalId,
    }),
  completeTask: (taskId: string, result: "pass" | "fail", notes = "") =>
    call<{ task: Task; goal_closed: boolean; learned: Pattern[] }>("complete_task", { task_id: taskId, result, notes }),
  /** Rename a task or replace its context (what's needed to continue it). */
  updateTask: (taskId: string, change: { title?: string; context?: string }) =>
    call<{ task: Task }>("update_task", { task_id: taskId, ...change }).then((r) => r.task),
  /** A task's recorded tries, oldest first. */
  taskHistory: (taskId: string) => call<{ attempts: TaskAttempt[] }>("task_history", { task_id: taskId }).then((r) => r.attempts),
  setStatus: (taskId: string, status: Exclude<TaskStatus, "done">) =>
    call<{ task: Task }>("set_status", { task_id: taskId, status }).then((r) => r.task),
  patterns: (statuses: Pattern["status"][] = ["pending", "approved"]) =>
    call<{ patterns: Pattern[] }>("patterns", { statuses }).then((r) => r.patterns),
  patternAction: (id: string, action: "approve" | "reject" | "delete") => call<unknown>("pattern_action", { id, action }),
  editPattern: (id: string, edit: { trigger?: string; guidance?: string; scope?: PatternScope; scope_value?: string }) =>
    call<{ pattern: Pattern }>("edit_pattern", { id, ...edit }).then((r) => r.pattern),
  testRuns: (count = 20) => call<{ runs: TestRun[] }>("test_runs", { count }).then((r) => r.runs),
  /** Returns a data: URL for an <img src>. */
  screenshot: (path: string) => call<{ data_url: string }>("screenshot", { path }).then((r) => r.data_url),

  // Sync. These reject with "sync is not running" if the device's sync endpoint is off.
  syncStatus: () => call<{ id: string; name: string; devices: Device[] }>("sync_status"),
  /** A one-time pairing code (valid 10 minutes) and its QR code as an SVG document string. */
  /** A one-time pairing code; with `web`, its QR code is a link to the phone web app there. */
  syncInvite: (web?: string) => call<{ code: string; svg: string; link?: string }>("sync_invite", { web: web ?? null }),
  /** Pair with the device showing `code`, then sync with it. Can take up to 30 s. */
  syncJoin: (code: string) => call<unknown>("sync_join", { code }),
  syncNow: () => call<{ results: SyncResult[] }>("sync_now").then((r) => r.results),
  syncRevoke: (id: string) => call<unknown>("sync_revoke", { id }),
};
