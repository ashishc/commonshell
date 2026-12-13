# Tokens saved per day graph — manual test cases

Spec items (from Ashish's Dec 13, 2026 report):
- **S1**: The Tokens tab "context per day" graph also displays estimated tokens saved per day as an additional series, clearly labelled with a legend and honest "estimated" wording.
- **S2**: Hovering/moving across days updates both the context readout and the estimated tokens-saved readout (with the per-day breakdown and SVG tooltip).
- **S3**: The dual-series graph renders cleanly on mobile (360 px width) without horizontal overflow.

Harness fixture: `/tests/harness/knowledge.html?view=usage` (desktop) and `/tests/harness/knowledge.html?show=phone&view=usage&width=360` (mobile).

## Cases

### TSG-1 — Desktop graph shows Context bars + Est. tokens saved line, legend, and readout (covers S1)
1. Resize window to `1280x800` and open `/tests/harness/knowledge.html?view=usage`.
   - Expected: Usage panel (`[data-testid="usage"]`) renders with `[data-testid="usage-context"]`.
   - Observed: Passed against Vite harness (headless Chrome).
2. Check chart legend (`[data-testid="usage-context-legend"]`), saved readout (`[data-testid="usage-context-saved"]`), and SVG series elements (`[data-testid="usage-context-saved-line"]`, `[data-testid="usage-context-saved-dot"]`).
   - Expected: Legend displays `Context` and `Est. tokens saved`; readout contains `≈` and `est. saved`; SVG contains `<rect>` context bars, the saved-line `<path>` with a non-empty `d` attribute, the active `<circle>` dot, and a `<title>` tooltip.
   - Observed: Passed — legend, readout, bars, saved polyline, active dot, and tooltip all verified.

### TSG-2 — Pointer hover updates the daily breakdown readout and SVG tooltip (covers S2)
1. On `/tests/harness/knowledge.html?view=usage`, move the pointer across the Context chart SVG (`[data-testid="usage-context"] svg`).
   - Expected: `[data-testid="usage-context-saved"]` displays the per-day breakdown (`memory reuses` / `.side test runs` / `lookups answered`), and `<title>` inside the SVG reflects the hovered day.
   - Observed: Passed — pointerenter/pointermove updated both readout and SVG `<title>` with the per-day breakdown.

### TSG-3 — Mobile layout (360 px) renders dual-series graph without horizontal overflow (covers S3)
1. Resize window to `600x800` and open `/tests/harness/knowledge.html?show=phone&view=usage&width=360`.
   - Expected: `[data-testid="usage-context"]`, `[data-testid="usage-context-legend"]`, and `[data-testid="usage-context-saved-line"]` are visible and `#root`'s `scrollWidth <= clientWidth`.
   - Observed: Passed — no horizontal overflow at 360 px width.
