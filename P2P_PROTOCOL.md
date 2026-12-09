# Commonshell P2P protocol

How a phone, a browser, another Mac or an AI agent (Muse) talks to a
Commonshell Mac. Every connection is end-to-end encrypted between the two
devices, and you can check it: this file describes the protocol and the code
is named below. Connections often pass through a **relay** (a browser's always
do), which forwards packets it cannot read. By default the relay and the
address lookup are run by a third party, n0, the makers of iroh; you can run
your own relay. [THREAT-MODEL.md](THREAT-MODEL.md) says what each party can
and can't see.

Code: `crates/cs-sync` (endpoint, pairing, device sync), `crates/cs-remote`
(session and agent protocols, Mac side), `crates/cs-web` (the client the phone
web app, the browser extension and agents share), `crates/cs-team` (teams).
`cs-muse`, the CLI and MCP server an agent uses as its client, is a separate,
closed-source plugin. Everything it can do is what §5 allows, and the Mac
side that enforces §5 (`crates/cs-remote/src/agent.rs`) is in this repository.

## 1. Transport: iroh

Every device runs one [iroh](https://iroh.computer) endpoint (iroh 1.4).

- **Identity.** Each device has an Ed25519 key pair. The public key is its
  **endpoint ID** (peer ID), shown as 64 hex characters. The Mac's key is
  `<data dir>/sync/device.key` (mode 0600), the phone web app's is in the
  page's `localStorage`, the browser extension's in `chrome.storage.local`, and
  `cs-muse`'s in `~/.config/commonshell-muse/identity.json` (0600).
- **Encryption and authentication.** Connections are QUIC with TLS 1.3, where
  each side authenticates with its raw Ed25519 key (no certificate
  authorities). Dialling an endpoint ID pins that key: only the holder of the
  private key can complete the handshake, and both sides learn the other's
  ID (`conn.remote_id()`), which is what every trust check below uses.
- **Protocols.** Each protocol is a QUIC ALPN on the same endpoint:

  | ALPN | Purpose | Who may connect |
  |---|---|---|
  | `commonshell/pair/1` | Pairing with a one-time code | anyone holding a valid code |
  | `commonshell/sync/1` | Automerge sync of the store between a person's devices | paired devices |
  | `commonshell/session/1` | Phone/browser controlling sessions | paired devices |
  | `commonshell/team/1` | Team learnings and member logs | team members (own signed member log) |
  | `commonshell/agent/1` | AI agents submitting tasks | pairing (with a code), then paired agents only |

  The first four also answer their old names (`pathfinder/pair/1` and so on,
  `cs_core::legacy`) for devices on versions from before the rename. The agent
  protocol is new and has no old name, on purpose (see §5).
- **Addresses.** An `EndpointAddr` is the endpoint ID plus how to reach it:
  zero or more **relay URLs** (its home relay) and zero or more **direct IP
  addresses** (`ip:port`, LAN and public as discovered by iroh). The Mac keeps
  its UDP port across restarts (`<data dir>/sync/port`), so a peer that only
  knows a direct address can still reach it.
- **Connecting.** iroh dials the direct addresses and the relay at the same
  time. Traffic starts over whichever works first (usually the relay across
  networks), then iroh **hole punches** and moves the connection to a direct
  UDP path when it can. If the network blocks that (strict NAT, UDP blocked,
  a browser, which can't send UDP), it stays on the relay. Either way the
  traffic is the same end-to-end encrypted QUIC.
- **Relays.** By default n0's public relays and n0's address lookup
  (`presets::N0`), so devices on different networks find each other by ID.
  With `sync.relay = false` only direct addresses are used. With
  `sync.relay_urls` set (your own `iroh-relay`), nothing goes to n0: no public
  relay and no public address lookup; the relay's access token
  (`sync.relay_token` / `COMMONSHELL_RELAY_TOKEN`) is carried in pairing codes
  so phones, browsers and agents use the same relay. A relay sees only
  endpoint IDs and ciphertext.
- **HTTP proxies.** Native clients (`cs-muse`) honour `HTTP_PROXY` /
  `HTTPS_PROXY` (with `user:password@` if the proxy needs it): relay and
  address lookup then go through the proxy as HTTPS (`CONNECT`), so a peer
  with no UDP and only a proxy (an agent sandbox, a corporate network) still
  connects over the relay. The proxy, like the relay, sees only ciphertext.

## 2. Framing

All protocols here use the same framing on one bidirectional QUIC stream:
a 4-byte big-endian length, then that many bytes. Session and agent frames
are UTF-8 JSON, at most 16 MiB; sync frames are Automerge sync messages, at
most 64 MiB.

## 3. Pairing (`commonshell/pair/1`)

**The pairing code.** Settings → Phone on the Mac (or `Node::invite`) makes
an invite and shows it as a QR code, a link
(`https://app.commonshell.com/#pair=<code>`) and a copyable code:

```
cs1.<base64url, no padding, of this JSON>
{
  "addr":  {"id": "<Mac endpoint ID>", "addrs": [{"Relay": "https://…"}, {"Ip": "192.168.1.20:51234"}, …]},
  "token": "<32 hex characters: 128 random bits>",
  "name":  "<Mac's device name>",
  "relay_token": "<only with your own relay>"
}
```

So the code carries the **peer ID** (`addr.id`), the **relay address**
(`Relay` entries) and the **direct IP addresses** (`Ip` entries) of the Mac,
plus the one-time **token**. Old codes start with `pf1.`.

**Rules for the token** (`cs_sync::Inner::take_token`):

- valid for **10 minutes**, kept in memory only (a Mac restart voids it);
- pairs **one** device: the first endpoint ID that presents it owns it; the
  same ID may present it again (a phone retrying after a lost reply), any
  other ID is refused;
- compared in constant time;
- given back if recording the pairing fails.

**Exchange.** The new device dials `addr` on `commonshell/pair/1` (this pins
the Mac's key) and sends one frame:

```json
{"token": "…", "name": "Pixel 9", "session_only": true}
```

The Mac replies `{"ok": true, "name": "Studio", "error": null}` (or `ok:
false` with an error) and both close. On success the Mac adds the device's ID
and name to the **device registry**, a list inside the replicated Automerge
document (`<data dir>/sync/replica.automerge`). Every device trusts the
registry's devices that are not revoked; removing a device marks it revoked,
and a revoked device pairing again with a fresh code is let back in.

- A native app (another Mac, the Android app) pairs with `session_only:
  false`: it also syncs the store with the Mac (`commonshell/sync/1`).
- The phone web app and browser extension pair with `session_only: true`
  (listed in `sync/session-only.json`): trusted, but never synced with.

After pairing, a device needs nothing but its own key and the Mac's
`EndpointAddr`: the code is used up and is no longer a secret. What lets a
device in from then on is its private key.

## 4. Sessions (`commonshell/session/1`): phone ↔ Mac

The phone opens one connection and one bidirectional stream. The Mac checks
that the caller is a trusted device on connect and again on **every
request**; a device revoked mid-connection is cut off (close code 2,
`revoked`); an unpaired one is closed with code 2, `not paired`.

Requests and replies:

```json
→ {"id": 7, "name": "send", "args": {"id": "<session id>", "text": "hi"}}
← {"id": 7, "ok": true,  "value": {…}}
← {"id": 7, "ok": false, "error": "…"}
```

Pushed events (no `id`):

```json
← {"event": {"type": "chat", "id": "<session>", "seq": 12, "item": {…}}}
← {"event": {"type": "status", …}} / "title" / "sessions_changed" / "notify" / "files" / "resync"
← {"event": {"type": "microbrowser", "event": {…}}}   (web test progress)
← {"event": {"type": "browser_call", …}}             (browser extension only)
```

Terminal bytes are never pushed. The commands a phone may run are the
allowlist `cs_remote::PHONE_COMMANDS`: listing, reading and reopening
sessions and their history; sending messages, answering permission prompts
and interrupting; creating and closing tabs; the session's files (inside its
folder); permissions, settings (except `claude_path`, `app_start`,
`phone_web_url` and `agent_tasks`, which the Mac keeps), Terminal/Chat mode; test runs and
screenshots; teams, schedules, projects, learning memory; web push
subscription (`push_*`); Wake-on-LAN info (`wake_info`); and the browser
extension's `remote_browser_*`. Anything else is refused.

Other links on the same endpoint: **sync** (`commonshell/sync/1`, Automerge
sync rounds between paired native devices), **teams** (`commonshell/team/1`,
signed member logs and learnings; trust comes from the team's own log, not
the device registry), and **web push** (the Mac sends notifications to a
paired web app's browser push service, RFC 8291/8292; not peer to peer, but
end-to-end encrypted for that browser, and only to known push hosts).

## 5. Agents (`commonshell/agent/1`): Muse ↔ Mac

An AI agent is a peer like the phone, with its own key, on the same endpoint,
encryption and relay/direct logic, but it is **not a device**. It can submit
tasks and read the results of its own tasks, and nothing else.

**Only agents you run yourself.** No agent can pair or send a task until the
Mac's owner turns on Settings → Permissions → Tasks from AI agents → "I run
every agent I pair myself". It is off by default, and a phone or an agent
can't change it. The Mac can't tell who runs an agent, so this is the owner's
word, not a technical check: don't pair an agent other people can give work to.

**Pairing.** The agent takes the same one-time code (Settings → Phone →
Copy pairing code) but pairs *on the agent protocol*, not on
`commonshell/pair/1`:

```json
→ {"id": 1, "name": "pair", "args": {"token": "<from the code>", "name": "Muse"}}
← {"id": 1, "ok": true, "value": {"name": "Studio"}}
```

The Mac uses the token up exactly as in §3, then records the agent in
`<data dir>/sync/agents.json` (0600; local, not replicated). It is **never**
added to the device registry, so sync, sessions and teams don't trust it.
Pairing on a separate ALPN means a Mac that doesn't know about agents
refuses the connection, rather than pairing the agent as a full device.
A key that already belongs to a paired device can't pair as an agent.

**Requests.** Same framing and request/reply shape as §4; no events are ever
pushed. On every request other than `pair`, the caller's endpoint ID must be
in `agents.json` (read from disk each time, so removing an agent cuts it off
at once); otherwise the Mac replies with an error and closes (code 2,
`not paired`). The allowlist is `cs_remote::AGENT_COMMANDS`:

| Name | Args | Value |
|---|---|---|
| `pair` | `{token, name}` | `{name}`: the Mac's name |
| `submit` | `{title, prompt, context?, agent?}` | the task's status (below) |
| `continue` | `{task, prompt, context?, title?}` | the follow-up task's status |
| `status` | `{task}` | the task's status, live progress/waiting info, and full result |
| `tasks` | `{status?, include_result?}` | `{tasks: [status, …]}` (this agent's only, optionally filtered) |
| `close` | `{task, force?}` | `{task, status: "closed", closed: [task ids], already?}` |
| `reopen` | `{task}` | the reopened task's status (`reopened: true` or `already: true`) |
| `reassign` | `{task, agent?, owner?, prompt?, context?, force?}` | updated task status (`reassigned: [task ids]`, `reassigned_from`?) |
| `files` | `{path?}` | `{roots, max_download_bytes, chunk_bytes}`, or `{path, entries: [{name, path, type, size}]}` |
| `download` | `{path, offset?, sha256?}` | `{path, size, sha256, offset, length, eof, data}` (`data`: base64, at most 4 MiB) |
| `exec` | `{script, args?, wait?}` or `{command}` | a run `{run, status, exit_code, stdout, stderr, output_sha256, …}`, or `{status: "needs_approval", task}` |
| `exec_status` | `{run, wait?}` | the run |

A status is
`{"task", "owner", "title", "created_at", "status", "agent", "result"?, "final_status"?, "closed_at"?, "partial"?, "activity"?, "waiting_for"?, "continues"?, "fallback"?}`, where `status` is
`running`, `waiting` (the agent is waiting for a permission answer on the
Mac; `waiting_for` names the tool), `done`, `failed` or `closed` (the tab was closed, by the person or by
the agent's `close`), and `result` is the agent's full reply text once it ended —
retained even after `close` (snapshotted on close and backed by the saved
transcript). While `running` or `waiting`, `partial` and `activity` report
mid-turn progress. A turn also counts as ended once the session is idle again
or the next message was sent, since a tab restored after Commonshell restarts
has no end-of-turn record in its log. `agent` is `"claude"` or `"antigravity"`;
when `submit` passes `"auto"` (or omits `agent`), Claude starts the task and
Antigravity takes over automatically if Claude hits its usage limit (`fallback`
records the reason and reset time).

**What a task does on the Mac.** `submit` creates an empty folder
`<data dir>/agents/work/<task id>/`, opens a chat tab there named
`<agent name>: <title>`, and sends `prompt`, followed by
`<context>…</context>` if given. It is an ordinary Claude Code session: the
person sees it in their tabs. The agent cannot answer permission prompts,
read other sessions, see events, browse files, or change settings.
Task ownership is the agent's endpoint ID (`<data dir>/agents/tasks.json`):
asking about another agent's task reads as "no task". Title is at most 120
characters; prompt and context together at most 256 KB. A task's tab
is always a chat, even when the Mac is in Terminal mode (Settings), since
results are read from the chat log.

**Continuing a task.** `continue` sends `prompt` (and context) into the same
Claude session as `task`, one of the agent's own tasks (another agent's reads
as "no task"), so Claude has that conversation so far; no new tab or folder.
It is recorded as a new task (new id, `continues` set to `task`, the same
title unless one is given) whose result is the reply to this message. If the
person closed the tab, it is reopened and its conversation resumed; a tab
restored after Commonshell restarts is started. It is refused while the
session is still working on a turn (wait for the earlier task to end), or if
the session was closed and removed from Recent.

**Closing a task.** The Mac never closes an agent's task by itself: not when
it is done, and not when a `continue` chain looks finished. Tabs stay until the
agent decides the work is done and sends `close`. Then the tab closes and
Claude stops; the conversation stays in the Mac's History. All tasks in a
`continue` chain share one session, so closing any of them closes the whole
chain (`closed` lists them all). Only the agent that submitted a task can
close it: another agent's task is refused ("not submitted by this agent"), an
unknown id reads as "no task", and only tabs the agent protocol opened (under
`agents/work/`) are ever closed, never the person's own tabs. A session still
working on a turn (running or waiting for a permission answer) is refused
unless `force` is true. Then the turn is stopped as with the stop button, and
the tab closes once Claude has stopped (at most 10 s later). Closing a task
that is already closed returns `already: true`. A later `reopen` or `continue`
on a closed task brings its tab back from Recent without losing history.

**Reopening and reassigning a task.** `reopen` restores one of the agent's own
closed task tabs from the Mac's Recent list without sending a new prompt
(verifying both task ownership and that the session lives under `agents/work/`).
`reassign` moves one of the agent's own tasks to another coding agent on the
Mac (`agent: "auto" | "claude" | "antigravity"`) in the same `agents/work/`
folder with conversation handover (tracking the previous session so `close`
closes every tab in the chain, and never auto-closing tabs), and/or transfers
ownership of the task and its chain to another paired agent in `agents.json`
(`owner: "<agent peer ID>"`). Unpaired target owners, other agents' tasks, and
the person's own tabs are refused.

**Rules every task runs under** (`crates/cs-session/src/tasks.rs`), whatever
the Mac's other settings are:

- **Ask once for the task, then only on destructive or shared steps.** In
  non-Yolo modes, Claude is started with `--permission-mode default` and
  Commonshell's `Mode::Task` grader allows ordinary work (G0–G3) without
  per-command prompts, while destructive, irreversible, spending or
  shared-state steps (G4–G5) still ask on the Mac or a paired phone. In Yolo
  mode ("Allow everything"), Claude and Antigravity launch with
  `--dangerously-skip-permissions` and nothing asks.
- **It is billed to an Anthropic API key** by default. Without a key the task
  is refused; it never falls back to a plan login. Using the Claude Code login
  instead is a choice in Settings. Outside Yolo, the key is kept out of the
  commands Claude runs (`CLAUDE_CODE_SUBPROCESS_ENV_SCRUB=1`); in Yolo, it is
  set to `0` so Claude honours `--dangerously-skip-permissions`.
- **It counts against that agent's limits:** 2 unfinished at once by default
  (at most 10), and, only if the person turns on "Limit tasks per day" in
  Settings, a daily cap they choose (20 offered, at most 200) over any 24
  hours. There is no daily cap by default. A `continue` counts as a task too; a `continue` chain shares one session, so it is at most one of the
  unfinished ones. Over a limit, `submit` and `continue` return an error that
  says so.
- **Agent selection, work distribution, and fallback:** `submit` takes an
  optional `agent` (`"auto"`, `"claude"`, or `"antigravity"`). When `"auto"`
  (or omitted), `Settings::agent_tasks.routing` (`fallback_only`, `balanced`,
  or `antigravity_first`) chooses Claude or Antigravity based on active Claude
  cooldown, proactive 5-hour / 7-day `/usage` thresholds, workload patterns,
  and parallel task splitting, returning `agent` and `routing` on `status`. If
  an `auto` task runs on Claude and Claude hits its usage limit, Commonshell
  automatically hands the task over to Antigravity in the same folder and
  reports `fallback: {from, to, reason, resets_at?, error?}`.

**Adding an agent by key, without a code** (like SSH `authorized_keys`, for
when nobody is at the Mac to copy a code): the agent makes its key and prints
its public agent ID (`cs-muse init --mac <Mac peer ID>`); the Mac's owner adds
`{"id": "<agent ID>", "name": "Muse", "added_at": "<RFC 3339>"}` to
`<data dir>/sync/agents.json` (mode 0600). Nothing secret travels: the agent's
private key never leaves it, and both IDs are public. With only the Mac's ID,
iroh finds its relay and addresses through address lookup (n0's, or your own
relay's).

Remove an agent: delete its entry from `<data dir>/sync/agents.json`
(`Trust::remove_agent`). Its tabs stay on the Mac.

**Files and scripts.** `files`, `download`, `exec` and `exec_status` are
off for every agent until the person grants that agent, by its ID, in
`<data dir>/agents/access.json` (no agent command can write it). The checks
on every request: paired (`sync/agents.json`), agents turned on in Settings,
and a grant for that ID. Then:

- `download` serves only regular files inside the grant's `download_roots`,
  `<data dir>/agents/outbox/`, or the folder of one of the agent's own tasks,
  after symlinks are resolved; never the rest of the data folder, and never a
  secret by name (`.ssh`, `.env*`, `*.pem`, `*.key`, keychains, `.aws`,
  `.netrc`, `credentials`, names with `secret`/`token`/`password`, …) or by
  contents (private keys, Anthropic/GitHub/AWS/Slack/Stripe tokens). At most
  `max_download_mb` (default 512, cap 2048). The agent reads 4 MiB chunks,
  sends back the file's SHA-256 with each so a file that changes mid-download
  is refused, and checks the SHA-256 of what it got before saving.
- `exec {script}` runs one of the grant's named `scripts` (fixed `argv` and
  `cwd`; extra `args` only with `allow_args`, each checked) directly, without a
  shell, in a scrubbed environment (no tokens or keys), with a time limit
  (default 600 s, cap 3600 s), at most 2 at once per agent; output is capped at
  1 MiB per stream and secret-looking lines are redacted. `exec {command}`
  refuses dangerous commands outright (privilege, recursive/forced delete,
  credential or environment access, network transfer, system-wide changes,
  `git push`, Commonshell's data); any other command becomes a Claude task in
  the agent's own folder that runs it only after the person approves its Bash
  prompt on the Mac or phone (grant `"approval": false` turns this off).
- Every request, run and refusal is appended to `<data dir>/agents/audit.jsonl`
  (time, agent ID and name, action, outcome, path/command, size, SHA-256, exit
  code, output SHA-256).

## 6. Security summary

| Secret | Where | Lifetime |
|---|---|---|
| Pairing code / token | shown on the Mac, pasted once | 10 min, one device, memory only |
| Device / agent private key | its own storage (0600 files on Mac and agent) | until removed; this is what lets it in |
| Own relay token | config, and in pairing codes | until changed |

- No server can read the traffic. The network services involved are iroh
  relays and address lookup, which see endpoint IDs, IP addresses, timing and
  ciphertext, and the site that serves the phone web app's code
  (app.commonshell.com, or your own copy).
- Trust is checked on the Mac, per request, by the authenticated endpoint ID.
- `cs-muse` reads the code from stdin or `COMMONSHELL_PAIR_CODE`, never from
  the command line, and never prints or logs it or its key.
