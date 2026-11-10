//! JSON command API over [`Manager`]: what the desktop window calls through
//! Tauri IPC, and what a remote client (the phone, later) would call through
//! a relay. Arguments and results are plain JSON objects.

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Manager, Settings};

fn arg<T: for<'de> Deserialize<'de>>(args: &Value, key: &str) -> Result<T> {
    serde_json::from_value(args[key].clone()).with_context(|| format!("bad `{key}`"))
}

pub fn dispatch(m: &Manager, name: &str, args: &Value) -> Result<Value> {
    let id = || arg::<String>(args, "id");
    Ok(match name {
        "list" => json!({ "sessions": m.list(), "settings": m.settings(), "active": m.active() }),
        "set_active" => {
            m.set_active(&id()?)?;
            json!({})
        }
        "create" => json!({ "session": m.create(arg(args, "cwd")?)? }),
        "create_agent" => json!({ "session": m.create_agent(arg(args, "cwd")?)? }),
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
        "chat_log" => json!({ "items": m.chat_log(&id()?)? }),
        "files" => json!({ "files": m.files(&id()?)? }),
        "file_view" => json!(m.file_view(&id()?, &arg::<String>(args, "path")?)?),
        "history" => json!({ "entries": m.history() }),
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
