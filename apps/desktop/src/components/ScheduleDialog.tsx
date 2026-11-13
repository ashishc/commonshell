import { Clock, X } from "lucide-react";
import { useEffect, useState } from "react";
import { type Repeat, type Schedule, type ScheduleSettings, type ScheduleState, schedules } from "../schedule";

// Schedule a session: a prompt starts an agent in a folder, once or on a repeat,
// and the session closes once its agent has been idle. The Settings tab sets the
// scheduler as a whole: whether it runs, the defaults, how many run at once, and
// the hours they may start in.

const IDLE_CHOICES = [5, 15, 30, 60];

/** The local time for a `datetime-local` value, as an instant (RFC 3339, UTC). */
function fromLocal(value: string): string | null {
  if (!value) return null;
  const at = new Date(value);
  return Number.isNaN(at.getTime()) ? null : at.toISOString();
}

const pad = (n: number) => String(n).padStart(2, "0");

/** The next whole hour, in the format a `datetime-local` input takes. */
function nextHour(): string {
  const d = new Date();
  d.setMinutes(0, 0, 0);
  d.setHours(d.getHours() + 1);
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

function when(iso: string): string {
  return new Date(iso).toLocaleString(undefined, { weekday: "short", hour: "numeric", minute: "2-digit", month: "short", day: "numeric" });
}

const STATE_LABEL: Record<ScheduleState, string> = {
  pending: "Waiting",
  running: "Running",
  done: "Done",
  failed: "Didn't start",
};

const STATE_TONE: Record<ScheduleState, string> = {
  pending: "bg-raised text-dim",
  running: "bg-accent-soft text-fg",
  done: "bg-raised text-subtle",
  failed: "bg-danger-soft text-danger",
};

const REPEAT_LABEL: Record<Repeat, string> = {
  once: "Once",
  daily: "Every day",
  weekdays: "Weekdays",
};

type Tab = "schedule" | "settings";

export function ScheduleDialog(props: { cwd: string; onClose: () => void }): React.JSX.Element {
  const [tab, setTab] = useState<Tab>("schedule");
  const [settings, setSettings] = useState<ScheduleSettings | null>(null);
  const [list, setList] = useState<Schedule[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = () =>
    schedules
      .list()
      .then(setList)
      .catch((e) => setError(String(e)));

  useEffect(() => {
    void load();
    schedules
      .settings()
      .then(setSettings)
      .catch((e) => setError(String(e)));
    const timer = setInterval(() => void load(), 5_000);
    const esc = (e: KeyboardEvent) => e.key === "Escape" && props.onClose();
    window.addEventListener("keydown", esc);
    return () => {
      clearInterval(timer);
      window.removeEventListener("keydown", esc);
    };
  }, []);

  return (
    <div
      data-testid="schedule-dialog"
      role="dialog"
      aria-modal="true"
      aria-labelledby="schedule-title"
      className="fixed inset-0 z-50 grid place-items-center bg-black/35 p-4"
      onMouseDown={(e) => e.target === e.currentTarget && props.onClose()}
    >
      <div className="flex max-h-[min(760px,92vh)] w-full max-w-xl flex-col overflow-hidden rounded-2xl border border-line bg-surface shadow-pop">
        <div className="flex items-start justify-between gap-4 px-6 pt-5">
          <div className="flex flex-col gap-1">
            <h2 id="schedule-title" className="text-[length:calc(17px*var(--pf-text,1))] font-semibold tracking-tight">
              Scheduled sessions
            </h2>
            <p className="text-[length:calc(12.5px*var(--pf-text,1))] leading-relaxed text-dim">
              Start an agent with a prompt, now or on a schedule. It closes by itself once it has been idle.
            </p>
          </div>
          <button
            type="button"
            aria-label="Close"
            onClick={props.onClose}
            className="grid size-8 shrink-0 place-items-center rounded-lg text-dim hover:bg-raised hover:text-fg"
          >
            <X size={17} strokeWidth={1.9} />
          </button>
        </div>

        <div role="tablist" className="mt-4 flex gap-1 border-b border-line px-6">
          {(
            [
              ["schedule", "Schedule"],
              ["settings", "Settings"],
            ] as const
          ).map(([id, label]) => (
            <button
              key={id}
              type="button"
              role="tab"
              aria-selected={tab === id}
              data-testid={`schedule-tab-${id}`}
              onClick={() => setTab(id)}
              className={`-mb-px border-b-2 px-2 pb-2.5 text-[length:calc(13px*var(--pf-text,1))] font-medium transition-colors ${
                tab === id ? "border-accent text-fg" : "border-transparent text-dim hover:text-fg"
              }`}
            >
              {label}
            </button>
          ))}
        </div>

        <div className="flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto px-6 py-5">
          {error && (
            <p data-testid="schedule-error" className="rounded-lg bg-danger-soft px-3 py-2 text-[length:calc(12.5px*var(--pf-text,1))] text-danger">
              {error}
            </p>
          )}
          {tab === "schedule" ? (
            <ScheduleForm
              cwd={props.cwd}
              settings={settings}
              list={list}
              onChanged={load}
              onError={setError}
            />
          ) : settings ? (
            <SettingsForm
              settings={settings}
              onSaved={(s) => {
                setSettings(s);
                setError(null);
              }}
              onError={setError}
            />
          ) : (
            <p className="text-[length:calc(12.5px*var(--pf-text,1))] text-dim">Loading…</p>
          )}
        </div>
      </div>
    </div>
  );
}

function ScheduleForm(props: {
  cwd: string;
  settings: ScheduleSettings | null;
  list: Schedule[] | null;
  onChanged: () => Promise<void> | void;
  onError: (message: string) => void;
}): React.JSX.Element {
  const [prompt, setPrompt] = useState("");
  const [folder, setFolder] = useState("");
  const [start, setStart] = useState<"now" | "once" | Repeat>("now");
  const [onceAt, setOnceAt] = useState(nextHour());
  const [timeOfDay, setTimeOfDay] = useState("09:00");
  const [idle, setIdle] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);

  // The folder and idle time start from the settings, unless the user changes them.
  const folderValue = folder || props.settings?.default_folder || props.cwd;
  const idleValue = idle ?? props.settings?.default_idle_minutes ?? 15;
  const repeating = start === "daily" || start === "weekdays";

  const submit = async () => {
    setBusy(true);
    props.onError("");
    try {
      const startAt = start === "once" ? fromLocal(onceAt) : null;
      if (start === "once" && !startAt) throw "Pick the time to start";
      await schedules.add(prompt, folderValue, startAt, idleValue, repeating ? start : "once", repeating ? timeOfDay : null);
      setPrompt("");
      await props.onChanged();
    } catch (e) {
      props.onError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const cancel = async (id: string) => {
    try {
      await schedules.cancel(id);
      await props.onChanged();
    } catch (e) {
      props.onError(String(e));
    }
  };

  const paused = props.settings !== null && !props.settings.enabled;
  const canSubmit = !busy && prompt.trim().length > 0 && folderValue.trim().length > 0;

  return (
    <>
      {paused && (
        <p className="rounded-lg bg-raised px-3 py-2 text-[length:calc(12.5px*var(--pf-text,1))] text-dim">
          Scheduling is paused in Settings. Schedules you add will wait until it is turned back on.
        </p>
      )}

      <label className="flex flex-col gap-1.5">
        <span className="text-[length:calc(12.5px*var(--pf-text,1))] font-medium">What should the agent do?</span>
        <textarea
          data-testid="schedule-prompt"
          value={prompt}
          onChange={(e) => setPrompt(e.target.value)}
          rows={3}
          maxLength={4000}
          placeholder="Run the test suite and fix anything that fails."
          className="resize-none rounded-lg border border-line bg-canvas px-3 py-2.5 text-[length:calc(13.5px*var(--pf-text,1))] leading-relaxed outline-none placeholder:text-subtle focus:border-accent"
        />
      </label>

      <label className="flex flex-col gap-1.5">
        <span className="text-[length:calc(12.5px*var(--pf-text,1))] font-medium">Folder</span>
        <input
          data-testid="schedule-folder"
          value={folderValue}
          onChange={(e) => setFolder(e.target.value)}
          placeholder="~/code/app"
          className="rounded-lg border border-line bg-canvas px-3 py-2 font-mono text-[length:calc(12.5px*var(--pf-text,1))] outline-none placeholder:text-subtle focus:border-accent"
        />
      </label>

      <div className="flex flex-col gap-5">
        <div className="flex flex-col gap-2">
          <span className="text-[length:calc(12.5px*var(--pf-text,1))] font-medium">Start</span>
          <Segmented
            label="Start"
            value={start}
            onChange={(v) => setStart(v as "now" | "once" | Repeat)}
            options={[
              { value: "now", label: "Now" },
              { value: "once", label: "Once at" },
              { value: "daily", label: "Every day" },
              { value: "weekdays", label: "Weekdays" },
            ]}
          />
          {start === "once" && (
            <input
              data-testid="schedule-time"
              type="datetime-local"
              value={onceAt}
              onChange={(e) => setOnceAt(e.target.value)}
              className="rounded-lg border border-line bg-canvas px-3 py-2 text-[length:calc(13px*var(--pf-text,1))] outline-none focus:border-accent"
            />
          )}
          {repeating && (
            <input
              data-testid="schedule-time-of-day"
              type="time"
              value={timeOfDay}
              onChange={(e) => setTimeOfDay(e.target.value)}
              className="rounded-lg border border-line bg-canvas px-3 py-2 text-[length:calc(13px*var(--pf-text,1))] outline-none focus:border-accent"
            />
          )}
        </div>
        <div className="flex flex-col gap-2">
          <span className="text-[length:calc(12.5px*var(--pf-text,1))] font-medium">Close after idle</span>
          <Segmented
            label="Close after idle"
            value={String(idleValue)}
            onChange={(v) => setIdle(Number(v))}
            options={IDLE_CHOICES.map((m) => ({ value: String(m), label: `${m} min` }))}
          />
        </div>
      </div>

      <div className="flex items-center justify-between gap-4">
        <p className="text-[length:calc(11.5px*var(--pf-text,1))] leading-relaxed text-subtle">
          A session that is working, or waiting for your answer, is never closed.
        </p>
        <button
          type="button"
          data-testid="schedule-submit"
          disabled={!canSubmit}
          onClick={() => void submit()}
          className="flex shrink-0 items-center gap-2 rounded-lg bg-ink px-4 py-2 text-[length:calc(13px*var(--pf-text,1))] font-medium text-ink-fg hover:opacity-90 disabled:opacity-40"
        >
          <Clock size={15} strokeWidth={2} />
          {busy ? "Scheduling…" : start === "now" ? "Start now" : "Schedule"}
        </button>
      </div>

      <section className="flex flex-col gap-2 border-t border-line pt-5">
        <h3 className="text-[length:calc(11px*var(--pf-text,1))] font-semibold tracking-[0.08em] text-subtle uppercase">Scheduled</h3>
        {props.list === null && <p className="text-[length:calc(12.5px*var(--pf-text,1))] text-dim">Loading…</p>}
        {props.list?.length === 0 && <p className="text-[length:calc(12.5px*var(--pf-text,1))] text-dim">Nothing scheduled yet.</p>}
        <ul className="flex flex-col divide-y divide-line rounded-xl border border-line">
          {props.list?.slice(0, 30).map((s) => (
            <li key={s.id} data-testid="schedule-item" className="flex items-start gap-3 px-4 py-3">
              <div className="flex min-w-0 flex-1 flex-col gap-1">
                <span className="truncate text-[length:calc(13px*var(--pf-text,1))] font-medium">{s.prompt}</span>
                <span className="truncate font-mono text-[length:calc(11.5px*var(--pf-text,1))] text-subtle">{s.cwd}</span>
                <span className="text-[length:calc(11.5px*var(--pf-text,1))] text-dim">
                  {s.repeat && s.repeat !== "once" && s.time_of_day ? `${REPEAT_LABEL[s.repeat]} at ${s.time_of_day} · ` : ""}
                  {s.state === "pending" && s.start_at ? `Next ${when(s.start_at)}` : null}
                  {s.state === "pending" && !s.start_at ? "Starts now" : null}
                  {s.state === "running" ? `Closes after ${s.idle_minutes} idle min` : null}
                  {s.state === "done" || s.state === "failed" ? s.note ?? "" : null}
                  {s.runs > 1 ? ` · ${s.runs} runs` : ""}
                </span>
              </div>
              <span className={`shrink-0 rounded-full px-2 py-0.5 text-[length:calc(11px*var(--pf-text,1))] font-medium ${STATE_TONE[s.state]}`}>
                {STATE_LABEL[s.state]}
              </span>
              {(s.state === "pending" || s.state === "running") && (
                <button
                  type="button"
                  data-testid="schedule-cancel"
                  onClick={() => void cancel(s.id)}
                  className="shrink-0 rounded-md px-2 py-1 text-[length:calc(12px*var(--pf-text,1))] font-medium text-dim hover:bg-raised hover:text-fg"
                >
                  {s.state === "running" ? "Stop" : "Cancel"}
                </button>
              )}
            </li>
          ))}
        </ul>
      </section>
    </>
  );
}

function SettingsForm(props: {
  settings: ScheduleSettings;
  onSaved: (s: ScheduleSettings) => void;
  onError: (message: string) => void;
}): React.JSX.Element {
  const [s, setS] = useState<ScheduleSettings>(props.settings);
  const [saving, setSaving] = useState(false);
  const [saved, setSaved] = useState(false);
  const windowOn = s.window_from !== null && s.window_to !== null;
  const dirty = JSON.stringify(s) !== JSON.stringify(props.settings);

  const save = async () => {
    setSaving(true);
    setSaved(false);
    try {
      const out = await schedules.saveSettings(s);
      props.onSaved(out);
      setSaved(true);
    } catch (e) {
      props.onError(String(e));
    } finally {
      setSaving(false);
    }
  };

  return (
    <>
      <Row
        title="Run scheduled sessions"
        hint="Off pauses every start. Sessions already running still close when they are idle."
      >
        <Switch label="Run scheduled sessions" on={s.enabled} onChange={(on) => setS({ ...s, enabled: on })} />
      </Row>

      <Row title="Close after idle" hint="New schedules start with this, and can change it.">
        <Segmented
          label="Default idle minutes"
          value={String(s.default_idle_minutes)}
          onChange={(v) => setS({ ...s, default_idle_minutes: Number(v) })}
          options={IDLE_CHOICES.map((m) => ({ value: String(m), label: `${m} min` }))}
        />
      </Row>

      <Row title="Default folder" hint="Where new schedules run, unless you pick another. Empty uses the folder you are in.">
        <input
          data-testid="settings-default-folder"
          value={s.default_folder}
          onChange={(e) => setS({ ...s, default_folder: e.target.value })}
          placeholder="~/code/app"
          className="w-full rounded-lg border border-line bg-canvas px-3 py-2 font-mono text-[length:calc(12.5px*var(--pf-text,1))] outline-none placeholder:text-subtle focus:border-accent"
        />
      </Row>

      <Row title="Sessions at once" hint="How many scheduled sessions may run together. More than this waits its turn.">
        <div className="flex items-center gap-3">
          <input
            data-testid="settings-max-running"
            type="number"
            min={1}
            max={10}
            value={s.max_running}
            onChange={(e) => setS({ ...s, max_running: Number(e.target.value) })}
            className="w-20 rounded-lg border border-line bg-canvas px-3 py-2 text-[length:calc(13px*var(--pf-text,1))] tabular-nums outline-none focus:border-accent"
          />
        </div>
      </Row>

      <Row title="Only start between" hint="Limit when sessions may start, for example during working hours or overnight.">
        <div className="flex flex-col gap-3">
          <Switch
            label="Limit the hours sessions start"
            on={windowOn}
            onChange={(on) => setS({ ...s, window_from: on ? 9 : null, window_to: on ? 18 : null })}
          />
          {windowOn && (
            <div className="flex items-center gap-2 text-[length:calc(13px*var(--pf-text,1))]">
              <HourSelect
                label="From"
                value={s.window_from ?? 9}
                onChange={(h) => setS({ ...s, window_from: h })}
              />
              <span className="text-dim">to</span>
              <HourSelect label="To" value={s.window_to ?? 18} onChange={(h) => setS({ ...s, window_to: h })} />
              {(s.window_from ?? 0) > (s.window_to ?? 0) && (
                <span className="text-[length:calc(11.5px*var(--pf-text,1))] text-subtle">Runs overnight</span>
              )}
            </div>
          )}
        </div>
      </Row>

      <div className="flex items-center justify-end gap-3 border-t border-line pt-4">
        {saved && !dirty && <span className="text-[length:calc(12px*var(--pf-text,1))] text-dim">Saved</span>}
        <button
          type="button"
          data-testid="settings-save"
          disabled={!dirty || saving}
          onClick={() => void save()}
          className="rounded-lg bg-ink px-4 py-2 text-[length:calc(13px*var(--pf-text,1))] font-medium text-ink-fg hover:opacity-90 disabled:opacity-40"
        >
          {saving ? "Saving…" : "Save settings"}
        </button>
      </div>
    </>
  );
}

function Row(props: { title: string; hint: string; children: React.ReactNode }): React.JSX.Element {
  return (
    <div className="grid gap-3 sm:grid-cols-[minmax(0,1fr)_minmax(0,1.3fr)] sm:gap-6">
      <div className="flex flex-col gap-1">
        <span className="text-[length:calc(13px*var(--pf-text,1))] font-medium">{props.title}</span>
        <span className="text-[length:calc(12px*var(--pf-text,1))] leading-relaxed text-subtle">{props.hint}</span>
      </div>
      <div className="min-w-0">{props.children}</div>
    </div>
  );
}

function Switch(props: { label: string; on: boolean; onChange: (on: boolean) => void }): React.JSX.Element {
  // Sized in pixels, so the knob always sits inside the track.
  return (
    <button
      type="button"
      role="switch"
      aria-checked={props.on}
      aria-label={props.label}
      onClick={() => props.onChange(!props.on)}
      style={{ width: 44, height: 24 }}
      className={`relative shrink-0 rounded-full transition-colors ${props.on ? "bg-ink" : "bg-raised"}`}
    >
      <span
        style={{ width: 20, height: 20, top: 2, left: 2, transform: props.on ? "translateX(20px)" : "translateX(0px)" }}
        className="absolute rounded-full bg-surface shadow transition-transform"
      />
    </button>
  );
}

function HourSelect(props: { label: string; value: number; onChange: (hour: number) => void }): React.JSX.Element {
  return (
    <select
      aria-label={props.label}
      value={props.value}
      onChange={(e) => props.onChange(Number(e.target.value))}
      className="rounded-lg border border-line bg-canvas px-2 py-1.5 tabular-nums outline-none focus:border-accent"
    >
      {Array.from({ length: 24 }, (_, h) => (
        <option key={h} value={h}>
          {pad(h)}:00
        </option>
      ))}
    </select>
  );
}

function Segmented(props: {
  label: string;
  value: string;
  onChange: (value: string) => void;
  options: { value: string; label: string }[];
}): React.JSX.Element {
  return (
    <div role="radiogroup" aria-label={props.label} className="flex flex-wrap gap-1 rounded-lg bg-raised p-0.5">
      {props.options.map((o) => {
        const on = o.value === props.value;
        return (
          <button
            key={o.value}
            type="button"
            role="radio"
            aria-checked={on}
            onClick={() => props.onChange(o.value)}
            className={`flex-1 whitespace-nowrap rounded-md px-2.5 py-1.5 text-[length:calc(12px*var(--pf-text,1))] font-medium transition-colors ${
              on ? "bg-surface text-fg shadow-sm" : "text-dim hover:text-fg"
            }`}
          >
            {o.label}
          </button>
        );
      })}
    </div>
  );
}
