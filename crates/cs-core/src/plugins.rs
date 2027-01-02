//! Plugins: small web apps (`plugins/<id>/` at the repo root) that the
//! desktop app opens in their own window. None is installed by default; the
//! catalog below is embedded in the binary and installed on request (Tools →
//! Plugins, or `cs plugin install <id>`). A plugin from a folder on disk can be
//! installed too.
//!
//! ```text
//! <data dir>/plugins/<id>/plugin.json   the installed plugin's files
//! <data dir>/plugin-data/<id>/…         what it saves (kept when it's removed)
//! ```
//!
//! A plugin gets no access to Commonshell's commands: its window can only
//! read its own files and read and write its own data folder, through the
//! desktop app's `csplugin://` scheme.

use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

/// Every file of every catalog plugin, as `(id/relative path, bytes)`.
macro_rules! files {
    ($($p:literal),* $(,)?) => { &[$(($p, include_bytes!(concat!("../../../plugins/", $p)) as &[u8])),*] };
}

pub const CATALOG_FILES: &[(&str, &[u8])] = files![
    "commonshell-video-editor/plugin.json",
    "commonshell-video-editor/index.html",
    "commonshell-video-editor/style.css",
    "commonshell-video-editor/js/app.js",
    "commonshell-video-editor/js/export.js",
    "commonshell-video-editor/js/jobs.js",
    "commonshell-video-editor/js/model.js",
    "commonshell-video-editor/js/recorder.js",
    "commonshell-video-editor/js/store.js",
    "commonshell-video-editor/js/tts.js",
    "commonshell-video-editor/js/screen.js",
    "commonshell-video-editor/js/html.js",
    "commonshell-video-editor/js/theme.js",
    "commonshell-video-editor/vendor/mediabunny.min.mjs",
    "commonshell-video-editor/vendor/LICENSE-mediabunny.txt",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WindowSize {
    pub width: f64,
    pub height: f64,
    #[serde(default)]
    pub min_width: Option<f64>,
    #[serde(default)]
    pub min_height: Option<f64>,
}

/// `plugin.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_entry")]
    pub entry: String,
    #[serde(default)]
    pub window: Option<WindowSize>,
    #[serde(default)]
    pub license: Option<String>,
}

fn default_entry() -> String {
    "index.html".into()
}

/// A plugin as the Plugins screen shows it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PluginInfo {
    #[serde(flatten)]
    pub manifest: Manifest,
    /// The installed version, when installed.
    pub installed: Option<String>,
    /// Ships with Commonshell (can be reinstalled from the catalog).
    pub in_catalog: bool,
    /// The catalog has a newer version than the one installed.
    pub update: bool,
}

/// Plugin ids are folder names and URL segments: lowercase letters, digits and dashes.
pub fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !id.starts_with('-')
        && !id.ends_with('-')
}

fn check_manifest(m: &Manifest) -> Result<()> {
    if !valid_id(&m.id) {
        bail!("plugin id {:?} must be lowercase letters, digits and dashes", m.id);
    }
    if m.name.trim().is_empty() {
        bail!("plugin {} has no name", m.id);
    }
    if safe_relative(&m.entry).is_none() {
        bail!("plugin {}: entry {:?} must be a file inside the plugin", m.id, m.entry);
    }
    Ok(())
}

pub fn plugins_dir() -> Result<PathBuf> {
    Ok(crate::config::data_dir()?.join("plugins"))
}

pub fn plugin_data_dir(id: &str) -> Result<PathBuf> {
    if !valid_id(id) {
        bail!("bad plugin id {id:?}");
    }
    Ok(crate::config::data_dir()?.join("plugin-data").join(id))
}

/// `rel` as a path that stays inside its base: no `..`, no root, no drive.
pub fn safe_relative(rel: &str) -> Option<PathBuf> {
    let p = Path::new(rel);
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::Normal(s) => out.push(s),
            Component::CurDir => {}
            _ => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

/// A file under `base` named by an untrusted relative path, or `None` when
/// the path would leave `base` (including through a symlink).
pub fn resolve_inside(base: &Path, rel: &str) -> Option<PathBuf> {
    let rel = if rel.is_empty() { PathBuf::new() } else { safe_relative(rel)? };
    let path = base.join(rel);
    // Whatever part exists must still be inside base once links are followed.
    let base_real = base.canonicalize().ok()?;
    let mut probe = path.as_path();
    loop {
        if let Ok(real) = probe.canonicalize() {
            return real.starts_with(&base_real).then_some(path);
        }
        probe = probe.parent()?;
    }
}

/// The catalog's manifests.
pub fn catalog() -> Vec<Manifest> {
    CATALOG_FILES
        .iter()
        .filter(|(p, _)| p.ends_with("/plugin.json") && p.matches('/').count() == 1)
        .filter_map(|(_, bytes)| serde_json::from_slice::<Manifest>(bytes).ok())
        .collect()
}

fn read_manifest(dir: &Path) -> Result<Manifest> {
    let text = std::fs::read(dir.join("plugin.json")).with_context(|| format!("no plugin.json in {}", dir.display()))?;
    let m: Manifest = serde_json::from_slice(&text).with_context(|| format!("{}/plugin.json is not valid", dir.display()))?;
    check_manifest(&m)?;
    Ok(m)
}

/// Installed plugins, by id.
pub fn installed() -> Result<Vec<Manifest>> {
    installed_in(&plugins_dir()?)
}

fn installed_in(dir: &Path) -> Result<Vec<Manifest>> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else { return Ok(out) };
    for e in entries.flatten() {
        if let Ok(m) = read_manifest(&e.path()) {
            if e.file_name().to_str() == Some(m.id.as_str()) {
                out.push(m);
            }
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(out)
}

/// The catalog and what's installed, merged.
pub fn list() -> Result<Vec<PluginInfo>> {
    let installed = installed()?;
    let catalog = catalog();
    let mut out: Vec<PluginInfo> = catalog
        .iter()
        .map(|c| {
            let inst = installed.iter().find(|i| i.id == c.id);
            PluginInfo {
                manifest: inst.cloned().unwrap_or_else(|| c.clone()),
                installed: inst.map(|i| i.version.clone()),
                in_catalog: true,
                update: inst.is_some_and(|i| newer(&c.version, &i.version)),
            }
        })
        .collect();
    for i in installed.into_iter().filter(|i| !catalog.iter().any(|c| c.id == i.id)) {
        out.push(PluginInfo { installed: Some(i.version.clone()), manifest: i, in_catalog: false, update: false });
    }
    Ok(out)
}

/// `a` is a later dotted version than `b`.
fn newer(a: &str, b: &str) -> bool {
    let parse = |v: &str| v.split('.').map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    parse(a) > parse(b)
}

/// Install a catalog plugin by id, or a plugin from a folder on disk.
/// Replaces an installed copy of the same id; its saved data is kept.
pub fn install(source: &str) -> Result<Manifest> {
    install_into(&plugins_dir()?, source)
}

fn install_into(root: &Path, source: &str) -> Result<Manifest> {
    std::fs::create_dir_all(root)?;
    let dir = Path::new(source);
    let (manifest, files): (Manifest, Vec<(PathBuf, Vec<u8>)>) = if valid_id(source) && !dir.exists() {
        let prefix = format!("{source}/");
        let files: Vec<_> = CATALOG_FILES
            .iter()
            .filter_map(|(p, b)| p.strip_prefix(&prefix).map(|rel| (PathBuf::from(rel), b.to_vec())))
            .collect();
        let m = catalog().into_iter().find(|m| m.id == source).with_context(|| {
            let ids: Vec<_> = catalog().into_iter().map(|m| m.id).collect();
            format!("no plugin {source:?} in the catalog (it has: {})", ids.join(", "))
        })?;
        (m, files)
    } else {
        let m = read_manifest(dir)?;
        let mut files = Vec::new();
        collect(dir, dir, &mut files)?;
        (m, files)
    };
    if !files.iter().any(|(p, _)| p == Path::new(&manifest.entry)) {
        bail!("plugin {}: its entry {} is missing", manifest.id, manifest.entry);
    }
    // Write next to the target, then swap, so a failed install leaves the old copy.
    let target = root.join(&manifest.id);
    let staging = root.join(format!(".{}.installing", manifest.id));
    let _ = std::fs::remove_dir_all(&staging);
    for (rel, bytes) in &files {
        let p = staging.join(rel);
        std::fs::create_dir_all(p.parent().unwrap())?;
        std::fs::write(&p, bytes).with_context(|| format!("write {}", p.display()))?;
    }
    let old = root.join(format!(".{}.old", manifest.id));
    let _ = std::fs::remove_dir_all(&old);
    if target.exists() {
        std::fs::rename(&target, &old)?;
    }
    if let Err(e) = std::fs::rename(&staging, &target) {
        let _ = std::fs::rename(&old, &target);
        return Err(e).context("install the plugin");
    }
    let _ = std::fs::remove_dir_all(&old);
    Ok(manifest)
}

/// Files of a plugin folder, skipping hidden files and links.
/// A fingerprint of a plugin folder's files (paths, sizes, modified times), the
/// way `collect` sees them: it changes when a file is saved, added or removed.
/// Hot reload compares it: the app for installed plugins, `cs plugin dev` for a source folder.
pub fn fingerprint(dir: &Path) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    fn walk(base: &Path, dir: &Path, out: &mut Vec<(PathBuf, u64, u128)>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let name = e.file_name();
            if name.to_string_lossy().starts_with('.') || name == "node_modules" || out.len() > 5000 {
                continue;
            }
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                walk(base, &e.path(), out);
            } else if ft.is_file() && let Ok(m) = e.metadata() {
                let at = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
                out.push((e.path().strip_prefix(base).unwrap_or(&e.path()).to_path_buf(), m.len(), at));
            }
        }
    }
    if !dir.is_dir() {
        return None;
    }
    let mut files = Vec::new();
    walk(dir, dir, &mut files);
    files.sort();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    files.hash(&mut h);
    Some(h.finish())
}

fn collect(base: &Path, dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) -> Result<()> {
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let name = e.file_name();
        if name.to_string_lossy().starts_with('.') || name == "node_modules" {
            continue;
        }
        let ft = e.file_type()?;
        if ft.is_dir() {
            collect(base, &e.path(), out)?;
        } else if ft.is_file() {
            let rel = e.path().strip_prefix(base)?.to_path_buf();
            out.push((rel, std::fs::read(e.path())?));
            if out.len() > 5000 {
                bail!("{} has too many files for a plugin", base.display());
            }
        }
    }
    Ok(())
}

/// Uninstall a plugin. Its saved data stays in `plugin-data/<id>` unless `purge_data`.
pub fn remove(id: &str, purge_data: bool) -> Result<()> {
    if !valid_id(id) {
        bail!("bad plugin id {id:?}");
    }
    let dir = plugins_dir()?.join(id);
    if !dir.join("plugin.json").exists() {
        bail!("plugin {id} isn't installed");
    }
    std::fs::remove_dir_all(&dir)?;
    if purge_data {
        let _ = std::fs::remove_dir_all(plugin_data_dir(id)?);
    }
    Ok(())
}

/// An installed plugin's folder and manifest.
pub fn get(id: &str) -> Result<(PathBuf, Manifest)> {
    if !valid_id(id) {
        bail!("bad plugin id {id:?}");
    }
    let dir = plugins_dir()?.join(id);
    let m = read_manifest(&dir).with_context(|| format!("plugin {id} isn't installed"))?;
    Ok((dir, m))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids() {
        assert!(valid_id("commonshell-video-editor"));
        for bad in ["", "-a", "a-", "A", "a/b", "..", "a.b", "a b"] {
            assert!(!valid_id(bad), "{bad}");
        }
    }

    #[test]
    fn relative_paths_stay_inside() {
        assert_eq!(safe_relative("a/b.txt"), Some(PathBuf::from("a/b.txt")));
        assert_eq!(safe_relative("./a"), Some(PathBuf::from("a")));
        for bad in ["../a", "a/../../b", "/etc/passwd", "", "a/.."] {
            assert_eq!(safe_relative(bad), None, "{bad}");
        }
    }

    #[test]
    fn resolve_refuses_symlink_escape() {
        let t = tempfile::tempdir().unwrap();
        let base = t.path().join("base");
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(t.path().join("secret"), "x").unwrap();
        assert!(resolve_inside(&base, "new/file.txt").is_some());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(t.path(), base.join("link")).unwrap();
            assert!(resolve_inside(&base, "link/secret").is_none());
        }
    }

    #[test]
    fn catalog_is_complete() {
        let c = catalog();
        let ve = c.iter().find(|m| m.id == "commonshell-video-editor").expect("video editor in catalog");
        check_manifest(ve).unwrap();
        // Every file the plugin folder has is embedded (catches a forgotten new file).
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins").join(&ve.id);
        let mut on_disk = Vec::new();
        collect(&root, &root, &mut on_disk).unwrap();
        for (rel, _) in on_disk {
            let key = format!("{}/{}", ve.id, rel.to_string_lossy().replace('\\', "/"));
            assert!(CATALOG_FILES.iter().any(|(p, _)| *p == key), "add {key} to CATALOG_FILES");
        }
    }

    #[test]
    fn fingerprint_changes_on_save_add_and_remove() {
        let dir = std::env::temp_dir().join(format!("cs-fp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("js")).unwrap();
        std::fs::write(dir.join("index.html"), "a").unwrap();
        let a = fingerprint(&dir).unwrap();
        assert_eq!(fingerprint(&dir), Some(a), "stable while nothing changes");
        std::fs::write(dir.join("js/app.js"), "x").unwrap();
        let b = fingerprint(&dir).unwrap();
        assert_ne!(a, b, "a new file");
        std::fs::write(dir.join("js/app.js"), "xy").unwrap();
        let c = fingerprint(&dir).unwrap();
        assert_ne!(b, c, "a saved file");
        std::fs::write(dir.join(".DS_Store"), "junk").unwrap();
        assert_eq!(fingerprint(&dir), Some(c), "hidden files don't count");
        std::fs::remove_file(dir.join("js/app.js")).unwrap();
        assert_ne!(fingerprint(&dir), Some(c), "a removed file");
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(fingerprint(&dir), None);
    }

    #[test]
    fn install_replace_and_folder() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("plugins");
        let m = install_into(&root, "commonshell-video-editor").unwrap();
        assert_eq!(m.name, "Video Editor");
        assert!(root.join("commonshell-video-editor/vendor/mediabunny.min.mjs").exists());
        install_into(&root, "commonshell-video-editor").unwrap(); // reinstall over it
        assert_eq!(installed_in(&root).unwrap().len(), 1);

        let src = t.path().join("mine");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("plugin.json"), r#"{"id":"my-tool","name":"My tool","version":"1.0.0"}"#).unwrap();
        assert!(install_into(&root, src.to_str().unwrap()).is_err(), "entry missing");
        std::fs::write(src.join("index.html"), "<p>hi</p>").unwrap();
        install_into(&root, src.to_str().unwrap()).unwrap();
        assert_eq!(installed_in(&root).unwrap().len(), 2);
        assert!(install_into(&root, "no-such-plugin").is_err());
    }

    #[test]
    fn versions() {
        assert!(newer("0.2.0", "0.1.9"));
        assert!(newer("1.10.0", "1.9.0"));
        assert!(!newer("1.0.0", "1.0.0"));
    }
}
