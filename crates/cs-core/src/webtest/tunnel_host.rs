//! "Over SSH" for Browser Link, started from the extension.
//!
//! The extension can't run programs, so it asks this helper through Chrome
//! Native Messaging: `chrome.runtime.connectNative("com.commonshell.browser_link")`.
//! Chrome starts the host named in the host manifest (this `cs` binary, put
//! there by `cs browser-link install`) with the caller's origin as its first
//! argument, and only for the extension IDs in `allowed_origins`.
//!
//! The extension sends `{"type":"start","host":"<host>"}` or `{"type":"stop"}`.
//! On start the helper runs the local relay (127.0.0.1:3340, as `cs relay`)
//! and `ssh -R 127.0.0.1:3340:127.0.0.1:3340 <host>`, so programs on that
//! host reach the relay at their own 127.0.0.1:3340. It answers with
//! `{"type":"status","state":"connecting"|"up"|"retrying"|"error"|"off",...}`.
//! The tunnel ends when the extension stops it or the port closes.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::mpsc;

use super::local_relay;

/// The host name the extension connects to.
pub const HOST_NAME: &str = "com.commonshell.browser_link";

/// The Browser Link extension (its ID comes from the key in its manifest).
pub const EXTENSION_IDS: &[&str] = &["fgififcapjiaemdealhicdjabofplffh"];

/// The forward, the same port on both ends, loopback only.
const FORWARD: &str = "127.0.0.1:3340:127.0.0.1:3340";

const MAX_MESSAGE: usize = 1024 * 1024;

/// Is this a Chrome native-messaging launch (`cs chrome-extension://<id>/ ...`)?
pub fn launched_by_chrome(args: &[std::ffi::OsString]) -> Option<String> {
    let first = args.get(1)?.to_str()?;
    first.starts_with("chrome-extension://").then(|| first.to_string())
}

/// A host ssh can take: `name`, `user@name`, an IPv4 or IPv6 address or an
/// alias from ~/.ssh/config. Never anything that ssh would read as an option.
pub fn valid_host(h: &str) -> bool {
    !h.is_empty()
        && h.len() <= 255
        && !h.starts_with('-')
        && h.bytes().all(|b| b.is_ascii_alphanumeric() || b".-_@:[]%".contains(&b))
}

/// Where Chrome looks for this user's host manifests: `$COMMONSHELL_CHROME_NMH_DIR`
/// (tests point it at a throwaway profile), else each installed Chrome's folder.
pub fn manifest_dirs() -> Vec<PathBuf> {
    if let Some(d) = std::env::var_os("COMMONSHELL_CHROME_NMH_DIR").filter(|d| !d.is_empty()) {
        return vec![PathBuf::from(d)];
    }
    let Some(home) = std::env::home_dir() else { return vec![] };
    let profiles: &[&str] = if cfg!(target_os = "macos") {
        &[
            "Library/Application Support/Google/Chrome",
            "Library/Application Support/Google/Chrome Beta",
            "Library/Application Support/Google/Chrome Canary",
            "Library/Application Support/Chromium",
        ]
    } else if cfg!(target_os = "linux") {
        &[".config/google-chrome", ".config/google-chrome-beta", ".config/chromium"]
    } else {
        &[]
    };
    profiles.iter().map(|p| home.join(p)).filter(|p| p.is_dir()).map(|p| p.join("NativeMessagingHosts")).collect()
}

/// The host manifest Chrome reads.
pub fn manifest_json(host: &Path) -> Value {
    json!({
        "name": HOST_NAME,
        "description": "Commonshell Browser Link: opens the SSH tunnel for \"Over SSH\"",
        "path": host.to_string_lossy(),
        "type": "stdio",
        "allowed_origins": EXTENSION_IDS.iter().map(|id| format!("chrome-extension://{id}/")).collect::<Vec<_>>(),
    })
}

/// Register `host` (the `cs` binary) with each Chrome. Returns the manifests.
pub fn install(host: &Path, dirs: &[PathBuf]) -> Result<Vec<PathBuf>> {
    if dirs.is_empty() {
        bail!("no Chrome profile folder found for this user");
    }
    let body = serde_json::to_string_pretty(&manifest_json(host))? + "\n";
    let mut out = vec![];
    for dir in dirs {
        let file = dir.join(format!("{HOST_NAME}.json"));
        if std::fs::read_to_string(&file).ok().as_deref() != Some(body.as_str()) {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
            std::fs::write(&file, &body).with_context(|| format!("writing {}", file.display()))?;
        }
        out.push(file);
    }
    Ok(out)
}

/// Read one native message (u32 length in native byte order, then JSON). `None` at the end.
pub fn read_message(r: &mut impl Read) -> Result<Option<Value>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let n = u32::from_ne_bytes(len) as usize;
    if n > MAX_MESSAGE {
        bail!("message of {n} bytes is too large");
    }
    let mut buf = vec![0u8; n];
    r.read_exact(&mut buf)?;
    Ok(Some(serde_json::from_slice(&buf).context("message is not JSON")?))
}

/// Write one native message.
pub fn write_message(w: &mut impl Write, v: &Value) -> Result<()> {
    let body = v.to_string();
    w.write_all(&(body.len() as u32).to_ne_bytes())?;
    w.write_all(body.as_bytes())?;
    w.flush()?;
    Ok(())
}

fn status(state: &str, host: &str, error: Option<&str>) -> Value {
    let mut v = json!({"type": "status", "state": state, "host": host});
    if let Some(e) = error {
        v["error"] = e.into();
    }
    v
}

/// The ssh command for `host`. `-v` prints "remote forward success", which is
/// how we know the far end listens.
fn ssh_command(host: &str) -> tokio::process::Command {
    let ssh = std::env::var_os("COMMONSHELL_SSH").unwrap_or_else(|| "ssh".into());
    let mut c = tokio::process::Command::new(ssh);
    c.args(["-v", "-N", "-T", "-o", "BatchMode=yes", "-o", "ExitOnForwardFailure=yes", "-o", "ConnectTimeout=20"])
        .args(["-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3", "-R", FORWARD, "--", host])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    c
}

/// Why ssh stopped, from what it printed (its non-debug lines).
fn ssh_error(lines: &[String], code: Option<i32>) -> String {
    let said: Vec<&str> = lines.iter().map(String::as_str).filter(|l| !l.starts_with("debug") && !l.trim().is_empty()).collect();
    let last = said.iter().rev().take(2).rev().cloned().collect::<Vec<_>>().join(" ");
    if last.contains("Permission denied") {
        format!("{last} (ssh can't sign in without a prompt: check your key, or for a dev desktop run mwinit)")
    } else if last.is_empty() {
        format!("ssh stopped (exit {})", code.map_or("?".into(), |c| c.to_string()))
    } else {
        last
    }
}

/// Keep one tunnel to `host` up until `stop` fires: retry when it drops after
/// having worked, give up when it never worked.
async fn tunnel(host: String, out: mpsc::UnboundedSender<Value>, mut stop: tokio::sync::oneshot::Receiver<()>) {
    let mut ever_up = false;
    loop {
        let _ = out.send(status(if ever_up { "retrying" } else { "connecting" }, &host, None));
        let mut child = match ssh_command(&host).spawn() {
            Ok(c) => c,
            Err(e) => {
                let _ = out.send(status("error", &host, Some(&format!("couldn't run ssh: {e}"))));
                return;
            }
        };
        let mut lines = BufReader::new(child.stderr.take().expect("piped")).lines();
        let mut said = vec![];
        let ended = loop {
            tokio::select! {
                _ = &mut stop => { let _ = child.kill().await; return; }
                line = lines.next_line() => match line {
                    Ok(Some(l)) => {
                        if l.contains("remote forward success") {
                            ever_up = true;
                            let _ = out.send(status("up", &host, None));
                        }
                        said.push(l);
                        if said.len() > 200 { said.drain(..100); }
                    }
                    _ => break child.wait().await.ok().and_then(|s| s.code()),
                }
            }
        };
        let why = ssh_error(&said, ended);
        if !ever_up {
            let _ = out.send(status("error", &host, Some(&why)));
            return;
        }
        let _ = out.send(status("retrying", &host, Some(&why)));
        tokio::select! {
            _ = &mut stop => return,
            _ = tokio::time::sleep(Duration::from_secs(5)) => {}
        }
    }
}

/// Run as Chrome's native-messaging host for the extension at `origin`.
pub async fn serve(origin: &str) -> Result<()> {
    let id = origin.trim_start_matches("chrome-extension://").trim_end_matches('/');
    if !EXTENSION_IDS.contains(&id) {
        let _ = write_message(&mut std::io::stdout(), &status("error", "", Some("unknown extension")));
        bail!("refusing {origin}: not the Browser Link extension");
    }
    // Chrome's messages, read on a thread (stdin is blocking).
    let (in_tx, mut inbox) = mpsc::unbounded_channel::<Value>();
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        while let Ok(Some(m)) = read_message(&mut stdin) {
            if in_tx.send(m).is_err() {
                break;
            }
        }
    });
    let (out, mut outbox) = mpsc::unbounded_channel::<Value>();
    let writer = tokio::spawn(async move {
        while let Some(v) = outbox.recv().await {
            if write_message(&mut std::io::stdout(), &v).is_err() {
                break;
            }
        }
    });
    let mut relay = None;
    let mut running: Option<tokio::sync::oneshot::Sender<()>> = None;
    while let Some(m) = inbox.recv().await {
        match m["type"].as_str() {
            Some("start") => {
                let host = m["host"].as_str().unwrap_or("").trim().to_string();
                if !valid_host(&host) {
                    let _ = out.send(status("error", &host, Some("that isn't a host name or IP address")));
                    continue;
                }
                if let Some(s) = running.take() {
                    let _ = s.send(());
                }
                if relay.is_none() {
                    let addr = local_relay::addr(local_relay::URL).expect("a local URL");
                    match local_relay::ensure(addr).await {
                        Ok(r) => relay = Some(r), // None inside: one already runs (cs relay)
                        Err(e) => {
                            let _ = out.send(status("error", &host, Some(&format!("{e:#}"))));
                            continue;
                        }
                    }
                }
                let (tx, rx) = tokio::sync::oneshot::channel();
                running = Some(tx);
                tokio::spawn(tunnel(host, out.clone(), rx));
            }
            Some("stop") => {
                if let Some(s) = running.take() {
                    let _ = s.send(());
                }
                let _ = out.send(status("off", "", None));
            }
            _ => {}
        }
    }
    // Chrome closed the port: the tunnel and the relay end with us.
    if let Some(s) = running.take() {
        let _ = s.send(());
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    drop(relay);
    writer.abort();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_ssh_takes_and_nothing_it_reads_as_an_option() {
        for ok in ["dev-dsk-me-1d-76715c91.us-east-1.amazon.com", "me@10.0.0.5", "[::1]", "fe80::1%en0", "mybox"] {
            assert!(valid_host(ok), "{ok}");
        }
        for bad in ["", "-oProxyCommand=touch x", "a b", "a;b", "$(x)", "a\nb", "host'"] {
            assert!(!valid_host(bad), "{bad}");
        }
    }

    #[test]
    fn messages_round_trip() {
        let mut buf = vec![];
        write_message(&mut buf, &json!({"type": "start", "host": "h"})).unwrap();
        let back = read_message(&mut buf.as_slice()).unwrap().unwrap();
        assert_eq!(back["host"], "h");
        assert!(read_message(&mut [].as_slice()).unwrap().is_none());
    }

    #[test]
    fn says_why_ssh_failed() {
        let lines = vec!["debug1: x".into(), "me@h: Permission denied (publickey).".into()];
        assert!(ssh_error(&lines, Some(255)).contains("mwinit"));
        assert_eq!(ssh_error(&[], Some(255)), "ssh stopped (exit 255)");
    }

    #[test]
    fn manifest_names_only_the_extension() {
        let m = manifest_json(Path::new("/x/cs"));
        assert_eq!(m["name"], HOST_NAME);
        assert_eq!(m["allowed_origins"][0], "chrome-extension://fgififcapjiaemdealhicdjabofplffh/");
    }
}
