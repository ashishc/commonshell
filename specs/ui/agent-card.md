# Spec: Agent features card (Settings → Agent)

File to write (return the COMPLETE file): `apps/desktop/src/components/AgentCard.tsx`.

No comments or prose before the first import. TypeScript strict; React function components; Tailwind classes only.

The card lists what Commonshell agent sessions do (recall, write-back, memory graph, tools…) with an on/off switch for
each, so the user picks them at run time. It's rendered in `SettingsPanel` right after the Setup card, as `<AgentCard />`.

## Imports (exactly)
```ts
import { useCallback, useEffect, useState } from "react";
import { agent, agentAvailable, type AgentFeatures } from "../agent";
import { Card, Row } from "./SettingsPanel";
```
(`Card({title, children})` and `Row({label, hint?, htmlFor?, children})` exist; see the context file. `agent.ts` is in
the context files.)

## Component
`export function AgentCard(): React.JSX.Element | null` returns `agentAvailable ? <Agent /> : null`.
All hooks live in the inner `function Agent(): React.JSX.Element` (never call hooks after an early return).

State in `Agent`:
- `data: AgentFeatures | null`, loaded with `agent.features()` on mount.
- `busy: string | null`, the name of the feature being changed.
- `error: string | null`.

`load` is a `useCallback` (no deps) async function: clear `error`, `setData(await agent.features())`; on failure
`setError(String(e))`. The mount effect calls `void load()`.

`toggle(name: string, on: boolean)` is async: `setBusy(name)`, clear `error`, `setData(await agent.setFeature(name, on))`;
on failure `setError(String(e))`; finally `setBusy(null)`.

Render `<Card title="Agent">`:
- While `data` is null and there is no error: `<Row label="Loading…"><span /></Row>`.
- For each feature `f` in `data.features` (in order), a `<Row>` with `label` = `LABELS[f.name] ?? f.name`,
  `hint` = `f.description`, plus `" Set by " + f.key + " in Commonshell's environment."` appended (after a space) when
  `data.overridden.includes(f.key)`, and `htmlFor` = `` `agent-${f.name}` ``. Child: a switch button, exactly like this
  (copy the classes):
  ```tsx
  <button
    id={`agent-${f.name}`}
    type="button"
    role="switch"
    aria-checked={f.on}
    data-testid={`agent-${f.name}`}
    disabled={busy !== null}
    onClick={() => void toggle(f.name, !f.on)}
    className={`relative h-[22px] w-[38px] shrink-0 rounded-full transition-colors disabled:opacity-40 ${f.on ? "bg-ok" : "bg-line-strong"}`}
  >
    <span className={`absolute top-[3px] left-[3px] size-4 rounded-full bg-white shadow transition-transform ${f.on ? "translate-x-4" : ""}`} />
  </button>
  ```
- Footer, the last child of the Card: `<div className="px-4 py-3">` containing either
  `<p data-testid="agent-error" className="text-[12.5px] whitespace-pre-wrap text-danger">{error}</p>` when `error`,
  or else `<p data-testid="agent-note" className="text-[12.5px] text-dim">Recall, write-back and tool calls follow these switches at once; new sessions also get only the tools that are on.</p>`.

`LABELS` is a module-level `const LABELS: Record<string, string>`:
```ts
{
  recall: "Recall at session start",
  prompt_recall: "Recall for the first prompt",
  writeback: "Write-back at session end",
  memory_graph: "Memory graph",
  memory_tools: "Memory tools",
  library: "Team library",
  goals: "Goals and tasks",
  web_tests: "Web tests",
}
```

No floating promises: every async call is awaited inside an async function called with `void`.
