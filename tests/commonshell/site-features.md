# commonshell.com: "The rest of the app" tray and privacy line

Serve the site locally: `python3 -I -m http.server <port> --bind 127.0.0.1 --directory site`.
Automated version: `site-features.side` (SF-1, SF-2, SF-3, one per section below).
Run SF-2 with `--mobile`: desktop Chrome will not make a window narrower than 500px, so
`setWindowSize 390x844` alone gives a 500px viewport. SF-1 and SF-3 run without it.

## 1. Desktop tray at 1280x900

1. Open `/` and set the window to 1280x900.
   Expected: the page loads and `#features-h` reads "The rest of the app."
2. Look at `ul.features`.
   Expected: it is a grid with 3 columns and 6 tiles in 2 rows; every tile has a white (surface) background, a 1px border and rounded corners.
3. Look at each tile.
   Expected: each has one inline SVG icon (`aria-hidden="true"`, 24px) in a rounded 48px tile, and the icon sits above the title, which sits above the text.
4. Look at the tile titles in order.
   Expected: Task plans, Project files beside the chat, Phone access, Team memory, Keyboard first, Permissions you control.
5. Check the page width.
   Expected: no sideways scroll (`scrollWidth` is not wider than the window).

## 2. Phone list at 390x844

1. Open `/` and set the window to 390x844.
   Expected: the page loads and `#features-h` is present.
2. Look at `ul.features`.
   Expected: it is not a grid; the 6 items are stacked in one column, each full width, with no tile background and a 1px hairline under each.
3. Look at each item.
   Expected: a small (36px) icon tile sits to the left of the title and text, and its top lines up with the text block.
4. Check the page width.
   Expected: no sideways scroll.

## 3. Privacy line

1. Open `/` at any size and find the privacy section.
   Expected: one line reads exactly "Anonymous usage counts (for example, how often the app opens) never include prompts, code, or file and project names. Settings → About lists every event."
2. Search the page text.
   Expected: "switch counting off" does not appear anywhere.
3. Look at the storage line.
   Expected: it says files are stored under `~/.commonshell`.
