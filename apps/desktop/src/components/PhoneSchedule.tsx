import { Clock, Plus } from "lucide-react";
import { useEffect, useState } from "react";
import { type Repeat, type Schedule, type ScheduleSettings, type ScheduleState, schedules } from "../schedule";
import { Field, PrimaryButton, ScreenHeader, Section, Segmented, Sheet, phoneInput } from "./PhoneUi";

// The phone's Schedule tab: scheduled agent sessions, read and changed on the Mac
// over the link. Each one starts an agent with a prompt, now or on a schedule,
// and closes once the agent has been idle.

const IDLE = [5, 15, 30, 60];

const pad = (n: number) => String(n).padStart(2, "0");

/** The next whole hour, as a `datetime-local` value. */
function nextHour(): string {
  const d = new Date();
  d.setMinutes(0, 0, 0);
  d.setHours(d.getHours() + 1);
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

function fromLocal(value: string): string | null {
  const at = new Date(value);
  return value && !Number.isNaN(at.getTime()) ? at.toISOString() : null;
}

function when(iso: string): string {
  return new Date(iso).toLocaleString(undefined, { weekday: "short", hour: "numeric", minute: "2-digit", month: "short", day: "numeric" });
}

const STATE: Record<ScheduleState, { label: string; tone: string }> = {
  pending: { label: "Waiting", tone: "bg-raised text-dim" },
  running: { label: "Running", tone: "bg-accent-soft text-fg" },
  done: { label: "Done", tone: "bg-raised text-subtle" },
  failed: { label: "Didn't start", tone: "bg-danger-soft text-danger" },
};

const REPEAT: Record<Repeat, string> = { once: "Once", daily: "Every day", weekdays: "Weekdays" };

export function PhoneSchedule(props: { onOpenSettings: () => void }): React.JSX.Element {
  const [list, setList] = useState<Schedule[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const [settings, setSettings] = useState<ScheduleSettings | null>(null);

  const load = () =>
    schedules
      .list()
      .then((items) => {
        setList(items);
        setError(null);
      })
      .catch((e) => setError(String(e)));

  useEffect(() => {
    void load();
    schedules.settings().then(setSettings).catch(() => {});
    const id = setInterval(() => void load(), 8_000);
    return () => clearInterval(id);
  }, []);

  const cancel = async (id: string) => {
    try {
      await schedules.cancel(id);
      await load();
    } catch (e) {
      setError(String(e));
    }
  };

  const running = list?.filter((s) => s.state === "running") ?? [];
  const upcoming = list?.filter((s) => s.state === "pending") ?? [];
  const recent = list?.filter((s) => s.state === "done" || s.state === "failed").slice(0, 10) ?? [];

  return (
    <div data-testid="phone-schedule" className="mx-auto flex w-full max-w-xl flex-col gap-6 px-4 pb-10">
      <ScreenHeader
        title="Schedule"
        subtitle="Start an agent with a prompt, now or later. It closes by itself once it has been idle."
      >
        <button
          type="button"
          onClick={props.onOpenSettings}
          className="mt-1 shrink-0 rounded-full px-3 py-1.5 text-[length:calc(13px*var(--cs-text,1))] font-medium text-dim active:bg-raised"
        >
          Settings
        </button>
      </ScreenHeader>

      {settings && !settings.enabled && (
        <p className="rounded-2xl bg-raised px-4 py-3 text-[length:calc(13px*var(--cs-text,1))] leading-relaxed text-dim">
          Scheduling is paused on your Mac. New schedules wait until it is turned back on in Settings.
        </p>
      )}

      <PrimaryButton testid="schedule-new" onClick={() => setAdding(true)}>
        <Plus size={18} strokeWidth={2.2} />
        New scheduled session
      </PrimaryButton>

      {error && <p className="rounded-2xl bg-danger-soft px-4 py-3 text-[length:calc(13px*var(--cs-text,1))] text-danger">{error}</p>}

      {list === null && !error && <p className="text-center text-[length:calc(13px*var(--cs-text,1))] text-subtle">Loading…</p>}

      {list?.length === 0 && (
        <div className="flex flex-col items-center gap-2 rounded-2xl border border-line bg-surface px-6 py-10 text-center">
          <span className="grid size-11 place-items-center rounded-full bg-accent-soft text-accent-ink">
            <Clock size={20} />
          </span>
          <p className="text-[length:calc(15px*var(--cs-text,1))] font-medium">Nothing scheduled</p>
          <p className="text-[length:calc(13px*var(--cs-text,1))] leading-relaxed text-subtle">Give the agent a task and a time. It will work on it while you're away.</p>
        </div>
      )}

      {running.length > 0 && (
        <Section label="Running">
          {running.map((s) => (
            <ScheduleRow key={s.id} s={s} onCancel={() => void cancel(s.id)} />
          ))}
        </Section>
      )}
      {upcoming.length > 0 && (
        <Section label="Upcoming">
          {upcoming.map((s) => (
            <ScheduleRow key={s.id} s={s} onCancel={() => void cancel(s.id)} />
          ))}
        </Section>
      )}
      {recent.length > 0 && (
        <Section label="Recent">
          {recent.map((s) => (
            <ScheduleRow key={s.id} s={s} />
          ))}
        </Section>
      )}

      {adding && (
        <AddSchedule
          settings={settings}
          onClose={() => setAdding(false)}
          onAdded={async () => {
            setAdding(false);
            await load();
          }}
        />
      )}
    </div>
  );
}

function ScheduleRow(props: { s: Schedule; onCancel?: () => void }): React.JSX.Element {
  const { s } = props;
  const tone = STATE[s.state];
  const meta = [
    s.repeat !== "once" && s.time_of_day ? `${REPEAT[s.repeat]} at ${s.time_of_day}` : null,
    s.state === "pending" && s.start_at ? `Next ${when(s.start_at)}` : null,
    s.state === "pending" && !s.start_at ? "Starts now" : null,
    s.state === "running" ? `Closes after ${s.idle_minutes} idle min` : null,
    s.state === "done" || s.state === "failed" ? s.note : null,
  ].filter(Boolean);
  return (
    <div data-testid="schedule-item" className="flex items-start gap-3 px-4 py-3.5">
      <div className="flex min-w-0 flex-1 flex-col gap-1">
        <span className="line-clamp-2 text-[length:calc(14.5px*var(--cs-text,1))] leading-snug font-medium">{s.prompt}</span>
        <span className="truncate font-mono text-[length:calc(11.5px*var(--cs-text,1))] text-subtle">{s.cwd}</span>
        {meta.length > 0 && <span className="text-[length:calc(12px*var(--cs-text,1))] leading-snug text-dim">{meta.join(" · ")}</span>}
      </div>
      <div className="flex shrink-0 flex-col items-end gap-2">
        <span className={`rounded-full px-2.5 py-1 text-[length:calc(11.5px*var(--cs-text,1))] font-medium ${tone.tone}`}>{tone.label}</span>
        {props.onCancel && (
          <button type="button" onClick={props.onCancel} className="text-[length:calc(12.5px*var(--cs-text,1))] font-medium text-dim active:text-fg">
            {s.state === "running" ? "Stop" : "Cancel"}
          </button>
        )}
      </div>
    </div>
  );
}

function AddSchedule(props: { settings: ScheduleSettings | null; onClose: () => void; onAdded: () => Promise<void> }): React.JSX.Element {
  const [prompt, setPrompt] = useState("");
  const [folder, setFolder] = useState("");
  const [start, setStart] = useState<"now" | "once" | Repeat>("now");
  const [onceAt, setOnceAt] = useState(nextHour());
  const [timeOfDay, setTimeOfDay] = useState("09:00");
  const [idle, setIdle] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const folderValue = folder || props.settings?.default_folder || "";
  const idleValue = idle ?? props.settings?.default_idle_minutes ?? 15;
  const repeating = start === "daily" || start === "weekdays";
  const canSubmit = !busy && prompt.trim().length > 0 && folderValue.trim().length > 0;

  const submit = async () => {
    setBusy(true);
    setError(null);
    try {
      const startAt = start === "once" ? fromLocal(onceAt) : null;
      if (start === "once" && !startAt) throw "Pick the time to start";
      await schedules.add(prompt, folderValue, startAt, idleValue, repeating ? start : "once", repeating ? timeOfDay : null);
      await props.onAdded();
    } catch (e) {
      setError(String(e));
      setBusy(false);
    }
  };

  return (
    <Sheet
      title="New scheduled session"
      onClose={props.onClose}
      footer={
        <PrimaryButton testid="schedule-submit" disabled={!canSubmit} onClick={() => void submit()}>
          {busy ? "Scheduling…" : start === "now" ? "Start now" : "Schedule"}
        </PrimaryButton>
      }
    >
      <div className="flex flex-col gap-6">
        <Field label="What should the agent do?">
          <textarea
            data-testid="schedule-prompt"
            value={prompt}
            onChange={(e) => setPrompt(e.target.value)}
            rows={4}
            maxLength={4000}
            placeholder="Run the test suite and fix anything that fails."
            className={`${phoneInput} resize-none leading-relaxed`}
          />
        </Field>

        <Field label="Folder on your Mac" hint={props.settings?.default_folder ? undefined : "For example ~/code/app"}>
          <input
            data-testid="schedule-folder"
            value={folderValue}
            onChange={(e) => setFolder(e.target.value)}
            placeholder="~/code/app"
            className={`${phoneInput} font-mono text-[length:calc(13.5px*var(--cs-text,1))]`}
          />
        </Field>

        <div className="flex flex-col gap-2">
          <span className="text-[length:calc(13.5px*var(--cs-text,1))] font-medium">Start</span>
          <Segmented
            label="Start"
            value={start}
            onChange={(v) => setStart(v as "now" | "once" | Repeat)}
            options={[
              { value: "now", label: "Now" },
              { value: "once", label: "Once" },
              { value: "daily", label: "Daily" },
              { value: "weekdays", label: "Weekdays" },
            ]}
          />
          {start === "once" && (
            <input
              data-testid="schedule-time"
              type="datetime-local"
              value={onceAt}
              onChange={(e) => setOnceAt(e.target.value)}
              className={phoneInput}
            />
          )}
          {repeating && (
            <input
              data-testid="schedule-time-of-day"
              type="time"
              value={timeOfDay}
              onChange={(e) => setTimeOfDay(e.target.value)}
              className={phoneInput}
            />
          )}
        </div>

        <div className="flex flex-col gap-2">
          <span className="text-[length:calc(13.5px*var(--cs-text,1))] font-medium">Close after idle</span>
          <Segmented
            label="Close after idle"
            value={String(idleValue)}
            onChange={(v) => setIdle(Number(v))}
            options={IDLE.map((m) => ({ value: String(m), label: `${m}m` }))}
          />
          <span className="text-[length:calc(12px*var(--cs-text,1))] leading-snug text-subtle">
            A session that is working, or waiting for your answer, is never closed.
          </span>
        </div>

        {error && <p className="rounded-2xl bg-danger-soft px-4 py-3 text-[length:calc(13px*var(--cs-text,1))] text-danger">{error}</p>}
      </div>
    </Sheet>
  );
}
