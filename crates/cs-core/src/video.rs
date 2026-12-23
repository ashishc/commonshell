//! Video Editor projects (`plugins/commonshell-video-editor`) on disk, for the
//! `video_*` tools of `cs mcp`. The plugin's JS (`js/model.js`, `js/store.js`)
//! is the source of truth for the format; this module reads and writes the
//! same files, so an open editor shows an agent's changes live (it polls
//! `project.json` every 2 s and offers Undo).
//!
//! ```text
//! <plugin data>/projects/<id>/project.json   the scenes
//! <plugin data>/projects/<id>/media/…        imported images and videos
//! <plugin data>/projects/<id>/narration/…    recorded and generated takes
//! <plugin data>/projects/<id>/exports/…      exported MP4s
//! <plugin data>/projects/<id>/previews/…     frames rendered for agents
//! <plugin data>/jobs/<jobId>.json            exports, previews, narration
//! ```
//!
//! Fields this module doesn't know are kept when a file is rewritten.

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const PLUGIN_ID: &str = "commonshell-video-editor";
pub const ASPECTS: [&str; 3] = ["16:9", "9:16", "1:1"];
pub const MIN_SPEED: f64 = 0.25;
pub const MAX_SPEED: f64 = 4.0;
/// Narration starts this long into its scene, and the scene runs this long after it.
pub const LEAD: f64 = 0.3;
pub const TAIL: f64 = 0.5;
pub const DEFAULT_HOLD: f64 = 3.0;
/// Bars in a narration's waveform (`analyse` in `js/recorder.js`).
pub const PEAKS: usize = 64;

/// The plugin's data folder.
pub fn root() -> Result<PathBuf> {
    crate::plugins::plugin_data_dir(PLUGIN_ID)
}

/// Whether the Video Editor plugin is installed.
pub fn installed() -> bool {
    crate::plugins::plugins_dir()
        .map(|d| d.join(PLUGIN_ID).join("plugin.json").is_file())
        .unwrap_or(false)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    #[serde(default = "one")]
    pub version: u32,
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default = "default_aspect")]
    pub aspect: String,
    #[serde(default)]
    pub created: String,
    #[serde(default)]
    pub updated: String,
    #[serde(default)]
    pub scenes: Vec<Scene>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn one() -> u32 {
    1
}
fn default_aspect() -> String {
    "16:9".into()
}
fn default_speed() -> f64 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Scene {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub media: Option<Media>,
    #[serde(default)]
    pub trim: Trim,
    #[serde(default = "default_speed")]
    pub speed: f64,
    #[serde(default, rename = "clipAudio")]
    pub clip_audio: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold: Option<f64>,
    #[serde(default)]
    pub script: String,
    #[serde(default)]
    pub narration: Option<Narration>,
    #[serde(default)]
    pub takes: Vec<Narration>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Trim {
    #[serde(default)]
    pub start: f64,
    #[serde(default)]
    pub end: f64,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Media {
    pub file: String,
    /// "image" or "video".
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<f64>,
    #[serde(default)]
    pub width: f64,
    #[serde(default)]
    pub height: f64,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Narration {
    pub file: String,
    #[serde(default)]
    pub duration: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub take: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peaks: Option<Vec<f64>>,
    /// "recording" or "tts".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<f64>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

// ---------- timing (js/model.js) ----------

impl Scene {
    /// `newScene` in model.js.
    pub fn new(media: Option<Media>, title: &str) -> Self {
        let end = match &media {
            Some(m) if m.kind == "video" => m.duration.unwrap_or(0.0),
            _ => 0.0,
        };
        Scene {
            id: new_id(),
            title: title.into(),
            media,
            trim: Trim { start: 0.0, end, extra: Map::new() },
            speed: 1.0,
            clip_audio: false,
            hold: Some(DEFAULT_HOLD),
            script: String::new(),
            narration: None,
            takes: Vec::new(),
            extra: Map::new(),
        }
    }

    fn is_video(&self) -> bool {
        self.media.as_ref().is_some_and(|m| m.kind == "video")
    }

    fn speed_or_one(&self) -> f64 {
        if self.speed == 0.0 || self.speed.is_nan() { 1.0 } else { self.speed }
    }

    /// The trimmed clip's length on the timeline: (end − start) ÷ speed.
    pub fn clip_length(&self) -> f64 {
        if !self.is_video() {
            return 0.0;
        }
        (self.trim.end - self.trim.start).max(0.0) / self.speed_or_one()
    }

    /// The longer one wins: a short clip holds on its last frame; short
    /// narration leaves silence. A scene with no picture lasts DEFAULT_HOLD.
    pub fn length(&self) -> f64 {
        let media = if self.is_video() {
            self.clip_length()
        } else if self.media.is_some() {
            self.hold.unwrap_or(DEFAULT_HOLD)
        } else {
            DEFAULT_HOLD
        };
        let voice = self.narration.as_ref().map_or(0.0, |n| LEAD + n.duration + TAIL);
        media.max(voice).max(0.5)
    }

    /// The number the next take of this scene gets (`stopRecording` in app.js).
    pub fn next_take(&self) -> u32 {
        self.takes.len() as u32 + u32::from(self.narration.is_some()) + 1
    }
}

impl Project {
    pub fn length(&self) -> f64 {
        self.scenes.iter().map(Scene::length).fold(0.0, |a, b| a + b)
    }

    /// Where each scene starts on the timeline.
    pub fn offsets(&self) -> Vec<f64> {
        let mut t = 0.0;
        self.scenes
            .iter()
            .map(|s| {
                let at = t;
                t += s.length();
                at
            })
            .collect()
    }

    pub fn scene_index(&self, scene: &str) -> Result<usize> {
        self.scenes
            .iter()
            .position(|s| s.id == scene)
            .with_context(|| format!("no scene {scene:?} in project {:?} (video_get_project lists the scene ids)", self.name))
    }

    pub fn scene(&self, scene: &str) -> Result<&Scene> {
        Ok(&self.scenes[self.scene_index(scene)?])
    }

    /// The project as agents see it: lengths and start times added, waveforms left out.
    pub fn summary(&self, root: &Path) -> Value {
        let mut v = serde_json::to_value(self).unwrap_or_default();
        let offsets = self.offsets();
        if let Some(scenes) = v["scenes"].as_array_mut() {
            for (i, s) in scenes.iter_mut().enumerate() {
                let sc = &self.scenes[i];
                s["index"] = i.into();
                s["starts_at"] = round3(offsets[i]).into();
                s["length"] = round3(sc.length()).into();
                if sc.is_video() {
                    s["clip_length"] = round3(sc.clip_length()).into();
                }
                if let Some(n) = s.get_mut("narration").and_then(Value::as_object_mut) {
                    n.remove("peaks");
                }
                if let Some(takes) = s.get_mut("takes").and_then(Value::as_array_mut) {
                    for t in takes.iter_mut().filter_map(Value::as_object_mut) {
                        t.remove("peaks");
                    }
                }
            }
        }
        v["length"] = round3(self.length()).into();
        v["folder"] = project_dir(root, &self.id).display().to_string().into();
        v
    }
}

pub fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

// ---------- ids, names, time ----------

/// `newId` in store.js: a base36 timestamp plus a base36 number below 1e6.
pub fn new_id() -> String {
    use rand::RngExt;
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or_default();
    let r: u64 = rand::rng().random_range(0..1_000_000);
    format!("{}{}", base36(ms), base36(r))
}

fn base36(mut n: u64) -> String {
    const D: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return "0".into();
    }
    let mut out = Vec::new();
    while n > 0 {
        out.push(D[(n % 36) as usize]);
        n /= 36;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

/// `new Date().toISOString()`.
pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// `mediaName` in store.js: a safe file name, unique in the project.
pub fn media_name(file_name: &str) -> String {
    let (base, ext) = match file_name.rfind('.') {
        Some(dot) if dot > 0 => (&file_name[..dot], &file_name[dot..]),
        _ => (file_name, ""),
    };
    let ext: String = ext
        .to_lowercase()
        .chars()
        .filter(|c| *c == '.' || c.is_ascii_lowercase() || c.is_ascii_digit())
        .collect();
    format!("{}-{}{}", safe_stem(base, 40, "media"), new_id(), ext)
}

/// `[^\w-]+` → "-", cut to `max` characters, or `fallback` when empty.
pub fn safe_stem(text: &str, max: usize, fallback: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            out.push(c);
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    let out: String = out.chars().take(max).collect();
    if out.is_empty() { fallback.into() } else { out }
}

/// `exportStem` in js/jobs.js: an export's file name without `.mp4`.
pub fn export_stem(name: &str) -> String {
    let name = if name.len() >= 4 && name[name.len() - 4..].eq_ignore_ascii_case(".mp4") { &name[..name.len() - 4] } else { name };
    let kept: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | ' ' | '-')).collect();
    let kept = kept.trim();
    let kept = if kept.is_empty() { "video" } else { kept };
    kept.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-")
}

/// Ids name folders and files: letters, digits, `-` and `_` only.
fn check_id(id: &str, what: &str) -> Result<()> {
    if id.is_empty() || id.len() > 64 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        bail!("{what} {id:?} isn't a valid id");
    }
    Ok(())
}

// ---------- projects on disk ----------

pub fn project_dir(root: &Path, id: &str) -> PathBuf {
    root.join("projects").join(id)
}

fn project_file(root: &Path, id: &str) -> PathBuf {
    project_dir(root, id).join("project.json")
}

/// Write through a temporary file and a rename, so the editor never reads half a file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().context("no parent folder")?;
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(
        ".{}.{}.tmp",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("file"),
        new_id()
    ));
    fs::write(&tmp, bytes).with_context(|| format!("write {}", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| format!("write {}", path.display()))
}

/// All projects, most recently changed first.
pub fn list_projects(root: &Path) -> Result<Vec<Project>> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(root.join("projects")) else { return Ok(out) };
    for e in entries.flatten() {
        if let Some(p) = e.file_name().to_str().and_then(|id| load(root, id).ok()) {
            out.push(p);
        }
    }
    out.sort_by(|a, b| b.updated.cmp(&a.updated));
    Ok(out)
}

pub fn load(root: &Path, id: &str) -> Result<Project> {
    check_id(id, "project")?;
    let path = project_file(root, id);
    let text = fs::read_to_string(&path).with_context(|| format!("no Video Editor project {id:?} (video_list_projects lists them)"))?;
    let mut p: Project = serde_json::from_str(&text).with_context(|| format!("read {}", path.display()))?;
    // The folder is the project; a copied folder keeps working.
    p.id = id.to_string();
    Ok(p)
}

/// A project by id, or else by its exact name (when only one has it).
pub fn find(root: &Path, key: &str) -> Result<Project> {
    if check_id(key, "project").is_ok() && project_file(root, key).is_file() {
        return load(root, key);
    }
    let named: Vec<_> = list_projects(root)?
        .into_iter()
        .filter(|p| p.name.trim().eq_ignore_ascii_case(key.trim()))
        .collect();
    match named.len() {
        1 => Ok(named.into_iter().next().unwrap()),
        0 => bail!("no Video Editor project {key:?} (video_list_projects lists them)"),
        n => bail!("{n} projects are named {key:?}; use the project id"),
    }
}

/// Save with `updated` set to now.
pub fn save(root: &Path, p: &mut Project) -> Result<()> {
    check_id(&p.id, "project")?;
    let mut updated = now();
    // The editor tells changes apart by this string.
    if updated == p.updated {
        std::thread::sleep(std::time::Duration::from_millis(2));
        updated = now();
    }
    p.updated = updated;
    let bytes = serde_json::to_vec_pretty(p)?;
    write_atomic(&project_file(root, &p.id), &bytes)
}

static EDIT: Mutex<()> = Mutex::new(());

/// Load, change and save a project, one edit at a time in this process.
pub fn edit<T>(root: &Path, id: &str, f: impl FnOnce(&mut Project) -> Result<T>) -> Result<(Project, T)> {
    let _guard = EDIT.lock().unwrap_or_else(|e| e.into_inner());
    let mut p = load(root, id)?;
    let out = f(&mut p)?;
    save(root, &mut p)?;
    Ok((p, out))
}

pub fn create_project(root: &Path, name: &str, aspect: Option<&str>) -> Result<Project> {
    let aspect = aspect.unwrap_or("16:9");
    check_aspect(aspect)?;
    let name = name.trim();
    if name.is_empty() {
        bail!("a project needs a name");
    }
    let t = now();
    let mut p = Project {
        version: 1,
        id: new_id(),
        name: name.into(),
        aspect: aspect.into(),
        created: t.clone(),
        updated: t,
        scenes: Vec::new(),
        extra: Map::new(),
    };
    save(root, &mut p)?;
    Ok(p)
}

pub fn check_aspect(aspect: &str) -> Result<()> {
    if !ASPECTS.contains(&aspect) {
        bail!("aspect must be one of 16:9, 9:16 or 1:1, not {aspect:?}");
    }
    Ok(())
}

pub fn set_aspect(root: &Path, id: &str, aspect: &str) -> Result<Project> {
    check_aspect(aspect)?;
    Ok(edit(root, id, |p| {
        p.aspect = aspect.into();
        Ok(())
    })?
    .0)
}

/// Delete a project's folder with everything in it.
pub fn delete_project(root: &Path, id: &str) -> Result<()> {
    let p = load(root, id)?;
    fs::remove_dir_all(project_dir(root, &p.id)).context("delete the project folder")
}

// ---------- scenes ----------

/// Add a scene at `at` (default: the end), with a copy of the image or video
/// at `media` (the original is never changed).
pub fn add_scene(
    root: &Path,
    id: &str,
    media: Option<&Path>,
    title: Option<&str>,
    script: Option<&str>,
    at: Option<usize>,
) -> Result<(Project, Scene)> {
    // Probe and copy before taking the edit lock: videos can be large.
    let mut copied = None;
    let media = match media {
        None => None,
        Some(src) => {
            let meta = fs::metadata(src).with_context(|| format!("can't read {}", src.display()))?;
            if !meta.is_file() {
                bail!("{} isn't a file", src.display());
            }
            let file_name = src.file_name().and_then(|n| n.to_str()).unwrap_or("media").to_string();
            let kind = media_kind(src).with_context(|| {
                format!("{file_name}: not an image, a video or an HTML page (images: png, jpg, gif, webp, bmp; videos: mp4, mov, m4v, webm; pages: html)")
            })?;
            let (duration, width, height) = if kind == "html" {
                // Laid out at the video's size; the editor measures its animations.
                (None, 1920.0, 1080.0)
            } else if kind == "image" {
                let (w, h) = image_size(&fs::read(src)?).with_context(|| format!("{file_name}: can't read the image's size"))?;
                (None, w as f64, h as f64)
            } else {
                let info = probe_video(src).with_context(|| format!("{file_name}: can't read the video's length"))?;
                (Some(info.duration), info.width as f64, info.height as f64)
            };
            load(root, id)?;
            let name = media_name(&file_name);
            let dest = project_dir(root, id).join("media").join(&name);
            fs::create_dir_all(dest.parent().unwrap())?;
            fs::copy(src, &dest).with_context(|| format!("copy {} into the project", src.display()))?;
            copied = Some(dest);
            let title = file_name
                .rsplit_once('.')
                .map_or(file_name.as_str(), |(b, _)| b)
                .replace(['-', '_'], " ")
                .trim()
                .to_string();
            Some((Media { file: name, kind: kind.into(), duration, width, height, extra: Map::new() }, title))
        }
    };
    let res = edit(root, id, |p| {
        let at = at.unwrap_or(p.scenes.len());
        if at > p.scenes.len() {
            bail!("at must be between 0 and {} (the number of scenes)", p.scenes.len());
        }
        let default_title = match &media {
            Some((_, t)) if !t.is_empty() => t.clone(),
            _ => format!("Scene {}", p.scenes.len() + 1),
        };
        let title = title.map(str::trim).filter(|t| !t.is_empty()).map_or(default_title, String::from);
        let mut sc = Scene::new(media.map(|(m, _)| m), &title);
        if sc.media.as_ref().is_some_and(|m| m.kind == "html") {
            sc.hold = Some(5.0); // an HTML page's animations get a little longer than a still
        }
        if let Some(s) = script {
            sc.script = s.into();
        }
        p.scenes.insert(at, sc.clone());
        Ok(sc)
    });
    if res.is_err()
        && let Some(f) = copied
    {
        let _ = fs::remove_file(f);
    }
    res
}

/// Changes to one scene; `None` leaves a field as it is.
#[derive(Debug, Default, Clone)]
pub struct SceneUpdate {
    pub title: Option<String>,
    pub script: Option<String>,
    pub start: Option<f64>,
    pub end: Option<f64>,
    pub speed: Option<f64>,
    pub clip_audio: Option<bool>,
    pub hold: Option<f64>,
}

pub fn update_scene(root: &Path, id: &str, scene: &str, u: &SceneUpdate) -> Result<(Project, Scene)> {
    edit(root, id, |p| {
        let i = p.scene_index(scene)?;
        let sc = &mut p.scenes[i];
        apply_update(sc, u)?;
        Ok(sc.clone())
    })
}

fn apply_update(sc: &mut Scene, u: &SceneUpdate) -> Result<()> {
    let video = sc.is_video();
    if (u.start.is_some() || u.end.is_some() || u.speed.is_some() || u.clip_audio.is_some()) && !video {
        bail!("start, end, speed and clip_audio are for video scenes; this scene has {}", if sc.media.is_some() { "an image (use hold)" } else { "no picture" });
    }
    if u.hold.is_some() && sc.media.as_ref().is_none_or(|m| m.kind != "image") {
        bail!("hold is for image and HTML scenes (a video scene lasts (end − start) ÷ speed)");
    }
    if video {
        let duration = sc.media.as_ref().and_then(|m| m.duration).unwrap_or(f64::INFINITY);
        let start = u.start.unwrap_or(sc.trim.start);
        let end = u.end.unwrap_or(sc.trim.end);
        if !start.is_finite() || !end.is_finite() || start < 0.0 {
            bail!("start must be 0 or more");
        }
        if end > duration + 1e-6 {
            bail!("end must be at most the clip's length, {}", round3(duration));
        }
        if start >= end {
            bail!("end ({end}) must be after start ({start})");
        }
        if let Some(s) = u.speed
            && !(MIN_SPEED..=MAX_SPEED).contains(&s)
        {
            bail!("speed must be between {MIN_SPEED} and {MAX_SPEED}, not {s}");
        }
        sc.trim.start = start;
        sc.trim.end = end.min(duration);
        if let Some(s) = u.speed {
            sc.speed = s;
        }
        if let Some(a) = u.clip_audio {
            sc.clip_audio = a;
        }
    }
    if let Some(h) = u.hold {
        if !(0.5..=600.0).contains(&h) {
            bail!("hold must be between 0.5 and 600 seconds");
        }
        sc.hold = Some(h);
    }
    if let Some(t) = &u.title {
        sc.title = t.trim().into();
    }
    if let Some(s) = &u.script {
        sc.script = s.clone();
    }
    Ok(())
}

pub fn move_scene(root: &Path, id: &str, scene: &str, to: usize) -> Result<Project> {
    Ok(edit(root, id, |p| {
        let i = p.scene_index(scene)?;
        if to >= p.scenes.len() {
            bail!("to must be between 0 and {}", p.scenes.len() - 1);
        }
        let sc = p.scenes.remove(i);
        p.scenes.insert(to, sc);
        Ok(())
    })?
    .0)
}

/// Remove a scene from the timeline. Its files stay, so Undo in the editor brings it back.
pub fn remove_scene(root: &Path, id: &str, scene: &str) -> Result<(Project, Scene)> {
    edit(root, id, |p| {
        let i = p.scene_index(scene)?;
        Ok(p.scenes.remove(i))
    })
}

/// Save a generated take as the scene's narration; the one it replaces goes
/// into `takes`. `wav` is the file; `samples` the same audio, for the waveform.
#[allow(clippy::too_many_arguments)]
pub fn save_narration(
    root: &Path,
    id: &str,
    scene: &str,
    wav: &[u8],
    samples: &[f32],
    sample_rate: u32,
    voice: &str,
    speed: f64,
) -> Result<(Project, Narration)> {
    check_id(scene, "scene")?;
    let take = load(root, id)?.scene(scene)?.next_take();
    let mut file = format!("{scene}-tts{take}.wav");
    let dir = project_dir(root, id).join("narration");
    let mut n = take;
    while dir.join(&file).exists() {
        n += 1;
        file = format!("{scene}-tts{n}.wav");
    }
    write_atomic(&dir.join(&file), wav)?;
    let narration = Narration {
        file: file.clone(),
        duration: round3(samples.len() as f64 / f64::from(sample_rate.max(1))),
        take: Some(take),
        peaks: Some(peaks(samples)),
        source: Some("tts".into()),
        voice: Some(voice.into()),
        speed: Some(speed),
        extra: Map::new(),
    };
    let res = edit(root, id, |p| {
        let i = p.scene_index(scene)?;
        let s = &mut p.scenes[i];
        if let Some(old) = s.narration.take() {
            s.takes.push(old);
        }
        s.narration = Some(narration.clone());
        Ok(narration.clone())
    });
    if res.is_err() {
        let _ = fs::remove_file(dir.join(&file));
    }
    res
}

/// The waveform the editor draws: the loudest sample in each of 64 equal
/// slices, relative to the loudest of all, to 2 decimals (`analyse` in recorder.js).
pub fn peaks(samples: &[f32]) -> Vec<f64> {
    let step = (samples.len() / PEAKS).max(1);
    let raw: Vec<f64> = (0..PEAKS)
        .map(|i| {
            let from = (i * step).min(samples.len());
            let to = ((i + 1) * step).min(samples.len());
            samples[from..to].iter().fold(0.0f64, |m, s| m.max(f64::from(s.abs())))
        })
        .collect();
    let top = raw.iter().cloned().fold(1e-4, f64::max);
    raw.iter().map(|p| ((p / top).min(1.0) * 100.0).round() / 100.0).collect()
}

// ---------- jobs ----------

/// A long piece of work: export and preview jobs are run by the editor
/// window, narration by `cs mcp` itself.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    /// "export", "preview" or "narrate".
    pub kind: String,
    pub project: String,
    #[serde(default)]
    pub args: Value,
    /// "queued", "running", "done" or "failed".
    pub state: String,
    #[serde(default)]
    pub progress: f64,
    #[serde(default)]
    pub result: Option<Value>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub created: String,
    #[serde(default)]
    pub updated: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn job_file(root: &Path, id: &str) -> PathBuf {
    root.join("jobs").join(format!("{id}.json"))
}

pub fn new_job(root: &Path, kind: &str, project: &str, args: Value) -> Result<Job> {
    let t = now();
    let job = Job {
        id: new_id(),
        kind: kind.into(),
        project: project.into(),
        args,
        state: "queued".into(),
        progress: 0.0,
        result: None,
        error: None,
        created: t.clone(),
        updated: t,
        extra: Map::new(),
    };
    write_job(root, &job)?;
    Ok(job)
}

pub fn write_job(root: &Path, job: &Job) -> Result<()> {
    check_id(&job.id, "job")?;
    write_atomic(&job_file(root, &job.id), &serde_json::to_vec_pretty(job)?)
}

pub fn read_job(root: &Path, id: &str) -> Result<Job> {
    check_id(id, "job")?;
    let text = fs::read_to_string(job_file(root, id)).with_context(|| format!("no job {id:?}"))?;
    Ok(serde_json::from_str(&text)?)
}

/// Change a job and stamp it.
pub fn update_job(root: &Path, id: &str, f: impl FnOnce(&mut Job)) -> Result<Job> {
    let mut job = read_job(root, id)?;
    f(&mut job);
    job.updated = now();
    write_job(root, &job)?;
    Ok(job)
}

/// Seconds since an ISO time, or 0 when it can't be read.
pub fn age_secs(iso: &str) -> f64 {
    chrono::DateTime::parse_from_rfc3339(iso)
        .map(|t| (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_milliseconds() as f64 / 1000.0)
        .unwrap_or(0.0)
}

/// A file inside the plugin's data folder named by a job result, as a path.
pub fn data_file(root: &Path, rel: &str) -> Option<PathBuf> {
    crate::plugins::resolve_inside(root, rel)
}

/// A PNG as base64, for returning a preview frame to the agent.
pub fn base64_file(path: &Path) -> Result<String> {
    use base64::Engine;
    Ok(base64::engine::general_purpose::STANDARD.encode(fs::read(path)?))
}

// ---------- media probing ----------

/// "image", "video" or "html" by file extension.
pub fn media_kind(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" => Some("image"),
        "mp4" | "m4v" | "mov" | "webm" | "mkv" => Some("video"),
        // A page with CSS animations, drawn frame by frame by the editor (js/html.js).
        "html" | "htm" => Some("html"),
        _ => None,
    }
}

/// Width and height of a PNG, JPEG, GIF, WebP or BMP, as displayed (JPEG
/// EXIF rotation applied, like `createImageBitmap`).
pub fn image_size(b: &[u8]) -> Option<(u32, u32)> {
    let be16 = |i: usize| b.get(i..i + 2).map(|s| u16::from_be_bytes([s[0], s[1]]) as u32);
    let le16 = |i: usize| b.get(i..i + 2).map(|s| u16::from_le_bytes([s[0], s[1]]) as u32);
    let be32 = |i: usize| b.get(i..i + 4).map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]));
    let le24 = |i: usize| b.get(i..i + 3).map(|s| s[0] as u32 | (s[1] as u32) << 8 | (s[2] as u32) << 16);
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some((be32(16)?, be32(20)?));
    }
    if b.starts_with(b"GIF8") {
        return Some((le16(6)?, le16(8)?));
    }
    if b.starts_with(b"BM") {
        let w = i32::from_le_bytes(b.get(18..22)?.try_into().ok()?);
        let h = i32::from_le_bytes(b.get(22..26)?.try_into().ok()?);
        return Some((w.unsigned_abs(), h.unsigned_abs()));
    }
    if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
        return match b.get(12..16)? {
            b"VP8 " => Some((le16(26)? & 0x3fff, le16(28)? & 0x3fff)),
            b"VP8L" => {
                let s = b.get(21..25)?;
                let w = 1 + (s[0] as u32 | ((s[1] as u32) & 0x3f) << 8);
                let h = 1 + ((s[1] as u32) >> 6 | (s[2] as u32) << 2 | ((s[3] as u32) & 0xf) << 10);
                Some((w, h))
            }
            b"VP8X" => Some((1 + le24(24)?, 1 + le24(27)?)),
            _ => None,
        };
    }
    if b.starts_with(&[0xff, 0xd8]) {
        let mut i = 2;
        let mut orientation = 1;
        while i + 4 <= b.len() {
            if b[i] != 0xff {
                i += 1;
                continue;
            }
            let marker = b[i + 1];
            if marker == 0xff {
                i += 1;
                continue;
            }
            if marker == 0xd8 || marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
                i += 2;
                continue;
            }
            let len = be16(i + 2)? as usize;
            if marker == 0xe1 && b.get(i + 4..i + 10) == Some(b"Exif\0\0") {
                orientation = exif_orientation(b.get(i + 10..i + 2 + len)?).unwrap_or(1);
            }
            if matches!(marker, 0xc0..=0xcf) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
                let (h, w) = (be16(i + 5)?, be16(i + 7)?);
                return Some(if (5..=8).contains(&orientation) { (h, w) } else { (w, h) });
            }
            i += 2 + len;
        }
    }
    None
}

fn exif_orientation(t: &[u8]) -> Option<u16> {
    let le = match t.get(0..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_at = |i: usize| t.get(i..i + 2).map(|s| if le { u16::from_le_bytes([s[0], s[1]]) } else { u16::from_be_bytes([s[0], s[1]]) });
    let u32_at = |i: usize| {
        t.get(i..i + 4)
            .map(|s| if le { u32::from_le_bytes([s[0], s[1], s[2], s[3]]) } else { u32::from_be_bytes([s[0], s[1], s[2], s[3]]) })
    };
    let ifd = u32_at(4)? as usize;
    let n = u16_at(ifd)? as usize;
    (0..n).find_map(|k| {
        let e = ifd + 2 + k * 12;
        (u16_at(e)? == 0x0112).then(|| u16_at(e + 8)).flatten()
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VideoInfo {
    pub duration: f64,
    pub width: u32,
    pub height: u32,
}

/// A video's length and display size: MP4 and MOV from their boxes, other
/// formats through `ffprobe` when it's installed.
pub fn probe_video(path: &Path) -> Result<VideoInfo> {
    match mp4_info(path) {
        Ok(info) => Ok(info),
        Err(e) => ffprobe(path).map_err(|_| e),
    }
}

/// Duration from `mvhd`, size from the video track's `tkhd` (rotation applied).
pub fn mp4_info(path: &Path) -> Result<VideoInfo> {
    let mut f = fs::File::open(path)?;
    let len = f.metadata()?.len();
    let mut pos = 0u64;
    while pos + 8 <= len {
        f.seek(SeekFrom::Start(pos))?;
        let mut h = [0u8; 16];
        f.read_exact(&mut h[..8])?;
        let mut size = u32::from_be_bytes(h[0..4].try_into()?) as u64;
        let mut header = 8;
        if size == 1 {
            f.read_exact(&mut h[8..16])?;
            size = u64::from_be_bytes(h[8..16].try_into()?);
            header = 16;
        } else if size == 0 {
            size = len - pos;
        }
        if size < header {
            break;
        }
        if &h[4..8] == b"moov" {
            let body = size - header;
            if body > 256 << 20 {
                bail!("moov box too large");
            }
            let mut moov = vec![0u8; body as usize];
            f.read_exact(&mut moov)?;
            return parse_moov(&moov);
        }
        pos += size;
    }
    bail!("not an MP4 or MOV file (no moov box)")
}

/// The boxes directly inside `b`: (type, body).
fn boxes(b: &[u8]) -> Vec<(&[u8], &[u8])> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 8 <= b.len() {
        let mut size = u32::from_be_bytes(b[i..i + 4].try_into().unwrap()) as usize;
        let mut header = 8;
        if size == 1 {
            let Some(s) = b.get(i + 8..i + 16) else { break };
            size = u64::from_be_bytes(s.try_into().unwrap()) as usize;
            header = 16;
        } else if size == 0 {
            size = b.len() - i;
        }
        if size < header || i + size > b.len() {
            break;
        }
        out.push((&b[i + 4..i + 8], &b[i + header..i + size]));
        i += size;
    }
    out
}

fn parse_moov(moov: &[u8]) -> Result<VideoInfo> {
    let be32 = |b: &[u8], i: usize| b.get(i..i + 4).map(|s| u32::from_be_bytes(s.try_into().unwrap()));
    let be64 = |b: &[u8], i: usize| b.get(i..i + 8).map(|s| u64::from_be_bytes(s.try_into().unwrap()));
    let mut duration = None;
    let mut size = None;
    for (kind, body) in boxes(moov) {
        match kind {
            b"mvhd" => {
                let (scale, d) = if body.first() == Some(&1) {
                    (be32(body, 20), be64(body, 24))
                } else {
                    (be32(body, 12), be32(body, 16).map(u64::from))
                };
                if let (Some(scale), Some(d)) = (scale, d)
                    && scale > 0
                {
                    duration = Some(d as f64 / scale as f64);
                }
            }
            b"trak" if size.is_none() => {
                let inner = boxes(body);
                let is_video = inner.iter().any(|(k, b)| {
                    *k == b"mdia" && boxes(b).iter().any(|(k, h)| *k == b"hdlr" && h.get(8..12) == Some(b"vide"))
                });
                if !is_video {
                    continue;
                }
                if let Some((_, tkhd)) = inner.iter().find(|(k, _)| *k == b"tkhd") {
                    let at = if tkhd.first() == Some(&1) { 4 + 32 } else { 4 + 20 };
                    // reserved 8, layer 2, group 2, volume 2, reserved 2, matrix 36
                    let m = at + 16;
                    let w = be32(tkhd, m + 36).unwrap_or(0) >> 16;
                    let h = be32(tkhd, m + 40).unwrap_or(0) >> 16;
                    let a = be32(tkhd, m).unwrap_or(0x10000) as i32;
                    let d = be32(tkhd, m + 16).unwrap_or(0x10000) as i32;
                    size = Some(if a == 0 && d == 0 { (h, w) } else { (w, h) });
                }
            }
            _ => {}
        }
    }
    let duration = duration.filter(|d| *d > 0.0).context("the video has no length")?;
    let (width, height) = size.filter(|(w, h)| *w > 0 && *h > 0).context("the file has no video track")?;
    Ok(VideoInfo { duration, width, height })
}

fn ffprobe(path: &Path) -> Result<VideoInfo> {
    let out = std::process::Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "format=duration:stream=width,height", "-of", "json"])
        .arg(path)
        .output()?;
    if !out.status.success() {
        bail!("ffprobe failed");
    }
    let v: Value = serde_json::from_slice(&out.stdout)?;
    let s = &v["streams"][0];
    Ok(VideoInfo {
        duration: v["format"]["duration"].as_str().and_then(|d| d.parse().ok()).context("no duration")?,
        width: s["width"].as_u64().context("no width")? as u32,
        height: s["height"].as_u64().context("no height")? as u32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/commonshell/fixtures/video-editor").join(name)
    }

    fn video_scene(duration: f64) -> Scene {
        Scene::new(
            Some(Media { file: "a.mp4".into(), kind: "video".into(), duration: Some(duration), width: 320.0, height: 180.0, extra: Map::new() }),
            "a",
        )
    }

    #[test]
    fn video_ids_and_names_match_store_js() {
        let id = new_id();
        assert!(id.len() >= 9 && id.bytes().all(|b| b.is_ascii_digit() || b.is_ascii_lowercase()), "{id}");
        assert_ne!(new_id(), new_id());
        let n = media_name("My Clip (final).MOV");
        assert!(n.starts_with("My-Clip-final--") && n.ends_with(".mov"), "{n}");
        assert!(media_name(".hidden").starts_with("-hidden-"));
        assert!(media_name("日本.png").starts_with("--"));
        assert!(media_name(".png").starts_with("-png-"));
        assert_eq!(base36(0), "0");
        assert_eq!(export_stem("My demo! v2.MP4"), "My-demo-v2");
        assert_eq!(export_stem("  "), "video");
        assert_eq!(export_stem("a  -b"), "a--b");
        assert_eq!(base36(36 * 36 + 35), "10z");
    }

    #[test]
    fn video_lengths_match_model_js() {
        let mut s = video_scene(10.0);
        assert_eq!(s.length(), 10.0);
        s.trim.start = 2.0;
        s.trim.end = 6.0;
        s.speed = 2.0;
        assert_eq!(s.clip_length(), 2.0);
        assert_eq!(s.length(), 2.0);
        s.narration = Some(Narration {
            file: "n.wav".into(),
            duration: 4.0,
            take: Some(1),
            peaks: None,
            source: None,
            voice: None,
            speed: None,
            extra: Map::new(),
        });
        assert!((s.length() - 4.8).abs() < 1e-9);
        assert_eq!(s.next_take(), 2);
        let mut blank = Scene::new(None, "b");
        assert_eq!(blank.length(), DEFAULT_HOLD);
        blank.trim.end = 5.0;
        assert_eq!(blank.clip_length(), 0.0);
        let mut img = Scene::new(
            Some(Media { file: "i.png".into(), kind: "image".into(), duration: None, width: 1.0, height: 1.0, extra: Map::new() }),
            "i",
        );
        img.hold = Some(0.2);
        assert_eq!(img.length(), 0.5);
        img.hold = None;
        assert_eq!(img.length(), 3.0);
        let mut zero = video_scene(1.0);
        zero.speed = 0.0;
        assert_eq!(zero.clip_length(), 1.0);
    }

    #[test]
    fn video_unknown_fields_survive_a_rewrite() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let text = r#"{"version":1,"id":"abc","name":"X","aspect":"9:16","created":"c","updated":"u","future":{"a":1},
          "scenes":[{"id":"s1","title":"T","media":{"file":"m.mp4","kind":"video","duration":8,"width":2,"height":2,"fps":30},
          "trim":{"start":1,"end":7},"speed":1.5,"clipAudio":true,"hold":3,"script":"hi","narration":null,"takes":[],"color":"red"}]}"#;
        fs::create_dir_all(project_dir(root, "abc")).unwrap();
        fs::write(project_file(root, "abc"), text).unwrap();
        let (p, _) = edit(root, "abc", |_| Ok(())).unwrap();
        assert_eq!(p.scenes[0].length(), 4.0);
        let v: Value = serde_json::from_str(&fs::read_to_string(project_file(root, "abc")).unwrap()).unwrap();
        assert_eq!(v["future"]["a"], 1);
        assert_eq!(v["scenes"][0]["color"], "red");
        assert_eq!(v["scenes"][0]["media"]["fps"], 30);
        assert_eq!(v["scenes"][0]["clipAudio"], true);
        assert_ne!(v["updated"], "u");
        assert!(v["updated"].as_str().unwrap().ends_with('Z'));
    }

    #[test]
    fn video_project_flow() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert!(create_project(root, "x", Some("4:3")).is_err());
        let p = create_project(root, "Demo", None).unwrap();
        assert_eq!(p.aspect, "16:9");
        assert_eq!(find(root, "demo").unwrap().id, p.id);
        let (_, img) = add_scene(root, &p.id, Some(&fixture("still.png")), None, Some("Hello"), None).unwrap();
        let m = img.media.as_ref().unwrap();
        assert_eq!((m.kind.as_str(), m.width, m.height), ("image", 640.0, 360.0));
        assert_eq!(img.title, "still");
        assert_eq!(img.script, "Hello");
        assert!(project_dir(root, &p.id).join("media").join(&m.file).is_file());
        let (_, vid) = add_scene(root, &p.id, Some(&fixture("clip.mp4")), Some("Clip"), None, Some(0)).unwrap();
        let m = vid.media.as_ref().unwrap();
        assert_eq!((m.kind.as_str(), m.width, m.height), ("video", 320.0, 180.0));
        assert!((m.duration.unwrap() - 6.0).abs() < 0.05, "{m:?}");
        assert_eq!(vid.trim.end, m.duration.unwrap());

        // R-CLIP: 2–6 s at 2× lasts 2 s.
        let u = SceneUpdate { start: Some(2.0), end: Some(6.0), speed: Some(2.0), ..Default::default() };
        let (p2, sc) = update_scene(root, &p.id, &vid.id, &u).unwrap();
        assert_eq!(sc.length(), 2.0);
        assert_eq!(p2.scenes[0].id, vid.id);
        assert_eq!(p2.length(), 5.0);
        assert_eq!(p2.summary(root)["scenes"][1]["starts_at"], 2.0);

        // Validation.
        let bad = |u: SceneUpdate| update_scene(root, &p.id, &vid.id, &u).unwrap_err().to_string();
        assert!(bad(SceneUpdate { speed: Some(5.0), ..Default::default() }).contains("between 0.25 and 4"));
        assert!(bad(SceneUpdate { start: Some(6.0), ..Default::default() }).contains("after start"));
        assert!(bad(SceneUpdate { end: Some(60.0), ..Default::default() }).contains("at most"));
        assert!(bad(SceneUpdate { start: Some(-1.0), ..Default::default() }).contains("0 or more"));
        assert!(bad(SceneUpdate { hold: Some(2.0), ..Default::default() }).contains("image and HTML scenes"));
        let e = update_scene(root, &p.id, &img.id, &SceneUpdate { speed: Some(2.0), ..Default::default() }).unwrap_err();
        assert!(e.to_string().contains("video scenes"));
        assert!(update_scene(root, &p.id, "nope", &SceneUpdate::default()).is_err());
        let (_, im) = update_scene(root, &p.id, &img.id, &SceneUpdate { hold: Some(4.0), ..Default::default() }).unwrap();
        assert_eq!(im.length(), 4.0);

        // Move and remove.
        let p3 = move_scene(root, &p.id, &vid.id, 1).unwrap();
        assert_eq!(p3.scenes[1].id, vid.id);
        assert!(move_scene(root, &p.id, &vid.id, 2).is_err());
        let (p4, gone) = remove_scene(root, &p.id, &img.id).unwrap();
        assert_eq!(gone.id, img.id);
        assert_eq!(p4.scenes.len(), 1);
        assert!(add_scene(root, &p.id, Some(&fixture("still.png")), None, None, Some(5)).is_err());
        assert!(add_scene(root, &p.id, Some(Path::new("/nonexistent.png")), None, None, None).is_err());
        let (_, blank) = add_scene(root, &p.id, None, None, None, None).unwrap();
        assert_eq!(blank.title, "Scene 2");

        assert_eq!(list_projects(root).unwrap().len(), 1);
        assert!(load(root, "../etc").is_err());
        delete_project(root, &p.id).unwrap();
        assert!(list_projects(root).unwrap().is_empty());
    }

    #[test]
    fn video_narration_moves_the_old_take() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let p = create_project(root, "N", None).unwrap();
        let (_, sc) = add_scene(root, &p.id, None, None, Some("Hi"), None).unwrap();
        let samples: Vec<f32> = (0..24_000).map(|i| (i as f32 / 24_000.0) * 0.5).collect();
        let (_, n1) = save_narration(root, &p.id, &sc.id, b"RIFF1", &samples, 24_000, "af_heart", 1.0).unwrap();
        assert_eq!(n1.file, format!("{}-tts1.wav", sc.id));
        assert_eq!(n1.duration, 1.0);
        let peaks = n1.peaks.as_ref().unwrap();
        assert_eq!(peaks.len(), 64);
        assert_eq!(*peaks.last().unwrap(), 1.0);
        let (p2, n2) = save_narration(root, &p.id, &sc.id, b"RIFF2", &samples[..12_000], 24_000, "am_adam", 1.2).unwrap();
        assert_eq!(n2.take, Some(2));
        let s = &p2.scenes[0];
        assert_eq!(s.takes.len(), 1);
        assert_eq!(s.takes[0].file, n1.file);
        assert!((s.length() - 3.0).abs() < 1e-9);
        let v: Value = serde_json::from_str(&fs::read_to_string(project_file(root, &p.id)).unwrap()).unwrap();
        assert_eq!(v["scenes"][0]["narration"]["source"], "tts");
        assert_eq!(v["scenes"][0]["narration"]["voice"], "am_adam");
        assert!(project_dir(root, &p.id).join("narration").join(&n2.file).is_file());
        assert!(save_narration(root, &p.id, "missing", b"x", &samples, 24_000, "v", 1.0).is_err());
    }

    #[test]
    fn video_peaks_match_recorder_js() {
        assert_eq!(peaks(&[]), vec![0.0; 64]);
        let mut s = vec![0.0f32; 128];
        s[0] = -0.5;
        s[127] = 0.25;
        let p = peaks(&s);
        assert_eq!((p[0], p[63], p[1]), (1.0, 0.5, 0.0));
        // Short audio: one sample per bar, the rest empty.
        assert_eq!(peaks(&[0.2, 0.1])[..3], [1.0, 0.5, 0.0]);
    }

    #[test]
    fn video_jobs_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let job = new_job(root, "export", "p1", serde_json::json!({"height": 720})).unwrap();
        let v: Value = serde_json::from_str(&fs::read_to_string(job_file(root, &job.id)).unwrap()).unwrap();
        assert_eq!(v["state"], "queued");
        assert_eq!(v["kind"], "export");
        assert_eq!(v["result"], Value::Null);
        assert_eq!(v["error"], Value::Null);
        assert_eq!(v["args"]["height"], 720);
        let j = update_job(root, &job.id, |j| {
            j.state = "done".into();
            j.progress = 1.0;
        })
        .unwrap();
        assert_eq!(read_job(root, &job.id).unwrap().state, "done");
        assert!(age_secs(&j.updated) < 5.0);
        assert!(read_job(root, "../x").is_err());
    }

    #[test]
    fn video_image_headers() {
        let png = fs::read(fixture("still.png")).unwrap();
        assert_eq!(image_size(&png), Some((640, 360)));
        let mut gif = b"GIF89a".to_vec();
        gif.extend([10, 0, 20, 0]);
        assert_eq!(image_size(&gif), Some((10, 20)));
        // A JPEG with EXIF orientation 6 (rotated 90°) and a 40×30 SOF0.
        let tiff = [b"MM".as_slice(), &[0, 42, 0, 0, 0, 8, 0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0, 0]].concat();
        let mut jpg = vec![0xff, 0xd8, 0xff, 0xe1];
        jpg.extend(((tiff.len() + 8) as u16).to_be_bytes());
        jpg.extend(b"Exif\0\0");
        jpg.extend(&tiff);
        jpg.extend([0xff, 0xc0, 0, 11, 8, 0, 30, 0, 40, 3, 0, 0, 0]);
        assert_eq!(image_size(&jpg), Some((30, 40)));
        assert_eq!(image_size(b"nope"), None);
    }

    #[test]
    fn video_mp4_probe() {
        let info = mp4_info(&fixture("clip.mp4")).unwrap();
        assert_eq!((info.width, info.height), (320, 180));
        assert!((info.duration - 6.0).abs() < 0.05, "{info:?}");
        assert!(mp4_info(&fixture("still.png")).is_err());
        // A 10 s clip from ffmpeg, when it's installed: trimmed 2–6 s at 2× it lasts 2 s.
        let ffmpeg = ["/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg", "/usr/bin/ffmpeg"]
            .into_iter()
            .find(|p| Path::new(p).is_file());
        let Some(ffmpeg) = ffmpeg else { return };
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("ten.mov");
        let ok = std::process::Command::new(ffmpeg)
            .args(["-v", "error", "-f", "lavfi", "-i", "testsrc=size=64x48:rate=10:duration=10", "-pix_fmt", "yuv420p"])
            .arg(&out)
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            return;
        }
        let info = mp4_info(&out).unwrap();
        assert_eq!((info.width, info.height), (64, 48));
        assert!((info.duration - 10.0).abs() < 0.05, "{info:?}");
        let root = dir.path().join("data");
        let p = create_project(&root, "Ten", None).unwrap();
        let (_, sc) = add_scene(&root, &p.id, Some(&out), None, None, None).unwrap();
        let (_, sc) = update_scene(&root, &p.id, &sc.id, &SceneUpdate { start: Some(2.0), end: Some(6.0), speed: Some(2.0), ..Default::default() }).unwrap();
        assert_eq!(sc.length(), 2.0);
    }
}
