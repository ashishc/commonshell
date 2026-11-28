import { useEffect, useState } from "react";
import { X } from "lucide-react";
import { setup, setupAvailable } from "../setup";

/**
 * Shown at start when neither Claude Code nor Kiro CLI is installed: sessions
 * have nothing to run. Checks once (desktop only); "Set up" opens the Setup card.
 */
export function NoAgentBanner(props: { claudePath: string | null; onSetUp: () => void }): React.JSX.Element | null {
  const [missing, setMissing] = useState(false);
  useEffect(() => {
    if (!setupAvailable) return;
    let alive = true;
    setup
      .status(props.claudePath)
      .then((s) => alive && setMissing(!s.claude.found && !s.kiro?.found))
      .catch(() => {});
    return () => {
      alive = false;
    };
    // Once per launch: changing the Claude path later is handled by the Setup card.
  }, []);
  if (!missing) return null;
  return (
    <div
      role="alert"
      data-testid="no-agent-cli"
      className="flex items-center justify-between gap-3 border-b border-line bg-warn-soft px-4 py-2 text-[length:calc(12.5px*var(--cs-text,1))] text-fg"
    >
      <span>Neither Claude Code nor Kiro CLI is installed. Sessions need one of them to run.</span>
      <span className="flex shrink-0 items-center gap-2">
        <button
          type="button"
          data-testid="no-agent-setup"
          onClick={() => {
            setMissing(false);
            props.onSetUp();
          }}
          className="rounded-md bg-accent px-2 py-0.5 font-medium text-accent-fg hover:opacity-90"
        >
          Set up
        </button>
        <button type="button" data-testid="no-agent-dismiss" onClick={() => setMissing(false)} aria-label="Dismiss" className="rounded p-0.5 hover:bg-raised">
          <X size={14} strokeWidth={2} />
        </button>
      </span>
    </div>
  );
}
