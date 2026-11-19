//! A minimal MCP client for the local Graphiti server (streamable HTTP):
//! initialize once, then call tools. Responses may come back as plain JSON or
//! as a server-sent-event stream; both are handled.

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};

use crate::ledger::{Ingest, Ledger};
use crate::{Config, Episode, net};

pub struct Graphiti {
    http: reqwest::blocking::Client,
    url: String,
    session: Option<String>,
    next_id: u64,
}

const PROTOCOL: &str = "2025-06-18";

impl Graphiti {
    /// Connect and run the MCP handshake (with the usual timeout and one retry).
    pub fn connect(cfg: &Config) -> Result<Self> {
        anyhow::ensure!(
            cfg.features.on(crate::Feature::MemoryGraph),
            "the memory graph is turned off ({}=off)",
            crate::Feature::MemoryGraph.key()
        );
        Self::connect_with(&cfg.graphiti_url, cfg.net_timeout)
    }

    pub fn connect_with(url: &str, timeout: Duration) -> Result<Self> {
        let mut g = Self {
            http: net::client(timeout)?,
            url: url.to_string(),
            session: None,
            next_id: 1,
        };
        net::with_retry("graphiti handshake", || g.handshake())?;
        Ok(g)
    }

    fn handshake(&mut self) -> Result<()> {
        self.session = None;
        let init = self.post(json!({
            "jsonrpc": "2.0", "id": 0, "method": "initialize",
            "params": {
                "protocolVersion": PROTOCOL,
                "capabilities": {},
                "clientInfo": {"name": "commonshell-memory", "version": env!("CARGO_PKG_VERSION")}
            }
        }))?;
        if init.get("error").is_some() {
            bail!("initialize failed: {}", init["error"]);
        }
        self.post(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))?;
        Ok(())
    }

    /// POST one JSON-RPC message; returns the response for its id (Null for notifications).
    fn post(&mut self, msg: Value) -> Result<Value> {
        let mut req = self
            .http
            .post(&self.url)
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", PROTOCOL)
            .json(&msg);
        if let Some(s) = &self.session {
            req = req.header("Mcp-Session-Id", s);
        }
        let resp = net::check(req.send().context("graphiti unreachable")?, "graphiti")?;
        if let Some(s) = resp
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
        {
            self.session = Some(s.to_string());
        }
        let is_sse = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|c| c.starts_with("text/event-stream"));
        let body = resp.text()?;
        if msg.get("id").is_none() || body.trim().is_empty() {
            return Ok(Value::Null);
        }
        if is_sse {
            parse_sse(&body, &msg["id"])
        } else {
            Ok(serde_json::from_str(&body)?)
        }
    }

    /// Call a tool and return its structured result.
    pub fn call(&mut self, tool: &str, args: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        let resp = self.post(json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": tool, "arguments": args}
        }))?;
        if let Some(e) = resp.get("error") {
            bail!("{tool}: {}", e["message"].as_str().unwrap_or("error"));
        }
        let result = &resp["result"];
        let value = tool_value(result);
        if result["isError"].as_bool() == Some(true)
            || value.get("error").is_some_and(|e| !e.is_null())
        {
            bail!(
                "{tool}: {}",
                value
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or(&value.to_string())
            );
        }
        Ok(value)
    }

    pub fn status(&mut self) -> Result<Value> {
        self.call("get_status", json!({}))
    }

    /// Queue an episode for extraction in its space's group.
    pub fn add_episode(&mut self, e: &Episode) -> Result<()> {
        self.call(
            "add_memory",
            json!({
                "name": e.graph_name(),
                "episode_body": e.graph_body(),
                "group_id": e.space.as_str(),
                "source": "text",
                "source_description": format!("commonshell {} learning ({})", e.space, e.kind.as_str()),
                "reference_time": e.created_at,
            }),
        )?;
        Ok(())
    }

    /// Facts relevant to `query` across the given spaces.
    pub fn search_facts(
        &mut self,
        query: &str,
        groups: &[&str],
        max: usize,
    ) -> Result<Vec<String>> {
        let v = self.call(
            "search_memory_facts",
            json!({"query": query, "group_ids": groups, "max_facts": max}),
        )?;
        Ok(v["facts"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|f| f["fact"].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default())
    }

    /// Entities relevant to `query` (name and summary) across the given spaces.
    pub fn search_nodes(
        &mut self,
        query: &str,
        groups: &[&str],
        max: usize,
    ) -> Result<Vec<(String, String)>> {
        let v = self.call(
            "search_nodes",
            json!({"query": query, "group_ids": groups, "max_nodes": max}),
        )?;
        Ok(v["nodes"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|n| {
                        let name = n["name"].as_str()?.to_string();
                        Some((name, n["summary"].as_str().unwrap_or_default().to_string()))
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    /// Names of episodes in a group (most recent first).
    pub fn episode_names(&mut self, group: &str, max: usize) -> Result<Vec<String>> {
        Ok(self
            .episodes(group, max)?
            .into_iter()
            .map(|e| e.name)
            .collect())
    }

    /// Episodes stored in a group (most recent first).
    pub fn episodes(&mut self, group: &str, max: usize) -> Result<Vec<GraphEpisode>> {
        let v = self.call(
            "get_episodes",
            json!({"group_ids": [group], "max_episodes": max}),
        )?;
        Ok(v["episodes"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|e| {
                        Some(GraphEpisode {
                            graph_uuid: e["uuid"].as_str()?.to_string(),
                            name: e["name"].as_str()?.to_string(),
                            created_at: e["created_at"].as_str().unwrap_or_default().to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    pub fn delete_episode(&mut self, graph_uuid: &str, group: &str) -> Result<()> {
        self.call(
            "delete_episode",
            json!({"uuid": graph_uuid, "group_id": group}),
        )?;
        Ok(())
    }
}

/// A tool result: `structuredContent` (unwrapped from `result` when the server
/// wraps it), else the first text block parsed as JSON.
fn tool_value(result: &Value) -> Value {
    if let Some(s) = result.get("structuredContent").filter(|s| !s.is_null()) {
        return s.get("result").cloned().unwrap_or_else(|| s.clone());
    }
    let text = result["content"][0]["text"].as_str().unwrap_or_default();
    serde_json::from_str(text).unwrap_or_else(|_| json!({"message": text}))
}

fn parse_sse(body: &str, id: &Value) -> Result<Value> {
    let mut data = String::new();
    let mut found = None;
    let mut flush = |data: &mut String| {
        if let Ok(v) = serde_json::from_str::<Value>(data)
            && v.get("id") == Some(id)
        {
            found = Some(v);
        }
        data.clear();
    };
    for line in body.lines() {
        if let Some(d) = line.strip_prefix("data:") {
            data.push_str(d.trim_start());
        } else if line.trim().is_empty() && !data.is_empty() {
            flush(&mut data);
        }
    }
    if !data.is_empty() {
        flush(&mut data);
    }
    found.ok_or_else(|| anyhow!("no response for request {id} in event stream"))
}

/// An episode as stored in the graph.
#[derive(Debug, Clone)]
pub struct GraphEpisode {
    /// Graphiti's own id (not the ledger UUID).
    pub graph_uuid: String,
    /// `<kind> ep-<ledger uuid>`
    pub name: String,
    pub created_at: String,
}

impl GraphEpisode {
    /// The ledger UUID carried in the name, for episodes Commonshell wrote.
    pub fn ledger_uuid(&self) -> Option<&str> {
        self.name
            .rsplit_once("ep-")
            .map(|(_, u)| u)
            .filter(|u| uuid::Uuid::parse_str(u).is_ok())
    }
}

/// Extra copies of the same episode, oldest kept: what to delete.
pub fn duplicates(episodes: &[GraphEpisode]) -> Vec<&GraphEpisode> {
    let mut by_uuid: std::collections::HashMap<&str, Vec<&GraphEpisode>> = Default::default();
    for e in episodes {
        if let Some(u) = e.ledger_uuid() {
            by_uuid.entry(u).or_default().push(e);
        }
    }
    let mut extra = Vec::new();
    for mut copies in by_uuid.into_values() {
        copies.sort_by(|a, b| {
            a.created_at
                .cmp(&b.created_at)
                .then(a.graph_uuid.cmp(&b.graph_uuid))
        });
        extra.extend(copies.into_iter().skip(1));
    }
    extra
}

/// Remove duplicate copies of episodes from both spaces' graphs. A copy can
/// appear when an episode was re-sent while Graphiti was still extracting the
/// first one. Returns how many were removed.
pub fn remove_duplicates(g: &mut Graphiti) -> Result<usize> {
    let mut removed = 0;
    for group in ["private", "team"] {
        let episodes = g.episodes(group, 10_000)?;
        for d in duplicates(&episodes) {
            g.delete_episode(&d.graph_uuid, group)?;
            removed += 1;
        }
    }
    Ok(removed)
}

/// What one ingestion pass did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct IngestReport {
    /// Sent to Graphiti now.
    pub sent: usize,
    /// Seen in the graph, so done for good.
    pub confirmed: usize,
    /// Sent earlier, not in the graph yet, still within the grace period.
    pub waiting: usize,
    /// Duplicate copies removed from the graph.
    pub deduped: usize,
}

/// Bring the graph up to date with the ledger. Idempotent:
///
/// - an episode is only marked done once the graph has it (looked up by the
///   UUID in its name), because Graphiti queues episodes and extracts them
///   later, and extraction can fail;
/// - one sent earlier but still missing is sent again only after
///   `PF_MEMORY_RESEND_MINUTES`, so a slow extraction is not duplicated.
pub fn ingest_pending(cfg: &Config, ledger: &Ledger) -> Result<IngestReport> {
    let todo = ledger.to_ingest()?;
    let mut report = IngestReport::default();
    let mut g = Graphiti::connect(cfg)?;
    report.deduped = remove_duplicates(&mut g)?;
    if todo.is_empty() {
        return Ok(report);
    }
    let mut known: std::collections::HashMap<&str, Vec<String>> = Default::default();
    for (e, state, sent_at) in &todo {
        if *state == Ingest::Attempted {
            let group = e.space.as_str();
            if !known.contains_key(group) {
                known.insert(group, g.episode_names(group, 10_000)?);
            }
            if known[group].iter().any(|n| n.ends_with(&e.uuid)) {
                ledger.set_ingest(&e.uuid, Ingest::Done)?;
                report.confirmed += 1;
                continue;
            }
            if !resend_due(sent_at.as_deref(), cfg.resend_after) {
                report.waiting += 1;
                continue;
            }
        }
        ledger.set_ingest(&e.uuid, Ingest::Attempted)?;
        net::with_retry("graphiti add_memory", || g.add_episode(e))
            .map_err(|err| err.context(format!("sent {} of {}", report.sent, todo.len())))?;
        report.sent += 1;
    }
    Ok(report)
}

fn resend_due(sent_at: Option<&str>, after: Duration) -> bool {
    let Some(t) = sent_at.and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok()) else {
        return true;
    };
    let age = chrono::Utc::now().signed_duration_since(t);
    age.to_std().is_ok_and(|age| age >= after)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_copies_are_found_oldest_kept() {
        let ep = |g: &str, name: &str, at: &str| GraphEpisode {
            graph_uuid: g.into(),
            name: name.into(),
            created_at: at.into(),
        };
        let u = "0b0e3d6a-1c2b-4d5e-8f90-123456789abc";
        let list = vec![
            ep("g2", &format!("worked ep-{u}"), "2026-11-09T12:21:00Z"),
            ep("g1", &format!("worked ep-{u}"), "2026-11-09T12:19:00Z"),
            ep("g3", "someone else's episode", "2026-11-09T12:00:00Z"),
            ep(
                "g4",
                "note ep-1b0e3d6a-1c2b-4d5e-8f90-123456789abc",
                "2026-11-09T12:00:00Z",
            ),
        ];
        let d = duplicates(&list);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].graph_uuid, "g2");
    }

    #[test]
    fn resends_wait_for_the_grace_period() {
        let now = chrono::Utc::now();
        let ago = |m: i64| (now - chrono::Duration::minutes(m)).to_rfc3339();
        let grace = Duration::from_secs(30 * 60);
        assert!(resend_due(None, grace));
        assert!(!resend_due(Some(&ago(5)), grace));
        assert!(resend_due(Some(&ago(31)), grace));
    }

    #[test]
    fn sse_bodies_are_parsed() {
        let body = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{\"ok\":1}}\n\n";
        assert_eq!(parse_sse(body, &json!(3)).unwrap()["result"]["ok"], 1);
        assert!(parse_sse(body, &json!(4)).is_err());
    }

    #[test]
    fn tool_values_prefer_structured_content() {
        let r = json!({"structuredContent": {"result": {"facts": []}}, "content": [{"type": "text", "text": "x"}]});
        assert_eq!(tool_value(&r), json!({"facts": []}));
        let r = json!({"content": [{"type": "text", "text": "{\"message\":\"ok\"}"}]});
        assert_eq!(tool_value(&r)["message"], "ok");
    }
}
