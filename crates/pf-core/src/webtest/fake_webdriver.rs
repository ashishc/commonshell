//! A fake W3C WebDriver server for unit tests: records every request and
//! answers with a canned value, so tests can check what the runner sends
//! (to chromedriver or Appium) without a browser or phone.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use super::webdriver::ELEMENT_KEY;

/// A request as the server saw it; `path` is relative to the session.
#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub body: Value,
}

type Responder = dyn Fn(&str, &str, &Value) -> Option<Value> + Send + Sync;

pub struct FakeWebDriver {
    pub url: String,
    pub requests: Arc<Mutex<Vec<Request>>>,
}

impl FakeWebDriver {
    /// Session id is always "s1". `respond(method, path, body)` gives the
    /// response's `value`; `None` falls back to the defaults: one element
    /// "e1" for any lookup, a 400×800 window, a tiny screenshot, else null.
    /// A value with an `error` key is sent as a W3C error.
    pub fn start(respond: impl Fn(&str, &str, &Value) -> Option<Value> + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let log = requests.clone();
        let respond: Arc<Responder> = Arc::new(respond);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (log, respond) = (log.clone(), respond.clone());
                std::thread::spawn(move || serve(stream, &log, &*respond));
            }
        });
        Self { url, requests }
    }

    pub fn requests(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }

    /// The bodies of requests to `path`.
    pub fn bodies(&self, method: &str, path: &str) -> Vec<Value> {
        self.requests().into_iter().filter(|r| r.method == method && r.path == path).map(|r| r.body).collect()
    }
}

fn defaults(method: &str, path: &str) -> Value {
    match (method, path) {
        ("POST", "/session") => json!({"sessionId": "s1", "capabilities": {}}),
        ("POST", "/element") | ("POST", "/element/e1/element") => json!({ELEMENT_KEY: "e1"}),
        ("POST", "/elements") => json!([{ELEMENT_KEY: "e1"}]),
        ("GET", "/window/rect") => json!({"x": 0, "y": 0, "width": 400, "height": 800}),
        ("GET", "/screenshot") => json!("iVBORw0KGgo="),
        _ => Value::Null,
    }
}

fn serve(stream: std::net::TcpStream, log: &Mutex<Vec<Request>>, respond: &Responder) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let mut parts = line.split_whitespace();
        let method = parts.next().unwrap_or_default().to_string();
        let full = parts.next().unwrap_or_default().to_string();
        let mut len = 0;
        loop {
            let mut h = String::new();
            if reader.read_line(&mut h).unwrap_or(0) == 0 {
                return;
            }
            if h.trim().is_empty() {
                break;
            }
            if let Some((k, v)) = h.split_once(':')
                && k.eq_ignore_ascii_case("content-length")
            {
                len = v.trim().parse().unwrap_or(0);
            }
        }
        let mut body = vec![0; len];
        if reader.read_exact(&mut body).is_err() {
            return;
        }
        let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        let path = full.strip_prefix("/session/s1").map_or(full.clone(), |p| p.to_string());
        let path = if path.is_empty() { "/".to_string() } else { path };
        log.lock().unwrap().push(Request { method: method.clone(), path: path.clone(), body: body.clone() });
        let value = respond(&method, &path, &body).unwrap_or_else(|| defaults(&method, &path));
        let status = if value.get("error").is_some() { "404 Not Found" } else { "200 OK" };
        let text = json!({"value": value}).to_string();
        let mut out = stream.try_clone().unwrap();
        let _ = write!(
            out,
            "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{text}",
            text.len()
        );
    }
}
