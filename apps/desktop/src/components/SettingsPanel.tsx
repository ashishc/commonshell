import { Bot, Brain, Minus, MessageSquare, Monitor, Moon, Plus, ShieldCheck, SlidersHorizontal, Smartphone, SquareTerminal, Sun, Users, X } from "lucide-react";
import { useState } from "react";
import type { Mode, Settings } from "../sessions";
import { teamAvailable } from "../team";
import { TEXT_SCALE_MAX, TEXT_SCALE_MIN, TEXT_SCALE_STEP, desktopTextScale, setDesktopTextScale } from "../theme";
import { PermissionsPanel } from "./PermissionsPanel";
import { KnowledgePanel } from "./KnowledgePanel";
import { DEFAULT_PHONE_WEB, PhonePairing } from "./PhonePairing";
import { SetupCard } from "./SetupCard";
import { TeamPanel } from "./TeamPanel";

const THEMES: { value: Settings["theme"]; label: string; icon: typeof Sun }[] = [
  { value: "light", label: "Light", icon: Sun },
  { value: "dark", label: "Dark", icon: Moon },
  { value: "system", label: "System", icon: Monitor },
];

const MODES: { value: Mode; title: string; description: string; icon: typeof Sun }[] = [
  {
    value: "terminal",
    title: "Terminal",
    description: "The full Claude Code terminal interface in each tab.",
    icon: SquareTerminal,
  },
  {
    value: "chat",
    title: "Chat",
    description: "A chat view of the same sessions, with formatted replies.",
    icon: MessageSquare,
  },
];

type Tab = "general" | "claude" | "permissions" | "phone" | "knowledge" | "team";

const TABS: { id: Tab; label: string; icon: typeof Sun }[] = [
  { id: "general", label: "General", icon: SlidersHorizontal },
  { id: "claude", label: "Claude", icon: Bot },
  { id: "permissions", label: "Permissions", icon: ShieldCheck },
  { id: "phone", label: "Phone", icon: Smartphone },
  ...(teamAvailable
    ? [
        { id: "knowledge" as const, label: "Knowledge", icon: Brain },
        { id: "team" as const, label: "Teams", icon: Users },
      ]
    : []),
];

const PERMISSIONS: { value: string; label: string }[] = [
  { value: "", label: "Ask before edits and commands" },
  { value: "acceptEdits", label: "Accept file edits" },
  { value: "plan", label: "Plan only, no changes" },
  { value: "bypassPermissions", label: "Allow everything" },
];

export const inputClass =
  "w-72 max-w-full rounded-lg border border-line bg-canvas px-2.5 py-1.5 text-[length:calc(13px*var(--pf-text,1))] text-fg outline-none placeholder:text-subtle focus:border-accent";

export function Card({ title, children }: { title: string; children: React.ReactNode }): React.JSX.Element {
  return (
    <section className="flex flex-col gap-2">
      <h3 className="px-1 text-[length:calc(11px*var(--pf-text,1))] font-semibold tracking-[0.08em] text-subtle uppercase">{title}</h3>
      <div className="divide-y divide-line rounded-xl border border-line bg-surface">{children}</div>
    </section>
  );
}

export function Row(props: { label: string; hint?: string; htmlFor?: string; children: React.ReactNode }): React.JSX.Element {
  return (
    <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-2 px-4 py-3">
      <div className="min-w-0">
        <label htmlFor={props.htmlFor} className="block text-[length:calc(13px*var(--pf-text,1))] font-medium text-fg">
          {props.label}
        </label>
        {props.hint && <p className="mt-0.5 text-[length:calc(12px*var(--pf-text,1))] text-dim">{props.hint}</p>}
      </div>
      {props.children}
    </div>
  );
}

export function SettingsPanel(props: {
  settings: Settings;
  onSave: (next: Settings) => Promise<void>;
  /** Applies and saves at once, without the Save button (theme, keep awake). */
  onPatch: (patch: Partial<Settings>) => void;
  onClose: () => void;
}): React.JSX.Element {
  const [textScale, setTextScale] = useState(() => desktopTextScale());
  const [tab, setTab] = useState<Tab>("general");
  const [form, setForm] = useState<Settings>(props.settings);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const set = <K extends keyof Settings>(key: K, value: Settings[K]) => setForm((prev) => ({ ...prev, [key]: value }));
  const text = (key: "default_cwd" | "model" | "claude_path") => ({
    value: form[key] ?? "",
    onChange: (e: React.ChangeEvent<HTMLInputElement>) => set(key, e.target.value.trim() === "" ? null : e.target.value),
  });
  // These save on their own, so they never make the form dirty.
  const instant: (keyof Settings)[] = ["theme", "keep_awake", "open_at_login", "permissions", "phone_web_url"];
  const dirty = (Object.keys(form) as (keyof Settings)[]).some((k) => !instant.includes(k) && form[k] !== props.settings[k]);
  const modeChanged = form.mode !== props.settings.mode;

  const save = async () => {
    setSaving(true);
    setError(null);
    try {
      await props.onSave(form);
    } catch (e) {
      setError(String(e));
    } finally {
      setSaving(false);
    }
  };

  return (
    <div data-testid="settings" className="mx-auto flex w-full max-w-2xl flex-col gap-7 px-6 pb-8">
      <div className="sticky top-0 z-10 -mx-6 flex flex-col gap-4 bg-canvas px-6 pt-8">
        <div className="flex items-center justify-between">
          <h2 className="text-[length:calc(20px*var(--pf-text,1))] font-semibold tracking-tight">Settings</h2>
          <button
            type="button"
            data-testid="settings-close"
            aria-label="Close settings"
            onClick={props.onClose}
            className="grid size-8 place-items-center rounded-lg text-dim hover:bg-raised hover:text-fg"
          >
            <X size={16} strokeWidth={1.8} />
          </button>
        </div>

        <div role="tablist" aria-label="Settings sections" className="flex flex-wrap gap-1 border-b border-line">
          {TABS.map(({ id, label, icon: Icon }) => (
            <button
              key={id}
              type="button"
              role="tab"
              id={`settings-tab-${id}`}
              aria-selected={tab === id}
              aria-controls="settings-tabpanel"
              data-testid={`settings-tab-${id}`}
              onClick={() => setTab(id)}
              className={`-mb-px flex items-center gap-1.5 border-b-2 px-3 pt-1 pb-2.5 text-[length:calc(13px*var(--pf-text,1))] font-medium transition-colors ${
                tab === id ? "border-accent text-fg" : "border-transparent text-dim hover:text-fg"
              }`}
            >
              <Icon size={14} strokeWidth={1.9} />
              {label}
            </button>
          ))}
        </div>
      </div>

      <div id="settings-tabpanel" role="tabpanel" aria-labelledby={`settings-tab-${tab}`} className="flex flex-col gap-7">
        {tab === "general" && (
          <>
            <SetupCard claudePath={props.settings.claude_path} />

            <Card title="Appearance">
              <Row label="Theme" hint="System follows your Mac's light and dark setting.">
                <div role="radiogroup" aria-label="Theme" className="flex rounded-lg bg-raised p-0.5">
                  {THEMES.map(({ value, label, icon: Icon }) => (
                    <button
                      key={value}
                      type="button"
                      role="radio"
                      aria-checked={form.theme === value}
                      data-testid={`theme-${value}`}
                      onClick={() => {
                        set("theme", value);
                        props.onPatch({ theme: value });
                      }}
                      className={`flex items-center gap-1.5 rounded-md px-3 py-1 text-[length:calc(12.5px*var(--pf-text,1))] font-medium transition-colors ${
                        form.theme === value ? "bg-surface text-fg shadow-card" : "text-dim hover:text-fg"
                      }`}
                    >
                      <Icon size={13} strokeWidth={1.9} />
                      {label}
                    </button>
                  ))}
                </div>
              </Row>
              <Row label="Text size" hint="Changes the text only. The layout stays the same.">
                <div role="group" aria-label="Text size" className="flex items-center gap-1 rounded-lg bg-raised p-0.5">
                  <button
                    type="button"
                    aria-label="Smaller text"
                    disabled={textScale <= TEXT_SCALE_MIN}
                    onClick={() => {
                      const next = textScale - TEXT_SCALE_STEP;
                      setTextScale(next);
                      setDesktopTextScale(next);
                    }}
                    className="grid size-7 place-items-center rounded-md text-fg disabled:opacity-40 hover:bg-surface"
                  >
                    <Minus size={14} strokeWidth={2.2} />
                  </button>
                  <span data-testid="text-scale-value" className="w-12 text-center text-[length:calc(12.5px*var(--pf-text,1))] font-medium tabular-nums">
                    {textScale}%
                  </span>
                  <button
                    type="button"
                    aria-label="Larger text"
                    disabled={textScale >= TEXT_SCALE_MAX}
                    onClick={() => {
                      const next = textScale + TEXT_SCALE_STEP;
                      setTextScale(next);
                      setDesktopTextScale(next);
                    }}
                    className="grid size-7 place-items-center rounded-md text-fg disabled:opacity-40 hover:bg-surface"
                  >
                    <Plus size={14} strokeWidth={2.2} />
                  </button>
                </div>
              </Row>
            </Card>

            <Card title="Sessions">
              <div className="grid gap-2 p-3 sm:grid-cols-2" role="radiogroup" aria-label="Session mode">
                {MODES.map(({ value, title, description, icon: Icon }) => {
                  const selected = form.mode === value;
                  return (
                    <label
                      key={value}
                      className={`flex cursor-default gap-3 rounded-lg border p-3 transition-colors ${
                        selected ? "border-accent bg-accent-soft" : "border-line hover:bg-raised"
                      }`}
                    >
                      <input
                        type="radio"
                        name="mode"
                        value={value}
                        checked={selected}
                        onChange={() => set("mode", value)}
                        data-testid={`mode-${value}`}
                        className="sr-only"
                      />
                      <Icon size={18} strokeWidth={1.7} className={selected ? "text-accent" : "text-dim"} />
                      <span className="min-w-0">
                        <span className="block text-[length:calc(13px*var(--pf-text,1))] font-medium text-fg">{title}</span>
                        <span className="mt-0.5 block text-[length:calc(12px*var(--pf-text,1))] leading-snug text-dim">{description}</span>
                      </span>
                    </label>
                  );
                })}
              </div>
              <Row
                label="Name sessions automatically"
                hint="From the first prompt, then a short title from Claude. Renaming a tab keeps your name."
                htmlFor="auto-titles"
              >
                <button
                  id="auto-titles"
                  type="button"
                  role="switch"
                  aria-checked={form.auto_titles}
                  data-testid="auto-titles"
                  onClick={() => set("auto_titles", !form.auto_titles)}
                  className={`relative h-[22px] w-[38px] shrink-0 rounded-full transition-colors ${form.auto_titles ? "bg-ok" : "bg-line-strong"}`}
                >
                  <span
                    className={`absolute top-[3px] left-[3px] size-4 rounded-full bg-white shadow transition-transform ${
                      form.auto_titles ? "translate-x-4" : ""
                    }`}
                  />
                </button>
              </Row>
              <Row label="Default folder" hint="Where new sessions start." htmlFor="default-cwd">
                <input id="default-cwd" data-testid="default-cwd" placeholder="~ (home folder)" className={inputClass} {...text("default_cwd")} />
              </Row>
            </Card>
          </>
        )}

        {tab === "phone" && (
          <PhonePairing
            webUrl={form.phone_web_url ?? DEFAULT_PHONE_WEB}
            onWebUrl={(url) => {
              set("phone_web_url", url);
              props.onPatch({ phone_web_url: url });
            }}
            keepAwake={form.keep_awake}
            onKeepAwake={(on) => {
              set("keep_awake", on);
              props.onPatch({ keep_awake: on });
            }}
            openAtLogin={form.open_at_login}
            onOpenAtLogin={(on) => {
              set("open_at_login", on);
              props.onPatch({ open_at_login: on });
            }}
          />
        )}

        {tab === "claude" && (
          <Card title="Claude">
            <Row label="Model" hint="Leave empty for Claude Code's default." htmlFor="model">
              <input id="model" data-testid="model" placeholder="Default" className={inputClass} {...text("model")} />
            </Row>
            <Row
              label="Permissions"
              hint={
                form.permission_mode === "bypassPermissions"
                  ? "Claude can run any command without asking."
                  : "In chat, Claude asks in the conversation; in a terminal, in the terminal."
              }
              htmlFor="permission-mode"
            >
              <select
                id="permission-mode"
                data-testid="permission-mode"
                value={form.permission_mode ?? ""}
                onChange={(e) => set("permission_mode", e.target.value === "" ? null : e.target.value)}
                className={`${inputClass} ${form.permission_mode === "bypassPermissions" ? "border-danger text-danger" : ""}`}
              >
                {PERMISSIONS.map((p) => (
                  <option key={p.value} value={p.value}>
                    {p.label}
                  </option>
                ))}
              </select>
            </Row>
            <Row label="Claude CLI" hint="Found on your PATH unless set." htmlFor="claude-path">
              <input id="claude-path" data-testid="claude-path" placeholder="claude" className={`${inputClass} font-mono`} {...text("claude_path")} />
            </Row>
          </Card>
        )}

        {tab === "permissions" && (
          <PermissionsPanel
            mode={form.permissions}
            onMode={(mode) => {
              set("permissions", mode);
              props.onPatch({ permissions: mode });
            }}
          />
        )}

        {tab === "knowledge" && <KnowledgePanel onTeams={() => setTab("team")} />}

        {tab === "team" && <TeamPanel />}
      </div>

      {(dirty || error) && (
        <div className="flex min-h-9 items-center justify-end gap-3">
          {error && (
            <p data-testid="settings-error" className="mr-auto text-[length:calc(12.5px*var(--pf-text,1))] text-danger">
              {error}
            </p>
          )}
          {dirty && modeChanged && <span className="text-[length:calc(12px*var(--pf-text,1))] text-dim">Open tabs restart in the new mode. Conversations carry over.</span>}
          {dirty && (
            <>
              <button
                type="button"
                onClick={() =>
                  setForm({
                    ...props.settings,
                    theme: form.theme,
                    keep_awake: form.keep_awake,
                    open_at_login: form.open_at_login,
                  })
                }
                className="rounded-lg px-3 py-1.5 text-[length:calc(13px*var(--pf-text,1))] font-medium text-dim hover:bg-raised hover:text-fg"
              >
                Discard
              </button>
              <button
                type="button"
                data-testid="settings-save"
                onClick={save}
                disabled={saving}
                className="rounded-lg bg-ink px-4 py-1.5 text-[length:calc(13px*var(--pf-text,1))] font-medium text-ink-fg hover:opacity-90 disabled:opacity-40"
              >
                {saving ? "Saving…" : "Save"}
              </button>
            </>
          )}
        </div>
      )}
    </div>
  );
}
