# SettingsPanel component

Write `src/components/SettingsPanel.tsx` (React 19 + TypeScript strict + Tailwind v4, dark mode via `dark:` classes).
Match the style of `src/components/Devices.tsx`. Use ONLY these imports:

```ts
import { useState } from "react";
import type { Mode, Settings } from "../sessions";
```

## Export
```ts
export function SettingsPanel(props: {
  settings: Settings;
  onSave: (next: Settings) => Promise<void>;
  onClose: () => void;
}): React.JSX.Element
```

## Behaviour
- Local `form` state initialised from `props.settings` (a copy). `saving: boolean`, `error: string | null`.
- Helper `const text = (v: string | null) => v ?? ""` for inputs; on change store `value.trim() === "" ? null : value`.
- Root: `<div data-testid="settings" className="mx-auto flex w-full max-w-xl flex-col gap-6 p-6">`.
- Header row: `<h2 className="text-lg font-semibold">Settings</h2>` and a `Close` button (`data-testid="settings-close"`, calls `onClose`).
- **Session mode** section (`<fieldset>` with `<legend className="font-medium">Session mode</legend>`): two radio cards
  for `terminal` and `chat`, each a `<label>` with classes
  `flex cursor-pointer gap-3 rounded-xl border p-3` plus `border-blue-600 ring-1 ring-blue-600` when selected or
  `border-zinc-300 dark:border-zinc-700` otherwise. Each contains `<input type="radio" name="mode" data-testid="mode-terminal">`
  (or `mode-chat`), then a title and a one-line description:
  - terminal: title `Terminal`, description `The full Claude Code terminal UI in each tab.`
  - chat: title `Chat`, description `A chat view of the same sessions. This is what the phone app will use.`
  Below the radios a muted note `text-sm text-zinc-500`: `Switching restarts every open tab in the new mode. Conversations carry over.`
- **Agent** section with labelled text inputs (label above input, `text-sm font-medium`; inputs
  `w-full rounded-lg border border-zinc-300 bg-white px-3 py-2 dark:border-zinc-700 dark:bg-zinc-900`):
  - `default_cwd`: label `Default folder for new sessions`, placeholder `~ (home)`, `data-testid="default-cwd"`.
  - `model`: label `Model`, placeholder `Claude Code default`, `data-testid="model"`.
  - `permission_mode`: a `<select data-testid="permission-mode">` with options: value `""` label `Ask (terminal) / deny (chat)`,
    `acceptEdits` label `Accept edits`, `plan` label `Plan only`, `bypassPermissions` label `Bypass all permission checks`.
    Empty string maps to `null`. Show a red warning `text-sm text-red-600` when the value is `bypassPermissions`:
    `Claude can run any command without asking.`
  - `claude_path`: label `Path to claude`, placeholder `Found on your PATH`, `data-testid="claude-path"`.
- Footer: error text (red) when set, and a `Save` button (`data-testid="settings-save"`,
  `rounded-xl bg-blue-600 px-4 py-2 font-medium text-white disabled:opacity-40`), disabled while saving.
  On click: `setSaving(true); setError(null); try { await props.onSave(form) } catch (e) { setError(String(e)) } finally { setSaving(false) }`.
- The `Mode` type import must be used (e.g. type the radio options array as `{ value: Mode; title: string; description: string }[]`).

Do not export anything else. No default export.
