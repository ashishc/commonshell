// Microphone narration: a take per press of Record, with a live level for the waveform.

const TYPES = ["audio/mp4", "audio/webm;codecs=opus", "audio/webm", "audio/ogg;codecs=opus"];

export function recordingType() {
  if (typeof MediaRecorder === "undefined") return null;
  return TYPES.find((t) => MediaRecorder.isTypeSupported(t)) ?? "";
}

export const extFor = (type) => (type.includes("mp4") ? "m4a" : type.includes("ogg") ? "ogg" : "webm");

export class Recorder {
  /** @param {(level: number) => void} onLevel 0..1, about 30 times a second while recording */
  constructor(onLevel) {
    this.onLevel = onLevel;
    this.stream = null;
  }

  /** Ask for the microphone (the system asks the person the first time). */
  async open() {
    if (this.stream) return;
    if (!navigator.mediaDevices?.getUserMedia) throw new Error("This window can't use a microphone.");
    this.stream = await navigator.mediaDevices.getUserMedia({
      audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true },
    });
    this.ctx = new AudioContext();
    const src = this.ctx.createMediaStreamSource(this.stream);
    this.analyser = this.ctx.createAnalyser();
    this.analyser.fftSize = 1024;
    src.connect(this.analyser);
  }

  async start() {
    await this.open();
    await this.ctx.resume();
    const type = recordingType();
    this.rec = new MediaRecorder(this.stream, type ? { mimeType: type } : undefined);
    this.chunks = [];
    this.rec.ondataavailable = (e) => e.data.size && this.chunks.push(e.data);
    this.rec.start(250);
    this.startedAt = performance.now();
    const buf = new Float32Array(this.analyser.fftSize);
    const tick = () => {
      if (!this.rec || this.rec.state !== "recording") return;
      this.analyser.getFloatTimeDomainData(buf);
      let peak = 0;
      for (const v of buf) peak = Math.max(peak, Math.abs(v));
      this.onLevel(Math.min(1, peak * 1.6));
      this.raf = requestAnimationFrame(tick);
    };
    tick();
  }

  elapsed() {
    return this.rec ? (performance.now() - this.startedAt) / 1000 : 0;
  }

  /** Stop and return the take as a Blob, or null if cancelled. */
  stop(keep = true) {
    const rec = this.rec;
    this.rec = null;
    cancelAnimationFrame(this.raf);
    if (!rec) return Promise.resolve(null);
    return new Promise((resolve) => {
      rec.onstop = () => resolve(keep ? new Blob(this.chunks, { type: rec.mimeType || "audio/mp4" }) : null);
      rec.stop();
    });
  }

  /** Let go of the microphone (the system's in-use light goes off). */
  close() {
    this.stream?.getTracks().forEach((t) => t.stop());
    this.ctx?.close();
    this.stream = null;
  }
}

/** Decode a take: its length and a peak envelope for drawing. */
export async function analyse(blob, bars = 64) {
  const ctx = new AudioContext();
  try {
    const audio = await ctx.decodeAudioData(await blob.arrayBuffer());
    const data = audio.getChannelData(0);
    const step = Math.max(1, Math.floor(data.length / bars));
    const peaks = [];
    for (let i = 0; i < bars; i++) {
      let p = 0;
      for (let j = i * step; j < Math.min(data.length, (i + 1) * step); j++) p = Math.max(p, Math.abs(data[j]));
      peaks.push(p);
    }
    // Drawn relative to the loudest moment, so a quiet take still reads.
    const top = Math.max(...peaks, 1e-4);
    const norm = peaks.map((p) => Math.round(Math.min(1, p / top) * 100) / 100);
    return { duration: audio.duration, peaks: norm };
  } finally {
    ctx.close();
  }
}
