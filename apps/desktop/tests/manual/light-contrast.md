# Light mode: every text readable

**Spec (user request, 2026-11-20):** "for commonshell fix the light mode colors"

Measured on 2026-11-20, before the fix, in the light theme: the grey hint text (`text-subtle`, #8b9490) was 2.7 to 3.1:1 on the light backgrounds (about 140 places on these screens). Gold text (`text-accent`, #b97f05) was 2.8:1 on its soft gold. Green (`text-ok`) was 3.5:1, and red (`text-danger`) was 4.2:1 on its soft red.

- **S1:** In the light theme, all text and icons read at WCAG AA or better against what is behind them: 4.5:1 for normal text, 3:1 for large text and for icons. Disabled controls are exempt (they are dimmed on purpose).
- **S2:** The look stays the same: the same greys, gold, green and red, only darker where they were too light. Gold fills (Update button, focus rings, dots) keep the bright gold. Dark mode doesn't change.
- **S3:** The terminal's light theme follows: every ANSI colour reads at 4.5:1 or more on its white background.

Check: a script walks every visible element with its own text (and every icon), takes its colour, blends in opacity and the backgrounds behind it (a canvas converts `oklab`/`color-mix` colours to RGB), and lists the pairs under the bar. Fixture: `npx vite` in apps/desktop (port 1420).

| Case | Spec | Steps | Expected |
|---|---|---|---|
| LC-1 | S1 | Title bar, `knowledge.html?show=titlebar&busy=1` (1280x800), light theme. | No text or icon under the bar (the Tools busy gold included). |
| LC-2 | S1 | Sessions sidebar, `?show=sidebar`. | None under the bar (paths, times, section labels). |
| LC-3 | S1 | Projects, `?show=projects`. | None under the bar. |
| LC-4 | S1 | Settings, `?show=settings`. | None under the bar (the section list, hints). |
| LC-5 | S1 | Sessions list, `?show=sessions`, and Schedule, `?show=schedule`. | None under the bar (the "Didn't start" badge included). |
| LC-6 | S1 | Usage dashboard `?show=dashboard`, and Memory (`knowledge.html`). | None under the bar (the green "saved" text included). |
| LC-7 | S1 | Phone app, `?show=phoneapp&tab=session&view=chat` and `&tab=apps` (390x844), and the phone harness `phone.html`. | None under the bar. |
| LC-8 | S1 | Team (`team.html`), pairing (`pairing.html`), setup (`setup.html`). | None under the bar. |
| LC-9 | S3 | Compute each ANSI colour of the light terminal theme against #ffffff. | All 4.5:1 or more (TerminalView.tsx LIGHT). |
