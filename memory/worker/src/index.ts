// Pathfinder learning memory: the only thing that holds storage credentials.
//
// A team member authenticates with a bearer token; the Worker answers with
// short-lived presigned URLs scoped to what that member may do:
//
//   POST /v1/list  {continuation_token?}  → {url}         LIST team/{team}/
//   POST /v1/get   {keys: [...]}          → {urls: {...}} GET objects under team/{team}/
//   POST /v1/put   {kind, name}           → {key, url, headers}
//        PUT team/{team}/{kind}/{caller}/{name} only; create-only (If-None-Match: *)
//   GET  /v1/whoami                       → {team, user}
//
// Members: secret MEMBERS = {"<sha256 hex of token>": {"team": "acme", "user": "alice"}}.

import { AwsClient } from "aws4fetch";

export interface Env {
  R2_ENDPOINT: string;
  R2_BUCKET: string;
  R2_REGION?: string;
  R2_ACCESS_KEY_ID: string;
  R2_SECRET_ACCESS_KEY: string;
  MEMBERS: string;
  URL_TTL_SECONDS?: string;
}

interface Member {
  team: string;
  user: string;
}

const ID = /^[a-z0-9_-]{1,64}$/;
const NAME = /^\d{4}-\d{2}-\d{2}-[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\.jsonl$/;
const KINDS = new Set(["episodes", "snapshots"]);
const MAX_KEYS_PER_GET = 50;

export function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json", "cache-control": "no-store" },
  });
}

async function sha256Hex(s: string): Promise<string> {
  const d = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(s));
  return [...new Uint8Array(d)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

export async function authenticate(req: Request, env: Env): Promise<Member | null> {
  const auth = req.headers.get("authorization") ?? "";
  const token = auth.startsWith("Bearer ") ? auth.slice(7).trim() : "";
  if (token.length < 16) return null;
  let members: Record<string, Member>;
  try {
    members = JSON.parse(env.MEMBERS || "{}");
  } catch {
    return null;
  }
  const m = members[await sha256Hex(token)];
  return m && ID.test(m.team) && ID.test(m.user) ? m : null;
}

/** Is `key` an object this member's team may read? */
export function readable(m: Member, key: unknown): key is string {
  if (typeof key !== "string") return false;
  const parts = key.split("/");
  return (
    parts.length === 5 &&
    parts[0] === "team" &&
    parts[1] === m.team &&
    KINDS.has(parts[2]) &&
    ID.test(parts[3]) &&
    NAME.test(parts[4])
  );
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

export default {
  async fetch(req: Request, env: Env): Promise<Response> {
    const { pathname } = new URL(req.url);
    const m = await authenticate(req, env);
    if (!m) return json({ error: "unauthorized" }, 401);

    if (req.method === "GET" && pathname === "/v1/whoami") return json(m);
    if (req.method !== "POST") return json({ error: "not found" }, 404);

    let body: Record<string, unknown>;
    try {
      body = (await req.json()) as Record<string, unknown>;
    } catch {
      return json({ error: "bad json" }, 400);
    }

    if (pathname === "/v1/list") {
      const q: Record<string, string> = { "list-type": "2", prefix: `team/${m.team}/`, "max-keys": "1000" };
      if (typeof body.continuation_token === "string" && body.continuation_token) q["continuation-token"] = body.continuation_token;
      return json({ url: await presign(env, "GET", "/", q), expires_in: ttl(env) });
    }

    if (pathname === "/v1/get") {
      const keys = body.keys;
      if (!Array.isArray(keys) || keys.length === 0 || keys.length > MAX_KEYS_PER_GET) return json({ error: "keys: 1-50 object keys" }, 400);
      const bad = keys.filter((k) => !readable(m, k));
      if (bad.length) return json({ error: "forbidden keys", keys: bad }, 403);
      const urls: Record<string, string> = {};
      for (const k of keys as string[]) urls[k] = await presign(env, "GET", encodeKey(k));
      return json({ urls, expires_in: ttl(env) });
    }

    if (pathname === "/v1/put") {
      const { kind, name } = body;
      if (typeof kind !== "string" || !KINDS.has(kind) || typeof name !== "string" || !NAME.test(name)) {
        return json({ error: "kind must be episodes|snapshots and name {date}-{uuid}.jsonl" }, 400);
      }
      // Writes only ever go under the caller's own prefix, and never overwrite.
      const key = `team/${m.team}/${kind}/${m.user}/${name}`;
      const headers = { "If-None-Match": "*" };
      return json({ key, url: await presign(env, "PUT", encodeKey(key), {}, headers), headers, expires_in: ttl(env) });
    }

    return json({ error: "not found" }, 404);
  },
};
