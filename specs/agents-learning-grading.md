# Design: other coding agents, shared learning, graded permissions, fast-tracked tasks

Status: built 2026-11-11, except where noted below. Research is current to
that date; every agent named here changes monthly, so re-check the cited docs.

| Part | Where | State |
|---|---|---|
| ACP driver, agent registry, agent menu, tab badge | `cs-session/src/{acp,engines}.rs`, `TitleBar.tsx` | Built; tests: `acp_tests.rs`, `tests/agents.side` |
| Terminal mode for other agents (their own UI) | `Manager::start_engine` | Built |
| Recall, MCP, provenance and observed lessons for every agent | `observe.rs`, `AgentSetup::{mcp,recall}`, `Episode::agent` | Built |
| Grader (rules, G0–G5, learned trust, shadow log, stats) | `cs-session/src/grade.rs`, Settings → Permissions | Built; shadow is the default |
| Claude terminal tabs: `PermissionRequest` hook | `cs memory hook permission` | Built |
| Codex, Gemini, Kiro terminal hooks | — | Not built: it means writing to their config files, which this design protects |
| Autonomous mode in a macOS sandbox (ACP tabs) | `cs-session/src/sandbox.rs` | Built |
| Plan cache (§5.1) | `cs-core` `plan_templates`, `planner::instantiate` | Built |
| Learnings with the next task (§5.3) | MCP `get_next_task` → `learnings` | Built |
| Skill export (§5.4) | `cs patterns export-skill` | Built |
| Per-task pre-approval (§5.2), routing suggestions (§5.5), Undo on automatic approvals, losing trust on bad outcomes, review of learnings from untrusted folders | — | Not built yet |

## What this answers

1. **Other agents.** How a Commonshell tab can run Kiro, OpenCode, Codex, Gemini
   CLI and others, not only Claude Code.
2. **Learning across agents.** How recall, `memory_record`, team sharing and the
   library work the same whichever agent a tab runs.
3. **Grading to skip permission prompts.** How Commonshell grades each action an
   agent asks to take, and approves the safe ones itself, based on fixed rules
   plus what it has learned about this user and project.
4. **Fast-tracking.** How a task that resembles work done before gets done
   faster: a reused plan, pre-approved permissions, the right context loaded
   first, and the right agent for the job.

The short version: drive every agent other than Claude through the **Agent Client
Protocol (ACP)**, which already gives one shape for sessions, tool calls and
permission requests. Give every agent Commonshell's MCP server, so memory works
the same everywhere. Put one **grader** in front of every permission request.
Keep a **plan cache** of work that succeeded. None of this needs an extra LLM
in the default setup.

---

## 1. Research: the agents and the standards they share

### 1.1 How each agent can be driven

| Agent | Programmatic control | Permission model | Hooks | Instructions file | Skills |
|---|---|---|---|---|---|
| **Claude Code** | Native: PTY, or `-p` with stream-json and the `can_use_tool` control protocol (what Commonshell uses today). ACP through an adapter built on the Agent SDK. | Modes: default (Manual), `acceptEdits`, `plan`, `auto` (a classifier reviews calls), `dontAsk`, `bypassPermissions`. Deny rules always win. | Full: `PreToolUse` (allow/deny/ask/defer), `PermissionRequest` (allow with `updatedInput`/`updatedPermissions`, or deny), `SessionStart`, `Stop`, `SessionEnd`, `PermissionDenied` | `CLAUDE.md` | `SKILL.md` |
| **Codex CLI** | ACP through an adapter. | Approval policy `untrusted` / `on-request` / `never`, plus an OS-enforced sandbox that is on by default. | Stable since about v0.124: `PreToolUse`, `PermissionRequest`, `PostToolUse`, `SessionStart`, `Stop`, … in `hooks.json` or `config.toml` | `AGENTS.md` | `.agents/skills/` |
| **Gemini CLI** | Native ACP (`--acp`). | `default` / `auto_edit` / `yolo`; sandbox opt-in (Docker or Seatbelt). | `BeforeTool`, `SessionStart`, `BeforeModel`/`AfterModel`; reported to fail open | `GEMINI.md`, `AGENTS.md` | `.gemini/skills/` |
| **OpenCode** | Native ACP (`opencode acp`, JSON-RPC on stdio, several sessions per process), plus an HTTP/OpenAPI server (`opencode serve`). | `permission` config: per tool `allow` / `ask` / `deny`, last matching rule wins. | Plugins: `permission.ask` (only for calls already at "ask"), `tool.execute.before` (deny backstop) | `AGENTS.md`, falls back to `CLAUDE.md` | `.opencode/skills/` |
| **Kiro CLI** | Native ACP (`kiro-cli acp`; for V3, `--agent-engine=v3`), newline-delimited JSON-RPC, plus `_kiro.dev/` extension methods. | V3: layered `permissions.yaml` (built-in, user, workspace, agent, session), deny wins; untrusted workspaces ask for every shell or MCP call. | `.kiro/hooks/*.json`: shell or agent-prompt actions | Steering files (`.kiro/steering`, with inclusion modes) | `.kiro/skills/` (reported as partial) |
| **Others** (Goose, Copilot CLI, Cursor CLI, Amp, …) | Most are in the ACP registry (40+ agents). | Varies. | Varies. | Mostly `AGENTS.md` | Mostly `SKILL.md` |

Shared standards that make one design possible:

- **ACP** (Zed and others; 1.0 in mid-2026) is to coding agents what LSP is to
  language servers. The parts this design depends on, from the schema:
  - **Session calls:** `initialize`, `session/new` (takes `cwd` and
    **`mcpServers`**), `session/prompt`, and streamed `session/update`
    notifications. `session/load` and `session/resume` exist when the agent
    advertises them.
  - **Tool calls:** carry `kind` (`read`, `edit`, `delete`, `move`, `search`,
    `execute`, `fetch`, …), `title`, `locations`, `rawInput`, `status`, and diff
    or terminal content.
  - **`session/request_permission`:** carries `toolCall` and `options` whose
    `kind` is `allow_once`, `allow_always`, `reject_once` or `reject_always`.
    The client answers `{outcome: "selected", optionId}` or `cancelled`. The
    agent, not the client, remembers "always" decisions.
  - **Client capabilities:** the client may offer `fs/read_text_file`,
    `fs/write_text_file` and `terminal/*`, so the client, not the agent, can
    run commands and touch files.
- **MCP** (Anthropic, now under the Linux Foundation's Agentic AI Foundation):
  every agent above can use an MCP server, and ACP passes them per session.
- **AGENTS.md** (OpenAI, also under the Agentic AI Foundation): project
  instructions read by Codex, Gemini CLI, OpenCode, Cursor, Copilot, Amp and
  others; reported adoption is 60,000+ repositories.
- **Agent Skills** (`SKILL.md`, agentskills.io, open since December 2025):
  reusable procedures, read by 30–40+ tools from `.agents/skills/` or each
  tool's own folder.

### 1.2 What the research says about grading and learning

- **Graded auto-approval works, but isn't safe on its own.** Claude Code's auto
  mode routes each call through a classifier that blocks irreversible,
  destructive or outward-facing actions. Reads and edits in the working
  directory skip it, and after 3 blocks in a row (or 20 in a session) it falls
  back to asking. Anthropic's docs say it reduces prompts but doesn't guarantee
  safety: one report cites a 17% miss rate on real overeager actions, and an
  August 2026 bypass chain was published. Lesson: **rules first, a grader
  second, and a sandbox for unattended runs**.
- **Policy at the tool-call level is effective and doesn't need changes inside
  the agent.** Progent (2025) enforces per-call policies written as JSON
  Schema, and reports 0% attack success on agent security benchmarks while
  keeping the agents useful. Commonshell sits in exactly that position, between
  the agent and its tools.
- **Hooks are guardrails, not a security boundary.** Some fail open: Gemini
  reportedly proceeds if a hook crashes, and malformed output counts as allow.
  The grader must fail closed, and dangerous work belongs in a sandbox.
- **Memory is an attack surface.** In Cisco's MemoryTrap (March 2026), a
  cloned repository's install script rewrote `~/.claude/projects/*/memory`
  and the global hooks settings, and the compromise carried into later
  sessions. Anthropic fixed it in v2.1.50. OWASP's 2026 note makes the same
  point. Learned trust and learnings must never become instructions without a
  check, and agents must never be able to edit Commonshell's own config.
- **Reusing past plans cuts cost and time.** Agentic Plan Caching (NeurIPS
  2025) pulls plan templates out of finished runs, matches new tasks to them
  by keywords, and adapts them with a small model. It reports 46.6% lower cost
  while keeping 96.7% of accuracy. Agent Workflow Memory and ExpeL show the
  same for reusing workflows and insights; skill libraries (Voyager, and now
  `SKILL.md`) make them portable. A 2026 survey of 3,283 papers finds
  procedural memory growing fastest.

---

## 2. Running other agents

### 2.1 One driver interface, two implementations

`cs-session` today spawns `claude`: in a PTY for terminal mode, or `-p` with
stream-json for chat mode. Generalise it to an `AgentDriver` with two
implementations.

```text
cs-session
  AgentKind        claude | codex | gemini | opencode | kiro | custom(command)
  AgentDriver      start / prompt / cancel / resume / answer_permission
    ├─ ClaudeDriver   today's code: PTY, or stream-json + can_use_tool
    └─ AcpDriver      any ACP agent over stdio JSON-RPC
```

- **Chat mode** uses the driver.
  - **Claude:** keeps its native path, which is better tested and supports
    resume.
  - **Other agents:** `AcpDriver` launches the agent's ACP command, calls
    `initialize` (offering `fs` and `terminal`, see 2.3), and opens a session
    with `session/new {cwd, mcpServers: [commonshell]}`.
  - **Mapping to the UI:** `session/update` notifications map onto the
    existing chat items (message chunks to replies, `tool_call` and
    `tool_call_update` to tool cards with diffs, plans to the plan view).
  - **Permissions:** `session/request_permission` goes to the grader (§4), and
    then to the same permission card the Claude chat uses if it still needs
    the user.
- **Terminal mode** runs the agent's own TUI in the PTY, exactly as for
  Claude. Its permission prompts are its own. Commonshell grades them through
  the agent's hooks where it has them (Claude `PermissionRequest`, Codex
  `PermissionRequest`, Gemini `BeforeTool`, Kiro hooks); otherwise terminal
  mode simply has no grading for that agent.
- **Resume** uses `session/load` or `session/resume` when the agent advertises
  them. Otherwise the tab restarts with a recap prompt built from the stored
  transcript, so restarts keep the conversation as tabs do today.
- **One agent per tab.** The tab shows which agent it runs (badge and icon).
  The New-tab menu lists the agents found on this Mac; detection runs once per
  launch: `which kiro-cli opencode gemini codex`, plus the adapters'
  npm packages.

### 2.2 The agent registry

A small table built into Commonshell, overridable in Settings → Agents.

```toml
[agent.opencode]
acp = ["opencode", "acp"]
pty = ["opencode"]
instructions = "AGENTS.md"
skills = ".opencode/skills"

[agent.kiro]
acp = ["kiro-cli", "acp", "--agent-engine=v3"]
pty = ["kiro-cli", "chat"]
instructions = ".kiro/steering/commonshell.md"

[agent.codex]
acp = ["npx", "@zed-industries/codex-acp"]   # adapter; pinned version
pty = ["codex"]
instructions = "AGENTS.md"
skills = ".agents/skills"
```

`custom` agents are any ACP command the user adds. Versions of adapters are
pinned and checked in Settings → Setup, like the Claude CLI is today.

### 2.3 Files and commands go through Commonshell when the agent allows it

When an ACP agent accepts the client's `fs/*` and `terminal/*` capabilities,
it reads, writes and runs commands *through Commonshell*. That gives three
things for free:

- **One place to grade.** Every write and every command passes the grader,
  even ones the agent itself would not have asked about.
- **One record for the Files tab** of what each agent touched, so it works for
  every agent as it does for Claude.
- **One sandbox to put around unattended runs** (see 4.5).

An agent that ignores these capabilities still works; Commonshell then only sees
what the agent reports and asks about.

### 2.4 Instructions and skills each agent will read

Commonshell writes its session note (memory rules, tools available) where each
agent looks:

- **`AGENTS.md`:** a delimited `<!-- commonshell -->` block, only when the user
  allows Commonshell to touch project files. The default is not to touch them.
- **Per agent, where possible:** ACP `session/new` `systemPrompt`, Claude's
  `--append-system-prompt` (today), and Kiro steering.

High-confidence patterns can be exported as **Agent Skills** (§5.4) into
`.agents/skills/`, which most of these tools read.

---

## 3. Learning, the same for every agent

| Piece | Claude (today) | Any ACP agent |
|---|---|---|
| Tools (`memory_record`, `memory_search`, library, goals) | `cs mcp` registered in Claude's MCP config | `cs mcp` passed in `session/new.mcpServers`, so the tools are present for every agent with no setup |
| Recall at start | `SessionStart` hook prints the digest | The driver puts the digest in `systemPrompt` (when supported) or as a leading text block in the first `session/prompt` |
| Recall for the task | `UserPromptSubmit` hook | The driver adds the task digest to the first prompt the same way |
| Write-back | Claude calls `memory_record`; the optional LLM summary only with a key | Same tool call. Plus the observed-outcome learner below, which needs no LLM. |
| Team sync, backup, library | Unchanged: they work on the ledger, not on the agent | Unchanged |

### 3.1 Learning from what happened, without an LLM

ACP tool calls carry a `kind`, a status and terminal output. Claude's
stream-json carries the same. From these the driver records *observations*
deterministically, with no model involved:

- **A failed command, then a passing one with the same intent** (same
  executable and subcommand, for example `npm ci` → fails → `npm ci
  --registry=…` → passes) is a candidate `failed` learning with a `why` (the
  error's last lines) and an `instead` (the passing command).
- **A test command** that went red → green after edits to file X is a
  candidate `worked` learning: "the fix for <test> was in X".
- **A permission the user denied**, and what the agent did instead, is a
  candidate `decision`.

Candidates aren't stored as learnings directly. At the end of the turn the
driver shows them to the agent ("Commonshell noticed: … Record any that are
worth keeping with memory_record, in your own words"), and they appear in the
UI for the user to keep or dismiss. That keeps the agent, already the strongest
model in the loop, as the author, and the observation as evidence.

### 3.2 Where a learning came from, and why it can be trusted

Each episode gains `agent` (`claude`, `kiro`, …) and `model` fields, plus
`source`:

- `recorded`: the agent called `memory_record`.
- `observed`: kept from 3.1.
- `user`: typed by the user.
- `team`: received from a teammate. Team learnings are already signed.

Recall shows learnings as **quoted data with their source**, never as
instructions. ("A learning from Kiro, 3 days ago: …".) Following the MemoryTrap
lessons:

- **Memory and config stay out of agents' reach.** Commonshell's memory lives
  in its own ledger, and Commonshell's own config files (hooks, settings,
  memory) are on the grader's *protected paths*. No agent may write to them
  without the user.
- **Learnings from a session in an untrusted folder** (a fresh clone not yet
  marked trusted, the same idea as Kiro's workspace trust) stay `private` and
  pending until the user keeps them.

---

## 4. Grading permissions

Every permission request, from any agent and either mode, goes through one
function:

```text
grade(request) -> Decision { verdict: Allow | Ask | Deny, grade: G0..G5, reason, evidence }
```

### 4.1 Pipeline (fail closed at every step)

1. **Normalise** the request into an `Action`:
   - **Fields:** tool kind (`read`, `edit`, `delete`, `move`, `execute`,
     `fetch`, `mcp`), paths made absolute, and for commands the parsed argv
     with pipes, redirections and `$(…)` split out.
   - **Signature:** a normalised form with variable parts generalised, used to
     look up learned trust in step 4. For example, `Bash: cargo test -p <crate>`
     or `Edit: src/**/*.rs`.
   - **Sources:** ACP `toolCall` (`kind`, `locations`, `rawInput`), Claude
     `can_use_tool` (`tool_name`, `input`), or a hook's `tool_input`.
2. **Hard rules** (user, project and team policy, deny wins):
   - **Always deny:** writes to protected paths (Commonshell config, agent
     hook and settings files, `~/.ssh`, keychains, `.git/` internals), secret
     exfiltration patterns, `curl … | sh`.
   - **Always ask:** anything the user marked "always ask".
   - Users' own allow rules apply here too, as in Claude.
3. **Static grade** with a deterministic classifier (no model):

   | Grade | Meaning | Examples |
   |---|---|---|
   | G0 | Read only, inside the project | read, search, `git status`, `ls` |
   | G1 | Reversible edit inside the project, in a git work tree | edit or create tracked files |
   | G2 | Local command with no outside effect | tests, build, lint, format, `git commit` |
   | G3 | Fetches from or installs from the network | `npm ci` from a lockfile, `cargo fetch`, read-only HTTP |
   | G4 | Writes outside the project, or affects other people | `git push`, writes outside the workspace, sending messages, publishing |
   | G5 | Destructive, irreversible, credentials or production | `rm -rf` outside build dirs, `git reset --hard`, force push, deploys, migrations, IAM |

   Unknown commands start at G3 (or G4 if they touch the network or paths
   outside the project), never lower.
4. **Learned trust** for the action's signature in this project (§4.2).
5. **Decide** by mode:

   | Mode | G0 | G1 | G2 | G3 | G4 | G5 |
   |---|---|---|---|---|---|---|
   | Careful | allow | ask | ask | ask | ask | ask |
   | Balanced (default) | allow | allow | allow if trusted, else ask | ask | ask | ask |
   | Autonomous (sandbox only) | allow | allow | allow | allow if trusted, else ask | ask | deny |

   "Trusted" means the signature passed §4.2. Nothing at G4 or G5 is ever
   allowed without the user, in any mode.
6. **Optional second opinion** for actions still at "ask" that aren't G4–G5.
   A small *local* model can be asked "is this within the user's request?",
   given the task and the action, and it may only turn an ask into an allow
   for G1–G2. It ships disabled, and is enabled only after it matches user
   decisions in shadow mode (§4.4), per the project rule that local models only
   replace checkable work.

### 4.2 Learned trust: earning and losing it

Per project, per signature, Commonshell keeps a record:

```text
TrustRecord { signature, grade, approvals, denials, last_approved_at,
              bad_outcomes, since }   # in the ledger DB, never in agent-editable files
```

- **Earned** when the user approved the same signature *N* times with no
  denial: *N* = 3 for G2, and 5 for G3 in Autonomous mode only. An "always
  allow" answer counts as earned at once, for G0–G2 only.
- **Lost at once** on any of these: a denial; a bad outcome (the action's
  changes reverted by the user within the session, an "undo", or tests
  newly broken right after it); or 30 days without use.
- **Never earned for G4–G5.** Trust only ever *lowers the friction* for G1–G3.
- **Team-shared trust is a suggestion, not a grant.** A teammate's trusted
  signatures can be offered ("Priya allows `pnpm test` in this repo — allow it
  here too?") but never applied automatically. Otherwise one compromised
  teammate could widen everyone's permissions.

### 4.3 What the user sees

- **A quiet line for each automatic approval,** in place of the prompt:
  "Allowed `cargo test -p cs-team` (G2, approved 4× before) · Undo · Always
  ask". Undo reverts the change where possible (git) and revokes the trust.
- **Prompts that still reach the user show the grade and reason:** "G4:
  pushes to origin".
- **Settings → Permissions:** mode, protected paths, trusted signatures (each
  can be revoked), and the audit log of every decision with its evidence.
- **On the phone:** the same cards, so automatic approvals keep sessions moving
  while you're away, and only G3+ reaches your phone.

### 4.4 How the grader earns the right to auto-approve: shadow mode

Before any automatic approval ships on by default:

1. **Shadow.** The grader runs on every request but changes nothing: the user
   is still asked, and the log pairs each grader verdict with the user's
   answer.
2. **Measure, per grade:**
   - **False allow:** the grader says allow but the user denied. Must be 0
     for G3+, and at most 1% for G1–G2, over at least 500 requests.
   - **Prompts saved:** how many requests the grader would have answered.
3. **Ship per grade**, as each one meets its bar. Keep measuring, and if the
   live false-allow rate rises past the bar, go back to asking for that grade.

The labelled log doubles as a test set for the static classifier and any local
second-opinion model.

### 4.5 Where grading plugs in, per agent

| Agent and mode | Hook point | How the verdict is applied |
|---|---|---|
| Claude, chat | `can_use_tool` control request (already handled in `cs-session/src/chat.rs`) | Answer allow (optionally with `updatedInput`) or deny; ask goes to the card |
| Claude, terminal | `PermissionRequest` hook → `cs hook permission` | Allow or deny in `hookSpecificOutput.decision`. Deny and ask rules still apply, as the docs state |
| Any ACP agent, chat | `session/request_permission` | Pick the option whose `kind` is `allow_once` or `reject_once`. Never `allow_always`: the agent would then stop asking, and Commonshell would lose its say |
| ACP agent using Commonshell's `fs`/`terminal` | Every `fs/write_text_file` and `terminal/create` | Grade before doing it; on deny, return an error the agent sees |
| Codex, terminal | `PermissionRequest` / `PreToolUse` hooks | As Claude |
| Gemini, terminal | `BeforeTool` hook | Deny or allow. Gemini reportedly fails open, so its terminal mode is limited to Careful mode |
| Kiro, terminal | `.kiro/hooks` | Deny only; approvals stay with Kiro |

**Autonomous mode requires a sandbox.** It's offered only when the agent's
commands run in a sandbox: Codex's own sandbox, or Commonshell running ACP
`terminal/*` commands in a macOS sandbox profile (a Seatbelt profile allowing
writes only inside the project and its build caches). It is never offered with
`bypassPermissions` or `--yolo`.

---

## 5. Fast-tracking tasks with what's been learned

A task is **fast-tracked** when it closely matches earlier work that succeeded.
Four things then happen, each measurable on its own.

### 5.1 Reuse the plan (a plan cache)

- **What's stored:** when a goal finishes well (tasks passed, not overridden),
  its plan becomes a template. The steps are kept with project specifics
  turned into slots: crate names, paths, versions. This extends today's
  learned patterns (`cs-core/src/learn`), which already score plans by
  outcome.
- **Matching:** a new goal is matched by local search (keywords plus MiniLM,
  the same as memory search), within the project first, then the team.
- **Using a match:** above a similarity bar the planner fills in the
  template's slots instead of planning from nothing. Slots are filled
  deterministically where possible (names from the goal text) and by the
  agent otherwise. This skips the planner's LLM call, and the UI shows
  "Planned from: <earlier goal> (worked 3×)".
- **Bad matches get dropped:** if the user edits the reused plan heavily or the
  tasks fail, the template loses confidence, as patterns already do.

### 5.2 Pre-approve what the last run needed

The earlier run's permission log says which signatures it used, for example
`cargo test -p <crate>`, `npm ci`, edits under `src/`. When a task is
fast-tracked, the grader treats those signatures as **trusted for this task
only**, at G1–G3 and within the current mode's limits. The user sees one card
up front, "This task last needed: … Allow these for this task?", instead of one
prompt at a time. It does not extend to G4–G5.

### 5.3 Load the right context first

The first prompt of a fast-tracked task carries:

- the template's steps;
- the learnings tied to it, especially `failed` ones with their `why` and
  `instead`, so the agent avoids the dead ends hit last time;
- the library files the earlier run read.

The aim is fewer exploratory tool calls before real work starts.

### 5.4 Turn proven patterns into skills any agent can use

When a pattern's confidence passes a bar, Commonshell offers to export it as an
Agent Skill (`SKILL.md` in `.agents/skills/<name>/`). It must have worked at
least 5 times with no failures in its last 10 uses. The user reviews and
edits the skill first; this is the human-editable step patterns already have.
From then on any agent that reads skills (Claude, Codex, OpenCode, Gemini,
Cursor, …) can use the procedure without Commonshell in the loop.

### 5.5 Send the task to the right agent and model

With outcome history per agent and model, a fast-tracked task can be routed to
a faster or cheaper setup when that setup has done this kind of task well
before. For example, a template that a Haiku-backed agent completed 5 out of 5
times. A new or failed kind of task goes to the strongest. Routing is only a
suggestion in the New-tab menu until its outcomes are measured; it never
silently downgrades.

### 5.6 What to measure

Each part above is measured against its own baseline, since they can be turned
on separately:

| Metric | Measured per |
|---|---|
| Time from start to done | task |
| Permission prompts reaching the user | task |
| Tokens and tool calls | task |
| Pass rate | task |
| Plan edits by the user | task |
| Template matches that were wrong | match |

A fast-track feature stays on only if its pass rate is at least the baseline's.
That's the project rule: savings never at the cost of quality.

---

## 6. Security principles (all parts)

- **The agent proposes, Commonshell decides.** Every grant goes through the
  grader. Nothing an agent writes (files, memory, skills) can change its own
  permissions.
- **Fail closed.** Grader errors, timeouts, unparsable commands and unknown
  tools all mean "ask", never "allow".
- **Protected paths:** Commonshell's config, ledger, team keys and every
  agent's own hook and settings files can't be written by an agent without the
  user.
- **Learnings are data.** They are always quoted with their source; those from
  untrusted folders need review before use; team learnings are signed.
- **Deny wins, G4–G5 always ask, Autonomous mode needs a sandbox.**
- **Everything is logged:** every automatic decision, with the evidence behind
  it, can be audited and undone.

---

## 7. Plan

Each phase ships on its own, with its tests.

| Phase | What | Done when |
|---|---|---|
| 1 | `AgentDriver` refactor; `AcpDriver` for chat mode; agent registry and detection; `cs mcp` in `session/new` | An ACP stand-in agent (a test binary, like the stand-in Mac for the PWA) runs in a chat tab: streaming, tool cards, a permission card, resume. Then OpenCode and Kiro by hand. |
| 2 | Terminal mode for other agents (PTY); hooks for Codex, Gemini and Kiro where they exist | Each agent's TUI runs in a tab; tab badges; restart keeps the tab |
| 3 | Learning across agents: recall injection, agent and source fields on episodes, observed-outcome candidates | E2E: a Kiro or OpenCode session gets recall and records a learning that a Claude session later recalls |
| 4 | Grader in shadow mode (normalise, rules, static grade, log) in every hook point | Grader verdicts logged next to user answers; classifier unit tests over a corpus of real commands |
| 5 | Learned trust and automatic approval for G0–G2 behind Balanced mode; audit UI; undo | Shadow bars met (§4.4); E2E: a trusted signature auto-approves and a denial revokes it |
| 6 | Plan cache and per-task pre-approval | A repeat goal is planned from its template with no planner LLM call, and its prompts drop |
| 7 | Skill export, routing suggestions, sandboxed Autonomous mode | Exported `SKILL.md` used by a second agent; sandbox blocks a write outside the project |

---

## 8. Open questions

1. **Adapter shipping.** Claude and Codex reach ACP only through adapters
   (npm). Commonshell must ship as one binary, so does it bundle Node, or
   require it? Claude keeps its native path either way; the question is
   Codex's.
2. **Choosing an agent.** Per tab only, or also a project default ("this repo
   uses Kiro")?
3. **Writing `AGENTS.md`.** Should Commonshell ever write to project files
   (§2.4)? The default proposed is no, using session-level system prompts
   instead.
4. **Autonomous mode on macOS.** Is a Seatbelt profile enough, or should it
   use a lightweight VM (the Virtualization framework) for untrusted repos?
5. **Team policy.** Should a team admin be able to push hard rules (deny
   lists, protected paths) to members? Pushing rules is safe; pushing trust
   is not (§4.2).

---

## Sources

- ACP:
  - [Agents list](https://agentclientprotocol.com/get-started/agents)
  - [Registry](https://agentclientprotocol.com/get-started/registry)
  - [Schema (request_permission, tool calls, sessions, fs/terminal)](https://agentclientprotocol.com/protocol/v1/draft/schema)
  - [Tool calls](https://agentclientprotocol.com/protocol/tool-calls)
  - [Explainer (morphllm)](https://www.morphllm.com/agent-client-protocol)
  - [Introduction (Marc Nuri)](https://blog.marcnuri.com/agent-client-protocol-acp-introduction)
- Claude Code:
  - [Permission modes](https://code.claude.com/docs/en/permission-modes)
  - [Hooks](https://code.claude.com/docs/en/hooks)
  - [Auto mode as the default](https://claude.com/resources/articles/auto-mode-default-in-claude-code)
- Codex:
  - [Hooks](https://developers.openai.com/codex/hooks)
  - [Sandbox and approval modes compared (Codex, Claude Code, Gemini)](https://inventivehq.com/blog/ai-coding-cli-sandbox-approval-modes-compared)
  - [Hook systems compared](https://lilting.ch/en/articles/gemini-cli-hooks-research)
  - [Hooks failing open](https://www.developersdigest.tech/blog/coding-agent-hooks-fail-open-vs-fail-closed-2026)
- OpenCode:
  - [ACP](https://opencode.ai/docs/acp)
  - [Server](https://opencode.ai/docs/server/)
  - [Permissions and hooks reference](https://agenticcontrolplane.com/blog/opencode-hooks-reference)
- Kiro:
  - [CLI ACP](https://kiro.dev/docs/cli/acp/)
  - [V3 ACP migration](https://kiro.dev/docs/cli/v3/acp-migration/)
  - [V3 permissions](https://kiro.dev/docs/cli/v3/permissions/)
  - [V3 new features](https://kiro.dev/docs/cli/v3/new-features/)
  - [Headless mode](https://kiro.dev/docs/cli/headless/)
  - [One agent, every surface](https://kiro.dev/blog/one-agent/)
- Standards:
  - [Agentic AI Foundation (AGENTS.md, MCP, goose)](https://openai.com/index/agentic-ai-foundation/)
  - [AGENTS.md adoption (IT Brief)](https://itbrief.co.uk/story/linux-foundation-launches-agentic-ai-open-standards-hub)
  - [Agent Skills](https://agentskills.io/home.md)
  - [Skills across tools](https://codex.danielvaughan.com/2026/05/05/agent-skills-open-standard-portable-skills-codex-cli-cross-agent/)
- Security:
  - [Cisco: MemoryTrap, persistent memory compromise in Claude Code](https://blogs.cisco.com/ai/identifying-and-remediating-a-persistent-memory-compromise-in-claude-code)
  - [OWASP: memory as an attack surface](https://genai.owasp.org/2026/05/13/memory-is-a-feature-it-is-also-an-attack-surface/)
  - [Progent: programmable privilege control](https://arxiv.org/html/2504.11703v2)
- Learning and plan reuse:
  - [Agentic Plan Caching](https://arxiv.org/abs/2506.14852)
  - [Survey of agent memory](https://arxiv.org/pdf/2602.06052)
  - [State of agent memory 2026](https://openchamber.dev/blog/agent-memory-research/)
  - [Procedural memory for coding agents](https://dosu.dev/blog/procedural-memory-for-coding-agents)
