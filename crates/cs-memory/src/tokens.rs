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
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Config;

/// A pause longer than this lets a 5-minute cache entry expire.
const IDLE_SECS: i64 = 5 * 60;
/// What Commonshell's research hook says when it stops a lookup.
const SKIP_MARK: &str = "Not looked up again";

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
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

/// What a web search result adds to the context, on average: the assumption
/// behind the answered-lookup share of the "tokens saved" estimate (each
/// lookup answered from memory is a search that didn't run).
pub const LOOKUP_TOKENS: u64 = 1_500;

/// Estimated tokens saved per distinct memory-reuse event (a recall digest at
/// session/task start, a `memory_search` tool call, or a `failure-hint`
/// injection, grouped per batch so returning 5–10 learnings in one call counts
/// as one reuse event).
///
/// Basis: a recall digest injects up to [`crate::recall::BUDGET`] (1,800 chars,
/// ~450 tokens; median ~1,150 chars / 5 learnings) and a `memory_search` call
/// returns ~10 learnings, avoiding ~1 exploratory file-read / retry tool turn.
/// Across real Claude transcripts, one agent request averages ~4,760 new tokens
/// (`input + cache_write`); subtracting ~450 tokens of digest overhead and
/// staying conservative yields 3,000 tokens per reuse event.
pub const MEMORY_REUSE_TOKENS: u64 = 3_000;

/// Estimated tokens saved per `.side` test run recorded in `test_runs`.
///
/// Basis: recorded `.side` runs average ~12 steps (median 8–10 commands per
/// test across real runs and repo `.side` suites). Running a `.side` script
/// directly replaces manual browser tool turns, DOM outline snapshots (up to
/// 150 elements), and visual/screenshot back-and-forth. Conservatively
/// estimated at 2,000 tokens per run (~200–250 tokens/step, ~0.4× an average
/// agent request).
pub const SIDE_TEST_TOKENS: u64 = 2_000;

/// Recorded counts that feed the estimated tokens-saved breakdown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavingsInputs {
    /// Distinct memory-reuse events (`recall`, `search`, `failure-hint`).
    pub memory_reuses: u64,
    /// Executed `.side` test runs recorded in `test_runs`.
    pub side_runs: u64,
    /// Web lookups answered/skipped from research memory without running a search.
    pub answered_lookups: u64,
    /// Measured warm-cache tokens saved across breaks (0 on Claude subscriptions).
    pub cache_saved_tokens: u64,
    /// Requests that read a warm cache after a 5–60 minute break.
    pub warm_hits: u64,
}

impl SavingsInputs {
    pub fn is_empty(&self) -> bool {
        self.memory_reuses == 0
            && self.side_runs == 0
            && self.answered_lookups == 0
            && self.cache_saved_tokens == 0
            && self.warm_hits == 0
    }

    pub fn add(&mut self, other: &SavingsInputs) {
        self.memory_reuses = self.memory_reuses.saturating_add(other.memory_reuses);
        self.side_runs = self.side_runs.saturating_add(other.side_runs);
        self.answered_lookups = self.answered_lookups.saturating_add(other.answered_lookups);
        self.cache_saved_tokens = self.cache_saved_tokens.saturating_add(other.cache_saved_tokens);
        self.warm_hits = self.warm_hits.saturating_add(other.warm_hits);
    }

    /// Monotonically merge `other` into `self` (taking the max per field).
    /// Returns `true` if any field increased.
    pub fn merge_max(&mut self, other: &SavingsInputs) -> bool {
        let mut changed = false;
        let mut bump = |a: &mut u64, b: u64| {
            if b > *a {
                *a = b;
                changed = true;
            }
        };
        bump(&mut self.memory_reuses, other.memory_reuses);
        bump(&mut self.side_runs, other.side_runs);
        bump(&mut self.answered_lookups, other.answered_lookups);
        bump(&mut self.cache_saved_tokens, other.cache_saved_tokens);
        bump(&mut self.warm_hits, other.warm_hits);
        changed
    }
}

pub const SAVINGS_HISTORY_VERSION: u32 = 1;

/// Durable per-day savings event counts persisted on disk
/// (`~/.commonshell/memory/savings-history.json`).
///
/// Backfilled from existing recorded events (`episode_uses`, `test_runs`,
/// `events`, and Claude transcripts) and merged monotonically so totals and
/// per-day history survive app/PC restarts, transient DB lock contention at
/// startup, and Claude Code's transcript retention cleanup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavingsHistory {
    pub version: u32,
    /// Local UTC offset in seconds when `by_day` was bucketed.
    #[serde(default)]
    pub tz_offset: Option<i32>,
    /// Per local day (`YYYY-MM-DD`) recorded savings inputs.
    #[serde(default)]
    pub by_day: BTreeMap<String, SavingsInputs>,
}

impl Default for SavingsHistory {
    fn default() -> Self {
        Self {
            version: SAVINGS_HISTORY_VERSION,
            tz_offset: None,
            by_day: BTreeMap::new(),
        }
    }
}

impl SavingsHistory {
    /// Load persisted savings history from `path`, returning an empty history
    /// when the file does not exist yet or cannot be parsed.
    pub fn load(path: &Path) -> Self {
        let Ok(bytes) = std::fs::read(path) else {
            return Self::default();
        };
        match serde_json::from_slice::<Self>(&bytes) {
            Ok(h) if h.version == SAVINGS_HISTORY_VERSION => h,
            _ => Self::default(),
        }
    }

    /// Atomically persist savings history to `path` (`write` + `sync_all` + `rename`)
    /// so recorded counts survive an unclean shutdown or PC restart.
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        use std::io::Write;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let bytes = serde_json::to_vec_pretty(self)?;
        let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
        {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(&bytes)?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Merge freshly read per-day event counts into persisted history.
    /// Returns `true` if the persisted state changed and should be saved.
    pub fn merge_live(
        &mut self,
        live: &BTreeMap<String, SavingsInputs>,
        tz_offset: i32,
        all_sources_ok: bool,
    ) -> bool {
        let mut changed = false;
        if all_sources_ok && self.tz_offset.is_some_and(|prev| prev != tz_offset) {
            // Timezone changed and all live DBs were read cleanly: re-bucket
            // DB-backed event counts from live timestamps while retaining any
            // historical warm-cache savings from older transcripts.
            let mut next: BTreeMap<String, SavingsInputs> = BTreeMap::new();
            for (day, prev) in &self.by_day {
                if prev.cache_saved_tokens > 0 || prev.warm_hits > 0 {
                    next.insert(
                        day.clone(),
                        SavingsInputs {
                            cache_saved_tokens: prev.cache_saved_tokens,
                            warm_hits: prev.warm_hits,
                            ..Default::default()
                        },
                    );
                }
            }
            for (day, cur) in live {
                if cur.is_empty() {
                    continue;
                }
                let entry = next.entry(day.clone()).or_default();
                entry.memory_reuses = cur.memory_reuses;
                entry.side_runs = cur.side_runs;
                entry.answered_lookups = cur.answered_lookups;
                entry.cache_saved_tokens = entry.cache_saved_tokens.max(cur.cache_saved_tokens);
                entry.warm_hits = entry.warm_hits.max(cur.warm_hits);
            }
            if next != self.by_day {
                self.by_day = next;
            }
            self.tz_offset = Some(tz_offset);
            return true;
        }
        for (day, cur) in live {
            if cur.is_empty() {
                continue;
            }
            let entry = self.by_day.entry(day.clone()).or_default();
            if entry.merge_max(cur) {
                changed = true;
            }
        }
        if self.tz_offset.is_none() && all_sources_ok {
            self.tz_offset = Some(tz_offset);
            changed = true;
        }
        changed
    }

    /// All-time sum across every recorded day.
    pub fn total(&self) -> SavingsInputs {
        let mut sum = SavingsInputs::default();
        for d in self.by_day.values() {
            sum.add(d);
        }
        sum
    }

    /// Recorded inputs for one local day (`YYYY-MM-DD`), or zeros if none.
    pub fn day(&self, day: &str) -> SavingsInputs {
        self.by_day.get(day).copied().unwrap_or_default()
    }
}

/// Estimated tokens-saved breakdown for a period (all time or today).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SavingsBreakdown {
    pub memory_reuses: u64,
    pub memory_saved_tokens: u64,
    pub side_runs: u64,
    pub side_saved_tokens: u64,
    pub answered_lookups: u64,
    pub lookup_saved_tokens: u64,
    pub warm_hits: u64,
    pub cache_saved_tokens: u64,
    pub saved_est_tokens: u64,
}

impl SavingsInputs {
    /// Estimate total tokens saved from real recorded event counts and measured
    /// warm-cache savings:
    /// `(memory_reuses × MEMORY_REUSE_TOKENS) + (side_runs × SIDE_TEST_TOKENS)
    ///  + (answered_lookups × LOOKUP_TOKENS) + cache_saved_tokens`.
    pub fn estimate(self) -> SavingsBreakdown {
        let memory_saved_tokens = self.memory_reuses.saturating_mul(MEMORY_REUSE_TOKENS);
        let side_saved_tokens = self.side_runs.saturating_mul(SIDE_TEST_TOKENS);
        let lookup_saved_tokens = self.answered_lookups.saturating_mul(LOOKUP_TOKENS);
        let saved_est_tokens = memory_saved_tokens
            .saturating_add(side_saved_tokens)
            .saturating_add(lookup_saved_tokens)
            .saturating_add(self.cache_saved_tokens);
        SavingsBreakdown {
            memory_reuses: self.memory_reuses,
            memory_saved_tokens,
            side_runs: self.side_runs,
            side_saved_tokens,
            answered_lookups: self.answered_lookups,
            lookup_saved_tokens,
            warm_hits: self.warm_hits,
            cache_saved_tokens: self.cache_saved_tokens,
            saved_est_tokens,
        }
    }
}

/// The day a moment falls on for the person (their local date, `YYYY-MM-DD`).
pub fn local_day(t: chrono::DateTime<chrono::Utc>) -> String {
    t.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string()
}

/// Cached local-day formatter: transcript lines are chronological, so avoiding
/// `format!("%Y-%m-%d")` on every line removes almost all day-string allocations.
struct DayFmt {
    last: Option<(chrono::NaiveDate, String)>,
}

impl DayFmt {
    fn new() -> Self {
        Self { last: None }
    }
    fn day(&mut self, at: Option<chrono::DateTime<chrono::Utc>>) -> &str {
        let Some(t) = at else {
            return "unknown";
        };
        let d = t.with_timezone(&chrono::Local).date_naive();
        if self.last.as_ref().is_none_or(|(prev, _)| *prev != d) {
            self.last = Some((d, d.format("%Y-%m-%d").to_string()));
        }
        &self.last.as_ref().unwrap().1
    }
}

#[derive(Deserialize)]
struct CacheCreationObj {
    #[serde(default)]
    ephemeral_1h_input_tokens: u64,
}

#[derive(Deserialize)]
struct UsageObj {
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    cache_creation_input_tokens: u64,
    #[serde(default)]
    cache_read_input_tokens: u64,
    #[serde(default)]
    cache_creation: Option<CacheCreationObj>,
}

#[derive(Deserialize)]
struct FastMessage<'a> {
    #[serde(borrow)]
    id: Option<&'a str>,
    usage: Option<UsageObj>,
}

#[derive(Deserialize)]
struct FastLine<'a> {
    #[serde(rename = "type", borrow)]
    kind: Option<&'a str>,
    #[serde(borrow)]
    timestamp: Option<&'a str>,
    #[serde(rename = "isMeta", default)]
    is_meta: bool,
    #[serde(rename = "isSidechain", default)]
    is_sidechain: bool,
    #[serde(rename = "requestId", borrow)]
    request_id: Option<&'a str>,
    message: Option<FastMessage<'a>>,
}

#[derive(Deserialize)]
struct PromptBlock<'a> {
    #[serde(rename = "type", borrow)]
    kind: Option<&'a str>,
    #[serde(default)]
    text: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum PromptContent<'a> {
    Str(String),
    #[serde(borrow)]
    Arr(Vec<PromptBlock<'a>>),
    Other(serde::de::IgnoredAny),
}

#[derive(Deserialize)]
struct PromptMessage<'a> {
    #[serde(borrow)]
    content: Option<PromptContent<'a>>,
}

#[derive(Deserialize)]
struct PromptLine<'a> {
    #[serde(borrow)]
    message: Option<PromptMessage<'a>>,
}

fn is_prompt_fast(raw: &str) -> bool {
    let Ok(pl) = serde_json::from_str::<PromptLine>(raw) else { return false };
    let Some(content) = pl.message.and_then(|m| m.content) else { return false };
    match content {
        PromptContent::Str(s) => !s.trim_start().starts_with('<') && !s.trim().is_empty(),
        PromptContent::Arr(b) => {
            !b.iter().any(|x| x.kind == Some("tool_result"))
                && b.iter().any(|x| {
                    x.kind == Some("text") && !x.text.as_deref().unwrap_or_default().trim_start().starts_with('<')
                })
        }
        PromptContent::Other(_) => false,
    }
}

/// Single-pass tally + cache-saving state machine over transcript lines.
struct TranscriptAcc {
    subagent: bool,
    days: BTreeMap<String, Tally>,
    cache_days: BTreeMap<String, CacheSaving>,
    seen_req: HashSet<String>,
    last_at: Option<chrono::DateTime<chrono::Utc>>,
    cache_last_at: Option<chrono::DateTime<chrono::Utc>>,
    active_prev: Option<chrono::DateTime<chrono::Utc>>,
    first: bool,
    calls: HashMap<String, String>,
    refused: HashSet<String>,
    day_fmt: DayFmt,
}

impl TranscriptAcc {
    fn new(subagent: bool) -> Self {
        Self {
            subagent,
            days: BTreeMap::new(),
            cache_days: BTreeMap::new(),
            seen_req: HashSet::new(),
            last_at: None,
            cache_last_at: None,
            active_prev: None,
            first: true,
            calls: HashMap::new(),
            refused: HashSet::new(),
            day_fmt: DayFmt::new(),
        }
    }

    fn feed(&mut self, raw: &str) {
        let Ok(fl) = serde_json::from_str::<FastLine>(raw) else { return };
        let at = fl
            .timestamp
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
            .map(|t| t.with_timezone(&chrono::Utc));
        let day = self.day_fmt.day(at).to_string();
        // Active time: the main thread's own records, gaps under the idle limit.
        if let (Some(now), Some(prev), false) = (at, self.active_prev, self.subagent) {
            let gap = (now - prev).num_seconds();
            if (1..=IDLE_SECS).contains(&gap) {
                self.days.entry(day.clone()).or_default().active_secs += gap as u64;
            }
        }
        if !self.subagent && at.is_some() {
            self.active_prev = at;
        }
        match fl.kind {
            Some("assistant") => {
                // Only parse `content` when this line actually has a tool_use block.
                if raw.contains("\"tool_use\"")
                    && let Ok(v) = serde_json::from_str::<Value>(raw)
                {
                    for b in v["message"]["content"].as_array().into_iter().flatten() {
                        if b["type"] == "tool_use" {
                            let key = format!("{} {}", b["name"].as_str().unwrap_or_default(), b["input"]);
                            if self.refused.contains(&key) {
                                self.days.entry(day.clone()).or_default().retried += 1;
                                self.refused.remove(&key);
                            }
                            self.calls.insert(b["id"].as_str().unwrap_or_default().to_string(), key);
                        }
                    }
                }
                let req = fl.request_id.or_else(|| fl.message.as_ref().and_then(|m| m.id)).unwrap_or_default();
                let Some(u) = fl.message.as_ref().and_then(|m| m.usage.as_ref()) else { return };
                if req.is_empty() || !self.seen_req.insert(req.to_string()) {
                    return;
                }
                let (input, write, read) = (u.input_tokens, u.cache_creation_input_tokens, u.cache_read_input_tokens);
                // Cache saving (matches `cache_saving` semantics even when ctx == 0).
                if !self.subagent {
                    let cd = self.cache_days.entry(day.clone()).or_default();
                    cd.write_1h += u.cache_creation.as_ref().map(|c| c.ephemeral_1h_input_tokens).unwrap_or(0);
                    if let (Some(a), Some(b)) = (self.cache_last_at, at) {
                        let gap = (b - a).num_seconds();
                        if gap > IDLE_SECS && gap <= HOUR_SECS && read * 2 >= input + write + read && read > 0 {
                            cd.warm_hits += 1;
                            cd.warm_tokens += read;
                        }
                    }
                    if at.is_some() {
                        self.cache_last_at = at;
                    }
                }
                let ctx = input + write + read;
                if ctx == 0 {
                    return;
                }
                let t = self.days.entry(day).or_default();
                t.requests += 1;
                if self.subagent {
                    t.subagent_requests += 1;
                }
                t.context += ctx;
                t.cache_read += read;
                t.cache_write += write;
                if read * 2 < ctx {
                    t.misses += 1;
                    if self.first {
                        t.cold_misses += 1;
                    } else if let (Some(a), Some(b)) = (self.last_at, at)
                        && (b - a).num_seconds() > IDLE_SECS
                    {
                        t.idle_misses += 1;
                    }
                }
                self.first = false;
                if at.is_some() {
                    self.last_at = at;
                }
            }
            Some("user") => {
                if !fl.is_meta && !fl.is_sidechain && !self.subagent && is_prompt_fast(raw) {
                    self.days.entry(day.clone()).or_default().prompts += 1;
                }
                if (raw.contains("hook error:") || raw.contains("blocked by hook"))
                    && let Ok(v) = serde_json::from_str::<Value>(raw)
                {
                    for b in v["message"]["content"].as_array().into_iter().flatten() {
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
                        let t = self.days.entry(day.clone()).or_default();
                        if text.contains(SKIP_MARK) {
                            t.skipped += 1;
                        } else {
                            t.denied += 1;
                        }
                        if let Some(k) = self.calls.get(b["tool_use_id"].as_str().unwrap_or_default()) {
                            self.refused.insert(k.clone());
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn tally_file_both(path: &Path, subagent: bool) -> Option<(BTreeMap<String, Tally>, BTreeMap<String, CacheSaving>)> {
    let f = std::fs::File::open(path).ok()?;
    let mut reader = std::io::BufReader::with_capacity(64 * 1024, f);
    let mut acc = TranscriptAcc::new(subagent);
    let mut buf = String::new();
    loop {
        buf.clear();
        match reader.read_line(&mut buf) {
            Ok(0) => break,
            Ok(_) => acc.feed(buf.trim_end_matches(['\r', '\n'])),
            Err(_) => break,
        }
    }
    Some((acc.days, acc.cache_days))
}

/// Totals for one transcript, by day.
pub fn tally_transcript(jsonl: &str, subagent: bool) -> BTreeMap<String, Tally> {
    let mut acc = TranscriptAcc::new(subagent);
    for raw in jsonl.lines() {
        acc.feed(raw);
    }
    acc.days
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
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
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
    let mut acc = TranscriptAcc::new(false);
    for raw in jsonl.lines() {
        acc.feed(raw);
    }
    acc.cache_days
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedTranscript {
    len: u64,
    mtime_secs: i64,
    mtime_nanos: u32,
    subagent: bool,
    days: BTreeMap<String, Tally>,
    cache_days: BTreeMap<String, CacheSaving>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct FileCache {
    version: u32,
    tz_offset: i32,
    entries: HashMap<String, CachedTranscript>,
}

const CACHE_VERSION: u32 = 1;

static MEM_CACHE: Mutex<Option<FileCache>> = Mutex::new(None);

/// Clear the in-memory transcript tally cache (used by tests simulating an app/PC restart).
pub fn clear_mem_cache() {
    if let Ok(mut guard) = MEM_CACHE.lock() {
        *guard = None;
    }
}

pub fn current_tz_offset() -> i32 {
    chrono::Local::now().offset().local_minus_utc()
}

fn file_sig(path: &Path) -> Option<(u64, i64, u32)> {
    let meta = std::fs::metadata(path).ok()?;
    let dur = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some((meta.len(), dur.as_secs() as i64, dur.subsec_nanos()))
}

fn load_cache(cache_path: Option<&Path>, tz_offset: i32) -> FileCache {
    if let Ok(guard) = MEM_CACHE.lock()
        && let Some(c) = guard.as_ref()
        && c.version == CACHE_VERSION
        && c.tz_offset == tz_offset
    {
        return FileCache {
            version: c.version,
            tz_offset: c.tz_offset,
            entries: c.entries.clone(),
        };
    }
    if let Some(p) = cache_path
        && let Ok(bytes) = std::fs::read(p)
        && let Ok(c) = serde_json::from_slice::<FileCache>(&bytes)
        && c.version == CACHE_VERSION
        && c.tz_offset == tz_offset
    {
        return c;
    }
    FileCache {
        version: CACHE_VERSION,
        tz_offset,
        entries: HashMap::new(),
    }
}

fn save_cache(cache_path: Option<&Path>, cache: FileCache) {
    if let Some(p) = cache_path {
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(bytes) = serde_json::to_vec(&cache) {
            let tmp = p.with_extension(format!("tmp.{}", std::process::id()));
            if std::fs::write(&tmp, bytes).is_ok() {
                let _ = std::fs::rename(&tmp, p);
            }
        }
    }
    if let Ok(mut guard) = MEM_CACHE.lock() {
        *guard = Some(cache);
    }
}

/// [`cache_saving`] over the transcripts of the sessions in `ids` (file name
/// `<id>.jsonl` anywhere under `projects`): by day, and in total.
pub fn cache_savings(projects: &Path, ids: &HashSet<String>) -> (BTreeMap<String, CacheSaving>, CacheSaving) {
    let mut files = Vec::new();
    transcripts(projects, &mut files);
    let targets: Vec<PathBuf> = files
        .into_iter()
        .filter(|f| {
            // Subagents' own transcripts sit in `<id>/subagents/`: they rarely
            // pause, and their cache lifetime is their own.
            let stem = f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            ids.contains(&stem)
        })
        .collect();
    let tz = current_tz_offset();
    let mut cache = load_cache(None, tz);
    let mut to_parse: Vec<(PathBuf, String, u64, i64, u32)> = Vec::new();
    let mut by_day: BTreeMap<String, CacheSaving> = BTreeMap::new();
    let mut total = CacheSaving::default();
    for f in targets {
        let key = f.to_string_lossy().into_owned();
        let Some((len, ms, mn)) = file_sig(&f) else { continue };
        if let Some(hit) = cache.entries.get(&key)
            && !hit.subagent
            && hit.len == len
            && hit.mtime_secs == ms
            && hit.mtime_nanos == mn
        {
            for (day, c) in &hit.cache_days {
                by_day.entry(day.clone()).or_default().add(c);
                total.add(c);
            }
        } else {
            to_parse.push((f, key, len, ms, mn));
        }
    }
    if !to_parse.is_empty() {
        let parsed = parse_batch(&to_parse, false);
        for (key, entry) in parsed {
            for (day, c) in &entry.cache_days {
                by_day.entry(day.clone()).or_default().add(c);
                total.add(c);
            }
            cache.entries.insert(key, entry);
        }
        save_cache(None, cache);
    }
    (by_day, total)
}

fn parse_batch(items: &[(PathBuf, String, u64, i64, u32)], subagent_flag: bool) -> Vec<(String, CachedTranscript)> {
    parse_batch_with_flags(
        &items
            .iter()
            .map(|(p, k, l, ms, mn)| (p.clone(), k.clone(), *l, *ms, *mn, subagent_flag))
            .collect::<Vec<_>>(),
    )
}

fn parse_batch_with_flags(
    items: &[(PathBuf, String, u64, i64, u32, bool)],
) -> Vec<(String, CachedTranscript)> {
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .min(8)
        .min(items.len().max(1));
    if threads <= 1 || items.len() <= 2 {
        return items
            .iter()
            .filter_map(|(path, key, len, ms, mn, subagent)| {
                let (days, cache_days) = tally_file_both(path, *subagent)?;
                Some((
                    key.clone(),
                    CachedTranscript {
                        len: *len,
                        mtime_secs: *ms,
                        mtime_nanos: *mn,
                        subagent: *subagent,
                        days,
                        cache_days,
                    },
                ))
            })
            .collect();
    }
    let chunk_size = items.len().div_ceil(threads);
    let mut out = Vec::with_capacity(items.len());
    std::thread::scope(|s| {
        let handles: Vec<_> = items
            .chunks(chunk_size)
            .map(|chunk| {
                s.spawn(move || {
                    chunk
                        .iter()
                        .filter_map(|(path, key, len, ms, mn, subagent)| {
                            let (days, cache_days) = tally_file_both(path, *subagent)?;
                            Some((
                                key.clone(),
                                CachedTranscript {
                                    len: *len,
                                    mtime_secs: *ms,
                                    mtime_nanos: *mn,
                                    subagent: *subagent,
                                    days,
                                    cache_days,
                                },
                            ))
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        for h in handles {
            if let Ok(part) = h.join() {
                out.extend(part);
            }
        }
    });
    out
}

/// Every transcript under `projects`, plus the summaries logged in `usage`.
pub fn report(projects: &Path, usage: &Path) -> Report {
    report_where(projects, &[usage], |_| true)
}

/// [`report`] for the project folders `keep` accepts, with summaries from each of `usage`.
pub fn report_where(projects: &Path, usage: &[&Path], keep: impl Fn(&str) -> bool) -> Report {
    let (r, _, _) = report_cached(projects, usage, None, None, keep);
    r
}

/// Single-pass report + optional [`CacheSaving`] tally, reusing an incremental
/// per-file cache (in memory and optionally on disk at `cache_path`) keyed by
/// each transcript's `(size, mtime)`. Unchanged transcripts are never re-read.
pub fn report_cached(
    projects: &Path,
    usage: &[&Path],
    cache_path: Option<&Path>,
    cache_ids: Option<&HashSet<String>>,
    keep: impl Fn(&str) -> bool,
) -> (Report, BTreeMap<String, CacheSaving>, CacheSaving) {
    let mut files = Vec::new();
    transcripts(projects, &mut files);
    files.retain(|f| {
        f.strip_prefix(projects)
            .ok()
            .and_then(|r| r.components().next())
            .is_some_and(|c| keep(&c.as_os_str().to_string_lossy()))
    });
    files.sort();

    let tz = current_tz_offset();
    let mut cache = load_cache(cache_path, tz);
    let mut to_parse: Vec<(PathBuf, String, u64, i64, u32, bool)> = Vec::new();
    let mut file_meta: Vec<(PathBuf, String, String, String, bool)> = Vec::with_capacity(files.len());
    let mut live_keys: HashSet<String> = HashSet::with_capacity(files.len());

    for f in files {
        let rel = f.strip_prefix(projects).unwrap_or(&f);
        let mut parts = rel.components().map(|c| c.as_os_str().to_string_lossy().to_string());
        let project = parts.next().unwrap_or_default();
        let subagent = rel.components().any(|c| c.as_os_str() == "subagents");
        let tab = if subagent {
            parts.next().unwrap_or_default()
        } else {
            f.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
        };
        let key = f.to_string_lossy().into_owned();
        let Some((len, ms, mn)) = file_sig(&f) else { continue };
        live_keys.insert(key.clone());
        let hit = cache.entries.get(&key).is_some_and(|e| {
            e.subagent == subagent && e.len == len && e.mtime_secs == ms && e.mtime_nanos == mn
        });
        if !hit {
            to_parse.push((f.clone(), key.clone(), len, ms, mn, subagent));
        }
        file_meta.push((f, key, project, tab, subagent));
    }

    let mut dirty = false;
    if !to_parse.is_empty() {
        for (key, entry) in parse_batch_with_flags(&to_parse) {
            cache.entries.insert(key, entry);
        }
        dirty = true;
    }
    // Prune deleted transcripts only when scanning the full projects dir.
    if cache_path.is_some() {
        let before = cache.entries.len();
        cache.entries.retain(|k, _| live_keys.contains(k));
        if cache.entries.len() != before {
            dirty = true;
        }
    }

    let mut r = Report::default();
    let mut tabs: BTreeMap<String, (String, String, Tally)> = BTreeMap::new();
    let mut cs_by_day: BTreeMap<String, CacheSaving> = BTreeMap::new();
    let mut cs_total = CacheSaving::default();

    for (f, key, project, tab, subagent) in &file_meta {
        let Some(cached) = cache.entries.get(key) else { continue };
        let entry = tabs
            .entry(tab.clone())
            .or_insert_with(|| (project.clone(), String::new(), Tally::default()));
        for (day, t) in &cached.days {
            if entry.1.is_empty() || *day < entry.1 {
                entry.1 = day.clone();
            }
            entry.2.add(t);
            r.by_day.entry(day.clone()).or_default().add(t);
        }
        if !*subagent
            && let Some(ids) = cache_ids
            && let Some(stem) = f.file_stem().map(|s| s.to_string_lossy())
            && ids.contains(stem.as_ref())
        {
            for (day, c) in &cached.cache_days {
                cs_by_day.entry(day.clone()).or_default().add(c);
                cs_total.add(c);
            }
        }
    }

    if dirty || (cache_path.is_some() && !cache_path.unwrap().exists()) {
        save_cache(cache_path, cache);
    } else if let Ok(mut guard) = MEM_CACHE.lock()
        && guard.is_none()
    {
        *guard = Some(cache);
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
    (r, cs_by_day, cs_total)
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

/// A zero-context day entry (`Tally & { day }`) for days that have recorded
/// savings events (e.g. memory reuse or `.side` test runs) without a Claude transcript.
pub fn empty_day_json(day: &str) -> Value {
    let mut v = tally_json(&Tally::default());
    v["day"] = Value::String(day.to_string());
    v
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

    #[test]
    fn report_cached_reuses_unchanged_files_and_invalidates_on_append() {
        let dir = tempfile::tempdir().unwrap();
        let proj = dir.path().join("projects").join("demo");
        std::fs::create_dir_all(&proj).unwrap();
        let tr = proj.join("tab1.jsonl");
        let l1 = json!({"type": "assistant", "requestId": "r1", "timestamp": "2026-11-17T10:00:00Z", "message": {"usage": {
            "input_tokens": 2, "cache_creation_input_tokens": 1000, "cache_read_input_tokens": 0,
            "cache_creation": {"ephemeral_1h_input_tokens": 1000}}}}).to_string();
        std::fs::write(&tr, format!("{l1}\n")).unwrap();
        let cache = dir.path().join("cache/tallies.json");
        let ids: HashSet<String> = ["tab1".into()].into_iter().collect();

        let (r1, _, c1) = report_cached(&dir.path().join("projects"), &[], Some(&cache), Some(&ids), |_| true);
        assert_eq!(r1.total.requests, 1);
        assert_eq!(r1.total.context, 1002);
        assert_eq!(c1.write_1h, 1000);
        assert!(cache.exists());

        // Warm hit: same totals.
        let (r2, _, c2) = report_cached(&dir.path().join("projects"), &[], Some(&cache), Some(&ids), |_| true);
        assert_eq!(r2.total, r1.total);
        assert_eq!(c2, c1);

        // Append a warm-hit request 20 minutes later: file size changes, cache invalidates.
        let l2 = json!({"type": "assistant", "requestId": "r2", "timestamp": "2026-11-17T10:20:00Z", "message": {"usage": {
            "input_tokens": 2, "cache_creation_input_tokens": 50, "cache_read_input_tokens": 1000,
            "cache_creation": {"ephemeral_1h_input_tokens": 50}}}}).to_string();
        std::fs::write(&tr, format!("{l1}\n{l2}\n")).unwrap();
        let (r3, _, c3) = report_cached(&dir.path().join("projects"), &[], Some(&cache), Some(&ids), |_| true);
        assert_eq!(r3.total.requests, 2);
        assert_eq!(r3.total.context, 2054);
        assert_eq!(c3.warm_hits, 1);
        assert_eq!(c3.warm_tokens, 1000);
    }

    #[test]
    fn savings_estimate_combines_memory_side_lookup_and_cache() {
        let b = SavingsInputs {
            memory_reuses: 10,
            side_runs: 5,
            answered_lookups: 2,
            cache_saved_tokens: 1_234,
            warm_hits: 3,
        }
        .estimate();
        assert_eq!(b.memory_saved_tokens, 10 * MEMORY_REUSE_TOKENS);
        assert_eq!(b.side_saved_tokens, 5 * SIDE_TEST_TOKENS);
        assert_eq!(b.lookup_saved_tokens, 2 * LOOKUP_TOKENS);
        assert_eq!(b.cache_saved_tokens, 1_234);
        assert_eq!(b.warm_hits, 3);
        assert_eq!(
            b.saved_est_tokens,
            10 * MEMORY_REUSE_TOKENS + 5 * SIDE_TEST_TOKENS + 2 * LOOKUP_TOKENS + 1_234
        );
    }

    #[test]
    fn savings_history_persists_across_restart_and_never_resets_on_empty_live_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("savings-history.json");

        // Initial session records events on two days and saves to disk.
        let mut h = SavingsHistory::load(&path);
        assert!(h.by_day.is_empty());
        let mut live = BTreeMap::new();
        live.insert(
            "2026-12-11".into(),
            SavingsInputs { memory_reuses: 4, side_runs: 2, answered_lookups: 1, cache_saved_tokens: 500, warm_hits: 1 },
        );
        live.insert(
            "2026-12-12".into(),
            SavingsInputs { memory_reuses: 7, side_runs: 3, answered_lookups: 0, cache_saved_tokens: 0, warm_hits: 0 },
        );
        assert!(h.merge_live(&live, -21600, true));
        h.save(&path).unwrap();

        // Simulate PC/app restart: reload fresh from disk.
        let mut reloaded = SavingsHistory::load(&path);
        assert_eq!(reloaded.by_day.len(), 2);
        assert_eq!(reloaded.day("2026-12-11").memory_reuses, 4);
        assert_eq!(reloaded.day("2026-12-12").side_runs, 3);
        assert_eq!(reloaded.total().memory_reuses, 11);
        assert_eq!(reloaded.total().side_runs, 5);
        assert_eq!(reloaded.total().answered_lookups, 1);
        assert_eq!(reloaded.total().cache_saved_tokens, 500);

        // Even if a startup DB read fails and returns empty live counts, history stays intact.
        let empty = BTreeMap::new();
        assert!(!reloaded.merge_live(&empty, -21600, false));
        assert_eq!(reloaded.total().memory_reuses, 11);
        assert_eq!(reloaded.day("2026-12-11").estimate().saved_est_tokens, 4 * MEMORY_REUSE_TOKENS + 2 * SIDE_TEST_TOKENS + LOOKUP_TOKENS + 500);

        // New events on an existing day and a new day accumulate monotonically.
        let mut later = BTreeMap::new();
        later.insert(
            "2026-12-12".into(),
            SavingsInputs { memory_reuses: 10, side_runs: 3, answered_lookups: 2, cache_saved_tokens: 0, warm_hits: 0 },
        );
        later.insert(
            "2026-12-13".into(),
            SavingsInputs { memory_reuses: 2, side_runs: 1, answered_lookups: 0, cache_saved_tokens: 0, warm_hits: 0 },
        );
        assert!(reloaded.merge_live(&later, -21600, true));
        reloaded.save(&path).unwrap();

        let after_second_restart = SavingsHistory::load(&path);
        assert_eq!(after_second_restart.by_day.len(), 3);
        assert_eq!(after_second_restart.day("2026-12-11").memory_reuses, 4);
        assert_eq!(after_second_restart.day("2026-12-12").memory_reuses, 10);
        assert_eq!(after_second_restart.day("2026-12-12").answered_lookups, 2);
        assert_eq!(after_second_restart.day("2026-12-13").side_runs, 1);
        assert_eq!(after_second_restart.total().memory_reuses, 16);
    }

    #[test]
    fn savings_history_re_buckets_cleanly_on_timezone_change_and_handles_corrupt_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("savings-history.json");
        std::fs::write(&path, b"{not valid json").unwrap();
        let mut h = SavingsHistory::load(&path);
        assert!(h.by_day.is_empty());

        let mut live1 = BTreeMap::new();
        live1.insert(
            "2026-12-11".into(),
            SavingsInputs { memory_reuses: 3, side_runs: 1, answered_lookups: 0, cache_saved_tokens: 400, warm_hits: 1 },
        );
        h.merge_live(&live1, -21600, true);

        // User moves to UTC+0: same event shifts to 2026-12-12; all sources readable -> re-bucket without double-counting DB events.
        let mut live2 = BTreeMap::new();
        live2.insert(
            "2026-12-12".into(),
            SavingsInputs { memory_reuses: 3, side_runs: 1, answered_lookups: 0, cache_saved_tokens: 0, warm_hits: 0 },
        );
        assert!(h.merge_live(&live2, 0, true));
        assert_eq!(h.day("2026-12-11").memory_reuses, 0);
        assert_eq!(h.day("2026-12-11").cache_saved_tokens, 400);
        assert_eq!(h.day("2026-12-12").memory_reuses, 3);
        assert_eq!(h.total().memory_reuses, 3);
    }
}
