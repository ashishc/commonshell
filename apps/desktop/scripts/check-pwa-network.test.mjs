import assert from "node:assert/strict";
import test from "node:test";
import { findChrome, parseRootHeaders } from "./check-pwa-network.mjs";

test("findChrome respects CS_CHROME override", () => {
  assert.equal(findChrome({ CS_CHROME: "/custom/chrome" }, "win32", () => false), "/custom/chrome");
});

test("findChrome locates Windows Chrome candidates", () => {
  const winChrome = "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe";
  const got = findChrome({ PROGRAMFILES: "C:\\Program Files" }, "win32", (p) => p === winChrome);
  assert.equal(got, winChrome);
});

test("findChrome locates macOS Chrome", () => {
  const macChrome = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
  assert.equal(findChrome({}, "darwin", (p) => p === macChrome), macChrome);
});

test("parseRootHeaders handles both LF and CRLF", () => {
  const crlf = "/\r\n  Cache-Control: public, max-age=0, no-transform\r\n/*\r\n  Content-Security-Policy: default-src 'self'\r\n";
  const parsed = parseRootHeaders(crlf);
  assert.equal(parsed.hasNoTransform, true);
  assert.equal(parsed.headers["Content-Security-Policy"], "default-src 'self'");
});
