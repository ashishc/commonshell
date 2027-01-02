// Screen recording, and splitting a recording into scenes where the picture changes.
//
// Recording uses the browser's own screen picker (getDisplayMedia) and MediaRecorder, so the
// person chooses a screen or window and the system shows that it is being shared. Video only:
// narration is added per scene afterwards.

export const screenSupported = () =>
  !!navigator.mediaDevices?.getDisplayMedia && typeof MediaRecorder !== "undefined";

function recordType() {
  for (const t of ["video/mp4;codecs=avc1", "video/mp4", "video/webm;codecs=vp9", "video/webm;codecs=vp8", "video/webm"]) {
    if (MediaRecorder.isTypeSupported(t)) return t;
  }
  return "";
}

export class ScreenRecorder {
  /** Asks for a screen or window and starts recording. Must be called from a click. */
  async start(onEnded) {
    this.stream = await navigator.mediaDevices.getDisplayMedia({ video: { frameRate: { ideal: 30 } }, audio: false });
    const type = recordType();
    this.rec = new MediaRecorder(this.stream, type ? { mimeType: type, videoBitsPerSecond: 8_000_000 } : {});
    this.chunks = [];
    this.marks = [];
    this.rec.ondataavailable = (e) => e.data.size && this.chunks.push(e.data);
    this.done = new Promise((r) => (this.rec.onstop = r));
    // Stopping from the system's "stop sharing" control ends the track.
    this.stream.getVideoTracks()[0].addEventListener("ended", () => onEnded?.(), { once: true });
    this.rec.start(1000);
    this.startedAt = performance.now();
  }
  get elapsed() {
    return this.startedAt ? (performance.now() - this.startedAt) / 1000 : 0;
  }
  /** A scene starts here, whatever the picture does. */
  mark() {
    const t = this.elapsed;
    if (t > 0.5 && !this.marks.some((m) => Math.abs(m - t) < 0.5)) this.marks.push(t);
    return this.marks.length;
  }
  async stop() {
    if (this.rec.state !== "inactive") this.rec.stop();
    await this.done;
    this.stream.getTracks().forEach((t) => t.stop());
    const type = (this.rec.mimeType || "video/webm").split(";")[0];
    return { blob: new Blob(this.chunks, { type }), type, marks: this.marks.slice(), elapsed: this.elapsed };
  }
  cancel() {
    try { this.rec.state !== "inactive" && this.rec.stop(); } catch {}
    this.stream?.getTracks().forEach((t) => t.stop());
  }
}

/** Loads a video, fixing the missing duration of MediaRecorder WebM files. */
export function loadVideo(src) {
  return new Promise((resolve, reject) => {
    const v = document.createElement("video");
    v.muted = true;
    v.preload = "auto";
    v.playsInline = true;
    v.onerror = () => reject(new Error("the recording can't be read here"));
    v.onloadedmetadata = () => {
      if (Number.isFinite(v.duration) && v.duration > 0) return resolve(v);
      v.ondurationchange = () => {
        if (!Number.isFinite(v.duration)) return;
        v.ondurationchange = null;
        v.currentTime = 0;
        resolve(v);
      };
      v.currentTime = 1e9;
    };
    v.src = src;
  });
}

const W = 96, H = 54;
const seek = (v, t) => new Promise((r) => {
  if (Math.abs(v.currentTime - t) < 1e-3 && v.readyState >= 2) return r();
  v.onseeked = () => { v.onseeked = null; r(); };
  v.currentTime = t;
});

/**
 * Times (seconds) where a new scene should start: big changes of the picture (a new page or
 * screen), plus the person's marks. Scenes are at least `minScene` long.
 * `progress(fraction)` is called while it works.
 */
export async function findCuts(v, { marks = [], minScene = 2, threshold = 0.12, maxScenes = 30, progress } = {}) {
  const dur = v.duration;
  const c = document.createElement("canvas");
  c.width = W;
  c.height = H;
  const g = c.getContext("2d", { willReadFrequently: true });
  const grab = async (t) => {
    await seek(v, Math.min(t, dur - 0.05));
    g.drawImage(v, 0, 0, W, H);
    const d = g.getImageData(0, 0, W, H).data;
    const out = new Uint8Array(W * H);
    for (let i = 0, j = 0; j < out.length; i += 4, j++) out[j] = (d[i] * 3 + d[i + 1] * 6 + d[i + 2]) / 10;
    return out;
  };
  const diff = (a, b) => {
    let n = 0;
    for (let i = 0; i < a.length; i++) if (Math.abs(a[i] - b[i]) > 28) n++;
    return n / a.length;
  };
  const step = Math.max(0.5, dur / 400);
  const found = [];
  let prev = await grab(0);
  for (let t = step; t < dur - 0.25; t += step) {
    const cur = await grab(t);
    const d = diff(prev, cur);
    if (d > threshold) {
      // Narrow down where the change happened, so the cut lands on the new picture.
      let lo = t - step, hi = t, loF = prev;
      for (let k = 0; k < 4; k++) {
        const mid = (lo + hi) / 2;
        const f = await grab(mid);
        if (diff(loF, f) > threshold / 2) hi = mid;
        else { lo = mid; loF = f; }
      }
      found.push({ t: hi, d });
    }
    prev = cur;
    progress?.(Math.min(1, t / dur));
  }
  // Marks always cut; automatic cuts near a mark give way to it.
  const cuts = marks.filter((m) => m >= minScene / 2 && m <= dur - minScene / 2).map((t) => ({ t, d: Infinity }));
  for (const f of found) if (!cuts.some((m) => Math.abs(m.t - f.t) < minScene)) cuts.push(f);
  cuts.sort((a, b) => a.t - b.t);
  // Keep scenes at least minScene long: of two cuts too close together, keep the bigger change.
  const kept = [];
  for (const cu of cuts) {
    if (cu.t < minScene || dur - cu.t < minScene) { if (cu.d !== Infinity) continue; }
    const last = kept[kept.length - 1];
    if (last && cu.t - last.t < minScene) {
      if (cu.d > last.d) kept[kept.length - 1] = cu;
    } else kept.push(cu);
  }
  let out = kept;
  if (out.length > maxScenes - 1) out = [...out].sort((a, b) => b.d - a.d).slice(0, maxScenes - 1).sort((a, b) => a.t - b.t);
  return out.map((c) => Math.round(c.t * 100) / 100);
}

// ---------- the desktop app's own recorder (macOS) ----------
// The host runs the system's capture toolbar: the person picks a screen, window or area,
// presses Record, and stops it from the menu bar. 501 means the host has none (then the
// webview's getDisplayMedia is used).

const HOST = "__host/screen/";

/** Starts the host's recorder writing to `path` (in the plugin's folder): true, or false when the host has none. */
export async function nativeStart(path) {
  let res;
  try {
    res = await fetch(`${HOST}start?path=${encodeURIComponent(path)}`, { method: "POST" });
  } catch {
    return false;
  }
  if (res.status === 501 || res.status === 404) return false;
  if (res.status === 403) {
    const body = await res.json().catch(() => ({}));
    if (body.error === "permission") {
      const e = new Error("Commonshell needs permission to record the screen. Allow it in System Settings → Privacy & Security → Screen Recording, then quit and reopen Commonshell.");
      e.name = "PermissionError";
      throw e;
    }
  }
  if (!res.ok) throw new Error((await res.text().catch(() => "")) || `the recorder didn't start (${res.status})`);
  return true;
}

/** Waits for the host's recording to end: { state: "done", path } | { state: "cancelled" } | throws. */
export async function nativeWait(signal) {
  for (;;) {
    await new Promise((r) => setTimeout(r, 500));
    if (signal?.aborted) return { state: "cancelled" };
    const s = await (await fetch(`${HOST}status`, { cache: "no-store" })).json();
    if (s.state === "done" || s.state === "cancelled" || s.state === "idle") return s;
    if (s.state === "failed") throw new Error(s.error || "the recording failed");
  }
}

export const nativeStop = (cancel = false) => fetch(`${HOST}${cancel ? "cancel" : "stop"}`, { method: "POST" }).catch(() => {});
