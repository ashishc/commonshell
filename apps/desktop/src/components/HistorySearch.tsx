import { Clock } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { prettyPath, timeAgo } from "../format";
import { sessions, type HistoryHit, type HistorySearchResult } from "../sessions";

// Deep search of past sessions, shared by the desktop sidebar and the phone's
// Sessions screen: the Mac searches inside the conversations
// (`history_search`), and each result shows the session, the words around
// the match, and when.

/** Typing waits this long before searching. */
export const SEARCH_DEBOUNCE_MS = 200;

/** Search past sessions for `query` (debounced); null result while there is no query. */
export function useHistorySearch(
  query: string,
  limit = 30,
): { result: HistorySearchResult | null; searching: boolean; error: string | null } {
  const [result, setResult] = useState<HistorySearchResult | null>(null);
  const [searching, setSearching] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const request = useRef(0);
  useEffect(() => {
    const mine = ++request.current;
    const q = query.trim();
    if (!q) {
      setResult(null);
      setSearching(false);
      setError(null);
      return;
    }
    setSearching(true);
    const t = setTimeout(() => {
      sessions.historySearch(q, limit).then(
        (r) => {
          if (mine !== request.current) return;
          setResult(r);
          setError(null);
          setSearching(false);
        },
        (e) => {
          if (mine !== request.current) return;
          setError(String(e));
          setSearching(false);
        },
      );
    }, SEARCH_DEBOUNCE_MS);
    return () => clearTimeout(t);
  }, [query, limit]);
  return { result, searching, error };
}

const SOURCE: Record<HistoryHit["source"], string> = { title: "Title", prompt: "You", reply: "Agent" };

/** One result: the session, the snippet with the match marked, and the date. */
export function HistoryHitRow(props: { hit: HistoryHit; phone?: boolean; onOpen: () => void }): React.JSX.Element {
  const { hit: h, phone } = props;
  const units = h.snippet;
  // `start`/`len` count UTF-16 units, as JavaScript strings do.
  const before = units.slice(0, h.start);
  const match = units.slice(h.start, h.start + h.len);
  const after = units.slice(h.start + h.len);
  return (
    <button
      type="button"
      data-testid="history-hit"
      data-id={h.id}
      onClick={props.onOpen}
      title={`${h.title} · ${prettyPath(h.cwd)} · reopen it`}
      className={`flex w-full flex-col gap-0.5 rounded-lg text-left hover:bg-raised active:bg-raised ${phone ? "px-3 py-3" : "px-2.5 py-2"}`}
    >
      <span className="flex min-w-0 items-baseline gap-2">
        <Clock size={phone ? 13 : 11} strokeWidth={1.8} className="shrink-0 self-center text-subtle" />
        {h.engine && (
          <span className="shrink-0 self-center rounded bg-accent-soft px-1 text-[length:calc(10px*var(--cs-text,1))] font-semibold tracking-wide text-accent-ink uppercase">{h.engine}</span>
        )}
        <span className={`min-w-0 flex-1 truncate font-medium text-fg ${phone ? "text-[length:calc(14.5px*var(--cs-text,1))]" : "text-[length:calc(12.5px*var(--cs-text,1))]"}`}>{h.title}</span>
        <span data-testid="history-hit-date" className="shrink-0 text-[length:calc(11px*var(--cs-text,1))] text-subtle tabular-nums">
          {timeAgo(h.last_active)}
        </span>
      </span>
      <span data-testid="history-hit-snippet" className={`line-clamp-2 leading-snug text-dim ${phone ? "text-[length:calc(13px*var(--cs-text,1))]" : "text-[length:calc(11.5px*var(--cs-text,1))]"}`}>
        <span className="font-medium text-subtle">{SOURCE[h.source]}: </span>
        {before}
        <mark className="rounded-sm bg-[var(--syn-match)] text-fg">{match}</mark>
        {after}
      </span>
    </button>
  );
}

/** The results, or why there are none. */
export function HistoryResults(props: {
  query: string;
  result: HistorySearchResult | null;
  searching: boolean;
  error: string | null;
  phone?: boolean;
  onOpen: (id: string) => void;
}): React.JSX.Element {
  const { result, phone } = props;
  const small = phone ? "text-[length:calc(13px*var(--cs-text,1))]" : "text-[length:calc(11.5px*var(--cs-text,1))]";
  if (props.error) return <p className={`px-3 py-2 text-danger ${small}`}>{props.error}</p>;
  if (!result) return <p className={`px-3 py-4 text-center text-subtle ${small}`}>{props.searching ? "Searching conversations…" : ""}</p>;
  return (
    <div data-testid="history-results" data-searching={props.searching ? "1" : undefined}>
      <p data-testid="history-summary" className={`px-2.5 py-1 text-subtle ${small}`}>
        {result.hits.length
          ? `${result.hits.length}${result.truncated ? "+" : ""} ${result.hits.length === 1 && !result.truncated ? "session mentions" : "sessions mention"} “${props.query.trim()}”`
          : `No past session mentions “${props.query.trim()}”.`}
      </p>
      {result.hits.map((h) => (
        <HistoryHitRow key={h.id} hit={h} phone={phone} onOpen={() => props.onOpen(h.id)} />
      ))}
    </div>
  );
}
