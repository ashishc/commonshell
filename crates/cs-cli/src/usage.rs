//! `cs usage`: where a project's Claude Code tokens go, read from the session
//! logs Claude Code keeps in `~/.claude/projects/`. Billed totals come from
//! the usage Claude reports with every request, so they are exact. How much
//! each source (a tool, a command, prompts, injected context) puts into the
//! context is estimated from its text, and so is how often it is re-read:
//! everything stays in the context, read again by every later request,
//! until the conversation is compacted.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, bail};
use clap::Args;
use serde_json::{Value, json};

#[derive(Args)]
pub struct UsageArgs {
    /// Project directory whose sessions to read (default: the current directory)
    #[arg(long, conflicts_with = "all")]
    project: Option<PathBuf>,
    /// Read the sessions of every project
    #[arg(long)]
    all: bool,
    /// Only this session (an id or the start of one)
    #[arg(long)]
    session: Option<String>,
    /// Only sessions active in the last N days
    #[arg(long)]
    days: Option<u64>,
    /// How many sources and items to list
    #[arg(short = 'n', long, default_value_t = 15)]
    top: usize,
    #[arg(long)]
    json: bool,
}

/// Rough characters per token for code, logs and prose.
const CHARS_PER_TOKEN: f64 = 3.5;
/// What one image in a tool result costs, roughly.
const IMAGE_TOKENS: u64 = 1600;

fn estimate(text: &str) -> u64 {
    (text.chars().count() as f64 / CHARS_PER_TOKEN).ceil() as u64
}

/// Tokens as Claude bills them (exact).
#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct Billed {
    pub requests: u64,
    pub input: u64,
    pub cache_write: u64,
    pub cache_read: u64,
    pub output: u64,
    /// Part of `output`; thinking is not kept in the context.
    pub thinking: u64,
}

impl Billed {
    fn add(&mut self, o: &Billed) {
        self.requests += o.requests;
        self.input += o.input;
        self.cache_write += o.cache_write;
        self.cache_read += o.cache_read;
        self.output += o.output;
        self.thinking += o.thinking;
    }

    fn from_usage(u: &Value) -> Billed {
        let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
        Billed {
            requests: 1,
            input: n("input_tokens"),
            cache_write: n("cache_creation_input_tokens"),
            cache_read: n("cache_read_input_tokens"),
            output: n("output_tokens"),
            thinking: u.pointer("/output_tokens_details/thinking_tokens").and_then(Value::as_u64).unwrap_or(0),
        }
    }

    /// Everything the request read: the whole context at that point.
    fn context(&self) -> u64 {
        self.input + self.cache_write + self.cache_read
    }
}

/// One source of context: tokens it added, and tokens re-read because of it.
#[derive(Default, Clone, Debug)]
pub struct Source {
    pub items: u64,
    pub added: u64,
    pub reread: u64,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub source: String,
    pub detail: String,
    pub tokens: u64,
    pub session: String,
}

#[derive(Default, Debug)]
pub struct Report {
    pub sessions: u64,
    pub subagent_logs: u64,
    pub compactions: u64,
    pub billed: Billed,
    pub subagent_billed: Billed,
    pub sources: HashMap<String, Source>,
    pub items: Vec<Item>,
}

/// Context added since the last compaction, waiting to be charged with the
/// requests that re-read it.
struct Open {
    source: String,
    tokens: u64,
    from_request: u64,
}

struct Reader<'a> {
    report: &'a mut Report,
    session: String,
    requests: u64,
    seen: HashSet<String>,
    usage: HashMap<String, Billed>,
    tools: HashMap<String, (String, String)>,
    open: Vec<Open>,
    /// The first request's context, less what the log shows: the system
    /// prompt, tool definitions and CLAUDE.md files, re-read by every request.
    base: Option<u64>,
    /// The latest response (id, what it did), added once its final count is known.
    reply: Option<(String, String)>,
}

impl Reader<'_> {
    fn add(&mut self, source: String, detail: String, tokens: u64) {
        if tokens == 0 {
            return;
        }
        let s = self.report.sources.entry(source.clone()).or_default();
        s.items += 1;
        s.added += tokens;
        self.report.items.push(Item { source: source.clone(), detail, tokens, session: self.session.clone() });
        self.open.push(Open { source, tokens, from_request: self.requests });
    }

    /// Charge open context with the requests that read it after it was added.
    fn close(&mut self) {
        for o in self.open.drain(..) {
            let reads = self.requests - o.from_request;
            self.report.sources.entry(o.source).or_default().reread += o.tokens * reads;
        }
    }

    /// Claude's own reply stays in the context: text and tool calls (with any
    /// file it wrote), counted exactly from the output tokens less thinking.
    fn flush_reply(&mut self) {
        let Some((id, detail)) = self.reply.take() else { return };
        let tokens = self.usage.get(&id).map(|b| b.output.saturating_sub(b.thinking)).unwrap_or(0);
        self.add(REPLIES.into(), detail, tokens);
    }

    fn record(&mut self, r: &Value) {
        match r.get("type").and_then(Value::as_str) {
            Some("assistant") => self.assistant(r),
            Some("user") => self.user(r),
            Some("attachment") => self.attachment(r),
            _ => {}
        }
    }

    fn assistant(&mut self, r: &Value) {
        let Some(msg) = r.get("message") else { return };
        let id = msg.get("id").or_else(|| r.get("requestId")).and_then(Value::as_str).unwrap_or_default().to_string();
        if let Some(u) = msg.get("usage") {
            let billed = Billed::from_usage(u);
            if self.seen.insert(id.clone()) {
                self.flush_reply();
                self.reply = Some((id.clone(), String::new()));
                // A new request reads everything added so far.
                if self.base.is_none() {
                    let logged: u64 = self.open.iter().map(|o| o.tokens).sum();
                    let base = billed.context().saturating_sub(logged);
                    self.base = Some(base);
                    self.open.push(Open { source: BASE.into(), tokens: base, from_request: self.requests });
                    let s = self.report.sources.entry(BASE.into()).or_default();
                    s.items += 1;
                    s.added += base;
                }
                self.requests += 1;
            }
            // A response is logged once per content block; the last has the final count.
            self.usage.insert(id.clone(), billed);
        }
        for b in blocks(msg) {
            let detail = match b.get("type").and_then(Value::as_str) {
                Some("tool_use") => {
                    let tool_id = b.get("id").and_then(Value::as_str).unwrap_or_default();
                    let name = b.get("name").and_then(Value::as_str).unwrap_or("tool");
                    let input = b.get("input").cloned().unwrap_or(Value::Null);
                    let detail = detail_of(name, &input);
                    self.tools.insert(tool_id.into(), (source_of(name, &input), detail.clone()));
                    format!("{name}: {detail}")
                }
                Some("text") => first_line(b.get("text").and_then(Value::as_str).unwrap_or_default()),
                _ => continue,
            };
            if let Some((_, d)) = self.reply.as_mut().filter(|(r, d)| *r == id && d.is_empty()) {
                *d = detail;
            }
        }
    }

    fn user(&mut self, r: &Value) {
        let Some(msg) = r.get("message") else { return };
        self.flush_reply();
        if let Some(text) = msg.get("content").and_then(Value::as_str) {
            let source = if r.get("isCompactSummary").and_then(Value::as_bool) == Some(true) {
                // Compaction replaces the context with the summary.
                self.close();
                self.report.compactions += 1;
                self.base = None;
                "Compaction summary"
            } else {
                match r.pointer("/origin/kind").and_then(Value::as_str) {
                    Some("task-notification") => "Background task notices",
                    _ if r.get("isMeta").and_then(Value::as_bool) == Some(true) => "System messages",
                    _ => "Your prompts",
                }
            };
            self.add(source.into(), first_line(text), estimate(text));
            return;
        }
        for b in blocks(msg) {
            match b.get("type").and_then(Value::as_str) {
                Some("tool_result") => {
                    let id = b.get("tool_use_id").and_then(Value::as_str).unwrap_or_default();
                    let (source, detail) =
                        self.tools.get(id).cloned().unwrap_or_else(|| ("Tool (unknown)".into(), String::new()));
                    let tokens = match b.get("content") {
                        Some(Value::String(s)) => estimate(s),
                        Some(Value::Array(parts)) => parts.iter().map(part_tokens).sum(),
                        _ => 0,
                    };
                    self.add(source, detail, tokens);
                }
                Some("text") => {
                    let text = b.get("text").and_then(Value::as_str).unwrap_or_default();
                    let source = if text.starts_with("Base directory for this skill") {
                        "Skill instructions"
                    } else {
                        "Your prompts"
                    };
                    self.add(source.into(), first_line(text), estimate(text));
                }
                _ => {}
            }
        }
    }

    /// Context Claude Code injects: reminders, files, hook output, listings.
    fn attachment(&mut self, r: &Value) {
        let Some(rendered) = r.get("rendered").and_then(Value::as_array) else { return };
        self.flush_reply();
        let kind = r.pointer("/attachment/type").and_then(Value::as_str).unwrap_or("other");
        let tokens: u64 = rendered
            .iter()
            .map(|p| match p.get("content") {
                Some(Value::String(s)) => estimate(s),
                Some(Value::Array(parts)) => parts.iter().map(part_tokens).sum(),
                _ => 0,
            })
            .sum();
        let detail = r
            .pointer("/attachment/filename")
            .or_else(|| r.pointer("/attachment/path"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        self.add(format!("Injected: {}", kind.replace('_', " ")), detail, tokens);
    }

    fn finish(mut self, subagent: bool) {
        self.flush_reply();
        self.close();
        let mut billed = Billed::default();
        for b in self.usage.values() {
            billed.add(b);
        }
        if subagent {
            self.report.subagent_logs += 1;
            self.report.subagent_billed.add(&billed);
        } else {
            self.report.sessions += 1;
        }
        self.report.billed.add(&billed);
    }
}

const BASE: &str = "Base context (system prompt, tools, CLAUDE.md)";
const REPLIES: &str = "Claude's replies and tool calls";

fn blocks(msg: &Value) -> impl Iterator<Item = &Value> {
    msg.get("content").and_then(Value::as_array).into_iter().flatten()
}

fn part_tokens(p: &Value) -> u64 {
    match p.get("type").and_then(Value::as_str) {
        Some("image") => IMAGE_TOKENS,
        _ => p.get("text").and_then(Value::as_str).map(estimate).unwrap_or(0),
    }
}

fn first_line(text: &str) -> String {
    let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or_default().trim();
    truncate(line, 80)
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max { s.to_string() } else { format!("{}…", s.chars().take(max - 1).collect::<String>()) }
}

/// Group tool output by what produced it: the program for shell commands,
/// the server and tool for MCP calls, otherwise the tool itself.
fn source_of(tool: &str, input: &Value) -> String {
    if tool == "Bash" {
        let cmd = input.get("command").and_then(Value::as_str).unwrap_or_default();
        return format!("Bash: {}", program_of(cmd));
    }
    if let Some(rest) = tool.strip_prefix("mcp__") {
        return match rest.split_once("__") {
            // Conversations from before the rename call Commonshell's server by its old name.
            Some((server, name)) if server == cs_core::legacy::MCP_SERVER => format!("MCP commonshell: {name}"),
            Some((server, name)) => format!("MCP {server}: {name}"),
            None => format!("MCP {rest}"),
        };
    }
    tool.to_string()
}

/// The first program a shell command runs, past `cd`, `export`, variable
/// assignments and loop or `if` syntax.
pub fn program_of(cmd: &str) -> String {
    for segment in cmd.split(['\n', ';', '|', '&']) {
        let words = segment
            .split_whitespace()
            .map(|w| w.trim_start_matches(['(', '{']))
            .filter(|w| !w.is_empty() && !(w.contains('=') && !w.starts_with('-')));
        for word in words {
            match word {
                // Whole segments that set things up rather than run a program.
                "cd" | "export" | "set" | "source" | "." | "for" | "fi" | "done" | "esac" | "case" => break,
                // Keywords that come before the program.
                "do" | "then" | "else" | "if" | "elif" | "while" | "until" | "!" | "time" => continue,
                _ => return word.rsplit('/').next().unwrap_or(word).to_string(),
            }
        }
    }
    "shell".into()
}

fn detail_of(tool: &str, input: &Value) -> String {
    let field = |k: &str| input.get(k).and_then(Value::as_str).unwrap_or_default();
    let detail = match tool {
        "Bash" => field("command").replace('\n', " "),
        "Read" | "Write" | "Edit" => field("file_path").to_string(),
        "Grep" | "Glob" => field("pattern").to_string(),
        "WebFetch" => field("url").to_string(),
        "WebSearch" => field("query").to_string(),
        "Agent" | "Task" => field("description").to_string(),
        _ => serde_json::to_string(input).unwrap_or_default(),
    };
    truncate(&detail, 100)
}

/// Read one session log into the report.
pub fn read_log(report: &mut Report, path: &Path, session: &str, subagent: bool) -> Result<()> {
    let file = std::fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut reader = Reader {
        report,
        session: session.to_string(),
        requests: 0,
        seen: HashSet::new(),
        usage: HashMap::new(),
        tools: HashMap::new(),
        open: Vec::new(),
        base: None,
        reply: None,
    };
    for line in BufReader::new(file).lines() {
        let Ok(line) = line else { continue };
        // Lines Claude Code may add in later versions are skipped, not fatal.
        if let Ok(r) = serde_json::from_str::<Value>(&line) {
            reader.record(&r);
        }
    }
    reader.finish(subagent);
    Ok(())
}

/// Where Claude Code keeps session logs.
fn projects_dir() -> Result<PathBuf> {
    let config = match std::env::var_os("CLAUDE_CONFIG_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => std::env::home_dir().context("no home directory")?.join(".claude"),
    };
    Ok(config.join("projects"))
}

/// Claude Code names a project's log folder after its path, with every
/// character other than a letter or digit replaced by `-`.
pub fn project_slug(dir: &Path) -> String {
    dir.display().to_string().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// Session logs to read: (path, session id, is a subagent's log).
fn logs(args: &UsageArgs) -> Result<Vec<(PathBuf, String, bool)>> {
    let root = projects_dir()?;
    let dirs: Vec<PathBuf> = if args.all {
        std::fs::read_dir(&root)
            .with_context(|| format!("read {}", root.display()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_dir())
            .collect()
    } else {
        let project = match &args.project {
            Some(p) => std::fs::canonicalize(p).with_context(|| format!("no such directory: {}", p.display()))?,
            None => std::env::current_dir()?,
        };
        let dir = root.join(project_slug(&project));
        if !dir.is_dir() {
            bail!("no Claude Code sessions for {} (looked in {})", project.display(), dir.display());
        }
        vec![dir]
    };
    let since = args.days.map(|d| SystemTime::now() - Duration::from_secs(d * 86_400));
    let mut out = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.filter_map(|e| e.ok()) {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("jsonl") {
                continue;
            }
            let id = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string();
            if args.session.as_deref().is_some_and(|s| !id.starts_with(s)) {
                continue;
            }
            let modified = e.metadata().and_then(|m| m.modified()).ok();
            if let (Some(since), Some(modified)) = (since, modified)
                && modified < since
            {
                continue;
            }
            // A session's subagents log next to it, in <id>/subagents/.
            if let Ok(subs) = std::fs::read_dir(dir.join(&id).join("subagents")) {
                for s in subs.filter_map(|s| s.ok()).map(|s| s.path()) {
                    if s.extension().and_then(|x| x.to_str()) == Some("jsonl") {
                        out.push((s, id.clone(), true));
                    }
                }
            }
            out.push((path, id, false));
        }
    }
    Ok(out)
}

pub fn run(args: UsageArgs) -> Result<()> {
    let logs = logs(&args)?;
    if !logs.iter().any(|(_, _, sub)| !sub) {
        bail!("no matching sessions");
    }
    let mut report = Report::default();
    for (path, id, subagent) in &logs {
        read_log(&mut report, path, id, *subagent)?;
    }
    let mut sources: Vec<(&String, &Source)> = report.sources.iter().collect();
    sources.sort_by(|a, b| b.1.reread.cmp(&a.1.reread).then(b.1.added.cmp(&a.1.added)));
    let mut items = report.items.clone();
    items.sort_by_key(|i| std::cmp::Reverse(i.tokens));
    items.truncate(args.top);
    let b = &report.billed;

    if args.json {
        let out = json!({
            "sessions": report.sessions,
            "subagent_logs": report.subagent_logs,
            "compactions": report.compactions,
            "billed": billed_json(b),
            "estimate_coverage": report.sources.values().map(|s| s.reread).sum::<u64>() as f64 / b.context().max(1) as f64,
            "subagents_billed": billed_json(&report.subagent_billed),
            "sources": sources.iter().map(|(name, s)| json!({
                "source": name, "items": s.items, "added_estimate": s.added, "reread_estimate": s.reread,
            })).collect::<Vec<_>>(),
            "largest_items": items.iter().map(|i| json!({
                "source": i.source, "detail": i.detail, "tokens_estimate": i.tokens, "session": i.session,
            })).collect::<Vec<_>>(),
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }

    println!(
        "{} session{}, {} subagent log{}, {} API requests, {} compaction{}",
        report.sessions,
        plural(report.sessions),
        report.subagent_logs,
        plural(report.subagent_logs),
        b.requests,
        report.compactions,
        plural(report.compactions),
    );
    println!("\nBilled tokens (exact, from Claude's usage records)");
    println!("  {:<22}{:>10}", "input, uncached", human(b.input));
    println!("  {:<22}{:>10}", "cache writes", human(b.cache_write));
    println!("  {:<22}{:>10}", "cache reads", human(b.cache_read));
    println!("  {:<22}{:>10}", "output", human(b.output));
    if report.subagent_logs > 0 {
        let s = &report.subagent_billed;
        println!(
            "  of which subagents: {} requests, {} read, {} output",
            s.requests,
            human(s.context()),
            human(s.output)
        );
    }

    let total_reread: u64 = report.sources.values().map(|s| s.reread).sum::<u64>().max(1);
    println!("\nWhere the context comes from (estimated)");
    println!("  {:<46}{:>7}{:>9}{:>10}{:>7}", "source", "items", "added", "re-read", "share");
    for (name, s) in sources.iter().take(args.top) {
        println!(
            "  {:<46}{:>7}{:>9}{:>10}{:>6.1}%",
            truncate(name, 45),
            s.items,
            human(s.added),
            human(s.reread),
            s.reread as f64 * 100.0 / total_reread as f64
        );
    }
    let read = b.context().max(1);
    println!(
        "  (these estimates account for {:.0}% of the {} tokens Claude actually read)",
        total_reread as f64 * 100.0 / read as f64,
        human(read)
    );
    println!("\nLargest single items (estimated)");
    for i in &items {
        println!("  {:>7}  {:<26} {}", human(i.tokens), truncate(&i.source, 26), truncate(&i.detail, 70));
    }
    println!(
        "\nadded: tokens it put into the context. re-read: those tokens times the later requests that read them \
         again (until a compaction); most are cache reads, billed at a fraction of the input price."
    );
    Ok(())
}

fn billed_json(b: &Billed) -> Value {
    json!({
        "requests": b.requests, "input": b.input, "cache_write": b.cache_write,
        "cache_read": b.cache_read, "output": b.output,
    })
}

fn plural(n: u64) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn human(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{:.1}k", n as f64 / 1e3),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(lines: &[Value]) -> tempfile::NamedTempFile {
        let f = tempfile::NamedTempFile::new().unwrap();
        let body: Vec<String> = lines.iter().map(Value::to_string).collect();
        std::fs::write(f.path(), body.join("\n") + "\nnot json\n").unwrap();
        f
    }

    fn reply(id: &str, context: u64, output: u64, content: Value) -> Value {
        json!({"type": "assistant", "message": {"id": id, "content": content, "usage": {
            "input_tokens": 0, "cache_creation_input_tokens": 0, "cache_read_input_tokens": context,
            "output_tokens": output}}})
    }

    #[test]
    fn programs_skip_cd_and_assignments() {
        assert_eq!(program_of("cd ~/x && cargo test -p a"), "cargo");
        assert_eq!(program_of("export PATH=\"$HOME/.cargo/bin:$PATH\"; RUST_LOG=1 /usr/bin/git status"), "git");
        assert_eq!(program_of("cat a | head"), "cat");
        assert_eq!(program_of("for f in a b; do wc -l $f; done"), "wc");
        assert_eq!(program_of("if [ -f x ]; then rm x; fi"), "[");
        assert_eq!(program_of("  "), "shell");
    }

    #[test]
    fn slugs_match_claude_code() {
        assert_eq!(project_slug(Path::new("/Users/me/code/commonshell")), "-Users-me-code-commonshell");
        assert_eq!(project_slug(Path::new("/tmp/a.b_c")), "-tmp-a-b-c");
    }

    #[test]
    fn bills_each_request_once_and_charges_rereads() {
        let out = "x".repeat(700); // 200 tokens
        let mut m1 = reply(
            "m1",
            1000,
            50,
            json!([{"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "cd /p && cargo build"}}]),
        );
        m1["message"]["usage"]["output_tokens_details"] = json!({"thinking_tokens": 30});
        let f = log(&[
            json!({"type": "user", "message": {"role": "user", "content": "fix the build"}}),
            // One response logged as two records (thinking, then the tool call).
            reply("m1", 1000, 10, json!([{"type": "thinking", "thinking": ""}])),
            m1,
            json!({"type": "user", "message": {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "t1", "content": out}]}}),
            reply("m2", 1250, 20, json!([{"type": "text", "text": "done"}])),
            reply("m3", 1300, 5, json!([{"type": "text", "text": "ok"}])),
        ]);
        let mut r = Report::default();
        read_log(&mut r, f.path(), "s1", false).unwrap();
        assert_eq!(r.sessions, 1);
        assert_eq!(r.billed.requests, 3);
        assert_eq!(r.billed.output, 50 + 20 + 5);
        assert_eq!(r.billed.cache_read, 1000 + 1250 + 1300);
        let cargo = &r.sources["Bash: cargo"];
        assert_eq!((cargo.items, cargo.added), (1, 200));
        // Added after the first request, re-read by the two after it.
        assert_eq!(cargo.reread, 400);
        let prompt = estimate("fix the build");
        let base = &r.sources[BASE];
        assert_eq!(base.added, 1000 - prompt);
        assert_eq!(base.reread, (1000 - prompt) * 3);
        assert_eq!(r.sources["Your prompts"].reread, prompt * 3);
        assert_eq!(r.items.iter().find(|i| i.source == "Bash: cargo").unwrap().detail, "cd /p && cargo build");
        // Replies without thinking: m1 (50 - 30) read by m2 and m3, m2 by m3, m3 by none.
        let replies = &r.sources[REPLIES];
        assert_eq!((replies.items, replies.added, replies.reread), (3, 20 + 20 + 5, 20 * 2 + 20));
        assert_eq!(r.items.iter().find(|i| i.source == REPLIES).unwrap().detail, "Bash: cd /p && cargo build");
    }

    #[test]
    fn compaction_stops_rereads() {
        let f = log(&[
            reply(
                "m1",
                500,
                1,
                json!([{"type": "tool_use", "id": "t1", "name": "mcp__commonshell__library_read",
                "input": {"path": "a.rs"}}]),
            ),
            json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "t1",
                "content": [{"type": "text", "text": "y".repeat(35)}, {"type": "image"}]}]}}),
            reply("m2", 600, 1, json!([])),
            json!({"type": "user", "isCompactSummary": true, "message": {"content": "summary"}}),
            reply("m3", 100, 1, json!([])),
            reply("m4", 100, 1, json!([])),
        ]);
        let mut r = Report::default();
        read_log(&mut r, f.path(), "s1", false).unwrap();
        let read = &r.sources["MCP commonshell: library_read"];
        assert_eq!(read.added, 10 + IMAGE_TOKENS);
        assert_eq!(read.reread, 10 + IMAGE_TOKENS);
        assert_eq!(r.compactions, 1);
        // After compaction the base is measured again from the next request.
        assert_eq!(r.sources[BASE].items, 2);
        assert_eq!(r.sources["Compaction summary"].reread, estimate("summary") * 2);
    }
}
