# Sessions panel: a session closed while the panel is open

A tab leaves the strip at once, before the Mac has finished closing it. Opening the Sessions panel in between used to list the session as open until the panel was reopened.

Fixture: `npx vite` in apps/desktop, `/tests/harness/knowledge.html?show=sessions` (1100x700).

| Case | Steps | Expected |
|---|---|---|
| SP-1 | 1. Open the page. 2. Set `window.__closed = true` and send `sessions_changed` (`window.__sessionEvent`). | 1. Orders API is under Open, nothing is under Recent. 2. It moves to Recent; Open is empty. |
