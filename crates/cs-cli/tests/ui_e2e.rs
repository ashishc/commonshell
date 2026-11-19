//! App UI end-to-end: seed a data directory, serve the built UI with
//! `cs serve`, then run apps/desktop/tests/ui.side against it in headless
//! Chrome using a second, independent `cs`. Needs Chrome and a built UI
//! (`npm run build` in apps/desktop); skipped otherwise.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;

use serde_json::{Value, json};

const CS: &str = env!("CARGO_BIN_EXE_cs");

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// Fake Ollama: plans every goal the same way and always learns one pattern.
fn fake_model() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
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
            let req: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let system = req["messages"][0]["content"].as_str().unwrap_or_default();
            let reply = if system.contains("extract reusable lessons") {
                json!({"patterns": [{"trigger": "asserting totals on the shop", "guidance": "wait for the app to be ready",
                                      "scope": "global", "scope_value": "", "confidence": 0.6}]})
            } else {
                let t = |k: &str, parent: &str, deps: &[&str]| {
                    json!({"key": k, "title": format!("Do {k}"), "description": "",
                    "parent": parent, "depends_on": deps, "acceptance_criteria": ["works"], "estimate_minutes": 15})
                };
                json!({"tasks": [t("setup", "", &[]), t("ui", "", &["setup"]), t("ui_a", "ui", &[]), t("ui_b", "ui", &["ui_a"])]})
            };
            let resp = json!({"message": {"content": reply.to_string()}}).to_string();
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp}",
                resp.len()
            );
        }
    });
    url
}

/// A data directory. Sync stays on this machine (no relays).
fn home(model: &str, timeout: u64, device: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("config.toml"),
        format!(
            "[llm]\nmode = \"local\"\nollama_host = \"{model}\"\nlocal_model = \"fake\"\n\n[test]\ntimeout_secs = {timeout}\n\n\
             [sync]\ndevice_name = \"{device}\"\nrelay = false\n"
        ),
    )
    .unwrap();
    dir
}

fn cs(home: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(CS)
        .args(args)
        .env("COMMONSHELL_HOME", home)
        .env(
            "COMMONSHELL_DRIVERS",
            PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("drivers"),
        )
        .env_remove("ANTHROPIC_API_KEY")
        .current_dir(home)
        .output()
        .unwrap();
    (
        out.status.success(),
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    )
}

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn app_ui_end_to_end() {
    let dist = repo().join("apps/desktop/dist");
    let chrome = Path::new("/Applications/Google Chrome.app").exists()
        || Command::new("google-chrome")
            .arg("--version")
            .output()
            .is_ok();
    if !chrome || !dist.join("index.html").exists() {
        eprintln!("skipping: needs Google Chrome and a built UI (npm run build in apps/desktop)");
        return;
    }
    let model = fake_model();

    // Seed the app's data: a planned goal, a pending pattern, a failed test run with screenshots.
    let app = home(&model, 1, "desk");
    let (ok, out) = cs(app.path(), &["add", "Ship the cart", "--plan"]);
    assert!(ok, "{out}");
    let (_, next) = cs(app.path(), &["next", "--json"]);
    let setup = serde_json::from_str::<Value>(&next).unwrap()[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (ok, out) = cs(
        app.path(),
        &[
            "done",
            &setup,
            "--result",
            "fail",
            "--notes",
            "the total was asserted too early",
        ],
    );
    assert!(ok && out.contains("Learned"), "{out}");
    let seed = app.path().join("seed.side");
    std::fs::write(
        &seed,
        json!({"name": "seed", "url": "about:blank", "tests": [{"name": "greeting", "commands": [
        {"command": "open", "target": "data:text/html,<h1 id=t>Hello</h1>", "value": ""},
        {"command": "assertText", "target": "id=t", "value": "Bye"}]}]})
        .to_string(),
    )
    .unwrap();
    let (ok, out) = cs(app.path(), &["test", "--side", seed.to_str().unwrap()]);
    assert!(!ok && out.contains("FAIL"), "{out}");

    // Serve the UI.
    let mut child = Command::new(CS)
        .args(["serve", "--port", "0", "--static", dist.to_str().unwrap()])
        .env("COMMONSHELL_HOME", app.path())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let _server = Server(child);
    let url = line
        .trim()
        .strip_prefix("Serving on ")
        .unwrap_or_else(|| panic!("{line}"))
        .to_string();

    // The API refuses calls without the page's token.
    let api = format!("{url}/api/today");
    let raw = Command::new("curl")
        .args([
            "-s",
            "-o",
            "/dev/null",
            "-w",
            "%{http_code}",
            "-X",
            "POST",
            "-H",
            "content-type: application/json",
            "-d",
            "{}",
            &api,
        ])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&raw.stdout), "403");

    // Drive the UI with an independent cs (its own data directory).
    let tester = home(&model, 5, "tester");
    let side = repo().join("apps/desktop/tests/ui.side");
    let (ok, out) = cs(
        tester.path(),
        &[
            "test",
            &url,
            "--side",
            side.to_str().unwrap(),
            "--no-visual",
        ],
    );
    assert!(ok, "UI tests failed:\n{out}");
    assert_eq!(out.matches("✓ PASS").count(), 4, "{out}");

    // The UI's actions reached the real backend.
    let (_, list) = cs(app.path(), &["patterns", "list"]);
    assert!(
        list.contains("approved") && list.contains("wait for #app[data-ready] first"),
        "{list}"
    );
    let (_, goals) = cs(app.path(), &["list"]);
    assert!(
        goals.contains("Write release notes") && goals.contains("⊘"),
        "{goals}"
    );

    // Pairing from the Devices tab: a second device shows a code on the CLI,
    // the app enters it, and the app's data arrives on that device.
    let phone = home(&model, 5, "phone");
    let mut pair = Command::new(CS)
        .args(["sync", "pair"])
        .env("COMMONSHELL_HOME", phone.path())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(pair.stdout.take().unwrap()).lines();
    let code = loop {
        let line = lines.next().expect("cs sync pair exited early").unwrap();
        if let Some(code) = line.trim().strip_prefix("cs sync join ") {
            break code.to_string();
        }
    };
    let _pair = Server(pair);
    let devices_side = tester.path().join("devices.side");
    let cmd = |c: &str, t: &str, v: &str| json!({"command": c, "target": t, "value": v});
    std::fs::write(&devices_side, json!({"name": "devices", "url": url, "tests": [{"name": "pair from the app", "commands": [
        cmd("open", "/", ""),
        cmd("click", "css=[data-testid=tab-devices]", ""),
        cmd("waitForElementVisible", "css=[data-testid=device-list]", "10000"),
        cmd("assertElementPresent", "xpath=//li[@data-testid='device'][contains(., 'This device')]", ""),
        cmd("assertElementPresent", "css=[data-testid=devices-empty]", ""),
        cmd("type", "css=[data-testid=pair-input]", &code),
        cmd("click", "css=[data-testid=pair-submit]", ""),
        cmd("waitForElementVisible", "css=[data-testid=pair-done]", "30000"),
        cmd("assertElementPresent", "xpath=//li[@data-testid='device'][contains(., 'phone')]", ""),
        cmd("assertElementNotPresent", "css=[data-testid=devices-empty]", ""),
        cmd("click", "css=[data-testid=pair-show]", ""),
        cmd("waitForElementVisible", "css=[data-testid=pair-qr] svg", "10000"),
        cmd("assertElementPresent", "xpath=//code[@data-testid='pair-code'][starts-with(., 'cs1.')]", ""),
    ]}]}).to_string()).unwrap();
    let (ok, out) = cs(
        tester.path(),
        &[
            "test",
            &url,
            "--side",
            devices_side.to_str().unwrap(),
            "--no-visual",
        ],
    );
    assert!(ok, "Devices UI test failed:\n{out}");
    let (_, phone_goals) = cs(phone.path(), &["list"]);
    assert!(
        phone_goals.contains("Ship the cart") && phone_goals.contains("Write release notes"),
        "{phone_goals}"
    );
}
