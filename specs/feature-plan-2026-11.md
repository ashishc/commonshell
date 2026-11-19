# Feature plan, November 2026 – January 2027

Status: plan. Built from the market research in
[docs/research/market-research-2026-11.md](../docs/research/market-research-2026-11.md) and the brand
profile in [brand.md](../brand.md).

## Why now

- Meta bought Conductor on November 4, 2026. Conductor Cloud closes this month and its desktop app gets
  updates only until early 2027. Its users (Mac, parallel Claude Code agents) are Commonshell's audience.
- Anthropic now ships the basics of all three jobs for free: auto memory, Remote Control and Dispatch,
  and a desktop app for parallel agents. Commonshell wins only where it is clearly better: learnings that
  are checked, shown with their proof, and kept on the Mac.
- Conductor users expect one git worktree per agent. Commonshell has none today.

## How every item here is done

- **Tested locally against the real case before it ships**, not only a fixture: a real git repo for
  worktrees, real Claude sessions for the eval (with the user's go-ahead, since those cost tokens), real
  Android Chrome for phone changes.
- Phone deploys and site publishes only when the user says "deploy" or "publish". Mac app restarts end
  running sessions, so they wait for the user too.
- Nothing is committed or opened as a PR until the user asks.

## Phase 0 — Trust basics (this week; blocks any launch push)

| # | Change | Why | Done when |
|---|---|---|---|
| 0.1 | **Signed and notarized installer.** `scripts/release-mac.sh` builds the universal app, signs it with the Developer ID, notarizes and staples the app and the disk image, and uploads to `dl.commonshell.com`. | An unsigned download needs "Open Anyway" in System Settings; most people stop there. | `spctl` reports "Notarized Developer ID" for the app and the DMG, a fresh download opens with no warning, and the site's "Allow it once" step is gone. Waiting on: the user's Apple sign-in and the Program License Agreement. |
| 0.2 | **commonshell.com live.** CNAME `@` and `www` to `commonshell.pages.dev`, then publish the brand-updated site. | The site is the proof and the download page. | commonshell.com and www load over HTTPS with the new copy. Waiting on: the DNS records (the user's Cloudflare account). |
| 0.3 | **No "commonshell" where users look.** Serve the phone app at `app.commonshell.com` (a custom domain on the existing Pages project) and point `DEFAULT_PHONE_WEB` and the pairing QR at it. Describe the data folder on the site without naming it. | Brand consistency, and trust at pairing time. | A text search of the site, the phone app and the desktop UI finds no "commonshell" a user can see. Keep for now: bundle ID `dev.commonshell.app`, `~/.commonshell`, the `cs` command, the `commonshell` MCP server name. Renaming those needs a migration, so it's a later item. |
| 0.4 | **One app at login.** The login item started two copies after a reboot; the second took over `live.sock` and quit, so the Microbrowser couldn't open. Add a single-instance guard (Tauri's single-instance plugin, or a lock file under the data folder) and have the second copy hand off to the first. | After every reboot, browser tests and the shared browser silently break. | Launching the app twice leaves one process with a working `live.sock`; `cs test --shared-browser` opens the browser after a reboot. Test: start two copies in a throwaway `COMMONSHELL_HOME`. |

## Phase 1 — Win Conductor users (now through early 2027)

### 1.1 One git worktree per session (optional)

**What.** "New session in its own worktree" in the **+** menu, and a checkbox in the new-session dialog.
Commonshell runs `git worktree add` on a new branch `cs/<short-title>` from the current branch, opens the
session there, and shows the branch on the tab.

**Design.**
- `SessionInfo` gains `worktree: Option<Worktree>` with `repo`, `path`, `branch` and `base`; it's
  persisted in `sessions.json` so tabs come back after a restart.
- Worktrees live under `~/.commonshell/worktrees/<repo-name>/<session-id>`, outside the repo, so they never
  show up in the user's `git status`.
- **Closing a session** keeps the worktree by default. Removing it deletes uncommitted work, so Commonshell
  only removes a clean worktree on its own, and asks once when there are uncommitted changes.
- The Files panel shows the session's changes against `base`. "Merge into <base>" and "Open a PR" come
  after 1.1 ships; until then the branch is there for the user's own git workflow.
- Grading already recognises `git worktree` commands (`crates/cs-session/src/grade.rs`); worktree paths
  must count as inside the project for the sandbox and permission grading.

**Files.** `crates/cs-session/src/lib.rs` (create, close, persist), a new `crates/cs-session/src/worktree.rs`,
`apps/desktop/src/components/TitleBar.tsx` (the + menu), `SessionsPanel.tsx` (branch on each row),
`FilesPanel.tsx` (diff against base), and the phone's new-session sheet.

**Done when** (tested on a real repo in a temp folder):
- Two sessions on the same repo edit the same file on their own branches with no conflict between them.
- Closing a clean session removes its worktree; closing one with changes asks first and keeps the work if
  the user says no.
- Tabs and their worktrees come back after an app restart.
- The sandbox lets the agent write inside its worktree, and still refuses writes elsewhere.

**Effort.** Medium (about a week). **Risk.** Large repos make `worktree add` slow; show progress, and allow
`--no-checkout` with a sparse checkout later if needed.

### 1.2 Open the worktrees you already have

**What.** "Open worktrees…" picks a repo, runs `git worktree list`, and opens a tab for each worktree the
user chooses. Conductor's workspaces are git worktrees, so this brings them over without depending on
Conductor's own data format.

**Done when** a repo with three existing worktrees opens as three tabs, each in the right folder and branch.

**Effort.** Small.

### 1.3 "Moving from Conductor?" page and guide

**What.** A page on commonshell.com: what carries over (repos, worktrees, Claude Code), what's different
(learnings that are checked, the phone app, everything local), and three steps to switch. Plus a short
guide in the README. Uses the brand voice; no claims without proof.

**Channels.** Hacker News, r/ClaudeAI, awesome-claude-code lists, X. Posting is outward-facing, so each
post waits for the user's go-ahead.

**Done when** the page is written and checked locally at desktop and phone widths; it's published with the
next site publish. **Effort.** Small.

## Phase 2 — Prove checked learning (December – January)

### 2.1 Head-to-head eval against Claude's auto memory

**What.** A repeatable benchmark: the same task set run twice on fresh copies of real projects, once with
Claude Code and its built-in auto memory, once in a Commonshell agent session. It measures:
repeated failures (the same failing command run again across sessions), repeated web lookups, turns to a
passing test, and tokens.

**Design.** Builds on what exists: the token report in `crates/cs-memory/src/tokens.rs`, the research-reuse
end-to-end test pattern (throwaway `COMMONSHELL_HOME`, real `claude -p`), and `specs/metrics.md`. Each run
uses its own data folder and its own copy of the project. Results go to a research note on the site,
including results that show no gain.

**Done when** two task sets have run end to end and the note states the numbers with the method. Live
Claude runs cost tokens and time, so each batch waits for the user's go-ahead.

**Effort.** Medium. **Risk.** If Commonshell doesn't beat auto memory clearly, change the message before the
launch push, not after.

### 2.2 Show the proof in the product

**What.** Every recalled learning shows why it's trusted: its trust level (L0–L3 from
`crates/cs-memory/src/trust.rs`), how many times it was used, and how many of those were followed by a
passing test or build. In chat it's a small badge on the recall notice; in the Memory tab it's a column
and a filter ("proven only").

**Done when** a learning used three times, with two passing builds after it, shows "L2 · used 3 · 2 passed"
in chat and in the Memory tab, from the real ledger.

**Effort.** Small to medium; the data already exists (`episode_uses`, trust levels).

### 2.3 Work with Claude's auto memory, not against it

**What.** Claude Code keeps its own notes in `~/.claude/projects/<project>/memory/MEMORY.md`. In Commonshell
agent sessions, both memories would be loaded, which wastes context and can disagree.
- Import: "Bring in Claude's notes" reads MEMORY.md and its topic files, and adds each note as an
  unproven learning (L1), so Commonshell's grading decides what's kept.
- No double loading: Commonshell agent sessions turn auto memory off for that session only, through the
  settings file Commonshell already writes for agent sessions (`claude_settings` in
  `crates/cs-memory/src/stack.rs`). The user's own settings are untouched.

**Done when** a project with an existing MEMORY.md imports its notes as L1 learnings, an agent session
starts with auto memory off and Commonshell recall on, and a plain Claude tab still uses auto memory.

**Effort.** Small to medium.

## Phase 3 — Business model (validate before building)

### 3.1 Free core, paid team learning (hypothesis)

The research shows competitors at a free tier plus roughly $10–50 a month, with conflicting figures.
Commonshell's strongest paid candidate is team learning (peer-to-peer team memory, `crates/cs-team`).

**Before any code:**
- Interview 5–10 Conductor users: what they'd pay for, and what would make them switch.
- A pricing section on the site with a "Notify me" for Teams, to measure interest (publish waits for the
  user).

**Only if that shows demand:** an offline-friendly licence check for team features. No billing work before
the evidence.

## Phase 4 — The phone as a supporting pillar

| # | Change | Status |
|---|---|---|
| 4.1 | Detect fields inside cross-origin frames (Apple-style sign-in) so "Tap to type" appears on its own. | Built and tested on real Chrome (`crates/cs-core/src/webtest/browse.rs`); runs after the next Mac app restart. |
| 4.2 | A labelled **Keyboard** button under the Microbrowser page. | Deployed; tested in real Android Chrome. |
| 4.3 | Reload the phone app when a new version is out, on return from the background (compare the page's script hash on `visibilitychange`). Android resumes the old page from recents. | To do. Test in the Android emulator: deploy, resume, check the new version loads. Small. |
| 4.4 | Lead with what Remote Control can't do: start new sessions and schedules from the phone. | Copy on the site and in the phone app's empty states. Small. |

## Added: Projects (2026-11-15)

A **Projects** section on the desktop (title bar) and the phone (tab bar) to track each project's tasks.
It's built on the existing goals and tasks (`crates/cs-core/src/store.rs`), the same ones agents use through
`create_goal`, `get_next_task` and `complete_task`, so their progress shows up too.

- Projects list with progress; open a project to see its tasks grouped by status; add tasks, tick them off,
  change status, plan the tasks with the agent, mark the project done, archive or reopen it.
- New core calls: `add_task`, `set_goal_status`, and `goals` with `include_archived`
  (`crates/cs-core/src/api.rs`). Phones reach them through the `projects` command (`crates/cs-remote`),
  limited to `PHONE_PROJECTS` in the desktop.
- Tested: core API tests, the real API through `cs serve` on a throwaway data folder, and
  `tests/commonshell/projects.side` (desktop, and phone at 360px with 150% text).
- Live only after the Mac app restarts (backend) and a phone deploy.

## Status (2026-11-16)

- **0.4 One app at login — built and tested.** The app takes a lock on `app.lock` in the data folder
  (`apps/desktop/src-tauri/src/instance.rs`). A second copy asks the first to show its window over the live
  socket and quits; started with `--background` it just quits. Tested with two real app processes on one
  throwaway data folder: the second quits and the first's live socket keeps answering.
- **1.1 One git worktree per session — built and tested (desktop).** New menu → "New session in its own
  worktree". Worktrees live in `~/.commonshell/worktrees/<repo>/<id>` (not under `~/.commonshell`, which the
  sandbox protects), on branch `cs/<id>` from the repo's current branch. Closing removes a clean worktree and
  keeps the branch; one with uncommitted or untracked work is kept. Reopening brings a removed worktree back
  at the same folder so the conversation resumes. Tested: `crates/cs-session/src/worktree.rs` tests and a
  manager test on real git repos, and `scripts/test-worktree-ui.sh` (the real UI through the test bridge).
  Still to do: the phone's new-session sheet, the Files panel diff against the base, and 1.2.
- Both need the Mac app restarted to go live.

## Order and rough dates

1. **This week:** Phase 0 (0.1 and 0.2 depend on the user's Apple and Cloudflare accounts; 0.3 and 0.4
   can start now).
2. **By mid-December:** 1.1 worktrees, 1.2 open existing worktrees, 1.3 the Conductor page.
3. **December – January:** 2.2 proof in the product and 2.3 auto memory first (no live runs needed), then
   2.1 the eval once the user approves the token spend.
4. **January:** 3.1 interviews and the pricing test; build only on evidence.
5. **Alongside:** 4.3 and 4.4.

## Not doing (and why)

- **A cloud runner.** Conductor Cloud just shut down; Anthropic and Omnara have cloud options. Commonshell's
  edge is local.
- **Renaming the bundle ID, data folder or MCP server now.** Each needs a migration for existing installs;
  revisit after the name is final ("Commonshell" is "for now").
- **Competing on phone control alone.** Happy is free and Remote Control is built in.
