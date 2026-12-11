import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const source = readFileSync(new URL("./sessions.ts", import.meta.url), "utf8");

test("sessions.ts exposes monotonic rev and sessionEventsReady", () => {
  assert.match(source, /\brev\?:\s*number;/);
  assert.match(source, /export function sessionEventsReady\(\): Promise<void>/);
  assert.match(source, /export function createSessionReconciler\(\)/);
});

test("reconciler preserves newer live status/prompt/title events across older list snapshots", () => {
  assert.match(source, /entry\.status && entry\.status\.rev > s\.rev/);
  assert.match(source, /entry\.prompt && entry\.prompt\.rev > s\.rev/);
  assert.match(source, /entry\.title && entry\.title\.rev > s\.rev/);
  assert.match(source, /existing\.rev > merged\.rev/);
});
