//! "This computer": the relay a browser in `This computer` mode uses
//! (cs_web::LOCAL_RELAY, http://127.0.0.1:3340). It only listens on loopback,
//! so only programs on this computer reach it; it forwards packets that are
//! end-to-end encrypted between the agent and the browser.

use anyhow::{Context, Result};
use iroh_relay::server::{RelayConfig, Server, ServerConfig};
use std::net::SocketAddr;
use std::time::Duration;

/// The relay's address on this computer, when `url` is one.
pub fn addr(url: &str) -> Option<SocketAddr> {
    if !cs_web::is_local(url) {
        return None;
    }
    let port = url.rsplit(':').next()?.trim_end_matches('/').parse().unwrap_or(3340);
    Some(SocketAddr::from(([127, 0, 0, 1], port)))
}

/// Start the relay on `addr` unless one already answers there. `None`: one
/// was already running (another `cs`, or `cs relay`).
pub async fn ensure(addr: SocketAddr) -> Result<Option<Server>> {
    if tokio::net::TcpStream::connect(addr).await.is_ok() {
        return Ok(None);
    }
    let mut config = ServerConfig::default();
    config.relay = Some(RelayConfig::new(addr));
    let server = Server::spawn(config).await.with_context(|| format!("couldn't start the local relay on {addr}"))?;
    Ok(Some(server))
}

/// Keep a relay answering on `addr` for as long as this runs (the app does, from
/// its start). One that already runs there is left alone, and replaced within
/// `every` once it stops: `cs test` takes its relay with it when it ends.
pub async fn keep(addr: SocketAddr, every: Duration) {
    let mut ours = None;
    let mut told = false;
    loop {
        match ensure(addr).await {
            Ok(Some(server)) => (ours, told) = (Some(server), false),
            Ok(None) => told = false,
            Err(e) if !told => {
                eprintln!("the Browser Link relay is off, trying again: {e:#}");
                told = true;
            }
            Err(_) => {}
        }
        tokio::time::sleep(every).await;
        let _ = &ours; // dropping it would stop the relay
    }
}

/// The relay's URL, as the browser has it.
pub const URL: &str = cs_web::LOCAL_RELAY;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_loopback_is_local() {
        assert_eq!(addr("http://127.0.0.1:3340"), Some(SocketAddr::from(([127, 0, 0, 1], 3340))));
        assert_eq!(addr("http://localhost:4000/"), Some(SocketAddr::from(([127, 0, 0, 1], 4000))));
        assert_eq!(addr("https://relay.example.com"), None);
        assert_eq!(addr("https://use1-1.relay.n0.iroh.link"), None);
    }

    async fn up(addr: SocketAddr, want: bool) -> bool {
        for _ in 0..100 {
            if tokio::net::TcpStream::connect(addr).await.is_ok() == want {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        false
    }

    #[tokio::test]
    async fn keep_takes_over_when_the_running_relay_stops() {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        let other = ensure(addr).await.unwrap().expect("nothing ran there");
        let keeper = tokio::spawn(keep(addr, Duration::from_millis(50)));
        tokio::time::sleep(Duration::from_millis(200)).await;
        other.shutdown().await.unwrap(); // the keeper didn't take the port before
        assert!(up(addr, true).await, "the keeper's relay answers");
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(up(addr, true).await, "and stays up");
        keeper.abort();
        assert!(up(addr, false).await, "it goes with the app");
    }
}
