// Projects on disk, through Commonshell's plugin host: `__data/…` is this
// plugin's own folder (<data dir>/plugin-data/commonshell-video-editor), the
// same files agents edit through `cs mcp`.
//
//   projects/<id>/project.json    the scenes (see `newProject`)
//   projects/<id>/media/…         imported images and videos (originals, never changed)
//   projects/<id>/narration/…     recorded takes
//   projects/<id>/exports/…       exported MP4s

const DATA = "__data/";

async function check(res, what) {
  if (!res.ok) throw new Error(`${what}: ${res.status} ${await res.text().catch(() => "")}`.trim());
  return res;
}

export const url = (path) => DATA + path.split("/").map(encodeURIComponent).join("/");

export async function readJson(path) {
  const res = await fetch(url(path), { cache: "no-store" });
  if (res.status === 404) return null;
  return (await check(res, `read ${path}`)).json();
}

export async function write(path, body, type = "application/octet-stream") {
  await check(await fetch(url(path), { method: "PUT", body, headers: { "content-type": type } }), `save ${path}`);
}

export const writeJson = (path, value) => write(path, JSON.stringify(value, null, 1), "application/json");

export async function remove(path) {
  const res = await fetch(url(path), { method: "DELETE" });
  if (res.status !== 404) await check(res, `delete ${path}`);
}

/** Entries of a folder: [{ name, dir, size, modified }]. */
export async function list(dir) {
  const res = await fetch(url(dir) + "/?list", { cache: "no-store" });
  if (res.status === 404) return [];
  return (await check(res, `list ${dir}`)).json();
}

/**
 * Like `list`, but looks in the parent folder first, so a folder that doesn't
 * exist yet gives [] without a 404 in the console (the job poller asks every 2 s).
 */
export async function listMaybe(dir) {
  const cut = dir.lastIndexOf("/");
  const parent = cut > 0 ? dir.slice(0, cut) : "";
  const name = dir.slice(cut + 1);
  const res = await fetch(parent ? url(parent) + "/?list" : DATA + "?list", { cache: "no-store" });
  if (!res.ok) return [];
  const entries = await res.json();
  return entries.some((e) => e.dir && e.name === name) ? list(dir) : [];
}

/** Show a file in Finder / Explorer / the file manager. */
export async function reveal(path) {
  await check(await fetch(`__host/reveal?path=${encodeURIComponent(path)}`, { method: "POST" }), "show file");
}

export const newId = () => Date.now().toString(36) + Math.floor(performance.now() * 1000 % 1e6).toString(36);

export function newProject(name) {
  const now = new Date().toISOString();
  return { version: 1, id: newId(), name, aspect: "16:9", created: now, updated: now, scenes: [] };
}

export const projectPath = (p, rel = "project.json") => `projects/${p.id}/${rel}`;

export async function listProjects() {
  const dirs = (await listMaybe("projects")).filter((e) => e.dir);
  const all = await Promise.all(dirs.map((d) => readJson(`projects/${d.name}/project.json`).catch(() => null)));
  return all.filter(Boolean).sort((a, b) => (b.updated || "").localeCompare(a.updated || ""));
}

export async function saveProject(p) {
  p.updated = new Date().toISOString();
  await writeJson(projectPath(p), p);
}

/** A safe file name for an imported file, unique in the project. */
export function mediaName(file) {
  const dot = file.name.lastIndexOf(".");
  const ext = dot > 0 ? file.name.slice(dot).toLowerCase().replace(/[^.a-z0-9]/g, "") : "";
  const base = (dot > 0 ? file.name.slice(0, dot) : file.name).replace(/[^\w-]+/g, "-").slice(0, 40) || "media";
  return `${base}-${newId()}${ext}`;
}
