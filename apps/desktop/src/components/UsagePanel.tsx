import { Activity, Gauge, Repeat, RefreshCw, Zap } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { type Tally, type Usage, loadUsage } from "../knowledge";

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

function shortDay(day: string): string {
  const d = new Date(`${day}T00:00:00Z`);
  return Number.isNaN(d.getTime()) ? day : d.toLocaleDateString(undefined, { month: "short", day: "numeric", timeZone: "UTC" });
}

/** The last days shown in the charts (the table keeps every tab). */
const CHART_DAYS = 30;

export function UsagePanel(): React.JSX.Element {
  const [data, setData] = useState<Usage | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const load = () => {
    setLoading(true);
    setError(null);
    loadUsage()
      .then(setData)
      .catch((e) => setError(String(e)))
      .finally(() => setLoading(false));
  };
  useEffect(load, []);

  if (error && /command usage not found/i.test(error)) {
    return <Notice>Restart Commonshell to see token use. This version of the app was started before token use was added.</Notice>;
  }
  if (error) {
    return (
      <Notice>
        <span className="min-w-0 flex-1 text-danger">Couldn't read token use: {error}</span>
        <button type="button" onClick={load} className="shrink-0 font-medium text-dim hover:text-fg">
          Try again
        </button>
      </Notice>
    );
  }
  if (!data) {
    return (
      <div data-testid="usage-loading" className="flex items-center gap-2 px-1 py-6 text-[length:calc(13px*var(--pf-text,1))] text-dim">
        <RefreshCw size={14} className="animate-spin" /> Reading the session transcripts…
      </div>
    );
  }
  if (data.days.length === 0) {
    return (
      <div data-testid="usage-empty" className="flex flex-col items-center gap-2 rounded-2xl border border-line bg-surface px-8 py-10 text-center">
        <h3 className="text-[length:calc(16px*var(--pf-text,1))] font-semibold">No agent sessions to measure yet</h3>
        <p className="max-w-md text-[length:calc(13px*var(--pf-text,1))] leading-relaxed text-dim">
          Token use appears once a Claude session has run. Start one and come back: the numbers come from its transcript.
        </p>
      </div>
    );
  }

  const t = data.total;
  const days = data.days.slice(-CHART_DAYS);
  return (
    <div data-testid="usage" className="flex flex-col gap-7">
      <div className="flex items-start gap-2 px-1">
        <div className="flex min-w-0 flex-1 flex-col gap-1.5">
          <h3 className="text-[length:calc(17px*var(--pf-text,1))] font-semibold tracking-tight">What the agents cost, and what Commonshell saved</h3>
          <p className="text-[length:calc(13px*var(--pf-text,1))] leading-relaxed text-dim">
            Each request sends the whole conversation again. The prompt cache serves most of it at a fraction of the cost; these
            numbers show how much was served that way, and how many web lookups were answered from memory instead.
          </p>
        </div>
        <button
          type="button"
          data-testid="usage-refresh"
          onClick={load}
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
          label="Tokens saved"
          detail={savedDetail(t)}
        />
        <Stat
          testid="usage-retried"
          icon={<Repeat size={15} />}
          value={t.retried.toLocaleString()}
          label="Retries after a stop"
          detail={t.retried === 0 ? "none: agents took the answer" : "the same lookup run again"}
        />
      </div>

      <Chart
        testid="usage-context"
        title="Context per day"
        headline={(i) => tokens(days[i].context)}
        hover={(i) => `tokens of context on ${shortDay(days[i].day)} · ${days[i].requests.toLocaleString()} requests`}
        days={days}
        value={(d) => d.context}
        max={(m) => m}
        format={tokens}
        kind="bars"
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
      />

      <section className="flex flex-col gap-2">
        <h4 className="px-1 text-[length:calc(11px*var(--pf-text,1))] font-semibold tracking-[0.08em] text-subtle uppercase">Largest tabs</h4>
        <TabsTable rows={data.tabs} />
      </section>

      <p className="px-1 text-[length:calc(12px*var(--pf-text,1))] leading-relaxed text-subtle">
        Cache misses after a pause of over five minutes are when a tab sat idle and its cache expired; {t.cold_misses.toLocaleString()} were
        the first request of a session. Commonshell's own summaries used {tokens(t.summary_tokens)} tokens in {t.summaries.toLocaleString()} calls.
        Context is input plus cache writes and reads; output tokens aren't counted.
      </p>
    </div>
  );
}

function Notice(props: { children: React.ReactNode }): React.JSX.Element {
  return (
    <div className="flex items-center gap-3 rounded-xl border border-line bg-surface px-4 py-3 text-[length:calc(13px*var(--pf-text,1))] text-dim">{props.children}</div>
  );
}

function Stat(props: { testid: string; icon: React.ReactNode; value: string; label: string; detail: string }): React.JSX.Element {
  return (
    <div data-testid={props.testid} className="flex flex-col gap-1 rounded-xl border border-line bg-surface px-3.5 py-3">
      <span className="flex items-center gap-1.5 text-[length:calc(12px*var(--pf-text,1))] font-medium text-dim">
        {props.icon}
        {props.label}
      </span>
      <span data-testid={`${props.testid}-value`} className="text-[length:calc(26px*var(--pf-text,1))] leading-tight font-semibold tracking-tight tabular-nums">
        {props.value}
      </span>
      <span className="text-[length:calc(11.5px*var(--pf-text,1))] leading-snug text-subtle">{props.detail}</span>
    </div>
  );
}

type ChartProps = {
  testid: string;
  title: string;
  headline: (i: number) => string;
  hover: (i: number) => string;
  days: (Tally & { day: string })[];
  value: (d: Tally) => number;
  max: (m: number) => number;
  format: (n: number) => string;
  kind: "bars" | "line";
};

/** One measure per day, on its own axis (small multiples, never two scales on one chart). */
function Chart(props: ChartProps): React.JSX.Element {
  const { days, value, format } = props;
  const [hover, setHover] = useState<number | null>(null);
  // Drawn at the width it is shown at (a phone is 340px, a desktop card 640px), so labels keep their size.
  const box = useRef<HTMLDivElement>(null);
  const [W, setW] = useState(640);
  // Measured before the first paint, then kept up to date as the window changes.
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const fit = (width: number) => setW(Math.max(260, Math.round(width)));
    fit(el.getBoundingClientRect().width || 640);
    const ro = new ResizeObserver(([entry]) => fit(entry.contentRect.width));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  const H = 150;
  const pad = { l: 46, r: 8, t: 10, b: 22 };
  const top = props.max(Math.max(1, ...days.map(value)));
  const plotW = W - pad.l - pad.r;
  const plotH = H - pad.t - pad.b;
  const y = (v: number) => pad.t + (1 - v / top) * plotH;
  const band = plotW / Math.max(1, days.length);
  const cx = (i: number) => pad.l + band * i + band / 2;
  const i = hover ?? days.length - 1;
  const ticks = [0, top / 2, top];
  const label = (k: number) => [0, Math.floor(days.length / 2), days.length - 1].includes(k);
  const summary = `${props.title}, ${shortDay(days[0].day)} to ${shortDay(days.at(-1)?.day ?? "")}, latest ${format(value(days.at(-1) ?? days[0]))}`;

  return (
    <section className="flex flex-col gap-2" data-testid={props.testid}>
      <h4 className="px-1 text-[length:calc(11px*var(--pf-text,1))] font-semibold tracking-[0.08em] text-subtle uppercase">{props.title}</h4>
      <div className="flex flex-col gap-2 rounded-xl border border-line bg-surface px-3.5 py-3">
        <div className="flex items-baseline gap-2 text-[length:calc(12px*var(--pf-text,1))]">
          <span className="text-[length:calc(18px*var(--pf-text,1))] font-semibold tabular-nums">{props.headline(i)}</span>
          <span className="text-dim">
            {hover === null ? `on ${shortDay(days[i].day)}` : props.hover(i)}
          </span>
        </div>
        <div ref={box} className="w-full">
        <svg
          viewBox={`0 0 ${W} ${H}`}
          className="block h-auto w-full"
          role="img"
          aria-label={summary}
          onPointerMove={(e) => {
            const r = e.currentTarget.getBoundingClientRect();
            const k = Math.floor(((e.clientX - r.left) / r.width) * W - pad.l) / band;
            setHover(Math.max(0, Math.min(days.length - 1, Math.floor(k))));
          }}
          onPointerLeave={() => setHover(null)}
        >
          {ticks.map((v) => (
            <g key={v}>
              <line x1={pad.l} x2={W - pad.r} y1={y(v)} y2={y(v)} stroke="var(--line)" strokeWidth={v === 0 ? 1 : 0.6} />
              <text x={pad.l - 6} y={y(v) + 3} fontSize={9.5} fill="var(--subtle)" textAnchor="end">
                {format(v)}
              </text>
            </g>
          ))}
          {props.kind === "bars" &&
            days.map((d, k) => {
              const v = value(d);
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
                d={days.map((d, k) => `${k ? "L" : "M"}${cx(k).toFixed(1)},${y(value(d)).toFixed(1)}`).join("")}
                fill="none"
                stroke="var(--viz-learning)"
                strokeWidth={2}
                strokeLinejoin="round"
                strokeLinecap="round"
              />
              <circle cx={cx(i)} cy={y(value(days[i]))} r={4} fill="var(--viz-learning)" stroke="var(--surface)" strokeWidth={2} />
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
                {shortDay(d.day)}
              </text>
            ) : null,
          )}
        </svg>
        </div>
      </div>
    </section>
  );
}

function TabsTable(props: { rows: Usage["tabs"] }): React.JSX.Element {
  if (props.rows.length === 0) {
    return <p className="rounded-xl border border-line bg-surface px-4 py-3 text-[length:calc(12.5px*var(--pf-text,1))] text-dim">No tabs measured yet.</p>;
  }
  return (
    <div className="overflow-x-auto rounded-xl border border-line bg-surface">
      <table data-testid="usage-tabs" className="w-full border-collapse text-[length:calc(11.5px*var(--pf-text,1))] tabular-nums">
        <caption className="sr-only">Token use for the largest agent tabs</caption>
        <thead>
          <tr className="border-b border-line text-left text-[length:calc(11px*var(--pf-text,1))] font-medium text-subtle">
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
          {props.rows.map((r) => (
            <tr key={`${r.tab}-${r.day}`} className="hover:bg-raised/60">
              <td className="px-2 py-2 font-mono text-[length:calc(11.5px*var(--pf-text,1))] text-dim">{r.tab}</td>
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
  );
}

/** What the saved count is made of: caches kept warm (measured) and lookups answered from memory (estimated). */
export function savedDetail(t: Tally): string {
  const parts: string[] = [];
  if (t.warm_hits) parts.push(`${t.warm_hits.toLocaleString()} ${t.warm_hits === 1 ? "cache" : "caches"} kept warm across a break`);
  const answered = t.answered ?? t.skipped;
  if (answered) parts.push(`${answered.toLocaleString()} ${answered === 1 ? "lookup" : "lookups"} answered from memory`);
  return parts.length ? parts.join(" · ") : "caches kept warm across breaks, and lookups answered from memory";
}
