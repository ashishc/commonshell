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

    fn call(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> Result<Value> {
        net::with_retry(&format!("worker {path}"), || {
            let mut req = self
                .http
                .request(method.clone(), format!("{}{path}", self.base))
                .bearer_auth(&self.token);
            if let Some(b) = &body {
                req = req.json(b);
            }
            let resp = req.send().context("worker unreachable")?;
            Ok(net::check(resp, &format!("worker {path}"))?.json::<Value>()?)
        })
    }

    /// Who the token belongs to: `{team, user, role}`.
    pub fn whoami(&self) -> Result<Value> {
        self.call(reqwest::Method::GET, "/v1/whoami", None)
    }

    /// The team's members (any member may list them).
    pub fn members(&self) -> Result<Value> {
        self.call(reqwest::Method::GET, "/v1/team/members", None)
    }

    /// Add a member, or issue a new token for an existing one (admins only).
    /// The token in the reply is shown once.
    pub fn add_member(&self, user: &str, admin: bool) -> Result<Value> {
        let role = if admin { "admin" } else { "member" };
        self.call(
            reqwest::Method::POST,
            "/v1/team/members",
            Some(json!({ "user": user, "role": role })),
        )
    }

    /// Revoke a member's token (admins only).
    pub fn remove_member(&self, user: &str) -> Result<Value> {
        self.call(
            reqwest::Method::DELETE,
            &format!("/v1/team/members/{user}"),
            None,
        )
    }

    /// Every object under the team prefix (episode batches and snapshots).
    /// One LIST request per page (a Class A operation), so call this once per session.
    pub fn list_team(&self) -> Result<Vec<RemoteObject>> {
        self.list(None)
    }

    /// Collection versions in the team library.
    pub fn list_library(&self) -> Result<Vec<RemoteObject>> {
        self.list(Some("library"))
    }

    fn list(&self, area: Option<&str>) -> Result<Vec<RemoteObject>> {
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let v = self.post(
                "/v1/list",
                json!({ "continuation_token": token, "area": area }),
            )?;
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

    /// Download objects under the team prefix as text.
    pub fn get(&self, keys: &[String]) -> Result<Vec<(String, Result<String>)>> {
        Ok(self
            .get_bytes(keys)?
            .into_iter()
            .map(|(k, b)| (k, b.and_then(|b| Ok(String::from_utf8(b)?))))
            .collect())
    }

    /// Download objects under the team prefix.
    pub fn get_bytes(&self, keys: &[String]) -> Result<Vec<(String, Result<Vec<u8>>)>> {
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
                        .bytes()?
                        .to_vec())
                    }),
                    None => Err(anyhow!("worker refused {key}")),
                };
                out.push((key.clone(), body));
            }
        }
        Ok(out)
    }

    /// Which of these keys already exist (one HEAD each, no download).
    pub fn existing(&self, keys: &[String]) -> Result<std::collections::HashSet<String>> {
        let mut out = std::collections::HashSet::new();
        for chunk in keys.chunks(50) {
            let v = self.post("/v1/get", json!({ "keys": chunk, "method": "HEAD" }))?;
            for key in chunk {
                let Some(url) = v["urls"][key].as_str() else {
                    continue;
                };
                let found = net::with_retry("head", || {
                    let resp = self.http.head(url).send().context("storage unreachable")?;
                    match resp.status() {
                        s if s.is_success() => Ok(true),
                        reqwest::StatusCode::NOT_FOUND => Ok(false),
                        s => Err(anyhow!("head {key}: HTTP {s}")),
                    }
                })?;
                if found {
                    out.insert(key.clone());
                }
            }
        }
        Ok(out)
    }

    /// Upload a new object under this member's own prefix. Objects are never
    /// overwritten: if it already exists (an earlier attempt landed but its
    /// response was lost), that counts as done.
    pub fn put(&self, kind: &str, name: &str, body: &str) -> Result<String> {
        self.put_object(
            json!({ "kind": kind, "name": name, "size": body.len() }),
            body.as_bytes().to_vec(),
        )
    }

    /// Upload any object the Worker allows (`params` are its `/v1/put` fields).
    /// Create-only: an object that already exists counts as uploaded.
    pub fn put_object(&self, params: Value, body: Vec<u8>) -> Result<String> {
        let p: PutUrl = serde_json::from_value(self.post("/v1/put", params)?)?;
        net::with_retry("upload", || {
            let mut req = self.http.put(&p.url).body(body.clone());
            // reqwest sets Content-Length from the body itself.
            for (k, v) in p
                .headers
                .iter()
                .filter(|(k, _)| !k.eq_ignore_ascii_case("content-length"))
            {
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
