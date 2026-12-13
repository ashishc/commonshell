import { Activity, Gauge, Repeat, RefreshCw, Zap } from "lucide-react";
import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { type Tally, type Usage, loadUsage, peekUsage } from "../knowledge";
import { diag } from "../diag";

// Settings → Knowledge → Token use: what the agent sessions cost in context,
// how often the prompt cache served them, and the lookups Commonshell saved.
// Every number is read from the Claude Code transcripts on this Mac.

/** Compact token counts: 996.5M, 12.3K, 840. */
export function tokens(n: number): string {
  if (n >= 1e9) return `${(n / 1e9).toFixed(2)}B`;
  if (n >= 1e6) return `${(n / 1e6).toFixed(1)}M`;
  if (n >= 1e3) return `${(n / 1e3).toFixed(1)}K`;
  return n.toLocaleString();
}

const shortDayCache = new Map<string, string>();
function shortDay(day: string): string {
  const hit = shortDayCache.get(day);
  if (hit !== undefined) return hit;
  const d = new Date(`${day}T00:00:00Z`);
  const formatted = Number.isNaN(d.getTime()) ? day : d.toLocaleDateString(undefined, { month: "short", day: "numeric", timeZone: "UTC" });
  shortDayCache.set(day, formatted);
  return formatted;
}

/** The last days shown in the charts (the table keeps every tab). */
const CHART_DAYS = 30;
/** On mobile, show top 5 tabs initially with one-tap expand for all tabs. */
const PHONE_TABS_LIMIT = 5;

export function UsagePanel(props: { phone?: boolean } = {}): React.JSX.Element {
  const initial = peekUsage();
  const [data, setData] = useState<Usage | null>(() => initial);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(() => !initial);
  const reqSeq = useRef(0);
  const errorRef = useRef<string | null>(null);
  errorRef.current = error;
  const dataRef = useRef<unknown>(null);
  dataRef.current = data;
  const load = useCallback((force = false) => {
    const seq = ++reqSeq.current;
    const started = performance.now();
    diag("screen token use loading", { force, showing: dataRef.current ? "data" : "spinner" });
    setLoading(true);
    setError(null);
    loadUsage(force ? { force: true } : undefined)
      .then((next) => {
        if (reqSeq.current !== seq) return;
        diag("screen token use shown", { ms: Math.round(performance.now() - started), ok: true, force });
        setData(next);
        setError(null);
      })
      .catch((e) => {
        if (reqSeq.current !== seq) return;
        const msg = e instanceof Error ? e.message : String(e ?? "");
        diag("screen token use error", { ms: Math.round(performance.now() - started), ok: false, err: msg || "(empty error)", force, keptData: dataRef.current !== null });
        setError(msg || "Couldn't reach your Mac");
      })
      .finally(() => {
        if (reqSeq.current === seq) setLoading(false);
      });
  }, []);
  useEffect(() => {
    load(false);
  }, [load]);

  useEffect(() => {
    if (!props.phone) return;
    let alive = true;
    let off: (() => void) | undefined;
    void import("@tauri-apps/api/event")
      .then(({ listen }) =>
        listen<{ state?: string }>("phone", ({ payload }) => {
          if (alive && payload?.state === "connected" && errorRef.current) {
            load(true);
          }
        }),
      )
      .then((u) => (alive ? (off = u) : u()))
      .catch(() => {});
    const onOnline = () => {
      if (errorRef.current) load(true);
    };
    window.addEventListener("online", onOnline);
    return () => {
      alive = false;
      off?.();
      window.removeEventListener("online", onOnline);
    };
  }, [props.phone, load]);

  if (error && !data && /command usage not found/i.test(error)) {
    return <Notice>Restart Commonshell to see token use. This version of the app was started before token use was added.</Notice>;
  }
  if (error && !data) {
    return (
      <Notice>
        <span className="min-w-0 flex-1 text-danger">Couldn't read token use: {error}</span>
        <button type="button" onClick={() => load(true)} className="shrink-0 font-medium text-dim hover:text-fg">
          Try again
        </button>
      </Notice>
    );
  }
  if (!data) {
    return (
      <div data-testid="usage-loading" className="flex items-center gap-2 px-1 py-6 text-[length:calc(13px*var(--cs-text,1))] text-dim">
        <RefreshCw size={14} className="animate-spin" /> Reading the session transcripts…
      </div>
    );
  }
  if (data.days.length === 0 && data.total.saved_est_tokens === 0) {
    return (
      <div data-testid="usage-empty" className="flex flex-col items-center gap-2 rounded-2xl border border-line bg-surface px-8 py-10 text-center">
        <h3 className="text-[length:calc(16px*var(--cs-text,1))] font-semibold">No agent sessions to measure yet</h3>
        <p className="max-w-md text-[length:calc(13px*var(--cs-text,1))] leading-relaxed text-dim">
          Token use appears once a Claude session has run. Start one and come back: the numbers come from its transcript.
        </p>
      </div>
    );
  }

  const t = data.total;
  const days = data.days.slice(-CHART_DAYS);
  return (
    <div data-testid="usage" className="flex flex-col gap-7">
      {error && (
        <Notice>
          <span className="min-w-0 flex-1">Showing saved token use · couldn't refresh: {error}</span>
          <button type="button" onClick={() => load(true)} className="shrink-0 font-medium text-fg hover:underline">
            Try again
          </button>
        </Notice>
      )}
      <div className="flex items-start gap-2 px-1">
        <div className="flex min-w-0 flex-1 flex-col gap-1.5">
          <h3 className="text-[length:calc(17px*var(--cs-text,1))] font-semibold tracking-tight">What the agents cost, and what Commonshell saved</h3>
          <p className="text-[length:calc(13px*var(--cs-text,1))] leading-relaxed text-dim">
            Each request sends the whole conversation again. The prompt cache serves most of it at a fraction of the cost; these
            numbers show how much was served that way, and estimate the tokens saved from memory reuse, .side test runs, and lookups
            answered from memory.
          </p>
        </div>
        <button
          type="button"
          data-testid="usage-refresh"
          onClick={() => load(true)}
          disabled={loading}
          title="Read it again"
          className="grid size-7 shrink-0 place-items-center rounded-md text-dim hover:bg-raised hover:text-fg disabled:opacity-50"
        >
          <RefreshCw size={14} strokeWidth={1.9} className={loading ? "animate-spin" : ""} />
        </button>
      </div>

      <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
        <Stat
          testid="usage-cache"
          icon={<Gauge size={15} />}
          value={`${t.cache_pct.toFixed(1)}%`}
          label="Prompt cache hit rate"
          detail={`of ${tokens(t.context)} tokens of context were read from cache`}
        />
        <Stat
          testid="usage-per-prompt"
          icon={<Activity size={15} />}
          value={t.per_prompt.toFixed(1)}
          label="Requests per prompt"
          detail={`${t.prompts.toLocaleString()} prompts, ${t.requests.toLocaleString()} requests`}
        />
        <Stat
          testid="usage-saved"
          icon={<Zap size={15} />}
          value={`≈ ${tokens(t.saved_est_tokens)}`}
          label="Estimated tokens saved"
          detail={`all time · ${savedDetail(t)}`}
          title="Estimate from recorded events: ~3,000 tokens per memory reuse (recall, search, or failure hint), ~2,000 per .side test run, and ~1,500 per lookup answered from memory, plus any measured warm-cache savings."
        />
        <Stat
          testid="usage-retried"
          icon={<Repeat size={15} />}
          value={t.retried.toLocaleString()}
          label="Retries after a stop"
          detail={t.retried === 0 ? "none: agents took the answer" : "the same lookup run again"}
        />
      </div>

      {days.length > 0 && (
        <>
          <Chart
            testid="usage-context"
            title="Context & est. tokens saved per day"
            primaryLabel="Context"
            headline={(i) => tokens(days[i].context)}
            hover={(i) => `tokens of context on ${shortDay(days[i].day)} · ${days[i].requests.toLocaleString()} requests`}
            days={days}
            value={(d) => d.context}
            max={(m) => m}
            format={tokens}
            kind="bars"
            secondary={{
              label: "Est. tokens saved",
              color: "var(--ok)",
              value: (d) => d.saved_est_tokens,
              format: (n) => (n === 0 ? "0" : `≈ ${tokens(n)}`),
              headline: (i) => (days[i].saved_est_tokens > 0 ? `≈ ${tokens(days[i].saved_est_tokens)}` : "0"),
              hover: (i) => `est. saved (${savedDayDetail(days[i])})`,
              title: "Estimated tokens saved per day from real recorded events: ~3,000 per memory reuse, ~2,000 per .side test run, and ~1,500 per lookup answered from memory, plus any measured warm-cache savings.",
            }}
            phone={props.phone}
          />
          <Chart
            testid="usage-cache-chart"
            title="Served from cache, per day"
            headline={(i) => `${days[i].cache_pct.toFixed(1)}%`}
            hover={(i) => `${shortDay(days[i].day)} · ${days[i].misses.toLocaleString()} requests read the whole context again`}
            days={days}
            value={(d) => d.cache_pct}
            max={() => 100}
            format={(n) => `${n}%`}
            kind="line"
            phone={props.phone}
          />
        </>
      )}

      <section className={`flex flex-col gap-2 ${props.phone ? "[content-visibility:auto] [contain-intrinsic-size:auto_220px]" : ""}`}>
        <h4 className="px-1 text-[length:calc(11px*var(--cs-text,1))] font-semibold tracking-[0.08em] text-subtle uppercase">Largest tabs</h4>
        <TabsTable rows={data.tabs} phone={props.phone} />
      </section>

      <p className="px-1 text-[length:calc(12px*var(--cs-text,1))] leading-relaxed text-subtle">
        Estimated tokens saved counts ~3K per memory reuse (recall, search, or failure hint), ~2K per .side test run, and ~1.5K per
        lookup answered from memory, plus any measured warm-cache savings. Cache misses after a pause of over five minutes are when a
        tab sat idle and its cache expired; {t.cold_misses.toLocaleString()} were the first request of a session. Commonshell's own
        summaries used {tokens(t.summary_tokens)} tokens in {t.summaries.toLocaleString()} calls. Context is input plus cache writes
        and reads; output tokens aren't counted.
      </p>
    </div>
  );
}

function Notice(props: { children: React.ReactNode }): React.JSX.Element {
  return (
    <div className="flex items-center gap-3 rounded-xl border border-line bg-surface px-4 py-3 text-[length:calc(13px*var(--cs-text,1))] text-dim">{props.children}</div>
  );
}

const Stat = memo(function Stat(props: { testid: string; icon: React.ReactNode; value: string; label: string; detail: string; title?: string }): React.JSX.Element {
  return (
    <div data-testid={props.testid} title={props.title} className="flex flex-col gap-1 rounded-xl border border-line bg-surface px-3.5 py-3">
      <span className="flex items-center gap-1.5 text-[length:calc(12px*var(--cs-text,1))] font-medium text-dim">
        {props.icon}
        {props.label}
      </span>
      <span data-testid={`${props.testid}-value`} className="text-[length:calc(26px*var(--cs-text,1))] leading-tight font-semibold tracking-tight tabular-nums">
        {props.value}
      </span>
      <span className="text-[length:calc(11.5px*var(--cs-text,1))] leading-snug text-subtle">{props.detail}</span>
    </div>
  );
});

type SecondarySeries = {
  label: string;
  color: string;
  value: (d: Tally) => number;
  format: (n: number) => string;
  headline: (i: number) => string;
  hover: (i: number) => string;
  title?: string;
};

type ChartProps = {
  testid: string;
  title: string;
  primaryLabel?: string;
  headline: (i: number) => string;
  hover: (i: number) => string;
  days: (Tally & { day: string })[];
  value: (d: Tally) => number;
  max: (m: number) => number;
  format: (n: number) => string;
  kind: "bars" | "line";
  secondary?: SecondarySeries;
  phone?: boolean;
};

/**
 * Daily measure chart. Supports an optional secondary overlay line on a
 * colour-coded right axis (used to show estimated tokens saved alongside
 * context bars, since savings are orders of magnitude smaller than cached context).
 */
const Chart = memo(function Chart(props: ChartProps): React.JSX.Element {
  const { days, value, format, secondary } = props;
  const [hover, setHover] = useState<number | null>(null);
  // Drawn at the width it is shown at (a phone is ~340px, a desktop card 640px), so labels keep their size.
  // Initialise close to the phone viewport width to avoid an immediate 640 -> 340 double-render reflow.
  const box = useRef<HTMLDivElement>(null);
  const rectRef = useRef<{ left: number; width: number } | null>(null);
  const [W, setW] = useState(() =>
    props.phone && typeof window !== "undefined" ? Math.max(260, Math.min(640, Math.round(window.innerWidth - 62))) : 640,
  );
  // Measured before the first paint, then kept up to date as the window changes.
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const fit = (width: number) => {
      const next = Math.max(260, Math.round(width));
      setW((cur) => (Math.abs(cur - next) <= 2 ? cur : next));
    };
    fit(el.getBoundingClientRect().width || W);
    const ro = new ResizeObserver(([entry]) => {
      rectRef.current = null;
      fit(entry.contentRect.width);
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  const H = 150;
  const pad = { l: 46, r: secondary ? 54 : 8, t: 10, b: 22 };
  const plotW = W - pad.l - pad.r;
  const plotH = H - pad.t - pad.b;
  const band = plotW / Math.max(1, days.length);

  const { top, values, linePath, ticks, secValues, secTop, secHasData, secLinePath, secTicks, summary } = useMemo(() => {
    const values = days.map(value);
    const top = props.max(Math.max(1, ...values));
    const yFn = (v: number) => pad.t + (1 - v / top) * plotH;
    const cxFn = (idx: number) => pad.l + band * idx + band / 2;
    const linePath =
      props.kind === "line" ? values.map((v, k) => `${k ? "L" : "M"}${cxFn(k).toFixed(1)},${yFn(v).toFixed(1)}`).join("") : "";
    const ticks = [0, top / 2, top];

    const secValues = secondary ? days.map(secondary.value) : [];
    const secMax = secValues.length ? Math.max(0, ...secValues) : 0;
    const secHasData = secMax > 0;
    const secTop = Math.max(1, secMax);
    const secYFn = (v: number) => pad.t + (1 - v / secTop) * plotH;
    const secLinePath = secondary
      ? secValues.map((v, k) => `${k ? "L" : "M"}${cxFn(k).toFixed(1)},${secYFn(v).toFixed(1)}`).join("")
      : "";
    const secTicks = secondary ? (secHasData ? [0, secTop / 2, secTop] : [0]) : [];

    const secSummary = secondary
      ? `, ${secondary.label.toLowerCase()} ${secondary.format(secValues.at(-1) ?? 0)}`
      : "";
    const summary = `${props.title}, ${shortDay(days[0].day)} to ${shortDay(days.at(-1)?.day ?? "")}, latest ${format(values.at(-1) ?? values[0])}${secSummary}`;
    return { top, values, linePath, ticks, secValues, secTop, secHasData, secLinePath, secTicks, summary };
  }, [days, value, props.max, props.kind, props.title, format, secondary, plotH, band, pad.l, pad.t]);

  const y = (v: number) => pad.t + (1 - v / top) * plotH;
  const secY = (v: number) => pad.t + (1 - v / secTop) * plotH;
  const cx = (k: number) => pad.l + band * k + band / 2;
  const i = hover ?? days.length - 1;
  const label = (k: number) => k === 0 || k === Math.floor(days.length / 2) || k === days.length - 1;
  const tooltipText = secondary
    ? `${shortDay(days[i].day)}: ${props.headline(i)} ${props.hover(i)} · ${secondary.headline(i)} ${secondary.hover(i)}`
    : `${shortDay(days[i].day)}: ${props.headline(i)}`;

  return (
    <section className="flex flex-col gap-2" data-testid={props.testid}>
      <h4 className="px-1 text-[length:calc(11px*var(--cs-text,1))] font-semibold tracking-[0.08em] text-subtle uppercase">{props.title}</h4>
      <div className="flex flex-col gap-2 rounded-xl border border-line bg-surface px-3.5 py-3">
        <div className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1 text-[length:calc(12px*var(--cs-text,1))]">
          <div className="flex min-w-0 flex-wrap items-baseline gap-x-2 gap-y-0.5">
            <span className="text-[length:calc(18px*var(--cs-text,1))] font-semibold tabular-nums">{props.headline(i)}</span>
            <span className="text-dim">
              {hover === null ? `on ${shortDay(days[i].day)}` : props.hover(i)}
            </span>
            {secondary && (
              <span
                data-testid={`${props.testid}-saved`}
                title={secondary.title}
                className="inline-flex flex-wrap items-baseline gap-1 font-medium text-ok tabular-nums"
              >
                <span className="text-subtle">·</span>
                <span className="font-semibold">{secondary.headline(i)}</span>
                <span>{hover === null ? "est. saved" : secondary.hover(i)}</span>
              </span>
            )}
          </div>
          {secondary && (
            <div
              data-testid={`${props.testid}-legend`}
              className="flex shrink-0 flex-wrap items-center gap-3 text-[length:calc(11px*var(--cs-text,1))] text-dim"
            >
              <span className="inline-flex items-center gap-1.5">
                <span className="inline-block size-2 rounded-xs bg-[var(--viz-learning)]" aria-hidden="true" />
                {props.primaryLabel ?? "Primary"}
              </span>
              <span className="inline-flex items-center gap-1.5" title={secondary.title}>
                <span className="inline-block h-0.5 w-3 rounded-full bg-ok" aria-hidden="true" />
                {secondary.label}
              </span>
            </div>
          )}
        </div>
        <div ref={box} className="w-full">
        <svg
          viewBox={`0 0 ${W} ${H}`}
          className="block h-auto w-full"
          role="img"
          aria-label={summary}
          onPointerEnter={(e) => {
            const r = e.currentTarget.getBoundingClientRect();
            rectRef.current = { left: r.left, width: r.width };
          }}
          onPointerDown={(e) => {
            const r = e.currentTarget.getBoundingClientRect();
            rectRef.current = { left: r.left, width: r.width };
          }}
          onPointerMove={(e) => {
            const r = rectRef.current ?? e.currentTarget.getBoundingClientRect();
            rectRef.current = { left: r.left, width: r.width };
            const k = Math.floor((((e.clientX - r.left) / r.width) * W - pad.l) / band);
            const clamped = Math.max(0, Math.min(days.length - 1, k));
            setHover((cur) => (cur === clamped ? cur : clamped));
          }}
          onPointerLeave={() => {
            rectRef.current = null;
            setHover(null);
          }}
        >
          <title>{tooltipText}</title>
          {ticks.map((v) => (
            <g key={v}>
              <line x1={pad.l} x2={W - pad.r} y1={y(v)} y2={y(v)} stroke="var(--line)" strokeWidth={v === 0 ? 1 : 0.6} />
              <text x={pad.l - 6} y={y(v) + 3} fontSize={9.5} fill="var(--subtle)" textAnchor="end">
                {format(v)}
              </text>
            </g>
          ))}
          {secondary &&
            secTicks.map((v) => (
              <text
                key={`sec-${v}`}
                x={W - pad.r + 6}
                y={secY(v) + 3}
                fontSize={9.5}
                fill={secondary.color}
                textAnchor="start"
              >
                {secondary.format(v)}
              </text>
            ))}
          {props.kind === "bars" &&
            days.map((d, k) => {
              const v = values[k];
              const bh = (v / top) * plotH;
              const w = Math.max(2, band * 0.66);
              return (
                <rect
                  key={d.day}
                  x={cx(k) - w / 2}
                  y={y(v)}
                  width={w}
                  height={Math.max(0, bh)}
                  rx={Math.min(3, w / 2)}
                  fill="var(--viz-learning)"
                  opacity={hover === null || hover === k ? 1 : 0.45}
                />
              );
            })}
          {props.kind === "line" && (
            <>
              <path
                d={linePath}
                fill="none"
                stroke="var(--viz-learning)"
                strokeWidth={2}
                strokeLinejoin="round"
                strokeLinecap="round"
              />
              <circle cx={cx(i)} cy={y(values[i])} r={4} fill="var(--viz-learning)" stroke="var(--surface)" strokeWidth={2} />
            </>
          )}
          {secondary && (
            <>
              <path
                data-testid={`${props.testid}-saved-line`}
                d={secLinePath}
                fill="none"
                stroke={secondary.color}
                strokeWidth={2}
                strokeLinejoin="round"
                strokeLinecap="round"
                opacity={secHasData ? 1 : 0.55}
              />
              <circle
                data-testid={`${props.testid}-saved-dot`}
                cx={cx(i)}
                cy={secY(secValues[i] ?? 0)}
                r={4}
                fill={secondary.color}
                stroke="var(--surface)"
                strokeWidth={2}
              />
            </>
          )}
          {days.map((d, k) =>
            label(k) ? (
              <text
                key={`x-${d.day}`}
                x={cx(k)}
                y={H - 6}
                fontSize={9.5}
                fill="var(--subtle)"
                textAnchor={k === 0 ? "start" : k === days.length - 1 ? "end" : "middle"}
              >
                {shortDay(days[k].day)}
              </text>
            ) : null,
          )}
        </svg>
        </div>
      </div>
    </section>
  );
});

const TabsTable = memo(function TabsTable(props: { rows: Usage["tabs"]; phone?: boolean }): React.JSX.Element {
  const [expanded, setExpanded] = useState(false);
  if (props.rows.length === 0) {
    return <p className="rounded-xl border border-line bg-surface px-4 py-3 text-[length:calc(12.5px*var(--cs-text,1))] text-dim">No tabs measured yet.</p>;
  }
  const capped = !!props.phone && !expanded && props.rows.length > PHONE_TABS_LIMIT;
  const rows = capped ? props.rows.slice(0, PHONE_TABS_LIMIT) : props.rows;
  return (
    <div className="flex flex-col overflow-hidden rounded-xl border border-line bg-surface">
      <div className="overflow-x-auto">
        <table data-testid="usage-tabs" className="w-full border-collapse text-[length:calc(11.5px*var(--cs-text,1))] tabular-nums">
          <caption className="sr-only">Token use for the largest agent tabs</caption>
          <thead>
            <tr className="border-b border-line text-left text-[length:calc(11px*var(--cs-text,1))] font-medium text-subtle">
              <th scope="col" className="px-2 py-2">Tab</th>
              <th scope="col" className="px-2 py-2">Project</th>
              <th scope="col" className="px-2 py-2 whitespace-nowrap">Day</th>
              <th scope="col" className="px-2 py-2 text-right">Requests</th>
              <th scope="col" className="px-2 py-2 text-right">Per&nbsp;prompt</th>
              <th scope="col" className="px-2 py-2 text-right">Context</th>
              <th scope="col" className="px-2 py-2 text-right">Cache</th>
              <th scope="col" className="px-2 py-2 text-right">Skipped</th>
              <th scope="col" className="px-2 py-2 text-right">Retried</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-line">
            {rows.map((r) => (
              <tr key={`${r.tab}-${r.day}`} className="hover:bg-raised/60">
                <td className="px-2 py-2 font-mono text-[length:calc(11.5px*var(--cs-text,1))] text-dim">{r.tab}</td>
                <td className="max-w-[9rem] truncate px-2 py-2">{r.project}</td>
                <td className="px-2 py-2 whitespace-nowrap text-dim">{shortDay(r.day)}</td>
                <td className="px-2 py-2 text-right">{r.requests.toLocaleString()}</td>
                <td className="px-2 py-2 text-right">{r.per_prompt.toFixed(1)}</td>
                <td className="px-2 py-2 text-right">{tokens(r.context)}</td>
                <td className="px-2 py-2 text-right">{r.cache_pct.toFixed(1)}%</td>
                <td className="px-2 py-2 text-right">{r.skipped}</td>
                <td className="px-2 py-2 text-right">{r.retried}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {props.phone && props.rows.length > PHONE_TABS_LIMIT && (
        <button
          type="button"
          data-testid="usage-tabs-toggle"
          onClick={() => setExpanded((e) => !e)}
          className="border-t border-line px-3.5 py-2 text-left text-[length:calc(12px*var(--cs-text,1))] font-medium text-dim active:bg-raised"
        >
          {expanded ? "Show fewer tabs" : `Show all ${props.rows.length} tabs`}
        </button>
      )}
    </div>
  );
});

/** Per-day hover breakdown for estimated tokens saved (honest empty label when zero). */
export function savedDayDetail(t: Tally): string {
  if (t.saved_est_tokens <= 0) return "no recorded savings events";
  return savedDetail(t);
}

/** What the estimated saved count is made of: memory reuses, .side runs, answered lookups (estimated), and warm caches (measured). */
export function savedDetail(t: Tally): string {
  const parts: string[] = [];
  if (t.memory_reuses) parts.push(`${t.memory_reuses.toLocaleString()} ${t.memory_reuses === 1 ? "memory reuse" : "memory reuses"}`);
  if (t.side_runs) parts.push(`${t.side_runs.toLocaleString()} ${t.side_runs === 1 ? ".side test run" : ".side test runs"}`);
  const answered = t.answered ?? t.skipped;
  if (answered) parts.push(`${answered.toLocaleString()} ${answered === 1 ? "lookup" : "lookups"} answered`);
  if (t.warm_hits) parts.push(`${t.warm_hits.toLocaleString()} ${t.warm_hits === 1 ? "cache" : "caches"} kept warm across a break`);
  return parts.length ? parts.join(" · ") : "memory reuses, .side test runs, lookups answered, and warm caches";
}
