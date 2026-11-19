# Spec: ▶ Commonshell agent button in the title bar

File to write: `apps/desktop/src/components/TitleBar.tsx` (return the COMPLETE file).

The title bar currently has, right after the tab list, a **+** button
(`testid="session-new"`) and a folder button (`testid="session-new-folder"`,
`FolderOpen` icon) that opens `FolderPrompt`. Replace the folder button with a
**play button** that starts a Commonshell agent session (Claude with learning
memory). Remove the folder feature from this component entirely.

## Changes, exactly

1. Imports: `import { History, MonitorSmartphone, Play, Plus, Settings, Sparkles, X } from "lucide-react";`
   (remove `FolderOpen`). Keep `import { useRef, useState } from "react";` — `useEffect` is no
   longer needed, remove it.
2. Props: add `onAgent: () => void;` right after `onNew: (cwd?: string) => void;`. Keep `onNew` as is.
3. Remove the `askFolder` state, the `FolderPrompt` component and its usage.
4. In the `<div className="relative flex shrink-0 items-center">` after the + button, put:
   ```tsx
   <ToolbarButton
     testid="agent-start"
     label="Start Commonshell agent"
     hint="Claude with learning memory"
     onClick={props.onAgent}
     icon={<Play size={14} strokeWidth={2} className="fill-current" />}
   />
   ```
5. Tabs of agent sessions (`s.agent === true`) show a small marker right after the status dot:
   `<Sparkles size={11} strokeWidth={2} className="shrink-0 text-accent" aria-label="Commonshell agent" />`
   rendered only when `s.agent` is true. Also append ` · Commonshell agent` to the tab's
   `title` attribute when `s.agent` is true (before the status text is fine:
   ``title={`${prettyPath(s.cwd)}${s.agent ? " · Commonshell agent" : ""} · ${STATUS_LABEL[s.status]}${...}`}``).
6. Everything else (STATUS_DOT, STATUS_LABEL, ToolbarButton, RenameInput, the header layout,
   classes, test ids) stays byte-for-byte the same.

`SessionInfo` (in `../sessions`) has a new field `agent: boolean`.

## Check
`npx tsc --noEmit` in apps/desktop must pass. No comments or prose before the first import.
