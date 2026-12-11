# commonshell.com: SEO tags on the subpages

Serve the site locally: `python3 -I -m http.server <port> --bind 127.0.0.1 --directory site`.
The heads are written by `scripts/site-seo.py`, which also checks title and description length, canonical, one `h1` and JSON-LD for every sitemap page (`--check`).
Automated version: `site-seo.side` (SEO-1 desktop, SEO-2 phone, run SEO-2 with `--mobile`).

Specs:
- **S1:** Each subpage (`/muse/`, `/research/`, `/research/test-tokens/`, `/research/memory-for-agents/`, `/docs/mcp/`) has a title of at most 65 characters, a description of 50 to 160, a canonical URL equal to its own commonshell.com address, and `robots` index, follow, except `/muse/`, which is `noindex, nofollow` and left out of the sitemap since the open-source release. `scripts/site-seo.py` marks it `unlisted`: rewriting the heads keeps it `noindex, nofollow`, and `--check` fails if it is put in the sitemap or linked from another page (`scripts/site-seo.test.py`).
- **S2:** Each has Open Graph (`og:title`, `og:description`, `og:url` = canonical, `og:image`) and a `summary_large_image` Twitter card.
- **S3:** Each has JSON-LD that parses: a page item (`SoftwareApplication`, `CollectionPage`, `ScholarlyArticle`, `Article` or `TechArticle`) and a `BreadcrumbList` starting at Commonshell.
- **S4:** `/muse/` links to Research and the MCP API in its header and footer, and its header fits a phone screen.

## 1. Desktop at 1280x900

| # | Spec | Steps | Expected |
|---|---|---|---|
| 1 | S1, S2, S3 | Open `/muse/`. | Title "cs-muse: connect any AI agent or MCP client to Commonshell"; canonical and `og:url` are `https://commonshell.com/muse/`; `robots` starts with `noindex`; Twitter card `summary_large_image`; JSON-LD types `SoftwareApplication` and `BreadcrumbList`. |
| 2 | S4 | Look at the header and footer of `/muse/`. | Header nav and footer both link `/research/` and `/docs/mcp/`. |
| 3 | S1, S2, S3 | Open `/research/`. | Canonical is `https://commonshell.com/research/`; JSON-LD types `CollectionPage` and `BreadcrumbList`. |
| 4 | S1, S2, S3 | Open `/research/test-tokens/`. | Title "Token cost of agent-driven UI testing: Commonshell research"; `og:type` article; JSON-LD `ScholarlyArticle` with `datePublished` 2026-11-24. |
| 5 | S1, S2, S3 | Open `/research/memory-for-agents/`. | Canonical is its own URL; JSON-LD `Article` and `BreadcrumbList`. |
| 6 | S1, S2, S3 | Open `/docs/mcp/`. | Title "Commonshell MCP server: tools for coding agents"; JSON-LD `TechArticle` and `BreadcrumbList`. |

## 2. Phone at 390x844 (run with `--mobile`)

| # | Spec | Steps | Expected |
|---|---|---|---|
| 7 | S4 | Open `/muse/` at phone width. | No sideways scroll; the header nav links fit on screen. |
