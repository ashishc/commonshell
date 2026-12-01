//! "This computer": the relay a browser in `This computer` mode uses
//! (cs_web::LOCAL_RELAY, http://127.0.0.1:3340). It only listens on loopback,
//! so only programs on this computer reach it; it forwards packets that are
//! end-to-end encrypted between the agent and the browser.

use anyhow::{Context, Result};
use iroh_relay::server::{RelayConfig, Server, ServerConfig};
use std::net::SocketAddr;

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
}
