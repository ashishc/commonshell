# commonshell.com: cookieless Analite page views with an anonymous visitor ID (site commonshell-dp)

Serve the site locally: `python3 -I -m http.server <port> --bind 127.0.0.1 --directory site`.
The subpage tag is written by `scripts/site-seo.py` (head template, `TRACKER`), so regenerating the heads keeps it; `--check` fails if a sitemap page lacks it. The home page has it hand-written.
On 127.0.0.1 the tracker loads but does not report (no `data-report-localhost`), so running this test sends nothing to Analite.
Automated version: `site-analytics.side`.

Specs:
- **S1:** Every page loads `https://app.analite.dev/tracker.js` exactly once, with `data-site-id="commonshell-dp"` and `defer`.
- **S1b:** The tag has `id="analite-script"`: tracker.js finds its config with `document.getElementById("analite-script")`, and without the id it never sends a page view. Once it has found the tag it sets `window.analite.trackPageview`.
- **S2:** The tracker sets no cookies, and the home page's Privacy section says the website counts page views with Analite without cookies or personal data.
- **S4:** Every page loads `/analite-uid.js` just before tracker.js. It adds `&uid=<32 hex>` to tracker.js's `/collect` page view (Analite counts unique, new, active, churned and retained users only from hits with a uid), keeping the ID in localStorage key `cs.site.uid` as `<id>.<made at ms>`, never in a cookie. No ID with Global Privacy Control or Do Not Track (unit tests: `site/analite-uid.test.mjs`).
- **S5:** Every download link on `/` (Mac: hero and final buttons; Windows: hero and final buttons and the install-section `.exe` link; Linux: the hero "build from source" link and the install-section "Linux install guide on GitHub" link, which is how Linux is installed) has `data-download="mac|windows|linux"`. `/download-events.js` loads right after the tracker; a click (or middle-click) on such a link calls `window.analite.trackEvent("download_click", {props: {platform}})`, which tracker.js sends as `/collect?...&sid=commonshell-dp&e=download_click&ep={"platform":"<p>"}`, with the uid from S4 (unit tests: `site/download-events.test.mjs`). The click is never delayed or blocked. No other page has a download link.
- **S6:** With Global Privacy Control or Do Not Track, no download event is sent. The home page's Privacy section says download clicks are counted (platform only) and not under GPC/DNT.
- **S3:** The Browser Link privacy policy, which also loads the tracker, says that this web page (not the extension) counts views with Analite.

## 1. Desktop at 1280x900

| # | Spec | Steps | Expected |
|---|---|---|---|
| 1 | S1, S1b, S2 | Open `/`. | One `script[data-site-id]`: src `https://app.analite.dev/tracker.js`, site id `commonshell-dp`, `defer`, id `analite-script`; `window.analite.trackPageview` is a function; `document.cookie` is empty after load. |
| 2 | S2, S4 | Read the Privacy section of `/`. | It contains "This website counts page views with Analite, without cookies or any personal data" and says it keeps a random ID in local storage, replaced every 90 days, never set under Global Privacy Control or Do Not Track, and that download-link clicks are counted (platform only) and not under GPC/DNT (S6). |
| 3 | S1, S1b | Open `/research/`, `/research/test-tokens/`, `/research/memory-for-agents/`, `/docs/mcp/`, `/browser-link/privacy/` in turn. | Each has exactly one tracker tag with site id `commonshell-dp` and id `analite-script`, and `window.analite.trackPageview` is a function. |
| 4 | S3 | Read section 3 of `/browser-link/privacy/`. | It has an item starting "This web page (not the extension):" that contains "This web page counts views with Analite, without cookies". |
| 5 | S4 | On `/`, check the script before the tracker tag. | The element right before `#analite-script` is a `defer` script with src ending `/analite-uid.js`. |
| 6 | S4 | On `/`, clear `cs.site.uid`, call `XMLHttpRequest.open('GET','https://app.analite.dev/collect?sid=commonshell-dp')` (no send), read localStorage. | `cs.site.uid` is `<32 hex>.<digits>`; `document.cookie` is still empty. Opening `https://app.analite.dev/cache?...` instead makes no ID. |
| 7 | S5 | On `/`, read every `a[data-download]` and the script after `#analite-script`. | 7 links: mac x2 (dl.commonshell.com/mac/), windows x3 (dl.commonshell.com/windows/), linux x2 (`#install-linux`); every `dl.commonshell.com` link is among them; the next element after the tracker is a `defer` script with src ending `/download-events.js`. |
| 8 | S5 | On `/`, replace `window.analite.trackEvent` with a recorder, stop navigation with a bubble-phase `window` click handler that calls `preventDefault`, then click each of the 7 links, then "See how it works". | The recorder has 7 calls, each `download_click` with `props.platform` equal to that link's `data-download`, in click order; "See how it works" adds nothing; `document.cookie` is empty. |
| 9 | S6 | As in 8, then make `navigator.globalPrivacyControl` true and click the hero "Download for macOS". | No call is recorded. |
| 10 | S5 (live only) | On https://commonshell.com/, block navigation as in 8 and click one link per platform. | `performance.getEntriesByType('resource')` has a `app.analite.dev/collect` entry per click with `e=download_click`, `ep` platform mac/windows/linux, `sid=commonshell-dp`, a 32-hex `uid`, response status 200. (Not in the local run: tracker.js doesn't report on 127.0.0.1.) |
