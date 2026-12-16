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
- **S3:** The Browser Link privacy policy, which also loads the tracker, says that this web page (not the extension) counts views with Analite.

## 1. Desktop at 1280x900

| # | Spec | Steps | Expected |
|---|---|---|---|
| 1 | S1, S1b, S2 | Open `/`. | One `script[data-site-id]`: src `https://app.analite.dev/tracker.js`, site id `commonshell-dp`, `defer`, id `analite-script`; `window.analite.trackPageview` is a function; `document.cookie` is empty after load. |
| 2 | S2, S4 | Read the Privacy section of `/`. | It contains "This website counts page views with Analite, without cookies or any personal data" and says it keeps a random ID in local storage, replaced every 90 days, never set under Global Privacy Control or Do Not Track. |
| 3 | S1, S1b | Open `/research/`, `/research/test-tokens/`, `/research/memory-for-agents/`, `/docs/mcp/`, `/browser-link/privacy/` in turn. | Each has exactly one tracker tag with site id `commonshell-dp` and id `analite-script`, and `window.analite.trackPageview` is a function. |
| 4 | S3 | Read section 3 of `/browser-link/privacy/`. | It has an item starting "This web page (not the extension):" that contains "This web page counts views with Analite, without cookies". |
| 5 | S4 | On `/`, check the script before the tracker tag. | The element right before `#analite-script` is a `defer` script with src ending `/analite-uid.js`. |
| 6 | S4 | On `/`, clear `cs.site.uid`, call `XMLHttpRequest.open('GET','https://app.analite.dev/collect?sid=commonshell-dp')` (no send), read localStorage. | `cs.site.uid` is `<32 hex>.<digits>`; `document.cookie` is still empty. Opening `https://app.analite.dev/cache?...` instead makes no ID. |
