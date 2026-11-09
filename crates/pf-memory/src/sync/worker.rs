//! Client for the Cloudflare Worker that hands out short-lived, scoped
//! presigned URLs. The app never holds storage credentials: it talks to the
//! Worker with its member token, then to object storage with the URLs it gets.

use std::collections::HashMap;

use anyhow::{Context, Result, anyhow};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Config, net};

pub struct Worker {
    http: reqwest::blocking::Client,
    base: String,
    token: String,
}

/// A presigned upload: send exactly these headers with the PUT.
#[derive(Debug, Deserialize)]
pub struct PutUrl {
    pub key: String,
    pub url: String,
    #[serde(default)]
    pub headers: HashMap<String, String>,
}

/// One object in a listing.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteObject {
    pub key: String,
    pub last_modified: String,
}

impl Worker {
    pub fn new(cfg: &Config) -> Result<Self> {
        Ok(Self {
            http: net::client(cfg.net_timeout)?,
            base: cfg
                .worker_url
                .clone()
                .context("PF_MEMORY_WORKER_URL is not set")?,
            token: cfg
                .member_token
                .clone()
                .context("PF_MEMORY_TOKEN is not set")?,
        })
    }

    fn post(&self, path: &str, body: Value) -> Result<Value> {
        net::with_retry(&format!("worker {path}"), || {
            let resp = self
                .http
                .post(format!("{}{path}", self.base))
                .bearer_auth(&self.token)
                .json(&body)
                .send()
                .context("worker unreachable")?;
            Ok(net::check(resp, &format!("worker {path}"))?.json::<Value>()?)
        })
    }

    /// Every object under the team prefix (episode batches and snapshots).
    /// One LIST request per page (a Class A operation), so call this once per session.
    pub fn list_team(&self) -> Result<Vec<RemoteObject>> {
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let v = self.post("/v1/list", json!({ "continuation_token": token }))?;
            let url = v["url"]
                .as_str()
                .ok_or_else(|| anyhow!("worker gave no list url"))?
                .to_string();
            let xml = net::with_retry("list objects", || {
                Ok(net::check(
                    self.http.get(&url).send().context("storage unreachable")?,
                    "list objects",
                )?
                .text()?)
            })?;
            let page = parse_list(&xml);
            out.extend(page.objects);
            match page.next {
                Some(t) => token = Some(t),
                None => return Ok(out),
            }
        }
    }

    /// Download objects under the team prefix.
    pub fn get(&self, keys: &[String]) -> Result<Vec<(String, Result<String>)>> {
        let mut out = Vec::new();
        for chunk in keys.chunks(50) {
            let v = self.post("/v1/get", json!({ "keys": chunk }))?;
            for key in chunk {
                let body = match v["urls"][key].as_str() {
                    Some(url) => net::with_retry("download", || {
                        Ok(net::check(
                            self.http.get(url).send().context("storage unreachable")?,
                            "download",
                        )?
                        .text()?)
                    }),
                    None => Err(anyhow!("worker refused {key}")),
                };
                out.push((key.clone(), body));
            }
        }
        Ok(out)
    }

    /// Upload a new object under this member's own prefix. Objects are never
    /// overwritten: if it already exists (an earlier attempt landed but its
    /// response was lost), that counts as done.
    pub fn put(&self, kind: &str, name: &str, body: &str) -> Result<String> {
        let p: PutUrl =
            serde_json::from_value(self.post("/v1/put", json!({ "kind": kind, "name": name }))?)?;
        net::with_retry("upload", || {
            let mut req = self.http.put(&p.url).body(body.to_string());
            for (k, v) in &p.headers {
                req = req.header(k, v);
            }
            let resp = req.send().context("storage unreachable")?;
            if resp.status() == reqwest::StatusCode::PRECONDITION_FAILED {
                return Ok(());
            }
            net::check(resp, "upload")?;
            Ok(())
        })?;
        Ok(p.key)
    }
}

struct ListPage {
    objects: Vec<RemoteObject>,
    next: Option<String>,
}

/// The few fields we need from an S3 ListObjectsV2 response.
fn parse_list(xml: &str) -> ListPage {
    let tag = |s: &str, name: &str| -> Option<String> {
        let open = format!("<{name}>");
        let start = s.find(&open)? + open.len();
        let end = s[start..].find(&format!("</{name}>"))? + start;
        Some(unescape(&s[start..end]))
    };
    let mut objects = Vec::new();
    for part in xml.split("<Contents>").skip(1) {
        let part = part.split("</Contents>").next().unwrap_or_default();
        if let Some(key) = tag(part, "Key") {
            objects.push(RemoteObject {
                key,
                last_modified: tag(part, "LastModified").unwrap_or_default(),
            });
        }
    }
    let truncated = tag(xml, "IsTruncated").is_some_and(|t| t == "true");
    ListPage {
        objects,
        next: if truncated {
            tag(xml, "NextContinuationToken")
        } else {
            None
        },
    }
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_responses_parse() {
        let xml = r#"<?xml version="1.0"?><ListBucketResult><Name>b</Name><IsTruncated>true</IsTruncated>
<Contents><Key>team/t/episodes/a/2026-11-08-x.jsonl</Key><LastModified>2026-11-08T10:00:00.000Z</LastModified></Contents>
<Contents><Key>team/t/snapshots/a/2026-11-08-y.jsonl</Key><LastModified>2026-11-08T11:00:00.000Z</LastModified></Contents>
<NextContinuationToken>abc&amp;d</NextContinuationToken></ListBucketResult>"#;
        let p = parse_list(xml);
        assert_eq!(p.objects.len(), 2);
        assert_eq!(p.objects[1].key, "team/t/snapshots/a/2026-11-08-y.jsonl");
        assert_eq!(p.objects[0].last_modified, "2026-11-08T10:00:00.000Z");
        assert_eq!(p.next.as_deref(), Some("abc&d"));
        let last =
            parse_list("<ListBucketResult><IsTruncated>false</IsTruncated></ListBucketResult>");
        assert!(last.objects.is_empty() && last.next.is_none());
    }
}
