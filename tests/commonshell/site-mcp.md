# commonshell.com: MCP API list

Serve the site locally: `python3 -I -m http.server <port> --bind 127.0.0.1 --directory site`.
The page is generated from the `cs mcp` server's own `tools/list` answer, so it lists exactly what agents see.
Automated version: `site-mcp.side` (SM-1 desktop, SM-2 phone, run SM-2 with `--mobile`).

Specs:
- **M1:** `/docs/mcp/` lists every tool of Commonshell's MCP server (18 today), grouped: Memory, Goals and tasks, Testing, Team library, Browser and notifications.
- **M2:** Each tool shows its name, its description and a parameter table (name, type, required, description, default).
- **M3:** The page says how agents get the server (built into Claude Code, Kiro and Antigravity tabs; `cs mcp` on stdio for other agents) and links `tools.json`, the raw schema.
- **M4:** The home page footer and the research index footer link to it; the sitemap lists it.

## 1. Desktop at 1280x900

| # | Spec | Steps | Expected |
|---|---|---|---|
| 1 | M1 | Open `/docs/mcp/`. | Title "Commonshell MCP server: tools for coding agents"; `h1` "MCP API"; `#tool-count` is "18". |
| 2 | M1 | Read the section headings. | In order: "Memory", "Goals and tasks", "Testing", "Team library", "Browser and notifications"; 18 `article.tool` in all, one per tool. |
| 3 | M2 | Look at `#memory_record`. | Heading `memory_record` with the "always loaded" pill; its table has `text` and `kind` marked required, and `space` with the default `"private"`. |
| 4 | M2 | Look at `#run_web_test`. | Its table has `target` with the type listing `microbrowser`, `headless`, `external`, `android`, `ios`; `get_next_task` has no "always loaded" pill. |
| 5 | M1 | Click `run_web_test` in the Tools list (`#toc`). | The page moves to `#run_web_test`. |
| 6 | M3 | Read `#setup`. | Mentions Claude Code, Kiro and Antigravity tabs; `#config` shows `"args": ["mcp"]`; `tools.json` loads (HTTP 200) and holds 18 tools whose names match the page's. |
| 7 | M4 | Open `/` and `/research/`. | Each footer has an "MCP API" link to `/docs/mcp/`. |

## 2. Phone at 390x844 (run with `--mobile`)

| # | Spec | Steps | Expected |
|---|---|---|---|
| 8 | M2 | Open `/docs/mcp/` at phone width. | No sideways scroll on the page (wide tables scroll inside their own box). |
