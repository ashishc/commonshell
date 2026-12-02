// A minimal QuickTime movie writer: JPEG frames (Motion JPEG) with their own
// timing, streamed to disk. A port of crates/cs-core/src/webtest/movie.rs;
// QuickTime, VLC, ffmpeg and avconvert read it.

import fs from "node:fs";

const TIMESCALE = 1000;
const MAX_BYTES = 3_500_000_000;
const FTYP = Buffer.from("00000014667479707174202000000200717420 20".replace(/ /g, ""), "hex");

export class MovieWriter {
  constructor(path, width, height) {
    this.path = path; this.width = width; this.height = height;
    this.fd = fs.openSync(path, "w");
    fs.writeSync(this.fd, FTYP);
    fs.writeSync(this.fd, Buffer.from([0, 0, 0, 0, ...Buffer.from("mdat")]));
    this.sizes = []; this.times = []; this.offset = FTYP.length + 8;
  }

  get frames() { return this.sizes.length; }

  // A frame shown `atMs` after the start.
  frame(jpeg, atMs) {
    if (this.offset + jpeg.length > MAX_BYTES) throw new Error("the recording is too large");
    fs.writeSync(this.fd, jpeg);
    this.sizes.push(jpeg.length);
    this.times.push(Math.max(atMs, this.times.at(-1) ?? 0));
    this.offset += jpeg.length;
  }

  // Write the index and close; the last frame lasts until `endMs`.
  finish(endMs) {
    if (!this.sizes.length) { fs.closeSync(this.fd); throw new Error("nothing was recorded"); }
    const deltas = this.times.slice(1).map((t, i) => Math.max(1, t - this.times[i]));
    deltas.push(Math.max(100, endMs - this.times.at(-1)));
    const duration = deltas.reduce((a, b) => a + b, 0);
    const runs = [];
    for (const d of deltas) { const last = runs.at(-1); if (last && last[1] === d) last[0]++; else runs.push([1, d]); }
    const offsets = [];
    let at = FTYP.length + 8;
    for (const s of this.sizes) { offsets.push(at); at += s; }
    fs.writeSync(this.fd, moov(this.width, this.height, duration, runs, this.sizes, offsets));
    const size = Buffer.alloc(4); size.writeUInt32BE(this.offset - FTYP.length);
    fs.writeSync(this.fd, size, 0, 4, FTYP.length);
    fs.closeSync(this.fd);
    return this.path;
  }
}

class Body {
  constructor() { this.parts = []; }
  u8(v) { this.parts.push(Buffer.from([v])); return this; }
  u16(v) { const b = Buffer.alloc(2); b.writeUInt16BE(v); this.parts.push(b); return this; }
  u32(v) { const b = Buffer.alloc(4); b.writeUInt32BE(v >>> 0); this.parts.push(b); return this; }
  bytes(v) { this.parts.push(Buffer.from(v)); return this; }
  zeros(n) { this.parts.push(Buffer.alloc(n)); return this; }
  matrix() { return this.u32(0x10000).u32(0).u32(0).u32(0).u32(0x10000).u32(0).u32(0).u32(0).u32(0x40000000); }
  get buf() { return Buffer.concat(this.parts); }
}

function atom(kind, body) {
  const h = Buffer.alloc(8); h.writeUInt32BE(body.length + 8); h.write(kind, 4, "latin1");
  return Buffer.concat([h, body]);
}
const atoms = (kind, children) => atom(kind, Buffer.concat(children));

function moov(width, height, duration, runs, sizes, offsets) {
  const mvhd = new Body().u32(0).u32(0).u32(0).u32(TIMESCALE).u32(duration).u32(0x10000).u16(0x0100).zeros(10).matrix().zeros(24).u32(2);
  const tkhd = new Body().u32(3).u32(0).u32(0).u32(1).u32(0).u32(duration).zeros(8).u16(0).u16(0).u16(0).u16(0).matrix().u32(width * 65536).u32(height * 65536);
  const mdhd = new Body().u32(0).u32(0).u32(0).u32(TIMESCALE).u32(duration).u16(0).u16(0);
  const handler = (kind, sub) => new Body().u32(0).bytes(kind).bytes(sub).u32(0).u32(0).u32(0).u8(0).buf;
  const vmhd = new Body().u32(1).u16(0x40).u16(0x8000).u16(0x8000).u16(0x8000);
  const dref = new Body().u32(0).u32(1).bytes(atom("alis", new Body().u32(1).buf));
  const name = Buffer.alloc(32); const label = "Photo - JPEG"; name[0] = label.length; name.write(label, 1, "latin1");
  const entry = new Body().zeros(6).u16(1).u16(0).u16(0).u32(0).u32(0).u32(0x200).u16(width).u16(height)
    .u32(72 * 65536).u32(72 * 65536).u32(0).u16(1).bytes(name).u16(24).u16(0xffff);
  const stsd = new Body().u32(0).u32(1).bytes(atom("jpeg", entry.buf));
  const stts = new Body().u32(0).u32(runs.length); for (const [n, d] of runs) stts.u32(n).u32(d);
  const stsc = new Body().u32(0).u32(1).u32(1).u32(1).u32(1);
  const stsz = new Body().u32(0).u32(0).u32(sizes.length); for (const s of sizes) stsz.u32(s);
  const stco = new Body().u32(0).u32(offsets.length); for (const o of offsets) stco.u32(o);
  const stbl = atoms("stbl", [atom("stsd", stsd.buf), atom("stts", stts.buf), atom("stsc", stsc.buf), atom("stsz", stsz.buf), atom("stco", stco.buf)]);
  const minf = atoms("minf", [atom("vmhd", vmhd.buf), atom("hdlr", handler("dhlr", "alis")), atoms("dinf", [atom("dref", dref.buf)]), stbl]);
  const mdia = atoms("mdia", [atom("mdhd", mdhd.buf), atom("hdlr", handler("mhlr", "vide")), minf]);
  const trak = atoms("trak", [atom("tkhd", tkhd.buf), mdia]);
  return atoms("moov", [atom("mvhd", mvhd.buf), trak]);
}

// Width and height from a JPEG's SOF marker.
export function jpegSize(b) {
  let i = 2;
  while (i + 9 < b.length) {
    if (b[i] !== 0xff) return null;
    const m = b[i + 1], len = b.readUInt16BE(i + 2);
    if (m >= 0xc0 && m <= 0xcf && ![0xc4, 0xc8, 0xcc].includes(m)) return [b.readUInt16BE(i + 7), b.readUInt16BE(i + 5)];
    i += 2 + len;
  }
  return null;
}
