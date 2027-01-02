import { ChevronLeft } from "lucide-react";
import { Suspense, lazy, useEffect, useRef, useState } from "react";
import { APPS, app, type AppId } from "../apps";
import { sessions, type SessionInfo, type Settings } from "../sessions";
import { DashboardStrip } from "./DashboardStrip";
import { ErrorBoundary } from "./ErrorBoundary";
import { openKnowledgeOn } from "./KnowledgePanel";
import { ScreenHeader } from "./PhoneUi";

// The phone's Apps tab: every screen from `APPS` that isn't a bottom tab of
// its own, as tiles under today's numbers, and each one full screen with a way
// back. `SCREENS` must name every app, so a new one opens here as well.

const FilesPanel = lazy(() => import("./FilesPanel").then((m) => ({ default: m.FilesPanel })));
const PhoneMemory = lazy(() => import("./PhoneMemory").then((m) => ({ default: m.PhoneMemory })));
const PhoneTeam = lazy(() => import("./PhoneTeam").then((m) => ({ default: m.PhoneTeam })));
const PhoneSchedule = lazy(() => import("./PhoneSchedule").then((m) => ({ default: m.PhoneSchedule })));
const AssistantPanel = lazy(() => import("./AssistantPanel").then((m) => ({ default: m.AssistantPanel })));
const ProjectsPanel = lazy(() => import("./ProjectsPanel").then((m) => ({ default: m.ProjectsPanel })));
const SettingsPanel = lazy(() => import("./SettingsPanel").then((m) => ({ default: m.SettingsPanel })));

interface Ctx {
  macName: string;
  active: SessionInfo | null;
  open: (id: AppId) => void;
  /** Show a session in the Sessions tab. */
  onSession?: (id: string) => void;
}

/** How each app opens on the phone. `full` screens bring their own title. */
const SCREENS: Record<AppId, { full?: boolean; render: (c: Ctx) => React.ReactNode }> = {
  assistant: {
    render: (c) => (
      <div className="absolute inset-0">
        <AssistantPanel phone onSession={c.onSession} />
      </div>
    ),
  },
  projects: { render: () => <ProjectsPanel phone /> },
  schedule: { full: true, render: (c) => <PhoneSchedule onOpenSettings={() => c.open("settings")} /> },
  memory: { full: true, render: () => <PhoneMemory /> },
  team: { full: true, render: () => <PhoneTeam /> },
  files: {
    render: (c) =>
      c.active ? (
        <div className="absolute inset-0">
          <FilesPanel session={c.active} layout="phone" />
        </div>
      ) : (
        <p className="px-5 py-10 text-center text-[length:calc(14px*var(--cs-text,1))] text-dim">Open a session to see its folder's files.</p>
      ),
  },
  usage: { full: true, render: () => <PhoneMemory /> },
  settings: { render: (c) => <PhoneSettingsApp macName={c.macName} /> },
};

export function AppsHome(props: { onOpen: (id: AppId) => void }): React.JSX.Element {
  return (
    <div data-testid="phone-apps" className="mx-auto flex w-full max-w-xl flex-col gap-6 px-4 pb-10">
      <ScreenHeader title="Apps" subtitle="Everything else on your Mac's Commonshell" />
      <DashboardStrip />
      <div className="grid grid-cols-4 gap-x-2 gap-y-5">
        {APPS.filter((a) => !a.tab).map((a) => (
          <button
            key={a.id}
            type="button"
            data-testid={`phone-app-${a.id}`}
            onClick={() => props.onOpen(a.id)}
            className="flex min-w-0 flex-col items-center gap-1.5 active:opacity-70"
          >
            <span className="grid size-14 place-items-center rounded-2xl border border-line bg-surface text-fg shadow-card">
              <a.icon size={24} strokeWidth={1.8} />
            </span>
            <span className="max-w-full truncate text-[length:min(calc(12px*var(--cs-text,1)),14px)] font-medium">{a.label}</span>
          </button>
        ))}
      </div>
    </div>
  );
}

/** One app, full screen. Screens without a title of their own get one here. */
export function AppScreen(props: { id: AppId; macName: string; active: SessionInfo | null; onBack: () => void; onOpen: (id: AppId) => void; onSession?: (id: string) => void }): React.JSX.Element {
  const s = SCREENS[props.id];
  const info = app(props.id);
  // Usage opens Memory on its token view.
  if (props.id === "usage") openKnowledgeOn("usage");
  const tab = !!info.tab;
  return (
    <div data-testid={`phone-app-screen-${props.id}`} className="absolute inset-0 flex flex-col bg-canvas">
      {!tab && (
        <div className="flex shrink-0 items-center gap-1 px-2 pt-2">
          <button
            type="button"
            data-testid="phone-app-back"
            onClick={props.onBack}
            className="flex items-center gap-0.5 rounded-lg py-1.5 pr-3 pl-1 text-[length:calc(15px*var(--cs-text,1))] font-medium text-dim active:bg-raised"
          >
            <ChevronLeft size={20} strokeWidth={2} />
            Apps
          </button>
        </div>
      )}
      <div className="relative min-h-0 flex-1 overflow-y-auto pt-1">
        {!s.full && !tab && props.id !== "files" && (
          <div className="px-4 pb-4">
            <ScreenHeader title={info.label} subtitle={info.hint} />
          </div>
        )}
        <ErrorBoundary label={info.label} resetKey={props.id}>
          <Suspense
            fallback={
              <div className="mx-auto flex w-full max-w-xl flex-col gap-4 px-4 pt-2" aria-hidden="true">
                <div className="h-[84px] animate-pulse rounded-xl border border-line bg-surface" />
                <div className="h-32 animate-pulse rounded-xl border border-line bg-surface" />
              </div>
            }
          >
            {s.render({ macName: props.macName, active: props.active, open: props.onOpen, onSession: props.onSession })}
          </Suspense>
        </ErrorBoundary>
      </div>
    </div>
  );
}

/** Settings → every desktop section, for the Mac this phone is paired with. */
function PhoneSettingsApp(props: { macName: string }): React.JSX.Element {
  const [settings, setSettings] = useState<Settings | null>(null);
  const [error, setError] = useState<string | null>(null);
  const settingsRef = useRef<Settings | null>(null);
  const saveQueueRef = useRef<Promise<void>>(Promise.resolve());
  const saveSeqRef = useRef(0);
  const applySettings = (next: Settings) => {
    settingsRef.current = next;
    setSettings(next);
  };
  useEffect(() => {
    sessions
      .list()
      .then((r) => {
        if (saveSeqRef.current === 0) applySettings(r.settings);
      })
      .catch((e) => setError(String(e)));
  }, []);
  const save = (next: Settings): Promise<void> => {
    const seq = ++saveSeqRef.current;
    applySettings(next);
    let failure: unknown = null;
    const run = saveQueueRef.current.then(async () => {
      try {
        const r = await sessions.setSettings(next);
        if (saveSeqRef.current === seq) applySettings(r.settings);
      } catch (e) {
        failure = e;
        if (saveSeqRef.current === seq) {
          void sessions
            .list()
            .then((r) => {
              if (saveSeqRef.current === seq) applySettings(r.settings);
            })
            .catch(() => {});
        }
      }
    });
    saveQueueRef.current = run;
    return run.then(() => {
      if (failure !== null) throw failure;
    });
  };
  if (!settings) return <p className="px-5 py-10 text-center text-[length:calc(14px*var(--cs-text,1))] text-dim">{error ?? "Loading settings…"}</p>;
  return (
    <SettingsPanel
      settings={settings}
      phone={{ macName: props.macName }}
      onSave={save}
      onPatch={(patch) => {
        const cur = settingsRef.current;
        if (!cur) return;
        return save({ ...cur, ...patch }).catch((e) => setError(String(e)));
      }}
      onClose={() => {}}
    />
  );
}
