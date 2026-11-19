//! Anthropic API key: from `ANTHROPIC_API_KEY` or the OS keychain only.
//! The key is never written to disk, logged, or synced.

use std::fmt;

use anyhow::{Context, Result};

use crate::{APP_NAME, legacy};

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

/// The key as versions before the rename kept it.
fn old_entry() -> Result<keyring::Entry> {
    keyring::Entry::new(legacy::APP_NAME, KEY_ACCOUNT).context("opening OS keychain")
}

pub fn api_key() -> Option<(ApiKey, KeySource)> {
    if let Ok(k) = std::env::var("ANTHROPIC_API_KEY")
        && !k.trim().is_empty()
    {
        return Some((ApiKey(k.trim().to_string()), KeySource::Env));
    }
    let k = keychain_key(entry().ok()?, || old_entry().ok())?;
    Some((ApiKey(k), KeySource::Keychain))
}

/// The key under the new service name; else the one under the old name, which
/// is copied to the new name (and left in place for an older version).
fn keychain_key(new: keyring::Entry, old: impl FnOnce() -> Option<keyring::Entry>) -> Option<String> {
    match new.get_password() {
        Ok(k) => Some(k),
        Err(keyring::Error::NoEntry) => {
            let k = old()?.get_password().ok()?;
            let _ = new.set_password(&k);
            Some(k)
        }
        Err(_) => None,
    }
}

pub fn store_api_key(key: &str) -> Result<()> {
    entry()?.set_password(key.trim()).context("saving key to OS keychain")
}

/// Returns `true` if a key was removed. Removes the copy under the old
/// service name too, so it can't come back from there.
pub fn delete_api_key() -> Result<bool> {
    let mut removed = false;
    for e in [entry()?, old_entry()?] {
        match e.delete_credential() {
            Ok(()) => removed = true,
            Err(keyring::Error::NoEntry) => {}
            Err(e) => return Err(e).context("removing key from OS keychain"),
        }
    }
    Ok(removed)
}
