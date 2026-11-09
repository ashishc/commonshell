import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import worker, { readable, type Env, type KV } from "../src/index.ts";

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
  assert.deepEqual(await (await call("/v1/whoami")).json(), { team: "acme", user: "alice", role: "admin" });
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
  assert.equal(readable({ team: "acme", user: "a", role: "member" }, `team/acme/snapshots/a/${name}`), true);
});

// --- team members and library ---

function memoryKV(): KV {
  const m = new Map<string, string>();
  return {
    async get(k) { return m.get(k) ?? null; },
    async put(k, v) { m.set(k, v); },
    async delete(k) { m.delete(k); },
    async list({ prefix }) { return { keys: [...m.keys()].filter((k) => k.startsWith(prefix)).map((name) => ({ name })), list_complete: true }; },
  };
}

function req(e: Env, method: string, path: string, body?: unknown, tok = token) {
  return worker.fetch(
    new Request(`https://w.example${path}`, {
      method,
      headers: { authorization: `Bearer ${tok}`, "content-type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
    }),
    e,
  );
}

test("admins add, list and remove members; members cannot", async () => {
  const e: Env = { ...env, MEMBERS_KV: memoryKV() };
  const added = (await (await req(e, "POST", "/v1/team/members", { user: "bob" })).json()) as { token: string; role: string };
  assert.equal(added.role, "member");
  assert.ok(added.token.length >= 32);
  const bob = added.token;
  assert.deepEqual(await (await req(e, "GET", "/v1/whoami", undefined, bob)).json(), { team: "acme", user: "bob", role: "member" });
  const list = (await (await req(e, "GET", "/v1/team/members", undefined, bob)).json()) as { members: { user: string }[] };
  assert.deepEqual(list.members.map((m) => m.user).sort(), ["alice", "bob"]);
  assert.equal((await req(e, "POST", "/v1/team/members", { user: "eve" }, bob)).status, 403);
  assert.equal((await req(e, "DELETE", "/v1/team/members/alice", undefined, bob)).status, 403);
  // Re-adding replaces the token; the old one stops working.
  const again = (await (await req(e, "POST", "/v1/team/members", { user: "bob" })).json()) as { token: string; replaced: boolean };
  assert.equal(again.replaced, true);
  assert.equal((await req(e, "GET", "/v1/whoami", undefined, bob)).status, 401);
  assert.equal((await req(e, "DELETE", "/v1/team/members/bob")).status, 200);
  assert.equal((await req(e, "GET", "/v1/whoami", undefined, again.token)).status, 401);
  assert.equal((await req(e, "POST", "/v1/team/members", { user: "Bad/Name" })).status, 400);
});

test("library uploads are content-addressed or under the caller", async () => {
  const sha = "a".repeat(64);
  const put = async (b: unknown) => req(env, "POST", "/v1/put", b);
  const blob = (await (await put({ kind: "blob", name: sha, size: 10 })).json()) as { key: string; headers: Record<string, string> };
  assert.equal(blob.key, `team/acme/library/blobs/${sha}`);
  assert.equal(blob.headers["If-None-Match"], "*");
  assert.equal((await put({ kind: "blob", name: "not-a-hash", size: 1 })).status, 400);
  assert.equal((await put({ kind: "blob", name: sha })).status, 400, "size required");
  assert.equal((await put({ kind: "blob", name: sha, size: 60 * 1024 * 1024 })).status, 400, "too large");
  const idx = (await (await put({ kind: "index", name: `${sha}.minilm-l6.idx.gz`, size: 5 })).json()) as { key: string };
  assert.equal(idx.key, `team/acme/library/index/${sha}.minilm-l6.idx.gz`);
  const manifest = name.replace(".jsonl", ".json");
  const col = (await (await put({ kind: "collection", collection: "webapp", name: manifest, size: 5 })).json()) as { key: string };
  assert.equal(col.key, `team/acme/library/collections/webapp/alice/${manifest}`);
  assert.equal((await put({ kind: "collection", collection: "../x", name: manifest, size: 5 })).status, 400);
  const me = { team: "acme", user: "alice", role: "member" as const };
  assert.ok(readable(me, `team/acme/library/blobs/${sha}`));
  assert.ok(readable(me, `team/acme/library/collections/webapp/bob/${manifest}`));
  assert.ok(!readable(me, `team/other/library/blobs/${sha}`));
  assert.ok(!readable(me, `team/acme/library/blobs/${sha}/x`));
  const list = (await (await req(env, "POST", "/v1/list", { area: "library" })).json()) as { url: string };
  assert.equal(new URL(list.url).searchParams.get("prefix"), "team/acme/library/collections/");
  const head = (await (await req(env, "POST", "/v1/get", { keys: [`team/acme/library/blobs/${sha}`], method: "HEAD" })).json()) as { urls: Record<string, string> };
  assert.ok(Object.values(head.urls)[0].includes("X-Amz-Signature"));
});
