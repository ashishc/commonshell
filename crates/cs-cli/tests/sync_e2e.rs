//! Two homes on this machine pair and sync through the `cs` binary, with
//! relays off so nothing leaves the machine.

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

use tempfile::TempDir;

const CS: &str = env!("CARGO_BIN_EXE_cs");

struct Home(TempDir);

impl Home {
    fn new(name: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("config.toml"),
            format!("[sync]\ndevice_name = \"{name}\"\nrelay = false\n"),
        )
        .unwrap();
        Self(dir)
    }

    fn cmd(&self) -> Command {
        let mut c = Command::new(CS);
        c.env("COMMONSHELL_HOME", self.0.path())
            .env_remove("ANTHROPIC_API_KEY");
        c
    }

    fn cs(&self, args: &[&str]) -> String {
        let out = self.cmd().args(args).output().unwrap();
        assert!(
            out.status.success(),
            "cs {args:?} failed\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }
}

#[test]
fn pair_then_sync_through_the_cli() {
    let (desk, laptop) = (Home::new("desk"), Home::new("laptop"));
    desk.cs(&["add", "Ship v1"]);
    laptop.cs(&["add", "Plan trip"]);

    // `cs sync pair` prints the join command, then waits for the other device.
    let mut pair = desk
        .cmd()
        .args(["sync", "pair"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(pair.stdout.take().unwrap()).lines();
    let code = loop {
        let line = lines.next().expect("pair exited early").unwrap();
        if let Some(code) = line.trim().strip_prefix("cs sync join ") {
            break code.to_string();
        }
    };
    let joined = laptop.cs(&["sync", "join", &code]);
    assert!(joined.contains("Paired and synced"), "{joined}");
    let rest: Vec<String> = lines.map(Result::unwrap).collect();
    assert!(pair.wait().unwrap().success());
    assert!(
        rest.iter().any(|l| l.contains("Paired with laptop")),
        "{rest:?}"
    );

    for home in [&desk, &laptop] {
        let list = home.cs(&["list"]);
        assert!(
            list.contains("Ship v1") && list.contains("Plan trip"),
            "{list}"
        );
    }
    let devices = laptop.cs(&["sync", "devices"]);
    assert!(
        devices.contains("desk") && devices.contains("this device"),
        "{devices}"
    );

    // Later edits travel with `cs sync now`, while the other side listens.
    let mut listen = desk
        .cmd()
        .args(["sync", "listen"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(listen.stdout.take().unwrap()).lines();
    assert!(
        out.next()
            .unwrap()
            .unwrap()
            .starts_with("Listening as desk")
    );
    laptop.cs(&["add", "Renew passport"]);
    let now = laptop.cs(&["sync", "now"]);
    assert!(now.contains("✓ desk"), "{now}");
    listen.kill().unwrap();
    listen.wait().unwrap();
    assert!(desk.cs(&["list"]).contains("Renew passport"));
}
