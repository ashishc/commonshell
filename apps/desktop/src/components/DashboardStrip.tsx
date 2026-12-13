import { Clock, Coins } from "lucide-react";
import { memo, useEffect, useState } from "react";
import { awaitColdKnowledge, isColdKnowledgeLoading, loadUsageSummary, peekUsageSummary, subscribeUsage, type Usage } from "../knowledge";
import { onSessionEvent, sessionsAvailable } from "../sessions";
import { savedDetail, tokens } from "./UsagePanel";

// The dashboard's two numbers: the tokens Commonshell saved today, and the
// active time today, which ticks while a session is working. One shared store
// serves DashboardStrip, SavingsChip, and TokensSavedButton using the compact
// usage summary (~0.8 KB instead of full day/tab arrays) and isolates the 1 s
// active-time tick so parent cards do not re-render every second on mobile.

/** Re-read the transcripts this often (the backend also caches for a minute). */
const READ_EVERY = 60_000;

interface SummaryState {
  data: Usage | null;
  failed: boolean;
  working: number;
}

const busyIds = new Set<string>();
let storeData: Usage | null = peekUsageSummary();
let storeFailed = false;
let storeExtra = 0;
let lastBase = storeData?.today.active_secs ?? 0;

let pollTimer: ReturnType<typeof setInterval> | null = null;
let tickTimer: ReturnType<typeof setInterval> | null = null;
let unsubEvents: (() => void) | null = null;
let unsubUsage: (() => void) | null = null;
let visHandler: (() => void) | null = null;

const summaryListeners = new Set<() => void>();
const tickListeners = new Set<() => void>();
let summarySnap: SummaryState = { data: storeData, failed: storeFailed, working: 0 };
let activeSnap = lastBase;

function emitSummary(): void {
  const base = storeData?.today.active_secs ?? 0;
  if (base !== lastBase) {
    lastBase = base;
    storeExtra = 0;
  }
  summarySnap = { data: storeData, failed: storeFailed, working: busyIds.size };
  activeSnap = base + storeExtra;
  for (const fn of summaryListeners) fn();
  for (const fn of tickListeners) fn();
}

function emitTick(): void {
  activeSnap = lastBase + storeExtra;
  for (const fn of tickListeners) fn();
}

function syncTick(): void {
  if (busyIds.size > 0 && tickListeners.size > 0) {
    if (!tickTimer) {
      tickTimer = setInterval(() => {
        storeExtra += 1;
        emitTick();
      }, 1000);
    }
  } else if (tickTimer) {
    clearInterval(tickTimer);
    tickTimer = null;
  }
}

function readSummary(): void {
  if (typeof document !== "undefined" && document.hidden) return;
  const run = async () => {
    // Let a cold Learnings screen load first so `usage` doesn't head-of-line
    // block `knowledge` on older Macs with serial RPC handling.
    if (isColdKnowledgeLoading()) await awaitColdKnowledge();
    if (refCount === 0 || (typeof document !== "undefined" && document.hidden)) return;
    const u = await loadUsageSummary();
    storeData = u;
    storeFailed = false;
    emitSummary();
  };
  run().catch(() => {
    storeFailed = true;
    emitSummary();
  });
}

let refCount = 0;
function retainStore(): () => void {
  const first = refCount === 0;
  refCount++;
  if (first) {
    // Re-check persisted SWR cache in case storage became ready after module load.
    if (!storeData) {
      const peeked = peekUsageSummary();
      if (peeked) {
        storeData = peeked;
        lastBase = peeked.today.active_secs ?? 0;
        summarySnap = { data: storeData, failed: false, working: busyIds.size };
        activeSnap = lastBase + storeExtra;
      }
    }
    if (sessionsAvailable) {
      unsubEvents = onSessionEvent((e) => {
        if (e.type !== "status") return;
        const working = e.status === "busy";
        if (working === busyIds.has(e.id)) return;
        if (working) busyIds.add(e.id);
        else busyIds.delete(e.id);
        syncTick();
        emitSummary();
      });
    }
    unsubUsage = subscribeUsage((u) => {
      storeData = u;
      storeFailed = false;
      emitSummary();
    });
    readSummary();
    pollTimer = setInterval(readSummary, READ_EVERY);
    if (typeof document !== "undefined") {
      visHandler = () => {
        if (!document.hidden) readSummary();
      };
      document.addEventListener("visibilitychange", visHandler);
    }
  }
  syncTick();
  return () => {
    refCount = Math.max(0, refCount - 1);
    syncTick();
    if (refCount === 0) {
      if (pollTimer) {
        clearInterval(pollTimer);
        pollTimer = null;
      }
      if (tickTimer) {
        clearInterval(tickTimer);
        tickTimer = null;
      }
      unsubEvents?.();
      unsubEvents = null;
      unsubUsage?.();
      unsubUsage = null;
      if (visHandler && typeof document !== "undefined") {
        document.removeEventListener("visibilitychange", visHandler);
        visHandler = null;
      }
    }
  };
}

/** How many sessions are working right now (their status is `busy`). */
export function useWorkingNow(): number {
  return useDashboardSummary().working;
}

/** Seconds as `1h 04m` or `12m 05s`. */
export function clock(total: number): string {
  const s = Math.floor(total);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = s % 60;
  if (h > 0) return `${h}h ${String(m).padStart(2, "0")}m`;
  return `${m}m ${String(sec).padStart(2, "0")}s`;
}

/** Summary-only subscription (does not re-render every second while sessions are working). */
export function useDashboardSummary(): SummaryState {
  const [state, setState] = useState<SummaryState>(() => summarySnap);
  useEffect(() => {
    const onChange = () => setState(summarySnap);
    summaryListeners.add(onChange);
    const release = retainStore();
    setState(summarySnap);
    return () => {
      summaryListeners.delete(onChange);
      release();
    };
  }, []);
  return state;
}

/** Isolated 1-second active time subscription so ticking never re-renders whole cards. */
export function useActiveSeconds(): number {
  const [active, setActive] = useState<number>(() => activeSnap);
  useEffect(() => {
    const onTick = () => setActive(activeSnap);
    tickListeners.add(onTick);
    const release = retainStore();
    setActive(activeSnap);
    return () => {
      tickListeners.delete(onTick);
      release();
    };
  }, []);
  return active;
}

/** Today's usage, read every minute, and the active time with its live tick. */
export function useDashboard(): { data: Usage | null; failed: boolean; working: number; active: number } {
  const summary = useDashboardSummary();
  const active = useActiveSeconds();
  return { ...summary, active };
}

export const ActiveClock = memo(function ActiveClock(): React.JSX.Element {
  const active = useActiveSeconds();
  return <>{clock(active)}</>;
});

export const DashboardStrip = memo(function DashboardStrip(): React.JSX.Element | null {
  const { data, failed, working } = useDashboardSummary();
  if (!data) {
    return failed ? null : (
      <div className="h-[84px] animate-pulse rounded-xl border border-line bg-surface" aria-hidden="true" />
    );
  }

  const today = data.today;
  const saved = today.saved_est_tokens;
  return (
    <div data-testid="dashboard-strip" className="grid grid-cols-2 gap-3">
      <div
        data-testid="dashboard-saved"
        title="Estimate from recorded events: ~3,000 tokens per memory reuse (recall, search, or failure hint), ~2,000 per .side test run, and ~1,500 per web lookup answered from memory, plus any caches kept warm across breaks (measured from Claude's usage records)."
        className="flex flex-col gap-1 rounded-xl border border-line bg-surface px-3.5 py-3"
      >
        <span className="flex items-center gap-1.5 text-[length:calc(12px*var(--cs-text,1))] font-medium text-dim">
          <Coins size={15} /> Estimated tokens saved today
        </span>
        <span data-testid="dashboard-saved-value" className="text-[length:calc(24px*var(--cs-text,1))] leading-tight font-semibold tracking-tight tabular-nums">
          ≈ {tokens(saved)}
        </span>
        <span className="text-[length:calc(11.5px*var(--cs-text,1))] leading-snug text-subtle">
          {savedDetail(today)} · ≈ {tokens(data.total.saved_est_tokens)} all time
        </span>
      </div>
      <div data-testid="dashboard-active" className="flex flex-col gap-1 rounded-xl border border-line bg-surface px-3.5 py-3">
        <span className="flex items-center gap-1.5 text-[length:calc(12px*var(--cs-text,1))] font-medium text-dim">
          <Clock size={15} /> Active today
        </span>
        <span data-testid="dashboard-active-value" className="text-[length:calc(24px*var(--cs-text,1))] leading-tight font-semibold tracking-tight tabular-nums">
          <ActiveClock />
        </span>
        <span className="flex items-center gap-1.5 text-[length:calc(11.5px*var(--cs-text,1))] leading-snug text-subtle">
          {working > 0 ? (
            <>
              <span className="size-1.5 rounded-full bg-accent cs-pulse" aria-hidden="true" />
              <span data-testid="dashboard-working">
                {working === 1 ? "1 session working now" : `${working} sessions working now`}
              </span>
            </>
          ) : (
            "time agents worked and you were in a session"
          )}
        </span>
      </div>
    </div>
  );
});
