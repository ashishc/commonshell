# Spec: Setup card (Settings → Setup)

Files to write (return each COMPLETE file):
1. `apps/desktop/src/setup.ts`: the typed IPC API.
2. `apps/desktop/src/components/SetupCard.tsx`: the card.

No comments or prose before the first import. TypeScript strict; React function components; Tailwind classes only.

The card shows what Commonshell needs on this Mac and whether it's there, so a new user can get set up. It's rendered
first in `SettingsPanel`, as `<SetupCard claudePath={form.claude_path} />`.

## 1. `apps/desktop/src/setup.ts`

Exactly this content (add nothing else):

```ts
// What Commonshell needs on this Mac (desktop only). Mirrors
// apps/desktop/src-tauri/src/setup.rs; keep in sync.

import { sessionsAvailable } from "./sessions";

export const setupAvailable = sessionsAvailable;

export interface SetupStatus {
  macos: { version: string; supported: boolean; minimum: number };
  claude: { found: boolean; path?: string; version?: string | null; installer: string };
  chrome: { found: boolean; path?: string | null };
  docker: { found: boolean; path?: string; running: boolean };
  memory_graph: { up: boolean; url?: string };
  cs: { launcher: string; bundled: boolean; on_path: boolean };
}

async function invoke<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args);
}

export const setup = {
  status: (claudePath: string | null) => invoke<SetupStatus>("setup_status", { claudePath }),
  /** Runs Anthropic's Claude Code installer; resolves with its last lines of output. */
  installClaude: () => invoke<string>("setup_install_claude"),
  /** Links ~/.local/bin/cs to the cs launcher inside the app. */
  linkPf: () => invoke<{ link: string; dir_on_path: boolean }>("setup_link_cs"),
};

export async function openUrl(url: string): Promise<void> {
  const { openUrl } = await import("@tauri-apps/plugin-opener");
  await openUrl(url);
}
```

## 2. `apps/desktop/src/components/SetupCard.tsx`

### Imports (exactly)
```ts
import { CircleAlert, CircleCheck, CircleMinus, RefreshCw } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { openUrl, setup, setupAvailable, type SetupStatus } from "../setup";
import { Card, Row } from "./SettingsPanel";
```
(`Card({title, children})` and `Row({label, hint?, htmlFor?, children})` exist; see the context file.)

### Component
`export function SetupCard(props: { claudePath: string | null }): React.JSX.Element | null`

If `setupAvailable` is false, return `null`.

State:
- `status: SetupStatus | null`, loaded with `setup.status(props.claudePath)` on mount, and again when `props.claudePath` changes.
- `loading: boolean`, true while a status load runs.
- `busy: "claude" | "cs" | null`, the action running.
- `message: string | null`, the result of the last action.
- `error: string | null`.

`reload` is a `useCallback` that sets `loading`, clears `error`, calls `setup.status(props.claudePath)`, and stores
the result. On failure it sets `error` to `String(e)`. It always clears `loading`.

Render `<Card title="Setup">` with these rows, in this order. Each row's right side is a
`<div className="flex items-center gap-2">` holding a status badge and, where given, one action button.

Status badge: a `<span>` with `data-testid` `setup-<key>-status`, class
`flex items-center gap-1 text-[12.5px]`, holding an icon (size 14, strokeWidth 1.9) and a short label:
- ok: `CircleCheck`, class `text-ok`
- missing (required): `CircleAlert`, class `text-danger`
- optional, not set up: `CircleMinus`, class `text-dim`

Action buttons have class
`rounded-lg border border-line px-3 py-1 text-[12.5px] font-medium text-fg hover:bg-raised disabled:opacity-40`,
and are disabled while `busy` is not null.

Rows (`key` is used in the test ids):
1. **macOS** (`macos`). Hint: `"Commonshell and Claude Code need macOS {minimum} or later."` Badge: ok,
   `"macOS {version}"` when `supported`; otherwise missing, `"macOS {version}: please update"`. No button.
2. **Claude Code** (`claude`). Hint when found: `status.claude.path`. Hint when missing: `"Commonshell runs Claude
   Code. Install it with Anthropic's installer, then sign in with your own Claude account in a new session."`
   Badge: ok, `version` (or `"Installed"` if version is empty) when found; otherwise missing, `"Not installed"`.
   When missing, button `data-testid="setup-claude-install"`, label `"Install Claude Code"` (or
   `"Installing…"` while `busy === "claude"`). Click: set `busy`, clear `message` and `error`, then call
   `setup.installClaude()`. On success set `message` to `"Claude Code installed. Open a new session to sign in."` + `"\n"`
   + the returned text, then `reload()`. On failure set `error`. Finally clear `busy`.
3. **Google Chrome** (`chrome`). Hint: `"For web tests."` Badge: ok, `"Installed"` when found; otherwise optional,
   `"Not installed"`. When missing, button `data-testid="setup-chrome-get"`, label `"Get Chrome"`, click:
   `void openUrl("https://www.google.com/chrome/")`.
4. **Learning memory** (`memory`). Hint: `"Remembers what worked across sessions. The memory graph runs in Docker; without
   it, learnings are kept locally."` Badge:
   - `memory_graph.up`: ok, `"Running"`.
   - else if `docker.found && docker.running`: optional, `"Starting…"`.
   - else if `docker.found`: optional, `"Docker isn't running"`.
   - else: optional, `"Local only"`.

   When `!docker.found`, button `data-testid="setup-docker-get"`, label `"Get Docker"`, click:
   `void openUrl("https://docs.docker.com/desktop/setup/install/mac-install/")`.
5. **`cs` command** (`cs`). Only rendered when `status.cs.bundled` is true. Hint: `"Use Commonshell from a terminal."`
   Badge: ok, `"On your PATH"` when `on_path`; otherwise optional, `"Not linked"`. When not `on_path`, button
   `data-testid="setup-cs-link"`, label `"Add to PATH"` (or `"Adding…"` while `busy === "cs"`). Click: set `busy`, clear
   `message` and `error`, then call `setup.linkPf()`. On success set `message` to `"Linked " + link` and, if
   `!dir_on_path`, append `". Add ~/.local/bin to your PATH to use it in a terminal."`, then `reload()`. On failure
   set `error`. Finally clear `busy`.

While `status` is null, render a single `<Row label="Checking this Mac…">` with no children (`<span />`) inside the Card.

Footer, the last child of the Card: `<div className="flex items-center justify-end gap-3 px-4 py-3">` containing:
- If `error`: `<p data-testid="setup-error" className="mr-auto text-[12.5px] whitespace-pre-wrap text-danger">{error}</p>`
- Else if `message`: `<p data-testid="setup-message" className="mr-auto text-[12.5px] whitespace-pre-wrap text-dim">{message}</p>`
- A refresh button: `data-testid="setup-refresh"`, `aria-label="Check again"`, class
  `grid size-8 place-items-center rounded-lg text-dim hover:bg-raised hover:text-fg disabled:opacity-40`,
  disabled while `loading` or `busy`. Content: `<RefreshCw size={14} strokeWidth={1.8} className={loading ? "animate-spin" : ""} />`.
  Click: `void reload()`.

Every action is awaited inside an async function called with `void`; no floating promises.
