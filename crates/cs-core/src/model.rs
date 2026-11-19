//! Domain types: goals -> tasks -> subtasks.

use chrono::{DateTime, Utc};
use rand::RngExt;
use serde::{Deserialize, Serialize};

/// Alphabet for short ids: lowercase, no 0/1/i/l/o so ids are easy to type.
const ID_ALPHABET: &[u8] = b"23456789abcdefghjkmnpqrstuvwxyz";
pub const ID_LEN: usize = 6;

/// Short random id like `k3x9qa`. Uniqueness is checked by the store on insert.
pub fn new_id() -> String {
    let mut rng = rand::rng();
    (0..ID_LEN)
        .map(|_| ID_ALPHABET[rng.random_range(0..ID_ALPHABET.len())] as char)
        .collect()
}

macro_rules! str_enum {
    ($name:ident { $($variant:ident => $s:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($variant),+ }

        impl $name {
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $s),+ }
            }
        }

        impl std::str::FromStr for $name {
            type Err = anyhow::Error;
            fn from_str(s: &str) -> anyhow::Result<Self> {
                match s {
                    $($s => Ok(Self::$variant),)+
                    _ => anyhow::bail!(concat!("invalid ", stringify!($name), ": {}"), s),
                }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}
pub(crate) use str_enum;

str_enum!(GoalStatus {
    Open => "open",
    Planned => "planned",
    Done => "done",
    Archived => "archived",
});

str_enum!(TaskStatus {
    Todo => "todo",
    InProgress => "in_progress",
    Blocked => "blocked",
    Done => "done",
    Cancelled => "cancelled",
});

str_enum!(Outcome {
    Pass => "pass",
    Fail => "fail",
});

impl TaskStatus {
    /// Done or cancelled: counts as satisfied for dependencies and parents.
    pub fn is_closed(self) -> bool {
        matches!(self, Self::Done | Self::Cancelled)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Goal {
    pub id: String,
    pub title: String,
    pub description: String,
    pub status: GoalStatus,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// Repository the goal was created in, if any.
    pub repo: Option<String>,
    /// Languages detected in that repository, e.g. "rust".
    pub languages: Vec<String>,
    /// Backend ("local"/"claude") that produced the current plan.
    pub planned_by: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Criterion {
    pub text: String,
    /// `None` until the task is completed or explicitly checked.
    pub met: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    pub goal_id: String,
    /// Set for subtasks. Only one level of nesting is allowed.
    pub parent_id: Option<String>,
    pub title: String,
    pub description: String,
    pub status: TaskStatus,
    /// Order within the goal (parents precede their subtasks).
    pub position: i64,
    pub estimate_minutes: Option<i64>,
    pub criteria: Vec<Criterion>,
    /// Ids of tasks that must be closed first.
    pub depends_on: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
    /// First time the task was marked in progress.
    pub started_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Attempt {
    pub task_id: String,
    pub outcome: Outcome,
    pub notes: String,
    pub created_at: DateTime<Utc>,
}
