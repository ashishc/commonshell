# commonshell.com: the feature tray and the privacy line

Serve the site locally: `python3 -I -m http.server <port> --bind 127.0.0.1 --directory site`.
Automated version: `site-features.side` (SF-1, SF-2, SF-3 and SF-4, one per section below; section 4 step 4 runs in SF-2).
Run SF-2 with `--mobile`: desktop Chrome will not make a window narrower than 500px, so
`setWindowSize 390x844` alone gives a 500px viewport. SF-1 and SF-3 run without it.

The tray (`ul.features.tray`, section `#features`) lists every feature that doesn't have its own
section: a full-width "Terminal or chat" tile (`li.modes`) followed by 12 feature tiles, including Custom agents (the New menu today; signed, shareable extensions
marked planned). Team memory, testing and Browser Link have their own sections above it (`site-flow.md`). It replaces the old "Three things it does well" and "The rest of the app" sections.

## 1. Desktop tray at 1280x900

1. Open `/` and set the window to 1280x900.
   Expected: `#features-h` reads "Everything else in the app." and "in one tray" appears nowhere. The header nav has a "Features" link to `#features`. The old sections are gone: no `#pillars-h`, and no "The rest of the app".
2. Look at `ul.features.tray`.
   Expected: it is a grid with 4 columns on a raised (tray) background with rounded corners, holding 13 items: the full-width `li.modes` tile first, then 12 tiles in 3 rows of 4, each with a white (surface) background, a 1px border and rounded corners.
3. Look at the tile titles in order.
   Expected: Terminal or chat, switched at once, Agents in tabs, Learning memory, Research reuse, Fewer tokens, Phone access, Projects and task plans, Files beside the chat, Worktrees, Permissions you control, Custom agents, MCP API (links `/docs/mcp/`), Open source (links the GitHub repository). No cs-muse tile: `/muse/` is unlisted since the open-source release.
4. Look at a feature tile (any but `li.modes`).
   Expected: one inline SVG icon (`aria-hidden="true"`) in a rounded 44px tile, above the title, which sits above the text.
5. Look for an extensions tile.
   Expected: there is no `li.ext` and no "Create extensions" tile in the tray, and no `#extensions` section; custom agents are the "Custom agents" tile.
6. Check the page width.
   Expected: no sideways scroll (`scrollWidth` is not wider than the window).

## 2. Phone list at 390x844

1. Open `/` and set the window to 390x844.
   Expected: the page loads and `#features-h` is present.
2. Look at `ul.features.tray`.
   Expected: it is not a grid and has no tray background; the 13 items are stacked in one column, each full width, with no tile background and a 1px hairline under each.
3. Look at each item.
   Expected: a small (36px) icon tile sits to the left of the title and text, with its top lined up with the text block.
4. Look at the last item.
   Expected: it is "Open source", with the same small icon tile as the others.
5. Check the page width and the header.
   Expected: no sideways scroll, and the header nav fits in the window. Up to 760px it drops How it works and Features (the hero has its own "See how it works" button); up to 420px it shows About, GitHub and Download.

## 3. Privacy line

1. Open `/` at any size and find the privacy section.
   Expected: one line reads exactly "Usage counts (for example, how often the app opens) are off unless you turn them on, and never include prompts, code, or file and project names. Settings → About lists every event."
2. Search the page text.
   Expected: "switch counting off" does not appear anywhere.
3. Look at the storage line.
   Expected: it says files are stored under `~/.commonshell`.

## 4. The Terminal or chat tile

1. Open `/` at 1280x900 and look at the first item of `ul.features.tray`.
   Expected: it is `li.modes` titled "Terminal or chat, switched at once". It spans the whole tray row (all 4 columns), with its icon to the left of the text and the screenshot to the right of the text.
2. Read its text.
   Expected: it includes "Switching restarts open tabs in the new mode, and their conversations carry over." and "Start Claude or Kiro in a shell and your phone still shows it as a chat."
3. Look at the screenshot.
   Expected: `figure.modes-shot` holds two loaded images, `/img/app-mode-terminal.png` (alt text names the Terminal and Chat choice) and `/img/app-mode-chat.png` (`aria-hidden`), stacked in the same place. The second one flips on and off every 3 s (CSS animation `modes-flip`), so the pick alternates between Terminal and Chat.
4. Open `/` at 390x844 (run with `--mobile`).
   Expected: the screenshot sits below the text at the item's full width, and the page has no sideways scroll.
