# Spec: App shell

Write `apps/desktop/src/App.tsx` (default export `App`). The components it uses already exist (see context files).

- Layout: `div` with `flex h-full flex-col bg-zinc-50 dark:bg-zinc-950`.
- Header (`px-4 pt-[max(env(safe-area-inset-top),1rem)] pb-3`): `<h1 className="text-xl font-semibold">Commonshell</h1>`; on the right, when `navigator.onLine` is false, a small pill `<span data-testid="offline">Offline</span>` (listen to `online`/`offline` window events). The app keeps working offline because data is local.
- Main (`flex-1 overflow-y-auto px-4 pb-28`, content wrapped in `mx-auto w-full max-w-xl flex flex-col gap-4`):
  - Tab "today": `<QuickAdd onAdded={bump} />` then `<TodayList refreshKey={refreshKey} />`, where `bump` increments a `refreshKey` state number.
  - Tab "patterns": `<PatternInbox onChanged={loadStatus} />`.
  - Tab "tests": `<TestResults />`.
  - Tab "devices": `<Devices />`.
- Bottom tab bar: `nav` fixed at the bottom (`fixed inset-x-0 bottom-0 border-t` with surface colors and `pb-[env(safe-area-inset-bottom)]`), `role="tablist"`, four equal buttons (`min-h-16 flex-1`), each `role="tab"` with `aria-selected`: Today (`data-testid="tab-today"`), Patterns (`data-testid="tab-patterns"`), Tests (`data-testid="tab-tests"`), Devices (`data-testid="tab-devices"`). The selected tab uses indigo text, others muted. The Patterns tab shows a small red badge `<span data-testid="pending-badge">{n}</span>` when `n = status.pending_patterns > 0`.
- `loadStatus` calls `api.status()` and stores `pending_patterns`; call it on mount and whenever the tab changes. Ignore its errors (keep the previous value).
- The initial tab is "today".
