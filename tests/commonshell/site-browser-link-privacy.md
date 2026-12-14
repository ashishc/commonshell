# Commonshell Browser Link privacy policy page

Tests the static privacy policy page at `site/browser-link/privacy/index.html` and the link to it from `site/index.html` (`#browser-link`).

## Spec

- **S1:** The home page `#browser-link` section links to `/browser-link/privacy/`.
- **S2:** `/browser-link/privacy/` loads with title `"Commonshell Browser Link: privacy policy"`, single `h1`, canonical URL `https://commonshell.com/browser-link/privacy/`, valid Open Graph/Twitter/JSON-LD (`WebPage` + `BreadcrumbList`), accurate v0.6.0 privacy disclosures (one paired tab per session, end-to-end encrypted relay, Apache 2.0, no ads/third-party tracking, opt-in usage counts off by default under About → Privacy, no Allow page / Over SSH / `com.commonshell.browser_link` references), GitHub source link, and `ashish@commonshell.com` contact link.
- **S3:** On desktop (1280×900) and mobile (390×844), the page fits the viewport with no sideways scroll and all header nav links remain within the viewport.

## Cases

### BLP-1 desktop Browser Link privacy policy page at 1280x900

Covers: S1, S2, S3.

1. Open `/` at 1280×900.
   Expected: `#browser-link a[href="/browser-link/privacy/"]` is present and visible.
   Observed: Pass (run 9m3qdm).
2. Scroll `#browser-link a[href="/browser-link/privacy/"]` into view (`behavior: 'instant'`, because `site/index.html` enables smooth scrolling) and click it.
   Expected: Navigates to `/browser-link/privacy/`; `h1` text is `"Commonshell Browser Link: privacy policy"`.
   Observed: Pass (run db3tup).
3. Check page copy, links, SEO metadata, and layout.
   Expected: Title is `"Commonshell Browser Link: privacy policy"`, canonical is `https://commonshell.com/browser-link/privacy/`, JSON-LD includes `WebPage` and `BreadcrumbList`, page states one paired tab per session, end-to-end encrypted relay, Apache 2.0, no ads, opt-in usage counts off by default, About → Privacy, drops removed v0.5 Allow page / Over SSH / `com.commonshell.browser_link` references, links `https://github.com/ashishc/commonshell/tree/main/apps/browser-extension` and `mailto:ashish@commonshell.com`, and `document.documentElement.scrollWidth <= window.innerWidth`.
   Observed: Pass (run u9k9nq).

### BLP-2 phone Browser Link privacy policy page at 390x844 (run with --mobile)

Covers: S2, S3.

1. Open `/browser-link/privacy/` at 390×844 (`--mobile`).
   Expected: `h1` is visible, `document.documentElement.scrollWidth <= window.innerWidth`, and every `header nav a` fits inside `window.innerWidth`.
   Observed: Pass (run 8jbu26).
