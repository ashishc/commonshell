# Phone: nothing overflows sideways at 360 px, at every text size

The phone app on a small phone (360 px wide) with Settings → Text size at 100%, 130% and
150%. Automated in `tests/commonshell/phone-font-overflow.side` (the harness page
`tests/harness/knowledge.html?show=phoneapp&width=360&ptext=<size>`, whose 360 px column
also holds the sheets, as a phone's screen does).

For every screen below, at each text size: nothing reaches past the right edge of the
screen, the page doesn't scroll sideways, and no row hides buttons past the edge (a row
that only scrolls sideways counts as overflow: people don't find what's off screen).

1. Memory (Apps → Memory). Scroll to Knowledge graph: every filter (All, Worked, Failed,
   Decisions, Environment, Notes, Research) shows with its count; at 130% and 150% they
   wrap onto more lines.
2. Session tab, chat view. The header (title, Mac, ⋯, +), the Chat/Terminal/Files switch
   and the message box fit.
3. Session tab → the session title → Sessions sheet, Active. The sheet is as wide as the
   screen; the counters and the Active/History switch fit.
4. The same sheet, History. The history rows fit.
5. Apps → Schedule. The list and the New button fit.
6. Apps → Schedule → New. The New scheduled session sheet, its fields and the Start
   choices fit; the title may wrap.
7. Apps → Team. The team card (Sync now, invite, members, roles, Leave) and the library
   fit.
8. Apps → Settings. All six section tabs (General, Claude, Permissions, Memory, Team,
   About) show; at larger sizes they wrap onto more lines.
9. Browser tab, with a page open. Under the page: Keyboard, screenshot and record; the
   page size and Close browser fit, wrapping to a second line when needed.
