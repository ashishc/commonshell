# Spec: Team panel (Settings → Team, Members, Team library)

File to write: `apps/desktop/src/components/TeamPanel.tsx` (return the COMPLETE file).
No comments or prose before the first import. TypeScript strict; React function components; Tailwind classes only.

It is rendered at the bottom of `SettingsPanel` as `<TeamPanel />` (no props).

## Imports (exactly)
```ts
import { Check, Copy, FolderPlus, RefreshCw, Search, Trash2, UserPlus } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { library, team, teamAvailable, type Collection, type Hit, type Member, type TeamSettings } from "../team";
import { Card, Row, inputClass } from "./SettingsPanel";
```
(`Card({title, children})`, `Row({label, hint?, htmlFor?, children})` and `inputClass` exist; see the context file.)

## Behaviour

If `teamAvailable` is false, render `null`.

Top-level component `export function TeamPanel(): React.JSX.Element | null` renders a fragment with three sections in this order, inside `<div className="flex flex-col gap-7">`:

### 1. `<Card title="Team">` — settings form
State: `settings: TeamSettings | null` loaded with `team.get()` on mount; `form: Record<string,string>` with keys
`PF_TEAM_ID, PF_USER_ID, PF_MEMORY_WORKER_URL, LLM_PROVIDER, LLM_MODEL, PF_MEMORY_TOKEN, LLM_API_KEY`.
Plain keys start from the loaded values; the two secret keys always start as `""`.
Rows (input `id` / `data-testid` in brackets; all inputs use `className={inputClass}`, `font-mono` added for URL/token/key):
- "Team ID" hint "Same for everyone in the team." [`team-id`]
- "Your ID" hint "How your learnings and uploads are signed." [`team-user`]
- "Worker URL" hint "From your team admin." placeholder `https://….workers.dev` [`team-worker`]
- "Member token" hint shows `"Saved. Leave blank to keep it."` when `settings.PF_MEMORY_TOKEN.set`, else `"From your team admin."`; `type="password"` placeholder `"••••••••"` when set [`team-token`]
- "LLM provider" a `<select>` [`team-llm-provider`] with options anthropic, openai, groq, gemini, azure_openai
- "LLM model" placeholder `claude-haiku-5-5` [`team-llm-model`]
- "LLM API key" same pattern as the token (password, saved hint) [`team-llm-key`]
Below the rows (still inside the Card) a footer `<div className="flex items-center justify-end gap-3 px-4 py-3">` with:
an error `<p data-testid="team-error" className="mr-auto text-[12.5px] text-danger">` when set, a status text
`"Saved"` (`text-[12px] text-dim`) for 2 seconds after a successful save, and a Save button
[`team-save`] (classes: `rounded-lg bg-ink px-4 py-1.5 text-[13px] font-medium text-ink-fg hover:opacity-90 disabled:opacity-40`), label "Saving…" while saving.
Save calls `team.set(form)`; on success set `settings` from the result, clear the two secret fields, then reload the
members section (call its reload). Errors: `String(e)`.

### 2. `<Card title="Members">`
Loaded with `team.whoami()` and `team.members()` on mount and after a save; if either throws, show one row with
`<p className="px-4 py-3 text-[12.5px] text-dim">` containing "Connect to your team's Worker to see members." and nothing else.
Otherwise one row per member: `<div data-testid={`member-${m.user}`} className="flex items-center justify-between px-4 py-2.5">`
with the user id (`text-[13px] font-medium`), the role as a small badge (`rounded bg-raised px-1.5 py-0.5 text-[11px] text-dim`),
" (you)" after the id when it equals whoami's user, and — only if whoami.role is "admin" and it is not you — a remove button
[`member-remove-${m.user}`] with `<Trash2 size={14} />`, `aria-label={`Remove ${m.user}`}`, that asks `window.confirm(`Remove ${m.user}? Their token stops working.`)` then calls `team.removeMember` and reloads.
If whoami.role is "admin", a last row with an add form: input [`member-new`] placeholder "new member id", a checkbox
[`member-new-admin`] labelled "Admin", and a button [`member-add`] with `<UserPlus size={14} />` "Add".
After `team.addMember(user, admin)` show a box [`member-token`] (`m-3 rounded-lg border border-line bg-canvas p-3`)
with text "Token for {user} — shown once. Send it to them privately:" and the token in `<code className="break-all font-mono text-[12px]">`,
plus a copy button [`member-token-copy`] using `navigator.clipboard.writeText(token)` that shows `<Check />` for 2 s after copying
(otherwise `<Copy />`). Clear the input, reload the list. Errors shown in a `text-danger` paragraph in that row.

### 3. `<Card title="Team library">`
State: `collections: Collection[]`, `chunks: number` from `library.list()` on mount.
- Header row: text "{collections.length} collections · {chunks} searchable chunks" (`text-[12.5px] text-dim`), and a
  "Sync" button [`library-sync`] with `<RefreshCw size={14} />` (spins with `animate-spin` while running) calling `library.sync()` then reload;
  after it, show "Synced" or the error.
- Add row: input [`library-path`] placeholder `~/code/my-project` (font-mono), input [`library-id`] placeholder "id (optional)" (`w-40`),
  button [`library-add`] with `<FolderPlus size={14} />` "Add" disabled while adding or when the path is blank; label "Indexing…" while adding.
  On success show "Added {added.collection}: {added.files} files" and, if `added.skipped.length`, " ({n} skipped)"; clear inputs; reload.
- Search row: input [`library-search`] placeholder "Search the team library", `<Search size={14} />` icon at its left,
  Enter runs `library.search(query, 8)`; results list below [`library-hit-${i}`]: "{collection}/{path}" (`font-mono text-[12.5px]`)
  plus `:{start_line}-{end_line}` when start_line > 0, and the first 3 lines of the snippet in
  `<pre className="mt-1 max-h-20 overflow-hidden whitespace-pre-wrap text-[11.5px] text-dim">`.
- One row per collection [`collection-${c.id}`]: title (`text-[13px] font-medium`) and id (`font-mono text-[11.5px] text-subtle`),
  a line "{files} files · {size} · by {author}" where size formats bytes as KB/MB with one decimal, and
  " · not uploaded yet" (`text-accent`) when `c.pending`; a remove button [`collection-remove-${c.id}`] (`<Trash2 size={14} />`,
  confirm "Remove {title} from the team library?") calling `library.remove(c.id)` then reload.

Every async action catches errors and shows them; never leave a spinner on after an error. No `useEffect` with missing
dependencies: wrap loaders in `useCallback`. Split into small components in the same file: `TeamSettingsCard`, `MembersCard`,
`LibraryCard`; `TeamPanel` owns a `reloadKey` number that `TeamSettingsCard` bumps after save and `MembersCard` uses as a dependency.

## Check
`npx tsc --noEmit` in apps/desktop must pass.
