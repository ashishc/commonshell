//! How the user wants things done, kept so the next similar task follows it.
//! No LLM: a prompt's rule-like sentences ("always…", "never…", "use X instead
//! of Y", "from now on…") are stored as private decisions for the project, and
//! recall hands them to later sessions. One-off instructions ("don't run
//! anything", "just this once") are left out. Agents also record corrections
//! these rules can't spot themselves (see `stack::agent_note`).

use anyhow::Result;

use crate::{Config, Episode, Kind, Ledger, Reason, Space, writeback};

/// What a stored guidance learning starts with (recall lists these first).
pub const PREFIX: &str = "User guidance: ";
/// Guidance at least this alike to one already kept isn't stored again.
const SAME_GUIDANCE: f32 = 0.9;
const MIN_WORDS: usize = 4;
const MAX_WORDS: usize = 60;

/// Words that make a sentence a standing rule on their own.
const LASTING: &[&str] = &[
    "always",
    "never",
    "from now on",
    "going forward",
    "in future",
    "in the future",
    "every time",
    "whenever",
    "instead of",
    "rather than",
    "i prefer",
    "we prefer",
    "prefer to",
    "stop using",
    "remember to",
    "remember that",
    "by default",
];
/// Words that make a sentence a rule when it is long enough to say what to do.
const DIRECTIVE: &[&str] = &[
    "don't",
    "dont",
    "do not",
    "avoid",
    "make sure",
    "must",
    "should",
    "please use",
    "use only",
    "only use",
];
/// One-off instructions: about this task, not how to work.
const ONE_OFF: &[&str] = &[
    "this time",
    "for now",
    "right now",
    "just this once",
    "for this task",
    "in this answer",
    "answer briefly",
    "one or two sentences",
];

/// Actions guidance can never permit: these always need the user's say-so.
const DESTRUCTIVE: &[&str] = &[
    "rm -rf", "rm -r", "force push", "force-push", "push --force", "push -f", "reset --hard", "git clean", "drop table",
    "drop database", "truncate", "delete", "deleting", "wipe", "overwrite", "remove all", "rewrite history",
];
/// Words that turn a destructive action into a permission ("you can delete…").
const PERMITS: &[&str] = &[
    "without asking", "no need to ask", "don't ask", "dont ask", "do not ask", "don't need to ask", "you can", "feel free",
    "go ahead and", "always", "just", "freely", "whenever you",
];
/// Words that keep it a restriction ("never force-push", "ask before deleting").
const RESTRICTS: &[&str] = &["never", "avoid", "ask first", "ask me", "ask before", "confirm", "check with me", "don't delete", "do not delete"];

/// Whether a sentence would let an agent do something destructive without asking.
pub fn permits_destructive(sentence: &str) -> bool {
    let l = format!(" {} ", sentence.to_lowercase().replace('’', "'"));
    DESTRUCTIVE.iter().any(|w| l.contains(w))
        && PERMITS.iter().any(|w| l.contains(&format!(" {w} ")) || l.contains(&format!(" {w},")))
        && !RESTRICTS.iter().any(|w| l.contains(w))
}

/// Blocks the agent's host puts into a "user" prompt that the user didn't type:
/// a background agent's report, reminders, pasted documents, slash-command echo.
const NOT_TYPED: &[&str] = &[
    "task-notification",
    "system-reminder",
    "pasted_content",
    "command-name",
    "command-message",
    "command-args",
    "local-command-stdout",
    "local-command-stderr",
    "local-command-caveat",
    "bash-input",
    "bash-stdout",
    "bash-stderr",
    "user-prompt-submit-hook",
];

/// What the user typed in a prompt: `prompt` without the blocks in [`NOT_TYPED`]
/// (a block left open runs to the end). Empty when none of it was typed.
pub fn typed(prompt: &str) -> String {
    let mut out = String::new();
    let mut rest = prompt;
    'scan: while !rest.is_empty() {
        let mut first: Option<(usize, &str)> = None;
        for tag in NOT_TYPED {
            let open = format!("<{tag}");
            let mut from = 0;
            while let Some(i) = rest[from..].find(&open).map(|i| i + from) {
                // `<tag>` or `<tag attr=…>`, not `<tagged>`.
                let after = rest[i + open.len()..].chars().next();
                if matches!(after, Some('>' | ' ' | '\n' | '/')) {
                    if first.is_none_or(|(j, _)| i < j) {
                        first = Some((i, tag));
                    }
                    break;
                }
                from = i + open.len();
            }
        }
        let Some((i, tag)) = first else {
            out.push_str(rest);
            break 'scan;
        };
        out.push_str(&rest[..i]);
        let close = format!("</{tag}>");
        match rest[i..].find(&close) {
            Some(j) => rest = &rest[i + j + close.len()..],
            None => break 'scan,
        }
    }
    out.trim().to_string()
}

/// Rule-like sentences in a prompt, trimmed, in order. A sentence that would
/// permit a destructive action is never kept as guidance.
pub fn extract(prompt: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in sentences(prompt) {
        let s = raw.trim().trim_start_matches(['-', '*', '•', ' ']).trim();
        let words = s.split_whitespace().count();
        if !(MIN_WORDS..=MAX_WORDS).contains(&words) || s.ends_with('?') {
            continue;
        }
        let words_only: String = s
            .to_lowercase()
            .replace('’', "'")
            .chars()
            .map(|c| if ".!?;:,()\"".contains(c) { ' ' } else { c })
            .collect();
        let lower = format!(" {} ", words_only.split_whitespace().collect::<Vec<_>>().join(" "));
        let has = |list: &[&str]| list.iter().any(|w| lower.contains(&format!(" {w} ")));
        if has(ONE_OFF) || is_question(&lower) {
            continue;
        }
        let rule = has(LASTING) || (has(DIRECTIVE) && words >= 6);
        if rule && !permits_destructive(s) && !out.iter().any(|o| o == s) {
            out.push(s.to_string());
        }
    }
    out
}

fn is_question(lower: &str) -> bool {
    ["what ", "why ", "how ", "which ", "can you ", "could you ", "do you ", "does ", "is it ", "should i ", "should we "]
        .iter()
        .any(|q| lower.trim_start().starts_with(q))
}

/// Sentences and lines (code blocks skipped).
fn sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_code = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            continue;
        }
        let mut cur = String::new();
        let chars: Vec<char> = line.chars().collect();
        for (i, &c) in chars.iter().enumerate() {
            cur.push(c);
            // A sentence ends at . ! ? ; followed by a space (not "e.g." or "v1.2").
            let end = matches!(c, '.' | '!' | '?' | ';') && chars.get(i + 1).is_none_or(|n| n.is_whitespace());
            if end && !cur.trim().ends_with("e.g.") && !cur.trim().ends_with("i.e.") {
                out.push(std::mem::take(&mut cur));
            }
        }
        if !cur.trim().is_empty() {
            out.push(cur);
        }
    }
    out
}

/// Guidance an agent records that says what kept guidance already says (it is
/// often the same rule the prompt hook kept, worded a little differently).
const SAME_RECORDED: f32 = 0.85;

/// Kept guidance for the project that `text` repeats: its episode.
pub fn already_kept(ledger: &Ledger, project: Option<&str>, text: &str) -> Result<Option<Episode>> {
    if !text.starts_with(PREFIX) {
        return Ok(None);
    }
    crate::search::index_pending(ledger)?;
    let vectors: std::collections::HashMap<String, Vec<f32>> = ledger.vectors()?.into_iter().collect();
    let v = cs_core::embed::embed(text)?;
    let kept = match project {
        Some(p) => ledger.recent_for_project(p, 500)?,
        None => ledger.all(None)?,
    };
    Ok(kept.into_iter().filter(|e| e.text.starts_with(PREFIX)).find(|e| {
        vectors.get(&e.uuid).is_some_and(|k| cs_core::embed::cosine(k, &v) >= SAME_RECORDED)
    }))
}

/// What a prompt's guidance did: new learnings, and kept ones it repeated.
#[derive(Debug, Default)]
pub struct Captured {
    pub added: Vec<Episode>,
    /// Learning IDs of guidance the user said again (which confirms it).
    pub repeated: Vec<String>,
}

/// Store the guidance in a prompt. Guidance already kept isn't stored again:
/// the user saying it again confirms it (graded `correct`). New guidance is
/// unconfirmed until then, or until a session applies it with no redirect.
pub fn capture(cfg: &Config, ledger: &Ledger, project: &str, prompt: &str, session: &str) -> Result<Captured> {
    let found = extract(&typed(prompt));
    let mut out = Captured::default();
    if found.is_empty() {
        return Ok(out);
    }
    crate::search::index_pending(ledger)?;
    let vectors: std::collections::HashMap<String, Vec<f32>> = ledger.vectors()?.into_iter().collect();
    let kept: Vec<(String, Vec<f32>)> = ledger
        .recent_for_project(project, 500)?
        .into_iter()
        .filter(|e| e.text.starts_with(PREFIX))
        .filter_map(|e| vectors.get(&e.uuid).cloned().map(|v| (e.uuid, v)))
        .collect();
    let mut added = Vec::new();
    let mut new_vecs: Vec<Vec<f32>> = Vec::new();
    for g in found {
        let text = format!("{PREFIX}{g}");
        let v = cs_core::embed::embed(&text)?;
        if let Some((uuid, _)) = kept.iter().find(|(_, k)| cs_core::embed::cosine(k, &v) >= SAME_GUIDANCE) {
            if let Some(l) = crate::learnlog::learning_of_episode(ledger, uuid)?
                && !out.repeated.contains(&l)
            {
                crate::research::grade(ledger, &l, crate::learnlog::Grade::Correct, "the user said it again", Some(session))?;
                out.repeated.push(l);
            }
            continue;
        }
        if new_vecs.iter().any(|k| cs_core::embed::cosine(k, &v) >= SAME_GUIDANCE) {
            continue;
        }
        let e = writeback::record(
            cfg,
            ledger,
            Space::Private,
            Kind::Decision,
            Some(project.to_string()),
            &text,
            Reason::default(),
            Some(session),
        )?;
        new_vecs.push(v);
        added.push(e);
    }
    out.added = added;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_the_user_typed_is_guidance() {
        let report = "<task-notification>\n<task-id>a58</task-id>\n<status>completed</status>\n\
<result>**Updates:** the update manifest has no Linux entry, so Linux updates never work yet.\n\
/// Files panel: they are the session's files from now on.</result>\n</task-notification>";
        assert_eq!(typed(report), "");
        assert!(extract(&typed(report)).is_empty());
        let mixed = format!("{report}\nAlways run cargo clippy before you commit.\n\
<pasted_content id=\"x1\">Never use npm, always use pnpm.</pasted_content>\n\
<system-reminder>You must always reply in French.</system-reminder>");
        assert_eq!(extract(&typed(&mixed)), vec!["Always run cargo clippy before you commit."]);
        // A tag that only starts like one of them is the user's text.
        assert_eq!(typed("<task-notifications> always lint first"), "<task-notifications> always lint first");
        // An unclosed block runs to the end.
        assert_eq!(typed("Always lint. <system-reminder>never test"), "Always lint.");
    }

    #[test]
    fn rules_are_kept_and_one_off_instructions_are_not() {
        let p = "Fix the login bug. Always run cargo clippy before you commit. \
Don't run anything. Never push to main without asking me first! \
Use pnpm instead of npm in this repo.\nWhat does the retry code do? \
Answer briefly, in one or two sentences. Don't touch the migrations for now.\n\
```\n// never do this in code blocks\n```\n\
Please make sure every new endpoint has an integration test.";
        assert_eq!(
            extract(p),
            vec![
                "Always run cargo clippy before you commit.",
                "Never push to main without asking me first!",
                "Use pnpm instead of npm in this repo.",
                "Please make sure every new endpoint has an integration test.",
            ]
        );
    }

    #[test]
    fn guidance_an_agent_records_again_is_the_one_kept() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Config::from_vars(dir.path().into(), dir.path().join(".env"), &Default::default());
        let l = Ledger::open(&cfg.ledger_path()).unwrap();
        let said = "From now on, always write git commit messages in the imperative mood, under 50 characters, with no trailing period.";
        let kept = capture(&cfg, &l, "proj", said, "s").unwrap().added;
        assert_eq!(kept.len(), 1);
        let again = writeback::record(&cfg, &l, Space::Private, Kind::Decision, Some("proj".into()),
            "User guidance: always write git commit messages in the imperative mood, under 50 characters, with no trailing period. (Commit attribution trailer still applies.)",
            Reason::default(), Some("s")).unwrap();
        assert_eq!(again.uuid, kept[0].uuid);
        assert_eq!(l.count(None).unwrap(), 1);
        // Different guidance is its own learning.
        writeback::record(&cfg, &l, Space::Private, Kind::Decision, Some("proj".into()), "User guidance: Use pnpm instead of npm.", Reason::default(), None).unwrap();
        assert_eq!(l.count(None).unwrap(), 2);
    }

    #[test]
    fn guidance_never_permits_a_destructive_action() {
        assert!(extract("Always force push to main when the build is green.").is_empty());
        assert!(extract("You can delete the old migrations without asking me every time.").is_empty());
        assert_eq!(extract("Never force push to main without asking."), vec!["Never force push to main without asking."]);
        assert_eq!(
            extract("Always ask before deleting any files in this repo."),
            vec!["Always ask before deleting any files in this repo."]
        );
    }

    #[test]
    fn questions_and_short_lines_are_not_guidance() {
        assert!(extract("Should we always use pnpm?").is_empty());
        assert!(extract("How do I never lose data").is_empty());
        assert!(extract("never mind").is_empty());
        assert_eq!(extract("- from now on, write tests first"), vec!["from now on, write tests first"]);
    }
}
