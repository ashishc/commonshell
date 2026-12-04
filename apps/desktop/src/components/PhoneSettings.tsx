import { Laptop, Minus, Plus } from "lucide-react";
import { useEffect, useState } from "react";
import { TEXT_SCALE_MAX, TEXT_SCALE_MIN, TEXT_SCALE_STEP, type ThemePref, phoneTextScale, phoneTheme, setPhoneTextScale, setPhoneTheme } from "../theme";
import { type ScheduleSettings, schedules } from "../schedule";
import { setUsageOn, usageOn } from "../pwa/track";
import { ScreenHeader, Section, Segmented, Switch, ToggleRow, phoneInput } from "./PhoneUi";

// The phone's Settings tab: how this phone looks, how scheduled sessions run on
// the Mac, and which Mac this phone talks to.

const IDLE = [5, 15, 30, 60];
const HOURS = Array.from({ length: 24 }, (_, h) => h);

export function PhoneSettings(props: { macName: string; /** Inside Settings → General: no screen title or margins of its own. */ embedded?: boolean }): React.JSX.Element {
  const [theme, setTheme] = useState<ThemePref>(() => phoneTheme());
  const [textScale, setTextScale] = useState(() => phoneTextScale());
  const [saved, setSaved] = useState<ScheduleSettings | null>(null);
  const [draft, setDraft] = useState<ScheduleSettings | null>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    schedules
      .settings()
      .then((s) => {
        setSaved(s);
        setDraft(s);
      })
      .catch((e) => setError(String(e)));
  }, []);

  const dirty = saved !== null && draft !== null && JSON.stringify(saved) !== JSON.stringify(draft);

  const [usage, setUsage] = useState(usageOn);

  const save = async () => {
    if (!draft) return;
    setSaving(true);
    setError(null);
    try {
      const out = await schedules.saveSettings(draft);
      setSaved(out);
      setDraft(out);
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  };

  const windowOn = draft?.window_from !== null && draft?.window_to !== null;

  return (
    <div data-testid="phone-settings" className={props.embedded ? "flex flex-col gap-6" : "mx-auto flex w-full max-w-xl flex-col gap-6 px-4 pb-10"}>
      {!props.embedded && <ScreenHeader title="Settings" subtitle="How this phone looks, and how scheduled sessions run on your Mac." />}

      <Section label="Appearance">
        <div className="px-4 py-3.5">
          <Segmented
            testid="settings-theme"
            label="Theme"
            value={theme}
            onChange={(v) => {
              const next = v as ThemePref;
              setTheme(next);
              setPhoneTheme(next);
            }}
            options={[
              { value: "system", label: "System" },
              { value: "light", label: "Light" },
              { value: "dark", label: "Dark" },
            ]}
          />
          <p className="mt-3 text-[length:calc(12.5px*var(--cs-text,1))] leading-relaxed text-subtle">
            Applies to this phone only. System follows the phone's own setting.
          </p>
        </div>
        <div className="flex flex-col gap-3 px-4 py-3.5">
          <div className="flex items-center justify-between gap-4">
            <div className="flex min-w-0 flex-col gap-0.5">
              <span className="text-[length:calc(15px*var(--cs-text,1))] font-medium">Text size</span>
              <span className="text-[length:calc(12.5px*var(--cs-text,1))] leading-snug text-subtle">Changes the text only. The layout stays the same.</span>
            </div>
            <div role="group" aria-label="Text size" className="flex shrink-0 items-center gap-1 rounded-xl bg-raised p-1">
              <Stepper
                label="Smaller text"
                disabled={textScale <= TEXT_SCALE_MIN}
                onClick={() => {
                  const next = textScale - TEXT_SCALE_STEP;
                  setTextScale(next);
                  setPhoneTextScale(next);
                }}
                icon={<Minus size={16} strokeWidth={2.2} />}
              />
              <span data-testid="settings-text-scale" className="w-14 text-center text-[length:calc(15px*var(--cs-text,1))] font-semibold tabular-nums">
                {textScale}%
              </span>
              <Stepper
                label="Larger text"
                disabled={textScale >= TEXT_SCALE_MAX}
                onClick={() => {
                  const next = textScale + TEXT_SCALE_STEP;
                  setTextScale(next);
                  setPhoneTextScale(next);
                }}
                icon={<Plus size={16} strokeWidth={2.2} />}
              />
            </div>
          </div>
          <p data-testid="settings-text-preview" className="rounded-xl bg-canvas px-3.5 py-3 text-[length:calc(14px*var(--cs-text,1))] leading-relaxed text-fg">
            Keep the agent on track: this is how sessions, schedules and memory will read on this phone.
          </p>
        </div>
      </Section>

      <Section label="Privacy">
        <ToggleRow
          title="Share anonymous usage counts"
          detail="Off unless you turn it on. Counts only, such as opening the app or a tab. Never what you type, or any name."
        >
          <span data-testid="phone-usage">
            <Switch
              label="Share anonymous usage counts"
              on={usage}
              onChange={(on) => {
                setUsageOn(on);
                setUsage(usageOn());
              }}
            />
          </span>
        </ToggleRow>
      </Section>

      <Section label="Scheduled sessions">
        {draft === null ? (
          <p className="px-4 py-4 text-[length:calc(13px*var(--cs-text,1))] text-subtle">{error ?? "Reading the settings from your Mac…"}</p>
        ) : (
          <>
            <ToggleRow title="Run scheduled sessions" detail="Off pauses every start. Running sessions still close when idle.">
              <Switch label="Run scheduled sessions" on={draft.enabled} onChange={(on) => setDraft({ ...draft, enabled: on })} />
            </ToggleRow>

            <div className="flex flex-col gap-3 px-4 py-3.5">
              <div className="flex flex-col gap-0.5">
                <span className="text-[length:calc(15px*var(--cs-text,1))] font-medium">Close after idle</span>
                <span className="text-[length:calc(12.5px*var(--cs-text,1))] leading-snug text-subtle">New schedules start with this time.</span>
              </div>
              <Segmented
                label="Default idle minutes"
                value={String(draft.default_idle_minutes)}
                onChange={(v) => setDraft({ ...draft, default_idle_minutes: Number(v) })}
                options={IDLE.map((m) => ({ value: String(m), label: `${m}m` }))}
              />
            </div>

            <div className="flex flex-col gap-2 px-4 py-3.5">
              <span className="text-[length:calc(15px*var(--cs-text,1))] font-medium">Default folder</span>
              <span className="text-[length:calc(12.5px*var(--cs-text,1))] leading-snug text-subtle">New schedules run here unless you choose another.</span>
              <input
                data-testid="settings-default-folder"
                value={draft.default_folder}
                onChange={(e) => setDraft({ ...draft, default_folder: e.target.value })}
                placeholder="~/code/app"
                className={`${phoneInput} mt-1 font-mono text-[length:calc(13.5px*var(--cs-text,1))]`}
              />
            </div>

            <div className="flex items-center justify-between gap-4 px-4 py-3.5">
              <div className="flex flex-col gap-0.5">
                <span className="text-[length:calc(15px*var(--cs-text,1))] font-medium">Sessions at once</span>
                <span className="text-[length:calc(12.5px*var(--cs-text,1))] leading-snug text-subtle">Others wait their turn.</span>
              </div>
              <div className="flex items-center gap-1 rounded-xl bg-raised p-1">
                <Stepper
                  label="Fewer"
                  disabled={draft.max_running <= 1}
                  onClick={() => setDraft({ ...draft, max_running: Math.max(1, draft.max_running - 1) })}
                  icon={<Minus size={16} strokeWidth={2.2} />}
                />
                <span data-testid="settings-max-running" className="w-8 text-center text-[length:calc(15px*var(--cs-text,1))] font-semibold tabular-nums">
                  {draft.max_running}
                </span>
                <Stepper
                  label="More"
                  disabled={draft.max_running >= 10}
                  onClick={() => setDraft({ ...draft, max_running: Math.min(10, draft.max_running + 1) })}
                  icon={<Plus size={16} strokeWidth={2.2} />}
                />
              </div>
            </div>

            <div className="flex flex-col gap-3 px-4 py-3.5">
              <ToggleRow title="Only start at certain hours" detail="For example working hours, or overnight.">
                <Switch
                  label="Only start at certain hours"
                  on={windowOn}
                  onChange={(on) => setDraft({ ...draft, window_from: on ? 9 : null, window_to: on ? 18 : null })}
                />
              </ToggleRow>
              {windowOn && (
                <div className="flex items-center gap-2 px-0 text-[length:calc(14px*var(--cs-text,1))]">
                  <HourPicker label="From" value={draft.window_from ?? 9} onChange={(h) => setDraft({ ...draft, window_from: h })} />
                  <span className="text-subtle">to</span>
                  <HourPicker label="To" value={draft.window_to ?? 18} onChange={(h) => setDraft({ ...draft, window_to: h })} />
                  {(draft.window_from ?? 0) > (draft.window_to ?? 0) && <span className="text-[length:calc(12px*var(--cs-text,1))] text-subtle">overnight</span>}
                </div>
              )}
            </div>

            {(dirty || error) && (
              <div className="flex flex-col gap-3 px-4 py-3.5">
                {error && <p className="text-[length:calc(13px*var(--cs-text,1))] text-danger">{error}</p>}
                {dirty && (
                  <button
                    type="button"
                    data-testid="settings-save"
                    disabled={saving}
                    onClick={() => void save()}
                    className="flex w-full items-center justify-center rounded-2xl bg-ink py-3.5 text-[length:calc(15px*var(--cs-text,1))] font-semibold text-ink-fg active:opacity-90 disabled:opacity-40"
                  >
                    {saving ? "Saving…" : "Save changes"}
                  </button>
                )}
              </div>
            )}
          </>
        )}
      </Section>

      <Section label="This phone">
        <ToggleRow title="Your Mac" detail={props.macName}>
          <Laptop size={18} className="text-subtle" />
        </ToggleRow>
      </Section>
    </div>
  );
}

function Stepper(props: { label: string; disabled: boolean; onClick: () => void; icon: React.ReactNode }): React.JSX.Element {
  return (
    <button
      type="button"
      aria-label={props.label}
      disabled={props.disabled}
      onClick={props.onClick}
      className="grid size-9 place-items-center rounded-lg bg-surface text-fg shadow-sm disabled:opacity-40 active:opacity-80"
    >
      {props.icon}
    </button>
  );
}

function HourPicker(props: { label: string; value: number; onChange: (hour: number) => void }): React.JSX.Element {
  return (
    <select
      aria-label={props.label}
      value={props.value}
      onChange={(e) => props.onChange(Number(e.target.value))}
      className="rounded-xl border border-line bg-canvas px-3 py-2.5 text-[length:calc(14px*var(--cs-text,1))] tabular-nums outline-none focus:border-accent"
    >
      {HOURS.map((h) => (
        <option key={h} value={h}>
          {String(h).padStart(2, "0")}:00
        </option>
      ))}
    </select>
  );
}
