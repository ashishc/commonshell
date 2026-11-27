# Commonshell Marketplace (design, 19 Nov 2026)

The place inside Commonshell to find, install and share **extensions**: new agents (Grok, …), tools
for agents (MCP), templates and actions, and apps. Commonshell's code stays closed; the extension
contract is public. Builds on `specs/customization.md`. The grid icon (lucide LayoutGrid) in the title
bar is reserved for it.

## Goals

1. Anyone can extend Commonshell without our source, mostly by asking an agent to build the extension.
2. Installing something from the Marketplace is safe enough to do without reading its code.
3. Supply before demand: launch with useful first-party extensions, then open it to others.
4. A business later: paid extensions with a revenue share, and teams paying for private catalogues.

## What a listing is

An **extension package** (`.csx`, a zip) with a manifest:

```json
{
  "id": "xai.grok",
  "name": "Grok",
  "publisher": "commonshell",
  "version": "1.0.0",
  "api": 1,
  "summary": "Run xAI's Grok Build in Commonshell tabs.",
  "contributes": {
    "agents": [{ "id": "grok", "label": "Grok", "acp": ["grok", "agent", "stdio"], "pty": ["grok"],
                 "instructions": "AGENTS.md", "requires": { "program": "grok", "env": ["XAI_API_KEY"] },
                 "install": "https://docs.x.ai/build/overview" }],
    "tools": [], "templates": [], "actions": [], "apps": []
  },
  "scopes": [],
  "runs_native_code": true
}
```

`contributes` can hold any mix of agents, MCP tools, templates, actions and apps. `scopes` lists what
apps may call; `runs_native_code` is true when it starts programs (agents, MCP servers).

## In the app

- **Grid icon → Marketplace:** Featured, categories (Agents, Tools, Templates, Apps), search, and
  "Installed" with updates. Same screens on the phone (browse and install to the Mac).
- **Listing page:** what it adds, screenshots, publisher (verified or not), what it can access in plain
  words ("starts the `grok` program on your Mac", "reads your sessions list", "calls api.stripe.com"),
  version history, installs and rating.
- **Install:** one confirmation that repeats the access in plain words; keys asked for at once and kept
  in the macOS keychain. Agents appear in New ▾; apps in Tools and on the phone; templates in Projects.
- **Manage:** turn off, update, roll back a version, remove. Holding ⌥ at launch starts with all
  extensions off.
- **Build your own:** "Build an extension" opens an agent tab with the SDK docs loaded; the result can be
  kept private, shared with a team, or submitted.

## Trust and safety

| Risk | Control |
|---|---|
| Malicious or broken package | Every package signed by its publisher; the Marketplace countersigns reviewed versions; the app verifies both before install |
| An app overreaching | Sandboxed frame, no file or system access, only declared scopes, every call logged |
| Native code (agents, MCP servers) | Shown as "runs on your Mac with your permissions"; reviewed before listing; still graded by our permission system (G0–G5) at run time |
| A bad version slips through | Revocation list the app checks daily: revoked versions are turned off with a notice |
| Leaked keys | Keys stay in the keychain and go only to the extension that declared them |
| Fake publishers | Verified publisher badge (domain or GitHub org proof); first-party extensions marked "by Commonshell" |

**Review (proposed):** every version is reviewed before it's public: automated checks (manifest,
scopes, known-bad patterns, size) plus a human look for anything with native code. Private and team
extensions skip review but show "not reviewed".

## Infrastructure: no servers, free tiers only

Goal: hosting costs nothing until the Marketplace is big, and stays small after that. We host only a small
signed index. Publishers host their own packages. Review happens on GitHub. No server of ours runs code.

| Piece | Where | Cost | Limit that matters (checked 19 Nov 2026) |
|---|---|---|---|
| App installers + updates | R2 `commonshell-releases` (dl/updates.commonshell.com) | $0 | 10 GB-month storage free; egress free; 1M writes / 10M reads per month free ([R2 pricing](https://developers.cloudflare.com/r2/pricing/)). A release is ~130 MB, so keep the last ~10 and delete older ones |
| Catalogue index (`index.json` + `revoked.json`, signed) | Same R2 bucket, `dl.commonshell.com/market/` | $0 | A few hundred KB. Apps fetch it at most once a day, so even 100k installs a day stays inside 10M reads a month |
| Extension packages (`.csx`) | **The publisher's own GitHub Releases**; first-party ones on ours | $0 to us | GitHub: each file under 2 GiB, no limit on total size or bandwidth ([About releases](https://docs.github.com/en/repositories/releasing-projects-on-github/about-releases)) |
| Submissions + review | Public repo `commonshell/extensions`: one PR per listing or version, adding its entry (package URL, SHA-256, publisher signature) | $0 | GitHub Actions on a public repo are free: they check the manifest, hash and signature, scopes and size. A human reviews and merges |
| Countersigning | Offline on our Mac (`pf ext countersign`), like the updater key; it rebuilds and signs `index.json`, then uploads it | $0 | No signing key on any server |
| Publisher identity | Their GitHub account or org, plus a "verified" badge for domain proof (a DNS TXT record) | $0 | No accounts or passwords for us to store |
| Install counts | GitHub's download count per release asset, plus the app's existing anonymous counter (Analite) | $0 | Counts only |
| Team catalogues | P2P over the existing team link (iroh) | $0 | iroh's public relays are run by n0; self-host one later if needed |
| Marketplace pages | Inside the app, built from `index.json`; optional web listing on Pages | $0 | No server rendering |

**How it works:**
1. `pf ext pack` builds the `.csx` and signs it with the publisher's key. The publisher attaches it to a
   GitHub Release in their own repo.
2. `pf ext submit` opens a PR to `commonshell/extensions` with the entry (it uses `gh`, so we need no
   upload server). Actions check it; we review and merge.
3. On merge, we countersign the new index and upload it to R2. Revoking a version is the same: a PR to
   `revoked.json`, then countersign.
4. The app downloads the index, then the package from GitHub. It checks the SHA-256, the publisher's
   signature and our countersignature before installing. A package someone swaps on GitHub fails the
   hash check.

**Paid extensions later:** a merchant of record that takes a share of each sale and charges no monthly
fee (e.g. Lemon Squeezy or Paddle; fees to confirm when we get there). The licence key is checked in the
app. We still run no server.

**What would cost money, and when:**
- More than about 10 GB of app releases kept on R2: about $0.015 per GB-month. Pruning old releases avoids it.
- A real backend (accounts, reviews, ratings with text). Leave it out: ratings can wait, or use GitHub
  Discussions on the index repo.
- Running our own iroh relay. Only needed if n0's public relays stop being enough.

**Not checked yet:** the free limits for Cloudflare Pages bandwidth and Workers requests. This design
doesn't need either.

## Supply: first extensions (by Commonshell)

| Extension | Type | Why first |
|---|---|---|
| Grok | Agent | The user's example; proves "bring any AI" |
| Codex, OpenCode, Kiro, Antigravity | Agents | Already built in; move them into packages to prove the format |
| Launch kit | Template | Ties to the market plan (build and launch) |
| Weekly SEO check, competitor digest | Schedule templates | Marketing jobs for solo founders |
| Stripe MRR, signups | Apps + tools | Shows apps and keys working end to end |

Then invite 10–20 builders (from the beachhead in the market analysis) to make extensions before the
public launch, so the Marketplace opens with variety.

## Business model (later, to validate)

- Free extensions from day one.
- Paid extensions: one-time or monthly, sold through the Marketplace; Commonshell keeps a share (the
  usual range is 15–30%).
- Teams: a private catalogue of the team's own extensions, shared over the P2P team link.
- Don't announce prices until decided (brand.md).

## Build order

| Step | What | Depends on |
|---|---|---|
| 1 | Extension manifest + local install from a folder; agents first (Grok); "Add an agent" | — |
| 2 | Package signing, `pf ext new / dev / pack`, install from a `.csx` file | 1 |
| 3 | Marketplace screens (grid icon) reading a catalogue from R2; first-party listings only | 2 |
| 4 | Templates, actions and MCP tools in packages | 1 |
| 5 | Apps runtime (sandbox, scopes, bridge) and the SDK; "Build an extension" agent | 2 |
| 6 | Third-party submissions with review, verified publishers, revocation | 3 |
| 7 | Team catalogues; paid extensions | 6 |

## Open decisions

1. Review: every public version reviewed (recommended at first), or open listing with ratings?
2. Allow third-party native code (agents, MCP servers) at launch, or only after review is running?
3. SDK and docs under a permissive license while the app stays closed (recommended)?
4. Marketplace address: `market.commonshell.com` or inside `commonshell.com/market`?
