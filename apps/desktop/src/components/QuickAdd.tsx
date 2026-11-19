import { useEffect, useRef, useState } from "react";
import { api } from "../api";

// Minimal Web Speech API types; not every WebView ships them.
interface RecognitionEvent {
  results: ArrayLike<ArrayLike<{ transcript: string }>>;
}

interface Recognition {
  lang: string;
  interimResults: boolean;
  continuous: boolean;
  onresult: ((e: RecognitionEvent) => void) | null;
  onend: (() => void) | null;
  start(): void;
  stop(): void;
}

type RecognitionCtor = new () => Recognition;

function recognitionCtor(): RecognitionCtor | undefined {
  const w = window as unknown as { SpeechRecognition?: RecognitionCtor; webkitSpeechRecognition?: RecognitionCtor };
  return w.SpeechRecognition ?? w.webkitSpeechRecognition;
}

type PlanJob = { goalId: string; title: string; state: "planning" | "done" | "failed"; message: string };

export function QuickAdd(props: { onAdded: () => void }): React.JSX.Element {
  const [text, setText] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [jobs, setJobs] = useState<PlanJob[]>([]);
  const [listening, setListening] = useState(false);
  const recognition = useRef<Recognition | null>(null);
  const canDictate = recognitionCtor() !== undefined;
  const { onAdded } = props;

  useEffect(() => () => recognition.current?.stop(), []);

  const updateJob = (goalId: string, patch: Partial<PlanJob>) =>
    setJobs((js) => js.map((j) => (j.goalId === goalId ? { ...j, ...patch } : j)));

  const plan = (goalId: string, title: string) => {
    updateJob(goalId, { state: "planning", message: `Planning "${title}"…` });
    api
      .planGoal(goalId)
      .then((r) => {
        updateJob(goalId, { state: "done", message: `Planned ${r.tasks.length} tasks for "${title}"` });
        onAdded();
        setTimeout(() => setJobs((js) => js.filter((j) => j.goalId !== goalId)), 5000);
      })
      .catch((e: unknown) => {
        const msg = e instanceof Error ? e.message : String(e);
        updateJob(goalId, { state: "failed", message: `Couldn't plan "${title}" yet: ${msg}` });
      });
  };

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = text.trim();
    if (!trimmed) return;
    try {
      setError(null);
      const goal = await api.addGoal(trimmed);
      setText("");
      onAdded();
      setJobs((js) => [...js, { goalId: goal.id, title: goal.title, state: "planning", message: "" }]);
      plan(goal.id, goal.title);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  const toggleDictation = () => {
    if (listening) {
      recognition.current?.stop();
      return;
    }
    const Ctor = recognitionCtor();
    if (!Ctor) return;
    const r = new Ctor();
    r.lang = navigator.language;
    r.interimResults = true;
    r.continuous = false;
    r.onresult = (e) => setText(Array.from(e.results, (res) => res[0].transcript).join(" "));
    r.onend = () => setListening(false);
    recognition.current = r;
    r.start();
    setListening(true);
  };

  return (
    <div className="w-full">
      {error && (
        <p role="alert" data-testid="error" className="mb-2 text-[length:calc(0.875rem*var(--cs-text,1))] leading-[calc(1.25rem*var(--cs-text,1))] text-red-600 dark:text-red-400">
          {error}
        </p>
      )}
      <form data-testid="quick-add" onSubmit={submit} className="flex gap-2">
        <input
          data-testid="quick-add-input"
          type="text"
          value={text}
          onChange={(e) => setText(e.target.value)}
          placeholder="Add a goal…"
          aria-label="New goal"
          className="min-h-12 w-full min-w-0 flex-1 rounded-xl border border-zinc-200 bg-white px-4 text-zinc-900 dark:border-zinc-800 dark:bg-zinc-900 dark:text-zinc-100"
        />
        {canDictate && (
          <button
            type="button"
            data-testid="voice-button"
            aria-label="Dictate"
            aria-pressed={listening}
            onClick={toggleDictation}
            className={`min-h-12 min-w-12 rounded-xl bg-zinc-100 dark:bg-zinc-800 ${listening ? "ring-2 ring-red-500" : ""}`}
          >
            🎤
          </button>
        )}
        <button
          type="submit"
          data-testid="quick-add-submit"
          className="min-h-12 rounded-xl bg-indigo-600 px-5 font-medium text-white hover:bg-indigo-500"
        >
          Add
        </button>
      </form>
      {jobs.length > 0 && (
        <ul data-testid="plan-jobs" className="mt-2 space-y-1">
          {jobs.map((j) => (
            <li
              key={j.goalId}
              data-testid="plan-status"
              data-state={j.state}
              className="flex items-center justify-between gap-2 rounded-lg bg-zinc-100 px-3 py-2 text-[length:calc(0.875rem*var(--cs-text,1))] leading-[calc(1.25rem*var(--cs-text,1))] text-zinc-700 dark:bg-zinc-800 dark:text-zinc-300"
            >
              <span>{j.message}</span>
              {j.state === "failed" && (
                <button
                  type="button"
                  data-testid="plan-retry"
                  onClick={() => plan(j.goalId, j.title)}
                  className="min-h-12 rounded-xl px-3 font-medium text-indigo-600 dark:text-indigo-400"
                >
                  Retry
                </button>
              )}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
