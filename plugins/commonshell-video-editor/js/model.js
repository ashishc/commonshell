// Scene timing, shared by the preview and the export.
//
// A scene: { id, title, media: { file, kind: "image"|"video", duration, width, height } | null,
//   trim: { start, end }, speed, clipAudio, hold, script,
//   narration: { file, duration, take } | null, takes: [narration…] }

export const ASPECTS = { "16:9": [1920, 1080], "9:16": [1080, 1920], "1:1": [1080, 1080] };
export const SPEEDS = [0.5, 1, 1.5, 2];
export const MIN_SPEED = 0.25;
export const MAX_SPEED = 4;
/** Narration starts this long into its scene, and the scene runs this long after it. */
export const LEAD = 0.3;
export const TAIL = 0.5;
export const DEFAULT_HOLD = 3;

/** The trimmed clip's length on the timeline: (end − start) ÷ speed. */
export function clipLength(scene) {
  if (scene.media?.kind !== "video") return 0;
  const { start, end } = scene.trim;
  return Math.max(0, end - start) / (scene.speed || 1);
}

/** The longer one wins: a short clip holds on its last frame; short narration leaves silence. */
export function sceneLength(scene) {
  const media = scene.media?.kind === "video" ? clipLength(scene) : scene.media ? scene.hold ?? DEFAULT_HOLD : DEFAULT_HOLD;
  const voice = scene.narration ? LEAD + scene.narration.duration + TAIL : 0;
  return Math.max(media, voice, 0.5);
}

export const totalLength = (project) => project.scenes.reduce((s, sc) => s + sceneLength(sc), 0);

/** Where each scene starts on the timeline. */
export function offsets(project) {
  let t = 0;
  return project.scenes.map((s) => {
    const at = t;
    t += sceneLength(s);
    return at;
  });
}

/** The source time in a video scene's file at `local` seconds into the scene. */
export function sourceTime(scene, local) {
  const { start, end } = scene.trim;
  return Math.min(end, start + local * (scene.speed || 1));
}

export function newScene(id, media, title) {
  return {
    id,
    title,
    media,
    trim: { start: 0, end: media?.kind === "video" ? media.duration : 0 },
    speed: 1,
    clipAudio: false,
    hold: DEFAULT_HOLD,
    script: "",
    narration: null,
    takes: [],
  };
}

export function fmt(seconds, tenths = true) {
  const s = Math.max(0, seconds);
  const m = Math.floor(s / 60);
  const r = s - m * 60;
  return `${m}:${(tenths ? r.toFixed(1) : Math.floor(r).toString()).padStart(tenths ? 4 : 2, "0")}`;
}

/** "1:02.5", "62.5", "1:02" → seconds, or null. */
export function parseTime(text) {
  const m = String(text).trim().match(/^(?:(\d+):)?(\d+(?:\.\d+)?)$/);
  if (!m) return null;
  return (m[1] ? Number(m[1]) * 60 : 0) + Number(m[2]);
}

export const clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v));
