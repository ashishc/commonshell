# commonshell.com: research index and the token-savings paper

Serve the site locally: `python3 -I -m http.server <port> --bind 127.0.0.1 --directory site`.
Automated version: `site-research.side` (SR-1 desktop, SR-2 phone, run SR-2 with `--mobile`).

Specs:
- **R1:** `/research/` lists the papers, grouped into series. The testing series comes first, and its first paper is the token-savings study.
- **R2:** The token paper has its own page at `/research/test-tokens/`, with the full text (Abstract through Appendix B), a contents list, and downloads (PDF, data, script, test cases) that load.
- **R3:** Every "Research" link on the site (home nav, home footer, home call to action, the memory note's nav) goes to `/research/`. The one exception is the home page's Testing section, which cites the token paper directly (`/research/test-tokens/`).
- **R4:** The published files carry no local paths or user names.
- **R5:** The memory note at `/research/memory-for-agents/` offers a PDF, an evidence table (CSV) and a BibTeX reference list that load; its contents list links to every section; every external reference in its reference list is a link.

## 1. Desktop at 1280x900

| # | Spec | Steps | Expected |
|---|---|---|---|
| 1 | R1 | Open `/research/`. | Title "Research on coding agent testing and memory: Commonshell"; `h1` "Research"; the first `h2` is "Testing series", then "Memory series". |
| 2 | R1 | Look at `#testing-papers`. | Its first item `#paper-test-tokens` is labelled "Paper 1 · 24 November 2026", has the heading link "Token cost of agent-driven UI testing: …" to `/research/test-tokens/`, and shows the fact "3.8× fewer tokens per regression run". |
| 3 | R1 | Look at `#memory-papers`. | It holds `#paper-memory`, which links to `/research/memory-for-agents/`. |
| 4 | R2 | Click the testing paper's heading link. | `/research/test-tokens/` opens; `h1` starts "Token cost of agent-driven UI testing"; the contents list has 10 entries, from "Abstract" to "Appendix B. Incidental findings". |
| 5 | R2 | Find Table 1 and the Appendix A links. | The page has at least 6 tables; Appendix A links `usage.tsv`, `signup-form.side` and the other files under `files/`. |
| 6 | R2 | Check the downloads (`files/paper.pdf`, `usage.tsv`, `signup-form.side`, `signup-form.md`). | Each loads (HTTP 200); `usage.tsv` starts with the header `run	arm	phase`. |
| 7 | R4 | Read the page and `files/prompts.md`. | No `/Users/`, no user name and no `~/formlab`; the prompts use `<lab>/`. |
| 8 | R3 | Open `/`. Check the Research links in the nav, the footer and the final call to action ("Read the research"). | All point to `/research/`, except the token study link in `#testing`, which points to `/research/test-tokens/`. The `#testing` stats show "3.8x". |
| 9 | R3 | Open `/research/memory-for-agents/` and follow its nav "Research" link. | It goes to `/research/`. |
| 13 | R5 | Open `/research/memory-for-agents/` and check the downloads `#dl-pdf`, `#dl-evidence`, `#dl-bib`. | Each loads (HTTP 200). The PDF starts with `%PDF`; `evidence.csv` starts with the header `id,study,status,` and every row has 14 fields ending in an `https://` URL; `references.bib` has at least 34 entries. |
| 14 | R5 | Read the contents list `nav.toc`. | It has 12 entries, from "Short answer" to "References", and each links to an `h2` on the page. |
| 15 | R4, R5 | Read the page, `evidence.csv` and `references.bib`, and the reference list `#references ~ ul.refs`. | No `/Users/`, no user name, no `127.0.0.1`; every item in the reference lists has at least one `https://` link. |

## 2. Phone at 390x844 (run with `--mobile`)

| # | Spec | Steps | Expected |
|---|---|---|---|
| 10 | R2 | Open `/research/test-tokens/` at phone width. | No sideways scroll on the page (wide tables scroll inside their own box). |
| 11 | R1 | Open `/research/` at phone width. | No sideways scroll; the paper cards fit the width. |
| 12 | R2 | Open `/research/memory-for-agents/` at phone width. | No sideways scroll; the three headline figures stack in one column, and the wide tables scroll inside their own box. |
