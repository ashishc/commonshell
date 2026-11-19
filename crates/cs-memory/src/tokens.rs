//! What sessions cost in context tokens, read from Claude Code transcripts
//! (`cs memory research --stats --tokens`), so changes to recall and research
//! reuse are judged by numbers rather than guesses.
//!
//! A request's context is `input + cache_creation + cache_read` tokens
//! (output tokens are not context). A request is a cache miss when less than
//! half of its context was read from the cache. Claude Code writes one
//! transcript line per content block, so requests are counted once per
//! request id. The summaries Commonshell runs (`claude -p` without a
//! transcript) log their usage to `usage.jsonl` in the memory home.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::Config;

/// A pause longer than this lets a 5-minute cache entry expire.
const IDLE_SECS: i64 = 5 * 60;
/// What Commonshell's research hook says when it stops a lookup.
const SKIP_MARK: &str = "Not looked up again";

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Tally {
    pub requests: u64,
    /// Requests by subagents (their own transcripts), counted in `requests` too.
    pub subagent_requests: u64,
    pub prompts: u64,
    pub context: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub misses: u64,
    /// Misses on the first request of a transcript (nothing could be cached yet).
    pub cold_misses: u64,
    /// Misses after more than five idle minutes.
    pub idle_misses: u64,
    /// Lookups Commonshell answered from earlier research instead.
    pub skipped: u64,
    /// Tool calls a hook refused for another reason.
    pub denied: u64,
    /// The same call made again after it was skipped or refused.
    pub retried: u64,
    /// Summaries Commonshell ran, and their context tokens.
    pub summaries: u64,
    pub summary_tokens: u64,
    /// Seconds the main thread was active: gaps between its records under
    /// [`IDLE_SECS`] (a pause longer than that is the user away, not work).
    pub active_secs: u64,
}

impl Tally {
    fn add(&mut self, o: &Tally) {
        self.requests += o.requests;
        self.subagent_requests += o.subagent_requests;
        self.prompts += o.prompts;
        self.context += o.context;
        self.cache_read += o.cache_read;
        self.cache_write += o.cache_write;
        self.misses += o.misses;
        self.cold_misses += o.cold_misses;
        self.idle_misses += o.idle_misses;
        self.skipped += o.skipped;
        self.denied += o.denied;
        self.retried += o.retried;
        self.summaries += o.summaries;
        self.summary_tokens += o.summary_tokens;
        self.active_secs += o.active_secs;
    }

    pub fn hit_pct(&self) -> f64 {
        if self.context == 0 {
            0.0
        } else {
            self.cache_read as f64 * 100.0 / self.context as f64
        }
    }

    pub fn per_prompt(&self) -> f64 {
        if self.prompts == 0 {
            0.0
        } else {
            (self.requests - self.subagent_requests) as f64 / self.prompts as f64
        }
    }
}

#[derive(Debug, Default)]
pub struct Report {
    pub by_day: BTreeMap<String, Tally>,
    /// Per transcript (tab): its project folder, first day, and totals.
    pub by_tab: Vec<(String, String, String, Tally)>,
    pub total: Tally,
}

fn usage_tokens(u: &Value) -> (u64, u64, u64) {
    let n = |k: &str| u[k].as_u64().unwrap_or(0);
    (n("input_tokens"), n("cache_creation_input_tokens"), n("cache_read_input_tokens"))
}

/// Whether a user line is something a person typed (not a tool result or a system note).
fn is_prompt(v: &Value) -> bool {
    if v["type"] != "user" || v["isMeta"] == true || v["isSidechain"] == true {
        return false;
    }
    match &v["message"]["content"] {
        Value::String(s) => !s.trim_start().starts_with('<') && !s.trim().is_empty(),
        Value::Array(b) => {
            !b.iter().any(|x| x["type"] == "tool_result")
                && b.iter().any(|x| {
                    x["type"] == "text" && !x["text"].as_str().unwrap_or_default().trim_start().starts_with('<')
                })
        }
        _ => false,
    }
}

/// What a web search result adds to the context, on average: the assumption
/// behind the "tokens saved" estimate (each lookup answered from memory is a
/// search that didn't run).
pub const LOOKUP_TOKENS: u64 = 1_500;

/// The day a moment falls on for the person (their local date, `YYYY-MM-DD`).
pub fn local_day(t: chrono::DateTime<chrono::Utc>) -> String {
    t.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string()
}

/// Totals for one transcript, by day.
pub fn tally_transcript(jsonl: &str, subagent: bool) -> BTreeMap<String, Tally> {
    let mut days: BTreeMap<String, Tally> = BTreeMap::new();
    let mut seen_req: HashSet<String> = HashSet::new();
    let mut last_at: Option<chrono::DateTime<chrono::Utc>> = None;
    let mut active_prev: Option<chrono::DateTime<chrono::Utc>> = None;
    let mut first = true;
    // Tool calls by id, and the calls a hook refused (name + input).
    let mut calls: HashMap<String, String> = HashMap::new();
    let mut refused: HashSet<String> = HashSet::new();
    for raw in jsonl.lines() {
        let Ok(v) = serde_json::from_str::<Value>(raw) else { continue };
        let at = v["timestamp"]
            .as_str()
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
            .map(|t| t.with_timezone(&chrono::Utc));
        let day = at.map(local_day).unwrap_or_else(|| "unknown".into());
        // Active time: the main thread's own records, gaps under the idle limit.
        if let (Some(now), Some(prev), false) = (at, active_prev, subagent) {
            let gap = (now - prev).num_seconds();
            if (1..=IDLE_SECS).contains(&gap) {
                days.entry(day.clone()).or_default().active_secs += gap as u64;
            }
        }
        if !subagent && at.is_some() {
            active_prev = at;
        }
        if is_prompt(&v) && !subagent {
            days.entry(day.clone()).or_default().prompts += 1;
        }
        let content = &v["message"]["content"];
        if v["type"] == "assistant" {
            for b in content.as_array().into_iter().flatten() {
                if b["type"] == "tool_use" {
                    let key = format!("{} {}", b["name"].as_str().unwrap_or_default(), b["input"]);
                    if refused.contains(&key) {
                        days.entry(day.clone()).or_default().retried += 1;
                        refused.remove(&key);
                    }
                    calls.insert(b["id"].as_str().unwrap_or_default().to_string(), key);
                }
            }
            let req = v["requestId"]
                .as_str()
                .or(v["message"]["id"].as_str())
                .unwrap_or_default()
                .to_string();
            let u = &v["message"]["usage"];
            if req.is_empty() || u.is_null() || !seen_req.insert(req) {
                continue;
            }
            let (input, write, read) = usage_tokens(u);
            let ctx = input + write + read;
            if ctx == 0 {
                continue;
            }
            let t = days.entry(day).or_default();
            t.requests += 1;
            if subagent {
                t.subagent_requests += 1;
            }
            t.context += ctx;
            t.cache_read += read;
            t.cache_write += write;
            if read * 2 < ctx {
                t.misses += 1;
                if first {
                    t.cold_misses += 1;
                } else if let (Some(a), Some(b)) = (last_at, at)
                    && (b - a).num_seconds() > IDLE_SECS
                {
                    t.idle_misses += 1;
                }
            }
            first = false;
            if at.is_some() {
                last_at = at;
            }
        } else if v["type"] == "user" {
            for b in content.as_array().into_iter().flatten() {
                if b["type"] != "tool_result" {
                    continue;
                }
                let text = match &b["content"] {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                if !text.contains("hook error:") && !text.contains("blocked by hook") {
                    continue;
                }
                let t = days.entry(day.clone()).or_default();
                if text.contains(SKIP_MARK) {
                    t.skipped += 1;
                } else {
                    t.denied += 1;
                }
                if let Some(k) = calls.get(b["tool_use_id"].as_str().unwrap_or_default()) {
                    refused.insert(k.clone());
                }
            }
        }
    }
    days
}

/// Summaries Commonshell ran, by day, from `usage.jsonl`.
pub fn tally_summaries(path: &Path) -> BTreeMap<String, Tally> {
    let mut days: BTreeMap<String, Tally> = BTreeMap::new();
    for line in std::fs::read_to_string(path).unwrap_or_default().lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        let day = v["at"]
            .as_str()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|t| local_day(t.with_timezone(&chrono::Utc)))
            .unwrap_or_else(|| "unknown".into());
        let (input, write, read) = usage_tokens(&v["usage"]);
        let t = days.entry(day).or_default();
        t.summaries += 1;
        t.summary_tokens += input + write + read;
    }
    days
}

/// Note a summary's usage (one JSON line per call).
pub fn log_summary_usage(cfg: &Config, model: &str, usage: &Value) {
    use std::io::Write;
    let line = serde_json::json!({
        "at": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        "model": model,
        "usage": usage,
    });
    let _ = std::fs::create_dir_all(&cfg.home);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(cfg.home.join("usage.jsonl")) {
        let _ = writeln!(f, "{line}");
    }
}

/// Where Claude Code keeps transcripts.
pub fn projects_dir() -> Option<PathBuf> {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|h| h.join(".claude")))
        .map(|d| d.join("projects"))
}

fn transcripts(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            transcripts(&p, out);
        } else if p.extension().is_some_and(|x| x == "jsonl") {
            out.push(p);
        }
    }
}

/// What Commonshell's longer cache saved in one Claude conversation, by day.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct CacheSaving {
    /// Requests that read their cache after a break of 5 to 60 minutes: with
    /// the 5-minute cache they would have written all of it again.
    pub warm_hits: u64,
    pub warm_tokens: u64,
    /// Tokens written to the one-hour cache (it costs more to write).
    pub write_1h: u64,
}

impl CacheSaving {
    /// The saving in input tokens' worth (the prices are multiples of the input
    /// price: a 5-minute cache write is 1.25x, a one-hour write 2x, a read 0.1x).
    /// Each warm hit read its context instead of writing it again; every
    /// one-hour write cost 0.75x more than a 5-minute one. Never below 0.
    pub fn saved(&self) -> u64 {
        let gain = self.warm_tokens as f64 * (1.25 - 0.10);
        let cost = self.write_1h as f64 * (2.0 - 1.25);
        (gain - cost).max(0.0).round() as u64
    }

    fn add(&mut self, o: &CacheSaving) {
        self.warm_hits += o.warm_hits;
        self.warm_tokens += o.warm_tokens;
        self.write_1h += o.write_1h;
    }
}

/// Longest break after which a one-hour cache can still be read.
const HOUR_SECS: i64 = 60 * 60;

/// [`CacheSaving`] for one transcript, by local day.
pub fn cache_saving(jsonl: &str) -> BTreeMap<String, CacheSaving> {
    let mut days: BTreeMap<String, CacheSaving> = BTreeMap::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut last_at: Option<chrono::DateTime<chrono::Utc>> = None;
    for raw in jsonl.lines() {
        let Ok(v) = serde_json::from_str::<Value>(raw) else { continue };
        if v["type"] != "assistant" {
            continue;
        }
        let u = &v["message"]["usage"];
        let req = v["requestId"].as_str().or(v["message"]["id"].as_str()).unwrap_or_default();
        if req.is_empty() || u.is_null() || !seen.insert(req.to_string()) {
            continue;
        }
        let at = v["timestamp"]
            .as_str()
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
            .map(|t| t.with_timezone(&chrono::Utc));
        let day = at.map(local_day).unwrap_or_else(|| "unknown".into());
        let (input, write, read) = usage_tokens(u);
        let d = days.entry(day).or_default();
        d.write_1h += u["cache_creation"]["ephemeral_1h_input_tokens"].as_u64().unwrap_or(0);
        if let (Some(a), Some(b)) = (last_at, at) {
            let gap = (b - a).num_seconds();
            if gap > IDLE_SECS && gap <= HOUR_SECS && read * 2 >= input + write + read && read > 0 {
                d.warm_hits += 1;
                d.warm_tokens += read;
            }
        }
        if at.is_some() {
            last_at = at;
        }
    }
    days
}

/// [`cache_saving`] over the transcripts of the sessions in `ids` (file name
/// `<id>.jsonl` anywhere under `projects`): by day, and in total.
pub fn cache_savings(projects: &Path, ids: &HashSet<String>) -> (BTreeMap<String, CacheSaving>, CacheSaving) {
    let mut files = Vec::new();
    transcripts(projects, &mut files);
    let mut by_day: BTreeMap<String, CacheSaving> = BTreeMap::new();
    let mut total = CacheSaving::default();
    for f in files {
        // Subagents' own transcripts sit in `<id>/subagents/`: they rarely
        // pause, and their cache lifetime is their own.
        let stem = f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        if !ids.contains(&stem) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&f) else { continue };
        for (day, c) in cache_saving(&text) {
            by_day.entry(day).or_default().add(&c);
            total.add(&c);
        }
    }
    (by_day, total)
}

/// Every transcript under `projects`, plus the summaries logged in `usage`.
pub fn report(projects: &Path, usage: &Path) -> Report {
    report_where(projects, &[usage], |_| true)
}

/// [`report`] for the project folders `keep` accepts, with summaries from each of `usage`.
pub fn report_where(projects: &Path, usage: &[&Path], keep: impl Fn(&str) -> bool) -> Report {
    let mut files = Vec::new();
    transcripts(projects, &mut files);
    files.retain(|f| {
        f.strip_prefix(projects)
            .ok()
            .and_then(|r| r.components().next())
            .is_some_and(|c| keep(&c.as_os_str().to_string_lossy()))
    });
    files.sort();
    let mut r = Report::default();
    let mut tabs: BTreeMap<String, (String, String, Tally)> = BTreeMap::new();
    for f in files {
        let Ok(text) = std::fs::read_to_string(&f) else { continue };
        let rel = f.strip_prefix(projects).unwrap_or(&f);
        let mut parts = rel.components().map(|c| c.as_os_str().to_string_lossy().to_string());
        let project = parts.next().unwrap_or_default();
        let subagent = rel.components().any(|c| c.as_os_str() == "subagents");
        // A subagent's transcript counts toward the tab that started it.
        let tab = if subagent {
            parts.next().unwrap_or_default()
        } else {
            f.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
        };
        let days = tally_transcript(&text, subagent);
        let entry = tabs.entry(tab).or_insert_with(|| (project.clone(), String::new(), Tally::default()));
        for (day, t) in days {
            if entry.1.is_empty() || day < entry.1 {
                entry.1 = day.clone();
            }
            entry.2.add(&t);
            r.by_day.entry(day).or_default().add(&t);
        }
    }
    for u in usage {
        for (day, t) in tally_summaries(u) {
            r.by_day.entry(day).or_default().add(&t);
        }
    }
    for t in r.by_day.values() {
        r.total.add(t);
    }
    let mut by_tab: Vec<_> = tabs.into_iter().map(|(id, (p, d, t))| (id, p, d, t)).collect();
    by_tab.sort_by_key(|a| std::cmp::Reverse(a.3.context));
    r.by_tab = by_tab;
    r
}

fn tally_json(t: &Tally) -> Value {
    serde_json::json!({
        "requests": t.requests,
        "subagent_requests": t.subagent_requests,
        "prompts": t.prompts,
        "per_prompt": (t.per_prompt() * 10.0).round() / 10.0,
        "context": t.context,
        "cache_read": t.cache_read,
        "cache_pct": (t.hit_pct() * 10.0).round() / 10.0,
        "misses": t.misses,
        "cold_misses": t.cold_misses,
        "idle_misses": t.idle_misses,
        "skipped": t.skipped,
        "denied": t.denied,
        "retried": t.retried,
        "summaries": t.summaries,
        "summary_tokens": t.summary_tokens,
        "active_secs": t.active_secs,
        "saved_est_tokens": t.skipped * LOOKUP_TOKENS,
    })
}

/// The report for the app: totals, every day, and the `tabs` largest tabs.
pub fn to_json(r: &Report, tabs: usize) -> Value {
    let days: Vec<Value> = r
        .by_day
        .iter()
        .map(|(d, t)| {
            let mut v = tally_json(t);
            v["day"] = Value::String(d.clone());
            v
        })
        .collect();
    let tabs: Vec<Value> = r
        .by_tab
        .iter()
        .take(tabs)
        .map(|(id, project, day, t)| {
            let mut v = tally_json(t);
            v["tab"] = Value::String(id.chars().take(8).collect());
            v["project"] = Value::String(project.clone());
            v["day"] = Value::String(day.clone());
            v
        })
        .collect();
    // Today, by the person's clock (zeros when nothing ran today).
    let today = r.by_day.get(&local_day(chrono::Utc::now())).map(tally_json).unwrap_or_else(|| tally_json(&Tally::default()));
    serde_json::json!({"total": tally_json(&r.total), "today": today, "days": days, "tabs": tabs})
}

fn mtok(n: u64) -> String {
    format!("{:.2}M", n as f64 / 1e6)
}

fn row(label: &str, t: &Tally) -> String {
    format!(
        "{label:<38} {:>6} {:>5} {:>6.1} {:>9} {:>6.1}% {:>6} {:>5} {:>5} {:>5} {:>5} {:>5} {:>4} {:>8}",
        t.requests,
        t.prompts,
        t.per_prompt(),
        mtok(t.context),
        t.hit_pct(),
        t.misses,
        t.cold_misses,
        t.idle_misses,
        t.skipped,
        t.denied,
        t.retried,
        t.summaries,
        mtok(t.summary_tokens),
    )
}

/// The report as text: totals, per day, and the `tabs` largest tabs.
pub fn render(r: &Report, tabs: usize) -> String {
    let head = format!(
        "{:<38} {:>6} {:>5} {:>6} {:>9} {:>7} {:>6} {:>5} {:>5} {:>5} {:>5} {:>5} {:>4} {:>8}\n",
        "", "reqs", "prmpt", "req/p", "context", "cache", "misses", "cold", "idle", "skip", "deny", "retry", "summ", "summ tok"
    );
    let mut out = String::from(
        "Context tokens = input + cache_creation + cache_read (output not counted). A miss reads under half its \
context from cache; cold = first request of a transcript; idle = after a pause over 5 minutes. skip = lookups \
Commonshell answered from earlier research; deny = other hook refusals; retry = the same call made again after either. \
req/p counts main-thread requests per typed prompt. summ = Commonshell's own summary calls (logged since this report \
existed).\n\n",
    );
    out.push_str(&head);
    out.push_str(&row("TOTAL", &r.total));
    out.push_str("\n\nBy day (UTC)\n");
    out.push_str(&head);
    for (d, t) in &r.by_day {
        out.push_str(&row(d, t));
        out.push('\n');
    }
    out.push_str(&format!("\nLargest {tabs} tabs (transcripts) by context\n"));
    out.push_str(&head);
    for (id, project, day, t) in r.by_tab.iter().take(tabs) {
        let short: String = project.trim_start_matches('-').chars().rev().take(20).collect::<String>().chars().rev().collect();
        out.push_str(&row(&format!("{day} {} {short}", &id[..id.len().min(8)]), t));
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn requests_count_once_and_misses_are_split_by_cause() {
        let req = |id: &str, at: &str, w: u64, r: u64| {
            json!({"type": "assistant", "requestId": id, "timestamp": at,
                "message": {"usage": {"input_tokens": 2, "cache_creation_input_tokens": w, "cache_read_input_tokens": r},
                "content": [{"type": "text", "text": "x"}]}})
            .to_string()
        };
        let t = [
            json!({"type": "user", "timestamp": "2026-11-12T10:00:00Z", "message": {"content": "do it"}}).to_string(),
            req("a", "2026-11-12T10:00:01Z", 9000, 0), // cold
            req("a", "2026-11-12T10:00:01Z", 9000, 0), // same request, second block
            req("b", "2026-11-12T10:00:10Z", 100, 9000),
            json!({"type": "assistant", "requestId": "c", "timestamp": "2026-11-12T10:00:20Z", "message": {
                "usage": {"input_tokens": 1, "cache_creation_input_tokens": 50, "cache_read_input_tokens": 9100},
                "content": [{"type": "tool_use", "id": "t1", "name": "WebSearch", "input": {"query": "q"}}]}}).to_string(),
            json!({"type": "user", "timestamp": "2026-11-12T10:00:21Z", "message": {"content": [
                {"type": "tool_result", "tool_use_id": "t1", "content": "PreToolUse:WebSearch hook error: Not looked up again: …"}]}}).to_string(),
            json!({"type": "assistant", "requestId": "d", "timestamp": "2026-11-12T10:20:00Z", "message": {
                "usage": {"input_tokens": 1, "cache_creation_input_tokens": 9200, "cache_read_input_tokens": 0},
                "content": [{"type": "tool_use", "id": "t2", "name": "WebSearch", "input": {"query": "q"}}]}}).to_string(),
        ]
        .join("\n");
        let days = tally_transcript(&t, false);
        let d = &days[&local_day("2026-11-12T10:00:00Z".parse().unwrap())];
        assert_eq!((d.requests, d.prompts, d.misses, d.cold_misses, d.idle_misses), (4, 1, 2, 1, 1));
        assert_eq!((d.skipped, d.retried), (1, 1));
        assert_eq!(d.context, 9002 + 9102 + 9151 + 9201);
        assert!((d.per_prompt() - 4.0).abs() < 1e-9);
    }

    #[test]
    fn cache_kept_warm_across_a_break_counts_as_saved() {
        let line = |id: &str, at: &str, write: u64, read: u64, w1h: u64| {
            serde_json::json!({"type": "assistant", "requestId": id, "timestamp": at, "message": {"usage": {
                "input_tokens": 2, "cache_creation_input_tokens": write, "cache_read_input_tokens": read,
                "cache_creation": {"ephemeral_1h_input_tokens": w1h, "ephemeral_5m_input_tokens": 0}}}})
            .to_string()
        };
        let t = [
            line("a", "2026-11-17T10:00:00Z", 100_000, 0, 100_000),
            // 20 minutes later, read from the cache: kept warm.
            line("b", "2026-11-17T10:20:00Z", 1_000, 100_000, 1_000),
            // A minute later: an ordinary hit, not a break.
            line("c", "2026-11-17T10:21:00Z", 500, 101_000, 500),
            // Two hours later: rebuilt (even an hour-long cache is gone).
            line("d", "2026-11-17T12:21:00Z", 101_500, 0, 101_500),
            line("d", "2026-11-17T12:21:00Z", 101_500, 0, 101_500),
        ]
        .join("\n");
        let total = cache_saving(&t).into_values().fold(CacheSaving::default(), |mut a, c| {
            a.add(&c);
            a
        });
        assert_eq!((total.warm_hits, total.warm_tokens, total.write_1h), (1, 100_000, 203_000));
        // 100k read instead of rewritten saves 115k; the dearer writes cost 152,250.
        assert_eq!(total.saved(), 0, "never below zero");
        let warm = CacheSaving { warm_hits: 3, warm_tokens: 900_000, write_1h: 200_000 };
        assert_eq!(warm.saved(), 1_035_000 - 150_000);
    }

    #[test]
    fn active_time_counts_short_gaps_and_not_long_pauses() {
        let rec = |at: &str| json!({"type": "assistant", "requestId": at, "timestamp": at,
            "message": {"usage": {"input_tokens": 1, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 9},
            "content": [{"type": "text", "text": "x"}]}}).to_string();
        let t = [
            rec("2026-11-12T10:00:00Z"),
            rec("2026-11-12T10:00:30Z"), // 30 s of work
            rec("2026-11-12T10:20:00Z"), // 19.5 min away: not work
            rec("2026-11-12T10:21:00Z"), // 60 s of work
        ]
        .join("\n");
        let days = tally_transcript(&t, false);
        assert_eq!(days[&local_day("2026-11-12T10:00:00Z".parse().unwrap())].active_secs, 90);
        // Subagents run alongside the main thread: not counted twice.
        let sub = tally_transcript(&t, true);
        assert!(sub.values().all(|d| d.active_secs == 0));
    }
}
