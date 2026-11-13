import { ChevronRight, File, Folder, FolderOpen, Link2, MoreHorizontal } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { sessions, type DirEntry, type DirListing } from "../sessions";

// The session folder as a tree. Folders load when opened (a big repository
// stays quick); which ones are open is remembered per folder. Each entry
// shows git's view of it (changed, new, ignored) and files with unsaved
// edits get a dot.

type Loaded = DirListing | { error: string };

function expandedKey(cwd: string): string {
  return `pf.files.expanded:${cwd}`;
}

function loadExpanded(cwd: string): Set<string> {
  try {
    return new Set(JSON.parse(localStorage.getItem(expandedKey(cwd)) ?? "[]") as string[]);
  } catch {
    return new Set();
  }
}

export function parentOf(path: string): string {
  const i = path.lastIndexOf("/");
  return i <= 0 ? "/" : path.slice(0, i);
}

/** Git's status in one letter, and how it looks. */
function badge(git: string | null): { letter: string; className: string; title: string } | null {
  if (!git) return null;
  if (git === "??") return { letter: "U", className: "text-ok", title: "New (not in git yet)" };
  const c = git.trim()[0] ?? "M";
  if (c === "A") return { letter: "A", className: "text-ok", title: "Added" };
  if (c === "D") return { letter: "D", className: "text-danger", title: "Deleted" };
  if (c === "R") return { letter: "R", className: "text-accent", title: "Renamed" };
  return { letter: "M", className: "text-accent", title: "Modified" };
}

export function FileTree(props: {
  sessionId: string;
  cwd: string;
  phone: boolean;
  /** Bumped when files may have changed: open folders reload. */
  tick: number;
  openPath: string | null;
  selected: Set<string>;
  drafts: Set<string>;
  /** Open the folders down to this path (a file just made, a file opened from search). */
  reveal: string | null;
  /** A folder being dragged over (files from Finder). */
  dropTarget: string | null;
  onOpen: (path: string) => void;
  /** A click on a row (with ⌘ or Ctrl: added to the selection). */
  onSelect: (entry: DirEntry, add: boolean) => void;
  onMenu: (entry: DirEntry, at: { x: number; y: number }) => void;
  onRoot: (path: string) => void;
}): React.JSX.Element {
  const { sessionId, cwd, phone } = props;
  const [lists, setLists] = useState<Map<string, Loaded>>(new Map());
  const [root, setRoot] = useState<string | null>(null);
  const [expanded, setExpanded] = useState<Set<string>>(() => loadExpanded(cwd));
  const expandedNow = useRef(expanded);
  expandedNow.current = expanded;

  useEffect(() => {
    try {
      localStorage.setItem(expandedKey(cwd), JSON.stringify([...expanded]));
    } catch {
      /* not kept */
    }
  }, [cwd, expanded]);

  const fetchDir = useCallback(
    async (dir: string): Promise<[string, Loaded]> => {
      try {
        return [dir, await sessions.dirList(sessionId, dir)];
      } catch (e) {
        return [dir, { error: String(e) }];
      }
    },
    [sessionId],
  );

  /** The root and every open folder, at once; folders that are gone close. */
  const refresh = useCallback(async () => {
    const [rootDir, top] = await fetchDir("");
    if ("error" in top) {
      setLists(new Map([[rootDir, top]]));
      return;
    }
    setRoot(top.path);
    props.onRoot(top.path);
    const open = [...expandedNow.current].filter((p) => p.startsWith(top.path + "/"));
    const loaded = await Promise.all(open.map(fetchDir));
    const next = new Map<string, Loaded>([[top.path, top]]);
    const gone: string[] = [];
    for (const [dir, l] of loaded) {
      if ("error" in l) gone.push(dir);
      else next.set(dir, l);
    }
    setLists(next);
    if (gone.length) {
      setExpanded((cur) => {
        const keep = new Set(cur);
        gone.forEach((g) => keep.delete(g));
        return keep;
      });
    }
    // onRoot is a setter in the panel.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [fetchDir]);

  useEffect(() => {
    void refresh();
  }, [refresh, props.tick]);

  // Open the folders down to `reveal`.
  useEffect(() => {
    const target = props.reveal;
    if (!target || !root || !target.startsWith(root + "/")) return;
    const dirs: string[] = [];
    for (let d = parentOf(target); d.length > root.length; d = parentOf(d)) dirs.unshift(d);
    const missing = dirs.filter((d) => !expandedNow.current.has(d));
    if (!missing.length) return;
    setExpanded((cur) => new Set([...cur, ...missing]));
    void Promise.all(missing.map(fetchDir)).then((loaded) =>
      setLists((cur) => {
        const next = new Map(cur);
        loaded.forEach(([d, l]) => next.set(d, l));
        return next;
      }),
    );
  }, [props.reveal, root, fetchDir]);

  const toggle = (dir: string) => {
    if (expanded.has(dir)) {
      setExpanded((cur) => {
        const next = new Set(cur);
        next.delete(dir);
        return next;
      });
      return;
    }
    setExpanded((cur) => new Set(cur).add(dir));
    void fetchDir(dir).then(([d, l]) => setLists((cur) => new Map(cur).set(d, l)));
  };

  const rows: React.JSX.Element[] = [];
  const walk = (dir: string, depth: number) => {
    const l = lists.get(dir);
    const pad = { paddingLeft: 12 + depth * (phone ? 16 : 14) };
    if (!l) {
      rows.push(<p key={dir + "#loading"} style={pad} className="py-1.5 text-[length:calc(12px*var(--pf-text,1))] text-subtle">Loading…</p>);
      return;
    }
    if ("error" in l) {
      rows.push(<p key={dir + "#error"} style={pad} className="py-1.5 pr-3 text-[length:calc(12px*var(--pf-text,1))] text-danger">{l.error}</p>);
      return;
    }
    if (!l.entries.length) {
      rows.push(<p key={dir + "#empty"} style={pad} className="py-1.5 text-[length:calc(12px*var(--pf-text,1))] text-subtle">Empty folder</p>);
    }
    for (const e of l.entries) {
      rows.push(
        <Row
          key={e.path}
          entry={e}
          depth={depth}
          phone={phone}
          open={e.dir && expanded.has(e.path)}
          current={e.path === props.openPath}
          selected={props.selected.has(e.path)}
          dirty={!e.dir && props.drafts.has(e.path)}
          dropping={e.dir && props.dropTarget === e.path}
          onClick={(add) => {
            props.onSelect(e, add);
            if (add) return;
            if (e.dir) toggle(e.path);
            else props.onOpen(e.path);
          }}
          onMenu={(at) => props.onMenu(e, at)}
        />,
      );
      if (e.dir && expanded.has(e.path)) walk(e.path, depth + 1);
    }
    if (l.more) rows.push(<p key={dir + "#more"} style={pad} className="py-1.5 text-[length:calc(12px*var(--pf-text,1))] text-subtle">{l.more} more not shown</p>);
  };
  if (root) walk(root, 0);
  else {
    const failed = [...lists.values()].find((l): l is { error: string } => "error" in l);
    rows.push(
      <p key="root" className="px-4 py-6 text-center text-[length:calc(13px*var(--pf-text,1))] text-subtle">
        {failed ? <span className="text-danger">{failed.error}</span> : "Loading…"}
      </p>,
    );
  }

  return (
    <div data-testid="file-tree" data-drop={props.dropTarget === root ? "root" : undefined} className={`py-1 ${props.dropTarget && props.dropTarget === root ? "bg-accent-soft" : ""}`}>
      {rows}
    </div>
  );
}

function Row(props: {
  entry: DirEntry;
  depth: number;
  phone: boolean;
  open: boolean;
  current: boolean;
  selected: boolean;
  dirty: boolean;
  dropping: boolean;
  onClick: (add: boolean) => void;
  onMenu: (at: { x: number; y: number }) => void;
}): React.JSX.Element {
  const { entry: e, phone } = props;
  const b = e.dir ? null : badge(e.git);
  const Icon = e.dir ? (props.open ? FolderOpen : Folder) : File;
  return (
    <div
      role="treeitem"
      aria-expanded={e.dir ? props.open : undefined}
      aria-selected={props.selected || props.current}
      tabIndex={0}
      data-testid="tree-row"
      data-path={e.path}
      data-dir={e.dir ? "1" : undefined}
      data-name={e.name}
      title={e.path}
      onClick={(ev) => props.onClick(ev.metaKey || ev.ctrlKey)}
      onKeyDown={(ev) => {
        if (ev.key === "Enter" || ev.key === " ") {
          ev.preventDefault();
          props.onClick(false);
        }
      }}
      onContextMenu={(ev) => {
        ev.preventDefault();
        props.onMenu({ x: ev.clientX, y: ev.clientY });
      }}
      style={{ paddingLeft: 6 + props.depth * (phone ? 16 : 14) }}
      className={`group flex cursor-default items-center gap-1.5 pr-1.5 outline-none select-none focus-visible:ring-1 focus-visible:ring-accent ${
        phone ? "min-h-11 text-[length:calc(15px*var(--pf-text,1))]" : "h-[26px] text-[length:calc(13px*var(--pf-text,1))]"
      } ${props.dropping ? "bg-accent-soft" : props.current ? "bg-raised" : props.selected ? "bg-accent-soft" : "hover:bg-raised"} ${
        e.ignored ? "opacity-55" : ""
      }`}
    >
      <ChevronRight
        size={phone ? 16 : 13}
        strokeWidth={2}
        className={`shrink-0 text-subtle transition-transform ${e.dir ? "" : "invisible"} ${props.open ? "rotate-90" : ""}`}
      />
      <Icon size={phone ? 17 : 14} strokeWidth={1.7} className={`shrink-0 ${e.dir ? "text-accent" : "text-subtle"}`} />
      <span className={`min-w-0 flex-1 truncate ${b?.letter === "D" ? "line-through" : ""} ${b ? b.className : "text-fg"}`}>{e.name}</span>
      {e.link && <Link2 size={12} strokeWidth={1.8} className="shrink-0 text-subtle" aria-label="Link" />}
      {props.dirty && <span data-testid="tree-dirty" aria-label="Unsaved changes" className="size-1.5 shrink-0 rounded-full bg-accent" />}
      {e.dir && e.changed && <span aria-label="Has changes" className="size-1.5 shrink-0 rounded-full bg-accent/70" />}
      {b && (
        <span data-testid="tree-git" title={b.title} className={`w-3 shrink-0 text-center text-[length:calc(11px*var(--pf-text,1))] font-semibold ${b.className}`}>
          {b.letter}
        </span>
      )}
      <button
        type="button"
        aria-label={`Actions for ${e.name}`}
        data-testid="tree-row-menu"
        onClick={(ev) => {
          ev.stopPropagation();
          const r = ev.currentTarget.getBoundingClientRect();
          props.onMenu({ x: r.left, y: r.bottom + 2 });
        }}
        className={`grid shrink-0 place-items-center rounded text-dim hover:bg-line hover:text-fg ${
          phone ? "size-9" : "size-5 opacity-0 group-hover:opacity-100 group-focus-within:opacity-100"
        }`}
      >
        <MoreHorizontal size={phone ? 18 : 14} strokeWidth={1.8} />
      </button>
    </div>
  );
}
