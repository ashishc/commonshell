//! Network policy: every request has an explicit timeout, and each operation
//! is tried at most twice (one retry after a short backoff). Callers treat a
//! final failure as "offline" and leave the work queued.

use std::time::Duration;

use anyhow::{Result, anyhow};

/// Delay before the single retry.
pub const BACKOFF: Duration = Duration::from_millis(750);

/// A blocking HTTP client with the given per-request timeout.
pub fn client(timeout: Duration) -> Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .connect_timeout(timeout.min(Duration::from_secs(4)))
        .timeout(timeout)
        .user_agent(concat!("pathfinder-memory/", env!("CARGO_PKG_VERSION")))
        .build()?)
}

/// Run `op`; if it fails, wait [`BACKOFF`] and run it once more.
pub fn with_retry<T>(what: &str, mut op: impl FnMut() -> Result<T>) -> Result<T> {
    with_retry_after(what, BACKOFF, &mut op)
}

pub fn with_retry_after<T>(
    what: &str,
    backoff: Duration,
    op: &mut impl FnMut() -> Result<T>,
) -> Result<T> {
    match op() {
        Ok(v) => Ok(v),
        Err(first) => {
            std::thread::sleep(backoff);
            op().map_err(|second| anyhow!("{what} failed twice: {second:#} (first: {first:#})"))
        }
    }
}

/// Turn a non-2xx response into an error that names the status.
pub fn check(resp: reqwest::blocking::Response, what: &str) -> Result<reqwest::blocking::Response> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let body = resp.text().unwrap_or_default();
    Err(anyhow!(
        "{what}: HTTP {status}: {}",
        body.chars().take(300).collect::<String>()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn retries_once_then_gives_up() {
        let mut calls = 0;
        let r: Result<()> = with_retry_after("x", Duration::from_millis(1), &mut || {
            calls += 1;
            Err(anyhow!("boom"))
        });
        assert_eq!(calls, 2);
        assert!(r.unwrap_err().to_string().contains("failed twice"));

        let mut calls = 0;
        let r = with_retry_after("x", Duration::from_millis(1), &mut || {
            calls += 1;
            if calls == 1 {
                Err(anyhow!("flaky"))
            } else {
                Ok(7)
            }
        });
        assert_eq!(r.unwrap(), 7);
    }

    #[test]
    fn unreachable_hosts_fail_fast() {
        // A blackholed address: must give up within the timeout, not hang.
        let c = client(Duration::from_millis(300)).unwrap();
        let start = Instant::now();
        let r = with_retry_after("probe", Duration::from_millis(10), &mut || {
            Ok(c.get("http://10.255.255.1:9/").send()?)
        });
        assert!(r.is_err());
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "took {:?}",
            start.elapsed()
        );
    }
}
