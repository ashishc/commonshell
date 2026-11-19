// Commonshell team storage: the only thing that holds storage credentials.
//
// A team member authenticates with a bearer token; the Worker answers with
// short-lived presigned URLs scoped to what that member may do, and lets team
// admins manage members.
//
// Episode log (learning memory):
//   POST /v1/list  {continuation_token?}           → {url}   LIST team/{team}/
//   POST /v1/get   {keys: [...], method?: "HEAD"}  → {urls}  GET/HEAD objects under team/{team}/
//   POST /v1/put   {kind: "episodes"|"snapshots", name}
//        → PUT team/{team}/{kind}/{caller}/{name}, create-only
//
// Team library (files and codebases, indexed):
//   POST /v1/list  {area: "library"}                → LIST team/{team}/library/collections/
//   POST /v1/put   {kind: "blob", name: <sha256>, size}        → team/{team}/library/blobs/<sha256>
//   POST /v1/put   {kind: "index", name: <sha256>.<model>.idx.gz, size} → team/{team}/library/index/...
//   POST /v1/put   {kind: "collection", collection, name: {date}-{uuid}.json, size}
//        → team/{team}/library/collections/{collection}/{caller}/{name}
//   Blobs and indexes are content-addressed (anyone in the team may add one,
//   nobody can replace one); collection versions go under the caller's prefix.
//
// Team:
//   GET    /v1/whoami                       → {team, user, role}
//   GET    /v1/team/members                 → {members: [{user, role, added_by, added_at}]}   (any member)
//   POST   /v1/team/members {user, role?}   → {user, role, token}   (admin; token shown once)
//   DELETE /v1/team/members/{user}          → {removed}             (admin)
//
// Members come from the MEMBERS secret (bootstrap admins: {"<sha256 of token>":
// {"team", "user", "role"?}}) and from the MEMBERS_KV namespace (added here).

import { AwsClient } from "aws4fetch";

export interface KV {
  get(key: string): Promise<string | null>;
  put(key: string, value: string): Promise<void>;
  delete(key: string): Promise<void>;
  list(opts: { prefix: string; cursor?: string }): Promise<{ keys: { name: string }[]; list_complete: boolean; cursor?: string }>;
}

export interface Env {
  R2_ENDPOINT: string;
  R2_BUCKET: string;
  R2_REGION?: string;
  R2_ACCESS_KEY_ID: string;
  R2_SECRET_ACCESS_KEY: string;
  MEMBERS?: string;
  MEMBERS_KV?: KV;
  URL_TTL_SECONDS?: string;
  /** Largest blob a member may upload, in bytes (default 50 MB). */
  MAX_BLOB_BYTES?: string;
}

export type Role = "admin" | "member";

export interface Member {
  team: string;
  user: string;
  role: Role;
}

interface StoredMember extends Member {
  added_by: string;
  added_at: string;
}

const ID = /^[a-z0-9_-]{1,64}$/;
const STAMP = "\\d{4}-\\d{2}-\\d{2}-[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}";
/** Episode batches and snapshots: {date}-{uuid}.jsonl */
const NAME = new RegExp(`^${STAMP}\\.jsonl$`);
/** Collection versions: {date}-{uuid}.json */
const MANIFEST = new RegExp(`^${STAMP}\\.json$`);
const SHA256 = /^[0-9a-f]{64}$/;
const INDEX = /^[0-9a-f]{64}\.[a-z0-9_-]{1,32}\.idx\.gz$/;
const LOG_KINDS = new Set(["episodes", "snapshots"]);
const MAX_KEYS_PER_GET = 100;
const MAX_INDEX_BYTES = 64 * 1024 * 1024;
const MAX_MANIFEST_BYTES = 32 * 1024 * 1024;

export function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json", "cache-control": "no-store" },
  });
}

export async function sha256Hex(s: string): Promise<string> {
  const d = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(s));
  return [...new Uint8Array(d)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

function newToken(): string {
  const b = new Uint8Array(32);
  crypto.getRandomValues(b);
  return btoa(String.fromCharCode(...b)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function bootstrap(env: Env): Record<string, Partial<Member>> {
  try {
    return JSON.parse(env.MEMBERS || "{}");
  } catch {
    return {};
  }
}

const tokenKey = (hash: string) => `token:${hash}`;
const userKey = (team: string, user: string) => `user:${team}:${user}`;

export async function authenticate(req: Request, env: Env): Promise<Member | null> {
  const auth = req.headers.get("authorization") ?? "";
  const token = auth.startsWith("Bearer ") ? auth.slice(7).trim() : "";
  if (token.length < 16) return null;
  const hash = await sha256Hex(token);
  let m: Partial<Member> | undefined = bootstrap(env)[hash];
  if (m) m = { ...m, role: m.role ?? "admin" }; // secret-listed members run the team
  if (!m && env.MEMBERS_KV) {
    const raw = await env.MEMBERS_KV.get(tokenKey(hash));
    if (raw) m = JSON.parse(raw) as StoredMember;
  }
  if (!m || !ID.test(m.team ?? "") || !ID.test(m.user ?? "")) return null;
  return { team: m.team!, user: m.user!, role: m.role === "admin" ? "admin" : "member" };
}

/** Is `key` an object this member's team may read? */
export function readable(m: Member, key: unknown): key is string {
  if (typeof key !== "string") return false;
  const p = key.split("/");
  if (p[0] !== "team" || p[1] !== m.team) return false;
  if (p.length === 5 && LOG_KINDS.has(p[2]) && ID.test(p[3]) && NAME.test(p[4])) return true;
  if (p[2] !== "library") return false;
  if (p.length === 5 && p[3] === "blobs" && SHA256.test(p[4])) return true;
  if (p.length === 5 && p[3] === "index" && INDEX.test(p[4])) return true;
  return p.length === 7 && p[3] === "collections" && ID.test(p[4]) && ID.test(p[5]) && MANIFEST.test(p[6]);
}

function ttl(env: Env): number {
  const n = Number(env.URL_TTL_SECONDS ?? "300");
  return Number.isFinite(n) ? Math.min(Math.max(n, 30), 900) : 300;
}

async function presign(env: Env, method: string, path: string, query: Record<string, string> = {}, headers: Record<string, string> = {}): Promise<string> {
  const aws = new AwsClient({
    accessKeyId: env.R2_ACCESS_KEY_ID,
    secretAccessKey: env.R2_SECRET_ACCESS_KEY,
    service: "s3",
    region: env.R2_REGION || "auto",
  });
  const url = new URL(`${env.R2_ENDPOINT.replace(/\/$/, "")}/${env.R2_BUCKET}${path}`);
  for (const [k, v] of Object.entries(query)) url.searchParams.set(k, v);
  url.searchParams.set("X-Amz-Expires", String(ttl(env)));
  const signed = await aws.sign(new Request(url, { method, headers }), { aws: { signQuery: true } });
  return signed.url;
}

const encodeKey = (key: string) => "/" + key.split("/").map(encodeURIComponent).join("/");

/** Where an upload goes, or why it may not. */
export function putTarget(m: Member, body: Record<string, unknown>, env: Env): { key: string; size?: number } | string {
  const { kind, name, collection } = body;
  const size = body.size === undefined ? undefined : Number(body.size);
  if (typeof kind !== "string" || typeof name !== "string") return "kind and name are required";
  if (size !== undefined && (!Number.isInteger(size) || size < 0)) return "size must be a byte count";
  if (LOG_KINDS.has(kind)) {
    if (!NAME.test(name)) return "name must be {date}-{uuid}.jsonl";
    return { key: `team/${m.team}/${kind}/${m.user}/${name}`, size };
  }
  const limit = (max: number) => size === undefined ? "size is required" : size > max ? `too large (max ${max} bytes)` : null;
  if (kind === "blob") {
    if (!SHA256.test(name)) return "blob name must be its sha256";
    const err = limit(Number(env.MAX_BLOB_BYTES ?? 50 * 1024 * 1024));
    return err ?? { key: `team/${m.team}/library/blobs/${name}`, size };
  }
  if (kind === "index") {
    if (!INDEX.test(name)) return "index name must be <sha256>.<model>.idx.gz";
    return limit(MAX_INDEX_BYTES) ?? { key: `team/${m.team}/library/index/${name}`, size };
  }
  if (kind === "collection") {
    if (typeof collection !== "string" || !ID.test(collection)) return "collection must be an id (a-z 0-9 _ -)";
    if (!MANIFEST.test(name)) return "name must be {date}-{uuid}.json";
    return limit(MAX_MANIFEST_BYTES) ?? { key: `team/${m.team}/library/collections/${collection}/${m.user}/${name}`, size };
  }
  return "unknown kind";
}

async function listMembers(env: Env, team: string): Promise<StoredMember[]> {
  const out: StoredMember[] = [];
  for (const [, m] of Object.entries(bootstrap(env))) {
    if (m.team === team && m.user) out.push({ team, user: m.user, role: (m.role as Role) ?? "admin", added_by: "(deploy)", added_at: "" });
  }
  if (!env.MEMBERS_KV) return out;
  let cursor: string | undefined;
  do {
    const page = await env.MEMBERS_KV.list({ prefix: `user:${team}:`, cursor });
    for (const k of page.keys) {
      const hash = await env.MEMBERS_KV.get(k.name);
      const raw = hash ? await env.MEMBERS_KV.get(tokenKey(hash)) : null;
      if (raw) out.push(JSON.parse(raw) as StoredMember);
    }
    cursor = page.list_complete ? undefined : page.cursor;
  } while (cursor);
  return out;
}

async function team(req: Request, env: Env, m: Member, rest: string): Promise<Response> {
  if (req.method === "GET" && rest === "") {
    const members = (await listMembers(env, m.team)).map(({ user, role, added_by, added_at }) => ({ user, role, added_by, added_at }));
    return json({ team: m.team, members });
  }
  if (m.role !== "admin") return json({ error: "only team admins can change members" }, 403);
  if (!env.MEMBERS_KV) return json({ error: "member management needs the MEMBERS_KV namespace (see README)" }, 501);
  if (req.method === "POST" && rest === "") {
    let body: Record<string, unknown>;
    try {
      body = (await req.json()) as Record<string, unknown>;
    } catch {
      return json({ error: "bad json" }, 400);
    }
    const user = String(body.user ?? "");
    const role: Role = body.role === "admin" ? "admin" : "member";
    if (!ID.test(user)) return json({ error: "user must be an id (a-z 0-9 _ -)" }, 400);
    // Re-adding a user replaces their token (revokes the old one).
    const old = await env.MEMBERS_KV.get(userKey(m.team, user));
    if (old) await env.MEMBERS_KV.delete(tokenKey(old));
    const token = newToken();
    const hash = await sha256Hex(token);
    const stored: StoredMember = { team: m.team, user, role, added_by: m.user, added_at: new Date().toISOString() };
    await env.MEMBERS_KV.put(tokenKey(hash), JSON.stringify(stored));
    await env.MEMBERS_KV.put(userKey(m.team, user), hash);
    return json({ user, role, token, replaced: Boolean(old) });
  }
  if (req.method === "DELETE" && /^\/[a-z0-9_-]{1,64}$/.test(rest)) {
    const user = rest.slice(1);
    if (user === m.user) return json({ error: "you cannot remove yourself" }, 400);
    const hash = await env.MEMBERS_KV.get(userKey(m.team, user));
    if (!hash) return json({ error: `no member ${user} added here (members from the MEMBERS secret are changed with wrangler)` }, 404);
    await env.MEMBERS_KV.delete(tokenKey(hash));
    await env.MEMBERS_KV.delete(userKey(m.team, user));
    return json({ removed: user });
  }
  return json({ error: "not found" }, 404);
}

export default {
  async fetch(req: Request, env: Env): Promise<Response> {
    const { pathname } = new URL(req.url);
    const m = await authenticate(req, env);
    if (!m) return json({ error: "unauthorized" }, 401);

    if (req.method === "GET" && pathname === "/v1/whoami") return json(m);
    if (pathname === "/v1/team/members" || pathname.startsWith("/v1/team/members/")) {
      return team(req, env, m, pathname.slice("/v1/team/members".length));
    }
    if (req.method !== "POST") return json({ error: "not found" }, 404);

    let body: Record<string, unknown>;
    try {
      body = (await req.json()) as Record<string, unknown>;
    } catch {
      return json({ error: "bad json" }, 400);
    }

    if (pathname === "/v1/list") {
      const prefix = body.area === "library" ? `team/${m.team}/library/collections/` : `team/${m.team}/`;
      const q: Record<string, string> = { "list-type": "2", prefix, "max-keys": "1000" };
      if (typeof body.continuation_token === "string" && body.continuation_token) q["continuation-token"] = body.continuation_token;
      return json({ url: await presign(env, "GET", "/", q), expires_in: ttl(env) });
    }

    if (pathname === "/v1/get") {
      const keys = body.keys;
      const method = body.method === "HEAD" ? "HEAD" : "GET";
      if (!Array.isArray(keys) || keys.length === 0 || keys.length > MAX_KEYS_PER_GET) return json({ error: `keys: 1-${MAX_KEYS_PER_GET} object keys` }, 400);
      const bad = keys.filter((k) => !readable(m, k));
      if (bad.length) return json({ error: "forbidden keys", keys: bad }, 403);
      const urls: Record<string, string> = {};
      for (const k of keys as string[]) urls[k] = await presign(env, method, encodeKey(k));
      return json({ urls, expires_in: ttl(env) });
    }

    if (pathname === "/v1/put") {
      const t = putTarget(m, body, env);
      if (typeof t === "string") return json({ error: t }, 400);
      // Never overwrite. Content-Length is not part of a presigned signature,
      // so the declared size bounds what is allowed, not what is sent; readers
      // verify every blob against its sha256.
      const headers: Record<string, string> = { "If-None-Match": "*" };
      if (t.size !== undefined) headers["Content-Length"] = String(t.size);
      return json({ key: t.key, url: await presign(env, "PUT", encodeKey(t.key), {}, headers), headers, expires_in: ttl(env) });
    }

    return json({ error: "not found" }, 404);
  },
};
