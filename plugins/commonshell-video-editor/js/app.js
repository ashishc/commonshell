// Video Editor: scenes on the left, the selected scene on the stage, its
// script and narration under it (layout A in specs/ui/demo-studio-mockups.html).

import * as store from "./store.js";
import {
  ASPECTS, LEAD, MAX_SPEED, MIN_SPEED, SPEEDS, clamp, clipLength, fmt, newScene, offsets, parseTime,
  sceneLength, sourceTime, totalLength,
} from "./model.js";
import { Recorder, analyse, extFor, recordingType } from "./recorder.js";
import { exportMp4, exportSupport } from "./export.js";
import { ScreenRecorder, findCuts, loadVideo, nativeStart, nativeStop, nativeWait, screenSupported } from "./screen.js";
import * as tts from "./tts.js";
import { htmlScene, htmlSize } from "./html.js";
import { exportStem, startJobs } from "./jobs.js";

const $ = (id) => document.getElementById(id);
const LAST = "cs.video-editor.last";

// ---------- tiny DOM helper ----------
function h(tag, props = {}, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(props || {})) {
    if (v == null || v === false) continue;
    if (k === "class") el.className = v;
    else if (k === "style") el.style.cssText = v;
    else if (k.startsWith("on")) el.addEventListener(k.slice(2).toLowerCase(), v);
    else if (k in el && k !== "list") el[k] = v;
    else el.setAttribute(k, v === true ? "" : v);
  }
  for (const kid of kids.flat()) if (kid != null && kid !== false) el.append(kid.nodeType ? kid : String(kid));
  return el;
}

/** replaceChildren, skipping null/false children (which it would print as text). */
const put = (el, ...kids) => el.replaceChildren(...kids.flat().filter((k) => k != null && k !== false));

const ICONS = {
  play: '<polygon points="6 4 20 12 6 20 6 4"/>',
  stop: '<rect x="6" y="6" width="12" height="12" rx="1.5"/>',
  film: '<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M7 4v16M17 4v16M3 9h4M3 15h4M17 9h4M17 15h4"/>',
  plus: '<path d="M12 5v14M5 12h14"/>',
  x: '<path d="M6 6l12 12M18 6L6 18"/>',
  undo: '<path d="M9 14L4 9l5-5"/><path d="M4 9h11a5 5 0 010 10h-3"/>',
  down: '<path d="M6 9l6 6 6-6"/>',
  mic: '<rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5 11a7 7 0 0014 0M12 18v3"/>',
  image: '<rect x="3" y="4" width="18" height="16" rx="2"/><circle cx="9" cy="10" r="2"/><path d="M21 16l-5-5-9 9"/>',
  trash: '<path d="M4 7h16M10 11v6M14 11v6M6 7l1 13h10l1-13M9 7V4h6v3"/>',
  voice: '<path d="M4 10v4M8 7v10M12 4v16M16 8v8M20 11v2"/>',
  screen: '<rect x="3" y="4" width="18" height="12" rx="2"/><path d="M8 20h8M12 16v4"/>',
  expand: '<path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5"/>',
  shrink: '<path d="M9 4v5H4M15 4v5h5M9 20v-5H4M15 20v-5h5"/>',
  folder: '<path d="M3 7a2 2 0 012-2h4l2 2h8a2 2 0 012 2v8a2 2 0 01-2 2H5a2 2 0 01-2-2z"/>',
};
const icon = (name) => {
  const s = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  s.setAttribute("viewBox", "0 0 24 24");
  s.setAttribute("class", "i");
  s.innerHTML = ICONS[name];
  return s;
};

// ---------- state ----------
const S = {
  project: null,
  sel: null, // scene id
  past: [],
  future: [],
  rec: null, // { sceneId, phase: "count"|"rec", count }
  micError: null,
  play: null, // { all, index, startedAt, base }
  saving: null,
  dirty: false,
  thumbs: new Map(), // media file -> [dataURL]
  tts: null, // { sceneId, ctl }: making narration from the script
  ttsError: null, // { sceneId, text }
  voices: null, // from the host; null until loaded or when it has no text-to-speech
  batch: null, // { done, total, ctl }: "Narrate all scenes"
  agentJob: null, // { kind, progress }: a job an agent asked this window to run
  screen: null, // { rec, phase: "rec"|"split", progress, marks }: recording the screen
};
const recorder = new Recorder((level) => pushLevel(level));
let levels = [];

const scene = () => S.project?.scenes.find((s) => s.id === S.sel) ?? null;
const sceneIndex = () => S.project?.scenes.findIndex((s) => s.id === S.sel) ?? -1;
const mediaUrl = (file) => store.url(store.projectPath(S.project, `media/${file}`));
const narrationUrl = (file) => store.url(store.projectPath(S.project, `narration/${file}`));

// ---------- saving, undo ----------
function snapshot() {
  return JSON.stringify(S.project);
}
/** Change the project: undoable, saved shortly after, then redrawn. */
function change(fn, { undo = true, redraw = true } = {}) {
  if (undo) {
    S.past.push(snapshot());
    if (S.past.length > 200) S.past.shift();
    S.future = [];
  }
  fn(S.project);
  scheduleSave();
  if (redraw) render();
}
function scheduleSave() {
  S.dirty = true;
  clearTimeout(S.saving);
  S.saving = setTimeout(save, 350);
}
async function save() {
  clearTimeout(S.saving);
  if (!S.dirty) return;
  S.dirty = false;
  try {
    await store.saveProject(S.project);
    S.seen = S.project.updated;
  } catch (e) {
    toast(`Couldn't save: ${e.message}`);
  }
}
function undo() {
  if (!S.past.length) return;
  S.future.push(snapshot());
  S.project = JSON.parse(S.past.pop());
  if (!scene()) S.sel = S.project.scenes[0]?.id ?? null;
  scheduleSave();
  render();
}
function redo() {
  if (!S.future.length) return;
  S.past.push(snapshot());
  S.project = JSON.parse(S.future.pop());
  scheduleSave();
  render();
}

// Agents edit the same project.json through `cs mcp`: pick their changes up.
setInterval(async () => {
  if (!S.project || S.dirty || S.rec || S.play || S.tts) return;
  const fresh = await store.readJson(store.projectPath(S.project)).catch(() => null);
  if (fresh && fresh.updated && fresh.updated !== S.project.updated && fresh.updated !== S.seen) {
    S.past.push(snapshot());
    S.project = fresh;
    S.seen = fresh.updated;
    if (!scene()) S.sel = fresh.scenes[0]?.id ?? null;
    render();
    toast("Updated by an agent", "Undo", undo);
  }
}, 2000);

// ---------- toast ----------
let toastTimer;
function toast(text, action, fn) {
  const t = $("toast");
  put(t, h("span", {}, text), action ? h("button", { onclick: () => { t.classList.remove("show"); fn(); } }, action) : null);
  t.classList.add("show");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => t.classList.remove("show"), action ? 6000 : 3000);
}

// ---------- projects ----------
async function openProject(p) {
  await save();
  stopPlayback();
  S.project = p;
  S.seen = p.updated;
  S.past = [];
  S.future = [];
  S.sel = p.scenes[0]?.id ?? null;
  localStorage.setItem(LAST, p.id);
  render();
}
async function createProject(name = "Untitled video") {
  const p = store.newProject(name);
  await store.saveProject(p);
  await openProject(p);
}
async function start() {
  const all = await store.listProjects().catch((e) => {
    toast(`Couldn't read projects: ${e.message}`);
    return [];
  });
  const last = localStorage.getItem(LAST);
  const p = all.find((x) => x.id === last) ?? all[0];
  if (p) await openProject(p);
  else await createProject("My first video");
  // Back from a hot reload: the same scene stays selected.
  const sel = sessionStorage.getItem(RELOAD_SEL);
  sessionStorage.removeItem(RELOAD_SEL);
  if (sel && S.project.scenes.some((x) => x.id === sel)) { S.sel = sel; render(); }
}

// Hot reload: Commonshell reloads an open plugin when its installed files change
// (`cs plugin dev`, `cs plugin install`). Save first; never in the middle of a recording.
const RELOAD_SEL = "ve.reload.sel";
window.__csBeforeReload = async () => {
  if (S.rec || S.screen || S.tts || S.batch) {
    toast("A new version of the Video Editor is installed. Close and reopen it when you're done to use it.");
    return false;
  }
  stopPlayback();
  await save();
  if (S.sel) sessionStorage.setItem(RELOAD_SEL, S.sel);
};

// ---------- importing media ----------
function probeVideo(src) {
  return new Promise((resolve, reject) => {
    const v = h("video", { preload: "metadata", muted: true, src });
    v.onloadedmetadata = () => resolve({ duration: v.duration, width: v.videoWidth, height: v.videoHeight });
    v.onerror = () => reject(new Error("this video can't be played here"));
  });
}
async function importFiles(files, at = S.project.scenes.length) {
  const added = [];
  for (const file of files) {
    const kind = file.type.startsWith("video/") ? "video" : file.type.startsWith("image/") ? "image"
      : file.type === "text/html" || /\.html?$/i.test(file.name) ? "html" : null;
    if (!kind) {
      toast(`${file.name}: not an image, a video or an HTML page`);
      continue;
    }
    const name = store.mediaName(file);
    try {
      toast(`Adding ${file.name}…`);
      await store.write(store.projectPath(S.project, `media/${name}`), file, file.type || "text/html");
      let meta;
      let hold;
      if (kind === "html") {
        const [width, height] = htmlSize(S.project.aspect);
        const page = await htmlScene(mediaUrl(name), width, height);
        meta = { width, height };
        // Long enough for its animations to finish, then a moment to read it.
        hold = page.duration ? Math.min(60, Math.round((page.duration + 1) * 10) / 10) : 5;
      } else if (kind === "image") {
        const bmp = await createImageBitmap(file);
        meta = { width: bmp.width, height: bmp.height };
        bmp.close();
      } else {
        meta = await probeVideo(mediaUrl(name));
      }
      const title = file.name.replace(/\.[^.]+$/, "").replace(/[-_]+/g, " ").trim() || `Scene ${at + added.length + 1}`;
      const sc = newScene(store.newId(), { file: name, kind, ...meta }, title);
      if (hold) sc.hold = hold;
      added.push(sc);
    } catch (e) {
      toast(`${file.name}: ${e.message}`);
    }
  }
  if (!added.length) return;
  S.sel = added[0].id;
  change((p) => p.scenes.splice(at, 0, ...added));
  toast(added.length === 1 ? "Scene added" : `${added.length} scenes added`);
}
function pick(at) {
  const input = $("picker");
  input.value = "";
  input.onchange = () => {
    importFiles([...input.files], at);
    input.onchange = () => importFiles([...input.files]);
  };
  input.click();
}
function blankScene() {
  const sc = newScene(store.newId(), null, `Scene ${S.project.scenes.length + 1}`);
  change((p) => p.scenes.push(sc));
  S.sel = sc.id;
  render();
}

// ---------- film strip thumbnails for the trim bar ----------
function filmstrip(file, duration) {
  if (!S.thumbs.has(file)) {
    const job = makeFilmstrip(file, duration);
    job.catch(() => S.thumbs.delete(file));
    S.thumbs.set(file, job);
  }
  return S.thumbs.get(file);
}
async function makeFilmstrip(file, duration) {
  const v = h("video", { muted: true, preload: "auto", src: mediaUrl(file), playsInline: true });
  await new Promise((r, j) => { v.onloadeddata = r; v.onerror = () => j(new Error("can't read video")); });
  const c = document.createElement("canvas");
  c.width = 160;
  c.height = 90;
  const ctx = c.getContext("2d");
  const out = [];
  for (let i = 0; i < 10; i++) {
    v.currentTime = Math.min(duration - 0.05, (duration * (i + 0.5)) / 10);
    await new Promise((r) => (v.onseeked = r));
    ctx.drawImage(v, 0, 0, c.width, c.height);
    out.push(c.toDataURL("image/jpeg", 0.6));
  }
  v.removeAttribute("src");
  v.load();
  return out;
}

// ---------- scene thumbnails ----------
// A frame from inside the scene's own trim (not the file's first frame: scenes cut from one
// screen recording share a file), drawn once to a small JPEG and kept by file and time.
const posters = new Map(); // "file@t" -> dataURL | Promise
let posterQueue = Promise.resolve();
function posterTime(sc) {
  const { start, end } = sc.trim;
  // A little way in, so a frame on the cut itself (still the previous screen) isn't used.
  return Math.max(0, Math.min(end - 0.05, start + Math.min(1, (end - start) * 0.25)));
}
function posterImg(sc) {
  const key = `${sc.media.file}@${posterTime(sc).toFixed(2)}`;
  const img = h("img", { alt: "", draggable: false, "data-poster": key });
  const got = posters.get(key);
  if (typeof got === "string") img.src = got;
  else {
    const job = got || queuePoster(sc.media.file, posterTime(sc), key);
    job.then((url) => { for (const el of document.querySelectorAll(`img[data-poster="${CSS.escape(key)}"]`)) el.src = url; }, () => {});
  }
  return img;
}
const KIND_LABEL = { image: "Image", video: "Video", html: "HTML" };
/** When an HTML scene is shown still: once its animations are done (or 1 s in). */
const htmlStill = (sc) => Math.max(0, Math.min(sc.hold ?? 3, htmlDone.get(sc.media.file) ?? 1) - 0.01);
const htmlDone = new Map(); // file -> the longest animation's end
async function htmlPage(sc) {
  const [w, hh] = htmlSize(S.project.aspect);
  const page = await htmlScene(mediaUrl(sc.media.file), w, hh);
  if (page.duration != null) htmlDone.set(sc.media.file, page.duration);
  return page;
}
function htmlPoster(sc) {
  const key = `${sc.media.file}@html@${S.project.aspect}`;
  const img = h("img", { alt: "", draggable: false, "data-poster": key });
  const got = posters.get(key);
  if (typeof got === "string") img.src = got;
  else {
    const job = got || (async () => {
      const page = await htmlPage(sc);
      const c = document.createElement("canvas");
      c.width = 192;
      c.height = Math.round((192 * page.height) / page.width);
      await page.draw(c.getContext("2d"), htmlStill(sc), c.width, c.height);
      const url = c.toDataURL("image/jpeg", 0.75);
      posters.set(key, url);
      return url;
    })();
    posters.set(key, job);
    job.then((url) => { for (const el of document.querySelectorAll(`img[data-poster="${CSS.escape(key)}"]`)) el.src = url; }, () => posters.delete(key));
  }
  return img;
}
function queuePoster(file, t, key) {
  const job = (posterQueue = posterQueue.catch(() => {}).then(async () => {
    const v = h("video", { muted: true, preload: "auto", src: mediaUrl(file), playsInline: true });
    try {
      await new Promise((r, j) => { v.onloadeddata = r; v.onerror = () => j(new Error("can't read video")); });
      v.currentTime = Math.min(t, (v.duration || t) - 0.05);
      await new Promise((r) => (v.onseeked = r));
      const c = document.createElement("canvas");
      c.width = 192;
      c.height = Math.round((192 * (v.videoHeight || 9)) / (v.videoWidth || 16));
      c.getContext("2d").drawImage(v, 0, 0, c.width, c.height);
      const url = c.toDataURL("image/jpeg", 0.7);
      posters.set(key, url);
      return url;
    } finally { v.removeAttribute("src"); v.load(); }
  }));
  posters.set(key, job);
  job.catch(() => posters.delete(key));
  return job;
}

// ---------- recording ----------
function pushLevel(level) {
  levels.push(level);
  if (levels.length > 90) levels.shift();
  const w = document.querySelector("#dock .wave.live");
  if (w) drawWave(w, levels, 90);
  const pill = document.querySelector(".recpill .t");
  if (pill) pill.textContent = fmt(recorder.elapsed());
  const pr = document.querySelector(".prompter");
  if (pr) paintPrompter(pr, scene()?.script ?? "", recorder.elapsed());
}
function drawWave(el, peaks, n = peaks.length) {
  const bars = el.children.length === n ? [...el.children] : null;
  if (!bars) put(el, ...Array.from({ length: n }, () => h("i")));
  const list = [...el.children];
  for (let i = 0; i < n; i++) {
    const p = peaks[peaks.length - n + i] ?? 0;
    list[i].style.height = `${Math.max(2, p * 32)}px`;
  }
}
/** Words already said (about 2.6 a second) in gold, the rest dim. */
function paintPrompter(el, text, elapsed) {
  const words = text.trim().split(/\s+/).filter(Boolean);
  if (!words.length) {
    el.textContent = "No script for this scene. Speak freely, or type a script below first.";
    return;
  }
  const said = Math.min(words.length, Math.floor(elapsed * 2.6));
  put(el, 
    h("span", { class: "said" }, words.slice(0, said).join(" ")),
    said ? " " : "",
    h("span", { class: "now" }, words.slice(said, said + 1).join(" ")),
    " ",
    words.slice(said + 1).join(" "),
  );
}

async function startRecording() {
  const sc = scene();
  if (!sc || S.rec || S.tts || S.batch || S.screen) return;
  stopPlayback();
  S.micError = null;
  if (recordingType() === null) {
    S.micError = "This window can't record audio.";
    render();
    return;
  }
  try {
    await recorder.open();
  } catch (e) {
    S.micError =
      e?.name === "NotAllowedError"
        ? "Commonshell isn't allowed to use the microphone. Turn it on in System Settings → Privacy & Security → Microphone, then try again."
        : `Couldn't use the microphone: ${e.message || e}`;
    render();
    return;
  }
  S.rec = { sceneId: sc.id, phase: "count", count: 3 };
  levels = [];
  render();
  for (let c = 3; c >= 1; c--) {
    if (!S.rec) return;
    S.rec.count = c;
    renderStage();
    await new Promise((r) => setTimeout(r, 700));
  }
  if (!S.rec) return;
  S.rec.phase = "rec";
  await recorder.start();
  render();
}

async function stopRecording(keep = true) {
  const rec = S.rec;
  if (!rec) return;
  S.rec = null;
  const blob = rec.phase === "rec" ? await recorder.stop(keep) : null;
  recorder.close();
  render();
  if (!blob) return;
  const sc = S.project.scenes.find((s) => s.id === rec.sceneId);
  if (!sc) return;
  try {
    const { duration, peaks } = await analyse(blob);
    if (duration < 0.3) {
      toast("That take was too short; nothing was kept.");
      return;
    }
    const take = (sc.takes?.length ?? 0) + (sc.narration ? 1 : 0) + 1;
    const file = `${sc.id}-take${take}.${extFor(blob.type)}`;
    await store.write(store.projectPath(S.project, `narration/${file}`), blob, blob.type);
    change((p) => {
      const s = p.scenes.find((x) => x.id === sc.id);
      if (s.narration) (s.takes ??= []).push(s.narration);
      s.narration = { file, duration, peaks, take, source: "recording" };
    });
    toast(`Take ${take} saved · ${duration.toFixed(1)} s`, "Undo", undo);
  } catch (e) {
    toast(`Couldn't keep the take: ${e.message}`);
  }
}

// ---------- narration from the script (text-to-speech) ----------
const narrationCount = (sc) => (sc.takes?.length ?? 0) + (sc.narration ? 1 : 0);
const sceneVoice = () => S.project.voice || tts.DEFAULT_VOICE;
const sceneSpeed = () => S.project.ttsSpeed || 1;
const voiceName = (id) => {
  const v = S.voices?.find((x) => x.id === id);
  return v ? v.name : id;
};

/** Make sure the voice model is on this computer: ask before the one-time download. */
async function ensureModel() {
  let st;
  try {
    st = await tts.status();
  } catch (e) {
    toast(e.message);
    return false;
  }
  if (st.ready) return true;
  return new Promise((resolve) => {
    const size = st.total ? tts.mb(st.total) : `about ${tts.mb(tts.MODEL_SIZE)}`;
    const scrim = h("div", { class: "scrim" });
    const close = (ok) => { scrim.remove(); resolve(ok); };
    const bar = h("div", { class: "progress", hidden: true }, h("i"));
    const status = h("div", { class: "note" });
    const go = h("button", { class: "btn primary" }, `Download ${size.replace("about ", "")}`);
    const cancel = h("button", { class: "btn", onclick: () => close(false) }, "Cancel");
    const dlg = h("div", { class: "dialog", role: "dialog", "aria-label": "Download the voice model" },
      h("h3", {}, "Make narration from the script"),
      h("p", { class: "lede" }, `The first time, Commonshell downloads a voice model (Kokoro, ${size}). It runs on this computer: your script isn't sent anywhere.`),
      bar, status, h("div", { class: "actions" }, cancel, go));
    const paint = (s) => {
      bar.hidden = false;
      const f = s.total ? s.received / s.total : 0;
      bar.firstChild.style.width = `${Math.round(f * 100)}%`;
      status.className = "note";
      status.textContent = s.ready ? "Ready." : s.total ? `Downloading… ${tts.mb(s.received)} of ${tts.mb(s.total)}` : "Downloading…";
    };
    const download = async () => {
      go.disabled = true;
      go.textContent = "Downloading…";
      cancel.textContent = "Hide";
      cancel.title = "The download keeps going";
      try {
        if (!st.downloading) await tts.prepare();
        await tts.waitReady((s) => scrim.isConnected && paint(s));
        if (scrim.isConnected) close(true);
      } catch (e) {
        if (!scrim.isConnected) return;
        go.disabled = false;
        go.textContent = "Try again";
        cancel.textContent = "Cancel";
        status.className = "error";
        status.textContent = e.message;
        st = { downloading: false };
      }
    };
    go.onclick = download;
    scrim.append(dlg);
    $("overlay").append(scrim);
    // Escape (handled globally) removes the scrim: treat it as Cancel.
    new MutationObserver((_, obs) => { if (!scrim.isConnected) { obs.disconnect(); resolve(false); } }).observe($("overlay"), { childList: true });
    if (st.downloading) download();
    else go.focus();
  });
}

/** A file name for the next take that isn't on disk yet. */
async function freeNarrationName(sc, take, ext) {
  const taken = new Set((await store.listMaybe(store.projectPath(S.project, "narration")).catch(() => [])).map((e) => e.name));
  let n = take;
  while (taken.has(`${sc.id}-tts${n}.${ext}`)) n++;
  return `${sc.id}-tts${n}.${ext}`;
}

/** Speak the scene's script and keep it as the scene's narration (the old one becomes a take). */
async function makeNarration(sceneId, { quiet = false, signal } = {}) {
  const pid = S.project.id;
  const sc = S.project.scenes.find((s) => s.id === sceneId);
  const text = sc?.script.trim();
  if (!text) return false;
  if (text.length > tts.MAX_CHARS) {
    S.ttsError = { sceneId, text: `This script is too long to speak in one go (over ${tts.MAX_CHARS} letters). Split it over two scenes.` };
    render();
    return false;
  }
  const voice = sceneVoice();
  const speed = sceneSpeed();
  const ctl = new AbortController();
  signal?.addEventListener("abort", () => ctl.abort(), { once: true });
  S.tts = { sceneId, ctl };
  S.ttsError = null;
  render();
  try {
    const blob = await tts.speak(text, voice, speed, ctl.signal);
    const { duration, peaks } = await analyse(blob);
    if (S.project?.id !== pid) throw new Error("another project was opened meanwhile");
    const fresh = S.project.scenes.find((s) => s.id === sceneId);
    if (!fresh) throw new Error("the scene was deleted meanwhile");
    const take = narrationCount(fresh) + 1;
    const file = await freeNarrationName(fresh, take, "wav");
    await store.write(store.projectPath(S.project, `narration/${file}`), blob, "audio/wav");
    S.tts = null;
    change((p) => {
      const s = p.scenes.find((x) => x.id === sceneId);
      if (s.narration) (s.takes ??= []).push(s.narration);
      s.narration = { file, duration, peaks, take, source: "tts", voice, speed };
    });
    if (!quiet) toast(`Narration made · ${duration.toFixed(1)} s`, "Undo", undo);
    return true;
  } catch (e) {
    S.tts = null;
    if (e.name === "AbortError") {
      render();
      return false;
    }
    if (e.code === "not-ready" && !signal) {
      render();
      return (await ensureModel()) && makeNarration(sceneId, { quiet });
    }
    S.ttsError = { sceneId, text: e instanceof tts.TtsError ? e.message : `Couldn't make the narration: ${e.message}` };
    render();
    if (signal) throw e;
    return false;
  }
}

async function narrateOne() {
  const sc = scene();
  if (!sc || S.tts || S.batch || S.rec) return;
  stopPlayback();
  if (!(await ensureModel())) return;
  await makeNarration(sc.id);
}

/** Every scene that has a script but no narration, one after another. */
async function narrateAll() {
  if (S.tts || S.batch || S.rec) return;
  stopPlayback();
  const ids = S.project.scenes.filter((s) => !s.narration && s.script.trim()).map((s) => s.id);
  if (!ids.length) return;
  if (!(await ensureModel())) return;
  const ctl = new AbortController();
  S.batch = { done: 0, total: ids.length, ctl };
  renderBar();
  let made = 0;
  let failed = null;
  for (const id of ids) {
    if (ctl.signal.aborted) break;
    const sc = S.project.scenes.find((s) => s.id === id);
    if (!sc || sc.narration || !sc.script.trim()) { S.batch.done++; continue; }
    S.sel = id;
    try {
      if (await makeNarration(id, { quiet: true, signal: ctl.signal })) made++;
    } catch (e) {
      failed = e;
      break;
    }
    S.batch.done++;
    renderBar();
  }
  S.batch = null;
  render();
  if (failed) toast(`Stopped after ${made} ${made === 1 ? "scene" : "scenes"}: ${failed.message}`);
  else toast(ctl.signal.aborted ? `Stopped · ${made} narrated` : `${made} ${made === 1 ? "scene" : "scenes"} narrated`, made ? (made === 1 ? "Undo" : "Undo all") : null, () => { for (let i = 0; i < made; i++) undo(); });
}

function narrateMenu(anchor) {
  const p = S.project;
  const missing = p.scenes.filter((s) => !s.narration);
  const ready = missing.filter((s) => s.script.trim());
  menu(anchor, (m, close) => {
    m.append(h("div", { class: "head" }, "Scenes without narration"));
    for (const s of missing) {
      m.append(h("button", { class: "item", role: "menuitem", onclick: () => { close(); stopPlayback(); S.sel = s.id; render(); } },
        `${p.scenes.indexOf(s) + 1}. ${s.title}`, h("span", { class: "note" }, s.script.trim() ? "has a script" : "no script")));
    }
    if (S.voices) {
      m.append(h("hr"),
        h("button", { class: "item", role: "menuitem", disabled: !ready.length, onclick: () => { close(); narrateAll(); } },
          icon("voice"), ready.length ? `Narrate ${ready.length} ${ready.length === 1 ? "scene" : "scenes"} from the script` : "Write a script first to narrate from it",
          ready.length ? h("span", { class: "note" }, voiceName(sceneVoice())) : null));
    }
  });
}

// ---------- screen recording ----------
let screenTimer;
async function startScreen() {
  if (S.rec || S.screen || S.tts || S.batch) return;
  stopPlayback();
  // The desktop app's recorder first (macOS: the system's capture toolbar).
  const stamp = new Date().toISOString().slice(0, 16).replace(/[-:T]/g, "");
  const name = store.mediaName({ name: `screen-${stamp}.mov` });
  try {
    if (await nativeStart(store.projectPath(S.project, `media/${name}`))) {
      const ctl = new AbortController();
      S.screen = { native: true, phase: "rec", ctl };
      render();
      toast("Choose a screen, window or area in the toolbar, then press Record. Stop it with ⏹ in the menu bar.");
      const r = await nativeWait(ctl.signal);
      if (r.state !== "done") {
        S.screen = null;
        render();
        return toast("Screen recording cancelled");
      }
      return makeScenes(name, []);
    }
  } catch (e) {
    S.screen = null;
    render();
    return toast(e.message);
  }
  // Elsewhere: the webview's own screen picker.
  const rec = new ScreenRecorder();
  try {
    await rec.start(() => S.screen?.rec === rec && stopScreen());
  } catch (e) {
    return toast(e.name === "AbortError" ? "Screen recording cancelled" : `Can't record the screen (${e.name}): ${e.message}`);
  }
  S.screen = { rec, phase: "rec", marks: 0 };
  screenTimer = setInterval(() => {
    const t = document.querySelector("#bar .screentime");
    if (t && S.screen?.phase === "rec") t.textContent = fmt(S.screen.rec.elapsed, false);
  }, 250);
  render();
}
function markScreen() {
  if (S.screen?.phase !== "rec" || S.screen.native) return;
  S.screen.marks = S.screen.rec.mark();
  renderBar();
  toast(`Scene ${S.screen.marks + 1} starts here`);
}
async function stopScreen(keep = true) {
  const sc = S.screen;
  if (!sc || sc.phase !== "rec") return;
  if (sc.native) {
    // The host saves (or throws away) the file; startScreen's wait picks up the result.
    await nativeStop(!keep);
    if (!keep) sc.ctl.abort();
    return;
  }
  clearInterval(screenTimer);
  if (!keep) {
    sc.rec.cancel();
    S.screen = null;
    render();
    return toast("Screen recording discarded");
  }
  sc.phase = "split";
  sc.progress = 0;
  renderBar();
  try {
    const { blob, type, marks } = await sc.rec.stop();
    if (blob.size < 1000) throw new Error("nothing was recorded");
    const ext = type === "video/mp4" ? ".mp4" : ".webm";
    const stamp = new Date().toISOString().slice(0, 16).replace(/[-:T]/g, "");
    const name = store.mediaName({ name: `screen-${stamp}${ext}` });
    await store.write(store.projectPath(S.project, `media/${name}`), blob, type);
    await makeScenes(name, marks);
  } catch (e) {
    S.screen = null;
    render();
    toast(`Couldn't keep the recording: ${e.message}`);
  }
}

/** Splits the recording `name` (in the project's media) into scenes where the picture changes. */
async function makeScenes(name, marks) {
  const sc = (S.screen = { ...(S.screen || {}), phase: "split", progress: 0 });
  renderBar();
  try {
    const v = await loadVideo(mediaUrl(name));
    const duration = v.duration;
    const cuts = await findCuts(v, { marks, progress: (f) => { sc.progress = f; renderBar(); } });
    const media = { file: name, kind: "video", duration, width: v.videoWidth, height: v.videoHeight };
    v.removeAttribute("src");
    v.load();
    const edges = [0, ...cuts, duration];
    const at = S.project.scenes.length;
    const added = edges.slice(0, -1).map((start, i) => {
      const s = newScene(store.newId(), { ...media }, `Screen ${i + 1}`);
      s.trim = { start, end: edges[i + 1] };
      return s;
    });
    S.screen = null;
    S.sel = added[0].id;
    change((p) => p.scenes.splice(at, 0, ...added));
    toast(added.length === 1 ? "Your recording is a new scene. Write what to say, then narrate it." : `Made ${added.length} scenes from your recording. Narrate each one.`, "Undo", undo);
  } catch (e) {
    S.screen = null;
    render();
    toast(`Couldn't keep the recording: ${e.message}`);
  }
}

// ---------- full screen ----------
// The stage itself goes full screen: it stays in the page while scenes change, so Play all
// carries on in full screen. Esc (or the button, or F) leaves it.
const fullEl = () => document.fullscreenElement || document.webkitFullscreenElement || null;
function toggleFull() {
  if (fullEl()) return void (document.exitFullscreen || document.webkitExitFullscreen)?.call(document);
  const st = $("stage");
  const req = st.requestFullscreen || st.webkitRequestFullscreen;
  if (!req) return toast("This window can't go full screen.");
  Promise.resolve(req.call(st)).catch((e) => toast(`Couldn't go full screen: ${e.message}`));
}
/** Play all, in full screen. */
function playFull() {
  if (!fullEl()) toggleFull();
  if (!S.play?.all) { stopPlayback(); play(true); }
}
for (const ev of ["fullscreenchange", "webkitfullscreenchange"]) document.addEventListener(ev, () => render());
// In full screen the controls fade out until the pointer moves.
let idleTimer;
addEventListener("pointermove", () => {
  const st = $("stage");
  if (!st) return;
  st.classList.add("awake");
  clearTimeout(idleTimer);
  idleTimer = setTimeout(() => st.classList.remove("awake"), 2200);
});

// ---------- preview height ----------
// Drag the bar under the preview (or focus it and use the arrow keys) to make the preview
// taller or shorter; double-click puts it back to filling the space. Kept between visits.
const SPLIT = "ve.stage.h";
const MIN_STAGE = 140;
function stageMax() {
  const main = document.querySelector(".main");
  const others = [...main.children].filter((e) => e.id !== "stage" && e.id !== "split" && e.id !== "dock")
    .reduce((n, e) => n + e.offsetHeight, 0);
  return Math.max(MIN_STAGE, main.clientHeight - others - 90); // leave the script some room
}
function setStageHeight(px, keep = true) {
  const main = document.querySelector(".main");
  const st = $("stage");
  const sp = $("split");
  if (px == null) {
    main.classList.remove("sized");
    st.style.height = "";
    if (keep) localStorage.removeItem(SPLIT);
  } else {
    px = Math.round(clamp(px, MIN_STAGE, stageMax()));
    main.classList.add("sized");
    st.style.height = `${px}px`;
    if (keep) localStorage.setItem(SPLIT, String(px));
  }
  sp.setAttribute("aria-valuenow", String(st.offsetHeight));
  sp.setAttribute("aria-valuemin", String(MIN_STAGE));
  sp.setAttribute("aria-valuemax", String(stageMax()));
}
{
  const sp = $("split");
  sp.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    sp.setPointerCapture(e.pointerId);
    sp.classList.add("drag");
    const y0 = e.clientY, h0 = $("stage").offsetHeight;
    const move = (ev) => setStageHeight(h0 + ev.clientY - y0);
    const up = () => { sp.classList.remove("drag"); sp.removeEventListener("pointermove", move); sp.removeEventListener("pointerup", up); sp.removeEventListener("pointercancel", up); };
    sp.addEventListener("pointermove", move);
    sp.addEventListener("pointerup", up);
    sp.addEventListener("pointercancel", up);
  });
  sp.addEventListener("dblclick", () => setStageHeight(null));
  sp.addEventListener("keydown", (e) => {
    const step = e.shiftKey ? 80 : 20;
    const h0 = $("stage").offsetHeight;
    if (e.key === "ArrowUp") setStageHeight(h0 - step);
    else if (e.key === "ArrowDown") setStageHeight(h0 + step);
    else if (e.key === "Home") setStageHeight(MIN_STAGE);
    else if (e.key === "End") setStageHeight(stageMax());
    else if (e.key === "Enter" || e.key === "Escape") setStageHeight(null);
    else return;
    e.preventDefault();
    e.stopPropagation();
  });
  // A smaller window keeps the saved height only as far as it fits.
  addEventListener("resize", () => { const v = localStorage.getItem(SPLIT); if (v) setStageHeight(Number(v), false); });
  requestAnimationFrame(() => { const v = localStorage.getItem(SPLIT); setStageHeight(v ? Number(v) : null, false); });
}

// ---------- playback ----------
let rafId;
function stopPlayback() {
  if (!S.play) return;
  clearTimeout(S.play.audioTimer);
  S.play.audio?.pause();
  S.play = null;
  cancelAnimationFrame(rafId);
  const v = document.querySelector("#stage video");
  v?.pause();
  render();
  const sc = scene();
  const cv = document.querySelector("#stage canvas.htmlstage");
  if (sc?.media?.kind === "html" && cv) htmlPage(sc).then((page) => paintHtml(cv, page, htmlStill(sc))).catch(() => {});
}
function play(all) {
  if (S.rec) return;
  stopClipPreview(false);
  if (S.play) return stopPlayback();
  const scenes = S.project.scenes;
  if (!scenes.length) return;
  const index = all ? 0 : Math.max(0, sceneIndex());
  S.play = { all, index };
  playScene();
}
/** Play scene `index` from `at` seconds into it. If something is already playing, playback
 *  jumps there and keeps going (Play all carries on from that scene). */
function playFrom(index, at = 0) {
  if (S.rec || !S.project.scenes[index]) return;
  stopClipPreview(false);
  if (S.play) {
    S.play.index = index;
    playScene(at);
  } else {
    S.sel = S.project.scenes[index].id;
    S.play = { all: false, index };
    playScene(at);
  }
}
function playScene(at = 0) {
  const p = S.play;
  if (!p) return;
  const sc = S.project.scenes[p.index];
  cancelAnimationFrame(rafId);
  clearTimeout(p.audioTimer);
  S.sel = sc.id;
  render();
  at = clamp(at, 0, Math.max(0, sceneLength(sc) - 0.05));
  p.startedAt = performance.now() - at * 1000;
  p.audio?.pause();
  p.audio = null;
  const v = document.querySelector("#stage video");
  if (v) {
    v.currentTime = sourceTime(sc, at);
    v.playbackRate = sc.speed || 1;
    v.preservesPitch = true;
    v.muted = !sc.clipAudio;
    v.play().catch(() => {});
  }
  if (sc.narration) {
    const a = new Audio(narrationUrl(sc.narration.file));
    p.audio = a;
    const into = at - LEAD;
    if (into >= sc.narration.duration) { /* past the end of the narration */ }
    else if (into > 0) {
      a.addEventListener("loadedmetadata", () => { a.currentTime = (performance.now() - p.startedAt) / 1000 - LEAD; }, { once: true });
      a.play().catch(() => {});
    } else p.audioTimer = setTimeout(() => S.play?.audio === a && a.play().catch(() => {}), -into * 1000);
  }
  const len = sceneLength(sc);
  const base = p.all ? offsets(S.project)[p.index] : 0;
  const tick = () => {
    if (S.play !== p) return;
    const local = (performance.now() - p.startedAt) / 1000;
    if (v && !v.paused && v.currentTime >= sc.trim.end - 0.02) v.pause(); // hold on the last frame
    if (v) moveClipHead(v.currentTime);
    if (sc.media?.kind === "html") {
      const cv = document.querySelector("#stage canvas.htmlstage");
      if (cv) htmlPage(sc).then((page) => paintHtml(cv, page, local)).catch(() => {});
    }
    const t = document.querySelector("#stage .playtime");
    if (t) t.textContent = `${fmt(base + local)} / ${fmt(p.all ? totalLength(S.project) : len)}`;
    const head = document.querySelector("#strip .head");
    if (head) placeHead(head, offsets(S.project)[p.index] + local);
    // Narration never gets cut off: if its audio is still playing past the planned end (slow start), wait for it, up to 3 s.
    const talking = p.audio && !p.audio.ended && !p.audio.paused && p.audio.currentTime > 0 && local < len + 3;
    if (local >= len && !talking) {
      if (p.all && p.index < S.project.scenes.length - 1) {
        p.index++;
        playScene();
      } else stopPlayback();
      return;
    }
    rafId = requestAnimationFrame(tick);
  };
  rafId = requestAnimationFrame(tick);
}
// One HTML frame at a time: while one is being drawn, newer requests replace the waiting one.
const htmlBusy = new WeakMap(); // canvas -> { next }
function paintHtml(cv, page, t) {
  const st = htmlBusy.get(cv);
  if (st) { st.next = t; return; }
  const run = { next: null };
  htmlBusy.set(cv, run);
  (async () => {
    let at = t;
    for (;;) {
      if (cv.width !== page.width) { cv.width = page.width; cv.height = page.height; }
      await page.draw(cv.getContext("2d"), at).catch(() => {});
      if (run.next == null) break;
      at = run.next;
      run.next = null;
    }
    htmlBusy.delete(cv);
  })();
}
function placeHead(head, t) {
  const segs = [...document.querySelectorAll("#strip .seg2")];
  const starts = offsets(S.project);
  let i = starts.findLastIndex((s) => s <= t);
  if (i < 0) i = 0;
  const seg = segs[i];
  if (!seg) return;
  const frac = clamp((t - starts[i]) / sceneLength(S.project.scenes[i]), 0, 1);
  const strip = $("strip").getBoundingClientRect();
  const r = seg.getBoundingClientRect();
  head.style.left = `${r.left - strip.left + r.width * frac}px`;
}

// ---------- export ----------
async function openExport() {
  stopPlayback();
  await save();
  const support = await exportSupport();
  const scrim = h("div", { class: "scrim", onclick: (e) => e.target === scrim && !busy && scrim.remove() });
  let busy = false;
  let aspect = S.project.aspect || "16:9";
  let height = 1080;
  const name = h("input", { class: "name", value: S.project.name.replace(/[^\w -]+/g, "").trim() || "video" });
  const segAspect = h("div", { class: "seg" }, Object.keys(ASPECTS).map((a) =>
    h("button", { class: a === aspect ? "on" : "", onclick: (e) => { aspect = a; [...e.target.parentNode.children].forEach((b) => b.classList.toggle("on", b === e.target)); } }, a)));
  const segQ = h("div", { class: "seg" }, [1080, 720].map((q) =>
    h("button", { class: q === height ? "on" : "", onclick: (e) => { height = q; [...e.target.parentNode.children].forEach((b) => b.classList.toggle("on", b === e.target)); } }, `${q}p`)));
  const bar = h("div", { class: "progress", hidden: true }, h("i"));
  const status = h("div", { class: "note" }, `${S.project.scenes.length} ${S.project.scenes.length === 1 ? "scene" : "scenes"} · ${fmt(totalLength(S.project))}` +
    (support.ok && !support.audio ? " · this window can't encode sound, so the MP4 will be silent" : ""));
  const go = h("button", { class: "btn primary", disabled: !support.ok || !S.project.scenes.length }, "Export");
  const cancel = h("button", { class: "btn", onclick: () => (busy ? ctl.abort() : scrim.remove()) }, "Cancel");
  const actions = h("div", { class: "actions" }, cancel, go);
  const ctl = new AbortController();
  const dlg = h("div", { class: "dialog", role: "dialog", "aria-label": "Export MP4" },
    h("h3", {}, "Export MP4"),
    h("div", { class: "opts" }, h("span", { class: "note" }, "File name"), name, h("span", { class: "note" }, "Shape"), segAspect, h("span", { class: "note" }, "Quality"), segQ),
    support.ok ? null : h("div", { class: "error" }, support.why),
    bar, status, actions);
  go.onclick = async () => {
    busy = true;
    go.disabled = true;
    bar.hidden = false;
    status.textContent = "Exporting…";
    try {
      const blob = await exportMp4(S.project, {
        aspect, height, signal: ctl.signal,
        onProgress: (f) => {
          bar.firstChild.style.width = `${Math.round(f * 100)}%`;
          status.textContent = `Exporting… ${Math.round(f * 100)}%`;
        },
      });
      // Never replace an earlier export: add -2, -3… when the name is taken.
      const taken = new Set((await store.listMaybe(store.projectPath(S.project, "exports"))).map((e) => e.name));
      const stem = exportStem(name.value);
      let file = `${stem}.mp4`;
      for (let n = 2; taken.has(file); n++) file = `${stem}-${n}.mp4`;
      const rel = store.projectPath(S.project, `exports/${file}`);
      await store.write(rel, blob, "video/mp4");
      busy = false;
      const vid = h("video", { controls: true, src: store.url(rel) + `?v=${Date.now()}` });
      put(dlg, 
        h("h3", {}, "Exported"),
        vid,
        h("div", { class: "note" }, `${file} · ${(blob.size / 1e6).toFixed(1)} MB`),
        h("div", { class: "actions" },
          h("button", { class: "btn", onclick: () => store.reveal(rel).catch((e) => toast(e.message)) }, icon("folder"), "Show in folder"),
          h("button", { class: "btn primary", onclick: () => scrim.remove() }, "Done")),
      );
    } catch (e) {
      busy = false;
      go.disabled = false;
      status.textContent = e.name === "AbortError" ? "Cancelled." : `Export failed: ${e.message}`;
      status.className = e.name === "AbortError" ? "note" : "error";
    }
  };
  scrim.append(dlg);
  $("overlay").append(scrim);
  name.focus();
  name.select();
}

// ---------- menus ----------
function menu(anchor, build) {
  const close = () => {
    m.remove();
    document.removeEventListener("pointerdown", outside, true);
  };
  const outside = (e) => !m.contains(e.target) && close();
  const m = h("div", { class: "menu", role: "menu" });
  m.onkeydown = (e) => { if (e.key === "Escape") { e.stopPropagation(); close(); anchor.focus(); } };
  build(m, close);
  const r = anchor.getBoundingClientRect();
  m.style.left = `${r.left}px`;
  m.style.top = `${r.bottom + 4}px`;
  $("overlay").append(m);
  // Open upwards when there isn't room below (the rail's Add button near the bottom).
  if (r.bottom + 4 + m.offsetHeight > innerHeight - 8 && r.top - 4 - m.offsetHeight > 8) m.style.top = `${r.top - 4 - m.offsetHeight}px`;
  m.querySelector("button:not(:disabled)")?.focus();
  setTimeout(() => document.addEventListener("pointerdown", outside, true));
}
// What a new scene starts from: files, a screen recording, or nothing yet.
function addMenu(anchor) {
  menu(anchor, (m, close) => {
    m.append(h("div", { class: "head" }, "Add a scene"),
      h("button", { class: "item", role: "menuitem", "data-add": "files", onclick: () => { close(); pick(); } },
        icon("image"), "Images or video clips…", h("span", { class: "note" }, "or drop them")),
      screenSupported()
        ? h("button", { class: "item", role: "menuitem", "data-add": "screen", disabled: !!S.screen, onclick: () => { close(); startScreen(); } },
          icon("screen"), "Record screen", h("span", { class: "note" }, "scenes made for you"))
        : null,
      h("button", { class: "item", role: "menuitem", "data-add": "blank", onclick: () => { close(); blankScene(); } },
        icon("plus"), "Blank scene", h("span", { class: "note" }, "add a picture later")));
  });
}
async function projectMenu(anchor) {
  const all = await store.listProjects().catch(() => []);
  menu(anchor, (m, close) => {
    m.append(h("div", { class: "head" }, "Projects"));
    for (const p of all) {
      m.append(h("button", { class: `item ${p.id === S.project.id ? "on" : ""}`, role: "menuitem", onclick: () => { close(); openProject(p); } },
        p.name, h("span", { class: "note" }, `${p.scenes.length} ${p.scenes.length === 1 ? "scene" : "scenes"}`)));
    }
    m.append(h("hr"),
      h("button", { class: "item", role: "menuitem", onclick: () => { close(); createProject(); } }, icon("plus"), "New project"),
      h("button", { class: "item", role: "menuitem", onclick: () => { close(); rename(); } }, "Rename…"),
      h("button", { class: "item", role: "menuitem", onclick: () => { close(); store.reveal(store.projectPath(S.project, "project.json")).catch((e) => toast(e.message)); } }, icon("folder"), "Show project folder"));
  });
}
function rename() {
  const input = h("input", { class: "name", value: S.project.name });
  const scrim = h("div", { class: "scrim" });
  const ok = () => {
    const v = input.value.trim();
    if (v) change((p) => (p.name = v));
    scrim.remove();
  };
  input.onkeydown = (e) => { if (e.key === "Enter") ok(); else if (e.key === "Escape") scrim.remove(); };
  scrim.append(h("div", { class: "dialog" }, h("h3", {}, "Rename project"), input,
    h("div", { class: "actions" }, h("button", { class: "btn", onclick: () => scrim.remove() }, "Cancel"), h("button", { class: "btn primary", onclick: ok }, "Rename"))));
  $("overlay").append(scrim);
  input.select();
}

// ---------- render ----------
function render() {
  if (!S.project) return;
  renderBar();
  renderRail();
  renderStage();
  renderClip();
  renderDock();
  renderStrip();
}

function renderBar() {
  const p = S.project;
  const missing = p.scenes.filter((s) => !s.narration).length;
  const projBtn = h("button", { class: "proj", title: "Projects", onclick: (e) => projectMenu(e.currentTarget) }, h("span", {}, p.name), icon("down"));
  put($("bar"), 
    h("div", { class: "brand" }, h("span", { class: "mark" }, icon("film")), "Video Editor"),
    h("span", { class: "sep" }, "/"), projBtn,
    h("span", { class: "sp" }),
    S.screen?.phase === "rec" && S.screen.native
      ? h("span", { class: "pill rec screenrec", role: "status" }, h("span", { class: "dot" }), "Recording screen · stop with ⏹ in the menu bar",
          h("button", { class: "pillbtn", title: "Stop and make scenes", onclick: () => stopScreen() }, "Stop"),
          h("button", { class: "pillbtn", title: "Throw this recording away", onclick: () => stopScreen(false) }, "Discard"))
      : S.screen?.phase === "rec"
      ? h("span", { class: "pill rec screenrec", role: "status" }, h("span", { class: "dot" }), "Recording screen ",
          h("span", { class: "screentime" }, fmt(S.screen.rec.elapsed, false)),
          S.screen.marks ? ` · ${S.screen.marks + 1} scenes` : "",
          h("button", { class: "pillbtn", title: "Start a new scene here (M)", onclick: markScreen }, "New scene here"),
          h("button", { class: "pillbtn", title: "Stop and make scenes (Esc)", onclick: () => stopScreen() }, "Stop"),
          h("button", { class: "pillbtn", title: "Throw this recording away", onclick: () => stopScreen(false) }, "Discard"))
      : S.screen?.phase === "split"
        ? h("span", { class: "pill warn", role: "status" }, `Making scenes from your recording… ${Math.round((S.screen.progress || 0) * 100)}%`)
        : null,
    S.agentJob ? h("span", { class: "pill agent", role: "status", title: "An agent asked this window to do this" }, h("span", { class: "dot" }),
      `${S.agentJob.kind === "export" ? "Exporting" : "Making a preview"} for an agent…${S.agentJob.kind === "export" ? ` ${Math.round(S.agentJob.progress * 100)}%` : ""}`) : null,
    S.batch
      ? h("span", { class: "pill warn", role: "status" }, `Narrating ${Math.min(S.batch.done + 1, S.batch.total)} of ${S.batch.total}…`,
          h("button", { class: "pillbtn", onclick: () => S.batch?.ctl.abort() }, "Stop"))
      : p.scenes.length
        ? missing
          ? h("button", { class: "pill warn", title: "Which scenes, and narrate them from their scripts", onclick: (e) => narrateMenu(e.currentTarget) },
              `${missing} ${missing === 1 ? "scene needs" : "scenes need"} narration`, icon("down"))
          : h("span", { class: "pill ok" }, "✓ All scenes narrated")
        : null,
    h("span", { class: "time", title: "Length" }, fmt(totalLength(p))),
    S.voices && p.scenes.some((s) => !s.narration && s.script.trim())
      ? h("button", { class: "btn", disabled: !!S.rec || !!S.tts || !!S.batch, onclick: () => narrateAll(), title: "Make narration from the script for every scene that has none" }, icon("voice"), "Narrate all from scripts")
      : null,
    h("button", { class: "btn", disabled: !p.scenes.length || !!S.rec, onclick: () => play(true) }, icon(S.play?.all ? "stop" : "play"), S.play?.all ? "Stop" : "Play all"),
    h("button", { class: "btn icon", "data-act": "play-full", disabled: !p.scenes.length || !!S.rec, onclick: playFull, title: "Play all in full screen (F for full screen)", "aria-label": "Play all in full screen" }, icon("expand")),
    h("button", { class: "btn primary", disabled: !p.scenes.length || !!S.rec, onclick: openExport }, "Export MP4"),
  );
}

let dragId = null;
function renderRail() {
  const rail = $("rail");
  const p = S.project;
  const cards = p.scenes.map((sc, i) => {
    const status = S.rec?.sceneId === sc.id
      ? h("span", { class: "pill rec" }, h("span", { class: "dot" }), "Recording")
      : sc.narration
        ? h("span", { class: "pill ok" }, `✓ ${sceneLength(sc).toFixed(1)} s`)
        : h("span", { class: "pill" }, "No narration");
    const thumb = sc.media
      ? h("div", { class: "thumb" },
          sc.media.kind === "image"
            ? h("img", { src: mediaUrl(sc.media.file), alt: "", loading: "lazy", draggable: false })
            : sc.media.kind === "html" ? htmlPoster(sc) : posterImg(sc),
          h("span", { class: "kind" }, KIND_LABEL[sc.media.kind] ?? "Video"))
      : h("div", { class: "thumb empty" }, icon("image"));
    const card = h("div", {
      class: `scene ${sc.id === S.sel ? "on" : ""}`, role: "button", tabIndex: 0, draggable: !S.rec,
      "aria-label": `Scene ${i + 1}: ${sc.title}`, "aria-current": sc.id === S.sel ? "true" : null,
      onclick: () => { if (S.rec) return; if (S.play) return playFrom(i); S.sel = sc.id; render(); },
      onkeydown: (e) => {
        if (e.key === "Enter") e.currentTarget.click();
        else if (e.altKey && (e.key === "ArrowUp" || e.key === "ArrowDown") && !S.rec) {
          e.preventDefault(); e.stopPropagation();
          const to = i + (e.key === "ArrowUp" ? -1 : 1);
          if (to < 0 || to >= S.project.scenes.length) return;
          change((pr) => { const [m] = pr.scenes.splice(i, 1); pr.scenes.splice(to, 0, m); });
          requestAnimationFrame(() => document.querySelectorAll("#rail .scene")[to]?.focus());
        }
      },
      title: "Drag to reorder, or Alt+↑/↓",
      ondragstart: (e) => { dragId = sc.id; e.dataTransfer.effectAllowed = "move"; e.currentTarget.classList.add("dragging"); },
      ondragend: () => { dragId = null; render(); },
      ondragover: (e) => { if (dragId) { e.preventDefault(); e.currentTarget.classList.add("drop-before"); } },
      ondragleave: (e) => e.currentTarget.classList.remove("drop-before"),
      ondrop: (e) => {
        if (!dragId) return;
        e.preventDefault();
        e.stopPropagation();
        const from = p.scenes.findIndex((s) => s.id === dragId);
        if (from === i || from === i - 1 + (from < i ? 1 : 0)) return render();
        change((pr) => {
          const [m] = pr.scenes.splice(from, 1);
          pr.scenes.splice(from < i ? i - 1 : i, 0, m);
        });
      },
    },
      h("span", { class: "n" }, i + 1), thumb,
      h("div", { class: "info" }, h("span", { class: "t", title: sc.title }, sc.title), status),
      h("button", {
        class: `playone ${S.play && S.play.index === i ? "on" : ""}`, disabled: !!S.rec,
        title: S.play && S.play.index === i ? "Stop" : "Play this scene",
        "aria-label": `${S.play && S.play.index === i ? "Stop" : "Play"} scene ${i + 1}`,
        onclick: (e) => { e.stopPropagation(); if (S.play && S.play.index === i) stopPlayback(); else playFrom(i); },
      }, icon(S.play && S.play.index === i ? "stop" : "play")),
      h("button", { class: "del", title: "Delete scene", "aria-label": `Delete scene ${i + 1}`, onclick: (e) => { e.stopPropagation(); removeScene(sc.id); } }, icon("x")),
    );
    return card;
  });
  const add = h("button", { class: "add", onclick: (e) => addMenu(e.currentTarget), disabled: !!S.rec, "aria-haspopup": "menu" },
    "+ Add scene", h("span", { class: "note" }, "images, clips, HTML pages or a screen recording"));
  put(rail, ...cards, add);
}

function removeScene(id) {
  const i = S.project.scenes.findIndex((s) => s.id === id);
  change((p) => p.scenes.splice(i, 1));
  if (S.sel === id) S.sel = S.project.scenes[Math.min(i, S.project.scenes.length - 1)]?.id ?? null;
  render();
  toast("Scene deleted", "Undo", undo);
}

let stageKey = "";
function renderStage() {
  const stage = $("stage");
  const p = S.project;
  const sc = scene();
  if (!p.scenes.length) {
    stageKey = "";
    const drop = h("div", { class: "drop" },
      h("p", { style: "margin:0 0 12px;font-size:15px;color:var(--fg)" }, "Drop images or video clips here, or record your screen"),
      h("div", { class: "row" },
        h("button", { class: "btn primary", onclick: () => pick() }, icon("image"), "Add images, clips or pages…"),
        screenSupported() ? h("button", { class: "btn", onclick: startScreen, title: "Record a screen or window; scenes are made where the picture changes" }, icon("screen"), "Record screen") : null,
        h("button", { class: "btn ghost", onclick: blankScene, title: "A scene with no picture yet (black)" }, "Blank scene")));
    drop.ondragover = (e) => { e.preventDefault(); drop.classList.add("over"); };
    drop.ondragleave = () => drop.classList.remove("over");
    drop.ondrop = (e) => { e.preventDefault(); drop.classList.remove("over"); importFiles([...e.dataTransfer.files]); };
    put(stage, h("div", { class: "welcome" },
      h("h2", {}, "Make a demo video in three steps"),
      h("ol", {}, h("li", {}, "Add images, clips or HTML pages, or record your screen: each becomes a scene."), h("li", {}, "Write what you'll say, then Record it or let a voice read it."), h("li", {}, "Press Export MP4.")),
      drop));
    return;
  }
  const ratio = { "9:16": "r9x16", "1:1": "r1x1" }[p.aspect] ?? "";
  const key = `${sc?.id}|${sc?.media?.file}|${ratio}`;
  let frame = stage.querySelector(".frame");
  if (key !== stageKey || !frame) {
    stageKey = key;
    let media;
    if (!sc?.media) media = h("div", { class: "blank" }, sc ? "No picture in this scene. Add one below, or record narration over black." : "");
    else if (sc.media.kind === "image") media = h("img", { src: mediaUrl(sc.media.file), alt: sc.title });
    else if (sc.media.kind === "html") {
      media = h("canvas", { class: "htmlstage", "aria-label": sc.title });
      htmlPage(sc).then((page) => {
        media.width = page.width;
        media.height = page.height;
        if (!S.play) return paintHtml(media, page, htmlStill(sc));
      }).catch((e) => toast(`${sc.title}: ${e.message}`));
    }
    else {
      media = h("video", { src: mediaUrl(sc.media.file), muted: true, playsInline: true, preload: "auto" });
      media.addEventListener("loadedmetadata", () => { if (!S.play) media.currentTime = sc.trim.start; }, { once: true });
      media.addEventListener("seeked", () => moveClipHead(media.currentTime));
    }
    frame = h("div", { class: `frame ${ratio}` }, media);
    put(stage, frame);
  }
  // Overlays (recording, playback) are redrawn every time.
  frame.querySelectorAll(".prompter,.recpill,.countin,.playtime,.fsctl").forEach((e) => e.remove());
  if (sc && S.rec?.sceneId === sc.id) {
    const pr = h("div", { class: "prompter" });
    paintPrompter(pr, sc.script, 0);
    frame.append(pr);
    if (S.rec.phase === "count") frame.append(h("div", { class: "countin" }, h("span", {}, S.rec.count)));
    else frame.append(h("div", { class: "recpill" }, h("span", { class: "dot" }), h("span", { class: "t" }, "0:00.0")));
  }
  if (S.play) frame.append(h("div", { class: "playtime" }, "0:00.0"));
  if (!S.rec) {
    const full = !!fullEl();
    frame.append(h("div", { class: "fsctl" },
      full ? h("button", { class: "fsbtn", "data-act": "fs-play", title: S.play ? "Stop" : "Play all", "aria-label": S.play ? "Stop" : "Play all", onclick: () => (S.play ? stopPlayback() : play(true)) }, icon(S.play ? "stop" : "play")) : null,
      h("button", { class: "fsbtn", "data-act": "fullscreen", title: full ? "Exit full screen (Esc)" : "Full screen (F)", "aria-label": full ? "Exit full screen" : "Full screen", onclick: toggleFull }, icon(full ? "shrink" : "expand"))));
  }
}

function renderClip() {
  const bar = $("clipbar");
  const sc = scene();
  if (!sc || S.rec) return put(bar, );
  if (!sc.media) {
    put(bar, h("span", { class: "lab" }, "Picture"),
      h("button", { class: "btn sm", onclick: () => replaceMedia(sc) }, icon("image"), "Add image or video"));
    return;
  }
  if (sc.media.kind === "image" || sc.media.kind === "html") {
    const isHtml = sc.media.kind === "html";
    const hold = h("input", { value: (sc.hold ?? 3).toFixed(1), "aria-label": isHtml ? "Show the page for (seconds)" : "Show image for (seconds)", inputMode: "decimal" });
    hold.onchange = () => {
      const v = parseFloat(hold.value);
      if (!(v > 0 && v <= 600)) return hold.classList.add("bad");
      change((p) => (p.scenes.find((s) => s.id === sc.id).hold = v));
    };
    const len = sceneLength(sc);
    put(bar, h("span", { class: "lab" }, isHtml ? "HTML" : "Image"),
      isHtml ? h("button", { class: "btn sm", "data-act": "play-scene", onclick: () => playFrom(sceneIndex()), title: "Play this scene" }, icon("play"), "Play") : null,
      h("label", { class: "field" }, h("span", { class: "note" }, "Show for (s)"), hold),
      h("span", { class: "length", title: `The scene lasts ${len.toFixed(1)} s` + (sc.narration && len > (sc.hold ?? 3) ? ", as long as its narration" : "") +
        (isHtml ? ". Its CSS animations play; scripts don't run, and only what's inside the file shows." : "") }, `${len.toFixed(1)} s`),
      h("span", { class: "sp" }),
      h("button", { class: "btn ghost sm", onclick: () => replaceMedia(sc) }, "Replace…"));
    return;
  }
  // Video: trim + speed.
  const D = sc.media.duration;
  const trim = h("div", { class: "trim", title: "Drag the gold handles to set where the clip starts and ends" });
  const film = h("div", { class: "film" });
  filmstrip(sc.media.file, D).then((imgs) => put(film, ...imgs.map((src) => h("img", { src, alt: "" })))).catch(() => {});
  const outL = h("div", { class: "out" });
  const outR = h("div", { class: "out" });
  const sel = h("div", { class: "sel" });
  // Each handle carries its time in a bubble; double-click the bubble (or the handle) to type one.
  const tagL = h("button", { class: "tag start", "data-act": "start-time", title: "Clip start: double-click to type a time" });
  const tagR = h("button", { class: "tag end", "data-act": "end-time", title: "Clip end: double-click to type a time" });
  const hl = h("div", { class: "h", role: "slider", "aria-label": "Clip start", title: "Drag to set where the clip starts; double-click to type", tabIndex: 0 }, tagL);
  const hr = h("div", { class: "h", role: "slider", "aria-label": "Clip end", title: "Drag to set where the clip ends; double-click to type", tabIndex: 0 }, tagR);
  const ph = h("div", { class: "ph", hidden: true });
  trim.append(film, outL, outR, sel, ph, hl, hr);
  // Click the filmstrip to see that moment in the preview (the white line marks it).
  film.style.cursor = "pointer";
  trim.addEventListener("pointerdown", (e) => {
    if (e.target.closest(".h") || S.play) return;
    stopClipPreview();
    const r = trim.getBoundingClientRect();
    seekPreview(clamp(((e.clientX - r.left) / r.width) * D, 0, D));
  });
  const playClip = h("button", { class: "btn sm", "data-act": "play-clip", title: "Play just this clip, from its start to its end (without narration)" },
    icon(clipPrev?.id === sc.id ? "stop" : "play"), clipPrev?.id === sc.id ? "Stop" : "Play clip");
  playClip.onclick = () => (clipPrev?.id === sc.id ? stopClipPreview() : startClipPreview(sc, local));
  const length = h("span", { class: "length" });
  const local = { ...sc.trim };
  const paint = () => {
    const a = (local.start / D) * 100;
    const b = (local.end / D) * 100;
    outL.style.cssText = `left:0;width:${a}%`;
    outR.style.cssText = `left:${b}%;right:0`;
    sel.style.cssText = `left:${a}%;width:${b - a}%`;
    hl.style.left = `${a}%`;
    hr.style.left = `${b}%`;
    // Near an edge a bubble turns inwards, so it stays over the filmstrip.
    tagL.classList.toggle("flip", a < 12 && b - a > 24);
    tagR.classList.toggle("flip", b > 88 && b - a > 24);
    hl.setAttribute("aria-valuenow", local.start.toFixed(1));
    hr.setAttribute("aria-valuenow", local.end.toFixed(1));
    if (!tagL.querySelector("input")) tagL.textContent = fmt(local.start);
    if (!tagR.querySelector("input")) tagR.textContent = fmt(local.end);
    const len = (local.end - local.start) / (sc.speed || 1);
    // Just the length; the details are in its tooltip.
    const holds = sc.narration && sc.narration.duration + LEAD > len;
    length.textContent = `${len.toFixed(1)} s`;
    length.title = `The clip plays for ${len.toFixed(1)} s` +
      (sc.speed !== 1 ? ` (${(local.end - local.start).toFixed(1)} s of video at ${sc.speed}×)` : "") +
      (holds ? `. The narration is longer, so its last frame stays on screen until the narration ends.` : "");
  };
  const commit = () => (local.start === sc.trim.start && local.end === sc.trim.end) ? null : change((p) => (p.scenes.find((s) => s.id === sc.id).trim = { ...local }), { redraw: false });
  const seekPreview = (t) => {
    const v = document.querySelector("#stage video");
    if (v && !S.play) v.currentTime = t;
    moveClipHead(t);
  };
  const drag = (which) => (e) => {
    if (e.target.closest("input")) return;
    e.preventDefault();
    const r = trim.getBoundingClientRect();
    let moved = false;
    const move = (ev) => {
      moved = true;
      const t = clamp(((ev.clientX - r.left) / r.width) * D, 0, D);
      if (which === "start") local.start = clamp(t, 0, local.end - 0.1);
      else local.end = clamp(t, local.start + 0.1, D);
      paint();
      seekPreview(which === "start" ? local.start : local.end);
    };
    const up = () => {
      removeEventListener("pointermove", move);
      removeEventListener("pointerup", up);
      if (!moved) return; // a click (or the first half of a double-click) changes nothing
      commit();
      renderBar();
      renderStrip();
    };
    addEventListener("pointermove", move);
    addEventListener("pointerup", up);
  };
  hl.onpointerdown = drag("start");
  hr.onpointerdown = drag("end");
  const nudge = (which) => (e) => {
    const step = e.shiftKey ? 1 : 0.1;
    const d = e.key === "ArrowLeft" ? -step : e.key === "ArrowRight" ? step : 0;
    if (!d) return;
    e.preventDefault();
    if (which === "start") local.start = clamp(local.start + d, 0, local.end - 0.1);
    else local.end = clamp(local.end + d, local.start + 0.1, D);
    paint();
    seekPreview(which === "start" ? local.start : local.end);
    commit();
  };
  hl.onkeydown = nudge("start");
  hr.onkeydown = nudge("end");
  const editTime = (which) => (e) => {
    e?.preventDefault?.();
    e?.stopPropagation?.();
    const tag = which === "start" ? tagL : tagR;
    if (tag.querySelector("input")) return;
    const input = h("input", { class: "tagin", "aria-label": which === "start" ? "Start time" : "End time", value: fmt(local[which]), inputMode: "decimal" });
    put(tag, input);
    input.focus();
    input.select();
    let done = false;
    const close = () => { done = true; tag.textContent = fmt(local[which]); };
    const ok = () => {
      if (done) return;
      const t = parseTime(input.value);
      const good = t != null && (which === "start" ? t >= 0 && t < local.end : t > local.start && t <= D + 0.05);
      if (!good) {
        input.classList.add("bad");
        toast(which === "start" ? "Start must be before the end" : `End must be after the start and within ${fmt(D)}`);
        return input.focus();
      }
      local[which] = Math.min(t, D);
      close();
      paint();
      seekPreview(local[which]);
      commit();
      renderBar();
      renderStrip();
    };
    input.onkeydown = (ev) => {
      ev.stopPropagation();
      if (ev.key === "Enter") ok();
      else if (ev.key === "Escape") close();
    };
    input.onpointerdown = (ev) => ev.stopPropagation();
    // Leaving the field with a bad time puts the last good one back.
    input.onblur = () => setTimeout(() => { if (!done) { if (input.classList.contains("bad")) close(); else ok(); } });
  };
  for (const [el, w] of [[tagL, "start"], [tagR, "end"], [hl, "start"], [hr, "end"]]) el.addEventListener("dblclick", editTime(w));
  tagL.onkeydown = (e) => { if (e.key === "Enter") editTime("start")(e); };
  tagR.onkeydown = (e) => { if (e.key === "Enter") editTime("end")(e); };
  // Speed.
  const custom = h("input", { "aria-label": "Custom speed", placeholder: "×", value: SPEEDS.includes(sc.speed) ? "" : String(sc.speed) });
  const setSpeed = (v) => {
    if (!(v >= MIN_SPEED && v <= MAX_SPEED)) {
      custom.classList.add("bad");
      return toast(`Speed must be between ${MIN_SPEED}× and ${MAX_SPEED}×`);
    }
    change((p) => (p.scenes.find((s) => s.id === sc.id).speed = Math.round(v * 100) / 100));
  };
  custom.onchange = () => setSpeed(parseFloat(custom.value));
  const speed = h("div", { class: "seg", role: "group", "aria-label": "Speed" },
    SPEEDS.map((v) => h("button", { class: sc.speed === v ? "on" : "", onclick: () => setSpeed(v) }, `${v}×`)), custom);
  const sound = h("label", { class: "toggle", title: "Play the clip's own sound (quieter under narration)" },
    h("input", { type: "checkbox", checked: !!sc.clipAudio, onchange: (e) => change((p) => (p.scenes.find((s) => s.id === sc.id).clipAudio = e.target.checked)) }),
    "Clip sound");
  put(bar, 
    h("span", { class: "lab" }, "Clip"), playClip, length, trim,
    h("div", { class: "field" }, h("span", { class: "note" }, "Speed"), speed),
    sound);
  paint();
  const v = document.querySelector("#stage video");
  if (v && v.readyState >= 1) moveClipHead(v.currentTime);
}

// The clip box's own preview: play the trimmed part (start → end, at its speed) in the
// stage, with a white line moving over the filmstrip. Stops at the end, or on Stop.
let clipPrev = null; // { id, raf }
function moveClipHead(t) {
  const sc = scene();
  const ph = document.querySelector("#clipbar .trim .ph");
  if (!ph || !sc?.media?.duration) return;
  ph.hidden = false;
  ph.style.left = `${clamp(t / sc.media.duration, 0, 1) * 100}%`;
}
function startClipPreview(sc, trim = sc.trim) {
  if (S.play || S.rec) return;
  const v = document.querySelector("#stage video");
  if (!v) return;
  stopClipPreview(false);
  clipPrev = { id: sc.id };
  v.currentTime = trim.start;
  v.playbackRate = sc.speed || 1;
  v.preservesPitch = true;
  v.muted = !sc.clipAudio;
  v.play().catch(() => {});
  const tick = () => {
    if (!clipPrev || clipPrev.id !== sc.id || !v.isConnected) return stopClipPreview();
    moveClipHead(v.currentTime);
    const end = trim.end;
    if (v.currentTime >= end - 0.02 || v.ended) {
      v.pause();
      v.currentTime = end;
      moveClipHead(end);
      return stopClipPreview();
    }
    clipPrev.raf = requestAnimationFrame(tick);
  };
  clipPrev.raf = requestAnimationFrame(tick);
  renderClip();
}
function stopClipPreview(redraw = true) {
  if (!clipPrev) return;
  cancelAnimationFrame(clipPrev.raf);
  clipPrev = null;
  const v = document.querySelector("#stage video");
  v?.pause();
  if (redraw && document.querySelector('#clipbar [data-act="play-clip"]')) renderClip();
}

async function replaceMedia(sc) {
  const input = $("picker");
  input.value = "";
  input.multiple = false;
  input.onchange = async () => {
    input.multiple = true;
    const file = input.files[0];
    if (!file) return;
    const at = S.project.scenes.findIndex((s) => s.id === sc.id);
    const before = S.project.scenes.length;
    await importFiles([file], at);
    if (S.project.scenes.length === before + 1) {
      // Keep this scene's words and narration on the new picture.
      const fresh = S.project.scenes[at];
      change((p) => {
        p.scenes.splice(at, 1);
        const s = p.scenes.find((x) => x.id === sc.id);
        Object.assign(s, { media: fresh.media, trim: fresh.trim, speed: 1 }, fresh.media.kind === "html" ? { hold: fresh.hold } : {});
      }, { undo: false });
      S.sel = sc.id;
      render();
    }
  };
  input.click();
}

let scriptTimer;
function renderDock() {
  const dock = $("dock");
  const sc = scene();
  if (!sc) return put(dock, );
  const recording = S.rec?.sceneId === sc.id;
  const title = h("input", { class: "titlein", value: sc.title, "aria-label": "Scene title", disabled: recording });
  title.onchange = () => change((p) => (p.scenes.find((s) => s.id === sc.id).title = title.value.trim() || "Untitled scene"));
  const script = h("textarea", { value: sc.script, placeholder: "What you'll say in this scene. It scrolls over the picture while you record.", "aria-label": "Script", disabled: recording });
  let first = true;
  let wasEmpty = !sc.script.trim();
  const wordsText = (text) => {
    const words = text.trim() ? text.trim().split(/\s+/).length : 0;
    return words ? `${words} ${words === 1 ? "word" : "words"} · about ${(words / 2.6).toFixed(1)} s to read` : "The script is optional, but a teleprompter helps.";
  };
  const wordsNote = h("div", { class: "note" }, wordsText(sc.script));
  script.oninput = () => {
    // One undo step per pause in typing (the snapshot is taken before this keystroke).
    if (first) { S.past.push(snapshot()); S.future = []; first = false; }
    sc.script = script.value;
    wordsNote.textContent = wordsText(sc.script);
    // The "Make narration from script" button follows an empty / non-empty script.
    if (!sc.script.trim() !== wasEmpty) {
      wasEmpty = !wasEmpty;
      dock.querySelector(".tts")?.replaceWith(ttsPanel(sc, S.tts?.sceneId === sc.id) ?? "");
    }
    clearTimeout(scriptTimer);
    scriptTimer = setTimeout(() => (first = true), 1200);
    scheduleSave();
  };
  const left = h("div", {}, title, script, wordsNote);

  const recBtn = recording
    ? h("button", { class: "btn rec", onclick: () => stopRecording(true) }, h("span", { class: "dot" }), S.rec.phase === "count" ? "Get ready…" : "Stop")
    : h("button", { class: "btn rec", onclick: startRecording, disabled: !!S.rec || !!S.play || !!S.tts || !!S.batch }, h("span", { class: "dot" }), sc.narration ? "Re-record" : "Record");
  const wave = h("div", { class: `wave ${recording ? "live" : sc.narration ? "" : "idle"}` });
  if (recording) drawWave(wave, levels, 90);
  else drawWave(wave, sc.narration?.peaks ?? Array(48).fill(0.05), sc.narration?.peaks?.length ?? 48);
  const info = sc.narration
    ? h("div", { class: "row note" }, sc.narration.source === "tts" ? `${voiceName(sc.narration.voice)} voice · ${sc.narration.duration.toFixed(1)} s` : `Take ${sc.narration.take} · ${sc.narration.duration.toFixed(1)} s`,
        sc.takes?.length ? ` · ${sc.takes.length} earlier ${sc.takes.length === 1 ? "take" : "takes"} kept` : "",
        h("span", { class: "sp" }),
        h("button", { class: "btn ghost sm", title: "Play this scene", onclick: () => play(false) }, icon(S.play && !S.play.all ? "stop" : "play"), S.play && !S.play.all ? "Stop" : "Play"),
        sc.takes?.length ? h("button", { class: "btn ghost sm", title: "Go back to the previous take", onclick: () => previousTake(sc.id) }, icon("undo"), "Previous take") : null,
        h("button", { class: "btn ghost sm", title: "Remove the narration", "aria-label": "Remove narration", onclick: () => { change((p) => { const s = p.scenes.find((x) => x.id === sc.id); s.narration = s.takes?.pop() ?? null; }); toast("Narration removed", "Undo", undo); } }, icon("trash")))
    : h("div", { class: "row note" }, recording ? (S.rec.phase === "rec" ? "Recording… press Space to stop, Esc to cancel" : "Starting in a moment…") : "No narration yet",
        h("span", { class: "sp" }),
        !recording && sc.media ? h("button", { class: "btn ghost sm", onclick: () => play(false) }, icon("play"), "Play") : null);
  const making = S.tts?.sceneId === sc.id;
  const right = h("div", { class: "take" },
    h("div", { class: "row" }, recBtn, !recording ? h("span", { class: "kbd" }, "Space") : h("span", { class: "kbd" }, "Esc"), h("span", { class: "note" }, recording ? "to cancel" : "3-2-1 count-in")),
    wave, info,
    S.micError ? h("div", { class: "error" }, S.micError) : null,
    recording ? null : ttsPanel(sc, making));
  put(dock, left, right);
}

/** "Or use a voice": voice, speed, and Make narration from script. */
function ttsPanel(sc, making) {
  if (!S.voices) return null;
  const empty = !sc.script.trim();
  const busy = !!S.tts || !!S.batch || !!S.rec;
  const voice = h("select", { "aria-label": "Voice", disabled: busy,
    onchange: (e) => change((p) => (p.voice = e.target.value), { undo: false, redraw: false }) },
    tts.voiceGroups(S.voices).map(({ label, list }) =>
      h("optgroup", { label }, list.map((v) => h("option", { value: v.id, selected: v.id === sceneVoice() }, v.name)))));
  const speed = h("select", { "aria-label": "Speaking speed", title: "Speaking speed", disabled: busy,
    onchange: (e) => change((p) => (p.ttsSpeed = Number(e.target.value)), { undo: false, redraw: false }) },
    tts.TTS_SPEEDS.map((v) => h("option", { value: v, selected: v === sceneSpeed() }, `${v}×`)));
  const go = making
    ? h("button", { class: "btn sm", onclick: () => S.tts?.ctl.abort(), title: "Stop" }, h("span", { class: "spin" }), "Making narration…")
    : h("button", { class: "btn sm", disabled: empty || busy, onclick: narrateOne },
        icon("voice"), sc.narration ? "Make it again from script" : "Make narration from script");
  const err = S.ttsError?.sceneId === sc.id ? h("div", { class: "error" }, S.ttsError.text) : null;
  return h("div", { class: "tts" },
    h("div", { class: "row" }, h("span", { class: "lab" }, "Or use a voice"), h("span", { class: "sp" }), voice, speed),
    h("div", { class: "row" }, go, empty && !making ? h("span", { class: "note" }, "Write a script first") : null),
    err);
}

function previousTake(id) {
  change((p) => {
    const s = p.scenes.find((x) => x.id === id);
    if (!s.takes?.length) return;
    const prev = s.takes.pop();
    s.takes.unshift(s.narration);
    s.narration = prev;
  });
}

function renderStrip() {
  const p = S.project;
  const total = totalLength(p) || 1;
  const segs = p.scenes.map((sc, i) =>
    h("button", {
      class: `seg2 ${sc.narration ? "done" : ""} ${sc.id === S.sel ? "on" : ""}`,
      style: `flex:${sceneLength(sc) / total} 1 0`,
      title: `${i + 1}. ${sc.title} · ${sceneLength(sc).toFixed(1)} s${sc.narration ? "" : " · no narration"}`,
      "aria-label": `Scene ${i + 1}, ${sceneLength(sc).toFixed(1)} seconds`,
      onclick: (e) => {
        if (S.rec) return;
        if (!S.play) { S.sel = sc.id; return render(); }
        const r = e.currentTarget.getBoundingClientRect();
        playFrom(i, ((e.clientX - r.left) / r.width) * sceneLength(sc));
      },
    }));
  put($("strip"), ...segs, p.scenes.length ? h("span", { class: "total" }, fmt(totalLength(p))) : h("span", { class: "note" }, "Your scenes will line up here."), ...(S.play ? [h("div", { class: "head" })] : []));
}

// ---------- global input ----------
const typing = (e) => /^(INPUT|TEXTAREA|SELECT)$/.test(e.target.tagName) || e.target.isContentEditable;
// A focused control (button, link, slider) keeps Space/Delete for itself; scene cards don't.
const onControl = (e) => !e.target.classList?.contains("scene") && !!e.target.closest?.("button, a, [role=slider], [role=separator], [role=menuitem], [role=button]");
addEventListener("keydown", (e) => {
  if (document.querySelector(".scrim")) {
    if (e.key === "Escape") document.querySelector(".scrim")?.remove();
    return;
  }
  const mod = e.metaKey || e.ctrlKey;
  if (mod && e.key.toLowerCase() === "z" && !typing(e)) {
    e.preventDefault();
    return e.shiftKey ? redo() : undo();
  }
  if (typing(e)) return;
  if (S.screen) {
    if (S.screen.phase === "rec" && e.key.toLowerCase() === "m") markScreen();
    else if (S.screen.phase === "rec" && e.key === "Escape") stopScreen();
    return;
  }
  if ((e.code === "Space" || e.key === "Backspace" || e.key === "Delete") && onControl(e)) return;
  if (e.code === "Space") {
    e.preventDefault();
    if (S.tts || S.batch) return;
    if (S.rec) stopRecording(true);
    else startRecording();
  } else if (e.key === "Escape" && S.rec) stopRecording(false);
  else if (e.key === "Escape" && fullEl()) return; // the browser leaves full screen; playback goes on
  else if (e.key === "Escape" && S.play) stopPlayback();
  else if (e.key.toLowerCase() === "f" && !mod && !e.altKey && S.project?.scenes.length && !S.rec) { e.preventDefault(); toggleFull(); }
  else if ((e.key === "ArrowDown" || e.key === "ArrowUp") && !S.rec) {
    const i = clamp(sceneIndex() + (e.key === "ArrowDown" ? 1 : -1), 0, S.project.scenes.length - 1);
    if (S.project.scenes[i]) { e.preventDefault(); if (S.play) playFrom(i); else { S.sel = S.project.scenes[i].id; render(); } }
  } else if ((e.key === "Backspace" || e.key === "Delete") && S.sel && !S.rec) removeScene(S.sel);
  else if (e.key.toLowerCase() === "p" && !mod) play(e.shiftKey);
});

// Dropping files anywhere adds scenes (at the end), except on a scene card, which reorders.
const rail = $("rail");
rail.addEventListener("dragover", (e) => {
  if (dragId || !e.dataTransfer.types.includes("Files")) return;
  e.preventDefault();
  rail.classList.add("drop");
});
rail.addEventListener("dragleave", (e) => e.target === rail && rail.classList.remove("drop"));
rail.addEventListener("drop", (e) => {
  rail.classList.remove("drop");
  if (dragId || !e.dataTransfer.files.length) return;
  e.preventDefault();
  importFiles([...e.dataTransfer.files]);
});
addEventListener("dragover", (e) => e.preventDefault());
addEventListener("drop", (e) => e.preventDefault());
addEventListener("beforeunload", () => { if (S.dirty) save(); });
addEventListener("resize", () => S.play && renderStrip());

// Files chosen without going through pick() (or after it) still become scenes.
$("picker").onchange = () => importFiles([...$("picker").files]);

start();
tts.voices().then((v) => {
  S.voices = v;
  if (S.project) renderDock(), renderBar();
});

// Agents' export and preview jobs (jobs/<id>.json) run in this window.
startJobs({
  flush: async (id) => { if (S.project?.id === id) await save(); },
  onActivity: (a) => {
    const was = S.agentJob;
    S.agentJob = a;
    // Repaint the bar when the indicator appears, goes, or moves a whole percent.
    if (!a || !was || Math.round(a.progress * 100) !== Math.round(was.progress * 100)) S.project && renderBar();
  },
});

// For tests and agents driving the window.
window.__videoEditor = { state: S, undo, redo, importFiles, sceneLength, clipLength, sourceTime, makeNarration, narrateAll };
