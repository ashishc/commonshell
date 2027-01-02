//! `cs gate`: the check before every tool call of a CSPA worker (a Claude Code
//! `PreToolUse` hook, see `cs_memory::stack::worker_settings`). Most calls are
//! judged here and go through; the rest go to the running app, which asks the
//! person. Anything that goes wrong is a no.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use cs_assistant::gate::{Ctx, Git, Verdict, judge};
use serde_json::{Value, json};

/// Longer than git needs in a big repo, well under the hook's own timeout (60 s).
const APP_WAIT: Duration = Duration::from_secs(30);

/// Blocks (an error; the caller exits with 2) unless the call may go ahead.
pub fn run() -> Result<()> {
    let payload: Value = serde_json::from_reader(std::io::stdin().lock()).context("the gate got no tool call")?;
    let root = std::env::var(cs_session::GATE_ROOT).ok().filter(|r| !r.is_empty());
    let root = root.context("the gate doesn't know this worker's folder")?;
    let home = std::env::home_dir().context("no home folder")?;
    check(&payload, Path::new(&root), home, |call| ask_app(call, APP_WAIT))
}

fn check(payload: &Value, root: &Path, home: PathBuf, ask: impl FnOnce(&Value) -> Result<Value>) -> Result<()> {
    let tool = payload["tool_name"].as_str().filter(|t| !t.is_empty()).context("the gate got no tool name")?;
    let cwd = payload["cwd"].as_str().filter(|c| !c.is_empty()).map_or_else(|| root.to_path_buf(), PathBuf::from);
    let ctx = Ctx { cwd, roots: vec![root.to_path_buf()], home, repo: &Git };
    match judge(tool, &payload["tool_input"], &ctx) {
        Verdict::Allow => return Ok(()),
        Verdict::Rephrase(how) => bail!("{how}"),
        Verdict::Ask(..) => {}
    }
    let call = json!({
        "type": "gate",
        "session": payload["session_id"],
        "tool_name": tool,
        "tool_input": payload["tool_input"],
        "cwd": ctx.cwd,
    });
    let reply = ask(&call)?;
    if reply["ok"] != true {
        bail!("{}", reply["error"].as_str().unwrap_or("Commonshell refused"));
    }
    Ok(())
}

/// One request to the running app over its owner-only socket.
pub(crate) fn ask_app(request: &Value, wait: Duration) -> Result<Value> {
    use std::io::{BufRead, BufReader, Write};
    let mut stream = cs_core::platform::UnixStream::connect(cs_core::webtest::live_socket_path()?)
        .context("Commonshell isn't running, so the person can't be asked")?;
    stream.set_read_timeout(Some(wait))?;
    writeln!(stream, "{request}")?;
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line).context("Commonshell didn't answer")?;
    serde_json::from_str(&line).context("Commonshell didn't answer")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bash(cmd: &str) -> Value {
        json!({"session_id": "s1", "tool_name": "Bash", "tool_input": {"command": cmd}, "cwd": "/w"})
    }

    fn go(payload: &Value, reply: Result<Value>) -> (Result<()>, Option<Value>) {
        let mut asked = None;
        let r = check(payload, Path::new("/w"), "/home/me".into(), |c| {
            asked = Some(c.clone());
            reply
        });
        (r, asked)
    }

    #[test]
    fn ordinary_work_never_reaches_the_app() {
        let (r, asked) = go(&bash("npm test"), Ok(json!({"ok": false})));
        assert!(r.is_ok() && asked.is_none());
    }

    #[test]
    fn a_gated_call_goes_through_only_on_a_clear_yes() {
        let push = bash("git push origin main");
        let (r, asked) = go(&push, Ok(json!({"ok": true})));
        assert!(r.is_ok());
        let asked = asked.unwrap();
        assert_eq!((&asked["type"], &asked["session"]), (&json!("gate"), &json!("s1")));
        for no in [Ok(json!({"ok": false, "error": "asked"})), Ok(json!({})), Ok(json!({"ok": "true"})), Err(anyhow::anyhow!("closed"))] {
            assert!(go(&push, no).0.is_err());
        }
    }

    #[test]
    fn a_call_it_cant_read_is_blocked() {
        assert!(go(&json!({}), Ok(json!({"ok": true}))).0.is_err());
        assert!(go(&json!({"tool_name": ""}), Ok(json!({"ok": true}))).0.is_err());
    }
}
