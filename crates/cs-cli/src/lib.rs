mod agent;
mod mcp;
mod memory;
mod plugin;
mod serve;
mod skills;
mod sync;
mod team;
mod teams;
mod usage;

use std::io::{IsTerminal, Read};
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use cs_core::config::{self, Config};
use cs_core::learn::{self, AddOutcome, LearnReport, MatchContext, Pattern, PatternStatus, Scope};
use cs_core::llm::{BackendKind, OllamaClient, Router};
use cs_core::model::{Outcome, Task, TaskStatus};
use cs_core::planner::{self, PlanResult};
use cs_core::secrets::{self, KeySource};
use cs_core::store::Store;
use cs_core::webtest::{self, SaveTo, TestReport, TestRequest};

#[derive(Parser)]
#[command(
    name = "cs",
    version,
    about = "Local-first task agent that learns from past work"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Add a goal (and optionally plan it right away)
    Add {
        title: String,
        #[arg(short, long, default_value = "")]
        description: String,
        /// Break it into tasks immediately
        #[arg(long)]
        plan: bool,
    },
    /// Break a goal into tasks with the planner
    Plan {
        goal_id: String,
        /// Replace unfinished tasks of an already planned goal (counts as a correction)
        #[arg(long)]
        replace: bool,
        /// Why the old plan was wrong; the learning loop uses it
        #[arg(long, default_value = "", requires = "replace")]
        reason: String,
    },
    /// Show the next actionable tasks
    Next {
        #[arg(short = 'n', long, default_value_t = 1)]
        count: usize,
        #[arg(long)]
        goal: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Record the result of working on a task
    Done {
        id: String,
        #[arg(long, value_enum, default_value_t = ResultArg::Pass)]
        result: ResultArg,
        #[arg(long, default_value = "")]
        notes: String,
        /// Don't run the reflector now (it can run later with `cs reflect`)
        #[arg(long)]
        no_reflect: bool,
    },
    /// Mark a task as in progress
    Start { id: String },
    /// Mark a task as blocked
    Block { id: String },
    /// Move a blocked or cancelled task back to todo
    Unblock { id: String },
    /// Cancel a task
    Cancel { id: String },
    /// List goals and their tasks
    List {
        /// Include finished goals
        #[arg(long)]
        all: bool,
    },
    /// Show one task in detail
    Show { id: String },
    /// Thumbs up or down on a task or a goal's plan
    Feedback {
        id: String,
        #[arg(value_enum)]
        rating: Rating,
        #[arg(long, default_value = "")]
        notes: String,
        #[arg(long)]
        no_reflect: bool,
    },
    /// Teach a rule directly, e.g. `cs learn "When testing shop.example.com, wait for #app[data-ready]"`
    Learn {
        rule: String,
        /// The situation it applies to (otherwise taken from "When X, Y" or the whole rule)
        #[arg(long)]
        when: Option<String>,
        /// global, repo:<name>, language:<name> or site:<domain>
        #[arg(long, default_value = "global")]
        scope: String,
    },
    /// Review and manage learned patterns
    Patterns {
        #[command(subcommand)]
        action: PatternAction,
    },
    /// Reflect on episodes that were not reflected on yet
    Reflect,
    /// Show recent episodes (what the learning loop saw)
    Episodes {
        #[arg(short = 'n', long, default_value_t = 10)]
        count: usize,
    },
    /// Test a web page: `cs test <url> "<what to verify>"`, or run a Selenium IDE file with --side
    Test {
        url: Option<String>,
        verify: Option<String>,
        /// Run this .side file instead of writing a test (URL then overrides its base URL)
        #[arg(long)]
        side: Option<PathBuf>,
        /// Only run the test with this name from the .side file
        #[arg(long = "test", requires = "side")]
        test_name: Option<String>,
        /// Only run these steps of the test, to check them one at a time: 3, 2-5, 4- or 1,3.
        /// Numbered as the run prints them. In the microbrowser or --target remote they go
        /// on from the page as it is; a fresh browser runs the earlier steps first as setup.
        #[arg(long, requires = "side", value_parser = webtest::runner::Steps::parse)]
        steps: Option<webtest::runner::Steps>,
        /// Also record the result on this task
        #[arg(long)]
        task: Option<String>,
        /// Skip the Claude screenshot check
        #[arg(long)]
        no_visual: bool,
        /// Don't save a passing generated test
        #[arg(long, conflicts_with = "save_to")]
        no_save: bool,
        /// Where to save a passing generated test (default: <repo>/tests/commonshell/)
        #[arg(long)]
        save_to: Option<PathBuf>,
        /// Where to run: microbrowser (the browser in the Commonshell app), headless
        /// (default), remote (a tab of Chrome on any computer, paired with Commonshell through
        /// the extension; `external` is the old name), android or ios (Appium)
        #[arg(long, value_parser = ["microbrowser", "headless", "remote", "external", "android", "ios"])]
        target: Option<String>,
        /// Show the browser window (headless target)
        #[arg(long)]
        headed: bool,
        #[arg(long)]
        no_reflect: bool,
        /// Test the mobile web: a phone-sized screen with touch and a mobile user agent (headless target)
        #[arg(long)]
        mobile: bool,
        /// Same as --target microbrowser
        #[arg(long)]
        shared_browser: bool,
        /// Appium server for --target android|ios (default http://127.0.0.1:4723)
        #[arg(long)]
        appium: Option<String>,
        /// With --appium and no --target: android or ios (same as --target android|ios)
        #[arg(long)]
        platform: Option<String>,
        /// Native app for android/ios: .apk/.app/.ipa path or URL, or an installed app's id
        #[arg(long, conflicts_with = "browser")]
        app: Option<String>,
        /// Device or simulator name for android/ios (iOS simulators need one)
        #[arg(long)]
        device: Option<String>,
        /// Mobile browser for android/ios without --app (default Chrome on Android, Safari on iOS);
        /// with --target remote, the browser's connection code from the Commonshell Browser Link popup
        /// (else COMMONSHELL_BROWSER_CODE)
        #[arg(long)]
        browser: Option<String>,
    },
    /// Run one .side command in the Commonshell microbrowser, on the page as it is:
    /// `cs exec-step click id=go`, or the command as in a .side file:
    /// `cs exec-step '{"command":"type","target":"id=name","value":"sam"}'`
    ExecStep {
        /// The command (`open`, `click`, `assertText`, ...) or a JSON command object
        command: String,
        target: Option<String>,
        value: Option<String>,
        /// The URL `open /path` is relative to (default: the page's origin)
        #[arg(long)]
        url: Option<String>,
    },
    /// Run a test case of several steps in the microbrowser, on the page as it is, and
    /// print each step's result. The case is JSON: a list of .side commands, a test
    /// (`{"name", "commands"}`) or a .side file (with --test to pick one):
    /// `cs exec-test '[{"command":"click","target":"id=go"},{"command":"assertText","target":"id=msg","value":"Hi"}]'`
    ExecTest {
        /// The case as JSON, or a path to a JSON / .side file, or - for stdin
        case: String,
        /// With a .side file of several tests: which one
        #[arg(long = "test")]
        test_name: Option<String>,
        /// The URL `open /path` is relative to (default: the page's origin)
        #[arg(long)]
        url: Option<String>,
    },
    /// Run JavaScript in the microbrowser's page and print what it returns:
    /// `cs exec-js document.title`, or a function body with `return`
    ExecJs {
        script: String,
        /// An argument for the script (JSON; `arguments[0]`, ...). Repeat for more.
        #[arg(long = "arg")]
        args: Vec<String>,
    },
    /// Read the microbrowser's screen as text instead of a screenshot: `cs page`
    /// (every heading, notice and element one can act on, each with a locator),
    /// `cs page --changes` (what changed since the last read) or
    /// `cs page find "sign in"` (the few best matches). `--target android` reads the
    /// Android app on screen instead, through Appium
    Page {
        #[command(subcommand)]
        find: Option<PageFind>,
        /// Only the lines added and removed since the last read of this page
        #[arg(long, global = true)]
        changes: bool,
        /// Also the page's text blocks, in reading order
        #[arg(long, global = true)]
        text: bool,
        /// Only part of the page (a CSS selector)
        #[arg(long, global = true)]
        within: Option<String>,
        /// Only what is on screen now
        #[arg(long, global = true)]
        viewport: bool,
        /// Most elements (default 150) or matches (default 5)
        #[arg(long, global = true)]
        max: Option<usize>,
        /// Print JSON instead of lines
        #[arg(long, global = true)]
        json: bool,
        /// microbrowser (default) or android (the device's screen, through Appium)
        #[arg(long, global = true, default_value = "microbrowser")]
        target: String,
        /// Appium server for --target android
        #[arg(long, global = true, default_value = webtest::target::DEFAULT_APPIUM_URL)]
        appium: String,
    },
    /// Recent web test runs, or one run in detail
    Runs {
        id: Option<String>,
        #[arg(short = 'n', long, default_value_t = 10)]
        count: usize,
    },
    /// With no action: run the relay for Browser Link's "This computer" and
    /// "Over SSH" (127.0.0.1:3340, this computer only). Or use your own iroh
    /// relay instead of n0's public ones, or go back to them.
    Relay {
        #[command(subcommand)]
        action: Option<RelayAction>,
    },
    /// Manage the Anthropic API key in the OS keychain
    Auth {
        #[command(subcommand)]
        action: AuthAction,
    },
    /// Show LLM backends, routing and usage
    Llm,
    /// Run the MCP server on stdio (for coding agents)
    Mcp,
    /// Speak ACP on stdio and drive Codex's app server (Codex tabs in chat mode)
    #[command(hide = true)]
    CodexAcp {
        /// The Codex program
        #[arg(long, default_value = "codex")]
        codex: PathBuf,
        /// Never ask and don't sandbox Codex's commands
        #[arg(long)]
        yolo: bool,
        /// A Codex config override (`key=value`), passed on as its `-c`
        #[arg(short = 'c', long = "config")]
        config: Vec<String>,
    },
    /// Serve the app UI on localhost (browser alternative to the desktop app)
    Serve {
        /// Port to listen on (0 = any free port)
        #[arg(long, default_value_t = 4870)]
        port: u16,
        /// Directory with the built UI (apps/desktop/dist)
        #[arg(long = "static")]
        static_dir: Option<PathBuf>,
        /// Don't sync with paired devices while serving
        #[arg(long)]
        no_sync: bool,
    },
    /// Sync with your other devices (peer to peer, end-to-end encrypted)
    Sync {
        #[command(subcommand)]
        action: sync::SyncAction,
    },
    /// Learning memory: what worked and what didn't, shared with your team
    Memory {
        #[command(subcommand)]
        action: memory::MemoryAction,
    },
    /// Teams: share learnings with teammates, peer to peer
    Team {
        #[command(subcommand)]
        action: teams::TeamAction,
    },
    /// Team library: files and codebases shared with your team, indexed for search
    Library {
        #[command(subcommand)]
        action: team::LibraryAction,
    },
    /// Where your Claude Code tokens go: billed totals and the sources filling the context
    Usage(usage::UsageArgs),
    /// Browser Link: let the extension open the SSH tunnel for "Over SSH" (once per computer)
    BrowserLink {
        #[command(subcommand)]
        action: BrowserLinkAction,
    },
    /// Notify the user on their Mac and phone (from a Commonshell session, when they asked to be told)
    Notify {
        message: String,
        #[arg(long)]
        title: Option<String>,
    },
    /// What agent sessions do: recall, write-back, memory graph, tools (`cs agent` lists them)
    Agent {
        #[command(subcommand)]
        action: Option<agent::AgentAction>,
    },
    /// Commonshell's Agent Skills for testing (`cs skills list`, `cs skills install`)
    Skills {
        #[command(subcommand)]
        action: skills::SkillsAction,
    },
    /// Optional add-ons for the desktop app, such as the Video Editor (`cs plugin list`, `cs plugin install`)
    Plugin {
        #[command(subcommand)]
        action: plugin::PluginAction,
    },
}

#[derive(Subcommand)]
enum PatternAction {
    /// List patterns (rejected ones only with --all)
    List {
        #[arg(long)]
        all: bool,
    },
    /// Newly learned patterns waiting for review
    Inbox,
    /// Edit a pattern (also approves it)
    Edit {
        id: String,
        #[arg(long)]
        when: Option<String>,
        #[arg(long)]
        then: Option<String>,
        /// global, repo:<name>, language:<name> or site:<domain>
        #[arg(long)]
        scope: Option<String>,
    },
    Approve {
        id: String,
    },
    Reject {
        id: String,
    },
    Delete {
        id: String,
    },
    /// Find patterns relevant to some text
    Search {
        query: String,
        #[arg(short = 'n', long, default_value_t = 5)]
        count: usize,
    },
    /// Write a proven pattern as an Agent Skill (SKILL.md) any coding agent can use
    ExportSkill {
        id: String,
        /// Skills folder (default: .agents/skills in this repository)
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Export even if not proven yet, or replace an existing skill
        #[arg(long)]
        force: bool,
    },
}

#[derive(Subcommand)]
enum PageFind {
    /// The elements and text that best match what you look for: `cs page find "pay now"`
    Find { query: String },
}

#[derive(Subcommand)]
enum AuthAction {
    /// Store a key (read from stdin, or prompted without echo)
    SetKey,
    /// Remove the stored key
    ClearKey,
    /// Show where the key comes from (never prints it)
    Status,
}

#[derive(Clone, Copy, ValueEnum)]
enum ResultArg {
    Pass,
    Fail,
}

#[derive(Clone, Copy, ValueEnum)]
enum Rating {
    Up,
    Down,
}

fn open_store() -> Result<Store> {
    Store::open(&config::store_path()?)
}

fn router() -> Result<Router> {
    Router::from_config(&Config::load()?.llm)
}

/// Run `cs` with these arguments (the first is the program name) and
/// return its exit code. The `cs` binary and the Commonshell app, which is
/// also `cs` when started as `<app> cs ...`, both start here.
pub fn main_with_args<I, T>(args: I) -> std::process::ExitCode
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    let args: Vec<std::ffi::OsString> = args.into_iter().map(Into::into).collect();
    // Chrome starting us for the Browser Link extension ("Over SSH").
    if let Some(origin) = cs_core::webtest::tunnel_host::launched_by_chrome(&args) {
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build();
        return match rt.map_err(anyhow::Error::from).and_then(|rt| rt.block_on(cs_core::webtest::tunnel_host::serve(&origin))) {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("Error: {e:?}");
                std::process::ExitCode::FAILURE
            }
        };
    }
    let cli = Cli::parse_from(args);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build();
    match runtime
        .map_err(anyhow::Error::from)
        .and_then(|rt| rt.block_on(run(cli)))
    {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: {e:?}");
            std::process::ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> Result<()> {
    // Team library files nobody here has cached come from teammates.
    teams::install_library_fetcher();
    match cli.command {
        Command::Add {
            title,
            description,
            plan,
        } => {
            let mut store = open_store()?;
            let ctx = cs_core::context::detect(&std::env::current_dir()?);
            let goal = store.create_goal(&title, &description, &ctx)?;
            println!("Added goal {}  {}", goal.id, goal.title);
            if plan {
                eprintln!("Planning…");
                let r = planner::plan_goal(&mut store, &router()?, &goal.id, false).await?;
                print_plan(&r);
            } else {
                println!("Run `cs plan {}` to break it into tasks.", goal.id);
            }
        }
        Command::Plan {
            goal_id,
            replace,
            reason,
        } => {
            let mut store = open_store()?;
            let router = router()?;
            eprintln!("Planning…");
            if replace {
                let (r, report) =
                    learn::replan(&mut store, &router, &goal_id, &reason, true).await?;
                print_plan(&r);
                print_learning(&report);
            } else {
                print_plan(&planner::plan_goal(&mut store, &router, &goal_id, false).await?);
            }
        }
        Command::Next { count, goal, json } => {
            let store = open_store()?;
            let tasks = store.next_tasks(goal.as_deref(), count)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&tasks)?);
            } else if tasks.is_empty() {
                println!("Nothing to do. Add a goal with `cs add \"...\" --plan`.");
            } else {
                for t in &tasks {
                    print_task_detail(&store, t, false)?;
                }
            }
        }
        Command::Done {
            id,
            result,
            notes,
            no_reflect,
        } => {
            let mut store = open_store()?;
            let outcome = match result {
                ResultArg::Pass => Outcome::Pass,
                ResultArg::Fail => Outcome::Fail,
            };
            let c = store.complete_task(&id, outcome, &notes)?;
            match outcome {
                Outcome::Pass => println!("✓ {}  {}", c.task.id, c.task.title),
                Outcome::Fail => println!(
                    "✗ {}  {}  (attempt {} failed; still in the queue)",
                    c.task.id, c.task.title, c.attempt_number
                ),
            }
            if let Some(p) = &c.parent_closed {
                println!("✓ {}  {}  (all subtasks done)", p, store.task(p)?.title);
            }
            if c.goal_closed {
                println!("Goal {} complete.", c.task.goal_id);
            }
            let report =
                learn::after_task_result(&mut store, &router()?, &c, &notes, !no_reflect).await?;
            print_learning(&report);
            if let Some(next) = store.next_tasks(None, 1)?.first() {
                println!("Next: {}  {}", next.id, next.title);
            }
        }
        Command::Start { id } => set_status(&id, TaskStatus::InProgress)?,
        Command::Block { id } => set_status(&id, TaskStatus::Blocked)?,
        Command::Unblock { id } => set_status(&id, TaskStatus::Todo)?,
        Command::Cancel { id } => set_status(&id, TaskStatus::Cancelled)?,
        Command::List { all } => {
            let store = open_store()?;
            let goals = store.goals(all)?;
            if goals.is_empty() {
                println!("No goals yet. Add one with `cs add \"...\" --plan`.");
            }
            for g in goals {
                println!("{}  {}  [{}]", g.id, g.title, g.status);
                for t in store.tasks_for_goal(&g.id)? {
                    let indent = if t.parent_id.is_some() {
                        "      "
                    } else {
                        "  "
                    };
                    println!("{indent}{} {}  {}", glyph(t.status), t.id, t.title);
                }
            }
        }
        Command::Show { id } => {
            let store = open_store()?;
            let t = store.task(&id)?;
            print_task_detail(&store, &t, true)?;
        }
        Command::Feedback {
            id,
            rating,
            notes,
            no_reflect,
        } => {
            let mut store = open_store()?;
            let up = matches!(rating, Rating::Up);
            let report =
                learn::feedback(&mut store, &router()?, &id, up, &notes, !no_reflect).await?;
            println!("Recorded {} for {id}.", if up { "👍" } else { "👎" });
            print_learning(&report);
        }
        Command::Learn { rule, when, scope } => {
            let mut store = open_store()?;
            let (trigger, guidance) = match when {
                Some(w) => (w, rule),
                None => split_rule(&rule),
            };
            let (scope, value) = parse_scope(&scope)?;
            match learn::learn_rule(&mut store, &trigger, &guidance, scope, &value)? {
                AddOutcome::Added(p) => println!("Learned {}", describe(&p)),
                AddOutcome::Merged(p) => println!("Updated existing pattern {}", describe(&p)),
                AddOutcome::Rejected(p) => {
                    println!("Matches a pattern you rejected earlier: {}", describe(&p))
                }
            }
        }
        Command::Patterns { action } => patterns(action)?,
        Command::Reflect => {
            let mut store = open_store()?;
            let results = learn::reflect_pending(&mut store, &router()?).await?;
            if results.is_empty() {
                println!("Nothing to reflect on.");
            }
            for (episode, r) in results {
                match r {
                    Ok(changes) if changes.is_empty() => println!("episode {episode}: nothing new"),
                    Ok(changes) => {
                        for c in changes {
                            println!("episode {episode}: {}", describe_change(&c));
                        }
                    }
                    Err(e) => println!(
                        "episode {episode}: failed: {}",
                        first_line(&format!("{e:#}"))
                    ),
                }
            }
        }
        Command::Episodes { count } => {
            let store = open_store()?;
            for e in store.episodes(count)? {
                let state = if e.reflected_at.is_some() {
                    "reflected"
                } else {
                    "pending"
                };
                println!(
                    "#{} {} {} [{}] {}",
                    e.id,
                    e.created_at.format("%Y-%m-%d %H:%M"),
                    e.kind,
                    e.outcome,
                    state
                );
                for line in e.summary.lines() {
                    println!("    {line}");
                }
            }
        }
        Command::Test {
            url,
            verify,
            side,
            test_name,
            steps,
            task,
            no_visual,
            no_save,
            save_to,
            headed,
            no_reflect,
            mobile,
            shared_browser,
            appium,
            platform,
            app,
            device,
            browser,
            target,
        } => {
            let target = webtest::Target::resolve(webtest::TargetChoice {
                target,
                shared_browser,
                appium,
                platform,
                app,
                device,
                browser,
                headed,
                mobile,
            })?;
            let mut store = open_store()?;
            let config = Config::load()?;
            let router = Router::from_config(&config.llm)?;
            let req = TestRequest {
                url,
                verify: verify.unwrap_or_default(),
                side: side.map(|p| (p, test_name)),
                task_id: task,
                visual: !no_visual,
                save: match (no_save, save_to) {
                    (true, _) => SaveTo::Never,
                    (_, Some(p)) => SaveTo::Path(p),
                    _ => SaveTo::Auto,
                },
                headed,
                reflect: !no_reflect,
                cwd: std::env::current_dir()?,
                mobile,
                // Shown live in the Commonshell app's microbrowser when it's open.
                live: webtest::connect_live(),
                target,
                steps,
            };
            if req.side.is_none() {
                eprintln!("Reading the page and writing a test…");
            }
            let reports = webtest::run(&mut store, &router, &config.test, &req).await;
            if let Some(live) = &req.live {
                (live.0)(serde_json::json!({"type": "saved", "ok": reports.is_ok()}));
            }
            let reports = reports?;
            let mut failed = false;
            for r in &reports {
                print_test_report(r);
                failed |= r.run.status != "pass";
            }
            if failed {
                std::process::exit(1);
            }
        }
        Command::ExecStep { command, target, value, url } => {
            let cmd: webtest::side::SideCommand = if command.trim_start().starts_with('{') {
                serde_json::from_str(&command).context("the command is not a .side command object")?
            } else {
                webtest::side::SideCommand::new(&command, target.as_deref().unwrap_or(""), value.as_deref().unwrap_or(""))
            };
            let config = Config::load()?;
            let live = webtest::connect_live();
            let out = webtest::exec::exec_step(&config.test, &cmd, url.as_deref(), live.as_ref()).await?;
            print_exec(&out)?;
        }
        Command::ExecTest { case, test_name, url } => {
            let text = if case == "-" {
                std::io::read_to_string(std::io::stdin())?
            } else if case.trim_start().starts_with(['[', '{']) {
                case
            } else {
                std::fs::read_to_string(&case).with_context(|| format!("reading {case}"))?
            };
            let cmds = webtest::exec::parse_test_case(&text, test_name.as_deref())?;
            let config = Config::load()?;
            let live = webtest::connect_live();
            let out = webtest::exec::exec_test(&config.test, &cmds, url.as_deref(), live.as_ref()).await?;
            for s in &out.steps {
                let line = webtest::runner::describe_step(s);
                match &s.error {
                    None => eprintln!("  {:>2}. {line}  ok ({} ms)", s.index + 1, s.ms),
                    Some(e) => eprintln!("  {:>2}. {line}  FAILED: {}", s.index + 1, first_line(e)),
                }
            }
            if out.not_run > 0 {
                eprintln!("  {} step(s) after the failure didn't run", out.not_run);
            }
            println!("{}", serde_json::to_string_pretty(&out)?);
            if !out.ok {
                std::process::exit(1);
            }
        }
        Command::ExecJs { script, args } => {
            let args = args
                .iter()
                .map(|a| serde_json::from_str(a).with_context(|| format!("--arg {a:?} is not JSON")))
                .collect::<Result<Vec<serde_json::Value>>>()?;
            let live = webtest::connect_live();
            let out = webtest::exec::exec_js(&script, args, live.as_ref()).await?;
            print_exec(&out)?;
        }
        Command::Page { find, changes, text, within, viewport, max, json, target, appium } => {
            use webtest::scan::{Scan, ScanOptions, ScanTarget};
            let scan = match &find {
                Some(PageFind::Find { query }) => Scan::Find(query),
                None if changes => Scan::Changes,
                None => Scan::Snapshot,
            };
            let target = match target.as_str() {
                "microbrowser" => ScanTarget::Microbrowser,
                "android" => ScanTarget::Android { appium },
                other => anyhow::bail!("--target {other}: use microbrowser or android"),
            };
            let opts = ScanOptions { within, max: max.unwrap_or(if find.is_some() { 5 } else { 150 }).clamp(1, 500), text, viewport };
            let config = Config::load()?;
            let live = webtest::connect_live();
            let out = webtest::scan::page_scan(scan, &target, &opts, &config.test, live.as_ref()).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&out)?);
            } else {
                print_scan(&out);
            }
        }
        Command::Runs { id, count } => {
            let store = open_store()?;
            match id {
                Some(id) => {
                    let run = store.test_run(&id)?;
                    print_run(&run, true);
                }
                None => {
                    let runs = store.test_runs(count)?;
                    if runs.is_empty() {
                        println!("No test runs yet. Try `cs test <url> \"<what to verify>\"`.");
                    }
                    for r in runs {
                        print_run(&r, false);
                    }
                }
            }
        }
        Command::Relay { action: Some(action) } => relay(action).await?,
        Command::Auth { action } => auth(action)?,
        Command::Llm => llm_status().await?,
        Command::CodexAcp { codex, yolo, config } => {
            let policy = cs_session::codex::Policy::for_yolo(yolo);
            tokio::task::spawn_blocking(move || cs_session::codex::serve(&codex, policy, &config)).await??;
        }
        Command::Mcp => {
            mcp::McpServer::new(open_store()?, router()?)
                .serve_stdio()
                .await?;
        }
        Command::Serve {
            port,
            static_dir,
            no_sync,
        } => {
            serve::serve(open_store()?, router()?, static_dir, port, !no_sync).await?;
        }
        Command::Sync { action } => sync::run(open_store()?, action).await?,
        Command::Memory { action } => memory::run(action).await?,
        Command::Team { action } => teams::run(action).await?,
        Command::Library { action } => team::library(action).await?,
        Command::Usage(args) => usage::run(args)?,
        Command::Agent { action } => agent::run(action)?,
        Command::Skills { action } => skills::run(action)?,
        Command::Plugin { action } => plugin::run(action)?,
        Command::Relay { action: None } => {
            let addr = cs_core::webtest::local_relay::addr(cs_core::webtest::local_relay::URL).expect("a local URL");
            match cs_core::webtest::local_relay::ensure(addr).await? {
                None => println!("A relay already runs on {addr}."),
                Some(_server) => {
                    println!("Relay for Browser Link (\"This computer\") on {}, this computer only. Ctrl-C stops it.", cs_core::webtest::local_relay::URL);
                    tokio::signal::ctrl_c().await?;
                }
            }
        }
        Command::BrowserLink { action: BrowserLinkAction::Install } => {
            let exe = std::env::current_exe()?;
            let exe = exe.canonicalize().unwrap_or(exe);
            for f in cs_core::webtest::tunnel_host::install(&exe, &cs_core::webtest::tunnel_host::manifest_dirs())? {
                println!("Registered with Chrome: {}", f.display());
            }
            println!("Reload Browser Link in chrome://extensions, then use Over SSH → Connect.");
        }
        Command::Notify { message, title } => {
            mcp::notify_user(title.as_deref(), &message)?;
            println!("Sent.");
        }
    }
    Ok(())
}

#[derive(Subcommand)]
pub enum BrowserLinkAction {
    /// Register this cs with Chrome so the extension can start the tunnel
    Install,
}

fn patterns(action: PatternAction) -> Result<()> {
    let mut store = open_store()?;
    match action {
        PatternAction::List { all } => {
            let mut statuses = vec![PatternStatus::Pending, PatternStatus::Approved];
            if all {
                statuses.push(PatternStatus::Rejected);
            }
            let list = store.patterns(&statuses)?;
            if list.is_empty() {
                println!(
                    "No patterns yet. They are learned as you work, or teach one with `cs learn`."
                );
            }
            for p in list {
                println!("{}", describe(&p));
            }
        }
        PatternAction::Inbox => {
            let list = store.patterns(&[PatternStatus::Pending])?;
            if list.is_empty() {
                println!("Inbox empty.");
            }
            for p in list {
                println!("{}", describe(&p));
                if !p.source_episode_ids.is_empty() {
                    let ids: Vec<String> = p
                        .source_episode_ids
                        .iter()
                        .map(|i| format!("#{i}"))
                        .collect();
                    println!("    from episode {}", ids.join(", "));
                }
            }
            println!("Approve, edit or reject with `cs patterns approve|edit|reject <id>`.");
        }
        PatternAction::Edit {
            id,
            when,
            then,
            scope,
        } => {
            let scope = scope.as_deref().map(parse_scope).transpose()?;
            let p = store.edit_pattern(
                &id,
                when.as_deref(),
                then.as_deref(),
                scope.as_ref().map(|(s, v)| (*s, v.as_str())),
            )?;
            println!("Updated {}", describe(&p));
        }
        PatternAction::Approve { id } => println!(
            "Approved {}",
            describe(&store.set_pattern_status(&id, PatternStatus::Approved)?)
        ),
        PatternAction::Reject { id } => println!(
            "Rejected {}",
            describe(&store.set_pattern_status(&id, PatternStatus::Rejected)?)
        ),
        PatternAction::Delete { id } => {
            store.delete_pattern(&id)?;
            println!("Deleted pattern {id}.");
        }
        PatternAction::ExportSkill { id, dir, force } => {
            let p = store.pattern(&id)?;
            let dir = match dir {
                Some(d) => d,
                None => {
                    let cwd = std::env::current_dir()?;
                    let root = cwd.ancestors().find(|d| d.join(".git").exists()).unwrap_or(&cwd).to_path_buf();
                    root.join(".agents").join("skills")
                }
            };
            let path = cs_core::learn::skills::export(&p, &dir, force)?;
            println!("Wrote {}. Review it; agents that read skills will use it.", path.display());
        }
        PatternAction::Search { query, count } => {
            // Searching from a repo also matches that repo's and its languages' patterns.
            let ctx = cs_core::context::detect(&std::env::current_dir()?);
            let mc = MatchContext {
                text: query.clone(),
                repo: ctx.repo,
                languages: ctx.languages,
            };
            for (p, sim) in store.search_patterns(&query, &mc, count)? {
                println!("{sim:.2}  {}", describe(&p));
            }
        }
    }
    Ok(())
}

fn print_test_report(r: &TestReport) {
    print_run(&r.run, true);
    if let Some(b) = r.plan_backend {
        for (backend, err) in &r.escalations {
            eprintln!(
                "  {} model failed, escalated: {}",
                backend.as_str(),
                first_line(err)
            );
        }
        let by = if b == BackendKind::Local {
            "local model"
        } else {
            "Claude"
        };
        let learned = match r.patterns_used.len() {
            0 => String::new(),
            n => format!(
                ", using {n} learned pattern{}",
                if n == 1 { "" } else { "s" }
            ),
        };
        println!("  test written by {by}{learned}");
    }
    if let Some(why) = &r.visual_skipped {
        println!("  visual check skipped: {why}");
    }
    print_learning(&r.learning);
}

fn print_run(r: &webtest::TestRun, detail: bool) {
    let mark = if r.status == "pass" {
        "✓ PASS"
    } else {
        "✗ FAIL"
    };
    println!(
        "{mark}  {}  {}  [run {}, {}]",
        r.name,
        r.url,
        r.id,
        r.created_at.format("%Y-%m-%d %H:%M")
    );
    if !detail {
        return;
    }
    println!("  verify: {}", r.verify);
    for s in &r.outcome.steps {
        let line = webtest::runner::describe_step(s);
        match &s.error {
            None if s.setup => println!("  {:>2}. {line}  ok ({} ms, setup)", s.index + 1, s.ms),
            None => println!("  {:>2}. {line}  ok ({} ms)", s.index + 1, s.ms),
            Some(e) => println!("  {:>2}. {line}  FAILED: {}", s.index + 1, first_line(e)),
        }
    }
    for e in &r.outcome.console_errors {
        println!("  console error: {e}");
    }
    for n in &r.outcome.network_failures {
        println!("  failed request: {n}");
    }
    if let Some(v) = &r.visual {
        let issues = if v.issues.is_empty() {
            String::new()
        } else {
            format!(" — {}", v.issues.join("; "))
        };
        println!("  visual check: {}{issues}", v.verdict);
    }
    if let Some(dir) = r.outcome.screenshots.first().and_then(|p| p.parent()) {
        println!("  screenshots: {}", dir.display());
    }
    if let Some(p) = &r.side_path {
        println!("  test file: {}", p.display());
    }
}

fn print_plan(r: &PlanResult) {
    for (backend, err) in &r.escalations {
        eprintln!(
            "  {} model failed, escalated: {}",
            backend.as_str(),
            first_line(err)
        );
    }
    let via = match r.backend {
        BackendKind::Local => "local model",
        BackendKind::Claude => "Claude",
        BackendKind::Cache => "an earlier plan (no model)",
    };
    let learned = match r.patterns_used.len() {
        0 => String::new(),
        n => format!(
            ", using {n} learned pattern{}",
            if n == 1 { "" } else { "s" }
        ),
    };
    match &r.from_template {
        Some((from, sim)) => println!(
            "Planned {} tasks from an earlier goal like this one: \"{from}\" ({:.0}% alike), no model needed:",
            r.tasks.len(),
            sim * 100.0
        ),
        None => println!(
            "Planned {} tasks with {via} ({}){learned}:",
            r.tasks.len(),
            r.model
        ),
    }
    for t in &r.tasks {
        let indent = if t.parent_id.is_some() {
            "      "
        } else {
            "  "
        };
        let deps = if t.depends_on.is_empty() {
            String::new()
        } else {
            format!("  after {}", t.depends_on.join(", "))
        };
        println!("{indent}{} {}  {}{deps}", glyph(t.status), t.id, t.title);
    }
}

fn print_learning(r: &LearnReport) {
    for c in &r.changes {
        println!("{}", describe_change(c));
    }
    if let Some(e) = &r.reflect_error {
        eprintln!(
            "Reflection deferred ({}); run `cs reflect` later.",
            first_line(e)
        );
    }
    if r.pruned > 0 {
        println!(
            "Pruned {} stale pattern{}.",
            r.pruned,
            if r.pruned == 1 { "" } else { "s" }
        );
    }
}

fn describe_change(c: &AddOutcome) -> String {
    match c {
        AddOutcome::Added(p) => {
            format!("Learned (review with `cs patterns inbox`): {}", describe(p))
        }
        AddOutcome::Merged(p) => format!("Reinforced: {}", describe(p)),
        AddOutcome::Rejected(p) => format!("Skipped (you rejected this before): {}", describe(p)),
    }
}

fn describe(p: &Pattern) -> String {
    let scope = match p.scope {
        Scope::Global => String::new(),
        s => format!(" [{s}: {}]", p.scope_value),
    };
    format!(
        "{} ({}, {:.2}) When {}: {}{scope}",
        p.id, p.status, p.confidence, p.trigger, p.guidance
    )
}

/// "When X, Y" -> (X, Y); anything else is used as both trigger and guidance.
fn split_rule(rule: &str) -> (String, String) {
    let r = rule.trim();
    if r.len() > 5
        && r[..5].eq_ignore_ascii_case("when ")
        && let Some((when, then)) = r[5..].split_once(',')
        && !when.trim().is_empty()
        && !then.trim().is_empty()
    {
        return (when.trim().to_string(), then.trim().to_string());
    }
    (r.to_string(), r.to_string())
}

fn parse_scope(s: &str) -> Result<(Scope, String)> {
    let (kind, value) = s.split_once(':').unwrap_or((s, ""));
    let scope: Scope = kind
        .trim()
        .parse()
        .context("scope must be global, repo:<name>, language:<name> or site:<domain>")?;
    if scope != Scope::Global && value.trim().is_empty() {
        bail!("scope {scope} needs a value, e.g. {scope}:example");
    }
    Ok((scope, value.trim().to_string()))
}

fn set_status(id: &str, status: TaskStatus) -> Result<()> {
    let mut store = open_store()?;
    let t = store.set_task_status(id, status)?;
    println!("{} {}  {}  [{}]", glyph(t.status), t.id, t.title, t.status);
    Ok(())
}

fn print_task_detail(store: &Store, t: &Task, with_history: bool) -> Result<()> {
    let goal = store.goal(&t.goal_id)?;
    println!("{} {}  {}", glyph(t.status), t.id, t.title);
    println!("    goal: {} ({})", goal.title, goal.id);
    if let Some(p) = &t.parent_id {
        println!("    part of: {}  {}", p, store.task(p)?.title);
    }
    if !t.description.is_empty() {
        println!("    {}", t.description);
    }
    if let Some(m) = t.estimate_minutes {
        println!("    estimate: {m} min");
    }
    if !t.depends_on.is_empty() {
        println!("    after: {}", t.depends_on.join(", "));
    }
    for c in &t.criteria {
        let mark = match c.met {
            Some(true) => "☑",
            Some(false) => "☒",
            None => "☐",
        };
        println!("    {mark} {}", c.text);
    }
    if with_history {
        for a in store.attempts(&t.id)? {
            let notes = if a.notes.is_empty() {
                String::new()
            } else {
                format!(" — {}", a.notes)
            };
            println!(
                "    {} {}{notes}",
                a.created_at.format("%Y-%m-%d %H:%M"),
                a.outcome
            );
        }
    }
    Ok(())
}

fn auth(action: AuthAction) -> Result<()> {
    match action {
        AuthAction::SetKey => {
            let key = if std::io::stdin().is_terminal() {
                rpassword::prompt_password("Anthropic API key: ")?
            } else {
                let mut s = String::new();
                std::io::stdin().read_to_string(&mut s)?;
                s
            };
            let key = key.trim();
            if !key.starts_with("sk-ant-") {
                bail!("that doesn't look like an Anthropic API key (expected sk-ant-…)");
            }
            secrets::store_api_key(key)?;
            println!("Saved to the OS keychain.");
        }
        AuthAction::ClearKey => {
            if secrets::delete_api_key()? {
                println!("Removed key from the OS keychain.");
            } else {
                println!("No key stored in the OS keychain.");
            }
        }
        AuthAction::Status => match secrets::api_key() {
            Some((_, KeySource::Env)) => println!("Using ANTHROPIC_API_KEY from the environment."),
            Some((_, KeySource::Keychain)) => println!("Using key from the OS keychain."),
            None => println!("No key. Claude is unavailable; set one with `cs auth set-key`."),
        },
    }
    Ok(())
}

async fn llm_status() -> Result<()> {
    let config = Config::load()?;
    let llm = &config.llm;
    println!("mode: {:?}", llm.mode);
    let local = OllamaClient::new(&llm.ollama_host, &llm.local_model)?;
    let ready = local.is_ready().await;
    println!(
        "local: {} at {} — {}",
        local.model(),
        llm.ollama_host,
        if ready {
            "ready"
        } else {
            "not available (start Ollama and `ollama pull` the model)"
        }
    );
    let claude = match secrets::api_key() {
        Some(_) => format!(
            "{} / {} — key present",
            llm.claude_model, llm.claude_fast_model
        ),
        None => "no API key".into(),
    };
    println!("claude: {claude}");

    let usage = open_store()?.llm_usage().context("reading usage")?;
    if !usage.is_empty() {
        println!(
            "\n{:<14}{:<8}{:>7}{:>8}{:>12}{:>12}",
            "purpose", "backend", "calls", "ok", "in tokens", "out tokens"
        );
        for u in usage {
            println!(
                "{:<14}{:<8}{:>7}{:>8}{:>12}{:>12}",
                u.purpose, u.backend, u.calls, u.ok, u.input_tokens, u.output_tokens
            );
        }
    }
    Ok(())
}

fn glyph(s: TaskStatus) -> &'static str {
    match s {
        TaskStatus::Todo => "○",
        TaskStatus::InProgress => "◐",
        TaskStatus::Blocked => "⊘",
        TaskStatus::Done => "●",
        TaskStatus::Cancelled => "✕",
    }
}

fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_when_rules() {
        assert_eq!(
            split_rule("When testing shop.example.com, wait for #app[data-ready]"),
            (
                "testing shop.example.com".into(),
                "wait for #app[data-ready]".into()
            )
        );
        assert_eq!(
            split_rule("Always run cargo fmt"),
            ("Always run cargo fmt".into(), "Always run cargo fmt".into())
        );
    }

    #[test]
    fn parses_scopes() {
        assert_eq!(
            parse_scope("site:shop.example.com").unwrap(),
            (Scope::Site, "shop.example.com".into())
        );
        assert_eq!(
            parse_scope("global").unwrap(),
            (Scope::Global, String::new())
        );
        assert!(parse_scope("repo").is_err());
        assert!(parse_scope("planet:mars").is_err());
    }
}

#[derive(Subcommand)]
enum RelayAction {
    /// Which relays this Mac uses
    Show,
    /// Use your own relay (`iroh-relay`, e.g. in your AWS account): https://relay.example.com
    Set {
        url: String,
        /// The relay's access token (iroh-relay `access.shared_token`)
        #[arg(long)]
        token: Option<String>,
        /// PEM file of your private CA, if the relay's certificate comes from one
        #[arg(long)]
        ca_file: Option<PathBuf>,
        /// Save it even if it can't be reached right now
        #[arg(long)]
        no_check: bool,
    },
    /// Go back to n0's public relays
    Default,
    /// Try connecting to your relay
    Check,
}

async fn relay(action: RelayAction) -> Result<()> {
    const RESTART: &str = "Quit and reopen Commonshell to use it. Pair phones and browsers again, or set the same relay in the extension (Relay → Host your own).";
    match action {
        RelayAction::Show => {
            let cfg = Config::load()?.sync;
            if !cfg.relay {
                println!("Relays are off: devices only connect over direct addresses.");
            } else if cfg.relay_urls.is_empty() {
                println!("n0's public relays (the default).");
            } else {
                println!("Your own relay: {}", cfg.relay_urls.join(", "));
                println!("Token: {}", if cfg.relay_token().is_some() { "set" } else { "none" });
                if let Some(ca) = &cfg.relay_ca_file {
                    println!("Extra CA: {}", ca.display());
                }
            }
        }
        RelayAction::Set { url, token, ca_file, no_check } => {
            let ca_file = ca_file.map(|p| std::path::absolute(&p)).transpose()?;
            let cfg = cs_core::config::SyncConfig {
                relay_urls: vec![url.clone()],
                relay_token: token.clone(),
                relay_ca_file: ca_file.clone(),
                ..Default::default()
            };
            cs_sync::own_relays(&cfg)?;
            if !no_check {
                eprintln!("Connecting to {url}…");
                cs_sync::check_relay(&cfg).await.context("not saved (add --no-check to save it anyway)")?;
            }
            let path = cs_core::config::set_relay(&[url.clone()], token.as_deref(), ca_file.as_deref())?;
            println!("This Mac now uses your relay {url} (saved in {}). {RESTART}", path.display());
        }
        RelayAction::Default => {
            let path = cs_core::config::set_relay(&[], None, None)?;
            println!("Back on n0's public relays (saved in {}). {RESTART}", path.display());
        }
        RelayAction::Check => {
            let home = cs_sync::check_relay(&Config::load()?.sync).await?;
            println!("ok: connected to {home}");
        }
    }
    Ok(())
}

/// `cs page` output: the URL and title, then one line per heading, element or text.
fn print_scan(out: &serde_json::Value) {
    let head = |a: &str, b: &str| format!("{}  {}", out[a].as_str().unwrap_or(""), out[b].as_str().unwrap_or(""));
    println!("{}", if out.get("app").is_some() { head("app", "screen") } else { head("title", "url") });
    let lines = |key: &str, mark: &str| {
        for l in out[key].as_array().into_iter().flatten().filter_map(|l| l.as_str()) {
            println!("{mark}{l}");
        }
    };
    if out.get("added").is_some() {
        lines("added", "+ ");
        lines("removed", "- ");
        println!("({} lines unchanged)", out["unchanged"].as_u64().unwrap_or(0));
    } else {
        lines("lines", "");
        lines("matches", "");
    }
    if let Some(n) = out["more"].as_u64().filter(|n| *n > 0) {
        println!("… {n} more (use --max)");
    }
}

/// Print an exec result as JSON; a failed command exits non-zero.
fn print_exec(out: &webtest::exec::ExecResult) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(out)?);
    if !out.ok {
        std::process::exit(1);
    }
    Ok(())
}
