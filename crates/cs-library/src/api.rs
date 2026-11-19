//! JSON command API for the Team screen (desktop app) and anything else that
//! drives team settings and the library: `dispatch(name, args) -> result`.

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::{Library, build, remote, search};
use cs_memory::config;
use cs_memory::sync::Worker;

fn s<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

fn req<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    s(args, key).with_context(|| format!("`{key}` is required"))
}

fn worker() -> Result<Worker> {
    Worker::new(&cs_memory::Config::load()?)
}

pub fn dispatch(name: &str, args: &Value) -> Result<Value> {
    Ok(match name {
        // --- team settings (the .env file) ---
        "team_get" => {
            let cfg = cs_memory::Config::load()?;
            json!({ "settings": config::team_settings(&cfg.env_file), "env_file": cfg.env_file })
        }
        "team_set" => {
            let cfg = cs_memory::Config::load()?;
            let values = args
                .get("values")
                .and_then(Value::as_object)
                .context("`values` is required")?;
            let mut updates = Vec::new();
            for (k, v) in values {
                let v = v.as_str().unwrap_or_default().trim().to_string();
                // A blank secret means "keep the stored one".
                if config::SECRET_KEYS.contains(&k.as_str()) && v.is_empty() {
                    continue;
                }
                let v = match k.as_str() {
                    "CS_TEAM_ID" | "CS_USER_ID" => config::sanitize_id(&v),
                    "CS_MEMORY_WORKER_URL"
                        if !v.is_empty()
                            && !v.starts_with("https://")
                            && !v.starts_with("http://127.0.0.1")
                            && !v.starts_with("http://localhost") =>
                    {
                        bail!("the Worker URL must use https")
                    }
                    _ => v,
                };
                updates.push((k.clone(), v));
            }
            cs_memory::stack::install(&cfg)?; // creates .env from the template if missing
            config::update_env_file(&cfg.env_file, &updates)?;
            json!({ "settings": config::team_settings(&cfg.env_file), "env_file": cfg.env_file })
        }
        "team_whoami" => worker()?.whoami()?,
        "team_members" => worker()?.members()?,
        "team_member_add" => {
            let admin = args.get("admin").and_then(Value::as_bool).unwrap_or(false);
            worker()?.add_member(&config::sanitize_id(req(args, "user")?), admin)?
        }
        "team_member_remove" => worker()?.remove_member(req(args, "user")?)?,

        // --- library ---
        "library_list" => {
            let lib = Library::open()?;
            json!({ "collections": lib.store.collections()?, "chunks": lib.store.chunk_count()?, "home": lib.home })
        }
        "library_add" => {
            let mut lib = Library::open()?;
            let path = req(args, "path")?;
            let path = expand_home(path);
            let added = build::add(
                &mut lib,
                std::path::Path::new(&path),
                s(args, "id"),
                s(args, "title"),
                s(args, "team"),
            )?;
            // Upload right away; if offline it stays queued for the next sync.
            let pushed = if lib.cfg.sync_enabled() {
                Some(remote::push(&mut lib)?)
            } else {
                None
            };
            json!({ "added": added, "pushed": pushed })
        }
        "library_sync" => {
            let mut lib = Library::open()?;
            let pushed = remote::push(&mut lib)?;
            let synced = remote::sync(&mut lib)?;
            json!({ "pushed": pushed, "synced": synced })
        }
        "library_search" => {
            let lib = Library::open()?;
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(10)
                .clamp(1, 50) as usize;
            json!({ "hits": search::search(&lib, req(args, "query")?, limit, s(args, "collection"))? })
        }
        "library_read" => {
            let lib = Library::open()?;
            let n = |k: &str| args.get(k).and_then(Value::as_u64).map(|v| v as usize);
            serde_json::to_value(remote::read(
                &lib,
                req(args, "collection")?,
                req(args, "path")?,
                n("start_line"),
                n("end_line"),
            )?)?
        }
        "library_pull" => {
            let lib = Library::open()?;
            let dest = expand_home(req(args, "dest")?);
            serde_json::to_value(remote::pull(
                &lib,
                req(args, "collection")?,
                std::path::Path::new(&dest),
                s(args, "subdir"),
            )?)?
        }
        "library_remove" => {
            let mut lib = Library::open()?;
            build::remove(&mut lib, req(args, "id")?)?;
            let pushed = if lib.cfg.sync_enabled() {
                Some(remote::push(&mut lib)?)
            } else {
                None
            };
            json!({ "removed": req(args, "id")?, "pushed": pushed })
        }
        other => bail!("unknown team command `{other}`"),
    })
}

fn expand_home(p: &str) -> String {
    match (p.strip_prefix("~/"), std::env::var("HOME")) {
        (Some(rest), Ok(home)) => format!("{home}/{rest}"),
        _ => p.to_string(),
    }
}
