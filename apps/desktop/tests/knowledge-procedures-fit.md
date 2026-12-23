# Procedures learned: long commands stay inside the card

Settings → Knowledge → Procedures learned, on the knowledge harness
(`tests/harness/knowledge.html`, fixtures in `tests/harness/knowledge-fixtures.ts`).
One fixture procedure has long, unbroken commands (worktree paths, `&&` chains).

## 1. Desktop width (1280px)

1. Open `/tests/harness/knowledge.html`.
   Expected: the Procedures learned card (`knowledge-procedures`) shows both procedures.
2. Find the long procedure: its "Instead of", "Run" and "Check with" labels are shown.
   Expected: each long command is in full (none cut short).
3. Measure every element in the card against the card's right edge.
   Expected: nothing ends past it (0px over), and the page doesn't scroll sideways.

## 2. Narrow window (single column, 560px)

Same steps at 560px wide, where the cards stack in one column.
Expected: 0px over, and no sideways scroll.
