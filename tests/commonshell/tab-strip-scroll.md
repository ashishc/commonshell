# Tab strip scroll

Page: `/tests/harness/knowledge.html?show=titlebar&tabs=20` at 900x600 (20 tabs, more than fit).

## Mouse wheel scrolls the tabs left to right
1. Open the page. Expected: `session-tablist` is wider inside than it shows (scrollWidth > clientWidth) and scrollLeft is 0.
2. Send a vertical wheel (deltaY 300) over the tab strip. Expected: scrollLeft grows above 0.
3. Send a vertical wheel (deltaY -1000). Expected: scrollLeft is back at 0.

## Active tab is scrolled into view
1. Open the page with `active=19` (last tab active). Expected: `session-tab-19` lies inside the strip's visible box.
