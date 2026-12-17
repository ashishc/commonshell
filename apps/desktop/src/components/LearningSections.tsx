import { Check, ChevronRight, Circle, Copy, ShieldAlert } from "lucide-react";
import { memo, useEffect, useState } from "react";
import {
  type Correction,
  type Guidance,
  type Knowledge,
  type MemorySettings,
  type Procedure,
  loadMemorySettings,
  peekMemorySettings,
  saveMemorySetting,
} from "../knowledge";
import { Card } from "./SettingsPanel";

/** Collapse long lists to a compact first page on desktop and phone, with one-click expand. */
const LIST_PREVIEW = 4;

/** Collapse a possibly multi-line command to a single scannable preview line. */
export function compactCommand(command: string): string {
  return command.trim().replace(/\s+/g, " ");
}

/** True when `verify` repeats the final step, so we don't show the same long command twice. */
export function isDuplicateVerify(steps: string[], verify?: string | null): boolean {
  const v = verify?.trim();
  const last = steps.at(-1)?.trim();
  return Boolean(v && last && v === last);
}

// The parts of Settings → Knowledge → Learnings that show how far each lesson
// can be trusted, what the user asked agents to do, the procedures learned
// from failed commands, the corrections made, and how agents reuse research.

/** Trust levels, from the learning log (`cs_memory::trust`). Index = level. */
const LEVELS = [
  { label: "Wrong before", hint: "Corrected: not handed out" },
  { label: "Unproven", hint: "Offered, the lookup still runs" },
  { label: "Proven", hint: "Handed out in place of a search" },
  { label: "Proven well", hint: "Confirmed again and again" },
] as const;

/** One step of the single-hue ramp: the danger status for "wrong", then the learning hue, darker as trust grows. */
function levelFill(level: number): React.CSSProperties {
  if (level === 0) return { background: "var(--danger)" };
  // Mixed with the surface, so each step stays visible in light and dark.
  const share = [0, 40, 70, 100][level];
  return { background: `color-mix(in srgb, var(--viz-learning) ${share}%, var(--surface))` };
}

function day(iso?: string | null): string {
  if (!iso) return "";
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? "" : d.toLocaleDateString(undefined, { month: "short", day: "numeric", year: "numeric" });
}

/** How far each lesson can be trusted: one bar per kind, segments by level. */
export const TrustCard = memo(function TrustCard(props: { trust: Knowledge["trust"]; grades: Knowledge["grades"] }): React.JSX.Element {
  return (
    <Card title="How far to trust it">
      <div data-testid="knowledge-trust" className="flex flex-col gap-4 px-4 py-3.5">
        <TrustBar label="Learnings" counts={props.trust.learnings} testid="knowledge-trust-learnings" />
        <TrustBar label="Research" counts={props.trust.research} testid="knowledge-trust-research" />
        <div className="grid grid-cols-3 gap-2 border-t border-line pt-3 text-center">
          <Grade label="Right" value={props.grades.correct} testid="knowledge-grade-correct" />
          <Grade label="Partly right" value={props.grades.partial} testid="knowledge-grade-partial" />
          <Grade label="Corrected" value={props.grades.wrong} testid="knowledge-grade-wrong" />
        </div>
        <p className="text-[length:calc(11.5px*var(--cs-text,1))] leading-relaxed text-subtle">
          A lesson earns trust when a session uses it and the work checks out (a test passes, nothing is redirected). One correction
          drops it back to wrong, until it's proven again.
        </p>
      </div>
    </Card>
  );
});

function TrustBar(props: { label: string; counts: number[]; testid: string }): React.JSX.Element {
  const total = props.counts.reduce((a, b) => a + b, 0);
  return (
    <div className="flex flex-col gap-2" data-testid={props.testid}>
      <div className="flex items-baseline justify-between text-[length:calc(12px*var(--cs-text,1))]">
        <span className="font-medium">{props.label}</span>
        <span className="tabular-nums text-dim">{total === 0 ? "none yet" : `${total.toLocaleString()} in total`}</span>
      </div>
      {total > 0 ? (
        <div role="img" aria-label={LEVELS.map((l, i) => `${l.label} ${props.counts[i]}`).join(", ")} className="flex h-3 gap-0.5 overflow-hidden rounded-full">
          {props.counts.map((n, i) =>
            n > 0 ? <span key={i} style={{ ...levelFill(i), width: `${(n / total) * 100}%` }} className="min-w-1.5 rounded-full" /> : null,
          )}
        </div>
      ) : (
        <div className="h-3 rounded-full bg-raised" />
      )}
      <ul className="grid grid-cols-2 gap-x-4 gap-y-1 text-[length:calc(11.5px*var(--cs-text,1))] sm:grid-cols-4">
        {LEVELS.map((l, i) => (
          <li key={l.label} title={l.hint} className="flex items-center gap-1.5">
            <span className="size-2.5 shrink-0 rounded-sm" style={levelFill(i)} aria-hidden="true" />
            <span className="text-dim">{l.label}</span>
            <span className="ml-auto tabular-nums">{props.counts[i] ?? 0}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}

function Grade(props: { label: string; value: number; testid: string }): React.JSX.Element {
  return (
    <div data-testid={props.testid} className="flex flex-col gap-0.5">
      <span className="text-[length:calc(18px*var(--cs-text,1))] font-semibold tabular-nums">{props.value.toLocaleString()}</span>
      <span className="text-[length:calc(11px*var(--cs-text,1))] text-dim">{props.label}</span>
    </div>
  );
}

/** The standing instructions the user gave, and whether they've been confirmed. */
export const GuidanceCard = memo(function GuidanceCard(props: { guidance: Knowledge["guidance"]; phone?: boolean }): React.JSX.Element {
  const g = props.guidance;
  const [expanded, setExpanded] = useState(false);
  const capped = !expanded && g.items.length > LIST_PREVIEW;
  const items = capped ? g.items.slice(0, LIST_PREVIEW) : g.items;
  return (
    <Card title="What you asked for">
      <div data-testid="knowledge-guidance" className="flex flex-col">
        <div className="flex items-center gap-2 px-4 py-2.5 text-[length:calc(12px*var(--cs-text,1))] text-dim">
          <span className="tabular-nums">
            <b className="text-fg">{g.confirmed}</b> of {g.total} confirmed
          </span>
        </div>
        {g.items.length === 0 ? (
          <p className="px-4 py-3 text-[length:calc(12.5px*var(--cs-text,1))] leading-relaxed text-dim">
            Say how you want things done ("always…", "never…", "from now on…") and it's kept here and handed to every later task.
          </p>
        ) : (
          <>
            <ul className="flex flex-col divide-y divide-line">
              {items.map((item, i) => (
                <GuidanceRow key={i} item={item} />
              ))}
            </ul>
            {g.items.length > LIST_PREVIEW && (
              <button
                type="button"
                data-testid="knowledge-guidance-toggle"
                onClick={() => setExpanded((e) => !e)}
                className="border-t border-line px-4 py-2 text-left text-[length:calc(12px*var(--cs-text,1))] font-medium text-dim transition-colors hover:bg-raised/60 hover:text-fg active:bg-raised"
              >
                {expanded ? "Show fewer" : `Show all ${g.items.length}`}
              </button>
            )}
          </>
        )}
      </div>
    </Card>
  );
});

function GuidanceRow(props: { item: Guidance }): React.JSX.Element {
  const c = props.item.confirmed;
  return (
    <li className="flex items-start gap-3 px-4 py-2.5 text-[length:calc(12.5px*var(--cs-text,1))]">
      <span
        className={`mt-0.5 inline-flex shrink-0 items-center gap-1 rounded-full px-2 py-0.5 text-[length:calc(11px*var(--cs-text,1))] font-medium ${
          c ? "bg-accent-soft text-fg" : "bg-raised text-dim"
        }`}
      >
        {c ? <Check size={11} strokeWidth={2.4} /> : <Circle size={9} strokeWidth={2.2} />}
        {c ? "Confirmed" : "Unconfirmed"}
      </span>
      <span className="line-clamp-2 min-w-0 flex-1 leading-snug">{props.item.text}</span>
      {props.item.uses > 0 && <span className="shrink-0 tabular-nums text-subtle">{props.item.uses}×</span>}
    </li>
  );
}

/** Procedures learned from commands that failed and what worked instead. */
export const ProceduresCard = memo(function ProceduresCard(props: { procedures: Procedure[]; phone?: boolean }): React.JSX.Element {
  const [showAll, setShowAll] = useState(false);
  const [openRows, setOpenRows] = useState<Set<number>>(() => new Set());
  const capped = !showAll && props.procedures.length > LIST_PREVIEW;
  const items = capped ? props.procedures.slice(0, LIST_PREVIEW) : props.procedures;

  const toggleRow = (index: number) => {
    setOpenRows((prev) => {
      const next = new Set(prev);
      if (next.has(index)) next.delete(index);
      else next.add(index);
      return next;
    });
  };

  const toggleList = () => {
    setShowAll((wasOpen) => {
      if (wasOpen) {
        setOpenRows((prev) => new Set([...prev].filter((idx) => idx < LIST_PREVIEW)));
      }
      return !wasOpen;
    });
  };

  return (
    <Card title="Procedures learned">
      <div data-testid="knowledge-procedures" className="flex min-w-0 flex-col">
        {props.procedures.length === 0 ? (
          <p className="px-4 py-3 text-[length:calc(12.5px*var(--cs-text,1))] leading-relaxed text-dim">
            When a command fails and a changed form works, or a check passes only with settings in front of it, the working form is
            kept here with a command to check it.
          </p>
        ) : (
          <>
            <div className="flex items-center justify-between gap-2 border-b border-line px-4 py-2.5 text-[length:calc(12px*var(--cs-text,1))] text-dim">
              <span className="tabular-nums">
                <b className="text-fg">{props.procedures.length}</b> learned
              </span>
              {openRows.size > 0 && (
                <button
                  type="button"
                  data-testid="knowledge-procedures-collapse-all"
                  onClick={() => setOpenRows(new Set())}
                  className="shrink-0 font-medium text-dim hover:text-fg"
                >
                  Collapse all
                </button>
              )}
            </div>
            <ul className="flex flex-col divide-y divide-line">
              {items.map((p, i) => (
                <ProcedureRow key={i} p={p} open={openRows.has(i)} onToggle={() => toggleRow(i)} />
              ))}
            </ul>
            {props.procedures.length > LIST_PREVIEW && (
              <button
                type="button"
                data-testid="knowledge-procedures-toggle"
                onClick={toggleList}
                className="border-t border-line px-4 py-2 text-left text-[length:calc(12px*var(--cs-text,1))] font-medium text-dim transition-colors hover:bg-raised/60 hover:text-fg active:bg-raised"
              >
                {showAll ? "Show fewer" : `Show all ${props.procedures.length}`}
              </button>
            )}
          </>
        )}
      </div>
    </Card>
  );
});

function ProcedureRow(props: { p: Procedure; open: boolean; onToggle: () => void }): React.JSX.Element {
  const { p, open, onToggle } = props;
  const title = p.request || p.project || "Learned in a session";
  const preview = compactCommand(p.steps[0] ?? "");
  const extraSteps = Math.max(0, p.steps.length - 1);
  const sameVerify = isDuplicateVerify(p.steps, p.verify);
  const distinctVerify = p.verify && !sameVerify ? p.verify : null;

  return (
    <li className="flex min-w-0 flex-col text-[length:calc(12.5px*var(--cs-text,1))]">
      <button
        type="button"
        data-testid="knowledge-procedure-toggle"
        aria-expanded={open}
        onClick={onToggle}
        className="flex w-full min-w-0 items-start gap-2.5 px-4 py-2.5 text-left transition-colors hover:bg-raised/50 active:bg-raised focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-accent"
      >
        <ChevronRight
          size={13}
          strokeWidth={2.2}
          className={`mt-[3px] shrink-0 text-subtle transition-transform motion-reduce:transition-none ${open ? "rotate-90 text-fg" : ""}`}
        />
        <span className="flex min-w-0 flex-1 flex-col gap-0.5">
          <span className="truncate leading-snug font-medium text-fg">{title}</span>
          {!open && preview && (
            <span className="flex min-w-0 items-baseline gap-1.5 font-mono text-[length:calc(11.5px*var(--cs-text,1))]">
              <span aria-hidden="true" className="shrink-0 text-subtle select-none">
                $
              </span>
              <code className="min-w-0 flex-1 truncate text-dim">{preview}</code>
              {extraSteps > 0 && (
                <span className="shrink-0 font-sans text-[length:calc(11px*var(--cs-text,1))] text-subtle tabular-nums">
                  +{extraSteps}
                </span>
              )}
            </span>
          )}
        </span>
        {p.uses > 0 && <span className="shrink-0 tabular-nums text-subtle">{p.uses}×</span>}
      </button>
      {open && (
        <div data-testid="knowledge-procedure-details" className="flex min-w-0 flex-col gap-2 px-4 pt-0.5 pb-3.5 pl-[34px]">
          {/* Unified command diff: failed command + error above, working step(s) below. */}
          <div className="min-w-0 overflow-hidden rounded-lg border border-line">
            {p.failed && (
              <div
                data-testid="knowledge-procedure-failed"
                className="flex min-w-0 flex-col gap-1 border-b border-line px-2.5 py-2"
                style={{ background: "color-mix(in srgb, var(--danger) 5%, var(--canvas))" }}
              >
                <div className="flex min-w-0 items-start gap-2">
                  <span
                    aria-label="Failed command"
                    className="w-3 shrink-0 text-center font-mono text-[length:calc(12px*var(--cs-text,1))] leading-snug font-semibold text-danger select-none"
                  >
                    −
                  </span>
                  <code className="block max-h-36 min-w-0 flex-1 overflow-y-auto font-mono text-[length:calc(11.5px*var(--cs-text,1))] leading-snug whitespace-pre-wrap [overflow-wrap:anywhere] text-dim select-text">
                    {p.failed.trim()}
                  </code>
                </div>
                {p.error && (
                  <p className="line-clamp-3 pl-5 text-[length:calc(11.5px*var(--cs-text,1))] leading-snug [overflow-wrap:anywhere] text-subtle">
                    {p.error}
                  </p>
                )}
              </div>
            )}
            <div className="flex min-w-0 flex-col divide-y divide-line">
              {p.steps.map((step, i) => (
                <DiffCommand
                  key={i}
                  marker={i === 0 ? "+" : `${i + 1}`}
                  markerLabel={i === 0 ? "Working command" : `Step ${i + 1}`}
                  command={step}
                  tint="work"
                  note={
                    i === p.steps.length - 1
                      ? sameVerify
                        ? "Same command verifies it."
                        : !p.failed
                          ? "Needs the settings in front of it to pass."
                          : undefined
                      : undefined
                  }
                />
              ))}
            </div>
          </div>
          {distinctVerify && (
            <div data-testid="knowledge-procedure-verify" className="flex min-w-0 flex-col gap-1">
              <span className="text-[length:calc(11.5px*var(--cs-text,1))] text-subtle">Verify with</span>
              <div className="min-w-0 overflow-hidden rounded-lg border border-line">
                <DiffCommand marker="✓" markerLabel="Verify command" command={distinctVerify} tint="neutral" />
              </div>
            </div>
          )}
          {p.request && p.project && (
            <span className="text-[length:calc(11px*var(--cs-text,1))] text-subtle">{p.project}</span>
          )}
        </div>
      )}
    </li>
  );
}

function DiffCommand(props: {
  marker: string;
  markerLabel: string;
  command: string;
  tint: "work" | "neutral";
  note?: string;
}): React.JSX.Element {
  const [copied, setCopied] = useState(false);
  const text = props.command.trim();
  const copy = () => {
    void navigator.clipboard?.writeText(text).then(() => {
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1500);
    });
  };
  return (
    <div
      className="relative flex min-w-0 flex-col gap-1 px-2.5 py-2"
      style={
        props.tint === "work"
          ? { background: "color-mix(in srgb, var(--viz-topic) 7%, var(--surface))" }
          : { background: "var(--raised)" }
      }
    >
      <div className="flex min-w-0 items-start gap-2 pr-7">
        <span
          aria-label={props.markerLabel}
          className="w-3 shrink-0 text-center font-mono text-[length:calc(12px*var(--cs-text,1))] leading-snug font-semibold select-none"
          style={props.tint === "work" ? { color: "var(--viz-topic)" } : { color: "var(--subtle)" }}
        >
          {props.marker}
        </span>
        <code className="block max-h-40 min-w-0 flex-1 overflow-y-auto font-mono text-[length:calc(11.5px*var(--cs-text,1))] leading-snug whitespace-pre-wrap [overflow-wrap:anywhere] text-fg select-text">
          {text}
        </code>
      </div>
      {props.note && (
        <p className="pl-5 text-[length:calc(11px*var(--cs-text,1))] leading-snug text-dim">{props.note}</p>
      )}
      <button
        type="button"
        data-testid="knowledge-procedure-copy"
        onClick={copy}
        title={copied ? "Copied" : "Copy command"}
        aria-label={copied ? "Copied" : "Copy command"}
        className="absolute top-1.5 right-1.5 grid size-6 place-items-center rounded text-subtle transition-colors hover:bg-surface hover:text-fg focus-visible:outline-2 focus-visible:outline-accent"
      >
        {copied ? <Check size={12} strokeWidth={2.4} /> : <Copy size={12} strokeWidth={2} />}
      </button>
    </div>
  );
}

/** Corrections: lessons that were wrong when used, and what showed it. */
export const CorrectionsCard = memo(function CorrectionsCard(props: { corrections: Correction[]; phone?: boolean }): React.JSX.Element {
  const [expanded, setExpanded] = useState(false);
  const capped = !expanded && props.corrections.length > LIST_PREVIEW;
  const items = capped ? props.corrections.slice(0, LIST_PREVIEW) : props.corrections;
  return (
    <Card title="Corrections">
      <div data-testid="knowledge-corrections" className="flex flex-col">
        {props.corrections.length === 0 ? (
          <p className="px-4 py-3 text-[length:calc(12.5px*var(--cs-text,1))] leading-relaxed text-dim">
            Nothing has been corrected. When you say a lesson or answer was wrong, or ask for a fresh check that disagrees, it's
            listed here with what showed it.
          </p>
        ) : (
          <>
            <ul className="flex flex-col divide-y divide-line">
              {items.map((c, i) => (
                <li key={i} className="flex flex-col gap-1 px-4 py-2.5 text-[length:calc(12.5px*var(--cs-text,1))]">
                  <span className="flex items-center gap-1.5 text-[length:calc(11.5px*var(--cs-text,1))] text-danger">
                    <ShieldAlert size={13} className="shrink-0" />
                    <span className="font-medium">Corrected</span>
                    <span className="text-subtle">· {day(c.at)}</span>
                  </span>
                  <span className="line-clamp-2 leading-snug">{c.text}</span>
                  <span className="line-clamp-1 text-[length:calc(11.5px*var(--cs-text,1))] text-subtle">{c.signal}</span>
                </li>
              ))}
            </ul>
            {props.corrections.length > LIST_PREVIEW && (
              <button
                type="button"
                data-testid="knowledge-corrections-toggle"
                onClick={() => setExpanded((e) => !e)}
                className="border-t border-line px-4 py-2 text-left text-[length:calc(12px*var(--cs-text,1))] font-medium text-dim transition-colors hover:bg-raised/60 hover:text-fg active:bg-raised"
              >
                {expanded ? "Show fewer" : `Show all ${props.corrections.length}`}
              </button>
            )}
          </>
        )}
      </div>
    </Card>
  );
});

const REUSE: { value: string; label: string; hint: string }[] = [
  { value: "auto", label: "By trust", hint: "Proven answers are handed over in place of a search; the rest is offered." },
  { value: "skip", label: "Always", hint: "Earlier answers stand in for a repeat search, whatever their trust." },
  { value: "offer", label: "Offer", hint: "Earlier answers are shown, but the search still runs." },
  { value: "off", label: "Off", hint: "Never reuse earlier research." },
];

const MODELS: { value: string; label: string; hint: string }[] = [
  { value: "haiku", label: "Haiku", hint: "Fastest and cheapest." },
  { value: "sonnet", label: "Sonnet", hint: "A balance of speed and care." },
  { value: "opus", label: "Opus", hint: "Most careful, slowest." },
];

/** How agents reuse research, and which model writes the learnings. Saved to the settings file. */
export const ReuseSettings = memo(function ReuseSettings(): React.JSX.Element {
  const [s, setS] = useState<MemorySettings | null>(() => peekMemorySettings());
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState<string | null>(null);
  useEffect(() => {
    loadMemorySettings()
      .then(setS)
      .catch((e) => setError(String(e)));
  }, []);

  const save = (name: keyof MemorySettings, value: string) => {
    setSaving(name);
    setError(null);
    saveMemorySetting(name, value)
      .then(setS)
      .catch((e) => setError(String(e)))
      .finally(() => setSaving(null));
  };

  if (!s) {
    return (
      <Card title="How agents reuse it">
        <p className="px-4 py-3 text-[length:calc(12.5px*var(--cs-text,1))] text-dim">{error ?? "Reading the settings…"}</p>
      </Card>
    );
  }
  return (
    <Card title="How agents reuse it">
      <div className="flex flex-col gap-4 px-4 py-3.5">
        <Choice
          testid="knowledge-reuse-research"
          legend="Earlier research"
          value={s.research_reuse.value}
          options={REUSE}
          disabled={s.research_reuse.overridden || saving !== null}
          overridden={s.research_reuse.overridden ? s.research_reuse.env : null}
          onChange={(v) => save("research_reuse", v)}
        />
        <Choice
          testid="knowledge-reuse-model"
          legend="Model that writes learnings"
          value={s.summary_model.value}
          options={MODELS}
          disabled={s.summary_model.overridden || saving !== null}
          overridden={s.summary_model.overridden ? s.summary_model.env : null}
          onChange={(v) => save("summary_model", v)}
        />
        {error && <p className="text-[length:calc(12px*var(--cs-text,1))] text-danger">Couldn't save that: {error}</p>}
      </div>
    </Card>
  );
});

function Choice(props: {
  testid: string;
  legend: string;
  value: string;
  options: { value: string; label: string; hint: string }[];
  disabled: boolean;
  overridden: string | null;
  onChange: (value: string) => void;
}): React.JSX.Element {
  const current = props.options.find((o) => o.value === props.value);
  return (
    <div data-testid={props.testid} className="flex flex-col gap-2">
      <div className="flex items-baseline justify-between gap-3">
        <span className="text-[length:calc(12.5px*var(--cs-text,1))] font-medium">{props.legend}</span>
        {props.overridden && <span className="text-[length:calc(11px*var(--cs-text,1))] text-subtle">Set by {props.overridden}</span>}
      </div>
      <div role="radiogroup" aria-label={props.legend} className="flex flex-wrap gap-1 rounded-lg bg-canvas p-0.5">
        {props.options.map((o) => {
          const on = o.value === props.value;
          return (
            <button
              key={o.value}
              type="button"
              role="radio"
              aria-checked={on}
              disabled={props.disabled}
              data-testid={`${props.testid}-${o.value}`}
              onClick={() => !on && props.onChange(o.value)}
              className={`min-w-0 flex-auto rounded-md px-2.5 py-1.5 text-[length:calc(12px*var(--cs-text,1))] font-medium whitespace-nowrap transition-colors disabled:cursor-default ${
                on ? "bg-surface text-fg shadow-sm" : "text-dim hover:text-fg"
              }`}
            >
              {o.label}
            </button>
          );
        })}
      </div>
      {current && <p className="text-[length:calc(11.5px*var(--cs-text,1))] leading-snug text-subtle">{current.hint}</p>}
    </div>
  );
}
