# Performance budgets

A budget is a quantity + a limit + a check that fails the build. Measure the
current build FIRST on the maintainer's Mac, then set each limit just above
the measured value. Aspirational numbers fail the first run and get disabled.

## To measure (fill in after measuring; do not guess numbers)

- PWA renderer bundle size (gzipped): measure → set `size-limit` just above it.
- Cold start to interactive window (Mac): measure p50 → budget = measured + 25%.
- Time to first CLI output: measure → budget.
- Memory after idle: measure → budget.
- Lighthouse (PWA, median of 3 runs): CLS ≤ 0.1; LCP ≤ 2.5s; INP ≤ 200ms as
  starting points — confirm against runner variance before enforcing.

## Rules

- Resource budgets (bytes, counts) are the gate — exact and repeatable.
  Timing budgets are noisy in CI: warn first, enforce after variance is known.
- After an improvement, tighten the budget to the new baseline + small margin.
- A PR that legitimately needs more bumps the number in the same PR with a
  reason — never silently delete the check.
