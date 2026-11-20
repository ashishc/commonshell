//! Memory at the moment it is needed, not only when a prompt arrives.
//!
//! - A tool call failed (`PostToolUseFailure`): the stored failures that
//!   explain the error are handed to the agent right away, so it doesn't try
//!   variant after variant (one agent hit the same refusal 16 times while the
//!   fix was in memory). Matched on the error text: on real transcripts the
//!   right lesson came up for 41 of 49 such failures and for none of 79 others.
//! - A subagent starts (`SubagentStart`): it gets the learnings for the task
//!   the session is on, since subagents never see a prompt or a session start.
//!
//! Each hint is logged as served (`failure-hint`). The same failure coming back
//! after its hint is logged as `failure-repeat`; a turn that ends with no
//! repeat grades the hint `correct`. That is the outcome signal: whether what
//! memory said stopped the failure.

use anyhow::Result;
use serde_json::Value;

use crate::hooks::HookInput;
use crate::learnlog::{self, Body, Grade, Scope};
use crate::{Config, Feature, Ledger, recall, search};

const HINT: &str = "failure-hint";
const REPEAT: &str = "failure-repeat";
/// Learnings offered for one failure.
const MAX_HINTS: usize = 2;
/// Characters of the error matched against memory (its opening says what failed).
const ERROR_CHARS: usize = 300;
const LINE: usize = 700;

/// The part of an error message that says what went wrong: its first lines,
/// without the shell's "Exit code N" line.
pub fn error_gist(error: &str) -> String {
    let mut out = String::new();
    for line in error.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("Exit code")) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(line);
        if out.chars().count() >= ERROR_CHARS {
            break;
        }
    }
    out.chars().take(ERROR_CHARS).collect()
}

/// `PostToolUseFailure`: the stored lessons about this error, as context for the agent.
pub fn on_failure(cfg: &Config, ledger: &Ledger, input: &HookInput, raw: &Value) -> Result<Option<String>> {
    if !cfg.features.on(Feature::Recall) || raw["is_interrupt"].as_bool() == Some(true) {
        return Ok(None);
    }
    let gist = error_gist(raw["error"].as_str().unwrap_or_default());
    if gist.chars().count() < 12 {
        return Ok(None);
    }
    let project = input.project();
    let sid = input.session_id.as_str();
    let hits = search::known_failures(ledger, &gist, Some(&project), MAX_HINTS)?;
    if hits.is_empty() {
        return Ok(None);
    }
    let mut lines = Vec::new();
    let mut again = false;
    for h in &hits {
        let learning = match learnlog::learning_of_episode(ledger, &h.episode.uuid)? {
            Some(l) => l,
            None => learnlog::learned_episode(ledger, &h.episode)?,
        };
        let repeat = !sid.is_empty() && served_in_session(ledger, &learning, sid, HINT, None)?;
        again |= repeat;
        learnlog::append(
            ledger,
            Scope::Project,
            Body::Served {
                learning,
                session: (!sid.is_empty()).then(|| sid.to_string()),
                mode: if repeat { REPEAT } else { HINT }.into(),
                query: Some(gist.clone()),
            },
        )?;
        let kind = format!("{:?}", h.episode.kind).to_lowercase();
        lines.push(format!("- [{kind}] {}", recall::clip(&h.episode.full_text(), LINE)));
    }
    crate::knowledge::record_uses(ledger, &hits.iter().map(|h| h.episode.uuid.clone()).collect::<Vec<_>>(), HINT)?;
    crate::hooks::log(cfg, &format!("{HINT} {sid} project {project}: {} learning(s){}", hits.len(), if again { ", repeat" } else { "" }));
    let mut text = format!("Commonshell's learning memory has seen this failure before:\n{}", lines.join("\n"));
    if again {
        text.push_str(
            "\nThis is the same failure again after that hint. Do what it says instead of trying another variant of the same call.",
        );
    }
    Ok(Some(text))
}

/// Whether `session` was served `learning` in `mode` (since `since`, if given).
fn served_in_session(ledger: &Ledger, learning: &str, session: &str, mode: &str, since: Option<&str>) -> Result<bool> {
    let n: i64 = ledger.conn().query_row(
        "SELECT COUNT(*) FROM events WHERE type = 'served' AND learning = ?1
           AND json_extract(json, '$.body.session') = ?2 AND json_extract(json, '$.body.mode') = ?3 AND at >= ?4",
        rusqlite::params![learning, session, mode, since.unwrap_or("")],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

/// A turn ended: failure hints it gave whose failure didn't come back are
/// graded `correct` (once per session). Returns the learnings graded.
pub fn grade_hints(ledger: &Ledger, session: &str, since: &str) -> Result<Vec<String>> {
    let mut stmt = ledger.conn().prepare(
        "SELECT DISTINCT learning FROM events WHERE type = 'served' AND at >= ?1
           AND json_extract(json, '$.body.session') = ?2 AND json_extract(json, '$.body.mode') = ?3",
    )?;
    let hinted: Vec<String> =
        stmt.query_map(rusqlite::params![since, session, HINT], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    let mut graded = Vec::new();
    for l in hinted {
        if served_in_session(ledger, &l, session, REPEAT, Some(since))? || graded_in_session(ledger, &l, session)? {
            continue;
        }
        crate::research::grade(ledger, &l, Grade::Correct, "the failure didn't come back after the hint", Some(session))?;
        graded.push(l);
    }
    Ok(graded)
}

fn graded_in_session(ledger: &Ledger, learning: &str, session: &str) -> Result<bool> {
    let n: i64 = ledger.conn().query_row(
        "SELECT COUNT(*) FROM events WHERE type = 'graded' AND learning = ?1 AND json_extract(json, '$.body.session') = ?2",
        rusqlite::params![learning, session],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

/// `SubagentStart`: the learnings for what the session is working on (its
/// user's last prompt), so a subagent knows what the session knows.
pub fn on_subagent_start(cfg: &Config, ledger: &Ledger, input: &HookInput, agent_type: &str) -> Result<Option<String>> {
    if !cfg.features.on(Feature::Recall) {
        return Ok(None);
    }
    let project = input.project();
    let sid = input.session_id.as_str();
    let task = crate::hooks::last_prompt(cfg, sid).map(|p| crate::guidance::typed(&p)).filter(|p| !p.is_empty());
    let (query, scope) = match &task {
        Some(t) => (format!("{project}: {t}"), "task"),
        None => (format!("{project}: how to build, test and work in this project; what worked and what failed"), "session"),
    };
    let d = recall::digest_for(cfg, ledger, &project, &query, scope, &[], (!sid.is_empty()).then_some(sid))?;
    crate::hooks::log(cfg, &format!("recall subagent {sid} ({agent_type}) project {project}: {} learning(s)", d.shown.len()));
    Ok((!d.text.is_empty()).then_some(d.text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::Origin;
    use crate::{Episode, Kind, Space};

    fn setup() -> (tempfile::TempDir, Config, Ledger) {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Config::from_vars(dir.path().into(), dir.path().join(".env"), &Default::default());
        let l = Ledger::open(&cfg.ledger_path()).unwrap();
        (dir, cfg, l)
    }

    fn add(l: &Ledger, kind: Kind, text: &str, instead: Option<&str>) -> Episode {
        let mut e = Episode::new("me", Space::Private, kind, Some("app".into()), text);
        e.instead = instead.map(String::from);
        l.insert(&e, Origin::Local, None).unwrap();
        e
    }

    fn failure(error: &str) -> (HookInput, Value) {
        let input = HookInput { session_id: "s1".into(), cwd: Some("/x/app".into()), ..Default::default() };
        (input, serde_json::json!({"tool_name": "Bash", "error": error, "is_interrupt": false}))
    }

    #[test]
    fn the_gist_skips_the_exit_code_line() {
        assert_eq!(error_gist("Exit code 1\n\nfatal: not a git repository\n"), "fatal: not a git repository");
    }

    #[test]
    fn a_known_failure_is_hinted_and_a_repeat_is_called_out() {
        let (_d, cfg, l) = setup();
        add(
            &l,
            Kind::Failed,
            "In an isolated worktree agent, a compound Bash command that ran git alongside other commands was refused: \
\"this command is too complex to verify that it stays inside the worktree\".",
            Some("Run the git command as its own simple Bash call, then the rest separately."),
        );
        add(&l, Kind::Worked, "The phone header text is readable in dark mode now.", None);
        let (input, raw) = failure(
            "Exit code 1\nThis agent is isolated in the worktree /repo/.claude/worktrees/agent-1, but this command is too complex \
to verify that it stays inside the worktree. Refusing to run it.",
        );
        let first = on_failure(&cfg, &l, &input, &raw).unwrap().expect("a hint");
        assert!(first.contains("Run the git command as its own simple Bash call") && !first.contains("dark mode"), "{first}");
        assert!(!first.contains("same failure again"));
        let second = on_failure(&cfg, &l, &input, &raw).unwrap().unwrap();
        assert!(second.contains("same failure again"), "{second}");
        // A repeat in the turn: the hint isn't graded correct.
        assert!(grade_hints(&l, "s1", "").unwrap().is_empty());
    }

    #[test]
    fn a_hint_whose_failure_does_not_return_is_graded_correct() {
        let (_d, cfg, l) = setup();
        add(
            &l,
            Kind::Failed,
            "`gh pr view` run outside any git repo fails with \"failed to run git: fatal: not a git repository\".",
            Some("cd into the repository first, or pass -R owner/repo."),
        );
        let (input, raw) = failure("Exit code 1\nfailed to run git: fatal: not a git repository (or any of the parent directories): .git");
        assert!(on_failure(&cfg, &l, &input, &raw).unwrap().is_some());
        assert_eq!(grade_hints(&l, "s1", "").unwrap().len(), 1);
        // Once per session.
        assert!(grade_hints(&l, "s1", "").unwrap().is_empty());
    }

    #[test]
    fn an_unknown_error_gets_no_hint() {
        let (_d, cfg, l) = setup();
        add(&l, Kind::Failed, "`gh pr view` outside any git repo fails: fatal: not a git repository.", None);
        let (input, raw) = failure("Exit code 2\nerror[E0308]: mismatched types: expected `u32`, found `String`");
        assert!(on_failure(&cfg, &l, &input, &raw).unwrap().is_none());
    }

    #[test]
    fn a_subagent_gets_the_learnings_for_the_sessions_task() {
        let (_d, cfg, l) = setup();
        add(&l, Kind::Environment, "Deploy the phone web app with `wrangler pages deploy dist-pwa --project-name app`.", None);
        add(&l, Kind::Worked, "Kiro tabs keep their conversation across restarts with --resume-id.", None);
        let input = HookInput { session_id: "s9".into(), cwd: Some("/x/app".into()), ..Default::default() };
        crate::hooks::save_prompt(&cfg, "s9", "deploy the phone web app again");
        let text = on_subagent_start(&cfg, &l, &input, "general-purpose").unwrap().expect("a digest");
        assert!(text.contains("wrangler pages deploy") && !text.contains("--resume-id"), "{text}");
    }
}
