import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const source = readFileSync(new URL("./Microbrowser.tsx", import.meta.url), "utf8");

test("Device empty state scrolls instead of clipping recent-site buttons on short screens", () => {
  const deviceBlock = source.slice(source.indexOf("function Device("), source.indexOf("const PAGE_SIZES"));
  assert.match(deviceBlock, /overflow-y-auto/, "empty state should scroll when the PiP window is compact");
  assert.doesNotMatch(deviceBlock, /grid place-items-center overflow-hidden/, "must not clip mb-recent buttons");
});

test("BrowserScreen pointer down guards setPointerCapture like touch handlers", () => {
  const start = source.indexOf('data-testid="mb-frame"');
  const screenBlock = source.slice(start, source.indexOf("onPointerMove=", start));
  assert.match(screenBlock, /try\s*\{\s*e\.currentTarget\.setPointerCapture\(e\.pointerId\);\s*\}\s*catch/);
});

test("BrowseView does not overwrite a focused address bar when suggestUrl or state arrives", () => {
  assert.match(source, /if\s*\(!typed\s*&&\s*document\.activeElement\s*!==\s*addressBox\.current\)\s*setAddress/);
});

test("useBrowser applies tab/url state updates even if a fresh frame was omitted", () => {
  const start = source.indexOf("function useBrowser(");
  const end = source.indexOf("function BrowseView(", start);
  const block = source.slice(start, end);
  assert.match(
    block,
    /else if\s*\(next\.tabs\s*\|\|\s*next\.url\s*!==\s*undefined\)\s*setState\(\(prev\)\s*=>\s*\(\{\s*\.\.\.next,\s*frame:\s*prev\?\.frame\s*\}\)\)/,
  );
});
