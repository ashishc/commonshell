//! Waking a sleeping Mac from the phone: a Wake-on-LAN magic packet to the
//! Mac's LAN broadcast address. Works when the phone is on the same network
//! and the Mac has "Wake for network access" on; elsewhere it is harmless.

use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use cs_sync::Node;
use serde_json::Value;

use crate::RemoteClient;

/// The 102-byte magic packet: six 0xFF bytes, then the MAC sixteen times.
pub fn magic_packet(mac: &str) -> Result<[u8; 102]> {
    let bytes: Vec<u8> = mac
        .split([':', '-'])
        .map(|h| u8::from_str_radix(h, 16))
        .collect::<Result<_, _>>()
        .with_context(|| format!("bad MAC address {mac:?}"))?;
    if bytes.len() != 6 {
        bail!("bad MAC address {mac:?}");
    }
    let mut packet = [0xFFu8; 102];
    for i in 0..16 {
        packet[6 + i * 6..12 + i * 6].copy_from_slice(&bytes);
    }
    Ok(packet)
}

/// Send magic packets for `targets` (the desktop's `wake_info` reply).
pub async fn send_wake(targets: &Value) -> Result<()> {
    let socket = tokio::net::UdpSocket::bind("0.0.0.0:0").await?;
    socket.set_broadcast(true)?;
    for t in targets.as_array().into_iter().flatten() {
        let (Some(mac), Some(broadcast)) = (t["mac"].as_str(), t["broadcast"].as_str()) else {
            continue;
        };
        let packet = magic_packet(mac)?;
        for addr in [format!("{broadcast}:9"), "255.255.255.255:9".to_string()] {
            let _ = socket.send_to(&packet, &addr).await;
        }
    }
    Ok(())
}

/// What a quick look at the Mac's last known addresses says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// The Mac answered that nothing is listening: it's on, Commonshell isn't.
    AppClosed,
    /// Silence: asleep, off, on another network, or a firewall drops probes.
    NoAnswer,
}

/// Send one UDP datagram to each address on Commonshell's port. A Mac that is
/// awake but not running Commonshell replies "port unreachable", which a
/// connected UDP socket reports as connection refused. Only meaningful on the
/// same network; elsewhere it reads as `NoAnswer`.
pub async fn probe(addrs: &[std::net::SocketAddr]) -> Reach {
    let checks = addrs.iter().copied().map(|addr| async move {
        let bind = if addr.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        };
        let Ok(socket) = tokio::net::UdpSocket::bind(bind).await else {
            return false;
        };
        if socket.connect(addr).await.is_err() {
            return false;
        }
        let _ = socket.send(b"commonshell?").await;
        let mut buf = [0u8; 16];
        let refused = |e: &std::io::Error| e.kind() == std::io::ErrorKind::ConnectionRefused;
        match tokio::time::timeout(Duration::from_millis(1500), socket.recv(&mut buf)).await {
            Ok(Err(e)) if refused(&e) => true,
            // Some stacks report the refusal on the next send instead.
            _ => socket
                .send(b"commonshell?")
                .await
                .as_ref()
                .is_err_and(refused),
        }
    });
    let results = futures_join_all(checks).await;
    if results.into_iter().any(|r| r) {
        Reach::AppClosed
    } else {
        Reach::NoAnswer
    }
}

/// Run probes side by side (avoids a futures dependency for one join).
async fn futures_join_all<F: std::future::Future<Output = bool> + Send + 'static>(
    futs: impl Iterator<Item = F>,
) -> Vec<bool> {
    let handles: Vec<_> = futs.map(tokio::spawn).collect();
    let mut out = Vec::new();
    for h in handles {
        out.push(h.await.unwrap_or(false));
    }
    out
}

/// Connect to the desktop; if it doesn't answer and wake targets are known,
/// wake it and keep trying for up to `patience`.
pub async fn connect_waking(
    node: &Node,
    peer: &str,
    wake: Option<&Value>,
    patience: Duration,
    on_event: impl Fn(Value) + Clone + Send + Sync + 'static,
) -> Result<RemoteClient> {
    match RemoteClient::connect(node, peer, on_event.clone()).await {
        Ok(c) => return Ok(c),
        Err(e) if wake.is_none() => return Err(e),
        Err(_) => {}
    }
    let started = Instant::now();
    loop {
        if let Some(targets) = wake {
            let _ = send_wake(targets).await;
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
        match RemoteClient::connect(node, peer, on_event.clone()).await {
            Ok(c) => return Ok(c),
            Err(e) if started.elapsed() > patience => {
                return Err(e.context(
                    "your Mac didn't wake up; it may be asleep on battery or on another network",
                ));
            }
            Err(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn magic_packet_layout() {
        let p = magic_packet("6c:b1:33:a2:d9:ad").unwrap();
        assert_eq!(&p[..6], &[0xFF; 6]);
        assert_eq!(&p[6..12], &[0x6c, 0xb1, 0x33, 0xa2, 0xd9, 0xad]);
        assert_eq!(&p[96..102], &[0x6c, 0xb1, 0x33, 0xa2, 0xd9, 0xad]);
        assert!(magic_packet("6c:b1:33").is_err());
        assert!(magic_packet("zz:b1:33:a2:d9:ad").is_err());
    }

    #[tokio::test]
    async fn probe_tells_a_closed_app_from_silence() {
        // A port nothing listens on, on this machine: the OS refuses at once.
        let closed = {
            let s = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
            s.local_addr().unwrap() // dropped right away, so the port is free
        };
        assert_eq!(probe(&[closed]).await, Reach::AppClosed);
        // An address that never answers (TEST-NET-1, reserved, unroutable).
        assert_eq!(
            probe(&["192.0.2.1:9".parse().unwrap()]).await,
            Reach::NoAnswer
        );
        assert_eq!(probe(&[]).await, Reach::NoAnswer);
    }

    #[tokio::test]
    async fn sends_without_error_and_skips_bad_entries() {
        let targets = serde_json::json!([{"mac": "6c:b1:33:a2:d9:ad", "broadcast": "127.255.255.255"}, {"nope": 1}]);
        send_wake(&targets).await.unwrap();
    }
}
