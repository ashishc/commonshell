# Commonshell

**Your coding agents remember what worked, across all of them.**

Commonshell is a desktop app that runs Claude Code, Kiro, Codex, OpenCode and
Antigravity in tabs, and gives them one shared memory. When an agent finds the
test command, hits a dead end or settles a decision, Commonshell saves it with
its date and reason. The next session on that project starts with it, whichever
agent you open.

You can also follow and answer your sessions from your phone. The link is
end-to-end encrypted, no server can read it, and
[you can check it](THREAT-MODEL.md#check-it-yourself).

macOS 13 or later, Linux (x86_64, aarch64), and an early Windows build. Free,
under the Apache License 2.0.

## How it works

1. **You work as usual.** Each tab runs the agent's own command-line program,
   installed and signed in by you. Commonshell adds its memory to it.
2. **It records.** Agents save what worked, what failed and why, and what was
   decided. When a Claude Code session ends, a short summary is saved too.
3. **It recalls.** A new session on the project opens with what is known about
   it, and each new task brings up what is known about that task. Web answers
   already looked up are reused with their date and source.
4. **You stay in charge.** Memory is stored on your computer in
   `~/.commonshell`. Settings → Memory lists every learning and how well it has
   been proven. `cs agent off <feature>` turns off any part.

| Agent | Shared memory in Terminal mode | Shared memory in Chat mode |
|---|---|---|
| Claude Code, Kiro, Antigravity | Yes | Yes |
| Codex, OpenCode | **No**: they run as they do on their own | Yes |

Shared memory works in Terminal and Chat mode for Claude Code, Kiro and
Antigravity. Other built-in ACP agents (such as Codex and OpenCode) get shared
memory in Chat mode (choose Chat in Settings → General); in Terminal mode (the
default), they run as they do on their own.

Memory works with nothing else installed. Docker adds an optional knowledge
graph, and Google Chrome lets agents run web tests.

## Install

Download the app from [commonshell.com](https://commonshell.com), or
[build it](#build-it). Then:

1. Open **Settings → Setup**. It checks for the agents you use and can install
   Claude Code with Anthropic's own installer.
2. Open a tab in a project and work.
3. Open a second tab there, with the same agent or another, and ask what is
   known about the project.

No Commonshell account is needed.

## Three examples

**1. Stop repeating a mistake.** On Monday, Claude Code runs `npm test` in your
project, waits four minutes and fails, because the tests need a database
container. It finds that `make test-local` starts one, and records both: what
failed and why, and what to run instead. On Thursday you open a new session and
say "run the tests". It runs `make test-local` first.

**2. Move a project between two agents.** You plan a change in Claude Code, and
it records the decision: "keep the v1 endpoint until March; two clients still
use it". Later you open a Codex tab in the same folder, in Chat mode, and ask it to clean up old
endpoints. The decision is in what it was given with your first message, so it leaves v1
alone and can say why. There is no file to copy across.

**3. Review work from your phone.** You start a refactor and leave. Your phone
alerts you that the session is waiting: it wants to run a database migration. You
open the session, read the files it changed, deny the migration and reply "write
the migration, but don't run it". It carries on.

## Pair your phone

The phone app is a web page you can add to your home screen (iPhone with iOS 16.4
or later, or Android).

1. On your computer, open **Settings → Phone** and click **Pair a phone**.
2. Point your phone's camera at the code, and open the link it shows.
3. **On iPhone**, do it in this order: open
   [app.commonshell.com](https://app.commonshell.com) in Safari, tap Share → Add
   to Home Screen, open Commonshell from the home screen, then scan or paste the
   code there. Safari and home screen apps don't share storage, so pairing in
   Safari doesn't pair the home screen app.

### If pairing doesn't work

| What you see | Why | What to do |
|---|---|---|
| The code is refused | A code works once, for 10 minutes, and stops working if Commonshell restarts | Click **Pair a phone** again and use the new code |
| It paired in Safari, but the home screen app asks again | On iPhone the two have separate storage | Make a new code and pair inside the home screen app |
| "Can't reach your Mac" | The computer is asleep, off or offline | Wake it. Settings → Phone → keep awake stops it sleeping while it has power |
| "Commonshell isn't open" | The app was quit | Open it. The phone reconnects by itself |
| It never connects on a work or school network | A browser always connects through a relay over HTTPS, and the network blocks it | Try mobile data. If that works, ask for the relay to be allowed, or [use your own relay](docs/reference.md#sync) |
| "This phone was removed" | It was removed in Settings → Phone | Pair it again |

Lost a phone? Remove it in **Settings → Phone**. It is refused from then on.

## How it uses your Claude account

Commonshell doesn't have a Claude account, resell one or handle your login. It
starts the Claude Code you installed, and Claude Code talks to Anthropic.

| What runs | Billed to | Approval |
|---|---|---|
| Tabs you open | Whatever your Claude Code is signed in with | Your choice in Settings → Permissions. New installs ask as Claude Code does |
| Short background calls: tab titles and end-of-session summaries | The same | They use no tools. Turn them off with Settings → "Name sessions automatically" and `cs agent off writeback` |
| Sessions you schedule | The same | As for tabs you open |
| **Tasks sent by an AI agent you paired** | **Your Anthropic API key, by default.** Without one they are refused | Runs without per-command prompts once enabled; destructive, spending and shared-state steps (G4–G5) still ask unless Allow everything (Yolo) is selected |

Tasks from AI agents are off until you turn them on in **Settings → Permissions →
Tasks from AI agents**, where you confirm that you run every agent you pair. Each
agent may have 2 unfinished tasks at once, which you can change. There is no daily
limit unless you turn on "Limit tasks per day" there and pick a number (20 is
offered, at most 200). You can choose to run these tasks on your Claude Code login instead
of an API key. They then count against your plan, and Anthropic may restrict
plans used for automated work, so an API key is the safer choice.

Don't pair an agent that other people can give work to: that would let them use
your account. Anthropic's terms apply to everything Claude Code does here.

## What it doesn't do, and what to expect

- It isn't a coding agent or a model. It runs the agents you already have.
- It doesn't run your agents in the cloud. Your computer does the work, so it has
  to be on.
- It doesn't protect you from an agent you allowed to run everything. YOLO mode
  never asks; use it only where you can afford to lose the files.
- The knowledge graph, Windows build and phone app are younger than the rest.

Commonshell is maintained by one person, as time allows. There is **no service
level**: no promised response time, uptime or fixes, except that
[security reports](SECURITY.md) get a reply within 3 working days. Issues are read
once a week. Some will be closed as out of scope, and a pull request may be
declined. For a large change, open an issue first.

## Free, and what may be paid later

Everything one person needs is free and stays free: every agent, memory, phone
access, your own relay, encryption and security fixes.
Sharing learnings directly with your team is free too.

Nothing is for sale today. Later there may be a paid service for things a company
needs someone to run: hosted relays, single sign-on, roles and audit logs. That
starts only once 5 teams have asked for it and 3 have agreed to pay.

## Privacy and security

- **[THREAT-MODEL.md](THREAT-MODEL.md)**: what is encrypted, what a relay can and
  can't see, what is stored where, what isn't protected, and how to check.
- **[SECURITY.md](SECURITY.md)**: how to report a problem.
- **[P2P_PROTOCOL.md](P2P_PROTOCOL.md)**: the protocol, byte by byte.
- **Usage counts are off** unless you turn them on. Settings → About lists every
  one. The phone page loads no script from any other site.

## Build it

You need Rust (stable) and Node 22 or later. Tests that use a browser need Chrome.

```sh
git clone <this repository> && cd <its folder>
cargo build --release -p cs-cli                              # the command line: target/release/cs
cd apps/desktop && npm ci && npm run build && npx tauri build # the app
cargo test                                                    # from the repository root
```

[docs/reference.md](docs/reference.md) has the rest: Linux packages, the phone
web app, every command and setting, web and mobile tests, teams, sync and the
layout of the code.

## Licence

[Apache License 2.0](LICENSE). Dependencies are permissively licensed, except
three MPL-2.0 crates that Tauri depends on (`cssparser`, `selectors`,
`option-ext`), which are only in the desktop app. The connector that AI agents
use to send tasks is a separate, closed-source plugin and isn't in this
repository; the code that decides what it may do is
([crates/cs-remote/src/agent.rs](crates/cs-remote/src/agent.rs)).
