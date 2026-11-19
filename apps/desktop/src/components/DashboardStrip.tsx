import { Clock, Coins } from "lucide-react";
import { useEffect, useState } from "react";
import { loadUsage, type Usage } from "../knowledge";
import { onSessionEvent, sessionsAvailable } from "../sessions";
import { savedDetail, tokens } from "./UsagePanel";

// The desktop dashboard's two numbers: the tokens Commonshell saved today, and
// the active time today, which ticks while a session is working. The usage
// figures are re-read from the transcripts every minute; the timer counts
// between reads.

/** Re-read the transcripts this often (the backend also caches for a minute). */
const READ_EVERY = 60_000;

/** How many sessions are working right now (their status is `busy`). */
export function useWorkingNow(): number {
  const [busy, setBusy] = useState<ReadonlySet<string>>(new Set());
  useEffect(() => {
    if (!sessionsAvailable) return;
    return onSessionEvent((e) => {
      if (e.type !== "status") return;
      setBusy((cur) => {
        const working = e.status === "busy";
        if (working === cur.has(e.id)) return cur;
        const next = new Set(cur);
        if (working) next.add(e.id);
        else next.delete(e.id);
        return next;
      });
    });
  }, []);
  return busy.size;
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

/** Today's usage, read every minute, and the active time with its live tick. */
export function useDashboard(): { data: Usage | null; failed: boolean; working: number; active: number } {
  const [data, setData] = useState<Usage | null>(null);
  const [failed, setFailed] = useState(false);
  const working = useWorkingNow();
  const [extra, setExtra] = useState(0);

  useEffect(() => {
    const read = () =>
      loadUsage()
        .then((u) => {
          setData(u);
          setFailed(false);
        })
        .catch(() => setFailed(true));
    read();
    const id = setInterval(read, READ_EVERY);
    return () => clearInterval(id);
  }, []);

  // A fresh reading already counts what the timer had added: start again from it.
  const base = data?.today.active_secs ?? 0;
  useEffect(() => {
    setExtra(0);
  }, [base]);

  // While a session is working, the timer runs.
  useEffect(() => {
    if (working === 0) return;
    const id = setInterval(() => setExtra((e) => e + 1), 1000);
    return () => clearInterval(id);
  }, [working]);

  return { data, failed, working, active: base + extra };
}

export function DashboardStrip(): React.JSX.Element | null {
  const { data, failed, working, active } = useDashboard();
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
        title="Caches kept warm across a break are measured from Claude's own usage records, in input tokens' worth (a cache read costs a tenth of an input token, a rebuild 1.25). Each web lookup answered from memory counts as one search that didn't run, at about 1,500 tokens."
        className="flex flex-col gap-1 rounded-xl border border-line bg-surface px-3.5 py-3"
      >
        <span className="flex items-center gap-1.5 text-[length:calc(12px*var(--cs-text,1))] font-medium text-dim">
          <Coins size={15} /> Tokens saved today
        </span>
        <span data-testid="dashboard-saved-value" className="text-[length:calc(24px*var(--cs-text,1))] leading-tight font-semibold tracking-tight tabular-nums">
          {tokens(saved)}
        </span>
        <span className="text-[length:calc(11.5px*var(--cs-text,1))] leading-snug text-subtle">
          {savedDetail(today)} · {tokens(data.total.saved_est_tokens)} all time
        </span>
      </div>
      <div data-testid="dashboard-active" className="flex flex-col gap-1 rounded-xl border border-line bg-surface px-3.5 py-3">
        <span className="flex items-center gap-1.5 text-[length:calc(12px*var(--cs-text,1))] font-medium text-dim">
          <Clock size={15} /> Active today
        </span>
        <span data-testid="dashboard-active-value" className="text-[length:calc(24px*var(--cs-text,1))] leading-tight font-semibold tracking-tight tabular-nums">
          {clock(active)}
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
}
