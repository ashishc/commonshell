# Shared conventions for the Commonshell UI (apps/desktop/src)

- React 19 function components in TypeScript (strict mode, `noUnusedLocals`). Tailwind CSS v4 utility classes only. No other libraries.
- Import the backend client as `import { api } from "../api";` (or `"./api"` from App.tsx) and types from `"../types"`. Do not change api.ts or types.ts.
- Named exports for components (`export function TodayList(...)`). Only App.tsx uses a default export.
- Mobile first: works from 360 px wide up to desktop. Tap targets at least 48 px tall (`min-h-12`). Base text size `text-base`.
- Dark mode is automatic: every color class needs a `dark:` partner. Use: surfaces `bg-white dark:bg-zinc-900`, page `bg-zinc-50 dark:bg-zinc-950`, borders `border-zinc-200 dark:border-zinc-800`, muted text `text-zinc-500 dark:text-zinc-400`, primary `bg-indigo-600 text-white hover:bg-indigo-500`, success green-600, warning amber-500, danger red-600.
- Every async call is wrapped in try/catch. Show failures inline as `<p role="alert" data-testid="error" className="text-red-600 dark:text-red-400">{message}</p>`.
- Add the exact `data-testid` attributes listed in the spec; tests depend on them.
- Use `type` imports for types (`import type { Task } from "../types";`).
- Keep components self-contained; no global state libraries.
