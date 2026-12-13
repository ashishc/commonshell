//! SQLite store. In step 6 this becomes a local index rebuilt from the
//! Automerge documents; ids and timestamps are already CRDT-friendly.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};

use crate::model::{Attempt, Criterion, Goal, GoalStatus, Outcome, Task, TaskStatus, new_id};

const SCHEMA_VERSION: i64 = 5;

const SCHEMA_V1: &str = r#"
CREATE TABLE goals (
    id          TEXT PRIMARY KEY,
    title       TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    status      TEXT NOT NULL CHECK (status IN ('open','planned','done','archived')),
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);

CREATE TABLE tasks (
    id               TEXT PRIMARY KEY,
    goal_id          TEXT NOT NULL REFERENCES goals(id) ON DELETE CASCADE,
    parent_id        TEXT REFERENCES tasks(id) ON DELETE CASCADE,
    title            TEXT NOT NULL,
    description      TEXT NOT NULL DEFAULT '',
    status           TEXT NOT NULL CHECK (status IN ('todo','in_progress','blocked','done','cancelled')),
    position         INTEGER NOT NULL,
    estimate_minutes INTEGER,
    created_at       TEXT NOT NULL,
    updated_at       TEXT NOT NULL,
    completed_at     TEXT
);
CREATE INDEX tasks_goal ON tasks(goal_id, position);
CREATE INDEX tasks_parent ON tasks(parent_id);

CREATE TABLE task_deps (
    task_id    TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    depends_on TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    PRIMARY KEY (task_id, depends_on),
    CHECK (task_id <> depends_on)
);

CREATE TABLE criteria (
    task_id  TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    text     TEXT NOT NULL,
    met      INTEGER,
    PRIMARY KEY (task_id, position)
);

CREATE TABLE attempts (
    id         INTEGER PRIMARY KEY,
    task_id    TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    outcome    TEXT NOT NULL CHECK (outcome IN ('pass','fail')),
    notes      TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL
);
CREATE INDEX attempts_task ON attempts(task_id);

-- Every LLM call, local or Claude. Drives hybrid routing and usage reports.
CREATE TABLE llm_calls (
    id            INTEGER PRIMARY KEY,
    purpose       TEXT NOT NULL,
    backend       TEXT NOT NULL,
    model         TEXT NOT NULL,
    ok            INTEGER NOT NULL,
    error         TEXT,
    input_tokens  INTEGER,
    output_tokens INTEGER,
    duration_ms   INTEGER NOT NULL,
    created_at    TEXT NOT NULL
);
CREATE INDEX llm_calls_route ON llm_calls(purpose, backend, id);
"#;

/// v2: learning loop (episodes, patterns, vector indexes) and goal context.
const SCHEMA_V2: &str = r#"
ALTER TABLE goals ADD COLUMN repo TEXT;
ALTER TABLE goals ADD COLUMN languages TEXT NOT NULL DEFAULT '';
-- Backend that produced the current plan; user overrides count against it.
ALTER TABLE goals ADD COLUMN planned_by TEXT;
ALTER TABLE tasks ADD COLUMN started_at TEXT;

CREATE TABLE patterns (
    seq                INTEGER PRIMARY KEY,   -- stable rowid for pattern_vec
    id                 TEXT NOT NULL UNIQUE,
    trigger            TEXT NOT NULL,
    guidance           TEXT NOT NULL,
    scope              TEXT NOT NULL CHECK (scope IN ('global','repo','language','site')),
    scope_value        TEXT NOT NULL DEFAULT '',
    confidence         REAL NOT NULL,
    status             TEXT NOT NULL CHECK (status IN ('pending','approved','rejected')),
    origin             TEXT NOT NULL CHECK (origin IN ('learned','user')),
    source_episode_ids TEXT NOT NULL DEFAULT '[]',
    uses               INTEGER NOT NULL DEFAULT 0,
    last_used_at       TEXT,
    last_decay_at      TEXT NOT NULL,
    created_at         TEXT NOT NULL,
    updated_at         TEXT NOT NULL
);

-- Patterns that were given to the planner for a goal.
CREATE TABLE goal_patterns (
    goal_id    TEXT NOT NULL REFERENCES goals(id) ON DELETE CASCADE,
    pattern_id TEXT NOT NULL REFERENCES patterns(id) ON DELETE CASCADE,
    PRIMARY KEY (goal_id, pattern_id)
);

CREATE TABLE episodes (
    id            INTEGER PRIMARY KEY,        -- also the rowid in episode_vec
    kind          TEXT NOT NULL CHECK (kind IN ('task','replan','feedback','web_test')),
    goal_id       TEXT REFERENCES goals(id) ON DELETE SET NULL,
    task_id       TEXT REFERENCES tasks(id) ON DELETE SET NULL,
    outcome       TEXT NOT NULL CHECK (outcome IN ('pass','fail','corrected','up','down')),
    summary       TEXT NOT NULL,
    details       TEXT NOT NULL DEFAULT '{}',
    duration_secs INTEGER,
    patterns_used TEXT NOT NULL DEFAULT '[]',
    reflected_at  TEXT,
    created_at    TEXT NOT NULL
);
CREATE INDEX episodes_unreflected ON episodes(reflected_at, id);

CREATE VIRTUAL TABLE pattern_vec USING vec0(embedding float[384] distance_metric=cosine);
CREATE VIRTUAL TABLE episode_vec USING vec0(embedding float[384] distance_metric=cosine);
"#;

/// v3: web test runs.
const SCHEMA_V3: &str = r#"
CREATE TABLE test_runs (
    id         TEXT PRIMARY KEY,
    url        TEXT NOT NULL,
    verify     TEXT NOT NULL,
    name       TEXT NOT NULL,
    status     TEXT NOT NULL CHECK (status IN ('pass','fail')),
    side_path  TEXT,
    task_id    TEXT REFERENCES tasks(id) ON DELETE SET NULL,
    outcome    TEXT NOT NULL,   -- JSON: steps, console errors, failed requests, screenshots
    visual     TEXT,            -- JSON verdict from the visual check, if it ran
    episode_id INTEGER REFERENCES episodes(id) ON DELETE SET NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX test_runs_created ON test_runs(created_at);
"#;

/// v4: sync. Rows with integer ids get a global `uid` so they can be merged
/// across devices; episodes keep the text their vector was built from.
// Plans that worked, reused for goals like them (fast-tracking). Local only.
const SCHEMA_V5: &str = r#"
CREATE TABLE plan_templates (
    id          TEXT PRIMARY KEY,
    goal_text   TEXT NOT NULL,
    repo        TEXT,
    embedding   BLOB NOT NULL,
    tasks       TEXT NOT NULL,      -- JSON [NewTask], keyed by the source goal's task ids
    source_goal TEXT NOT NULL,
    uses        INTEGER NOT NULL DEFAULT 0,
    successes   INTEGER NOT NULL DEFAULT 1,
    failures    INTEGER NOT NULL DEFAULT 0,
    created_at  TEXT NOT NULL
);
CREATE TABLE goal_templates (
    goal_id     TEXT PRIMARY KEY REFERENCES goals(id) ON DELETE CASCADE,
    template_id TEXT NOT NULL
);
"#;

const SCHEMA_V4: &str = r#"
ALTER TABLE attempts ADD COLUMN uid TEXT;
ALTER TABLE episodes ADD COLUMN uid TEXT;
ALTER TABLE episodes ADD COLUMN embed_text TEXT NOT NULL DEFAULT '';
UPDATE attempts SET uid = lower(hex(randomblob(8)));
UPDATE episodes SET uid = lower(hex(randomblob(8))), embed_text = summary;
CREATE UNIQUE INDEX attempts_uid ON attempts(uid);
CREATE UNIQUE INDEX episodes_uid ON episodes(uid);
CREATE TRIGGER attempts_uid AFTER INSERT ON attempts WHEN NEW.uid IS NULL
BEGIN UPDATE attempts SET uid = lower(hex(randomblob(8))) WHERE id = NEW.id; END;
CREATE TRIGGER episodes_uid AFTER INSERT ON episodes WHEN NEW.uid IS NULL
BEGIN UPDATE episodes SET uid = lower(hex(randomblob(8))) WHERE id = NEW.id; END;

-- Devices this one has synced with: where to dial them next time. Local only;
-- which devices are trusted lives in the replicated document.
CREATE TABLE sync_peers (
    id           TEXT PRIMARY KEY,   -- iroh endpoint id
    addr         TEXT NOT NULL,      -- JSON EndpointAddr
    last_sync_at TEXT,
    last_error   TEXT
);
"#;

/// Make sqlite-vec available to every connection opened after this call.
fn register_sqlite_vec() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        // SAFETY: sqlite3_vec_init has the signature SQLite expects for an auto extension.
        #[allow(clippy::missing_transmute_annotations)]
        rusqlite::ffi::sqlite3_auto_extension(Some(std::mem::transmute(sqlite_vec::sqlite3_vec_init as *const ())));
    });
}

/// Where a goal was created: drives which repo/language patterns apply.
#[derive(Debug, Clone, Default)]
pub struct GoalContext {
    pub repo: Option<String>,
    pub languages: Vec<String>,
}

/// The text a goal is matched on: its title and description.
pub fn goal_text(title: &str, description: &str) -> String {
    format!("{}\n{}", title.trim(), description.trim()).trim().to_string()
}

/// A task to insert, addressed by plan-local keys.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NewTask {
    pub key: String,
    pub parent_key: Option<String>,
    pub title: String,
    pub description: String,
    pub depends_on: Vec<String>,
    pub criteria: Vec<String>,
    pub estimate_minutes: Option<i64>,
}

/// A plan that worked, kept to reuse for goals like it.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct PlanTemplate {
    pub id: String,
    pub goal_text: String,
    pub source_goal: String,
    pub tasks: Vec<NewTask>,
    pub uses: i64,
    pub successes: i64,
    pub failures: i64,
}

#[derive(Debug)]
pub struct Completion {
    pub task: Task,
    pub attempt_number: i64,
    /// Parent task that closed because this was its last open subtask.
    pub parent_closed: Option<String>,
    pub goal_closed: bool,
}

#[derive(Debug, Clone)]
pub struct LlmCall<'a> {
    pub purpose: &'a str,
    pub backend: &'a str,
    pub model: &'a str,
    pub ok: bool,
    pub error: Option<&'a str>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub duration_ms: u64,
}

#[derive(Debug, Clone)]
pub struct LlmUsage {
    pub purpose: String,
    pub backend: String,
    pub calls: i64,
    pub ok: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
}

pub struct Store {
    pub(crate) conn: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        register_sqlite_vec();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
        // Other cs processes (the app, `cs serve`, the MCP server) share the file.
        // Set busy_timeout before any pragma/DDL so concurrent opens during startup
        // sync wait instead of immediately failing with SQLITE_BUSY.
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let mode: String = conn.pragma_query_value(None, "journal_mode", |r| r.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            conn.pragma_update(None, "journal_mode", "WAL")?;
        }
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self> {
        register_sqlite_vec();
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "foreign_keys", true)?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version > SCHEMA_VERSION {
            bail!("database schema v{version} is newer than this build supports (v{SCHEMA_VERSION})");
        }
        if version < 1 {
            conn.execute_batch(SCHEMA_V1)?;
        }
        if version < 2 {
            conn.execute_batch(SCHEMA_V2)?;
        }
        if version < 3 {
            conn.execute_batch(SCHEMA_V3)?;
        }
        if version < 4 {
            conn.execute_batch(SCHEMA_V4)?;
        }
        if version < 5 {
            conn.execute_batch(SCHEMA_V5)?;
        }
        // Only write user_version when migrating so read-only callers (e.g. usage
        // queries at startup) do not acquire a write lock on an up-to-date DB.
        if version < SCHEMA_VERSION {
            conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        }
        Ok(Self { conn })
    }

    // ---- goals ----

    pub fn create_goal(&mut self, title: &str, description: &str, ctx: &GoalContext) -> Result<Goal> {
        let title = title.trim();
        if title.is_empty() {
            bail!("goal title is empty");
        }
        let id = self.unused_id("goals")?;
        let now = Utc::now();
        self.conn.execute(
            "INSERT INTO goals (id, title, description, status, repo, languages, created_at, updated_at)
             VALUES (?1, ?2, ?3, 'open', ?4, ?5, ?6, ?6)",
            params![id, title, description.trim(), ctx.repo, ctx.languages.join(","), now],
        )?;
        self.goal(&id)
    }

    pub fn goal(&self, id: &str) -> Result<Goal> {
        self.conn
            .query_row(
                "SELECT id, title, description, status, created_at, updated_at, repo, languages, planned_by FROM goals WHERE id = ?1",
                [id],
                goal_from_row,
            )
            .optional()?
            .with_context(|| format!("no goal with id {id:?}"))
    }

    /// Goals that are not archived, oldest first.
    pub fn goals(&self, include_done: bool) -> Result<Vec<Goal>> {
        self.goals_with(include_done, false)
    }

    /// Goals, optionally with finished (`done`) and `archived` ones too (the
    /// Projects screen's "show finished and archived").
    pub fn goals_with(&self, include_done: bool, include_archived: bool) -> Result<Vec<Goal>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, description, status, created_at, updated_at, repo, languages, planned_by FROM goals
             WHERE (?2 OR status <> 'archived') AND (?1 OR status <> 'done')
             ORDER BY created_at, id",
        )?;
        let goals = stmt.query_map(params![include_done, include_archived], goal_from_row)?.collect::<rusqlite::Result<_>>()?;
        Ok(goals)
    }

    pub fn set_goal_status(&mut self, id: &str, status: GoalStatus) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE goals SET status = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, status.as_str(), Utc::now()],
        )?;
        if n == 0 {
            bail!("no goal with id {id:?}");
        }
        Ok(())
    }

    pub fn set_goal_planned_by(&mut self, id: &str, backend: &str) -> Result<()> {
        self.conn.execute("UPDATE goals SET planned_by = ?2 WHERE id = ?1", params![id, backend])?;
        Ok(())
    }

    // ---- plan templates (fast-tracking) ----

    /// The template a goal was planned from, if any.
    pub fn goal_template(&self, goal_id: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT template_id FROM goal_templates WHERE goal_id = ?1", [goal_id], |r| r.get(0))
            .optional()?)
    }

    /// A goal finished: a plan that worked first time becomes a template, and
    /// a goal planned from one counts as its success. Returns a new template's id.
    pub fn record_plan_template(&mut self, goal_id: &str) -> Result<Option<String>> {
        if let Some(t) = self.goal_template(goal_id)? {
            self.conn.execute("UPDATE plan_templates SET successes = successes + 1 WHERE id = ?1", [t])?;
            return Ok(None);
        }
        let failed: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM attempts a JOIN tasks t ON t.id = a.task_id WHERE t.goal_id = ?1 AND a.outcome = 'fail'",
            [goal_id],
            |r| r.get(0),
        )?;
        let tasks = self.tasks_for_goal(goal_id)?;
        if failed > 0 || tasks.is_empty() {
            return Ok(None);
        }
        let goal = self.goal(goal_id)?;
        let new: Vec<NewTask> = tasks
            .iter()
            .filter(|t| t.status != TaskStatus::Cancelled)
            .map(|t| NewTask {
                key: t.id.clone(),
                parent_key: t.parent_id.clone(),
                title: t.title.clone(),
                description: t.description.clone(),
                depends_on: t.depends_on.clone(),
                criteria: t.criteria.iter().map(|c| c.text.clone()).collect(),
                estimate_minutes: t.estimate_minutes,
            })
            .collect();
        let text = goal_text(&goal.title, &goal.description);
        let embedding = crate::embed::to_blob(&crate::embed::embed(&text)?);
        let id = new_id();
        self.conn.execute(
            "INSERT INTO plan_templates (id, goal_text, repo, embedding, tasks, source_goal, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![id, text, goal.repo, embedding, serde_json::to_string(&new)?, goal_id, Utc::now()],
        )?;
        Ok(Some(id))
    }

    /// The goal's plan didn't work out (a task failed, or it was replanned).
    pub fn template_failed(&mut self, goal_id: &str) -> Result<()> {
        if let Some(t) = self.goal_template(goal_id)? {
            self.conn.execute("UPDATE plan_templates SET failures = failures + 1 WHERE id = ?1", [t])?;
        }
        Ok(())
    }

    /// The template most like `text` (same repository, or none recorded),
    /// with more successes than failures, if it is at least `min` similar.
    pub fn match_template(&self, text: &str, repo: Option<&str>, min: f32) -> Result<Option<(PlanTemplate, f32)>> {
        let q = crate::embed::embed(text)?;
        let mut stmt = self.conn.prepare(
            "SELECT id, goal_text, source_goal, tasks, uses, successes, failures, embedding, repo
             FROM plan_templates WHERE successes > failures",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                PlanTemplate {
                    id: r.get(0)?,
                    goal_text: r.get(1)?,
                    source_goal: r.get(2)?,
                    tasks: serde_json::from_str(&r.get::<_, String>(3)?).unwrap_or_default(),
                    uses: r.get(4)?,
                    successes: r.get(5)?,
                    failures: r.get(6)?,
                },
                r.get::<_, Vec<u8>>(7)?,
                r.get::<_, Option<String>>(8)?,
            ))
        })?;
        let mut best: Option<(PlanTemplate, f32)> = None;
        for row in rows {
            let (t, blob, trepo) = row?;
            if let (Some(want), Some(have)) = (repo, trepo.as_deref())
                && want != have
            {
                continue;
            }
            let v: Vec<f32> = blob.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
            let sim = crate::embed::cosine(&q, &v);
            if sim >= min && !t.tasks.is_empty() && best.as_ref().is_none_or(|(_, s)| sim > *s) {
                best = Some((t, sim));
            }
        }
        Ok(best)
    }

    /// A goal was planned from a template.
    pub fn use_template(&mut self, goal_id: &str, template_id: &str) -> Result<()> {
        self.conn.execute("UPDATE plan_templates SET uses = uses + 1 WHERE id = ?1", [template_id])?;
        self.conn.execute(
            "INSERT OR REPLACE INTO goal_templates (goal_id, template_id) VALUES (?1, ?2)",
            params![goal_id, template_id],
        )?;
        Ok(())
    }

    // ---- tasks ----

    /// Insert a validated plan. Keys in `depends_on`/`parent_key` refer to other
    /// `NewTask::key`s in the same batch. Returns the inserted tasks in order.
    pub fn insert_tasks(&mut self, goal_id: &str, tasks: &[NewTask]) -> Result<Vec<Task>> {
        self.goal(goal_id)?;
        let tx = self.conn.transaction()?;
        let start: i64 =
            tx.query_row("SELECT COALESCE(MAX(position), -1) + 1 FROM tasks WHERE goal_id = ?1", [goal_id], |r| {
                r.get(0)
            })?;

        let mut ids: HashMap<&str, String> = HashMap::new();
        let mut taken = HashSet::new();
        for t in tasks {
            let id = loop {
                let id = new_id();
                if !taken.contains(&id) && !id_exists(&tx, "tasks", &id)? {
                    break id;
                }
            };
            taken.insert(id.clone());
            ids.insert(&t.key, id);
        }
        let id_of = |k: &str| ids.get(k).cloned().with_context(|| format!("unknown task key {k:?}"));

        let now = Utc::now();
        for (i, t) in tasks.iter().enumerate() {
            let parent = t.parent_key.as_deref().map(id_of).transpose()?;
            tx.execute(
                "INSERT INTO tasks (id, goal_id, parent_id, title, description, status, position,
                                    estimate_minutes, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, 'todo', ?6, ?7, ?8, ?8)",
                params![id_of(&t.key)?, goal_id, parent, t.title, t.description, start + i as i64, t.estimate_minutes, now],
            )?;
        }
        for t in tasks {
            let id = id_of(&t.key)?;
            for d in &t.depends_on {
                tx.execute("INSERT OR IGNORE INTO task_deps (task_id, depends_on) VALUES (?1, ?2)", params![
                    id,
                    id_of(d)?
                ])?;
            }
            for (pos, text) in t.criteria.iter().enumerate() {
                tx.execute("INSERT INTO criteria (task_id, position, text) VALUES (?1, ?2, ?3)", params![
                    id, pos as i64, text
                ])?;
            }
        }
        tx.execute("UPDATE goals SET status = 'planned', updated_at = ?2 WHERE id = ?1", params![goal_id, now])?;
        tx.commit()?;

        let wanted: HashSet<String> = ids.into_values().collect();
        Ok(self.tasks_for_goal(goal_id)?.into_iter().filter(|t| wanted.contains(&t.id)).collect())
    }

    /// Remove tasks that are not closed and have no closed subtasks. Used when replanning.
    pub fn delete_open_tasks(&mut self, goal_id: &str) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let leaves = tx.execute(
            "DELETE FROM tasks WHERE goal_id = ?1 AND status NOT IN ('done','cancelled')
               AND NOT EXISTS (SELECT 1 FROM tasks c WHERE c.parent_id = tasks.id)",
            [goal_id],
        )?;
        let parents = tx.execute(
            "DELETE FROM tasks WHERE goal_id = ?1 AND status NOT IN ('done','cancelled')
               AND NOT EXISTS (SELECT 1 FROM tasks c WHERE c.parent_id = tasks.id AND c.status IN ('done','cancelled'))",
            [goal_id],
        )?;
        tx.commit()?;
        Ok(leaves + parents)
    }

    pub fn task(&self, id: &str) -> Result<Task> {
        let goal_id: String = self
            .conn
            .query_row("SELECT goal_id FROM tasks WHERE id = ?1", [id], |r| r.get(0))
            .optional()?
            .with_context(|| format!("no task with id {id:?}"))?;
        self.tasks_for_goal(&goal_id)?
            .into_iter()
            .find(|t| t.id == id)
            .context("task vanished while loading")
    }

    /// All tasks of a goal, ordered by position, with criteria and dependencies.
    pub fn tasks_for_goal(&self, goal_id: &str) -> Result<Vec<Task>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, goal_id, parent_id, title, description, status, position, estimate_minutes,
                    created_at, updated_at, completed_at, started_at
             FROM tasks WHERE goal_id = ?1 ORDER BY position",
        )?;
        let mut tasks: Vec<Task> = stmt.query_map([goal_id], task_from_row)?.collect::<rusqlite::Result<_>>()?;
        let index: HashMap<String, usize> = tasks.iter().enumerate().map(|(i, t)| (t.id.clone(), i)).collect();

        let mut stmt = self.conn.prepare(
            "SELECT c.task_id, c.text, c.met FROM criteria c JOIN tasks t ON t.id = c.task_id
             WHERE t.goal_id = ?1 ORDER BY c.task_id, c.position",
        )?;
        let rows = stmt.query_map([goal_id], |r| {
            Ok((r.get::<_, String>(0)?, Criterion { text: r.get(1)?, met: r.get(2)? }))
        })?;
        for row in rows {
            let (task_id, c) = row?;
            tasks[index[&task_id]].criteria.push(c);
        }

        let mut stmt = self.conn.prepare(
            "SELECT d.task_id, d.depends_on FROM task_deps d JOIN tasks t ON t.id = d.task_id
             WHERE t.goal_id = ?1 ORDER BY d.task_id, d.depends_on",
        )?;
        let rows = stmt.query_map([goal_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        for row in rows {
            let (task_id, dep) = row?;
            tasks[index[&task_id]].depends_on.push(dep);
        }
        Ok(tasks)
    }

    /// Actionable leaf tasks: open, unblocked, with every dependency (own and
    /// inherited from the parent) closed. In-progress first, then goal age, then position.
    pub fn next_tasks(&self, goal_id: Option<&str>, limit: usize) -> Result<Vec<Task>> {
        let goals: Vec<Goal> = match goal_id {
            Some(id) => vec![self.goal(id)?],
            None => self.goals(false)?,
        };
        let mut ready = Vec::new();
        for goal in goals {
            let tasks = self.tasks_for_goal(&goal.id)?;
            let by_id: HashMap<&str, &Task> = tasks.iter().map(|t| (t.id.as_str(), t)).collect();
            let has_children: HashSet<&str> = tasks.iter().filter_map(|t| t.parent_id.as_deref()).collect();
            // Cross-goal dependencies aren't created by the planner; treat unknown ids as satisfied.
            let closed = |id: &str| by_id.get(id).is_none_or(|t| t.status.is_closed());

            for t in &tasks {
                if has_children.contains(t.id.as_str())
                    || !matches!(t.status, TaskStatus::Todo | TaskStatus::InProgress)
                    || !t.depends_on.iter().all(|d| closed(d))
                {
                    continue;
                }
                if let Some(p) = t.parent_id.as_deref().and_then(|p| by_id.get(p))
                    && (matches!(p.status, TaskStatus::Blocked | TaskStatus::Cancelled)
                        || !p.depends_on.iter().all(|d| closed(d)))
                {
                    continue;
                }
                ready.push(t.clone());
            }
        }
        // Stable sort keeps goal-age and position order within each group.
        ready.sort_by_key(|t| t.status != TaskStatus::InProgress);
        ready.truncate(limit);
        Ok(ready)
    }

    pub fn set_task_status(&mut self, id: &str, status: TaskStatus) -> Result<Task> {
        if status == TaskStatus::Done {
            bail!("use complete_task to mark a task done");
        }
        let n = self.conn.execute(
            "UPDATE tasks SET status = ?2, updated_at = ?3, completed_at = NULL,
                    started_at = CASE WHEN ?2 = 'in_progress' THEN COALESCE(started_at, ?3) ELSE started_at END
             WHERE id = ?1",
            params![id, status.as_str(), Utc::now()],
        )?;
        if n == 0 {
            bail!("no task with id {id:?}");
        }
        self.task(id)
    }

    /// Rename a task or replace its context (its description: where it stands,
    /// which files, how to check it, what's next), so anyone can pick it up.
    pub fn update_task(&mut self, id: &str, title: Option<&str>, context: Option<&str>) -> Result<Task> {
        if title.is_some_and(|t| t.trim().is_empty()) {
            bail!("a task needs a title");
        }
        let n = self.conn.execute(
            "UPDATE tasks SET title = COALESCE(?2, title), description = COALESCE(?3, description), updated_at = ?4
             WHERE id = ?1",
            params![id, title.map(str::trim), context.map(str::trim), Utc::now()],
        )?;
        if n == 0 {
            bail!("no task with id {id:?}");
        }
        self.task(id)
    }

    /// Record an attempt. Pass closes the task (and its parent/goal when they
    /// have nothing left open); fail leaves it in the queue for another try.
    pub fn complete_task(&mut self, id: &str, outcome: Outcome, notes: &str) -> Result<Completion> {
        let task = self.task(id)?;
        let tx = self.conn.transaction()?;
        let open_children: i64 = tx.query_row(
            "SELECT COUNT(*) FROM tasks WHERE parent_id = ?1 AND status NOT IN ('done','cancelled')",
            [id],
            |r| r.get(0),
        )?;
        if open_children > 0 {
            bail!("task {id} still has {open_children} open subtask(s)");
        }
        let now = Utc::now();
        tx.execute(
            "INSERT INTO attempts (task_id, outcome, notes, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![id, outcome.as_str(), notes.trim(), now],
        )?;
        let attempt_number: i64 = tx.query_row("SELECT COUNT(*) FROM attempts WHERE task_id = ?1", [id], |r| r.get(0))?;

        let mut parent_closed = None;
        let mut goal_closed = false;
        match outcome {
            Outcome::Pass => {
                close_task(&tx, id, now)?;
                tx.execute("UPDATE criteria SET met = 1 WHERE task_id = ?1 AND met IS NULL", [id])?;
                if let Some(parent) = &task.parent_id {
                    let open: i64 = tx.query_row(
                        "SELECT COUNT(*) FROM tasks WHERE parent_id = ?1 AND status NOT IN ('done','cancelled')",
                        [parent],
                        |r| r.get(0),
                    )?;
                    if open == 0 {
                        close_task(&tx, parent, now)?;
                        parent_closed = Some(parent.clone());
                    }
                }
                let open: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM tasks WHERE goal_id = ?1 AND status NOT IN ('done','cancelled')",
                    [&task.goal_id],
                    |r| r.get(0),
                )?;
                if open == 0 {
                    tx.execute("UPDATE goals SET status = 'done', updated_at = ?2 WHERE id = ?1", params![
                        task.goal_id,
                        now
                    ])?;
                    goal_closed = true;
                }
            }
            Outcome::Fail => {
                tx.execute("UPDATE tasks SET status = 'todo', updated_at = ?2 WHERE id = ?1", params![id, now])?;
            }
        }
        tx.commit()?;
        // Fast-tracking: a goal done without a failure keeps its plan as a
        // template; a failure counts against the template a goal came from.
        match outcome {
            Outcome::Pass if goal_closed => {
                let _ = self.record_plan_template(&task.goal_id);
            }
            Outcome::Fail => {
                let _ = self.template_failed(&task.goal_id);
            }
            _ => {}
        }
        Ok(Completion { task: self.task(id)?, attempt_number, parent_closed, goal_closed })
    }

    pub fn attempts(&self, task_id: &str) -> Result<Vec<Attempt>> {
        let mut stmt = self
            .conn
            .prepare("SELECT task_id, outcome, notes, created_at FROM attempts WHERE task_id = ?1 ORDER BY id")?;
        let rows = stmt.query_map([task_id], |r| {
            Ok(Attempt {
                task_id: r.get(0)?,
                outcome: parse_col(r, 1)?,
                notes: r.get(2)?,
                created_at: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ---- LLM call log ----

    pub fn record_llm_call(&self, c: &LlmCall<'_>) -> Result<()> {
        self.conn.execute(
            "INSERT INTO llm_calls (purpose, backend, model, ok, error, input_tokens, output_tokens, duration_ms, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                c.purpose,
                c.backend,
                c.model,
                c.ok,
                c.error,
                c.input_tokens.map(|n| n as i64),
                c.output_tokens.map(|n| n as i64),
                c.duration_ms as i64,
                Utc::now()
            ],
        )?;
        Ok(())
    }

    /// `(successes, calls)` over the most recent `last_n` calls for a route.
    pub fn llm_success(&self, purpose: &str, backend: &str, last_n: usize) -> Result<(i64, i64)> {
        Ok(self.conn.query_row(
            "SELECT COALESCE(SUM(ok), 0), COUNT(*) FROM
               (SELECT ok FROM llm_calls WHERE purpose = ?1 AND backend = ?2 ORDER BY id DESC LIMIT ?3)",
            params![purpose, backend, last_n as i64],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    pub fn llm_usage(&self) -> Result<Vec<LlmUsage>> {
        let mut stmt = self.conn.prepare(
            "SELECT purpose, backend, COUNT(*), SUM(ok), COALESCE(SUM(input_tokens),0), COALESCE(SUM(output_tokens),0)
             FROM llm_calls GROUP BY purpose, backend ORDER BY purpose, backend",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(LlmUsage {
                purpose: r.get(0)?,
                backend: r.get(1)?,
                calls: r.get(2)?,
                ok: r.get(3)?,
                input_tokens: r.get(4)?,
                output_tokens: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn unused_id(&self, table: &str) -> Result<String> {
        loop {
            let id = new_id();
            if !id_exists(&self.conn, table, &id)? {
                return Ok(id);
            }
        }
    }
}

fn id_exists(conn: &Connection, table: &str, id: &str) -> Result<bool> {
    Ok(conn.query_row(&format!("SELECT EXISTS (SELECT 1 FROM {table} WHERE id = ?1)"), [id], |r| r.get(0))?)
}

fn close_task(tx: &Transaction<'_>, id: &str, now: DateTime<Utc>) -> Result<()> {
    tx.execute(
        "UPDATE tasks SET status = 'done', completed_at = ?2, updated_at = ?2 WHERE id = ?1",
        params![id, now],
    )?;
    Ok(())
}

pub(crate) fn parse_col<T: std::str::FromStr<Err = anyhow::Error>>(r: &Row<'_>, idx: usize) -> rusqlite::Result<T> {
    let s: String = r.get(idx)?;
    s.parse().map_err(|e: anyhow::Error| {
        rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Text, e.into())
    })
}

fn goal_from_row(r: &Row<'_>) -> rusqlite::Result<Goal> {
    Ok(Goal {
        id: r.get(0)?,
        title: r.get(1)?,
        description: r.get(2)?,
        status: parse_col(r, 3)?,
        created_at: r.get(4)?,
        updated_at: r.get(5)?,
        repo: r.get(6)?,
        languages: r.get::<_, String>(7)?.split(',').filter(|s| !s.is_empty()).map(String::from).collect(),
        planned_by: r.get(8)?,
    })
}

fn task_from_row(r: &Row<'_>) -> rusqlite::Result<Task> {
    Ok(Task {
        id: r.get(0)?,
        goal_id: r.get(1)?,
        parent_id: r.get(2)?,
        title: r.get(3)?,
        description: r.get(4)?,
        status: parse_col(r, 5)?,
        position: r.get(6)?,
        estimate_minutes: r.get(7)?,
        criteria: Vec::new(),
        depends_on: Vec::new(),
        created_at: r.get(8)?,
        updated_at: r.get(9)?,
        completed_at: r.get(10)?,
        started_at: r.get(11)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nt(key: &str, parent: Option<&str>, deps: &[&str]) -> NewTask {
        NewTask {
            key: key.into(),
            parent_key: parent.map(Into::into),
            title: format!("task {key}"),
            description: String::new(),
            depends_on: deps.iter().map(|s| s.to_string()).collect(),
            criteria: vec![format!("{key} works")],
            estimate_minutes: Some(10),
        }
    }

    fn setup() -> (Store, Goal, HashMap<String, String>) {
        let mut s = Store::open_in_memory().unwrap();
        let g = s.create_goal("Ship it", "", &GoalContext::default()).unwrap();
        let tasks =
            s.insert_tasks(&g.id, &[nt("a", None, &[]), nt("a1", Some("a"), &[]), nt("a2", Some("a"), &["a1"]), nt("b", None, &["a"])])
                .unwrap();
        let keys = ["a", "a1", "a2", "b"].iter().map(|k| k.to_string()).zip(tasks.iter().map(|t| t.id.clone())).collect();
        (s, g, keys)
    }

    #[test]
    fn next_respects_hierarchy_and_deps() {
        let (mut s, g, k) = setup();
        let ids = |v: Vec<Task>| v.into_iter().map(|t| t.id).collect::<Vec<_>>();
        assert_eq!(ids(s.next_tasks(None, 10).unwrap()), vec![k["a1"].clone()]);

        s.complete_task(&k["a1"], Outcome::Pass, "").unwrap();
        assert_eq!(ids(s.next_tasks(None, 10).unwrap()), vec![k["a2"].clone()]);

        let c = s.complete_task(&k["a2"], Outcome::Pass, "").unwrap();
        assert_eq!(c.parent_closed.as_deref(), Some(k["a"].as_str()));
        assert!(!c.goal_closed);
        assert_eq!(ids(s.next_tasks(None, 10).unwrap()), vec![k["b"].clone()]);

        let c = s.complete_task(&k["b"], Outcome::Pass, "").unwrap();
        assert!(c.goal_closed);
        assert_eq!(s.goal(&g.id).unwrap().status, GoalStatus::Done);
        assert!(s.next_tasks(None, 10).unwrap().is_empty());
    }

    #[test]
    fn fail_keeps_task_queued_and_counts_attempts() {
        let (mut s, _, k) = setup();
        let c = s.complete_task(&k["a1"], Outcome::Fail, "flaky").unwrap();
        assert_eq!(c.attempt_number, 1);
        assert_eq!(c.task.status, TaskStatus::Todo);
        let c = s.complete_task(&k["a1"], Outcome::Pass, "").unwrap();
        assert_eq!(c.attempt_number, 2);
        assert_eq!(c.task.criteria[0].met, Some(true));
        assert_eq!(s.attempts(&k["a1"]).unwrap().len(), 2);
    }

    #[test]
    fn blocked_and_in_progress_ordering() {
        let mut s = Store::open_in_memory().unwrap();
        let g = s.create_goal("g", "", &GoalContext::default()).unwrap();
        let t = s.insert_tasks(&g.id, &[nt("x", None, &[]), nt("y", None, &[]), nt("z", None, &[])]).unwrap();
        s.set_task_status(&t[0].id, TaskStatus::Blocked).unwrap();
        s.set_task_status(&t[2].id, TaskStatus::InProgress).unwrap();
        let next: Vec<_> = s.next_tasks(Some(&g.id), 10).unwrap().into_iter().map(|t| t.id).collect();
        assert_eq!(next, vec![t[2].id.clone(), t[1].id.clone()]);
    }

    #[test]
    fn cannot_complete_parent_with_open_children() {
        let (mut s, _, k) = setup();
        assert!(s.complete_task(&k["a"], Outcome::Pass, "").is_err());
    }

    #[test]
    fn replan_keeps_closed_work() {
        let (mut s, g, k) = setup();
        s.complete_task(&k["a1"], Outcome::Pass, "").unwrap();
        s.delete_open_tasks(&g.id).unwrap();
        let left: Vec<_> = s.tasks_for_goal(&g.id).unwrap().into_iter().map(|t| t.id).collect();
        // a1 is done; its parent a stays because it has a closed child.
        assert_eq!(left, vec![k["a"].clone(), k["a1"].clone()]);
    }

    #[test]
    fn llm_call_stats() {
        let s = Store::open_in_memory().unwrap();
        for ok in [true, false, true] {
            s.record_llm_call(&LlmCall {
                purpose: "plan",
                backend: "local",
                model: "m",
                ok,
                error: None,
                input_tokens: Some(10),
                output_tokens: Some(5),
                duration_ms: 1,
            })
            .unwrap();
        }
        assert_eq!(s.llm_success("plan", "local", 2).unwrap(), (1, 2));
        assert_eq!(s.llm_usage().unwrap()[0].input_tokens, 30);
    }

    #[test]
    fn open_reads_under_concurrent_write_lock_without_busy_failure() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("commonshell.db");
        {
            let mut s = Store::open(&path).unwrap();
            s.create_goal("persisted", "", &GoalContext::default()).unwrap();
        }
        // Hold an active write transaction on one connection (as startup sync does).
        let writer = Connection::open(&path).unwrap();
        writer.execute_batch("BEGIN IMMEDIATE;").unwrap();
        // A second Store::open + read must succeed via WAL snapshot without acquiring a write lock.
        let reader = Store::open(&path).unwrap();
        let goals = reader.goals(true).unwrap();
        assert_eq!(goals.len(), 1);
        assert_eq!(goals[0].title, "persisted");
        writer.execute_batch("ROLLBACK;").unwrap();
    }
}
