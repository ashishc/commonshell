# Phone app reloads into a newer deploy: manual test cases

The phone app reads `/version.json` when it starts and whenever it comes back to the
screen, and reloads once if a newer build is out (src/pwa/update.ts). Run against the
built app (`npm run pwa:build`) served from a copy of dist-pwa on 127.0.0.1, with a
helper that stands in for a deploy by rewriting the copy's version.json
(`scripts/test-pwa-update.sh`; the .side file is tests/commonshell/pwa-update.side).

1. Open the app at 420x860. It starts (the page has content).
2. Bring it back to the screen (a `visibilitychange`) with no new build. It reads
   version.json and stays on the same page (no reload).
3. Deploy: version.json now says a newer build. Bring the app back to the screen.
   It reloads once, and remembers the build it reloaded for
   (`sessionStorage["cs.pwa.reloaded-for"]` is `2099-01-01T00:00:00.000Z`).
4. Bring it back to the screen again. version.json still differs from the running
   build (the CDN can lag), but the app doesn't reload again: no reload loop.

Automated: "it stays" is checked after the app's own version.json request has
finished (its resource timing entry shows up), and "it reloads" by waiting for a mark
on the page to disappear. No fixed waits.
