# New menu: start one of your agents, and make any one the default

**Spec (user request, 2026-11-20):** "Also on the new button agent if end user has any agents install show it in the dropdown to select that agent also allow user to set that agent as default."

- **S1:** The New menu (the ▾ next to New) lists the Claude Code agents on this Mac (`~/.claude/agents`, and those of installed plugins) under "Your agents", after Commonshell agent. A plugin's agent shows its plugin. With none, the section isn't shown.
- **S2:** Clicking one opens a new Commonshell agent tab that runs that agent (`claude --agent <name>`), once. It keeps that agent when reopened or after a restart.
- **S3:** Every startable row (Commonshell agent, each of your agents, each installed other agent) has a star, "Make default". The star of what New opens now is filled (`aria-pressed=true`); the others are empty.
- **S4:** Starring one of your agents makes New (and ⌘T) open a Commonshell agent tab running it, and sets it as Settings → Claude → Default agent. New's tooltip names it.
- **S5:** Starring Commonshell agent makes New open a plain Commonshell agent (no default agent). Starring an other agent (Kiro) makes New open it, as picking it in "New and ⌘T open" does.
- **S6:** Clicking the star doesn't start anything, and the menu stays open.

Fixture: `npx vite` in apps/desktop (port 1420), `/tests/harness/knowledge.html?show=titlebar` (1100x700). Its agents: code-reviewer, frontend-dev (yours), qa:tester (plugin qa); other agents Kiro (installed), Codex (not installed). What the bar opened is in `window.__opened` (`new:agent`, `new:agent:<name>`, `new:kiro`); the saved default agent is in `window.__defaultAgent`.

| Case | Spec | Steps | Expected |
|---|---|---|---|
| NA-1 | S1 | Clear `cs.new.default`, open the page, open the ▾ menu. | "Your agents" lists code-reviewer, frontend-dev and qa:tester (with "qa"), after Commonshell agent. |
| NA-2 | S3 | Look at the stars. | Commonshell agent's star (`default-star-agent`) is pressed; code-reviewer's, Kiro's are not. Codex (not installed) has no star. |
| NA-3 | S2 | Click code-reviewer. | The menu closes; `__opened` ends with `new:agent:code-reviewer`. |
| NA-4 | S4, S6 | Open the menu, click code-reviewer's star. | The menu stays open, nothing new in `__opened`; its star is pressed, Commonshell agent's isn't; `__defaultAgent` is `code-reviewer`. |
| NA-5 | S4 | Close the menu, click New. | `__opened` ends with `new:agent`; New's tooltip is "New code-reviewer agent (⌘T)". |
| NA-6 | S5 | Open the menu, star Kiro. | Kiro's star is pressed, code-reviewer's isn't; `new-default` reads Kiro. Click New: `__opened` ends with `new:kiro`. |
| NA-7 | S5 | Open the menu, star Commonshell agent. | Its star is pressed; `__defaultAgent` is null; New's tooltip is "New Commonshell agent (⌘T)". |
| NA-8 | S2 | In the app (`picked_agent` Rust test, fake `claude`): start a tab with code-reviewer while the default agent is planner, restart. | It runs `--agent code-reviewer`, not planner, before and after the restart. |
