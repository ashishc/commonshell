# Spec: TestResults

Write `apps/desktop/src/components/TestResults.tsx`.

```tsx
export function TestResults(): React.JSX.Element
```

Shows recent web test runs (`api.testRuns(20)`), newest first.

- Each run is `<article data-testid="run-card" data-run-id={run.id}>` (surface card, `rounded-xl p-4 border`):
  - Top row: a status badge `<span data-testid="run-status">` "PASS" (green-600 bg, white text) or "FAIL" (red-600 bg), then the run name (font-medium, truncate), then the date `new Date(run.created_at).toLocaleString()` (muted, small).
  - The URL (muted, small, `truncate`).
  - If the run failed: the first failing step (`run.outcome.steps.find(s => !s.ok)`) as `<p data-testid="run-error">{step.command} {step.target}: {step.error}</p>` (red, small, `line-clamp-3`).
  - If `console_errors` or `network_failures` are non-empty: a muted line like "2 console errors · 1 failed request".
  - If `run.visual`: "Visual check: {verdict}" plus issues joined by "; ".
  - Thumbnails: the last two entries of `run.outcome.screenshots`. Load each with `api.screenshot(path)` in a `useEffect` inside a small `Thumb` component (show a gray placeholder `h-24 w-36 rounded-lg` while loading; render nothing if loading fails). Render `<img data-testid="run-thumb" className="h-24 w-36 rounded-lg object-cover object-top border" alt="Screenshot">` inside a button; clicking opens a full-screen overlay `<div data-testid="thumb-viewer" className="fixed inset-0 z-50 bg-black/80 flex items-center justify-center p-4">` with the image (`max-h-full max-w-full`); clicking the overlay closes it.
- No runs: `<p data-testid="runs-empty">No test runs yet. Run pf test on your computer to see results here.</p>` (muted, centered).
- Errors per the conventions.
