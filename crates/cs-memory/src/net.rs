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
        .user_agent(concat!("commonshell-memory/", env!("CARGO_PKG_VERSION")))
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
        // A refusal (bad request, forbidden, not found…) won't change on retry.
        Err(first)
            if first
                .downcast_ref::<HttpStatus>()
                .is_some_and(HttpStatus::is_final) =>
        {
            Err(first)
        }
        Err(first) => {
            std::thread::sleep(backoff);
            op().map_err(|second| anyhow!("{what} failed twice: {second:#} (first: {first:#})"))
        }
    }
}

/// A non-2xx response.
#[derive(Debug)]
pub struct HttpStatus {
    pub what: String,
    pub status: reqwest::StatusCode,
    pub body: String,
}

impl HttpStatus {
    /// 4xx other than timeout / rate limit: retrying cannot help.
    pub fn is_final(&self) -> bool {
        self.status.is_client_error()
            && self.status != reqwest::StatusCode::REQUEST_TIMEOUT
            && self.status != reqwest::StatusCode::TOO_MANY_REQUESTS
    }
}

impl std::fmt::Display for HttpStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: HTTP {}: {}", self.what, self.status, self.body)
    }
}

impl std::error::Error for HttpStatus {}

/// Turn a non-2xx response into an error that names the status.
pub fn check(resp: reqwest::blocking::Response, what: &str) -> Result<reqwest::blocking::Response> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let body = resp.text().unwrap_or_default();
    Err(HttpStatus {
        what: what.to_string(),
        status,
        body: body.chars().take(300).collect(),
    }
    .into())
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
    fn refusals_are_not_retried() {
        let err = |code: u16| -> anyhow::Error {
            HttpStatus {
                what: "w".into(),
                status: reqwest::StatusCode::from_u16(code).unwrap(),
                body: String::new(),
            }
            .into()
        };
        for (code, calls_expected) in [(403, 1), (404, 1), (429, 2), (500, 2), (503, 2)] {
            let mut calls = 0;
            let r: Result<()> = with_retry_after("x", Duration::from_millis(1), &mut || {
                calls += 1;
                Err(err(code))
            });
            assert!(r.is_err());
            assert_eq!(calls, calls_expected, "HTTP {code}");
        }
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
