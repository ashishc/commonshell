//! Keeping the computer reachable for a paired phone. A sleeping computer
//! can't answer, so (1) hold off system sleep: on a Mac with `caffeinate -s`
//! while on mains power (the display still sleeps; on battery the Mac sleeps
//! as usual), on Linux with a `systemd-inhibit` idle lock (the system doesn't
//! suspend by itself; the person can still suspend it), and (2) tell the
//! phone how to wake it with a Wake-on-LAN packet when both are on the same
//! network ("Wake for network access" must be on).

use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

use serde::Serialize;

const SYSTEMD_INHIBIT: &str = "/usr/bin/systemd-inhibit";

/// Whether this system can be kept awake.
pub fn supported() -> bool {
    cfg!(target_os = "macos")
        || cfg!(windows)
        || (cfg!(target_os = "linux") && std::path::Path::new(SYSTEMD_INHIBIT).is_file())
}

/// Holds a `caffeinate -s` (macOS) or `systemd-inhibit` (Linux) child while enabled.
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
        if on && cfg!(target_os = "linux") && supported() {
            // Held until this app ends (tail --pid) or the child is killed.
            *slot = Command::new(SYSTEMD_INHIBIT)
                .args([
                    "--what=idle",
                    "--who=Commonshell",
                    "--why=Keeping sessions reachable from your phone",
                    "--mode=block",
                    "tail",
                    &format!("--pid={}", std::process::id()),
                    "-f",
                    "/dev/null",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .ok();
        }
        if on && cfg!(windows) {
            // ES_CONTINUOUS | ES_SYSTEM_REQUIRED, held by this PowerShell's
            // thread until this app ends or the child is killed.
            let script = format!(
                "Add-Type -Namespace Cs -Name Power -MemberDefinition \
                 '[DllImport(\"kernel32.dll\")] public static extern uint SetThreadExecutionState(uint f);'; \
                 [void][Cs.Power]::SetThreadExecutionState(0x80000001); Wait-Process -Id {}",
                std::process::id()
            );
            *slot = crate::spawn::no_window(&mut Command::new("powershell"))
                .args(["-NoProfile", "-NonInteractive", "-Command", &script])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .ok();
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

/// This computer's wakeable interfaces: from `ifconfig` on a Mac; on Linux
/// from `ip` (most systems no longer ship `ifconfig`) and /sys/class/net; on
/// Windows from PowerShell's network cmdlets.
pub fn wake_targets() -> Vec<WakeTarget> {
    if cfg!(windows) {
        let script = "Get-NetIPAddress -AddressFamily IPv4 | ForEach-Object { \
                      $a = Get-NetAdapter -InterfaceIndex $_.InterfaceIndex -ErrorAction SilentlyContinue; \
                      if ($a -and $a.Status -eq 'Up') { '{0} {1} {2}' -f $a.MacAddress, $_.IPAddress, $_.PrefixLength } }";
        let Ok(out) = crate::spawn::no_window(&mut Command::new("powershell"))
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .stdin(Stdio::null())
            .output()
        else {
            return Vec::new();
        };
        return parse_windows_addresses(&String::from_utf8_lossy(&out.stdout));
    }
    if cfg!(target_os = "linux") {
        let Ok(out) = Command::new("ip").args(["-o", "-4", "addr", "show"]).output() else {
            return Vec::new();
        };
        return parse_ip_addr(&String::from_utf8_lossy(&out.stdout), |iface| {
            std::fs::read_to_string(format!("/sys/class/net/{iface}/address"))
                .ok()
                .map(|s| s.trim().to_string())
        });
    }
    let Ok(out) = Command::new("/sbin/ifconfig").output() else {
        return Vec::new();
    };
    parse_ifconfig(&String::from_utf8_lossy(&out.stdout))
}

/// `ip -o -4 addr show` lines (`2: eth0    inet 10.0.0.5/24 brd 10.0.0.255 …`),
/// with each interface's hardware address from `mac_of`.
fn parse_ip_addr(text: &str, mac_of: impl Fn(&str) -> Option<String>) -> Vec<WakeTarget> {
    let mut targets: Vec<WakeTarget> = Vec::new();
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let (Some(iface), Some(i)) = (words.get(1), words.iter().position(|w| *w == "brd")) else {
            continue;
        };
        let Some(broadcast) = words.get(i + 1) else { continue };
        let Some(mac) = mac_of(iface.trim_end_matches(':').split('@').next().unwrap_or(iface))
            .filter(|m| !m.is_empty() && m != "00:00:00:00:00:00")
        else {
            continue;
        };
        let t = WakeTarget { mac, broadcast: broadcast.to_string() };
        if !targets.contains(&t) {
            targets.push(t);
        }
    }
    targets
}

/// `MAC IPv4 PREFIX` lines (`D8-43-AE-12-34-56 192.168.1.9 24`), as PowerShell
/// prints them above.
fn parse_windows_addresses(text: &str) -> Vec<WakeTarget> {
    let mut targets: Vec<WakeTarget> = Vec::new();
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let [mac, ip, prefix] = words[..] else { continue };
        let (Ok(ip), Ok(prefix)) = (ip.parse::<std::net::Ipv4Addr>(), prefix.parse::<u32>()) else { continue };
        if ip.is_loopback() || ip.is_link_local() || prefix == 0 || prefix > 30 {
            continue;
        }
        let mac = mac.replace('-', ":").to_lowercase();
        if mac.len() != 17 || mac == "00:00:00:00:00:00" {
            continue;
        }
        let broadcast = std::net::Ipv4Addr::from(u32::from(ip) | (u32::MAX >> prefix)).to_string();
        let t = WakeTarget { mac, broadcast };
        if !targets.contains(&t) {
            targets.push(t);
        }
    }
    targets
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
    fn reads_windows_addresses() {
        let text = "D8-43-AE-12-34-56 192.168.68.20 22\r\n00-15-5D-00-00-01 172.20.0.1 20\r\n\
                    D8-43-AE-12-34-56 169.254.3.4 16\r\nAA-BB-CC-DD-EE-FF 127.0.0.1 8\r\n";
        assert_eq!(
            parse_windows_addresses(text),
            [
                WakeTarget { mac: "d8:43:ae:12:34:56".into(), broadcast: "192.168.71.255".into() },
                WakeTarget { mac: "00:15:5d:00:00:01".into(), broadcast: "172.20.15.255".into() },
            ]
        );
    }

    #[test]
    fn reads_linux_ip_output() {
        let text = "1: lo    inet 127.0.0.1/8 scope host lo\\       valid_lft forever\n\
2: enp0s1    inet 192.168.5.15/24 metric 100 brd 192.168.5.255 scope global dynamic enp0s1\\       valid_lft 86000sec\n\
3: docker0    inet 172.17.0.1/16 brd 172.17.255.255 scope global docker0\n";
        let macs = |i: &str| match i {
            "enp0s1" => Some("52:55:55:12:34:56".to_string()),
            "docker0" => Some("00:00:00:00:00:00".to_string()),
            _ => None,
        };
        assert_eq!(
            parse_ip_addr(text, macs),
            [WakeTarget { mac: "52:55:55:12:34:56".into(), broadcast: "192.168.5.255".into() }]
        );
    }

    #[test]
    fn keep_awake_toggles() {
        let k = KeepAwake::default();
        k.set(true);
        assert_eq!(k.is_on(), supported());
        k.set(false);
        assert!(!k.is_on());
    }
}
