// Jobs from agents. `cs mcp` writes jobs/<id>.json in the plugin's folder:
//   { id, kind: "export"|"preview"|"narrate", project, args,
//     state: "queued"|"running"|"done"|"failed", progress (0..1), result, error, created, updated }
// An open editor window runs the queued "export" and "preview" jobs (cs runs
// "narrate" itself): it claims a job by writing state "running" with its
// `owner`, reports progress about every 10 %, and finishes with "done" and a
// result, or "failed" and an error in plain words.

import * as store from "./store.js";
import { ASPECTS, totalLength } from "./model.js";
import { exportMp4, exportSupport, frameSize, renderFrame } from "./export.js";

const POLL = 2000;
const HEARTBEAT = 10_000;
const STALE = 60_000; // a "running" job nobody has touched for this long is taken over
const KINDS = new Set(["export", "preview"]);
const me = `window-${store.newId()}`;

/** The file stem an export is saved under: the Export dialog's rule. */
export const exportStem = (name) =>
  (String(name ?? "").replace(/\.mp4$/i, "").replace(/[^\w -]+/g, "").trim() || "video").replace(/\s+/g, "-");

class JobError extends Error {}

/**
 * Start polling. hooks:
 *   flush(projectId)  save pending edits first when that project is open
 *   onActivity(null | { kind, progress })  for the indicator
 */
export function startJobs(hooks = {}) {
  const finished = new Set(); // names of jobs seen done/failed, never read again
  let busy = false;
  const tick = async () => {
    if (busy) return;
    busy = true;
    try {
      const entries = (await store.listMaybe("jobs").catch(() => [])).filter((e) => !e.dir && e.name.endsWith(".json") && !finished.has(e.name));
      entries.sort((a, b) => (a.modified || "").localeCompare(b.modified || ""));
      for (const e of entries) {
        const path = `jobs/${e.name}`;
        const job = await store.readJson(path).catch(() => null);
        if (!job || typeof job !== "object") continue;
        if (job.state === "done" || job.state === "failed") {
          finished.add(e.name);
          continue;
        }
        if (!KINDS.has(job.kind)) continue;
        const stale = job.state === "running" && job.owner !== me && Date.now() - Date.parse(job.updated || 0) > STALE;
        if (job.state !== "queued" && !stale) continue;
        if (await claim(path, job)) {
          await run(path, job, hooks);
          finished.add(e.name);
          break; // one at a time; look again on the next tick
        }
      }
    } finally {
      busy = false;
    }
  };
  setInterval(tick, POLL);
  setTimeout(tick, 300);
}

async function update(path, job, fields) {
  Object.assign(job, fields, { updated: new Date().toISOString() });
  await store.writeJson(path, job);
}

/** Write "running" with our name, then read it back: another window may have claimed it too. */
async function claim(path, job) {
  await update(path, job, { state: "running", owner: me, progress: 0, error: null, result: null });
  await new Promise((r) => setTimeout(r, 250));
  const again = await store.readJson(path).catch(() => null);
  return again?.owner === me && again.state === "running";
}

async function run(path, job, hooks) {
  let last = 0;
  let cur = 0;
  let lastWrite = Date.now();
  let writing = null;
  const progress = (f) => {
    cur = f;
    hooks.onActivity?.({ kind: job.kind, progress: f });
    const due = f - last >= 0.1 || Date.now() - lastWrite > HEARTBEAT;
    if (!due || writing) return;
    last = f;
    lastWrite = Date.now();
    writing = update(path, job, { progress: Math.round(f * 100) / 100 }).catch(() => {}).finally(() => (writing = null));
  };
  const heartbeat = setInterval(() => progress(cur), HEARTBEAT / 2);
  hooks.onActivity?.({ kind: job.kind, progress: 0 });
  try {
    const project = await loadProject(job.project, hooks);
    const args = job.args && typeof job.args === "object" ? job.args : {};
    const result = job.kind === "export" ? await runExport(project, args, progress) : await runPreview(project, args);
    clearInterval(heartbeat);
    await writing;
    await update(path, job, { state: "done", progress: 1, result, error: null });
  } catch (e) {
    clearInterval(heartbeat);
    await writing;
    const why = e instanceof JobError ? e.message : `${job.kind === "export" ? "the export" : "the preview"} failed: ${e?.message || e}`;
    await update(path, job, { state: "failed", error: why }).catch(() => {});
  } finally {
    hooks.onActivity?.(null);
  }
}

async function loadProject(id, hooks) {
  if (typeof id !== "string" || !/^[\w-]+$/.test(id)) throw new JobError("the job names no project");
  await hooks.flush?.(id);
  const p = await store.readJson(`projects/${id}/project.json`).catch(() => null);
  if (!p) throw new JobError(`there is no project with id ${id}`);
  return p;
}

async function runExport(project, args, onProgress) {
  const aspect = args.aspect ?? project.aspect ?? "16:9";
  if (!ASPECTS[aspect]) throw new JobError(`aspect must be one of ${Object.keys(ASPECTS).join(", ")}`);
  const height = args.height == null ? 1080 : Number(args.height);
  if (height !== 1080 && height !== 720) throw new JobError("height must be 1080 or 720");
  if (!project.scenes?.length) throw new JobError("the project has no scenes");
  const support = await exportSupport();
  if (!support.ok) throw new JobError(support.why);
  const file = `${exportStem(args.name ?? project.name)}.mp4`;
  const rel = `projects/${project.id}/exports/${file}`;
  const existing = await store.listMaybe(`projects/${project.id}/exports`).catch(() => []);
  if (args.overwrite !== true && existing.some((e) => e.name === file)) throw new JobError("an export with that name exists");
  const blob = await exportMp4(project, { aspect, height, onProgress });
  await store.write(rel, blob, "video/mp4");
  const [width, h] = frameSize(aspect, { height });
  return { file: rel, bytes: blob.size, duration: Math.round(totalLength(project) * 1000) / 1000, width, height: h, audio: !!support.audio };
}

async function runPreview(project, args) {
  const time = Number(args.time);
  if (!Number.isFinite(time) || time < 0) throw new JobError("time must be a number of seconds, 0 or more");
  const width = args.width == null ? 640 : Math.round(Number(args.width));
  if (!(width >= 16 && width <= 3840)) throw new JobError("width must be between 16 and 3840");
  if (args.aspect != null && !ASPECTS[args.aspect]) throw new JobError(`aspect must be one of ${Object.keys(ASPECTS).join(", ")}`);
  const png = await renderFrame(project, time, { width, aspect: args.aspect });
  const rel = `projects/${project.id}/previews/${Math.round(time * 100) / 100}.png`;
  await store.write(rel, png, "image/png");
  return { file: rel, bytes: png.size };
}
