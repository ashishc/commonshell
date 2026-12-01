# commonshell.com: the feature tray and the privacy line

Serve the site locally: `python3 -I -m http.server <port> --bind 127.0.0.1 --directory site`.
Automated version: `site-features.side` (SF-1, SF-2, SF-3, one per section below).
Run SF-2 with `--mobile`: desktop Chrome will not make a window narrower than 500px, so
`setWindowSize 390x844` alone gives a 500px viewport. SF-1 and SF-3 run without it.

The tray (`ul.features.tray`, section `#features`) introduces every feature: 12 feature tiles, then
a wide "Create extensions" tile (`li.ext`). It replaces the old "Three things it does well" and
"The rest of the app" sections.

## 1. Desktop tray at 1280x900

1. Open `/` and set the window to 1280x900.
   Expected: `#features-h` reads "Everything Commonshell does, in one tray." The header nav has a "Features" link to `#features`. The old sections are gone: no `#pillars-h`, and no "The rest of the app".
2. Look at `ul.features.tray`.
   Expected: it is a grid with 4 columns on a raised (tray) background with rounded corners, holding 13 items: 12 tiles in 3 rows of 4, each with a white (surface) background, a 1px border and rounded corners.
3. Look at the tile titles in order.
   Expected: Agents in tabs, Learning memory, Research reuse, Fewer tokens, Tests you can watch, web and phone, Phone access, Projects and task plans, Scheduled sessions, Files beside the chat, Worktrees, Team memory, Permissions you control.
4. Look at a feature tile.
   Expected: one inline SVG icon (`aria-hidden="true"`) in a rounded 44px tile, above the title, which sits above the text.
5. Look at the last item, `li.ext`.
   Expected: it spans the whole row, with an accent border and the icon to the left. The title reads "Create extensions" with a "Build your own" tag. The text says a custom agent can be made now (New menu, Claude Code or Kiro, a start prompt), and that extensions for tools, templates and small apps are planned next (worded "Planned next", since site-download.side forbids "coming soon" anywhere on the page).
6. Check the page width.
   Expected: no sideways scroll (`scrollWidth` is not wider than the window).

## 2. Phone list at 390x844

1. Open `/` and set the window to 390x844.
   Expected: the page loads and `#features-h` is present.
2. Look at `ul.features.tray`.
   Expected: it is not a grid and has no tray background; the 13 items are stacked in one column, each full width, with no tile background and a 1px hairline under each.
3. Look at each item.
   Expected: a small (36px) icon tile sits to the left of the title and text, with its top lined up with the text block.
4. Look at the "Create extensions" item.
   Expected: it is the last item, and its icon tile is filled with the accent colour.
5. Check the page width and the header.
   Expected: no sideways scroll, and the header nav fits in the window. Below 480px it shows Features and Research; "How it works" is left to the hero's button.

## 3. Privacy line

1. Open `/` at any size and find the privacy section.
   Expected: one line reads exactly "Anonymous usage counts (for example, how often the app opens) never include prompts, code, or file and project names. Settings → About lists every event."
2. Search the page text.
   Expected: "switch counting off" does not appear anywhere.
3. Look at the storage line.
   Expected: it says files are stored under `~/.commonshell`.
