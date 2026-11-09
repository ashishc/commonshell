//! `pf memory`: the learning-memory stack, Claude Code hooks, and team sync.

use std::io::Read;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{Subcommand, ValueEnum};
use pf_memory::graphiti::{self, Graphiti};
use pf_memory::hooks::{self, HookInput};
use pf_memory::sync::{self, Phase};
use pf_memory::{Config, Kind, Ledger, Space, recall, stack, writeback};

#[derive(Subcommand)]
pub enum MemoryAction {
    /// Start the local stack (FalkorDB + Graphiti MCP) and wait until healthy
    Up,
    /// Stop the local stack (the graph volume is kept)
    Down,
    /// Stack, graph and ledger status
    Status,
    /// Record a learning
    Record {
        text: String,
        #[arg(long, value_enum, default_value_t = SpaceArg::Private)]
        space: SpaceArg,
        /// worked, failed, decision, environment or note
        #[arg(long, default_value = "note")]
        kind: String,
        /// Defaults to the repository (or folder) you are in
        #[arg(long)]
        project: Option<String>,
    },
    /// Show the recall digest for the current folder
    Recall {
        /// What you are about to do (defaults to the project)
        #[arg(long)]
        query: Option<String>,
    },
    /// Episodes in the local ledger
    Episodes {
        #[arg(long, value_enum)]
        space: Option<SpaceArg>,
        #[arg(long)]
        json: bool,
    },
    /// Episodes as stored in the graph, with a duplicate check
    Graph {
        #[arg(long, value_enum, default_value_t = SpaceArg::Team)]
        space: SpaceArg,
    },
    /// Write-back, graph ingestion and team sync, now (what the hooks start in the background)
    Sync {
        /// start = pull + push queued; end = push + snapshot when due
        #[arg(long, value_enum, default_value_t = PhaseArg::Start)]
        phase: PhaseArg,
    },
    /// Write a full team snapshot now
    Snapshot,
    /// Summarise a finished Claude session into private episodes
    Writeback {
        session_id: String,
        #[arg(long)]
        transcript: Option<PathBuf>,
        #[arg(long)]
        cwd: Option<PathBuf>,
    },
    /// Claude Code hook entry point (reads the hook JSON on stdin)
    #[command(hide = true)]
    Hook {
        #[arg(value_enum)]
        event: HookEvent,
    },
    /// The background job started by the hooks
    #[command(hide = true)]
    Worker {
        #[arg(long, value_enum)]
        phase: PhaseArg,
    },
    /// Write the Claude Code config for agent sessions; print the `claude` arguments as JSON
    ClaudeConfig,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum SpaceArg {
    Private,
    Team,
}

impl From<SpaceArg> for Space {
    fn from(s: SpaceArg) -> Self {
        match s {
            SpaceArg::Private => Space::Private,
            SpaceArg::Team => Space::Team,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub enum PhaseArg {
    Start,
    End,
}

impl From<PhaseArg> for Phase {
    fn from(p: PhaseArg) -> Self {
        match p {
            PhaseArg::Start => Phase::Start,
            PhaseArg::End => Phase::End,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub enum HookEvent {
    SessionStart,
    Prompt,
    SessionEnd,
}

pub async fn run(action: MemoryAction) -> Result<()> {
    tokio::task::spawn_blocking(move || run_blocking(action)).await?
}

/// How hooks and MCP servers start this `pf` again. Inside the Pathfinder
/// app, `pf` is a launcher script that runs the app binary in CLI mode and
/// names itself in `PF_EXE`; the app binary alone would start the app.
fn pf_bin() -> PathBuf {
    std::env::var_os("PF_EXE")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .or_else(|| std::env::current_exe().ok())
        .unwrap_or_else(|| PathBuf::from("pf"))
}

fn run_blocking(action: MemoryAction) -> Result<()> {
    let cfg = Config::load()?;
    match action {
        MemoryAction::Up => {
            eprintln!("Starting the memory stack (FalkorDB + Graphiti MCP)…");
            stack::up(&cfg)?;
            println!(
                "Memory stack is up: Graphiti MCP at {} (localhost only).",
                cfg.graphiti_url
            );
            println!("Settings: {}", cfg.env_file.display());
        }
        MemoryAction::Down => stack::down(&cfg)?,
        MemoryAction::Status => status(&cfg)?,
        MemoryAction::Record {
            text,
            space,
            kind,
            project,
        } => {
            let ledger = Ledger::open(&cfg.ledger_path())?;
            let project = project.or_else(|| {
                std::env::current_dir()
                    .ok()
                    .map(|d| pf_memory::project_name(&d))
            });
            let e = writeback::record(
                &cfg,
                &ledger,
                space.into(),
                Kind::parse(&kind),
                project,
                &text,
                None,
            )?;
            println!("Recorded {} episode {}", e.space, e.uuid);
            match graphiti::ingest_pending(&cfg, &ledger) {
                Ok(r) => println!(
                    "Sent {} episode(s) to the graph ({} confirmed, {} extracting).",
                    r.sent, r.confirmed, r.waiting
                ),
                Err(e) => println!("Graph offline; queued for the next sync ({e:#})."),
            }
        }
        MemoryAction::Recall { query } => {
            let ledger = Ledger::open(&cfg.ledger_path())?;
            let project = pf_memory::project_name(&std::env::current_dir()?);
            let q = query.unwrap_or_else(|| project.clone());
            let d = recall::digest(&cfg, &ledger, &project, &q, "session", &[])?;
            println!("{}", d.text);
        }
        MemoryAction::Episodes { space, json } => {
            let ledger = Ledger::open(&cfg.ledger_path())?;
            let eps = ledger.all(space.map(Into::into))?;
            if json {
                println!("{}", serde_json::to_string_pretty(&eps)?);
            } else {
                for e in &eps {
                    println!(
                        "{}  {:7}  {:11}  {:10}  {}",
                        &e.uuid[..8],
                        e.space,
                        e.kind.as_str(),
                        e.author,
                        e.text
                    );
                }
                println!("{} episode(s)", eps.len());
            }
        }
        MemoryAction::Graph { space } => {
            let space: Space = space.into();
            let names = Graphiti::connect(&cfg)?.episode_names(space.as_str(), 10_000)?;
            let mut seen = std::collections::HashMap::<&str, usize>::new();
            for n in &names {
                *seen.entry(n.rsplit("ep-").next().unwrap_or(n)).or_default() += 1;
            }
            for n in &names {
                println!("{n}");
            }
            let dups: Vec<_> = seen.iter().filter(|(_, c)| **c > 1).collect();
            println!(
                "{} episode(s) in graph group `{space}`, {} duplicate UUID(s)",
                names.len(),
                dups.len()
            );
        }
        MemoryAction::Sync { phase } => println!("{}", hooks::run_worker(&cfg, phase.into())?),
        MemoryAction::Snapshot => {
            let ledger = Ledger::open(&cfg.ledger_path())?;
            let w = sync::Worker::new(&cfg)?;
            println!("Wrote {}", sync::snapshot::write(&cfg, &ledger, &w)?);
        }
        MemoryAction::Writeback {
            session_id,
            transcript,
            cwd,
        } => {
            let cwd = cwd.unwrap_or(std::env::current_dir()?);
            let transcript = transcript.map(|t| t.display().to_string());
            hooks::queue_end(&cfg, &session_id, transcript.as_deref(), &cwd)?;
            println!("{}", hooks::run_worker(&cfg, Phase::End)?);
        }
        MemoryAction::Hook { event } => hook(&cfg, event),
        MemoryAction::Worker { phase } => {
            let result = hooks::run_worker(&cfg, phase.into());
            // Team library: upload what is queued; at session start also pull
            // new manifests and indexes (file contents stay remote until read).
            if cfg.sync_enabled() {
                let note = match library_step(matches!(phase, PhaseArg::Start)) {
                    Ok(n) => n,
                    Err(e) => format!("library: offline, queued ({e:#})"),
                };
                hooks::log(&cfg, &note);
            }
            result?;
        }
        MemoryAction::ClaudeConfig => {
            let l = stack::agent_launch(&cfg, &pf_bin())?;
            println!(
                "{}",
                serde_json::json!({"args": l.args, "append_system_prompt": l.note})
            );
        }
    }
    Ok(())
}

fn library_step(pull: bool) -> Result<String> {
    let mut lib = pf_library::Library::open()?;
    let pushed = pf_library::remote::push(&mut lib)?;
    let mut note = format!(
        "library: pushed {:?}, {} queued",
        pushed.collections,
        pushed.queued.len()
    );
    if pull {
        let s = pf_library::remote::sync(&mut lib)?;
        note.push_str(&format!(
            "; synced {} version(s), updated {:?}, {} index(es)",
            s.versions_seen, s.collections_updated, s.indexes_downloaded
        ));
    }
    Ok(note)
}

/// Hooks never fail the session: errors go to the memory log and the hook
/// exits 0 with no output.
fn hook(cfg: &Config, event: HookEvent) {
    let mut raw = String::new();
    let _ = std::io::stdin().read_to_string(&mut raw);
    let input: HookInput = serde_json::from_str(&raw).unwrap_or_default();
    let result = match event {
        HookEvent::SessionStart => hooks::session_start(cfg, &input, &pf_bin()),
        HookEvent::Prompt => hooks::prompt_submit(cfg, &input),
        HookEvent::SessionEnd => hooks::session_end(cfg, &input, &pf_bin()).map(|_| None),
    };
    match result {
        Ok(Some(out)) => println!("{out}"),
        Ok(None) => {}
        Err(e) => hooks::log(cfg, &format!("hook error: {e:#}")),
    }
}

fn status(cfg: &Config) -> Result<()> {
    println!("Settings:  {}", cfg.env_file.display());
    println!(
        "User:      {}  Team: {}",
        cfg.user_id,
        cfg.team_id.as_deref().unwrap_or("(none)")
    );
    println!(
        "Sync:      {}",
        if cfg.sync_enabled() {
            cfg.worker_url.as_deref().unwrap_or_default()
        } else {
            "off (set PF_TEAM_ID, PF_MEMORY_WORKER_URL, PF_MEMORY_TOKEN)"
        }
    );
    println!("LLM:       {} / {}", cfg.llm.provider, cfg.llm.model);
    print!("{}", stack::ps(cfg).unwrap_or_default());
    if !cfg.features.on(pf_memory::Feature::MemoryGraph) {
        println!("Graph:     turned off (`pf agent on memory_graph`); learnings stay in the ledger");
    } else {
        match Graphiti::connect(cfg).and_then(|mut g| g.status()) {
            Ok(s) => println!("Graph:     {}", s["message"].as_str().unwrap_or("ok")),
            Err(e) => println!("Graph:     offline ({e:#})"),
        }
    }
    let ledger = Ledger::open(&cfg.ledger_path()).context("open ledger")?;
    println!(
        "Ledger:    {} private, {} team episodes; {} batch(es) queued; {} awaiting graph; {} session(s) awaiting write-back",
        ledger.count(Some(Space::Private))?,
        ledger.count(Some(Space::Team))?,
        ledger.pending_batches()?.len(),
        ledger.to_ingest()?.len(),
        ledger.pending_writebacks()?.len(),
    );
    if cfg.llm.api_key.is_none() {
        bail!("LLM_API_KEY is not set in {}", cfg.env_file.display());
    }
    Ok(())
}
