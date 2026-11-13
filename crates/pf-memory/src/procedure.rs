//! Procedures learned from what a session's commands did, without an LLM: a
//! command failed, then the same command with a change (or after a setup
//! step) succeeded. That is kept as a `procedure` learning (the request, the
//! steps that worked, and a command to verify with), so the next session runs
//! the working form first. A test or build that passed only with settings in
//! front of it (`APP_ENV=test make test`) is kept too, even when the agent got
//! it right without failing first: the next one may not. Exit codes come from the transcript: Claude Code
//! marks a Bash result whose command exited non-zero as an error.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A way to get something done that was found the hard way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Procedure {
    /// What the user asked for when it was found.
    pub request: String,
    /// The command that failed, and the first line of what it said.
    pub failed: String,
    pub error: String,
    /// The commands that worked, in order.
    pub steps: Vec<String>,
    /// A test or build command that passed afterwards.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify: Option<String>,
}

impl Procedure {
    /// The learning's text: what fails, what to run instead, how to check.
    pub fn text(&self) -> String {
        if self.failed.is_empty() {
            let steps = self.steps.iter().map(|s| format!("`{s}`")).collect::<Vec<_>>().join(" then ");
            return format!("In this project, run {steps} (it passed; the settings in front of it are needed).");
        }
        let steps = self.steps.iter().map(|s| format!("`{s}`")).collect::<Vec<_>>().join(" then ");
        let err = if self.error.is_empty() { String::new() } else { format!(" ({})", self.error) };
        let verify = match &self.verify {
            Some(v) if self.steps.last() != Some(v) => format!(" Verify with `{v}`."),
            Some(_) => " It passes when it works.".to_string(),
            None => String::new(),
        };
        format!("In this project `{}` fails{err}; run {steps} instead.{verify}", self.failed)
    }
}

/// Commands that only look, never change anything: their failures teach nothing to repeat.
const READ_ONLY: &[&str] = &[
    "ls", "cat", "head", "tail", "grep", "rg", "find", "fd", "echo", "pwd", "which", "type", "file", "wc", "sed",
    "awk", "less", "tree", "stat", "du", "df", "env", "printenv", "true", "false", "test", "[", "diff", "jq", "sleep",
];

/// A test or build command (its exit code says whether the work is right).
pub fn is_check(cmd: &str) -> bool {
    let words = core(last_part(cmd));
    let w = |i: usize| words.get(i).map(String::as_str).unwrap_or_default();
    let prog = w(0).rsplit('/').next().unwrap_or_default().to_string();
    match prog.as_str() {
        "cargo" => matches!(w(1), "test" | "build" | "check" | "clippy" | "nextest" | "bench"),
        "npm" | "pnpm" | "yarn" | "bun" => {
            matches!(w(1), "test" | "t" | "build" | "ci" | "lint" | "typecheck" | "check")
                || (w(1) == "run" && ["test", "build", "lint", "typecheck", "check", "e2e"].iter().any(|t| w(2).starts_with(t)))
        }
        "make" | "gmake" | "just" | "ninja" | "ctest" | "pytest" | "tox" | "nox" | "tsc" | "vitest" | "jest"
        | "rspec" | "xcodebuild" | "phpunit" => true,
        "go" => matches!(w(1), "test" | "build" | "vet"),
        "python" | "python3" => w(1) == "-m" && matches!(w(2), "pytest" | "unittest"),
        "gradle" | "gradlew" | "./gradlew" => true,
        "mvn" | "./mvnw" => true,
        "swift" => matches!(w(1), "build" | "test"),
        "dotnet" => matches!(w(1), "build" | "test"),
        "mix" => matches!(w(1), "test" | "compile"),
        "bazel" | "bazelisk" => matches!(w(1), "build" | "test"),
        "deno" => matches!(w(1), "test" | "check"),
        _ => false,
    }
}

/// The last command of a `a && b` / `a; b` chain (the one whose exit code counts).
fn last_part(cmd: &str) -> &str {
    let mut part = cmd;
    for sep in ["&&", ";", "||"] {
        if let Some(i) = part.rfind(sep) {
            part = &part[i + sep.len()..];
        }
    }
    part.split('|').next().unwrap_or(part).trim()
}

/// A command's words without leading `VAR=value` settings.
fn core(cmd: &str) -> Vec<String> {
    cmd.split_whitespace()
        .skip_while(|w| w.contains('=') && !w.starts_with('-') && w.split('=').next().is_some_and(|k| k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')))
        .map(str::to_string)
        .collect()
}

/// Whether a command starts with `VAR=value` settings.
fn has_settings(cmd: &str) -> bool {
    core(cmd).len() < cmd.split_whitespace().count()
}

fn program(cmd: &str) -> String {
    core(last_part(cmd)).first().map(|p| p.rsplit('/').next().unwrap_or(p).to_string()).unwrap_or_default()
}

/// The same command, changed: the same program and mostly the same words.
fn changed_form(failed: &str, ok: &str) -> bool {
    if failed.trim() == ok.trim() {
        return false;
    }
    let (a, b) = (core(failed), core(ok));
    if a.is_empty() || b.is_empty() || a[0] != b[0] {
        return false;
    }
    if a == b {
        return true; // only the settings in front changed
    }
    let sa: std::collections::HashSet<&String> = a.iter().collect();
    let sb: std::collections::HashSet<&String> = b.iter().collect();
    let common = sa.intersection(&sb).count() as f64;
    common / sa.union(&sb).count() as f64 >= 0.6
}

fn text_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(b) => b.iter().filter_map(|x| x["text"].as_str()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

/// What a person typed (not a tool result or a system note).
fn prompt_text(v: &Value) -> Option<String> {
    if v["type"] != "user" {
        return None;
    }
    let c = &v["message"]["content"];
    if c.as_array().is_some_and(|b| b.iter().any(|x| x["type"] == "tool_result")) {
        return None;
    }
    let t = text_of(c);
    (!t.trim().is_empty() && !t.trim_start().starts_with('<')).then(|| t.trim().to_string())
}

/// Whether a transcript line is a prompt the person typed.
pub fn is_typed_prompt(v: &Value) -> bool {
    prompt_text(v).is_some()
}

/// The first line of an error worth quoting.
fn first_error(out: &str) -> String {
    let line = out
        .lines()
        .map(str::trim)
        .find(|l| {
            let l = l.to_ascii_lowercase();
            ["error", "fail", "refused", "not found", "denied", "cannot", "can't", "missing", "panic"].iter().any(|w| l.contains(w))
        })
        .or_else(|| out.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with("Exit code")))
        .unwrap_or_default();
    line.chars().take(140).collect()
}

/// One Bash call: its command, whether it worked, what it said.
struct Run {
    cmd: String,
    ok: bool,
    out: String,
}

/// Procedures in a stretch of transcript (JSONL), in the order they were found.
pub fn extract(jsonl: &str) -> Vec<Procedure> {
    // Each turn: the request, then its runs and whether files were edited between them.
    let mut turns: Vec<(String, Vec<Run>, Vec<usize>)> = Vec::new();
    let mut pending: HashMap<String, String> = HashMap::new();
    for raw in jsonl.lines() {
        let Ok(v) = serde_json::from_str::<Value>(raw) else { continue };
        if let Some(p) = prompt_text(&v) {
            turns.push((p.chars().take(200).collect(), Vec::new(), Vec::new()));
            continue;
        }
        let Some((_, runs, edits)) = turns.last_mut() else { continue };
        for b in v["message"]["content"].as_array().into_iter().flatten() {
            match (b["type"].as_str(), b["name"].as_str()) {
                (Some("tool_use"), Some("Bash")) => {
                    if let (Some(id), Some(cmd)) = (b["id"].as_str(), b["input"]["command"].as_str()) {
                        pending.insert(id.into(), cmd.into());
                    }
                }
                (Some("tool_use"), Some("Edit" | "Write" | "MultiEdit" | "NotebookEdit")) => edits.push(runs.len()),
                (Some("tool_result"), _) => {
                    let Some(cmd) = b["tool_use_id"].as_str().and_then(|id| pending.remove(id)) else { continue };
                    let out = match &b["content"] {
                        Value::String(s) => s.clone(),
                        other => text_of(other),
                    };
                    runs.push(Run { cmd, ok: b["is_error"] != true, out });
                }
                _ => {}
            }
        }
    }
    let mut found: Vec<Procedure> = Vec::new();
    for (request, runs, edits) in turns {
        for (i, f) in runs.iter().enumerate() {
            if f.ok || READ_ONLY.contains(&program(&f.cmd).as_str()) || found.iter().any(|p| p.failed == f.cmd) {
                continue;
            }
            // The first later run that worked and is this command, changed or retried after a step.
            let Some(j) = (i + 1..runs.len()).find(|&j| runs[j].ok && (changed_form(&f.cmd, &runs[j].cmd) || runs[j].cmd == f.cmd))
            else {
                continue;
            };
            let s = &runs[j];
            let between: Vec<&Run> = runs[i + 1..j]
                .iter()
                .filter(|r| r.ok && !READ_ONLY.contains(&program(&r.cmd).as_str()) && !changed_form(&f.cmd, &r.cmd) && r.cmd != f.cmd)
                .collect();
            let edited = edits.iter().any(|&e| e > i && e <= j);
            // The same command passing after a code edit is a fix, not a procedure;
            // after nothing at all it was flaky.
            if s.cmd == f.cmd && (edited || between.is_empty()) {
                continue;
            }
            let mut steps: Vec<String> = between.iter().rev().take(3).rev().map(|r| r.cmd.clone()).collect();
            if s.cmd != f.cmd {
                steps.clear(); // the change in the command is the fix
            }
            steps.push(s.cmd.clone());
            let verify = if is_check(&s.cmd) {
                Some(s.cmd.clone())
            } else {
                runs[j + 1..].iter().find(|r| r.ok && is_check(&r.cmd)).map(|r| r.cmd.clone())
            };
            found.push(Procedure { request: request.clone(), failed: f.cmd.clone(), error: first_error(&f.out), steps, verify });
        }
        // A check that passed with settings in front of it, found no other way.
        for r in runs.iter().filter(|r| r.ok && is_check(&r.cmd) && has_settings(&r.cmd) && !["&&", ";", "|", ">", "<"].iter().any(|t| r.cmd.contains(t))) {
            if !found.iter().any(|p| p.steps.contains(&r.cmd)) {
                found.push(Procedure {
                    request: request.clone(),
                    failed: String::new(),
                    error: String::new(),
                    steps: vec![r.cmd.clone()],
                    verify: Some(r.cmd.clone()),
                });
            }
        }
    }
    // Long or secret-bearing commands aren't worth repeating.
    found.retain(|p| {
        p.steps.iter().chain([&p.failed]).all(|c| c.len() <= 300) && crate::secrets::find(&p.text()).is_none()
    });
    found
}

/// The commands in a stretch of transcript that were tests or builds and passed.
pub fn passed_checks(jsonl: &str) -> Vec<String> {
    let mut pending: HashMap<String, String> = HashMap::new();
    let mut out = Vec::new();
    for raw in jsonl.lines() {
        let Ok(v) = serde_json::from_str::<Value>(raw) else { continue };
        for b in v["message"]["content"].as_array().into_iter().flatten() {
            if b["type"] == "tool_use" && b["name"] == "Bash" {
                if let (Some(id), Some(cmd)) = (b["id"].as_str(), b["input"]["command"].as_str())
                    && is_check(cmd)
                {
                    pending.insert(id.into(), cmd.into());
                }
            } else if b["type"] == "tool_result"
                && let Some(cmd) = b["tool_use_id"].as_str().and_then(|id| pending.remove(id))
                && b["is_error"] != true
            {
                out.push(cmd);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(id: &str, cmd: &str) -> String {
        json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": id, "name": "Bash", "input": {"command": cmd}}]}}).to_string()
    }
    fn result(id: &str, ok: bool, out: &str) -> String {
        json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": id, "is_error": !ok, "content": out}]}}).to_string()
    }
    fn prompt(t: &str) -> String {
        json!({"type": "user", "message": {"content": t}}).to_string()
    }

    #[test]
    fn a_failed_command_then_its_working_form_is_a_procedure() {
        let t = [
            prompt("Run the tests and get them passing."),
            call("1", "make test"),
            result("1", false, "Exit code 2\nconnecting to db...\nError: database connection refused (127.0.0.1:5432)"),
            call("2", "cat Makefile"),
            result("2", true, "test:\n\t./scripts/test.sh"),
            call("3", "ls nope"),
            result("3", false, "ls: nope: No such file or directory"),
            call("4", "APP_ENV=test make test"),
            result("4", true, "ok 12 tests"),
        ]
        .join("\n");
        let found = extract(&t);
        assert_eq!(found.len(), 1, "{found:?}");
        let p = &found[0];
        assert_eq!(p.request, "Run the tests and get them passing.");
        assert_eq!((p.failed.as_str(), p.steps.as_slice()), ("make test", &["APP_ENV=test make test".to_string()][..]));
        assert_eq!(p.verify.as_deref(), Some("APP_ENV=test make test"));
        assert!(p.error.contains("database connection refused"));
        assert_eq!(
            p.text(),
            "In this project `make test` fails (Error: database connection refused (127.0.0.1:5432)); run `APP_ENV=test make test` instead. It passes when it works."
        );

        // Got right the first time: the settings it needed are still worth keeping.
        let right = [prompt("Run the tests."), call("1", "cat Makefile"), result("1", true, "test: ..."), call("2", "APP_ENV=test make test"), result("2", true, "ok"), call("3", "cargo test"), result("3", true, "ok")].join("\n");
        let found = extract(&right);
        assert_eq!(found.len(), 1, "a plain check isn't kept: {found:?}");
        assert_eq!(found[0].text(), "In this project, run `APP_ENV=test make test` (it passed; the settings in front of it are needed).");
    }

    #[test]
    fn a_setup_step_counts_but_code_fixes_and_flakes_do_not() {
        // `make app` fails, `make deps` is run, `make app` works: deps is the step.
        let setup = [
            prompt("build the app"),
            call("1", "make app"),
            result("1", false, "fatal error: gen/version.h: No such file"),
            call("2", "make deps"),
            result("2", true, ""),
            call("3", "make app"),
            result("3", true, ""),
            call("4", "cargo test"),
            result("4", true, "ok"),
        ]
        .join("\n");
        let p = extract(&setup);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].steps, ["make deps", "make app"]);
        assert_eq!(p[0].verify.as_deref(), Some("make app"));

        // The same command passing after an edit is a code fix.
        let fix = [
            prompt("fix the build"),
            call("1", "cargo build"),
            result("1", false, "error[E0425]"),
            json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "e", "name": "Edit", "input": {}}]}}).to_string(),
            call("2", "cargo build"),
            result("2", true, ""),
        ]
        .join("\n");
        assert!(extract(&fix).is_empty());
        // A retry with nothing in between: flaky.
        let flaky = [prompt("go"), call("1", "npm test"), result("1", false, "timeout"), call("2", "npm test"), result("2", true, "")].join("\n");
        assert!(extract(&flaky).is_empty());
        // Unrelated commands aren't paired.
        let other = [prompt("go"), call("1", "npm test"), result("1", false, "x"), call("2", "cargo build"), result("2", true, "")].join("\n");
        assert!(extract(&other).is_empty());
    }

    #[test]
    fn checks_are_recognised_and_passes_found() {
        for c in ["cargo test -p x", "APP_ENV=test make test", "cd app && pnpm run build", "./gradlew test", "python -m pytest -q"] {
            assert!(is_check(c), "{c}");
        }
        for c in ["cargo fmt", "npm install", "git push", "ls"] {
            assert!(!is_check(c), "{c}");
        }
        let t = [call("1", "cargo test"), result("1", true, "ok"), call("2", "cargo build"), result("2", false, "err"), call("3", "ls"), result("3", true, "")].join("\n");
        assert_eq!(passed_checks(&t), ["cargo test"]);
    }
}
