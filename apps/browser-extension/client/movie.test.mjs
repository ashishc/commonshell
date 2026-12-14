// Side-file test for client/movie.mjs.
// Run: node --test apps/browser-extension/client/movie.test.mjs
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { MovieWriter } from "./movie.mjs";

test("client/movie.mjs writes a valid QuickTime header for frames", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "cs-movie-"));
  try {
    const out = path.join(dir, "clip.mov");
    const w = new MovieWriter(out, 2, 2);
    w.frame(Buffer.from([0xff, 0xd8, 0xff, 0xd9]), 0);
    w.finish(100);
    assert.equal(w.frames, 1);
    const bytes = fs.readFileSync(out);
    assert.ok(bytes.includes(Buffer.from("ftypqt")), "writes ftypqt atom");
    assert.ok(bytes.includes(Buffer.from("moov")), "writes moov atom");
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
