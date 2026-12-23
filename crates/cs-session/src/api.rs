//! JSON command API over [`Manager`]: what the desktop window calls through
//! Tauri IPC, and what a remote client (the phone, later) would call through
//! a relay. Arguments and results are plain JSON objects.

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Manager, Settings, workspace};

fn arg<T: for<'de> Deserialize<'de>>(args: &Value, key: &str) -> Result<T> {
    serde_json::from_value(args[key].clone()).with_context(|| format!("bad `{key}`"))
}

/// An optional argument: absent or null is `None`.
fn opt<T: for<'de> Deserialize<'de>>(args: &Value, key: &str) -> Result<Option<T>> {
    match &args[key] {
        Value::Null => Ok(None),
        v => serde_json::from_value(v.clone())
            .map(Some)
            .with_context(|| format!("bad `{key}`")),
    }
}

/// How much of a conversation's transcript the desktop reads at first.
const CHAT_LOG_BYTES: u64 = 4 << 20;

pub fn dispatch(m: &Manager, name: &str, args: &Value) -> Result<Value> {
    let id = || arg::<String>(args, "id");
    Ok(match name {
        "list" => json!({ "sessions": m.list(), "settings": m.settings(), "active": m.active() }),
        "set_active" => {
            m.set_active(&id()?)?;
            json!({})
        }
        "create" => json!({ "session": m.create(arg(args, "cwd")?)? }),
        "create_shell" => json!({ "session": m.create_shell(arg(args, "cwd")?)? }),
        "create_worktree" => json!({ "session": m.create_worktree(arg(args, "cwd")?)? }),
        "create_agent" => json!({ "session": match arg::<Option<String>>(args, "agent")? {
            Some(a) => m.create_claude_agent(arg(args, "cwd")?, &a)?,
            None => m.create_agent(arg(args, "cwd")?)?,
        } }),
        "create_custom" => json!({
            "session": m.create_custom(arg(args, "cwd")?, &arg::<String>(args, "agent")?)?
        }),
        "create_engine" => json!({
            "session": m.create_engine(arg(args, "cwd")?, &arg::<String>(args, "engine")?)?
        }),
        "create_command" => json!({
            "session": m.create_command(arg(args, "cwd")?, &arg::<String>(args, "id")?)?
        }),
        "engines" => json!({ "engines": m.engines() }),
        "agents" => json!({ "agents": crate::agents::list() }),
        "permissions" => m.permissions(arg::<Option<String>>(args, "cwd")?.as_deref()),
        "revoke_trust" => {
            m.revoke_trust(
                &arg::<String>(args, "cwd")?,
                &arg::<String>(args, "signature")?,
            )?;
            json!({})
        }
        "ensure" => {
            m.ensure(&id()?)?;
            json!({})
        }
        "close" => {
            m.close(&id()?)?;
            json!({})
        }
        "rename" => {
            m.rename(&id()?, &arg::<String>(args, "title")?)?;
            json!({})
        }
        "restart" => {
            m.restart(&id()?)?;
            json!({})
        }
        "write" => {
            m.write(&id()?, arg::<String>(args, "data")?.as_bytes())?;
            json!({})
        }
        "resize" => {
            m.resize(&id()?, arg(args, "cols")?, arg(args, "rows")?)?;
            json!({})
        }
        "pty_snapshot" => serde_json::to_value(m.pty_snapshot(&id()?)?)?,
        "pty_screen" => serde_json::to_value(m.pty_screen(&id()?)?)?,
        "send" => {
            m.send(&id()?, &arg::<String>(args, "text")?)?;
            json!({})
        }
        "interrupt" => {
            m.interrupt(&id()?)?;
            json!({})
        }
        "answer" => {
            m.answer(&id()?, &arg::<String>(args, "key")?)?;
            json!({})
        }
        // A long conversation not in memory is read from its end (its latest
        // 4 MB) unless `full`; `truncated` says there is more before it.
        "chat_log" => {
            if args["full"].as_bool() == Some(true) {
                json!({ "items": m.chat_log(&id()?)?, "truncated": false })
            } else {
                let (items, truncated) = m.chat_log_tail(&id()?, CHAT_LOG_BYTES)?;
                json!({ "items": items, "truncated": truncated })
            }
        }
        "files" => json!({ "files": m.files(&id()?)? }),
        "file_view" => json!(m.file_view(&id()?, &arg::<String>(args, "path")?)?),
        // The session folder as a file browser (`workspace`): reads, then
        // changes, which tell every view to reload.
        "file_version" => {
            let cwd = m.cwd(&id()?)?;
            let root = workspace::root_of(&cwd)?;
            json!({ "version": workspace::version_of(&workspace::resolve(&root, &arg::<String>(args, "path")?)?) })
        }
        "dir_list" => json!(workspace::list(
            &m.cwd(&id()?)?,
            &opt::<String>(args, "path")?.unwrap_or_default()
        )?),
        // Only the session's own files (see `Manager::files`), never the
        // rest of the folder.
        "file_search" => json!(workspace::search_in(
            m.files_plain(&id()?)?
                .into_iter()
                .map(|f| (std::path::PathBuf::from(f.path), f.display))
                .collect(),
            &arg::<String>(args, "query")?,
            opt(args, "contents")?.unwrap_or(false),
            opt(args, "case")?.unwrap_or(false),
            opt(args, "regex")?.unwrap_or(false),
        )?),
        "file_save" | "file_create" | "file_rename" | "file_delete" | "file_upload"
        | "file_import" => {
            let id = id()?;
            let cwd = m.cwd(&id)?;
            let path = || arg::<String>(args, "path");
            let on_conflict = || {
                Ok::<_, anyhow::Error>(
                    opt::<String>(args, "on_conflict")?.unwrap_or_else(|| "ask".into()),
                )
            };
            let out = match name {
                "file_save" => json!(workspace::save(
                    &cwd,
                    &path()?,
                    &arg::<String>(args, "text")?,
                    opt::<String>(args, "base")?.as_deref(),
                    opt(args, "force")?.unwrap_or(false),
                )?),
                "file_create" => {
                    json!({ "path": workspace::create(&cwd, &path()?, opt(args, "dir")?.unwrap_or(false))? })
                }
                "file_rename" => {
                    json!({ "path": workspace::rename(&cwd, &arg::<String>(args, "from")?, &arg::<String>(args, "to")?)? })
                }
                "file_delete" => {
                    workspace::delete(
                        &cwd,
                        &arg::<Vec<String>>(args, "paths")?,
                        opt(args, "permanent")?.unwrap_or(false),
                    )?;
                    json!({})
                }
                "file_upload" => json!(workspace::upload(
                    &cwd,
                    &path()?,
                    &arg::<String>(args, "data")?,
                    &on_conflict()?
                )?),
                _ => json!({ "done": workspace::import(
                    &cwd,
                    &opt::<String>(args, "dir")?.unwrap_or_default(),
                    &arg::<Vec<String>>(args, "sources")?,
                    &on_conflict()?,
                )? }),
            };
            // Views reload only if something was written.
            let skipped = |u: &Value| u["conflict"] == json!(true);
            let wrote = out["saved"] != json!(false)
                && !skipped(&out)
                && !out["done"]
                    .as_array()
                    .is_some_and(|d| d.iter().all(skipped));
            if wrote {
                // What the person made here is the session's from now on.
                let made: Vec<String> = match name {
                    "file_save" => workspace::root_of(&cwd)
                        .and_then(|r| workspace::resolve(&r, &path()?))
                        .map(|p| vec![p.display().to_string()])
                        .unwrap_or_default(),
                    "file_create" | "file_upload" => {
                        out["path"].as_str().map(String::from).into_iter().collect()
                    }
                    "file_import" => out["done"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|u| u["path"].as_str().map(String::from))
                        .collect(),
                    _ => Vec::new(),
                };
                m.note_made(&id, &made);
                if name == "file_rename"
                    && let Some(to) = out["path"].as_str()
                {
                    let from = workspace::root_of(&cwd)
                        .map(|r| r.join(arg::<String>(args, "from").unwrap_or_default()))
                        .map(|p| p.display().to_string())
                        .unwrap_or_default();
                    m.note_renamed(&id, &from, to);
                }
                if name == "file_delete" {
                    m.note_deleted(&id, &arg::<Vec<String>>(args, "paths")?);
                }
                m.files_changed(&id);
            }
            out
        }
        "history" => json!({ "entries": m.history() }),
        // Deep search of closed sessions (read only).
        "history_search" => json!(m.history_search(
            &arg::<String>(args, "query")?,
            opt::<usize>(args, "limit")?.unwrap_or(30),
        )),
        "wake_info" => json!({ "targets": crate::power::wake_targets() }),
        "respond" => {
            m.respond(
                &id()?,
                &arg::<String>(args, "request_id")?,
                arg(args, "decision")?,
            )?;
            json!({})
        }
        "reopen" => json!({ "session": m.reopen(&id()?)? }),
        "forget" => {
            m.forget(&id()?)?;
            json!({})
        }
        "set_settings" => {
            m.set_settings(arg::<Settings>(args, "settings")?)?;
            json!({ "sessions": m.list(), "settings": m.settings() })
        }
        other => bail!("unknown session command `{other}`"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn list_rename_and_errors() {
        let dir = tempfile::tempdir().unwrap();
        let m = Manager::open(dir.path().into(), Arc::new(|_| {})).unwrap();
        let r = dispatch(&m, "list", &json!({})).unwrap();
        assert_eq!(r["sessions"], json!([]));
        assert_eq!(r["settings"]["mode"], "terminal");
        let err = dispatch(&m, "rename", &json!({"id": "nope", "title": "x"})).unwrap_err();
        assert!(format!("{err:#}").contains("no session"));
        assert!(dispatch(&m, "send", &json!({})).is_err());
        assert!(dispatch(&m, "frobnicate", &json!({})).is_err());
        let r = dispatch(&m, "set_settings", &json!({"settings": {"mode": "chat"}})).unwrap();
        assert_eq!(r["settings"]["mode"], "chat");
    }
}
