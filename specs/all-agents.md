# Every coding agent in Commonshell (design, 19 Nov 2026)

How to support all of today's coding agents, based on how T3 Code (pingdotgg/t3code, MIT, commit
803f21f6 of 19 Nov 2026) does it. We use it as a reference only: we write our own Rust and copy no code.

## What T3 Code does

1. **The public ACP registry is the catalogue.** Its `packages/provider-acp-registry` reads
   `https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json`, the registry Zed and JetBrains
   also use (Apache-2.0, agentclientprotocol/registry). Today it lists **46 agents**: Gemini CLI, GitHub
   Copilot, Cursor, Codex, Claude Agent, Grok Build, Goose, Amp, Cline, Devin, Junie, Kiro, Kimi, Qwen
   Code, Mistral Vibe, OpenCode, Factory Droid, Auggie, Poolside, and others.
2. **Three ways to install, all pinned to an exact version:**
   - `binary`: a download for each platform (`darwin-aarch64`, `darwin-x86_64`, …) with `cmd`, `args`
     and a `sha256`. T3 checks the hash, limits the archive to 1 GB, rejects unsafe archive paths and
     unpacks into its tools folder, with one folder per agent and version.
   - `npx`: an npm package at an exact version (for example `@xai-official/grok@1.0.90` with
     `agent stdio`). T3 installs it once into its own folder with npm and keeps a receipt, instead of
     running `npx` every time.
   - `uvx`: a Python package that uv installs the same way.
3. **Sign-in through ACP.** It reads `authMethods` from `initialize`, calls `authenticate`, and opens a
   terminal when a method needs one. It remembers who is signed in for each agent.
4. **Small adapters for each agent's quirks, on one shared ACP runtime.** Claude's subagents, Copilot,
   Kimi, Droid, Devin and OpenCode each get a file of 60–260 lines. A few agents with richer protocols
   get their own driver: Codex app-server, Cursor, OpenCode, Grok, Kiro, Pi and Antigravity.
5. **Probe and status.** Each agent shows as installed, needs sign-in, needs update or unavailable. The
   registry is cached, at most 1 MB, and searched locally.

## Where Commonshell stands

- `crates/pf-session/src/engines.rs` has 5 agents typed in by hand: Antigravity, OpenCode, Kiro, Codex
  and Grok. Grok is untested. It also lets settings add more (`Settings::engines`), but there's no UI for it.
- An agent works only if its program is already on PATH. Nothing installs agents for the user.
- `acp.rs` never calls `authenticate`. Agents that need a sign-in (Gemini, Copilot, Cursor, …) fail
  with an auth error.

## Design

**1. Registry catalogue, free to host.** Fetch the registry at most once a day and cache it in
`~/.pathfinder/acp-registry/registry.json`. Ship a copy inside the app for first launch and for use
offline. We host nothing, so this fits the zero-hosting-cost rule. Pick the macOS build: on Macs, 24
agents ship a binary, 20 use npx and 2 use uvx.

**2. Install for the user, safely.**
- *Binary:* download the archive, check its `sha256` from the registry, check that each file in the
  archive stays inside its target folder, and unpack it into
  `~/.pathfinder/agents/<id>/<version>/<platform>/`. Remove the quarantine flag only on our own unpacked
  copy.
- *npx / uvx:* run `npm install --prefix ~/.pathfinder/agents/<id>/<version>/npm <pkg>@<exact>` (or the
  `uv tool` equivalent) and write a receipt file. Accept only exact versions (no ranges, no `latest`).
- *Agent already installed:* if the program is already on PATH (for example `grok`, `kiro-cli`), use it
  and say so.
- *Missing Node or uv:* say "Needs Node.js" with an install link. **Decision needed** (see below):
  whether to download a pinned Node runtime ourselves so it works on a clean Mac.

**3. Sign-in.** Add `authMethods` and `authenticate` to `acp.rs`. Methods that can run on their own run
directly. "Terminal" methods open a terminal tab running the agent's login. API-key methods ask for the
key once, keep it in the macOS Keychain, and pass it to that agent only as an environment variable. The
tab shows "Sign in to Gemini" instead of an error.

**4. Engines = registry + overrides.** `engines::all()` becomes: Claude Code (native, as now) + registry
agents + a small table of overrides (terminal-mode command, instructions file, quirks) + settings. The
existing five map to their registry entries: `codex-acp`, `grok-build`, `kiro`, `opencode`,
`antigravity-acp`. Per-agent code is added only when an agent behaves differently, as T3 does.

**5. UI.**
- *New ▾:* lists installed agents first, then "More agents…", which opens a searchable list with the
  icon, description, publisher, licence and how it installs.
- *Agent page:* buttons for **Install** (one confirmation: "downloads X from github.com/… and runs it on
  your Mac with your permissions"), **Sign in**, **Update**, **Remove**.
- *Phone:* shows the same list and can install an agent on the Mac.

**6. Safety.** Pinned versions, checked hashes, bounded downloads and unpacking, and a plain-words
confirmation before anything is installed. Every agent's tool calls still go through G0–G5 grading.
Agents whose licence is "proprietary" are shown as such.

**7. Marketplace link.** The Marketplace's "Agents" category is the registry. Agents not in the
registry use the `.csx` `contributes.agents` format from `specs/marketplace.md`.

## Build order

| Step | What | Size |
|---|---|---|
| 1 | ACP sign-in (`authMethods` / `authenticate`, terminal and API-key methods), tested with the fake ACP agent | small–medium |
| 2 | Read and cache the registry; engines = registry + overrides + settings; the existing five map to their entries | medium |
| 3 | Install binary agents (hash, safe unpack, versioned folder); status: installed / needs sign-in / update | medium |
| 4 | Install npx/uvx agents (exact-version install + receipt) | medium |
| 5 | "More agents…" list, agent page, phone list | medium |
| 6 | Per-agent adapters where needed (Claude subagents, Copilot, Cursor, Codex app-server) | as found |

Steps 1–3 alone make Gemini, Copilot, Cursor, Goose, Amp, Junie and the other binary agents work on a
clean Mac. Each step can be tested with the fake ACP agent and needs no paid sessions. Before release,
check a few real agents live, with the user's OK.

## Decisions for the user

1. **Node.js on clean Macs:** download a pinned Node runtime on demand (about 40 MB, the npx agents work
   for everyone), or ask people to install Node themselves?
2. **Which agents to show:** all 46 (as T3 and Zed do), or a curated list with "Show all"?
3. **Start with step 1 (sign-in)?** It's the smallest change and it unblocks the most agents.
