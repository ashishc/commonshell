//! Game Studio: the games in `~/Games` (one folder each, holding a `game.toml`
//! that the `gs` tool checks and the Unreal plugin builds from).
//!
//! A game is named by its folder name, never a path, so a caller (the desktop
//! or a paired phone) can only read and change `game.toml` files directly
//! inside the Studio folder. What changed is kept in the game's `.gs` folder:
//! `changes.jsonl` (every change, by you or the agent), `last.json` (the spec
//! at the last read, to spot the agent's edits) and `seen.json` (the spec as
//! you last saw it; fields that differ are marked "changed by the agent").

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde_json::{Map, Value, json};

/// The calls this module answers (all of them a phone may make too).
pub const CALLS: &[&str] = &["studio_games", "studio_game", "studio_set", "studio_seen", "studio_new"];

const TEMPLATES: &[&str] = &["shooter", "city", "island"];

/// Answers a Studio call, or `None` when `name` isn't one.
pub async fn dispatch(name: &str, args: &Value) -> Option<Result<Value>> {
    if !CALLS.contains(&name) {
        return None;
    }
    let empty = Map::new();
    let a = args.as_object().unwrap_or(&empty);
    Some(run(&root(), name, a).await)
}

async fn run(root: &Path, name: &str, a: &Map<String, Value>) -> Result<Value> {
    match name {
        "studio_games" => games(root),
        "studio_game" => game(root, &game_dir(root, a)?).await,
        "studio_set" => {
            let dir = game_dir(root, a)?;
            let path = a.get("path").and_then(Value::as_array).context("missing `path`")?.clone();
            let value = a.get("value").context("missing `value`")?.clone();
            set(&dir, &path, &value)?;
            game(root, &dir).await
        }
        "studio_seen" => {
            let dir = game_dir(root, a)?;
            write_json(&dir.join(".gs/seen.json"), &spec(&dir)?)?;
            game(root, &dir).await
        }
        "studio_new" => {
            let id = a.get("name").and_then(Value::as_str).context("missing `name`")?.trim().to_string();
            let template = a.get("template").and_then(Value::as_str).unwrap_or("shooter");
            if !TEMPLATES.contains(&template) {
                bail!("there is no `{template}` starting point");
            }
            check_id(&id)?;
            let dir = root.join(&id);
            if dir.exists() {
                bail!("there is already a game called {id}");
            }
            std::fs::create_dir_all(root).with_context(|| format!("can't make {}", root.display()))?;
            let out = gs(&["new", &dir.to_string_lossy(), template]).await?;
            if !out.0 {
                bail!("{}", out.1);
            }
            // The template's own name ("Arena") becomes the one you typed; not a change to log.
            set(&dir, &[json!("name")], &json!(id))?;
            std::fs::remove_file(dir.join(".gs/changes.jsonl")).ok();
            game(root, &dir).await
        }
        _ => unreachable!(),
    }
}

/// `$CS_STUDIO_ROOT`, else `~/Games`.
pub fn root() -> PathBuf {
    if let Some(r) = std::env::var_os("CS_STUDIO_ROOT") {
        return PathBuf::from(r);
    }
    std::env::home_dir().unwrap_or_default().join("Games")
}

/// A folder name: one plain path part, no hidden folders.
fn check_id(id: &str) -> Result<()> {
    let ok = !id.is_empty()
        && id.len() <= 64
        && !id.starts_with('.')
        && id.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.'));
    if !ok {
        bail!("a game's name can use letters, numbers, spaces, - and _");
    }
    Ok(())
}

fn game_dir(root: &Path, a: &Map<String, Value>) -> Result<PathBuf> {
    let id = a.get("id").and_then(Value::as_str).context("missing `id`")?;
    check_id(id)?;
    let dir = root.join(id);
    if !dir.join("game.toml").is_file() {
        bail!("there is no game called {id}");
    }
    Ok(dir)
}

fn games(root: &Path) -> Result<Value> {
    let mut list = Vec::new();
    if let Ok(entries) = std::fs::read_dir(root) {
        for e in entries.flatten() {
            let file = e.path().join("game.toml");
            let Some(id) = e.file_name().to_str().map(str::to_string) else { continue };
            if id.starts_with('.') || !file.is_file() {
                continue;
            }
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            let name = text
                .parse::<toml::Table>()
                .ok()
                .and_then(|t| t.get("name").and_then(|v| v.as_str().map(str::to_string)))
                .unwrap_or_else(|| id.clone());
            let changed = std::fs::metadata(&file)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            list.push(json!({"id": id, "name": name, "about": about(&text), "changed": changed}));
        }
    }
    list.sort_by(|a, b| b["changed"].as_u64().cmp(&a["changed"].as_u64()));
    Ok(json!({"root": root.to_string_lossy(), "games": list}))
}

/// The first comment line of a template ("Arena shooter: a walled square…").
fn about(text: &str) -> String {
    text.lines()
        .next()
        .and_then(|l| l.strip_prefix('#'))
        .map(|l| l.trim().to_string())
        .unwrap_or_default()
}

fn spec(dir: &Path) -> Result<Value> {
    let text = std::fs::read_to_string(dir.join("game.toml"))?;
    let table: toml::Table = text.parse().context("game.toml isn't valid TOML")?;
    Ok(serde_json::to_value(table)?)
}

async fn game(root: &Path, dir: &Path) -> Result<Value> {
    let text = std::fs::read_to_string(dir.join("game.toml"))?;
    let id = dir.strip_prefix(root).unwrap_or(dir).to_string_lossy().to_string();
    let gs_dir = dir.join(".gs");
    let (spec, parse_error) = match spec(dir) {
        Ok(s) => (s, None),
        Err(e) => (Value::Null, Some(format!("{e:#}"))),
    };
    if !spec.is_null() {
        // Whatever changed since the last read was done by someone else: the agent.
        let last = read_json(&gs_dir.join("last.json"));
        if let Some(last) = &last {
            let now = chrono::Utc::now().to_rfc3339();
            for (path, from, to) in diff(last, &spec) {
                log(dir, &json!({"at": now, "by": "agent", "path": path, "from": from, "to": to}))?;
            }
        }
        if last.as_ref() != Some(&spec) {
            write_json(&gs_dir.join("last.json"), &spec)?;
        }
        if read_json(&gs_dir.join("seen.json")).is_none() {
            write_json(&gs_dir.join("seen.json"), &spec)?;
        }
    }
    let seen = read_json(&gs_dir.join("seen.json")).unwrap_or(Value::Null);
    let marks: Vec<Value> = if spec.is_null() {
        Vec::new()
    } else {
        diff(&seen, &spec).into_iter().map(|(p, from, _)| json!({"path": p, "was": from})).collect()
    };
    let check = match &parse_error {
        Some(e) => json!({"ok": false, "message": e}),
        None => match gs(&["check", &dir.to_string_lossy()]).await {
            Ok((ok, message)) => json!({"ok": ok, "message": message}),
            Err(e) => json!({"ok": null, "message": format!("{e:#}")}),
        },
    };
    Ok(json!({
        "id": id,
        "dir": dir.to_string_lossy(),
        "name": spec.get("name").cloned().unwrap_or(json!(id)),
        "about": about(&text),
        "spec": spec,
        "check": check,
        "marks": marks,
        "changes": changes(dir),
        "unreal": unreal(dir),
    }))
}

/// Whether an Unreal project sits in the game's folder (the live view needs the editor).
fn unreal(dir: &Path) -> Value {
    let project = std::fs::read_dir(dir).ok().and_then(|it| {
        it.flatten().find(|e| e.path().extension().is_some_and(|x| x == "uproject")).map(|e| e.file_name())
    });
    json!({"project": project.map(|p| p.to_string_lossy().to_string())})
}

fn changes(dir: &Path) -> Vec<Value> {
    let text = std::fs::read_to_string(dir.join(".gs/changes.jsonl")).unwrap_or_default();
    let mut all: Vec<Value> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    all.reverse();
    all.truncate(50);
    all
}

fn log(dir: &Path, entry: &Value) -> Result<()> {
    use std::io::Write;
    std::fs::create_dir_all(dir.join(".gs"))?;
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(dir.join(".gs/changes.jsonl"))?;
    writeln!(f, "{entry}")?;
    Ok(())
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

fn write_json(path: &Path, v: &Value) -> Result<()> {
    std::fs::create_dir_all(path.parent().unwrap())?;
    std::fs::write(path, serde_json::to_string(v)?)?;
    Ok(())
}

/// The leaves that differ, as (path, before, after). Lists of plain values are
/// one leaf ("size was [60, 60]"); lists of tables (boxes, weapons) are compared item by item.
fn diff(a: &Value, b: &Value) -> Vec<(Vec<Value>, Value, Value)> {
    let mut out = Vec::new();
    walk(a, b, &mut Vec::new(), &mut out);
    out
}

fn walk(a: &Value, b: &Value, path: &mut Vec<Value>, out: &mut Vec<(Vec<Value>, Value, Value)>) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            let mut keys: Vec<&String> = x.keys().chain(y.keys()).collect();
            keys.sort();
            keys.dedup();
            for k in keys {
                path.push(json!(k));
                walk(x.get(k).unwrap_or(&Value::Null), y.get(k).unwrap_or(&Value::Null), path, out);
                path.pop();
            }
        }
        (Value::Array(x), Value::Array(y)) if x.iter().chain(y).any(Value::is_object) => {
            for i in 0..x.len().max(y.len()) {
                path.push(json!(i));
                walk(x.get(i).unwrap_or(&Value::Null), y.get(i).unwrap_or(&Value::Null), path, out);
                path.pop();
            }
        }
        _ if a != b => out.push((path.clone(), a.clone(), b.clone())),
        _ => {}
    }
}

/// Sets one field in `game.toml`, keeping its comments and layout, and records it as yours.
fn set(dir: &Path, path: &[Value], value: &Value) -> Result<()> {
    let file = dir.join("game.toml");
    let mut doc: toml_edit::DocumentMut =
        std::fs::read_to_string(&file)?.parse().context("game.toml isn't valid TOML")?;
    let before = spec(dir)?;
    let slot = field(doc.as_table_mut(), path)?;
    let mut new = to_toml(value)?;
    // 3 into a field that held 3.0 stays a decimal (`speed = 3.0`).
    if let (Some(n), Some(_)) = (new.as_integer(), slot.as_float()) {
        new = (n as f64).into();
    }
    // Keep the line's spacing and trailing comment (`count = 9 # how many`).
    if let Some(old) = slot.as_value() {
        *new.decor_mut() = old.decor().clone();
    }
    *slot = toml_edit::value(new);
    // Check it still reads before saving, so a bad value never reaches the file.
    let text = doc.to_string();
    text.parse::<toml::Table>().context("that value would break game.toml")?;
    std::fs::write(&file, text)?;
    let after = spec(dir)?;
    // Yours: neither an agent change (last) nor a field to mark (seen).
    write_json(&dir.join(".gs/last.json"), &after)?;
    let gs_dir = dir.join(".gs");
    let mut seen = read_json(&gs_dir.join("seen.json")).unwrap_or_else(|| before.clone());
    if let (Some(slot), Some(new)) = (pointer_mut(&mut seen, path), pointer(&after, path)) {
        *slot = new.clone();
    }
    write_json(&gs_dir.join("seen.json"), &seen)?;
    let from = pointer(&before, path).cloned().unwrap_or(Value::Null);
    if from != *value {
        log(dir, &json!({"at": chrono::Utc::now().to_rfc3339(), "by": "you", "path": path, "from": from, "to": value}))?;
    }
    Ok(())
}

/// The item at `path` (keys, and indexes into lists of tables such as `weapon`).
fn field<'a>(t: &'a mut dyn toml_edit::TableLike, path: &[Value]) -> Result<&'a mut toml_edit::Item> {
    let key = path.first().and_then(Value::as_str).context("bad `path`")?;
    let rest = &path[1..];
    if rest.is_empty() {
        if t.get(key).is_none() {
            t.insert(key, toml_edit::Item::None);
        }
        return Ok(t.get_mut(key).unwrap());
    }
    let item = t.get_mut(key).with_context(|| format!("there is no `{key}`"))?;
    match &rest[0] {
        Value::Number(n) => {
            let i = n.as_u64().context("bad index")? as usize;
            let toml_edit::Item::ArrayOfTables(list) = item else { bail!("`{key}` isn't a list of tables") };
            let table = list.get_mut(i).with_context(|| format!("there is no {key} {}", i + 1))?;
            field(table, &rest[1..])
        }
        _ => field(item.as_table_like_mut().with_context(|| format!("`{key}` isn't a table"))?, rest),
    }
}

fn to_toml(v: &Value) -> Result<toml_edit::Value> {
    Ok(match v {
        Value::Bool(b) => (*b).into(),
        Value::Number(n) if n.is_i64() => n.as_i64().unwrap().into(),
        Value::Number(n) => n.as_f64().context("bad number")?.into(),
        Value::String(s) => s.as_str().into(),
        Value::Array(items) => {
            let mut a = toml_edit::Array::new();
            for i in items {
                a.push(to_toml(i)?);
            }
            toml_edit::Value::Array(a)
        }
        _ => bail!("a setting can be a number, yes/no, text or a list"),
    })
}

fn pointer<'a>(v: &'a Value, path: &[Value]) -> Option<&'a Value> {
    path.iter().try_fold(v, |v, step| match step {
        Value::String(k) => v.get(k),
        Value::Number(n) => v.get(n.as_u64()? as usize),
        _ => None,
    })
}

fn pointer_mut<'a>(v: &'a mut Value, path: &[Value]) -> Option<&'a mut Value> {
    let mut v = v;
    for (i, step) in path.iter().enumerate() {
        v = match step {
            Value::String(k) => {
                let o = v.as_object_mut()?;
                if i == path.len() - 1 && !o.contains_key(k) {
                    o.insert(k.clone(), Value::Null);
                }
                o.get_mut(k)?
            }
            Value::Number(n) => v.get_mut(n.as_u64()? as usize)?,
            _ => return None,
        };
    }
    Some(v)
}

/// Runs `gs` (`$GS_BIN`, else on PATH, else a game-studio checkout's build) and
/// returns whether it succeeded and what it printed.
async fn gs(args: &[&str]) -> Result<(bool, String)> {
    let bin = gs_bin().context("`gs` isn't installed: build it in game-studio with `cargo build --release -p gs-cli`")?;
    let out = tokio::process::Command::new(&bin)
        .args(args)
        .output()
        .await
        .with_context(|| format!("can't run {}", bin.display()))?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    Ok((out.status.success(), text.trim().to_string()))
}

fn gs_bin() -> Option<PathBuf> {
    if let Some(b) = std::env::var_os("GS_BIN") {
        return Some(PathBuf::from(b));
    }
    let on_path = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|d| d.join("gs"))
        .find(|f| f.is_file());
    let home = std::env::home_dir().unwrap_or_default();
    on_path.or_else(|| {
        ["release", "debug"].iter().map(|k| home.join("game-studio/target").join(k).join("gs")).find(|f| f.is_file())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAME: &str = "# Arena shooter: walls and cover.\nname = \"Arena\"\n\n[enemies]\ncount = 6 # how many\nspeed = 3.0\n\n[[weapon]]\nname = \"Rifle\"\ndamage = 25\n\n[[weapon]]\nname = \"Pistol\"\ndamage = 35\n";

    fn setup() -> (tempfile::TempDir, PathBuf) {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("Arena");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("game.toml"), GAME).unwrap();
        (root, dir)
    }

    fn args(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[tokio::test]
    async fn lists_games_and_refuses_paths_outside_the_folder() {
        let (root, _) = setup();
        let list = run(root.path(), "studio_games", &args(json!({}))).await.unwrap();
        assert_eq!(list["games"][0]["id"], "Arena");
        assert_eq!(list["games"][0]["about"], "Arena shooter: walls and cover.");
        for bad in ["../Arena", "/etc", ".gs", "a/b"] {
            assert!(run(root.path(), "studio_game", &args(json!({"id": bad}))).await.is_err(), "{bad}");
        }
    }

    #[tokio::test]
    async fn your_edit_keeps_comments_and_is_not_marked() {
        let (root, dir) = setup();
        run(root.path(), "studio_game", &args(json!({"id": "Arena"}))).await.unwrap();
        let g = run(root.path(), "studio_set", &args(json!({"id": "Arena", "path": ["weapon", 1, "damage"], "value": 40})))
            .await
            .unwrap();
        let text = std::fs::read_to_string(dir.join("game.toml")).unwrap();
        assert!(text.contains("count = 6 # how many"), "{text}");
        assert_eq!(g["spec"]["weapon"][1]["damage"], 40);
        assert_eq!(g["marks"], json!([]));
        assert_eq!(g["changes"][0]["by"], "you");
        assert_eq!(g["changes"][0]["from"], 35);
        run(root.path(), "studio_set", &args(json!({"id": "Arena", "path": ["enemies", "speed"], "value": 4}))).await.unwrap();
        run(root.path(), "studio_set", &args(json!({"id": "Arena", "path": ["enemies", "count"], "value": 9}))).await.unwrap();
        let text = std::fs::read_to_string(dir.join("game.toml")).unwrap();
        assert!(text.contains("speed = 4.0"), "{text}");
        assert!(text.contains("count = 9 # how many"), "{text}");
    }

    #[tokio::test]
    async fn the_agents_edit_is_logged_and_marked_until_seen() {
        let (root, dir) = setup();
        run(root.path(), "studio_game", &args(json!({"id": "Arena"}))).await.unwrap();
        std::fs::write(dir.join("game.toml"), GAME.replace("speed = 3.0", "speed = 5.0")).unwrap();
        let g = run(root.path(), "studio_game", &args(json!({"id": "Arena"}))).await.unwrap();
        assert_eq!(g["marks"], json!([{"path": ["enemies", "speed"], "was": 3.0}]));
        assert_eq!(g["changes"][0]["by"], "agent");
        // Reading again doesn't log it twice.
        let g = run(root.path(), "studio_game", &args(json!({"id": "Arena"}))).await.unwrap();
        assert_eq!(g["changes"].as_array().unwrap().len(), 1);
        let g = run(root.path(), "studio_seen", &args(json!({"id": "Arena"}))).await.unwrap();
        assert_eq!(g["marks"], json!([]));
    }

    #[tokio::test]
    async fn a_value_that_breaks_the_file_is_refused() {
        let (root, dir) = setup();
        assert!(run(root.path(), "studio_set", &args(json!({"id": "Arena", "path": ["weapon", 5, "damage"], "value": 1})))
            .await
            .is_err());
        assert!(run(root.path(), "studio_set", &args(json!({"id": "Arena", "path": ["name"], "value": {"x": 1}})))
            .await
            .is_err());
        assert_eq!(std::fs::read_to_string(dir.join("game.toml")).unwrap(), GAME);
    }
}
