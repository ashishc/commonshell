# Spec: PatternInbox

Write `apps/desktop/src/components/PatternInbox.tsx`.

```tsx
export function PatternInbox(props: { onChanged?: () => void }): React.JSX.Element
```

Reviews what the agent learned.

- On mount load pending patterns (`api.patterns(["pending"])`) and approved ones (`api.patterns(["approved"])`).
- Section 1, heading `<h2>` "Pattern inbox" with the pending count in a muted span.
  - Each pending pattern is a card `<article data-testid="pattern-card" data-pattern-id={p.id}>` (surface colors, `rounded-xl p-4 border`):
    - `<p data-testid="pattern-trigger">` "When {p.trigger}" (font-medium), `<p data-testid="pattern-guidance">` {p.guidance}.
    - A muted line: a scope badge `{p.scope}: {p.scope_value}` when scope is not "global", then `{Math.round(p.confidence * 100)}% confidence`, then "learned" or "yours" from `p.origin`.
    - Buttons in a row (each `min-h-12 flex-1 rounded-lg`): Approve (`data-testid="pattern-approve"`, green), Edit (`data-testid="pattern-edit"`, neutral), Reject (`data-testid="pattern-reject"`, red outline).
    - Approve/Reject: `await api.patternAction(p.id, "approve" | "reject")`, then reload both lists and call `props.onChanged?.()`.
    - Edit replaces the card body with a form: `textarea data-testid="edit-trigger"` (initial `p.trigger`), `textarea data-testid="edit-guidance"` (initial `p.guidance`), buttons Save (`data-testid="edit-save"`, primary) and Cancel (`data-testid="edit-cancel"`). Save calls `api.editPattern(p.id, { trigger, guidance })` (editing approves it), then reloads and calls `onChanged`.
  - No pending patterns: `<p data-testid="inbox-empty">No new patterns to review.</p>` (muted).
- Section 2, heading "Approved" with count. Each approved pattern is `<li data-testid="approved-pattern" data-pattern-id={p.id}>` showing "When trigger: guidance" and a small Delete button (`data-testid="pattern-delete"`, `aria-label="Delete pattern"`) that calls `api.patternAction(p.id, "delete")` then reloads.
- Errors per the conventions.
