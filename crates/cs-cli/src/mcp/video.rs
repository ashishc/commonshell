//! The `video_*` tools: agents edit Video Editor projects for the user. They
//! change the same `project.json` the editor window shows, so an open editor
//! picks each change up within 2 s, with Undo. Exports and preview frames are
//! rendered by the editor window (WebCodecs) from job files; narration is
//! generated here, with Kokoro, on a background thread.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use cs_core::video::{self as v, SceneUpdate};
use serde_json::{Map, Value, json};

use super::{opt_bool, opt_str, req_str, tool};

const NAMES: [&str; 14] = [
    "video_list_projects",
    "video_create_project",
    "video_get_project",
    "video_add_scene",
    "video_update_scene",
    "video_move_scene",
    "video_remove_scene",
    "video_list_voices",
    "video_generate_narration",
    "video_preview_frame",
    "video_export",
    "video_job_status",
    "video_delete_project",
    "video_set_aspect",
];

/// Shown while an export or preview job waits for the editor window.
pub const WAITING: &str =
    "Waiting for the Video Editor window: ask the user to open Tools → Video Editor in Commonshell.";
/// An export or preview still queued after this long is waiting for the window.
const WAIT_HINT_SECS: f64 = 3.0;
/// How long video_preview_frame waits for the picture before returning the job.
const PREVIEW_WAIT: Duration = Duration::from_secs(8);
/// Narration jobs this process runs write at least this often.
const HEARTBEAT: Duration = Duration::from_secs(1);
const STALE_SECS: f64 = 30.0;
/// The editor takes over a running export or preview not touched for this long (js/jobs.js).
const EDITOR_STALE_SECS: f64 = 60.0;

/// Narration jobs running in this process.
static RUNNING: Mutex<Option<HashSet<String>>> = Mutex::new(None);
/// One job-file write at a time in this process.
static JOB_WRITE: Mutex<()> = Mutex::new(());

pub fn is_tool(name: &str) -> bool {
    NAMES.contains(&name)
}

pub fn tools() -> Vec<Value> {
    let project = json!({"type": "string", "description": "Project id (or its exact name)"});
    let scene = json!({"type": "string", "description": "Scene id, from video_get_project"});
    vec![
        tool(
            "video_list_projects",
            "List the user's Video Editor projects (id, name, aspect, scene count, total length in seconds), newest first.",
            json!({}),
            &[],
        ),
        tool(
            "video_create_project",
            "Create an empty Video Editor project.",
            json!({
                "name": {"type": "string"},
                "aspect": {"type": "string", "enum": v::ASPECTS, "default": "16:9"},
            }),
            &["name"],
        ),
        tool(
            "video_get_project",
            "Read a project: its scenes in order, each with its media, trim (start, end in seconds of the source), \
speed, clipAudio, script, narration, starts_at and length on the timeline, plus the total length.",
            json!({"project": project}),
            &["project"],
        ),
        tool(
            "video_add_scene",
            "Add a scene with a copy of an image (png, jpg, gif, webp, bmp) or video (mp4, mov, m4v; webm with ffprobe), or an HTML page (html) whose CSS animations play in the scene \
from a local path. Only use files the user pointed you to. Without media_path the scene has no picture.",
            json!({
                "project": project,
                "media_path": {"type": "string", "description": "Absolute path of the image or video"},
                "title": {"type": "string", "description": "Defaults to the file name"},
                "script": {"type": "string", "description": "The narration text for this scene"},
                "at": {"type": "integer", "minimum": 0, "description": "Position, 0 = first; default: the end"},
            }),
            &["project"],
        ),
        tool(
            "video_update_scene",
            "Change a scene. Video scenes: start and end (seconds in the source, 0 ≤ start < end ≤ its duration), \
speed (0.25–4) and clip_audio (play the clip's own sound); the scene lasts (end − start) ÷ speed, or the narration \
plus 0.8 s if longer. Image scenes: hold (seconds). Any scene: title, script. Returns the new lengths.",
            json!({
                "project": project,
                "scene": scene,
                "title": {"type": "string"},
                "script": {"type": "string"},
                "start": {"type": "number", "minimum": 0},
                "end": {"type": "number", "exclusiveMinimum": 0},
                "speed": {"type": "number", "minimum": v::MIN_SPEED, "maximum": v::MAX_SPEED},
                "clip_audio": {"type": "boolean"},
                "hold": {"type": "number", "minimum": 0.5, "maximum": 600},
            }),
            &["project", "scene"],
        ),
        tool(
            "video_move_scene",
            "Move a scene to another position (0 = first). The user can undo it in the editor.",
            json!({"project": project, "scene": scene, "to": {"type": "integer", "minimum": 0}}),
            &["project", "scene", "to"],
        ),
        tool(
            "video_remove_scene",
            "Remove a scene from the project (its files are kept, so the user can undo it in the editor).",
            json!({"project": project, "scene": scene}),
            &["project", "scene"],
        ),
        tool(
            "video_set_aspect",
            "Set a project's shape: 16:9 (landscape), 9:16 (portrait) or 1:1 (square).",
            json!({"project": project, "aspect": {"type": "string", "enum": v::ASPECTS}}),
            &["project", "aspect"],
        ),
        tool(
            "video_list_voices",
            "List the Kokoro text-to-speech voices (id, name, language, gender) and whether the voice model \
(about 90 MB, downloaded on first use) is ready.",
            json!({}),
            &[],
        ),
        tool(
            "video_generate_narration",
            "Narrate a scene with Kokoro text-to-speech, on this computer. Speaks the scene's script, or `text` \
(which then becomes the script). The current narration is kept as an earlier take. Returns a job id: poll \
video_job_status; when done it gives the file and its duration. The first use downloads the voice model.",
            json!({
                "project": project,
                "scene": scene,
                "voice": {"type": "string", "description": "A voice id from video_list_voices; default af_heart"},
                "speed": {"type": "number", "minimum": 0.5, "maximum": 2.0, "default": 1.0},
                "text": {"type": "string"},
            }),
            &["project", "scene"],
        ),
        tool(
            "video_preview_frame",
            "Render the project at a time on its timeline as a PNG, to check your work. The open Video Editor \
window renders it; waits a few seconds for the picture, else returns a job id for video_job_status.",
            json!({
                "project": project,
                "time": {"type": "number", "minimum": 0, "description": "Seconds from the start of the video"},
                "width": {"type": "integer", "minimum": 64, "maximum": 1920, "default": 640},
            }),
            &["project", "time"],
        ),
        tool(
            "video_export",
            "Export the project as an MP4 (H.264 + AAC) into its exports folder. The open Video Editor window \
renders it. Returns a job id: poll video_job_status. If the file exists, ask the user before passing overwrite: true.",
            json!({
                "project": project,
                "aspect": {"type": "string", "enum": v::ASPECTS, "description": "Default: the project's"},
                "height": {"type": "integer", "enum": [1080, 720], "default": 1080},
                "name": {"type": "string", "description": "File name without .mp4; default: the project's name"},
                "overwrite": {"type": "boolean", "default": false},
            }),
            &["project"],
        ),
        tool(
            "video_job_status",
            "State (queued, running, done, failed), progress 0–1, result or error of a narration, export or \
preview job. A done preview includes the picture.",
            json!({"job": {"type": "string"}}),
            &["job"],
        ),
        tool(
            "video_delete_project",
            "Delete a project with all its media, narration and exports. Ask the user first, and pass confirm: true \
only after they agree.",
            json!({"project": project, "confirm": {"type": "boolean"}}),
            &["project", "confirm"],
        ),
    ]
}

fn opt_f64(args: &Map<String, Value>, key: &str) -> Result<Option<f64>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => Ok(n.as_f64()),
        Some(_) => bail!("argument {key:?} must be a number"),
    }
}

fn opt_index(args: &Map<String, Value>, key: &str) -> Result<Option<usize>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => Ok(Some(v.as_u64().with_context(|| format!("argument {key:?} must be a whole number, 0 or more"))? as usize)),
    }
}

fn user_path(p: &str) -> PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => std::env::home_dir().map_or_else(|| PathBuf::from(p), |h| h.join(rest)),
        None => PathBuf::from(p),
    }
}

fn scene_json(p: &v::Project, sc: &v::Scene) -> Value {
    let mut s = serde_json::to_value(sc).unwrap_or_default();
    if let Some(n) = s.get_mut("narration").and_then(Value::as_object_mut) {
        n.remove("peaks");
    }
    s["takes"] = sc.takes.len().into();
    s["length"] = v::round3(sc.length()).into();
    if sc.media.as_ref().is_some_and(|m| m.kind == "video") {
        s["clip_length"] = v::round3(sc.clip_length()).into();
    }
    json!({"scene": s, "project_length": v::round3(p.length()), "scenes": p.scenes.len()})
}

pub fn call(root: &Path, name: &str, args: &Map<String, Value>) -> Result<Value> {
    let project = || -> Result<v::Project> { v::find(root, &req_str(args, "project")?) };
    Ok(match name {
        "video_list_projects" => {
            let list: Vec<Value> = v::list_projects(root)?
                .iter()
                .map(|p| {
                    json!({"id": p.id, "name": p.name, "aspect": p.aspect, "scenes": p.scenes.len(),
                           "length": v::round3(p.length()), "updated": p.updated})
                })
                .collect();
            json!({"projects": list})
        }
        "video_create_project" => {
            let p = v::create_project(root, &req_str(args, "name")?, opt_str(args, "aspect")?)?;
            p.summary(root)
        }
        "video_get_project" => project()?.summary(root),
        "video_set_aspect" => v::set_aspect(root, &project()?.id, &req_str(args, "aspect")?)?.summary(root),
        "video_add_scene" => {
            let id = project()?.id;
            let media = opt_str(args, "media_path")?.filter(|s| !s.trim().is_empty()).map(user_path);
            let (p, sc) = v::add_scene(
                root,
                &id,
                media.as_deref(),
                opt_str(args, "title")?,
                opt_str(args, "script")?,
                opt_index(args, "at")?,
            )?;
            scene_json(&p, &sc)
        }
        "video_update_scene" => {
            let id = project()?.id;
            let u = SceneUpdate {
                title: opt_str(args, "title")?.map(String::from),
                script: opt_str(args, "script")?.map(String::from),
                start: opt_f64(args, "start")?,
                end: opt_f64(args, "end")?,
                speed: opt_f64(args, "speed")?,
                clip_audio: opt_bool(args, "clip_audio")?,
                hold: opt_f64(args, "hold")?,
            };
            let (p, sc) = v::update_scene(root, &id, &req_str(args, "scene")?, &u)?;
            scene_json(&p, &sc)
        }
        "video_move_scene" => {
            let id = project()?.id;
            let to = opt_index(args, "to")?.context("missing required argument \"to\"")?;
            let p = v::move_scene(root, &id, &req_str(args, "scene")?, to)?;
            json!({"order": p.scenes.iter().map(|s| json!({"id": s.id, "title": s.title})).collect::<Vec<_>>()})
        }
        "video_remove_scene" => {
            let id = project()?.id;
            let (p, sc) = v::remove_scene(root, &id, &req_str(args, "scene")?)?;
            json!({"removed": sc.id, "title": sc.title, "scenes": p.scenes.len(), "project_length": v::round3(p.length()),
                   "note": "The user can undo this in the Video Editor."})
        }
        "video_delete_project" => {
            let p = project()?;
            if opt_bool(args, "confirm")? != Some(true) {
                bail!(
                    "not deleted: deleting {:?} removes its media, narration and exports for good. Ask the user first, \
                     then call again with confirm: true only if they agree.",
                    p.name
                );
            }
            v::delete_project(root, &p.id)?;
            json!({"deleted": p.id, "name": p.name})
        }
        "video_list_voices" => {
            let st = cs_tts::status();
            json!({
                "voices": cs_tts::voices(),
                "default": cs_tts::DEFAULT_VOICE,
                "model": {"ready": st.ready, "downloading": st.downloading, "received": st.received, "total": st.total, "error": st.error},
                "note": "English only. The first narration downloads the voice model if it isn't ready.",
            })
        }
        "video_generate_narration" => narrate(root, &project()?, args)?,
        "video_preview_frame" => preview(root, &project()?, args)?,
        "video_export" => export(root, &project()?, args)?,
        "video_job_status" => job_status(root, &req_str(args, "job")?)?,
        _ => bail!("unknown tool {name}"),
    })
}

fn export(root: &Path, p: &v::Project, args: &Map<String, Value>) -> Result<Value> {
    if p.scenes.is_empty() {
        bail!("the project has no scenes to export");
    }
    let mut a = Map::new();
    if let Some(aspect) = opt_str(args, "aspect")? {
        v::check_aspect(aspect)?;
        a.insert("aspect".into(), aspect.into());
    }
    let height = args.get("height").filter(|h| !h.is_null()).map(|h| h.as_u64().unwrap_or(0)).unwrap_or(1080);
    if height != 1080 && height != 720 {
        bail!("height must be 1080 or 720");
    }
    a.insert("height".into(), height.into());
    let stem = v::export_stem(opt_str(args, "name")?.filter(|n| !n.trim().is_empty()).unwrap_or(&p.name));
    let rel = format!("projects/{}/exports/{stem}.mp4", p.id);
    let overwrite = opt_bool(args, "overwrite")?.unwrap_or(false);
    if root.join(&rel).exists() && !overwrite {
        bail!(
            "not exported: {rel} already exists. Ask the user whether to replace it, then call again with overwrite: \
             true only if they agree, or pick another name."
        );
    }
    a.insert("name".into(), stem.into());
    a.insert("overwrite".into(), overwrite.into());
    let job = v::new_job(root, "export", &p.id, Value::Object(a))?;
    Ok(json!({"job": job.id, "state": job.state, "file": rel, "length": v::round3(p.length()),
              "note": "The Video Editor window renders the export; poll video_job_status. If it stays queued, the window isn't open: ask the user to open Tools → Video Editor in Commonshell."}))
}

fn preview(root: &Path, p: &v::Project, args: &Map<String, Value>) -> Result<Value> {
    let time = opt_f64(args, "time")?.context("missing required argument \"time\"")?;
    let total = p.length();
    if p.scenes.is_empty() {
        bail!("the project has no scenes yet");
    }
    if !(0.0..=total).contains(&time) {
        bail!("time must be between 0 and {} (the project's length)", v::round3(total));
    }
    let mut a = json!({"time": time});
    if let Some(w) = args.get("width").filter(|w| !w.is_null()) {
        let w = w.as_u64().filter(|w| (64..=1920).contains(w)).context("width must be 64–1920")?;
        a["width"] = w.into();
    }
    let job = v::new_job(root, "preview", &p.id, a)?;
    let deadline = std::time::Instant::now() + PREVIEW_WAIT;
    while std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(250));
        if let Ok(j) = v::read_job(root, &job.id)
            && (j.state == "done" || j.state == "failed")
        {
            break;
        }
    }
    job_status(root, &job.id)
}

fn job_status(root: &Path, id: &str) -> Result<Value> {
    let job = v::read_job(root, id)?;
    let mut out = serde_json::to_value(&job)?;
    let live = matches!(job.state.as_str(), "queued" | "running");
    if live && job.kind != "narrate" && job.state == "queued" && v::age_secs(&job.created) > WAIT_HINT_SECS {
        out["waiting"] = WAITING.into();
    }
    // The editor beats every 5 s while it renders; a window closed mid-job leaves it behind.
    if job.kind != "narrate" && job.state == "running" && v::age_secs(&job.updated) > EDITOR_STALE_SECS {
        out["waiting"] = "The Video Editor window that was rendering this closed. Ask the user to open Tools → Video \
                          Editor in Commonshell; it picks the job up again."
            .into();
    }
    let ours = RUNNING.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|r| r.contains(id));
    if live && job.kind == "narrate" && !ours && v::age_secs(&job.updated) > STALE_SECS {
        out["stalled"] = "This narration stopped when the Commonshell MCP server that ran it ended. Start it again with \
                          video_generate_narration."
            .into();
    }
    if job.state == "done"
        && let Some(file) = job.result.as_ref().and_then(|r| r["file"].as_str())
        && let Some(path) = v::data_file(root, file)
    {
        out["path"] = path.display().to_string().into();
        if job.kind == "preview" && path.is_file() {
            out["_image"] = json!({"data": v::base64_file(&path)?, "mimeType": "image/png"});
        }
    }
    Ok(out)
}

fn narrate(root: &Path, p: &v::Project, args: &Map<String, Value>) -> Result<Value> {
    let scene = req_str(args, "scene")?;
    let sc = p.scene(&scene)?;
    let voice = opt_str(args, "voice")?.filter(|s| !s.is_empty()).unwrap_or(cs_tts::DEFAULT_VOICE).to_string();
    if !cs_tts::voices().iter().any(|v| v.id == voice) {
        bail!("unknown voice {voice:?} (video_list_voices lists them)");
    }
    let speed = opt_f64(args, "speed")?.unwrap_or(1.0);
    if !(0.5..=2.0).contains(&speed) {
        bail!("speed must be between 0.5 and 2.0");
    }
    let text = opt_str(args, "text")?.map(str::trim).filter(|t| !t.is_empty());
    if text.is_none() && sc.script.trim().is_empty() {
        bail!("the scene has no script: pass text, or set the script with video_update_scene");
    }
    if let Some(t) = text {
        v::update_scene(root, &p.id, &scene, &SceneUpdate { script: Some(t.into()), ..Default::default() })?;
    }
    let mut a = json!({"scene": scene, "voice": voice, "speed": speed});
    if let Some(t) = text {
        a["text"] = t.into();
    }
    let job = v::new_job(root, "narrate", &p.id, a)?;
    RUNNING.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().insert(job.id.clone());
    let (root2, id, pid) = (root.to_path_buf(), job.id.clone(), p.id.clone());
    std::thread::spawn(move || {
        let res = run_narration(&root2, &id, &pid, &scene, &voice, speed);
        set_job(&root2, &id, |j| match res {
            Ok(result) => {
                j.state = "done".into();
                j.progress = 1.0;
                j.result = Some(result);
            }
            Err(e) => {
                j.state = "failed".into();
                j.error = Some(format!("{e:#}"));
            }
        });
        if let Some(r) = RUNNING.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            r.remove(&id);
        }
    });
    let st = cs_tts::status();
    Ok(json!({"job": job.id, "state": job.state,
              "note": if st.ready { "Poll video_job_status." } else { "The voice model (about 90 MB) downloads first; poll video_job_status." }}))
}

fn set_job(root: &Path, id: &str, f: impl FnOnce(&mut v::Job)) {
    let _g = JOB_WRITE.lock().unwrap_or_else(|e| e.into_inner());
    if let Err(e) = v::update_job(root, id, f) {
        eprintln!("video job {id}: {e:#}");
    }
}

fn run_narration(root: &Path, job: &str, project: &str, scene: &str, voice: &str, speed: f64) -> Result<Value> {
    set_job(root, job, |j| {
        j.state = "running".into();
        j.progress = 0.02;
    });
    // Keep the job file fresh (and show the download) while the model loads and speaks.
    let done = std::sync::Arc::new(AtomicBool::new(false));
    let beat = {
        let (done, root, job) = (done.clone(), root.to_path_buf(), job.to_string());
        std::thread::spawn(move || {
            while !done.load(Ordering::SeqCst) {
                std::thread::sleep(HEARTBEAT);
                if done.load(Ordering::SeqCst) {
                    break;
                }
                let st = cs_tts::status();
                set_job(&root, &job, |j| {
                    if j.state == "running" && st.downloading && st.total > 0 {
                        j.progress = 0.02 + 0.6 * (st.received as f64 / st.total as f64).min(1.0);
                    }
                });
            }
        })
    };
    let res = (|| {
        cs_tts::prepare_blocking().context("download the voice model")?;
        set_job(root, job, |j| j.progress = 0.7);
        let text = v::load(root, project)?.scene(scene)?.script.clone();
        if text.trim().is_empty() {
            bail!("the scene has no script");
        }
        let samples = cs_tts::speak(&text, voice, speed as f32)?;
        if samples.is_empty() {
            bail!("the voice produced no audio");
        }
        let wav = cs_tts::wav_bytes(&samples, cs_tts::SAMPLE_RATE);
        let (_, n) = v::save_narration(root, project, scene, &wav, &samples, cs_tts::SAMPLE_RATE, voice, speed)?;
        Ok(json!({"file": format!("projects/{project}/narration/{}", n.file), "duration": n.duration, "take": n.take, "scene": scene}))
    })();
    done.store(true, Ordering::SeqCst);
    let _ = beat.join();
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/commonshell/fixtures/video-editor")
            .join(name)
            .display()
            .to_string()
    }

    fn ok(root: &Path, name: &str, args: Value) -> Value {
        call(root, name, args.as_object().unwrap()).unwrap_or_else(|e| panic!("{name}: {e:#}"))
    }

    fn err(root: &Path, name: &str, args: Value) -> String {
        format!("{:#}", call(root, name, args.as_object().unwrap()).unwrap_err())
    }

    #[test]
    fn video_tools_edit_a_project() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert_eq!(tools().len(), NAMES.len());
        assert!(tools().iter().all(|t| is_tool(t["name"].as_str().unwrap())));
        let p = ok(root, "video_create_project", json!({"name": "Demo", "aspect": "9:16"}));
        let id = p["id"].as_str().unwrap().to_string();
        assert_eq!(p["aspect"], "9:16");
        let img = ok(root, "video_add_scene", json!({"project": id, "media_path": fixture("still.png"), "script": "Hi"}));
        let clip = ok(root, "video_add_scene", json!({"project": "Demo", "media_path": fixture("clip.mp4"), "at": 0}));
        let clip_id = clip["scene"]["id"].as_str().unwrap().to_string();
        let img_id = img["scene"]["id"].as_str().unwrap().to_string();
        assert_eq!(clip["scene"]["media"]["kind"], "video");
        let r = ok(root, "video_update_scene", json!({"project": id, "scene": clip_id, "start": 2, "end": 6, "speed": 2}));
        assert_eq!(r["scene"]["length"], 2.0);
        assert_eq!(r["project_length"], 5.0);
        assert!(err(root, "video_update_scene", json!({"project": id, "scene": clip_id, "speed": 8})).contains("between 0.25 and 4"));
        assert!(err(root, "video_update_scene", json!({"project": id, "scene": clip_id, "start": "x"})).contains("must be a number"));
        let g = ok(root, "video_get_project", json!({"project": id}));
        assert_eq!(g["length"], 5.0);
        assert_eq!(g["scenes"][0]["length"], 2.0);
        assert_eq!(g["scenes"][1]["starts_at"], 2.0);
        let m = ok(root, "video_move_scene", json!({"project": id, "scene": clip_id, "to": 1}));
        assert_eq!(m["order"][1]["id"], clip_id.as_str());
        let r = ok(root, "video_remove_scene", json!({"project": id, "scene": img_id}));
        assert_eq!(r["scenes"], 1);
        let l = ok(root, "video_list_projects", json!({}));
        assert_eq!(l["projects"][0]["length"], 2.0);

        // Narration: checked before a job starts.
        assert!(err(root, "video_generate_narration", json!({"project": id, "scene": clip_id})).contains("no script"));
        assert!(err(root, "video_generate_narration", json!({"project": id, "scene": clip_id, "voice": "zz", "text": "x"})).contains("unknown voice"));
        assert!(err(root, "video_generate_narration", json!({"project": id, "scene": clip_id, "speed": 3, "text": "x"})).contains("0.5 and 2.0"));

        // Deleting needs the user's yes.
        assert!(err(root, "video_delete_project", json!({"project": id, "confirm": false})).contains("Ask the user"));
        assert!(err(root, "video_delete_project", json!({"project": id})).contains("Ask the user"));
        assert!(v::load(root, &id).is_ok());
    }

    #[test]
    fn video_export_and_preview_jobs() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let p = ok(root, "video_create_project", json!({"name": "My demo!"}));
        let id = p["id"].as_str().unwrap().to_string();
        assert!(err(root, "video_export", json!({"project": id})).contains("no scenes"));
        ok(root, "video_add_scene", json!({"project": id, "media_path": fixture("still.png")}));
        assert!(err(root, "video_export", json!({"project": id, "height": 480})).contains("1080 or 720"));
        let e = ok(root, "video_export", json!({"project": id, "height": 720}));
        assert_eq!(e["file"], format!("projects/{id}/exports/My-demo.mp4"));
        let job = v::read_job(root, e["job"].as_str().unwrap()).unwrap();
        assert_eq!((job.kind.as_str(), job.state.as_str(), job.project.as_str()), ("export", "queued", id.as_str()));
        assert_eq!(job.args, json!({"height": 720, "name": "My-demo", "overwrite": false}));

        // The editor finishes it; a second export of that name needs overwrite.
        let file = root.join(format!("projects/{id}/exports/My-demo.mp4"));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"mp4").unwrap();
        v::update_job(root, &job.id, |j| {
            j.state = "done".into();
            j.result = Some(json!({"file": format!("projects/{id}/exports/My-demo.mp4"), "bytes": 3, "duration": 3.0}));
        })
        .unwrap();
        let s = ok(root, "video_job_status", json!({"job": job.id}));
        assert_eq!(s["path"], file.display().to_string());
        assert!(err(root, "video_export", json!({"project": id})).contains("already exists"));
        let e2 = ok(root, "video_export", json!({"project": id, "overwrite": true, "aspect": "1:1"}));
        let j2 = v::read_job(root, e2["job"].as_str().unwrap()).unwrap();
        assert_eq!(j2.args["aspect"], "1:1");

        // A queued job tells the agent to ask for the editor window.
        v::update_job(root, &j2.id, |j| j.created = "2020-01-01T00:00:00.000Z".into()).unwrap();
        assert_eq!(ok(root, "video_job_status", json!({"job": j2.id}))["waiting"], WAITING);
        let mut j = v::read_job(root, &j2.id).unwrap();
        j.state = "running".into();
        j.extra.insert("owner".into(), "editor-1".into());
        j.updated = "2020-01-01T00:00:00.000Z".into();
        v::write_job(root, &j).unwrap();
        let s = ok(root, "video_job_status", json!({"job": j2.id}));
        assert!(s["waiting"].as_str().unwrap().contains("closed"));
        assert_eq!(s["owner"], "editor-1");

        // Preview: answered with the picture when the editor renders it in time.
        assert!(err(root, "video_preview_frame", json!({"project": id, "time": 99})).contains("between 0 and 3"));
        let root2 = root.to_path_buf();
        let pid = id.clone();
        let editor = std::thread::spawn(move || {
            for _ in 0..40 {
                std::thread::sleep(Duration::from_millis(100));
                let Ok(entries) = std::fs::read_dir(root2.join("jobs")) else { continue };
                for e in entries.flatten() {
                    let Ok(j) = serde_json::from_slice::<v::Job>(&std::fs::read(e.path()).unwrap()) else { continue };
                    if j.kind == "preview" && j.state == "queued" {
                        let rel = format!("projects/{pid}/previews/{}.png", j.id);
                        let png = std::fs::read(fixture("still.png")).unwrap();
                        v::write_atomic(&root2.join(&rel), &png).unwrap();
                        v::update_job(&root2, &j.id, |j| {
                            j.state = "done".into();
                            j.result = Some(json!({"file": rel}));
                        })
                        .unwrap();
                        return;
                    }
                }
            }
        });
        let r = ok(root, "video_preview_frame", json!({"project": id, "time": 1.5, "width": 320}));
        editor.join().unwrap();
        assert_eq!(r["state"], "done");
        assert_eq!(r["args"]["time"], 1.5);
        assert_eq!(r["_image"]["mimeType"], "image/png");
        assert!(!r["_image"]["data"].as_str().unwrap().is_empty());
        assert!(err(root, "video_job_status", json!({"job": "nope"})).contains("no job"));
    }

    #[test]
    fn video_narration_job_left_behind_is_stalled() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let job = v::new_job(root, "narrate", "p", json!({"scene": "s"})).unwrap();
        v::update_job(root, &job.id, |j| j.state = "running".into()).unwrap();
        assert!(ok(root, "video_job_status", json!({"job": job.id})).get("stalled").is_none());
        let mut j = v::read_job(root, &job.id).unwrap();
        j.updated = "2020-01-01T00:00:00.000Z".into();
        v::write_job(root, &j).unwrap();
        assert!(ok(root, "video_job_status", json!({"job": job.id}))["stalled"].is_string());
    }
}
