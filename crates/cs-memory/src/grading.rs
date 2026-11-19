//! Grades for learnings, from signals the hooks see (no LLM; the summariser
//! never grades its own output). See [`crate::trust`] for what they add up to.
//!
//! - The next prompt asks for a fresh check, or says the answer was wrong:
//!   research served in the turn before is graded `wrong`.
//! - A lookup stopped or offered is made again: `partial` (see
//!   [`crate::research::mark_searched_again`]).
//! - A test or build passed in the turn: research and procedures served in
//!   that turn are graded `correct`.
//! - Guidance served in a turn the user didn't redirect, or guidance the user
//!   says again: `correct` (it is "unconfirmed" until then).

use anyhow::Result;
use serde_json::Value;

use crate::learnlog::{self, Body, Grade, Learning};
use crate::{Kind, Ledger};

/// A prompt that says the last answer was wrong or missed the point.
const REDIRECT: &[&str] = &[
    "that's wrong",
    "that is wrong",
    "that's incorrect",
    "that is incorrect",
    "that's not right",
    "not what i asked",
    "not what i meant",
    "that's outdated",
    "that is outdated",
    "out of date",
    "wrong answer",
    "you're wrong",
    "that didn't work",
    "that doesn't work",
    "no, ",
    "no. ",
    "undo that",
];

/// Why a prompt redirects the last turn, if it does.
pub fn redirect(prompt: &str) -> Option<String> {
    let p = format!("{} ", prompt.to_lowercase().replace('’', "'").trim());
    if crate::research::asks_fresh(&p) {
        return Some("the user asked for a fresh check".into());
    }
    REDIRECT
        .iter()
        .find(|w| p.contains(*w))
        .map(|_| format!("the user said: \"{}\"", prompt.trim().chars().take(80).collect::<String>()))
}

/// What a learning is, for grading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    Research,
    Guidance,
    Procedure,
    Other,
}

fn what(l: &Learning) -> What {
    match l {
        Learning::Research(_) => What::Research,
        Learning::Episode(e) if e.text.starts_with(crate::guidance::PREFIX) => What::Guidance,
        Learning::Episode(e) if e.kind == Kind::Procedure => What::Procedure,
        Learning::Episode(_) => What::Other,
    }
}

/// Learnings served to a session since `since` (RFC 3339), each once, with
/// what they are and whether they were graded since.
pub fn served_since(ledger: &Ledger, session: &str, since: &str) -> Result<Vec<(String, What, Vec<Grade>)>> {
    let mut stmt = ledger.conn().prepare(
        "SELECT json FROM events WHERE type IN ('served', 'graded') AND at >= ?1 AND json LIKE '%' || ?2 || '%' ORDER BY at, id",
    )?;
    let rows: Vec<String> = stmt.query_map([since, session], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    let mut out: Vec<(String, What, Vec<Grade>)> = Vec::new();
    for json in rows {
        let Ok(e) = serde_json::from_str::<learnlog::Event>(&json) else { continue };
        match &e.body {
            Body::Served { learning, session: Some(s), .. } if s == session => {
                if out.iter().any(|(l, _, _)| l == learning) {
                    continue;
                }
                let kind = learnlog::for_learning(ledger, learning)?
                    .into_iter()
                    .find_map(|ev| match ev.body {
                        Body::Learned { learning } => Some(what(&learning)),
                        _ => None,
                    })
                    .unwrap_or(What::Other);
                out.push((learning.clone(), kind, Vec::new()));
            }
            Body::Graded { learning, grade, session: Some(s), .. } if s == session => {
                if let Some(x) = out.iter_mut().find(|(l, _, _)| l == learning) {
                    x.2.push(*grade);
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// A new prompt arrived: grade what the turn before it (since `prev_at`) served.
/// Returns the grades given.
pub fn on_prompt(ledger: &Ledger, session: &str, prompt: &str, prev_at: &str) -> Result<Vec<(String, Grade)>> {
    let why = redirect(prompt);
    let mut given = Vec::new();
    for (learning, kind, grades) in served_since(ledger, session, prev_at)? {
        let g = match (kind, &why) {
            (What::Research, Some(_)) if !grades.contains(&Grade::Wrong) => Grade::Wrong,
            (What::Guidance, None) if grades.is_empty() => Grade::Correct,
            _ => continue,
        };
        let signal = match g {
            Grade::Wrong => why.clone().unwrap_or_default(),
            _ => "applied with no redirect".into(),
        };
        crate::research::grade(ledger, &learning, g, &signal, Some(session))?;
        given.push((learning, g));
    }
    Ok(given)
}

/// A turn ended: if a test or build passed in it (`turn` is its transcript
/// lines), research and procedures it served are graded `correct`, unless
/// they were already graded in the turn.
pub fn on_turn_end(ledger: &Ledger, session: &str, since: &str, turn: &str) -> Result<Vec<String>> {
    let passed = crate::procedure::passed_checks(turn);
    let Some(check) = passed.last() else {
        return Ok(Vec::new());
    };
    let signal = format!("`{}` passed", check.chars().take(80).collect::<String>());
    let mut given = Vec::new();
    for (learning, kind, grades) in served_since(ledger, session, since)? {
        if matches!(kind, What::Research | What::Procedure) && grades.is_empty() {
            crate::research::grade(ledger, &learning, Grade::Correct, &signal, Some(session))?;
            given.push(learning);
        }
    }
    Ok(given)
}

/// The lines of a transcript since its last typed prompt (the turn that just ended).
pub fn last_turn(jsonl: &str) -> String {
    let lines: Vec<&str> = jsonl.lines().collect();
    let start = lines
        .iter()
        .rposition(|l| serde_json::from_str::<Value>(l).ok().is_some_and(|v| crate::procedure::is_typed_prompt(&v)))
        .unwrap_or(0);
    lines[start..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::Origin;
    use crate::{Episode, Space};
    use serde_json::json;

    #[test]
    fn hook_signals_grade_what_was_served() {
        let dir = tempfile::tempdir().unwrap();
        let l = Ledger::open(&dir.path().join("l.db")).unwrap();
        let r = crate::research::Research {
            id: "s0:1".into(),
            session: "s0".into(),
            project: None,
            question: "q".into(),
            queries: vec![],
            sources: vec![],
            conclusion: "an answer".into(),
            created_at: "2026-11-12T00:00:00Z".into(),
            fetched_at: None,
            learning: String::new(),
        };
        let research = learnlog::append(&l, learnlog::Scope::Project, Body::Learned { learning: Learning::Research(r) }).unwrap().id;
        let g = Episode::new("me", Space::Private, Kind::Decision, None, "User guidance: Always use pnpm instead of npm.");
        l.insert(&g, Origin::Local, None).unwrap();
        let guidance = learnlog::learning_of_episode(&l, &g.uuid).unwrap().unwrap();
        let t0 = "2000-01-01T00:00:00Z";
        crate::research::record_use(&l, &research, Some("s"), "q", "answer").unwrap();
        learnlog::append(&l, learnlog::Scope::Project, Body::Served { learning: guidance.clone(), session: Some("s".into()), mode: "recall".into(), query: None }).unwrap();
        // Another session's servings don't count.
        crate::research::record_use(&l, &research, Some("other"), "q", "answer").unwrap();

        // A test passed in the turn: the research is graded correct (guidance isn't graded by tests).
        let turn = [
            json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "1", "name": "Bash", "input": {"command": "cargo test"}}]}}).to_string(),
            json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "1", "is_error": false, "content": "ok"}]}}).to_string(),
        ]
        .join("\n");
        assert_eq!(on_turn_end(&l, "s", t0, &turn).unwrap(), vec![research.clone()]);
        // A next prompt with no redirect confirms the guidance; the research was graded already.
        assert_eq!(on_prompt(&l, "s", "now add a README", t0).unwrap(), vec![(guidance.clone(), Grade::Correct)]);
        // "Do a fresh check": the research served is graded wrong, and drops to L0.
        let given = on_prompt(&l, "s", "Hmm, do a fresh check on that please", t0).unwrap();
        assert_eq!(given, vec![(research.clone(), Grade::Wrong)]);
        let st = learnlog::states(&l).unwrap();
        assert_eq!(st[&research].level(chrono::Utc::now()), 0);
        assert!(st[&research].grades.last().unwrap().2.contains("fresh check"));
        assert!(redirect("That's not what I asked for.").is_some() && redirect("Run the tests.").is_none());
    }

    #[test]
    fn the_last_turn_starts_at_the_last_typed_prompt() {
        let t = [
            json!({"type": "user", "message": {"content": "first"}}).to_string(),
            json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "a"}]}}).to_string(),
            json!({"type": "user", "message": {"content": "second"}}).to_string(),
            json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "x", "content": "r"}]}}).to_string(),
        ];
        assert!(last_turn(&t.join("\n")).starts_with(&t[2]));
    }
}
