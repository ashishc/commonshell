import { ArrowDownToLine, RefreshCw } from "lucide-react";
import { useState } from "react";
import { busySessionCount, checkForUpdate, installUpdate, useUpdate } from "../update";
import { Card } from "./SettingsPanel";

/**
 * Installs the ready update. When sessions are still working, the first press only
 * asks for a second press: restarting stops them mid-turn (they reopen and resume).
 */
function useInstall(): { armed: boolean; install: () => Promise<void> } {
  const [armed, setArmed] = useState(false);
  const install = async () => {
    if (!armed && (await busySessionCount()) > 0) {
      setArmed(true);
      return;
    }
    setArmed(false);
    await installUpdate();
  };
  return { armed, install };
}

/** Title bar button (top right): shown only while a new version is ready or downloading. Its tooltip has the release notes. */
export function UpdateButton(): React.JSX.Element | null {
  const update = useUpdate();
  const { armed, install } = useInstall();
  if (update.status !== "available" && update.status !== "installing") return null;

  const installing = update.status === "installing";
  const percent =
    installing && update.total ? Math.min(100, Math.round((update.downloaded / update.total) * 100)) : null;
  const label = installing
    ? percent === null
      ? "Downloading update"
      : `Downloading ${percent}%`
    : armed
      ? "Restart to update"
      : `Update to ${update.version}`;

  return (
    <button
      type="button"
      data-testid="update-button"
      onClick={() => void install()}
      disabled={installing}
      title={
        armed
          ? "Working sessions stop now. Each one reopens and resumes after the restart."
          : `Install version ${update.version} and restart${update.status === "available" && update.notes ? `\n\nWhat's new:\n${update.notes}` : ""}`
      }
      className="ml-1.5 flex h-7 shrink-0 items-center gap-1.5 rounded-md bg-accent px-2.5 text-[length:calc(12.5px*var(--cs-text,1))] font-semibold text-accent-fg transition-colors hover:opacity-90 disabled:opacity-70"
    >
      <ArrowDownToLine size={14} strokeWidth={2} />
      <span className="whitespace-nowrap">{label}</span>
    </button>
  );
}

/** Settings → About: current version, a manual check, and the install. */
export function UpdateCard(props: { version: string | null }): React.JSX.Element {
  const update = useUpdate();
  const { armed, install } = useInstall();
  const checking = update.status === "checking";
  const installing = update.status === "installing";

  let text = props.version ? `You have version ${props.version}.` : "Checks for new versions here.";
  if (checking) text = "Checking for updates…";
  if (update.status === "upToDate") text = `You have the latest version${props.version ? ` (${props.version})` : ""}.`;
  if (update.status === "available") {
    text = `Version ${update.version} is ready. Open sessions reopen and resume after the restart.`;
  }
  if (installing) {
    const percent = update.total ? Math.min(100, Math.round((update.downloaded / update.total) * 100)) : null;
    text = `Downloading version ${update.version}${percent === null ? "" : ` (${percent}%)`}. The app restarts when it is done.`;
  }

  return (
    <Card title="Software update">
      <div data-testid="update-card" className="flex flex-col gap-3 px-4 py-3.5">
        <p className="text-[length:calc(13.5px*var(--cs-text,1))] leading-relaxed text-fg" role="status">
          {text}
        </p>
        {armed && (
          <p className="text-[length:calc(12.5px*var(--cs-text,1))] leading-relaxed text-dim">
            Sessions are still working. Restarting stops them now; they reopen and resume afterwards.
          </p>
        )}
        {update.status === "available" && update.notes && (
          <pre className="max-h-40 overflow-auto rounded-md bg-raised p-3 font-sans text-[length:calc(12.5px*var(--cs-text,1))] leading-relaxed whitespace-pre-wrap text-dim">
            {update.notes}
          </pre>
        )}
        {update.status === "error" && (
          <p className="text-[length:calc(12.5px*var(--cs-text,1))] leading-relaxed text-danger">Could not update: {update.message}</p>
        )}
        <div className="flex flex-wrap gap-2">
          <button
            type="button"
            data-testid="update-check"
            onClick={() => void checkForUpdate(true)}
            disabled={checking || installing}
            className="flex items-center gap-1.5 rounded-md border border-line bg-raised px-3 py-1.5 text-[length:calc(13px*var(--cs-text,1))] text-fg transition-colors hover:bg-line disabled:opacity-60"
          >
            <RefreshCw size={14} strokeWidth={1.8} className={checking ? "animate-spin" : ""} />
            Check for updates
          </button>
          {update.status === "available" && (
            <button
              type="button"
              data-testid="update-install"
              onClick={() => void install()}
              className="flex items-center gap-1.5 rounded-md bg-accent px-3 py-1.5 text-[length:calc(13px*var(--cs-text,1))] font-semibold text-accent-fg transition-opacity hover:opacity-90"
            >
              <ArrowDownToLine size={14} strokeWidth={2} />
              {armed ? "Restart and update" : `Install ${update.version} and restart`}
            </button>
          )}
        </div>
      </div>
    </Card>
  );
}
