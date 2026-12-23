# Custom agents in the New menu

Specs:
- **S1:** The New menu (the ▾ next to New) has a "Custom agents" section that lists the agents the person made, each as a row that opens it.
- **S2:** "New custom agent…" opens a form that asks only for a name, the CLI (Claude Code or Kiro) and the start prompt. Save is off until all three are filled in.
- **S3:** Save adds the agent to Settings (`custom_agents`) and lists it. Clicking its row opens a tab running that agent on its CLI, with the start prompt as its instructions.
- **S4:** Each row has a delete button that removes it from Settings.
- **S5:** "Other agents" still lists Claude Code and Kiro, the CLIs a custom agent can run on.
- **S6:** The phone's New session sheet lists the custom agents (name and CLI); tapping one starts it on the Mac (`create_custom`).

Fixture: `npx vite --host 127.0.0.1 --port 1437` in apps/desktop, `/tests/harness/knowledge.html?show=titlebar` (1100x700). What the bar opened is in `window.__opened` (`new:custom:<id>`); the saved custom agents are in `window.__customAgents`. It starts with one custom agent, "Reviewer" (Claude Code, id `rev`).

| # | Spec | Steps | Expected |
|---|---|---|---|
| CA-1 | S1 | Open the ▾ menu. | `custom-agents` section shows; `custom-agent-rev` reads "Reviewer" and "Claude Code". |
| CA-2 | S3 | Click `custom-agent-rev`. | The menu closes; `window.__opened` ends with `new:custom:rev`. |
| CA-3 | S2 | Open the menu, click `custom-agent-add`. | The form shows `custom-agent-name`, `custom-agent-cli` (options Claude Code, Kiro) and `custom-agent-prompt`; `custom-agent-save` is disabled. |
| CA-4 | S2, S3 | Type "Kiro tester" as the name, pick Kiro, type "Write tests first." as the prompt, click Save. | Save turns on once all three are filled in. After Save, `window.__customAgents` has 2 entries; the new one has cli `kiro` and prompt "Write tests first."; a row reading "Kiro tester" with "Kiro" is listed. |
| CA-5 | S4 | Click the delete button on Kiro tester's row (`custom-agent-delete-<id>`). | Its row is gone; `window.__customAgents` has 1 entry. |
| CA-6 | S5 | Look at "Other agents". | `engine-claude` and `engine-kiro` are there. |
| CA-7 | S6 | Phone harness `/tests/harness/phone.html` at 390x844: tap New session (+), then tap `phone-new-custom-rev`. | The row reads "Reviewer" and "Claude Code"; the last call in `window.fake.createCalls` is `create_custom` with agent `rev`. |

Backend (Rust, `cargo test -p cs-session custom_agent`): a custom Claude agent's tab is named after it, starts with `--append-system-prompt` holding its prompt, and keeps the prompt after a restart; an unknown id or a CLI other than Claude Code or Kiro is refused.
