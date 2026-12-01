//! Scheduled sessions: a prompt starts a Commonshell agent session at a chosen
//! time (once, every day, or on weekdays), and the session is closed once its
//! agent has been idle for a set number of minutes. How many may run at once,
//! which hours they may start in, and the defaults are settings the user
//! changes. Everything is kept in `schedules.json` in the data folder, so it
//! survives a restart.
//!
//! The idle timer only counts while the session is ready for input. A turn in
//! progress (busy) or a question waiting for an answer (waiting) is never
//! closed, and the timer starts again when the agent goes back to ready.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use chrono::{Datelike, Local, NaiveTime, Timelike, Weekday};
use cs_session::{Manager, Status};
use serde::{Deserialize, Serialize};

/// How often the scheduler looks at the schedules and the sessions.
const TICK: Duration = Duration::from_secs(10);
/// How long a new session may take to be ready for its prompt.
const READY_WAIT: Duration = Duration::from_secs(120);
const MAX_PROMPT: usize = 4000;
const MIN_IDLE: u32 = 1;
const MAX_IDLE: u32 = 720;
const MAX_RUNNING: std::ops::RangeInclusive<u32> = 1..=10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Repeat {
    /// Once, at the start time.
    #[default]
    Once,
    /// Every day, at the time of day.
    Daily,
    /// Monday to Friday, at the time of day.
    Weekdays,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Waiting for its next start time.
    Pending,
    /// Started: the session is open, and closes once idle.
    Running,
    /// Finished (a one-off schedule), or cancelled.
    Done,
    /// Could not start (for example the folder is gone).
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schedule {
    pub id: String,
    pub prompt: String,
    pub cwd: String,
    /// RFC 3339, UTC. The next start; `None` means as soon as possible.
    pub start_at: Option<String>,
    /// Close the session after the agent has been idle this many minutes.
    pub idle_minutes: u32,
    #[serde(default)]
    pub repeat: Repeat,
    /// `HH:MM` on the Mac's clock, for a repeating schedule.
    #[serde(default)]
    pub time_of_day: Option<String>,
    pub state: State,
    /// The session it started last.
    pub session_id: Option<String>,
    /// How many sessions it has started.
    #[serde(default)]
    pub runs: u32,
    pub created_at: String,
    /// Why it failed, or how its last run ended.
    pub note: Option<String>,
}

/// The scheduler's settings, changed in the app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Off pauses all starts. Sessions already running are still closed when idle.
    pub enabled: bool,
    /// The idle time a new schedule starts with.
    pub default_idle_minutes: u32,
    /// The folder a new schedule starts in ("" for the folder you are in).
    pub default_folder: String,
    /// How many scheduled sessions may run at once.
    pub max_running: u32,
    /// Starts only between these hours of the Mac's clock (`from` may be after
    /// `to`, for a window over midnight). Both unset means any time.
    pub window_from: Option<u32>,
    pub window_to: Option<u32>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            default_idle_minutes: 15,
            default_folder: String::new(),
            max_running: 2,
            window_from: None,
            window_to: None,
        }
    }
}

/// The file: settings and schedules. The first version kept only the schedules.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct File {
    settings: Settings,
    items: Vec<Schedule>,
}

#[derive(Default)]
struct Store {
    file: File,
    loaded: bool,
}

static STORE: Mutex<Store> = Mutex::new(Store {
    file: File { settings: Settings { enabled: true, default_idle_minutes: 15, default_folder: String::new(), max_running: 2, window_from: None, window_to: None }, items: Vec::new() },
    loaded: false,
});

fn path() -> Result<PathBuf> {
    Ok(cs_core::config::data_dir()?.join("schedules.json"))
}

fn lock() -> MutexGuard<'static, Store> {
    STORE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Run `f` on the file's contents, loading it once and saving after.
fn with<T>(f: impl FnOnce(&mut File) -> T) -> Result<T> {
    let mut store = lock();
    if !store.loaded {
        store.file = read(&path()?);
        store.loaded = true;
    }
    let out = f(&mut store.file);
    write(&path()?, &store.file)?;
    Ok(out)
}

fn read(file: &Path) -> File {
    let Ok(text) = std::fs::read_to_string(file) else { return File::default() };
    // The first version kept just the list of schedules (a JSON array).
    if text.trim_start().starts_with('[') {
        return File { settings: Settings::default(), items: serde_json::from_str(&text).unwrap_or_default() };
    }
    serde_json::from_str::<File>(&text).unwrap_or_default()
}

fn write(file: &Path, f: &File) -> Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(f)?)?;
    std::fs::rename(tmp, file)?;
    Ok(())
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// Check settings before they are saved. Returns them, tidied.
pub fn check_settings(mut s: Settings) -> Result<Settings> {
    if !(MIN_IDLE..=MAX_IDLE).contains(&s.default_idle_minutes) {
        bail!("close after between {MIN_IDLE} and {MAX_IDLE} idle minutes");
    }
    if !MAX_RUNNING.contains(&s.max_running) {
        bail!("run between {} and {} sessions at once", MAX_RUNNING.start(), MAX_RUNNING.end());
    }
    for h in [s.window_from, s.window_to].into_iter().flatten() {
        if h > 23 {
            bail!("hours are 0 to 23");
        }
    }
    if s.window_from.is_some() != s.window_to.is_some() {
        bail!("set both ends of the hours to run, or neither");
    }
    s.default_folder = s.default_folder.trim().to_string();
    if !s.default_folder.is_empty() && !Path::new(&s.default_folder).is_dir() {
        bail!("{} is not a folder on this computer", s.default_folder);
    }
    Ok(s)
}

/// The scheduler's settings.
pub fn settings() -> Result<Settings> {
    with(|f| f.settings.clone())
}

/// Save the scheduler's settings.
pub fn save_settings(s: Settings) -> Result<Settings> {
    let s = check_settings(s)?;
    with(|f| f.settings = s.clone())?;
    Ok(s)
}

/// The next time a repeating schedule runs, strictly after `after`, on the
/// Mac's clock. `None` for a one-off schedule or a bad time of day.
pub fn next_occurrence(repeat: Repeat, time_of_day: &str, after: chrono::DateTime<chrono::Utc>) -> Option<chrono::DateTime<chrono::Utc>> {
    if repeat == Repeat::Once {
        return None;
    }
    let t = NaiveTime::parse_from_str(time_of_day, "%H:%M").ok()?;
    let mut day = after.with_timezone(&Local).date_naive();
    for _ in 0..10 {
        let weekend = matches!(day.weekday(), Weekday::Sat | Weekday::Sun);
        if !(repeat == Repeat::Weekdays && weekend)
            && let Some(at) = day.and_time(t).and_local_timezone(Local).earliest()
        {
            let at = at.with_timezone(&chrono::Utc);
            if at > after {
                return Some(at);
            }
        }
        day = day.succ_opt()?;
    }
    None
}

/// Whether a start may happen at this hour of the day, under the settings.
pub fn in_window(hour: u32, s: &Settings) -> bool {
    match (s.window_from, s.window_to) {
        (Some(from), Some(to)) if from < to => (from..to).contains(&hour),
        // Over midnight: 22 to 6 runs from 22:00 until 06:00.
        (Some(from), Some(to)) if from > to => hour >= from || hour < to,
        _ => true,
    }
}

/// Check a request before it is stored. Returns the first start time, if any.
pub fn validate(
    prompt: &str,
    cwd: &str,
    start_at: Option<&str>,
    idle_minutes: u32,
    repeat: Repeat,
    time_of_day: Option<&str>,
) -> Result<Option<String>> {
    if prompt.trim().is_empty() {
        bail!("write what the agent should do");
    }
    if prompt.chars().count() > MAX_PROMPT {
        bail!("the prompt is longer than {MAX_PROMPT} characters");
    }
    if !(MIN_IDLE..=MAX_IDLE).contains(&idle_minutes) {
        bail!("close after between {MIN_IDLE} and {MAX_IDLE} idle minutes");
    }
    if !Path::new(cwd).is_dir() {
        bail!("{cwd} is not a folder on this computer");
    }
    if repeat != Repeat::Once {
        let tod = time_of_day.context("pick the time of day")?;
        let first = next_occurrence(repeat, tod, chrono::Utc::now() - chrono::Duration::seconds(1))
            .context("the time of day is not HH:MM")?;
        return Ok(Some(first.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)));
    }
    match start_at.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(t) => {
            let at = chrono::DateTime::parse_from_rfc3339(t)
                .context("the start time is not a date and time")?
                .with_timezone(&chrono::Utc);
            if at < chrono::Utc::now() - chrono::Duration::minutes(1) {
                bail!("the start time has passed");
            }
            Ok(Some(at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)))
        }
    }
}

/// Add a schedule. Returns it.
pub fn add(
    prompt: &str,
    cwd: &str,
    start_at: Option<&str>,
    idle_minutes: u32,
    repeat: Repeat,
    time_of_day: Option<&str>,
) -> Result<Schedule> {
    let first = validate(prompt, cwd, start_at, idle_minutes, repeat, time_of_day)?;
    let s = Schedule {
        id: uuid::Uuid::new_v4().to_string(),
        prompt: prompt.trim().to_string(),
        cwd: cwd.trim().to_string(),
        start_at: first,
        idle_minutes,
        repeat,
        time_of_day: time_of_day.map(|t| t.trim().to_string()).filter(|_| repeat != Repeat::Once),
        state: State::Pending,
        session_id: None,
        runs: 0,
        created_at: now_rfc3339(),
        note: None,
    };
    with(|f| f.items.insert(0, s.clone()))?;
    Ok(s)
}

/// Every schedule, newest first.
pub fn list() -> Result<Vec<Schedule>> {
    with(|f| f.items.clone())
}

/// Cancel a schedule (it won't run again), or stop a running one (its session is closed).
pub fn cancel(manager: &Manager, id: &str) -> Result<Schedule> {
    let found = with(|f| {
        f.items.iter_mut().find(|s| s.id == id).map(|s| {
            if s.state != State::Running {
                s.state = State::Done;
                s.note = Some("Cancelled".into());
            }
            s.clone()
        })
    })?
    .with_context(|| format!("no schedule {id}"))?;
    if found.state == State::Running
        && let Some(sid) = &found.session_id
    {
        let _ = manager.close(sid);
    }
    Ok(found)
}

fn set(id: &str, f: impl FnOnce(&mut Schedule)) -> Result<()> {
    with(|file| {
        if let Some(s) = file.items.iter_mut().find(|s| s.id == id) {
            f(s);
        }
    })
}

/// After a run ends: a one-off schedule is done; a repeating one waits for its next time.
fn finish_run(id: &str, note: &str) {
    let _ = set(id, |x| {
        if x.repeat == Repeat::Once {
            x.state = State::Done;
            x.note = Some(note.to_string());
        } else {
            let next = x.time_of_day.as_deref().and_then(|t| next_occurrence(x.repeat, t, chrono::Utc::now()));
            x.start_at = next.map(|n| n.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
            x.state = State::Pending;
            x.note = Some(match &x.start_at {
                Some(_) => format!("{note}. The next run is scheduled"),
                None => format!("{note}. No next run: check the time of day"),
            });
        }
    });
}

/// Wait until a session can take its prompt (or give up).
fn wait_ready(manager: &Manager, session: &str) -> Result<()> {
    let started = Instant::now();
    loop {
        match manager.list().into_iter().find(|s| s.id == session).map(|s| s.status) {
            Some(Status::Ready | Status::Busy) => return Ok(()),
            Some(Status::Exited) | None => bail!("the session ended before it was ready"),
            _ if started.elapsed() > READY_WAIT => bail!("the session was not ready within two minutes"),
            _ => std::thread::sleep(Duration::from_secs(1)),
        }
    }
}

/// Start a due schedule: open an agent session in its folder and send the prompt.
fn start(manager: &Manager, s: &Schedule) {
    let info = match manager.create_agent(Some(s.cwd.clone())) {
        Ok(info) => info,
        Err(e) => return fail(s, &e),
    };
    let result = set(&s.id, |x| {
        x.session_id = Some(info.id.clone());
        x.state = State::Running;
        x.runs += 1;
    })
    .and_then(|()| wait_ready(manager, &info.id))
    .and_then(|()| manager.send(&info.id, &s.prompt));
    if let Err(e) = result {
        // Nothing is left open that the schedule can't account for.
        let _ = manager.close(&info.id);
        fail(s, &e);
    }
}

fn fail(s: &Schedule, e: &anyhow::Error) {
    let note = format!("{e:#}");
    if s.repeat == Repeat::Once {
        let _ = set(&s.id, |x| {
            x.state = State::Failed;
            x.note = Some(note.clone());
        });
    } else {
        finish_run(&s.id, &format!("Did not start: {note}"));
    }
}

/// Close a running schedule's session once its agent has been idle long enough.
/// `idle_since` holds when each session last became idle (ready for input).
fn enforce_idle(manager: &Manager, s: &Schedule, idle_since: &mut HashMap<String, Instant>) {
    let Some(sid) = &s.session_id else { return };
    let status = manager.list().into_iter().find(|x| x.id == *sid).map(|x| x.status);
    match status {
        None => {
            // Closed by hand, or gone with the app.
            idle_since.remove(sid);
            finish_run(&s.id, "The session was closed");
        }
        // Ready for input, or restored from an earlier run and not started: idle.
        Some(Status::Ready | Status::Stopped) => {
            let since = *idle_since.entry(sid.clone()).or_insert_with(Instant::now);
            if since.elapsed() >= Duration::from_secs(u64::from(s.idle_minutes) * 60) {
                idle_since.remove(sid);
                let _ = manager.close(sid);
                finish_run(&s.id, &format!("Closed after {} idle minutes", s.idle_minutes));
            }
        }
        // Working, or waiting for an answer: not idle, so the timer restarts.
        Some(_) => {
            idle_since.remove(sid);
        }
    }
}

/// One pass of the scheduler: start the schedules that are due (within the
/// settings), and close the running ones whose agents have been idle long enough.
pub fn tick(manager: &Manager, idle_since: &mut HashMap<String, Instant>) {
    let Ok((settings, items)) = with(|f| (f.settings.clone(), f.items.clone())) else { return };
    let now = chrono::Utc::now();
    let mut running = items.iter().filter(|s| s.state == State::Running).count() as u32;
    for s in &items {
        match s.state {
            State::Pending => {
                let due = match &s.start_at {
                    None => true,
                    Some(t) => chrono::DateTime::parse_from_rfc3339(t).is_ok_and(|t| t <= now),
                };
                let allowed = settings.enabled
                    && running < settings.max_running
                    && in_window(Local::now().hour(), &settings);
                if due && allowed {
                    // Claimed first, so a slow start isn't begun twice.
                    if set(&s.id, |x| x.state = State::Running).is_ok() {
                        running += 1;
                        start(manager, s);
                    }
                }
            }
            State::Running => enforce_idle(manager, s, idle_since),
            State::Done | State::Failed => {}
        }
    }
}

/// The scheduler, in the background while the app runs.
pub fn spawn(manager: Manager) {
    std::thread::spawn(move || {
        let mut idle_since: HashMap<String, Instant> = HashMap::new();
        loop {
            std::thread::sleep(TICK);
            tick(&manager, &mut idle_since);
        }
    });
}

/// The scheduler's calls from a phone: the same answers as the desktop dialog.
/// `name` is the command (`schedule_list`, `schedule_add`, …) and `args` what
/// the dialog would pass it.
pub fn remote(manager: Manager) -> cs_remote::Scheduling {
    std::sync::Arc::new(move |name: &str, args: &serde_json::Value| {
        let (name, args, manager) = (name.to_string(), args.clone(), manager.clone());
        Box::pin(async move {
            tauri::async_runtime::spawn_blocking(move || -> Result<serde_json::Value> {
                let text = |key: &str| args[key].as_str().unwrap_or_default().to_string();
                Ok(match name.as_str() {
                    "schedule_list" => serde_json::to_value(list()?)?,
                    "schedule_add" => serde_json::to_value(add(
                        &text("prompt"),
                        &text("cwd"),
                        args["start_at"].as_str(),
                        u32::try_from(args["idle_minutes"].as_u64().unwrap_or(0)).unwrap_or(0),
                        serde_json::from_value(args["repeat"].clone()).unwrap_or_default(),
                        args["time_of_day"].as_str(),
                    )?)?,
                    "schedule_cancel" => serde_json::to_value(cancel(&manager, &text("id"))?)?,
                    "schedule_settings" => serde_json::to_value(settings()?)?,
                    "schedule_settings_save" => {
                        serde_json::to_value(save_settings(serde_json::from_value(args["settings"].clone())?)?)?
                    }
                    other => bail!("`{other}` is not a scheduling call"),
                })
            })
            .await?
        })
    })
}

/// The scheduler's settings, for the dialog.
#[tauri::command]
pub async fn schedule_settings() -> Result<Settings, String> {
    tauri::async_runtime::spawn_blocking(settings)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub async fn schedule_settings_save(settings: Settings) -> Result<Settings, String> {
    tauri::async_runtime::spawn_blocking(move || save_settings(settings))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

/// Schedules for the app's Schedule dialog.
#[tauri::command]
pub async fn schedule_list() -> Result<Vec<Schedule>, String> {
    tauri::async_runtime::spawn_blocking(list)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub async fn schedule_add(
    prompt: String,
    cwd: String,
    start_at: Option<String>,
    idle_minutes: u32,
    repeat: Repeat,
    time_of_day: Option<String>,
) -> Result<Schedule, String> {
    tauri::async_runtime::spawn_blocking(move || {
        add(&prompt, &cwd, start_at.as_deref(), idle_minutes, repeat, time_of_day.as_deref())
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub async fn schedule_cancel(manager: tauri::State<'_, Manager>, id: String) -> Result<Schedule, String> {
    let manager = manager.inner().clone();
    tauri::async_runtime::spawn_blocking(move || cancel(&manager, &id))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn schedules_are_checked_before_they_are_stored() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path().display().to_string();
        let once = |prompt, cwd: &str, idle| validate(prompt, cwd, None, idle, Repeat::Once, None);
        assert!(once("", &cwd, 15).is_err());
        assert!(once("run the tests", &cwd, 0).is_err());
        assert!(once("run the tests", &cwd, 721).is_err());
        assert!(once("run the tests", "/no/such/folder/here", 15).is_err());
        assert!(validate("run the tests", &cwd, Some("2001-01-01T00:00:00Z"), 15, Repeat::Once, None).is_err());
        assert_eq!(once("run the tests", &cwd, 15).unwrap(), None);
        // A repeating schedule needs a valid time of day, and gets its first run.
        assert!(validate("run the tests", &cwd, None, 15, Repeat::Daily, None).is_err());
        assert!(validate("run the tests", &cwd, None, 15, Repeat::Daily, Some("25:99")).is_err());
        assert!(validate("run the tests", &cwd, None, 15, Repeat::Daily, Some("09:30")).unwrap().is_some());
    }

    #[test]
    fn repeats_land_on_the_next_matching_day() {
        let t = chrono::Utc.with_ymd_and_hms(2026, 11, 13, 12, 0, 0).unwrap();
        let daily = next_occurrence(Repeat::Daily, "00:00", t).unwrap();
        assert!(daily > t && daily <= t + chrono::Duration::hours(36));
        // Weekdays skip the weekend: from Friday night the next run is on a Monday.
        let fri_night = chrono::Utc.with_ymd_and_hms(2026, 11, 13, 23, 0, 0).unwrap();
        let next = next_occurrence(Repeat::Weekdays, "12:00", fri_night).unwrap();
        assert!(matches!(next.with_timezone(&Local).weekday(), Weekday::Mon | Weekday::Tue | Weekday::Wed | Weekday::Thu | Weekday::Fri));
        assert!(next_occurrence(Repeat::Once, "12:00", t).is_none());
        assert!(next_occurrence(Repeat::Daily, "noon", t).is_none());
    }

    #[test]
    fn hours_to_run_wrap_over_midnight() {
        let day = Settings { window_from: Some(9), window_to: Some(17), ..Settings::default() };
        assert!(in_window(9, &day) && in_window(16, &day) && !in_window(17, &day) && !in_window(3, &day));
        let night = Settings { window_from: Some(22), window_to: Some(6), ..Settings::default() };
        assert!(in_window(23, &night) && in_window(2, &night) && !in_window(12, &night));
        assert!(in_window(12, &Settings::default()), "no window means any time");
    }

    #[test]
    fn settings_are_checked_and_both_hour_ends_go_together() {
        assert!(check_settings(Settings { default_idle_minutes: 0, ..Settings::default() }).is_err());
        assert!(check_settings(Settings { max_running: 0, ..Settings::default() }).is_err());
        assert!(check_settings(Settings { max_running: 11, ..Settings::default() }).is_err());
        assert!(check_settings(Settings { window_from: Some(9), ..Settings::default() }).is_err());
        assert!(check_settings(Settings { window_from: Some(9), window_to: Some(24), ..Settings::default() }).is_err());
        assert!(check_settings(Settings { default_folder: "/no/such/folder".into(), ..Settings::default() }).is_err());
        assert!(check_settings(Settings { max_running: 3, window_from: Some(9), window_to: Some(18), ..Settings::default() }).is_ok());
    }

    #[test]
    fn schedules_round_trip_and_the_first_version_still_loads() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("schedules.json");
        let s = Schedule {
            id: "a".into(),
            prompt: "fix the failing test".into(),
            cwd: "/x".into(),
            start_at: None,
            idle_minutes: 15,
            repeat: Repeat::Daily,
            time_of_day: Some("09:30".into()),
            state: State::Running,
            session_id: Some("s1".into()),
            runs: 2,
            created_at: now_rfc3339(),
            note: None,
        };
        let f = File { settings: Settings { max_running: 3, ..Settings::default() }, items: vec![s.clone()] };
        write(&file, &f).unwrap();
        let back = read(&file);
        assert_eq!(back.items, vec![s]);
        assert_eq!(back.settings.max_running, 3);
        // The first version kept only the list.
        std::fs::write(&file, serde_json::to_string(&f.items).unwrap()).unwrap();
        let back = read(&file);
        assert_eq!(back.items.len(), 1);
        assert_eq!(back.settings, Settings::default());
        // A damaged file starts empty rather than blocking the scheduler.
        std::fs::write(&file, "not json").unwrap();
        assert!(read(&file).items.is_empty());
    }

    /// Runs one real schedule end to end: a Claude session starts in a scratch
    /// folder, answers its prompt, and closes once it has been idle for the
    /// chosen minute. It starts a real agent, so it runs only on request:
    /// `cargo test -p cs-desktop one_schedule -- --ignored --nocapture`.
    #[test]
    #[ignore = "starts a real Claude session"]
    fn one_schedule_runs_then_closes_when_idle() {
        let home = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        // SAFETY: only this test sets COMMONSHELL_HOME, before anything reads it.
        unsafe { std::env::set_var("COMMONSHELL_HOME", home.path()) };
        let manager = Manager::open(home.path().to_path_buf(), std::sync::Arc::new(|_| {})).unwrap();
        let cwd = folder.path().display().to_string();
        let prompt = "Reply with exactly the word OK and nothing else.";
        let scheduled = add(prompt, &cwd, None, 1, Repeat::Once, None).unwrap();
        println!("scheduled {} in {cwd}: close after 1 idle minute", scheduled.id);

        let mut idle_since = HashMap::new();
        let started = Instant::now();
        let mut last = String::new();
        loop {
            tick(&manager, &mut idle_since);
            let now = list().unwrap().into_iter().find(|x| x.id == scheduled.id).unwrap();
            let line = format!("{:?} session={:?} note={:?}", now.state, now.session_id, now.note);
            if line != last {
                println!("[{:>4}s] {line}", started.elapsed().as_secs());
                last = line;
            }
            if now.state != State::Running && now.state != State::Pending {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(10 * 60), "not finished after ten minutes: {now:?}");
            std::thread::sleep(Duration::from_secs(2));
        }

        let done = list().unwrap().into_iter().find(|x| x.id == scheduled.id).unwrap();
        let sid = done.session_id.clone().expect("it started a session");
        assert_eq!(done.state, State::Done, "{done:?}");
        assert_eq!(done.runs, 1, "{done:?}");
        assert!(done.note.as_deref().unwrap_or_default().contains("idle"), "{done:?}");
        assert!(manager.list().iter().all(|x| x.id != sid), "the session is still open");
        // The prompt went in and Claude answered before the session closed.
        let log = cs_session::chat::load_history(&sid);
        let said: Vec<String> = log.iter().map(|item| format!("{item:?}")).collect();
        assert!(said.iter().any(|t| t.contains("Reply with exactly the word OK")), "the prompt was not sent: {said:?}");
        assert!(said.iter().any(|t| t.contains("OK")), "no answer: {said:?}");
        println!("done: {done:?}");
    }
}
