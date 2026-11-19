import { useCallback, useEffect, useState } from "react";
import { api } from "../api";
import { Devices } from "./Devices";
import { PatternInbox } from "./PatternInbox";
import { QuickAdd } from "./QuickAdd";
import { TestResults } from "./TestResults";
import { TodayList } from "./TodayList";

type Tab = "today" | "patterns" | "tests" | "devices";

const TABS: { id: Tab; label: string }[] = [
  { id: "today", label: "Today" },
  { id: "patterns", label: "Patterns" },
  { id: "tests", label: "Tests" },
  { id: "devices", label: "Devices" },
];

/** The task screens (Today, Patterns, Tests, Devices); also the whole UI under `cs serve`. */
export function TasksApp(): React.JSX.Element {
  const [tab, setTab] = useState<Tab>("today");
  const [refreshKey, setRefreshKey] = useState(0);
  const [pending, setPending] = useState(0);
  const [online, setOnline] = useState(navigator.onLine);

  const loadStatus = useCallback(() => {
    api
      .status()
      .then((s) => setPending(s.pending_patterns))
      .catch(() => {}); // keep the previous count
  }, []);

  useEffect(loadStatus, [tab, loadStatus]);

  useEffect(() => {
    const update = () => setOnline(navigator.onLine);
    window.addEventListener("online", update);
    window.addEventListener("offline", update);
    return () => {
      window.removeEventListener("online", update);
      window.removeEventListener("offline", update);
    };
  }, []);

  return (
    <div className="flex h-full flex-col bg-zinc-50 text-zinc-900 dark:bg-zinc-950 dark:text-zinc-100">
      <header className="flex items-center justify-between px-4 pt-[max(env(safe-area-inset-top),1rem)] pb-3">
        <h1 className="text-[length:calc(1.25rem*var(--cs-text,1))] leading-[calc(1.75rem*var(--cs-text,1))] font-semibold">Commonshell</h1>
        {!online && (
          <span
            data-testid="offline"
            className="rounded-full bg-amber-100 px-2 py-0.5 text-[length:calc(0.875rem*var(--cs-text,1))] leading-[calc(1.25rem*var(--cs-text,1))] text-amber-800 dark:bg-amber-900 dark:text-amber-200"
          >
            Offline
          </span>
        )}
      </header>

      <main className="cs-no-scrollbar flex-1 overflow-y-auto px-4 pb-28">
        <div className="mx-auto flex w-full max-w-xl flex-col gap-4">
          {tab === "today" && (
            <>
              <QuickAdd onAdded={() => setRefreshKey((k) => k + 1)} />
              <TodayList refreshKey={refreshKey} />
            </>
          )}
          {tab === "patterns" && <PatternInbox onChanged={loadStatus} />}
          {tab === "tests" && <TestResults />}
          {tab === "devices" && <Devices />}
        </div>
      </main>

      <nav
        role="tablist"
        className="fixed inset-x-0 bottom-0 flex border-t border-zinc-200 bg-white pb-[env(safe-area-inset-bottom)] dark:border-zinc-800 dark:bg-zinc-900"
      >
        {TABS.map((t) => (
          <button
            key={t.id}
            type="button"
            role="tab"
            data-testid={`tab-${t.id}`}
            aria-selected={tab === t.id}
            onClick={() => setTab(t.id)}
            className={`min-h-16 flex-1 font-medium ${
              tab === t.id ? "text-indigo-600 dark:text-indigo-400" : "text-zinc-500 dark:text-zinc-400"
            }`}
          >
            {t.label}
            {t.id === "patterns" && pending > 0 && (
              <span data-testid="pending-badge" className="ml-1 rounded-full bg-red-600 px-1.5 text-[length:calc(0.75rem*var(--cs-text,1))] leading-[calc(1rem*var(--cs-text,1))] text-white">
                {pending}
              </span>
            )}
          </button>
        ))}
      </nav>
    </div>
  );
}
