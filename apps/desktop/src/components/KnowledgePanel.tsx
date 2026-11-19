import { BookOpenCheck, Brain, Globe, Lightbulb, RefreshCw, Search, ShieldAlert, Users, X } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { type Kind, type Knowledge, type KnowledgeNode, loadKnowledge } from "../knowledge";
import { Card } from "./SettingsPanel";
import { CorrectionsCard, GuidanceCard, ProceduresCard, ReuseSettings, TrustCard } from "./LearningSections";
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

/** `phone`: laid out for a phone's narrow width (see PhoneMemory). */
export function KnowledgePanel(props: { onTeams?: () => void; phone?: boolean }): React.JSX.Element {
  const [view, setView] = useState<"learnings" | "usage">(() => {
    const next = openOn;
    openOn = "learnings";
    return next;
  });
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
            onClick={() => setView(v)}
            className={`rounded-md px-3 py-1.5 text-[length:calc(12.5px*var(--cs-text,1))] font-medium transition-colors ${
              view === v ? "bg-surface text-fg shadow-sm" : "text-dim hover:text-fg"
            }`}
          >
            {v === "learnings" ? "Learnings" : "Token use"}
          </button>
        ))}
      </div>
      {view === "learnings" ? <LearningsView onTeams={props.onTeams} phone={props.phone} /> : <UsagePanel />}
    </div>
  );
}

function LearningsView(props: { onTeams?: () => void; phone?: boolean }): React.JSX.Element {
  const [data, setData] = useState<Knowledge | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const load = () => {
    setLoading(true);
    setError(null);
    loadKnowledge()
      .then(setData)
      .catch((e) => setError(String(e)))
      .finally(() => setLoading(false));
  };
  useEffect(load, []);

  // The UI reloads on its own; the app's backend only after a restart.
  if (error && /command knowledge not found/i.test(error)) {
    return (
      <Card title="Knowledge">
        <div className="rounded-xl border border-line bg-surface px-4 py-3 text-[length:calc(13px*var(--cs-text,1))] text-dim">
          Restart Commonshell to see what your agents have learned. This version of the app was started before
          Knowledge was added.
        </div>
      </Card>
    );
  }
  if (error) {
    return (
      <Card title="Knowledge">
        <div className="flex items-center gap-3 rounded-xl border border-line bg-surface px-4 py-3 text-[length:calc(13px*var(--cs-text,1))]">
          <span className="min-w-0 flex-1 text-danger">Couldn't read what the agents learned: {error}</span>
          <button type="button" onClick={load} className="shrink-0 font-medium text-dim hover:text-fg">
            Try again
          </button>
        </div>
      </Card>
    );
  }
  if (!data) {
    return (
      <div data-testid="knowledge-loading" className="flex items-center gap-2 px-1 py-6 text-[length:calc(13px*var(--cs-text,1))] text-dim">
        <RefreshCw size={14} className="animate-spin" /> Reading what your agents have learned…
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
      <div className="flex flex-col gap-1.5 px-1">
        <div className="flex items-center gap-2">
          <h3 className="text-[length:calc(17px*var(--cs-text,1))] font-semibold tracking-tight">What your agents have learned</h3>
          <span className="flex-1" />
          <button
            type="button"
            data-testid="knowledge-refresh"
            onClick={load}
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

      <div className="grid grid-cols-[minmax(0,1fr)] gap-5 sm:grid-cols-[minmax(0,1fr)_minmax(0,1fr)]">
        <GuidanceCard guidance={data.guidance} />
        <ProceduresCard procedures={data.procedures} />
      </div>

      <div className="grid grid-cols-[minmax(0,1fr)] gap-5 sm:grid-cols-[minmax(0,1fr)_minmax(0,1fr)]">
        <CorrectionsCard corrections={data.corrections} />
        <ReuseSettings />
      </div>

      <Card title="Knowledge graph">
        <Graph data={data} phone={props.phone} />
      </Card>

      <div className="grid grid-cols-[minmax(0,1fr)] gap-5 sm:grid-cols-[minmax(0,1fr)_minmax(0,1fr)]">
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

      <div className="grid grid-cols-[minmax(0,1fr)] gap-5 sm:grid-cols-[minmax(0,1fr)_minmax(0,1fr)]">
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
              <button type="button" data-testid="knowledge-to-teams" onClick={props.onTeams} className="self-start font-medium text-accent hover:underline">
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

function Stat(props: { testid: string; icon: React.ReactNode; value: number; label: string; detail: string }): React.JSX.Element {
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
}

function Empty(): React.JSX.Element {
  return (
    <div data-testid="knowledge-empty" className="flex flex-col items-center gap-3 rounded-2xl border border-line bg-surface px-8 py-10 text-center">
      <span className="grid size-12 place-items-center rounded-full bg-accent-soft text-accent">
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
function Growth({ data }: { data: Knowledge["growth"] }): React.JSX.Element {
  const [hover, setHover] = useState<number | null>(null);
  const W = 300;
  const H = 120;
  const pad = { l: 4, r: 4, t: 10, b: 18 };
  const max = Math.max(1, ...data.map((d) => d.total));
  const x = (i: number) => pad.l + (i / Math.max(1, data.length - 1)) * (W - pad.l - pad.r);
  const y = (v: number) => pad.t + (1 - v / max) * (H - pad.t - pad.b);
  const line = data.map((d, i) => `${i ? "L" : "M"}${x(i).toFixed(1)},${y(d.total).toFixed(1)}`).join("");
  const area = `${line}L${x(data.length - 1)},${y(0)}L${x(0)},${y(0)}Z`;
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
}

type Placed = KnowledgeNode & { x: number; y: number; r: number };

const GRAPH_W = 640;
const GRAPH_H = 420;

function radius(n: KnowledgeNode): number {
  if (n.type === "project") return 14;
  if (n.type === "topic") return 8.5;
  return Math.min(12, 5.5 + Math.sqrt(n.uses ?? 0) * 1.6);
}

/** A force layout, run to rest up front: linked nodes pull together, all push
 * apart, everything drifts to the middle. Deterministic, so it doesn't jump. */
function layout(nodes: KnowledgeNode[], edges: { source: string; target: string }[]): Placed[] {
  const index = new Map(nodes.map((n, i) => [n.id, i]));
  const projects = nodes.filter((n) => n.type === "project");
  const p: Placed[] = nodes.map((n, i) => {
    // Start each project on a circle, its nodes around it.
    const home = projects.findIndex((q) => q.id === (n.type === "project" ? n.id : `project:${n.project}`));
    const a = (2 * Math.PI * Math.max(0, home)) / Math.max(1, projects.length);
    const spread = n.type === "project" ? 0 : 40 + (i % 7) * 12;
    const b = i * 2.399963;
    return {
      ...n,
      r: radius(n),
      x: GRAPH_W / 2 + (projects.length > 1 ? Math.cos(a) * 140 : 0) + Math.cos(b) * spread,
      y: GRAPH_H / 2 + (projects.length > 1 ? Math.sin(a) * 100 : 0) + Math.sin(b) * spread,
    };
  });
  const links = edges.map((e) => [index.get(e.source), index.get(e.target)]).filter((l): l is [number, number] => l[0] !== undefined && l[1] !== undefined);
  const vx = new Float64Array(p.length);
  const vy = new Float64Array(p.length);
  for (let step = 0; step < 280; step++) {
    const heat = 1 - step / 280;
    for (let i = 0; i < p.length; i++) {
      for (let j = i + 1; j < p.length; j++) {
        let dx = p[i].x - p[j].x;
        let dy = p[i].y - p[j].y;
        let d2 = dx * dx + dy * dy;
        if (d2 < 0.01) {
          dx = (i - j) * 0.1;
          dy = 0.1;
          d2 = 0.02;
        }
        const f = (900 * heat + 200) / d2;
        const d = Math.sqrt(d2);
        vx[i] += (dx / d) * f;
        vy[i] += (dy / d) * f;
        vx[j] -= (dx / d) * f;
        vy[j] -= (dy / d) * f;
      }
    }
    for (const [a, b] of links) {
      const dx = p[b].x - p[a].x;
      const dy = p[b].y - p[a].y;
      const d = Math.sqrt(dx * dx + dy * dy) || 1;
      const rest = p[a].type === "learning" || p[a].type === "research" ? 34 : 70;
      const f = (d - rest) * 0.04;
      vx[a] += (dx / d) * f;
      vy[a] += (dy / d) * f;
      vx[b] -= (dx / d) * f;
      vy[b] -= (dy / d) * f;
    }
    for (let i = 0; i < p.length; i++) {
      vx[i] += (GRAPH_W / 2 - p[i].x) * 0.004;
      vy[i] += (GRAPH_H / 2 - p[i].y) * 0.006;
      const s = Math.min(1, 6 / (Math.hypot(vx[i], vy[i]) || 1)) * (0.5 + heat * 0.5);
      p[i].x += vx[i] * s;
      p[i].y += vy[i] * s;
      vx[i] *= 0.5;
      vy[i] *= 0.5;
    }
  }
  // Fit it to the frame.
  const xs = p.map((n) => n.x);
  const ys = p.map((n) => n.y);
  const [x0, x1, y0, y1] = [Math.min(...xs), Math.max(...xs), Math.min(...ys), Math.max(...ys)];
  const k = Math.min((GRAPH_W - 120) / Math.max(1, x1 - x0), (GRAPH_H - 70) / Math.max(1, y1 - y0), 3);
  for (const n of p) {
    n.x = GRAPH_W / 2 + (n.x - (x0 + x1) / 2) * k;
    n.y = GRAPH_H / 2 + (n.y - (y0 + y1) / 2) * k;
  }
  return p;
}

type Filter = "all" | Kind | "research";

function fill(n: KnowledgeNode): string {
  if (n.type === "project") return "var(--fg)";
  if (n.type === "topic") return "var(--viz-topic)";
  if (n.type === "research") return "var(--viz-research)";
  return "var(--viz-learning)";
}

function Graph({ data, phone }: { data: Knowledge; phone?: boolean }): React.JSX.Element {
  const placed = useMemo(() => layout(data.graph.nodes, data.graph.edges), [data]);
  const byId = useMemo(() => new Map(placed.map((n) => [n.id, n])), [placed]);
  const [filter, setFilter] = useState<Filter>("all");
  const [query, setQuery] = useState("");
  const [hover, setHover] = useState<string | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [view, setView] = useState({ k: 1, x: 0, y: 0 });
  const svg = useRef<SVGSVGElement>(null);
  const drag = useRef<{ x: number; y: number; vx: number; vy: number; moved: boolean } | null>(null);

  const q = query.trim().toLowerCase();
  const matches = (n: KnowledgeNode) => {
    if (n.type === "project" || n.type === "topic") return filter === "all" && !q;
    const kindOk = filter === "all" || (filter === "research" ? n.type === "research" : n.kind === filter);
    const textOk = !q || `${n.text ?? ""} ${n.why ?? ""} ${n.instead ?? ""} ${n.topic ?? ""}`.toLowerCase().includes(q);
    return kindOk && textOk;
  };
  const focus = hover ?? selected;
  const near = useMemo(() => {
    if (!focus) return null;
    const s = new Set([focus]);
    for (const e of data.graph.edges) {
      if (e.source === focus) s.add(e.target);
      if (e.target === focus) s.add(e.source);
    }
    return s;
  }, [focus, data]);
  const lit = (n: KnowledgeNode) => (near ? near.has(n.id) : matches(n));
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
      setView((v) => {
        const k = Math.min(4, Math.max(0.5, v.k * Math.exp(-e.deltaY * 0.002)));
        return { k, x: px - ((px - v.x) * k) / v.k, y: py - ((py - v.y) * k) / v.k };
      });
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, []);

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
                  <span className={`tabular-nums ${on ? "text-subtle" : "text-subtle/80"}`}>{counts[f.id]}</span>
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
          onPointerDown={(e) => {
            drag.current = { x: e.clientX, y: e.clientY, vx: view.x, vy: view.y, moved: false };
            e.currentTarget.setPointerCapture?.(e.pointerId);
          }}
          onPointerMove={(e) => {
            const d = drag.current;
            if (!d) return;
            const r = e.currentTarget.getBoundingClientRect();
            const s = GRAPH_W / r.width;
            if (Math.hypot(e.clientX - d.x, e.clientY - d.y) > 3) d.moved = true;
            setView((v) => ({ ...v, x: d.vx + (e.clientX - d.x) * s, y: d.vy + (e.clientY - d.y) * s }));
          }}
          onPointerUp={(e) => {
            const d = drag.current;
            drag.current = null;
            if (d && !d.moved && e.target === e.currentTarget) setSelected(null);
          }}
        >
          <g transform={`translate(${view.x} ${view.y}) scale(${view.k})`}>
            {data.graph.edges.map((e, i) => {
              const a = byId.get(e.source);
              const b = byId.get(e.target);
              if (!a || !b) return null;
              const on = near ? near.has(a.id) && near.has(b.id) : lit(a) && lit(b);
              return <line key={i} x1={a.x} y1={a.y} x2={b.x} y2={b.y} stroke="var(--line-strong)" strokeWidth={on ? 1.2 : 0.8} opacity={on ? 0.9 : 0.25} />;
            })}
            {placed.map((n) => {
              const on = lit(n);
              const isSel = n.id === selected;
              return (
                <g
                  key={n.id}
                  data-testid={`knowledge-node-${n.type}`}
                  data-id={n.id}
                  data-kind={n.kind}
                  data-lit={on ? "1" : "0"}
                  className="cursor-pointer"
                  opacity={on ? 1 : 0.18}
                  onPointerEnter={() => setHover(n.id)}
                  onPointerLeave={() => setHover((h) => (h === n.id ? null : h))}
                  onPointerDown={(e) => e.stopPropagation()}
                  onClick={() => setSelected(isSel ? null : n.id)}
                >
                  {/* A bigger target than the mark. */}
                  <circle cx={n.x} cy={n.y} r={n.r + 5} fill="transparent" />
                  <circle
                    cx={n.x}
                    cy={n.y}
                    r={n.r}
                    fill={fill(n)}
                    stroke={isSel ? "var(--accent)" : "var(--surface)"}
                    strokeWidth={isSel ? 3 : 2}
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
              );
            })}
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
        {view.k !== 1 || view.x !== 0 || view.y !== 0 ? (
          <button type="button" onClick={() => setView({ k: 1, x: 0, y: 0 })} className="font-medium text-fg hover:underline">
            Reset view
          </button>
        ) : (
          <span className="text-subtle">Scroll to zoom · drag to move</span>
        )}
      </div>
      <p className="px-1 text-[length:calc(11.5px*var(--cs-text,1))] text-subtle">Click a dot for the lesson. Bigger dots were used more; crossed ones failed.</p>

      {sel && <Details node={sel} onClose={() => setSelected(null)} />}
    </div>
  );
}

function Legend({ color, label }: { color: string; label: string }): React.JSX.Element {
  return (
    <span className="flex items-center gap-1">
      <span className="size-2.5 rounded-full" style={{ background: color }} />
      {label}
    </span>
  );
}

function Details({ node, onClose }: { node: KnowledgeNode; onClose: () => void }): React.JSX.Element {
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
    </div>
  );
}
