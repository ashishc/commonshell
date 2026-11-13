import { Brain, Clock, MessageSquare, Settings, Users } from "lucide-react";
import { Logo } from "../components/Logo";

// The phone app's first screen, as it is before the Mac answers: the header, a
// "connecting" state with placeholder rows, and the tab bar. It is rendered to
// HTML at build time (scripts/prerender-shell.mjs), so the page paints at once,
// and the app replaces it when it starts. It has no state and reads nothing
// from the browser, so the same markup comes out on the server.

const TABS = [
  { label: "Sessions", icon: MessageSquare },
  { label: "Schedule", icon: Clock },
  { label: "Memory", icon: Brain },
  { label: "Team", icon: Users },
  { label: "Settings", icon: Settings },
];

export function PhoneShell(): React.JSX.Element {
  return (
    <div className="flex h-full w-full flex-col bg-canvas text-fg">
      <header className="flex h-14 shrink-0 items-center gap-3 border-b border-line bg-canvas/95 pr-2 pl-4">
        <Logo size={26} />
        <div className="flex min-w-0 flex-1 flex-col">
          <span className="text-[length:calc(16px*var(--pf-text,1))] font-semibold tracking-tight">Sessions</span>
          <span className="flex items-center gap-1.5 text-[length:calc(12px*var(--pf-text,1))] text-subtle">
            <span className="size-1.5 rounded-full bg-accent pf-pulse" aria-hidden="true" />
            Connecting to your Mac…
          </span>
        </div>
      </header>

      <main className="flex min-h-0 w-full flex-1 flex-col gap-3 overflow-hidden px-4 pt-4">
        {[0, 1, 2].map((i) => (
          <div key={i} className="flex flex-col gap-2 rounded-2xl border border-line bg-surface px-4 py-3.5">
            <span className="h-3.5 w-3/5 rounded bg-raised" />
            <span className="h-2.5 w-2/5 rounded bg-raised" />
          </div>
        ))}
      </main>

      <nav className="flex shrink-0 border-t border-line bg-surface/95 px-2 pt-1.5 pb-[calc(env(safe-area-inset-bottom)+0.375rem)]">
        {TABS.map(({ label, icon: Icon }, i) => (
          <div key={label} className="flex min-w-0 flex-1 flex-col items-center gap-1 py-1">
            <span className={`grid h-7 w-14 place-items-center rounded-full ${i === 0 ? "bg-accent-soft text-fg" : "text-subtle"}`}>
              <Icon size={20} strokeWidth={i === 0 ? 2.1 : 1.8} />
            </span>
            <span className={`text-[length:calc(11px*var(--pf-text,1))] leading-none ${i === 0 ? "font-semibold text-fg" : "font-medium text-subtle"}`}>{label}</span>
          </div>
        ))}
      </nav>
    </div>
  );
}
