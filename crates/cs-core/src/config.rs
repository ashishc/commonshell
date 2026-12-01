//! Data directory and `config.toml`.

use std::fs::{OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::{APP_NAME, legacy};

/// Set by mobile apps (see [`set_data_dir`]).
static DATA_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Use `dir` for all data. Mobile apps call this with their sandbox directory
/// before opening anything; it can only be set once.
pub fn set_data_dir(dir: PathBuf) -> Result<()> {
    DATA_DIR.set(dir).map_err(|_| anyhow::anyhow!("data directory is already set"))
}

/// Where everything is kept: `$COMMONSHELL_HOME`, else the variable's name
/// from before the rename ([`legacy::HOME_VAR`], deprecated), else
/// `~/.commonshell`. The first time that is needed, the data folder from
/// before the rename moves there (see [`resolve_default`]).
pub fn data_dir() -> Result<PathBuf> {
    if let Some(dir) = DATA_DIR.get() {
        return Ok(dir.clone());
    }
    if let Some(dir) = std::env::var_os("COMMONSHELL_HOME").filter(|d| !d.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    if let Some(dir) = std::env::var_os(legacy::HOME_VAR).filter(|d| !d.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    let home = std::env::home_dir().context("cannot find home directory")?;
    // Once per home folder and process, so the move is tried and logged once.
    static RESOLVED: Mutex<Option<(PathBuf, PathBuf)>> = Mutex::new(None);
    let mut resolved = RESOLVED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((h, dir)) = resolved.as_ref()
        && *h == home
    {
        return Ok(dir.clone());
    }
    let (dir, note) = resolve_default(&home);
    if let Some(note) = note {
        eprintln!("Commonshell: {note}");
    }
    *resolved = Some((home, dir.clone()));
    Ok(dir)
}

/// Lock `dir/app.lock` as the app does while it runs (see the desktop app's
/// `instance`): `Ok(None)` while an app runs on `dir`.
fn lock_app(dir: &Path) -> std::io::Result<Option<std::fs::File>> {
    let f = OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("app.lock"))?;
    match f.try_lock() {
        Ok(()) => Ok(Some(f)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

/// The data folder in `home`: `.commonshell`, after moving the folder from
/// before the rename (`.` + [`legacy::APP_NAME`]) there when only that exists.
/// The move is one atomic rename, made only while no app runs on the old
/// folder (an app holds `app.lock` there). The old folder is then a link to
/// `.commonshell`, so an older version, or a process one started that still
/// runs, keeps using the same data. When the folder can't be moved, the old
/// folder stays in use.
/// The note, if any, says what happened (for the log).
pub fn resolve_default(home: &Path) -> (PathBuf, Option<String>) {
    let new = home.join(format!(".{APP_NAME}"));
    let old = home.join(format!(".{}", legacy::APP_NAME));
    if new.symlink_metadata().is_ok() || !old.is_dir() {
        return (new, None);
    }
    let keep_old = |why: String| {
        let note = format!("still using {} ({why}); it moves to {} on a later start", old.display(), new.display());
        (old.clone(), Some(note))
    };
    // Held until the folder has moved (the lock moves with the file).
    let _lock = match lock_app(&old) {
        Ok(Some(lock)) => lock,
        Ok(None) => return keep_old("Commonshell is running on it".into()),
        Err(e) => return keep_old(format!("could not lock its app.lock: {e}")),
    };
    if let Err(e) = std::fs::rename(&old, &new) {
        if new.is_dir() {
            return (new, None); // another process moved it just now
        }
        return keep_old(format!("could not move it: {e}"));
    }
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(new.file_name().expect("has a name"), &old);
    #[cfg(not(unix))]
    let linked: std::io::Result<()> = Err(std::io::Error::other("links to folders need Unix"));
    let note = match linked {
        Ok(()) => format!("moved {} to {}", old.display(), new.display()),
        Err(e) => format!("moved {} to {} (no link left at the old place: {e})", old.display(), new.display()),
    };
    (new, Some(note))
}

/// The store: `commonshell.db` in the data folder (see [`store_path_in`]).
pub fn store_path() -> Result<PathBuf> {
    Ok(store_path_in(&data_dir()?))
}

/// `commonshell.db` in `dir`, after renaming the store from before the rename
/// ([`legacy::STORE_FILE`]) to it (see [`rename_old_store`]). While an app
/// runs on `dir` (it has the store open), the old file stays in use.
pub fn store_path_in(dir: &Path) -> PathBuf {
    let (new, old) = (dir.join(format!("{APP_NAME}.db")), dir.join(legacy::STORE_FILE));
    if new.exists() || !old.is_file() {
        return new;
    }
    match lock_app(dir) {
        Ok(Some(_lock)) => rename_old_store(dir),
        Ok(None) => old, // the app renames it when it next starts
        Err(e) => {
            eprintln!("Commonshell: still using {} (could not lock app.lock: {e})", old.display());
            old
        }
    }
}

/// Rename the store from before the rename in `dir` to `commonshell.db` and
/// return the store's path. Its write-ahead log is checkpointed into it first,
/// so the one file holds everything. Only for whoever holds `dir/app.lock`
/// (nothing else may have the store open); when the rename fails, the old
/// file stays in use.
pub fn rename_old_store(dir: &Path) -> PathBuf {
    let (new, old) = (dir.join(format!("{APP_NAME}.db")), dir.join(legacy::STORE_FILE));
    if new.exists() || !old.is_file() {
        return new;
    }
    let renamed = (|| -> Result<()> {
        let db = rusqlite::Connection::open(&old)?;
        let busy: i64 = db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
        db.close().map_err(|(_, e)| e)?;
        // Another process (`cs serve`, say) still has it open: its log would
        // be left behind under the old name.
        let wal = dir.join(format!("{}-wal", legacy::STORE_FILE));
        anyhow::ensure!(busy == 0 && wal.metadata().map_or(true, |m| m.len() == 0), "another process has it open");
        std::fs::rename(&old, &new)?;
        for suffix in ["-wal", "-shm"] {
            let _ = std::fs::remove_file(dir.join(format!("{}{suffix}", legacy::STORE_FILE)));
        }
        Ok(())
    })();
    match renamed {
        Ok(()) => {
            eprintln!("Commonshell: renamed {} to {}", old.display(), new.display());
            new
        }
        Err(e) => {
            eprintln!("Commonshell: still using {} (could not rename it: {e:#})", old.display());
            old
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LlmMode {
    /// Local model where it has proven reliable, Claude otherwise or on failure.
    Hybrid,
    /// Local model only; never calls the Claude API.
    Local,
    /// Claude only.
    Claude,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LlmConfig {
    pub mode: LlmMode,
    pub ollama_host: String,
    pub local_model: String,
    /// Used for planning and other quality-sensitive work.
    pub claude_model: String,
    /// Used for cheap, high-volume work such as reflection.
    pub claude_fast_model: String,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            mode: LlmMode::Hybrid,
            ollama_host: "http://127.0.0.1:11434".into(),
            local_model: "qwen3:30b-a3b".into(),
            claude_model: "claude-sonnet-5-5".into(),
            claude_fast_model: "claude-haiku-5-5".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TestConfig {
    /// Use an already running WebDriver server (Selenium Grid, Appium, safaridriver ...)
    /// instead of starting chromedriver.
    pub webdriver_url: Option<String>,
    pub browser: String,
    /// Session capabilities; replaces the default headless-Chrome ones (e.g. for Appium).
    pub capabilities: Option<serde_json::Value>,
    /// How long element lookups wait before failing.
    pub timeout_secs: u64,
    /// `--target remote`: how long to wait for Allow in the browser (default 120).
    pub remote_timeout_secs: Option<u64>,
}

impl Default for TestConfig {
    fn default() -> Self {
        Self {
            webdriver_url: None,
            browser: "chrome".into(),
            capabilities: None,
            timeout_secs: 5,
            remote_timeout_secs: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncConfig {
    /// Shown on other devices; defaults to the host name.
    pub device_name: Option<String>,
    /// Use relay and address-lookup servers so devices on different
    /// networks can reach each other. They only see encrypted traffic. When
    /// off, devices only connect over addresses they already know (same LAN).
    pub relay: bool,
    /// Your own iroh relays (`https://relay.example.com`) instead of the public
    /// ones run by n0. With these set, nothing goes to n0: no public relay and
    /// no public address lookup; devices find each other through the relay
    /// and the addresses in pairing codes. Every device that talks to this one
    /// needs the same relay (phones and browsers get it from the pairing code).
    pub relay_urls: Vec<String>,
    /// Token for a relay that only lets clients with it in (iroh-relay
    /// `access.shared_token`). `COMMONSHELL_RELAY_TOKEN` overrides it.
    pub relay_token: Option<String>,
    /// PEM file of extra CA certificates to trust for the relay's TLS (a
    /// company's private CA). Public CAs are trusted already.
    pub relay_ca_file: Option<std::path::PathBuf>,
}

impl SyncConfig {
    /// The relay access token: `COMMONSHELL_RELAY_TOKEN`, else `relay_token`.
    pub fn relay_token(&self) -> Option<String> {
        std::env::var("COMMONSHELL_RELAY_TOKEN")
            .ok()
            .filter(|t| !t.is_empty())
            .or_else(|| self.relay_token.clone().filter(|t| !t.is_empty()))
    }
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self { device_name: None, relay: true, relay_urls: vec![], relay_token: None, relay_ca_file: None }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub llm: LlmConfig,
    pub test: TestConfig,
    pub sync: SyncConfig,
}

/// Set `[sync]` relay settings in config.toml, keeping everything else (but
/// not its comments). `urls` empty goes back to n0's public relays.
pub fn set_relay(urls: &[String], token: Option<&str>, ca_file: Option<&Path>) -> Result<PathBuf> {
    let path = data_dir()?.join("config.toml");
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    let mut doc: toml::Table = toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    let sync = doc
        .entry("sync")
        .or_insert_with(|| toml::Value::Table(toml::Table::new()))
        .as_table_mut()
        .context("[sync] in config.toml is not a table")?;
    for k in ["relay_urls", "relay_token", "relay_ca_file"] {
        sync.remove(k);
    }
    if !urls.is_empty() {
        sync.insert("relay".into(), toml::Value::Boolean(true));
        sync.insert("relay_urls".into(), toml::Value::Array(urls.iter().map(|u| toml::Value::String(u.clone())).collect()));
        if let Some(t) = token.filter(|t| !t.is_empty()) {
            sync.insert("relay_token".into(), toml::Value::String(t.into()));
        }
        if let Some(ca) = ca_file {
            sync.insert("relay_ca_file".into(), toml::Value::String(ca.to_string_lossy().into_owned()));
        }
    }
    let out = toml::to_string(&doc)?;
    // The token is a credential: keep the file to this user.
    std::fs::create_dir_all(path.parent().context("no config folder")?)?;
    std::fs::write(&path, out).with_context(|| format!("writing {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(path)
}

impl Config {
    pub fn load() -> Result<Self> {
        let path = data_dir()?.join("config.toml");
        match std::fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text).with_context(|| format!("parsing {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }
}

#[cfg(test)]
mod migration_tests {
    use super::*;

    fn old_folder(home: &Path) -> PathBuf {
        let old = home.join(format!(".{}", legacy::APP_NAME));
        std::fs::create_dir_all(old.join("memory")).unwrap();
        std::fs::write(old.join("memory/ledger.jsonl"), "kept").unwrap();
        old
    }

    // The move leaves a symlink, which Windows doesn't make (and no Windows
    // install ever used the old folder).
    #[cfg(unix)]
    #[test]
    fn the_old_data_folder_moves_and_leaves_a_link() {
        let home = tempfile::tempdir().unwrap();
        let old = old_folder(home.path());
        let (dir, note) = resolve_default(home.path());
        assert_eq!(dir, home.path().join(".commonshell"));
        assert!(note.unwrap().starts_with("moved "));
        assert_eq!(std::fs::read_to_string(dir.join("memory/ledger.jsonl")).unwrap(), "kept");
        assert!(old.symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(old.join("memory/ledger.jsonl")).unwrap(), "kept", "the link reaches it");
        // Once moved, nothing more happens.
        assert_eq!(resolve_default(home.path()), (dir, None));
    }

    #[test]
    fn a_fresh_home_gets_the_new_folder_and_an_existing_one_wins() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(resolve_default(home.path()), (home.path().join(".commonshell"), None));
        let old = old_folder(home.path());
        std::fs::create_dir(home.path().join(".commonshell")).unwrap();
        assert_eq!(resolve_default(home.path()), (home.path().join(".commonshell"), None));
        assert!(old.join("memory/ledger.jsonl").is_file(), "the old folder is left alone");
    }

    #[cfg(unix)]
    #[test]
    fn while_an_app_runs_on_the_old_folder_it_stays_in_use() {
        let home = tempfile::tempdir().unwrap();
        let old = old_folder(home.path());
        let running = lock_app(&old).unwrap().expect("free");
        let (dir, note) = resolve_default(home.path());
        assert_eq!(dir, old);
        assert!(note.unwrap().contains("running"));
        assert!(!home.path().join(".commonshell").exists());
        drop(running);
        assert_eq!(resolve_default(home.path()).0, home.path().join(".commonshell"));
    }

    #[test]
    fn the_store_gets_its_new_name_with_everything_in_it() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join(legacy::STORE_FILE);
        {
            let db = rusqlite::Connection::open(&old).unwrap();
            db.pragma_update(None, "journal_mode", "WAL").unwrap();
            db.execute_batch("CREATE TABLE t (x TEXT); INSERT INTO t VALUES ('kept');").unwrap();
            // The app has it open and holds the lock: the old file stays in use.
            let running = lock_app(dir.path()).unwrap().unwrap();
            assert_eq!(store_path_in(dir.path()), old);
            drop(running);
        }
        let new = store_path_in(dir.path());
        assert_eq!(new, dir.path().join("commonshell.db"));
        assert!(!old.exists());
        let db = rusqlite::Connection::open(&new).unwrap();
        let x: String = db.query_row("SELECT x FROM t", [], |r| r.get(0)).unwrap();
        assert_eq!(x, "kept");
        assert_eq!(store_path_in(dir.path()), new);
    }
}
