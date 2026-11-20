# New menu: pick what the New button opens

**Spec (user request, 2026-11-20):** "In the new agents dropdown allow users to select the default agent to open when new button is pressed."

- **S1:** The New menu (the ▾ next to New) ends with "New and ⌘T open", a choice of Commonshell agent, Shell, or an installed agent (Kiro, Codex, …). Claude Code isn't listed apart: Commonshell agent is Claude.
- **S2:** By default it's Commonshell agent, as before.
- **S3:** Once a choice is picked, New (and ⌘T, the welcome page, opening a folder) opens it, and New's tooltip says what it opens.
- **S4:** The choice is kept across restarts (per Mac).
- **S5:** Picking an item in the menu still opens that one, once, whatever the default.
- **S6:** Agents that aren't installed can't be picked.

Fixture: `npx vite` in apps/desktop (port 1420), `/tests/harness/knowledge.html?show=titlebar` (1100x700). Its agents: Claude Code, Kiro (installed), Codex (not installed). What the bar opened is in `window.__opened` (`new:agent`, `new:shell`, `new:kiro`, …).

| Case | Spec | Steps | Expected |
|---|---|---|---|
| ND-1 | S2 | Clear `cs.new.default` from localStorage, open the page, click New. | `__opened` ends with `new:agent`; New's tooltip is "New Commonshell agent (⌘T)". |
| ND-2 | S1, S6 | Open the ▾ menu. | `new-default` reads Commonshell agent; its options are Commonshell agent, Shell, Kiro (no Claude Code, no Codex). |
| ND-3 | S3 | Pick Kiro in `new-default`, close the menu, click New. | `__opened` ends with `new:kiro`; the tooltip is "New Kiro session (⌘T)". |
| ND-4 | S4 | Reload the page, click New. | `__opened` is `new:kiro` again; `cs.new.default` is `engine:kiro`. |
| ND-5 | S5 | Open the menu, click Commonshell agent. | `__opened` ends with `new:agent`; the default is still Kiro. |
| ND-6 | S3 | Pick Shell, click New. | `__opened` ends with `new:shell`. |
