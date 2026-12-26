//! Two teammates on this machine (two homes) create, invite, join and share
//! learnings through the `cs` binary, with relays off so nothing leaves the
//! machine.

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
            .env("CS_MEMORY_HOME", self.0.path().join("memory"))
            // Nothing listens here: the memory graph is "down".
            .env("GRAPHITI_MCP_URL", "http://127.0.0.1:9/mcp")
            .env_remove("ANTHROPIC_API_KEY");
        c
    }

    fn run(&self, args: &[&str]) -> std::process::Output {
        self.cmd().args(args).output().unwrap()
    }

    fn cs(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(
            out.status.success(),
            "cs {args:?} failed\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn fails(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(!out.status.success(), "cs {args:?} should have failed");
        String::from_utf8_lossy(&out.stderr).into_owned()
    }

    /// Run `cs args` in the background until it prints a line starting with
    /// `prefix`; returns the process and the rest of that line.
    fn spawn_until(
        &self,
        args: &[&str],
        prefix: &str,
    ) -> (std::process::Child, String, impl Iterator<Item = String>) {
        let mut child = self
            .cmd()
            .args(args)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap())
            .lines()
            .map(Result::unwrap);
        let found = loop {
            let line = lines
                .next()
                .unwrap_or_else(|| panic!("cs {args:?} exited early"));
            if let Some(rest) = line.trim().strip_prefix(prefix) {
                break rest.to_string();
            }
        };
        (child, found, lines)
    }
}

#[test]
fn create_invite_join_and_share_through_the_cli() {
    let (alice, bob) = (Home::new("alice-mac"), Home::new("bob-mac"));

    let out = alice.cs(&["team", "create", "Payments", "--as", "Alice"]);
    assert!(
        out.contains("Created Payments") && out.contains("You are its admin"),
        "{out}"
    );
    alice.cs(&[
        "memory",
        "record",
        "--space",
        "team",
        "--kind",
        "failed",
        "--why",
        "it reformats 40 files",
        "cargo fmt on cs-core",
    ]);
    alice.cs(&["memory", "record", "--space", "private", "alice's secret"]);

    // `cs team invite` prints the link, then waits for someone to join.
    let (mut invite, link, rest) = alice.spawn_until(&["team", "invite"], "cs://team/");
    let link = format!("cs://team/{link}");
    let joined = bob.cs(&["team", "join", &link, "--as", "Bob"]);
    assert!(
        joined.contains("Joined Payments: 1 learning(s) received"),
        "{joined}"
    );
    let rest: Vec<String> = rest.collect();
    assert!(invite.wait().unwrap().success());
    assert!(
        rest.iter().any(|l| l.contains("Bob joined Payments")),
        "{rest:?}"
    );

    // Bob has Alice's learning, under her name, with the reason; not her private one.
    let eps = bob.cs(&["memory", "episodes"]);
    assert!(
        eps.contains("Alice")
            && eps.contains("cargo fmt on cs-core. Why it failed: it reformats 40 files"),
        "{eps}"
    );
    assert!(!eps.contains("secret"), "{eps}");

    let list = bob.cs(&["team", "list"]);
    assert!(
        list.contains("Payments (member)") && list.contains("Alice") && list.contains("Bob"),
        "{list}"
    );

    // A member can't invite or remove.
    assert!(
        bob.fails(&["team", "invite", "--no-wait"])
            .contains("only an admin")
    );
    assert!(
        bob.fails(&["team", "remove", "Alice"])
            .contains("only an admin")
    );

    // Bob shares a learning; Alice gets it when Bob syncs while she listens.
    bob.cs(&[
        "memory",
        "record",
        "--space",
        "team",
        "--kind",
        "worked",
        "rustfmt only the touched files",
    ]);
    let (mut listen, _, _) = alice.spawn_until(&["team", "listen"], "Listening for teammates");
    let synced = bob.cs(&["team", "sync"]);
    assert!(
        synced.contains("✓ Alice (Payments): 0 received, 1 sent"),
        "{synced}"
    );
    listen.kill().unwrap();
    listen.wait().unwrap();
    let eps = alice.cs(&["memory", "episodes"]);
    assert!(
        eps.contains("Bob") && eps.contains("rustfmt only the touched files"),
        "{eps}"
    );

    // Alice makes Bob an admin, then removes him.
    alice.cs(&["team", "role", "Bob", "admin"]);
    assert!(
        alice
            .cs(&["team", "list"])
            .contains("Bob                  admin")
    );
    alice.cs(&["team", "remove", "Bob"]);
    assert!(!alice.cs(&["team", "list"]).contains("Bob"));
    // The last admin can't leave while others… (Alice is alone now, so she can.)
    alice.cs(&["team", "leave"]);
    assert!(
        alice
            .cs(&["team", "list"])
            .contains("you left or were removed")
    );
}

/// The setting as people meet it: off after joining, on only when they say so.
#[test]
fn project_learnings_stay_until_sharing_is_turned_on() {
    let (alice, bob) = (Home::new("alice-mac"), Home::new("bob-mac"));
    let sharing = |h: &Home| h.cs(&["team", "api", "teams_list"]).contains("\"auto_share\":true");
    bob.cs(&["memory", "record", "--project", "app", "bob learned this before joining"]);
    alice.cs(&["team", "create", "Payments", "--as", "Alice"]);
    let (mut invite, link, _rest) = alice.spawn_until(&["team", "invite"], "cs://team/");
    bob.cs(&["team", "join", &format!("cs://team/{link}"), "--as", "Bob"]);
    assert!(invite.wait().unwrap().success());
    assert!(!sharing(&bob));

    let (mut listen, _, _) = alice.spawn_until(&["team", "listen"], "Listening for teammates");
    let synced = bob.cs(&["team", "sync"]);
    assert!(synced.contains("0 received, 0 sent"), "{synced}");
    assert!(!alice.cs(&["memory", "episodes"]).contains("before joining"));

    bob.cs(&["team", "api", "teams_auto_share", r#"{"on":true}"#]);
    assert!(sharing(&bob) && !sharing(&alice));
    let synced = bob.cs(&["team", "sync"]);
    assert!(synced.contains("0 received, 1 sent"), "{synced}");
    listen.kill().unwrap();
    listen.wait().unwrap();
    assert!(alice.cs(&["memory", "episodes"]).contains("bob learned this before joining"));
}

#[test]
fn backup_to_a_folder_and_restore_on_a_new_mac() {
    let (alice, carol) = (Home::new("alice-mac"), Home::new("carol-mac"));
    let drive = tempfile::tempdir().unwrap();
    let drive_path = drive.path().to_str().unwrap();

    alice.cs(&["team", "create", "Payments", "--as", "Alice"]);
    alice.cs(&[
        "memory",
        "record",
        "--space",
        "team",
        "--kind",
        "failed",
        "--why",
        "the sandbox blocks port 443",
        "--instead",
        "use the local mirror",
        "npm install in CI",
    ]);
    let on = alice.cs(&["team", "backup", "on", drive_path]);
    assert!(
        on.contains("Backing up Payments") && on.contains("First snapshot"),
        "{on}"
    );
    let key = alice.cs(&["team", "backup", "key"]).trim().to_string();
    assert!(key.starts_with("cskey1."), "{key}");
    assert!(alice.cs(&["team", "list"]).contains("Payments"));

    // A wrong key opens nothing.
    let bad = format!("{}AAAA", &key[..key.len() - 4]);
    assert!(
        carol
            .fails(&[
                "team", "restore", drive_path, "--key", &bad, "--as", "Carol"
            ])
            .contains("doesn't open")
    );

    // Carol, on a new Mac, restores from the folder: a new Payments team with her as admin.
    let out = carol.cs(&[
        "team", "restore", drive_path, "--key", &key, "--as", "Carol",
    ]);
    assert!(
        out.contains("Restored 1 learning(s) into a new team Payments"),
        "{out}"
    );
    let list = carol.cs(&["team", "list"]);
    assert!(
        list.contains("Payments (admin)") && list.contains("Carol"),
        "{list}"
    );
    let found = carol.cs(&["memory", "search", "network blocked during install"]);
    assert!(
        found.contains("npm install in CI. Why it failed: the sandbox blocks port 443"),
        "{found}"
    );

    let off = alice.cs(&["team", "backup", "off"]);
    assert!(off.contains("Backup is off"), "{off}");
}

#[test]
fn library_shared_peer_to_peer_through_the_cli() {
    let (alice, bob) = (Home::new("alice-mac"), Home::new("bob-mac"));
    alice.cs(&["team", "create", "Payments", "--as", "Alice"]);
    let (mut invite, link, rest) = alice.spawn_until(&["team", "invite"], "cs://team/");
    bob.cs(&["team", "join", &format!("cs://team/{link}"), "--as", "Bob"]);
    let _: Vec<String> = rest.collect();
    invite.wait().unwrap();

    // Alice shares a folder.
    let src = tempfile::tempdir().unwrap();
    std::fs::write(
        src.path().join("retry.rs"),
        "/// Retries a failed webhook delivery three times with exponential backoff.\nfn retry_webhook() {}\n",
    )
    .unwrap();
    let added = alice.cs(&[
        "library",
        "add",
        src.path().to_str().unwrap(),
        "--id",
        "payments",
    ]);
    assert!(added.contains("Added payments"), "{added}");

    // While Alice is online, Bob syncs, searches without downloading, and reads the file from her.
    let (mut listen, _, _) = alice.spawn_until(&["team", "listen"], "Listening for teammates");
    let synced = bob.cs(&["library", "sync"]);
    assert!(synced.contains("1 collection(s) updated"), "{synced}");
    let found = bob.cs(&["library", "search", "webhook backoff"]);
    assert!(found.contains("payments/retry.rs"), "{found}");
    let read = bob.cs(&["library", "read", "payments", "retry.rs"]);
    assert!(read.contains("fn retry_webhook"), "{read}");
    listen.kill().unwrap();
    listen.wait().unwrap();

    // Cached now: it reads with Alice offline.
    assert!(
        bob.cs(&["library", "read", "payments", "retry.rs"])
            .contains("fn retry_webhook")
    );
}
