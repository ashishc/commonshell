//! End-to-end web testing: the real `cs` binary drives headless Chrome against
//! a local fixture site, with a fake Ollama standing in for the model.
//! Skipped when Google Chrome is not installed.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};
use std::thread;

use serde_json::{Value, json};

const CS: &str = env!("CARGO_BIN_EXE_cs");

/// Prices arrive after this delay; longer than the 1 s assertion timeout used in
/// these tests, so only a test that waits for readiness passes.
const PRICE_DELAY: &str = "2000";

const SHOP_TEMPLATE: &str = r#"<!doctype html><html><head><title>Shop</title></head><body>
<div id="app"><h1>Your cart</h1><p>Total: <span id="total">$0.00</span></p><button id="checkout">Checkout</button></div>
<script>
setTimeout(async () => {
  const r = await fetch('/api/prices');
  const j = await r.json();
  document.getElementById('total').textContent = j.total;
  document.getElementById('app').dataset.ready = '1';
}, PRICE_DELAY_MS);
</script></body></html>"#;

const BROKEN: &str = r#"<!doctype html><html><head><title>Broken shop</title></head><body>
<div id="app"><h1>Your cart</h1><p id="msg">Loading…</p></div>
<script>
fetch('/api/broken').then(r => {
  if (!r.ok) { console.error('price service down: ' + r.status); document.getElementById('msg').textContent = 'Prices unavailable'; }
});
</script></body></html>"#;

fn serve(
    listener: TcpListener,
    handler: impl Fn(&str, &[u8]) -> (u16, &'static str, Vec<u8>) + Send + 'static,
) {
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            if reader.read_line(&mut request_line).is_err() {
                continue;
            }
            let path = request_line
                .split_whitespace()
                .nth(1)
                .unwrap_or("/")
                .to_string();
            let mut len = 0;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; len];
            let _ = reader.read_exact(&mut body);
            let (status, ctype, out) = handler(&path, &body);
            let _ = write!(
                stream,
                "HTTP/1.1 {status} X\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                out.len()
            );
            let _ = stream.write_all(&out);
        }
    });
}

fn fixture_site() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    serve(listener, |path, _| match path {
        "/shop" => (
            200,
            "text/html",
            SHOP_TEMPLATE.replace("PRICE_DELAY_MS", PRICE_DELAY).into(),
        ),
        "/broken" => (200, "text/html", BROKEN.into()),
        "/api/prices" => (200, "application/json", br#"{"total": "$19.99"}"#.to_vec()),
        "/api/broken" => (503, "text/plain", b"down".to_vec()),
        _ => (404, "text/plain", b"not found".to_vec()),
    });
    url
}

fn side_plan(commands: &[(&str, &str, &str)]) -> Value {
    let cmds: Vec<Value> = commands
        .iter()
        .map(|(c, t, v)| json!({"command": c, "target": t, "value": v}))
        .collect();
    json!({"name": "cart total", "commands": cmds})
}

/// Fake Ollama: writes tests (naively until it is taught to wait), plans goals, reflects.
fn fake_model() -> (String, Arc<Mutex<Vec<Value>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen2 = seen.clone();
    serve(listener, move |_, body| {
        let req: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
        let system = req["messages"][0]["content"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let user = req["messages"][1]["content"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        seen2.lock().unwrap().push(req);
        let reply = if system.contains("Selenium IDE tests") {
            if user.contains("/broken") {
                side_plan(&[
                    ("open", "/broken", ""),
                    ("waitForText", "id=msg", "Prices unavailable"),
                ])
            } else if user.contains("data-ready") {
                side_plan(&[
                    ("open", "/shop", ""),
                    ("waitForElementPresent", "css=#app[data-ready]", ""),
                    ("assertText", "id=total", "$19.99"),
                ])
            } else {
                side_plan(&[("open", "/shop", ""), ("assertText", "id=total", "$19.99")])
            }
        } else if system.contains("extract reusable lessons") {
            json!({"patterns": [{"trigger": "asserting prices on the shop pages", "guidance":
                "waitForElementPresent css=#app[data-ready] before asserting #total", "scope": "site",
                "scope_value": "127.0.0.1", "confidence": 0.8}]})
        } else {
            json!({"tasks": [{"key": "verify", "title": "Verify cart total", "description": "", "parent": "",
                              "depends_on": [], "acceptance_criteria": ["total shows $19.99"], "estimate_minutes": 10}]})
        };
        let resp = json!({"message": {"content": reply.to_string()}, "prompt_eval_count": 10, "eval_count": 5});
        (200, "application/json", resp.to_string().into_bytes())
    });
    (url, seen)
}

fn chrome_installed() -> bool {
    Path::new("/Applications/Google Chrome.app").exists()
        || ["google-chrome", "google-chrome-stable"]
            .iter()
            .any(|c| Command::new(c).arg("--version").output().is_ok())
}

struct Env {
    home: tempfile::TempDir,
}

impl Env {
    fn new(model_url: &str) -> Self {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(
            home.path().join("config.toml"),
            format!("[llm]\nmode = \"local\"\nollama_host = \"{model_url}\"\nlocal_model = \"fake\"\n\n[test]\ntimeout_secs = 1\n"),
        )
        .unwrap();
        Self { home }
    }

    fn run(&self, args: &[&str]) -> (bool, String) {
        let drivers = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("drivers");
        let out: Output = Command::new(CS)
            .args(args)
            .env("COMMONSHELL_HOME", self.home.path())
            .env("COMMONSHELL_DRIVERS", drivers)
            .env_remove("ANTHROPIC_API_KEY")
            .current_dir(self.home.path())
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        (out.status.success(), text)
    }

    fn ok(&self, args: &[&str]) -> String {
        let (ok, text) = self.run(args);
        assert!(ok, "cs {args:?} failed:\n{text}");
        text
    }
}

#[test]
fn web_testing_learns_and_saves_reusable_tests() {
    if !chrome_installed() {
        eprintln!("skipping: Google Chrome not installed");
        return;
    }
    let site = fixture_site();
    let (model, seen) = fake_model();
    let env = Env::new(&model);
    let shop = format!("{site}/shop");
    let saved = env.home.path().join("cart.side");
    let saved_s = saved.to_str().unwrap();

    // 1. The naive test asserts before prices load: fails, and the failure is learned from.
    let (ok, out) = env.run(&[
        "test",
        &shop,
        "the cart total shows $19.99",
        "--save-to",
        saved_s,
    ]);
    assert!(!ok, "first run should fail:\n{out}");
    assert!(
        out.contains("✗ FAIL")
            && out.contains("text of id=total is \"$0.00\", expected \"$19.99\""),
        "{out}"
    );
    assert!(
        out.contains("visual check skipped: no Claude API key"),
        "{out}"
    );
    assert!(
        out.contains("Learned (review with `cs patterns inbox`)")
            && out.contains("[site: 127.0.0.1]"),
        "{out}"
    );
    assert!(!saved.exists(), "failing tests are not saved");
    let shots: PathBuf = out
        .lines()
        .find_map(|l| l.trim().strip_prefix("screenshots: "))
        .unwrap()
        .into();
    assert!(shots.join("final.png").exists() && shots.join("step-1-failed.png").exists());
    let reflect_prompt = seen.lock().unwrap().last().unwrap()["messages"][1]["content"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        reflect_prompt.contains("FAILED: text of id=total is \"$0.00\""),
        "{reflect_prompt}"
    );

    // 2. Next time, the learned site pattern reaches the test writer and the test passes.
    let out = env.ok(&[
        "test",
        &shop,
        "the cart total shows $19.99",
        "--save-to",
        saved_s,
    ]);
    assert!(
        out.contains("✓ PASS") && out.contains("using 1 learned pattern"),
        "{out}"
    );
    assert!(
        out.contains("waitForElementPresent css=#app[data-ready]  ok"),
        "{out}"
    );
    let writer_prompt = seen
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|r| {
            r["messages"][0]["content"]
                .as_str()
                .unwrap_or_default()
                .contains("Selenium IDE tests")
        })
        .unwrap()["messages"][1]["content"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        writer_prompt.contains("Learned patterns:") && writer_prompt.contains("\"id\":\"total\""),
        "{writer_prompt}"
    );

    // 3. The saved .side file is a valid Selenium IDE project and re-runs without the model.
    let project: Value = serde_json::from_str(&std::fs::read_to_string(&saved).unwrap()).unwrap();
    assert_eq!(project["version"], "2.0");
    assert_eq!(project["suites"][0]["tests"][0], project["tests"][0]["id"]);
    let calls = seen.lock().unwrap().len();
    let out = env.ok(&["test", "--side", saved_s]);
    assert!(out.contains("✓ PASS"), "{out}");
    assert_eq!(
        seen.lock().unwrap().len(),
        calls,
        "running a .side file needs no model call"
    );

    // 4. Console errors and failed requests are captured.
    let out = env.ok(&[
        "test",
        &format!("{site}/broken"),
        "the page explains prices are unavailable",
        "--no-save",
    ]);
    assert!(
        out.contains("failed request: 503") && out.contains("/api/broken"),
        "{out}"
    );
    assert!(
        out.contains("console error:") && out.contains("price service down"),
        "{out}"
    );

    // 5. Results can complete a task.
    let goal = env.ok(&["add", "Check the cart", "--plan"]);
    assert!(goal.contains("Verify cart total"), "{goal}");
    let task_id = env.ok(&["next", "--json"]);
    let task_id = serde_json::from_str::<Value>(&task_id).unwrap()[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let out = env.ok(&["test", "--side", saved_s, "--task", &task_id]);
    assert!(out.contains("✓ PASS"), "{out}");
    assert!(
        env.ok(&["show", &task_id]).contains("web test")
            && env.ok(&["list", "--all"]).contains("[done]")
    );

    // 6. History.
    let runs = env.ok(&["runs"]);
    assert_eq!(
        runs.lines()
            .filter(|l| l.contains("PASS") || l.contains("FAIL"))
            .count(),
        5,
        "{runs}"
    );
    let first_id = runs
        .lines()
        .last()
        .unwrap()
        .split("[run ")
        .nth(1)
        .unwrap()
        .split(',')
        .next()
        .unwrap();
    assert!(env.ok(&["runs", first_id]).contains("FAILED"));
    assert!(
        env.ok(&["episodes", "-n", "20"])
            .contains("web_test [fail]")
    );
}

/// The real local model writing a test for the fixture shop:
/// `cargo test -p cs-cli --test webtest_e2e -- --ignored --nocapture`.
#[test]
#[ignore]
fn real_local_model_writes_web_tests() {
    if !chrome_installed() {
        return;
    }
    let site = fixture_site();
    let env = Env::new("http://127.0.0.1:11434");
    std::fs::write(
        env.home.path().join("config.toml"),
        "[llm]\nmode = \"local\"\nlocal_model = \"qwen3:30b-a3b\"\n\n[test]\ntimeout_secs = 1\n",
    )
    .unwrap();
    let shop = format!("{site}/shop");
    for attempt in 1..=2 {
        let (ok, out) = env.run(&["test", &shop, "the cart total shows $19.99", "--no-save"]);
        eprintln!("--- attempt {attempt} (passed: {ok})\n{out}");
        eprintln!("{}", env.run(&["episodes", "-n", "2"]).1);
        eprintln!("{}", env.run(&["llm"]).1);
        eprintln!("{}", env.run(&["patterns", "list", "--all"]).1);
        if ok {
            return;
        }
    }
    panic!("the local model did not produce a passing test in two attempts");
}
