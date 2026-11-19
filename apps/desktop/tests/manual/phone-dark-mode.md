# Phone header in dark mode: manual test cases

Run against `npx vite` in apps/desktop (port 1420), tests/harness/phone.html at 390×844.

1. Open the page with the dark theme.
2. (In the harness: set `data-theme="dark"` on <html>.) The header under the session title says "On Studio" (the Mac's name), in readable grey
   text: clearly lighter than the dark header behind it, not the same shade.
