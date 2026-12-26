# Threat model

What Commonshell protects, from whom, and what it doesn't. For version 0.1. It
has not had an independent security audit.

**In one sentence:** your computer does the work and holds the data; phones, other
devices and agents reach it over a link only the two ends can read; whoever holds
a paired device's key can do what that device may do.

## What is end-to-end encrypted

| Link | Ends | Encrypted so that only the ends can read it |
|---|---|---|
| Phone ↔ computer | the phone's browser or app, your computer | Yes |
| Computer ↔ your other computers (sync) | your devices | Yes |
| Team sharing between members | members' computers | Yes |
| Agent you paired ↔ computer | the agent's connector, your computer | Yes |
| Browser extension ↔ agent or `cs test` | that browser, that computer | Yes |
| Phone notifications | your computer, your phone's browser | Yes (Web Push, RFC 8291) |
| Team backup or team library in cloud storage | your computer, your storage | The backup is sealed with a key you hold. The optional Cloudflare team library and memory log are protected by access control and TLS, **not** end-to-end encrypted: whoever runs that storage can read them |
| Your agents ↔ their providers (Anthropic, OpenAI, AWS, …) | the agent's program, its provider | TLS to the provider, which reads your prompts and code. The same as without Commonshell |

The links use QUIC with TLS 1.3 through [iroh](https://iroh.computer). Each device
has its own Ed25519 key, and a pairing code carries the computer's public key, so
a relay can't put itself in the middle.

## What a relay can and can't see

A relay passes packets between two devices that can't reach each other directly.
**A browser always goes through one**, so the phone web app always does. By
default the relays, and the service devices use to find each other, are run by
n0, the makers of iroh.

| It can | It can't |
|---|---|
| See both devices' public IDs and IP addresses | Read or change anything you send or receive |
| See when they connect, for how long, and how much data passes | See prompts, code, file names, approvals or session names |
| Refuse to pass traffic, or go down | Pretend to be your computer or your phone |
| Link the same device IDs over time | Pair a device, or use a key |

To keep that from n0, run your own relay and set `sync.relay_urls`
([how](P2P_PROTOCOL.md#1-transport-iroh)). Then nothing goes to n0's relays or
lookup service.

## What is stored where

| What | Where | Protection |
|---|---|---|
| Learnings, tasks, settings, session list | `~/.commonshell` on your computer | Your user account's file permissions. Not encrypted by Commonshell: use FileVault or the like |
| Conversations | The agent's own files, such as `~/.claude/projects` | The agent's own |
| The computer's device key | `~/.commonshell/sync/device.key` | Readable only by you (0600) |
| Anthropic API key | The system keychain, or `ANTHROPIC_API_KEY` | Never written to a file, logged or synced |
| The phone web app's private key | That browser's storage for the page's address (`localStorage`) | Anything that runs on that page could read it, so the page runs only its own scripts (below) |
| An agent's private key | On the machine the agent runs on | Readable only by that user (0600) |
| Pairing codes | The computer's memory | Work once, for 10 minutes |
| Usage counts | Nowhere, unless you turn them on | Off by default |
| Anything on a server of ours | Nothing of yours | commonshell.com and app.commonshell.com serve files. Usage counts go to app.analite.dev if you turn them on |

## Who could attack, and what stops them

**Someone on the network, or running a relay.** They see what the table above
says and no more. They can block you.

**Someone who sees your pairing code.** For up to 10 minutes, until it is used,
they could pair as you. Don't show it on a shared screen. A code pairs one device,
so if someone else used it, yours is refused: remove the unknown device in
Settings → Phone.

**Someone with your unlocked phone.** They can do what you can from it: read
sessions and their files, send messages, approve what an agent asks, and change
most settings, including how much is approved automatically. So they can run
commands on your computer through an agent. Remove the phone in Settings → Phone;
the computer checks on every request. A phone can't change which programs
Commonshell starts, or the rules for tasks from AI agents.

**Whoever serves the phone web app.** The page is code, loaded from
app.commonshell.com. Someone who controls that site, its hosting or its domain
could serve a page that steals the phone's key. This is the weakest point of any
web app, and encryption doesn't fix it. What reduces it: the page loads no script
from any other site and its Content-Security-Policy refuses any; and you can build
the page and host it yourself (Settings → Phone sets the address). It is not
solved: there are no published build hashes yet.

**An AI agent you paired.** It can submit tasks and read the results of its own
tasks, nothing else. Ordinary work (G0–G3) runs without per-command prompts once
enabled, while destructive, irreversible, spending or shared-state steps (G4–G5)
still ask unless Yolo ("Allow everything") is selected; tasks are limited per
day and at once, and run on an API key unless you chose otherwise
([the rules](P2P_PROTOCOL.md#5-agents-commonshellagent1-muse--mac)). What is left:

- What the agent asks for may be a trick. Read what you approve.
- Claude may do some things without asking: read files in the task's own folder,
  use Commonshell's memory (so a task's result can contain your learnings), and
  whatever your own `~/.claude/settings.json` allows.
- The computer can't check who runs an agent. That you run it yourself is your
  word.

**A malicious repository, web page or dependency.** Text an agent reads can try to
give it orders. Commonshell doesn't detect that. The protection is the approval
prompt and, in Autonomous mode, a sandbox for agents other than Claude Code. In
YOLO mode there is none. A learning recorded from such text would be recalled
later. Settings → Memory shows what is recorded; there is no button to delete a
learning yet, but asking an agent to record a correction replaces it.

**A teammate.** Members get only the learnings you choose to share, unless you turn
on automatic sharing (`auto_share`, off by default), which sends everything learned
on projects. An agent can also mark a learning for the team; it is told to do that
only when you ask. Text that looks like it
holds a key or password is held back, but that check can miss things. What was
shared can't be taken back. A malicious member could share a misleading learning.

**Someone with your user account on the computer.** Not protected. They can read
`~/.commonshell` and everything else of yours.

## Check it yourself

You don't have to take our word for it.

1. **Read the code that encrypts and decides.** `crates/cs-sync` (keys, pairing,
   connections), `crates/cs-web` (the phone's side), `crates/cs-remote/src/server.rs`
   (what a phone may do), `crates/cs-remote/src/agent.rs` and
   `crates/cs-session/src/tasks.rs` (what an agent may do).
2. **Run the tests that try to get in.** `cargo test -p cs-web -p cs-remote
   --features cs-remote/server`. They include a used-up code, an unpaired device, a removed agent,
   an agent trying a phone's commands, and agent tasks running ordinary work,
   asking on destructive commands, and skipping prompts in Yolo mode.
3. **Watch the traffic.** Capture with Wireshark while you use the phone. You see
   QUIC, or HTTPS to a relay, and none of your text. Better, run your own
   `iroh-relay`, point `sync.relay_urls` at it, and log what reaches it.
4. **Check the phone page.** Open app.commonshell.com with the browser's
   developer tools on the Network tab: every script comes from that address. Or
   build it and run the same check automatically:
   `cd apps/desktop && npm ci && npm run pwa:build && node scripts/check-pwa-network.mjs`.
5. **Check that nothing is counted.** With usage counts off, nothing is written
   to `~/.commonshell/telemetry` and no request goes to app.analite.dev.
6. **Cut it off.** Set `relay = false` under `[sync]` in
   `~/.commonshell/config.toml`, and only
   direct connections are used: the phone web app then can't connect, because it
   was going through a relay.

Found something that doesn't match this page? [Report it](SECURITY.md).
