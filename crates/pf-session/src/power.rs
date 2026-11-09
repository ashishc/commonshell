//! Keeping the Mac reachable for a paired phone. A sleeping Mac can't answer,
//! so (1) while on mains power, hold off system sleep with `caffeinate -s`
//! (the display still sleeps; on battery the Mac sleeps as usual), and
//! (2) tell the phone how to wake it with a Wake-on-LAN packet when both are
//! on the same network ("Wake for network access" must be on).

use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

use serde::Serialize;

/// Holds a `caffeinate -s` child while enabled.
#[derive(Default)]
pub struct KeepAwake(Mutex<Option<Child>>);

impl KeepAwake {
    pub fn set(&self, on: bool) {
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if on == slot.is_some() {
            return;
        }
        if let Some(mut child) = slot.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if on && cfg!(target_os = "macos") {
            // -s: prevent system sleep, only on AC power. -w: end with this app.
            *slot = Command::new("/usr/bin/caffeinate")
                .args(["-s", "-w", &std::process::id().to_string()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .ok();
        }
    }

    pub fn is_on(&self) -> bool {
        self.0.lock().map(|s| s.is_some()).unwrap_or(false)
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        self.set(false);
    }
}

/// Where to send a Wake-on-LAN packet: a network card and its LAN broadcast address.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WakeTarget {
    pub mac: String,
    pub broadcast: String,
}

/// This Mac's wakeable interfaces, from `ifconfig`.
pub fn wake_targets() -> Vec<WakeTarget> {
    let Ok(out) = Command::new("/sbin/ifconfig").output() else {
        return Vec::new();
    };
    parse_ifconfig(&String::from_utf8_lossy(&out.stdout))
}

fn parse_ifconfig(text: &str) -> Vec<WakeTarget> {
    let mut targets = Vec::new();
    let (mut mac, mut broadcast): (Option<String>, Option<String>) = (None, None);
    let mut flush = |mac: &mut Option<String>, broadcast: &mut Option<String>| {
        if let (Some(m), Some(b)) = (mac.take(), broadcast.take()) {
            targets.push(WakeTarget {
                mac: m,
                broadcast: b,
            });
        }
        *mac = None;
        *broadcast = None;
    };
    for line in text.lines() {
        if !line.starts_with(['\t', ' ']) {
            flush(&mut mac, &mut broadcast); // a new interface starts
            continue;
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.first() {
            Some(&"ether") => mac = words.get(1).map(|s| s.to_string()),
            Some(&"inet") => {
                if let Some(i) = words.iter().position(|w| *w == "broadcast") {
                    broadcast = words.get(i + 1).map(|s| s.to_string());
                }
            }
            _ => {}
        }
    }
    flush(&mut mac, &mut broadcast);
    targets
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_interfaces_with_a_mac_and_a_broadcast_address() {
        let text = "lo0: flags=8049<UP,LOOPBACK> mtu 16384\n\tinet 127.0.0.1 netmask 0xff000000\n\
en0: flags=8863<UP,BROADCAST> mtu 1500\n\tether 6c:b1:33:a2:d9:ad\n\tinet 192.168.68.120 netmask 0xffffff00 broadcast 192.168.68.255\n\
en1: flags=8863<UP> mtu 1500\n\tether aa:bb:cc:dd:ee:ff\n\tstatus: inactive\n";
        assert_eq!(
            parse_ifconfig(text),
            [WakeTarget {
                mac: "6c:b1:33:a2:d9:ad".into(),
                broadcast: "192.168.68.255".into()
            }]
        );
    }

    #[test]
    fn keep_awake_toggles() {
        let k = KeepAwake::default();
        k.set(true);
        assert_eq!(k.is_on(), cfg!(target_os = "macos"));
        k.set(false);
        assert!(!k.is_on());
    }
}
