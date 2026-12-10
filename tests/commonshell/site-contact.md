# commonshell.com: open-source links, contact, and accurate phone and sign-in wording

Serve the site locally: `python3 -I -m http.server <port> --bind 127.0.0.1 --directory site`.
Automated version: `site-contact.side` (SC-1 to SC-5; SC-1 is split into SC-1, SC-1b and SC-1c, one per page). Run SC-5 with
`--mobile`; the rest run at desktop size.

## Spec

- **C1:** `/muse/` is unlisted. No page in the site navigation links it, the home page doesn't
  mention cs-muse, the sitemap doesn't list it and the page itself is `noindex`.
- **C2:** The header nav and the footer of `/` link the GitHub repo
  `https://github.com/ashishc/commonshell`.
- **C3:** The footer gives `ashish@commonshell.com` as a `mailto:` link for contact and security reports.
- **C4:** Phone access is described as an end-to-end encrypted relay that can't read the traffic.
  The page never says there is no server, that no server can read it, or that it goes
  straight/directly to the Mac.
- **C5:** The page says agent tasks can sign in with the user's own Claude login, with no separate
  Anthropic API key needed.

## SC-1 `/muse/` is unlisted (C1)

1. Open `/`.
   Expected: no `a[href*="muse"]` on the page, and the text has no "cs-muse" or "Muse".
2. Open `/sitemap.xml`.
   Expected: no `<loc>` contains `/muse/`.
3. Open `/muse/`.
   Expected: `meta[name=robots]` content starts with `noindex`.

## SC-2 GitHub links (C2)

1. Open `/` at 1280x900.
   Expected: `header nav` has a visible link "GitHub" to `https://github.com/ashishc/commonshell`.
2. Look at the footer.
   Expected: `footer` has a link "GitHub" to the same URL.
3. Look at the feature tray.
   Expected: the last tile is "Open source" and links to the same URL.

## SC-3 Contact email (C3)

1. Open `/` and look at the footer.
   Expected: a link `mailto:ashish@commonshell.com` reading "ashish@commonshell.com", and the
   footer text says it is for contact and security reports.

## SC-4 Phone and sign-in wording (C4, C5)

1. Open `/` and read the body text.
   Expected: no "no server", "There is no server", "straight to" or "directly to your Mac"
   (case-insensitive); no "link to your Mac".
2. Read the Phone access tile and the "Step away" benefit.
   Expected: both say "end-to-end encrypted relay".
3. Read the Privacy list.
   Expected: one item says agent tasks can sign in with "your own Claude login" and that you
   "don't need a separate Anthropic API key".

## SC-5 Phone header fits with the GitHub link (C2) (run with --mobile)

1. Open `/` at 390x844.
   Expected: the header nav shows Features, Research and GitHub, the nav's right edge is inside
   the window, and the page has no sideways scroll.
