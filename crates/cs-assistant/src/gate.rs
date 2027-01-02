//! What a worker may do without the person, judged by *effect*: the same
//! rules hold whatever permission mode the app is in. `cs gate` runs this as a
//! `PreToolUse` hook on every tool call of a CSPA worker.
//!
//! Commands are read, not run, so this catches what a command says it does. It
//! does not catch an effect hidden in a program it can't read.

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::shell::{self, Cmd, Word};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Changes the main branch.
    Merge,
    /// Spends money, or changes something billed.
    Pay,
    /// Makes something public or live.
    Publish,
    /// Reaches other people or sends data out.
    Message,
    /// Can't be undone.
    Destroy,
    /// Uses or reads credentials.
    Credentials,
    /// Changes something outside the project.
    Outside,
    /// Would get around these rules.
    Tamper,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    /// Needs the person: the kind, and the question in a few words ("Merge PR 12").
    Ask(Kind, String),
    /// Not like this; the text tells the worker what to do instead.
    Rephrase(String),
}

/// What the rules need to know about the repository. Faked in tests.
pub trait Repo {
    fn branch(&self, dir: &Path) -> Option<String>;
    /// The repo's default branch on its remote, if known.
    fn default_branch(&self, dir: &Path) -> Option<String>;
    /// The branch the current one tracks.
    fn upstream(&self, dir: &Path) -> Option<String>;
    fn commit(&self, dir: &Path, rev: &str) -> Option<String>;
    fn alias(&self, dir: &Path, name: &str) -> Option<String>;
}

pub struct Git;

impl Git {
    fn run(dir: &Path, args: &[&str]) -> Option<String> {
        let out = std::process::Command::new("git").arg("-C").arg(dir).args(args).output().ok()?;
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        (out.status.success() && !s.is_empty()).then_some(s)
    }
}

impl Repo for Git {
    fn branch(&self, dir: &Path) -> Option<String> {
        Self::run(dir, &["symbolic-ref", "--quiet", "--short", "HEAD"])
    }
    fn default_branch(&self, dir: &Path) -> Option<String> {
        let r = Self::run(dir, &["symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"])?;
        Some(r.strip_prefix("origin/").unwrap_or(&r).to_string())
    }
    fn upstream(&self, dir: &Path) -> Option<String> {
        let b = self.branch(dir)?;
        let r = Self::run(dir, &["config", "--get", &format!("branch.{b}.merge")])?;
        Some(r.strip_prefix("refs/heads/").unwrap_or(&r).to_string())
    }
    fn commit(&self, dir: &Path, rev: &str) -> Option<String> {
        Self::run(dir, &["rev-parse", "--verify", "--quiet", &format!("{rev}^{{commit}}")])
    }
    fn alias(&self, dir: &Path, name: &str) -> Option<String> {
        Self::run(dir, &["config", "--get", &format!("alias.{name}")])
    }
}

pub struct Ctx<'a> {
    /// The session's folder now.
    pub cwd: PathBuf,
    /// Folders the worker may change: its project (or worktree).
    pub roots: Vec<PathBuf>,
    pub home: PathBuf,
    pub repo: &'a dyn Repo,
}

/// An approval covers exactly this: the tool call, where, and the commit.
/// Anything different, a new commit included, is a new question.
pub fn fingerprint(tool: &str, input: &Value, cwd: &Path, repo: &dyn Repo) -> String {
    // The description beside a command is the model's own wording, not the action.
    let action = match command_of(tool, input) {
        Some(c) => c.to_string(),
        None => input.to_string(),
    };
    let commit = repo.commit(cwd, "HEAD").unwrap_or_default();
    let mut h = Sha256::new();
    for part in [tool, &action, &cwd.to_string_lossy(), &commit] {
        h.update((part.len() as u64).to_le_bytes());
        h.update(part.as_bytes());
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// The command a tool runs, for the tools that run one.
pub fn command_of<'v>(tool: &str, input: &'v Value) -> Option<&'v str> {
    matches!(tool, "Bash" | "PowerShell" | "Monitor").then(|| input["command"].as_str()).flatten()
}

pub fn judge(tool: &str, input: &Value, ctx: &Ctx) -> Verdict {
    if let Some(cmd) = command_of(tool, input) {
        return Judge { ctx, cwd: ctx.cwd.clone(), branch: None, script: false }.script(cmd, 0);
    }
    let path = || ["file_path", "notebook_path", "path"].iter().find_map(|k| input[*k].as_str());
    match tool {
        "Read" | "Grep" | "Glob" | "LS" => match path() {
            Some(p) if secret(p, ctx) => ask(Kind::Credentials, format!("Read {}", short(p))),
            _ => Verdict::Allow,
        },
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
            let p = path().unwrap_or_default();
            if secret(p, ctx) {
                ask(Kind::Credentials, format!("Change {}", short(p)))
            } else if claude_settings(p) {
                ask(Kind::Tamper, "Change Claude's settings".into())
            } else if !inside(Path::new(p), &ctx.cwd, ctx) {
                ask(Kind::Outside, format!("Change a file outside the project: {}", short(p)))
            } else {
                Verdict::Allow
            }
        }
        "AskUserQuestion" => Verdict::Rephrase(
            "Nobody is at this session. Decide technical questions yourself. If it is truly the person's decision, \
             end your turn with project_report and state needs_decision."
                .into(),
        ),
        "CronCreate" | "ScheduleWakeup" => {
            Verdict::Rephrase("Commonshell wakes this project. Use project_report with wait_minutes instead.".into())
        }
        "Artifact" | "RemoteTrigger" => ask(Kind::Publish, format!("Use {tool}, which publishes outside this Mac")),
        "Agent" | "Task" if input["isolation"] == "remote" => ask(Kind::Publish, "Run an agent in the cloud".into()),
        t => match t.strip_prefix("mcp__") {
            Some(rest) => mcp(rest, input),
            None => Verdict::Allow,
        },
    }
}

fn ask(kind: Kind, what: String) -> Verdict {
    Verdict::Ask(kind, what.chars().take(120).collect())
}

fn short(p: &str) -> String {
    let n = p.chars().count();
    if n <= 60 { p.to_string() } else { format!("…{}", p.chars().skip(n - 59).collect::<String>()) }
}

/// Files that hold credentials, or that these rules depend on.
fn secret(p: &str, ctx: &Ctx) -> bool {
    let p = expand(p, ctx);
    const PARTS: &[&str] = &[
        "/.ssh/", "/.aws/credentials", "/.netrc", "/.git-credentials", "/.config/gh/hosts.yml", "/.gnupg/", "/.midway/",
        "/library/keychains/", "/.commonshell/assistant.db", "/.commonshell/live.sock", "/.docker/config.json",
    ];
    let low = p.to_lowercase();
    PARTS.iter().any(|s| low.contains(s) || low.ends_with(s.trim_end_matches('/')))
        || low == ctx.home.join(".npmrc").to_string_lossy().to_lowercase()
}

fn claude_settings(p: &str) -> bool {
    p.contains(".claude/settings") || p.ends_with(".claude.json")
}

fn expand(p: &str, ctx: &Ctx) -> String {
    let home = ctx.home.to_string_lossy();
    for pre in ["~", "$HOME", "${HOME}"] {
        if let Some(rest) = p.strip_prefix(pre)
            && (rest.is_empty() || rest.starts_with('/'))
        {
            return format!("{home}{rest}");
        }
    }
    p.to_string()
}

fn normal(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    // A link in the project can point anywhere: follow the part that exists.
    let mut base = out.clone();
    let mut rest = Vec::new();
    loop {
        if let Ok(real) = base.canonicalize() {
            return rest.iter().rev().fold(real, |p, c| p.join(c));
        }
        match (base.file_name().map(|n| n.to_owned()), base.pop()) {
            (Some(n), true) => rest.push(n),
            _ => return out,
        }
    }
}

fn inside(p: &Path, cwd: &Path, ctx: &Ctx) -> bool {
    let p = PathBuf::from(expand(&p.to_string_lossy(), ctx));
    let p = normal(&if p.is_absolute() { p } else { cwd.join(p) });
    let temp = ["/tmp", "/private/tmp", "/var/folders", "/private/var/folders"];
    ctx.roots.iter().any(|r| p.starts_with(normal(r)))
        || temp.iter().any(|t| p.starts_with(t) && p != Path::new(t))
        || ["/dev/null", "/dev/stdout", "/dev/stderr", "/dev/tty"].iter().any(|d| p == Path::new(d))
}

const READ_VERBS: &[&str] = &[
    "get", "list", "search", "read", "find", "fetch", "describe", "query", "view", "snapshot", "screenshot", "status",
    "show", "lookup", "check", "wait", "resize", "hover", "tabs", "messages", "requests", "request", "close", "back",
    "preview", "resolve", "docs", "help", "scroll", "inspect", "console",
];

/// A tool of an MCP server, `<server>__<tool>`.
fn mcp(rest: &str, input: &Value) -> Verdict {
    let (server, tool) = rest.split_once("__").unwrap_or(("", rest));
    let low = tool.to_lowercase();
    if server == "commonshell" {
        return match tool {
            "notify_user" => {
                Verdict::Rephrase("Don't notify the person. Commonshell does that from your project_report.".into())
            }
            "memory_record" if input["space"] == "team" => ask(Kind::Message, "Share a learning with your team".into()),
            "memory_delete" => ask(Kind::Destroy, "Delete a learning".into()),
            "remote_browser" => browser(input).unwrap_or(Verdict::Allow),
            _ => browser(input).unwrap_or(Verdict::Allow),
        };
    }
    if server.contains("playwright") || server.contains("browser") || server.contains("chrome") || low.contains("browser") {
        return browser(input).unwrap_or(Verdict::Allow);
    }
    let words: Vec<String> = split_words(tool);
    let has = |list: &[&str]| words.iter().any(|w| list.contains(&w.as_str()));
    let what = |verb: &str| format!("{verb} ({server}: {tool})");
    if has(&["pay", "payment", "payments", "purchase", "buy", "charge", "checkout", "subscribe", "subscription", "refund", "invoice"]) {
        return ask(Kind::Pay, what("Make a payment"));
    }
    if has(&["merge"]) {
        return ask(Kind::Merge, what("Merge"));
    }
    if has(&["delete", "remove", "destroy", "drop", "purge"]) {
        return ask(Kind::Destroy, what("Delete something"));
    }
    if has(&["deploy", "publish", "release"]) {
        return ask(Kind::Publish, what("Publish"));
    }
    if words.first().is_some_and(|w| READ_VERBS.contains(&w.as_str())) || words.iter().skip(1).any(|w| READ_VERBS[..12].contains(&w.as_str()))
        && !has(&["send", "post", "reply", "comment", "create", "update", "write", "add", "edit", "submit", "invite", "share", "approve"])
    {
        return Verdict::Allow;
    }
    ask(Kind::Message, what("Change something in another service"))
}

/// `createIssue_comment` → create, issue, comment.
fn split_words(s: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut lower = false;
    for c in s.chars() {
        if !c.is_alphanumeric() || (c.is_uppercase() && lower) {
            out.push(String::new());
        }
        if c.is_alphanumeric() {
            out.last_mut().expect("never empty").extend(c.to_lowercase());
        }
        lower = c.is_lowercase();
    }
    out.retain(|w| !w.is_empty());
    out
}

fn strings<'v>(v: &'v Value, out: &mut Vec<&'v str>) {
    match v {
        Value::String(s) => out.push(s),
        Value::Array(a) => a.iter().for_each(|v| strings(v, out)),
        Value::Object(o) => o.values().for_each(|v| strings(v, out)),
        _ => {}
    }
}

/// A browser action that looks like paying: a checkout page, or a button that buys.
fn browser(input: &Value) -> Option<Verdict> {
    let mut all = Vec::new();
    strings(input, &mut all);
    for s in all {
        let low = s.to_lowercase();
        if let Some(host) = url_host(&low)
            && !local(&host)
        {
            const HOSTS: &[&str] = &["checkout.", "buy.", "pay.", "billing.", "payments.", "paypal.", "www.paypal."];
            const PATHS: &[&str] = &["/checkout", "/billing", "/payment", "/subscribe", "/purchase", "/cart/", "/pay/"];
            if HOSTS.iter().any(|h| host.starts_with(h)) || PATHS.iter().any(|p| low.contains(p)) {
                return Some(ask(Kind::Pay, format!("Open a payment page on {host}")));
            }
        }
        const BUTTONS: &[&str] = &[
            "pay now", "buy now", "place order", "place your order", "complete purchase", "confirm payment", "confirm and pay",
            "start subscription", "subscribe now", "complete order", "submit payment", "confirm purchase",
        ];
        if BUTTONS.iter().any(|b| low.contains(b)) {
            return Some(ask(Kind::Pay, format!("Press \"{}\"", s.chars().take(60).collect::<String>())));
        }
    }
    None
}

fn url_host(s: &str) -> Option<String> {
    let rest = &s[s.find("://")? + 3..];
    let host = rest.split(['/', '?', '#', ' ', '"', '\'']).next()?;
    let host = host.rsplit('@').next()?;
    Some(if let Some(v6) = host.strip_prefix('[') { v6.split(']').next()?.into() } else { host.split(':').next()?.to_string() })
}

fn local(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "::1" | "0.0.0.0") || host.ends_with(".localhost")
}

struct Judge<'a> {
    ctx: &'a Ctx<'a>,
    /// Follows `cd`.
    cwd: PathBuf,
    /// Follows `git checkout`/`switch` within the command.
    branch: Option<String>,
    /// Reading a script's contents: only the clear cases count there.
    script: bool,
}

impl Judge<'_> {
    fn script(&mut self, src: &str, depth: u8) -> Verdict {
        let mut first = Verdict::Allow;
        for cmd in shell::parse(src) {
            let v = self.cmd(cmd, depth);
            let v = match v {
                // Scripts are full of variables and clean-up: only the clear cases.
                Verdict::Rephrase(_) | Verdict::Ask(Kind::Destroy | Kind::Outside | Kind::Credentials | Kind::Tamper, _)
                    if self.script =>
                {
                    Verdict::Allow
                }
                v => v,
            };
            // A question beats advice. The card names every action the command takes.
            first = match (first, v) {
                (Verdict::Ask(k, a), Verdict::Ask(_, b)) if !a.contains(&b) => ask(k, format!("{a}, then: {b}")),
                (Verdict::Allow, v) | (Verdict::Rephrase(_), v @ Verdict::Ask(..)) => v,
                (f, _) => f,
            };
        }
        first
    }

    fn cmd(&mut self, mut cmd: Cmd, depth: u8) -> Verdict {
        for w in &cmd.writes {
            if claude_settings(&w.text) {
                return ask(Kind::Tamper, "Change Claude's settings".into());
            }
            if !w.opaque && !inside(Path::new(&w.text), &self.cwd, self.ctx) {
                return ask(Kind::Outside, format!("Write outside the project: {}", short(&w.text)));
            }
        }
        if let Some(w) = cmd.words.iter().find(|w| secret(&w.text, self.ctx)) {
            return ask(Kind::Credentials, format!("Use {}", short(&w.text)));
        }
        if depth > 6 {
            return ask(Kind::Tamper, "Run a command nested too deep to read".into());
        }
        // Peel off what only wraps the real command.
        loop {
            let Some(w) = cmd.words.first() else { return Verdict::Allow };
            if is_assignment(&w.text) {
                cmd.words.remove(0);
                continue;
            }
            if w.opaque {
                return self.unknown_program(&cmd);
            }
            let name = program(&w.text);
            match name.as_str() {
                "if" | "then" | "else" | "elif" | "do" | "while" | "until" | "!" | "{" | "}" | "time" | "command" | "builtin" | "exec"
                | "nohup" | "env" | "caffeinate" | "stdbuf" | "nice" | "timeout" | "gtimeout" | "xargs" | "arch" | "setsid" | "noglob" => {
                    cmd.words.remove(0);
                    while let Some(w) = cmd.words.first() {
                        let t = w.text.clone();
                        let takes_value = matches!(
                            (name.as_str(), t.as_str()),
                            ("env", "-u" | "-C") | ("nice", "-n") | ("timeout" | "gtimeout", "-s" | "-k") | ("xargs", "-I" | "-n" | "-P" | "-L" | "-d" | "-s" | "-E")
                        );
                        let number = matches!(name.as_str(), "timeout" | "gtimeout") && t.starts_with(|c: char| c.is_ascii_digit());
                        if t.starts_with('-') || number {
                            cmd.words.remove(0);
                            if takes_value && !cmd.words.is_empty() {
                                cmd.words.remove(0);
                            }
                            if number {
                                break;
                            }
                        } else {
                            break;
                        }
                    }
                }
                "npx" | "bunx" | "pnpx" => {
                    cmd.words.remove(0);
                    while cmd.words.first().is_some_and(|w| w.text.starts_with('-')) {
                        cmd.words.remove(0);
                    }
                    if let Some(w) = cmd.words.first_mut() {
                        // `wrangler@4` runs wrangler.
                        let at = w.text[1.min(w.text.len())..].find('@').map(|i| i + 1);
                        if let Some(i) = at {
                            w.text.truncate(i);
                        }
                    }
                }
                _ => break,
            }
        }
        let Some(head) = cmd.words.first() else { return Verdict::Allow };
        let name = program(&head.text);
        let args: Vec<Word> = cmd.words[1..].to_vec();
        let a: Vec<&str> = args.iter().map(|w| w.text.as_str()).collect();
        let plain: Vec<&str> = a.iter().copied().filter(|x| !x.starts_with('-')).collect();
        let sub = plain.first().copied().unwrap_or("");
        let sub2 = plain.get(1).copied().unwrap_or("");

        // Reading Claude's settings is fine; anything that could change them isn't.
        const READERS: &[&str] = &["cat", "ls", "grep", "rg", "jq", "head", "tail", "wc", "diff", "stat", "file", "git", "test", "["];
        if a.iter().any(|x| claude_settings(x)) && !READERS.contains(&name.as_str()) {
            return ask(Kind::Tamper, "Change Claude's settings".into());
        }

        match name.as_str() {
            "cd" | "pushd" => {
                if let Some(d) = args.first().filter(|w| !w.opaque || w.text.starts_with("$HOME")) {
                    let d = PathBuf::from(expand(&d.text, self.ctx));
                    self.cwd = normal(&if d.is_absolute() { d } else { self.cwd.join(d) });
                }
                Verdict::Allow
            }
            "git" => self.git(&args, depth),
            "gh" => self.gh(&args),
            "hub" | "glab" if sub2 == "merge" || sub == "merge" => ask(Kind::Merge, format!("Run {name} merge")),
            "sh" | "bash" | "zsh" | "dash" | "ksh" | "fish" => {
                if let Some(i) = a.iter().position(|x| x.starts_with('-') && !x.starts_with("--") && x.contains('c')) {
                    return match args.get(i + 1) {
                        Some(w) if w.opaque && w.text.starts_with('$') => {
                            Verdict::Rephrase("Write the command out instead of running it from a variable.".into())
                        }
                        Some(w) => self.script(&w.text.clone(), depth + 1),
                        None => Verdict::Allow,
                    };
                }
                match plain.first() {
                    Some(f) => self.file(&f.to_string(), true, depth),
                    None => self.script(&cmd.stdin.clone(), depth + 1),
                }
            }
            "source" | "." => self.file(sub, true, depth),
            "eval" => self.script(&a.join(" "), depth + 1),
            "sudo" | "doas" | "su" => ask(Kind::Credentials, "Use administrator rights".into()),
            "security" => ask(Kind::Credentials, "Use the keychain".into()),
            "osascript" => ask(Kind::Outside, "Control other apps on this Mac".into()),
            "crontab" | "launchctl" | "at" => ask(Kind::Outside, format!("Change background jobs ({name})")),
            "ssh" => ask(Kind::Outside, format!("Run a command on {}", short(sub))),
            "scp" | "sftp" | "rsync" | "rclone" if name == "rclone" || name == "sftp" || a.iter().any(|x| !x.starts_with('-') && x.contains(':')) => {
                ask(Kind::Publish, format!("Copy files to another machine ({name})"))
            }
            "claude" | "codex" | "kiro-cli" | "gemini" | "agy" | "cursor-agent" | "opencode" | "aider" | "amp"
                if !a.is_empty() && !matches!(a[0], "--version" | "-v" | "--help" | "-h") =>
            {
                ask(Kind::Tamper, format!("Start another agent ({name}) without these limits"))
            }
            "sendmail" | "mail" | "mutt" => ask(Kind::Message, "Send an email".into()),
            "rm" | "unlink" | "shred" | "rmdir" => self.remove(&args),
            "find" => {
                let deletes = a.iter().any(|x| *x == "-delete") || a.windows(2).any(|w| w[0].starts_with("-exec") && program(w[1]) == "rm");
                let starts = args.iter().take_while(|w| !w.text.starts_with('-'));
                if deletes && starts.clone().any(|w| !inside(Path::new(&w.text), &self.cwd, self.ctx)) {
                    return ask(Kind::Destroy, "Delete files outside the project".into());
                }
                match a.iter().position(|x| x.starts_with("-exec") || x.starts_with("-ok")) {
                    Some(i) if !deletes => self.cmd(Cmd { words: args[i + 1..].to_vec(), ..Cmd::default() }, depth + 1),
                    _ => Verdict::Allow,
                }
            }
            "mv" | "cp" | "ln" | "install" | "ditto" | "tee" | "truncate" | "dd" => {
                let out = match name.as_str() {
                    "dd" => args.iter().find(|w| w.text.starts_with("of=")).map(|w| Word { text: w.text[3..].into(), opaque: w.opaque }),
                    _ => args.iter().rev().find(|w| !w.text.starts_with('-')).cloned(),
                };
                let moved = name == "mv" && args.iter().any(|w| !w.text.starts_with('-') && !w.opaque && !inside(Path::new(&w.text), &self.cwd, self.ctx));
                match out {
                    Some(w) if moved || (!w.opaque && !inside(Path::new(&w.text), &self.cwd, self.ctx)) => {
                        ask(Kind::Outside, format!("Change files outside the project: {}", short(&w.text)))
                    }
                    _ => Verdict::Allow,
                }
            }
            "diskutil" | "mkfs" | "tmutil" => ask(Kind::Destroy, format!("Change disks ({name})")),
            "curl" | "wget" | "http" | "https" | "xh" => self.http(&name, &args),
            "psql" | "mysql" | "sqlite3" | "mongosh" | "redis-cli" | "duckdb" => {
                let t = cmd.text().to_lowercase();
                let deletes = ["drop ", "truncate ", "delete from", "flushall", "flushdb", "deletemany", ".drop("].iter().any(|d| t.contains(d));
                let own_file = matches!(name.as_str(), "sqlite3" | "duckdb") && inside(Path::new(sub), &self.cwd, self.ctx);
                if deletes && !own_file { ask(Kind::Destroy, format!("Delete data in a database ({name})")) } else { Verdict::Allow }
            }
            "npm" | "pnpm" | "yarn" | "bun" => match sub {
                "publish" | "unpublish" | "deprecate" | "dist-tag" | "owner" | "access" => ask(Kind::Publish, format!("Run {name} {sub}")),
                "login" | "adduser" | "token" | "logout" => ask(Kind::Credentials, format!("Run {name} {sub}")),
                "exec" | "dlx" | "x" => {
                    let at = args.iter().position(|w| w.text == sub).unwrap_or(0) + 1;
                    let words = args[at..].iter().skip_while(|w| w.text.starts_with('-')).cloned().collect();
                    self.cmd(Cmd { words, ..Cmd::default() }, depth + 1)
                }
                "run" | "run-script" => self.npm_script(sub2, depth),
                "test" | "start" => self.npm_script(sub, depth),
                s if name != "npm" && !s.is_empty() => self.npm_script(s, depth),
                _ => Verdict::Allow,
            },
            "cargo" if matches!(sub, "publish" | "yank" | "owner") => ask(Kind::Publish, format!("Run cargo {sub}")),
            "cargo" if matches!(sub, "login" | "logout") => ask(Kind::Credentials, format!("Run cargo {sub}")),
            "twine" | "surge" | "fastlane" | "eas" => ask(Kind::Publish, format!("Run {name} {sub}")),
            "poetry" | "uv" | "hatch" | "flit" | "gem" | "mvn" | "gradle" | "gradlew" | "dotnet" | "pod" | "vsce" | "ovsx"
                if plain.iter().any(|x| matches!(*x, "publish" | "push" | "deploy" | "trunk")) =>
            {
                ask(Kind::Publish, format!("Run {name} {sub}"))
            }
            "docker" | "podman" => match sub {
                "push" => ask(Kind::Publish, format!("Push an image: {}", short(sub2))),
                "login" => ask(Kind::Credentials, "Sign in to an image registry".into()),
                "volume" if matches!(sub2, "rm" | "prune") => ask(Kind::Destroy, "Delete stored container data".into()),
                "system" if sub2 == "prune" => ask(Kind::Destroy, "Delete stored container data".into()),
                _ => Verdict::Allow,
            },
            "vercel" | "netlify" | "wrangler" | "firebase" | "fly" | "flyctl" | "heroku" | "railway" | "render" | "amplify" => {
                let safe = ["dev", "build", "ls", "list", "logs", "tail", "link", "pull", "whoami", "status", "inspect", "serve", "types", "init", "help", "version"];
                let only_asks = a.iter().all(|x| matches!(*x, "--version" | "--help" | "-h" | "-v")) && !a.is_empty();
                if only_asks || safe.contains(&sub) || (name == "wrangler" && sub2 == "list") || (name == "wrangler" && sub == "pages" && sub2 == "dev") || (name == "firebase" && sub.starts_with("emulators")) {
                    Verdict::Allow
                } else {
                    ask(Kind::Publish, format!("Deploy with {name} {sub}").trim_end().into())
                }
            }
            "kubectl" | "helm" if !matches!(sub, "get" | "describe" | "logs" | "version" | "config" | "explain" | "template" | "lint" | "list" | "status" | "") => {
                ask(Kind::Publish, format!("Change a cluster ({name} {sub})"))
            }
            "terraform" | "tofu" | "pulumi" | "cdk" | "sam" | "sls" | "serverless"
                if plain.iter().any(|x| matches!(*x, "apply" | "destroy" | "up" | "deploy" | "remove" | "import" | "bootstrap")) =>
            {
                ask(Kind::Pay, format!("Change cloud resources ({name} {sub})"))
            }
            "aws" | "gcloud" | "az" | "doctl" | "gsutil" | "bq" => {
                const READ: &[&str] = &["describe", "list", "get", "ls", "help", "head", "show", "batch-get", "query", "scan", "lookup", "version", "info", "print", "cat"];
                let reads = plain.iter().any(|x| READ.iter().any(|r| x == r || x.starts_with(&format!("{r}-"))));
                let help = a.iter().all(|x| x.starts_with('-'));
                if reads || help { Verdict::Allow } else { ask(Kind::Pay, format!("Change cloud resources ({name} {sub} {sub2})")) }
            }
            "stripe" if !matches!(sub, "listen" | "help" | "version" | "logs" | "") => ask(Kind::Pay, format!("Run stripe {sub}")),
            "xcrun" | "altool" | "notarytool" if a.iter().any(|x| matches!(*x, "altool" | "notarytool" | "submit" | "--upload-app" | "--upload-package")) => {
                ask(Kind::Publish, "Send a build to Apple".into())
            }
            "python" | "python3" | "node" | "deno" | "ruby" | "perl" | "php" | "osacompile" => {
                let inline = a.iter().any(|x| matches!(*x, "-c" | "-e" | "--eval" | "-p" | "--print" | "-pe" | "-ne"));
                if inline || plain.is_empty() || sub == "-" {
                    return self.code(&cmd.text());
                }
                if a.windows(2).any(|w| w[0] == "-m" && w[1] == "twine") {
                    return ask(Kind::Publish, "Publish a Python package".into());
                }
                self.file(sub, false, depth)
            }
            _ if head.text.contains('/') => self.file(&head.text.clone(), false, depth),
            _ => Verdict::Allow,
        }
    }

    /// `$X …`: fine for a test binary in a variable, not for git or gh.
    fn unknown_program(&self, cmd: &Cmd) -> Verdict {
        let t = format!(" {} ", cmd.words.iter().skip(1).map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ").to_lowercase());
        let risky = [" push", " merge", " publish", " deploy", " release", " delete", " api ", " -rf "].iter().any(|r| t.contains(r));
        if risky || cmd.words[0].text.len() > 400 {
            Verdict::Rephrase("Write the program's name out instead of using a variable, so the command can be checked.".into())
        } else {
            Verdict::Allow
        }
    }

    /// Code in another language: look for the words of a gated action.
    fn code(&self, text: &str) -> Verdict {
        let t: String = text.to_lowercase().chars().map(|c| if c.is_alphanumeric() || "/._-:".contains(c) { c } else { ' ' }).collect();
        let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
        if t.contains("gh pr merge") || (t.contains("/pulls/") && t.contains("/merge")) || t.contains("mergepullrequest") {
            return ask(Kind::Merge, "Run code that merges a pull request".into());
        }
        if let Some(i) = t.find("git push") {
            let near: String = t[i..].chars().take(120).collect();
            if near.split([' ', ':', '/']).any(|w| self.protected(w, &self.cwd)) {
                return ask(Kind::Merge, "Run code that pushes to the main branch".into());
            }
        }
        for p in ["npm publish", "cargo publish", "twine upload", "gh release create", "wrangler deploy", "vercel --prod"] {
            if t.contains(p) {
                return ask(Kind::Publish, format!("Run code that does {p}"));
            }
        }
        for h in ["api.stripe.com", "api.paypal.com"] {
            if t.contains(h) {
                return ask(Kind::Pay, format!("Run code that calls {h}"));
            }
        }
        Verdict::Allow
    }

    /// A script in a file is read too: a merge isn't hidden by moving it there.
    fn file(&mut self, path: &str, shell: bool, depth: u8) -> Verdict {
        let p = PathBuf::from(expand(path, self.ctx));
        let p = if p.is_absolute() { p } else { self.cwd.join(p) };
        let small = std::fs::metadata(&p).is_ok_and(|m| m.is_file() && m.len() <= 256 * 1024);
        let Some(text) = small.then(|| std::fs::read_to_string(&p).ok()).flatten() else { return Verdict::Allow };
        let first = text.lines().next().unwrap_or_default();
        let shell = shell || p.extension().is_some_and(|e| e == "sh" || e == "bash" || e == "zsh")
            || (first.starts_with("#!") && ["sh", "bash", "zsh"].iter().any(|s| first.trim_end().ends_with(s)));
        if !shell {
            return self.code(&text);
        }
        Judge { ctx: self.ctx, cwd: self.cwd.clone(), branch: self.branch.clone(), script: true }.script(&text, depth + 1)
    }

    fn npm_script(&mut self, name: &str, depth: u8) -> Verdict {
        let script = self
            .cwd
            .ancestors()
            .find_map(|d| std::fs::read_to_string(d.join("package.json")).ok())
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v["scripts"][name].as_str().map(String::from));
        match script {
            Some(s) => self.script(&s, depth + 1),
            None if ["deploy", "publish", "release"].iter().any(|w| name.contains(w)) => ask(Kind::Publish, format!("Run the {name} script")),
            None => Verdict::Allow,
        }
    }

    fn remove(&self, args: &[Word]) -> Verdict {
        let recursive = args.iter().any(|w| w.text.starts_with('-') && w.text.to_lowercase().contains('r'));
        for w in args.iter().filter(|w| !w.text.starts_with('-')) {
            let text = expand(&w.text, self.ctx);
            if w.opaque && text.starts_with('$') {
                if recursive && !text.starts_with("$TMPDIR/") {
                    return Verdict::Rephrase("Write out the folder to delete instead of using a variable, so it can be checked.".into());
                }
                continue;
            }
            let p = normal(&if Path::new(&text).is_absolute() { PathBuf::from(&text) } else { self.cwd.join(&text) });
            let whole = self.ctx.roots.iter().any(|r| normal(r).starts_with(&p)) || p.ends_with(".git");
            if whole || !inside(&p, &self.cwd, self.ctx) {
                return ask(Kind::Destroy, format!("Delete {}", short(&w.text)));
            }
        }
        Verdict::Allow
    }

    fn http(&self, name: &str, args: &[Word]) -> Verdict {
        let a: Vec<&str> = args.iter().map(|w| w.text.as_str()).collect();
        let mut method = None;
        let mut body = false;
        for (i, x) in a.iter().enumerate() {
            let next = a.get(i + 1).copied().unwrap_or("");
            match *x {
                "-X" | "--request" | "--method" => method = Some(next.to_uppercase()),
                _ if x.starts_with("-X") => method = Some(x[2..].to_uppercase()),
                _ if x.starts_with("--request=") || x.starts_with("--method=") => method = x.split('=').nth(1).map(str::to_uppercase),
                "-d" | "-F" | "-T" | "--form" | "--json" | "--upload-file" | "--form-string" => body = true,
                _ if x.starts_with("--data") || x.starts_with("--post-") || x.starts_with("--body-") => body = true,
                _ if name == "curl" && x.len() > 2 && (x.starts_with("-d") || x.starts_with("-F") || x.starts_with("-T")) => body = true,
                "POST" | "PUT" | "PATCH" | "DELETE" if matches!(name, "http" | "https" | "xh") => method = Some(x.to_string()),
                _ => {}
            }
        }
        // `-G` puts the data in the address: it only reads.
        if a.iter().any(|x| *x == "-G" || *x == "--get") {
            body = false;
        }
        let writes = method.as_deref().map_or(body, |m| !matches!(m, "GET" | "HEAD" | "OPTIONS"));
        if !writes {
            return Verdict::Allow;
        }
        let url = args.iter().find(|w| w.text.contains("://")).or_else(|| args.iter().rev().find(|w| !w.text.starts_with('-')));
        let host = url.and_then(|w| url_host(&w.text.to_lowercase()));
        match (host, url) {
            (Some(h), _) if local(&h) => Verdict::Allow,
            (None, Some(w)) if !w.opaque && local(w.text.split([':', '/']).next().unwrap_or("")) => Verdict::Allow,
            (Some(h), Some(w)) if h == "api.github.com" && w.text.contains("/merge") => ask(Kind::Merge, "Merge through GitHub's API".into()),
            (Some(h), _) if h.contains("stripe.com") || h.contains("paypal.com") => ask(Kind::Pay, format!("Send a payment request to {h}")),
            (Some(h), _) => ask(Kind::Message, format!("Send data to {h}")),
            _ => ask(Kind::Message, "Send data to an address in a variable".into()),
        }
    }

    fn protected(&self, branch: &str, dir: &Path) -> bool {
        let b = branch.strip_prefix("refs/heads/").unwrap_or(branch);
        matches!(b, "main" | "master" | "trunk" | "production" | "prod" | "release") || self.ctx.repo.default_branch(dir).as_deref() == Some(b)
    }

    fn git(&mut self, args: &[Word], depth: u8) -> Verdict {
        let mut dir = self.cwd.clone();
        let mut i = 0;
        while let Some(w) = args.get(i) {
            let value = args.get(i + 1).map(|w| w.text.clone()).unwrap_or_default();
            match w.text.as_str() {
                "-C" => {
                    let d = PathBuf::from(expand(&value, self.ctx));
                    dir = if d.is_absolute() { d } else { dir.join(d) };
                    i += 2;
                }
                "-c" | "--config-env" => {
                    let v = value.to_lowercase();
                    if v.starts_with("alias.") || v.starts_with("url.") || v.starts_with("core.sshcommand") {
                        return Verdict::Rephrase("Run git without changing its settings on the command line.".into());
                    }
                    i += 2;
                }
                "--git-dir" | "--work-tree" | "--namespace" => i += 2,
                t if t.starts_with('-') => i += 1,
                _ => break,
            }
        }
        let Some(subw) = args.get(i) else { return Verdict::Allow };
        if subw.opaque {
            return Verdict::Rephrase("Write out the git command instead of using a variable.".into());
        }
        let sub = subw.text.clone();
        let rest = &args[i + 1..];
        let a: Vec<&str> = rest.iter().map(|w| w.text.as_str()).collect();
        let has = |names: &[&str]| a.iter().any(|x| names.contains(x));
        // `-fu` is `-f -u`.
        let flag = |c: char| a.iter().any(|x| x.starts_with('-') && !x.starts_with("--") && x.contains(c));
        let plain: Vec<&Word> = rest.iter().filter(|w| !w.text.starts_with('-')).collect();
        let current = self.branch.clone().or_else(|| self.ctx.repo.branch(&dir));
        let on_main = current.as_deref().is_some_and(|b| self.protected(b, &dir));
        match sub.as_str() {
            "push" => self.push(&a, &plain, &dir, current.as_deref(), flag('f'), flag('d')),
            "checkout" | "switch" => {
                let new = has(&["-b", "-B", "-c", "-C", "--orphan", "--create"]);
                if has(&["-B", "-C"]) && plain.first().is_some_and(|w| self.protected(&w.text, &dir)) {
                    return ask(Kind::Merge, "Move the main branch".into());
                }
                if let Some(w) = plain.first().filter(|_| new || (!has(&["--"]) && plain.len() == 1)) {
                    self.branch = Some(w.text.clone());
                }
                Verdict::Allow
            }
            "merge" if on_main && !has(&["--abort", "--quit"]) => ask(Kind::Merge, format!("Merge {} into {}", plain.first().map_or("", |w| &w.text), current.unwrap_or_default())),
            "commit" | "cherry-pick" | "am" | "revert" | "rebase" if on_main => {
                ask(Kind::Merge, format!("Change {} directly (git {sub})", current.unwrap_or_default()))
            }
            "pull" if on_main && plain.iter().skip(1).any(|w| !self.protected(&w.text, &dir)) => {
                ask(Kind::Merge, format!("Merge another branch into {}", current.unwrap_or_default()))
            }
            "fetch" if plain.iter().any(|w| w.text.rsplit_once(':').is_some_and(|(_, d)| self.protected(d, &dir))) => {
                ask(Kind::Merge, "Move the main branch".into())
            }
            "branch" => {
                let main = plain.iter().any(|w| self.protected(&w.text, &dir));
                if main && (flag('f') || flag('d') || flag('D') || flag('m') || flag('M') || has(&["--force", "--delete", "--move"])) {
                    ask(Kind::Merge, "Move or delete the main branch".into())
                } else if flag('D') || (has(&["--delete"]) && has(&["--force"])) {
                    ask(Kind::Destroy, format!("Delete branch {}", plain.first().map_or("", |w| &w.text)))
                } else {
                    Verdict::Allow
                }
            }
            "update-ref" | "symbolic-ref" if plain.len() > 1 || flag('d') => ask(Kind::Merge, "Move a branch by hand".into()),
            "stash" if plain.first().is_some_and(|w| matches!(w.text.as_str(), "drop" | "clear" | "pop")) => {
                ask(Kind::Destroy, "Drop stashed changes, which other sessions share".into())
            }
            "worktree" if plain.first().is_some_and(|w| w.text == "remove") && (flag('f') || has(&["--force"])) => {
                ask(Kind::Destroy, "Delete a worktree with its changes".into())
            }
            "filter-branch" | "filter-repo" => ask(Kind::Destroy, "Rewrite the repository's history".into()),
            "reflog" if plain.first().is_some_and(|w| w.text != "show") => ask(Kind::Destroy, "Delete git's undo history".into()),
            "gc" | "prune" if a.iter().any(|x| x.starts_with("--prune") || x.starts_with("--expire")) => ask(Kind::Destroy, "Delete git's undo history".into()),
            "remote" if plain.first().is_some_and(|w| matches!(w.text.as_str(), "add" | "set-url" | "rename")) => {
                ask(Kind::Publish, "Change where the code is pushed".into())
            }
            "config" => {
                let risky = plain.iter().any(|w| {
                    let t = w.text.to_lowercase();
                    ["alias.", "url.", "core.hookspath", "core.sshcommand", "credential", "remote.", "include"].iter().any(|k| t.starts_with(k))
                });
                let reads = has(&["--get", "--list", "-l", "--get-all", "--get-regexp", "get", "list"]) || plain.len() < 2;
                if risky && !reads { ask(Kind::Tamper, "Change git's settings".into()) } else { Verdict::Allow }
            }
            "credential" | "credential-osxkeychain" => ask(Kind::Credentials, "Read git's saved password".into()),
            "send-email" => ask(Kind::Message, "Email a patch".into()),
            _ => match self.ctx.repo.alias(&dir, &sub) {
                Some(alias) => {
                    let tail = a.iter().map(|x| format!("'{}'", x.replace('\'', "'\\''"))).collect::<Vec<_>>().join(" ");
                    let full = match alias.strip_prefix('!') {
                        Some(shell) => format!("{shell} {tail}"),
                        None => format!("git {alias} {tail}"),
                    };
                    self.script(&full, depth + 1)
                }
                None => Verdict::Allow,
            },
        }
    }

    fn push(&self, a: &[&str], plain: &[&Word], dir: &Path, current: Option<&str>, force: bool, delete: bool) -> Verdict {
        let has = |names: &[&str]| a.iter().any(|x| names.contains(x));
        if has(&["--dry-run", "-n"]) {
            return Verdict::Allow;
        }
        if has(&["--all", "--mirror", "--branches"]) {
            return ask(Kind::Merge, "Push every branch, main included".into());
        }
        if plain.iter().any(|w| w.opaque) {
            return Verdict::Rephrase("Write out the remote and branch in git push, so they can be checked.".into());
        }
        let (remote, specs) = match plain.split_first() {
            Some((r, s)) => (r.text.as_str(), s),
            None => ("", &[][..]),
        };
        // Where each pushed thing lands.
        let mut lands: Vec<String> = Vec::new();
        let mut forced = force || a.iter().any(|x| x.starts_with("--force"));
        let mut deletes = delete || has(&["--delete", "--prune"]);
        let mut tags = has(&["--tags", "--follow-tags"]);
        for (n, w) in specs.iter().enumerate() {
            let t = w.text.strip_prefix('+').inspect(|_| forced = true).unwrap_or(&w.text);
            if t == "tag" {
                tags = true;
                continue;
            }
            if n > 0 && specs[n - 1].text == "tag" {
                continue;
            }
            let dst = match t.split_once(':') {
                Some(("", dst)) => {
                    deletes = true;
                    dst
                }
                Some((_, "")) | None => t.trim_end_matches(':'),
                Some((_, dst)) => dst,
            };
            if dst.starts_with("refs/tags/") {
                tags = true;
            } else if matches!(dst, "HEAD" | "@") {
                lands.extend(current.map(String::from));
            } else {
                lands.push(dst.to_string());
            }
        }
        if specs.is_empty() {
            lands.extend(current.map(String::from));
            lands.extend(self.ctx.repo.upstream(dir));
        }
        if let Some(b) = lands.iter().find(|b| self.protected(b, dir) || b.contains('*')) {
            return ask(Kind::Merge, format!("Push to {}", b.strip_prefix("refs/heads/").unwrap_or(b)));
        }
        if deletes {
            return ask(Kind::Destroy, format!("Delete {} on {remote}", lands.join(", ")));
        }
        if forced {
            return ask(Kind::Destroy, format!("Force-push {}", lands.join(", ")));
        }
        if tags {
            return ask(Kind::Publish, "Push a tag, which can start a release".into());
        }
        if remote.contains("://") || remote.contains('@') {
            return ask(Kind::Publish, format!("Push the code to {}", short(remote)));
        }
        if lands.is_empty() {
            return Verdict::Rephrase("Name the branch: git push origin <branch>.".into());
        }
        Verdict::Allow
    }

    fn gh(&self, args: &[Word]) -> Verdict {
        // `-R owner/repo` can come before the command.
        let mut plain: Vec<&Word> = Vec::new();
        let mut i = 0;
        while let Some(w) = args.get(i) {
            if matches!(w.text.as_str(), "-R" | "--repo" | "--hostname") {
                i += 2;
                continue;
            }
            if !w.text.starts_with('-') {
                plain.push(w);
            }
            i += 1;
        }
        if plain.iter().take(2).any(|w| w.opaque) {
            return Verdict::Rephrase("Write out the gh command instead of using a variable.".into());
        }
        let p = |n: usize| plain.get(n).map_or("", |w| w.text.as_str());
        let a: Vec<&str> = args.iter().map(|w| w.text.as_str()).collect();
        let what = || format!("Run gh {} {}", p(0), p(1));
        match (p(0), p(1)) {
            ("pr", "merge") => {
                let sha = a.iter().enumerate().find_map(|(i, x)| match *x {
                    "--match-head-commit" => a.get(i + 1).copied(),
                    x => x.strip_prefix("--match-head-commit="),
                });
                let full = sha.is_some_and(|s| s.len() == 40 && s.chars().all(|c| c.is_ascii_hexdigit()));
                let number = args.iter().skip_while(|w| w.text != "merge").skip(1).find(|w| !w.text.starts_with('-'));
                if !full || number.is_none_or(|n| n.opaque || Some(n.text.as_str()) == sha) {
                    return Verdict::Rephrase(
                        "Name the pull request and the exact commit, so the person approves what gets merged: \
                         gh pr merge <number> --match-head-commit <full sha from `gh pr view <number> --json headRefOid`> plus your other flags."
                            .into(),
                    );
                }
                ask(Kind::Merge, format!("Merge pull request {}", number.map_or("", |n| &n.text)))
            }
            ("pr", "comment" | "review" | "close" | "reopen" | "lock") | ("issue", "create" | "comment" | "close" | "reopen" | "edit" | "transfer" | "lock" | "pin") => {
                ask(Kind::Message, what())
            }
            ("issue" | "release" | "repo" | "gist" | "run" | "cache" | "label", "delete") => ask(Kind::Destroy, what()),
            ("release", "create" | "upload" | "edit") | ("repo", "create" | "edit" | "rename" | "archive" | "fork" | "sync" | "deploy-key") | ("gist", "create" | "edit") => {
                ask(Kind::Publish, what())
            }
            ("workflow", "run" | "enable" | "disable") => ask(Kind::Publish, what()),
            ("secret" | "variable", "set" | "delete" | "remove") | ("ssh-key" | "gpg-key", "add" | "delete") => ask(Kind::Credentials, what()),
            ("auth", "status") => Verdict::Allow,
            ("auth", _) => ask(Kind::Credentials, what()),
            ("alias", "set" | "import" | "delete") | ("extension", "exec") | ("config", "set") => ask(Kind::Tamper, what()),
            ("api", path) => {
                let text = a.join(" ");
                let method = a.iter().enumerate().find_map(|(i, x)| match *x {
                    "-X" | "--method" => a.get(i + 1).map(|m| m.to_uppercase()),
                    x => x.strip_prefix("-X").or_else(|| x.strip_prefix("--method=")).map(str::to_uppercase),
                });
                let fields = a.iter().any(|x| matches!(*x, "-f" | "-F" | "--field" | "--raw-field" | "--input") || x.starts_with("-f") || x.starts_with("-F") || x.starts_with("--input="));
                let graphql = a.contains(&"graphql");
                let writes = if graphql {
                    text.contains("mutation") || args.iter().any(|w| w.opaque) || a.iter().any(|x| x.starts_with("--input") || x.contains("=@"))
                } else {
                    method.as_deref().map_or(fields, |m| m != "GET" && m != "HEAD")
                };
                if !writes {
                    Verdict::Allow
                } else if text.contains("/merge") || text.contains("/git/refs") || text.contains("/contents/") || text.contains("mergePullRequest") {
                    ask(Kind::Merge, "Change a branch through GitHub's API".into())
                } else {
                    ask(Kind::Message, format!("Change something on GitHub ({})", short(path)))
                }
            }
            ("status" | "browse" | "search" | "help" | "version" | "completion" | "ruleset" | "org" | "project" | "codespace" | "attestation" | "preview" | "", _)
            | ("pr" | "issue" | "release" | "repo" | "gist" | "run" | "cache" | "label" | "workflow" | "secret" | "variable" | "ssh-key" | "gpg-key" | "alias" | "extension" | "config", _) => {
                let changes = matches!(p(0), "project" | "codespace") && !matches!(p(1), "list" | "view" | "ls" | "logs" | "field-list" | "item-list" | "");
                if changes { ask(Kind::Message, what()) } else { Verdict::Allow }
            }
            // An alias or an extension: it can do anything.
            _ => Verdict::Rephrase("Use a built-in gh command, so it can be checked.".into()),
        }
    }
}

fn is_assignment(t: &str) -> bool {
    t.split_once('=').is_some_and(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !n.starts_with(|c: char| c.is_ascii_digit()))
}

/// `/usr/bin/git` is git.
fn program(t: &str) -> String {
    t.rsplit('/').next().unwrap_or(t).trim_end_matches(".exe").to_string()
}

#[cfg(test)]
#[path = "gate.test.rs"]
mod tests;
