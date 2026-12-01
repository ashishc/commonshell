//! Shorter test and build output, nothing lost: a plain test or build command
//! is rewritten (in the `PreToolUse` hook) to keep its full output in a log
//! file and show the agent only the last [`TAIL`] lines, with the log's path
//! when lines were cut. The exit code is kept (`pipefail`), so the agent, and
//! the grading that reads it, still see whether it passed.
//!
//! Only plain commands are rewritten (no `;`, `&&`, `||`, pipes, redirects or
//! substitutions already in them), and only in sessions that skip permission
//! prompts: Claude Code refuses a rewritten command it would otherwise have
//! asked about ("This command can't be checked before it runs"), and the agent
//! then tries again, which costs more than it saves.

use serde_json::{Value, json};

/// Lines of output shown.
pub const TAIL: usize = 100;

/// Whether a command is plain: one command, nothing chained, piped or redirected.
fn plain(cmd: &str) -> bool {
    !cmd.contains('\n')
        && !["&&", "||", ";", "|", "`", "$(", ">", "<", "&"].iter().any(|t| cmd.contains(t))
}

/// The hook reply that rewrites a test or build command, or `None`.
pub fn rewrite(input: &Value) -> Option<Value> {
    if input["tool_name"] != "Bash" || input["permission_mode"] != "bypassPermissions" {
        return None;
    }
    let ti = &input["tool_input"];
    let cmd = ti["command"].as_str()?.trim();
    if ti["run_in_background"] == true || !plain(cmd) || !crate::procedure::is_check(cmd) {
        return None;
    }
    let id: String = input["tool_use_id"]
        .as_str()
        .unwrap_or("run")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(64)
        .collect();
    let log = format!("/tmp/cs-out-{id}.log");
    let wrapped = format!(
        "( set -o pipefail; {cmd} 2>&1 | tee {log} | tail -n {TAIL}; s=$?; n=$(wc -l < {log} | tr -d ' '); \
[ \"$n\" -gt {TAIL} ] && echo \"[Commonshell: showing the last {TAIL} of $n lines; full output in {log}]\"; exit $s )"
    );
    let mut new_input = ti.clone();
    new_input["command"] = json!(wrapped);
    Some(json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "updatedInput": new_input}}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(cmd: &str, mode: &str) -> Value {
        json!({"tool_name": "Bash", "tool_use_id": "toolu_01AB", "permission_mode": mode,
            "tool_input": {"command": cmd, "description": "run tests"}})
    }

    #[test]
    fn plain_test_commands_are_trimmed_and_keep_their_exit_code() {
        let out = rewrite(&input("cargo test -p app", "bypassPermissions")).unwrap();
        let ti = &out["hookSpecificOutput"]["updatedInput"];
        let cmd = ti["command"].as_str().unwrap();
        assert!(cmd.starts_with("( set -o pipefail; cargo test -p app 2>&1 | tee /tmp/cs-out-toolu_01AB.log | tail -n 100"));
        assert_eq!(ti["description"], "run tests", "the rest of the input is kept");
        for (c, mode) in [
            ("cargo test && cargo build", "bypassPermissions"),
            ("make test | grep FAIL", "bypassPermissions"),
            ("npm test > out.txt", "bypassPermissions"),
            ("ls -la", "bypassPermissions"),
            ("cargo test", "default"),
            ("cargo test", "acceptEdits"),
        ] {
            assert!(rewrite(&input(c, mode)).is_none(), "{c} in {mode}");
        }
    }

    #[cfg(unix)] // runs the rewrite in bash with make and seq
    #[test]
    fn the_rewritten_command_runs_and_keeps_failures() {
        let run = |inner: &str| {
            let v = json!({"tool_name": "Bash", "tool_use_id": format!("t{}", inner.len()), "permission_mode": "bypassPermissions",
                "tool_input": {"command": inner}});
            let cmd = rewrite(&v).map(|o| o["hookSpecificOutput"]["updatedInput"]["command"].as_str().unwrap().to_string());
            cmd.map(|c| std::process::Command::new(if std::path::Path::new("/bin/zsh").exists() { "/bin/zsh" } else { "/bin/bash" }).arg("-c").arg(c).output().unwrap())
        };
        // `make` with a Makefile that prints 150 lines and fails.
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Makefile"), "test:\n\t@seq 1 150\n\t@false\n").unwrap();
        let mk = format!("make -s -C {} test", dir.path().display());
        let out = run(&mk).unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(!out.status.success(), "the failure is kept");
        assert!(text.contains("\n150\n") || text.starts_with("51\n") || text.contains("150"), "{text}");
        assert!(!text.contains("\n10\n"), "the head is cut");
        assert!(text.contains("full output in /tmp/cs-out-"), "{text}");
        let log = text.rsplit("full output in ").next().unwrap().trim_end_matches([']', '\n']);
        assert!(std::fs::read_to_string(log).unwrap().lines().count() >= 150, "nothing lost");
    }
}
