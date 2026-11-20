import { ArrowLeft, Check, ChevronRight, Copy, ListChecks, Plus, Sparkles } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { api } from "../api";
import type { Goal, Task, TaskAttempt, TaskStatus } from "../types";

// Projects: each project (a goal) with its tasks, on the desktop and the phone.
// Agents work from the same tasks (create_goal, get_next_task, complete_task), so
// what they finish shows up here too; the list is re-read every 15 seconds.

type Project = { goal: Goal; tasks: Task[] };

const STATUS_LABEL: Record<TaskStatus, string> = {
  todo: "To do",
  in_progress: "In progress",
  blocked: "Blocked",
  done: "Done",
  cancelled: "Cancelled",
};

/** The order tasks are grouped in; cancelled ones are left out of the view. */
const GROUPS: TaskStatus[] = ["in_progress", "todo", "blocked", "done"];

const PROJECT_LABEL: Record<Goal["status"], string> = { open: "Open", planned: "In progress", done: "Done", archived: "Archived" };

/** Done tasks out of all tasks that still count (cancelled ones don't). */
function progress(tasks: Task[]): { done: number; total: number; blocked: number } {
  const live = tasks.filter((t) => t.status !== "cancelled");
  return {
    done: live.filter((t) => t.status === "done").length,
    total: live.length,
    blocked: live.filter((t) => t.status === "blocked").length,
  };
}

// The last list read, kept so the screen opens with it at once while a fresh one
// is fetched (on the phone that's a round trip to the Mac). Keyed by the phone's
// picked Mac, so another Mac's projects never show.
const CACHE = "cs.projects.last";

function cacheKey(): string {
  try {
    return `${CACHE}:${localStorage.getItem("cs.pwa.mac") ?? "local"}`;
  } catch {
    return CACHE;
  }
}

function cached(): Project[] | null {
  try {
    const raw = localStorage.getItem(cacheKey());
    return raw ? (JSON.parse(raw) as Project[]) : null;
  } catch {
    return null;
  }
}

function keep(projects: Project[]): void {
  try {
    localStorage.setItem(cacheKey(), JSON.stringify(projects));
  } catch {
    // Storage full or blocked: the next open just waits for the Mac.
  }
}

export function ProjectsPanel(props: { phone?: boolean }): React.JSX.Element {
  const [projects, setProjects] = useState<Project[] | null>(cached);
  const [showFinished, setShowFinished] = useState(false);
  const [openId, setOpenId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(
    () =>
      api
        .goals(showFinished)
        .then((p) => {
          if (!showFinished) keep(p);
          setProjects(p);
          setError(null);
        })
        .catch((e) => setError(String(e))),
    [showFinished],
  );

  useEffect(() => {
    void load();
    const id = setInterval(() => void load(), 15_000);
    return () => clearInterval(id);
  }, [load]);

  /** Run a change, then re-read so the view matches what's stored. */
  const act = async (change: () => Promise<unknown>): Promise<boolean> => {
    try {
      await change();
      await load();
      return true;
    } catch (e) {
      setError(String(e));
      return false;
    }
  };

  const open = projects?.find((p) => p.goal.id === openId) ?? null;
  const pad = props.phone ? "px-4 pb-10" : "px-6 py-6";

  return (
    <div data-testid="projects" className={`mx-auto flex w-full max-w-3xl flex-col gap-5 ${pad}`}>
      {error && (
        <p data-testid="projects-error" className="rounded-xl bg-danger-soft px-4 py-3 text-[length:calc(13px*var(--cs-text,1))] text-danger">
          {error}
        </p>
      )}
      {open ? (
        <ProjectDetail project={open} act={act} onBack={() => setOpenId(null)} />
      ) : (
        <ProjectList
          projects={projects}
          showFinished={showFinished}
          onShowFinished={setShowFinished}
          onOpen={setOpenId}
          act={act}
        />
      )}
    </div>
  );
}

function ProjectList(props: {
  projects: Project[] | null;
  showFinished: boolean;
  onShowFinished: (on: boolean) => void;
  onOpen: (id: string) => void;
  act: (change: () => Promise<unknown>) => Promise<boolean>;
}): React.JSX.Element {
  const [adding, setAdding] = useState(false);
  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");

  const create = async () => {
    const t = title.trim();
    if (!t) return;
    let id: string | null = null;
    const ok = await props.act(async () => {
      const goal = await api.addGoal(description.trim() ? `${t}\n${description.trim()}` : t);
      id = goal.id;
    });
    if (ok) {
      setTitle("");
      setDescription("");
      setAdding(false);
      if (id) props.onOpen(id);
    }
  };

  return (
    <>
      <header className="flex items-start justify-between gap-3 pt-2">
        <div className="flex min-w-0 flex-col gap-1">
          <h1 className="text-[length:calc(22px*var(--cs-text,1))] leading-tight font-semibold tracking-tight">Projects</h1>
          <p className="text-[length:calc(13px*var(--cs-text,1))] leading-relaxed text-subtle">
            Track each project's tasks. Agents can pick them up and mark them done too.
          </p>
        </div>
        <button
          type="button"
          data-testid="project-new"
          onClick={() => setAdding((v) => !v)}
          className="flex shrink-0 items-center gap-1.5 rounded-xl bg-ink px-3.5 py-2 text-[length:calc(13.5px*var(--cs-text,1))] font-medium text-ink-fg active:opacity-90"
        >
          <Plus size={16} strokeWidth={2.2} />
          New project
        </button>
      </header>

      {adding && (
        <div className="flex flex-col gap-3 rounded-xl border border-line bg-surface p-4">
          <input
            data-testid="project-title-input"
            autoFocus
            value={title}
            onChange={(e) => setTitle(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && void create()}
            placeholder="Project name, e.g. Launch the website"
            className="w-full rounded-lg border border-line bg-canvas px-3 py-2.5 text-[length:calc(14px*var(--cs-text,1))] outline-none focus:border-accent"
          />
          <textarea
            data-testid="project-description-input"
            value={description}
            onChange={(e) => setDescription(e.target.value)}
            rows={2}
            placeholder="What done looks like (optional)"
            className="w-full resize-none rounded-lg border border-line bg-canvas px-3 py-2.5 text-[length:calc(14px*var(--cs-text,1))] outline-none focus:border-accent"
          />
          <div className="flex justify-end gap-2">
            <button
              type="button"
              onClick={() => setAdding(false)}
              className="rounded-lg px-3 py-2 text-[length:calc(13.5px*var(--cs-text,1))] font-medium text-dim hover:bg-raised"
            >
              Cancel
            </button>
            <button
              type="button"
              data-testid="project-create"
              disabled={!title.trim()}
              onClick={() => void create()}
              className="rounded-lg bg-ink px-3.5 py-2 text-[length:calc(13.5px*var(--cs-text,1))] font-medium text-ink-fg disabled:opacity-40"
            >
              Create project
            </button>
          </div>
        </div>
      )}

      {props.projects === null && <p className="text-[length:calc(13px*var(--cs-text,1))] text-subtle">Loading projects…</p>}

      {props.projects?.length === 0 && !adding && (
        <div className="flex flex-col items-center gap-2 rounded-xl border border-line bg-surface px-6 py-10 text-center">
          <span className="grid size-11 place-items-center rounded-full bg-accent-soft text-accent-ink">
            <ListChecks size={20} />
          </span>
          <p className="text-[length:calc(15px*var(--cs-text,1))] font-medium">No projects yet</p>
          <p className="max-w-sm text-[length:calc(13px*var(--cs-text,1))] leading-relaxed text-subtle">
            Start one for anything with more than a few steps, then add its tasks or have the agent plan them.
          </p>
        </div>
      )}

      {props.projects && props.projects.length > 0 && (
        <ul className="flex flex-col gap-3">
          {props.projects.map(({ goal, tasks }) => {
            const p = progress(tasks);
            const pct = p.total ? Math.round((p.done / p.total) * 100) : 0;
            return (
              <li key={goal.id}>
                <button
                  type="button"
                  data-testid="project-card"
                  onClick={() => props.onOpen(goal.id)}
                  className="flex w-full flex-col gap-2.5 rounded-xl border border-line bg-surface px-4 py-3.5 text-left hover:border-line-strong active:opacity-90"
                >
                  <span className="flex items-start justify-between gap-3">
                    <span className="min-w-0 text-[length:calc(15px*var(--cs-text,1))] leading-snug font-medium [overflow-wrap:anywhere]">
                      {goal.title}
                    </span>
                    <span className="shrink-0 rounded-full bg-raised px-2 py-0.5 text-[length:calc(11.5px*var(--cs-text,1))] font-medium text-dim">
                      {PROJECT_LABEL[goal.status]}
                    </span>
                  </span>
                  <span className="h-1.5 w-full overflow-hidden rounded-full bg-raised" aria-hidden="true">
                    <span className="block h-full rounded-full bg-accent" style={{ width: `${pct}%` }} />
                  </span>
                  <span className="text-[length:calc(12.5px*var(--cs-text,1))] text-subtle">
                    {p.total === 0 ? "No tasks yet" : `${p.done} of ${p.total} done`}
                    {p.blocked > 0 && ` · ${p.blocked} blocked`}
                  </span>
                </button>
              </li>
            );
          })}
        </ul>
      )}

      <label className="flex items-center gap-2 self-start text-[length:calc(13px*var(--cs-text,1))] text-dim">
        <input
          type="checkbox"
          data-testid="projects-show-finished"
          checked={props.showFinished}
          onChange={(e) => props.onShowFinished(e.target.checked)}
        />
        Show finished and archived projects
      </label>
    </>
  );
}

function ProjectDetail(props: {
  project: Project;
  act: (change: () => Promise<unknown>) => Promise<boolean>;
  onBack: () => void;
}): React.JSX.Element {
  const { goal, tasks } = props.project;
  const [newTask, setNewTask] = useState("");
  const [planning, setPlanning] = useState(false);
  const p = progress(tasks);
  const pct = p.total ? Math.round((p.done / p.total) * 100) : 0;
  const finished = goal.status === "done" || goal.status === "archived";

  const addTask = async () => {
    const t = newTask.trim();
    if (!t) return;
    if (await props.act(() => api.addTask(goal.id, t))) setNewTask("");
  };

  const plan = async () => {
    setPlanning(true);
    await props.act(() => api.planGoal(goal.id));
    setPlanning(false);
  };

  const children = (parent: string) => tasks.filter((t) => t.parent_id === parent);

  return (
    <>
      <button
        type="button"
        data-testid="project-back"
        onClick={props.onBack}
        className="flex items-center gap-1.5 self-start rounded-lg py-1 pr-2 text-[length:calc(13.5px*var(--cs-text,1))] font-medium text-dim hover:text-fg"
      >
        <ArrowLeft size={16} strokeWidth={2} />
        All projects
      </button>

      <header className="flex flex-col gap-2">
        <h1
          data-testid="project-title"
          className="text-[length:calc(22px*var(--cs-text,1))] leading-tight font-semibold tracking-tight [overflow-wrap:anywhere]"
        >
          {goal.title}
        </h1>
        {goal.description && (
          <p className="text-[length:calc(13.5px*var(--cs-text,1))] leading-relaxed text-dim [overflow-wrap:anywhere]">{goal.description}</p>
        )}
        <span className="h-1.5 w-full overflow-hidden rounded-full bg-raised" aria-hidden="true">
          <span className="block h-full rounded-full bg-accent" style={{ width: `${pct}%` }} />
        </span>
        <span data-testid="project-progress" className="text-[length:calc(12.5px*var(--cs-text,1))] text-subtle">
          {p.total === 0 ? "No tasks yet" : `${p.done} of ${p.total} done`}
          {p.blocked > 0 && ` · ${p.blocked} blocked`}
        </span>
      </header>

      <div className="flex flex-wrap gap-2">
        {tasks.length === 0 && (
          <button
            type="button"
            data-testid="project-plan"
            disabled={planning}
            onClick={() => void plan()}
            className="flex items-center gap-1.5 rounded-lg border border-line bg-surface px-3 py-2 text-[length:calc(13px*var(--cs-text,1))] font-medium hover:bg-raised disabled:opacity-50"
          >
            <Sparkles size={15} strokeWidth={2} className="text-accent-ink" />
            {planning ? "Planning…" : "Plan the tasks with the agent"}
          </button>
        )}
        {finished ? (
          <button
            type="button"
            data-testid="project-reopen"
            onClick={() => void props.act(() => api.setProjectStatus(goal.id, "open"))}
            className="rounded-lg border border-line bg-surface px-3 py-2 text-[length:calc(13px*var(--cs-text,1))] font-medium hover:bg-raised"
          >
            Reopen
          </button>
        ) : (
          <>
            <button
              type="button"
              data-testid="project-done"
              onClick={() => void props.act(() => api.setProjectStatus(goal.id, "done")).then((ok) => ok && props.onBack())}
              className="rounded-lg border border-line bg-surface px-3 py-2 text-[length:calc(13px*var(--cs-text,1))] font-medium hover:bg-raised"
            >
              Mark project done
            </button>
            <button
              type="button"
              data-testid="project-archive"
              onClick={() => void props.act(() => api.setProjectStatus(goal.id, "archived")).then((ok) => ok && props.onBack())}
              className="rounded-lg px-3 py-2 text-[length:calc(13px*var(--cs-text,1))] font-medium text-dim hover:bg-raised"
            >
              Archive
            </button>
          </>
        )}
      </div>

      <div className="flex gap-2">
        <input
          data-testid="task-add-input"
          value={newTask}
          onChange={(e) => setNewTask(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && void addTask()}
          placeholder="Add a task"
          className="min-w-0 flex-1 rounded-lg border border-line bg-surface px-3 py-2.5 text-[length:calc(14px*var(--cs-text,1))] outline-none focus:border-accent"
        />
        <button
          type="button"
          data-testid="task-add"
          disabled={!newTask.trim()}
          onClick={() => void addTask()}
          className="shrink-0 rounded-lg bg-ink px-3.5 py-2 text-[length:calc(13.5px*var(--cs-text,1))] font-medium text-ink-fg disabled:opacity-40"
        >
          Add
        </button>
      </div>

      {GROUPS.map((status) => {
        const group = tasks.filter((t) => t.status === status && !t.parent_id);
        if (group.length === 0) return null;
        return (
          <section key={status} data-testid={`task-group-${status}`} className="flex flex-col gap-2">
            <h2 className="px-1 text-[length:calc(11px*var(--cs-text,1))] font-semibold tracking-[0.08em] text-subtle uppercase">
              {STATUS_LABEL[status]} · {group.length}
            </h2>
            <ul className="divide-y divide-line overflow-hidden rounded-xl border border-line bg-surface">
              {group.map((t) => (
                <TaskRow key={t.id} task={t} subtasks={children(t.id)} act={props.act} />
              ))}
            </ul>
          </section>
        );
      })}
    </>
  );
}

function TaskRow(props: { task: Task; subtasks?: Task[]; act: (change: () => Promise<unknown>) => Promise<boolean> }): React.JSX.Element {
  const t = props.task;
  const done = t.status === "done";
  const sub = Boolean(t.parent_id);
  const [open, setOpen] = useState(false);
  return (
    <li>
      <div data-testid="task-row" className={`flex items-start gap-3 py-3 pr-3 ${sub ? "pl-10" : "pl-3"}`}>
        <button
          type="button"
          data-testid="task-done"
          aria-label={done ? `${t.title} is done` : `Mark ${t.title} done`}
          disabled={done}
          onClick={() => void props.act(() => api.completeTask(t.id, "pass"))}
          className={`mt-0.5 grid size-5 shrink-0 place-items-center rounded-md border ${
            done ? "border-accent bg-accent text-accent-fg" : "border-line-strong hover:border-accent"
          }`}
        >
          {done && <Check size={13} strokeWidth={3} />}
        </button>
        <div className="flex min-w-0 flex-1 flex-col gap-1">
          <button
            type="button"
            data-testid="task-open"
            aria-expanded={open}
            onClick={() => setOpen((v) => !v)}
            className="flex items-start gap-1 text-left"
          >
            <ChevronRight size={14} strokeWidth={2} className={`mt-[3px] shrink-0 text-subtle transition-transform ${open ? "rotate-90" : ""}`} />
            <span
              className={`text-[length:calc(14px*var(--cs-text,1))] leading-snug [overflow-wrap:anywhere] ${done ? "text-subtle line-through" : "text-fg"}`}
            >
              {t.title}
            </span>
          </button>
          {!open && t.description && (
            <span data-testid="task-context-preview" className="line-clamp-2 pl-[18px] text-[length:calc(12.5px*var(--cs-text,1))] text-dim [overflow-wrap:anywhere]">
              {t.description}
            </span>
          )}
          {t.criteria.length > 0 && (
            <span className="pl-[18px] text-[length:calc(12px*var(--cs-text,1))] text-subtle">
              {t.criteria.length === 1 ? "1 check" : `${t.criteria.length} checks`}: {t.criteria.map((c) => c.text).join("; ")}
            </span>
          )}
          {open && <TaskContext task={t} act={props.act} />}
        </div>
        {!done && (
          <select
            data-testid="task-status"
            aria-label={`Status of ${t.title}`}
            value={t.status}
            onChange={(e) => void props.act(() => api.setStatus(t.id, e.target.value as Exclude<TaskStatus, "done">))}
            className="shrink-0 rounded-lg border border-line bg-canvas px-2 py-1.5 text-[length:calc(12.5px*var(--cs-text,1))] outline-none focus:border-accent"
          >
            {(["todo", "in_progress", "blocked", "cancelled"] as const).map((s) => (
              <option key={s} value={s}>
                {STATUS_LABEL[s]}
              </option>
            ))}
          </select>
        )}
      </div>
      {props.subtasks?.map((s) => (
        <TaskRow key={s.id} task={s} act={props.act} />
      ))}
    </li>
  );
}

/** What someone (or an agent) needs to pick a task up: the task, its context and checks, and what was tried. */
export function resumePrompt(t: Task, attempts: TaskAttempt[]): string {
  const lines = [`Continue this task: ${t.title}`, `Status: ${STATUS_LABEL[t.status]}`];
  if (t.description.trim()) lines.push("", "Context:", t.description.trim());
  if (t.criteria.length) lines.push("", "Done when:", ...t.criteria.map((c) => `- ${c.text}`));
  const tried = attempts.filter((a) => a.notes.trim());
  if (tried.length) lines.push("", "Tried so far:", ...tried.map((a) => `- ${a.outcome === "pass" ? "Passed" : "Failed"}: ${a.notes.trim()}`));
  lines.push("", `When you finish or stop, update the task's context (task id ${t.id}) so it can be resumed.`);
  return lines.join("\n");
}

/** A task opened up: its context (editable), its history, and a prompt to continue it. */
function TaskContext(props: { task: Task; act: (change: () => Promise<unknown>) => Promise<boolean> }): React.JSX.Element {
  const t = props.task;
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(t.description);
  const [attempts, setAttempts] = useState<TaskAttempt[] | null>(null);
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    api
      .taskHistory(t.id)
      .then(setAttempts)
      .catch(() => setAttempts([]));
  }, [t.id, t.updated_at]);
  useEffect(() => {
    if (!editing) setDraft(t.description);
  }, [t.description, editing]);

  const save = async () => {
    if (await props.act(() => api.updateTask(t.id, { context: draft }))) setEditing(false);
  };
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(resumePrompt(t, attempts ?? []));
      setCopied(true);
      setTimeout(() => setCopied(false), 1600);
    } catch {
      /* clipboard unavailable */
    }
  };
  const small = "text-[length:calc(12.5px*var(--cs-text,1))]";
  return (
    <div data-testid="task-context" className="mt-1 flex flex-col gap-3 pl-[18px]">
      <div className="flex flex-col gap-1.5">
        <span className="text-[length:calc(11px*var(--cs-text,1))] font-semibold tracking-wide text-subtle uppercase">Context</span>
        {editing ? (
          <>
            <textarea
              data-testid="task-context-input"
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
              rows={6}
              autoFocus
              placeholder="Where it stands, the files involved, how to check it, and what's next."
              className={`w-full resize-y rounded-lg border border-line bg-canvas px-3 py-2 leading-relaxed outline-none focus:border-accent ${small}`}
            />
            <div className="flex gap-2">
              <button type="button" data-testid="task-context-save" onClick={() => void save()} className={`rounded-lg bg-accent px-3 py-1.5 font-medium text-accent-fg ${small}`}>
                Save
              </button>
              <button type="button" onClick={() => setEditing(false)} className={`rounded-lg px-3 py-1.5 text-dim hover:text-fg ${small}`}>
                Cancel
              </button>
            </div>
          </>
        ) : (
          <>
            <p data-testid="task-context-text" className={`leading-relaxed whitespace-pre-wrap [overflow-wrap:anywhere] ${t.description ? "text-fg" : "text-subtle"} ${small}`}>
              {t.description || "No context yet. Add where it stands and what's next, so it can be picked up later."}
            </p>
            <div className="flex flex-wrap gap-2">
              <button type="button" data-testid="task-context-edit" onClick={() => setEditing(true)} className={`rounded-lg border border-line px-2.5 py-1 text-dim hover:text-fg ${small}`}>
                {t.description ? "Edit context" : "Add context"}
              </button>
              <button
                type="button"
                data-testid="task-resume-copy"
                onClick={() => void copy()}
                title="Copy a prompt with this task's context, to continue it in a session"
                className={`flex items-center gap-1.5 rounded-lg border border-line px-2.5 py-1 text-dim hover:text-fg ${small}`}
              >
                <Copy size={12} strokeWidth={2} />
                {copied ? "Copied" : "Copy to continue"}
              </button>
            </div>
          </>
        )}
      </div>
      {attempts && attempts.length > 0 && (
        <div className="flex flex-col gap-1.5">
          <span className="text-[length:calc(11px*var(--cs-text,1))] font-semibold tracking-wide text-subtle uppercase">History</span>
          <ul data-testid="task-history" className="flex flex-col gap-1.5">
            {attempts.map((a, i) => (
              <li key={i} className={`flex gap-2 ${small}`}>
                <span className={`shrink-0 font-medium ${a.outcome === "pass" ? "text-ok" : "text-danger"}`}>{a.outcome === "pass" ? "Passed" : "Failed"}</span>
                <span className="shrink-0 text-subtle">{new Date(a.created_at).toLocaleDateString(undefined, { month: "short", day: "numeric" })}</span>
                <span className="min-w-0 text-dim [overflow-wrap:anywhere]">{a.notes || "No notes"}</span>
              </li>
            ))}
          </ul>
        </div>
      )}
    </div>
  );
}
