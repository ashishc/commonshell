# Commonshell team Worker

The only thing that holds storage credentials. Commonshell authenticates with a
member token and gets back short-lived presigned URLs for Cloudflare R2, scoped
to what that member may do. Team admins also manage members through it.

| Route | Gives | Scope |
|---|---|---|
| `GET /v1/whoami` | `{team, user, role}` | |
| `POST /v1/list` | presigned LIST | `team/{team}/` (learning memory), or `{"area": "library"}` → `team/{team}/library/collections/` |
| `POST /v1/get` `{keys, method?}` | presigned GETs (or HEADs) | keys under the team: episode log, library blobs, indexes, collection versions |
| `POST /v1/put` `{kind: episodes\|snapshots, name}` | presigned PUT, create-only | `team/{team}/{kind}/{caller}/` |
| `POST /v1/put` `{kind: blob\|index, name, size}` | presigned PUT, create-only | `team/{team}/library/blobs/<sha256>` or `library/index/<sha256>.<model>.idx.gz` (content-addressed: anyone adds, nobody replaces) |
| `POST /v1/put` `{kind: collection, collection, name, size}` | presigned PUT, create-only | `team/{team}/library/collections/{id}/{caller}/` |
| `GET /v1/team/members` | the member list | any member |
| `POST /v1/team/members` `{user, role?}` | `{token}` (shown once) | admins; re-adding a user replaces their token |
| `DELETE /v1/team/members/{user}` | | admins; the token stops working at once |

URLs live `URL_TTL_SECONDS` (default 300 s, max 900). Library blobs are capped at
`MAX_BLOB_BYTES` (default 50 MB) by declared size; Commonshell verifies every
downloaded file against its sha256, so a wrong upload can't be passed off as a
file.

## Deploy

1. Create the bucket: `npx wrangler r2 bucket create pathfinder-memory`.
2. Cloudflare dashboard → R2 → *Manage API tokens*: create a token with
   **Object Read & Write** on that bucket only. Note its access key ID and secret.
3. Set your account ID in `R2_ENDPOINT` in `wrangler.toml`.
4. `npx wrangler kv namespace create MEMBERS_KV` and put the printed id in `wrangler.toml`.
5. `npm install`, then store the secrets:
   ```sh
   npx wrangler secret put R2_ACCESS_KEY_ID
   npx wrangler secret put R2_SECRET_ACCESS_KEY
   ```
6. Make yourself the first admin: `npm run new-member -- <team-id> <your-id>`
   prints a token and a line for the `MEMBERS` secret. Store it with
   `npx wrangler secret put MEMBERS` → `{"<hash>": {"team": "acme", "user": "you"}}`.
7. `npx wrangler deploy`. In Commonshell, Settings → Team: set the team ID, your
   ID, the Worker URL and your token.

## Managing the team

After that, nobody needs wrangler: admins add people in **Settings → Team →
Members** (or `cs team cloud add-member <id> [--admin]`), which shows the new token
once to send privately, and remove them there (`cs team cloud remove-member <id>`).
Members listed in the `MEMBERS` secret are admins and are changed with wrangler.

Tests: `npm test`. Local run against any S3-compatible store: put `R2_*` and
`MEMBERS` in `.dev.vars`, then `npx wrangler dev` (KV is simulated locally).
