# commonshell.com: GitHub, contact and the public-release wording

Serve the site locally: `python3 -I -m http.server <port> --bind 127.0.0.1 --directory site`.
Automated version: `site-contact.side` (SC-1 desktop, SC-2 phone 390px, SC-3 narrow phone 320px; run SC-2 and SC-3 with `--mobile`).
Static checks of the same page: `site/index.test.sh`.

Specs (since the repository went public on 2026-12-09):
- **S1:** The home page has no link to, or mention of, `/muse/` or cs-muse (the page is unlisted: `noindex`, not in the sitemap).
- **S2:** The header nav and the footer link the GitHub repository `https://github.com/ashishc/commonshell`.
- **S3:** The footer gives `ashish@commonshell.com` (a `mailto:` link) for contact and security reports.
- **S4:** Phone access is described with the one encryption phrase used across the page: "end-to-end encrypted; the relay can't read it". The page never says "no server" and never says the traffic goes straight or directly to the Mac.
- **S5:** The page says agent tasks sign in with the user's own Claude login, with no separate Anthropic API key.
- **S6:** The hero makes the open-source status unmistakable right at the top: a visible badge/pill above the headline reading "Open source · Apache 2.0" linking to `https://github.com/ashishc/commonshell`, plus an "open-source" mention in the hero lead, fitting cleanly above the fold on desktop and phone with no horizontal overflow.
- **S7:** The copy is multi-platform: the hero lead says "Mac, Windows and Linux", the one-line platform note under the buttons (`p.platforms-line`) names macOS, Windows and Linux (Linux: build from source) above the fold, How it works gives Ctrl+Shift+T for Windows and Linux, Install has Windows and Linux sections, the FAQ asks "Which platforms does it run on?", and no text says "your Mac" or "the Mac" or that Linux is unsupported.
- **S8:** The site header shows the existing Commonshell app icon (`/icon-192.png`) beside the "Commonshell" wordmark inside `header a.brand`: roughly 28–32px square (30px desktop, 28px narrow mobile), decorative (`alt=""`, `aria-hidden="true"`), vertically aligned with the wordmark with a sensible gap, and keeping the header on one clean row without wrapping, overlap, or nav overflow on desktop (1280px), 390px phone, and 320px narrow phone.

## SC-1. Desktop at 1280x900

| # | Spec | Steps | Expected | Checked |
|---|---|---|---|---|
| 1 | S1 | Open `/`, set 1280x900, look for `a[href*="muse"]` and the text "muse". | None. | pass |
| 2 | S2 | Look at `header nav` and `footer`. | Each has an `a` to `https://github.com/ashishc/commonshell` reading "GitHub". | pass |
| 3 | S3 | Look at the footer. | It reads "Contact and security reports:" followed by a `mailto:ashish@commonshell.com` link. | pass |
| 4 | S4 | Read the Phone access tile and the "Step away" benefit. | Both say "end-to-end encrypted; the relay can't read it"; the body text has no "no server", "straight to/between" or "directly". | pass |
| 5 | S5 | Read the privacy list and the "Is Claude Code, Kiro or Antigravity included?" answer. | Both say "own Claude login" and "separate Anthropic API key"; the FAQ also says "Google account for Antigravity". | pass |
| 6 | S6 | Inspect `.hero a.oss-badge` and `.hero .lead` at 1280x900. | `.oss-badge` is visible above the `h1` and inside the fold (`top >= 0`, `bottom <= 900`), links to `https://github.com/ashishc/commonshell`, reads "Open source · Apache 2.0 · GitHub →", and `.hero .lead` mentions "open-source". | pass |
| 7 | S7 | Read the body text, `.hero .lead`, `.hero p.platforms-line`, `#how`, `#install` and the FAQ. | No "your Mac"/"the Mac" and no "Linux is not supported"; the lead says "Mac, Windows and Linux"; the platform list names macOS, Windows and Linux and ends above 900px; `#how` shows Ctrl+Shift+T; `#install` has an h3 "Linux"; the FAQ asks "Which platforms does it run on?". | pass |
| 8 | S8 | Inspect `header a.brand img.brand-icon` and `header a.brand span` at 1280x900. | Icon uses `/icon-192.png`, loads (`naturalWidth === 192`), has decorative `alt=""` and `aria-hidden="true"`, renders at 28–32px (30x30px), is vertically centered with the "Commonshell" wordmark (`|cy_img - cy_txt| <= 2`), has a clean gap (`6..16px`), and `.brand` does not overlap `header nav`. | pass |

## SC-2. Phone at 390x844 (run with `--mobile`)

| # | Spec | Steps | Expected | Checked |
|---|---|---|---|---|
| 1 | S2 | Open `/` at phone width and look at the header. | The GitHub link is shown and the nav doesn't overflow the window; no sideways scroll. | pass |
| 2 | S3 | Look at the footer. | The email link is visible and inside the window. | pass |
| 3 | S6 | Look at `.hero a.oss-badge` at 390x844. | Visible above `h1` inside the viewport (`left >= 0`, `right <= 390`, `bottom <= 844`), fits without wrapping off-screen or causing sideways scroll. | pass |
| 4 | S8 | Inspect `header a.brand img.brand-icon`, `header a.brand span`, and `header nav` at 390x844. | Icon loads (`/icon-192.png`), renders at 28–32px (28x28px), stays aligned with "Commonshell" on one row with gap (`4..14px`), no overlap with `header nav`, `About`, `GitHub`, and `Download` all stay inside `390px`, and no sideways scroll. | pass |

## SC-3. Narrow phone header at 320px (run with `--mobile`)

| # | Spec | Steps | Expected | Checked |
|---|---|---|---|---|
| 1 | S8 | Open `/` in a 320×568 viewport (tested via 320×568 same-origin iframe because `--mobile` locks top-level width to 390px) and inspect `header a.brand img.brand-icon`, `header a.brand span`, and `header nav`. | Icon loads (`/icon-192.png`), renders at 28–32px (28x28px), stays vertically aligned with "Commonshell" on one row with no wrapping or overlap with `header nav`; `GitHub` and `Download` stay visible inside `320px`; no sideways scroll. | pass |
