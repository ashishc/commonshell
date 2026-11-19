# Phone app after a redeploy: manual test cases

Run against the built phone app (`npm run pwa:build`) served the way Cloudflare Pages
serves it (`npx wrangler pages dev <copy of dist-pwa> --port 4891 --ip 127.0.0.1`: a
missing file answers with the page itself). `scripts/test-stale-build.sh` serves a copy
of dist-pwa on a free port, so removing a file never touches the build. The phone is
marked paired with a stand-in Mac, so the tabs show.

1. Open the app. The bottom tabs (Sessions, Projects, Browser, Apps) show, and
   Sessions is the selected one.
2. Remove ProjectsPanel-*.js from the served assets, as a new deploy would (its name changes).
3. Tap Projects. The app reloads once instead of showing "Failed to fetch dynamically
   imported module". (Automated: a mark on the page, `html[data-before]`, is gone
   after the reload; no fixed wait.)
4. Put the file back and tap Projects again: the projects screen opens (no error).
5. The service worker hasn't kept the page under the chunk's name: the cache
   `commonshell-v2` has no `/assets/ProjectsPanel-*.js` entry whose type is text/html.
