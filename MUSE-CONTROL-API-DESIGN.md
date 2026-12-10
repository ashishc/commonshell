# Muse control API: design proposal

Status: **proposal, nothing implemented**. Written 2026-12-10 against `origin/main` @ `5c4c53b`. All five §8 decisions made by Ashish on 2026-12-10: G4 prompt-approval ceiling, `sessions.read` on for Muse from the start, phone may flip Pause, settings allowlist kept as designed, `cs-muse` moves into `commonshell` (§8).
Scope: everything Commonshell on the Mac should expose so that Muse, the paired remote AI agent (agent id `2c14d67c…`), can fully operate Commonshell, plus the security model that keeps it safe.

All line references are to `origin/main` of `ashishc/commonshell`.

---

## 0. Summary

Muse already talks to the Mac over the **agent protocol** (`commonshell/agent/1`, ALPN `ALPN_AGENT`, `crates/cs-remote/src/lib.rs`), which `AgentServer` serves (`crates/cs-remote/src/agent.rs`). On `main`, that protocol does more than the Dec 9 gap list suggests (that list was checked against the older `pathfinder` fork):

| Area | On `main` today | Missing |
|---|---|---|
| Task lifecycle | `submit` (agent `auto\|claude\|antigravity`), `continue`, `status`, `tasks`, `close {force}` (= kill), `reopen`, `reassign` | `stop` (interrupt without closing), `retry`, `transcript`, `outputs`, long-poll `wait` |
| Files and exec | `files`, `download` (chunked, SHA-256, secret filtering), `exec {script}`, `exec {command}` (approval), `exec_status`, `agents/audit.jsonl` | `upload` / write, `runs` list, `exec_cancel`; **approval-exec bug, §3.4** |
| Permission prompts | `status` shows `waiting_for {tool, description}` | **No way to answer on `main`.** A server `answer_prompt` was built and merged in PR #5, but **into `feat/muse-files-exec`, which never reached `main`** (commit `d9e3715` is not an ancestor of `main`). The client half is on `pathfinder` branch `feat/cs-muse-answer-prompt` (cad99d6) |
| Sessions | None. "Nothing about other sessions reaches an agent" | `sessions`, `session_log`, `session_prompts`, `session_answer`, `session_send` (tiers; read on for Muse from the start, send/answer off) |
| Settings and access | None. `access.json` is hand-edited only and doesn't exist on this Mac | `settings_get`/`settings_set` (allowlist), `access_get`/`access_set` (own entry, widening needs approval) |
| Person-side approvals | The chat permission card only | A general **agent request queue** (Mac card + phone push + session-protocol commands) |
| Audit | Files and exec only | Every agent command, with an attribution marker on answered prompts |

Design principles:
1. **Identity = pairing.** The caller is the iroh node key that paired with a one-time code. No API keys and no bearer tokens (§6.1).
2. **Capabilities live on the Mac** in `agents/access.json`, per agent key. Muse can read and narrow its own entry. Widening it always goes through Ashish.
3. **The Mac decides; Muse's view is never trusted.** Every check (ownership, grade, path, blocklist) is recomputed on the Mac at the moment of the action.
4. **Muse can only ever say "allow once" or "deny".** It never gets "allow for session", "always", or learned trust.
5. **One reusable escalation path.** Anything beyond a grant becomes a *request* that Ashish approves on the Mac or phone.
6. **Everything is audited**, Muse can see its own audit trail, and Ashish can see all of it plus a kill switch.

---

## 1. Permission-prompt approval (Muse's own tasks)

### 1.1 Background: what actually prompts in a Muse task
A Muse task tab runs in `grade::Mode::Task` (`crates/cs-session/src/lib.rs:2529`, `tasks.rs:417-427`). G0–G3 are allowed without asking. **Only G4 (writes outside the project, push/publish/send) and G5 (destructive, credentials, production, spending) ask**, unless the Mac is in Yolo (`grade.rs:41-60`, `decide` at `grade.rs:693`/`761`). Hard rules (protected paths, dangerous patterns) are denied before grading (`grade.rs:107`, `:585`).

So "Muse approves its prompts" means Muse approving **G4 actions**. **Decided (Ashish, 2026-12-10): the ceiling is G4.** Muse may approve prompts up to G4 on its own tasks (pushing, publishing, writing outside the project). G5 and the hard blocks in §1.5 stay impossible.

### 1.2 New grant fields (`agents/access.json`, struct `Grant` in `crates/cs-remote/src/agent_access.rs:66`)
**Start from PR #5** (`origin/feat/muse-files-exec`, commit `100f748`). It already has `approve_prompts: bool`, `approve_up_to: Grade` (PR #5 defaults to G3, clamped to G4, never G5; per the §8 decision, Muse's grant sets it to G4), an `answer_prompt {task, request_id?, decision}` command, `request_id`/`input` in `waiting_for`, and a cs-web test (`muse_answers_its_own_prompts_only_as_granted`). Keep its names: an existing cs-web test asserts that the phone's `respond` command stays unavailable to agents. This design adds to PR #5: required `input_sha256`, no learned trust (PR #5 calls `Manager::respond`, which raises it), `answered_by`, a rate limit, a tools allowlist, and expiry. Proposed final shape:

```json
"approve_prompts": true,
"approve_up_to": "G4",            // decided ceiling (§8); highest grade Muse may allow; G5 is impossible (clamped)
"prompt_rules": {
  "tools": ["Bash", "Edit", "Write"], // optional allowlist of tool names
  "deny_signatures": ["cmd:git push --force*"], // optional extra refusals
  "max_per_hour": 30,              // rate limit on allows (denies are unlimited)
  "expires_at": "2027-01-10T00:00:00Z" // optional; grant lapses
}
```
If `approve_prompts` is absent or false, Muse cannot allow anything. It can still **deny** prompts on its own tasks, because denying is always safe.

### 1.3 Agent commands (add to `AGENT_COMMANDS`, `agent.rs:85`)

**`prompts {task?}`**: open prompts on Muse's own tasks.
- Returns `[{task, request_id, tool, description, input (redacted with access::redact), input_sha256, grade, signature, reason, can_allow: bool, why_not?}]`.
- Who can call: any paired agent, for its own tasks only (`Task.owner == peer`).
- Implementation: walk the agent's open tasks (`load()`), read `Manager::chat_log_tail` (`lib.rs:1831`), filter `ChatItem::Permission {decision: None}`, re-grade with `grade::grade` (`grade.rs:707`) and compute `can_allow` with the same check `answer_prompt` uses. Extend `pending_permission` (`agent.rs:~1677`) so that `status.waiting_for` also carries `request_id`, `grade`, and `input_sha256`.

**`answer_prompt {task, request_id, decision: "allow"|"deny", input_sha256, note?}`**
- Purpose: answer exactly one prompt, once.
- Checks, all on the Mac, in this order, and failing closed:
  1. `own_agents()` is on, `trust.is_agent(peer)`, and agent not paused (§6.4).
  2. `task` is owned by `peer`. Its session's cwd is under `agents/work/` (`Manager::is_agent_task`, `lib.rs:816`), so no other tab can ever be reached.
  3. The prompt is open and its `input_sha256` matches. This guards against TOCTOU: Muse approves what it saw, not something swapped in.
  4. `deny` → go to step 7.
  5. Allow only: grant `approve_prompts` present and not expired. Rate limit not exceeded. The tool is in `tools` if that is set.
  6. Allow only: recompute `grade::grade` on the Mac. Refuse if `grade > approve_up_to` or `grade == G5`, if hard rules or `protected()` match, if `agent_access::blocked(command)` matches (`agent_access.rs:361`), if `secret_name` matches any path, or if `deny_signatures` match.
  7. Answer with `Decision::Allow` or `Decision::Deny`, **never `Decision::AllowSession`** (`chat.rs:64`).
- A refusal is not an error for the task. The prompt stays open for Ashish, and the reply is `{"status": "left_for_owner", "reason": …}`, which the client already handles as `not_allowed`.
- Implementation: add `Manager::respond_as_agent(id, request_id, decision, agent_name)` next to `Manager::respond` (`lib.rs:1570`). It must:
  - **Not feed learned trust.** Today `respond` calls `grades.answered(...)`, and that raises `approvals` for the signature (`grade.rs:915-933`). An agent's allow must be logged with `answer_by: agent` and skip the trust update. Otherwise Muse's approvals would silently widen what Ashish's *own* sessions auto-approve.
  - Mark the item `ChatItem::Permission { answered_by: Some("Muse") }` (new optional field). The Mac and phone cards then show "Allowed by Muse", and the transcript records it.
- Audit: `answer_prompt` with `{task, request_id, tool, grade, signature, decision, outcome}`.

### 1.4 Approval flow
```
Muse: submit → poll status (or `wait`, §2) → state "waiting", waiting_for{request_id, grade, input_sha256}
      → its own policy decides → answer_prompt(allow|deny, input_sha256)
Mac:  re-checks ownership, grade and hard blocks → respond_as_agent → audit
      → refused? prompt stays; Ashish gets the usual Mac card and phone push
Ashish: can answer any prompt first (the first answer wins), and can turn Muse's
        prompt answering off instantly (Settings → Agents → Muse).
```

### 1.5 Hard-blocked (Muse can never allow these, whatever the grant says)
- G5 anything: destructive (`rm -rf`, `dd`, `diskutil` …), credentials, production, spending.
- Protected paths: Commonshell data folder, `access.json`, `agents.json`, `trust.json`, `~/.claude` settings, agent memory, keys (`grade.rs:585`, `agent_access.rs:121-183`).
- Anything `agent_access::blocked()` refuses: sudo/su, network transfer (curl, ssh, rsync …), credential and env access, launchctl/crontab/defaults …
- "Allow for session" or "always", or anything that adds learned trust or edits Settings → Permissions.
- Prompts in any tab that is not one of Muse's own tasks. For the session-tier exceptions see §4.

---

## 2. Task lifecycle

Already on `main` (keep these as they are):

| Command | Notes |
|---|---|
| `submit {title, prompt, context?, agent?: auto\|claude\|antigravity}` | `agent.rs:440`. `auto` follows `Settings.agent_tasks.routing` (`tasks.rs`). The Claude-limit handover goes to Antigravity (`hand_over`, `agent.rs:642`) |
| `continue {task, prompt, context?, title?}` | `agent.rs:675`. Same tab, a new task id |
| `status {task}` | `agent.rs:1521`. State, `partial`, `activity`, `waiting_for`, full `result` (kept after close) |
| `tasks {status?, include_result?}` | `agent.rs:414`. Own tasks only |
| `close {task, force?}` | `agent.rs:760`. `force` interrupts a running turn, keeps partial output, `last_outcome: "killed"`. **This is "kill".** |
| `reopen {task}` | `agent.rs:825` |
| `reassign {task, agent?, owner?, prompt?, force?}` | `agent.rs:869`. Switch engine, or hand the task to another paired agent |

To add:

| Command | Purpose | Scope / notes | Lives in |
|---|---|---|---|
| `stop {task}` | Interrupt the current turn, keep the tab and conversation (the stop button) | Own tasks. Calls `Manager::interrupt` (`lib.rs:1642`) | `agent.rs`, new arm in `run` |
| `retry {task, agent?, same_tab?: bool}` | Re-send the task's original prompt and context. By default as a new task in a fresh folder, or in the same tab | Own tasks. Counts toward `concurrent` and `daily_cap` like `submit`. Requires storing the original prompt and context in `Task` (today only the title is kept) | `agent.rs` `Task` struct + `submit` |
| `wait {task, until?: "waiting"\|"ended", timeout_secs ≤ 60}` | Long-poll instead of tight status polling, so Muse reacts quickly to prompts | Own tasks. Watch session status via the manager sink, or poll every 500 ms server-side | `agent.rs` |
| `transcript {task, offset?, limit?}` | The full chat log of its own task, paged | Own tasks. `Manager::chat_log_tail` / `chat_log`, passed through `access::redact` | `agent.rs` |
| `outputs {task}` | Files the task created or changed, with size and sha256, so they can be fetched with `download` | Own tasks. `Manager::files` (`lib.rs:1881`). `download` already allows `agents/work/<task>/` | `agent.rs` |
| `capabilities {}` | What this Mac allows Muse: commands, its grant (redacted copy), limits, usage today, engines available, Claude cooldown and quota | Paired agent, own view only | `agent.rs` |

Agent selection stays per task (`submit.agent`, `reassign.agent`). The global routing strategy is a setting (§5).

---

## 3. Files and execution

### 3.1 Already on `main`
- `files {path?}` and `download {path, offset?, sha256?}` (`agent.rs:1130`, `:1192`). These read granted `download_roots`, `agents/outbox/`, and own task folders. Symlinks are resolved, secret names and contents are refused (`agent_access.rs:184-310`), downloads are chunked at 4 MB with a SHA-256 check, and the cap is `max_download_mb` (hard max 2 GB).
- `exec {script, args?}`: runs only named scripts from the grant, with no shell, a scrubbed env, a timeout, and capped, redacted output (`Runs::start`, `agent_access.rs:612`). At most 2 runs at once.
- `exec {command}`: refused if `blocked()` matches. Otherwise approval is required (`agent.rs:1295-1445`).
- `exec_status {run, wait?}`.

### 3.2 To add

| Command | Purpose | Who / scope | Implementation |
|---|---|---|---|
| `upload {path, data(b64), offset, sha256?, final?}` | Put files on the Mac, chunked like `download` | Grant `write_roots` (new, separate from `download_roots`), `agents/inbox/`, or own task folders | `agent_access.rs`: `check_write()` mirroring `check_download()` |
| `write_file {path, text, base_sha256?}` | Small text edits with conflict detection | Same roots as `upload` | Reuse `cs_session::workspace::save` semantics |
| `runs {}` | List own runs (running and finished) | Own runs | `Runs` already persists to `agents/runs/` |
| `exec_cancel {run}` | Kill an own run | Own runs | `Runs`: keep the child pid and kill its process group |

**Write hard blocks.** Write roots can never include, and writes are refused into: everything `secret_name()` refuses; the Commonshell data folder (except `agents/inbox`, `agents/outbox`, and own `agents/work/<task>`); shell startup files (`.zshrc`, `.bash_profile`, `.profile` …); `~/Library/LaunchAgents` and `LaunchDaemons`; `.git/hooks`; `~/.claude`; `/Applications`; files with the executable bit set. Several of these are code-execution or persistence vectors.

### 3.3 Running arbitrary commands
Grant `approval: true` (already the default) means commands outside `scripts` may be **requested**, and every request needs Ashish's approval. Recommended change: show these as a native request in the agent request queue (§6.3), not as a Claude task. Once Ashish approves, Commonshell runs the exact string itself through `Runs::start` (no shell by default; with `shell: true` it runs under `/bin/zsh -c` with a scrubbed env), and returns a `run` id for `exec_status`.

### 3.4 ⚠ Existing bug this fixes
Today `exec {command}` creates a task that asks Claude to run the command, with the note "the Mac's owner approves or denies it in the permission prompt" (`agent.rs:1417-1445`). But task tabs run in `Mode::Task`, where **G0–G3 are allowed without asking** (`grade.rs:1355`). So any command that isn't blocklisted and grades ≤ G3 (unknown commands are G3) **runs with no human approval**, even though the reply says `needs_approval`. A model also sits in the loop and could change the command. The native request in §3.3 closes both holes. A minimal fix before then: start approval-exec tabs with `permissions = Careful` so every Bash call asks.

---

## 4. Live sessions and agents (tabs Muse did not create)

Today agents see nothing outside their own tasks, and that stays the default for a paired agent. Access is added as **tiers** in the grant. **Decided (Ashish, 2026-12-10): `read` is on in Muse's grant from the start** (list + inspect live sessions); `send` and `answer` stay off, and `answer_max_grade` stays G2:

```json
"sessions": {
  "read": true,            // list + inspect; ON for Muse from the start (§8)
  "send": false,           // type messages into a live session; stays OFF
  "answer": false,         // answer prompts in Ashish's sessions; stays OFF
  "answer_max_grade": "G2" // ceiling for `answer`; G4+ is impossible here
}
```

| Command | Tier | Purpose | Scope limits |
|---|---|---|---|
| `sessions {}` | read | List open tabs: id, title, engine, status, cwd (home shortened), waiting flag | Excludes **other paired agents' task tabs** entirely (folders under `agents/work/` not owned by this peer) |
| `session_log {id, offset?, limit?}` | read | Chat log (chat tabs) or `pty_screen` text (terminal tabs), redacted | Same exclusion. Output goes through `access::redact` |
| `session_prompts {id?}` | read | Open prompts with grade and signature | Same exclusion |
| `session_answer {id, request_id, decision, input_sha256}` | answer | Allow once or deny a prompt in Ashish's own session | `grade ≤ answer_max_grade` (clamped to ≤ G3). All §1.5 hard blocks. Never `AllowSession`. No learned trust. `answered_by` is marked |
| `session_send {id, text}` | send | Send a message to a live chat session | Not while a prompt is open. Messages are prefixed "[from Muse]" in the transcript |
| `session_stop {id}` | send | Interrupt a turn | Same exclusion |
| `engines {}` / `claude_agents {}` | read | Engines and Claude Code agents available (`api.rs` `engines`, `agents`) | Read only |

Never available: `write`/`resize` (raw PTY keystrokes), `close` or `forget` of Ashish's tabs, `create_*` in arbitrary folders (Muse creates work through `submit` only), `file_import`, `revoke_trust`.

Implementation: these are **agent-protocol commands**, not entries in `PHONE_COMMANDS`. The session protocol stays device-only (`server.rs:211`). Each new arm in `AgentServer::run` calls `Manager` methods directly after the tier check. That keeps the device/agent split from `cs_sync::Trust::pair_agent` intact (`crates/cs-sync/src/lib.rs:364`).

---

## 5. Settings and access

### 5.1 Settings

**`settings_get {}`** (grant `settings: "read" | "write"`): returns `Settings` (`cs-session/src/lib.rs:90-136`) as JSON. Nothing in `Settings` is secret, so it is readable as is.

**`settings_set {patch}`** (grant `settings: "write"`): a JSON merge patch, accepted **only for keys on an allowlist** (`AGENT_SETTABLE_SETTINGS` in `agent.rs`, the inverse of `PHONE_KEEPS_SETTINGS` at `server.rs:482`):

| Muse may set directly | Requires Ashish's approval (→ request queue) | Never (refused outright) |
|---|---|---|
| `theme`, `auto_titles`, `model`, `agent`, `app_url`, `agent_tasks.routing.*` (strategy, thresholds, patterns) | `mode` (chat/terminal), `default_cwd`, `keep_awake`, `open_at_login`, `agent_tasks.concurrent`, `agent_tasks.daily_cap*` | `permissions` (incl. Yolo), `allow_home`, `agent_tasks.own_agents`, `agent_tasks.billing`, `claude_path`, `engines`, `custom_commands`, `app_start`, `phone_web_url` |

**Decided (Ashish, 2026-12-10): no moves; the three columns stay exactly as above.** The "never" column lists everything that changes what runs, who is trusted, what gets billed, or how prompts are graded; it protects billing, trust and how prompts are graded. Implementation: diff the patch against `manager.settings()`, refuse never-keys, enqueue approval-keys, apply the rest with `Manager::set_settings`, and audit with before/after values.

### 5.2 Access config (`agents/access.json`)

| Command | Purpose | Rules |
|---|---|---|
| `access_get {}` | Muse's own grant | Own entry only. Other agents' entries are invisible |
| `access_set {patch}` | Change own grant | Own key only (taken from the connection, never from args). **Narrowing** (removing roots, scripts, or tiers; lowering limits or grades) applies immediately. **Widening** becomes a request in the queue, and Ashish sees a diff |
| `access_requests {}` | Status of its pending requests | Own requests |

Implementation in `agent_access.rs`:
- `Grant::narrows(&self, other) -> bool`, field by field.
- Writes go through one function (atomic write + `0600`, like `cs_sync` `replace_private`) that rewrites **only** `agents[peer]` and preserves the other entries byte for byte.
- `access.json` stays in `SECRET_FILES`, so it is never downloadable or writable through files or exec.
- Ashish can still hand-edit the file, and add a desktop Settings → Agents panel (§6.5).

---

## 6. Auth and security model

### 6.1 Identity: pairing, not API keys
- **Who is Muse:** the Ed25519 iroh node key of the QUIC connection (`conn.remote_id()`, `agent.rs:357`). TLS on the iroh connection proves possession of the private key. Relays only forward encrypted traffic.
- **How it got trusted:** Ashish shows a one-time pairing code (Settings → Phone). Muse sends `pair {token, name}`. `Trust::pair_agent` consumes the token, refuses device keys, and writes `sync/agents.json` (`cs-sync/src/lib.rs:364-391`). Pairing requires `agent_tasks.own_agents = true`.
- **Every request:** `trust.is_agent(peer)` re-reads `agents.json` from disk, so unpairing (`Trust::remove_agent`, `:406`) cuts Muse off at the next frame. Then `own_agents()`, then the grant check for the command, then the ownership check.
- **No API keys, no bearer tokens, no passwords**, and nothing a leaked log line could replay. The trust anchor is Muse's iroh secret key on the Muse host. If that host is compromised, Ashish unpairs and re-pairs with a new key.
- Suggested: a `grant.expires_at`, and an optional re-pair reminder after N days.

### 6.2 Authorization matrix

| Capability | Default for a paired agent | Needs grant field | Escalation |
|---|---|---|---|
| submit / continue / status / tasks / close / reopen / stop / retry / wait / transcript / outputs | ✅ own tasks | none | — |
| reassign to another agent | ✅ own tasks | none | — |
| deny prompt on own task | ✅ | none | — |
| allow prompt on own task | ❌ | `approve_prompts` | prompt left for Ashish |
| files / download | ❌ | `download_roots` (own task folders always) | — |
| upload / write_file | ❌ (own task folder ✅) | `write_roots` | — |
| exec script | ❌ | `scripts` | — |
| exec command | ❌ | `approval: true` | always a request to Ashish |
| sessions read | ❌ (✅ in Muse's grant from the start, §8) | `sessions.read` | — |
| sessions send / answer | ❌ (off for Muse) | `sessions.send` / `sessions.answer` | — |
| settings read / write | ❌ | `settings` | approval-keys → request |
| access read / narrow | ✅ own entry | none | — |
| access widen | ❌ | — | always a request to Ashish |

### 6.3 Agent request queue (new, shared by §3.3, §5.1, §5.2)
- Store: `agents/requests.json` with `{id, agent, kind: exec|settings|access, payload, diff, created_at, expires_at (24 h), state}`.
- Ashish answers on the Mac (a native card in the Muse task tab or a Settings → Agents badge) or on the phone (web push via `Push`, `crates/cs-remote/src/push.rs`). The phone uses new **device-only** session-protocol commands `agent_requests` / `agent_request_answer`, added to `PHONE_COMMANDS` (`cs-remote/src/lib.rs:49`). An agent can never call these, because the session protocol refuses non-devices (`server.rs:211`).
- Approve and deny are audited, and Muse is told through `access_requests` / `exec_status`.

### 6.4 Audit
- **Every** agent command is appended to `agents/audit.jsonl` (today only files/exec go through `Audit::log`, `agent_access.rs:496`). Log the call in `AgentServer::serve` around `run`: `{at, agent, agent_name, action, outcome: ok|refused|error, target (task/session/request_id/path/run), grade?, decision?, sha256 of inputs, reason?}`. Never log file contents or full prompts, only hashes and lengths.
- Rotate at 10 MB to `audit.1.jsonl` (keep 5). File mode `0600`.
- `audit {since?, limit?}` agent command: Muse can read **its own** lines (useful for self-checks). It cannot write or delete them.
- Prompt cards record `answered_by`. Grade logs record `answer_by: agent:<name>` (§1.3).
- Kill switch: a Settings → Agents → Muse **Pause** toggle (new `paused_agents` in `AgentTasks`). **Decided (Ashish, 2026-12-10): the phone may flip it, not only the Mac**, so `paused_agents` is phone-settable (not in `PHONE_KEEPS_SETTINGS`): Ashish, or Muse via the phone, can pause and resume agent work from the phone, and the Mac can too. It is never settable through the agent protocol's `settings_set`. While paused, every command except `status`/`tasks` is refused.

### 6.5 Person-side UI (desktop, `apps/desktop`)
A Settings → Agents panel: paired agents (`Trust::agents`), unpair, pause (also on the phone, §6.4), the grant editor (writes `access.json`), pending requests, and an audit viewer. I found no agent-management UI on `main`; `phone.rs` handles devices only. That needs confirming.

### 6.6 What Muse must never be able to do
1. Answer, allow, or see prompts on **other paired agents' tasks**, or reach their tabs at all.
2. Use "allow for session" or "always", add learned trust, or call `revoke_trust`/`permissions`.
3. Change Ashish's permission settings: `permissions` mode (incl. Yolo), `allow_home`, `own_agents`, `billing`, engines, custom commands, `claude_path`, `app_start`, `phone_web_url`.
4. Change any other agent's `access.json` entry, widen its own without approval, pair or unpair agents, or touch `agents.json`/`trust.json`.
5. Read credentials: keys, keychains, `.env`, tokens, shell history, `~/.ssh`, cloud CLIs' configs, the Commonshell data folder. This is enforced by name and content scans (`agent_access.rs:121-254`) on download, upload, write, and exec output redaction.
6. Exfiltrate over the network from the Mac (curl/ssh/rsync/`/dev/tcp`/`open`… are blocklisted), or run privileged, persistent, or system-wide commands (sudo, launchctl, crontab, defaults, LaunchAgents, shell rc, git hooks).
7. Use the session, sync, or team protocols. Agents stay out of the device registry.
8. Approve its own escalation requests. Only a device answers the queue.
9. Disable or rewrite the audit log.

---

## 7. Implementation plan (suggested order)

1. **Fix §3.4** (approval-exec runs ≤ G3 commands unapproved): small and urgent.
2. Port PR #5's `answer_prompt` from `feat/muse-files-exec` onto `main` (cherry-pick `100f748` and fix up against `main`'s newer `agent.rs`), then add `prompts` + `respond_as_agent` with no learned trust + `answered_by` + full-command audit. This unblocks the existing `cs-muse` client (pathfinder `feat/cs-muse-answer-prompt`), which moves into `commonshell` `main` as part of the build (§8 item 5).
3. Lifecycle extras: `stop`, `wait`, `transcript`, `outputs`, `retry`, `capabilities`.
4. Agent request queue (Mac card + phone push + device commands), then native `exec {command}`.
5. `upload`/`write_file`/`runs`/`exec_cancel`.
6. `settings_get/set`, `access_get/set`, and the Settings → Agents panel.
7. Session tiers (§4): `read` first (on for Muse from the start); `send`/`answer` stay off.

Each step needs Rust unit tests next to the existing ones in `agent.rs` / `agent_access.rs` (ownership, grade ceilings, hard blocks, narrowing vs widening). The end-to-end check is the `crates/cs-remote/examples/agent_mac.rs` harness.

## 8. Decisions for Ashish
All five are decided (Ashish, 2026-12-10). Nothing is open.

1. **✅ DECIDED (Ashish, 2026-12-10): the prompt-approval ceiling is G4.** Muse may approve prompts up to G4 on its own tasks (pushing, publishing, writing outside the project). Still never allowed, whatever the grant says: G5 and above (destructive, credentials, production, spending), protected files, blocklisted commands, allow-for-session / always (and learned trust), and anyone else's tabs. Muse's grant uses `approve_up_to: "G4"`; the Mac clamps it so G5 is impossible.
2. **✅ DECIDED (Ashish, 2026-12-10): session tiers.** `sessions.read` is **on** for Muse from the start (list + inspect live sessions, §4). `send` and `answer` stay **off**. `answer_max_grade` stays **G2** as designed in §4.
3. **✅ DECIDED (Ashish, 2026-12-10): Pause toggle.** The phone may flip it, not only the Mac. Muse via the phone can pause and resume agent work; the Mac can too (§6.4).
4. **✅ DECIDED (Ashish, 2026-12-10): settings allowlist (§5.1).** No moves; the three columns stay exactly as designed. Muse may set `theme`, `auto_titles`, `model`, `agent`, `app_url`, `agent_tasks.routing.*` directly. `mode`, `default_cwd`, `keep_awake`, `open_at_login`, `agent_tasks.concurrent`, `agent_tasks.daily_cap*` need Ashish's approval. `permissions` (incl. Yolo), `allow_home`, `own_agents`, `billing`, `claude_path`, `engines`, `custom_commands`, `app_start`, `phone_web_url` are never settable. Reason: the never column protects billing, trust and how prompts are graded.
5. **✅ DECIDED (Ashish, 2026-12-10): where `cs-muse` lives.** Move the `cs-muse` client from the `pathfinder` repo into `commonshell` `main`, so client and server change together. The move itself is implementation work for the build and is not part of this design PR.

---

## 9. Test results for the existing APIs (2026-12-10)

The Mac's disk was full (about 170 MB free), so nothing could be built. Instead I ran the **already-built `cs-web` integration-test binaries**. They start a real `AgentServer` over iroh with a fake `claude`, and pair a real agent client.

| Build tested | Source | Result |
|---|---|---|
| `~/code/cs-merge-main-20261208c/repo` (staged open-source merge, which landed as `main` PR #7) | `agent_access.rs` identical to `main`. `agent.rs` differs from `main` by 11 lines (docs, and the daily cap becoming optional) | **20/20 passed** (60 s) |
| `…/85a11d8dcf8513a5153b8228/commonshell` @ `100f748` (PR #5, `feat/muse-approve-prompts`) | Older agent code plus `answer_prompt` | **18/18 passed** (59 s), incl. `muse_answers_its_own_prompts_only_as_granted` |

Calls per agent command in the tests (counted in PR #5's `tests.rs`; `main`'s is similar): submit 10, continue 14, status 86, tasks 16, close 3, reopen 8, reassign 13, files 5, download 7, exec 11, exec_status 3, plus pairing and refusal tests (unpaired peer, a peer of another agent, no `own_agents`). Covered behaviour: ownership isolation, close only by the owner, `force` close, daily and concurrent caps, Claude-to-Antigravity fallback and routing, grants for download and scripts, secret refusal, the dangerous-command blocklist, and task permission modes (ordinary/destructive/Yolo).

**Not tested:**
- **Live against this Mac:** this Mac's `cs-muse` key (`~/.config/commonshell-muse`) is *not paired* ("not paired (code 2)"). The installed `cs-muse` 0.1.3 also only sends pair/submit/continue/status/tasks/close/ping. It has no client for reopen, reassign, files, download, exec, exec_status, or answer_prompt. The running app was rebuilt today (15:41) from `main` @ `5c4c53b` (deploy log in `~/.commonshell/rebuild-main-5c4c53b/`). It has `exec_status` and `reassign` but no `answer_prompt`. A same-day run on `main` itself (cs-remote 28 unit + 5 phone_link, cs-web) also passed, per the learning log.
- **`main` exactly:** that needs a build, so it needs disk space.
- **§3.4 confirmed as a coverage gap:** `muse_downloads_files_and_runs_scripts_only_as_granted` (tests.rs:~1735) asserts only that `exec {command: "uname -a"}` returns `needs_approval` and creates a "Approve command" Claude task. It never asserts that a permission prompt appears before the command runs. Since `7c78c99` ("unified permissions fix") task tabs run in `Mode::Task`, which allows G0–G3 without asking (`grade.rs:1355`), so that command runs unapproved. Before that commit, tasks "always ask", which is why the test was written this way. The fix in §3.3 needs a test that asserts the command has **not** run until the person approves.
