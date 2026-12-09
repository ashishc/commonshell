# Settings → Permissions → Tasks from AI agents

**Spec (open-source preparation, 2026-12-03; updated 2026-12-08; 2026-12-09: the daily cap is off by default and a choice):** tasks from a paired AI agent run on an API key unless the person picks their Claude login, are limited per agent to 2 at once (and a daily cap only if the person turns it on), come only from agents the person says they run themselves, and work without per-command prompts: destructive or irreversible steps, spending and changes to shared state (G4–G5) still ask unless Allow everything (Yolo) is selected. Rules: `crates/cs-session/src/tasks.rs`. Tests of the rules: `crates/cs-web/src/tests.rs`.

| Case | Steps | Expected |
|---|---|---|
| AT-1 | Open Settings → Permissions on a fresh install. | "I run every agent I pair myself" is off; the account is "Anthropic API key"; "Limit tasks per day" is off (no daily cap) with 20 shown as the number; 2 at once; the account and limits can't be changed yet. The card says these tasks run without asking for each command, and destructive steps, spending and changes others see still ask unless Allow everything is chosen above. |
| AT-2 | Turn the switch on. | The account and limits can be changed. |
| AT-3 | Pick "My Claude Code login". | The note says tasks count against the plan and Anthropic may restrict it. |
| AT-4 | Look at "Tasks per day" with "Limit tasks per day" off. | The number can't be changed. |
| AT-5 | Turn "Limit tasks per day" on. | The number (20) can be changed. |
| AT-6 | Type 5000 as tasks per day and leave the field. | It becomes 200, the most allowed. |
| AT-7 | Close Settings and open it again. | The choices are kept (limit on, 200), without a Save button. |
| AT-8 | Turn "Limit tasks per day" off, close Settings and open it again. | It is still off and the number 200 is kept, disabled. |
| AT-9 | Open Settings → Permissions on a paired phone. | The card is shown, says to change it on the Mac, and every control is disabled. |
