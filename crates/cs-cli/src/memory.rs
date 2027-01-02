//! `cs memory`: the learning-memory stack, Claude Code hooks, and team sync.

use std::io::Read;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{Subcommand, ValueEnum};
use cs_memory::graphiti::{self, Graphiti};
use cs_memory::hooks::{self, HookInput};
use cs_memory::sync::{self, Phase};
use cs_memory::{Config, Kind, Ledger, Space, recall, stack, writeback};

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
        /// Default: stays on this machine, unless you turned on `auto_share` (then project
        /// learnings go to your team); `team` shares it, `private` never leaves
        #[arg(long, value_enum)]
        space: Option<SpaceArg>,
        /// worked, failed, decision, environment or note
        #[arg(long, default_value = "note")]
        kind: String,
        /// Defaults to the repository (or folder) you are in
        #[arg(long)]
        project: Option<String>,
        /// What made the approach fail (required with --kind failed)
        #[arg(long)]
        why: Option<String>,
        /// What to do instead, when known (for --kind failed)
        #[arg(long)]
        instead: Option<String>,
        /// With --space team: which team, when you're in several
        #[arg(long)]
        team: Option<String>,
        /// ID of a learning this one replaces (repeatable)
        #[arg(long)]
        supersedes: Vec<String>,
    },
    /// Delete a learning (its ID, or the first 8+ characters shown by `episodes`).
    /// One you shared also leaves your teammates at the next team sync.
    Delete { id: String },
    /// Search learnings (local: no network, no LLM)
    Search {
        query: String,
        #[arg(short = 'n', long, default_value_t = 8)]
        count: usize,
        #[arg(long, value_enum)]
        space: Option<SpaceArg>,
    },
    /// Earlier research kept from sessions (or one like QUERY); --stats shows how often it was reused
    Research {
        query: Option<String>,
        #[arg(long)]
        stats: bool,
        /// With --stats: context tokens, cache hits and lookups per day and per tab, from Claude Code transcripts
        #[arg(long)]
        tokens: bool,
        /// With --tokens: how many tabs to list
        #[arg(long, default_value_t = 25)]
        tabs: usize,
        /// With --tokens: only transcripts whose project folder contains this
        #[arg(long)]
        only: Option<String>,
        /// With --tokens: more usage.jsonl files of summaries to count (other memory homes)
        #[arg(long)]
        usage: Vec<PathBuf>,
    },
    /// Tidy learnings now: merge duplicates, flag stale ones, group topics, drop old research
    Maintain,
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
    /// Summarise a session's work since the last summary (what the Stop hook starts)
    #[command(hide = true)]
    SummariseTurn {
        #[arg(long)]
        session: String,
        #[arg(long)]
        transcript: PathBuf,
        #[arg(long)]
        cwd: PathBuf,
    },
    /// Claude Code / Antigravity hook entry point (reads the hook JSON on stdin)
    #[command(hide = true)]
    Hook {
        #[arg(value_enum)]
        event: HookEvent,
        /// Print context as plain text (Kiro adds a hook's output to the
        /// context as it is) instead of Claude Code's JSON.
        #[arg(long)]
        plain: bool,
        /// Read Antigravity's camelCase hook payload and reply in its format.
        #[arg(long)]
        antigravity: bool,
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
    /// `PermissionRequest`: Commonshell's grading for terminal tabs.
    Permission,
    /// `PreToolUse` on web lookups: earlier research instead of the same lookup again.
    Research,
    /// `Stop`: keep the research the turn did.
    Stop,
    /// `PostToolUseFailure`: the stored lessons about the error, right away.
    ToolFailure,
    /// `SubagentStart`: the session's learnings for the subagent's task.
    SubagentStart,
}

pub async fn run(action: MemoryAction) -> Result<()> {
    tokio::task::spawn_blocking(move || run_blocking(action)).await?
}

/// How hooks and MCP servers start this `cs` again. Inside the Commonshell
/// app, `cs` is a launcher script that runs the app binary in CLI mode and
/// names itself in `CS_EXE`; the app binary alone would start the app.
fn cs_bin() -> PathBuf {
    std::env::var_os("CS_EXE")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .or_else(|| std::env::current_exe().ok())
        .unwrap_or_else(|| PathBuf::from("cs"))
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
            why,
            instead,
            team,
            supersedes,
        } => {
            let ledger = Ledger::open(&cfg.ledger_path())?;
            let project = project.or_else(|| {
                std::env::current_dir()
                    .ok()
                    .map(|d| cs_memory::project_name(&d))
            });
            let (space, team, sync) =
                crate::teams::route(&cfg, &ledger, space.map(Into::into), team.as_deref(), &text)?;
            let reason = cs_memory::Reason::new(why.as_deref(), instead.as_deref());
            let mut e = writeback::record(&cfg, &ledger, space, Kind::parse(&kind), project, &text, reason, None)?;
            if team.is_some() {
                e.team = team;
                ledger.update(&e)?;
            }
            println!("Recorded {} episode {} ({sync})", e.space, e.uuid);
            for old in &supersedes {
                writeback::supersede(&ledger, old, &e, "replaced by a newer learning when it was recorded")?;
                println!("It replaces {old}.");
            }
            let similar = writeback::similar(&ledger, &e, writeback::SIMILAR).unwrap_or_default();
            let similar: Vec<_> = similar.into_iter().filter(|h| !supersedes.contains(&h.episode.uuid)).collect();
            if !similar.is_empty() {
                println!("Close to learnings already kept (if it replaces one, record it again with --supersedes <id>):");
                for h in similar {
                    println!("  {} [{}] {}", h.episode.uuid, h.episode.kind.as_str(), h.episode.full_text());
                }
            }
            match graphiti::ingest_pending(&cfg, &ledger) {
                Ok(r) => println!(
                    "Sent {} episode(s) to the graph ({} confirmed, {} extracting).",
                    r.sent, r.confirmed, r.waiting
                ),
                Err(e) => println!("Graph offline; queued for the next sync ({e:#})."),
            }
        }
        MemoryAction::Search {
            query,
            count,
            space,
        } => {
            let ledger = Ledger::open(&cfg.ledger_path())?;
            let project = cs_memory::project_name(&std::env::current_dir()?);
            let hits = cs_memory::search::search(
                &ledger,
                &query,
                space.map(Into::into),
                Some(&project),
                count,
            )?;
            if hits.is_empty() {
                println!("No learnings match.");
            }
            for h in hits {
                let e = &h.episode;
                println!(
                    "[{}; {}{}] {}",
                    e.kind.as_str(),
                    if e.space == cs_memory::Space::Team {
                        format!("team, {}", e.author)
                    } else {
                        "private".into()
                    },
                    if h.older { "; older" } else { "" },
                    e.full_text()
                );
            }
        }
        MemoryAction::Research { query, stats, tokens, tabs, only, usage } => {
            let ledger = Ledger::open(&cfg.ledger_path())?;
            if tokens {
                let projects = cs_memory::tokens::projects_dir().context("no home folder")?;
                let mine = cfg.home.join("usage.jsonl");
                let mut usage_files: Vec<&std::path::Path> = vec![mine.as_path()];
                usage_files.extend(usage.iter().map(PathBuf::as_path));
                let r = cs_memory::tokens::report_where(&projects, &usage_files, |p| {
                    only.as_deref().is_none_or(|o| p.contains(o))
                });
                print!("{}", cs_memory::tokens::render(&r, tabs));
            } else if stats {
                let s = cs_memory::research::stats(&ledger)?;
                println!(
                    "{} research record(s); offered {} time(s), skipped {} search(es); searched again after {}.",
                    s.research, s.offers, s.skips, s.searched_again
                );
            } else {
                let q = query.unwrap_or_default();
                let project = cs_memory::project_name(&std::env::current_dir()?);
                let hits = if q.trim().is_empty() {
                    Vec::new()
                } else {
                    cs_memory::research::search(&ledger, &q, Some(&project), 0.55, 5)?
                };
                if hits.is_empty() {
                    println!("No research{}.", if q.is_empty() { " (give a question to look one up)" } else { " like that" });
                }
                for h in hits {
                    let replaced = h.replaced.as_deref().map(|l| format!("\nIt {l}.")).unwrap_or_default();
                    println!("{}{replaced}\n({:.0}% alike; {})\n", h.research.offer_text(), h.sim * 100.0, h.trust_label());
                }
            }
        }
        MemoryAction::Maintain => {
            let ledger = Ledger::open(&cfg.ledger_path())?;
            let r = cs_memory::maintain::run(&ledger)?;
            println!(
                "{} learning(s): {} duplicate(s) hidden, {} may be stale, {} topic(s); {} old research record(s) dropped.",
                r.learnings, r.duplicates, r.stale, r.topics, r.research_dropped
            );
            for (topic, examples) in r.suggestions {
                println!("\nKeeps coming back ({topic}); worth a pattern (`cs learn`):");
                for e in examples {
                    println!("  - {e}");
                }
            }
        }
        MemoryAction::Recall { query } => {
            let ledger = Ledger::open(&cfg.ledger_path())?;
            let project = cs_memory::project_name(&std::env::current_dir()?);
            let q = query.unwrap_or_else(|| project.clone());
            let d = recall::digest(&cfg, &ledger, &project, &q, "session", &[])?;
            println!("{}", d.text);
        }
        MemoryAction::Delete { id } => {
            let ledger = Ledger::open(&cfg.ledger_path())?;
            let (e, reach) = cs_memory::forget::delete(&ledger, &id)?;
            println!("{}  {}", &e.uuid[..8], e.full_text());
            println!("{}", reach.describe(&e));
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
                        e.full_text()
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
        MemoryAction::SummariseTurn { session, transcript, cwd } => {
            if let Err(e) = hooks::summarise_turn(&cfg, &session, &transcript, &cwd) {
                hooks::log(&cfg, &format!("summary {session} failed: {e:#}"));
            }
        }
        MemoryAction::Hook { event, plain, antigravity } => hook(&cfg, event, plain, antigravity),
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
            let l = stack::agent_launch(&cfg, &cs_bin())?;
            println!(
                "{}",
                serde_json::json!({"args": l.args, "append_system_prompt": l.note})
            );
        }
    }
    Ok(())
}

fn library_step(pull: bool) -> Result<String> {
    let mut lib = cs_library::Library::open()?;
    let pushed = cs_library::remote::push(&mut lib)?;
    let mut note = format!(
        "library: pushed {:?}, {} queued",
        pushed.collections,
        pushed.queued.len()
    );
    if pull {
        let s = cs_library::remote::sync(&mut lib)?;
        note.push_str(&format!(
            "; synced {} version(s), updated {:?}, {} index(es)",
            s.versions_seen, s.collections_updated, s.indexes_downloaded
        ));
    }
    Ok(note)
}

/// Hooks never fail the session: errors go to the memory log and the hook
/// exits 0 with no output.
fn hook(cfg: &Config, event: HookEvent, plain: bool, antigravity: bool) {
    let mut raw = String::new();
    let _ = std::io::stdin().read_to_string(&mut raw);
    if std::env::var_os(hooks::HOOKS_OFF).is_some() {
        if antigravity {
            println!("{{}}");
        }
        return;
    }
    let value: serde_json::Value = serde_json::from_str(&raw).unwrap_or_default();
    if antigravity || cs_memory::antigravity::is_antigravity_payload(&value) {
        hook_antigravity(cfg, event, &value);
        return;
    }
    if let HookEvent::Research = event {
        // Never blocks on an error: if research memory can't be read, the lookup
        // runs and the agent is told recall failed.
        let Ok(input) = serde_json::from_str::<serde_json::Value>(&raw) else {
            return;
        };
        let task = hooks::last_prompt(cfg, input["session_id"].as_str().unwrap_or_default());
        let reply = cs_memory::research::research_hook_reply(
            Ledger::open(&cfg.ledger_path()),
            &input,
            cfg.research_reuse,
            task.as_deref(),
        )
        // Not a lookup: a plain test or build command gets shorter output.
        .or_else(|| cs_memory::trim::rewrite(&input));
        if let Some(reply) = reply {
            println!("{reply}");
        }
        return;
    }
    if let HookEvent::Permission = event {
        // No output means "ask as usual": any failure falls back to the prompt.
        let reply = serde_json::from_str::<serde_json::Value>(&raw)
            .ok()
            .zip(cs_core::config::data_dir().ok())
            .and_then(|(input, dir)| cs_session::grade::hook_reply(&dir, &input));
        if let Some(reply) = reply {
            println!("{reply}");
        }
        return;
    }
    if let HookEvent::ToolFailure | HookEvent::SubagentStart = event {
        let value: serde_json::Value = serde_json::from_str(&raw).unwrap_or_default();
        let input: HookInput = serde_json::from_value(value.clone()).unwrap_or_default();
        let (name, result) = match event {
            HookEvent::ToolFailure => (
                "PostToolUseFailure",
                Ledger::open(&cfg.ledger_path()).and_then(|l| cs_memory::hints::on_failure(cfg, &l, &input, &value)),
            ),
            _ => (
                "SubagentStart",
                Ledger::open(&cfg.ledger_path()).and_then(|l| {
                    cs_memory::hints::on_subagent_start(cfg, &l, &input, value["agent_type"].as_str().unwrap_or("agent"))
                }),
            ),
        };
        match result {
            Ok(Some(text)) => println!(
                "{}",
                serde_json::json!({"hookSpecificOutput": {"hookEventName": name, "additionalContext": text}})
            ),
            Ok(None) => {}
            Err(e) => hooks::log(cfg, &format!("hook error ({name}): {e:#}")),
        }
        return;
    }
    let mut input: HookInput = serde_json::from_str(&raw).unwrap_or_default();
    // Kiro hands a Prompt Submit hook the prompt in USER_PROMPT.
    if input.prompt.is_none() {
        input.prompt = std::env::var("USER_PROMPT").ok().filter(|p| !p.trim().is_empty());
    }
    let result = match event {
        HookEvent::SessionStart => hooks::session_start(cfg, &input, &cs_bin()),
        HookEvent::Prompt => hooks::prompt_submit(cfg, &input),
        HookEvent::SessionEnd => hooks::session_end(cfg, &input, &cs_bin()).map(|_| None),
        HookEvent::Stop => hooks::turn_end(cfg, &input, &cs_bin()).map(|_| None),
        HookEvent::Permission | HookEvent::Research | HookEvent::ToolFailure | HookEvent::SubagentStart => Ok(None),
    };
    match result {
        Ok(Some(out)) if plain => {
            if let Some(text) = plain_context(&out) {
                println!("{text}");
            }
        }
        Ok(Some(out)) => println!("{out}"),
        Ok(None) => {}
        Err(e) => hooks::log(cfg, &format!("hook error: {e:#}")),
    }
}

/// Antigravity (`agy`) hook handler: translates camelCase payloads to
/// Commonshell's learning-memory hooks and replies in Antigravity's JSON schema.
fn hook_antigravity(cfg: &Config, event: HookEvent, value: &serde_json::Value) {
    use cs_memory::antigravity;
    match event {
        HookEvent::Research => {
            let Some((norm, is_cmd)) = antigravity::normalize_tool_call(value) else {
                println!("{{\"decision\":\"allow\"}}");
                return;
            };
            let task = hooks::last_prompt(cfg, norm["session_id"].as_str().unwrap_or_default());
            let reply = cs_memory::research::research_hook_reply(
                Ledger::open(&cfg.ledger_path()),
                &norm,
                cfg.research_reuse,
                task.as_deref(),
            )
            .or_else(|| cs_memory::trim::rewrite(&norm));
            match reply {
                Some(r) => println!("{}", antigravity::format_pre_tool_reply(&r, is_cmd)),
                None => println!("{{\"decision\":\"allow\"}}"),
            }
        }
        HookEvent::ToolFailure => {
            if let Some(err) = value["error"].as_str().filter(|e| !e.trim().is_empty()) {
                let input = antigravity::parse_hook_input(value);
                let raw_err = serde_json::json!({"error": err, "is_interrupt": false});
                match Ledger::open(&cfg.ledger_path())
                    .and_then(|l| cs_memory::hints::on_failure(cfg, &l, &input, &raw_err))
                {
                    Ok(Some(text)) => antigravity::save_pending_hint(cfg, &input.session_id, &text),
                    Ok(None) => {}
                    Err(e) => hooks::log(cfg, &format!("hook error (agy PostToolUse): {e:#}")),
                }
            }
            println!("{{}}");
        }
        HookEvent::SessionStart => {
            let input = antigravity::parse_hook_input(value);
            let mut texts = Vec::new();
            match hooks::session_start(cfg, &input, &cs_bin()) {
                Ok(Some(out)) => {
                    if let Some(text) = plain_context(&out) {
                        texts.push(text);
                    }
                }
                Ok(None) => {}
                Err(e) => hooks::log(cfg, &format!("hook error (agy SessionStart): {e:#}")),
            }
            println!("{}", antigravity::inject_steps_json(&texts).unwrap_or_else(|| "{}".into()));
        }
        HookEvent::Prompt => {
            let input = antigravity::parse_hook_input(value);
            let mut texts = Vec::new();
            if let Some(hint) = antigravity::take_pending_hint(cfg, &input.session_id) {
                texts.push(hint);
            }
            if antigravity::should_run_prompt(cfg, &input, value) {
                match hooks::prompt_submit(cfg, &input) {
                    Ok(Some(out)) => {
                        if let Some(text) = plain_context(&out) {
                            texts.push(text);
                        }
                    }
                    Ok(None) => {}
                    Err(e) => hooks::log(cfg, &format!("hook error (agy PreInvocation): {e:#}")),
                }
            }
            println!("{}", antigravity::inject_steps_json(&texts).unwrap_or_else(|| "{}".into()));
        }
        HookEvent::Stop => {
            let input = antigravity::parse_hook_input(value);
            if let Err(e) = hooks::turn_end(cfg, &input, &cs_bin()) {
                hooks::log(cfg, &format!("hook error (agy Stop): {e:#}"));
            }
            println!("{{}}");
        }
        HookEvent::SessionEnd => {
            let input = antigravity::parse_hook_input(value);
            if let Err(e) = hooks::session_end(cfg, &input, &cs_bin()) {
                hooks::log(cfg, &format!("hook error (agy SessionEnd): {e:#}"));
            }
            println!("{{}}");
        }
        HookEvent::Permission | HookEvent::SubagentStart => println!("{{}}"),
    }
}

/// The context in a Claude Code hook reply, as plain text (empty: nothing).
fn plain_context(reply: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(reply).ok()?;
    let text = v["hookSpecificOutput"]["additionalContext"].as_str()?.trim();
    (!text.is_empty()).then(|| text.to_string())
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
            "off (set CS_TEAM_ID, CS_MEMORY_WORKER_URL, CS_MEMORY_TOKEN)"
        }
    );
    println!("LLM:       {} / {}", cfg.llm.provider, cfg.llm.model);
    print!("{}", stack::ps(cfg).unwrap_or_default());
    if !cfg.features.on(cs_memory::Feature::MemoryGraph) {
        println!(
            "Graph:     turned off (`cs agent on memory_graph`); learnings stay in the ledger"
        );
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

#[cfg(test)]
mod tests {
    #[test]
    fn plain_context_is_the_text_claude_would_get() {
        let reply = serde_json::json!({"hookSpecificOutput": {"hookEventName": "SessionStart", "additionalContext": " - learned X\n"}}).to_string();
        assert_eq!(super::plain_context(&reply).as_deref(), Some("- learned X"));
        assert_eq!(super::plain_context(r#"{"hookSpecificOutput":{"additionalContext":"  "}}"#), None);
        assert_eq!(super::plain_context("not json"), None);
    }
}
