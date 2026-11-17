//! Lessons noticed in a turn, without a model: a command that failed and a
//! later one with the same intent that worked ("`npm ci` failed: …; then
//! `npm ci --registry …` worked"). They are offered to the agent with its
//! next message, to record with `memory_record` in its own words if worth
//! keeping, and shown in the chat. The agent stays the author; this is evidence.

use serde_json::Value;

use crate::chat::ChatItem;

/// The command a tool call ran: Claude's `Bash` input, or an ACP `execute`
/// call's raw input.
fn command(input: &Value) -> Option<String> {
    input["command"]
        .as_str()
        .or_else(|| input["cmd"].as_str())
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty())
}

/// What a command is for: its program and first word that isn't a flag
/// (`npm ci`, `cargo test`, `git push`), ignoring `sudo` and env settings.
fn intent(cmd: &str) -> String {
    // The first real command: `cd dir && npm ci` is about `npm ci`, not `cd`.
    let main = cmd
        .split(['&', ';', '|', '\n'])
        .map(str::trim)
        .find(|seg| {
            let first = seg.split_whitespace().next().unwrap_or_default();
            !seg.is_empty()
                && !matches!(
                    first,
                    "cd" | "pushd" | "popd" | "export" | "source" | "." | "set"
                )
        })
        .unwrap_or(cmd);
    let words: Vec<&str> = main
        .split_whitespace()
        .skip_while(|w| *w == "sudo" || w.contains('=') && !w.starts_with('-'))
        .collect();
    let program = words
        .first()
        .map(|w| w.rsplit('/').next().unwrap_or(w))
        .unwrap_or_default();
    match words.iter().skip(1).find(|w| !w.starts_with('-')) {
        Some(sub) => format!("{program} {sub}"),
        None => program.to_string(),
    }
}

/// The last lines of an error, as a reason.
fn reason(output: &str) -> String {
    let lines: Vec<&str> = output
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let tail = lines[lines.len().saturating_sub(2)..].join(" / ");
    let mut s: String = tail.chars().take(200).collect();
    if tail.chars().count() > 200 {
        s.push('…');
    }
    s
}

/// Lessons in a turn: the items after its last user message.
pub fn lessons(turn: &[ChatItem]) -> Vec<String> {
    // (command, failed?, output) in order.
    let mut runs: Vec<(String, bool, String)> = Vec::new();
    for item in turn {
        if let ChatItem::ToolResult {
            tool_use_id,
            content,
            is_error,
        } = item
        {
            let cmd = turn.iter().find_map(|i| match i {
                ChatItem::ToolUse { id, input, .. } if id == tool_use_id => command(input),
                _ => None,
            });
            if let Some(cmd) = cmd {
                runs.push((cmd, *is_error, content.clone()));
            }
        }
    }
    let mut out = Vec::new();
    for (i, (failed_cmd, failed, output)) in runs.iter().enumerate() {
        if !failed {
            continue;
        }
        let want = intent(failed_cmd);
        let fixed = runs[i + 1..]
            .iter()
            .find(|(c, f, _)| !f && intent(c) == want && c != failed_cmd);
        if let Some((ok_cmd, _, _)) = fixed {
            let lesson = format!(
                "`{failed_cmd}` failed ({}); then `{ok_cmd}` worked",
                reason(output)
            );
            if !out.contains(&lesson) {
                out.push(lesson);
            }
        }
    }
    out
}

/// The items of the last turn (after the last user message).
pub fn last_turn(log: &[ChatItem]) -> &[ChatItem] {
    let start = log
        .iter()
        .rposition(|i| matches!(i, ChatItem::User { .. }))
        .map_or(0, |n| n + 1);
    &log[start..]
}

/// What to put in front of the agent's next message.
pub fn offer(lessons: &[String]) -> String {
    format!(
        "Commonshell noticed in your last turn:\n{}\nIf any is worth keeping, record it with the pathfinder memory_record \
tool (kind failed, with why and instead) in your own words. Then carry on with the message below.",
        lessons
            .iter()
            .map(|l| format!("- {l}"))
            .collect::<Vec<_>>()
            .join("\n")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(id: &str, cmd: &str, ok: bool, out: &str) -> [ChatItem; 2] {
        [
            ChatItem::ToolUse {
                id: id.into(),
                name: "Bash".into(),
                input: json!({"command": cmd}),
            },
            ChatItem::ToolResult {
                tool_use_id: id.into(),
                content: out.into(),
                is_error: !ok,
            },
        ]
    }

    #[test]
    fn a_failure_then_a_fix_is_a_lesson() {
        let mut turn = Vec::new();
        turn.extend(run(
            "1",
            "npm ci",
            false,
            "npm ERR! network\nnpm ERR! request to https://registry failed: ETIMEDOUT",
        ));
        turn.extend(run("2", "ls", true, "a b"));
        turn.extend(run(
            "3",
            "npm ci --registry http://mirror.local",
            true,
            "added 10",
        ));
        let l = lessons(&turn);
        assert_eq!(l.len(), 1);
        assert!(
            l[0].starts_with("`npm ci` failed (npm ERR! network / npm ERR! request"),
            "{l:?}"
        );
        assert!(l[0].ends_with("then `npm ci --registry http://mirror.local` worked"));
        assert!(offer(&l).contains("memory_record"));
    }

    #[test]
    fn retries_and_unrelated_commands_are_not_lessons() {
        let mut turn = Vec::new();
        // The same command passing on retry teaches nothing.
        turn.extend(run("1", "cargo test", false, "1 failed"));
        turn.extend(run("2", "cargo test", true, "ok"));
        // A failure followed by a different command isn't a fix.
        turn.extend(run("3", "make build", false, "no rule"));
        turn.extend(run("4", "cargo build", true, "ok"));
        assert!(lessons(&turn).is_empty());
        // Env settings and sudo don't change intent; ACP execute inputs count too.
        // A leading `cd` isn't the intent: these are two different commands.
        assert_eq!(intent("cd /app && npm run build > log; ls dist"), "npm run");
        assert_eq!(intent("cd /app && npm install --no-audit"), "npm install");
        let mut chained = Vec::new();
        chained.extend(run(
            "5",
            "cd /app && npm run build; ls dist",
            false,
            "ls: dist: No such file",
        ));
        chained.extend(run("6", "cd /app && npm install", true, "added 1"));
        assert!(lessons(&chained).is_empty());
        assert_eq!(
            intent("RUST_LOG=debug sudo /usr/bin/cargo -q test --release"),
            "cargo test"
        );
        let acp = [
            ChatItem::ToolUse {
                id: "a".into(),
                name: "Run".into(),
                input: json!({"_kind": "execute", "command": "pnpm install"}),
            },
            ChatItem::ToolResult {
                tool_use_id: "a".into(),
                content: "ERR_PNPM_FETCH_404".into(),
                is_error: true,
            },
            ChatItem::ToolUse {
                id: "b".into(),
                name: "Run".into(),
                input: json!({"_kind": "execute", "command": "pnpm install --offline"}),
            },
            ChatItem::ToolResult {
                tool_use_id: "b".into(),
                content: "done".into(),
                is_error: false,
            },
        ];
        assert_eq!(lessons(&acp).len(), 1);
    }

    #[test]
    fn the_last_turn_starts_after_the_last_message() {
        let log = vec![
            ChatItem::User { text: "a".into() },
            ChatItem::Text { text: "x".into() },
            ChatItem::User { text: "b".into() },
            ChatItem::Text { text: "y".into() },
        ];
        assert_eq!(last_turn(&log), &log[3..]);
    }
}
