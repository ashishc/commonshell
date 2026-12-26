import { Bot, Brain, Info, Minus, MessageSquare, Monitor, Moon, Plus, ShieldCheck, SlidersHorizontal, Smartphone, SquareTerminal, Sun, Users, X } from "lucide-react";
import { useEffect, useState } from "react";
import { computer } from "../format";
import { sessions, type AgentInfo, type AgentRouting, type AgentTasks, type Mode, type RoutingStrategy, type Settings } from "../sessions";
import { teamAvailable } from "../team";
import { setTelemetry, telemetryEnabled, telemetryPanel } from "../telemetry";
import { TEXT_SCALE_MAX, TEXT_SCALE_MIN, TEXT_SCALE_STEP, desktopTextScale, setDesktopTextScale } from "../theme";
import { PermissionsPanel } from "./PermissionsPanel";
import { PhoneSettings } from "./PhoneSettings";
import { KnowledgePanel } from "./KnowledgePanel";
import { DEFAULT_PHONE_WEB, PhonePairing } from "./PhonePairing";
import { AboutPanel } from "./AboutPanel";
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

export type Tab = "general" | "claude" | "permissions" | "phone" | "knowledge" | "team" | "about";

const TABS: { id: Tab; label: string; icon: typeof Sun }[] = [
  { id: "general", label: "General", icon: SlidersHorizontal },
  { id: "claude", label: "Claude", icon: Bot },
  { id: "permissions", label: "Permissions", icon: ShieldCheck },
  { id: "phone", label: "Phone", icon: Smartphone },
  ...(teamAvailable
    ? [
        { id: "knowledge" as const, label: "Memory", icon: Brain },
        { id: "team" as const, label: "Team", icon: Users },
      ]
    : []),
  { id: "about", label: "About", icon: Info },
];

const PERMISSIONS: { value: string; label: string }[] = [
  { value: "", label: "Ask before edits and commands" },
  { value: "acceptEdits", label: "Accept file edits" },
  { value: "plan", label: "Plan only, no changes" },
  { value: "bypassPermissions", label: "Allow everything" },
];

export const inputClass =
  "w-72 max-w-full rounded-lg border border-line bg-canvas px-2.5 py-1.5 text-[length:calc(13px*var(--cs-text,1))] text-fg outline-none placeholder:text-subtle focus:border-accent";

/** A small on/off switch for a settings row. */
export function RowSwitch(props: { id: string; on: boolean; label?: string; disabled?: boolean; onChange: (on: boolean) => void }): React.JSX.Element {
  return (
    <button
      id={props.id}
      type="button"
      role="switch"
      aria-checked={props.on}
      aria-label={props.label}
      data-testid={props.id}
      disabled={props.disabled}
      onClick={() => props.onChange(!props.on)}
      className={`relative h-[22px] w-[38px] shrink-0 rounded-full transition-colors disabled:opacity-50 ${props.on ? "bg-ok" : "bg-line-strong"}`}
    >
      <span className={`absolute top-[3px] left-[3px] size-4 rounded-full bg-white shadow transition-transform ${props.on ? "translate-x-4" : ""}`} />
    </button>
  );
}

/** Usage counts: off until the person turns them on here. About lists what is counted. */
function TelemetrySetting(): React.JSX.Element {
  const [on, setOn] = useState<boolean | null>(null);
  useEffect(() => {
    telemetryEnabled()
      .then(setOn)
      .catch(() => setOn(false));
  }, []);
  const change = (next: boolean) => {
    setTelemetry(next)
      .then(() => setOn(next))
      .catch(() => {});
  };
  return (
    <Row
      label="Share anonymous usage counts"
      htmlFor="telemetry-switch"
      hint="Off unless you turn it on. Counts only: how often Commonshell opens, learnings recorded and recalled, research reused, browser tests passed, and panels you open. Never prompts, code, names or anything you type. See Settings → About."
    >
      <RowSwitch id="telemetry-switch" on={on === true} disabled={on === null} onChange={change} />
    </Row>
  );
}

export function Card({ title, children }: { title: string; children: React.ReactNode }): React.JSX.Element {
  return (
    <section className="flex flex-col gap-2">
      <h3 className="px-1 text-[length:calc(11px*var(--cs-text,1))] font-semibold tracking-[0.08em] text-subtle uppercase">{title}</h3>
      <div className="divide-y divide-line rounded-xl border border-line bg-surface">{children}</div>
    </section>
  );
}

export function Row(props: { label: string; hint?: string; htmlFor?: string; children: React.ReactNode }): React.JSX.Element {
  return (
    <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-2 px-4 py-3">
      <div className="min-w-0">
        <label htmlFor={props.htmlFor} className="block text-[length:calc(13px*var(--cs-text,1))] font-medium text-fg">
          {props.label}
        </label>
        {props.hint && <p className="mt-0.5 text-[length:calc(12px*var(--cs-text,1))] text-dim">{props.hint}</p>}
      </div>
      {props.children}
    </div>
  );
}

/** Settings → Claude: which agent new Claude tabs run, from those set up on this Mac. */
function DefaultAgentRow(props: { value: string | null; onChange: (agent: string | null) => void }): React.JSX.Element {
  const [agents, setAgents] = useState<AgentInfo[] | null>(null);
  useEffect(() => {
    sessions
      .agents()
      .then(setAgents)
      .catch(() => setAgents([]));
  }, []);
  const known = agents ?? [];
  // Settings saved before this option existed don't have it.
  const value = props.value || null;
  // A saved agent that's gone from this Mac stays listed, so it can be seen and cleared.
  const missing = value !== null && agents !== null && !known.some((a) => a.name === value);
  const picked = known.find((a) => a.name === value);
  const hint =
    picked?.description ||
    (missing
      ? `This agent isn't on this ${computer} anymore.`
      : agents !== null && known.length === 0
        ? `No agents on this ${computer} yet. Add them in ~/.claude/agents, or install a plugin that has some.`
        : "New Claude tabs start as this agent.");
  return (
    <Row label="Default agent" hint={hint} htmlFor="default-agent">
      <select
        id="default-agent"
        data-testid="default-agent"
        value={value ?? ""}
        onChange={(e) => props.onChange(e.target.value === "" ? null : e.target.value)}
        className={inputClass}
      >
        <option value="">Claude Code (no agent)</option>
        {known.map((a) => (
          <option key={a.name} value={a.name}>
            {a.source === "user" ? a.name : `${a.name} (${a.source})`}
          </option>
        ))}
        {missing && <option value={value ?? ""}>{props.value} (missing)</option>}
      </select>
    </Row>
  );
}

/** Settings → Permissions: the rules for tasks from paired AI agents. */
function AgentTasksCard(props: { value: AgentTasks; /** On a phone: shown, changed only on the Mac. */ locked: boolean; onChange: (next: AgentTasks) => void }): React.JSX.Element {
  const v = props.value;
  const limit = (key: "daily_cap" | "concurrent", max: number, off = false) => (
    <input
      id={`agent-${key}`}
      data-testid={`agent-${key}`}
      type="number"
      min={1}
      max={max}
      defaultValue={v[key]}
      disabled={props.locked || !v.own_agents || off}
      onBlur={(e) => {
        const n = Math.min(max, Math.max(1, Math.round(Number(e.target.value)) || 1));
        e.target.value = String(n);
        if (n !== v[key]) props.onChange({ ...v, [key]: n });
      }}
      className={`${inputClass} w-20 text-right disabled:opacity-60`}
    />
  );
  return (
    <Card title="Tasks from AI agents">
      <p className="px-4 py-3 text-[length:calc(12px*var(--cs-text,1))] leading-relaxed text-dim">
        {props.locked ? "Change these on your Mac. " : ""}Tasks an agent you paired sends here run without asking for each command. Destructive steps, spending and changes others see still ask unless Allow everything is chosen above.
      </p>
      <Row
        label="I run every agent I pair myself"
        hint="Off: no agent can pair or send tasks. Don't pair an agent that other people can give work to."
        htmlFor="agent-own"
      >
        <RowSwitch id="agent-own" on={v.own_agents} disabled={props.locked} onChange={(own_agents) => props.onChange({ ...v, own_agents })} />
      </Row>
      <Row
        label="Claude account"
        hint={
          v.billing === "api_key"
            ? "Tasks are billed to your Anthropic API key. Add it with `cs auth set-key`; without one, tasks are refused."
            : "Tasks count against the plan your Claude Code is signed in with. Anthropic may restrict plans used for automated work; an API key is the safer choice."
        }
        htmlFor="agent-billing"
      >
        <select
          id="agent-billing"
          data-testid="agent-billing"
          value={v.billing}
          disabled={props.locked || !v.own_agents}
          onChange={(e) => props.onChange({ ...v, billing: e.target.value as AgentTasks["billing"] })}
          className={`${inputClass} disabled:opacity-60`}
        >
          <option value="api_key">Anthropic API key</option>
          <option value="claude_login">My Claude Code login</option>
        </select>
      </Row>
      <Row
        label="Limit tasks per day"
        hint={v.daily_cap_on ? "Each agent may start this many tasks in any 24 hours." : "Off: no daily limit. Turn on to cap how many tasks each agent starts in 24 hours."}
        htmlFor="agent-daily_cap_on"
      >
        <RowSwitch
          id="agent-daily_cap_on"
          on={v.daily_cap_on}
          disabled={props.locked || !v.own_agents}
          onChange={(daily_cap_on) => props.onChange({ ...v, daily_cap_on })}
        />
      </Row>
      <Row label="Tasks per day" hint="For each agent, in any 24 hours, while the limit is on." htmlFor="agent-daily_cap">
        {limit("daily_cap", 200, !v.daily_cap_on)}
      </Row>
      <Row label="Tasks at once" hint="For each agent. More are refused until one finishes." htmlFor="agent-concurrent">
        {limit("concurrent", 10)}
      </Row>
      {v.routing && (() => {
        const r = v.routing;
        const setRouting = (patch: Partial<AgentRouting>) => props.onChange({ ...v, routing: { ...r, ...patch } });
        return (
          <>
            <Row
              label="Claude / Antigravity routing"
              hint={
                r.strategy === "fallback_only"
                  ? "Start auto tasks on Claude and hand over to Antigravity only after Claude hits a usage limit."
                  : r.strategy === "balanced"
                    ? "Route routine/E2E/heavy work to Antigravity, keep Claude for audits/design, switch proactively before Claude's quota hits 100%, and split parallel tasks."
                    : "Send auto tasks to Antigravity by default; use Claude only for Claude-strength tasks or explicit agent: claude."
              }
              htmlFor="agent-routing-strategy"
            >
              <select
                id="agent-routing-strategy"
                data-testid="agent-routing-strategy"
                value={r.strategy}
                disabled={props.locked || !v.own_agents}
                onChange={(e) => setRouting({ strategy: e.target.value as RoutingStrategy })}
                className={`${inputClass} disabled:opacity-60`}
              >
                <option value="fallback_only">Fallback only</option>
                <option value="balanced">Balanced (Claude + Antigravity)</option>
                <option value="antigravity_first">Antigravity first</option>
              </select>
            </Row>
            {r.strategy !== "fallback_only" && (
              <>
                <Row
                  label="Switch before Claude 5h limit (%)"
                  hint="Proactively route auto tasks to Antigravity once Claude's 5-hour session usage reaches this percentage."
                  htmlFor="agent-session-threshold"
                >
                  <input
                    id="agent-session-threshold"
                    data-testid="agent-session-threshold"
                    type="number"
                    min={1}
                    max={100}
                    defaultValue={r.claude_session_threshold}
                    disabled={props.locked || !v.own_agents}
                    onBlur={(e) => {
                      const n = Math.min(100, Math.max(1, Math.round(Number(e.target.value)) || 75));
                      e.target.value = String(n);
                      if (n !== r.claude_session_threshold) setRouting({ claude_session_threshold: n });
                    }}
                    className={`${inputClass} w-20 text-right disabled:opacity-60`}
                  />
                </Row>
                <Row
                  label="Switch before Claude 7d limit (%)"
                  hint="Proactively route auto tasks to Antigravity once Claude's weekly usage reaches this percentage."
                  htmlFor="agent-weekly-threshold"
                >
                  <input
                    id="agent-weekly-threshold"
                    data-testid="agent-weekly-threshold"
                    type="number"
                    min={1}
                    max={100}
                    defaultValue={r.claude_weekly_threshold}
                    disabled={props.locked || !v.own_agents}
                    onBlur={(e) => {
                      const n = Math.min(100, Math.max(1, Math.round(Number(e.target.value)) || 80));
                      e.target.value = String(n);
                      if (n !== r.claude_weekly_threshold) setRouting({ claude_weekly_threshold: n });
                    }}
                    className={`${inputClass} w-20 text-right disabled:opacity-60`}
                  />
                </Row>
                <Row
                  label="Max parallel Claude tasks"
                  hint="Additional concurrent auto tasks automatically split to Antigravity."
                  htmlFor="agent-max-claude-concurrent"
                >
                  <input
                    id="agent-max-claude-concurrent"
                    data-testid="agent-max-claude-concurrent"
                    type="number"
                    min={1}
                    max={10}
                    defaultValue={r.max_claude_concurrent}
                    disabled={props.locked || !v.own_agents}
                    onBlur={(e) => {
                      const n = Math.min(10, Math.max(1, Math.round(Number(e.target.value)) || 1));
                      e.target.value = String(n);
                      if (n !== r.max_claude_concurrent) setRouting({ max_claude_concurrent: n });
                    }}
                    className={`${inputClass} w-20 text-right disabled:opacity-60`}
                  />
                </Row>
              </>
            )}
          </>
        );
      })()}
    </Card>
  );
}

export function SettingsPanel(props: {
  settings: Settings;
  /** The section to open on. */
  initialTab?: Tab;
  onSave: (next: Settings) => Promise<void>;
  /** Applies and saves at once, without the Save button (theme, keep awake). */
  onPatch: (patch: Partial<Settings>) => void | Promise<void>;
  onClose: () => void;
  /** On a paired phone: the phone's own appearance under General, no Phone
   * tab (that pairs a phone), and the fields that name what runs on the Mac
   * shown but changed only there (the Mac keeps them whatever is sent). */
  phone?: { macName: string };
}): React.JSX.Element {
  const phone = props.phone;
  const [textScale, setTextScale] = useState(() => desktopTextScale());
  const [tab, setTab] = useState<Tab>(props.initialTab ?? "general");
  const [form, setForm] = useState<Settings>(props.settings);
  const [saving, setSaving] = useState(false);
  useEffect(() => {
    telemetryPanel("settings");
  }, []);
  const [error, setError] = useState<string | null>(null);

  const set = <K extends keyof Settings>(key: K, value: Settings[K]) => setForm((prev) => ({ ...prev, [key]: value }));
  const text = (key: "default_cwd" | "model" | "claude_path" | "app_url" | "app_start") => ({
    value: form[key] ?? "",
    onChange: (e: React.ChangeEvent<HTMLInputElement>) => set(key, e.target.value.trim() === "" ? null : e.target.value),
  });
  // These save on their own, so they never make the form dirty.
  const instant: (keyof Settings)[] = ["theme", "keep_awake", "open_at_login", "permissions", "phone_web_url", "mode", "agent_tasks"];
  // By value: saved settings come back as new objects (the engines list), which aren't changes.
  const same = (a: unknown, b: unknown) => a === b || JSON.stringify(a) === JSON.stringify(b);
  const dirty = (Object.keys(form) as (keyof Settings)[]).some((k) => !instant.includes(k) && !same(form[k], props.settings[k]));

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
    <div data-testid="settings" className={phone ? "flex w-full flex-col gap-6 px-4 pb-8" : "mx-auto flex w-full max-w-2xl flex-col gap-7 px-6 pb-8"}>
      <div className={phone ? "sticky -top-1 z-10 -mx-4 flex flex-col bg-canvas px-4 pt-2" : "sticky top-0 z-10 -mx-6 flex flex-col gap-4 bg-canvas px-6 pt-8"}>
        {!phone && <div className="flex items-center justify-between">
          <h2 className="text-[length:calc(20px*var(--cs-text,1))] font-semibold tracking-tight">Settings</h2>
          <button
            type="button"
            data-testid="settings-close"
            aria-label="Close settings"
            onClick={props.onClose}
            className="grid size-8 place-items-center rounded-lg text-dim hover:bg-raised hover:text-fg"
          >
            <X size={16} strokeWidth={1.8} />
          </button>
        </div>}

        <div role="tablist" aria-label="Settings sections" className="flex flex-wrap gap-1 border-b border-line">
          {TABS.filter(({ id }) => !(phone && id === "phone")).map(({ id, label, icon: Icon }) => (
            <button
              key={id}
              type="button"
              role="tab"
              id={`settings-tab-${id}`}
              aria-selected={tab === id}
              aria-controls="settings-tabpanel"
              data-testid={`settings-tab-${id}`}
              onClick={() => {
                setTab(id);
                if (id === "knowledge" || id === "team") telemetryPanel(id);
              }}
              className={`-mb-px flex shrink-0 items-center gap-1.5 border-b-2 px-3 pt-1 pb-2.5 whitespace-nowrap text-[length:calc(13px*var(--cs-text,1))] font-medium transition-colors ${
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
            {phone ? <PhoneSettings macName={phone.macName} embedded /> : <>
            <SetupCard claudePath={props.settings.claude_path} />

            <Card title="Privacy">
              <TelemetrySetting />
            </Card>

            <Card title="Appearance">
              <Row label="Theme" hint={`System follows your ${computer}'s light and dark setting.`}>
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
                      className={`flex items-center gap-1.5 rounded-md px-3 py-1 text-[length:calc(12.5px*var(--cs-text,1))] font-medium transition-colors ${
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
                  <span data-testid="text-scale-value" className="w-12 text-center text-[length:calc(12.5px*var(--cs-text,1))] font-medium tabular-nums">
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
            </>}

            <Card title={phone ? `Sessions on ${phone.macName}` : "Sessions"}>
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
                        onChange={() => {
                          // Applies at once, like the theme: no Save needed.
                          set("mode", value);
                          props.onPatch({ mode: value });
                        }}
                        data-testid={`mode-${value}`}
                        className="sr-only"
                      />
                      <Icon size={18} strokeWidth={1.7} className={selected ? "text-accent-ink" : "text-dim"} />
                      <span className="min-w-0">
                        <span className="block text-[length:calc(13px*var(--cs-text,1))] font-medium text-fg">{title}</span>
                        <span className="mt-0.5 block text-[length:calc(12px*var(--cs-text,1))] leading-snug text-dim">{description}</span>
                      </span>
                    </label>
                  );
                })}
              </div>
              <p data-testid="mode-hint" className="-mt-1 px-4 pb-3 text-[length:calc(12px*var(--cs-text,1))] text-dim">
                Switches at once: open tabs restart in the new mode, and their conversations carry over.
              </p>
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
              <Row
                label="Start agents in the home folder"
                hint="Off: a tab in your home folder asks first, since an agent there reads Photos, Music, Documents and Downloads and macOS asks you about each."
                htmlFor="allow-home"
              >
                <button
                  id="allow-home"
                  type="button"
                  role="switch"
                  aria-checked={form.allow_home}
                  data-testid="allow-home"
                  onClick={() => set("allow_home", !form.allow_home)}
                  className={`relative h-[22px] w-[38px] shrink-0 rounded-full transition-colors ${form.allow_home ? "bg-ok" : "bg-line-strong"}`}
                >
                  <span
                    className={`absolute top-[3px] left-[3px] size-4 rounded-full bg-white shadow transition-transform ${
                      form.allow_home ? "translate-x-4" : ""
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
              return props.onPatch({ phone_web_url: url });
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
            <DefaultAgentRow value={form.agent} onChange={(agent) => set("agent", agent)} />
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
            <Row label="Claude CLI" hint={phone ? "Change this on your Mac: it picks the program Commonshell runs." : "Found on your PATH unless set."} htmlFor="claude-path">
              <input id="claude-path" data-testid="claude-path" placeholder="claude" disabled={!!phone} className={`${inputClass} font-mono disabled:opacity-60`} {...text("claude_path")} />
            </Row>
          </Card>
        )}

        {tab === "claude" && (
          <Card title="Your app">
            <Row
              label="Address"
              hint="Where the app you're building runs. Agents open it in the Browser to see and use its UI, and you watch."
              htmlFor="app-url"
            >
              <input id="app-url" data-testid="app-url" placeholder="http://localhost:3000" className={`${inputClass} font-mono`} {...text("app_url")} />
            </Row>
            <Row label="Start command" hint={phone ? "Change this on your Mac: it is a command Commonshell runs there." : "Run in the session's folder when the app isn't up. Optional."} htmlFor="app-start">
              <input id="app-start" data-testid="app-start" placeholder="npm run dev" disabled={!!phone} className={`${inputClass} font-mono disabled:opacity-60`} {...text("app_start")} />
            </Row>
          </Card>
        )}

        {tab === "permissions" && (
          <>
            <PermissionsPanel
              mode={form.permissions}
              onMode={(mode) => {
                set("permissions", mode);
                props.onPatch({ permissions: mode });
              }}
            />
            <AgentTasksCard
              value={form.agent_tasks}
              locked={!!phone}
              onChange={(agent_tasks) => {
                set("agent_tasks", agent_tasks);
                props.onPatch({ agent_tasks });
              }}
            />
          </>
        )}

        {tab === "knowledge" && <KnowledgePanel onTeams={() => setTab("team")} />}

        {tab === "team" && <TeamPanel phone={!!phone} />}
        {tab === "about" && <AboutPanel phone={!!phone} />}
      </div>

      {(dirty || saving || error) && (
        <div className="flex min-h-9 items-center justify-end gap-3">
          {error && (
            <p data-testid="settings-error" className="mr-auto text-[length:calc(12.5px*var(--cs-text,1))] text-danger">
              {error}
            </p>
          )}
          {(dirty || saving) && (
            <>
              {!saving && (
                <button
                  type="button"
                  onClick={() =>
                    setForm({
                      ...props.settings,
                      theme: form.theme,
                      keep_awake: form.keep_awake,
                      open_at_login: form.open_at_login,
                      mode: form.mode,
                    })
                  }
                  className="rounded-lg px-3 py-1.5 text-[length:calc(13px*var(--cs-text,1))] font-medium text-dim hover:bg-raised hover:text-fg"
                >
                  Discard
                </button>
              )}
              <button
                type="button"
                data-testid="settings-save"
                onClick={save}
                disabled={saving}
                className="rounded-lg bg-ink px-4 py-1.5 text-[length:calc(13px*var(--cs-text,1))] font-medium text-ink-fg hover:opacity-90 disabled:opacity-40"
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
