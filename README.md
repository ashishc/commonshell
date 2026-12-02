# Commonshell

A coding agent that remembers what worked on your project, and spends fewer
tokens doing it.

Commonshell is a macOS (and Linux) app for software builders who use Claude Code or Kiro. It
runs them in tabs, records what worked, what failed and why on each project,
and gives that back to the next session. Everything stays on your Mac. One
native binary, no runtime to install.

## What it does

- **Fewer tokens, out of the box.** Every Claude tab starts with settings that
  cut what you pay for: the prompt cache lasts an hour instead of 5 minutes (a
  tab you come back to after a break reads its cache instead of rebuilding it),
  long conversations compact at 300k tokens instead of near 1M, the skill list
  sent with every request is kept short, and long command output goes to a file
  instead of the context. Your own Claude settings win. The title bar shows the
  tokens saved; `cs agent off save_tokens` turns it off. On this project's own
  Mac, 90% of cache writes over two weeks were rebuilds after a break.
- **Fewer repeated failures.** When something works, fails or is decided, it is
  saved with its date and reason, and recalled the next time a session opens on
  that project.
- **No repeat research.** Answers already looked up on the web are reused instead
  of fetched again. In our tests, research already on file was never looked up
  twice.
- **A faster start.** The project's conventions come back when a session opens,
  so the agent doesn't have to rediscover them.
- **Local-first.** Learnings and files stay on your Mac. Teams can share
  learnings peer to peer, with no server in between.
- **Your choice of agent.** Claude Code, Kiro, Codex, OpenCode or Antigravity in
  any tab, all with the same learning memory.
- **Follow along from your phone.** The phone web app shows your Mac's sessions
  and lets you reply, over an encrypted link.

## Status

Steps 1–6 of 7 done: task model, planner and CLI; MCP server; learning loop;
web testing; desktop app; peer-to-peer sync. Step 7 (iOS/Android builds) needs
Xcode and the Android SDK on the build machine.

## Layout

```
crates/
  cs-core/              library: everything except UI and networking
    src/model.rs        goals -> tasks -> subtasks, statuses, attempts
    src/graph.rs        hierarchy + dependency validation (cycle check over leaf tasks)
    src/store.rs        SQLite store, next-task selection, completion rules
    src/llm/            Router (hybrid local/Claude), Ollama client, Claude client
    src/planner.rs      goal -> plan via structured JSON, validated before insert
    src/learn/          episodes, reflector, scored patterns, vector search
    src/embed.rs        all-MiniLM-L6-v2 embeddings, compiled into the binary
    src/webtest/        WebDriver client, .side runner, test generation, visual check
    src/replica.rs      Automerge document mirroring the synced tables
    src/api.rs          JSON command API shared by the desktop app and `cs serve`
  cs-sync/              iroh transport: pairing, sync sessions, device registry
  cs-session/           agent tabs: runs `claude` in a PTY or as stream-json chat
  cs-remote/            the phone link: session commands and events over iroh, web push
  cs-web/               the phone web app's link (WebAssembly): pairing and sessions
  cs-memory/            learning memory: ledger, Graphiti MCP client, recall, write-back,
    src/sync/           team episode log in R2: push, pull, snapshots (via Worker URLs)
  cs-library/           team library: walk + index files, push/sync/read via the Worker, search
  cs-cli/               the `cs` binary (CLI, MCP server, `cs serve`, `cs memory`)
memory/                 Docker Compose stack, Graphiti config, .env.example, hook wrapper
  worker/               Cloudflare Worker that issues scoped presigned URLs
apps/desktop/           Tauri 2 app; React + Tailwind UI in src/, Rust shell in src-tauri/
apps/browser-extension/ Chrome extension: agents (MCP) and `cs test --target remote` use a tab of any Chrome over an encrypted p2p link (see its PROTOCOL.md)
apps/browser-mcp/       MCP server for that extension, for any AI agent (`npx commonshell-browser-mcp`)
  src/pwa/              the phone web app: the phone UI on the browser (pwa.html, pwa-public/)
specs/                  specs handed to the local model (see docs/local-llm.md)
```

## Install (macOS)

`Commonshell.app` is the whole product: the app binary is also the `cs`
command-line tool. `Contents/Resources/bin/cs` is a small launcher that runs
the app binary in CLI mode (`<app binary> cs ...`), and the app points Claude's
hooks, MCP servers and web tests at it, so nothing else needs installing for
them. To use `cs` in a terminal, link the launcher onto your PATH:

```
ln -s "/Applications/Commonshell.app/Contents/Resources/bin/cs" ~/.local/bin/cs
```

Claude Code is not bundled: install it with Anthropic's installer and sign in
with your own account. Web tests need Google Chrome; the learning-memory graph
needs Docker (without it, memory works from the local ledger only). Settings →
Setup checks all of this on the Mac it runs on (macOS 13 or later, as Claude
Code requires), installs Claude Code with Anthropic's installer on request,
links `cs` into `~/.local/bin`, and links to Chrome and Docker.

## Install (Linux)

Commonshell runs on Linux (x86_64 and aarch64; Ubuntu 22.04 or later, or any
distribution with WebKitGTK 4.1). Install the `.deb`
(`sudo apt install ./Commonshell_<version>_<arch>.deb`), or make the AppImage
executable and run it. The `cs` launcher is `/usr/lib/Commonshell/bin/cs` in
the `.deb` (link it onto your PATH as on the Mac, or use Settings → Setup).
The tray icon (an AppIndicator) brings the window back after you close it.

What differs from the Mac:

- **Autonomous-mode sandbox:** uses bubblewrap (`sudo apt install bubblewrap`;
  the `.deb` recommends it). Without a working `bwrap` (some systems turn off
  the unprivileged user namespaces it needs), there is no sandbox and
  Autonomous acts as Balanced, as on any system without one.
- **Keep awake for a paired phone:** a `systemd-inhibit` idle lock, so the
  system doesn't suspend by itself (you can still suspend it), on battery too.
- **API key:** stored in the Secret Service keyring (GNOME Keyring or KWallet),
  which needs a running desktop session; otherwise use `ANTHROPIC_API_KEY`.
- **Web tests:** need Google Chrome or Chromium. On aarch64 there is no
  chromedriver download: install your distribution's (`chromium-driver`).
- **Updates:** the in-app updater only replaces an AppImage; install a newer
  `.deb` yourself.

## Usage

```
cs add "Add dark mode to settings" --plan
cs next -n 3
cs start <id>
cs done <id> --result pass --notes "toggle persists"
cs done <id> --result fail --notes "flicker on load"
cs block <id> / cs unblock <id> / cs cancel <id>
cs list [--all]
cs show <id>
cs feedback <id> up|down

cs learn "when writing SQL migrations, always add a down migration" [--scope repo:myapp]
cs patterns inbox | list | edit | approve | reject | delete | search
cs reflect                       # reflect on episodes that haven't been yet
cs episodes

cs test https://localhost:3000 "checkout shows the total"   # generate, run, save a .side test
cs test --side tests/commonshell/checkout.side               # re-run a saved test
cs runs [id]

cs sync pair                     # show a QR code / pairing code, wait for the other device
cs sync join <code>              # pair with a device showing a code
cs sync now | devices | revoke <id> | listen

cs auth set-key | clear-key | status
cs llm                           # backends, routing, token usage
cs mcp                           # MCP server on stdio, for coding agents
cs serve [--static apps/desktop/dist]   # the app UI in a browser, on 127.0.0.1
```

## Agent sessions (desktop app)

The desktop app opens on session tabs across the top, like Warp. Each tab runs
the installed `claude` CLI (Claude Code) in a folder, and starts it as soon as
the tab opens.

- **⌘T** new session (in the default folder), **▶** next to **+** starts a
  Commonshell agent session (Claude with learning memory, see below),
  **⌘W** close, **⌘1–8** jump to a tab, **⌘9** last tab, **⌘⇧[ / ⌘⇧]** previous / next,
  double-click a tab to rename it, **⌘,** Settings.
- **Mode** (Settings, applies to every tab):
  - *Terminal*: the full interactive Claude Code UI in a pseudo-terminal (xterm.js).
  - *Chat*: `claude -p --input-format stream-json --output-format stream-json`,
    shown as a chat with collapsible tool calls. Chat mode cannot answer
    permission prompts, so tools that need approval are refused and listed at
    the end of the turn; pick a permission mode in Settings, or use Terminal mode.
  Switching mode restarts each running tab with `--resume <session id>`, so the
  conversation carries over; chat history is rebuilt from Claude Code's own
  transcript (`~/.claude/projects/*/<id>.jsonl`).
- Tabs, titles and settings are kept in `~/.commonshell/sessions.json`. After a
  restart, tabs come back and resume their conversation when first shown.
- `claude` is looked up on your login shell's PATH (apps started from Finder
  don't get it otherwise), or set its path in Settings.
- The task screens (Today, Patterns, Tests, Devices) are under **Tasks**.
- **Files** (title bar, and a tab on the phone) is the session's folder: the
  file list on the left, the file on the right (one at a time when narrow).
  Drag the panel's left edge to resize it (or fill the window), and the line
  between list and file to resize those.
  - The list is the folder as a tree (git's changes marked, ignored files
    dimmed) or just what this session read, edited or wrote. Search finds
    files by name or lines in them (match case, regular expressions); files
    git ignores aren't searched.
  - A file opens in an editor (find and replace with ⌘F, save with ⌘S), with
    Markdown and images previewed and its git diff (uncommitted, or committed
    during the session). Unsaved edits are kept per file until saved or
    thrown away, even across a restart. If the file changed on disk meanwhile
    (Claude may be editing it), saving asks which version wins.
  - New file or folder, rename or move, delete (to the Trash), and upload
    (a file picker, or drop files from Finder onto a folder).
  - Everything stays inside the session's folder (files the session touched
    elsewhere can be viewed, not changed), and `.git` is never changed, so a
    paired phone can't reach the rest of the Mac through it.
- **Notifications** are sent only when a session is blocked waiting for you (a
  question or a permission prompt), or when you asked Claude to tell you about
  something ("tell me when the build is done"): Claude then calls the
  `notify_user` tool or runs `cs notify "<message>"`. They go only to you: this
  Mac when Commonshell isn't the focused window, and the phones paired with it
  when the app isn't on screen and you're not at the Mac. Requests are accepted
  only from sessions running in this Commonshell, over its owner-only socket, and
  the same message isn't repeated. A phone gets them while the app runs or was
  recently in the background; Android stops apps in the background after a
  while, and then they wait until you open it.

Chat items are plain JSON (`crates/cs-session/src/chat.rs`) with sequence numbers,
so a phone can later show chat mode by relaying them from the desktop over sync.

## Learning memory

Commonshell agent sessions (**▶**) remember what worked and what didn't. Each
learning is an *episode*; episodes go into a local temporal knowledge graph
(Graphiti on FalkorDB, in Docker), are recalled at the start of the next
session, and team learnings are shared through Cloudflare R2.

```
session start ─ SessionStart hook ─▶ recall digest into context (cached if the graph is slow)
                                 └─▶ background: pull team log, push queued batches, ingest
first prompt ── UserPromptSubmit ──▶ facts for the task itself not already in context
during ──────── memory_record tool ─▶ ledger (dedupe on UUID) ─▶ graph
                memory_search tool ─▶ search the graph
session end ─── SessionEnd hook ───▶ background: summarise transcript → private episodes,
                                     ingest, push this session's team batch, snapshot if due
```

### Set up (one machine)

1. Install Docker (Docker Desktop, or `brew install colima docker docker-compose && colima start`).
2. `cs memory up` — writes `~/.commonshell/memory/` (compose file, Graphiti config,
   `.env` from `memory/.env.example`) and starts FalkorDB + Graphiti MCP.
3. Edit `~/.commonshell/memory/.env`: `CS_TEAM_ID`, `CS_USER_ID`, and your LLM
   (`LLM_PROVIDER`, `LLM_MODEL`, `LLM_API_KEY`; default a Haiku-class model) and
   embedder key. No keys at all: use the Ollama block in the file.
4. `cs memory up` again to apply the settings, then `cs memory status`.
5. For team sync, set `CS_MEMORY_WORKER_URL` and `CS_MEMORY_TOKEN` from your team
   admin (deploying the Worker: `memory/worker/README.md`). Without them,
   everything works locally and team episodes wait in the outbox.
6. In the app, press **▶**. Outside the app, use this repo's `.mcp.json` and
   `.claude/settings.json` (put `cs` on your PATH or set `CS_BIN`), or run
   `cs memory claude-config` for the arguments to pass to `claude`.

Sessions reach the graph only through Commonshell's MCP server (`memory_search`,
`memory_record`), not through a Graphiti MCP server of their own: that keeps
Graphiti's instructions and tool list (about 1.2k tokens) out of every request,
and its write and delete tools out of reach. Digests list each fact once.

### Two spaces

| | `private` (default) | `team` |
|---|---|---|
| Graph | its own FalkorDB graph (`group_id=private`) | its own graph (`group_id=team`) |
| Leaves the machine | never | as an append-only log in R2 |
| Written by | `memory_record`, `cs memory record`, end-of-session summaries | only an explicit `space: team` |

Session summaries are always private; promoting a learning to the team is a
deliberate act. Uploads are built from a query that selects `team` episodes
only, and the encoder refuses anything else.

### Sync

Object keys: `team/{team}/episodes/{user}/{date}-{batch-uuid}.jsonl` (one per
session batch, never rewritten: uploads are create-only) and
`team/{team}/snapshots/{user}/{date}-{uuid}.jsonl`. The app only talks to the
Worker, which returns presigned URLs valid for 5 minutes: read anything under
the team prefix, write only under your own user prefix.

- Pull happens at session start only (one LIST), downloads unseen batches, and
  skips episodes whose UUID is already in the ledger.
- Push uploads the session's team episodes as one object at session end.
- Every network call has a timeout and one retry; on failure the work stays
  queued in `~/.commonshell/memory/ledger.db` / `outbox/` and resumes next time.
  Hooks return immediately; the network work runs in a detached `cs memory worker`.
- `cs memory sync` runs it all now; `cs memory graph --space team` lists graph
  episodes with a duplicate check.

### A new team member

Set up steps 1–5, then start a session (or `cs memory sync`). On a machine that
has never synced, the pull downloads the newest snapshot (one object with every
team episode and the list of batches it covers), then only the batches newer
than it. Snapshots are written at session end when the newest one is older than
`CS_MEMORY_SNAPSHOT_DAYS` (default 7); `cs memory snapshot` writes one now.

### Pick what agent sessions do

Every feature of an agent session can be turned on or off at run time, all on by
default:

| Feature | What it does |
|---|---|
| `recall` | Learnings for the project when a session starts |
| `prompt_recall` | Learnings for the task with the first prompt |
| `writeback` | What worked and what failed, summarised when a session ends |
| `memory_graph` | The memory graph in Docker; off keeps learnings in the local ledger and never starts Docker |
| `memory_tools` | The `memory_record` and `memory_search` tools |
| `library` | The team library tools |
| `goals` | Goals, tasks and patterns tools |
| `web_tests` | `run_web_test` and the microbrowser note |

`cs agent` lists them; `cs agent off goals web_tests` and `cs agent on goals`
change them. They're saved as `CS_AGENT_<FEATURE>=on|off` in the memory `.env`,
and the environment overrides the file for one launch
(`CS_AGENT_RECALL=off ...`). Hooks and tool calls check them each time they
run, so a change applies to open sessions at once; the tool list and session
note follow from the next session.

## Team and team library

**Settings → Team** (or `cs team …`) holds everything team-related: team ID,
your ID, the team's Worker URL and your member token, and the LLM settings.
They are written to `~/.commonshell/memory/.env`; keys and tokens are never shown
again, only whether they are set. Admins add and remove members there (`cs team
add-member <id> [--admin]` / `remove-member`); a new member's token is shown
once, to send them privately. Deploying the Worker: `memory/worker/README.md`.

The **team library** is where the team keeps files, folders and whole codebases
for each other and for Claude:

```
cs library add ~/code/payments --title "Payments service"   # honours .gitignore
cs library search "where do we refund a charge"              # meaning and text, no download
cs library read payments src/refund.rs --lines 1:80          # downloads that one file, then cached
cs library pull payments ~/tmp/payments [--subdir src]       # whole collection or a folder
cs library sync | list | remove <id>
```

- Adding indexes every text file locally (chunked, embedded with the built-in
  model, plus full-text) and uploads files the team does not have yet:
  storage is content-addressed (`library/blobs/<sha256>`), so a file shared by
  ten collections or ten people is stored once.
- Each collection version is a manifest under the uploader's prefix; the
  newest one wins, and removing a collection uploads a tombstone version.
- Syncing (at session start, in the background, or `cs library sync`) pulls
  manifests and indexes only, so search works straight away; file contents
  stay in R2 until something reads them, are checked against their sha256 and
  cached in `~/.commonshell/library/`.
- Claude uses the same library through `library_search`, `library_read` and
  `library_list` in Commonshell agent sessions.
- Offline, additions stay queued and upload on the next sync.

## Sharing learnings automatically

When you are in a team, everything learned on a project syncs with it by itself,
old learnings included. It is on by default: `cs agent off auto_share` (or
Settings → Memory) turns it off. Teammates recall it for their own copy of the
project, whatever its folder is called, when both have the same git `origin`.

These stay on your machine: personal tasks (work in the home folder or in an
agent task's own folder), anything that looks like it holds a password or key,
and what is recorded with `space: private`. Home folders are written as `~`. In
several teams, each gets only the projects another of its members works on too
(members compare hashes of their repositories). What is shared can't be taken
back; `cs team share` lists what would go next, and why the rest stays.

## Token usage

Commonshell saves tokens in every Claude tab unless you turn it off (`cs agent
off save_tokens`, or Settings → Memory). The settings are in
`crates/cs-memory/src/stack.rs` (`TOKEN_SETTINGS`); any you set yourself in
`~/.claude/settings.json` are left as you set them. The savings shown in the
title bar and under Memory → Usage come from two places: caches kept warm
across a 5–60 minute break, measured from Claude's own usage records in input
tokens' worth (a read costs 0.1, a rebuild 1.25, and the dearer one-hour writes
are subtracted), counted only where Claude would otherwise cache for 5 minutes
(API key, Bedrock, Vertex); and web lookups answered from memory, estimated at
1,500 tokens each.

`cs usage` shows where a project's Claude Code tokens go, from the session logs
in `~/.claude/projects/` (run it in the project, or pass `--project DIR`; `--all`
for every project, `--days N`, `--session ID`, `--json`).

- Billed totals (input, cache writes, cache reads, output) are exact: they are
  the usage Claude reports with each request, counted once per request, with
  subagents included.
- Each source of context (Claude's own replies and tool calls, the base context,
  each tool, each shell program, prompts, injected reminders and files) gets an
  estimate of the tokens it added and the tokens re-read because of it: every
  later request reads it again until the conversation is compacted. The report
  says what share of the billed context the estimates account for.
- The largest single items are listed, so the outputs worth trimming are easy
  to find.

## LLM routing

`llm.mode` in `~/.commonshell/config.toml`:

- `hybrid` (default): each purpose (plan, reflect, classify, ...) has a starting
  preference. Output that is not valid JSON, does not match the schema, or fails
  validation (e.g. a dependency cycle in a plan) escalates to the next backend.
  Every attempt is logged in `llm_calls`; if the local model succeeds on less than
  60% of its last 20 calls for a purpose, Claude is tried first, with the local
  model re-probed every 10th call.
- `local`: never calls the Claude API.
- `claude`: Claude only.

```toml
[llm]
mode = "hybrid"
ollama_host = "http://127.0.0.1:11434"
local_model = "qwen3:30b-a3b"
claude_model = "claude-sonnet-5-5"
claude_fast_model = "claude-haiku-5-5"
```

## Web tests

Tests are Selenium IDE `.side` files, so they open in the Selenium IDE extension
and run on anything that speaks W3C WebDriver. By default `cs test` downloads a
matching chromedriver and runs headless Chrome. To use Selenium Grid, Appium
(mobile apps) or safaridriver instead:

```toml
[test]
webdriver_url = "http://127.0.0.1:4723"
capabilities = { platformName = "iOS", "appium:automationName" = "XCUITest", "appium:app" = "/path/My.app" }
```

Commonshell runs `.side` files with its own executor (`crates/cs-core/src/webtest/runner.rs`),
not Selenium IDE's runner. Each step reports its own error, `verify*` failures
don't stop the run, and lookups and assertions retry until `test.timeout_secs`.

### Mobile tests (Appium)

`--appium` runs a `.side` file on an Android or iOS phone, emulator or simulator
through an [Appium](https://appium.io) server. `--app` tests a native app;
without it the test runs in the phone's browser (mobile web).

```sh
npm install -g appium && appium driver install uiautomator2   # or xcuitest
appium --address 127.0.0.1                                    # listens on :4723
cs test --side shop.side --appium http://127.0.0.1:4723 --platform android --app build/shop.apk
cs test --side shop.side --appium http://127.0.0.1:4723 --platform ios --device "iPhone 17" --app build/Shop.app
cs test --side shop.side --appium http://127.0.0.1:4723 --platform android   # Chrome on the phone
```

`--app` is a path or URL to an `.apk`, `.app`, `.ipa` or `.zip`, or the id of an
installed app (`com.android.settings`, `com.apple.Preferences`). `--browser`
picks the mobile browser (Chrome on Android, Safari on iOS by default). iOS
simulators need `--device`. Anything in `test.capabilities` (for example
`"appium:udid"` or `"appium:platformVersion"`) is added to the session's
capabilities. Mobile Chrome on Android also needs a matching chromedriver:
start Appium with `--allow-insecure uiautomator2:chromedriver_autodownload`.

Locators in a native app:

| Locator | Finds by |
|---|---|
| `accessibility id=Login`, `accessibilityId=Login`, or plain `Login` | accessibility id (Android content-desc, iOS name) |
| `id=com.shop:id/user` | Android resource-id, iOS name |
| `name=Done`, `class=android.widget.Button` | name, class |
| `xpath=//*[@text='OK']` or `//...` | XPath over the app's UI tree |
| `-android uiautomator=new UiSelector().text("OK")` (or `uiautomator=`) | UiAutomator (Android) |
| `-ios predicate string=label == 'OK'` (or `predicate=`) | NSPredicate (iOS) |
| `-ios class chain=**/XCUIElementTypeCell[1]` (or `classChain=`) | class chain (iOS) |

In mobile web, locators work as on the desktop (`id=` and plain words are CSS ids).

Commands for phones (they work on the desktop and mobile web too): `tap` (same as
`click`), `swipeUp`/`swipeDown`/`swipeLeft`/`swipeRight` and `scrollDown`/`scrollUp`
(target: the element to start on, or empty for the middle of the screen; value:
distance in pixels or `N%` of the screen), `back`, and `hideKeyboard` (Appium
only). `executeScript` runs Appium's extension commands with JSON arguments,
e.g. `mobile: swipeGesture {"direction": "up", "percent": 0.5}`.

What runs where:

| | Native app | Mobile web |
|---|---|---|
| `open` | follows a deep link (`myapp://cart`); empty does nothing | opens the URL |
| `click`, `tap`, `type`, `sendKeys`, `check`, `uncheck`, swipes, scrolls, `back`, `hideKeyboard` | yes | yes |
| `assert*`/`verify*`/`store*`/`waitFor*` on elements, text, values, checked, editable | yes | yes |
| `executeScript` | only `mobile: ...` commands | yes |
| `select`, `submit`, `mouseOver`, `setWindowSize`, `runScript`, `executeAsyncScript`, titles, selected values/labels | no (the step fails with a clear error) | yes |
| console errors, failed requests, final URL and title | not collected | collected |

The tests in `crates/cs-core/tests/appium.rs` run against a real emulator:
`CS_APPIUM_URL=http://127.0.0.1:4723 cargo test -p cs-core --test appium -- --ignored --test-threads=1`.

## Sync

Devices sync directly with each other over [iroh](https://iroh.computer) (QUIC,
encrypted end to end, authenticated by device keys). No server stores your data.

- **Pairing**: one device shows a code (`cs sync pair`, or Devices → Show pairing
  code in the app). The other enters it. The code holds the first device's
  address and a one-time token, valid for 10 minutes.
- **What syncs**: goals, tasks, attempts, patterns, episodes and test run results.
  Not synced: LLM call logs, the API key, the device key, screenshots.
- **Conflicts**: data is merged as an Automerge document, field by field. SQLite is
  rebuilt from it after every sync, including the vector search indexes.
- **Revoking** a device (`cs sync revoke`, or Remove in the app) reaches the other
  devices on their next sync; all of them then refuse it. It keeps the data it
  already had.
- **Reachability**: by default devices use public relay and address-lookup servers
  run by n0 (iroh's authors) to find each other across networks; those servers
  only see encrypted traffic and device ids. Set `relay = false` to only use
  direct addresses (same network):

```toml
[sync]
device_name = "Work laptop"
relay = true
```

The desktop app and `cs serve` sync with paired devices every minute while open.

## Phone web app

The phone app also comes as a web app you add to your home screen, on iPhone
(iOS 16.4 or later, for notifications) and Android. It is the same phone UI,
talking to your Mac over the same encrypted link:

- **Pairing**: open the web app, tap Scan the code and scan the code in
  Commonshell → Settings → Phone (or paste it). The web app pairs as a
  session-only device: your Mac trusts it but never syncs its data store with
  it. Remove it on the Mac like any device. On iPhone, add the web app to the
  home screen first and pair from there (Safari and the home screen app keep
  separate storage).
- **Connection**: browsers can't connect directly, so the link always goes
  through iroh's relays (encrypted end to end; the relays see device ids only).
  Waking a sleeping Mac (Wake-on-LAN) isn't possible from a browser.
- **Notifications** arrive while the web app is closed, by web push: your Mac
  encrypts each one for your phone's browser and sends it through the
  browser's push service (Google, Apple, Mozilla or Microsoft), which can't
  read it. Only the Mac the web app is connected to sends them.
- **Hosting**: it's a static site (`apps/desktop/dist-pwa`). Whoever serves it
  serves the code that runs your sessions from the phone, so host it yourself
  or somewhere you trust.

Build it with `npm run pwa:build` in `apps/desktop` (needs the
`wasm32-unknown-unknown` Rust target, `wasm-bindgen-cli` at the version in
`Cargo.lock`, and a clang that targets WebAssembly; the Android NDK's works,
see `scripts/build-cs-web.sh`). `npm run pwa:dev` serves it on
`127.0.0.1:1440` while you work on it, and `scripts/test-pwa.sh` tests it end
to end against a stand-in Mac.

## Data

Everything lives in `~/.commonshell/` (override with `COMMONSHELL_HOME`); on phones,
in the app sandbox. The Mac app counts anonymous usage (how often it opens, learnings recorded and
recalled, research reused, browser tests passed, and panels opened) and sends the counts to
Analite every five minutes. It never counts prompts, code, file, project or session names, or
anything you type. Settings → About lists exactly what is counted; Settings → General turns it
off. The phone web app counts page loads and a few taps the same way, with no cookies. The
Anthropic API key is read from
`ANTHROPIC_API_KEY` or the OS keychain, is never written to disk or logged, and
is never synced. Learning memory keeps its ledger, outbox and settings in
`~/.commonshell/memory/`; only `team` episodes are uploaded, to your team's R2
bucket.

## Development

```
cargo test                                  # unit + end-to-end tests (needs Chrome)
cargo test -p cs-session --test real_claude -- --ignored   # drives the real claude CLI
cargo build --release                       # target/release/cs
cd apps/desktop && npm install && npm run build && npx tauri build
```

**On Linux** (Ubuntu 22.04 or later), install the Tauri libraries first, then
build the same way; `scripts/release-linux.sh` builds the `.deb` and AppImage
for the machine's architecture into `target/release/bundle/{deb,appimage}`
(it uploads nothing):

```
sudo apt-get install libwebkit2gtk-4.1-dev build-essential curl wget file \
  libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev bubblewrap
cargo test -p cs-core -p cs-session -p cs-sync -p cs-remote -p cs-memory -p cs-team -p cs-library -p cs-cli
scripts/release-linux.sh
```

**Live UI while you work on Commonshell in Commonshell.** Build the everyday app
without the embedded UI: `cargo build -p cs-desktop`, then run
`target/debug/cs-desktop`. It loads its UI from this checkout's Vite dev server
on `127.0.0.1:1420`, starting it if it isn't running (and stopping it on quit;
its log is `dev-ui.log` in Commonshell's data folder, `~/.commonshell`). UI edits
then show up at once with no restart, so open sessions keep running. Rust
changes still need a rebuild and a restart. `npx tauri build` builds embed the
UI and never do this.

License: MIT. Dependencies are permissively licensed, except three MPL-2.0 crates
that Tauri itself depends on (`cssparser`, `selectors`, `option-ext`), which are
only in the desktop app.
