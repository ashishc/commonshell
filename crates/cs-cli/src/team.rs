//! `cs team cloud` (the Worker-based team settings and members the team
//! library still uses) and `cs library` (shared, indexed files). Both go
//! through `cs_library::api`, the same commands the Team screen uses. Teams
//! themselves are peer to peer: see `teams.rs`.

use std::io::{IsTerminal, Read};
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};
use clap::Subcommand;
use cs_library::api::dispatch;
use serde_json::{Value, json};

#[derive(Subcommand)]
pub enum CloudAction {
    /// Show team settings (secrets show only whether they are set)
    Show,
    /// Change team settings (written to ~/.commonshell/memory/.env)
    Set {
        #[arg(long)]
        team: Option<String>,
        #[arg(long)]
        user: Option<String>,
        /// The team's Worker URL
        #[arg(long)]
        worker: Option<String>,
        /// Read your member token from stdin (never pass it as an argument)
        #[arg(long)]
        token_stdin: bool,
        /// anthropic, openai, groq, gemini or azure_openai
        #[arg(long)]
        llm_provider: Option<String>,
        #[arg(long)]
        llm_model: Option<String>,
        /// Read the LLM API key from stdin
        #[arg(long)]
        llm_key_stdin: bool,
    },
    /// Who your token belongs to
    Whoami,
    /// List the team's members
    Members,
    /// Add a member (or issue a new token for one); admins only. Prints the token once.
    AddMember {
        user: String,
        #[arg(long)]
        admin: bool,
    },
    /// Revoke a member's token; admins only
    RemoveMember { user: String },
    /// Run one Team-screen command and print its JSON result (for scripts and tests)
    #[command(hide = true)]
    Api {
        name: String,
        #[arg(default_value = "{}")]
        args: String,
    },
}

#[derive(Subcommand)]
pub enum LibraryAction {
    /// Add a file, folder or codebase (honours .gitignore) and upload it
    Add {
        path: PathBuf,
        /// Collection id (default: the folder name)
        #[arg(long)]
        id: Option<String>,
        #[arg(long)]
        title: Option<String>,
        /// The team to share it with, when you're in several
        #[arg(long)]
        team: Option<String>,
    },
    /// Collections known here
    List,
    /// Upload local changes, then download new manifests and indexes (not file contents)
    Sync,
    /// Search every synced collection without downloading files
    Search {
        query: String,
        #[arg(short = 'n', long, default_value_t = 8)]
        count: usize,
        #[arg(long)]
        collection: Option<String>,
    },
    /// Print a file (downloaded on first read, then cached)
    Read {
        collection: String,
        path: String,
        /// Line range, e.g. 40:80
        #[arg(long)]
        lines: Option<String>,
    },
    /// Write a collection (or a folder of it) to disk
    Pull {
        collection: String,
        dest: PathBuf,
        #[arg(long)]
        subdir: Option<String>,
    },
    /// Remove a collection from the team library
    Remove { id: String },
}

pub async fn cloud(action: CloudAction) -> Result<()> {
    tokio::task::spawn_blocking(move || cloud_blocking(action)).await?
}

pub async fn library(action: LibraryAction) -> Result<()> {
    // Syncing peer to peer needs the runtime from the blocking thread.
    tokio::task::spawn_blocking(move || library_blocking(action)).await?
}

fn read_secret(what: &str) -> Result<String> {
    if std::io::stdin().is_terminal() {
        return Ok(rpassword::prompt_password(format!("{what}: "))?);
    }
    let mut s = String::new();
    std::io::stdin().read_to_string(&mut s)?;
    Ok(s.trim().to_string())
}

fn show(v: &Value) {
    let st = &v["settings"];
    let secret = |k: &str| {
        if st[k]["set"].as_bool() == Some(true) {
            "set"
        } else {
            "not set"
        }
    };
    let plain = |k: &str| {
        st[k]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("-")
            .to_string()
    };
    println!(
        "Settings file: {}",
        v["env_file"].as_str().unwrap_or_default()
    );
    println!("Team:          {}", plain("CS_TEAM_ID"));
    println!("You:           {}", plain("CS_USER_ID"));
    println!("Worker:        {}", plain("CS_MEMORY_WORKER_URL"));
    println!("Member token:  {}", secret("CS_MEMORY_TOKEN"));
    println!(
        "LLM:           {} / {}  (key {})",
        plain("LLM_PROVIDER"),
        plain("LLM_MODEL"),
        secret("LLM_API_KEY")
    );
}

fn cloud_blocking(action: CloudAction) -> Result<()> {
    match action {
        CloudAction::Show => show(&dispatch("team_get", &json!({}))?),
        CloudAction::Set {
            team,
            user,
            worker,
            token_stdin,
            llm_provider,
            llm_model,
            llm_key_stdin,
        } => {
            let mut values = serde_json::Map::new();
            let mut put = |k: &str, v: Option<String>| {
                if let Some(v) = v {
                    values.insert(k.into(), Value::String(v));
                }
            };
            put("CS_TEAM_ID", team);
            put("CS_USER_ID", user);
            put("CS_MEMORY_WORKER_URL", worker);
            put("LLM_PROVIDER", llm_provider);
            put("LLM_MODEL", llm_model);
            if token_stdin {
                put("CS_MEMORY_TOKEN", Some(read_secret("Member token")?));
            }
            if llm_key_stdin {
                put("LLM_API_KEY", Some(read_secret("LLM API key")?));
            }
            show(&dispatch("team_set", &json!({ "values": values }))?);
        }
        CloudAction::Whoami => {
            let v = dispatch("team_whoami", &json!({}))?;
            println!(
                "{} in team {} ({})",
                v["user"].as_str().unwrap_or("?"),
                v["team"].as_str().unwrap_or("?"),
                v["role"].as_str().unwrap_or("member")
            );
        }
        CloudAction::Members => {
            let v = dispatch("team_members", &json!({}))?;
            for m in v["members"].as_array().into_iter().flatten() {
                println!(
                    "{:20} {:7} added by {} {}",
                    m["user"].as_str().unwrap_or_default(),
                    m["role"].as_str().unwrap_or_default(),
                    m["added_by"].as_str().unwrap_or_default(),
                    m["added_at"].as_str().unwrap_or_default()
                );
            }
        }
        CloudAction::AddMember { user, admin } => {
            let v = dispatch("team_member_add", &json!({ "user": user, "admin": admin }))?;
            println!(
                "{} {} as {}. Their token (shown once; they paste it into Commonshell → Settings → Team):\n  {}",
                if v["replaced"].as_bool() == Some(true) {
                    "Replaced the token of"
                } else {
                    "Added"
                },
                v["user"].as_str().unwrap_or_default(),
                v["role"].as_str().unwrap_or_default(),
                v["token"].as_str().context("no token in reply")?
            );
        }
        CloudAction::Api { name, args } => {
            let args: Value = serde_json::from_str(&args).context("args must be JSON")?;
            println!("{}", dispatch(&name, &args)?);
        }
        CloudAction::RemoveMember { user } => {
            dispatch("team_member_remove", &json!({ "user": user }))?;
            println!("Removed {user}; their token no longer works.");
        }
    }
    Ok(())
}

fn print_push(p: &Value) {
    if p.is_null() {
        println!(
            "Team library sync is not configured (cs team cloud set …); kept locally, uploaded once it is."
        );
        return;
    }
    for c in p["collections"].as_array().into_iter().flatten() {
        println!("Uploaded {}", c.as_str().unwrap_or_default());
    }
    if p["blobs_uploaded"].as_u64().unwrap_or(0) + p["blobs_already_there"].as_u64().unwrap_or(0)
        > 0
    {
        println!(
            "  {} file(s) uploaded ({} KB), {} already in the team library, {} index(es)",
            p["blobs_uploaded"],
            p["bytes_uploaded"].as_u64().unwrap_or(0) / 1024,
            p["blobs_already_there"],
            p["indexes_uploaded"]
        );
    }
    for q in p["queued"].as_array().into_iter().flatten() {
        println!("Queued (offline?): {}", q.as_str().unwrap_or_default());
    }
}

fn library_blocking(action: LibraryAction) -> Result<()> {
    match action {
        LibraryAction::Add {
            path,
            id,
            title,
            team,
        } => {
            let team = crate::teams::team_id(team.as_deref())?;
            eprintln!("Indexing {}…", path.display());
            let v = dispatch(
                "library_add",
                &json!({ "path": path, "id": id, "title": title, "team": team }),
            )?;
            let a = &v["added"];
            println!(
                "Added {}: {} files, {} KB, {} newly indexed ({} chunks)",
                a["collection"].as_str().unwrap_or_default(),
                a["files"],
                a["bytes"].as_u64().unwrap_or(0) / 1024,
                a["newly_indexed"],
                a["chunks"]
            );
            for s in a["skipped"].as_array().into_iter().flatten() {
                println!("  skipped {}", s.as_str().unwrap_or_default());
            }
            print_push(&v["pushed"]);
        }
        LibraryAction::List => {
            let v = dispatch("library_list", &json!({}))?;
            for c in v["collections"].as_array().into_iter().flatten() {
                println!(
                    "{:24} {:5} files {:>8} KB  by {:10} {}{}",
                    c["id"].as_str().unwrap_or_default(),
                    c["files"],
                    c["bytes"].as_u64().unwrap_or(0) / 1024,
                    c["author"].as_str().unwrap_or_default(),
                    c["title"].as_str().unwrap_or_default(),
                    if c["pending"].as_bool() == Some(true) {
                        "  (not uploaded yet)"
                    } else {
                        ""
                    }
                );
            }
            println!("{} chunk(s) searchable", v["chunks"]);
        }
        LibraryAction::Sync if !cs_memory::Config::load()?.sync_enabled() => {
            // Peer to peer: the library syncs along with the team.
            let v = tokio::runtime::Handle::current().block_on(async {
                let teams = Arc::new(crate::teams::open_teams()?);
                let node = crate::teams::start(&teams).await?;
                let r = teams.sync_all(node.endpoint()).await;
                node.shutdown().await;
                r
            })?;
            if v.is_empty() {
                println!("No teammates to sync with yet.");
            }
            for (_, peer, r) in v {
                match r {
                    Ok(r) => println!(
                        "✓ {}…: {} collection(s) updated{}",
                        &peer[..8],
                        r.collections,
                        r.library_error
                            .map(|e| format!(" (library: {e})"))
                            .unwrap_or_default()
                    ),
                    Err(e) => println!("✗ {}…: {e:#}", &peer[..8]),
                }
            }
        }
        LibraryAction::Sync => {
            let v = dispatch("library_sync", &json!({}))?;
            print_push(&v["pushed"]);
            let s = &v["synced"];
            println!(
                "Synced: {} version(s) listed; updated {}; removed {}; {} index(es) downloaded",
                s["versions_seen"],
                s["collections_updated"],
                s["collections_removed"],
                s["indexes_downloaded"]
            );
            for e in s["errors"].as_array().into_iter().flatten() {
                println!("  error: {}", e.as_str().unwrap_or_default());
            }
        }
        LibraryAction::Search {
            query,
            count,
            collection,
        } => {
            let v = dispatch(
                "library_search",
                &json!({ "query": query, "limit": count, "collection": collection }),
            )?;
            for h in v["hits"].as_array().into_iter().flatten() {
                let lines = match h["start_line"].as_u64() {
                    Some(0) | None => String::new(),
                    Some(a) => format!(":{a}-{}", h["end_line"]),
                };
                println!(
                    "{}/{}{lines}",
                    h["collection"].as_str().unwrap_or_default(),
                    h["path"].as_str().unwrap_or_default()
                );
                for l in h["snippet"].as_str().unwrap_or_default().lines().take(4) {
                    println!("    {l}");
                }
            }
        }
        LibraryAction::Read {
            collection,
            path,
            lines,
        } => {
            let (a, b) = match lines.as_deref().and_then(|l| l.split_once(':')) {
                Some((a, b)) => (a.parse::<u64>().ok(), b.parse::<u64>().ok()),
                None => (None, None),
            };
            let v = dispatch(
                "library_read",
                &json!({ "collection": collection, "path": path, "start_line": a, "end_line": b }),
            )?;
            println!("{}", v["text"].as_str().unwrap_or_default());
        }
        LibraryAction::Pull {
            collection,
            dest,
            subdir,
        } => {
            let v = dispatch(
                "library_pull",
                &json!({ "collection": collection, "dest": dest, "subdir": subdir }),
            )?;
            println!(
                "Wrote {} file(s) to {} ({} unchanged, {} KB downloaded)",
                v["written"],
                dest.display(),
                v["unchanged"],
                v["bytes_downloaded"].as_u64().unwrap_or(0) / 1024
            );
        }
        LibraryAction::Remove { id } => {
            let v = dispatch("library_remove", &json!({ "id": id }))?;
            println!("Removed {id} from the library.");
            print_push(&v["pushed"]);
        }
    }
    Ok(())
}
