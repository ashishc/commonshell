import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const source = readFileSync(new URL("./Markdown.tsx", import.meta.url), "utf8");

test("openExternal caches the dynamic opener import so rapid clicks open in FIFO order", () => {
  const start = source.indexOf("export function openExternal");
  const end = source.indexOf("const URL_IN_TEXT", start);
  const fn = source.slice(start, end);
  assert.match(fn, /opener \?\?= import\("@tauri-apps\/plugin-opener"\)/);
  assert.match(fn, /void opener\.then\(\(\{ openUrl \}\) => openUrl\(url\)\)/);
});

test("reusing a single pending module promise delivers calls in strict FIFO order", async () => {
  const opened = [];
  let resolveModule;
  const loader = new Promise((resolve) => {
    resolveModule = resolve;
  });
  let cached = null;
  const open = (url) => {
    cached ??= loader;
    void cached.then(({ openUrl }) => openUrl(url));
  };
  open("https://example.com/bug?id=7");
  open("https://docs.example.com/cookies_(safari)");
  resolveModule({ openUrl: (u) => opened.push(u) });
  await cached;
  await Promise.resolve();
  assert.deepEqual(opened, [
    "https://example.com/bug?id=7",
    "https://docs.example.com/cookies_(safari)",
  ]);
});
