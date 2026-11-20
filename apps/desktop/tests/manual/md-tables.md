# Markdown tables: readable, and columns you can resize

**Spec (user request, 2026-11-20):** "Also fix the tables on md file. Allow users to adjust the column width."

Seen before the fix (chat reply and .md preview, desktop and phone): a table sat in a 300 px box of its own, so later rows were cut off and needed scrolling inside the reply; at phone width words split mid-word ("Pos/tHog/Clo/ud"); cells were centred vertically.

- **S1:** A table shows all its rows; there's no box to scroll up and down in.
- **S2:** A column is at least 6rem wide, so ordinary words wrap whole; only a word or link longer than its column breaks, so a phone never scrolls sideways (phone-chat-overflow).
- **S3:** Cells start at the top.
- **S4:** Each header cell has a grip on its right edge. Dragging it sets that column's width (other columns keep theirs; the table scrolls sideways when it gets wider than the reply). A column can't go below 48 px. Releasing ends the drag.
- **S5:** Double-clicking a grip puts the columns back to fit their text.
- **S6:** All of this applies in chat replies and in .md file previews (same renderer).

Fixtures (`npx vite` in apps/desktop, port 1420):
- Chat: `/tests/harness/knowledge.html?show=phoneapp&tab=session&view=chat&width=900&mdtable=1` (also `width=390`). The reply is a 3-column comparison table with 4 rows.
- .md file: `/tests/harness/phone.html?mdtable=1` at 420x860 → Files → cookies.md → Preview. It has a 3-column table.

| Case | Spec | Steps | Expected |
|---|---|---|---|
| MT-1 | S1 | Open the chat fixture at width=900. | The table's box doesn't scroll vertically (scrollHeight = clientHeight); all 4 rows show. |
| MT-2 | S2 | Open it at width=390. | No word in the first column is split: "Cloudflare" is on one line. |
| MT-3 | S3 | Look at any row. | Cells are `vertical-align: top`. |
| MT-4 | S4 | At width=900, drag the first column's grip 120 px right. | The first column is 120 px wider; the box scrolls sideways; moving the pointer after release changes nothing. |
| MT-5 | S4 | Drag the third column's grip far left. | It stops at 48 px. |
| MT-6 | S5 | Double-click a grip. | Widths reset: no fixed layout, no sideways scroll. |
| MT-7 | S1, S3, S6 | Open the .md fixture's Preview. | Its table shows every row, has 3 grips, "Safari" is on one line, cells at the top. |
