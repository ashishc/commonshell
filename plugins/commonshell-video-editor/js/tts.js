// Narration from text: Kokoro text-to-speech, run on this computer by the
// Commonshell host. The model is downloaded once, after the user agrees.
//
//   GET  __host/tts/voices   [{ id, name, language: "en-US"|"en-GB", gender }]
//   GET  __host/tts/status   { ready, downloading, received, total, error }
//   POST __host/tts/prepare  202: start the one-time download
//   POST __host/tts          { text, voice, speed } -> audio/wav
//                            409 model not downloaded, 400 empty or too long

const HOST = "__host/tts";
export const DEFAULT_VOICE = "af_heart";
export const MAX_CHARS = 5000;
export const MODEL_SIZE = 90e6; // shown before the download, until the host says
export const TTS_SPEEDS = [0.75, 0.9, 1, 1.1, 1.25, 1.5];

export class TtsError extends Error {
  constructor(message, code) {
    super(message);
    this.code = code; // "unavailable" | "not-ready" | "bad-text" | "failed"
  }
}

let voicesJob = null;
/** The voices, or null when this host has no text-to-speech. Fetched once. */
export function voices() {
  voicesJob ??= fetch(`${HOST}/voices`, { cache: "no-store" })
    .then((r) => (r.ok ? r.json() : null))
    .then((v) => (Array.isArray(v) && v.length ? v : null))
    .catch(() => null);
  return voicesJob;
}

export async function status() {
  const r = await fetch(`${HOST}/status`, { cache: "no-store" }).catch(() => null);
  if (!r?.ok) throw new TtsError("Narration from text isn't available here.", "unavailable");
  return r.json();
}

export async function prepare() {
  const r = await fetch(`${HOST}/prepare`, { method: "POST" }).catch(() => null);
  if (!r || (!r.ok && r.status !== 409)) throw new TtsError("Couldn't start the download.", "failed");
}

/** Wait for the model: calls onStatus with each status; resolves when ready. */
export async function waitReady(onStatus, signal) {
  for (;;) {
    if (signal?.aborted) throw new DOMException("Cancelled", "AbortError");
    const s = await status();
    onStatus?.(s);
    if (s.ready) return s;
    if (s.error && !s.downloading) throw new TtsError(`The download stopped: ${s.error}`, "failed");
    await new Promise((r) => setTimeout(r, 400));
  }
}

/** Speak `text`: a WAV Blob. */
export async function speak(text, voice, speed, signal) {
  const body = JSON.stringify({ text, voice, speed });
  let r;
  try {
    r = await fetch(HOST, { method: "POST", body, headers: { "content-type": "application/json" }, signal });
  } catch (e) {
    if (e.name === "AbortError") throw e;
    throw new TtsError("Couldn't reach the voice engine.", "failed");
  }
  if (r.status === 409) throw new TtsError("The voice model isn't downloaded yet.", "not-ready");
  if (r.status === 400) {
    const why = (await r.text().catch(() => "")).trim();
    throw new TtsError(why || "The script is empty or too long.", "bad-text");
  }
  if (r.status === 404) throw new TtsError("Narration from text isn't available here.", "unavailable");
  if (!r.ok) {
    const why = (await r.text().catch(() => "")).trim();
    throw new TtsError(`The voice engine failed${why ? `: ${why}` : "."}`, "failed");
  }
  const blob = await r.blob();
  return blob.type ? blob : new Blob([blob], { type: "audio/wav" });
}

const LANGUAGES = { "en-US": "American English", "en-GB": "British English" };
const GENDERS = { female: "women", f: "women", male: "men", m: "men" };

/** Voices grouped for the picker: "American English · women", … in the host's order. */
export function voiceGroups(list) {
  const groups = new Map();
  for (const v of list) {
    const g = GENDERS[v.gender];
    const label = `${LANGUAGES[v.language] ?? v.language ?? "Other"}${g ? ` · ${g}` : ""}`;
    if (!groups.has(label)) groups.set(label, []);
    groups.get(label).push(v);
  }
  return [...groups].map(([label, voices]) => ({ label, list: voices }));
}

export const mb = (bytes) => `${Math.round(bytes / 1e6)} MB`;
