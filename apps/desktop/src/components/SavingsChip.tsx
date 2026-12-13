import { Clock, Coins } from "lucide-react";
import { memo } from "react";
import { ActiveClock, useDashboardSummary } from "./DashboardStrip";
import { savedDetail, tokens } from "./UsagePanel";

// The two counters from the dashboard, small enough for a session list: the
// active time today (it ticks while a session is working) and the tokens saved.

export const SavingsChip = memo(function SavingsChip(): React.JSX.Element | null {
  const { data } = useDashboardSummary();
  if (!data) return null;
  const saved = data.today.saved_est_tokens;
  return (
    <span
      data-testid="session-counter"
      title={`Estimated ${tokens(saved)} tokens saved today: ${savedDetail(data.today)}`}
      className="inline-flex shrink-0 items-center gap-2.5 rounded-full border border-line bg-surface px-2.5 py-1 text-[length:calc(11.5px*var(--cs-text,1))] font-medium text-dim tabular-nums"
    >
      <span data-testid="session-counter-active" className="inline-flex items-center gap-1">
        <Clock size={12} strokeWidth={2} aria-hidden="true" />
        <ActiveClock />
      </span>
      <span data-testid="session-counter-saved" className="inline-flex items-center gap-1">
        <Coins size={12} strokeWidth={2} aria-hidden="true" />
        ≈ {tokens(saved)} est. saved today
      </span>
    </span>
  );
});

/**
 * The estimated tokens Commonshell saved, all time, for the title bar: what
 * it's for, in plain sight. Hidden until there's something to show.
 */
export const TokensSavedButton = memo(function TokensSavedButton(props: { onClick: () => void }): React.JSX.Element | null {
  const { data } = useDashboardSummary();
  const total = data?.total.saved_est_tokens ?? 0;
  if (!data || total <= 0) return null;
  const today = data.today.saved_est_tokens;
  return (
    <button
      type="button"
      data-testid="tokens-saved"
      onClick={props.onClick}
      title={`Estimated ${tokens(total)} tokens saved all time (${tokens(today)} today): ${savedDetail(data.total)}. Click for the details.`}
      className="hidden h-7 shrink-0 items-center gap-1.5 rounded-md px-2 text-[length:calc(12.5px*var(--cs-text,1))] font-medium text-ok tabular-nums transition-colors hover:bg-raised min-[1000px]:flex"
    >
      <Coins size={14} strokeWidth={1.8} aria-hidden="true" />
      ≈ {tokens(total)} est. saved all time
    </button>
  );
});
