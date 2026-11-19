//! Anthropic API key: from `ANTHROPIC_API_KEY` or the OS keychain only.
//! The key is never written to disk, logged, or synced.

use std::fmt;

use anyhow::{Context, Result};

use crate::APP_NAME;

const KEY_ACCOUNT: &str = "anthropic_api_key";

/// Wrapper whose `Debug`/`Display` never reveal the secret.
#[derive(Clone)]
pub struct ApiKey(String);

impl ApiKey {
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey(***)")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeySource {
    Env,
    Keychain,
}

fn entry() -> Result<keyring::Entry> {
    keyring::Entry::new(APP_NAME, KEY_ACCOUNT).context("opening OS keychain")
}

pub fn api_key() -> Option<(ApiKey, KeySource)> {
    if let Ok(k) = std::env::var("ANTHROPIC_API_KEY")
        && !k.trim().is_empty()
    {
        return Some((ApiKey(k.trim().to_string()), KeySource::Env));
    }
    let k = entry().ok()?.get_password().ok()?;
    Some((ApiKey(k), KeySource::Keychain))
}

pub fn store_api_key(key: &str) -> Result<()> {
    entry()?.set_password(key.trim()).context("saving key to OS keychain")
}

/// Returns `true` if a key was removed.
pub fn delete_api_key() -> Result<bool> {
    match entry()?.delete_credential() {
        Ok(()) => Ok(true),
        Err(keyring::Error::NoEntry) => Ok(false),
        Err(e) => Err(e).context("removing key from OS keychain"),
    }
}
