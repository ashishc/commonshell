import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import worker, { readable, type Env } from "../src/index.ts";

const token = "t".repeat(32);
const env: Env = {
  R2_ENDPOINT: "https://acct.r2.cloudflarestorage.com",
  R2_BUCKET: "mem",
  R2_ACCESS_KEY_ID: "AKID",
  R2_SECRET_ACCESS_KEY: "SECRET",
  URL_TTL_SECONDS: "300",
  MEMBERS: JSON.stringify({ [createHash("sha256").update(token).digest("hex")]: { team: "acme", user: "alice" } }),
};
const name = "2026-11-08-0b0e3d6a-1c2b-4d5e-8f90-123456789abc.jsonl";

function call(path: string, body?: unknown, tok = token) {
  return worker.fetch(
    new Request(`https://w.example${path}`, {
      method: body === undefined ? "GET" : "POST",
      headers: { authorization: `Bearer ${tok}`, "content-type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
    }),
    env,
  );
}

test("rejects unknown tokens", async () => {
  assert.equal((await call("/v1/whoami", undefined, "x".repeat(32))).status, 401);
  assert.equal((await call("/v1/whoami", undefined, "")).status, 401);
});

test("whoami returns the member", async () => {
  assert.deepEqual(await (await call("/v1/whoami")).json(), { team: "acme", user: "alice" });
});

test("list is scoped to the team prefix and short-lived", async () => {
  const { url } = (await (await call("/v1/list", {})).json()) as { url: string };
  const u = new URL(url);
  assert.equal(u.pathname, "/mem/");
  assert.equal(u.searchParams.get("prefix"), "team/acme/");
  assert.equal(u.searchParams.get("X-Amz-Expires"), "300");
  assert.ok(u.searchParams.get("X-Amz-Signature"));
});

test("put only signs the caller's own prefix, create-only", async () => {
  const r = (await (await call("/v1/put", { kind: "episodes", name })).json()) as { key: string; url: string; headers: Record<string, string> };
  assert.equal(r.key, `team/acme/episodes/alice/${name}`);
  assert.equal(new URL(r.url).pathname, `/mem/team/acme/episodes/alice/${name}`);
  assert.equal(r.headers["If-None-Match"], "*");
  assert.match(new URL(r.url).searchParams.get("X-Amz-SignedHeaders") ?? "", /if-none-match/);
  // No way to choose another user's or team's path.
  assert.equal((await call("/v1/put", { kind: "episodes", name: "../bob/" + name })).status, 400);
  assert.equal((await call("/v1/put", { kind: "other", name })).status, 400);
});

test("get only signs keys under the team", async () => {
  const mine = `team/acme/episodes/bob/${name}`;
  const ok = (await (await call("/v1/get", { keys: [mine] })).json()) as { urls: Record<string, string> };
  assert.ok(ok.urls[mine].includes("X-Amz-Signature"));
  for (const k of [`team/other/episodes/bob/${name}`, `team/acme/episodes/../x/${name}`, "team/acme/secret.txt"]) {
    assert.equal((await call("/v1/get", { keys: [k] })).status, 403, k);
  }
  assert.equal(readable({ team: "acme", user: "a" }, `team/acme/snapshots/a/${name}`), true);
});
