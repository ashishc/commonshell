// MP4 export, in this window: every frame is drawn on a canvas (images
// contained, video frames decoded at their retimed source time) and encoded
// with WebCodecs through Mediabunny; narration (and clip audio, if on) is
// mixed offline and encoded as AAC.

import {
  ALL_FORMATS,
  AudioBufferSource,
  BlobSource,
  BufferTarget,
  CanvasSink,
  CanvasSource,
  Input,
  Mp4OutputFormat,
  Output,
  QUALITY_HIGH,
  canEncodeAudio,
  canEncodeVideo,
} from "../vendor/mediabunny.min.mjs";
import { ASPECTS, LEAD, offsets, sceneLength, sourceTime, totalLength } from "./model.js";
import { url } from "./store.js";
import { htmlScene } from "./html.js";

const FPS = 30;
const RATE = 48000;

const fetchBlob = async (path) => {
  const res = await fetch(url(path));
  if (!res.ok) throw new Error(`can't read ${path}`);
  return res.blob();
};

function drawContained(ctx, src, sw, sh, W, H) {
  const k = Math.min(W / sw, H / sh);
  const w = sw * k;
  const h = sh * k;
  ctx.drawImage(src, (W - w) / 2, (H - h) / 2, w, h);
}

/** Which encoders this window has: null when export can't work here. */
export async function exportSupport() {
  if (typeof VideoEncoder === "undefined") return { ok: false, why: "This window has no video encoder (WebCodecs)." };
  const video = await canEncodeVideo("avc").catch(() => false);
  if (!video) return { ok: false, why: "This window can't encode H.264 video." };
  const audio = typeof AudioEncoder !== "undefined" && (await canEncodeAudio("aac").catch(() => false));
  return { ok: true, audio };
}

/** Black, then the picture contained (letterboxed) in W×H: every exported frame. */
function paintFrame(ctx, src, sw, sh, W, H) {
  ctx.fillStyle = "#000";
  ctx.fillRect(0, 0, W, H);
  if (src) drawContained(ctx, src, sw, sh, W, H);
}

/** Output size for a shape: by the short side (`height`, like 1080p) or by the width. */
export function frameSize(aspect, { height, width } = {}) {
  const [bw, bh] = ASPECTS[aspect] ?? ASPECTS["16:9"];
  const scale = width ? width / bw : (height ?? 1080) / Math.min(bw, bh);
  return [Math.round((bw * scale) / 2) * 2, Math.round((bh * scale) / 2) * 2];
}

async function openVideo(project, scene, W, H) {
  const input = new Input({ formats: ALL_FORMATS, source: new BlobSource(await fetchBlob(`projects/${project.id}/media/${scene.media.file}`)) });
  const track = await input.getPrimaryVideoTrack();
  if (!track) throw new Error(`${scene.media.file} has no video`);
  return { input, sink: new CanvasSink(track, { width: W, height: H, fit: "contain" }) };
}

/** An HTML scene laid out at the export's own size (see html.js). */
const openHtml = (project, scene, W, H) => htmlScene(url(`projects/${project.id}/media/${scene.media.file}`), W, H);
/** Draw it contained (an OffscreenCanvas context is fine: html.js draws an image). */
async function drawHtml(ctx, page, t, W, H) {
  const k = Math.min(W / page.width, H / page.height);
  const w = page.width * k, h = page.height * k;
  ctx.save();
  ctx.translate((W - w) / 2, (H - h) / 2);
  await page.draw(ctx, t, w, h);
  ctx.restore();
}

const openImage = async (project, scene) =>
  createImageBitmap(await fetchBlob(`projects/${project.id}/media/${scene.media.file}`));

/**
 * One frame of the video at `time` seconds on the whole timeline, drawn the way
 * the export draws it.
 * @param opts { width = 640, aspect = project.aspect }
 * @returns Blob (image/png)
 */
export async function renderFrame(project, time, opts = {}) {
  if (!project.scenes.length) throw new Error("the project has no scenes");
  const [W, H] = frameSize(opts.aspect ?? project.aspect, { width: opts.width ?? 640 });
  const total = totalLength(project);
  const t = Math.min(Math.max(0, Number(time) || 0), Math.max(0, total - 1 / FPS));
  const starts = offsets(project);
  let i = starts.findLastIndex((s) => s <= t);
  if (i < 0) i = 0;
  const scene = project.scenes[i];
  // Snap to the frame the export would show at this time.
  const local = Math.floor(t * FPS + 1e-6) / FPS - starts[i];
  const canvas = new OffscreenCanvas(W, H);
  const ctx = canvas.getContext("2d");
  if (scene.media?.kind === "video") {
    const { input, sink } = await openVideo(project, scene, W, H);
    try {
      let last = null;
      for await (const wrapped of sink.canvasesAtTimestamps([sourceTime(scene, Math.max(0, local))])) if (wrapped) last = wrapped.canvas;
      // Past the clip's last decodable frame: hold the last one, like the export.
      if (!last) last = (await sink.getCanvas(scene.trim.end - 1 / FPS))?.canvas ?? null;
      paintFrame(ctx, last, W, H, W, H);
    } finally {
      input.dispose?.();
    }
  } else if (scene.media?.kind === "html") {
    const page = await openHtml(project, scene, W, H);
    ctx.fillStyle = "#000";
    ctx.fillRect(0, 0, W, H);
    await drawHtml(ctx, page, Math.max(0, local), W, H);
  } else {
    const img = scene.media ? await openImage(project, scene) : null;
    paintFrame(ctx, img, img?.width, img?.height, W, H);
    img?.close();
  }
  return canvas.convertToBlob({ type: "image/png" });
}

/**
 * @param project the project
 * @param opts { aspect: "16:9"|"9:16"|"1:1", height: 1080|720, onProgress(0..1) , signal }
 * @returns Blob (video/mp4)
 */
export async function exportMp4(project, opts) {
  const support = await exportSupport();
  if (!support.ok) throw new Error(support.why);
  const [W, H] = frameSize(opts.aspect ?? project.aspect, { height: opts.height ?? 1080 });
  const total = totalLength(project);
  const starts = offsets(project);

  const canvas = new OffscreenCanvas(W, H);
  const ctx = canvas.getContext("2d");
  const output = new Output({ format: new Mp4OutputFormat({ fastStart: "in-memory" }), target: new BufferTarget() });
  const video = new CanvasSource(canvas, { codec: "avc", quality: QUALITY_HIGH });
  output.addVideoTrack(video, { frameRate: FPS });
  let audio = null;
  if (support.audio) {
    audio = new AudioBufferSource({ codec: "aac", quality: QUALITY_HIGH });
    output.addAudioTrack(audio);
  }
  await output.start();

  // Frames, scene by scene.
  const frames = Math.max(1, Math.round(total * FPS));
  let frame = 0;
  for (const [i, scene] of project.scenes.entries()) {
    const len = sceneLength(scene);
    const end = Math.round((starts[i] + len) * FPS);
    const count = Math.max(0, end - frame);
    const times = Array.from({ length: count }, (_, k) => (frame + k) / FPS - starts[i]);
    const paint = (src, sw, sh) => paintFrame(ctx, src, sw, sh, W, H);
    if (scene.media?.kind === "video") {
      const { input, sink } = await openVideo(project, scene, W, H);
      // A trimmed clip shorter than the scene holds on its last frame.
      const src = times.map((t) => sourceTime(scene, t));
      let last = null;
      let k = 0;
      for await (const wrapped of sink.canvasesAtTimestamps(src)) {
        if (opts.signal?.aborted) throw new DOMException("Export cancelled", "AbortError");
        if (wrapped) last = wrapped.canvas;
        paint(last, W, H);
        await video.add((frame + k) / FPS, 1 / FPS);
        k++;
        opts.onProgress?.((frame + k) / frames * (audio ? 0.9 : 1));
      }
      input.dispose?.();
    } else if (scene.media?.kind === "html") {
      const page = await openHtml(project, scene, W, H);
      for (let k = 0; k < count; k++) {
        if (opts.signal?.aborted) throw new DOMException("Export cancelled", "AbortError");
        ctx.fillStyle = "#000";
        ctx.fillRect(0, 0, W, H);
        await drawHtml(ctx, page, times[k], W, H);
        await video.add((frame + k) / FPS, 1 / FPS);
        if (k % 10 === 0) opts.onProgress?.((frame + k) / frames * (audio ? 0.9 : 1));
      }
    } else {
      let img = null;
      if (scene.media) {
        img = await openImage(project, scene);
      }
      for (let k = 0; k < count; k++) {
        if (opts.signal?.aborted) throw new DOMException("Export cancelled", "AbortError");
        paint(img, img?.width, img?.height);
        await video.add((frame + k) / FPS, 1 / FPS);
        if (k % 10 === 0) opts.onProgress?.((frame + k) / frames * (audio ? 0.9 : 1));
      }
      img?.close();
    }
    frame += count;
  }

  // Sound: narration at LEAD into each scene, plus clip audio where it is on.
  if (audio) {
    const mix = new OfflineAudioContext(2, Math.max(1, Math.ceil(total * RATE)), RATE);
    const decode = async (path) => mix.decodeAudioData(await (await fetchBlob(path)).arrayBuffer());
    for (const [i, scene] of project.scenes.entries()) {
      if (scene.narration) {
        const node = mix.createBufferSource();
        node.buffer = await decode(`projects/${project.id}/narration/${scene.narration.file}`);
        node.connect(mix.destination);
        node.start(starts[i] + LEAD);
      }
      if (scene.media?.kind === "video" && scene.clipAudio) {
        try {
          const node = mix.createBufferSource();
          node.buffer = await decode(`projects/${project.id}/media/${scene.media.file}`);
          // Speed changes the pitch here (no time-stretch in Web Audio).
          node.playbackRate.value = scene.speed || 1;
          const gain = mix.createGain();
          gain.gain.value = scene.narration ? 0.35 : 1;
          node.connect(gain).connect(mix.destination);
          node.start(starts[i], scene.trim.start, scene.trim.end - scene.trim.start);
        } catch {
          // A clip without a readable sound track: nothing to mix.
        }
      }
    }
    await audio.add(await mix.startRendering());
    opts.onProgress?.(0.97);
  }

  await output.finalize();
  opts.onProgress?.(1);
  return new Blob([output.target.buffer], { type: "video/mp4" });
}
