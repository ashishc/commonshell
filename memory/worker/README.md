# Pathfinder memory Worker

Issues short-lived, scoped presigned URLs for the team episode log in
Cloudflare R2. Pathfinder never holds storage credentials; it only has a
member token for this Worker.

| Route | Gives | Scope |
|---|---|---|
| `POST /v1/list` | presigned LIST | `team/{team}/` |
| `POST /v1/get` `{keys}` | presigned GETs | keys under `team/{team}/episodes|snapshots/` |
| `POST /v1/put` `{kind, name}` | presigned PUT, create-only | `team/{team}/{kind}/{caller}/` |
| `GET /v1/whoami` | `{team, user}` | |

URLs live `URL_TTL_SECONDS` (default 300 s, max 900).

## Deploy

1. Create the bucket: `npx wrangler r2 bucket create pathfinder-memory`.
2. In the Cloudflare dashboard → R2 → *Manage API tokens*, create a token with
   **Object Read & Write** on that bucket only. Note its access key ID and secret.
3. Set your account ID in `R2_ENDPOINT` in `wrangler.toml`.
4. `npm install`, then store the secrets:
   ```sh
   npx wrangler secret put R2_ACCESS_KEY_ID
   npx wrangler secret put R2_SECRET_ACCESS_KEY
   ```
5. For each member, `npm run new-member -- <team-id> <user-id>`. Give the
   member their token (it is printed once). Collect the printed entries into
   one JSON object and store it:
   `npx wrangler secret put MEMBERS` → `{"<hash>": {"team": "acme", "user": "alice"}, ...}`.
   To revoke a member, remove their entry and put the secret again.
6. `npx wrangler deploy`. Members set `PF_MEMORY_WORKER_URL` to the Worker URL.

Tests: `npm test`. Local run against any S3-compatible store (e.g. MinIO):
put `R2_*` and `MEMBERS` in `.dev.vars`, then `npx wrangler dev`.
