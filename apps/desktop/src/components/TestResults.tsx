import { useEffect, useState } from 'react';
import type { TestRun } from '../types';
import { api } from '../api';

export function TestResults(): React.JSX.Element {
  const [runs, setRuns] = useState<TestRun[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [selectedThumb, setSelectedThumb] = useState<string | null>(null);

  useEffect(() => {
    async function loadRuns() {
      try {
        const runsData = await api.testRuns(20);
        setRuns(runsData);
      } catch (err) {
        setError(err instanceof Error ? err.message : 'Failed to load test runs');
      }
    }

    loadRuns();
  }, []);

  const renderRun = (run: TestRun) => {
    const statusBadge = run.status === 'pass' 
      ? <span data-testid="run-status" className="bg-green-600 text-white px-2 py-1 rounded text-[length:calc(0.875rem*var(--cs-text,1))] leading-[calc(1.25rem*var(--cs-text,1))]">PASS</span>
      : <span data-testid="run-status" className="bg-red-600 text-white px-2 py-1 rounded text-[length:calc(0.875rem*var(--cs-text,1))] leading-[calc(1.25rem*var(--cs-text,1))]">FAIL</span>;

    const dateStr = new Date(run.created_at).toLocaleString();

    const firstFailingStep = run.outcome.steps.find(s => !s.ok);

    return (
      <article key={run.id} data-testid="run-card" data-run-id={run.id} className="rounded-xl p-4 border border-zinc-200 dark:border-zinc-800 bg-white dark:bg-zinc-900">
        <div className="mb-1 flex items-center gap-2">
          {statusBadge}
          <h3 className="min-w-0 flex-1 truncate font-medium">{run.name}</h3>
          <span className="shrink-0 text-[length:calc(0.875rem*var(--cs-text,1))] leading-[calc(1.25rem*var(--cs-text,1))] text-zinc-500 dark:text-zinc-400">{dateStr}</span>
        </div>
        <p className="text-zinc-500 dark:text-zinc-400 text-[length:calc(0.875rem*var(--cs-text,1))] leading-[calc(1.25rem*var(--cs-text,1))] truncate">{run.url}</p>
        {firstFailingStep && (
          <p data-testid="run-error" className="text-red-600 dark:text-red-400 text-[length:calc(0.875rem*var(--cs-text,1))] leading-[calc(1.25rem*var(--cs-text,1))] line-clamp-3 mt-2">
            {firstFailingStep.command} {firstFailingStep.target}: {firstFailingStep.error}
          </p>
        )}
        {(run.outcome.console_errors.length > 0 || run.outcome.network_failures.length > 0) && (
          <p className="text-zinc-500 dark:text-zinc-400 text-[length:calc(0.875rem*var(--cs-text,1))] leading-[calc(1.25rem*var(--cs-text,1))] mt-2">
            {problemSummary(run.outcome.console_errors.length, run.outcome.network_failures.length)}
          </p>
        )}
        {run.visual && (
          <p className="text-zinc-500 dark:text-zinc-400 text-[length:calc(0.875rem*var(--cs-text,1))] leading-[calc(1.25rem*var(--cs-text,1))] mt-2">
            Visual check: {run.visual.verdict}
            {run.visual.issues.length > 0 && ` — ${run.visual.issues.join('; ')}`}
          </p>
        )}
        <div className="mt-3 flex gap-2">
          {run.outcome.screenshots.slice(-2).map((screenshotPath, index) => (
            <Thumb key={index} path={screenshotPath} onOpen={setSelectedThumb} />
          ))}
        </div>
      </article>
    );
  };

  return (
    <div>
      {error && (
        <p role="alert" data-testid="error" className="text-red-600 dark:text-red-400 mb-4">
          {error}
        </p>
      )}
      {runs.length === 0 ? (
        <p data-testid="runs-empty" className="text-zinc-500 dark:text-zinc-400 text-center mt-8">
          No test runs yet. Run cs test on your computer to see results here.
        </p>
      ) : (
        <div className="space-y-4">
          {runs.map(renderRun)}
        </div>
      )}
      {selectedThumb && (
        <div
          data-testid="thumb-viewer"
          className="fixed inset-0 z-50 bg-black/80 flex items-center justify-center p-4"
          onClick={() => setSelectedThumb(null)}
        >
          <img
            src={selectedThumb}
            alt="Screenshot"
            className="max-h-full max-w-full object-contain"
          />
        </div>
      )}
    </div>
  );
}

function problemSummary(consoleErrors: number, failedRequests: number): string {
  const parts: string[] = [];
  if (consoleErrors > 0) parts.push(`${consoleErrors} console error${consoleErrors === 1 ? '' : 's'}`);
  if (failedRequests > 0) parts.push(`${failedRequests} failed request${failedRequests === 1 ? '' : 's'}`);
  return parts.join(' · ');
}

// A screenshot thumbnail: gray while loading, nothing if it can't be loaded
// (e.g. on a phone, where the run's screenshots live on the other device).
function Thumb({ path, onOpen }: { path: string; onOpen: (url: string) => void }) {
  const [imageUrl, setImageUrl] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    let live = true;
    api
      .screenshot(path)
      .then((url) => live && setImageUrl(url))
      .catch(() => live && setFailed(true));
    return () => {
      live = false;
    };
  }, [path]);

  if (failed) return null;
  if (!imageUrl) return <div className="h-24 w-36 rounded-lg bg-zinc-200 dark:bg-zinc-800" />;
  return (
    <button type="button" onClick={() => onOpen(imageUrl)} className="rounded-lg">
      <img
        data-testid="run-thumb"
        src={imageUrl}
        alt="Screenshot"
        className="h-24 w-36 rounded-lg border border-zinc-200 object-cover object-top dark:border-zinc-800"
      />
    </button>
  );
}
