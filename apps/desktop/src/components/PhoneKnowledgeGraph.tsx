import { Minus, Network, Plus, RefreshCw, Search, X } from "lucide-react";
import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  type Kind,
  type Knowledge,
  type KnowledgeNode,
  loadKnowledgeGraph,
  loadKnowledgeNode,
  peekKnowledgeGraph,
  searchKnowledgeGraph,
} from "../knowledge";

// Mobile-optimised Knowledge Graph: deferred below the fold until tapped (0 KB
// and 0 ms on initial Memory open), slim P2P graph payload with on-tap node
// details, O(N log N) Barnes-Hut layout on flat typed arrays, single high-DPI
// <canvas> (1 DOM element instead of ~3,000 SVG nodes), touch pan/pinch-zoom,
// and a paginated tap-friendly list of matching lessons.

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

type Filter = "all" | Kind | "research";
type Placed = KnowledgeNode & { x: number; y: number; r: number };

const GRAPH_W = 640;
const GRAPH_H = 420;
const PAGE_SIZE = 5;

function radius(n: KnowledgeNode): number {
  if (n.type === "project") return 14;
  if (n.type === "topic") return 8.5;
  return Math.min(12, 5.5 + Math.sqrt(n.uses ?? 0) * 1.6);
}

function day(iso?: string | null): string {
  if (!iso) return "";
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? "" : d.toLocaleDateString(undefined, { month: "short", day: "numeric", year: "numeric" });
}

const layoutCache = new WeakMap<Knowledge["graph"], Placed[]>();

/** Deterministic Barnes-Hut O(N log N) force layout on flat typed arrays. */
export function layoutGraphFast(graph: Knowledge["graph"]): Placed[] {
  const cached = layoutCache.get(graph);
  if (cached) return cached;
  const { nodes, edges } = graph;
  const n = nodes.length;
  if (n === 0) return [];

  const index = new Map<string, number>();
  const projectHome = new Map<string, number>();
  let projCount = 0;
  for (let i = 0; i < n; i++) {
    index.set(nodes[i].id, i);
    if (nodes[i].type === "project") projectHome.set(nodes[i].id, projCount++);
  }

  const px = new Float64Array(n);
  const py = new Float64Array(n);
  const vx = new Float64Array(n);
  const vy = new Float64Array(n);
  const isLeaf = new Uint8Array(n);
  for (let i = 0; i < n; i++) {
    const node = nodes[i];
    const home = projectHome.get(node.type === "project" ? node.id : `project:${node.project}`) ?? 0;
    const a = (2 * Math.PI * home) / Math.max(1, projCount);
    const spread = node.type === "project" ? 0 : 40 + (i % 7) * 12;
    const b = i * 2.399963;
    px[i] = GRAPH_W / 2 + (projCount > 1 ? Math.cos(a) * 140 : 0) + Math.cos(b) * spread;
    py[i] = GRAPH_H / 2 + (projCount > 1 ? Math.sin(a) * 100 : 0) + Math.sin(b) * spread;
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

  const useBH = n > 60;
  const steps = useBH ? 85 : 180;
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
          const invD = 1 / Math.sqrt(d2);
          const f = (repulseK / d2) * invD;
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
      const span = Math.max(maxX - minX, maxY - minY, 1) + 2;
      let qtLen = 1;
      qtX0[0] = minX - 1;
      qtY0[0] = minY - 1;
      qtSize[0] = span;
      qtMass[0] = 0;
      qtCx[0] = 0;
      qtCy[0] = 0;
      qtBody[0] = -1;
      qtChild[0] = qtChild[1] = qtChild[2] = qtChild[3] = -1;

      const alloc = (x0: number, y0: number, sz: number): number => {
        if (qtLen >= cap) return -1;
        const id = qtLen++;
        qtX0[id] = x0;
        qtY0[id] = y0;
        qtSize[id] = sz;
        qtMass[id] = 0;
        qtCx[id] = 0;
        qtCy[id] = 0;
        qtBody[id] = -1;
        const off = id * 4;
        qtChild[off] = qtChild[off + 1] = qtChild[off + 2] = qtChild[off + 3] = -1;
        return id;
      };

      for (let i = 0; i < n; i++) {
        let cur = 0;
        const xi = px[i];
        const yi = py[i];
        let depth = 0;
        while (depth < 24) {
          const m = qtMass[cur];
          if (m === 0) {
            qtMass[cur] = 1;
            qtCx[cur] = xi;
            qtCy[cur] = yi;
            qtBody[cur] = i;
            break;
          }
          const existing = qtBody[cur];
          if (existing >= 0) {
            const half = qtSize[cur] * 0.5;
            if (half < 1e-4) {
              qtCx[cur] = (qtCx[cur] * m + xi) / (m + 1);
              qtCy[cur] = (qtCy[cur] * m + yi) / (m + 1);
              qtMass[cur] = m + 1;
              break;
            }
            qtBody[cur] = -2;
            const ex = px[existing];
            const ey = py[existing];
            const eq = (ex >= qtX0[cur] + half ? 1 : 0) | (ey >= qtY0[cur] + half ? 2 : 0);
            const ec = alloc(qtX0[cur] + (eq & 1 ? half : 0), qtY0[cur] + (eq & 2 ? half : 0), half);
            if (ec < 0) break;
            qtChild[cur * 4 + eq] = ec;
            qtMass[ec] = 1;
            qtCx[ec] = ex;
            qtCy[ec] = ey;
            qtBody[ec] = existing;
          }
          qtCx[cur] = (qtCx[cur] * m + xi) / (m + 1);
          qtCy[cur] = (qtCy[cur] * m + yi) / (m + 1);
          qtMass[cur] = m + 1;

          const half = qtSize[cur] * 0.5;
          const q = (xi >= qtX0[cur] + half ? 1 : 0) | (yi >= qtY0[cur] + half ? 2 : 0);
          let next = qtChild[cur * 4 + q];
          if (next < 0) {
            next = alloc(qtX0[cur] + (q & 1 ? half : 0), qtY0[cur] + (q & 2 ? half : 0), half);
            if (next < 0) break;
            qtChild[cur * 4 + q] = next;
          }
          cur = next;
          depth++;
        }
      }

      for (let i = 0; i < n; i++) {
        const xi = px[i];
        const yi = py[i];
        let vxi = vx[i];
        let vyi = vy[i];
        let sp = 0;
        stack[sp++] = 0;
        while (sp > 0) {
          const cur = stack[--sp];
          const m = qtMass[cur];
          if (m === 0) continue;
          const body = qtBody[cur];
          if (body === i) continue;
          let dx = xi - qtCx[cur];
          let dy = yi - qtCy[cur];
          let d2 = dx * dx + dy * dy;
          const sz = qtSize[cur];
          if (body >= 0 || sz * sz < THETA2 * d2) {
            if (d2 < 0.01) {
              dx = (i - (body >= 0 ? body : cur)) * 0.1 || 0.1;
              dy = 0.1;
              d2 = 0.02;
            }
            const f = (repulseK * m) / (d2 * Math.sqrt(d2));
            vxi += dx * f;
            vyi += dy * f;
          } else {
            const off = cur * 4;
            for (let k = 0; k < 4; k++) {
              const ch = qtChild[off + k];
              if (ch >= 0 && sp < cap) stack[sp++] = ch;
            }
          }
        }
        vx[i] = vxi;
        vy[i] = vyi;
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

    const damping = 0.5 + heat * 0.5;
    for (let i = 0; i < n; i++) {
      const vxi = vx[i] + (GRAPH_W / 2 - px[i]) * 0.004;
      const vyi = vy[i] + (GRAPH_H / 2 - py[i]) * 0.006;
      const mag = Math.hypot(vxi, vyi) || 1;
      const s = Math.min(1, 6 / mag) * damping;
      px[i] += vxi * s;
      py[i] += vyi * s;
      vx[i] = vxi * 0.5;
      vy[i] = vyi * 0.5;
    }
  }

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

  const placed: Placed[] = new Array(n);
  for (let i = 0; i < n; i++) {
    placed[i] = {
      ...nodes[i],
      r: radius(nodes[i]),
      x: GRAPH_W / 2 + (px[i] - cxMid) * k,
      y: GRAPH_H / 2 + (py[i] - cyMid) * k,
    };
  }
  layoutCache.set(graph, placed);
  return placed;
}

interface Palette {
  fg: string;
  muted: string;
  surface: string;
  lineStrong: string;
  accent: string;
  vizTopic: string;
  vizResearch: string;
  vizLearning: string;
}

function readPalette(el: Element): Palette {
  const cs = getComputedStyle(el);
  const get = (name: string, fallback: string) => cs.getPropertyValue(name).trim() || fallback;
  return {
    fg: get("--fg", "#111827"),
    muted: get("--muted", "#6b7280"),
    surface: get("--surface", "#ffffff"),
    lineStrong: get("--line-strong", "#cbd5e1"),
    accent: get("--accent", "#2563eb"),
    vizTopic: get("--viz-topic", "#8b5cf6"),
    vizResearch: get("--viz-research", "#0ea5e9"),
    vizLearning: get("--viz-learning", "#10b981"),
  };
}

function nodeColor(n: KnowledgeNode, p: Palette): string {
  if (n.type === "project") return p.fg;
  if (n.type === "topic") return p.vizTopic;
  if (n.type === "research") return p.vizResearch;
  return p.vizLearning;
}

export const PhoneKnowledgeGraph = memo(function PhoneKnowledgeGraph({ data }: { data: Knowledge }): React.JSX.Element {
  const initialGraph = useMemo(() => {
    if (!data.graph_deferred && data.graph.nodes.length > 0) return data.graph;
    return peekKnowledgeGraph();
  }, [data]);

  const [expanded, setExpanded] = useState(false);
  const [graph, setGraph] = useState<Knowledge["graph"] | null>(initialGraph);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!data.graph_deferred && data.graph.nodes.length > 0) {
      setGraph(data.graph);
    }
  }, [data]);

  const openGraph = useCallback(() => {
    setExpanded(true);
    if (graph && graph.nodes.length > 0) return;
    setLoading(true);
    setError(null);
    loadKnowledgeGraph()
      .then((g) => setGraph(g))
      .catch((e) => setError(String(e)))
      .finally(() => setLoading(false));
  }, [graph]);

  const totalNodes = data.graph_counts?.nodes ?? (data.graph.nodes.length || data.totals.learnings + data.totals.projects + data.totals.topics);

  if (!expanded) {
    return (
      <div
        data-testid="knowledge-graph-card"
        className="flex flex-col gap-3 rounded-xl border border-line bg-surface px-4 py-3.5 text-[length:calc(12.5px*var(--cs-text,1))]"
      >
        <div className="flex items-start gap-3">
          <span className="mt-0.5 grid size-8 shrink-0 place-items-center rounded-lg bg-raised text-dim">
            <Network size={16} />
          </span>
          <div className="flex min-w-0 flex-1 flex-col gap-0.5">
            <span className="font-medium text-fg">
              {data.totals.projects.toLocaleString()} projects · {data.totals.topics.toLocaleString()} topics · {totalNodes.toLocaleString()} graph nodes
            </span>
            <span className="leading-snug text-dim">
              Loaded on demand on mobile so Memory opens fast and saves data.
            </span>
          </div>
        </div>
        <button
          type="button"
          data-testid="knowledge-graph-load"
          onClick={openGraph}
          className="flex h-9 items-center justify-center gap-2 rounded-lg bg-raised px-3 text-[length:calc(12.5px*var(--cs-text,1))] font-medium text-fg active:opacity-75"
        >
          <Network size={14} />
          Explore knowledge graph
        </button>
      </div>
    );
  }

  if (error) {
    return (
      <div className="flex items-center gap-3 rounded-xl border border-line bg-surface px-4 py-3 text-[length:calc(12.5px*var(--cs-text,1))]">
        <span className="min-w-0 flex-1 text-danger">Couldn't load knowledge graph: {error}</span>
        <button type="button" onClick={openGraph} className="shrink-0 font-medium text-dim hover:text-fg">
          Try again
        </button>
      </div>
    );
  }

  if (loading || !graph) {
    return (
      <div data-testid="knowledge-graph-loading" className="flex items-center gap-2 rounded-xl border border-line bg-surface px-4 py-6 text-[length:calc(12.5px*var(--cs-text,1))] text-dim">
        <RefreshCw size={14} className="animate-spin" /> Loading knowledge graph…
      </div>
    );
  }

  return <CanvasGraph data={data} graph={graph} />;
});

function CanvasGraph({ data, graph }: { data: Knowledge; graph: Knowledge["graph"] }): React.JSX.Element {
  const placed = useMemo(() => layoutGraphFast(graph), [graph]);
  const byId = useMemo(() => new Map(placed.map((n) => [n.id, n])), [placed]);
  const resolvedEdges = useMemo(() => {
    const out: { a: Placed; b: Placed }[] = [];
    for (const e of graph.edges) {
      const a = byId.get(e.source);
      const b = byId.get(e.target);
      if (a && b) out.push({ a, b });
    }
    return out;
  }, [graph.edges, byId]);

  const adj = useMemo(() => {
    const map = new Map<string, Set<string>>();
    for (const e of graph.edges) {
      let sa = map.get(e.source);
      if (!sa) map.set(e.source, (sa = new Set([e.source])));
      sa.add(e.target);
      let sb = map.get(e.target);
      if (!sb) map.set(e.target, (sb = new Set([e.target])));
      sb.add(e.source);
    }
    return map;
  }, [graph.edges]);

  const [filter, setFilter] = useState<Filter>("all");
  const [query, setQuery] = useState("");
  const [remoteMatches, setRemoteMatches] = useState<Set<string> | null>(null);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [selectedDetail, setSelectedDetail] = useState<KnowledgeNode | null>(null);
  const [detailLoading, setDetailLoading] = useState(false);
  const [listLimit, setListLimit] = useState(PAGE_SIZE);
  const [transformed, setTransformed] = useState(false);

  const canvasRef = useRef<HTMLCanvasElement>(null);
  const viewRef = useRef({ k: 1, x: 0, y: 0 });
  const pointersRef = useRef(new Map<number, { x: number; y: number }>());
  const gestureRef = useRef<{
    x: number;
    y: number;
    vx: number;
    vy: number;
    vk: number;
    dist: number;
    moved: boolean;
  } | null>(null);
  const rafRef = useRef<number | null>(null);

  // Full-text Mac search (debounced) when graph nodes were fetched slim
  useEffect(() => {
    const q = query.trim();
    if (!q) {
      setRemoteMatches(null);
      return;
    }
    let cancelled = false;
    const t = setTimeout(() => {
      void searchKnowledgeGraph(q).then((hits) => {
        if (!cancelled) setRemoteMatches(hits);
      });
    }, 220);
    return () => {
      cancelled = true;
      clearTimeout(t);
    };
  }, [query]);

  // Fetch full node detail (~0.8 KB) on tap when node came from slim payload
  useEffect(() => {
    if (!selectedId) {
      setSelectedDetail(null);
      setDetailLoading(false);
      return;
    }
    const base = byId.get(selectedId);
    if (!base) return;
    setSelectedDetail(base);
    if (base.type === "project" || base.type === "topic" || base.text !== undefined) {
      setDetailLoading(false);
      return;
    }
    let cancelled = false;
    setDetailLoading(true);
    void loadKnowledgeNode(base)
      .then((full) => {
        if (!cancelled) setSelectedDetail(full);
      })
      .finally(() => {
        if (!cancelled) setDetailLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [selectedId, byId]);

  const q = query.trim().toLowerCase();
  const litSet = useMemo(() => {
    if (selectedId) return adj.get(selectedId) ?? new Set([selectedId]);
    const out = new Set<string>();
    for (const n of placed) {
      if (n.type === "project" || n.type === "topic") {
        if (filter === "all" && !q) out.add(n.id);
        continue;
      }
      const kindOk = filter === "all" || (filter === "research" ? n.type === "research" : n.kind === filter);
      if (!kindOk) continue;
      if (!q) {
        out.add(n.id);
      } else if (remoteMatches?.has(n.id)) {
        out.add(n.id);
      } else if (`${n.label} ${n.text ?? ""} ${n.why ?? ""} ${n.instead ?? ""} ${n.topic ?? ""} ${n.project ?? ""}`.toLowerCase().includes(q)) {
        out.add(n.id);
      }
    }
    return out;
  }, [placed, filter, q, remoteMatches, selectedId, adj]);

  const matchingLessons = useMemo(() => {
    const out: Placed[] = [];
    for (const n of placed) {
      if (n.type !== "learning" && n.type !== "research") continue;
      const kindOk = filter === "all" || (filter === "research" ? n.type === "research" : n.kind === filter);
      if (!kindOk) continue;
      if (q && !(remoteMatches?.has(n.id) || `${n.label} ${n.text ?? ""} ${n.why ?? ""} ${n.instead ?? ""} ${n.topic ?? ""} ${n.project ?? ""}`.toLowerCase().includes(q))) {
        continue;
      }
      out.push(n);
    }
    return out;
  }, [placed, filter, q, remoteMatches]);

  const labelY = useMemo(() => {
    const boxes: { x0: number; x1: number; y0: number; y1: number }[] = [];
    const out = new Map<string, number>();
    const named = placed
      .filter((n) => n.type === "project" || n.type === "topic")
      .sort((a, b) => (a.type === "project" ? -1 : 0) - (b.type === "project" ? -1 : 0));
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

  const draw = useCallback(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const rect = canvas.getBoundingClientRect();
    const cssW = Math.max(260, Math.round(rect.width || 360));
    const cssH = Math.round((cssW * GRAPH_H) / GRAPH_W);
    const dpr = Math.min(window.devicePixelRatio || 1, 3);
    const bufW = Math.round(cssW * dpr);
    const bufH = Math.round(cssH * dpr);
    if (canvas.width !== bufW || canvas.height !== bufH) {
      canvas.width = bufW;
      canvas.height = bufH;
    }
    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    const pal = readPalette(canvas);
    const scaleToCss = cssW / GRAPH_W;
    const v = viewRef.current;

    ctx.save();
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, cssW, cssH);
    ctx.scale(scaleToCss, scaleToCss);
    ctx.translate(v.x, v.y);
    ctx.scale(v.k, v.k);

    // Dim edges first, then lit edges in two single-stroke batches
    ctx.strokeStyle = pal.lineStrong;
    ctx.lineWidth = 0.8;
    ctx.globalAlpha = 0.25;
    ctx.beginPath();
    for (let i = 0; i < resolvedEdges.length; i++) {
      const { a, b } = resolvedEdges[i];
      if (!(litSet.has(a.id) && litSet.has(b.id))) {
        ctx.moveTo(a.x, a.y);
        ctx.lineTo(b.x, b.y);
      }
    }
    ctx.stroke();

    ctx.lineWidth = 1.2;
    ctx.globalAlpha = 0.9;
    ctx.beginPath();
    for (let i = 0; i < resolvedEdges.length; i++) {
      const { a, b } = resolvedEdges[i];
      if (litSet.has(a.id) && litSet.has(b.id)) {
        ctx.moveTo(a.x, a.y);
        ctx.lineTo(b.x, b.y);
      }
    }
    ctx.stroke();

    // Nodes
    for (let i = 0; i < placed.length; i++) {
      const n = placed[i];
      const on = litSet.has(n.id);
      const isSel = n.id === selectedId;
      ctx.globalAlpha = on ? 1 : 0.18;
      ctx.beginPath();
      ctx.arc(n.x, n.y, n.r, 0, Math.PI * 2);
      ctx.fillStyle = nodeColor(n, pal);
      ctx.fill();
      ctx.lineWidth = isSel ? 3 : 2;
      ctx.strokeStyle = isSel ? pal.accent : pal.surface;
      ctx.stroke();

      if (n.kind === "failed") {
        ctx.beginPath();
        ctx.moveTo(n.x - n.r * 0.5, n.y - n.r * 0.5);
        ctx.lineTo(n.x + n.r * 0.5, n.y + n.r * 0.5);
        ctx.lineWidth = 1.5;
        ctx.strokeStyle = pal.surface;
        ctx.stroke();
      }
    }

    // Project and topic labels (only draw topic labels when zoomed in or small graph to keep mobile readable)
    ctx.textAlign = "center";
    ctx.lineJoin = "round";
    for (let i = 0; i < placed.length; i++) {
      const n = placed[i];
      if (n.type !== "project" && n.type !== "topic") continue;
      if (n.type === "topic" && placed.length > 160 && v.k < 1.35) continue;
      const on = litSet.has(n.id);
      ctx.globalAlpha = on ? 1 : 0.18;
      ctx.font = n.type === "project" ? "600 12px system-ui, -apple-system, sans-serif" : "500 10.5px system-ui, -apple-system, sans-serif";
      const ly = labelY.get(n.id) ?? n.y + n.r + 12;
      ctx.lineWidth = 3;
      ctx.strokeStyle = pal.surface;
      ctx.strokeText(n.label, n.x, ly);
      ctx.fillStyle = n.type === "project" ? pal.fg : pal.muted;
      ctx.fillText(n.label, n.x, ly);
    }

    ctx.restore();
  }, [placed, resolvedEdges, litSet, selectedId, labelY]);

  const scheduleDraw = useCallback(() => {
    if (rafRef.current !== null) return;
    rafRef.current = requestAnimationFrame(() => {
      rafRef.current = null;
      draw();
    });
  }, [draw]);

  useEffect(() => {
    draw();
  }, [draw]);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const ro = new ResizeObserver(() => scheduleDraw());
    ro.observe(canvas);
    return () => {
      ro.disconnect();
      if (rafRef.current !== null) cancelAnimationFrame(rafRef.current);
    };
  }, [scheduleDraw]);

  const setZoom = useCallback(
    (factor: number) => {
      const v = viewRef.current;
      const k = Math.min(4, Math.max(0.5, v.k * factor));
      const cx = GRAPH_W / 2;
      const cy = GRAPH_H / 2;
      viewRef.current = { k, x: cx - ((cx - v.x) * k) / v.k, y: cy - ((cy - v.y) * k) / v.k };
      setTransformed(k !== 1 || viewRef.current.x !== 0 || viewRef.current.y !== 0);
      scheduleDraw();
    },
    [scheduleDraw],
  );

  const resetView = useCallback(() => {
    viewRef.current = { k: 1, x: 0, y: 0 };
    setTransformed(false);
    scheduleDraw();
  }, [scheduleDraw]);

  const hitTest = useCallback(
    (clientX: number, clientY: number): Placed | null => {
      const canvas = canvasRef.current;
      if (!canvas) return null;
      const rect = canvas.getBoundingClientRect();
      const gx = ((clientX - rect.left) / rect.width) * GRAPH_W;
      const gy = ((clientY - rect.top) / rect.height) * GRAPH_H;
      const v = viewRef.current;
      const wx = (gx - v.x) / v.k;
      const wy = (gy - v.y) / v.k;
      const slop = 14 / v.k; // generous touch hit radius
      let best: Placed | null = null;
      let bestDist2 = Infinity;
      for (let i = placed.length - 1; i >= 0; i--) {
        const n = placed[i];
        const hitR = n.r + slop;
        const dx = wx - n.x;
        const dy = wy - n.y;
        const d2 = dx * dx + dy * dy;
        if (d2 <= hitR * hitR && d2 < bestDist2) {
          best = n;
          bestDist2 = d2;
        }
      }
      return best;
    },
    [placed],
  );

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

  const visibleLessons = matchingLessons.slice(0, listLimit);

  return (
    <div className="flex flex-col gap-2.5">
      <div className="flex flex-col gap-2">
        <div role="radiogroup" aria-label="Show lessons" className="flex min-w-0 flex-1 flex-wrap gap-0.5 rounded-lg bg-raised p-0.5">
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
                    setSelectedId(null);
                    setListLimit(PAGE_SIZE);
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
              setSelectedId(null);
              setListLimit(PAGE_SIZE);
            }}
            placeholder="Find a lesson"
            aria-label="Find a lesson"
            className="min-w-0 flex-1 bg-transparent outline-none placeholder:text-subtle"
          />
        </label>
      </div>

      <div className="relative overflow-hidden rounded-xl border border-line bg-surface">
        <canvas
          ref={canvasRef}
          data-testid="knowledge-graph"
          role="img"
          aria-label={`Knowledge graph: ${data.totals.projects} projects, ${data.totals.topics} topics, ${data.totals.learnings} learnings`}
          className="block aspect-[640/420] w-full touch-none select-none"
          onPointerDown={(e) => {
            pointersRef.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
            e.currentTarget.setPointerCapture?.(e.pointerId);
            const pts = [...pointersRef.current.values()];
            const v = viewRef.current;
            if (pts.length === 1) {
              gestureRef.current = { x: pts[0].x, y: pts[0].y, vx: v.x, vy: v.y, vk: v.k, dist: 0, moved: false };
            } else if (pts.length >= 2) {
              const mx = (pts[0].x + pts[1].x) / 2;
              const my = (pts[0].y + pts[1].y) / 2;
              const dist = Math.hypot(pts[1].x - pts[0].x, pts[1].y - pts[0].y) || 1;
              gestureRef.current = { x: mx, y: my, vx: v.x, vy: v.y, vk: v.k, dist, moved: true };
            }
          }}
          onPointerMove={(e) => {
            if (!pointersRef.current.has(e.pointerId)) return;
            pointersRef.current.set(e.pointerId, { x: e.clientX, y: e.clientY });
            const g = gestureRef.current;
            const canvas = canvasRef.current;
            if (!g || !canvas) return;
            const rect = canvas.getBoundingClientRect();
            const s = GRAPH_W / Math.max(1, rect.width);
            const pts = [...pointersRef.current.values()];
            if (pts.length >= 2 && g.dist > 0) {
              const mx = (pts[0].x + pts[1].x) / 2;
              const my = (pts[0].y + pts[1].y) / 2;
              const dist = Math.hypot(pts[1].x - pts[0].x, pts[1].y - pts[0].y) || 1;
              const k = Math.min(4, Math.max(0.5, g.vk * (dist / g.dist)));
              const px = ((g.x - rect.left) / rect.width) * GRAPH_W;
              const py = ((g.y - rect.top) / rect.height) * GRAPH_H;
              viewRef.current = {
                k,
                x: px - ((px - g.vx) * k) / g.vk + (mx - g.x) * s,
                y: py - ((py - g.vy) * k) / g.vk + (my - g.y) * s,
              };
              setTransformed(true);
              scheduleDraw();
            } else if (pts.length === 1) {
              if (Math.hypot(pts[0].x - g.x, pts[0].y - g.y) > 4) g.moved = true;
              if (g.moved) {
                viewRef.current = {
                  k: g.vk,
                  x: g.vx + (pts[0].x - g.x) * s,
                  y: g.vy + (pts[0].y - g.y) * s,
                };
                setTransformed(true);
                scheduleDraw();
              }
            }
          }}
          onPointerUp={(e) => {
            pointersRef.current.delete(e.pointerId);
            const g = gestureRef.current;
            if (pointersRef.current.size === 0) {
              gestureRef.current = null;
              if (g && !g.moved) {
                const hit = hitTest(e.clientX, e.clientY);
                setSelectedId((cur) => (hit ? (cur === hit.id ? null : hit.id) : null));
              }
            }
          }}
          onPointerCancel={(e) => {
            pointersRef.current.delete(e.pointerId);
            if (pointersRef.current.size === 0) gestureRef.current = null;
          }}
        />
        <div className="absolute right-2 bottom-2 flex items-center gap-1">
          <button
            type="button"
            aria-label="Zoom out"
            onClick={() => setZoom(0.75)}
            className="grid size-7 place-items-center rounded-md border border-line bg-surface/90 text-dim shadow-sm active:bg-raised"
          >
            <Minus size={13} />
          </button>
          <button
            type="button"
            aria-label="Zoom in"
            onClick={() => setZoom(1.33)}
            className="grid size-7 place-items-center rounded-md border border-line bg-surface/90 text-dim shadow-sm active:bg-raised"
          >
            <Plus size={13} />
          </button>
        </div>
      </div>

      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 px-1 text-[length:calc(11.5px*var(--cs-text,1))] text-dim">
        <Legend color="var(--fg)" label="Project" />
        <Legend color="var(--viz-topic)" label="Topic" />
        <Legend color="var(--viz-learning)" label="Learning" />
        {counts.research > 0 && <Legend color="var(--viz-research)" label="Research" />}
        <span className="flex-1" />
        {transformed ? (
          <button type="button" onClick={resetView} className="font-medium text-fg hover:underline">
            Reset view
          </button>
        ) : (
          <span className="text-subtle">Pinch to zoom · drag to move</span>
        )}
      </div>

      {selectedDetail && (
        <NodeDetails node={selectedDetail} loading={detailLoading} onClose={() => setSelectedId(null)} />
      )}

      {matchingLessons.length > 0 && (
        <div className="flex flex-col divide-y divide-line rounded-xl border border-line bg-surface">
          {visibleLessons.map((n) => {
            const active = n.id === selectedId;
            return (
              <button
                key={n.id}
                type="button"
                data-testid="knowledge-mobile-item"
                data-kind={n.kind}
                onClick={() => setSelectedId(active ? null : n.id)}
                className={`flex items-start gap-2.5 px-3.5 py-2.5 text-left text-[length:calc(12.5px*var(--cs-text,1))] active:bg-raised ${
                  active ? "bg-raised/70" : ""
                }`}
              >
                <span
                  className="mt-1.5 size-2 shrink-0 rounded-full"
                  style={{ background: n.type === "research" ? "var(--viz-research)" : "var(--viz-learning)" }}
                />
                <span className="min-w-0 flex-1">
                  <span className="line-clamp-2 leading-snug text-fg">{n.label}</span>
                  <span className="mt-0.5 block text-[length:calc(11px*var(--cs-text,1))] text-subtle">
                    {n.type === "research" ? "Research" : KIND_LABEL[n.kind ?? "note"]}
                    {n.project ? ` · ${n.project}` : ""}
                    {n.uses ? ` · ${n.uses}×` : ""}
                  </span>
                </span>
              </button>
            );
          })}
          {matchingLessons.length > listLimit && (
            <button
              type="button"
              data-testid="knowledge-mobile-more"
              onClick={() => setListLimit((l) => l + 15)}
              className="px-3.5 py-2.5 text-center text-[length:calc(12px*var(--cs-text,1))] font-medium text-dim active:bg-raised"
            >
              Show more ({matchingLessons.length - listLimit} remaining)
            </button>
          )}
        </div>
      )}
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

const NodeDetails = memo(function NodeDetails({
  node,
  loading,
  onClose,
}: {
  node: KnowledgeNode;
  loading: boolean;
  onClose: () => void;
}): React.JSX.Element {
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
      {loading && <p className="text-[length:calc(11.5px*var(--cs-text,1))] text-subtle">Loading full details…</p>}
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
});
