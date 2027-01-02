//! What a Commonshell agent session does, picked at run time. Each feature is
//! `CS_AGENT_<NAME>=on|off` in the memory `.env` (all on by default except the
//! memory graph, which needs Docker and LLM keys, and automatic team sharing,
//! which can't be undone), and the
//! process environment overrides the file, so one launch can differ:
//! `CS_AGENT_RECALL=off cs ...`.
//!
//! Every feature is checked where it runs (the hooks, the MCP server, the
//! graph client), each time it runs, so a change applies to sessions that are
//! already open: hooks and tool calls from their next use, tool lists and the
//! session note from the next session.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Result, bail};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feature {
    /// Learnings recalled for the project when a session starts.
    Recall,
    /// Learnings recalled for the task with each prompt (only what is new after the first).
    PromptRecall,
    /// What worked and what failed, summarised when a session ends.
    Writeback,
    /// The memory graph (Graphiti in Docker, with LLM and embedding keys).
    /// Off by default: memory uses local search over the ledger, and Docker
    /// is never started.
    MemoryGraph,
    /// The `memory_record` and `memory_search` tools.
    MemoryTools,
    /// The team library tools (`library_search`, `library_read`, `library_list`).
    Library,
    /// Goals and tasks (`create_goal`, `get_next_task`, ...) and patterns.
    Goals,
    /// Web tests in the microbrowser (`run_web_test` and the session note), and
    /// browsers paired through the Commonshell extension (`remote_browser`).
    WebTests,
    /// Claude Code settings that cut tokens in every Claude tab: a cache that
    /// survives breaks, earlier compaction, a short skill list, long command
    /// output kept in a file (`stack::TOKEN_SETTINGS`).
    SaveTokens,
    /// What is learned on a project goes to the team without being asked;
    /// personal tasks stay (see `share`). Off by default: it sends old
    /// learnings too, and what is shared can't be taken back.
    AutoShare,
}

impl Feature {
    pub const ALL: [Feature; 10] = [
        Feature::Recall,
        Feature::PromptRecall,
        Feature::Writeback,
        Feature::MemoryGraph,
        Feature::MemoryTools,
        Feature::Library,
        Feature::Goals,
        Feature::WebTests,
        Feature::SaveTokens,
        Feature::AutoShare,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Feature::Recall => "recall",
            Feature::PromptRecall => "prompt_recall",
            Feature::Writeback => "writeback",
            Feature::MemoryGraph => "memory_graph",
            Feature::MemoryTools => "memory_tools",
            Feature::Library => "library",
            Feature::Goals => "goals",
            Feature::WebTests => "web_tests",
            Feature::SaveTokens => "save_tokens",
            Feature::AutoShare => "auto_share",
        }
    }

    pub fn describe(self) -> &'static str {
        match self {
            Feature::Recall => "Recall learnings for the project when a session starts",
            Feature::PromptRecall => "Recall learnings for the task with each prompt",
            Feature::Writeback => "Record what worked and what failed as work finishes (summarised with your Claude login)",
            Feature::MemoryGraph => {
                "Also send learnings to the memory graph (Docker and LLM keys); off keeps search local"
            }
            Feature::MemoryTools => "Let Claude record and search learnings (memory tools)",
            Feature::Library => "Let Claude search and read the team library",
            Feature::Goals => "Goals, tasks and patterns tools",
            Feature::WebTests => "Web tests in the microbrowser",
            Feature::SaveTokens => {
                "Save tokens in every Claude tab: keep the cache warm across breaks, compact long conversations early, shorten the skill list"
            }
            Feature::AutoShare => {
                "Share everything learned on projects with your team, old learnings included; it can't be taken back. Off: only what you choose to share goes"
            }
        }
    }

    /// The `.env` key, e.g. `CS_AGENT_PROMPT_RECALL`.
    pub fn key(self) -> String {
        format!("CS_AGENT_{}", self.name().to_ascii_uppercase())
    }

    pub fn parse(s: &str) -> Result<Self> {
        let s = s.trim().to_ascii_lowercase().replace('-', "_");
        match Feature::ALL.into_iter().find(|f| f.name() == s) {
            Some(f) => Ok(f),
            None => bail!(
                "unknown agent feature `{s}` (one of: {})",
                Feature::ALL.map(Feature::name).join(", ")
            ),
        }
    }

    /// Which feature an MCP tool belongs to.
    pub fn of_tool(tool: &str) -> Option<Self> {
        match tool {
            "memory_record" | "memory_search" | "memory_delete" | "prior_work" => Some(Feature::MemoryTools),
            "library_search" | "library_read" | "library_list" => Some(Feature::Library),
            "run_web_test" | "exec_step" | "exec_test" | "exec_js" | "page_snapshot" | "page_find" | "page_screenshot"
            | "side_read" | "side_add_step" | "side_update_step" | "side_remove_step" | "remote_browser" => Some(Feature::WebTests),
            "create_goal" | "plan_goal" | "list_goals" | "get_next_task" | "get_task"
            | "set_task_status" | "complete_task" | "add_pattern" | "search_patterns" => {
                Some(Feature::Goals)
            }
            _ => None,
        }
    }
}

/// Which features are on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Features {
    off: u16,
}

impl Default for Features {
    /// Everything on but the memory graph and automatic team sharing.
    fn default() -> Self {
        Self {
            off: bit(Feature::MemoryGraph) | bit(Feature::AutoShare),
        }
    }
}

fn bit(f: Feature) -> u16 {
    1 << f as u16
}

/// `on`/`off` and the usual spellings; anything else is ignored (the default stays).
fn parse_switch(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "on" | "1" | "true" | "yes" => Some(true),
        "off" | "0" | "false" | "no" => Some(false),
        _ => None,
    }
}

impl Features {
    pub fn from_vars(vars: &HashMap<String, String>) -> Self {
        let mut f = Self::default();
        for feature in Feature::ALL {
            if let Some(on) = vars.get(&feature.key()).and_then(|v| parse_switch(v)) {
                f.set(feature, on);
            }
        }
        f
    }

    pub fn on(self, f: Feature) -> bool {
        self.off & bit(f) == 0
    }

    pub fn set(&mut self, f: Feature, on: bool) {
        if on {
            self.off &= !bit(f);
        } else {
            self.off |= bit(f);
        }
    }

    /// Whether the MCP tool `name` may be listed and called (tools that
    /// belong to no feature always may).
    pub fn tool_on(self, name: &str) -> bool {
        Feature::of_tool(name).is_none_or(|f| self.on(f))
    }

    /// `[{name, key, description, on}]`, for the CLI and the Settings card.
    pub fn to_json(self) -> Value {
        Feature::ALL
            .map(|f| {
                json!({"name": f.name(), "key": f.key(), "description": f.describe(), "on": self.on(f)})
            })
            .into_iter()
            .collect()
    }
}

/// Save features to the `.env` file (other lines are kept). A feature also
/// set in the process environment keeps that value in this process.
pub fn save(env_file: &Path, changes: &[(Feature, bool)]) -> Result<()> {
    // Start from the template, as the stack would, so its settings and notes
    // are kept: an empty write makes the folder and an owner-only file first.
    if !env_file.exists() {
        crate::config::write_env_keys(env_file, &[])?;
        std::fs::write(env_file, crate::stack::ENV_EXAMPLE)?;
    }
    let updates: Vec<(String, String)> = changes
        .iter()
        .map(|(f, on)| (f.key(), if *on { "on" } else { "off" }.to_string()))
        .collect();
    crate::config::write_env_keys(env_file, &updates)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_by_default_but_the_graph_and_team_sharing_and_switchable_by_key() {
        let f = Features::from_vars(&HashMap::new());
        assert!(
            Feature::ALL
                .iter()
                .all(|x| f.on(*x) == !matches!(x, Feature::MemoryGraph | Feature::AutoShare))
        );
        let graph = HashMap::from([("CS_AGENT_MEMORY_GRAPH".to_string(), "on".to_string())]);
        assert!(Features::from_vars(&graph).on(Feature::MemoryGraph));
        let share = HashMap::from([("CS_AGENT_AUTO_SHARE".to_string(), "on".to_string())]);
        assert!(Features::from_vars(&share).on(Feature::AutoShare), "a choice already made is kept");

        let vars = HashMap::from([
            ("CS_AGENT_PROMPT_RECALL".to_string(), "off".to_string()),
            ("CS_AGENT_LIBRARY".to_string(), " No ".to_string()),
            ("CS_AGENT_GOALS".to_string(), "maybe".to_string()),
        ]);
        let f = Features::from_vars(&vars);
        assert!(!f.on(Feature::PromptRecall) && !f.on(Feature::Library));
        assert!(f.on(Feature::Recall) && f.on(Feature::Goals));
        assert!(!f.tool_on("library_read") && f.tool_on("get_next_task") && f.tool_on("other"));

        // Search is local: it works with the graph off.
        let f = Features::default();
        assert!(f.tool_on("memory_record") && f.tool_on("memory_search"));
    }

    #[test]
    fn names_round_trip() {
        for f in Feature::ALL {
            assert_eq!(Feature::parse(f.name()).unwrap(), f);
        }
        assert_eq!(Feature::parse("Web-Tests").unwrap(), Feature::WebTests);
        assert!(Feature::parse("nope").is_err());
    }

    #[test]
    fn saving_keeps_other_lines() {
        let dir = tempfile::tempdir().unwrap();
        let env = dir.path().join(".env");
        std::fs::write(&env, "# keys\nLLM_MODEL=x\nCS_AGENT_RECALL=off\n").unwrap();
        save(&env, &[(Feature::Recall, true), (Feature::Goals, false)]).unwrap();
        let vars = crate::config::read_env_file(&env).unwrap();
        assert_eq!(vars["LLM_MODEL"], "x");
        let f = Features::from_vars(&vars);
        assert!(f.on(Feature::Recall) && !f.on(Feature::Goals));
        assert!(
            std::fs::read_to_string(&env)
                .unwrap()
                .starts_with("# keys\n")
        );
    }
}
