import { BookOpenCheck, Brain, Globe, Lightbulb, RefreshCw, Search, ShieldAlert, Trash2, Users, X } from "lucide-react";
import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import {
  type Kind,
  type Knowledge,
  type KnowledgeNode,
  deleteLearning,
  loadKnowledge,
  loadKnowledgeSummary,
  loadMemorySettings,
  peekKnowledge,
  peekKnowledgeSummary,
} from "../knowledge";
import { Card } from "./SettingsPanel";
import { diag } from "../diag";
import { CorrectionsCard, GuidanceCard, ProceduresCard, ReuseSettings, TrustCard } from "./LearningSections";
import { PhoneKnowledgeGraph } from "./PhoneKnowledgeGraph";
import { UsagePanel } from "./UsagePanel";

// Settings → Knowledge: what the agents have learned and how often it was put
// to use, as a graph of projects, topics, learnings and research. Every
// number is counted from the learning ledger; nothing is estimated.

const KIND_LABEL: Record<Kind, string> = {
  worked: "Worked",
  failed: "Failed, and why",
  decision: "Decision",
  environment: "Environment",
  note: "Note",
};

const AGENT_LABEL: Record<string, string> = {
  claude: "Claude Code",
  codex: "Codex",
  antigravity: "Antigravity",
  opencode: "OpenCode",
  kiro: "Kiro",
  grok: "Grok",
};

function plural(n: number, one: string, many = `${one}s`): string {
  return `${n.toLocaleString()} ${n === 1 ? one : many}`;
}

function day(iso?: string | null): string {
  if (!iso) return "";
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? "" : d.toLocaleDateString(undefined, { month: "short", day: "numeric", year: "numeric" });
}

/** Settings → Knowledge: what the agents learned, and the token use behind it. */
/** Which view the panel opens on next (the title bar's "saved" opens Usage). */
let openOn: "learnings" | "usage" = "learnings";
export function openKnowledgeOn(view: "learnings" | "usage"): void {
  openOn = view;
}
export function willOpenOnLearnings(): boolean {
  return openOn === "learnings";
}

/** `phone`: laid out for a phone's narrow width (see PhoneMemory). */
export function KnowledgePanel(props: { onTeams?: () => void; phone?: boolean }): React.JSX.Element {
  const [view, setView] = useState<"learnings" | "usage">(() => {
    const next = openOn;
    openOn = "learnings";
    return next;
  });
  // On mobile, keep visited tabs mounted (hidden via CSS) so switching between
  // Learnings and Token use is instant with zero re-fetch or re-layout.
  const [visited, setVisited] = useState<{ learnings: boolean; usage: boolean }>(() => ({
    learnings: view === "learnings",
    usage: view === "usage",
  }));
  const pick = (next: "learnings" | "usage") => {
    setView(next);
    setVisited((cur) => (cur[next] ? cur : { ...cur, [next]: true }));
  };
  return (
    <div className="flex flex-col gap-6">
      <div role="radiogroup" aria-label="Knowledge view" className="flex w-fit gap-1 rounded-lg bg-raised p-0.5">
        {(["learnings", "usage"] as const).map((v) => (
          <button
            key={v}
            type="button"
            role="radio"
            aria-checked={view === v}
            data-testid={`knowledge-view-${v}`}
            onClick={() => pick(v)}
            className={`rounded-md px-3 py-1.5 text-[length:calc(12.5px*var(--cs-text,1))] font-medium transition-colors ${
              view === v ? "bg-surface text-fg shadow-sm" : "text-dim hover:text-fg"
            }`}
          >
            {v === "learnings" ? "Learnings" : "Token use"}
          </button>
        ))}
      </div>
      {props.phone ? (
        <>
          {visited.learnings && (
            <div className={view === "learnings" ? "" : "hidden"}>
              <LearningsView onTeams={props.onTeams} phone />
            </div>
          )}
          {visited.usage && (
            <div className={view === "usage" ? "" : "hidden"}>
              <UsagePanel phone />
            </div>
          )}
        </>
      ) : view === "learnings" ? (
        <LearningsView onTeams={props.onTeams} phone={props.phone} />
      ) : (
        <UsagePanel />
      )}
    </div>
  );
}

function LearningsView(props: { onTeams?: () => void; phone?: boolean }): React.JSX.Element {
  const initial = props.phone ? peekKnowledgeSummary() : peekKnowledge();
  const [data, setData] = useState<Knowledge | null>(() => initial);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(() => !initial);
  const [slowWait, setSlowWait] = useState(false);
  const [canRetryWait, setCanRetryWait] = useState(false);
  const reqSeq = useRef(0);
  const errorRef = useRef<string | null>(null);
  errorRef.current = error;
  const dataRef = useRef<unknown>(null);
  dataRef.current = data;
  const load = useCallback(
    (force = false) => {
      const seq = ++reqSeq.current;
      const started = performance.now();
      diag("screen learnings loading", { force, showing: dataRef.current ? "data" : "spinner" });
      setLoading(true);
      setError(null);
      const req = props.phone ? loadKnowledgeSummary(force ? { force: true } : undefined) : loadKnowledge(force ? { force: true } : undefined);
      req
        .then((next) => {
          if (reqSeq.current !== seq) return;
          diag("screen learnings shown", { ms: Math.round(performance.now() - started), ok: true, force });
          setData(next);
          setError(null);
        })
        .catch((e) => {
          if (reqSeq.current !== seq) return;
          const msg = e instanceof Error ? e.message : String(e ?? "");
          diag("screen learnings error", { ms: Math.round(performance.now() - started), ok: false, err: msg || "(empty error)", force, keptData: dataRef.current !== null });
          setError(msg || "Couldn't reach your Mac");
        })
        .finally(() => {
          if (reqSeq.current === seq) setLoading(false);
        });
    },
    [props.phone],
  );
  const reload = useCallback(() => load(true), [load]);
  useEffect(() => {
    load(false);
    // Start loading memory settings after knowledge is queued so it never races ahead on serial Macs.
    if (props.phone) void loadMemorySettings().catch(() => {});
  }, [load, props.phone]);

  // Show progress context if the first load takes >5s (e.g., older Mac running upkeep),
  // and offer a manual retry after 12s so the loading state never feels stuck.
  useEffect(() => {
    if (data || !loading) {
      setSlowWait(false);
      setCanRetryWait(false);
      return;
    }
    const tSlow = setTimeout(() => setSlowWait(true), 5_000);
    const tRetry = setTimeout(() => setCanRetryWait(true), 12_000);
    return () => {
      clearTimeout(tSlow);
      clearTimeout(tRetry);
    };
  }, [data, loading]);

  // Auto-recover on phone when the Mac link reconnects or network comes back,
  // so Memory never stays stuck on a stale "can't reach" error while Sessions works.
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

  // The UI reloads on its own; the app's backend only after a restart.
  if (error && !data && /command knowledge not found/i.test(error)) {
    return (
      <Card title="Knowledge">
        <div className="rounded-xl border border-line bg-surface px-4 py-3 text-[length:calc(13px*var(--cs-text,1))] text-dim">
          Restart Commonshell to see what your agents have learned. This version of the app was started before
          Knowledge was added.
        </div>
      </Card>
    );
  }
  if (error && !data) {
    return (
      <Card title="Knowledge">
        <div className="flex items-center gap-3 rounded-xl border border-line bg-surface px-4 py-3 text-[length:calc(13px*var(--cs-text,1))]">
          <span className="min-w-0 flex-1 text-danger">Couldn't read what the agents learned: {error}</span>
          <button type="button" onClick={() => load(true)} className="shrink-0 font-medium text-dim hover:text-fg">
            Try again
          </button>
        </div>
      </Card>
    );
  }
  if (!data) {
    return (
      <div data-testid="knowledge-loading" className="flex flex-col gap-2 px-1 py-6 text-[length:calc(13px*var(--cs-text,1))] text-dim">
        <div className="flex items-center gap-2">
          <RefreshCw size={14} className="animate-spin shrink-0" />
          <span>Reading what your agents have learned…</span>
        </div>
        {slowWait && (
          <div className="flex items-center gap-3 pl-5 text-[length:calc(12px*var(--cs-text,1))] text-subtle">
            <span className="min-w-0 flex-1">Still waiting on your Mac — first load can take ~15–20s.</span>
            {canRetryWait && (
              <button type="button" onClick={() => load(true)} className="shrink-0 font-medium text-dim hover:text-fg">
                Try again
              </button>
            )}
          </div>
        )}
      </div>
    );
  }
  if (data.totals.learnings === 0 && data.reuse.research === 0) return <Empty />;

  const t = data.totals;
  const r = data.reuse;
  const thisWeek = data.growth.at(-1)?.added ?? 0;
  const agents = Object.entries(t.agents).sort((a, b) => b[1] - a[1]);
  const researchReused = r.research_offers + r.searches_skipped;

  return (
    <div data-testid="knowledge" className="flex flex-col gap-7">
      {error && (
        <div className="flex items-center gap-3 rounded-xl border border-line bg-surface px-3.5 py-2.5 text-[length:calc(12.5px*var(--cs-text,1))]">
          <span className="min-w-0 flex-1 text-dim">Showing saved learnings · couldn't refresh: {error}</span>
          <button type="button" onClick={() => load(true)} className="shrink-0 font-medium text-fg hover:underline">
            Try again
          </button>
        </div>
      )}
      <div className="flex flex-col gap-1.5 px-1">
        <div className="flex items-center gap-2">
          <h3 className="text-[length:calc(17px*var(--cs-text,1))] font-semibold tracking-tight">What your agents have learned</h3>
          <span className="flex-1" />
          <button
            type="button"
            data-testid="knowledge-refresh"
            onClick={() => load(true)}
            disabled={loading}
            title="Read it again"
            className="grid size-7 place-items-center rounded-md text-dim hover:bg-raised hover:text-fg disabled:opacity-50"
          >
            <RefreshCw size={14} strokeWidth={1.9} className={loading ? "animate-spin" : ""} />
          </button>
        </div>
        <p className="text-[length:calc(13px*var(--cs-text,1))] leading-relaxed text-dim">
          Every session leaves your agents a little wiser. What worked, what failed and why, the decisions made and the quirks of
          each project are kept, then handed back the next time they're needed, so no agent starts from zero.
          {data.since && <> Learning since {day(data.since)}.</>}
        </p>
      </div>

      <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
        <Stat
          testid="knowledge-learnings"
          icon={<Brain size={15} />}
          value={t.learnings}
          label="Learnings"
          detail={thisWeek > 0 ? `+${thisWeek} this week` : `across ${plural(t.projects, "project")}`}
        />
        <Stat
          testid="knowledge-uses"
          icon={<BookOpenCheck size={15} />}
          value={r.learning_uses}
          label="Put to use"
          detail={r.learning_uses > 0 ? `times a lesson was handed to an agent` : "counted as agents use them"}
        />
        <Stat
          testid="knowledge-failed"
          icon={<ShieldAlert size={15} />}
          value={t.kinds.failed ?? 0}
          label="Failures remembered"
          detail="with why, so they aren't retried"
        />
        <Stat
          testid="knowledge-research"
          icon={<Globe size={15} />}
          value={researchReused}
          label="Research reused"
          detail={`of ${plural(r.research, "saved search", "saved searches")}`}
        />
      </div>

      <TrustCard trust={data.trust} grades={data.grades} />

      <div className={`grid grid-cols-[minmax(0,1fr)] gap-5 sm:grid-cols-[minmax(0,1fr)_minmax(0,1fr)] ${props.phone ? "[content-visibility:auto] [contain-intrinsic-size:auto_220px]" : ""}`}>
        <GuidanceCard guidance={data.guidance} phone={props.phone} />
        <ProceduresCard procedures={data.procedures} phone={props.phone} />
      </div>

      <div className={`grid grid-cols-[minmax(0,1fr)] gap-5 sm:grid-cols-[minmax(0,1fr)_minmax(0,1fr)] ${props.phone ? "[content-visibility:auto] [contain-intrinsic-size:auto_220px]" : ""}`}>
        <CorrectionsCard corrections={data.corrections} phone={props.phone} />
        <ReuseSettings />
      </div>

      <div className={props.phone ? "[content-visibility:auto] [contain-intrinsic-size:auto_140px]" : ""}>
        <Card title="Knowledge graph">
          {props.phone ? <PhoneKnowledgeGraph data={data} /> : <Graph data={data} phone={props.phone} onChanged={reload} />}
        </Card>
      </div>

      <div className={`grid grid-cols-[minmax(0,1fr)] gap-5 sm:grid-cols-[minmax(0,1fr)_minmax(0,1fr)] ${props.phone ? "[content-visibility:auto] [contain-intrinsic-size:auto_240px]" : ""}`}>
        <Card title="Growth">
          <Growth data={data.growth} />
        </Card>
        <Card title="Most used lessons">
          {data.top.length === 0 ? (
            <p className="rounded-xl border border-line bg-surface px-4 py-3 text-[length:calc(12.5px*var(--cs-text,1))] leading-relaxed text-dim">
              Lessons show here once agents start using them. Each time a past lesson is handed to an agent, it counts.
            </p>
          ) : (
            <ol data-testid="knowledge-top" className="flex flex-col divide-y divide-line rounded-xl border border-line bg-surface">
              {data.top.map((l, i) => (
                <li key={i} className="flex items-start gap-3 px-3.5 py-2.5 text-[length:calc(12.5px*var(--cs-text,1))]">
                  <span className="mt-px shrink-0 rounded bg-raised px-1.5 text-[length:calc(11px*var(--cs-text,1))] font-semibold text-dim tabular-nums">{l.uses}×</span>
                  <span className="line-clamp-2 min-w-0 flex-1 leading-snug">{l.text}</span>
                </li>
              ))}
            </ol>
          )}
        </Card>
      </div>

      <div className={`grid grid-cols-[minmax(0,1fr)] gap-5 sm:grid-cols-[minmax(0,1fr)_minmax(0,1fr)] ${props.phone ? "[content-visibility:auto] [contain-intrinsic-size:auto_160px]" : ""}`}>
        <Card title="Learned across agents">
          <div className="flex flex-wrap gap-1.5 rounded-xl border border-line bg-surface px-3.5 py-3">
            {agents.map(([a, n]) => (
              <span key={a} className="rounded-full bg-raised px-2.5 py-1 text-[length:calc(12px*var(--cs-text,1))]">
                {AGENT_LABEL[a] ?? a} <span className="text-subtle tabular-nums">{n}</span>
              </span>
            ))}
            <p className="mt-1 w-full text-[length:calc(12px*var(--cs-text,1))] leading-snug text-dim">
              What one agent learns, every agent gets: Claude, Codex, Antigravity and the rest share one memory.
            </p>
          </div>
        </Card>
        <Card title="Your team">
          <div className="flex flex-col gap-2 rounded-xl border border-line bg-surface px-3.5 py-3 text-[length:calc(12.5px*var(--cs-text,1))]">
            <div className="flex items-center gap-2">
              <Users size={15} className="shrink-0 text-dim" />
              <span>
                <b className="tabular-nums">{t.team}</b> shared with your team · <b className="tabular-nums">{t.from_team}</b> learned from teammates
              </span>
            </div>
            <p className="text-[length:calc(12px*var(--cs-text,1))] leading-snug text-dim">
              Share lessons with your team, peer to peer: a fix one person's agent found becomes everyone's.
            </p>
            {props.onTeams && (
              <button type="button" data-testid="knowledge-to-teams" onClick={props.onTeams} className="self-start font-medium text-accent-ink hover:underline">
                Set up team sharing →
              </button>
            )}
          </div>
        </Card>
      </div>

      {(t.duplicates > 0 || t.stale > 0) && (
        <p className="px-1 text-[length:calc(12px*var(--cs-text,1))] text-subtle">
          Kept tidy automatically: {plural(t.duplicates, "duplicate")} merged, {plural(t.stale, "learning")} flagged as maybe out of date.
        </p>
      )}
    </div>
  );
}

const Stat = memo(function Stat(props: { testid: string; icon: React.ReactNode; value: number; label: string; detail: string }): React.JSX.Element {
  return (
    <div data-testid={props.testid} className="flex flex-col gap-1 rounded-xl border border-line bg-surface px-3.5 py-3">
      <span className="flex items-center gap-1.5 text-[length:calc(12px*var(--cs-text,1))] font-medium text-dim">
        {props.icon}
        {props.label}
      </span>
      <span data-testid={`${props.testid}-value`} className="text-[length:calc(26px*var(--cs-text,1))] leading-tight font-semibold tracking-tight tabular-nums">
        {props.value.toLocaleString()}
      </span>
      <span className="text-[length:calc(11.5px*var(--cs-text,1))] leading-snug text-subtle">{props.detail}</span>
    </div>
  );
});

function Empty(): React.JSX.Element {
  return (
    <div data-testid="knowledge-empty" className="flex flex-col items-center gap-3 rounded-2xl border border-line bg-surface px-8 py-10 text-center">
      <span className="grid size-12 place-items-center rounded-full bg-accent-soft text-accent-ink">
        <Lightbulb size={22} />
      </span>
      <h3 className="text-[length:calc(16px*var(--cs-text,1))] font-semibold">Your agents haven't learned anything yet</h3>
      <p className="max-w-md text-[length:calc(13px*var(--cs-text,1))] leading-relaxed text-dim">
        As your agents work, Commonshell keeps what worked, what failed and why, decisions and project quirks, and hands them back
        next time. Run a session and come back: this page fills in by itself.
      </p>
    </div>
  );
}

/** Learnings over the last weeks: the running total, with what each week added. */
const Growth = memo(function Growth({ data }: { data: Knowledge["growth"] }): React.JSX.Element {
  const [hover, setHover] = useState<number | null>(null);
  const W = 300;
  const H = 120;
  const pad = { l: 4, r: 4, t: 10, b: 18 };
  const { max, line, area } = useMemo(() => {
    const max = Math.max(1, ...data.map((d) => d.total));
    const xFn = (i: number) => pad.l + (i / Math.max(1, data.length - 1)) * (W - pad.l - pad.r);
    const yFn = (v: number) => pad.t + (1 - v / max) * (H - pad.t - pad.b);
    const line = data.map((d, i) => `${i ? "L" : "M"}${xFn(i).toFixed(1)},${yFn(d.total).toFixed(1)}`).join("");
    const area = `${line}L${xFn(data.length - 1)},${yFn(0)}L${xFn(0)},${yFn(0)}Z`;
    return { max, line, area };
  }, [data]);
  const x = (i: number) => pad.l + (i / Math.max(1, data.length - 1)) * (W - pad.l - pad.r);
  const y = (v: number) => pad.t + (1 - v / max) * (H - pad.t - pad.b);
  const h = hover ?? data.length - 1;
  const point = data[h];
  return (
    <div className="flex flex-col gap-2 rounded-xl border border-line bg-surface px-3.5 py-3">
      <div className="flex items-baseline gap-2 text-[length:calc(12px*var(--cs-text,1))]">
        <span className="text-[length:calc(18px*var(--cs-text,1))] font-semibold tabular-nums">{point?.total ?? 0}</span>
        <span className="text-dim">
          learnings {hover === null ? "now" : `by the week of ${new Date(point.week).toLocaleDateString(undefined, { month: "short", day: "numeric" })}`}
          {point && point.added > 0 && <span className="text-subtle"> · +{point.added} that week</span>}
        </span>
      </div>
      <svg
        data-testid="knowledge-growth"
        viewBox={`0 0 ${W} ${H}`}
        className="w-full"
        role="img"
        aria-label={`Learnings over the last ${data.length} weeks, from ${data[0]?.total ?? 0} to ${data.at(-1)?.total ?? 0}`}
        onPointerMove={(e) => {
          const r = e.currentTarget.getBoundingClientRect();
          const i = Math.round(((e.clientX - r.left) / r.width) * (data.length - 1));
          setHover(Math.max(0, Math.min(data.length - 1, i)));
        }}
        onPointerLeave={() => setHover(null)}
      >
        <line x1={pad.l} x2={W - pad.r} y1={y(0)} y2={y(0)} stroke="var(--line)" strokeWidth={1} />
        <path d={area} fill="var(--viz-learning)" opacity={0.12} />
        <path d={line} fill="none" stroke="var(--viz-learning)" strokeWidth={2} strokeLinejoin="round" strokeLinecap="round" />
        {hover !== null && <line x1={x(h)} x2={x(h)} y1={pad.t} y2={y(0)} stroke="var(--line-strong)" strokeWidth={1} />}
        <circle cx={x(h)} cy={y(point?.total ?? 0)} r={4} fill="var(--viz-learning)" stroke="var(--surface)" strokeWidth={2} />
        <text x={pad.l} y={H - 4} fontSize={9.5} fill="var(--subtle)">
          {data.length} weeks ago
        </text>
        <text x={W - pad.r} y={H - 4} fontSize={9.5} fill="var(--subtle)" textAnchor="end">
          this week
        </text>
      </svg>
    </div>
  );
});

type Placed = KnowledgeNode & { x: number; y: number; r: number };

const GRAPH_W = 640;
const GRAPH_H = 420;

function radius(n: KnowledgeNode): number {
  if (n.type === "project") return 14;
  if (n.type === "topic") return 8.5;
  return Math.min(12, 5.5 + Math.sqrt(n.uses ?? 0) * 1.6);
}

const layoutCache = new WeakMap<Knowledge["graph"], Placed[]>();

/** A force layout, run to rest up front: linked nodes pull together, all push
 * apart, everything drifts to the middle. Deterministic, so it doesn't jump.
 * Uses flat typed arrays + Barnes-Hut O(N log N) repulsion for larger graphs
 * so 600+ nodes lay out in ~60 ms instead of blocking the main thread for 1.4 s. */
function layout(graph: Knowledge["graph"]): Placed[] {
  const cached = layoutCache.get(graph);
  if (cached) return cached;
  const { nodes, edges } = graph;
  const n = nodes.length;
  if (n === 0) return [];

  const index = new Map<string, number>();
  const projects: string[] = [];
  for (let i = 0; i < n; i++) {
    index.set(nodes[i].id, i);
    if (nodes[i].type === "project") projects.push(nodes[i].id);
  }
  const projectHome = new Map<string, number>();
  for (let i = 0; i < projects.length; i++) projectHome.set(projects[i], i);

  const px = new Float64Array(n);
  const py = new Float64Array(n);
  const vx = new Float64Array(n);
  const vy = new Float64Array(n);
  const isLeaf = new Uint8Array(n);
  for (let i = 0; i < n; i++) {
    const node = nodes[i];
    // Start each project on a circle, its nodes around it.
    const home = projectHome.get(node.type === "project" ? node.id : `project:${node.project}`) ?? 0;
    const a = (2 * Math.PI * home) / Math.max(1, projects.length);
    const spread = node.type === "project" ? 0 : 40 + (i % 7) * 12;
    const b = i * 2.399963;
    px[i] = GRAPH_W / 2 + (projects.length > 1 ? Math.cos(a) * 140 : 0) + Math.cos(b) * spread;
    py[i] = GRAPH_H / 2 + (projects.length > 1 ? Math.sin(a) * 100 : 0) + Math.sin(b) * spread;
    isLeaf[i] = node.type === "learning" || node.type === "research" ? 1 : 0;
  }

  const linkA = new Int32Array(edges.length);
  const linkB = new Int32Array(edges.length);
  let linkCount = 0;
  for (let i = 0; i < edges.length; i++) {
    const a = index.get(edges[i].source);
    const b = index.get(edges[i].target);
    if (a !== undefined && b !== undefined) {
      linkA[linkCount] = a;
      linkB[linkCount] = b;
      linkCount++;
    }
  }

  const useBH = n > 80;
  const steps = useBH ? 120 : 280;
  const cap = useBH ? Math.max(64, n * 8) : 1;
  const qtChild = new Int32Array(cap * 4);
  const qtMass = new Float64Array(cap);
  const qtCx = new Float64Array(cap);
  const qtCy = new Float64Array(cap);
  const qtX0 = new Float64Array(cap);
  const qtY0 = new Float64Array(cap);
  const qtSize = new Float64Array(cap);
  const qtBody = new Int32Array(cap);
  const stack = new Int32Array(cap);
  const THETA2 = 0.9 * 0.9;

  for (let step = 0; step < steps; step++) {
    const heat = 1 - step / steps;
    const repulseK = 900 * heat + 200;

    if (!useBH) {
      for (let i = 0; i < n; i++) {
        const xi = px[i];
        const yi = py[i];
        let vxi = vx[i];
        let vyi = vy[i];
        for (let j = i + 1; j < n; j++) {
          let dx = xi - px[j];
          let dy = yi - py[j];
          let d2 = dx * dx + dy * dy;
          if (d2 < 0.01) {
            dx = (i - j) * 0.1;
            dy = 0.1;
            d2 = 0.02;
          }
          const f = repulseK / (d2 * Math.sqrt(d2));
          const fx = dx * f;
          const fy = dy * f;
          vxi += fx;
          vyi += fy;
          vx[j] -= fx;
          vy[j] -= fy;
        }
        vx[i] = vxi;
        vy[i] = vyi;
      }
    } else {
      let minX = px[0];
      let maxX = px[0];
      let minY = py[0];
      let maxY = py[0];
      for (let i = 1; i < n; i++) {
        if (px[i] < minX) minX = px[i];
        if (px[i] > maxX) maxX = px[i];
        if (py[i] < minY) minY = py[i];
        if (py[i] > maxY) maxY = py[i];
      }
      const rootSize = Math.max(maxX - minX, maxY - minY, 1) + 2;
      let cellCount = 1;
      qtChild[0] = qtChild[1] = qtChild[2] = qtChild[3] = -1;
      qtMass[0] = 0;
      qtCx[0] = 0;
      qtCy[0] = 0;
      qtX0[0] = minX - 1;
      qtY0[0] = minY - 1;
      qtSize[0] = rootSize;
      qtBody[0] = -1;

      for (let i = 0; i < n; i++) {
        const bx = px[i];
        const by = py[i];
        let c = 0;
        let depth = 0;
        while (depth < 24) {
          const mass = qtMass[c];
          if (mass === 0) {
            qtMass[c] = 1;
            qtCx[c] = bx;
            qtCy[c] = by;
            qtBody[c] = i;
            break;
          }
          const nm = mass + 1;
          qtCx[c] = (qtCx[c] * mass + bx) / nm;
          qtCy[c] = (qtCy[c] * mass + by) / nm;
          qtMass[c] = nm;

          const ex = qtBody[c];
          if (ex !== -1) {
            const dx = px[ex] - bx;
            const dy = py[ex] - by;
            if (dx * dx + dy * dy < 1e-6 || cellCount + 4 >= cap) break;
            qtBody[c] = -1;
            const half = qtSize[c] * 0.5;
            const mx = qtX0[c] + half;
            const my = qtY0[c] + half;
            const eq = (px[ex] >= mx ? 1 : 0) | (py[ex] >= my ? 2 : 0);
            const ec = cellCount++;
            const eb = ec * 4;
            qtChild[eb] = qtChild[eb + 1] = qtChild[eb + 2] = qtChild[eb + 3] = -1;
            qtX0[ec] = eq & 1 ? mx : qtX0[c];
            qtY0[ec] = eq & 2 ? my : qtY0[c];
            qtSize[ec] = half;
            qtMass[ec] = 1;
            qtCx[ec] = px[ex];
            qtCy[ec] = py[ex];
            qtBody[ec] = ex;
            qtChild[c * 4 + eq] = ec;
          }
          const half = qtSize[c] * 0.5;
          const mx = qtX0[c] + half;
          const my = qtY0[c] + half;
          const q = (bx >= mx ? 1 : 0) | (by >= my ? 2 : 0);
          let child = qtChild[c * 4 + q];
          if (child === -1) {
            if (cellCount >= cap) break;
            child = cellCount++;
            const cb = child * 4;
            qtChild[cb] = qtChild[cb + 1] = qtChild[cb + 2] = qtChild[cb + 3] = -1;
            qtMass[child] = 0;
            qtCx[child] = 0;
            qtCy[child] = 0;
            qtX0[child] = q & 1 ? mx : qtX0[c];
            qtY0[child] = q & 2 ? my : qtY0[c];
            qtSize[child] = half;
            qtBody[child] = -1;
            qtChild[c * 4 + q] = child;
          }
          c = child;
          depth++;
        }
      }

      for (let i = 0; i < n; i++) {
        const xi = px[i];
        const yi = py[i];
        let fx = 0;
        let fy = 0;
        let sp = 0;
        stack[sp++] = 0;
        while (sp > 0) {
          const c = stack[--sp];
          const m = qtMass[c];
          if (m === 0) continue;
          const b = qtBody[c];
          if (b === i && m === 1) continue;
          let dx = xi - qtCx[c];
          let dy = yi - qtCy[c];
          let d2 = dx * dx + dy * dy;
          const s = qtSize[c];
          if (b !== -1 || s * s < THETA2 * d2) {
            if (d2 < 0.01) {
              dx = ((i & 7) - 3.5) * 0.1 || 0.1;
              dy = 0.1;
              d2 = 0.02;
            }
            const f = (repulseK * m) / (d2 * Math.sqrt(d2));
            fx += dx * f;
            fy += dy * f;
          } else {
            const base = c * 4;
            const c0 = qtChild[base];
            const c1 = qtChild[base + 1];
            const c2 = qtChild[base + 2];
            const c3 = qtChild[base + 3];
            if (c0 !== -1) stack[sp++] = c0;
            if (c1 !== -1) stack[sp++] = c1;
            if (c2 !== -1) stack[sp++] = c2;
            if (c3 !== -1) stack[sp++] = c3;
          }
        }
        vx[i] += fx;
        vy[i] += fy;
      }
    }

    for (let k = 0; k < linkCount; k++) {
      const a = linkA[k];
      const b = linkB[k];
      const dx = px[b] - px[a];
      const dy = py[b] - py[a];
      const d = Math.sqrt(dx * dx + dy * dy) || 1;
      const rest = isLeaf[a] ? 34 : 70;
      const f = ((d - rest) * 0.04) / d;
      const fx = dx * f;
      const fy = dy * f;
      vx[a] += fx;
      vy[a] += fy;
      vx[b] -= fx;
      vy[b] -= fy;
    }

    const damp = 0.5 + heat * 0.5;
    for (let i = 0; i < n; i++) {
      vx[i] += (GRAPH_W / 2 - px[i]) * 0.004;
      vy[i] += (GRAPH_H / 2 - py[i]) * 0.006;
      const vmag = Math.sqrt(vx[i] * vx[i] + vy[i] * vy[i]) || 1;
      const s = (vmag > 6 ? 6 / vmag : 1) * damp;
      px[i] += vx[i] * s;
      py[i] += vy[i] * s;
      vx[i] *= 0.5;
      vy[i] *= 0.5;
    }
  }

  // Fit it to the frame.
  let x0 = px[0];
  let x1 = px[0];
  let y0 = py[0];
  let y1 = py[0];
  for (let i = 1; i < n; i++) {
    if (px[i] < x0) x0 = px[i];
    if (px[i] > x1) x1 = px[i];
    if (py[i] < y0) y0 = py[i];
    if (py[i] > y1) y1 = py[i];
  }
  const k = Math.min((GRAPH_W - 120) / Math.max(1, x1 - x0), (GRAPH_H - 70) / Math.max(1, y1 - y0), 3);
  const cxMid = (x0 + x1) / 2;
  const cyMid = (y0 + y1) / 2;
  const p: Placed[] = new Array(n);
  for (let i = 0; i < n; i++) {
    p[i] = {
      ...nodes[i],
      r: radius(nodes[i]),
      x: GRAPH_W / 2 + (px[i] - cxMid) * k,
      y: GRAPH_H / 2 + (py[i] - cyMid) * k,
    };
  }
  layoutCache.set(graph, p);
  return p;
}

type Filter = "all" | Kind | "research";

function fill(n: KnowledgeNode): string {
  if (n.type === "project") return "var(--fg)";
  if (n.type === "topic") return "var(--viz-topic)";
  if (n.type === "research") return "var(--viz-research)";
  return "var(--viz-learning)";
}

interface ResolvedEdge {
  source: string;
  target: string;
  x1: number;
  y1: number;
  x2: number;
  y2: number;
}

const GraphLayer = memo(function GraphLayer(props: {
  placed: Placed[];
  edges: ResolvedEdge[];
  labelY: Map<string, number>;
}): React.JSX.Element {
  const { placed, edges, labelY } = props;
  return (
    <>
      {edges.map((e, i) => (
        <line
          key={i}
          data-edge-a={e.source}
          data-edge-b={e.target}
          x1={e.x1}
          y1={e.y1}
          x2={e.x2}
          y2={e.y2}
          stroke="var(--line-strong)"
          strokeWidth={1.2}
          opacity={0.9}
        />
      ))}
      {placed.map((n) => (
        <g
          key={n.id}
          data-testid={`knowledge-node-${n.type}`}
          data-id={n.id}
          data-kind={n.kind}
          data-lit="1"
          className="cursor-pointer"
          opacity={1}
        >
          {/* A bigger target than the mark. */}
          <circle cx={n.x} cy={n.y} r={n.r + 5} fill="transparent" />
          <circle
            data-dot=""
            cx={n.x}
            cy={n.y}
            r={n.r}
            fill={fill(n)}
            stroke="var(--surface)"
            strokeWidth={2}
            strokeDasharray={n.kind === "failed" ? "2 1.5" : undefined}
          />
          {n.kind === "failed" && <line x1={n.x - n.r * 0.5} y1={n.y - n.r * 0.5} x2={n.x + n.r * 0.5} y2={n.y + n.r * 0.5} stroke="var(--surface)" strokeWidth={1.5} />}
          {(n.type === "project" || n.type === "topic") && (
            <text
              x={n.x}
              y={labelY.get(n.id) ?? n.y + n.r + 12}
              textAnchor="middle"
              fontSize={n.type === "project" ? 12 : 10.5}
              fontWeight={n.type === "project" ? 600 : 500}
              fill={n.type === "project" ? "var(--fg)" : "var(--muted)"}
              stroke="var(--surface)"
              strokeWidth={3}
              paintOrder="stroke"
              className="pointer-events-none"
            >
              {n.label}
            </text>
          )}
        </g>
      ))}
    </>
  );
});

const Graph = memo(function Graph({ data, phone, onChanged }: { data: Knowledge; phone?: boolean; onChanged?: () => void }): React.JSX.Element {
  const placed = useMemo(() => layout(data.graph), [data.graph]);
  const byId = useMemo(() => new Map(placed.map((n) => [n.id, n])), [placed]);
  const haystack = useMemo(() => {
    const m = new Map<string, string>();
    for (const n of placed) {
      if (n.type === "learning" || n.type === "research") {
        m.set(n.id, `${n.text ?? ""} ${n.why ?? ""} ${n.instead ?? ""} ${n.topic ?? ""}`.toLowerCase());
      }
    }
    return m;
  }, [placed]);
  const { resolvedEdges, adj } = useMemo(() => {
    const resolved: ResolvedEdge[] = [];
    const neighbors = new Map<string, Set<string>>();
    const addEdge = (a: string, b: string) => {
      let s = neighbors.get(a);
      if (!s) {
        s = new Set([a]);
        neighbors.set(a, s);
      }
      s.add(b);
    };
    for (const e of data.graph.edges) {
      const a = byId.get(e.source);
      const b = byId.get(e.target);
      if (!a || !b) continue;
      resolved.push({ source: a.id, target: b.id, x1: a.x, y1: a.y, x2: b.x, y2: b.y });
      addEdge(a.id, b.id);
      addEdge(b.id, a.id);
    }
    return { resolvedEdges: resolved, adj: neighbors };
  }, [data.graph.edges, byId]);

  const [filter, setFilter] = useState<Filter>("all");
  const [query, setQuery] = useState("");
  const [hover, setHover] = useState<string | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [deleted, setDeleted] = useState<string | null>(null);
  const [transformed, setTransformed] = useState(false);
  const viewRef = useRef({ k: 1, x: 0, y: 0 });
  const viewportRef = useRef<SVGGElement>(null);
  const svg = useRef<SVGSVGElement>(null);
  const drag = useRef<{ x: number; y: number; vx: number; vy: number; moved: boolean } | null>(null);

  const applyView = useCallback((next: { k: number; x: number; y: number }) => {
    viewRef.current = next;
    viewportRef.current?.setAttribute("transform", `translate(${next.x} ${next.y}) scale(${next.k})`);
    const dirty = next.k !== 1 || next.x !== 0 || next.y !== 0;
    setTransformed((prev) => (prev === dirty ? prev : dirty));
  }, []);

  const baseLit = useMemo(() => {
    if (selected) return adj.get(selected) ?? new Set([selected]);
    const q = query.trim().toLowerCase();
    const out = new Set<string>();
    for (const n of placed) {
      if (n.type === "project" || n.type === "topic") {
        if (filter === "all" && !q) out.add(n.id);
        continue;
      }
      const kindOk = filter === "all" || (filter === "research" ? n.type === "research" : n.kind === filter);
      if (!kindOk) continue;
      if (!q || (haystack.get(n.id)?.includes(q) ?? false)) out.add(n.id);
    }
    return out;
  }, [placed, haystack, filter, query, selected, adj]);

  // Cache the SVG node/edge elements once per graph so filter, search, select,
  // and hover update only DOM attributes without re-rendering 2,800+ SVG nodes.
  const domElsRef = useRef<{
    nodes: { el: SVGGElement; dot: SVGCircleElement | null; id: string }[];
    edges: { el: SVGLineElement; a: string; b: string }[];
  }>({ nodes: [], edges: [] });
  useLayoutEffect(() => {
    const vp = viewportRef.current;
    if (!vp) return;
    domElsRef.current = {
      nodes: Array.from(vp.querySelectorAll<SVGGElement>("g[data-id]"), (el) => ({
        el,
        dot: el.querySelector<SVGCircleElement>("circle[data-dot]"),
        id: el.dataset.id ?? "",
      })),
      edges: Array.from(vp.querySelectorAll<SVGLineElement>("line[data-edge-a]"), (el) => ({
        el,
        a: el.dataset.edgeA ?? "",
        b: el.dataset.edgeB ?? "",
      })),
    };
  }, [placed, resolvedEdges]);

  const prevSelectedRef = useRef<string | null>(null);
  useLayoutEffect(() => {
    const activeSet = hover ? (adj.get(hover) ?? new Set([hover])) : baseLit;
    const { nodes, edges } = domElsRef.current;
    for (let i = 0; i < nodes.length; i++) {
      const n = nodes[i];
      const on = activeSet.has(n.id);
      const nextLit = on ? "1" : "0";
      if (n.el.dataset.lit !== nextLit) {
        n.el.dataset.lit = nextLit;
        n.el.setAttribute("opacity", on ? "1" : "0.18");
      }
      if (n.dot && (n.id === selected || n.id === prevSelectedRef.current)) {
        const isSel = n.id === selected;
        n.dot.setAttribute("stroke", isSel ? "var(--accent)" : "var(--surface)");
        n.dot.setAttribute("stroke-width", isSel ? "3" : "2");
      }
    }
    prevSelectedRef.current = selected;
    for (let i = 0; i < edges.length; i++) {
      const e = edges[i];
      const on = activeSet.has(e.a) && activeSet.has(e.b);
      const nextOp = on ? "0.9" : "0.25";
      if (e.el.getAttribute("opacity") !== nextOp) {
        e.el.setAttribute("stroke-width", on ? "1.2" : "0.8");
        e.el.setAttribute("opacity", nextOp);
      }
    }
  }, [hover, baseLit, selected, adj, placed, resolvedEdges]);

  // Every count comes from the same totals, so the numbers add up across the filters.
  const researchTotal = data.trust.research.reduce((a, b) => a + b, 0);
  const counts: Record<Filter, number> = {
    all: data.totals.learnings + researchTotal,
    worked: data.totals.kinds.worked ?? 0,
    failed: data.totals.kinds.failed ?? 0,
    decision: data.totals.kinds.decision ?? 0,
    environment: data.totals.kinds.environment ?? 0,
    note: data.totals.kinds.note ?? 0,
    research: researchTotal,
  };
  const filters: { id: Filter; label: string }[] = [
    { id: "all", label: "All" },
    { id: "worked", label: "Worked" },
    { id: "failed", label: "Failed" },
    { id: "decision", label: "Decisions" },
    { id: "environment", label: "Environment" },
    { id: "note", label: "Notes" },
    { id: "research", label: "Research" },
  ];
  // Names of projects and topics, below their dot unless that collides with
  // one already placed; then above.
  const labelY = useMemo(() => {
    const boxes: { x0: number; x1: number; y0: number; y1: number }[] = [];
    const out = new Map<string, number>();
    const named = placed.filter((n) => n.type === "project" || n.type === "topic").sort((a, b) => (a.type === "project" ? -1 : 0) - (b.type === "project" ? -1 : 0));
    for (const n of named) {
      const size = n.type === "project" ? 12 : 10.5;
      const half = (n.label.length * size * 0.56) / 2;
      const tries = [n.y + n.r + 12, n.y - n.r - 6, n.y + n.r + 24, n.y - n.r - 18];
      const free = (y: number) => !boxes.some((b) => n.x - half < b.x1 && n.x + half > b.x0 && y - size < b.y1 && y > b.y0);
      const y = tries.find(free) ?? tries[0];
      boxes.push({ x0: n.x - half, x1: n.x + half, y0: y - size, y1: y });
      out.set(n.id, y);
    }
    return out;
  }, [placed]);
  const sel = selected ? byId.get(selected) : undefined;
  const tip = hover ? byId.get(hover) : undefined;

  // The wheel zooms around the pointer, without scrolling the page.
  useEffect(() => {
    const el = svg.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      const r = el.getBoundingClientRect();
      const px = ((e.clientX - r.left) / r.width) * GRAPH_W;
      const py = ((e.clientY - r.top) / r.height) * GRAPH_H;
      const v = viewRef.current;
      const k = Math.min(4, Math.max(0.5, v.k * Math.exp(-e.deltaY * 0.002)));
      applyView({ k, x: px - ((px - v.x) * k) / v.k, y: py - ((py - v.y) * k) / v.k });
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, [applyView]);

  const nodeIdOf = (target: EventTarget | null): string | null =>
    (target as Element | null)?.closest?.<SVGGElement>("g[data-id]")?.dataset.id ?? null;

  return (
    <div className="flex flex-col gap-2.5">
      <div className="flex flex-col gap-2">
        <div
          role="radiogroup"
          aria-label="Show lessons"
          // On a phone the filters wrap: a row that scrolls sideways hides most of them.
          className={`flex min-w-0 flex-1 gap-0.5 rounded-lg bg-raised p-0.5 ${phone ? "flex-wrap" : "overflow-x-auto cs-no-scrollbar"}`}
        >
          {filters
            .filter((f) => f.id === "all" || counts[f.id] > 0)
            .map((f) => {
              const on = filter === f.id;
              return (
                <button
                  key={f.id}
                  type="button"
                  role="radio"
                  aria-checked={on}
                  data-testid={`knowledge-filter-${f.id}`}
                  onClick={() => {
                    setFilter(f.id);
                    setSelected(null);
                  }}
                  className={`flex h-7 shrink-0 items-center gap-1.5 rounded-md px-2.5 text-[length:calc(12px*var(--cs-text,1))] font-medium whitespace-nowrap transition-colors ${
                    on ? "bg-surface text-fg shadow-sm" : "text-dim hover:text-fg"
                  }`}
                >
                  {f.label}
                  <span className="text-subtle tabular-nums">{counts[f.id]}</span>
                </button>
              );
            })}
        </div>
        <label className="flex h-8 w-full items-center gap-2 rounded-lg border border-line bg-canvas px-2.5 text-[length:calc(12.5px*var(--cs-text,1))] focus-within:border-accent">
          <Search size={13} className="shrink-0 text-subtle" />
          <input
            data-testid="knowledge-search"
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setSelected(null);
            }}
            placeholder="Find a lesson"
            aria-label="Find a lesson"
            className="min-w-0 flex-1 bg-transparent outline-none placeholder:text-subtle"
          />
        </label>
      </div>

      <div className="relative overflow-hidden rounded-xl border border-line bg-surface">
        <svg
          ref={svg}
          data-testid="knowledge-graph"
          viewBox={`0 0 ${GRAPH_W} ${GRAPH_H}`}
          className="block w-full cursor-grab touch-none select-none active:cursor-grabbing"
          role="img"
          aria-label={`Knowledge graph: ${data.totals.projects} projects, ${data.totals.topics} topics, ${data.totals.learnings} learnings`}
          onPointerOver={(e) => {
            const id = nodeIdOf(e.target);
            setHover((cur) => (cur === id ? cur : id));
          }}
          onPointerLeave={() => setHover(null)}
          onPointerDown={(e) => {
            if (nodeIdOf(e.target)) return;
            const v = viewRef.current;
            drag.current = { x: e.clientX, y: e.clientY, vx: v.x, vy: v.y, moved: false };
            e.currentTarget.setPointerCapture?.(e.pointerId);
          }}
          onPointerMove={(e) => {
            const d = drag.current;
            if (!d) return;
            const r = e.currentTarget.getBoundingClientRect();
            const s = GRAPH_W / r.width;
            if (Math.hypot(e.clientX - d.x, e.clientY - d.y) > 3) d.moved = true;
            const v = viewRef.current;
            applyView({ k: v.k, x: d.vx + (e.clientX - d.x) * s, y: d.vy + (e.clientY - d.y) * s });
          }}
          onPointerUp={(e) => {
            const d = drag.current;
            drag.current = null;
            if (d && !d.moved && e.target === e.currentTarget) setSelected(null);
          }}
          onClick={(e) => {
            const id = nodeIdOf(e.target);
            if (!id) return;
            setSelected((cur) => (cur === id ? null : id));
          }}
        >
          <g ref={viewportRef} transform={`translate(${viewRef.current.x} ${viewRef.current.y}) scale(${viewRef.current.k})`}>
            <GraphLayer placed={placed} edges={resolvedEdges} labelY={labelY} />
          </g>
        </svg>
        {tip && (tip.type === "learning" || tip.type === "research") && tip.id !== selected && (
          <div className="pointer-events-none absolute top-2 left-2 max-w-[70%] rounded-lg bg-surface px-3 py-2 text-[length:calc(12px*var(--cs-text,1))] leading-snug shadow-pop ring-1 ring-line">
            <span className="font-medium text-dim">{tip.type === "research" ? "Research" : KIND_LABEL[tip.kind ?? "note"]}</span> · {tip.label}
          </div>
        )}
      </div>
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 px-1 text-[length:calc(11.5px*var(--cs-text,1))] text-dim">
        <Legend color="var(--fg)" label="Project" />
        <Legend color="var(--viz-topic)" label="Topic" />
        <Legend color="var(--viz-learning)" label="Learning" />
        {counts.research > 0 && <Legend color="var(--viz-research)" label="Research" />}
        <span className="flex-1" />
        {transformed ? (
          <button type="button" onClick={() => applyView({ k: 1, x: 0, y: 0 })} className="font-medium text-fg hover:underline">
            Reset view
          </button>
        ) : (
          <span className="text-subtle">Scroll to zoom · drag to move</span>
        )}
      </div>
      <p className="px-1 text-[length:calc(11.5px*var(--cs-text,1))] text-subtle">Click a dot for the lesson. Bigger dots were used more; crossed ones failed.</p>

      {deleted && (
        <p data-testid="knowledge-deleted" className="px-1 text-[length:calc(12px*var(--cs-text,1))] text-dim">
          {deleted}
        </p>
      )}
      {sel && (
        <Details
          node={sel}
          onClose={() => setSelected(null)}
          onDeleted={(result) => {
            setSelected(null);
            setDeleted(result);
            onChanged?.();
          }}
        />
      )}
    </div>
  );
});

function Legend({ color, label }: { color: string; label: string }): React.JSX.Element {
  return (
    <span className="flex items-center gap-1">
      <span className="size-2.5 rounded-full" style={{ background: color }} />
      {label}
    </span>
  );
}

const Details = memo(function Details({
  node,
  onClose,
  onDeleted,
}: {
  node: KnowledgeNode;
  onClose: () => void;
  onDeleted: (result: string) => void;
}): React.JSX.Element {
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    setConfirming(false);
    setError(null);
  }, [node.id]);
  const uuid = node.type === "learning" && node.id.startsWith("learning:") ? node.id.slice("learning:".length) : null;
  const remove = () => {
    if (!uuid) return;
    setBusy(true);
    setError(null);
    deleteLearning(uuid)
      .then(onDeleted)
      .catch((e) => setError(/command memory_delete not found/i.test(String(e)) ? "Restart Commonshell to delete learnings." : String(e)))
      .finally(() => setBusy(false));
  };
  const meta = [
    node.type === "learning" ? KIND_LABEL[node.kind ?? "note"] : node.type === "research" ? "Research" : node.type === "topic" ? "Topic" : "Project",
    node.project && node.type !== "project" ? node.project : null,
    node.agent ? `via ${AGENT_LABEL[node.agent] ?? node.agent}` : null,
    node.created_at ? day(node.created_at) : null,
    node.uses ? `used ${node.uses}×` : null,
    node.from_team ? "from a teammate" : node.team ? "shared with team" : null,
  ].filter(Boolean);
  return (
    <div data-testid="knowledge-details" className="flex flex-col gap-2 rounded-xl border border-line bg-surface px-4 py-3 text-[length:calc(13px*var(--cs-text,1))]">
      <div className="flex items-start gap-2">
        <span className="min-w-0 flex-1 text-[length:calc(12px*var(--cs-text,1))] text-dim">{meta.join(" · ")}</span>
        <button type="button" aria-label="Close" onClick={onClose} className="grid size-6 shrink-0 place-items-center rounded text-subtle hover:bg-raised hover:text-fg">
          <X size={13} />
        </button>
      </div>
      <p className="leading-relaxed whitespace-pre-wrap [overflow-wrap:anywhere]">{node.text ?? node.label}</p>
      {node.why && (
        <p className="leading-relaxed [overflow-wrap:anywhere]">
          <span className="font-medium">Why it failed: </span>
          {node.why}
        </p>
      )}
      {node.instead && (
        <p className="leading-relaxed [overflow-wrap:anywhere]">
          <span className="font-medium">Instead: </span>
          {node.instead}
        </p>
      )}
      {node.stale && <p className="text-[length:calc(12px*var(--cs-text,1))] text-subtle">May be out of date: {node.stale}</p>}
      {node.sources && node.sources.length > 0 && (
        <ul className="flex flex-col gap-0.5 text-[length:calc(12px*var(--cs-text,1))] text-dim [overflow-wrap:anywhere]">
          {node.sources.slice(0, 5).map((s) => (
            <li key={s}>{s}</li>
          ))}
        </ul>
      )}
      {uuid && !confirming && (
        <div className="flex justify-end">
          <button
            type="button"
            data-testid="knowledge-delete"
            onClick={() => setConfirming(true)}
            className="flex items-center gap-1.5 rounded px-2 py-1 text-[length:calc(12px*var(--cs-text,1))] text-subtle hover:bg-raised hover:text-fg"
          >
            <Trash2 size={13} />
            Delete
          </button>
        </div>
      )}
      {uuid && confirming && (
        <div className="flex flex-col gap-2 rounded-lg border border-line bg-raised px-3 py-2 text-[length:calc(12px*var(--cs-text,1))]">
          <span className="text-dim">
            {node.from_team
              ? `Delete this learning from this machine? ${node.author ?? "A teammate"} shared it, so teammates keep their copies unless you are a team admin.`
              : node.team
                ? "Delete this learning? It is also removed from your teammates at the next team sync. This can't be undone."
                : "Delete this learning? This can't be undone."}
          </span>
          {error && <span className="text-danger">{error}</span>}
          <div className="flex justify-end gap-2">
            <button type="button" onClick={() => setConfirming(false)} className="rounded px-2 py-1 text-subtle hover:bg-surface hover:text-fg">
              Cancel
            </button>
            <button
              type="button"
              data-testid="knowledge-delete-confirm"
              disabled={busy}
              onClick={remove}
              className="rounded bg-fg px-2 py-1 text-surface hover:opacity-90 disabled:opacity-50"
            >
              {busy ? "Deleting…" : "Delete"}
            </button>
          </div>
        </div>
      )}
    </div>
  );
});
