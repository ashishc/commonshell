import { Clock, Coins } from "lucide-react";
import { clock, useDashboard } from "./DashboardStrip";
import { tokens } from "./UsagePanel";

// The two counters from the dashboard, small enough for a session list: the
// active time today (it ticks while a session is working) and the tokens saved.

export function SavingsChip(): React.JSX.Element | null {
  const { data, active } = useDashboard();
  if (!data) return null;
  const saved = data.today.saved_est_tokens;
  return (
    <span
      data-testid="session-counter"
      title={`Active today ${clock(active)} · about ${tokens(saved)} tokens saved today (an estimate)`}
      className="inline-flex shrink-0 items-center gap-2.5 rounded-full border border-line bg-surface px-2.5 py-1 text-[length:calc(11.5px*var(--pf-text,1))] font-medium text-dim tabular-nums"
    >
      <span data-testid="session-counter-active" className="inline-flex items-center gap-1">
        <Clock size={12} strokeWidth={2} aria-hidden="true" />
        {clock(active)}
      </span>
      <span data-testid="session-counter-saved" className="inline-flex items-center gap-1">
        <Coins size={12} strokeWidth={2} aria-hidden="true" />
        {tokens(saved)} saved
      </span>
    </span>
  );
}
