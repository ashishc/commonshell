//! CSPA in the app: `cs_assistant` decides what happens next; this runs its
//! workers as sessions, tells the person, asks the small model, and answers
//! the window, the paired phone and the workers' own calls.
//!
//! An approval comes only through [`assistant`] (this window) or [`remote`]
//! (a paired phone). The socket workers can reach ([`from_worker`]) has no
//! call for it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use chrono::{Datelike, Local, Timelike};
use cs_assistant::chat::Brain;
use cs_assistant::engine::{Assistant, Env, Note, Seen, Started, Voice, Work, Workers};
use cs_assistant::store::{Project, Store};
use cs_session::{Manager, SessionInfo, Status, titles, worktree};
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter};

use crate::notify::Notifier;

const TICK: Duration = Duration::from_secs(3);
const BRAIN_WAIT: Duration = Duration::from_secs(60);
/// A worker that keeps ending is started again this often, then it's reported.
const WAKES: usize = 3;
const WAKES_IN: Duration = Duration::from_secs(600);

/// The app's CSPA, as the window, the phone and the socket use it.
pub struct Desk {
    assistant: Assistant,
    app: AppHandle,
    manager: Manager,
}

/// Open the records and start the loop. `Err` when the file can't be opened.
pub fn init(app: &AppHandle, manager: &Manager) -> Result<Arc<Desk>> {
    let store = Store::open(&cs_core::config::data_dir()?.join("assistant.db"))?;
    let assistant = Assistant::new(
        store,
        Box::new(Sessions { manager: manager.clone(), wakes: Mutex::default(), trees: worktree::root()? }),
        Box::new(Teller(app.clone())),
    );
    let desk = Arc::new(Desk { assistant, app: app.clone(), manager: manager.clone() });
    let me = desk.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(TICK);
            me.assistant.tick(&me.env());
        }
    });
    Ok(desk)
}

impl Desk {
    fn env(&self) -> Env {
        let now = Local::now();
        Env { now: now.timestamp(), hour: now.hour(), day: i64::from(now.num_days_from_ce()), at_mac: focused(&self.app) }
    }

    /// One call from the window or the phone.
    fn call(&self, name: &str, args: &Value) -> Result<Value> {
        if name != "say" {
            return self.assistant.api(name, args, &self.env());
        }
        let text = args["text"].as_str().unwrap_or_default();
        let brain = Haiku { manager: self.manager.clone(), known: self.assistant.store().projects()?.into_iter().map(|p| p.folder).collect() };
        self.assistant.say(text, args["project"].as_str(), args["card"].as_str(), &brain, &self.env())
    }

    /// `cs gate` and `project_report`, over the app's socket. Anything a
    /// worker runs can send these, so neither takes its word for what it is.
    pub fn from_worker(&self, event: &Value) -> Result<Value> {
        let session = event["session"].as_str().unwrap_or_default();
        let info = self.manager.list().into_iter().find(|s| s.id == session && s.gated);
        let info = info.context("this session isn't one of CSPA's workers")?;
        let now = Local::now().timestamp();
        match event["type"].as_str() {
            Some("gate") => {
                let home = std::env::home_dir().context("no home folder")?;
                self.assistant.gate_call(session, &info.cwd, event, &home.to_string_lossy(), &cs_assistant::gate::Git, now)?;
                Ok(Value::Null)
            }
            Some("project_report") => Ok(self.assistant.report(session, &event["report"], now)?.into()),
            _ => bail!("unknown worker call"),
        }
    }
}

fn focused(app: &AppHandle) -> bool {
    tauri::Manager::get_webview_window(app, "main").and_then(|w| w.is_focused().ok()).unwrap_or(false)
}

/// Workers are Commonshell agent sessions behind the gate, in a git worktree.
struct Sessions {
    manager: Manager,
    wakes: Mutex<HashMap<String, Vec<Instant>>>,
    trees: PathBuf,
}

fn seen(info: &SessionInfo, limit: Option<Option<i64>>) -> Seen {
    let work = match info.status {
        Status::Starting => Work::Starting,
        Status::Ready => Work::Ready,
        Status::Busy => Work::Busy,
        Status::Waiting => Work::Asking,
        Status::Stopped | Status::Exited => Work::Stopped,
    };
    Seen { work, limit }
}

/// Where the project's work happens: (folder, branch). Its worktree, made the
/// first time and brought back if it went missing; the folder itself when it
/// isn't a git repository.
fn work_place(trees: &Path, p: &Project) -> Result<(String, String)> {
    if !p.work_dir.is_empty() {
        if !Path::new(&p.work_dir).is_dir() {
            if p.branch.is_empty() {
                bail!("{} is gone", p.work_dir);
            }
            let wt = worktree::Worktree { repo: p.folder.clone(), path: p.work_dir.clone(), branch: p.branch.clone(), base: String::new() };
            worktree::restore(&wt)?;
        }
        return Ok((p.work_dir.clone(), p.branch.clone()));
    }
    let folder = Path::new(&p.folder);
    if !folder.is_dir() {
        bail!("{} is gone", p.folder);
    }
    if !folder.ancestors().any(|d| d.join(".git").exists()) {
        return Ok((p.folder.clone(), String::new()));
    }
    let wt = worktree::create_in(trees, folder, &uuid::Uuid::new_v4().to_string())?;
    Ok((wt.path, wt.branch))
}

impl Workers for Sessions {
    fn look(&self, session: &str) -> Option<Seen> {
        let info = self.manager.list().into_iter().find(|s| s.id == session)?;
        Some(seen(&info, self.manager.limit(session).map(|l| l.resets_at)))
    }

    fn start(&self, p: &Project) -> Result<Started> {
        let (work_dir, branch) = work_place(&self.trees, p)?;
        let info = self.manager.create_worker(&work_dir, &p.title)?;
        Ok(Started { session: info.id, work_dir, branch })
    }

    fn wake(&self, session: &str) -> Result<()> {
        {
            let mut wakes = self.wakes.lock().unwrap_or_else(|e| e.into_inner());
            let times = wakes.entry(session.into()).or_default();
            times.retain(|t| t.elapsed() < WAKES_IN);
            if times.len() >= WAKES {
                times.clear();
                bail!("its worker keeps stopping; open its session to see why");
            }
            times.push(Instant::now());
        }
        let exited = self.manager.list().iter().any(|s| s.id == session && s.status == Status::Exited);
        if exited { self.manager.restart(session) } else { self.manager.ensure(session) }
    }

    fn send(&self, session: &str, text: &str) -> Result<()> {
        self.manager.send(session, text)
    }

    fn stop(&self, session: &str) {
        if let Err(e) = self.manager.close(session) {
            eprintln!("cspa: closing {session}: {e:#}");
        }
    }
}

struct Teller(AppHandle);

impl Voice for Teller {
    fn tell(&self, note: Note) {
        if let Some(n) = tauri::Manager::try_state::<Arc<Notifier>>(&self.0) {
            n.assistant(&note);
        }
    }

    fn changed(&self) {
        let _ = self.0.emit("assistant", ());
    }
}

/// The small model that picks the project and writes the brief.
struct Haiku {
    manager: Manager,
    known: Vec<String>,
}

/// Folders worth offering for a new project: no repeats, no worktrees, not home.
fn pick_folders(all: impl Iterator<Item = String>, home: &Path) -> Vec<String> {
    let mut had = HashSet::new();
    all.filter(|f| {
        let p = Path::new(f);
        p != home && p != Path::new("/") && !p.starts_with(home.join(".commonshell")) && p.is_dir() && had.insert(f.clone())
    })
    .take(30)
    .collect()
}

impl Brain for Haiku {
    fn ask(&self, system: &str, prompt: &str) -> Result<String> {
        let claude = cs_session::spawn::claude_bin(&self.manager.settings())?;
        titles::ask_small(&claude, system, prompt, BRAIN_WAIT).context("the small model didn't answer")
    }

    fn folders(&self) -> Vec<String> {
        let open = self.manager.list().into_iter().filter(|s| !s.gated).map(|s| s.worktree.map_or(s.cwd, |w| w.repo));
        let all = self.known.iter().cloned().chain(open).chain(self.manager.recent_folders()).chain(self.manager.settings().default_cwd);
        pick_folders(all, &std::env::home_dir().unwrap_or_default())
    }
}

/// The window's calls: `name` is a call of `Assistant::api`, or `say`.
#[tauri::command]
pub async fn assistant(app: AppHandle, name: String, args: Value) -> Result<Value, String> {
    let desk = desk(&app)?;
    tauri::async_runtime::spawn_blocking(move || desk.call(&name, &args))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

fn desk(app: &AppHandle) -> Result<Arc<Desk>, String> {
    Ok(tauri::Manager::try_state::<Arc<Desk>>(app).ok_or("the assistant is off: its records couldn't be opened")?.inner().clone())
}

/// The same calls from a paired phone.
pub fn remote(app: AppHandle) -> cs_remote::Assistant {
    Arc::new(move |name: &str, args: &Value| {
        let (name, args, app) = (name.to_string(), args.clone(), app.clone());
        Box::pin(async move {
            let desk = desk(&app).map_err(anyhow::Error::msg)?;
            tauri::async_runtime::spawn_blocking(move || desk.call(&name, &args)).await?
        })
    })
}

/// Answer a worker's call from the app's socket.
pub fn from_worker(app: &AppHandle, event: &Value) -> Value {
    let answer = desk(app).map_err(anyhow::Error::msg).and_then(|d| d.from_worker(event));
    match answer {
        Ok(value) => json!({"ok": true, "value": value}),
        Err(e) => json!({"ok": false, "error": format!("{e:#}")}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(folder: &Path) -> Project {
        Store::in_memory().unwrap().add_project("Shop", "Refunds work", "", &folder.to_string_lossy(), 1).unwrap()
    }

    fn git(dir: &Path, args: &[&str]) {
        let ok = std::process::Command::new("git").arg("-C").arg(dir).args(args).output().unwrap().status.success();
        assert!(ok, "git {args:?}");
    }

    #[test]
    fn a_project_works_in_its_own_worktree_and_gets_it_back() {
        let (repo, trees) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let r = repo.path();
        // Not a repository yet: the folder itself.
        assert_eq!(work_place(trees.path(), &project(r)).unwrap(), (r.display().to_string(), String::new()));
        git(r, &["init", "-q", "-b", "main"]);
        git(r, &["-c", "user.name=T", "-c", "user.email=t@example.com", "commit", "-q", "--allow-empty", "-m", "start"]);
        let mut p = project(r);
        (p.work_dir, p.branch) = work_place(trees.path(), &p).unwrap();
        assert!(Path::new(&p.work_dir).starts_with(trees.path()) && p.branch.starts_with("cs/"));
        // The next worker, the checker included, works in the same place.
        std::fs::remove_dir_all(&p.work_dir).unwrap();
        assert_eq!(work_place(trees.path(), &p).unwrap(), (p.work_dir.clone(), p.branch.clone()));
        assert!(Path::new(&p.work_dir).is_dir());
    }

    #[test]
    fn folders_offered_are_real_and_not_ours() {
        let home = tempfile::tempdir().unwrap();
        let at = |s: &str| {
            let d = home.path().join(s);
            std::fs::create_dir_all(&d).unwrap();
            d.display().to_string()
        };
        let (shop, tree) = (at("shop"), at(".commonshell/worktrees/shop/ab"));
        let all = [shop.clone(), tree, home.path().display().to_string(), "/nope".into(), shop.clone()];
        assert_eq!(pick_folders(all.into_iter(), home.path()), [shop]);
    }
}
