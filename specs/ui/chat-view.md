# ChatView component

Write `src/components/ChatView.tsx` (React 19 + TypeScript strict + Tailwind v4, dark mode via `dark:` classes).
Match the style of `src/components/Devices.tsx`. Use ONLY the imports listed below. No other npm packages.

```ts
import { useEffect, useRef, useState } from "react";
import { onSessionEvent, sessions, type ChatItem, type SessionInfo } from "../sessions";
```

## Export
```ts
export function ChatView({ session }: { session: SessionInfo }): React.JSX.Element
```

## State and data loading
- `items: ChatItem[]` state, initially `[]`. `error: string | null` state. `draft: string` state.
- Load: `async function load()` calls `sessions.chatLog(session.id)` and sets `items`.
- In ONE `useEffect` keyed on `[session.id]`:
  1. `let alive = true;`
  2. `const off = onSessionEvent((e) => { ... })` where, ONLY if `e.id === session.id` and `alive`:
     - `e.type === "chat_reset"` -> call `load()`.
     - `e.type === "chat"` -> `setItems(prev => e.seq === prev.length ? [...prev, e.item] : e.seq < prev.length ? prev : (void load(), prev))`.
       (append in order; ignore duplicates; if a gap, reload).
  3. Then call `load()` (catch errors into `error`).
  4. Cleanup: `alive = false; off();`
- Use the functional `setItems(prev => ...)` form everywhere so there are no stale closures.

## Layout (full height column)
`<div className="flex h-full min-h-0 flex-col">`
1. Scrollable message list: `<div ref={listRef} data-testid="chat-list" className="flex-1 overflow-y-auto px-4 py-3">` with
   inner `<div className="mx-auto flex max-w-3xl flex-col gap-3">`.
   - Auto-scroll to bottom whenever `items.length` changes: `useEffect(() => { listRef.current?.scrollTo({ top: listRef.current.scrollHeight }); }, [items.length]);`
   - Empty state (no items): centered muted text `Ask Claude anything. It is working in {session.cwd}.`
   - Render each item by `item.kind` (key = index):
     - `user`: right-aligned bubble, `self-end max-w-[85%] rounded-2xl bg-blue-600 px-3 py-2 text-white whitespace-pre-wrap`.
     - `text`: left, `self-start max-w-[85%] whitespace-pre-wrap rounded-2xl bg-zinc-100 px-3 py-2 dark:bg-zinc-800`.
     - `tool_use`: a `<details>` element, `self-start w-full rounded-lg border border-zinc-200 text-sm dark:border-zinc-700`.
       `<summary className="cursor-pointer px-3 py-1.5 font-mono">` showing `⚙ {item.name}` plus a short preview:
       the function `toolPreview(input: unknown): string` returns, if input is an object, the first of the string values of
       keys `command`, `file_path`, `pattern`, `url`, `description` that exists, truncated to 80 chars; else "".
       Body: `<pre className="overflow-x-auto px-3 pb-2 text-xs">{JSON.stringify(item.input, null, 2)}</pre>`.
     - `tool_result`: `<details>` with summary `result` (or `error` in red text if `is_error`), body `<pre>` of
       `item.content` truncated to 4000 chars (append `\n…` when truncated). Same classes as tool_use, summary text-zinc-500.
     - `done`: small centered muted line `text-xs text-zinc-500`: if `is_error` show `Turn failed` in red, else
       `Done` followed by ` · {(duration_ms/1000).toFixed(1)}s` when duration_ms is not null and
       ` · ${cost_usd.toFixed(4)}` when cost_usd is not null. If `denied.length > 0`, render below it an amber note
       `Not allowed in chat mode: {denied.join(", ")}. Change the permission mode in Settings or use terminal mode.`
       with classes `rounded-lg bg-amber-50 px-3 py-2 text-sm text-amber-900 dark:bg-amber-950 dark:text-amber-200`.
     - `notice`: `whitespace-pre-wrap rounded-lg bg-zinc-100 px-3 py-2 font-mono text-xs text-zinc-600 dark:bg-zinc-900 dark:text-zinc-400`.
   - When `session.status === "busy"` show after the items a left-aligned muted `Claude is working…` with `animate-pulse`.
2. Error line when `error` is set: `px-4 text-sm text-red-600`.
3. Composer: `<form>` with classes `border-t border-zinc-200 p-3 dark:border-zinc-800`, inner `mx-auto flex max-w-3xl gap-2`.
   - `<textarea data-testid="chat-input" rows={2}>` bound to `draft`, placeholder `Message Claude`, classes
     `flex-1 resize-none rounded-xl border border-zinc-300 bg-white px-3 py-2 dark:border-zinc-700 dark:bg-zinc-900`.
     Enter (without Shift) submits; Shift+Enter inserts a newline. Ignore Enter while `e.nativeEvent.isComposing`.
   - Submit `<button data-testid="chat-send" type="submit">Send</button>`, classes
     `rounded-xl bg-blue-600 px-4 font-medium text-white disabled:opacity-40`; disabled when `draft.trim() === ""` or
     `session.status !== "ready"`.
   - `async function submit()`: if disabled return; `const text = draft; setDraft(""); setError(null);`
     `try { await sessions.send(session.id, text) } catch (err) { setDraft(text); setError(String(err)); }`.
   - If `session.status === "exited"`, instead of the textarea show a row: muted text `Claude stopped.` and a button
     `data-testid="chat-restart"` labelled `Restart` that calls `sessions.restart(session.id)` (catch into `error`).
   - If `session.status === "starting"` the placeholder is `Starting Claude…`.

Do not export anything else. No default export.
