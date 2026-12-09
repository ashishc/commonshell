# Settings → Permissions → Tasks from AI agents

**Spec (open-source preparation, 2026-12-03; updated 2026-12-08):** tasks from a paired AI agent run on an API key unless the person picks their Claude login, are capped per agent, come only from agents the person says they run themselves, and work without per-command prompts: destructive or irreversible steps, spending and changes to shared state (G4–G5) still ask unless Allow everything (Yolo) is selected. Rules: `crates/cs-session/src/tasks.rs`. Tests of the rules: `crates/cs-web/src/tests.rs`.

| Case | Steps | Expected |
|---|---|---|
| AT-1 | Open Settings → Permissions on a fresh install. | "I run every agent I pair myself" is off; the account is "Anthropic API key"; 20 tasks per day, 2 at once; the account and limits can't be changed yet. The card says these tasks run without asking for each command, and destructive steps, spending and changes others see still ask unless Allow everything is chosen above. |
| AT-2 | Turn the switch on. | The account and limits can be changed. |
| AT-3 | Pick "My Claude Code login". | The note says tasks count against the plan and Anthropic may restrict it. |
| AT-4 | Type 5000 as tasks per day and leave the field. | It becomes 200, the most allowed. |
| AT-5 | Close Settings and open it again. | The choices are kept, without a Save button. |
| AT-6 | Open Settings → Permissions on a paired phone. | The card is shown, says to change it on the Mac, and every control is disabled. |
